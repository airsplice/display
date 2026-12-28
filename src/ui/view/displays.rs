//! A card for each connected display: what it shows, and a preview.

use gpui::prelude::*;
use gpui::{AnyElement, Context, div, px, rgb};

use super::super::icons::Icon;
use super::super::picture;
use super::super::station::{Menu, Screen, Station};
use super::super::theme::Theme;
use super::super::widgets::{heading, icon, one_line};
use super::{chooser, menu_list};

impl Station {
    pub(super) fn render_displays(&self, screens: &[Screen], cx: &mut Context<Self>) -> AnyElement {
        let cx: &Context<Self> = cx;
        let engine = self.engine.read(cx);
        let cards = screens.iter().enumerate().map(|(i, s)| {
            let route = engine.route(&s.uuid).cloned();
            let picture = self.image_for(&s.uuid, cx);
            let missing = route.as_ref().is_some_and(|r| !engine.is_listed(r));
            let label = route.as_ref().map_or("None".to_string(), |r| engine.label(r));
            let open = self.menu == Some(Menu::Route(s.uuid.clone()));
            let uuid = s.uuid.clone();
            let menu = open.then(|| menu_list("route-menu", self.route_choices(route.as_ref(), cx), cx));
            let detail = if s.here { format!("{}, controls", s.size) } else { s.size.clone() };
            let selector = format!("display {i}");
            div()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(Theme::border())
                .bg(Theme::panel_bg())
                .child(
                    // The preview: what the display shows.
                    div()
                        .w_full()
                        .h(px(180.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .bg(rgb(0x000000))
                        .overflow_hidden()
                        .child(match (&picture, &route) {
                            (Some(p), _) => picture::element(p),
                            (None, Some(_)) => div().text_xs().text_color(Theme::text_placeholder()).child(if missing { "Not found" } else { "No picture" }).into_any_element(),
                            (None, None) => icon(Icon::Display, px(28.), Theme::border()).into_any_element(),
                        }),
                )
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
                        .relative()
                        .child(
                            chooser(("route-choice", i), label, open, route.is_none())
                                .debug_selector(move || selector.clone())
                                .on_click(cx.listener(move |this, _, _, cx| this.open_menu(Menu::Route(uuid.clone()), cx))),
                        )
                        .children(menu),
                )
                .when(missing, |el| el.child(div().text_xs().text_color(Theme::warning()).child("Not found")))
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
            .child(div().flex().flex_wrap().gap(px(12.)).children(cards))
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
