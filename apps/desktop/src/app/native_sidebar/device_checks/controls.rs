//! Settings > Devices: the app owns the pages (the graph and each section's controls) and Settings
//! draws the open one (`settings_modal::shell::DevicesPage`). Settings forwards its exact search,
//! section and machine here. Keep the same host callbacks, owner checks and saved-machine model as other settings.
use super::*;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::settings_modal::{
    DevicesPage, GpuiSettingsModalWindow, SettingsOpenRequest,
    fields::steady::{RoomSide, room_for},
    model::SettingsTabId,
    palette::SettingsPalette,
    store::SettingsStore,
    tabs::remote::{OpenSettingsPage, RemoteTab, YOUR_COMPUTERS},
};
use gpui::{AnimationExt as _, Entity};

#[derive(Default)]
pub(super) struct Controls {
    request: Option<SettingsOpenRequest>,
    pub(crate) store: Option<Entity<SettingsStore>>,
    pub(super) view: Option<Entity<RemoteTab>>,
    /// The page these controls are; none while they are what a search matched.
    page: Option<SettingsTabId>,
}

impl GhostexGpuiApp {
    pub(crate) fn remote_store(&self) -> Option<Entity<SettingsStore>> {
        self.native_sidebar.checks.controls.store.clone()
    }

    pub(crate) fn remote_state_changed(&mut self, message: &Value, cx: &mut Context<Self>) {
        if let Some(store) = self.remote_store() {
            let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());
            store.update(cx, |s, cx| {
                s.receive_sidebar_state(message.clone(), cx);
                s.receive_palette(palette, cx);
            });
        }
    }

    pub(super) fn flush_remote_controls(&self, cx: &mut Context<Self>) {
        if let Some(store) = self.remote_store() {
            store.update(cx, |s, cx| s.flush_pending_patch(cx));
        }
    }

    /// Whether Devices shows Your devices, the page the app draws itself.
    pub(super) fn on_devices_overview(&self) -> bool {
        let controls = &self.native_sidebar.checks.controls;
        controls.page == Some(SettingsTabId::Remote)
            || (controls.view.is_none() && controls.request.is_none())
    }

    /// Shows Settings > Devices on the section, computer or search `request` names: the open
    /// Settings window switches to it, else Settings opens on it.
    pub(crate) fn route_remote(&mut self, request: SettingsOpenRequest, cx: &mut Context<Self>) {
        if self.settings_window.is_none() {
            let page = request.devices_page().unwrap_or(SettingsTabId::Remote);
            let section = request
                .initial_remote_section
                .clone()
                .or(request.initial_section.clone());
            self.open_gpui_settings_modal(
                GpuiAppModalKind::Settings,
                &json!({
                    "type": "open", "modal": "settings", "initialTab": page.id(),
                    "initialRemoteSection": section,
                    "initialRemoteMachineId": request.initial_remote_machine_id,
                    "initialSearchQuery": request.initial_search_query,
                }),
                cx,
            );
            return;
        }
        let page = self.prepare_devices(request, cx);
        self.select_devices_page(page, cx);
    }

    /// Has the open Settings window select Devices page `page`, or the one its search matches.
    fn select_devices_page(&mut self, page: Option<SettingsTabId>, cx: &mut Context<Self>) {
        // Settings' own search reaches here while its window is mid-update, and updating a window
        // then fails, which the slot reads as the window gone: the next keystroke opened a second
        // Settings window. Switching once that update is over avoids it.
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                let Some(kind) = app.settings_window.as_ref().map(|modal| modal.kind) else {
                    return;
                };
                app.update_native_app_modal(
                    kind,
                    cx,
                    |settings: &mut GpuiSettingsModalWindow, _window, cx| {
                        settings.show_devices(page, cx)
                    },
                );
            });
        });
    }

    /// The pages Settings draws for Devices.
    pub(crate) fn devices_page(&self, cx: &mut Context<Self>) -> DevicesPage {
        let app = cx.weak_entity();
        std::rc::Rc::new(move |page, window, cx| {
            app.update(cx, |app, cx| {
                // Settings can open on a Devices page by itself (its last page); load it then.
                if !app.native_sidebar.checks.open {
                    app.prepare_devices(
                        SettingsOpenRequest {
                            initial_tab: Some(page),
                            ..Default::default()
                        },
                        cx,
                    );
                }
                app.render_device_checks(window, cx)
            })
            .ok()
        })
    }

    /// Opens the Devices state on what `request` names and answers the page that is, or none for the
    /// controls a search matched.
    pub(crate) fn prepare_devices(
        &mut self,
        mut request: SettingsOpenRequest,
        cx: &mut Context<Self>,
    ) -> Option<SettingsTabId> {
        self.flush_remote_controls(cx);
        let was_open = self.native_sidebar.checks.open;
        let was_on = self.native_sidebar.checks.controls.page;
        self.open_remote_graph(cx);
        let checks = &mut self.native_sidebar.checks;
        checks.removal.take_if(|remove| !remove.unfinished());
        let page = request.devices_page().unwrap_or(SettingsTabId::Remote);
        let searching = request
            .initial_search_query
            .as_ref()
            .is_some_and(|words| !words.trim().is_empty());
        let named = page != SettingsTabId::Remote
            || request.initial_remote_section.is_some()
            || request.initial_section.is_some();
        let page = (named || !searching).then_some(page);
        #[cfg(not(ghostex_web))]
        if was_on != page {
            // It told how something pressed on the page before went.
            checks.mesh.notice.clear();
        }
        if page.is_some() {
            // The same words typed again flash their page again.
            checks.search_flash.0 = None;
        }
        if page == Some(SettingsTabId::Remote) && was_open {
            // The page stays as it is, with its windows and what it has read, and goes to the link.
            if was_on == page
                && let Some(view) = checks.controls.view.clone()
            {
                let section = request
                    .initial_remote_section
                    .take()
                    .or(request.initial_section.take());
                let machine = request.initial_remote_machine_id.take();
                view.update(cx, |view, cx| view.follow(section, machine, cx));
                cx.notify();
                return page;
            }
            // What it has stays drawn; only what is too old is read again.
            let known = !checks.reports.is_empty();
            let mut answers = checks.reports.iter().filter_map(|(_, r)| r.as_ref().ok());
            if !known || checks.stale || answers.any(expired_report) {
                self.request_device_checks(known, cx);
            }
        }
        let checks = &mut self.native_sidebar.checks;
        request.initial_tab = Some(page.unwrap_or(SettingsTabId::Remote));
        request.initial_remote_section = request
            .initial_remote_section
            .take()
            .or(request.initial_section.take());
        request.drawn_by_app = true;
        request.air = checks.air;
        checks.controls = Controls {
            request: Some(request),
            page,
            ..Default::default()
        };
        cx.notify();
        page
    }

    pub(super) fn show_controls(&mut self, section: &str, cx: &mut Context<Self>) {
        self.route_remote(
            SettingsOpenRequest {
                initial_remote_section: Some(section.into()),
                ..Default::default()
            },
            cx,
        );
    }

    /// Moves the Settings window to another page, once the click that asked is over: the window is
    /// mid-update until then (see `route_remote`).
    fn settings_page_opener(&self, cx: &mut Context<Self>) -> OpenSettingsPage {
        let app = cx.weak_entity();
        std::rc::Rc::new(move |tab, _window, cx| {
            let app = app.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    let Some(kind) = app.settings_window.as_ref().map(|modal| modal.kind) else {
                        return;
                    };
                    app.update_native_app_modal(
                        kind,
                        cx,
                        |settings: &mut GpuiSettingsModalWindow, window, cx| {
                            settings.select_page(tab, window, cx)
                        },
                    );
                });
            });
        })
    }

    pub(super) fn remote_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let controls = &mut self.native_sidebar.checks.controls;
        if controls.view.is_none() && controls.request.is_none() {
            controls.request = Some(SettingsOpenRequest {
                initial_tab: Some(SettingsTabId::Remote),
                drawn_by_app: true,
                air: self.native_sidebar.checks.air,
                ..Default::default()
            });
            self.native_sidebar.checks.controls.page = Some(SettingsTabId::Remote);
        }
        if let Some(request) = self.native_sidebar.checks.controls.request.take() {
            let store = self.make_remote_store(request, cx);
            let open_page = self.settings_page_opener(cx);
            let page = store.read(cx).active_tab();
            let view = cx.new(|cx| {
                RemoteTab::new(store.clone(), page, window, cx).opening_pages_with(open_page)
            });
            let c = &mut self.native_sidebar.checks.controls;
            c.store = Some(store);
            c.view = Some(view);
        }
        #[cfg(not(ghostex_web))]
        if let Some(view) = self.native_sidebar.checks.controls.view.clone() {
            let known = self.for_devices_view(cx);
            view.update(cx, |view, cx| view.take_from_app(known, cx));
        }
        let c = &self.native_sidebar.checks.controls;
        let view = c.view.clone()?;
        if c.page == Some(SettingsTabId::Remote) {
            return None;
        }
        if self.native_sidebar.checks.air && c.page == Some(SettingsTabId::DevicesPairing) {
            return Some(view.into_any_element());
        }
        // CDXC:RemoteMachines 2026-12-15 DECISION:
        // The user found "Matching controls" unclear and picked option A (Q1573): a search whose matches are all on one page shows that page selected with no extra words, and the matches flash once so the eye finds them; matches on several pages read "Search results", each block under its page's name (tabs/remote/mod.rs). Supersedes the "Matching controls" crumb.
        let searched = c
            .store
            .as_ref()
            .filter(|_| c.page.is_none())
            .and_then(|store| {
                crate::app::window::settings_modal::tabs::remote::search_pages(store.read(cx))
            });
        let searching = c.page.is_none();
        let mut only = None;
        let mut flash = None;
        match searched.as_deref() {
            // The app draws this one itself.
            Some([SettingsTabId::Remote]) => {
                let checks = &mut self.native_sidebar.checks;
                if checks.search_flash.0 != Some(YOUR_COMPUTERS) {
                    checks.search_flash.0 = Some(YOUR_COMPUTERS);
                    checks.search_flash.1 += 1;
                    checks.show_card = true;
                }
                return None;
            }
            Some([page]) => {
                let (flashed, count) = &mut self.native_sidebar.checks.search_flash;
                if *flashed != Some(page.id()) {
                    *flashed = Some(page.id());
                    *count += 1;
                }
                flash = Some(*count);
                only = Some(*page);
            }
            Some(_) => self.native_sidebar.checks.search_flash.0 = None,
            None => self.native_sidebar.checks.search_flash.0 = None,
        }
        // A page draws its own title. What a search found stands under its page's, or as results.
        let head = searching.then(|| {
            let title = match only {
                Some(page) => page_head(page, None, None),
                None => head_line("Search results", None, None, None),
            };
            // In the same column as what stands under it (settings_modal/page.rs).
            v_flex()
                .w_full()
                .flex_none()
                .items_center()
                .pt(px(16.))
                .pb(px(12.))
                .pl(px(CONTENT_GUTTER))
                .pr(px(CONTENT_GUTTER + BODY_PADDING))
                .child(div().w_full().max_w(px(CONTENT_MAX_WIDTH)).child(title))
        });
        Some(
            v_flex()
                .size_full()
                .min_h_0()
                .text_color(titlebar_active_text_color())
                .text_size(px(14.))
                .children(head)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(view)
                        .children(flash.map(search_flash)),
                )
                .into_any_element(),
        )
    }
}

