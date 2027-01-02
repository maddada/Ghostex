//! CDXC:Browser 2026-09-06 DECISION:
//! User: name the native globe dropdown Dev servers and move the local servers here from Resources, with this computer always first, followed by remote computers with page titles and favicons.
//!
//! CDXC:Browser 2027-01-02 DECISION:
//! User, of the cards with every button on each row: "let's show the actual buttons on the ones i hover on not on all of the servers. and please let's make the extra bnutttons show under 3 dots not right away"; of four drawn designs they picked "Clean list" with "Open, Stop and three dots", and: "if we can show favicons of each would be awesome", "instead of "open" do "url" and then open embedded, open externally, copy address". So a row is the site's own icon with its state as a dot, its name and its address, and says something in words only when something is off. Its buttons show while the pointer or the keyboard is on it. Supersedes the 2026-09-06 rule that its rows match Resources; the panel's width, frame and header still do (resources_style.rs).
//! SEE-ALSO: helpers/remote/tailnet_address.rs (the address of a server on another computer).
use super::resources_style::*;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::browser::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::dev_server_stop::*;
use crate::app::helpers::dev_servers::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;
use crate::shared_settings;
use futures::{FutureExt as _, StreamExt as _};
use gpui_component::ElementExt as _;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
struct MachineGroup {
    id: String,
    local: bool,
    name: String,
    connected: bool,
    loading: bool,
    error: Option<String>,
    sites: Vec<RemoteBrowserSite>,
}

impl MachineGroup {
    fn local() -> Self {
        Self {
            id: String::new(),
            local: true,
            name: crate::host_name::local_computer_name(),
            connected: true,
            loading: false,
            error: None,
            sites: Vec::new(),
        }
    }
}

/// The menus of a row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowMenu {
    Url,
    More,
}

impl RowMenu {
    /// The name of its button, for the press that closes it (menu_press.rs).
    fn button(self, key: &str) -> String {
        match self {
            Self::Url => format!("url-{key}"),
            Self::More => format!("more-{key}"),
        }
    }
}

struct OpenMenu {
    key: String,
    menu: RowMenu,
    /// Above its button: there is no room below.
    above: bool,
}

/// Where the Stop of one row is.
enum StopStep {
    /// The question under the row, before anything happens.
    Asking(StopRequest),
    Stopping,
    /// Why it still runs.
    Failed(String),
}

/// The row whose Stop was pressed; one at a time has its question open.
struct StopOfRow {
    key: String,
    server: LocalDevServer,
    step: StopStep,
}

pub(crate) struct RemoteSitesPanel {
    main_app: gpui::WeakEntity<GhostexGpuiApp>,
    groups: Vec<MachineGroup>,
    scroll: ScrollHandle,
    epoch: u64,
    local_checked_at: Option<std::time::Instant>,
    info_open: bool,
    copied: Option<(String, std::time::Instant)>,
    hovered: Option<String>,
    menu: Option<OpenMenu>,
    /// Where the button of the open menu is.
    menu_button: Rc<Cell<Bounds<Pixels>>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Each row's place for the keyboard.
    row_focus: HashMap<String, FocusHandle>,
    stop: Option<StopOfRow>,
    /// Ended from here: a scan that began before still has them.
    stopped: Vec<LocalDevServer>,
    canceled: Arc<AtomicBool>,
}

