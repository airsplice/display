//! The window's tests, through the real view on GPUI's test platform, with
//! a real OMT sender on a test port as the source.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{TestAppContext, VisualTestContext};

use super::station::{self, Station, ToggleOutputs};
use crate::session::Kept;
use crate::source::{Catalog, Feed, Kind, Listing, SourceId};

/// The test sender's port, for the catalog's `open` (a plain fn).
static PORT: OnceLock<u16> = OnceLock::new();

fn open(id: &SourceId) -> Option<Feed> {
    let port = *PORT.get()?;
    let source = airsplice_omt::Source { name: id.name().into(), addrs: vec!["127.0.0.1".parse().unwrap()], port };
    Some(crate::source::omt::open(&source, false))
}

fn click(vcx: &mut VisualTestContext, what: &'static str) {
    vcx.run_until_parked();
    let at = vcx.debug_bounds(what).unwrap_or_else(|| panic!("no {what}")).center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn tick_until(view: &gpui::Entity<Station>, vcx: &mut VisualTestContext, what: &str, done: impl Fn(&Station, &gpui::App) -> bool, mut also: impl FnMut()) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !view.read_with(vcx, |s, cx| done(s, cx)) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        also();
        view.update_in(vcx, |s, window, cx| s.tick(window, cx));
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn a_display_shows_the_source_chosen_for_it(cx: &mut TestAppContext) {
    cx.update(station::bind_keys);
    let mut sender = airsplice_omt::Sender::start("Show", 46700..=46800, false).unwrap();
    PORT.set(sender.port()).ok();
    let id = SourceId::new(Kind::Omt, "TEST (Show)");
    let catalog = Catalog::Fixed(vec![Listing { id: id.clone(), kind: Kind::Omt, label: "TEST (Show)".into() }], open);
    let dir = std::env::temp_dir().join(format!("airsplice-display-test-{}", std::process::id()));
    let store = Kept::new(dir.join("session.json"));
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, Some(Kept::new(dir.join("session.json"))), window, cx));
    tick_until(&view, vcx, "the source listed", |s, cx| !s.engine.read(cx).listings.is_empty(), || {});
    assert!(vcx.debug_bounds("source 0").is_some(), "in the sources list");

    // Pick it for the display.
    click(vcx, "display 0");
    assert!(vcx.debug_bounds("route-menu").is_some(), "the menu opens");
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(id.clone()), cx));
    view.read_with(vcx, |s, cx| s.engine.read(cx).flush_session());
    assert_eq!(store.load().0.routes.get(&display), Some(&id.0), "remembered");

    // Its picture arrives and goes to an output window on that display.
    let red = [0u8, 0, 255, 255].repeat(64 * 36);
    tick_until(&view, vcx, "the picture", |s, cx| s.image_for(&display, cx).is_some(), || sender.picture(airsplice_omt::Image::opaque(64, 36, &red), 30.0, Instant::now()));
    tick_until(&view, vcx, "the output window", |s, _| !s.outputs.is_empty(), || {});
    let output = view.read_with(vcx, |s, _| s.outputs[0].1);
    vcx.run_until_parked();
    // The window looks for its picture itself (at the display's refresh, or
    // when none comes, on its own timer), not on the station's tick.
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    let shown = output.read_with(vcx, |o, _| o.shown().cloned()).unwrap();
    assert!(shown.is_some(), "the output shows the picture");
    assert_eq!(shown.unwrap().size().0, 64);

    // Outputs off closes it; the route stays.
    view.update_in(vcx, |s, window, cx| s.toggle_outputs(&ToggleOutputs, window, cx));
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, cx| s.outputs.is_empty() && s.engine.read(cx).route(&display).is_some()));
    view.read_with(vcx, |s, cx| s.engine.read(cx).flush_session());
    assert!(!store.load().0.outputs_on);

    // None: the feed closes.
    view.update_in(vcx, |s, _, cx| s.set_route(&display, None, cx));
    tick_until(&view, vcx, "the feed closed", |s, cx| s.engine.read(cx).feeds.is_empty(), || {});
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn a_source_not_found_keeps_its_route(cx: &mut TestAppContext) {
    cx.update(station::bind_keys);
    let gone = SourceId::new(Kind::Omt, "OTHER (Gone)");
    let catalog = Catalog::Fixed(Vec::new(), |_| None);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(gone.clone()), cx));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, cx| s.engine.read(cx).feeds.is_empty() && s.engine.read(cx).route(&display) == Some(&gone)));
    assert_eq!(view.read_with(vcx, |s, cx| s.engine.read(cx).label(&gone)), "OTHER (Gone)");
    // The menu still offers it, marked.
    click(vcx, "display 0");
    assert!(vcx.debug_bounds("route-menu").is_some());
}

