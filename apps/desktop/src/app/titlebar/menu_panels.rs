// The app's own panels that open from a menu: Ask Ghostex from the sidebar's menu; Extensions, Dev
// servers and Resources from the rail's ⋯ (CDXC:Sidebar 2026-12-19 on gx-core's
// `RAIL_MENU_GROUPS`). Each is a native child window hung from its menu's button,
// and each is offered only while its Settings switch (and, for the last two, the project's scope)
// says so.

use gpui::Bounds;
use gpui::Pixels;
use gpui::Window;
use gpui::px;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::native_sidebar::navigation::{
    SIDEBAR_TOP_EDGE_INSET, SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_WIDTH,
};
use crate::app::sidebar_rail::RailCard;
use crate::app::window::titlebar_panels::*;
use crate::shared_settings;

/// CDXC:Titlebar 2026-11-11 DECISION:
/// User (main menu page, Q2500 B): "we have this one but i think should be merged and remove the 3 dots from above chat". The header's trailing ⋯ button and its menu are gone; Ask Ghostex AI is a row of the sidebar menu (it sat in a Help submenu until 2026-11-12), and Extensions, Dev servers and Resources were rows of its Tools submenu until 2026-12-19, when they moved to the rail's ⋯ menu (packages/gx-core/src/sidebar_rail.rs `RAIL_MENU_PANELS`). Each row opens the same panel as before, hung from the button of the menu it is in. This supersedes the 2026-09-20 ruling that gave them one trailing ⋯ menu in the header and the 2026-09-21 Customize row (Q2501 C: no row of its own; Settings, the sidebar menu's last row, and the Extensions panel's "Browse extensions…" open that page).
/// Tips & Tricks left the (since removed) Help submenu on 2026-11-11 (CDXC:Onboarding DECISION in packages/gx-core/src/sidebar_menu/navigation.rs); its tips are a card on new chats.
/// What stands from 2026-09-21: every row opens its overlay rather than a view tab ("i dont like that they are opening as full tabs in the right side view panel"), a blank Browser tab does not list the dev servers, an item switched off in Settings or scoped away from this project is not listed at all, and Ask Ghostex and Resources stay app-wide: a Settings switch each, never scoped away from a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppMenuPanel {
    AskGhostex,
    Resources,
    DevServers,
    Extensions,
}

impl AppMenuPanel {
    /// The panel a menu row names (`MENU_PANEL_*` in gx-core).
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            ghostex_gx_core::MENU_PANEL_HELP => Some(Self::AskGhostex),
            ghostex_gx_core::MENU_PANEL_RESOURCES => Some(Self::Resources),
            ghostex_gx_core::MENU_PANEL_DEV_SERVERS => Some(Self::DevServers),
            ghostex_gx_core::MENU_PANEL_EXTENSIONS => Some(Self::Extensions),
            _ => None,
        }
    }

    /// The Settings switch and the view scope key that decide whether the panel is offered.
    fn visibility_gate(self) -> (&'static str, &'static str) {
        match self {
            Self::AskGhostex => (HELP_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY, "help"),
            Self::Resources => (RESOURCES_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY, "resources"),
            Self::DevServers => (
                DEV_SERVERS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY,
                "devServers",
            ),
            Self::Extensions => (
                EXTENSIONS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY,
                "extensionsButton",
            ),
        }
    }

    /// Ask Ghostex and Resources belong to the app rather than to a project, so only
    /// their Settings switch can take them away, never a view scope.
    fn app_wide(self) -> bool {
        matches!(self, Self::AskGhostex | Self::Resources)
    }

    pub(crate) fn popup_kind(self) -> GpuiTitlebarPopupKind {
        match self {
            Self::AskGhostex => GpuiTitlebarPopupKind::Help,
            Self::Resources => GpuiTitlebarPopupKind::Resources,
            Self::DevServers => GpuiTitlebarPopupKind::RemoteSites,
            Self::Extensions => GpuiTitlebarPopupKind::Extensions,
        }
    }
}

