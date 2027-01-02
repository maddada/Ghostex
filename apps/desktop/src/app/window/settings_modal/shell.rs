//! The Settings window: the rail on the left, the search field over the content column, and the
//! active page's view (`packages/core-ui/settings-modal.tsx` (deleted 2026-10-01), layout from
//! `.ghostex-settings-shadcn .settings-modal-*` in packages/core-ui/styles.css (deleted 2026-11-06)).
use super::super::native_modal_kit::*;
use super::fields::{icon, settings_icon};
use super::model::{SettingsModalCommand, SettingsModalHost, SettingsOpenRequest, SettingsTabId};
use super::off_page::{OffPage, page_is_off};
use super::page::{CONTENT_GUTTER, CONTENT_MAX_WIDTH};
use super::palette::{SETTINGS_FONT, SettingsPalette};
use super::rail::{RailState, rail_pages, render_rail};
use super::restore::{OPEN_FORMS_SAVE_DEBOUNCE, OpenFormMemory};
use super::store::{SettingsStore, new_settings_store};
use super::tabs::open_forms::{observe_open_form, settings_tab_open_form};
use super::tabs::settings_tab_view;
use crate::app::window::visual_page_modal::frame;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, NavigationDirection,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};
use serde_json::Value;
use std::collections::HashMap;

/// The Settings base frame, `APP_MODAL_HOST_SETTINGS_WINDOW_WIDTH` x `APP_MODAL_HOST_SETTINGS_WINDOW_HEIGHT`;
/// the window opens 1188 x 875 (CDXC:Settings 2026-10-14 in app/model/app_modal_kind.rs).
pub(crate) const SETTINGS_MODAL_WIDTH: f32 = 900.0;
pub(crate) const SETTINGS_MODAL_HEIGHT: f32 = 663.0;
/// The hidden title row above the body (`.ghostex-modal-heading-bar` with an sr-only title).
const HEADING_HEIGHT: f32 = 20.0;
/// `.settings-modal-body-layout { padding: 0 1rem 1rem; gap: 1rem }`.
pub(crate) const BODY_PADDING: f32 = 16.0;

/// Draws Settings > Devices: the app owns that page's state (the connection graph, its reports
/// and each section's controls), so Settings asks the app for the open page on every frame.
///
/// CDXC:RemoteMachines 2026-12-14 DECISION: the user picked one home for computers and phones in
/// Settings, named Devices (Live page "Remote: a better home for computers and phones", A), with
/// the graph kept as its front page.
/// Its tabs are pages in the Settings list since 2026-12-24 (CDXC:Settings at `RailTier`).
/// Supersedes the 2026-12-13 rail page that Settings forwarded to.
pub(crate) type DevicesPage =
    std::rc::Rc<dyn Fn(SettingsTabId, &mut Window, &mut App) -> Option<AnyElement>>;

/// Draws the app's notices over the window's lower edge (`GpuiSettingsModalWindow::show_notices`).
pub(crate) type SettingsNotices = std::rc::Rc<dyn Fn() -> Option<AnyElement>>;

pub(crate) struct SettingsModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) request: SettingsOpenRequest,
    /// The `sidebarState` hydrate the React modal was opened with.
    pub(crate) sidebar_state: Value,
    /// The dialogs and forms Settings had open when it last closed, as stored
    /// (`OPEN_FORMS_STORAGE_KEY`); `Null` when none.
    pub(crate) open_forms: Value,
    /// Settings > Devices' page; `None` draws the Remote settings page itself (previews).
    pub(crate) devices_page: Option<DevicesPage>,
}