#[gpui::test]
fn a_show_file_routes_the_monitors_and_saves_beside_other_tools(cx: &mut TestAppContext) {
    cx.update(station::bind_keys);
    let dir = std::env::temp_dir().join(format!("airsplice-display-showfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Gig.airsplice");
    // A whole show: another tool's section, and this one's, written on
    // another computer (its monitor's id is not this one's).
    std::fs::write(&path, "version: 1\ngraphics:\n  version: 1\n  width: 1920\ndisplay:\n  version: 1\n  outputs_on: false\n  sound: omt:HOST (Show)\n  monitors:\n  - display: Main display\n    id: SOMEWHERE-ELSE\n    source: omt:HOST (Show)\n  - display: Display 9\n    id: NOT-HERE\n    source: omt:HOST (Other)\n").unwrap();
    let catalog = Catalog::Fixed(Vec::new(), open);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, Some(Kept::new(dir.join("session.json"))), window, cx));
    vcx.run_until_parked();
    view.update_in(vcx, |s, window, cx| s.open_show_at(&path, window, cx));
    vcx.run_until_parked();
    let main = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    let (routes, sound, on, notice) = view.read_with(vcx, |s, cx| (s.engine.read(cx).routes.clone(), s.engine.read(cx).sound_source.clone(), s.engine.read(cx).outputs_on, s.engine.read(cx).notice.clone()));
    assert_eq!(routes.get(&main).map(|s| s.0.as_str()), Some("omt:HOST (Show)"), "found by how it is listed");
    assert_eq!((sound.map(|s| s.0), on), (Some("omt:HOST (Show)".into()), false));
    assert_eq!(notice.as_deref(), Some("1 monitor in the show is not connected"));
    assert!(vcx.debug_bounds("show-name").is_some(), "the show's name in the title bar");
    assert!(!view.update_in(vcx, |s, window, cx| s.edited(window, cx)), "as opened");
    // A change, then Save.
    view.update_in(vcx, |s, _, cx| s.set_route(&main, Some(SourceId::new(Kind::Omt, "HOST (Graphics)")), cx));
    assert!(view.update_in(vcx, |s, window, cx| s.edited(window, cx)));
    vcx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" });
    vcx.run_until_parked();
    assert!(!view.update_in(vcx, |s, window, cx| s.edited(window, cx)), "saved");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("graphics:\n  version: 1\n  width: 1920\n"), "the other tool's section stays:\n{text}");
    assert!(text.contains(&format!("  - display: Main display\n    id: {main}\n    source: omt:HOST (Graphics)\n")), "this computer's monitor, as listed and by id:\n{text}");
    assert!(text.contains("  - display: Display 9\n    id: NOT-HERE\n    source: omt:HOST (Other)\n"), "a monitor not connected here is kept:\n{text}");
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn a_show_that_cannot_be_read_gives_a_notice_and_changes_nothing(cx: &mut TestAppContext) {
    let catalog = Catalog::Fixed(Vec::new(), open);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    vcx.run_until_parked();
    let missing = std::env::temp_dir().join(format!("airsplice-display-nosuch-{}.airsplice", std::process::id()));
    view.update_in(vcx, |s, window, cx| s.open_show_at(&missing, window, cx));
    vcx.run_until_parked();
    let (notice, file) = view.read_with(vcx, |s, cx| (s.engine.read(cx).notice.clone(), s.engine.read(cx).file.clone()));
    assert!(notice.is_some_and(|n| n.starts_with("Not opened: ")));
    assert_eq!(file, None);
}

