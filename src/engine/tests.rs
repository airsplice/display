//! The engine's tests, on GPUI's test platform with no window: routes,
//! sources coming and going, the sound device, the session and the show
//! file. The window's own tests are in `src/ui/tests.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, TestAppContext};

use super::{Connected, Engine};
use crate::session::Kept;
use crate::source::{Catalog, Feed, Kind, Listing, Shared, SourceId};

/// The display a test says is connected.
const SCREEN: &str = "SCREEN-1";

fn connected() -> Vec<Connected> {
    vec![(SCREEN.into(), "Main display".into())]
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("airsplice-display-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn engine(cx: &mut TestAppContext, catalog: Catalog, store: Option<Kept>) -> Entity<Engine> {
    let engine = cx.new(|cx| Engine::new(catalog, store, cx));
    engine.update(cx, |e, _| e.set_connected(connected()));
    cx.run_until_parked();
    engine
}

fn listing(name: &str) -> Listing {
    Listing { id: SourceId::new(Kind::Omt, name), kind: Kind::Omt, label: name.into() }
}

/// Tick the engine, as the window's ticker does, until `done`, within 5 s.
fn tick_until(engine: &Entity<Engine>, cx: &mut TestAppContext, what: &str, done: impl Fn(&Engine) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !engine.read_with(cx, |e, _| done(e)) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        engine.update(cx, |e, cx| e.tick(cx));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What the fixed catalog's `open` below hands out: a feed whose receiver
/// takes a while to stop, as one inside a 2 s connect does, until released.
static RELEASE: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);
static OPENED: Mutex<Vec<SourceId>> = Mutex::new(Vec::new());
/// The tests using the statics above take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Stuck;
impl Drop for Stuck {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !RELEASE.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        STOPPED.store(true, Ordering::Release);
    }
}

fn open_stuck(id: &SourceId) -> Option<Feed> {
    OPENED.lock().unwrap().push(id.clone());
    Some(Feed::new(Arc::new(Shared::default()), Box::new(Stuck)))
}

#[gpui::test]
fn a_route_opens_a_feed_once_its_source_is_listed_and_keeps_it_while_the_source_is_gone(cx: &mut TestAppContext) {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    RELEASE.store(true, Ordering::Release);
    OPENED.lock().unwrap().clear();
    let show = listing("HOST (Show)");
    let engine = engine(cx, Catalog::Fixed(vec![show.clone()], open_stuck), None);
    tick_until(&engine, cx, "the source listed", |e| e.is_listed(&show.id));
    assert!(engine.read_with(cx, |e, _| e.feeds.is_empty()), "nothing in use, nothing received");

    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(show.id.clone()), cx));
    tick_until(&engine, cx, "the feed", |e| e.feeds.contains_key(&show.id));
    assert_eq!(engine.read_with(cx, |e, _| e.in_use()), vec![show.id.clone()]);
    // A route to a source that is not there keeps its route and opens nothing.
    let gone = SourceId::new(Kind::Omt, "OTHER (Gone)");
    engine.update(cx, |e, cx| e.set_route("SCREEN-2", Some(gone.clone()), cx));
    engine.update(cx, |e, cx| e.tick(cx));
    engine.read_with(cx, |e, _| {
        assert!(!e.feeds.contains_key(&gone) && e.route("SCREEN-2") == Some(&gone));
        assert_eq!(e.label(&gone), "OTHER (Gone)", "its name stands in for its label");
    });
    assert_eq!(*OPENED.lock().unwrap(), vec![show.id.clone()], "opened once, only what is listed");
    // None: the feed closes.
    engine.update(cx, |e, cx| e.set_route(SCREEN, None, cx));
    tick_until(&engine, cx, "the feed closed", |e| !e.feeds.contains_key(&show.id));
}

#[gpui::test]
fn closing_a_feed_stuck_connecting_does_not_hold_up_the_engine(cx: &mut TestAppContext) {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    RELEASE.store(false, Ordering::Release);
    STOPPED.store(false, Ordering::Release);
    let stuck = listing("TEST (Stuck)");
    let engine = engine(cx, Catalog::Fixed(vec![stuck.clone()], open_stuck), None);
    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(stuck.id.clone()), cx));
    tick_until(&engine, cx, "the feed", |e| !e.feeds.is_empty());
    let at = Instant::now();
    engine.update(cx, |e, cx| e.set_route(SCREEN, None, cx));
    tick_until(&engine, cx, "the feed closed", |e| e.feeds.is_empty());
    assert!(at.elapsed() < Duration::from_secs(2), "the engine went on while the receiver was still stopping");
    assert!(!STOPPED.load(Ordering::Acquire), "the receiver is still stuck");
    RELEASE.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !STOPPED.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "the receiver was never stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn slow_broken_device(_: Option<&str>) -> anyhow::Result<(Box<dyn std::any::Any>, crate::sound::Input)> {
    std::thread::sleep(Duration::from_millis(600));
    Err(anyhow::anyhow!("no audio output"))
}