/// Flashes the card it covers once, so the eye finds what a search matched. Each `count` is a new
/// flash.
pub(super) fn search_flash(count: u64) -> impl IntoElement {
    let ink = titlebar_active_text_color();
    div()
        .absolute()
        .inset_0()
        .rounded(px(12.))
        .border_2()
        .border_color(ink.opacity(0.7))
        .bg(ink.opacity(0.06))
        .with_animation(
            gpui::ElementId::Name(format!("devices-search-flash-{count}").into()),
            gpui::Animation::new(std::time::Duration::from_millis(1100)),
            |flash, delta| flash.opacity(1.0 - delta),
        )
}

/// The top of a page the app draws: its title and one-line intro (packages/settings-catalog/src/
/// intros.rs), and the page's main actions.
///
/// CDXC:RemoteMachines 2026-12-24 DECISION: User: "let's please move devices to be on the left on the rail in settings, and the tabs here at the top should be on the left instead of on the top". The pages are the Settings list's rows, and the title names the open one. Since 2026-12-28 (CDXC:Settings in the catalog's pages/remote.rs) it stands on the page itself like every other page's title, no card around it.
///
/// `unread`: why the page couldn't be read, in the room of the intro.
pub(super) fn page_head(
    page: SettingsTabId,
    actions: Option<AnyElement>,
    unread: Option<AnyElement>,
) -> gpui::Div {
    head_line(
        page.title(),
        ghostex_settings_catalog::page_intro(page.id()),
        actions,
        unread,
    )
}

fn head_line(
    title: &'static str,
    intro: Option<&'static str>,
    actions: Option<AnyElement>,
    unread: Option<AnyElement>,
) -> gpui::Div {
    let intro = intro.map(|intro| muted(ghostex_i18n::tr(intro).to_string()).into_any_element());
    let line = match (unread, intro) {
        (Some(unread), Some(intro)) => {
            Some(room_for(RoomSide::Start, Some(unread), vec![intro]).into_any_element())
        }
        (unread, intro) => unread.or(intro),
    };
    h_flex()
        .w_full()
        .flex_none()
        .flex_wrap()
        .gap(px(10.))
        .items_center()
        .px(px(2.))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(220.))
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(20.))
                        .line_height(px(26.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(ghostex_i18n::tr(title)),
                )
                .children(line),
        )
        .children(actions)
}
