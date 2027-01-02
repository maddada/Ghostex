//! What each rail icon shows and does in the desktop app. The web build has its own
//! (apps/gpui-web/src/app/web_host/sidebar_rail.rs) for the items a page can open.

use ghostex_gx_core::sidebar_rail::GBOTS_PLACE;
use gpui::Window;
use serde_json::json;

use super::model::{RailExtensionView, RailItemState, RailLinkPin};
use crate::GhostexGpuiApp;
use crate::app::claude_web::{TakeoverPage, WebPlace};
use crate::app::model::GpuiAppModalKind;
use crate::app::native_sidebar::actions::NativeSidebarAction;
use crate::app::window::GpuiTitlebarPopupKind;

/// What hangs beside a rail button without being a menu of the rail's (native_sidebar/menus.rs).
#[derive(Clone, Copy)]
pub(crate) enum RailCard {
    /// A panel of ⋯'s (titlebar/menu_panels.rs).
    Panel(GpuiTitlebarPopupKind),
    ThemeEditor,
}

/// Whether another computer is saved in Settings › Devices.
fn remote_computer_saved() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|machines| !machines.is_empty())
}

fn rail_web_place(key: &str) -> Option<WebPlace> {
    match key {
        "claude" => Some(WebPlace::Claude),
        "grok" => Some(WebPlace::Grok),
        "codexWeb" => Some(WebPlace::Codex),
        "hermesWeb" => Some(WebPlace::Hermes),
        _ => None,
    }
}

impl GhostexGpuiApp {
    /// What item `key` shows now: whether it applies here and whether its page or view is on screen.
    pub(crate) fn sidebar_rail_item_state(&self, key: &str, cx: &gpui::App) -> RailItemState {
        let mut state = self.sidebar_rail_item_state_in_work_area(key, cx);
        // Turned off from ⋯ (off.rs): neither the rail nor ⋯ has it, whether or not it is pinned.
        if super::rail_item_off(key) {
            state.available = false;
        }
        // Islands is where the pages go, so none of them is on screen.
        if self.islands_on()
            && (rail_web_place(key).is_some()
                || matches!(
                    key,
                    "usage"
                        | "storage"
                        | "library"
                        | "mediaGen"
                        | "achievements"
                        | "livePages"
                        | "agentsHub"
                        | "allAutomations"
                ))
        {
            state.showing = false;
        }
        state
    }