pub(crate) struct GpuiSettingsModalWindow {
    pub(crate) store: Entity<SettingsStore>,
    pub(crate) rail: RailState,
    pub(crate) icon_rail_scroll: ScrollHandle,
    pub(crate) rail_scroll: ScrollHandle,
    tabs: HashMap<SettingsTabId, AnyView>,
    /// What a page whose extension is off shows instead of itself.
    off_page: Option<Entity<OffPage>>,
    search_input: Entity<InputState>,
    /// The language (and the version of its downloaded file) the search box's hint is in, so a new
    /// Language, or its file arriving after the switch, redraws it (CDXC:Languages).
    search_hint_language: (ghostex_i18n::Language, Option<String>),
    focus_handle: FocusHandle,
    /// The debounced save of the pages' open forms (settings_modal/restore.rs).
    open_forms_save: Option<Task<()>>,
    /// The save of where the window was moved, once it has been still for a moment
    /// (`frame::keep_moved_frame`).
    frame_save: Option<Task<()>>,
    /// The search result row's Install Collab while it waits or runs (search_hits.rs).
    pub(crate) extension_results: super::search_hits::ExtensionResults,
    pub(crate) collab_install: super::search_hits::CollabInstallState,
    devices_page: Option<DevicesPage>,
    /// The app's notices, while this window shows them.
    notices: Option<SettingsNotices>,
    /// Set once the window's first frame is drawn: GPUI draws that frame inside `open_window`,
    /// while the app that owns the Devices page is still being updated, so the page waits a frame.
    devices_ready: bool,
    pub(super) air: super::air::AirFrame,
    /// The search words Devices' page last heard (`next_devices_search`).
    devices_query: String,
    _subscriptions: Vec<Subscription>,
}

