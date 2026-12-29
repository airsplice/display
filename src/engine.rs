//! The show's state and the work behind it, without a window: the sources
//! found, the feeds receiving them, which source each display shows, the
//! sound, the session kept between launches and the show file.
//!
//! [`Engine`] is a GPUI model (an `Entity`): the controls' view
//! (`ui::station`) and the output windows observe it and turn input into
//! calls on it. It knows nothing of windows; the view tells it which
//! displays are connected. Tests drive it on GPUI's test platform with no
//! window at all: [`Engine::tick`] does what the window's ticker does.
//!
//! Every file is read and written off the UI thread: the session and its
//! show at launch, a show opened or saved, and the session as it changes.
//! The audio device is opened on a thread of its own.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::Context;

use crate::adjust::Adjust;
use crate::session::{Kept, Session, Writer};
use crate::show::Show;
use crate::sound::{self, Sound};
use crate::source::{Catalog, Feed, Kind, Listing, Picture, SourceId};

/// How often the sources are looked at again.
pub const LIST_EVERY: Duration = Duration::from_millis(750);

/// A connected display as a show names it: its stable id and its label.
pub type Connected = (String, String);

pub struct Engine {
    catalog: Catalog,
    pub(crate) listings: Vec<Listing>,
    pub(crate) feeds: HashMap<SourceId, Feed>,
    /// Display to source.
    pub(crate) routes: BTreeMap<String, SourceId>,
    /// Display to how its picture is placed on it, for those not as
    /// they come.
    pub(crate) adjust: BTreeMap<String, Adjust>,
    pub(crate) outputs_on: bool,
    pub(crate) sound_source: Option<SourceId>,
    /// The device playing the sound, or being opened on its own thread.
    sound: Option<Sound>,
    /// When the sound device may be opened again after it failed.
    sound_retry: sound::Backoff,
    pub(crate) audio_device: Option<String>,
    pub(crate) devices: Vec<sound::Device>,
    pub(crate) sound_error: Option<String>,
    /// What opens the audio device. Set by the app; tests set one that
    /// opens no device, or none.
    opener: Option<sound::Opener>,
    /// What lists the audio devices for the device menu, off the UI thread
    /// (asking the system can take a while). Set by the app; tests set one
    /// that asks the system nothing, or none.
    lister: Option<fn() -> Vec<sound::Device>>,
    /// A listing is under way: another is not started meanwhile.
    listing_devices: bool,
    /// The displays connected, as the view last said. What a show opened
    /// is matched against when it has been read.
    connected: Vec<Connected>,
    /// Writes the session off the UI thread. Started once the session kept
    /// from last time has been read.
    writer: Option<Writer>,
    saved: Session,
    /// The session kept from last time is being read, off the UI thread.
    loading: bool,
    /// Something was chosen while it was being read: what was chosen wins
    /// over what is read.
    touched: bool,
    /// The show file open, and the show as it was last opened or saved
    /// (what Edited compares with, and keys this version does not know).
    pub(crate) file: Option<PathBuf>,
    pub(crate) kept: Option<Show>,
    /// The last thing opening or saving a show had to say.
    pub(crate) notice: Option<String>,
    /// The session kept from last time was set aside, and why. Stays until
    /// it is dismissed: opening or saving a show does not answer it.
    pub(crate) session_notice: Option<String>,
    /// Saves of the show file asked for and not started, oldest first.
    /// One runs at a time, off the UI thread, so none is lost or mixed
    /// with another.
    save_queue: VecDeque<(PathBuf, Show)>,
    /// A save is writing now. Shared so quitting can wait for it briefly.
    save_running: Arc<AtomicBool>,
    listed: Instant,
    _on_quit: gpui::Subscription,
}

