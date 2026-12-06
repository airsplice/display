//! Small components in airsplice-player's style.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Bounds, ClickEvent, Div, ElementId, Hsla, Pixels, SharedString, Stateful, Window, canvas, div, prelude::*, px, svg};

use super::icons::Icon;
use super::theme::{Theme, mono_font};

pub type BoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> impl IntoElement {
    svg().path(icon.path()).size(size).flex_none().text_color(color)
}

/// `text` on one line, filling the rest of its row and cut off at its edge
/// when it does not fit: no ellipsis.
pub fn one_line(text: Div) -> Div {
    text.flex_1().min_w_0().overflow_hidden().whitespace_nowrap()
}

pub fn icon_button(id: impl Into<ElementId>, glyph: Icon, toggled: bool, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .when(toggled, |el| el.bg(Theme::selected()))
        .hover(|s| s.bg(Theme::hover()))
        .cursor_pointer()
        .on_click(on_click)
        .child(icon(glyph, px(14.), if toggled { Theme::accent() } else { Theme::text_muted() }))
}

/// How a button is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// The main action: filled with the accent.
    Primary,
    Danger,
}

/// A text button, optionally with an icon before its label.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, glyph: Option<Icon>, tone: Tone, enabled: bool) -> Stateful<Div> {
    let (bg, fg, border) = match (tone, enabled) {
        (_, false) => (Theme::panel_bg(), Theme::text_placeholder(), Theme::border_variant()),
        (Tone::Primary, true) => (Theme::accent(), Theme::editor_bg(), Theme::accent()),
        (Tone::Danger, true) => (Theme::panel_bg(), Theme::error(), Theme::border()),
        (Tone::Plain, true) => (Theme::panel_bg(), Theme::text(), Theme::border()),
    };
    div()
        .id(id)
        .h(px(26.))
        .px(px(10.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_sm()
        .text_color(fg)
        .when(enabled, |el| el.cursor_pointer().hover(move |s| if tone == Tone::Primary { s.opacity(0.9) } else { s.bg(Theme::hover()) }))
        .when_some(glyph, |el, g| el.child(icon(g, px(12.), fg)))
        .child(label.into())
}

/// One of a row of choices.
pub fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .px(px(10.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if on { Theme::accent() } else { Theme::border() })
        .bg(if on { Theme::selected() } else { Theme::panel_bg() })
        .text_xs()
        .text_color(if on { Theme::text() } else { Theme::text_muted() })
        .cursor_pointer()
        .hover(|s| s.bg(Theme::hover()))
        .child(label.into())
}

/// A typed field: its text (or a muted placeholder), and a caret while
/// it is being typed in.
pub fn field(id: impl Into<ElementId>, text: &str, placeholder: &str, editing: bool, invalid: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .min_w_0()
        .rounded(px(4.))
        .border_1()
        .border_color(if editing {
            Theme::accent()
        } else if invalid {
            Theme::error()
        } else {
            Theme::border_variant()
        })
        .bg(Theme::editor_bg())
        .text_sm()
        .cursor_text()
        .child(if text.is_empty() && !editing {
            one_line(div().text_color(Theme::text_placeholder())).child(placeholder.to_string())
        } else {
            div().flex().items_center().min_w_0().overflow_hidden().whitespace_nowrap().text_color(Theme::text()).child(text.to_string()).when(editing, |el| el.child(caret()))
        })
}

pub fn caret() -> impl IntoElement {
    div().w(px(1.5)).h(px(16.)).ml(px(1.)).flex_none().bg(Theme::accent())
}

/// A small uppercase heading over a section.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(Theme::text_placeholder()).child(text.into())
}

pub fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(mono_font()).child(text.into())
}

/// A horizontal slider. Its track's bounds are recorded during layout so
/// mouse positions can be mapped to a fraction.
pub fn slider(id: impl Into<ElementId>, fraction: f32, bounds: BoundsCell, color: Hsla) -> Stateful<Div> {
    let fraction = fraction.clamp(0.0, 1.0);
    div().id(id).h(px(16.)).w_full().flex().items_center().cursor_pointer().child(
        div()
            .relative()
            .w_full()
            .h(px(4.))
            .rounded_full()
            .bg(Theme::track())
            .child(canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
            .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(fraction)).rounded_full().bg(color))
            .child(div().absolute().top(px(-4.)).left(gpui::relative(fraction)).ml(px(-6.)).size(px(12.)).rounded_full().bg(Theme::text())),
    )
}

/// Records an element's bounds during layout, laid over it.
pub fn bounds_probe(bounds: BoundsCell) -> impl IntoElement {
    canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}