impl GpuiSettingsModalWindow {
    pub(crate) fn new(
        config: SettingsModalConfig,
        host: SettingsModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let palette = SettingsPalette::resolve(&config.palette);
        let open_forms = OpenFormMemory::from_stored(&config.open_forms);
        let store = new_settings_store(
            host,
            palette,
            config.request,
            config.sidebar_state,
            open_forms,
            cx,
        );
        let initial_query = store.read(cx).search_query().to_string();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(ghostex_i18n::tr("Search settings"))
                .default_value(initial_query.clone())
        });
        let search_subscription = cx.subscribe_in(
            &search_input,
            window,
            |shell: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    let store = shell.store.clone();
                    store.update(cx, |store, cx| store.set_search_query(query, cx));
                }
            },
        );
        let store_subscription =
            cx.observe_in(&store, window, |shell: &mut Self, store, window, cx| {
                // Something may have been set up on the page just left (page_listing.rs).
                if store.update(cx, |store, _| store.take_optional_page_read()) {
                    super::page_listing::refresh_pages_in_use(&store, cx);
                }
                // A page that searches for the user (Theme's Related settings links) shows its query.
                let query = store.read(cx).search_query().to_string();
                if shell.search_input.read(cx).value().as_ref() != query.as_str() {
                    shell
                        .search_input
                        .update(cx, |input, cx| input.set_value(query.clone(), window, cx));
                }
                // The app draws Devices, so it shows the controls the new words match (or the
                // open page whole again once the box is empty), whichever way the words changed.
                let active = store.read(cx).active_tab();
                let draws_devices = shell.draws_devices_page(active, cx);
                if next_devices_search(&mut shell.devices_query, &query, draws_devices) {
                    store.update(cx, |store, cx| store.forward_devices_search(cx));
                }
                shell.ensure_tab_view(store.read(cx).active_tab(), window, cx);
                cx.notify();
            });
        let focus_handle = cx.focus_handle();
        if store.read(cx).request().air {
            focus_handle.focus(window, cx);
        } else {
            // Settings opens with the caret in the search field, the query (a deep link's) selected.
            search_input.update(cx, |input, cx| {
                input.focus(window, cx);
                let end = input.value().len();
                input.set_selected_range(0..end, cx);
            });
        }
        let mut shell = Self {
            store,
            rail: RailState::new(),
            icon_rail_scroll: ScrollHandle::new(),
            rail_scroll: ScrollHandle::new(),
            tabs: HashMap::new(),
            off_page: None,
            search_input,
            search_hint_language: search_hint_language(),
            focus_handle,
            open_forms_save: None,
            frame_save: None,
            extension_results: Default::default(),
            collab_install: Default::default(),
            devices_page: config.devices_page,
            notices: None,
            devices_ready: false,
            air: Default::default(),
            devices_query: initial_query.clone(),
            _subscriptions: vec![search_subscription, store_subscription],
        };
        // Runs after the update that opened the window has finished, so the app is free again.
        cx.defer_in(window, |shell, _window, cx| {
            shell.devices_ready = true;
            // Which computers are connected: for the list in the title, and for whether
            // Permissions is listed here (tabs/mac_permissions.rs).
            super::tabs::machine_picker::request_machine_states(&shell.store, cx);
            cx.notify();
        });
        // However the window goes away, the forms it had open are kept for the next open, and
        // where it was moved to just before for the next Settings window.
        cx.on_release(|shell: &mut Self, cx| {
            shell.save_open_forms(cx);
            shell.store.update(cx, |store, _| store.window_gone());
            if shell.frame_save.take().is_some() {
                frame::SETTINGS_WINDOW.save();
            }
        })
        .detach();
        // Closes only on its X or Escape (CDXC:Settings 2026-12-05 DECISION on `close`); coming
        // back to Ghostex without a click still hands it the keyboard.
        shell
            ._subscriptions
            .extend(super::super::popup_dismissal::keep_open_across_app_switch(
                window,
                cx,
                |_, _, _| {},
            ));
        // A field that closes under the caret (a row's Save, Cancel or Escape) takes the keyboard
        // with it: the window takes it back, so Escape still closes Settings.
        shell
            ._subscriptions
            .push(cx.on_focus_lost(window, |shell: &mut Self, window, cx| {
                shell.focus_handle.focus(window, cx);
            }));
        shell._subscriptions.push(cx.observe_window_bounds(
            window,
            |shell: &mut Self, window, cx| {
                if let Some(save) =
                    frame::keep_moved_frame(&frame::SETTINGS_WINDOW, window, cx, |_| true)
                {
                    shell.frame_save = Some(save);
                }
            },
        ));
        let active = shell.store.read(cx).active_tab();
        shell.ensure_tab_view(active, window, cx);
        // A deep link to a section (one of the General pages', whose page `initial_tab` already
        // picked, or Integrations' Agent skills from the ⋯ menus' Skills > Configure / Install
        // more) lands on it.
        if let Some(section) = shell.store.read(cx).request().initial_section.clone() {
            let store = shell.store.clone();
            store.update(cx, |store, cx| {
                store.scroll_to_section(active, &section, cx)
            });
        }
        shell
    }

    fn ensure_tab_view(&mut self, tab: SettingsTabId, window: &mut Window, cx: &mut Context<Self>) {
        if page_is_off(self.store.read(cx), tab) {
            if self.off_page.is_none() {
                let store = self.store.clone();
                self.off_page = Some(cx.new(|cx| OffPage::new(store, cx)));
            }
            return;
        }
        // A page whose computer is away is opened once it is back, so it reads it then.
        if self.tabs.contains_key(&tab)
            || self.draws_devices_page(tab, cx)
            || self.waits_for_computer(tab, cx)
        {
            return;
        }
        let view = if tab == super::air::GENERAL && self.store.read(cx).request().air {
            let store = self.store.clone();
            cx.new(|cx| super::air::AirGeneral::new(store, cx)).into()
        } else {
            settings_tab_view(tab, &self.store, window, cx)
        };
        if let Some(subscription) = observe_open_form(&view, cx, Self::schedule_open_forms_save) {
            self._subscriptions.push(subscription);
        }
        self.tabs.insert(tab, view);
    }

    pub(crate) fn open_tabs(&self) -> impl Iterator<Item = SettingsTabId> + '_ {
        self.tabs.keys().copied()
    }

    /// A page with a form not finished yet (a new agent, a custom view) stays: its draft is this
    /// computer's, and the page is drawn again when its computer is.
    pub(crate) fn close_tabs(&mut self, tabs: &[SettingsTabId], cx: &App) {
        self.tabs
            .retain(|tab, view| !tabs.contains(tab) || settings_tab_open_form(view, cx).is_some());
    }

    /// A page with a form notified: save the open forms once its typing settles.
    fn schedule_open_forms_save(&mut self, cx: &mut Context<Self>) {
        self.open_forms_save = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor()
                .timer(OPEN_FORMS_SAVE_DEBOUNCE)
                .await;
            let _ = shell.update(cx, |shell, cx| shell.save_open_forms(cx));
        }));
    }

    /// Stores the dialogs and forms the pages have open, with the ones no page took back yet.
    fn save_open_forms(&mut self, cx: &mut App) {
        self.open_forms_save = None;
        let live: Vec<_> = self
            .tabs
            .iter()
            .map(|(tab, view)| (*tab, settings_tab_open_form(view, cx)))
            .collect();
        let store = self.store.clone();
        let (next, host) = store.update(cx, |store, _| {
            (store.open_forms_mut().next_stored(live), store.host())
        });
        if let Some(stored) = next {
            host(SettingsModalCommand::SaveOpenForms(stored), cx);
        }
    }

    /// A rail page title: open that page.
    pub(crate) fn select_page(
        &mut self,
        tab: SettingsTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_tier = self.store.read(cx).active_tab().tier();
        self.ensure_tab_view(tab, window, cx);
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            if tab == SettingsTabId::Hotkeys {
                store.show_hotkey_category(super::rail::MOST_USED_HOTKEYS, cx);
            }
            store.set_active_tab(tab, cx)
        });
        if self.store.read(cx).active_tab().tier() != prev_tier {
            self.rail_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        cx.notify();
    }

    /// An icon-rail group button: reopen the group's last page at its last scroll position, or
    /// its first page at the top when the group has not been opened yet in this Settings window.
    pub(crate) fn select_page_from_group(
        &mut self,
        tab: SettingsTabId,
        start_at_top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_tier = self.store.read(cx).active_tab().tier();
        self.ensure_tab_view(tab, window, cx);
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.set_active_tab_from_group(tab, start_at_top, cx)
        });
        if self.store.read(cx).active_tab().tier() != prev_tier {
            self.rail_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        cx.notify();
    }

    /// Devices' page comes from the app, outside a preview (the demo and previews draw the Remote
    /// settings page itself).
    fn draws_devices_page(&self, tab: SettingsTabId, cx: &App) -> bool {
        tab.is_devices_page()
            && self.devices_page.is_some()
            && self.store.read(cx).request().preview_state.is_none()
    }

    fn page_element(
        &self,
        tab: SettingsTabId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if page_is_off(self.store.read(cx), tab) {
            return self.off_page.clone().map(|page| page.into_any_element());
        }
        match self.devices_page.clone() {
            Some(devices) if self.draws_devices_page(tab, cx) => self
                .devices_ready
                .then(|| devices(tab, window, cx))
                .flatten(),
            _ => self
                .tabs
                .get(&tab)
                .cloned()
                .map(|view| view.into_any_element()),
        }
    }

    /// The app shows Devices on `page`, or on what the search words match (`route_remote`): open
    /// it here without asking the app for it again.
    pub(crate) fn show_devices(&mut self, page: Option<SettingsTabId>, cx: &mut Context<Self>) {
        let prev_tier = self.store.read(cx).active_tab().tier();
        let store = self.store.clone();
        store.update(cx, |store, cx| store.show_devices_quietly(page, cx));
        if self.store.read(cx).active_tab().tier() != prev_tier {
            self.rail_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        cx.notify();
    }

    /// The mouse Back/Forward buttons walk the pages this open visited (`SettingsStore::navigate_page_history`).
    fn navigate_page_history(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let store = self.store.clone();
        store.update(cx, |store, cx| store.navigate_page_history(back, cx));
        self.ensure_tab_view(self.store.read(cx).active_tab(), window, cx);
        cx.notify();
    }

    /// A rail section or subsection: open its page and scroll it into view.
    pub(crate) fn select_section(
        &mut self,
        tab: SettingsTabId,
        section: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_tab_view(tab, window, cx);
        let store = self.store.clone();
        store.update(cx, |store, cx| store.scroll_to_section(tab, section, cx));
        cx.notify();
    }

    /// The app pushes a new hydrate after a save anywhere.
    pub(crate) fn receive_sidebar_state(&mut self, message: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_sidebar_state(message, cx));
    }

    /// Shows saved `values` again after a save the owner didn't confirm.
    pub(crate) fn revert_settings(
        &mut self,
        values: serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.revert_settings(values, cx));
    }

    /// The app pushes the panel palette with every settings change, resolved here the way the
    /// open resolved it.
    pub(crate) fn receive_palette(&mut self, palette: &ModalPalette, cx: &mut Context<Self>) {
        let palette = SettingsPalette::resolve(palette);
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_palette(palette, cx));
    }

    /// A colour the system colour panel picked for `key` (`ColorField`'s `onChange`).
    pub(crate) fn receive_system_color(&mut self, key: &str, hex: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            if store.string(key) != hex {
                store.update_setting(key, Value::String(hex), cx);
            }
        });
    }

    /// Where the host has no system colour panel (Linux): the field's in-app Pick Color dialog.
    pub(crate) fn open_in_app_color_picker(&mut self, key: &str, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.request_mut().open_color_picker = Some(key.to_string());
            cx.notify();
        });
    }

    /// A transient payload (`agentHookStatus`, `ghostexCliStatus`, a toast request, ...).
    pub(crate) fn receive_host_payload(&mut self, payload: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_host_payload(payload, cx));
    }

    pub(crate) fn store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    /// The window's only close: its corner X (or the window manager's own close) and Escape.
    ///
    /// CDXC:Settings 2026-12-05 DECISION:
    /// User: "please allow me to move settings window around (make it a separate window from ghostex that i can move around as i want like we can for the live page pop ups. and please don't close settings until i hit x on it." Settings is a window of its own that is dragged by its top band (`child_window_move_region`, the Live page window's drag without its double-click zoom) and opens where it was last left, against the main window (`frame::SETTINGS_WINDOW`, `gpui-settings-window.json`), put back over the main window when that spot is on no display any more. It closes only on its X, the window manager's close or Escape (which closed it before and still does): a click in the main window or elsewhere, another app taking focus, and another dialog opening (Rename, a Live page, Add Project and the like, which now open beside it) leave it open, because it lives in a slot of its own (`settings_window`), not the one-dialog slot. Supersedes the 2026-10-09 and 2026-10-16 click-away decisions for Settings (CDXC:AppModal in window/popup_dismissal.rs) and its part of the 2026-11-13 app-switch decision there, and the floating-windows plan's "Settings stays put" (W60). Opening Settings again, the Theme Editor (which takes its place, Q4386) and a claude.ai sign-in from Settings (which steps it aside until Back to Settings) still replace it.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_open_forms(cx);
        let store = self.store.clone();
        window.remove_window();
        store.update(cx, |store, cx| store.close(cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let search_focused = self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if keystroke.key == "escape" {
            // Escape on a search with text clears it and keeps the field focused.
            if search_focused && !self.search_input.read(cx).value().is_empty() {
                cx.stop_propagation();
                self.search_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                let store = self.store.clone();
                store.update(cx, |store, cx| store.set_search_query(String::new(), cx));
                return;
            }
            cx.stop_propagation();
            self.close(window, cx);
            return;
        }
        // Enter and Space press the focused row or button.
        if matches!(keystroke.key.as_str(), "enter" | "space") {
            return;
        }
        if self.store.read(cx).request().air {
            return;
        }
        // A printable key typed outside every text field goes into the search field.
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let Some(text) = keystroke
            .key_char
            .clone()
            .filter(|text| text.chars().count() == 1)
        else {
            return;
        };
        if window
            .context_stack()
            .iter()
            .any(|context| context.contains("Input"))
        {
            return;
        }
        cx.stop_propagation();
        let next = format!("{}{text}", self.search_input.read(cx).value());
        self.search_input.update(cx, |input, cx| {
            input.set_value(next.clone(), window, cx);
            input.focus(window, cx);
            let end = next.len();
            input.set_selected_range(end..end, cx);
        });
        let store = self.store.clone();
        store.update(cx, |store, cx| store.set_search_query(next, cx));
    }

    /// CDXC:DesignSystem 2026-12-09 DECISION: User: "i hate this glow you show on the search box. please make this no saturation and make it just outline around the text field when it's focused". A focused search box shows only its 1px border in a neutral colour (no ring, no glow, no accent); the Kanban search does the same.
    fn render_search(
        &self,
        p: &SettingsPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let has_query = !self.search_input.read(cx).value().is_empty();
        h_flex()
            .w_full()
            .justify_center()
            .pr(px(BODY_PADDING))
            .mb(px(12.0))
            .child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_MAX_WIDTH + CONTENT_GUTTER * 2.0))
                    .px(px(CONTENT_GUTTER))
                    .child(
                        h_flex()
                            .relative()
                            .w_full()
                            .h(px(32.0))
                            .pl(px(12.0))
                            .pr(px(36.0))
                            .items_center()
                            .rounded(px(MODAL_RADIUS_CONTROL))
                            .border_1()
                            .border_color(hsla(if focused { p.muted } else { p.hairline }))
                            .bg(hsla(p.raised))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.search_input)
                                        .with_size(ComponentSize::Small)
                                        .appearance(false)
                                        .bordered(false)
                                        .focus_bordered(false)
                                        .w_full()
                                        .px(px(0.0))
                                        .py(px(0.0))
                                        .text_size(px(14.0))
                                        .text_color(hsla(p.foreground)),
                                ),
                            )
                            .child(if has_query {
                                div()
                                    .id("settings-search-clear")
                                    .role(gpui::Role::Button)
                                    .aria_label(crate::app::window::native_modal_kit::tr_text(
                                        "Clear search",
                                    ))
                                    .absolute()
                                    .right(px(8.0))
                                    .top(px(3.0))
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_press(cx, move |shell, window, cx| {
                                        shell.search_input.update(cx, |input, cx| {
                                            input.set_value("", window, cx);
                                            input.focus(window, cx);
                                        });
                                        let store = shell.store.clone();
                                        store.update(cx, |store, cx| {
                                            store.set_search_query(String::new(), cx)
                                        });
                                    })
                                    .child(settings_icon(icon::X, 16.0, p.muted))
                                    .into_any_element()
                            } else {
                                div()
                                    .absolute()
                                    .right(px(12.0))
                                    .top(px(7.0))
                                    .child(settings_icon(icon::SEARCH, 16.0, p.muted))
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for GpuiSettingsModalWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The words the search box's hint is in: the language and its file's version.
fn search_hint_language() -> (ghostex_i18n::Language, Option<String>) {
    let language = ghostex_i18n::language();
    (language, ghostex_i18n::installed_version(language))
}

impl GpuiSettingsModalWindow {
    /// Shows the app's notices over the page, which moves for none of them: this window covers
    /// their place in the main window (window/toast/placement.rs).
    pub(crate) fn show_notices(
        &mut self,
        notices: Option<SettingsNotices>,
        cx: &mut Context<Self>,
    ) {
        if self.notices.is_some() || notices.is_some() {
            self.notices = notices;
            cx.notify();
        }
    }
}

impl Render for GpuiSettingsModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.search_hint_language != search_hint_language() {
            self.search_hint_language = search_hint_language();
            self.search_input.update(cx, |input, cx| {
                input.set_placeholder(ghostex_i18n::tr("Search settings"), window, cx)
            });
        }
        let (p, pages, active_tab) = {
            let store = self.store.read(cx);
            (store.palette(), rail_pages(store), store.active_tab())
        };
        self.settle_computer(active_tab, cx);
        self.ensure_tab_view(active_tab, window, cx);
        let page = match self.computer_away_card(&p, active_tab, cx) {
            Some(card) if self.waits_for_computer(active_tab, cx) => {
                Some(super::computer_title::away_body(card))
            }
            _ => self.page_element(active_tab, window, cx),
        };
        let notices = self.notices.as_ref().and_then(|notices| notices());
        if self.store.read(cx).request().air {
            return self
                .render_air(&p, active_tab, page, cx)
                .children(notices)
                .track_focus(&self.focus_handle)
                .on_key_down(cx.listener(Self::on_key_down));
        }
        let rail = render_rail(self, &p, pages, active_tab, window, cx);
        let search = self.render_search(&p, window, cx);
        let title = self.render_computer_title(&p, active_tab, window, cx);
        // Aligned with the search field.
        let beside_results = |hits: AnyElement| {
            h_flex()
                .w_full()
                .flex_shrink_0()
                .justify_center()
                .pr(px(BODY_PADDING))
                .mb(px(12.0))
                .child(
                    div()
                        .w_full()
                        .max_w(px(CONTENT_MAX_WIDTH + CONTENT_GUTTER * 2.0))
                        .px(px(CONTENT_GUTTER))
                        .child(hits),
                )
        };
        // Above the results: the row the search names that is hidden with agents in the terminal.
        let hidden_row = self
            .render_hidden_terminal_row(&p, cx)
            .map(|row| beside_results(row).mt(px(12.0)));
        // At their foot: extensions that are off whose page or rows the search matches
        // (search_hits.rs).
        let hidden_hits = self
            .render_hidden_search_hits(&p, window, cx)
            .map(beside_results);
        settings_surface("settings-modal", &p)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|shell, _, window, cx| shell.navigate_page_history(true, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|shell, _, window, cx| shell.navigate_page_history(false, window, cx)),
            )
            .child(settings_layout(
                rail,
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(search)
                    .children(hidden_row)
                    .children(title)
                    .child(div().flex_1().min_h_0().w_full().children(page))
                    .children(hidden_hits),
            ))
            .children(notices)
    }
}