#[gpui::test]
fn a_session_that_cannot_be_read_is_set_aside_and_said_on_screen(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("airsplice-display-set-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let half = "{\n  \"routes\": {\n    \"display-1\": \"omt:HOST (Sh";
    std::fs::write(dir.join("session.json"), half).unwrap();
    let catalog = Catalog::Fixed(Vec::new(), open);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, Some(Kept::new(dir.join("session.json"))), window, cx));
    vcx.run_until_parked();
    // It starts from the defaults, and says what became of the file.
    let (routes, on, notice) = view.read_with(vcx, |s, cx| (s.engine.read(cx).routes.clone(), s.engine.read(cx).outputs_on, s.engine.read(cx).session_notice.clone()));
    assert!(routes.is_empty() && on);
    let notice = notice.expect("a notice");
    assert!(notice.starts_with("The session kept from last time was not opened (") && notice.ends_with("; it is set aside as session.rejected.json"), "{notice}");
    assert!(vcx.debug_bounds("session-notice").is_some(), "on screen");
    // What is chosen now is kept, and the file set aside is as it was.
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(SourceId::new(Kind::Omt, "HOST (Show)")), cx));
    view.read_with(vcx, |s, cx| s.engine.read(cx).flush_session());
    assert_eq!(Kept::new(dir.join("session.json")).load().0.routes.get(&display).map(String::as_str), Some("omt:HOST (Show)"));
    assert_eq!(std::fs::read_to_string(dir.join("session.rejected.json")).unwrap(), half);
    // It stays until it is clicked.
    assert!(vcx.debug_bounds("session-notice").is_some());
    click(vcx, "session-notice");
    assert_eq!(view.read_with(vcx, |s, cx| s.engine.read(cx).session_notice.clone()), None);
    let _ = std::fs::remove_dir_all(dir);
}

/// A show file open in a window, with one change made and not yet saved.
fn edited_show<'a>(cx: &'a mut TestAppContext, name: &str) -> (std::path::PathBuf, gpui::Entity<Station>, &'a mut VisualTestContext, String) {
    cx.update(station::bind_keys);
    let dir = std::env::temp_dir().join(format!("airsplice-display-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Gig.airsplice");
    std::fs::write(&path, "version: 1\ndisplay:\n  version: 1\n  monitors:\n  - display: Main display\n    id: SOMEWHERE-ELSE\n    source: omt:HOST (Show)\n").unwrap();
    let catalog = Catalog::Fixed(Vec::new(), open);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    vcx.run_until_parked();
    view.update_in(vcx, |s, window, cx| s.open_show_at(&path, window, cx));
    vcx.run_until_parked();
    let main = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&main, Some(SourceId::new(Kind::Omt, "HOST (Graphics)")), cx));
    (path, view, vcx, main)
}