    fn sidebar_rail_item_state_in_work_area(&self, key: &str, cx: &gpui::App) -> RailItemState {
        let mut state = RailItemState::default();
        let snapshot = self.native_sidebar.snapshot.as_ref();
        if let Some(place) = rail_web_place(key) {
            state.available = place.enabled() && self.titlebar_mode_available(place.mode());
            state.showing = self.web_place_on() == Some(place);
            return state;
        }
        match key {
            // Settings and the compact Theme editor are windows over the app, never a view on the
            // rail, so neither shows as on (CDXC:Sidebar 2026-11-25 on gx-core `RAIL_FOOT_ITEM`).
            // Devices opens Settings on its page (CDXC:RemoteMachines 2026-12-14 in
            // settings_modal/shell.rs `DevicesPage`), so like Settings it never shows as on.
            // Docs is a window of its own like Settings (CDXC:GhostexDocs 2026-12-18 in gx-core
            // sidebar_rail.rs), so it never shows as on either.
            "search" | "commands" | "settings" | "theme" | "remote" | "docs" => {
                state.available = true
            }
            // Drawn while another computer is saved (CDXC:RemoteScreen 2026-12-14 in gx-core
            // sidebar_rail.rs); its menu says which ones have Remote screen on.
            "remoteScreen" => {
                state.available = remote_computer_saved();
                #[cfg(not(ghostex_web))]
                {
                    state.available |= self.linked_computers().next().is_some();
                }
            }
            // The Usage takeover (app/window/usage_window/): on while it is on screen.
            "usage" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::Usage);
            }
            // The Storage page (app/native_storage/), drawn while the Storage scanner is installed
            // on this computer (CDXC:Storage 2026-12-16 in gx-core sidebar_rail.rs) and, before
            // that, while its page is open from ⋯ to install it, so the button can leave it.
            "storage" => {
                state.showing = self.takeover_page_on() == Some(TakeoverPage::Storage);
                state.available =
                    crate::app::native_storage::storage_installed_here(cx) || state.showing;
            }
            "library" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::Library);
            }
            // The Library with Media Gen on.
            "mediaGen" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::MediaGen);
            }
            "achievements" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::Achievements);
            }
            "livePages" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::LivePages);
            }
            "agentsHub" => {
                state.available = true;
                state.showing = self.takeover_page_on() == Some(TakeoverPage::AgentsHub);
            }
            // The two kinds of window (gx-core `RAIL_FLOW_ITEM`): one of them is always on.
            "classic" => {
                state.available = self.islands_offered();
                state.showing = !self.islands_on();
            }
            "flow" => {
                state.available = self.islands_offered();
                state.showing = self.islands_on();
            }
            "allPanes" => {
                state.available = self.islands_on();
                state.showing = self.islands_overview_shown(cx);
            }
            "allAutomations" => {
                state.available = ghostex_gx_core::sidebar_rail::rail_item_ready(key);
                state.showing = self.takeover_page_on() == Some(TakeoverPage::AllAutomations);
            }
            "hermes" => {
                state.available = snapshot.is_some_and(|snapshot| snapshot.bots_enabled);
                state.showing = snapshot.is_some_and(|snapshot| snapshot.bots_mode);
            }
            // CDXC:Autopilot 2026-12-05 DECISION in gx-core sidebar_view/chief.rs
            // `split_autopilot_rows`: shown while some computer has an Autopilot row; on while the
            // sidebar shows only those rows; a dot while one of them needs the user.
            "autopilot" => {
                state.available = snapshot.is_some_and(|snapshot| snapshot.autopilot_available);
                state.showing = snapshot.is_some_and(|snapshot| snapshot.autopilot_mode);
                state.dot = snapshot.is_some_and(|snapshot| snapshot.autopilot_needs_you);
            }
            "voiceCall" => {
                state.available = crate::app::voice_agent::voice_agent_on();
                state.showing = self.voice_agent.active();
            }
            "freefall" => {
                state.available = crate::app::freefall::freefall_on();
                state.showing = self.freefall.active();
            }
            // CDXC:HeyGhostex 2026-12-27 in app/hey_ghostex/rail.rs: lit while it listens.
            "heyGhostex" => {
                state.available = crate::app::hey_ghostex::rail::supported();
                state.showing = crate::app::hey_ghostex::rail::now()
                    == crate::app::hey_ghostex::rail::Now::Listens;
            }
            _ => {}
        }
        state
    }

    /// The pinned link `key` (`link:<id>`) as its rail button shows it, while the link is saved.
    pub(crate) fn sidebar_rail_link_pin(&self, key: &str) -> Option<RailLinkPin> {
        let id = ghostex_gx_core::sidebar_rail::rail_link_pin_id(key)?;
        let link = crate::app::custom_links::saved_custom_link(id)?;
        let icon = link.icon.as_deref().map(|icon_id| {
            crate::app::helpers::gpui_sidebar_command_icon_asset_path(Some(icon_id))
        });
        let image = if icon.is_some() {
            None
        } else {
            crate::browser_favicon_cache_lookup(&link.url, None).map(|favicon| favicon.image)
        };
        let showing = !self.islands_on()
            && self.web_place_on() == Some(WebPlace::Link)
            && crate::app::custom_links::custom_link_page_link()
                .is_some_and(|showing| showing.id == link.id);
        Some(RailLinkPin {
            label: link.label(),
            id: link.id,
            icon,
            image,
            showing,
        })
    }

    /// Every enabled app-wide extension with a side panel view this project can show, by title:
    /// the rail's Extensions rows in ⋯ (CDXC:Sidebar 2026-12-10 on gx-core
    /// `RAIL_EXTENSION_PIN_PREFIX`).
    pub(crate) fn sidebar_rail_extension_views(&self) -> Vec<RailExtensionView> {
        let mut views: Vec<RailExtensionView> = self
            .extensions_snapshot
            .installed
            .keys()
            .filter_map(|id| self.sidebar_rail_extension_view(id))
            .collect();
        views.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        views
    }

    /// The pinned extension view `key` (`ext:<id>`) while its extension is on and its view can
    /// open here; a pin of one that is off, hidden here or uninstalled is not drawn.
    pub(crate) fn sidebar_rail_extension_pin(&self, key: &str) -> Option<RailExtensionView> {
        let id = ghostex_gx_core::sidebar_rail::rail_extension_pin_id(key)?;
        self.sidebar_rail_extension_view(id)
    }

    fn sidebar_rail_extension_view(&self, id: &str) -> Option<RailExtensionView> {
        let extension_id = crate::ExtensionId::new(id)?;
        let mode = crate::TitlebarMode::Extension(extension_id);
        if !self.extension_view_installed(extension_id) || !self.titlebar_mode_available(mode) {
            return None;
        }
        // A project extension launches from the work area header only; its saved rail pin is
        // kept but not drawn (CDXC:Sidebar 2026-12-10 on gx-core `RAIL_EXTENSION_PIN_PREFIX`).
        // A side panel the snapshot has not listed yet is a sidebar extension's: app-wide.
        let extension = self.extensions_snapshot.installed.get(id);
        if extension.is_some_and(|extension| {
            extension.scope != crate::app::extensions::GpuiExtensionScope::App
        }) {
            return None;
        }
        Some(RailExtensionView {
            id: id.to_string(),
            title: self.extension_view_title(extension_id),
            image: extension.map(|extension| extension.icon_image.clone()),
            showing: self.active_mode == mode && !self.islands_on(),
        })
    }

    /// A click on a pinned extension view, or its ⋯ row: opens or focuses its view in the side
    /// panel, through the same path as `ghostex extensions open` (app/extensions/open_view.rs).
    pub(crate) fn run_sidebar_rail_extension(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(extension_id) = crate::ExtensionId::new(id) else {
            return;
        };
        let mode = crate::TitlebarMode::Extension(extension_id);
        if self.active_mode == mode && !self.islands_on() {
            self.focus_project_editor_surface(mode, window, cx);
            return;
        }
        if let Err(error) = self.open_extension_view_in_side_panel(
            id,
            crate::app::extensions::open_view::ExtensionViewOpen::clicked(None, None),
            cx,
        ) {
            log::warn!("Rail: could not open the extension view {id}: {error}");
        }
    }

    /// A click on a pinned link: its page opens, or closes when it is the one showing.
    pub(crate) fn run_sidebar_rail_link(
        &mut self,
        id: &str,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let showing = !self.islands_on()
            && self.web_place_on() == Some(WebPlace::Link)
            && crate::app::custom_links::custom_link_page_link()
                .is_some_and(|showing| showing.id == id);
        if showing {
            self.turn_claude_off(cx);
        } else {
            self.open_custom_link(id, cx);
        }
    }

    /// The Remote screen button's menu (CDXC:RemoteScreen 2026-12-14 in gx-core sidebar_rail.rs):
    /// the computers whose screen opens now, then the ones that are off but can be turned on from
    /// here, then Configure (Remote screen's settings).
    fn remote_screen_rail_menu(&self) -> serde_json::Value {
        let mut items = vec![json!({"label": "Remote screen", "heading": true})];
        let open = self.remote_screen_open_machines();
        for (id, name) in &open {
            items.push(json!({"label": name, "icon": "device-desktop", "command": {"type": "openRemoteScreen", "machineId": id}}));
        }
        let mut off: Vec<(String, String)> = self
            .remote_screen_turn_on_machines()
            .into_iter()
            .map(|id| {
                let name = crate::app::helpers::gpui_remote_machine_name_from_settings(&id)
                    .unwrap_or_else(|| id.clone());
                (id, name)
            })
            .collect();
        off.sort_by(|a, b| a.1.cmp(&b.1));
        for (id, name) in &off {
            let turning_on = self.remote_screen_turning_on(id);
            items.push(json!({
                "label": name,
                "icon": "device-desktop",
                // The shared menu draws a suffix as given, so it is translated here.
                "suffix": ghostex_i18n::tr(if turning_on { "Turning on…" } else { "Turn on" }),
                "disabled": turning_on,
                "command": {"type": "turnOnRemoteScreen", "machineId": id},
            }));
        }
        #[cfg(not(ghostex_web))]
        for (_, name, _) in self.linked_computers() {
            items.push(json!({"label":name,"suffix":"Connect for screen access…","command":{"type":"connectForScreen"}}));
        }
        if items.len() == 1 {
            items.push(json!({"label": "No computer has Remote screen on", "disabled": true}));
        }
        items.push(json!({"separator": true}));
        // CDXC:RemoteScreen 2026-12-15 DECISION: User: "instead of the "Remote screen settings" label, make it say "Configure" with a gear icon"; it opens Settings › Devices on its Remote screen page.
        items.push(json!({"label": "Configure", "icon": "settings", "command": {"type": "remoteScreenSettings"}}));
        serde_json::Value::Array(items)
    }

    /// Shows the page or panel `key` (gx-core `EXTENSION_PLACES`); one that is on screen stays.
    pub(crate) fn open_extension_place(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(view) = key.strip_prefix(ghostex_gx_core::sidebar_rail::SIDE_PANEL_VIEW_PLACE) {
            self.open_built_in_view_place(view, cx);
            return;
        }
        let page = match key {
            "storage" => TakeoverPage::Storage,
            "library" => TakeoverPage::Library,
            "mediaGen" => TakeoverPage::MediaGen,
            "achievements" => TakeoverPage::Achievements,
            "livePages" => TakeoverPage::LivePages,
            "allAutomations" => TakeoverPage::AllAutomations,
            GBOTS_PLACE => {
                self.show_native_sidebar_gbots(true, cx);
                return;
            }
            _ => {
                match ghostex_gx_core::sidebar_rail::rail_item(key) {
                    Some(item) if self.sidebar_rail_item_state(item.key, cx).showing => {}
                    Some(item) => self.run_sidebar_rail_item(item.key, None, window, cx),
                    None => self.open_rail_menu_panel(key, window, cx),
                }
                return;
            }
        };
        self.show_takeover_page(page, cx);
    }

    /// Opens the side panel view of the built-in extension `id` for the project on screen.
    fn open_built_in_view_place(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let scope_key = crate::app::view_scopes::official_view_scope_key(id);
        let opened = self.in_strip_project(|app| {
            let mode = app
                .view_picker_modes()
                .into_iter()
                .map(|item| item.mode)
                .find(|mode| match mode {
                    // The one built-in view without a scope: it is the same in every project.
                    crate::TitlebarMode::BotFeed => id == "botAutomations",
                    mode => app.titlebar_mode_view_scope_key(*mode).as_ref() == Some(&scope_key),
                });
            mode.is_some_and(|mode| app.activate_mode(mode, cx))
        });
        if opened {
            cx.notify();
            return;
        }
        let has_project = self.in_strip_project(|app| {
            app.project_scoped_workarea_availability()
                .titlebar_mode_available(crate::TitlebarMode::Changes)
        });
        let (title, text) = if has_project {
            (
                "Not set up for this project",
                "Set it up on its card in Settings > Extensions, or open another project.",
            )
        } else {
            (
                "Open a project first",
                "This view shows one project. Open a project, then press Open again.",
            )
        };
        self.dispatch_gpui_sidebar_toast("info", title, text, cx);
    }

    /// A click on item `key`, on the rail or its ⋯ menu.
    pub(crate) fn run_sidebar_rail_item(
        &mut self,
        key: &'static str,
        press: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(place) = rail_web_place(key) {
            self.toggle_web_place(place, window, cx);
            return;
        }
        let sidebar_action = |action: &str| json!({"type": "sidebarAction", "action": action});
        match key {
            "search" => self.dispatch_native_sidebar_ui(sidebar_action("search"), cx),
            "commands" => self
                .dispatch_native_sidebar_ui(sidebar_action(ghostex_gx_core::COMMANDS_ACTION), cx),
            "agentsHub" => self.toggle_takeover_page(TakeoverPage::AgentsHub, window, cx),
            "classic" => self.choose_window_kind(false, cx),
            // In Flow already, and no Classic to go to: not even the notice about the way back.
            "flow" if self.islands_on() && !self.flow_button_goes_to_classic() => {}
            "flow" => self.choose_window_kind(!self.flow_button_goes_to_classic(), cx),
            "allPanes" => self.toggle_islands_overview(cx),
            "allAutomations" => self.toggle_takeover_page(TakeoverPage::AllAutomations, window, cx),
            "remote" => self.toggle_remote_from_rail(window, cx),
            "remoteScreen" => {
                let anchor = self
                    .sidebar_rail
                    .item_bounds("remoteScreen")
                    .get()
                    .or(self.sidebar_rail.more_bounds.get());
                if let Some(anchor) = anchor {
                    let menu = self.remote_screen_rail_menu();
                    Self::show_native_rail_menu(
                        &menu,
                        anchor,
                        Some((format!("rail:{key}"), press)),
                        window,
                        cx,
                    );
                }
            }
            "hermes" => self.toggle_native_sidebar_bots_mode(cx),
            "autopilot" => self.toggle_native_sidebar_autopilot_mode(cx),
            "voiceCall" => self.toggle_voice_agent_conversation(cx),
            "freefall" => self.toggle_freefall(cx),
            "heyGhostex" => self.toggle_hey_ghostex_from_rail(cx),
            "usage" => self.toggle_usage_takeover(cx),
            "storage" => self.toggle_takeover_page(TakeoverPage::Storage, window, cx),
            "library" => self.toggle_takeover_page(TakeoverPage::Library, window, cx),
            "mediaGen" => self.toggle_takeover_page(TakeoverPage::MediaGen, window, cx),
            "achievements" => self.toggle_takeover_page(TakeoverPage::Achievements, window, cx),
            "livePages" => self.toggle_takeover_page(TakeoverPage::LivePages, window, cx),
            "docs" => self.open_docs_window(None, None, cx),
            // The ☰ menu's Settings row and the Settings hotkey open it the same way.
            "settings" => {
                self.open_app_modal_from_bridge(json!({ "modal": "settings", "type": "open" }), cx)
            }
            // Beside the pinned Theme button that was clicked (render.rs), or beside ⋯ for its
            // menu's Theme row; the editor keeps inside the window (native_app_modal_lifecycle.rs).
            "theme" => {
                if self.sidebar_rail.theme_editor_anchor.get().is_none() {
                    self.sidebar_rail
                        .theme_editor_anchor
                        .set(self.sidebar_rail.more_bounds.get());
                }
                self.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx);
                self.sidebar_rail_card_opened(RailCard::ThemeEditor);
            }
            _ => {}
        }
    }

    /// `card` was opened beside a rail button: the opened icons stay for as long as it is there.
    pub(crate) fn sidebar_rail_card_opened(&mut self, card: RailCard) {
        self.sidebar_rail.fold.card = Some(card);
    }

    /// Whether that card is still open. Once it is not, the same one opened from elsewhere is
    /// none of the rail's.
    pub(crate) fn sidebar_rail_card_open(&mut self) -> bool {
        let open = match self.sidebar_rail.fold.card {
            Some(RailCard::Panel(kind)) => self.titlebar_popup_menu_open(kind),
            Some(RailCard::ThemeEditor) => {
                self.native_app_modal_kind() == Some(GpuiAppModalKind::ThemeEditor)
            }
            None => false,
        };
        if !open {
            self.sidebar_rail.fold.card = None;
        }
        open
    }

    /// The panel the rail floated in is gone, and never says that the pointer left it.
    pub(crate) fn sidebar_rail_panel_closed(&mut self) {
        self.sidebar_rail.fold.rail_hovered = false;
        self.sidebar_rail.fold.pointer_on = false;
        self.sidebar_rail.reveal_held = false;
        self.sidebar_rail.reveal_half = None;
        self.sidebar_rail.tooltip = Default::default();
    }

    pub(crate) fn sidebar_rail_hovered(&self) -> bool {
        self.sidebar_rail.fold.rail_hovered
    }

    /// The pointer left the rail or the column.
    pub(crate) fn sidebar_rail_reveal_left(&mut self, cx: &mut gpui::Context<Self>) {
        self.sidebar_rail.reveal_held = false;
        self.sidebar_rail_reveal_hover(None, cx);
    }

    /// Nothing floats out until the pointer has left what it is on.
    pub(crate) fn hold_sidebar_rail_reveal(&mut self) {
        self.sidebar_rail.reveal_held = true;
        self.sidebar_rail.reveal_generation += 1;
        self.sidebar_rail.reveal_half = None;
    }

    /// The pointer is on the rail's top half (`Some(true)`), its bottom half (`Some(false)`) or
    /// off it (`None`, also on a press). Resting `RAIL_REVEAL_DWELL` on a half while the sidebar is
    /// hidden floats out what the left edge's same half does (`floating_reveal_edge_want`).
    ///
    /// CDXC:Sidebar 2026-11-21 DECISION:
    /// User (Q4322): "top half when sidebar is hidden shows the sidebar, bottom half shows the chat". With the rail on and the sidebar hidden, resting on the rail's top half floats out the sidebar exactly as the left edge's hover does (`arm_floating_reveal_from_strip`): the same panel, slide, grace and dismissal; the panel's keep zone runs from the window's left edge, so the rail and the panel keep it out, and the pointer can move onto it. It waits a short dwell first (coordinator: "the reveal shouldn't fight clicks on icons"), so a click or a passing pointer opens nothing and icons keep their tooltips; a press on the rail starts the wait again. The bottom half is "the chat": the sidebar has no chat view of its own (the rail's Claude and Grok Bot open full-window pages), so, coordinator's call, the rail mirrors the left edge's halves (`floating_reveal_edge_want`): the bottom half floats the Agents Panel while an expanded view has folded it away, and while it is on screen the whole rail floats the sidebar.
    pub(crate) fn sidebar_rail_reveal_hover(
        &mut self,
        top_half: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        const RAIL_REVEAL_DWELL: std::time::Duration = std::time::Duration::from_millis(300);
        if self.sidebar_rail.reveal_half == top_half {
            return;
        }
        self.sidebar_rail.reveal_half = top_half;
        self.sidebar_rail.reveal_generation += 1;
        if std::mem::take(&mut self.sidebar_rail.reveal_armed) {
            // A panel already out leaves through its own dismissal.
            self.disarm_floating_reveal_edge();
        }
        let Some(half) = top_half else {
            return;
        };
        if self.sidebar_rail.reveal_held
            || self.floating_reveal.held.is_some()
            || !self.sidebar_layout_collapsed()
            || self.floating_reveal.panel.is_some()
            || self.sidebar_rail_holds_reveal()
        {
            return;
        }
        let generation = self.sidebar_rail.reveal_generation;
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(RAIL_REVEAL_DWELL).await;
            let _ = app.update(cx, |app, cx| {
                if app.sidebar_rail.reveal_held
                    || app.floating_reveal.held.is_some()
                    || app.sidebar_rail.reveal_generation != generation
                    || app.sidebar_rail.reveal_half != Some(half)
                    || !app.sidebar_layout_collapsed()
                    || app.floating_reveal.panel.is_some()
                    || app.sidebar_rail_holds_reveal()
                {
                    return;
                }
                app.sidebar_rail.reveal_armed = true;
                // The left edge's halves: the sidebar from the top, the Agents Panel from the
                // bottom while it is folded away, the sidebar from either otherwise.
                let want = app.floating_reveal_edge_want(half);
                app.arm_floating_reveal_from_strip(want);
                // Wakes the reveal's sweep, which opens the panel.
                cx.notify();
            });
        })
        .detach();
    }

    /// Also for the rail's opened icons (`open_sidebar_rail_fold` in fold.rs).
    ///
    /// CDXC:Sidebar 2026-12-08 WHY:
    /// User: "the rail's context menu is being hidden behind the sidebar when it's collapsed by default, then I hover and click for the menu". The hover sidebar floats in a pop-up window of its own (floating_reveal/window.rs), and a rail menu is drawn inside the main window, so no paint order there can put the menu above it. Opening a rail menu therefore slides the floating panel away (none of the rail menus' rows need the sidebar, and the menu hangs from the rail, so nothing moves under the pointer), and the rail's hover reveal waits while the menu is open so it cannot float the panel back over it. When the floating panel is drawn inside the main window instead, the menu's `deferred` priority puts it on top and this can go.
    pub(crate) fn hold_sidebar_rail_reveal_for_menu(&mut self, cx: &mut gpui::Context<Self>) {
        self.sidebar_rail.reveal_generation += 1;
        if std::mem::take(&mut self.sidebar_rail.reveal_armed) {
            self.disarm_floating_reveal_edge();
        }
        self.drop_sidebar_rail_tooltip(cx);
        // A rail that floats itself has its menu in the same window, and keeps it out.
        if !self.floating_rail_out() {
            self.close_floating_reveal(cx);
        }
    }
}
