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
    let shown = shown.unwrap();
    assert_eq!(shown.size().0, 64);
    // On Linux the receiver's planes reach the window as they were decoded.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    assert!(matches!(shown, crate::source::Picture::Yuv(_)), "an opaque OMT picture is drawn from planes");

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
fn a_display_is_adjusted_from_its_card_and_the_output_follows(cx: &mut TestAppContext) {
    use crate::adjust::{Adjust, Fit};
    cx.update(station::bind_keys);
    let id = SourceId::new(Kind::Omt, "OTHER (Gone)");
    let catalog = Catalog::Fixed(Vec::new(), |_| None);
    let dir = std::env::temp_dir().join(format!("airsplice-display-adjust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Kept::new(dir.join("session.json"));
    let (view, vcx) = cx.add_window_view(|window, cx| Station::new(catalog, Some(Kept::new(dir.join("session.json"))), window, cx));
    tick_until(&view, vcx, "the session read", |s, cx| !s.engine.read(cx).loading(), || {});
    let screen = view.update_in(vcx, |s, window, cx| s.screens(window, cx))[0].clone();
    let display = screen.uuid.clone();
    let adjust = |vcx: &mut VisualTestContext| view.read_with(vcx, |s, cx| s.adjust(&display, cx));
    assert!(vcx.debug_bounds("adjustment").is_none() && adjust(vcx).is_default());

    // The card's button opens the adjustment; each choice is made there.
    click(vcx, "adjust 0");
    assert!(vcx.debug_bounds("adjustment").is_some());
    click(vcx, "fit Fill");
    click(vcx, "mirror");
    click(vcx, "zoom-more");
    click(vcx, "zoom-more");
    click(vcx, "height-less");
    click(vcx, "x-more");
    let now = adjust(vcx);
    assert_eq!((now.fit, now.rotate.degrees(), now.mirror, now.flip), (Fit::Fill, 0, true, false));
    assert_eq!((now.zoom, now.width, now.height, now.x, now.y), (1.02, 1.0, 0.99, 0.005, 0.0));

    // A corner dragged in the preview is pulled by as much of the display
    // as the pointer moved of the preview.
    let preview = view.read_with(vcx, |s, _| s.preview.get()).expect("the preview is laid out");
    let handle = vcx.debug_bounds("corner 2").expect("a handle on each corner").center();
    vcx.simulate_mouse_down(handle, gpui::MouseButton::Left, gpui::Modifiers::none());
    let to = handle + gpui::point(preview.size.width * -0.25, preview.size.height * -0.1);
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    let pulled = adjust(vcx).corners[2];
    assert!((pulled[0] + 0.25).abs() < 0.01 && (pulled[1] + 0.1).abs() < 0.01, "{pulled:?}");
    assert!(view.read_with(vcx, |s, _| s.chosen == [false, false, true, false] && s.held.is_none()), "let go, it stays chosen");
    let moved = vcx.debug_bounds("corner 2").unwrap().center();
    assert!(f32::from(moved.x - to.x).abs() < 1.5 && f32::from(moved.y - to.y).abs() < 1.5, "the handle is where it was let go");

    // The arrow keys move the chosen corner a little, and further with Shift.
    vcx.simulate_keystrokes("right down down shift-left");
    let nudged = adjust(vcx).corners[2];
    assert!((nudged[0] - (pulled[0] + 0.001 - 0.01)).abs() < 1e-5 && (nudged[1] - (pulled[1] + 0.002)).abs() < 1e-5, "{nudged:?}");

    // A press a little off a handle still takes the corner, not the
    // picture under it.
    let (near, was) = (vcx.debug_bounds("corner 1").unwrap().center() + gpui::point(gpui::px(-13.), gpui::px(13.)), adjust(vcx));
    vcx.simulate_mouse_down(near, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.simulate_mouse_up(near, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, _| s.chosen == [false, true, false, false]) && adjust(vcx) == was);
    let back = vcx.debug_bounds("corner 2").unwrap().center();
    vcx.simulate_mouse_down(back, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.simulate_mouse_up(back, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();

    // Shift-click adds a corner to those chosen: the keys, and a drag of
    // either, then move them together. Shift-click again lets it go.
    let (other, before) = (vcx.debug_bounds("corner 0").unwrap().center(), adjust(vcx).corners);
    vcx.simulate_mouse_down(other, gpui::MouseButton::Left, gpui::Modifiers::shift());
    vcx.simulate_mouse_up(other, gpui::MouseButton::Left, gpui::Modifiers::shift());
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, _| s.chosen == [true, false, true, false]));
    assert_eq!(adjust(vcx).corners, before, "choosing a corner does not move it");
    vcx.simulate_keystrokes("shift-down");
    let both = adjust(vcx).corners;
    assert!((both[0][1] - 0.01).abs() < 1e-5 && (both[2][1] - (before[2][1] + 0.01)).abs() < 1e-5 && both[1] == before[1], "{both:?}");
    let from = vcx.debug_bounds("corner 0").unwrap().center();
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
    let to = from + gpui::point(preview.size.width * 0.05, gpui::px(0.));
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    let dragged = adjust(vcx).corners;
    assert!((dragged[0][0] - 0.05).abs() < 0.01 && (dragged[2][0] - both[2][0] - dragged[0][0]).abs() < 1e-4 && dragged[3] == both[3], "{dragged:?}");
    assert!(view.read_with(vcx, |s, _| s.chosen == [true, false, true, false]), "a drag of one chosen keeps the others chosen");

    let other = vcx.debug_bounds("corner 0").unwrap().center();
    vcx.simulate_mouse_down(other, gpui::MouseButton::Left, gpui::Modifiers::shift());
    vcx.simulate_mouse_up(other, gpui::MouseButton::Left, gpui::Modifiers::shift());
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, _| s.chosen == [false, false, true, false]));

    // A value is typed in its box: Enter takes it, Tab takes it and moves
    // on, and Escape leaves the box as it was.
    // A corner dragged with Shift sizes the picture about its middle: as
    // far again from the middle is twice the size. Its box follows, the
    // corners stay as pulled, and it is not a click that chooses.
    let (was, middle, from) = (adjust(vcx), vcx.debug_bounds("preview").unwrap().center(), vcx.debug_bounds("corner 1").unwrap().center());
    let middle = middle + gpui::point(preview.size.width * was.x, preview.size.height * was.y);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::shift());
    let to = middle + gpui::point((from.x - middle.x) * 0.5, (from.y - middle.y) * 0.5);
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::shift());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::shift());
    vcx.run_until_parked();
    let now = adjust(vcx);
    assert_eq!((now.zoom, now.corners, now.x), (0.51, was.corners, was.x));
    assert_eq!(view.read_with(vcx, |s, cx| s.value_shown(station::Value::Zoom, &s.adjust(&display, cx)).0), "51%");
    assert!(view.read_with(vcx, |s, _| s.chosen == [false, false, true, false] && s.held.is_none()));
    click(vcx, "zoom-more");
    click(vcx, "zoom-value");
    assert_eq!(view.read_with(vcx, |s, _| s.typing.as_ref().map(|t| t.text.clone())), Some("52".into()));
    vcx.simulate_keystrokes("1 2 5 tab 8 0 % tab");
    assert_eq!((adjust(vcx).zoom, adjust(vcx).width), (1.25, 0.8));
    assert_eq!(view.read_with(vcx, |s, _| s.typing.as_ref().map(|t| t.value)), Some(station::Value::Height), "Tab moved on");
    // Not a number: refused, and kept in the box to put right.
    vcx.simulate_keystrokes("x enter");
    assert!(view.read_with(vcx, |s, _| s.typing.as_ref().is_some_and(|t| t.refused && t.text == "x")));
    assert_eq!(adjust(vcx).height, 0.99);
    vcx.simulate_keystrokes("backspace 9 9 9 enter");
    assert_eq!(adjust(vcx).height, 4.0, "held to the most it can be");
    click(vcx, "x-value");
    vcx.simulate_keystrokes("7 right escape");
    assert!(view.read_with(vcx, |s, _| s.typing.is_none() && s.chosen == [false, false, true, false] && s.adjusting.is_some()));
    assert_eq!((adjust(vcx).x, adjust(vcx).corners[2][0]), (0.005, dragged[2][0]), "Escape leaves it, and the arrows were the box's");
    // A press elsewhere takes what was typed.
    click(vcx, "y-value");
    vcx.simulate_keystrokes("- 1 , 5");
    click(vcx, "mirror");
    assert_eq!((adjust(vcx).y, adjust(vcx).mirror), (-0.015, false));
    click(vcx, "mirror");

    // The picture itself is dragged about in the preview.
    let (middle, was) = (vcx.debug_bounds("preview").unwrap().center(), adjust(vcx));
    vcx.simulate_mouse_down(middle, gpui::MouseButton::Left, gpui::Modifiers::none());
    let to = middle + gpui::point(preview.size.width * 0.1, preview.size.height * -0.2);
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    let now = adjust(vcx);
    assert!((now.x - was.x - 0.1).abs() < 0.01 && (now.y - was.y + 0.2).abs() < 0.01 && now.corners == was.corners, "{now:?}");
    assert!(view.read_with(vcx, |s, _| s.held.is_none() && s.chosen == [false, false, true, false]));

    // Turned on its side and filling the display, the picture's corners
    // are far outside it: their handles stay in reach, on the card.
    click(vcx, "rotate 90");
    assert_eq!(adjust(vcx).rotate.degrees(), 90);
    let card = vcx.debug_bounds("preview").unwrap();
    for corner in ["corner 0", "corner 1", "corner 2", "corner 3"] {
        let handle = vcx.debug_bounds(corner).unwrap().center();
        assert!((handle.x - card.center().x).abs() < gpui::px(170.) && (handle.y - card.center().y).abs() < gpui::px(95.), "{corner} at {handle:?}");
    }

    // It is remembered, and an output window on the display is placed so.
    view.read_with(vcx, |s, cx| s.engine.read(cx).flush_session());
    assert_eq!(store.load().0.adjust.get(&display), Some(&adjust(vcx)));
    view.update_in(vcx, |s, _, cx| s.set_route(&display, Some(id.clone()), cx));
    tick_until(&view, vcx, "the output window", |s, _| !s.outputs.is_empty(), || {});
    let output = view.read_with(vcx, |s, _| s.outputs[0].1);
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    assert_eq!(output.read_with(vcx, |o, _| o.placed().clone()).unwrap(), adjust(vcx));
    click(vcx, "flip");
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    assert!(output.read_with(vcx, |o, _| o.placed().flip).unwrap(), "a change reaches the output without a new picture");

    // The show carries it with the monitor.
    let show = view.update_in(vcx, |s, window, cx| s.show(window, cx));
    assert_eq!(show.monitors[0].adjust, adjust(vcx));

    // Square puts the corners back; Reset, everything.
    click(vcx, "corners-square");
    assert_eq!(adjust(vcx).corners, [[0.0; 2]; 4]);
    assert!(adjust(vcx).mirror);
    click(vcx, "adjust-reset");
    assert_eq!(adjust(vcx), Adjust::default());
    view.read_with(vcx, |s, cx| s.engine.read(cx).flush_session());
    assert!(store.load().0.adjust.is_empty(), "as it comes, nothing is kept for it");

    // Escape lets go of the corners, then closes the adjustment.
    vcx.simulate_keystrokes("escape");
    assert!(view.read_with(vcx, |s, _| s.chosen == [false; 4] && s.adjusting.is_some()));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(view.read_with(vcx, |s, _| s.adjusting.is_none()));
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

