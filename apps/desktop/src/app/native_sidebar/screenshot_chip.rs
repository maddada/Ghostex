//! The Broadcasting chip at the foot of the sidebar, in the GPUI web build only: the web build has
//! no work area header, where the desktop shows its Broadcasting pill
//! (render/workarea_header/broadcast_pill.rs), so this chip says Broadcast mode is on there
//! (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// What the chip's tooltip says (the desktop pill's words, without the click a page can't save).
const TOOLTIP: &str = "Broadcast mode is on: emails, keys, IPs, hosts, account names and your home folder are hidden. Terminals aren't masked yet. Pictures and other apps still show.";

impl GhostexGpuiApp {
    /// The chip, while Broadcast mode is on, in the web build.
    pub(super) fn render_native_sidebar_screenshot_chip(
        &self,
        appearance: &SidebarAppearance,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if cfg!(not(ghostex_web)) || !crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        let scale = appearance.scale;
        let tone: gpui::Hsla = gpui::rgb(0xef4444).into();
        let chip = h_flex()
            .id("native-sidebar-broadcast-mode")
            .gap(px(5.0 * scale))
            .h(px(22.0 * scale))
            .px(px(8.0 * scale))
            .rounded_full()
            .border_1()
            .border_color(tone.opacity(0.5))
            .bg(tone.opacity(0.14))
            .text_size(px(11.5 * scale))
            .text_color(tone)
            .child(titlebar_svg_icon(
                "titlebar/broadcast.svg",
                12.0 * scale,
                tone,
            ))
            .child(ghostex_i18n::tr("Broadcasting"))
            .managed_tooltip(|window, cx| {
                super::link_chips::sidebar_style_tooltip(
                    ghostex_i18n::tr(TOOLTIP).to_string(),
                    window,
                    cx,
                )
            });
        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .pt(px(6.0 * scale))
                .pb(px(8.0 * scale))
                .child(chip)
                .into_any_element(),
        )
    }
}