#[gpui::test]
fn a_save_waiting_on_another_tool_gives_up_with_a_notice_and_never_blocks_the_window(cx: &mut TestAppContext) {
    let (path, view, vcx, _) = edited_show(cx, "save-busy");
    let before = std::fs::read_to_string(&path).unwrap();
    // Another tool is saving this show.
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    view.update_in(vcx, |s, window, cx| s.save_show(&station::SaveShow, window, cx));
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, cx| s.engine.read(cx).saving()), "waiting for the lock");
    // The window keeps running meanwhile.
    for _ in 0..3 {
        view.update_in(vcx, |s, window, cx| s.tick(window, cx));
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(1));
    }
    assert!(view.read_with(vcx, |s, cx| s.engine.read(cx).saving() && s.engine.read(cx).notice.is_none()), "still within the 5 s");
    assert!(view.update_in(vcx, |s, window, cx| s.edited(window, cx)));
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    assert!(!view.read_with(vcx, |s, cx| s.engine.read(cx).saving()));
    let notice = view.read_with(vcx, |s, cx| s.engine.read(cx).notice.clone()).expect("a notice");
    assert!(notice.starts_with("Not saved: Gig.airsplice: another Airsplice tool is saving this show"), "{notice}");
    assert!(view.update_in(vcx, |s, window, cx| s.edited(window, cx)), "still edited");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "nothing was written");
    // Once the other tool is done, saving works.
    drop(held);
    view.update_in(vcx, |s, window, cx| s.save_show(&station::SaveShow, window, cx));
    vcx.run_until_parked();
    assert!(!view.update_in(vcx, |s, window, cx| s.edited(window, cx)));
    assert_eq!(view.read_with(vcx, |s, cx| s.engine.read(cx).notice.clone()), None);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn an_edit_while_a_save_is_pending_stays_edited_and_saves_run_in_order(cx: &mut TestAppContext) {
    let (path, view, vcx, main) = edited_show(cx, "save-pending");
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    view.update_in(vcx, |s, window, cx| s.save_show(&station::SaveShow, window, cx));
    vcx.run_until_parked();
    // Changed again, and saved again, while the first is waiting.
    view.update_in(vcx, |s, _, cx| s.set_route(&main, Some(SourceId::new(Kind::Omt, "HOST (Other)")), cx));
    view.update_in(vcx, |s, window, cx| s.save_show(&station::SaveShow, window, cx));
    vcx.run_until_parked();
    drop(held);
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    assert!(!view.read_with(vcx, |s, cx| s.engine.read(cx).saving()));
    assert!(!view.update_in(vcx, |s, window, cx| s.edited(window, cx)), "the later save kept the later change");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("source: omt:HOST (Other)"), "the later save is the one in the file:\n{text}");

    // An edit made after a save started, before it finished, stays edited.
    let held = airsplice_file::Lock::take_within(&path, Duration::from_secs(1)).unwrap();
    view.update_in(vcx, |s, window, cx| s.save_show(&station::SaveShow, window, cx));
    vcx.run_until_parked();
    view.update_in(vcx, |s, _, cx| s.set_route(&main, Some(SourceId::new(Kind::Omt, "HOST (Third)")), cx));
    drop(held);
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    assert!(view.update_in(vcx, |s, window, cx| s.edited(window, cx)), "the edit was not in what was written");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// What the fixed catalog's `open` hands out below: the feed's shared slot,
/// and a switch that lets a stuck receiver finish stopping.
static SLOT: std::sync::Mutex<Option<std::sync::Arc<crate::source::Shared>>> = std::sync::Mutex::new(None);
static RELEASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The tests using the statics above take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A receiver that, like one inside a 2 s connect, takes a while to stop.
struct Stuck;
impl Drop for Stuck {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        while !RELEASE.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        STOPPED.store(true, Ordering::Release);
    }
}

fn open_stuck(_: &SourceId) -> Option<Feed> {
    let shared = std::sync::Arc::new(crate::source::Shared::default());
    *SLOT.lock().unwrap() = Some(shared.clone());
    Some(Feed::new(shared, Box::new(Stuck)))
}

fn slot() -> std::sync::Arc<crate::source::Shared> {
    SLOT.lock().unwrap().clone().expect("the feed was opened")
}

