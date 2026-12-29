//! The controls window's view and the composition root: it draws the
//! engine (`crate::engine`, the show's state and the work behind it) and
//! turns input into calls on it, and it keeps what only windows have: the
//! output windows on the displays, the controls' previews and the open
//! dropdown.
//!
//! A tick on the UI thread keeps it all in line: it ticks the engine, which
//! lists the sources again and opens a feed for each source in use (and
//! closes the rest); after a listing pass it tells the engine which
//! displays are connected and opens and closes output windows so every
//! connected display with a source has one; and it takes each feed's
//! newest picture for the previews. Output windows observe the engine
//! themselves.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, FocusHandle, KeyBinding, PathPromptOptions, Pixels, Point, Task, Window, WindowHandle, actions};

use super::output::{self, OutputView};
use super::picture;
use super::widgets::BoundsCell;
use crate::adjust::Adjust;
use crate::engine::{Connected, Engine};
use crate::session::Kept;
use crate::show::Show;
use crate::source::{Catalog, Picture, SourceId};

actions!(airsplice_display, [ToggleOutputs, Quit, CloseMenu, OpenShow, SaveShow, SaveShowAs, NudgeLeft, NudgeRight, NudgeUp, NudgeDown, NudgeLeftFar, NudgeRightFar, NudgeUpFar, NudgeDownFar]);

/// How far an arrow key moves the chosen corners, in displays: about two
/// pixels of a 1080-line display, and with Shift ten times that.
pub(crate) const NUDGE: f32 = 0.001;

/// A number of a display's adjustment, as its box in the panel has it: a
/// percentage, typed or stepped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Zoom,
    Width,
    Height,
    Across,
    Down,
    /// How far the chosen corners are pulled.
    CornerAcross,
    CornerDown,
}

impl Value {
    /// In the order Tab goes through them.
    pub const ALL: [Value; 7] = [Value::Zoom, Value::Width, Value::Height, Value::Across, Value::Down, Value::CornerAcross, Value::CornerDown];

