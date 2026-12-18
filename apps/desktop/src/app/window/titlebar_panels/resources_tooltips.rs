//! Rich hover tooltips for the minimal Resources panel: bold title (with optional amber tight-RAM
//! dot), short plain-language detail, and optional key-value memory breakdown rows.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, FontWeight, IntoElement, ParentElement, Render, Styled, Window,
    div, px, rgb,
};
use gpui_component::{h_flex, v_flex};

use crate::app::helpers::{chrome_color, chrome_ink, chrome_uses_light_appearance};

#[derive(Clone, Debug)]
pub(super) struct ResourceTooltipSpec {
    pub(super) title: String,
    pub(super) amber_dot: bool,
    pub(super) detail: Option<String>,
    pub(super) kv: Vec<(String, String)>,
}

impl ResourceTooltipSpec {
    pub(super) fn simple(title: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            title: title.into(),
            amber_dot: false,
            detail,
            kv: Vec::new(),
        }
    }

    pub(super) fn title_only(title: impl Into<String>) -> Self {
        Self::simple(title, None)
    }

    pub(super) fn build(self, _window: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| ResourceTooltipView { spec: self }).into()
    }
}

struct ResourceTooltipView {
    spec: ResourceTooltipSpec,
}

impl Render for ResourceTooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let light = chrome_uses_light_appearance();
        let amber = if light { rgb(0xa8790a) } else { rgb(0xd2a024) };
        let title = crate::app::screenshot_mode::masked_string(self.spec.title.clone());
        let detail = self
            .spec
            .detail
            .as_ref()
            .map(|d| crate::app::screenshot_mode::masked_string(d.clone()));
        let kv = self.spec.kv.clone();

        let has_body = detail.is_some() || !kv.is_empty();
        v_flex()
            .when(has_body, |this| this.w(px(252.0)))
            .when(!has_body, |this| this.max_w(px(252.0)))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(chrome_ink().opacity(0.12))
            .bg(chrome_color(0x262626, 0xffffff))
            .shadow_md()
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(chrome_ink().opacity(if light { 0.62 } else { 0.66 }))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(chrome_ink().opacity(if light { 0.90 } else { 0.94 }))
                    .when(self.spec.amber_dot, |this| {
                        this.child(div().flex_shrink_0().size(px(6.0)).rounded_full().bg(amber))
                    })
                    .child(title),
            )
            .when_some(detail, |this, text| {
                this.child(div().w_full().mt(px(3.0)).child(text))
            })
            .when(!kv.is_empty(), |this| {
                this.child(
                    v_flex()
                        .mt(px(5.0))
                        .gap(px(2.0))
                        .children(kv.into_iter().map(|(label, value)| {
                            h_flex()
                                .w_full()
                                .justify_between()
                                .gap(px(16.0))
                                .child(label)
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(chrome_ink().opacity(if light {
                                            0.86
                                        } else {
                                            0.90
                                        }))
                                        .child(value),
                                )
                        })),
                )
            })
    }
}