#[gpui::test]
fn a_picture_reaches_the_window_uncopied_and_old_pictures_are_released(cx: &mut TestAppContext) {
    use std::sync::Weak;
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    cx.update(station::bind_keys);
    RELEASE.store(true, std::sync::atomic::Ordering::Release);
    let id = SourceId::new(Kind::Omt, "TEST (Pictures)");
    let catalog = Catalog::Fixed(vec![Listing { id: id.clone(), kind: Kind::Omt, label: "TEST (Pictures)".into() }], open_stuck);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(id.clone()), cx));
    tick_until(&view, vcx, "the feed and its output window", |s, cx| !s.engine.read(cx).feeds.is_empty() && !s.outputs.is_empty(), || {});
    let output = view.read_with(vcx, |s, _| s.outputs[0].1);

    // The receiving thread's buffer is the very buffer the window shows.
    // (Alpha 9: a picture with a key stays an image on every platform.)
    let pixels = vec![9u8; 64 * 36 * 4];
    let at = pixels.as_ptr();
    slot().picture(64, 36, pixels);
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    let on_screen = output.read_with(vcx, |o, _| o.shown().and_then(|p| p.image().cloned())).unwrap().expect("the output shows it as an image");
    assert_eq!(on_screen.as_bytes(0).unwrap().as_ptr(), at, "the output window draws the receiver's buffer");
    let preview = view.read_with(vcx, |s, cx| s.image_for(&display, cx)).expect("the preview has it");
    assert!(std::sync::Arc::ptr_eq(preview.image().unwrap(), &on_screen), "preview and output share one image");
    let first: Weak<_> = std::sync::Arc::downgrade(&on_screen);
    drop((on_screen, preview));

    // A newer picture replaces it everywhere, and the old one is freed.
    // (The controls' preview takes a new picture at most every 100 ms.)
    std::thread::sleep(Duration::from_millis(120));
    slot().picture(64, 36, vec![3u8; 64 * 36 * 4]);
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    assert!(first.upgrade().is_none(), "nothing keeps the old picture");

    // With nothing new, the window is not asked to draw again.
    let drawn = view.read_with(vcx, |s, cx| s.engine.read(cx).newest_for(&display)).unwrap();
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    assert!(output.read_with(vcx, |o, _| o.shown().cloned()).unwrap().unwrap().ptr_eq(&drawn));

    // No route: the pictures are all let go.
    let second = std::sync::Arc::downgrade(drawn.image().unwrap());
    drop(drawn);
    view.update_in(vcx, |s, _, cx| s.set_route(&display, None, cx));
    tick_until(&view, vcx, "the feed closed", |s, cx| s.engine.read(cx).feeds.is_empty() && s.images.is_empty(), || {});
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    // The feed (and its slot) go with the last of these.
    *SLOT.lock().unwrap() = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while second.upgrade().is_some() {
        assert!(Instant::now() < deadline, "the last picture was kept");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn closing_a_feed_stuck_connecting_does_not_freeze_the_window(cx: &mut TestAppContext) {
    use std::sync::atomic::Ordering;
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    cx.update(station::bind_keys);
    RELEASE.store(false, Ordering::Release);
    STOPPED.store(false, Ordering::Release);
    let id = SourceId::new(Kind::Omt, "TEST (Stuck)");
    let catalog = Catalog::Fixed(vec![Listing { id: id.clone(), kind: Kind::Omt, label: "TEST (Stuck)".into() }], open_stuck);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(id.clone()), cx));
    tick_until(&view, vcx, "the feed", |s, cx| !s.engine.read(cx).feeds.is_empty(), || {});
    // Taking the route away drops the feed.
    let at = Instant::now();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, None, cx));
    tick_until(&view, vcx, "the feed closed", |s, cx| s.engine.read(cx).feeds.is_empty(), || {});
    assert!(at.elapsed() < Duration::from_secs(2), "the window went on while the receiver was still stopping");
    assert!(!STOPPED.load(Ordering::Acquire), "the receiver is still stuck");
    RELEASE.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !STOPPED.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "the receiver was never stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// On Linux an opaque picture reaches the output window as planes for the
