//! The window's view and the composition root: the sources found, the
//! feeds receiving them, which source each display shows, the output
//! windows on those displays, and the sound.
//!
//! A tick on the UI thread keeps it all in line: it lists the sources
//! again, opens a feed for each source in use (and closes the rest), takes
//! each feed's newest picture for the previews, opens and closes output
//! windows so every connected display with a source has one, and plays the
//! chosen source's sound. A show file (the `display` section of an
//! `.airsplice` file) is opened into and saved from the same state.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{App, Context, FocusHandle, KeyBinding, PathPromptOptions, Task, Window, WindowHandle, actions};

use super::output::{self, OutputView};
use super::picture;
use crate::session::{Kept, Session, Writer};
use crate::show::Show;
use crate::sound::{self, Sound};
use crate::source::{Catalog, Feed, Kind, Listing, Picture, SourceId};

actions!(airsplice_display, [ToggleOutputs, Quit, CloseMenu, OpenShow, SaveShow, SaveShowAs]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-shift-f", ToggleOutputs, None),
        KeyBinding::new("ctrl-shift-f", ToggleOutputs, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("escape", CloseMenu, None),
        KeyBinding::new("cmd-o", OpenShow, None),
        KeyBinding::new("ctrl-o", OpenShow, None),
        KeyBinding::new("cmd-s", SaveShow, None),
        KeyBinding::new("ctrl-s", SaveShow, None),
        KeyBinding::new("cmd-shift-s", SaveShowAs, None),
        KeyBinding::new("ctrl-shift-s", SaveShowAs, None),
    ]);
}

/// How often the sources and displays are looked at again.
const LIST_EVERY: Duration = Duration::from_millis(750);

/// How often the controls' small previews take a new picture. The output
/// windows show every picture; a thumbnail need not.
const PREVIEW_EVERY: Duration = Duration::from_millis(100);

/// A connected display.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Stable across reconnects and restarts; what routes are kept by.
    pub uuid: String,
    pub label: String,
    pub size: String,
    /// The controls are on it.
    pub here: bool,
}

/// The dropdown open, if any.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    /// A display's source.
    Route(String),
    Sound,
    Device,
}

/// Which output windows to open and close: one on every connected display
/// that has a source (while outputs are on), none elsewhere.
pub fn plan(routed: &[&str], connected: &[&str], open: &[&str], on: bool) -> (Vec<String>, Vec<String>) {
    let want: Vec<&str> = if on { routed.iter().copied().filter(|d| connected.contains(d)).collect() } else { Vec::new() };
    let to_open = want.iter().filter(|w| !open.contains(w)).map(|w| w.to_string()).collect();
    let to_close = open.iter().filter(|o| !want.contains(o)).map(|o| o.to_string()).collect();
    (to_open, to_close)
}

pub struct Station {
    pub(crate) catalog: Catalog,
    pub(crate) listings: Vec<Listing>,
    pub(crate) feeds: HashMap<SourceId, Feed>,
    /// The controls' preview of each source: its picture as of a moment
    /// ago (at most `PREVIEW_EVERY` old), its number and when it was taken.
    /// The output windows do not use these: they take the newest picture.
    pub(crate) images: HashMap<SourceId, (u64, Picture, Instant)>,
    /// Previews no longer kept, for the controls' window to free.
    stale: Vec<Picture>,
    /// Display to source.
    pub(crate) routes: BTreeMap<String, SourceId>,
    pub(crate) outputs_on: bool,
    pub(crate) outputs: Vec<(String, WindowHandle<OutputView>)>,
    opening: Vec<String>,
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
    /// The system's audio devices are listed for the device menu: the app
    /// only, so tests ask the system nothing.
    list_devices: bool,
    pub(crate) menu: Option<Menu>,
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
    /// it is clicked: opening or saving a show does not answer it.
    pub(crate) session_notice: Option<String>,
    /// Saves of the show file asked for and not started, oldest first.
    /// One runs at a time, off the UI thread, so none is lost or mixed
    /// with another.
    save_queue: VecDeque<(PathBuf, Show)>,
    /// A save is writing now. Shared so quitting can wait for it briefly.
    save_running: Arc<AtomicBool>,
    listed: Instant,
    pub(crate) focus: FocusHandle,
    _ticker: Task<()>,
    _on_quit: gpui::Subscription,
}

