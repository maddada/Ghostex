//! The percent ring: on the folded card, and at the rail's foot while the sidebar is hidden.

use super::super::appearance::SidebarAppearance;
use super::state::with_state;
use crate::GhostexGpuiApp;
use gpui::{
    AnyElement, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, img, px,
};

fn css(color: Hsla) -> String {
    let color = gpui::Rgba::from(color);
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("rgb({} {} {})", byte(color.r), byte(color.g), byte(color.b))
}

pub(super) fn percent_ring(
    percent: u8,
    size: f32,
    stroke: f32,
    appearance: &SidebarAppearance,
) -> AnyElement {
    let ink = css(appearance.foreground);
    let middle = size / 2.0;
    let radius = middle - stroke / 2.0 - 0.5;
    let around = 2.0 * std::f32::consts::PI * radius;
    let done = around * f32::from(percent) / 100.0;
    let circle = |extra: String| {
        format!(
            r#"<circle cx="{middle}" cy="{middle}" r="{radius}" fill="none" stroke="{ink}" stroke-width="{stroke}" {extra}/>"#
        )
    };
    let track = circle(r#"stroke-opacity=".18""#.into());
    let part = if percent == 0 {
        String::new()
    } else {
        circle(format!(
            r#"stroke-dasharray="{done} {around}" transform="rotate(-90 {middle} {middle})""#
        ))
    };
    let url = format!(
        r#"data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">{track}{part}</svg>"#
    );
    div()
        .flex_shrink_0()
        .size(px(size))
        .children(super::super::images::sidebar_image(&url).map(|image| img(image).size(px(size))))
        .into_any_element()
}

impl GhostexGpuiApp {
    /// The percent the rail shows: only with the sidebar hidden and steps left.
    pub(crate) fn getting_started_rail_percent(&self, cx: &mut gpui::Context<Self>) -> Option<u8> {
        if !self.sidebar_layout_collapsed() || self.docked_sidebar_sliding() {
            return None;
        }
        self.keep_getting_started_fresh(cx);
        with_state(|state| {
            let board = state.board.as_ref()?;
            (!board.ended()).then(|| board.percent())
        })
    }

    /// The ring as a rail button; a press shows the sidebar with the card open.
    pub(crate) fn render_getting_started_rail_ring(
        &self,
        percent: u8,
        size: f32,
        radius: f32,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let hover = appearance.hover;
        div()
            .id("ghostex-gpui-sidebar-rail-getting-started")
            .role(gpui::Role::Button)
            .aria_label(format!("Getting started, {percent}% done"))
            .relative()
            .flex_shrink_0()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .child(percent_ring(percent, 28.0, 2.5, appearance))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(appearance.foreground)
                    .child(percent.to_string()),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.open_getting_started_card(cx);
                app.toggle_sidebar_from_user(cx);
            }))
    }
}