/// GPU, the same picture the preview has, and a picture with a key that
/// follows it is drawn as an image.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
fn an_opaque_picture_reaches_the_window_as_planes_and_one_with_a_key_as_an_image(cx: &mut TestAppContext) {
    use crate::source::Picture;
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    cx.update(station::bind_keys);
    RELEASE.store(true, std::sync::atomic::Ordering::Release);
    let id = SourceId::new(Kind::Omt, "TEST (Planes)");
    let catalog = Catalog::Fixed(vec![Listing { id: id.clone(), kind: Kind::Omt, label: "TEST (Planes)".into() }], open_stuck);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    let display = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].uuid.clone();
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(id.clone()), cx));
    tick_until(&view, vcx, "the feed and its output window", |s, cx| !s.engine.read(cx).feeds.is_empty() && !s.outputs.is_empty(), || {});
    let output = view.read_with(vcx, |s, _| s.outputs[0].1);

    slot().picture(64, 36, [10u8, 200, 40, 255].repeat(64 * 36));
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    let on_screen = output.read_with(vcx, |o, _| o.shown().cloned()).unwrap().expect("the output shows it");
    assert!(matches!(on_screen, Picture::Yuv(_)), "drawn from planes");
    assert_eq!(on_screen.size(), (64, 36));
    let preview = view.read_with(vcx, |s, cx| s.image_for(&display, cx)).expect("the preview has it");
    assert!(preview.ptr_eq(&on_screen), "preview and output share one picture");

    std::thread::sleep(Duration::from_millis(120));
    slot().picture(64, 36, [10u8, 200, 40, 128].repeat(64 * 36));
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    let on_screen = output.read_with(vcx, |o, _| o.shown().cloned()).unwrap().expect("the output shows it");
    assert!(on_screen.image().is_some(), "a picture with a key keeps its alpha as an image");
    view.update_in(vcx, |s, _, cx| s.set_route(&display, None, cx));
    tick_until(&view, vcx, "the feed closed", |s, cx| s.engine.read(cx).feeds.is_empty(), || {});
}

fn slow_broken_device(_: Option<&str>) -> anyhow::Result<(Box<dyn std::any::Any>, crate::sound::Input)> {
    std::thread::sleep(Duration::from_millis(600));
    Err(anyhow::anyhow!("no audio output"))
}

#[gpui::test]
fn a_sound_device_slow_to_open_does_not_hold_up_the_window(cx: &mut TestAppContext) {
    let id = SourceId::new(Kind::Omt, "TEST (Sound)");
    let catalog = Catalog::Fixed(vec![Listing { id: id.clone(), kind: Kind::Omt, label: "TEST (Sound)".into() }], |_| None);
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, None, window, cx));
    view.update_in(vcx, |s, _, cx| s.engine.update(cx, |e, _| e.enable_sound_with(slow_broken_device)));
    let at = Instant::now();
    view.update_in(vcx, |s, _, cx| s.set_sound(Some(id.clone()), cx));
    assert!(at.elapsed() < Duration::from_millis(300), "the device is opened on a thread of its own");
    // How it went reaches the window at a later tick.
    tick_until(&view, vcx, "the device to fail", |s, cx| s.engine.read(cx).sound_error.is_some(), || {});
    assert_eq!(view.read_with(vcx, |s, cx| s.engine.read(cx).sound_error.clone()).as_deref(), Some("no audio output"));
}

/// The session kept from last time is read off the UI thread: here it is a
/// pipe whose writer takes half a second to come, as a sleeping disk might.
#[cfg(unix)]
#[gpui::test]
fn the_session_is_read_without_holding_up_the_window(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("airsplice-display-slow-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.json");
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    let writer = {
        let path = path.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            std::fs::write(&path, r#"{"version": 1, "routes": {"display-9": "omt:HOST (Show)"}, "outputs_on": false}"#).unwrap();
        })
    };
    let catalog = Catalog::Fixed(Vec::new(), open);
    let built = std::cell::Cell::new(Duration::ZERO);
    let (view, vcx) = cx.add_window_view(|window, cx| {
        let at = Instant::now();
        let station = Station::new(catalog, Some(Kept::new(path.clone())), window, cx);
        built.set(at.elapsed());
        station
    });
    assert!(built.get() < Duration::from_millis(250), "the window opened before the session was read ({:?})", built.get());
    writer.join().unwrap();
    vcx.run_until_parked();
    let (routes, on) = view.read_with(vcx, |s, cx| (s.engine.read(cx).routes.clone(), s.engine.read(cx).outputs_on));
    assert_eq!(routes.get("display-9").map(|s| s.0.as_str()), Some("omt:HOST (Show)"), "then applied");
    assert!(!on);
    let _ = std::fs::remove_dir_all(dir);
}