impl Engine {
    /// Start from the defaults; the session kept in `store` from last
    /// time, and the show it names, are read off the UI thread (either may
    /// be on a slow or sleeping disk) and applied when they have been.
    pub fn new(catalog: Catalog, store: Option<Kept>, cx: &mut Context<Self>) -> Engine {
        let loading = store.is_some();
        if let Some(store) = store {
            cx.spawn(async move |this, cx| {
                let (store, session, notice, kept) = cx
                    .background_executor()
                    .spawn(async move {
                        let (session, notice) = store.load();
                        let kept = session.file.as_deref().and_then(|f| Show::load(f).ok());
                        (store, session, notice, kept)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| this.loaded(store, session, notice, kept, cx));
            })
            .detach();
        }
        let save_running = Arc::new(AtomicBool::new(false));
        let session = Session::default();
        Engine {
            catalog,
            listings: Vec::new(),
            feeds: HashMap::new(),
            routes: BTreeMap::new(),
            adjust: BTreeMap::new(),
            outputs_on: session.outputs_on,
            sound_source: None,
            sound: None,
            sound_retry: sound::Backoff::default(),
            audio_device: None,
            devices: Vec::new(),
            sound_error: None,
            opener: None,
            lister: None,
            listing_devices: false,
            connected: Vec::new(),
            writer: None,
            saved: session,
            loading,
            touched: false,
            file: None,
            kept: None,
            notice: None,
            session_notice: None,
            save_queue: VecDeque::new(),
            save_running: save_running.clone(),
            // Long ago, so the first tick looks at once.
            listed: Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now),
            // A save under way gets the moment quitting allows to finish;
            // the file is replaced whole, so one cut short is never torn.
            _on_quit: cx.on_app_quit(move |this, cx| {
                let running = save_running.clone();
                let session_pending = this.writer.as_ref().map(Writer::pending);
                let executor = cx.background_executor().clone();
                async move {
                    while running.load(Ordering::Acquire) || session_pending.as_ref().is_some_and(|p| p.load(Ordering::Acquire) > 0) {
                        executor.timer(Duration::from_millis(5)).await;
                    }
                }
            }),
        }
    }

    /// The session kept from last time has been read: use it, unless
    /// something was chosen meanwhile, and start writing changes to it.
    fn loaded(&mut self, store: Kept, session: Session, notice: Option<String>, kept: Option<Show>, cx: &mut Context<Self>) {
        self.loading = false;
        self.session_notice = notice;
        self.writer = Some(Writer::start(store));
        if !self.touched {
            self.routes = session.routes.iter().map(|(d, s)| (d.clone(), SourceId(s.clone()))).collect();
            self.adjust = session.adjust.iter().map(|(d, a)| (d.clone(), a.clone().bounded())).filter(|(_, a)| !a.is_default()).collect();
            self.outputs_on = session.outputs_on;
            self.sound_source = session.sound.clone().map(SourceId);
            self.audio_device = session.audio_device.clone();
            self.sound = None;
            self.sound_retry.reset();
            self.file = session.file.clone();
            self.kept = kept;
            // The next tick opens the feeds and output windows for it.
            self.list_soon();
        }
        self.saved = session;
        self.save();
        cx.notify();
    }

    /// Whether the session kept from last time is still being read.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// Play sound, on the system's devices. Called by the app, not tests,
    /// so tests open no device.
    pub fn enable_sound(&mut self, cx: &mut Context<Self>) {
        self.enable_sound_with(sound::open_device);
        self.list_devices_with(sound::devices, cx);
    }

    /// List audio devices with `lister`, now (off the UI thread) and each
    /// time the device menu opens.
    pub fn list_devices_with(&mut self, lister: fn() -> Vec<sound::Device>, cx: &mut Context<Self>) {
        self.lister = Some(lister);
        self.refresh_devices(cx);
    }

    /// Play sound, opening devices with `opener`.
    pub fn enable_sound_with(&mut self, opener: sound::Opener) {
        self.opener = Some(opener);
    }

