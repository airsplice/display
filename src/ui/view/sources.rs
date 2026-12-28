//! The sources found, down the side.

use gpui::prelude::*;
use gpui::{AnyElement, Context, div, px};

use super::super::icons::Icon;
use super::super::station::Station;
use super::super::theme::Theme;
use super::super::widgets::{heading, icon, one_line};

impl Station {
    pub(super) fn render_sources(&self, cx: &mut Context<Self>) -> AnyElement {
        let engine = self.engine.read(cx);
        let rows = engine.listings.iter().enumerate().map(|(i, l)| {
            let receiving = engine.feeds.get(&l.id).is_some_and(|f| f.connected());
            let selector = format!("source {i}");
            div()
                .id(("source", i))
                .debug_selector(move || selector.clone())
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_sm()
                .child(div().size(px(6.)).flex_none().rounded_full().bg(if receiving { Theme::success() } else { Theme::border() }))
                .child(one_line(div().text_color(Theme::text())).child(l.label.clone()))
                .child(div().flex_none().text_xs().text_color(Theme::text_placeholder()).child(l.kind.label()))
        });
        div()
            .w(px(260.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(Theme::panel_bg())
            .border_r_1()
            .border_color(Theme::border())
            .child(div().px(px(12.)).pt(px(12.)).pb(px(6.)).child(heading(format!("SOURCES  {}", engine.listings.len()))))
            .child(if engine.listings.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .text_sm()
                    .text_color(Theme::text_placeholder())
                    .child(icon(Icon::Remote, px(24.), Theme::text_placeholder()))
                    .child(div().text_center().child("No sources"))
                    .into_any_element()
            } else {
                div().id("sources").flex_1().overflow_y_scroll().children(rows).into_any_element()
            })
            .into_any_element()
    }
}