/// The same surface and drag band for Settings and the coordinator's private settings.
pub(crate) fn settings_surface(id: &'static str, p: &SettingsPalette) -> gpui::Stateful<gpui::Div> {
    // Over an art theme the window is frosted glass (CDXC:Settings 2026-11-25 on
    // `SettingsPalette::over_artwork`).
    let frost = p.window_backdrop();
    div()
        .id(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(hsla(p.surface))
        .child(crate::app::window::menu_press::watch_presses())
        .children(frost)
        .font_family(SETTINGS_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
}

pub(crate) fn settings_layout(rail: AnyElement, content: impl IntoElement) -> gpui::Div {
    v_flex()
        .size_full()
        // The top band moves the window (CDXC:Settings 2026-12-05 on `close`).
        .child(
            crate::app::render::window_drag_region::child_window_move_region(
                div().id("settings-drag-band"),
            )
            .flex_shrink_0()
            .w_full()
            .h(px(HEADING_HEIGHT)),
        )
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .items_stretch()
                // No right padding: the page's scroll area reaches the window's right
                // edge so its scrollbar sits by it (CDXC:AppModal 2026-10-14 on
                // `modal_edge_scrollbar`); the search row and the page column pad it back.
                .pl(px(BODY_PADDING))
                .pb(px(BODY_PADDING))
                .child(rail)
                .child(content),
        )
}

impl ModalCornerClose for GpuiSettingsModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    /// The simple settings have their own X beside the title.
    fn shows_corner_close(&self, cx: &App) -> bool {
        !self.store.read(cx).request().air
    }

    /// A page opened during this visit that holds a form, edit or confirmation not finished yet.
    /// Nothing reads it while Settings closes only on its X (CDXC:Settings 2026-12-05 on `close`).
    fn keeps_open_on_click_away(&self, _window: &Window, cx: &App) -> bool {
        self.tabs
            .values()
            .any(|view| super::tabs::settings_tab_holds_unsaved_input(view, cx))
    }
}

