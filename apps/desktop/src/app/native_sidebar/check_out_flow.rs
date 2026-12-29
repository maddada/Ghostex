//! "Check out Flow mode" at the bottom of Classic's sidebar, which opens "Say hello to Ghostex Flow"
//! (app/flow_hello.rs) and never switches by itself.
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User: "I want to add a button in classic mode somewhere that would let me actually migrate to flow mode ... And we need to show this because we're going to take out classic mode soon and keep just flow and have that be as the default and everything", and "the button itself needs to say check out flow mode". It shows in every window that shows Classic, whether or not Flow was tried before. Its × hides it for good on this computer (one small file in Ghostex's state folder); from then on the ☰ menu has the row, and shows it once. The search has it always.
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ row), packages/gx-core/src/quick_access/commands.rs (the search).

use std::sync::Mutex;

use ghostex_gx_core::{CHECK_OUT_FLOW_ACTION, CHECK_OUT_FLOW_LABEL};
use ghostex_i18n::tr;
use ghostex_settings_catalog::Platform;
use ghostex_settings_catalog::built_in_extensions::{ISLANDS, available_on};
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use super::github_star::card_fill;
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_svg_icon;

const HIDE_LABEL: &str = "Hide it. It stays in the sidebar's menu.";
/// What the menu row says when the × points it out.
const MENU_NOTE: &str = "From now on you find it here.";

/// `None` until first read.
static HIDDEN: Mutex<Option<bool>> = Mutex::new(None);

fn hidden_file() -> std::path::PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join("check-out-flow-hidden")
}

pub(super) fn hidden() -> bool {
    let mut held = HIDDEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *held.get_or_insert_with(|| hidden_file().exists())
}

fn hide() {
    *HIDDEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(true);
    let file = hidden_file();
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&file, "hidden\n"));
    if let Err(error) = written {
        log::warn!("Could not save that Check out Flow mode is hidden: {error}");
    }
}

impl GhostexGpuiApp {
    /// This window shows Classic, on a system that has Flow.
    pub(crate) fn may_check_out_flow(&self) -> bool {
        available_on(ISLANDS, Platform::current())
            && !self.islands_on()
            && !self.is_side_panel_instance()
            && !self.gx_air_on()
    }

    pub(super) fn render_native_sidebar_check_out_flow(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self.may_check_out_flow() || hidden() {
            return None;
        }
        let scale = appearance.scale;
        let hover = appearance.hover;
        let label = tr(CHECK_OUT_FLOW_LABEL).to_string();
        let hide_label = tr(HIDE_LABEL).to_string();
        let row = self
            .native_sidebar_bottom_bar_row(
                "native-sidebar-check-out-flow",
                "titlebar/islands.svg",
                label.clone(),
                4.0,
                true,
                appearance,
            )
            .text_color(appearance.foreground)
            .bg(card_fill(appearance))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .role(gpui::Role::Button)
            .aria_label(label)
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.open_flow_hello_from_classic(cx);
            }))
            .child(
                div()
                    .id("native-sidebar-check-out-flow-hide")
                    .flex_shrink_0()
                    .size(px(20.0 * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(SIDEBAR_ROW_RADIUS * scale))
                    .cursor_pointer()
                    .hover(move |button| button.bg(hover))
                    .role(gpui::Role::Button)
                    .aria_label(hide_label.clone())
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(hide_label.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            hide();
                            app.point_out_menu_row(
                                CHECK_OUT_FLOW_ACTION,
                                tr(MENU_NOTE),
                                event.position(),
                                scale,
                                window,
                                cx,
                            );
                            cx.notify();
                        }),
                    )
                    .child(titlebar_svg_icon(
                        "titlebar/x.svg",
                        11.0 * scale,
                        appearance.muted,
                    )),
            );
        Some(row.into_any_element())
    }
}