#[gpui::test]
fn a_sound_device_slow_to_open_does_not_hold_up_the_engine(cx: &mut TestAppContext) {
    let sound = listing("TEST (Sound)");
    let engine = engine(cx, Catalog::Fixed(vec![sound.clone()], |_| None), None);
    engine.update(cx, |e, _| e.enable_sound_with(slow_broken_device));
    let at = Instant::now();
    engine.update(cx, |e, cx| e.set_sound(Some(sound.id.clone()), cx));
    assert!(at.elapsed() < Duration::from_millis(300), "the device is opened on a thread of its own");
    // How it went is seen at a later tick.
    tick_until(&engine, cx, "the device to fail", |e| e.sound_error.is_some());
    assert_eq!(engine.read_with(cx, |e, _| e.sound_error.clone()).as_deref(), Some("no audio output"));
    // No sound: no error either.
    engine.update(cx, |e, cx| e.set_sound(None, cx));
    assert_eq!(engine.read_with(cx, |e, _| e.sound_error.clone()), None);
}

fn slow_devices() -> Vec<crate::sound::Device> {
    std::thread::sleep(Duration::from_millis(250));
    vec![crate::sound::Device { id: "usb-1".into(), name: "USB Audio".into() }]
}

#[gpui::test]
fn audio_devices_are_listed_without_holding_up_the_ui_thread(cx: &mut TestAppContext) {
    let engine = engine(cx, Catalog::Fixed(Vec::new(), |_| None), None);
    let at = Instant::now();
    engine.update(cx, |e, cx| e.list_devices_with(slow_devices, cx));
    assert!(at.elapsed() < Duration::from_millis(150), "listed off the UI thread");
    assert!(engine.read_with(cx, |e, _| e.devices.is_empty()), "not yet");
    // The listing runs here, on the test's thread.
    cx.run_until_parked();
    assert_eq!(engine.read_with(cx, |e, _| e.devices.clone()).len(), 1, "then the menu has them");
    // Opening the menu lists them again, the same way.
    let at = Instant::now();
    engine.update(cx, |e, cx| e.refresh_devices(cx));
    assert!(at.elapsed() < Duration::from_millis(150));
    cx.run_until_parked();
}

#[gpui::test]
fn routes_the_sound_and_the_switch_are_kept_in_the_session(cx: &mut TestAppContext) {
    let dir = folder("session");
    let store = Kept::new(dir.join("session.json"));
    let engine = engine(cx, Catalog::Fixed(Vec::new(), |_| None), Some(Kept::new(dir.join("session.json"))));
    let show = SourceId::new(Kind::Omt, "HOST (Show)");
    engine.update(cx, |e, cx| {
        e.set_route(SCREEN, Some(show.clone()), cx);
        e.set_sound(Some(show.clone()), cx);
        e.toggle_outputs(cx);
    });
    engine.read_with(cx, |e, _| e.flush_session());
    let (kept, _) = store.load();
    assert_eq!(kept.routes.get(SCREEN), Some(&show.0));
    assert_eq!((kept.sound, kept.outputs_on), (Some(show.0.clone()), false));
    // The next launch starts where this one left off.
    let again = self::engine(cx, Catalog::Fixed(Vec::new(), |_| None), Some(Kept::new(dir.join("session.json"))));
    again.read_with(cx, |e, _| {
        assert_eq!(e.route(SCREEN), Some(&show));
        assert_eq!((e.sound_source.clone(), e.outputs_on), (Some(show.clone()), false));
    });
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn a_session_that_cannot_be_read_is_set_aside_and_the_engine_starts_from_the_defaults(cx: &mut TestAppContext) {
    let dir = folder("set-aside");
    let half = "{\n  \"routes\": {\n    \"display-1\": \"omt:HOST (Sh";
    std::fs::write(dir.join("session.json"), half).unwrap();
    let engine = engine(cx, Catalog::Fixed(Vec::new(), |_| None), Some(Kept::new(dir.join("session.json"))));
    let (empty, on, notice) = engine.read_with(cx, |e, _| (e.routes.is_empty(), e.outputs_on, e.session_notice.clone()));
    assert!(empty && on);
    let notice = notice.expect("a notice");
    assert!(notice.starts_with("The session kept from last time was not opened (") && notice.ends_with("; it is set aside as session.rejected.json"), "{notice}");
    // What is chosen now is kept, and the file set aside is as it was.
    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(SourceId::new(Kind::Omt, "HOST (Show)")), cx));
    engine.read_with(cx, |e, _| e.flush_session());
    assert_eq!(Kept::new(dir.join("session.json")).load().0.routes.get(SCREEN).map(String::as_str), Some("omt:HOST (Show)"));
    assert_eq!(std::fs::read_to_string(dir.join("session.rejected.json")).unwrap(), half);
    // It stays until it is dismissed.
    engine.update(cx, |e, cx| e.dismiss_session_notice(cx));
    assert_eq!(engine.read_with(cx, |e, _| e.session_notice.clone()), None);
    let _ = std::fs::remove_dir_all(dir);
}