impl Station {
    /// The window starts from the defaults; the session kept from last time,
    /// and the show it names, are read off the UI thread (either may be on
    /// a slow or sleeping disk) and applied when they have been.
    pub fn new(catalog: Catalog, store: Option<Kept>, window: &mut Window, cx: &mut Context<Self>) -> Station {
        let session = Session::default();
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
        let ticker = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    return;
                }
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus);
        let save_running = Arc::new(AtomicBool::new(false));
        Station {
            catalog,
            listings: Vec::new(),
            feeds: HashMap::new(),
            images: HashMap::new(),
            stale: Vec::new(),
            routes: session.routes.iter().map(|(d, s)| (d.clone(), SourceId(s.clone()))).collect(),
            outputs_on: session.outputs_on,
            outputs: Vec::new(),
            opening: Vec::new(),
            sound_source: session.sound.clone().map(SourceId),
            sound: None,
            sound_retry: sound::Backoff::default(),
            audio_device: session.audio_device.clone(),
            devices: Vec::new(),
            sound_error: None,
            opener: None,
            list_devices: false,
            menu: None,
            writer: None,
            loading,
            touched: false,
            kept: None,
            file: None,
            notice: None,
            session_notice: None,
            save_queue: VecDeque::new(),
            save_running: save_running.clone(),
            saved: session,
            // Long ago, so the first tick looks at once.
            listed: Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now),
            focus,
            _ticker: ticker,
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
            self.outputs_on = session.outputs_on;
            self.sound_source = session.sound.clone().map(SourceId);
            self.audio_device = session.audio_device.clone();
            self.sound = None;
            self.sound_retry.reset();
            self.file = session.file.clone();
            self.kept = kept;
            // The next tick opens the feeds and output windows for it.
            self.listed = Instant::now().checked_sub(LIST_EVERY).unwrap_or_else(Instant::now);
        }
        self.saved = session;
        self.save();
        cx.notify();
    }

    /// Play sound. Called by the app, not tests, so tests open no device.
    pub fn enable_sound(&mut self) {
        self.enable_sound_with(sound::open_device);
        self.list_devices = true;
        self.devices = sound::devices();
    }

    /// Play sound, opening devices with `opener`.
    pub fn enable_sound_with(&mut self, opener: sound::Opener) {
        self.opener = Some(opener);
    }

    fn session(&self) -> Session {
        Session {
            routes: self.routes.iter().map(|(d, s)| (d.clone(), s.0.clone())).collect(),
            sound: self.sound_source.as_ref().map(|s| s.0.clone()),
            audio_device: self.audio_device.clone(),
            outputs_on: self.outputs_on,
            file: self.file.clone(),
        }
    }

    /// The connected displays as a show lists them: id and label.
    fn connected(&self, window: &Window, cx: &App) -> Vec<(String, String)> {
        self.screens(window, cx).into_iter().map(|s| (s.uuid, s.label)).collect()
    }

    /// The routing, sound and switch as a show.
    pub fn show(&self, window: &Window, cx: &App) -> Show {
        let routes = self.routes.iter().map(|(d, s)| (d.clone(), s.0.clone())).collect();
        Show::of(&routes, &self.connected(window, cx), self.sound_source.as_ref().map(|s| s.0.clone()), self.outputs_on, self.kept.as_ref())
    }

    /// Changed since the show file was opened or saved.
    pub fn edited(&self, window: &Window, cx: &App) -> bool {
        self.file.is_some() && self.kept.as_ref() != Some(&self.show(window, cx))
    }

    /// Open the show at `path`: its monitors' sources, sound and switch. The
    /// file is read off the UI thread (it can be on a slow or sleeping
    /// disk), and the show is applied when it has been.
    pub fn open_show_at(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let read = {
                let path = path.clone();
                cx.background_executor().spawn(async move { Show::load(&path) }).await
            };
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(show) => this.apply_show(&path, show, window, cx),
                Err(e) => {
                    this.notice = Some(format!("Not opened: {e:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply_show(&mut self, path: &Path, show: Show, window: &mut Window, cx: &mut Context<Self>) {
        let (routes, missing) = show.routes(&self.connected(window, cx));
        self.routes = routes.into_iter().map(|(d, s)| (d, SourceId(s))).collect();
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
        self.kept = Some(self.show(window, cx));
        self.save();
        cx.notify();
    }

    /// Save the show to `path`, and keep it as the show file. The show is
    /// taken now; the writing is done off the UI thread, and the file and
    /// what Edited compares with change when it has been written. Saves
    /// asked for meanwhile wait their turn.
    pub fn save_show_to(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::show::with_extension(path);
        let show = self.show(window, cx);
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

    pub fn open_show(&mut self, _: &OpenShow, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| this.open_show_at(&path, window, cx));
        })
        .detach();
    }

    pub fn save_show(&mut self, _: &SaveShow, window: &mut Window, cx: &mut Context<Self>) {
        match self.file.clone() {
            Some(path) => self.save_show_to(&path, window, cx),
            None => self.save_show_as(&SaveShowAs, window, cx),
        }
    }

    pub fn save_show_as(&mut self, _: &SaveShowAs, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.file.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(dirs::document_dir).unwrap_or_default();
        let name = self.file.as_deref().and_then(Path::file_name).map_or("Show.airsplice".into(), |n| n.to_string_lossy().into_owned());
        let rx = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.save_show_to(&path, window, cx));
        })
        .detach();
    }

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

    /// Connected displays, the primary first.
    pub fn screens(&self, window: &Window, cx: &App) -> Vec<Screen> {
        let mut displays = cx.displays();
        let primary = cx.primary_display().map(|d| d.id());
        displays.sort_by_key(|d| Some(d.id()) != primary);
        let here = window.display(cx).map(|d| d.id());
        displays
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let uuid = d.uuid().ok()?.to_string();
                let b = d.bounds();
                let size = format!("{}×{}", f32::from(b.size.width) as u32, f32::from(b.size.height) as u32);
                let label = if Some(d.id()) == primary { "Main display".to_string() } else { format!("Display {}", i + 1) };
                Some(Screen { uuid, label, size, here: Some(d.id()) == here })
            })
            .collect()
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

    /// The picture display `uuid` shows now.
    pub fn image_for(&self, uuid: &str) -> Option<Picture> {
        self.images.get(self.routes.get(uuid)?).map(|(_, i, _)| i.clone())
    }

    /// The newest picture of the source display `uuid` shows, as the feed
    /// has it now. Only an `Arc` is cloned.
    pub fn newest_for(&self, uuid: &str) -> Option<Picture> {
        self.feeds.get(self.routes.get(uuid)?)?.latest().map(|f| f.picture)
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
        self.menu = None;
        self.listed = Instant::now().checked_sub(LIST_EVERY).unwrap_or_else(Instant::now);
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
        self.menu = None;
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
        self.menu = None;
        self.sync_sound();
        self.save();
        cx.notify();
    }

    pub fn toggle_outputs(&mut self, _: &ToggleOutputs, window: &mut Window, cx: &mut Context<Self>) {
        self.outputs_on = !self.outputs_on;
        self.save();
        self.sync_outputs(window, cx);
        cx.notify();
    }

    pub fn open_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu.as_ref() == Some(&menu) { None } else { Some(menu) };
        if self.menu == Some(Menu::Device) && self.list_devices {
            self.devices = sound::devices();
        }
        cx.notify();
    }

    pub fn close_menu(&mut self, _: &CloseMenu, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    /// The sources in use: on a display, or playing sound.
    fn in_use(&self) -> Vec<SourceId> {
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
        let gone: Vec<SourceId> = self.images.keys().filter(|id| !want.contains(id)).cloned().collect();
        for id in gone {
            self.stale.extend(self.images.remove(&id).map(|(_, image, _)| image));
        }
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

    /// Open and close output windows to match the routes.
    fn sync_outputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screens = self.screens(window, cx);
        let connected: Vec<&str> = screens.iter().map(|s| s.uuid.as_str()).collect();
        let routed: Vec<&str> = self.routes.keys().map(String::as_str).collect();
        let open: Vec<&str> = self.outputs.iter().map(|(u, _)| u.as_str()).chain(self.opening.iter().map(String::as_str)).collect();
        let (to_open, to_close) = plan(&routed, &connected, &open, self.outputs_on);
        for uuid in to_close {
            if let Some(at) = self.outputs.iter().position(|(u, _)| *u == uuid) {
                let (_, handle) = self.outputs.remove(at);
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        let main = window.window_handle();
        let me = cx.entity();
        for uuid in to_open {
            let Some(display) = cx.displays().into_iter().find(|d| d.uuid().is_ok_and(|u| u.to_string() == uuid)).map(|d| d.id()) else { continue };
            self.opening.push(uuid.clone());
            let (me, uuid2) = (me.clone(), uuid.clone());
            // Opened once this update is done: a window cannot open while
            // another is being updated.
            cx.defer(move |cx| {
                let opened = output::open(display, uuid2.clone(), &me, main, cx);
                me.update(cx, |this, cx| {
                    this.opening.retain(|u| *u != uuid2);
                    match opened {
                        Ok(handle) => this.outputs.push((uuid2, handle)),
                        Err(e) => log::warn!("output window: {e:#}"),
                    }
                    cx.notify();
                });
            });
        }
    }

    /// Take each feed's newest picture for the controls' previews, a source
    /// at most every `PREVIEW_EVERY` (its first at once). The picture is
    /// already in the form GPUI draws: only an `Arc` is swapped. Whether
    /// any changed.
    fn take_pictures(&mut self, window: &mut Window) -> bool {
        let mut changed = false;
        for (id, feed) in &self.feeds {
            let Some(frame) = feed.latest() else { continue };
            if let Some((seq, _, at)) = self.images.get(id)
                && (*seq == frame.seq || at.elapsed() < PREVIEW_EVERY)
            {
                continue;
            }
            if let Some((_, old, _)) = self.images.insert(id.clone(), (frame.seq, frame.picture, Instant::now())) {
                picture::release(old, window);
            }
            changed = true;
        }
        for old in self.stale.drain(..) {
            picture::release(old, window);
        }
        changed
    }

    pub(crate) fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.listed.elapsed() >= LIST_EVERY {
            self.listed = Instant::now();
            let listings = self.catalog.list();
            if listings != self.listings {
                self.listings = listings;
                changed = true;
            }
            self.sync_feeds();
            self.sync_outputs(window, cx);
        }
        if self.sound.as_ref().is_some_and(Sound::pending) {
            changed |= self.check_sound();
        }
        changed |= self.take_pictures(window);
        if changed {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_windows_follow_the_routes_and_the_switch() {
        let (open, close) = plan(&["a", "b"], &["a", "c"], &["c"], true);
        assert_eq!(open, vec!["a".to_string()], "b is not connected");
        assert_eq!(close, vec!["c".to_string()], "c shows nothing");
        let (open, close) = plan(&["a"], &["a"], &["a"], false);
        assert!(open.is_empty());
        assert_eq!(close, vec!["a".to_string()], "off closes them all");
    }
}