impl GhostexGpuiApp {
    /// Whether the sidebar's menu lists this panel right now.
    fn sidebar_menu_panel_shown(&self, panel: AppMenuPanel) -> bool {
        let (settings_key, official_extension_id) = panel.visibility_gate();
        if panel.app_wide() {
            !shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get(settings_key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        } else {
            !self.titlebar_button_hidden(settings_key, official_extension_id)
        }
    }

    /// The same for a menu row's panel id. The sidebar's menu asks when it opens
    /// (`native_sidebar_more_menu_now`), since the menu itself is built without the switches.
    pub(crate) fn sidebar_menu_panel_offered(&self, panel_id: &str) -> bool {
        AppMenuPanel::from_id(panel_id).is_some_and(|panel| self.sidebar_menu_panel_shown(panel))
    }

    /// Where a panel of the sidebar's menu hangs from: the menu button, where it was last drawn.
    ///
    /// CDXC:Titlebar 2026-11-11 WHY:
    /// The button is drawn by the docked sidebar and by the sidebar that slides out while it is hidden, at the same place in the window, so a panel opened from either (the slid-out sidebar leaves once the pointer does) keeps the place its row was picked from. Only a window whose sidebar has not been drawn yet has no such place (the Ask Ghostex hotkey with the sidebar hidden since the window opened): the panel then opens at the window's top left, where the top row's first button would be, rather than waiting for a button that may never be drawn.
    pub(crate) fn sidebar_menu_panel_trigger_bounds(&self) -> Bounds<Pixels> {
        self.native_sidebar
            .more_button_bounds
            .get()
            .unwrap_or_else(|| Bounds {
                origin: gpui::point(px(SIDEBAR_TOP_EDGE_INSET), px(SIDEBAR_TOP_EDGE_INSET)),
                size: gpui::size(
                    px(SIDEBAR_TOP_ROW_BUTTON_WIDTH),
                    px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT),
                ),
            })
    }

    /// Opens a menu row's panel. The gate is asked again because the row and the click are a
    /// frame apart.
    pub(crate) fn open_sidebar_menu_panel(
        &mut self,
        panel_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let trigger_bounds = self.sidebar_menu_panel_trigger_bounds();
        self.open_menu_panel_at(panel_id, trigger_bounds, window, cx);
    }

    /// The same for a row of the rail's ⋯ menu: the panel opens beside ⋯, level with it, where the
    /// menu was.
    pub(crate) fn open_rail_menu_panel(
        &mut self,
        panel_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let trigger_bounds = match self.sidebar_rail.more_bounds.get() {
            Some(more) => Bounds {
                origin: gpui::point(more.right() + px(HEADER_MENU_TRIGGER_GAP), more.top()),
                // No height: the panel starts level with ⋯ rather than below it.
                size: gpui::size(px(0.0), px(0.0)),
            },
            None => self.sidebar_menu_panel_trigger_bounds(),
        };
        self.open_menu_panel_at(panel_id, trigger_bounds, window, cx);
        if let Some(panel) = AppMenuPanel::from_id(panel_id) {
            self.sidebar_rail_card_opened(RailCard::Panel(panel.popup_kind()));
        }
    }

    fn open_menu_panel_at(
        &mut self,
        panel_id: &str,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(panel) = AppMenuPanel::from_id(panel_id) else {
            return;
        };
        if !self.sidebar_menu_panel_shown(panel) {
            return;
        }
        if panel == AppMenuPanel::Resources {
            self.resources_popup_machine_id = None;
        }
        self.set_gpui_titlebar_popup_open(
            panel.popup_kind(),
            true,
            Some(trigger_bounds),
            window,
            cx,
        );
    }

    /// Opens the Resources popup targeting `machine_id` (this computer or a connected remote
    /// computer), used when clicking a "Memory low on <computer>" notice (W582, Q1778).
    pub(crate) fn open_resources_panel_for_machine(
        &mut self,
        machine_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let wanted =
            (machine_id != ghostex_gx_core::LOCAL_MACHINE_ID).then(|| machine_id.to_string());
        if self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Resources) {
            if self.resources_popup_machine_id == wanted {
                return;
            }
            self.close_gpui_titlebar_popup(Some(GpuiTitlebarPopupKind::Resources), window, cx);
        }
        self.resources_popup_machine_id = wanted;
        let trigger_bounds = self.sidebar_menu_panel_trigger_bounds();
        self.set_gpui_titlebar_popup_open(
            GpuiTitlebarPopupKind::Resources,
            true,
            Some(trigger_bounds),
            window,
            cx,
        );
    }
}