/// The session kept from last time is read off the UI thread: here it is a
/// pipe whose writer takes half a second to come, as a sleeping disk might.
#[cfg(unix)]
#[gpui::test]
fn the_session_is_read_without_holding_up_the_ui_thread(cx: &mut TestAppContext) {
    let dir = folder("slow-session");
    let path = dir.join("session.json");
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    let (done, written) = std::sync::mpsc::channel();
    {
        let path = path.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = done.send(std::fs::write(&path, r#"{"version": 1, "routes": {"display-9": "omt:HOST (Show)"}, "outputs_on": false}"#).is_ok());
        });
    }
    let at = Instant::now();
    let engine = cx.new(|cx| Engine::new(Catalog::Fixed(Vec::new(), |_| None), Some(Kept::new(path.clone())), cx));
    assert!(at.elapsed() < Duration::from_millis(250), "made before the session was read ({:?})", at.elapsed());
    assert!(engine.read_with(cx, |e, _| e.loading()));
    // The read runs here, on the test's thread, and waits for the writer.
    cx.run_until_parked();
    // Bounded: a writer with no reader would wait for ever.
    assert_eq!(written.recv_timeout(Duration::from_secs(5)), Ok(true), "the session was read");
    let (routes, on, loading) = engine.read_with(cx, |e, _| (e.routes.clone(), e.outputs_on, e.loading()));
    assert_eq!(routes.get("display-9").map(|s| s.0.as_str()), Some("omt:HOST (Show)"), "then applied");
    assert!(!on && !loading);
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn what_is_chosen_while_the_session_is_read_wins_over_it(cx: &mut TestAppContext) {
    let dir = folder("touched");
    let store = Kept::new(dir.join("session.json"));
    std::fs::write(store.path(), r#"{"version": 1, "routes": {"display-9": "omt:HOST (Old)"}}"#).unwrap();
    // Made and changed in one go, before the background read has run.
    let engine = cx.new(|cx| {
        let mut e = Engine::new(Catalog::Fixed(Vec::new(), |_| None), Some(Kept::new(dir.join("session.json"))), cx);
        e.set_route(SCREEN, Some(SourceId::new(Kind::Omt, "HOST (New)")), cx);
        e
    });
    cx.run_until_parked();
    engine.read_with(cx, |e, _| {
        assert_eq!(e.route(SCREEN).map(|s| s.0.as_str()), Some("omt:HOST (New)"));
        assert_eq!(e.route("display-9"), None);
        e.flush_session();
    });
    assert_eq!(store.load().0.routes.get(SCREEN).map(String::as_str), Some("omt:HOST (New)"), "and written");
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn a_show_that_cannot_be_read_gives_a_notice_and_changes_nothing(cx: &mut TestAppContext) {
    let engine = engine(cx, Catalog::Fixed(Vec::new(), |_| None), None);
    let missing = std::env::temp_dir().join(format!("airsplice-display-nosuch-{}.airsplice", std::process::id()));
    engine.update(cx, |e, cx| e.open_show_at(&missing, cx));
    cx.run_until_parked();
    let (notice, file) = engine.read_with(cx, |e, _| (e.notice.clone(), e.file.clone()));
    assert!(notice.is_some_and(|n| n.starts_with("Not opened: ")));
    assert_eq!(file, None);
}

/// A show file open in the engine, with one change made and not yet saved.
fn edited_show(cx: &mut TestAppContext, name: &str) -> (std::path::PathBuf, Entity<Engine>) {
    let dir = folder(name);
    let path = dir.join("Gig.airsplice");
    std::fs::write(&path, "version: 1\ndisplay:\n  version: 1\n  monitors:\n  - display: Main display\n    id: SOMEWHERE-ELSE\n    source: omt:HOST (Show)\n").unwrap();
    let engine = engine(cx, Catalog::Fixed(Vec::new(), |_| None), None);
    engine.update(cx, |e, cx| e.open_show_at(&path, cx));
    cx.run_until_parked();
    assert_eq!(engine.read_with(cx, |e, _| e.route(SCREEN).cloned()), Some(SourceId::new(Kind::Omt, "HOST (Show)")), "found by how it is listed");
    assert!(!engine.read_with(cx, |e, _| e.edited(&connected())), "as opened");
    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(SourceId::new(Kind::Omt, "HOST (Graphics)")), cx));
    (path, engine)
}

/// Let the saves waiting for the lock take it and finish, within 5 s of
/// the test clock and 5 s of real time.
fn settle(engine: &Entity<Engine>, cx: &mut TestAppContext) {
    let deadline = Instant::now() + Duration::from_secs(5);
    for _ in 0..50 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        if !engine.read_with(cx, |e, _| e.saving()) || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!engine.read_with(cx, |e, _| e.saving()), "the saves finished");
}

