//! Rendering, one file per region: the title bar and status bar here, the
//! sources down the side (`sources`), and a card per display (`displays`).

mod displays;
mod sources;

use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, ElementId, FontWeight, KeyDownEvent, MouseButton, MouseMoveEvent, SharedString, Window, anchored, deferred, div, px, relative};

use super::icons::Icon;
use super::station::{Menu, NudgeDown, NudgeDownFar, NudgeLeft, NudgeLeftFar, NudgeRight, NudgeRightFar, NudgeUp, NudgeUpFar, Station};
use super::theme::Theme;
use super::widgets::{icon, icon_button, one_line};
use crate::source::SourceId;

/// A dropdown's button: its current choice and a chevron.
fn chooser(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, muted: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .rounded(px(4.))
        .border_1()
        .border_color(if open { Theme::accent() } else { Theme::border_variant() })
        .bg(Theme::editor_bg())
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(Theme::hover()))
        .child(one_line(div().text_color(if muted { Theme::text_placeholder() } else { Theme::text() })).child(label.into()))
        .child(icon(Icon::ChevronDown, px(14.), Theme::text_muted()))
}

/// What clicking a choice does.
type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;

/// One choice in an open dropdown.
pub(crate) struct Choice {
    pub id: ElementId,
    pub label: String,
    pub detail: Option<&'static str>,
    pub selected: bool,
    pub on_click: OnClick,
}

/// An open dropdown's list, just under its button, over what is below.
fn menu_list(selector: &'static str, choices: Vec<Choice>, cx: &Context<Station>) -> AnyElement {
    let items = choices.into_iter().map(|c| {
        div()
            .id(c.id)
            .h(px(28.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .rounded(px(4.))
            .text_sm()
            .text_color(Theme::text())
            .hover(|s| s.bg(Theme::hover()))
            .cursor_pointer()
            .on_click(c.on_click)
            .child(div().size(px(14.)).flex_none().when(c.selected, |el| el.child(icon(Icon::Check, px(14.), Theme::accent()))))
            .child(one_line(div()).child(c.label))
            .children(c.detail.map(|d| div().flex_none().text_xs().text_color(Theme::text_placeholder()).child(d)))
    });
    div()
        .absolute()
        .top(relative(1.))
        .left_0()
        .child(deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                div()
                    .id(selector)
                    .debug_selector(move || selector.into())
                    .occlude()
                    .mt(px(4.))
                    .w(px(300.))
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .bg(Theme::elevated_bg())
                    .border_1()
                    .border_color(Theme::border())
                    .rounded(px(6.))
                    .shadow_lg()
                    // A click elsewhere closes it and does nothing else.
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .children(items),
            ),
        ))
        .into_any_element()
}

