//! What swaps the sidebar between the projects and the Hermes bots (the rail's Hermes button,
//! app/sidebar_rail/), and the gateway dot a bot row draws in place of a project's status.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, rgb,
};
use gpui_component::h_flex;
use serde_json::json;

use super::appearance::SidebarAppearance;
use super::model::NativeSidebarGroup;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

impl GhostexGpuiApp {
    /// Swaps the list, and brings the bot projects up to date on the way into Bots.
    pub(crate) fn toggle_native_sidebar_bots_mode(&mut self, cx: &mut gpui::Context<Self>) {
        let entering = !self
            .native_sidebar
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.bots_mode);
        self.dispatch_native_sidebar_ui(
            json!({"type": "setSidebarMode", "mode": if entering { "bots" } else { "projects" }}),
            cx,
        );
        if entering {
            self.gx_store_sync_bot_projects(cx);
        }
    }

    /// Swaps the list between the projects and only Autopilot's rows (the rail's Autopilot
    /// button, CDXC:Autopilot 2026-12-05 in gx-core sidebar_view/chief.rs).
    pub(crate) fn toggle_native_sidebar_autopilot_mode(&mut self, cx: &mut gpui::Context<Self>) {
        let entering = !self
            .native_sidebar
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.autopilot_mode);
        self.dispatch_native_sidebar_ui(
            json!({"type": "setSidebarMode", "mode": if entering { "autopilot" } else { "projects" }}),
            cx,
        );
    }
}

impl GhostexGpuiApp {
    /// Swaps the list between the projects and the GBots space (the rail's GBots button,
    /// CDXC:GBots 2026-12-10 in gx-core sidebar_view/gbots.rs).
    pub(crate) fn toggle_native_sidebar_gbots_mode(&mut self, cx: &mut gpui::Context<Self>) {
        let entering = !self
            .native_sidebar
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.gbots_mode);
        self.dispatch_native_sidebar_ui(
            json!({"type": "setSidebarMode", "mode": if entering { "gbots" } else { "projects" }}),
            cx,
        );
    }
}

impl GhostexGpuiApp {
    /// The New bot row after the last bot, laid out like the bot rows and the Automations row
    /// (automations_row.rs) so they line up. It opens the New bot dialog.
    ///
    /// CDXC:Bots 2026-11-12 DECISION:
    /// User: "Yes, add it" to a New bot button in the Bots list that asks for a name and creates the Hermes profile. The Bots list has no header of its own to hold a "+", so New bot is a row at the end of the list, the way + New group ends the bot feed's groups.
    pub(crate) fn render_native_sidebar_new_bot_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        h_flex()
            .id("native-sidebar-new-bot-row")
            .role(gpui::Role::Button)
            .aria_label("New bot")
            .h(px(30.0 * scale))
            .ml(px(21.0 * scale))
            .mr(px(8.0 * scale))
            .mb(px(10.0 * scale))
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(10.0 * scale))
            .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
            .cursor_default()
            .text_color(appearance.muted)
            .hover(|row| row.bg(appearance.session_hover))
            .child(titlebar_svg_icon(
                "titlebar/plus.svg",
                16.0 * scale,
                appearance.muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::LIGHT)
                    .child(ghostex_i18n::tr("New bot")),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.open_gpui_new_bot_modal(cx);
            }))
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    "new-bot",
                    super::focus_order::SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }
}

impl NativeSidebarGroup {
    /// The Hermes profile of a bot's group, and `None` on every other group (gx_store/sidebar_snapshot.rs).
    pub(crate) fn bot_profile(&self) -> Option<&str> {
        self.project_context.as_ref()?.get("botProfile")?.as_str()
    }

    /// Whether the bot's gateway runs, and `None` on every group that is not a bot's: the snapshot
    /// sets `botGatewayRunning` on bot projects only (gx_store/sidebar_snapshot.rs).
    pub(crate) fn bot_gateway_running(&self) -> Option<bool> {
        self.project_context
            .as_ref()?
            .get("botGatewayRunning")?
            .as_bool()
    }

    /// The bot row's status, and `None` on every group that is not a bot's.
    pub(crate) fn bot_status(&self) -> Option<BotStatus> {
        self.bot_gateway_running().map(|running| {
            if running {
                BotStatus::HermesRunning
            } else {
                BotStatus::Stopped
            }
        })
    }
}

/// What a bot row's dot says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BotStatus {
    /// A Hermes bot whose gateway runs.
    HermesRunning,
    /// A stopped gateway.
    Stopped,
}

/// The Hermes agent's own mark color, the one its tabs and launcher rows draw.
pub(crate) fn hermes_color() -> gpui::Hsla {
    rgb(workspace_tab_agent_icon_accent_color("hermes-agent")).into()
}

/// CDXC:Bots 2026-09-26 DECISION:
/// User: a bot row shows a letter tile in Hermes yellow and a gateway dot (green running, grey stopped) instead of a project's icon, git stats and status counts, so bots read as bots.
/// The tile and the dot are drawn by project_header.rs.
pub(crate) fn bot_status_dot(status: BotStatus, appearance: &SidebarAppearance) -> AnyElement {
    let scale = appearance.scale;
    div()
        .size(px(7.0 * scale))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(match status {
            BotStatus::HermesRunning => 0x4ade80,
            BotStatus::Stopped => 0x64748b,
        }))
        .into_any_element()
}