fn save(engine: &Entity<Engine>, path: &std::path::Path, cx: &mut TestAppContext) {
    engine.update(cx, |e, cx| e.save_show_to(path, &connected(), cx));
}

#[gpui::test]
fn a_save_waiting_on_another_tool_gives_up_with_a_notice_and_never_blocks(cx: &mut TestAppContext) {
    let (path, engine) = edited_show(cx, "save-busy");
    let before = std::fs::read_to_string(&path).unwrap();
    // Another tool is saving this show.
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    save(&engine, &path, cx);
    cx.run_until_parked();
    assert!(engine.read_with(cx, |e, _| e.saving()), "waiting for the lock");
    // The engine keeps running meanwhile.
    for _ in 0..3 {
        engine.update(cx, |e, cx| e.tick(cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
    }
    assert!(engine.read_with(cx, |e, _| e.saving() && e.notice.is_none()), "still within the 5 s");
    assert!(engine.read_with(cx, |e, _| e.edited(&connected())));
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(!engine.read_with(cx, |e, _| e.saving()));
    let notice = engine.read_with(cx, |e, _| e.notice.clone()).expect("a notice");
    assert!(notice.starts_with("Not saved: Gig.airsplice: another Airsplice tool is saving this show"), "{notice}");
    assert!(engine.read_with(cx, |e, _| e.edited(&connected())), "still edited");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "nothing was written");
    // Once the other tool is done, saving works.
    drop(held);
    save(&engine, &path, cx);
    settle(&engine, cx);
    assert!(!engine.read_with(cx, |e, _| e.edited(&connected())));
    assert_eq!(engine.read_with(cx, |e, _| e.notice.clone()), None);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn an_edit_while_a_save_is_pending_stays_edited_and_saves_run_in_order(cx: &mut TestAppContext) {
    let (path, engine) = edited_show(cx, "save-pending");
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    save(&engine, &path, cx);
    cx.run_until_parked();
    // Changed again, and saved again, while the first is waiting.
    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(SourceId::new(Kind::Omt, "HOST (Other)")), cx));
    save(&engine, &path, cx);
    cx.run_until_parked();
    drop(held);
    settle(&engine, cx);
    assert!(!engine.read_with(cx, |e, _| e.edited(&connected())), "the later save kept the later change");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("source: omt:HOST (Other)"), "the later save is the one in the file:\n{text}");

    // An edit made after a save started, before it finished, stays edited.
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    save(&engine, &path, cx);
    cx.run_until_parked();
    engine.update(cx, |e, cx| e.set_route(SCREEN, Some(SourceId::new(Kind::Omt, "HOST (Third)")), cx));
    drop(held);
    settle(&engine, cx);
    assert!(engine.read_with(cx, |e, _| e.edited(&connected())), "the edit was not in what was written");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