/// Whether Devices' page must hear the search words `query`, remembering them in `last`.
///
/// CDXC:Settings 2026-12-15 WHY: Escape, the clear button and a letter typed outside the field
/// change the search with `set_value`, which sends no change event, so forwarding from the
/// field's event left Devices on its old words: a search cleared that way and typed again stayed
/// on the Overview page. Forwarding follows the store's query instead; words that only came along
/// with a page switch (which carries them itself) are remembered without being sent again.
fn next_devices_search(last: &mut String, query: &str, draws_devices: bool) -> bool {
    if last == query {
        return false;
    }
    *last = query.to_string();
    draws_devices
}

#[cfg(test)]
mod devices_search_tests {
    use super::next_devices_search;

    #[test]
    fn every_change_of_words_reaches_devices() {
        let mut last = String::new();
        assert!(next_devices_search(&mut last, "Devices", true));
        assert!(!next_devices_search(&mut last, "Devices", true));
        assert!(next_devices_search(&mut last, "", true));
        assert!(next_devices_search(&mut last, "Devices", true));
    }

    #[test]
    fn words_typed_on_another_page_are_not_sent_on_switch() {
        let mut last = String::new();
        assert!(!next_devices_search(&mut last, "tail", false));
        assert!(!next_devices_search(&mut last, "tail", true));
        assert!(next_devices_search(&mut last, "", true));
    }
}