impl Station {
    /// The source choices for a dropdown: none, then each source listed (and
    /// the one chosen, if it is not listed now). `pick` acts on the choice.
    pub(crate) fn source_choices(&self, chosen: Option<&SourceId>, sound_only: bool, prefix: &str, pick: impl Fn(&mut Station, Option<SourceId>, &mut Context<Station>) + Copy + 'static, cx: &Context<Self>) -> Vec<Choice> {
        let engine = self.engine.read(cx);
        let mut list: Vec<(SourceId, String, &'static str)> = engine
            .listings
            .iter()
            .filter(|l| !sound_only || l.kind.has_sound())
            .map(|l| (l.id.clone(), l.label.clone(), l.kind.label()))
            .collect();
        if let Some(c) = chosen
            && !list.iter().any(|(id, _, _)| id == c)
        {
            list.push((c.clone(), engine.label(c), "Not found"));
        }
        let none = Choice {
            id: ElementId::Name(format!("{prefix}-none").into()),
            label: "None".into(),
            detail: None,
            selected: chosen.is_none(),
            on_click: Box::new(cx.listener(move |this, _, _, cx| pick(this, None, cx))),
        };
        std::iter::once(none)
            .chain(list.into_iter().enumerate().map(|(i, (id, label, detail))| {
                let selected = chosen == Some(&id);
                Choice {
                    id: ElementId::Name(format!("{prefix}-{i}").into()),
                    label,
                    detail: Some(detail),
                    selected,
                    on_click: Box::new(cx.listener(move |this, _, _, cx| pick(this, Some(id.clone()), cx))),
                }
            }))
            .collect()
    }

    fn render_title_bar(&self, edited: bool, cx: &mut Context<Self>) -> AnyElement {
        let engine = self.engine.read(cx);
        let name = engine.file.as_deref().and_then(|f| f.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let on = engine.outputs_on;
        div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            // Room for macOS's window buttons.
            .pl(px(if cfg!(target_os = "macos") { 80. } else { 12. }))
            .pr(px(8.))
            .bg(Theme::title_bar_bg())
            .border_b_1()
            .border_color(Theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .text_sm()
                    .child(div().debug_selector(|| "title-bar-name".into()).flex_none().font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).child("Airsplice Display"))
                    .when_some(name, |el, name| {
                        el.child(icon(Icon::ChevronRight, px(12.), Theme::text_placeholder()))
                            .child(div().debug_selector(|| "show-name".into()).text_color(Theme::text_muted()).overflow_hidden().whitespace_nowrap().child(name))
                    })
                    .when(edited, |el| el.child(div().debug_selector(|| "show-edited".into()).text_xs().text_color(Theme::text_placeholder()).child("Edited"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .text_color(if on { Theme::text_muted() } else { Theme::warning() })
                    .child(if on { "Outputs on" } else { "Outputs off" })
                    .child(div().debug_selector(|| "outputs-switch".into()).child(icon_button("outputs-switch", Icon::Display, on, cx.listener(|this, _, window, cx| {
                        this.toggle_outputs(&super::station::ToggleOutputs, window, cx)
                    })))),
            )
            .into_any_element()
    }

    /// The session set aside at launch, said on a line of its own above
    /// the status bar: the sentence is longer than the bar has room for,
    /// and it wraps in a narrow window. A click puts it away.
    fn render_session_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.engine.read(cx).session_notice.clone()?;
        Some(
            div()
                .id("session-notice")
                .debug_selector(|| "session-notice".into())
                .flex_none()
                .px(px(12.))
                .py(px(6.))
                .bg(Theme::status_bar_bg())
                .border_t_1()
                .border_color(Theme::border())
                .text_xs()
                .text_color(Theme::warning())
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.engine.update(cx, |e, cx| e.dismiss_session_notice(cx))))
                .child(notice)
                .into_any_element(),
        )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let cx: &Context<Self> = cx;
        let engine = self.engine.read(cx);
        let sound_label = engine.sound_source.as_ref().map_or("None".to_string(), |s| engine.label(s));
        let device_label = engine
            .audio_device
            .as_ref()
            .and_then(|id| engine.devices.iter().find(|d| d.id == *id).map(|d| d.name.clone()))
            .unwrap_or_else(|| "System default".into());
        let sound_menu = (self.menu == Some(Menu::Sound)).then(|| {
            let chosen = engine.sound_source.clone();
            menu_list("sound-menu", self.source_choices(chosen.as_ref(), true, "sound", |this, s, cx| this.set_sound(s, cx), cx), cx)
        });
        let device_menu = (self.menu == Some(Menu::Device)).then(|| {
            let mut choices = vec![(None, "System default".to_string())];
            choices.extend(engine.devices.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
            let items = choices
                .into_iter()
                .enumerate()
                .map(|(i, (id, name))| Choice {
                    id: ElementId::Name(format!("device-{i}").into()),
                    label: name,
                    detail: None,
                    selected: id == engine.audio_device,
                    on_click: Box::new(cx.listener(move |this, _, _, cx| this.set_device(id.clone(), cx))),
                })
                .collect();
            menu_list("device-menu", items, cx)
        });
        div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(Theme::status_bar_bg())
            .border_t_1()
            .border_color(Theme::border())
            .text_xs()
            .text_color(Theme::text_muted())
            .child(icon(Icon::Speaker, px(14.), Theme::text_muted()))
            .child("Sound from")
            .child(
                div()
                    .relative()
                    .w(px(240.))
                    .child(chooser("sound-choice", sound_label, self.menu == Some(Menu::Sound), engine.sound_source.is_none()).debug_selector(|| "sound-choice".into()).on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Sound, cx))))
                    .children(sound_menu),
            )
            .child("on")
            .child(
                div()
                    .relative()
                    .w(px(220.))
                    .child(chooser("device-choice", device_label, self.menu == Some(Menu::Device), false).on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Device, cx))))
                    .children(device_menu),
            )
            .children(engine.sound_error.clone().map(|e| div().text_color(Theme::warning()).child(e)))
            .children(engine.notice.clone().map(|n| div().debug_selector(|| "show-notice".into()).text_color(Theme::warning()).child(n)))
            .into_any_element()
    }
}

impl Render for Station {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screens = self.screens(window, cx);
        let edited = self.edited(window, cx);
        div()
            .key_context("Station")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle_outputs))
            .on_action(cx.listener(Self::close_menu))
            .on_action(cx.listener(Self::open_show))
            .on_action(cx.listener(Self::save_show))
            .on_action(cx.listener(Self::save_show_as))
            .on_action(cx.listener(|this, _: &NudgeLeft, _, cx| this.on_nudge(-1.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeRight, _, cx| this.on_nudge(1.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeUp, _, cx| this.on_nudge(0.0, -1.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeDown, _, cx| this.on_nudge(0.0, 1.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeLeftFar, _, cx| this.on_nudge(-10.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeRightFar, _, cx| this.on_nudge(10.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeUpFar, _, cx| this.on_nudge(0.0, -10.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeDownFar, _, cx| this.on_nudge(0.0, 10.0, cx)))
            // What is held in the open adjustment's preview goes with the
            // pointer wherever in the window it is taken.
            // What is being typed in the open adjustment.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let ks = &event.keystroke;
                if !(ks.modifiers.control || ks.modifiers.platform || ks.modifiers.alt) && this.typing_key(&ks.key, ks.modifiers.shift, ks.key_char.as_deref(), cx) {
                    cx.stop_propagation();
                }
            }))
            // A press anywhere else takes what was typed.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.commit_typing(cx);
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.drag(event.position, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(Theme::editor_bg())
            .text_color(Theme::text())
            .child(self.render_title_bar(edited, cx))
            .child(div().flex_1().min_h_0().flex().child(self.render_sources(cx)).child(self.render_displays(&screens, cx)))
            .children(self.render_session_notice(cx))
            .child(self.render_status_bar(cx))
    }
}