    pub fn label(self) -> &'static str {
        match self {
            Value::Zoom => "Zoom",
            Value::Width => "Width",
            Value::Height => "Height",
            Value::Across => "Across",
            Value::Down => "Down",
            Value::CornerAcross => "Pull across",
            Value::CornerDown => "Pull down",
        }
    }

    pub fn of_corners(self) -> bool {
        matches!(self, Value::CornerAcross | Value::CornerDown)
    }

    /// How far a click on its buttons takes it.
    pub fn step(self) -> f32 {
        match self {
            Value::Zoom | Value::Width | Value::Height => 0.01,
            Value::Across | Value::Down => 0.005,
            Value::CornerAcross | Value::CornerDown => NUDGE,
        }
    }

    /// As a fraction. For the corners: of those `chosen`, and none where
    /// they differ or none is chosen.
    pub fn get(self, adjust: &Adjust, chosen: [bool; 4]) -> Option<f32> {
        let of_corners = |axis: usize| {
            let mut pulls = adjust.corners.iter().zip(chosen).filter(|(_, chosen)| *chosen).map(|(pull, _)| pull[axis]);
            let first = pulls.next()?;
            pulls.all(|pull| (pull - first).abs() < 5e-5).then_some(first)
        };
        match self {
            Value::Zoom => Some(adjust.zoom),
            Value::Width => Some(adjust.width),
            Value::Height => Some(adjust.height),
            Value::Across => Some(adjust.x),
            Value::Down => Some(adjust.y),
            Value::CornerAcross => of_corners(0),
            Value::CornerDown => of_corners(1),
        }
    }

    /// Set it to the fraction `to`; for the corners, on each one `chosen`.
    pub fn set(self, adjust: &mut Adjust, chosen: [bool; 4], to: f32) {
        let corners = |adjust: &mut Adjust, axis: usize| adjust.corners.iter_mut().zip(chosen).filter(|(_, chosen)| *chosen).for_each(|(pull, _)| pull[axis] = to);
        match self {
            Value::Zoom => adjust.zoom = to,
            Value::Width => adjust.width = to,
            Value::Height => adjust.height = to,
            Value::Across => adjust.x = to,
            Value::Down => adjust.y = to,
            Value::CornerAcross => corners(adjust, 0),
            Value::CornerDown => corners(adjust, 1),
        }
    }

    /// Step it `by` clicks; each chosen corner from where it is.
    pub fn stepped(self, adjust: &mut Adjust, chosen: [bool; 4], by: f32) {
        // Kept to a tenth of a step, so stepping does not gather error.
        let step = f64::from(self.step());
        let grains = (10.0 / step).round();
        let on = |v: f32| (((f64::from(v) + f64::from(by) * step) * grains).round() / grains) as f32;
        match self {
            Value::CornerAcross | Value::CornerDown => {
                let axis = usize::from(self == Value::CornerDown);
                adjust.corners.iter_mut().zip(chosen).filter(|(_, chosen)| *chosen).for_each(|(pull, _)| pull[axis] = on(pull[axis]));
            }
            _ => {
                if let Some(now) = self.get(adjust, chosen) {
                    self.set(adjust, chosen, on(now));
                }
            }
        }
    }

    /// A fraction as its box starts with when typed in: the percentage,
    /// with no more decimals than it needs.
    pub fn plain(fraction: f32) -> String {
        let text = format!("{:.2}", fraction * 100.0);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "-0" { "0".into() } else { text.into() }
    }

    /// As its box shows it; nothing for corners that differ.
    pub fn shown(self, adjust: &Adjust, chosen: [bool; 4]) -> String {
        self.get(adjust, chosen).map(|v| format!("{}%", Value::plain(v))).unwrap_or_default()
    }

    /// The fraction typed, as a percentage with or without its sign, a
    /// comma for the point allowed; none if it is not a number.
    pub fn typed(text: &str) -> Option<f32> {
        let text = text.trim().trim_end_matches('%').trim().replace(',', ".");
        text.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v / 100.0)
    }
}

/// What is being dragged in the open adjustment's preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub by: By,
    /// Where the pointer took hold, and the adjustment as it was then.
    pub from: Point<Pixels>,
    pub start: Adjust,
    /// The pointer has gone further than a click's worth since.
    pub moved: bool,
}

/// What a drag in the preview does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// Moves the corners chosen.
    Corners,
    /// Moves the picture.
    Picture,
    /// Sizes the picture: this corner taken with Shift.
    Size(usize),
}

/// How far the pointer moves, in pixels, before a press is a drag.
const SLOP: f32 = 3.0;

/// A value being typed in.
#[derive(Clone, Debug, PartialEq)]
pub struct Typing {
    pub value: Value,
    pub text: String,
    /// Not typed in yet: what it held is selected, and the first key
    /// replaces it.
    pub fresh: bool,
    /// What was typed is not a number.
    pub refused: bool,
}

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
        KeyBinding::new("left", NudgeLeft, Some("Station")),
        KeyBinding::new("right", NudgeRight, Some("Station")),
        KeyBinding::new("up", NudgeUp, Some("Station")),
        KeyBinding::new("down", NudgeDown, Some("Station")),
        KeyBinding::new("shift-left", NudgeLeftFar, Some("Station")),
        KeyBinding::new("shift-right", NudgeRightFar, Some("Station")),
        KeyBinding::new("shift-up", NudgeUpFar, Some("Station")),
        KeyBinding::new("shift-down", NudgeDownFar, Some("Station")),
    ]);
}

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
    /// Its width and height, for the shape of its preview.
    pub pixels: (f32, f32),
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
    pub(crate) engine: Entity<Engine>,
    /// The controls' preview of each source: its picture as of a moment
    /// ago (at most `PREVIEW_EVERY` old), its number and when it was taken.
    /// The output windows do not use these: they take the newest picture.
    pub(crate) images: HashMap<SourceId, (u64, Picture, Instant)>,
    /// Previews no longer kept, for the controls' window to free.
    stale: Vec<Picture>,
    pub(crate) outputs: Vec<(String, WindowHandle<OutputView>)>,
    opening: Vec<String>,
    pub(crate) menu: Option<Menu>,
    /// The display whose adjustment is open, and in it the corners chosen
    /// (which the arrow keys move): top left, top right, bottom right,
    /// bottom left as seen on the display; and what is being dragged.
    pub(crate) adjusting: Option<String>,
    pub(crate) chosen: [bool; 4],
    pub(crate) held: Option<Held>,
    /// The value of the open adjustment being typed in.
    pub(crate) typing: Option<Typing>,
    /// Where the open adjustment's preview of the display is in the
    /// window, to tell how far across it the pointer is.
    pub(crate) preview: BoundsCell,
    pub(crate) focus: FocusHandle,
    _ticker: Task<()>,
    _observe: gpui::Subscription,
}