impl RemoteSitesPanel {
    pub(crate) fn new(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        cx.spawn(async |this, cx| {
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        })
        .detach();
        cx.spawn(async |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |panel, cx| {
                        panel.update_loaded_page_metadata(cx);
                        if panel
                            .local_checked_at
                            .is_some_and(|checked| checked.elapsed() >= Duration::from_secs(3))
                        {
                            panel.refresh_local(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            main_app,
            groups: vec![MachineGroup::local()],
            scroll: ScrollHandle::new(),
            epoch: 0,
            local_checked_at: None,
            info_open: false,
            copied: None,
            hovered: None,
            menu: None,
            menu_button: Rc::default(),
            bounds: Rc::default(),
            row_focus: HashMap::new(),
            stop: None,
            stopped: Vec::new(),
            canceled: Arc::new(AtomicBool::new(false)),
        }
    }

    fn refresh(&mut self, cx: &mut gpui::Context<Self>) {
        self.canceled.store(true, Ordering::Relaxed);
        self.canceled = Arc::new(AtomicBool::new(false));
        self.epoch += 1;
        let epoch = self.epoch;
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let machines = settings
            .object()
            .get("remoteMachines")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.groups = machines
            .iter()
            .filter_map(|machine| {
                let id = gpui_remote_machine_id_from_value(machine)?;
                let name = machine
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or("Remote computer")
                    .to_string();
                Some(MachineGroup {
                    id,
                    local: false,
                    name,
                    connected: false,
                    loading: false,
                    error: None,
                    sites: Vec::new(),
                })
            })
            .collect();
        self.groups.sort_by_key(|group| group.name.to_lowercase());
        self.groups.insert(0, MachineGroup::local());
        for group in self.groups.iter_mut().filter(|group| !group.local) {
            let id = group.id.clone();
            let connection = self
                .main_app
                .update(cx, |app, cx| {
                    let target = app
                        .remote_gxserver_connections
                        .get(&id)?
                        .execution_target
                        .clone();
                    let config = gpui_remote_machine_config_from_settings(settings.object(), &id)?;
                    let generation = app.remote_gxserver_connect_generations.get(&id).copied();
                    app.ensure_remote_browser_tunnel(&id, true, cx);
                    let gxserver = app.gpui_remote_gxserver_request_target(&id);
                    Some((config, target, generation, gxserver))
                })
                .ok()
                .flatten();
            let Some((config, target, generation, gxserver)) = connection else {
                continue;
            };
            group.connected = true;
            group.loading = true;
            let main_app = self.main_app.clone();
            let background = cx.background_executor().clone();
            let canceled = self.canceled.clone();
            cx.spawn(async move |this, cx| {
                let mut route = Err("The browser tunnel did not become ready. Recheck to try again.".to_string());
                for _ in 0..60 {
                    if !this.update(cx, |panel, _| panel.epoch == epoch).unwrap_or(false) { return; }
                    let state = main_app.update(cx, |app, _| {
                        if !app.remote_gxserver_connections.contains_key(&id) || app.remote_gxserver_connect_generations.get(&id).copied() != generation { return Some(Err("Machine disconnected during the check.".into())); }
                        if let Some(error) = app.remote_browser.errors.get(&id) { return Some(Err(error.clone())); }
                        app.remote_browser.tunnels.get(&id).cloned().map(Ok)
                    }).ok().flatten();
                    if let Some(state) = state { route = state; break; }
                    background.timer(Duration::from_millis(250)).await;
                }
                let result = match route {
                    Ok(tunnel) => {
                        let (tx, mut rx) = futures::channel::mpsc::unbounded();
                        let mut work = background.spawn(async move { discover_remote_browser_sites(&config, &target, tunnel, canceled, tx, gxserver) }).fuse();
                        loop {
                            futures::select! {
                                result = work => break result,
                                site = rx.next() => {
                                    let Some(site) = site else { break work.await; };
                                    let _ = this.update(cx, |panel, cx| {
                                        if panel.epoch != epoch { return; }
                                        if let Some(group) = panel.groups.iter_mut().find(|group| group.id == id) {
                                            group.sites.push(site);
                                            group.sites.sort_by_key(|site| site.port);
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }
                    },
                    Err(error) => Err(error),
                };
                let still_connected = main_app.update(cx, |app, _| app.remote_gxserver_connections.contains_key(&id) && app.remote_gxserver_connect_generations.get(&id).copied() == generation).unwrap_or(false);
                let _ = this.update(cx, |panel, cx| {
                    if panel.epoch != epoch { return; }
                    if let Some(group) = panel.groups.iter_mut().find(|group| group.id == id) {
                        group.loading = false;
                        group.connected = still_connected;
                        if !still_connected { group.error = Some("Machine disconnected during the check.".into()); }
                        else { match result { Ok(sites) => group.sites = sites, Err(error) => group.error = Some(error) } }
                    }
                    cx.notify();
                });
            }).detach();
        }
        self.refresh_local(cx);
        cx.notify();
    }

    fn refresh_local(&mut self, cx: &mut gpui::Context<Self>) {
        crate::app::window::share_link_popover::refresh_active_shares_cache(cx);
        let Some(group) = self.groups.iter_mut().find(|group| group.local) else {
            return;
        };
        if group.loading {
            return;
        }
        group.loading = true;
        group.error = None;
        let epoch = self.epoch;
        let canceled = self.canceled.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            let mut work = background.spawn(async move { discover_local_dev_servers(canceled, tx) }).fuse();
            let result = loop {
                futures::select! {
                    result = work => break result,
                    site = rx.next() => {
                        let Some(site) = site else { break work.await; };
                        let _ = this.update(cx, |panel, cx| {
                            if panel.epoch != epoch { return; }
                            if panel.was_stopped(&site) { return; }
                            if let Some(group) = panel.groups.iter_mut().find(|group| group.local) {
                                if let Some(existing) = group.sites.iter_mut().find(|existing| existing.port == site.port) { *existing = site; }
                                else { group.sites.push(site); group.sites.sort_by_key(|site| site.port); }
                            }
                            cx.notify();
                        });
                    }
                }
            };
            let _ = this.update(cx, |panel, cx| {
                if panel.epoch != epoch { return; }
                let result = result.map(|mut sites: Vec<RemoteBrowserSite>| {
                    sites.retain(|site| !panel.was_stopped(site));
                    sites
                });
                panel.local_checked_at = Some(std::time::Instant::now());
                if let Some(group) = panel.groups.iter_mut().find(|group| group.local) {
                    group.loading = false;
                    match result {
                        Ok(sites) => group.sites = sites,
                        Err(error) => { group.sites.clear(); group.error = Some(error); }
                    }
                }
                panel.update_loaded_page_metadata(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn update_loaded_page_metadata(&mut self, cx: &mut gpui::Context<Self>) {
        let _ = self.main_app.update(cx, |app, _| {
            for group in &mut self.groups {
                for site in &mut group.sites {
                    let origin = browser_url_origin_key(&site.url);
                    let tab = app
                        .browser_tabs
                        .tabs
                        .iter()
                        .chain(
                            app.parked_browser_tabs_by_project
                                .values()
                                .flat_map(|tabs| tabs.tabs.iter()),
                        )
                        .find(|tab| {
                            tab.remote_machine_id.as_deref()
                                == if group.local {
                                    None
                                } else {
                                    Some(group.id.as_str())
                                }
                                && browser_url_origin_key(&tab.url) == origin
                        });
                    if let Some(tab) = tab {
                        /*
                        CDXC:Browser 2026-09-18 WHY:
                        A tab title that equals the tab's URL-host fallback is
                        not a page title ("localhost" from an error page, or
                        from a title cached by older builds) and must not
                        override the title this panel just probed from the live
                        server.
                        */
                        if let Some(title) = tab
                            .runtime_page_title
                            .as_deref()
                            .and_then(sanitize_browser_tab_cached_title)
                            .filter(|title| *title != browser_tab_title_for_url(&tab.url))
                        {
                            site.title = Some(title);
                        }
                        if let Some(image) = &tab.runtime_favicon_image {
                            site.favicon = Some(image.clone());
                        }
                    }
                }
            }
        });
    }

    fn connect(&mut self, id: String, cx: &mut gpui::Context<Self>) {
        let command = serde_json::json!({ "remoteMachineId": id });
        let _ = self.main_app.update(cx, |app, cx| {
            app.handle_gpui_reconnect_remote_machine_message(
                command.as_object().expect("object"),
                cx,
            )
        });
        if let Some(group) = self.groups.iter_mut().find(|group| group.id == id) {
            group.loading = true;
        }
        let main_app = self.main_app.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            for _ in 0..120 {
                background.timer(Duration::from_millis(500)).await;
                if this.update(cx, |_, _| ()).is_err() {
                    return;
                }
                if main_app
                    .update(cx, |app, _| {
                        app.remote_gxserver_connections.contains_key(&id)
                    })
                    .unwrap_or(false)
                {
                    let _ = this.update(cx, |panel, cx| panel.refresh(cx));
                    return;
                }
            }
            let _ = this.update(cx, |panel, cx| {
                if let Some(group) = panel.groups.iter_mut().find(|group| group.id == id) {
                    group.loading = false;
                    group.error = Some(
                        "Connection is not ready. Check this computer in Settings → Devices."
                            .into(),
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn was_stopped(&self, site: &RemoteBrowserSite) -> bool {
        let server = site.local_server.as_ref();
        server.is_some_and(|server| self.stopped.contains(server))
    }

    /// Stop on a row: opens its question, or closes it again.
    fn ask_to_stop(&mut self, key: &str, server: &LocalDevServer, cx: &mut gpui::Context<Self>) {
        let open = self.stop.as_ref().filter(|stop| stop.key == key);
        match open.map(|stop| &stop.step) {
            Some(StopStep::Stopping) => return,
            Some(StopStep::Asking(_)) if open.is_some_and(|stop| stop.server == *server) => {
                self.stop = None;
            }
            _ => {
                self.stop = Some(StopOfRow {
                    key: key.to_string(),
                    server: server.clone(),
                    step: StopStep::Asking(StopRequest::Graceful),
                });
            }
        }
        cx.notify();
    }

    /// A click belongs only to the question the user saw.
    fn stop_server(
        &mut self,
        key: String,
        port: u16,
        request: StopRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(stop) = self.stop.as_mut().filter(|stop| {
            stop.key == key && matches!(stop.step, StopStep::Asking(shown) if shown == request)
        }) else {
            return;
        };
        stop.step = StopStep::Stopping;
        let server = stop.server.clone();
        let ended = server.clone();
        let main_app = self.main_app.clone();
        let work = cx
            .background_executor()
            .spawn(async move { stop_local_dev_server(&server, port, request) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let failure = result.as_ref().err().cloned();
            let shown = this.update(cx, |panel, cx| {
                match result {
                    Ok(StopOutcome::StillRunning) => {
                        if let Some(stop) = panel.stop.as_mut().filter(|stop| {
                            stop.key == key
                                && stop.server == ended
                                && matches!(stop.step, StopStep::Stopping)
                        }) {
                            stop.step = StopStep::Asking(StopRequest::Force);
                        }
                    }
                    Ok(StopOutcome::Stopped) => {
                        panel.stopped.push(ended);
                        panel.stop.take_if(|stop| stop.key == key);
                        for group in panel.groups.iter_mut().filter(|group| group.local) {
                            group.sites.retain(|site| site.port != port);
                        }
                        panel.refresh_local(cx);
                    }
                    Err(reason) => {
                        if let Some(stop) = panel.stop.as_mut().filter(|stop| stop.key == key) {
                            stop.step = StopStep::Failed(reason);
                        }
                    }
                }
                cx.notify();
            });
            // The list was closed meanwhile.
            if let (Err(_), Some(reason)) = (shown, failure) {
                let _ = main_app.update(cx, |app, cx| {
                    let title = ghostex_i18n::tr_args(
                        "Port {port} was not stopped",
                        &[("port", &port.to_string())],
                    );
                    app.dispatch_gpui_workspace_action_toast("warning", &title, &reason, cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// The question under a row whose Stop was pressed, then how it went.
    fn render_stop(
        &self,
        key: &str,
        site: &RemoteBrowserSite,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let stop = self.stop.as_ref().filter(|stop| stop.key == key)?;
        let asking = matches!(stop.step, StopStep::Asking(_));
        // Another server took the port while the question was open.
        if asking && site.local_server.as_ref() != Some(&stop.server) {
            return None;
        }
        let port = site.port;
        let name = site.process.clone().unwrap_or_else(|| site.label());
        let port_text = port.to_string();
        let words = [("name", name.as_str()), ("port", port_text.as_str())];
        let (title, text) = match &stop.step {
            StopStep::Asking(StopRequest::Graceful) => (
                ghostex_i18n::tr_args("Stop {name} on port {port}?", &words),
                ghostex_i18n::tr_args(
                    "If it’s still running after {seconds} seconds, you can choose Force stop.",
                    &[("seconds", &DEV_SERVER_CLOSE_SECONDS.to_string())],
                ),
            ),
            StopStep::Asking(StopRequest::Force) => (
                ghostex_i18n::tr_args("{name} is still running on port {port}", &words),
                ghostex_i18n::tr("Force stop ends it immediately. Unsaved work may be lost.")
                    .to_string(),
            ),
            StopStep::Stopping => (
                ghostex_i18n::tr_args("Stopping {name} on port {port}…", &words),
                String::new(),
            ),
            StopStep::Failed(reason) => (
                ghostex_i18n::tr_args("Port {port} was not stopped", &words),
                reason.clone(),
            ),
        };
        let (press_key, close_key) = (key.to_string(), key.to_string());
        let cancel = row_button(format!("stop-cancel-{key}"))
            .child(ghostex_i18n::tr(if asking { "Cancel" } else { "Close" }))
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.stop.take_if(|stop| stop.key == close_key);
                cx.notify();
            }));
        Some(
            h_flex()
                .id(format!("stop-question-{key}"))
                .role(gpui::Role::Group)
                .aria_label(title.clone())
                .w_full()
                .items_center()
                .gap(px(8.0))
                // Under the row's own text, past its icon.
                .pl(px(ROW_PADDING + ICON_TILE + ROW_GAP))
                .pr(px(ROW_PADDING))
                .pt(px(4.0))
                .pb(px(10.0))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .text_size(px(12.0))
                        .line_height(px(16.2))
                        .child(
                            div()
                                .text_color(chrome_ink().opacity(0.94))
                                .child(crate::app::screenshot_mode::masked_string(title)),
                        )
                        .when(!text.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_color(chrome_ink().opacity(0.58))
                                    .child(crate::app::screenshot_mode::masked_string(text)),
                            )
                        }),
                )
                .when(!matches!(stop.step, StopStep::Stopping), |this| {
                    this.child(cancel)
                })
                .when_some(
                    match stop.step {
                        StopStep::Asking(request) => Some(request),
                        _ => None,
                    },
                    |this, request| {
                        let (id, label) = match request {
                            StopRequest::Graceful => {
                                ("stop-confirm", ghostex_i18n::tr("Stop server"))
                            }
                            StopRequest::Force => ("force-confirm", ghostex_i18n::tr("Force stop")),
                        };
                        this.child(
                            row_button(format!("{id}-{key}"))
                                .child(label)
                                .text_color(chrome_color(0xe28b88, 0xb43d39))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.stop_server(press_key.clone(), port, request, cx);
                                })),
                        )
                    },
                )
                .into_any_element(),
        )
    }

    /// "…and close the dropdown", for the rows that open a site.
    fn close(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        // It may be drawn inside the main window, which must not be removed: removing it quit
        // Ghostex (titlebar/in_window_popup.rs).
        super::titlebar_panels::close_titlebar_popup_window(
            &self.main_app,
            gpui::Window::window_handle(window),
            GpuiTitlebarPopupKind::RemoteSites,
            None,
            cx,
        );
    }

    fn toggle_menu(&mut self, key: &str, menu: RowMenu, cx: &mut gpui::Context<Self>) {
        let button = menu.button(key);
        let open = self.menu.take();
        let was_open = open.is_some_and(|open| open.key == key && open.menu == menu);
        if !was_open && !super::menu_press::closed_by_this_press(&button) {
            self.menu = Some(OpenMenu {
                key: key.to_string(),
                menu,
                above: false,
            });
            // One thing at a time is open in the list.
            self.stop
                .take_if(|stop| !matches!(stop.step, StopStep::Stopping));
        }
        cx.notify();
    }

    /// Escape closes the open menu or question first. `false` when there was none.
    pub(super) fn dismiss(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let question = self
            .stop
            .take_if(|stop| !matches!(stop.step, StopStep::Stopping));
        let dismissed = self.menu.take().is_some() || question.is_some();
        if dismissed {
            cx.notify();
        }
        dismissed
    }

    fn open_embedded(
        &mut self,
        machine_id: Option<String>,
        site: RemoteBrowserSite,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Once this click is over: drawn inside the main window, the panel holds it.
        defer_to_main_app(&self.main_app, cx, move |app, main_window, cx| {
            if let Some(machine_id) = machine_id {
                app.open_remote_browser_site(machine_id, site, main_window, cx);
            } else {
                app.open_local_dev_server(site, main_window, cx);
            }
        });
        self.close(window, cx);
    }

    fn open_externally(
        &mut self,
        machine_id: Option<String>,
        url: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        defer_to_main_app(&self.main_app, cx, move |app, _, cx| {
            app.open_link_outside(&url, machine_id.as_deref(), cx);
        });
        self.close(window, cx);
    }

    fn copy_address(
        &mut self,
        key: String,
        machine_id: Option<String>,
        url: String,
        cx: &mut gpui::Context<Self>,
    ) {
        defer_to_main_app(&self.main_app, cx, move |app, _, cx| {
            app.copy_page_address(url, machine_id.as_deref(), cx);
        });
        self.copied = Some((key, std::time::Instant::now()));
        self.menu = None;
        cx.notify();
    }

    fn render_group(
        &self,
        group: &MachineGroup,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = group.id.clone();
        let note = |words: String| {
            div()
                .px(px(ROW_PADDING))
                .py(px(6.0))
                .text_size(px(12.0))
                .line_height(px(16.2))
                .text_color(chrome_ink().opacity(0.58))
                .child(crate::app::screenshot_mode::masked_string(words))
        };
        let name = if group.local {
            ghostex_i18n::tr("This computer").to_string()
        } else {
            crate::app::screenshot_mode::masked_string(group.name.clone()).to_string()
        };
        // This computer is looked at again every few seconds: only the first look needs a word.
        let looking = group.loading && (!group.local || self.local_checked_at.is_none());
        let state = if looking {
            Some(if group.connected {
                ghostex_i18n::tr("Checking…")
            } else {
                ghostex_i18n::tr("Connecting…")
            })
        } else {
            (!group.connected).then(|| ghostex_i18n::tr("Not connected"))
        };
        let heading = h_flex()
            .h(px(30.0))
            .items_center()
            .gap(px(7.0))
            .px(px(ROW_PADDING))
            .text_size(px(12.0))
            .text_color(chrome_ink().opacity(0.58))
            .child(
                site_icon(TITLEBAR_ICON_DEVICE_DESKTOP, 14.0)
                    .text_color(chrome_ink().opacity(0.58)),
            )
            .child(div().min_w_0().truncate().child(name))
            .child(div().flex_1())
            .children(state.map(|state| div().flex_shrink_0().child(state)))
            .when(!group.connected && !group.loading, |this| {
                this.child(
                    row_button(format!("connect-{id}"))
                        .child("Connect")
                        .on_click(
                            cx.listener(move |panel, _, _, cx| panel.connect(id.clone(), cx)),
                        ),
                )
            });
        let none = group.connected && !looking && group.error.is_none();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(heading)
            .children(
                group
                    .error
                    .clone()
                    .map(|error| note(error).text_color(chrome_color(0xd5ae6b, 0x8a5c16))),
            )
            .when(none && group.sites.is_empty(), |this| {
                this.child(note(
                    ghostex_i18n::tr(if group.local {
                        "No dev servers found. Start one on this computer and it shows up here."
                    } else {
                        "No dev servers found. Start one on that computer, then press Check again."
                    })
                    .to_string(),
                ))
            })
            .children(
                group
                    .sites
                    .iter()
                    .map(|site| self.render_site(group, site, window, cx)),
            )
            .into_any_element()
    }

    fn render_site(
        &self,
        group: &MachineGroup,
        site: &RemoteBrowserSite,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let key = format!("{}-{}", group.id, site.port);
        let focus = self.row_focus.get(&key);
        let menu = self.menu.as_ref().filter(|menu| menu.key == key);
        let copied = self
            .copied
            .as_ref()
            .is_some_and(|(id, time)| id == &key && time.elapsed() < Duration::from_secs(2));
        let asking = self.stop.as_ref().is_some_and(|stop| stop.key == key);
        let pointed = match &self.menu {
            Some(_) => menu.is_some(),
            None => self.hovered.as_ref() == Some(&key),
        };
        let active = pointed
            || copied
            || focus.is_some_and(|focus| {
                window.last_input_was_keyboard() && focus.contains_focused(window, cx)
            });
        let title = crate::app::screenshot_mode::masked_string(site.label());
        let full_title = title.clone();
        let address = site_address(&site.url);
        let subtitle = crate::app::screenshot_mode::masked_string(match &site.process {
            Some(process) => format!("{address} · {process}"),
            None => address,
        });
        let icon = match &site.favicon {
            Some(icon) => crate::data_url_image::sharp_picture(icon.image.clone(), 0.0, |_| 0.0)
                .size(px(18.0))
                .into_any_element(),
            None => site_icon(BROWSER_ICON_WORLD, 15.0)
                .text_color(chrome_ink().opacity(0.58))
                .into_any_element(),
        };
        let tile = div()
            .relative()
            .flex_shrink_0()
            .flex()
            .size(px(ICON_TILE))
            .items_center()
            .justify_center()
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .bg(chrome_ink().opacity(0.08))
            .child(icon)
            .child(
                // The ring parts the dot from the icon below it.
                div()
                    .absolute()
                    .right(px(-3.0))
                    .bottom(px(-3.0))
                    .p(px(2.0))
                    .rounded_full()
                    .bg(titlebar_background())
                    .child(status_dot(site.status_color())),
            );
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(
                resource_name_text()
                    .id(format!("title-{key}"))
                    .child(title)
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(full_title.clone()).build(window, cx)
                    }),
            )
            .child(resource_detail_text().child(subtitle));
        let buttons = active && !asking;
        let words = self.row_words(group, site).filter(|_| !buttons && !asking);
        let row = h_flex()
            .id(format!("row-{key}"))
            .h(px(50.0))
            .w_full()
            .items_center()
            .gap(px(ROW_GAP))
            .px(px(ROW_PADDING))
            .child(tile)
            .child(text)
            .children(words.map(|(words, color)| {
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(color)
                    .child(words)
            }))
            .when(buttons, |row| {
                row.child(self.render_buttons(group, site, &key, menu, copied, cx))
            });
        let hover_key = key.clone();
        v_flex()
            .id(format!("site-{key}"))
            .flex_shrink_0()
            .w_full()
            .rounded(px(RESOURCE_CARD_RADIUS))
            .when(active || asking, |this| this.bg(chrome_ink().opacity(0.07)))
            .when_some(focus, |this, focus| {
                this.track_focus(focus)
                    .focus_visible(|this| this.shadow(row_focus_ring()))
            })
            .on_hover(cx.listener(move |panel, hovered: &bool, _, cx| {
                if *hovered {
                    panel.hovered = Some(hover_key.clone());
                } else {
                    panel.hovered.take_if(|key| *key == hover_key);
                }
                cx.notify();
            }))
            .child(row)
            .children(self.render_stop(&key, site, cx))
            .into_any_element()
    }

    /// The word at the end of a row: what is off, or why it has no Stop.
    fn row_words(&self, group: &MachineGroup, site: &RemoteBrowserSite) -> Option<(String, Hsla)> {
        let quiet: Hsla = chrome_ink().opacity(0.58).into();
        if let Some(trouble) = site.trouble() {
            let broken = matches!(site.status, Some(500..=599));
            let color = if broken {
                chrome_color(0xe28b88, 0xb43d39).into()
            } else {
                quiet
            };
            return Some((trouble, color));
        }
        if group.local && super::share_link_popover::is_port_shared(site.port) {
            return Some((ghostex_i18n::tr("Shared").to_string(), quiet));
        }
        let kept = site.local_server.as_ref()?.kept?;
        Some((kept.label().to_string(), quiet))
    }

    /// URL, Stop and ⋯, on the row the pointer or the keyboard is on.
    fn render_buttons(
        &self,
        group: &MachineGroup,
        site: &RemoteBrowserSite,
        key: &str,
        menu: Option<&OpenMenu>,
        copied: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let menu_of = |kind: RowMenu| menu.filter(|menu| menu.menu == kind);
        let url = site.can_open.then(|| {
            let button = row_button(format!("url-{key}"))
                .child(if copied {
                    ghostex_i18n::tr("Copied")
                } else {
                    ghostex_i18n::tr("URL")
                })
                .child(
                    site_icon(
                        if copied {
                            "titlebar/check.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        },
                        12.0,
                    )
                    .text_color(chrome_ink().opacity(0.58)),
                );
            let open = menu_of(RowMenu::Url);
            let rows = open.map(|_| self.url_rows(group, site, key, cx));
            self.menu_trigger(button, key, RowMenu::Url, open, rows, cx)
        });
        let server = site.local_server.as_ref();
        let stop = server.filter(|server| server.kept.is_none()).map(|server| {
            let (key, server) = (key.to_string(), server.clone());
            row_button(format!("stop-{key}"))
                .child(site_icon("titlebar/player-stop.svg", 13.0))
                .child(ghostex_i18n::tr("Stop"))
                .on_click(cx.listener(move |panel, _, _, cx| {
                    panel.menu = None;
                    panel.ask_to_stop(&key, &server, cx);
                }))
        });
        // A server of another computer that answers has nothing left for it.
        let more = (group.local || !site.can_open).then(|| {
            let button = row_button(format!("more-{key}"))
                .w(px(ROW_BUTTON_HEIGHT))
                .px_0()
                .aria_label(ghostex_i18n::tr("More"))
                .child(site_icon(TITLEBAR_ICON_DOTS, 15.0));
            let open = menu_of(RowMenu::More);
            let rows = open.map(|_| self.more_rows(group, site, key, cx));
            self.menu_trigger(button, key, RowMenu::More, open, rows, cx)
        });
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .children(url)
            .children(stop)
            .children(more)
            .into_any_element()
    }

    /// A button with its menu, which is drawn over the panel.
    fn menu_trigger(
        &self,
        button: gpui::Stateful<gpui::Div>,
        key: &str,
        menu: RowMenu,
        open: Option<&OpenMenu>,
        rows: Option<Vec<AnyElement>>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let click_key = key.to_string();
        let button = button
            .when(open.is_some(), |this| {
                let bounds = self.menu_button.clone();
                this.bg(chrome_ink().opacity(0.20))
                    .on_prepaint(move |rect, _, _| bounds.set(rect))
            })
            .on_click(cx.listener(move |panel, _, _, cx| panel.toggle_menu(&click_key, menu, cx)));
        let list = open.zip(rows).map(|(open, rows)| {
            let closes = menu.button(key);
            let (panel, trigger) = (self.bounds.clone(), self.menu_button.clone());
            let above = open.above;
            let this = cx.weak_entity();
            gpui::deferred(
                v_flex()
                    .id("dev-server-menu")
                    .absolute()
                    .right_0()
                    .map(|this| {
                        let offset = px(ROW_BUTTON_HEIGHT + 4.0);
                        if above {
                            this.bottom(offset)
                        } else {
                            this.top(offset)
                        }
                    })
                    .w(px(236.0))
                    .p(px(5.0))
                    .rounded(px(RESOURCE_PANEL_RADIUS))
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .bg(popup_menu_surface())
                    .shadow_lg()
                    .occlude()
                    .on_prepaint(move |rect, _, cx| {
                        // Its height is known only now.
                        if !above && rect.bottom() > panel.get().bottom() - px(6.0) {
                            let this = this.clone();
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |panel, cx| {
                                    if let Some(menu) = &mut panel.menu {
                                        menu.above = true;
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    })
                    .on_mouse_down_out(cx.listener(
                        move |panel, event: &gpui::MouseDownEvent, _, cx| {
                            // The button closes it itself.
                            if trigger.get().contains(&event.position) {
                                return;
                            }
                            super::menu_press::note_menu_closed(closes.clone());
                            panel.menu = None;
                            cx.notify();
                        },
                    ))
                    .children(rows),
            )
            .with_priority(crate::app::titlebar::in_window_popup::IN_WINDOW_POPUP_MENU_PRIORITY)
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(button)
            .children(list)
            .into_any_element()
    }

    fn url_rows(
        &self,
        group: &MachineGroup,
        site: &RemoteBrowserSite,
        key: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let machine = (!group.local).then(|| group.id.clone());
        let (embedded, embedded_site) = (machine.clone(), site.clone());
        let (outside, outside_url) = (machine, site.url.clone());
        vec![
            menu_row("open-embedded", BROWSER_ICON_WORLD, "Open embedded")
                .on_click(cx.listener(move |panel, _, window, cx| {
                    panel.open_embedded(embedded.clone(), embedded_site.clone(), window, cx);
                }))
                .into_any_element(),
            menu_row(
                "open-externally",
                TITLEBAR_ICON_EXTERNAL_LINK,
                "Open externally",
            )
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.open_externally(outside.clone(), outside_url.clone(), window, cx);
            }))
            .into_any_element(),
            self.copy_row(group, site, key, cx),
        ]
    }

    fn copy_row(
        &self,
        group: &MachineGroup,
        site: &RemoteBrowserSite,
        key: &str,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let machine = (!group.local).then(|| group.id.clone());
        let (key, url) = (key.to_string(), site.url.clone());
        menu_row("copy-address", "titlebar/copy.svg", "Copy address")
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.copy_address(key.clone(), machine.clone(), url.clone(), cx);
            }))
            .into_any_element()
    }

    fn more_rows(
        &self,
        group: &MachineGroup,
        site: &RemoteBrowserSite,
        key: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut notes = Vec::new();
        if !site.can_open {
            rows.push(self.copy_row(group, site, key, cx));
            notes.push(
                ghostex_i18n::tr(
                    "Something listens on this port, but it didn't answer with a web page.",
                )
                .to_string(),
            );
        }
        if group.local {
            let (port, title) = (site.port, site.label());
            let blocked =
                super::share_link_popover::is_port_share_blocked(port, site.process.as_deref());
            if blocked.is_some() {
                notes.push(ghostex_i18n::tr("This port can't be shared.").to_string());
            } else {
                let label = if super::share_link_popover::is_port_shared(port) {
                    "Manage share link…"
                } else {
                    "Share link…"
                };
                rows.push(
                    menu_row("share-link", "titlebar/link.svg", label)
                        .on_click(cx.listener(move |panel, _, window, cx| {
                            panel.menu = None;
                            cx.notify();
                            super::share_link_popover::open_share_link_popover(
                                super::share_link_popover::ShareLinkTarget::Port {
                                    port,
                                    title: title.clone(),
                                },
                                None,
                                Some(gpui::Window::window_handle(window)),
                                cx,
                            );
                        }))
                        .into_any_element(),
                );
            }
        }
        if let Some(kept) = site.local_server.as_ref().and_then(|server| server.kept) {
            notes.push(kept.reason().to_string());
        } else if let Some(time) = site.answered_in {
            notes.push(ghostex_i18n::tr_args(
                "Answers in {time} ms",
                &[("time", &time.as_millis().to_string())],
            ));
        }
        if !rows.is_empty() && !notes.is_empty() {
            let line = div()
                .my(px(5.0))
                .mx(px(4.0))
                .h(px(1.0))
                .bg(chrome_ink().opacity(0.10));
            rows.push(line.into_any_element());
        }
        rows.extend(notes.into_iter().map(|note| {
            div()
                .px(px(9.0))
                .py(px(4.0))
                .text_size(px(12.0))
                .line_height(px(17.0))
                .text_color(chrome_ink().opacity(0.58))
                .child(note)
                .into_any_element()
        }));
        rows
    }
}

impl Drop for RemoteSitesPanel {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

const ROW_PADDING: f32 = 8.0;
const ROW_GAP: f32 = 10.0;
const ICON_TILE: f32 = 30.0;
const ROW_BUTTON_HEIGHT: f32 = 26.0;

fn site_icon(path: &'static str, size: f32) -> gpui::Svg {
    svg()
        .path(path)
        .size(px(size))
        .text_color(chrome_ink().opacity(0.82))
}

fn status_dot(color: u32) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(7.0))
        .rounded_full()
        .bg(chrome_color(
            color,
            match color {
                0x7acb9d | 0x9bb79f => 0x287a48,
                0xe28b88 => 0xb43d39,
                0xd5ae6b => 0x8a5c16,
                _ => 0x666666,
            },
        ))
}

/// `url` as a row shows it.
fn site_address(url: &str) -> String {
    url.strip_prefix("http://")
        .unwrap_or(url)
        .trim_end_matches('/')
        .to_string()
}

fn row_focus_ring() -> Vec<gpui::BoxShadow> {
    super::native_modal_kit::ui_focus_ring(chrome_ink().into())
}

fn row_button(id: String) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .flex_shrink_0()
        .h(px(ROW_BUTTON_HEIGHT))
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(9.0))
        .rounded(px(RESOURCE_CONTROL_RADIUS))
        .bg(chrome_ink().opacity(0.10))
        .text_size(px(12.0))
        .text_color(chrome_ink().opacity(0.90))
        .cursor_pointer()
        .hover(|this| this.bg(chrome_ink().opacity(0.18)))
        .tab_index(0)
        .focus_visible(|this| this.shadow(row_focus_ring()))
}

fn menu_row(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .role(gpui::Role::MenuItem)
        .h(px(32.0))
        .items_center()
        .gap(px(10.0))
        .px(px(9.0))
        .rounded(px(RESOURCE_CARD_RADIUS))
        .text_size(px(13.0))
        .text_color(chrome_ink().opacity(0.90))
        .cursor_pointer()
        .hover(|this| this.bg(chrome_ink().opacity(0.08)))
        .tab_index(0)
        .focus_visible(|this| this.bg(chrome_ink().opacity(0.08)))
        .child(site_icon(icon, 15.0).text_color(chrome_ink().opacity(0.62)))
        .child(ghostex_i18n::tr(label))
}

fn toolbar_segment(id: &'static str) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .px(px(15.0))
        .border_l_1()
        .border_color(chrome_ink().opacity(0.12))
        .text_size(px(TITLEBAR_POPUP_READING_HEADER_BUTTON_TEXT_SIZE))
        .font_weight(FontWeight::NORMAL)
        .text_color(chrome_ink().opacity(0.78))
}

impl Render for RemoteSitesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        for group in &self.groups {
            for site in &group.sites {
                self.row_focus
                    .entry(format!("{}-{}", group.id, site.port))
                    .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true));
            }
        }
        // This computer is looked at every few seconds: only the first look counts here.
        let loading = self
            .groups
            .iter()
            .any(|group| group.loading && (!group.local || self.local_checked_at.is_none()));
        let sites = self.groups.iter().flat_map(|group| &group.sites);
        let checked = sites.map(|site| site.checked_at).max();
        let check_again = match checked.map(|at| at.elapsed().unwrap_or_default().as_secs()) {
            _ if loading => ghostex_i18n::tr("Checking…").to_string(),
            Some(age @ 60..) => ghostex_i18n::tr_args(
                "Check again (last checked {minutes} min ago)",
                &[("minutes", &(age / 60).to_string())],
            ),
            _ => ghostex_i18n::tr("Check again").to_string(),
        };
        let bounds = self.bounds.clone();
        let button = |id: &'static str, icon: &'static str| {
            toolbar_segment(id)
                .px_0()
                .w(px(TITLEBAR_POPUP_READING_HEADER_HEIGHT))
                .child(
                    site_icon(icon, TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE)
                        .text_color(chrome_ink().opacity(0.78)),
                )
        };
        let header = resource_header()
            .child(
                resource_heading()
                    .child(
                        site_icon(BROWSER_ICON_WORLD, 18.0).text_color(chrome_ink().opacity(0.96)),
                    )
                    .child(div().truncate().child(ghostex_i18n::tr("Dev servers"))),
            )
            .child(
                button("remote-sites-info", TITLEBAR_ICON_INFO)
                    .cursor_pointer()
                    .hover(|this| this.bg(chrome_ink().opacity(0.14)))
                    .when(self.info_open, |this| this.bg(chrome_ink().opacity(0.14)))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("About dev servers").build(window, cx)
                    })
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.info_open = !panel.info_open;
                        cx.notify();
                    })),
            )
            .child(
                button("remote-sites-refresh", BROWSER_ICON_RELOAD)
                    .when(loading, |this| this.opacity(0.45))
                    .when(!loading, |this| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(chrome_ink().opacity(0.14)))
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.menu = None;
                                panel.refresh(cx);
                            }))
                    })
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(check_again.clone()).build(window, cx)
                    }),
            );
        let info = self.info_open.then(|| {
            div()
                .flex_shrink_0()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(chrome_ink().opacity(0.12))
                .text_size(px(12.0))
                .line_height(px(16.2))
                .text_color(chrome_ink().opacity(0.62))
                .child(ghostex_i18n::tr("Servers on this computer come first and keep themselves up to date. Press Check again to look at your other computers again. Their servers use the Tailscale address, which works in any browser of yours, when they answer there."))
        });
        let last = self.groups.len().saturating_sub(1);
        let list = v_flex()
            .id("remote-sites-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(8.0))
            .children(self.groups.iter().enumerate().map(|(at, group)| {
                v_flex()
                    .flex_shrink_0()
                    .child(self.render_group(group, window, cx))
                    .when(at < last, |this| {
                        this.child(
                            div()
                                .mx(px(ROW_PADDING))
                                .my(px(6.0))
                                .h(px(1.0))
                                .bg(chrome_ink().opacity(0.07)),
                        )
                    })
            }));
        resource_panel_frame()
            .on_prepaint(move |rect, _, _| bounds.set(rect))
            .child(
                v_flex()
                    .size_full()
                    .overflow_hidden()
                    .child(header)
                    .children(info)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .min_h_0()
                            .flex_1()
                            .child(list)
                            .child(
                                Scrollbar::vertical(&self.scroll)
                                    .thickness(px(TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH)),
                            ),
                    ),
            )
    }
}
