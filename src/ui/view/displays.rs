//! A card for each connected display: what it shows, a preview, and how
//! its picture is placed on it.

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseButton, MouseDownEvent, div, px, rgb};

use super::super::icons::Icon;
use super::super::picture;
use super::super::station::{Menu, Screen, Station, Value};
use super::super::theme::Theme;
use super::super::widgets::{bounds_probe, field, heading, icon, one_line, pill};
use crate::adjust::{Adjust, Fit, Turn};
use crate::source::Picture;
use super::{chooser, menu_list};

/// The room a card gives its preview, and the margin kept round the
/// display's box while it is being adjusted, so that a corner pulled past
/// its edge can still be seen and taken hold of.
const PREVIEW: (f32, f32) = (318., 180.);
const MARGIN: f32 = 22.;
/// The width of a row's label in the adjustment.
const LABEL: f32 = 52.;
/// The size of a corner's handle.
const HANDLE: f32 = 12.;
/// The size of the square round a handle that takes hold of it.
const REACH: f32 = 32.;

/// The largest box of the display's shape that fits `room`.
fn display_box(pixels: (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let shape = if pixels.0 > 0.0 && pixels.1 > 0.0 { pixels.0 / pixels.1 } else { 16.0 / 9.0 };
    if shape > room.0 / room.1 { (room.0, room.0 / shape) } else { (room.1 * shape, room.1) }
}

/// A row of the adjustment: what it is, then its choices.
fn row(label: &'static str) -> gpui::Div {
    div().flex().items_center().gap(px(4.)).child(div().w(px(LABEL)).flex_none().text_xs().text_color(Theme::text_muted()).child(label))
}

impl Station {
    /// The display as a box of its own shape, the picture placed in it as
    /// on the display itself; while it is being adjusted, the picture can
    /// be dragged about in it, and there is a handle on each corner of
    /// the picture's frame. A corner beyond the room the card has keeps
    /// its handle at the room's edge.
    fn render_preview(&self, s: &Screen, picture: Option<&Picture>, placeholder: AnyElement, adjust: &Adjust, adjusting: bool, cx: &Context<Self>) -> gpui::Div {
        let margin = if adjusting { MARGIN } else { 0.0 };
        let (width, height) = display_box(s.pixels, (PREVIEW.0 - 2.0 * margin, PREVIEW.1 - 2.0 * margin));
        let handles = adjusting.then(|| {
            let size = picture.map_or(s.pixels, |p| (p.size().0 as f32, p.size().1 as f32));
            adjust.frame(size, (width, height)).into_iter().enumerate().map(|(corner, [x, y])| {
                let (x, y) = (x - HANDLE / 2.0, y - HANDLE / 2.0);
                let chosen = self.chosen[corner];
                // The handle is drawn small, and taken hold of anywhere in
                // a larger square round it, so that a near miss does not
                // take the picture instead.
                let reach = (REACH - HANDLE) / 2.0;
                div()
                    .id(("corner", corner))
                    .debug_selector(move || format!("corner {corner}"))
                    .absolute()
                    .left(px(x.clamp(-margin, width + margin - HANDLE) - reach))
                    .top(px(y.clamp(-margin, height + margin - HANDLE) - reach))
                    .size(px(REACH))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        // Not also a hold of the picture under it.
                        cx.stop_propagation();
                        this.grab_corner(corner, event.modifiers.shift, event.position, cx);
                    }))
                    .child(div().size(px(HANDLE)).rounded_full().border_1().border_color(rgb(0x000000)).bg(if chosen { Theme::accent() } else { Theme::text() }))
            })
        });
        let preview = self.preview.clone();
        div().w_full().h(px(PREVIEW.1)).flex().items_center().justify_center().rounded(px(4.)).bg(if adjusting { Theme::editor_bg() } else { rgb(0x000000).into() }).child(
            div()
                .relative()
                .w(px(width))
                .h(px(height))
                .when(adjusting, |el| {
                    el.child(bounds_probe(preview)).cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| this.grab_picture(event.position, cx)))
                })
                .debug_selector(|| "preview".into())
                .child(
                    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().bg(rgb(0x000000)).overflow_hidden().child(match picture {
                        Some(p) => picture::element(p, adjust),
                        None => placeholder,
                    }),
                )
                .children(handles.into_iter().flatten()),
        )
    }

    /// The open adjustment: how the display's picture is placed on it.
    fn render_adjustment(&self, uuid: &str, adjust: &Adjust, cx: &Context<Self>) -> gpui::Div {
        // A number in a box to type in, with a button either side to
        // step it.
        let stepper = |value: Value| {
            let (text, typing, refused) = self.value_shown(value, adjust);
            let name = value.label().to_lowercase().replace(' ', "-");
            let (less, more, shown) = (format!("{name}-less"), format!("{name}-more"), format!("{name}-value"));
            let step = |by: f32| {
                let uuid = uuid.to_string();
                cx.listener(move |this: &mut Station, _: &gpui::ClickEvent, _, cx| {
                    this.commit_typing(cx);
                    this.adjust_with(&uuid, |a| value.stepped(a, by), cx);
                })
            };
            row(value.label())
                .child(pill((value.label(), 0usize), "−", false).debug_selector(move || less.clone()).on_click(step(-1.0)))
                .child(
                    field((value.label(), 2usize), &text, "", typing, refused)
                        .debug_selector(move || shown.clone())
                        .w(px(64.))
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| this.type_into(value, cx))),
                )
                .child(pill((value.label(), 1usize), "+", false).debug_selector(move || more.clone()).on_click(step(1.0)))
        };
        let some_chosen = self.chosen != [false; 4];
        let fits = Fit::ALL.into_iter().map(|fit| {
            let uuid = uuid.to_string();
            pill(("fit", fit as usize), fit.label(), adjust.fit == fit)
                .debug_selector(move || format!("fit {}", fit.label()))
                .on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&uuid, |a| a.fit = fit, cx)))
        });
        let turns = Turn::ALL.into_iter().map(|turn| {
            let uuid = uuid.to_string();
            pill(("turn", turn.degrees() as usize), format!("{}°", turn.degrees()), adjust.rotate == turn)
                .debug_selector(move || format!("rotate {}", turn.degrees()))
                .on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&uuid, |a| a.rotate = turn, cx)))
        });
        let (mirror, flip, pinned, reset) = (uuid.to_string(), uuid.to_string(), uuid.to_string(), uuid.to_string());
        let pulled = adjust.corners != [[0.0; 2]; 4];
        div()
            .debug_selector(|| "adjustment".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(6.))
            .border_t_1()
            .border_color(Theme::border_variant())
            .child(row("Fit").children(fits))
            .child(row("Rotate").children(turns))
            .child(
                row("Mirror")
                    .child(pill("mirror", "Left to right", adjust.mirror).debug_selector(|| "mirror".into()).on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&mirror, |a| a.mirror = !a.mirror, cx))))
                    .child(pill("flip", "Top to bottom", adjust.flip).debug_selector(|| "flip".into()).on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&flip, |a| a.flip = !a.flip, cx)))),
            )
            .children(Value::ALL.map(&stepper))
            .child(
                row("Corners")
                    .child(div().flex_1().min_w_0().text_xs().text_color(Theme::text_placeholder()).child(if some_chosen { "Arrow keys move the chosen; Shift-drag a corner to size" } else { "Drag the picture or a corner. Shift-drag a corner to size; Shift-click to choose several" }))
                    .when(pulled, |el| {
                        el.child(pill("corners-square", "Square", false).debug_selector(|| "corners-square".into()).on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&pinned, |a| a.corners = Default::default(), cx))))
                    }),
            )
            .when(!adjust.is_default(), |el| {
                el.child(div().flex().justify_end().child(pill("adjust-reset", "Reset", false).debug_selector(|| "adjust-reset".into()).on_click(cx.listener(move |this, _, _, cx| this.adjust_with(&reset, |a| *a = Adjust::default(), cx)))))
            })
    }

    pub(super) fn render_displays(&self, screens: &[Screen], cx: &mut Context<Self>) -> AnyElement {
        let cx: &Context<Self> = cx;
        let engine = self.engine.read(cx);
        let cards = screens.iter().enumerate().map(|(i, s)| {
            let route = engine.route(&s.uuid).cloned();
            let picture = self.image_for(&s.uuid, cx);
            let adjust = engine.adjust(&s.uuid);
            let adjusting = self.adjusting.as_deref() == Some(s.uuid.as_str());
            let missing = route.as_ref().is_some_and(|r| !engine.is_listed(r));
            let label = route.as_ref().map_or("None".to_string(), |r| engine.label(r));
            let open = self.menu == Some(Menu::Route(s.uuid.clone()));
            let (uuid, adjust_uuid) = (s.uuid.clone(), s.uuid.clone());
            let menu = open.then(|| menu_list("route-menu", self.route_choices(route.as_ref(), cx), cx));
            let detail = if s.here { format!("{}, controls", s.size) } else { s.size.clone() };
            let selector = format!("display {i}");
            let adjust_selector = format!("adjust {i}");
            let placeholder = match &route {
                Some(_) => div().text_xs().text_color(Theme::text_placeholder()).child(if missing { "Not found" } else { "No picture" }).into_any_element(),
                None => icon(Icon::Display, px(28.), Theme::border()).into_any_element(),
            };
            div()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(if adjusting { Theme::accent() } else { Theme::border() })
                .bg(Theme::panel_bg())
                // The preview: what the display shows.
                .child(self.render_preview(s, picture.as_ref(), placeholder, &adjust, adjusting, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(one_line(div().text_sm().text_color(Theme::text())).child(s.label.clone()))
                        .child(div().flex_none().text_xs().text_color(Theme::text_placeholder()).child(detail)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    chooser(("route-choice", i), label, open, route.is_none())
                                        .debug_selector(move || selector.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| this.open_menu(Menu::Route(uuid.clone()), cx))),
                                )
                                .children(menu),
                        )
                        // Lit while the picture is placed any way but as it comes.
                        .child(
                            pill(("adjust", i), "Adjust", adjusting || !adjust.is_default())
                                .debug_selector(move || adjust_selector.clone())
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_adjusting(&adjust_uuid, cx))),
                        ),
                )
                .when(missing, |el| el.child(div().text_xs().text_color(Theme::warning()).child("Not found")))
                .when(adjusting, |el| el.child(self.render_adjustment(&s.uuid, &adjust, cx)))
        });
        div()
            .id("displays")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(format!("DISPLAYS  {}", screens.len())))
            .child(div().flex().flex_wrap().items_start().gap(px(12.)).children(cards))
            .into_any_element()
    }

    /// The choices for the open display menu.
    fn route_choices(&self, chosen: Option<&crate::source::SourceId>, cx: &Context<Self>) -> Vec<super::Choice> {
        self.source_choices(
            chosen,
            false,
            "route",
            |this, src, cx| {
                if let Some(Menu::Route(uuid)) = this.menu.clone() {
                    this.set_route(&uuid, src, cx);
                }
            },
            cx,
        )
    }
}