/// On Linux an opaque picture reaches the output window as planes for the
/// GPU, the same picture the preview has, and a picture with a key that
/// follows it is drawn as an image.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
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

    let planes = |a: Option<Vec<u8>>| airsplice_omt::vmx::Planes { width: 64, height: 36, y: vec![120; 64 * 36], cb: vec![90; 32 * 36], cr: vec![160; 32 * 36], a };
    slot().planes(planes(None));
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    let on_screen = output.read_with(vcx, |o, _| o.shown().cloned()).unwrap().expect("the output shows it");
    assert!(matches!(on_screen, Picture::Yuv(_)), "drawn from planes");
    assert_eq!(on_screen.size(), (64, 36));
    let preview = view.read_with(vcx, |s, cx| s.image_for(&display, cx)).expect("the preview has it");
    assert!(preview.ptr_eq(&on_screen), "preview and output share one picture");

    std::thread::sleep(Duration::from_millis(120));
    slot().planes(planes(Some(vec![128; 64 * 36])));
    vcx.executor().advance_clock(Duration::from_millis(100));
    view.update_in(vcx, |s, window, cx| s.tick(window, cx));
    vcx.run_until_parked();
    let on_screen = output.read_with(vcx, |o, _| o.shown().cloned()).unwrap().expect("the output shows it");
    assert!(on_screen.image().is_some(), "a picture with a key keeps its alpha as an image");
    view.update_in(vcx, |s, _, cx| s.set_route(&display, None, cx));
    tick_until(&view, vcx, "the feed closed", |s, cx| s.engine.read(cx).feeds.is_empty(), || {});
}