impl Station {
    /// The window starts from the defaults; the engine reads the session
    /// kept from last time, and the show it names, off the UI thread and
    /// applies them when they have been.
    pub fn new(catalog: Catalog, store: Option<Kept>, window: &mut Window, cx: &mut Context<Self>) -> Station {
        let engine = cx.new(|cx| Engine::new(catalog, store, cx));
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
        let station = Station {
            _observe: cx.observe(&engine, |_, _, cx| cx.notify()),
            engine,
            images: HashMap::new(),
            stale: Vec::new(),
            outputs: Vec::new(),
            opening: Vec::new(),
            menu: None,
            adjusting: None,
            chosen: [false; 4],
            held: None,
            typing: None,
            preview: BoundsCell::default(),
            focus,
            _ticker: ticker,
        };
        let connected = station.connected(window, cx);
        station.engine.update(cx, |e, _| e.set_connected(connected));
        station
    }

    /// Play sound. Called by the app, not tests, so tests open no device.
    pub fn enable_sound(&mut self, cx: &mut App) {
        self.engine.update(cx, |e, cx| e.enable_sound(cx));
    }

    /// The connected displays as a show lists them: id and label.
    fn connected(&self, window: &Window, cx: &App) -> Vec<Connected> {
        self.screens(window, cx).into_iter().map(|s| (s.uuid, s.label)).collect()
    }

    /// The routing, sound and switch as a show.
    pub fn show(&self, window: &Window, cx: &App) -> Show {
        self.engine.read(cx).show(&self.connected(window, cx))
    }

    /// Changed since the show file was opened or saved.
    pub fn edited(&self, window: &Window, cx: &App) -> bool {
        self.engine.read(cx).edited(&self.connected(window, cx))
    }

    /// Open the show at `path`, on the displays connected now.
    pub fn open_show_at(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let connected = self.connected(window, cx);
        self.engine.update(cx, |e, cx| {
            e.set_connected(connected);
            e.open_show_at(path, cx);
        });
    }

    /// Save the show to `path`, and keep it as the show file.
    pub fn save_show_to(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let connected = self.connected(window, cx);
        self.engine.update(cx, |e, cx| e.save_show_to(path, &connected, cx));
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
        match self.engine.read(cx).file.clone() {
            Some(path) => self.save_show_to(&path, window, cx),
            None => self.save_show_as(&SaveShowAs, window, cx),
        }
    }