    /// List the system's audio devices again, for the device menu, off the
    /// UI thread. The menu shows the list it has until the new one comes.
    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        let Some(lister) = self.lister else { return };
        if self.listing_devices {
            return;
        }
        self.listing_devices = true;
        cx.spawn(async move |this, cx| {
            let devices = cx.background_executor().spawn(async move { lister() }).await;
            let _ = this.update(cx, |this, cx| {
                this.listing_devices = false;
                if this.devices != devices {
                    this.devices = devices;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The displays connected now. The view says so as it looks at them.
    pub fn set_connected(&mut self, connected: Vec<Connected>) {
        self.connected = connected;
    }

    fn session(&self) -> Session {
        Session {
            routes: self.routes.iter().map(|(d, s)| (d.clone(), s.0.clone())).collect(),
            adjust: self.adjust.clone(),
            sound: self.sound_source.as_ref().map(|s| s.0.clone()),
            audio_device: self.audio_device.clone(),
            outputs_on: self.outputs_on,
            file: self.file.clone(),
        }
    }

    /// The routing, sound and switch as a show, with `connected` the
    /// displays connected.
    pub fn show(&self, connected: &[Connected]) -> Show {
        let routes = self.routes.iter().map(|(d, s)| (d.clone(), s.0.clone())).collect();
        Show::of(&routes, &self.adjust, connected, self.sound_source.as_ref().map(|s| s.0.clone()), self.outputs_on, self.kept.as_ref())
    }

    /// Changed since the show file was opened or saved.
    pub fn edited(&self, connected: &[Connected]) -> bool {
        self.file.is_some() && self.kept.as_ref() != Some(&self.show(connected))
    }

    /// Open the show at `path`: its monitors' sources, sound and switch. The
    /// file is read off the UI thread (it can be on a slow or sleeping
    /// disk), and the show is applied, to the displays connected then, when
    /// it has been.
    pub fn open_show_at(&mut self, path: &Path, cx: &mut Context<Self>) {
        let path = path.to_path_buf();
        cx.spawn(async move |this, cx| {
            let read = {
                let path = path.clone();
                cx.background_executor().spawn(async move { Show::load(&path) }).await
            };
            let _ = this.update(cx, |this, cx| match read {
                Ok(show) => this.apply_show(&path, show, cx),
                Err(e) => {
                    this.notice = Some(format!("Not opened: {e:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply_show(&mut self, path: &Path, show: Show, cx: &mut Context<Self>) {
        let (routes, missing) = show.routes(&self.connected);
        self.routes = routes.into_iter().map(|(d, s)| (d, SourceId(s))).collect();
        // The show places the pictures of the monitors it names; one it
        // does not name stays as this computer has it.
        for (display, adjust) in show.adjusts(&self.connected) {
            self.place(&display, adjust);
        }
        self.sound_source = show.sound.clone().map(SourceId);
        self.sound_retry.reset();
        self.outputs_on = show.outputs_on;
        self.notice = match missing {
            0 => None,
            1 => Some("1 monitor in the show is not connected".into()),
            n => Some(format!("{n} monitors in the show are not connected")),
        };
        self.file = Some(path.to_path_buf());
        self.kept = Some(show);
        // As this computer would save it: what Edited compares with.
        self.kept = Some(self.show(&self.connected));
        self.save();
        cx.notify();
    }

    /// Save the show, with `connected` the displays connected, to `path`,
    /// and keep it as the show file. The show is taken now; the writing is
    /// done off the UI thread, and the file and what Edited compares with
    /// change when it has been written. Saves asked for meanwhile wait
    /// their turn.
    pub fn save_show_to(&mut self, path: &Path, connected: &[Connected], cx: &mut Context<Self>) {
        let path = crate::show::with_extension(path);
        let show = self.show(connected);
        self.save_queue.push_back((path, show));
        self.start_next_save(cx);
        cx.notify();
    }

    fn start_next_save(&mut self, cx: &mut Context<Self>) {
        if self.save_running.load(Ordering::Acquire) {
            return;
        }
        let Some((path, show)) = self.save_queue.pop_front() else { return };
        self.save_running.store(true, Ordering::Release);
        let running = self.save_running.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let written = {
                let (path, show) = (path.clone(), show.clone());
                let executor = executor.clone();
                cx.background_executor().spawn(async move { show.save_async(&path, |d| executor.timer(d)).await }).await
            };
            running.store(false, Ordering::Release);
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(()) => {
                        this.file = Some(path);
                        this.kept = Some(show);
                        this.notice = None;
                        this.save();
                    }
                    Err(e) => this.notice = Some(format!("Not saved: {e:#}")),
                }
                this.start_next_save(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether a show file is being written, or waits to be.
    pub fn saving(&self) -> bool {
        self.save_running.load(Ordering::Acquire) || !self.save_queue.is_empty()
    }

    /// Hand the session to the writer if it changed. Until the session kept
    /// from last time has been read, only note that something was chosen.
    fn save(&mut self) {
        if self.loading {
            self.touched = true;
            return;
        }
        let now = self.session();
        if now == self.saved {
            return;
        }
        if let Some(writer) = &self.writer {
            writer.write(now.clone());
        }
        self.saved = now;
    }

    /// Wait until the session handed over to be written is on disk. For
    /// tests; the app never waits.
    pub fn flush_session(&self) {
        if let Some(writer) = &self.writer {
            writer.flush();
        }
    }

    /// Put away the notice about the session set aside.
    pub fn dismiss_session_notice(&mut self, cx: &mut Context<Self>) {
        self.session_notice = None;
        cx.notify();
    }

    /// How the picture is placed on display `uuid`.
    pub fn adjust(&self, uuid: &str) -> Adjust {
        self.adjust.get(uuid).cloned().unwrap_or_default()
    }

    /// Place the picture on display `uuid` as `adjust` has it. Remembered.
    pub fn set_adjust(&mut self, uuid: &str, adjust: Adjust, cx: &mut Context<Self>) {
        self.place(uuid, adjust);
        self.save();
        cx.notify();
    }

    fn place(&mut self, uuid: &str, adjust: Adjust) {
        let adjust = adjust.bounded();
        if adjust.is_default() {
            self.adjust.remove(uuid);
        } else {
            self.adjust.insert(uuid.to_string(), adjust);
        }
    }

    /// The source shown on display `uuid`.
    pub fn route(&self, uuid: &str) -> Option<&SourceId> {
        self.routes.get(uuid)
    }

    /// The label for a source: as listed now, else its name.
    pub fn label(&self, id: &SourceId) -> String {
        self.listings.iter().find(|l| l.id == *id).map_or_else(|| id.name().to_string(), |l| l.label.clone())
    }

    /// Whether a source is listed now.
    pub fn is_listed(&self, id: &SourceId) -> bool {
        self.listings.iter().any(|l| l.id == *id)
    }

    /// The newest picture of the source display `uuid` shows, as the feed
    /// has it now. Only an `Arc` is cloned.
    pub fn newest_for(&self, uuid: &str) -> Option<Picture> {
        self.feeds.get(self.routes.get(uuid)?)?.latest().map(|f| f.picture)
    }

    /// Look at the sources at the next tick, not up to `LIST_EVERY` later.
    fn list_soon(&mut self) {
        self.listed = Instant::now().checked_sub(LIST_EVERY).unwrap_or_else(Instant::now);
    }

    /// Show `source` on display `uuid` (or nothing). Remembered.
    pub fn set_route(&mut self, uuid: &str, source: Option<SourceId>, cx: &mut Context<Self>) {
        match source {
            Some(s) => {
                self.routes.insert(uuid.to_string(), s);
            }
            None => {
                self.routes.remove(uuid);
            }
        }
        self.list_soon();
        self.save();
        cx.notify();
    }

    /// Play `source`'s sound (or none). Remembered.
    pub fn set_sound(&mut self, source: Option<SourceId>, cx: &mut Context<Self>) {
        // A feed asks for sound when it opens: the old and new sources'
        // feeds open again, with sound or without.
        for id in [self.sound_source.clone(), source.clone()].into_iter().flatten() {
            self.feeds.remove(&id);
        }
        self.sound_source = source;
        self.sound_retry.reset();
        self.sync_feeds();
        self.save();
        cx.notify();
    }

    /// Use the audio device with stable id `device` (`None`: the system
    /// default). Remembered.
    pub fn set_device(&mut self, device: Option<String>, cx: &mut Context<Self>) {
        self.audio_device = device;
        self.sound = None;
        self.sound_retry.reset();
        self.sync_sound();
        self.save();
        cx.notify();
    }

    /// Turn the outputs on or off. Remembered.
    pub fn toggle_outputs(&mut self, cx: &mut Context<Self>) {
        self.outputs_on = !self.outputs_on;
        self.save();
        cx.notify();
    }

    /// The sources in use: on a display, or playing sound.
    pub fn in_use(&self) -> Vec<SourceId> {
        let mut ids: Vec<SourceId> = self.routes.values().cloned().collect();
        ids.extend(self.sound_source.clone());
        ids.sort();
        ids.dedup();
        ids
    }

    /// Open a feed for each source in use that is listed; close the rest.
    fn sync_feeds(&mut self) {
        let want = self.in_use();
        self.feeds.retain(|id, _| want.contains(id));
        for id in want {
            if self.feeds.contains_key(&id) || !self.is_listed(&id) {
                continue;
            }
            let sound = self.sound_source.as_ref() == Some(&id);
            if let Some(feed) = self.catalog.open(&id, sound) {
                self.feeds.insert(id, feed);
            }
        }
        self.sync_sound();
    }

    /// Keep the chosen source's sound playing on the chosen device.
    fn sync_sound(&mut self) {
        let Some(id) = self.sound_source.clone() else {
            self.sound = None;
            self.sound_error = None;
            return;
        };
        let Some(opener) = self.opener else { return };
        if !id.kind().is_some_and(Kind::has_sound) {
            return;
        }
        if self.sound.is_none() && self.sound_retry.due(Instant::now()) {
            // Opened on the device's own thread; `check_sound` sees how it went.
            self.sound = Some(Sound::open(self.audio_device.clone(), opener));
        }
        self.check_sound();
    }

    /// Hand the open device to the sound source's feed, or note that it
    /// failed and when to try again. Whether anything shown changed.
    fn check_sound(&mut self) -> bool {
        let Some(sound) = &mut self.sound else { return false };
        match sound.poll() {
            sound::Opening::Pending => false,
            sound::Opening::Open(input) => {
                self.sound_retry.reset();
                if let Some(feed) = self.sound_source.as_ref().and_then(|id| self.feeds.get(id)) {
                    feed.set_sound(Some(input));
                }
                self.sound_error.take().is_some()
            }
            sound::Opening::Failed(e) => {
                self.sound = None;
                self.sound_error = Some(e);
                self.sound_retry.failed(Instant::now());
                true
            }
        }
    }

    /// What the window's ticker calls, often: every `LIST_EVERY` it lists
    /// the sources again and opens and closes feeds to match; it looks at
    /// how opening the audio device went. Whether it listed, so the view
    /// can match its output windows to the routes.
    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let listed = self.listed.elapsed() >= LIST_EVERY;
        if listed {
            self.listed = Instant::now();
            let listings = self.catalog.list();
            if listings != self.listings {
                self.listings = listings;
                changed = true;
            }
            self.sync_feeds();
        }
        if self.sound.as_ref().is_some_and(Sound::pending) {
            changed |= self.check_sound();
        }
        if changed {
            cx.notify();
        }
        listed
    }
}

#[cfg(test)]
mod tests;