    pub fn save_show_as(&mut self, _: &SaveShowAs, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.engine.read(cx).file.clone();
        let folder = file.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(dirs::document_dir).unwrap_or_default();
        let name = file.as_deref().and_then(Path::file_name).map_or("Show.airsplice".into(), |n| n.to_string_lossy().into_owned());
        let rx = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.save_show_to(&path, window, cx));
        })
        .detach();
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
                Some(Screen { uuid, label, size, pixels: (f32::from(b.size.width), f32::from(b.size.height)), here: Some(d.id()) == here })
            })
            .collect()
    }

    /// The picture display `uuid` shows now, as the controls preview it.
    pub fn image_for(&self, uuid: &str, cx: &App) -> Option<Picture> {
        self.images.get(self.engine.read(cx).route(uuid)?).map(|(_, i, _)| i.clone())
    }

    /// Show `source` on display `uuid` (or nothing). Remembered.
    pub fn set_route(&mut self, uuid: &str, source: Option<SourceId>, cx: &mut Context<Self>) {
        self.menu = None;
        self.engine.update(cx, |e, cx| e.set_route(uuid, source, cx));
        cx.notify();
    }

    /// Play `source`'s sound (or none). Remembered.
    pub fn set_sound(&mut self, source: Option<SourceId>, cx: &mut Context<Self>) {
        self.menu = None;
        self.engine.update(cx, |e, cx| e.set_sound(source, cx));
        cx.notify();
    }

    /// Use the audio device with stable id `device` (`None`: the system
    /// default). Remembered.
    pub fn set_device(&mut self, device: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        self.engine.update(cx, |e, cx| e.set_device(device, cx));
        cx.notify();
    }

    pub fn toggle_outputs(&mut self, _: &ToggleOutputs, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.update(cx, |e, cx| e.toggle_outputs(cx));
        self.sync_outputs(window, cx);
        cx.notify();
    }

    pub fn open_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu.as_ref() == Some(&menu) { None } else { Some(menu) };
        if self.menu == Some(Menu::Device) {
            self.engine.update(cx, |e, cx| e.refresh_devices(cx));
        }
        cx.notify();
    }

    /// Escape: the open menu first, then what is being typed (left as it
    /// was), then the corners chosen, then the adjustment itself.
    pub fn close_menu(&mut self, _: &CloseMenu, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_none() && self.typing.take().is_none() && std::mem::take(&mut self.chosen) == [false; 4] {
            self.adjusting = None;
        }
        self.held = None;
        cx.notify();
    }

    /// How the picture is placed on display `uuid`.
    pub fn adjust(&self, uuid: &str, cx: &App) -> Adjust {
        self.engine.read(cx).adjust(uuid)
    }

    /// Open display `uuid`'s adjustment, or close it if it is open.
    pub fn toggle_adjusting(&mut self, uuid: &str, cx: &mut Context<Self>) {
        self.adjusting = if self.adjusting.as_deref() == Some(uuid) { None } else { Some(uuid.to_string()) };
        self.commit_typing(cx);
        (self.menu, self.chosen, self.held, self.typing) = (None, [false; 4], None, None);
        cx.notify();
    }

    /// Change how the picture is placed on display `uuid`. Remembered.
    pub fn adjust_with(&mut self, uuid: &str, change: impl FnOnce(&mut Adjust), cx: &mut Context<Self>) {
        self.engine.update(cx, |e, cx| {
            let mut adjust = e.adjust(uuid);
            change(&mut adjust);
            e.set_adjust(uuid, adjust, cx);
        });
        cx.notify();
    }

    /// Take hold of a corner of the open adjustment's preview, with the
    /// pointer at `at`. It becomes the one chosen, unless it is already
    /// among those chosen, which then all go with it. With Shift it is
    /// held to size the picture, and if it is let go where it was taken,
    /// it joins or leaves those chosen.
    pub fn grab_corner(&mut self, corner: usize, shift: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.commit_typing(cx);
        let Some(uuid) = self.adjusting.clone() else { return };
        if !shift && !self.chosen[corner] {
            self.chosen = [false; 4];
            self.chosen[corner] = true;
        }
        let by = if shift { By::Size(corner) } else { By::Corners };
        self.held = Some(Held { by, from: at, start: self.adjust(&uuid, cx), moved: false });
        cx.notify();
    }

    /// Take hold of the picture itself in the open adjustment's preview,
    /// to move it.
    pub fn grab_picture(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.commit_typing(cx);
        let Some(uuid) = &self.adjusting else { return };
        self.held = Some(Held { by: By::Picture, from: at, start: self.adjust(uuid, cx), moved: false });
        cx.notify();
    }

    /// The pointer moved to `position` in the window: what is held moves
    /// as far across the display as the pointer has across the preview.
    /// Held by a corner, the corners chosen; held by the picture, all of
    /// it. Held by a corner with Shift, the picture is zoomed about its
    /// middle by as much as the pointer is further from it, or nearer.
    pub fn drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(uuid), Some(held), Some(preview)) = (self.adjusting.clone(), self.held.as_mut(), self.preview.get()) else { return };
        let moved = [f32::from(position.x - held.from.x), f32::from(position.y - held.from.y)];
        // A pointer that has barely moved is a click being made.
        if !held.moved && moved[0].hypot(moved[1]) < SLOP {
            return;
        }
        held.moved = true;
        let held = held.clone();
        let size = (f32::from(preview.size.width), f32::from(preview.size.height));
        if size.0 <= 0.0 || size.1 <= 0.0 {
            return;
        }
        let by = [moved[0] / size.0, moved[1] / size.1];
        // The picture's middle in the window, and how far from it the
        // pointer was and is.
        let middle = [f32::from(preview.origin.x) + (0.5 + held.start.x) * size.0, f32::from(preview.origin.y) + (0.5 + held.start.y) * size.1];
        let reach = |at: Point<Pixels>| (f32::from(at.x) - middle[0]).hypot(f32::from(at.y) - middle[1]);
        let chosen = self.chosen;
        self.adjust_with(
            &uuid,
            |adjust| {
                match held.by {
                    By::Corners => {
                        for (corner, _) in chosen.iter().enumerate().filter(|(_, chosen)| **chosen) {
                            adjust.corners[corner] = [held.start.corners[corner][0] + by[0], held.start.corners[corner][1] + by[1]];
                        }
                    }
                    By::Picture => (adjust.x, adjust.y) = (held.start.x + by[0], held.start.y + by[1]),
                    // Taken too near the middle to size by.
                    By::Size(_) if reach(held.from) < 4.0 * SLOP => {}
                    // To the whole percent, as its box steps.
                    By::Size(_) => adjust.zoom = (held.start.zoom * reach(position) / reach(held.from) * 100.0).round() / 100.0,
                }
            },
            cx,
        );
    }

    /// What is held is let go; corners stay chosen. A corner taken with
    /// Shift and let go where it was joins or leaves those chosen.
    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.held.take() else { return };
        if let (By::Size(corner), false) = (held.by, held.moved) {
            self.chosen[corner] = !self.chosen[corner];
        }
        cx.notify();
    }

    /// Move the chosen corners of the open adjustment by `x` and `y`
    /// displays. Whether there were any to move.
    pub fn nudge(&mut self, x: f32, y: f32, cx: &mut Context<Self>) -> bool {
        let (Some(uuid), chosen) = (self.adjusting.clone(), self.chosen) else { return false };
        if chosen == [false; 4] {
            return false;
        }
        self.adjust_with(
            &uuid,
            |adjust| {
                for (corner, _) in chosen.iter().enumerate().filter(|(_, chosen)| **chosen) {
                    adjust.corners[corner][0] += x;
                    adjust.corners[corner][1] += y;
                }
            },
            cx,
        );
        true
    }

    /// What `value`'s box shows: what is being typed into it, or what it
    /// is. Then whether it is being typed in, and whether what was typed
    /// was refused.
    pub fn value_shown(&self, value: Value, adjust: &Adjust) -> (String, bool, bool) {
        match &self.typing {
            Some(t) if t.value == value => (t.text.clone(), true, t.refused),
            _ => (value.shown(adjust, self.chosen), false, false),
        }
    }

    /// Start typing into `value`'s box, with what it holds selected: the
    /// first key typed replaces it.
    pub fn type_into(&mut self, value: Value, cx: &mut Context<Self>) {
        self.commit_typing(cx);
        let Some(uuid) = &self.adjusting else { return };
        let text = value.get(&self.adjust(uuid, cx), self.chosen).map(Value::plain).unwrap_or_default();
        self.typing = Some(Typing { value, text, fresh: true, refused: false });
        cx.notify();
    }

    /// Apply what was typed. Whether it was taken: something that is not
    /// a number is refused, and stays in its box to be put right.
    pub fn commit_typing(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(typing), Some(uuid)) = (self.typing.take(), self.adjusting.clone()) else { return true };
        // Untouched: nothing to apply, and no rounding of what is there.
        if typing.fresh {
            cx.notify();
            return true;
        }
        let Some(to) = Value::typed(&typing.text) else {
            self.typing = Some(Typing { refused: true, ..typing });
            cx.notify();
            return false;
        };
        let chosen = self.chosen;
        self.adjust_with(&uuid, |adjust| typing.value.set(adjust, chosen, to), cx);
        true
    }

    /// A key typed while a value's box is being typed in. Whether it was
    /// one for the box.
    pub fn typing_key(&mut self, key: &str, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(typing) = self.typing.as_mut() else { return false };
        match key {
            "enter" => {
                self.commit_typing(cx);
            }
            // Tab moves on through the values, Shift-Tab back.
            "tab" => {
                let value = typing.value;
                if self.commit_typing(cx) {
                    let values: Vec<Value> = Value::ALL.into_iter().filter(|v| !v.of_corners() || self.chosen != [false; 4]).collect();
                    let at = values.iter().position(|v| *v == value).unwrap_or(0);
                    let next = (at + if shift { values.len() - 1 } else { 1 }) % values.len();
                    self.type_into(values[next], cx);
                }
            }
            "backspace" => {
                if std::mem::take(&mut typing.fresh) {
                    typing.text.clear();
                } else {
                    typing.text.pop();
                }
                typing.refused = false;
            }
            _ => match typed.filter(|c| !c.chars().any(char::is_control)) {
                Some(ch) => {
                    if std::mem::take(&mut typing.fresh) {
                        typing.text.clear();
                    }
                    typing.text.push_str(ch);
                    typing.refused = false;
                }
                None => return false,
            },
        }
        cx.notify();
        true
    }

    pub(crate) fn on_nudge(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        // Not while a number is being typed: the keys are that box's.
        if self.typing.is_some() || !self.nudge(x * NUDGE, y * NUDGE, cx) {
            // Nothing of this window's to move: the keys are for whatever
            // else wants them.
            cx.propagate();
        }
    }

    /// Open and close output windows to match the routes.
    fn sync_outputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screens = self.screens(window, cx);
        let connected: Vec<&str> = screens.iter().map(|s| s.uuid.as_str()).collect();
        let engine = self.engine.read(cx);
        let routed: Vec<&str> = engine.routes.keys().map(String::as_str).collect();
        let open: Vec<&str> = self.outputs.iter().map(|(u, _)| u.as_str()).chain(self.opening.iter().map(String::as_str)).collect();
        let (to_open, to_close) = plan(&routed, &connected, &open, engine.outputs_on);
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
    /// at most every `PREVIEW_EVERY` (its first at once), and let go of
    /// those of sources no longer in use. The picture is already in the
    /// form GPUI draws: only an `Arc` is swapped. Whether any changed.
    fn take_pictures(&mut self, window: &mut Window, cx: &App) -> bool {
        let engine = self.engine.read(cx);
        let want = engine.in_use();
        let gone: Vec<SourceId> = self.images.keys().filter(|id| !want.contains(id)).cloned().collect();
        for id in gone {
            self.stale.extend(self.images.remove(&id).map(|(_, image, _)| image));
        }
        let mut changed = false;
        for (id, feed) in &engine.feeds {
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
        if self.engine.update(cx, |e, cx| e.tick(cx)) {
            let connected = self.connected(window, cx);
            self.engine.update(cx, |e, _| e.set_connected(connected));
            self.sync_outputs(window, cx);
        }
        if self.take_pictures(window, cx) {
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
