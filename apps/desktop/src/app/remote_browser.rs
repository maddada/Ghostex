use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::browser_favicon_cache::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::browser_route::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::remote::browser_tunnel::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::machine_urls::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::window_glass::*;
use crate::app::model::browser_parked_runtime::*;
use crate::app::model::browser_profiles::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::titlebar_mode::*;
use crate::app::open_outside_notice::OutsideAddress;
use crate::app::window::share_link_popover::ports_with_share_links;
use crate::cef;
use crate::prelude::*;
use crate::shared_settings;

#[derive(Default)]
pub(crate) struct RemoteBrowserRuntime {
    pub(crate) tunnels: HashMap<String, Arc<RemoteBrowserTunnel>>,
    pending: HashSet<String>,
    context_pending: HashSet<String>,
    pub(crate) errors: HashMap<String, String>,
}

/// A computer's Browser tunnel, shared by every window on this computer, and the port its last
/// tunnel had.
struct SharedRemoteBrowserTunnel {
    tunnel: std::sync::Weak<RemoteBrowserTunnel>,
    port: u16,
    /// Its ports that were opened for the default browser (`browser_tunnel/passed_on_port.rs`),
    /// for the computer's next tunnel.
    passed_on: Vec<PassedOn>,
}

thread_local! {
    /// CDXC:Browser 2026-12-16 WHY:
    /// Every window's Browser tabs for one computer and Browser profile share one saved cookie jar
    /// (CDXC:Browser 2026-12-16 DECISION in cef/shell/remote_browser.rs), and that jar has one
    /// proxy port. Each window starting its own tunnel made the windows re-point the shared jar at
    /// their own ports, and closing one window then cut the other's pages. So windows share the
    /// computer's tunnel: each holds an `Arc`, and the tunnel stops (its `Drop`) when the last window
    /// lets go. A reconnect asks for the last port again. A Windows computer's tunnel reaches it
    /// through a window's own gxserver connection, so each window that uses it adds its connection
    /// (`use_gxserver_route`) and a request skips one whose window closed.
    static SHARED_REMOTE_BROWSER_TUNNELS: RefCell<HashMap<String, SharedRemoteBrowserTunnel>> =
        RefCell::new(HashMap::new());
}

/// The computer's live tunnel another window already started, if any.
fn shared_remote_browser_tunnel(machine_id: &str) -> Option<Arc<RemoteBrowserTunnel>> {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        shared
            .borrow()
            .get(machine_id)
            .and_then(|entry| entry.tunnel.upgrade())
            .filter(|tunnel| tunnel.is_alive())
    })
}

fn remember_shared_remote_browser_tunnel(machine_id: &str, tunnel: &Arc<RemoteBrowserTunnel>) {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        let mut shared = shared.borrow_mut();
        let passed_on = shared
            .remove(machine_id)
            .map(|last| last.passed_on)
            .unwrap_or_default();
        shared.insert(
            machine_id.to_string(),
            SharedRemoteBrowserTunnel {
                tunnel: Arc::downgrade(tunnel),
                port: tunnel.port,
                passed_on,
            },
        )
    });
}

pub(crate) fn remember_passed_on_port(machine_id: &str, port: PassedOn) {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        if let Some(entry) = shared.borrow_mut().get_mut(machine_id) {
            entry.passed_on.retain(|known| known.there != port.there);
            entry.passed_on.push(port);
        }
    });
}

fn forget_passed_on_port(machine_id: &str, there: u16) {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        if let Some(entry) = shared.borrow_mut().get_mut(machine_id) {
            entry.passed_on.retain(|known| known.there != there);
        }
    });
}

/// Whether a tab of the default browser may still show `machine_id`'s page at another computer's
/// number `here`.
pub(crate) fn another_computer_had_port(machine_id: &str, here: u16) -> bool {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        shared
            .borrow()
            .iter()
            .filter(|(computer, _)| *computer != machine_id)
            .any(|(_, entry)| entry.passed_on.iter().any(|port| port.here == here))
    })
}

/// A computer the user turned off or removed gives up its ports at once, also while another window
/// is still connected to it.
pub(crate) fn close_passed_on_ports_of_unsaved_machines(
    settings: &serde_json::Map<String, serde_json::Value>,
) {
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        for (machine_id, entry) in shared.borrow().iter() {
            if gpui_remote_machine_is_off(settings, machine_id)
                && let Some(tunnel) = entry.tunnel.upgrade()
            {
                tunnel.end_all_passed_on();
            }
        }
    });
}

/// The ports that open again with the computer's next tunnel.
fn passed_on_ports(machine_id: &str) -> Vec<PassedOn> {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    if gpui_remote_machine_is_off(settings.object(), machine_id) {
        return Vec::new();
    }
    SHARED_REMOTE_BROWSER_TUNNELS.with(|shared| {
        shared
            .borrow()
            .get(machine_id)
            .map(|entry| entry.passed_on.clone())
            .unwrap_or_default()
    })
}

fn last_remote_browser_tunnel_port(machine_id: &str) -> Option<u16> {
    SHARED_REMOTE_BROWSER_TUNNELS
        .with(|shared| shared.borrow().get(machine_id).map(|entry| entry.port))
}

/// Opens the computer's ports again, each only at the number the browser's tab has.
fn open_passed_on_ports(machine_id: &str, tunnel: &Arc<RemoteBrowserTunnel>, cx: &gpui::App) {
    let (given_up, ports): (Vec<_>, Vec<_>) = passed_on_ports(machine_id)
        .into_iter()
        .partition(|port| tunnel.gave_up_passed_on(port.there));
    for port in given_up {
        forget_passed_on_port(machine_id, port.there);
        tunnel.end_passed_on(port.there);
    }
    let closed: Vec<_> = ports
        .into_iter()
        .filter(|port| !tunnel.passes_on(port.there))
        .collect();
    if closed.is_empty() {
        return;
    }
    let tunnel = tunnel.clone();
    let open = async move {
        // Not at a number that got a Share Link meanwhile (outside_address.rs). Not known, the
        // next round asks again.
        let Some(shared) = ports_with_share_links().await else {
            return;
        };
        for port in closed {
            if !shared.contains(&port.here) {
                tunnel.pass_on(port.there, port.here);
            }
        }
    };
    cx.background_executor().spawn(open).detach();
}

/// Lets go of this window's hold on a computer's tunnel: it stops only when no other window holds
/// it, or now when it already died.
pub(crate) fn release_remote_browser_tunnel(tunnel: Arc<RemoteBrowserTunnel>) {
    // A reconnect can upgrade the registry's weak reference until the last owner
    // releases it. Take ownership before scheduling teardown so it cannot be reused.
    if tunnel.is_alive() {
        if let Some(last) = Arc::into_inner(tunnel) {
            let _ = std::thread::Builder::new()
                .name("ghostex-browser-tunnel-stop".into())
                .spawn(move || drop(last));
        }
    } else {
        let _ = std::thread::Builder::new()
            .name("ghostex-browser-tunnel-stop".into())
            .spawn(move || tunnel.stop());
    }
}

impl GhostexGpuiApp {
    pub(crate) fn browser_project_remote_machine_id(&self) -> Option<String> {
        self.browser_tabs_project_id
            .as_deref()
            .and_then(gpui_remote_project_reference_from_project_id)
            .map(|reference| reference.remote_machine_id)
    }

    /// CDXC:RemoteMachines 2026-09-23 WHY:
    /// Ordinary new Browser tabs belong to their machine-scoped project just like remote links. Assign that computer before the first page load; an unassigned tab uses the local CEF context and sends a remote project's localhost address to this computer.
    pub(crate) fn assign_new_browser_tab_project_machine(&mut self, tab_id: BrowserTabId) {
        let remote_machine_id = self.browser_project_remote_machine_id();
        if let Some(tab) = self
            .browser_tabs
            .tabs
            .iter_mut()
            .find(|tab| tab.id == tab_id)
        {
            tab.remote_machine_id = remote_machine_id;
            tab.runtime_favicon_image =
                browser_favicon_cache_lookup(&tab.url, tab.remote_machine_id.as_deref());
        }
    }

    /// CDXC:RemoteMachines 2026-09-23 WHY:
    /// A loopback link names the session's computer. The OS browser would open this computer instead, so a remote terminal link that opens in Ghostex uses the machine's embedded SOCKS context. One that goes to the default browser takes `open_link_outside` instead. Carry the originating terminal identity through the deferred open, and scope tab reuse to that same machine.
    pub(crate) fn try_open_remote_loopback_link(
        &mut self,
        url: &str,
        target: GpuiEngineTerminalEventTarget,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !gpui_remote_link_is_loopback(url) {
            return false;
        }
        let Some(remote_project) = self.remote_project_for_terminal_target(target) else {
            return false;
        };
        self.open_remote_machine_loopback_link(url, remote_project, cx);
        true
    }

    /// The remote machine and project a terminal or chat session lives on, `None` for this
    /// computer's own sessions.
    ///
    /// CDXC:RemoteMachines 2026-11-11 WHY: An Agents shell id is only unique inside one project's workspace (each parked workspace counts its own ids), and `remote_attach_sessions` keeps the entries of remote projects that are not on screen. Matching the id against the whole map took a local chat for a session on another computer whenever a remote project once on screen had used the same id, so its Ghostex page card (a 127.0.0.1 address) went to that remote project's Browser with "Page opened in <project>" instead of the floating page window. The id is resolved the way the rest of the app resolves it (`workspace_terminal_key_for_shell_session`: this project's local tabs, side chats, then the remote project on screen).
    pub(crate) fn remote_project_for_terminal_target(
        &self,
        target: GpuiEngineTerminalEventTarget,
    ) -> Option<GpuiRemoteProjectReference> {
        match target {
            GpuiEngineTerminalEventTarget::Agents(session_id) => {
                match self.workspace_terminal_key_for_shell_session(session_id)? {
                    GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                        Some(GpuiRemoteProjectReference {
                            remote_machine_id: key.remote_machine_id,
                            project_id: key.project_id,
                        })
                    }
                    GpuiWorkspaceTerminalSessionKey::Local(_) => None,
                }
            }
            GpuiEngineTerminalEventTarget::Command(session_id) => self
                .command_remote_action_session_for_command_tab(session_id)
                .map(|reference| GpuiRemoteProjectReference {
                    remote_machine_id: reference.remote_machine_id,
                    project_id: reference.project_id,
                }),
        }
    }

    /// Opens a loopback address of `remote_project`'s machine in a Browser tab on that machine's
    /// network, the project's own tab set.
    pub(crate) fn open_remote_machine_loopback_link(
        &mut self,
        url: &str,
        remote_project: GpuiRemoteProjectReference,
        cx: &mut gpui::Context<Self>,
    ) {
        let message = GpuiSidebarOpenBrowserUrlMessage {
            url: url.to_string(),
            reuse: GpuiBrowserRendererOpenReuse::Similar,
            from_quick_header: false,
            project_id: Some(gpui_remote_scoped_project_id(
                &remote_project.remote_machine_id,
                &remote_project.project_id,
            )),
        };
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_browser_url_from_renderer_command_with_machine(
                    message,
                    Some(remote_project.remote_machine_id),
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// The address the system browser opens for a Browser tab's page. A remote machine's tab
    /// (`remote_machine_id`) may show that machine's own localhost, which the system browser may
    /// not reach (CDXC:Browser 2026-12-28 in open_outside_notice.rs); its gxserver opens through
    /// this computer's tunnel (`gpui_remote_machine_url`).
    pub(crate) fn browser_tab_outside_address(
        &self,
        url: &str,
        remote_machine_id: Option<&str>,
    ) -> OutsideAddress {
        let Some(machine_id) = remote_machine_id.filter(|_| gpui_remote_link_is_loopback(url))
        else {
            return OutsideAddress::Opens(url.to_string());
        };
        let resolved = self
            .gpui_remote_gxserver_request_target(machine_id)
            .map(|target| gpui_remote_machine_url(url, &target));
        match resolved {
            Some(GpuiRemoteMachineUrl::Gxserver(url)) => OutsideAddress::Opens(url),
            Some(GpuiRemoteMachineUrl::AsWritten) => OutsideAddress::Opens(url.to_string()),
            Some(GpuiRemoteMachineUrl::MachineLoopback) | None => OutsideAddress::OnComputer {
                machine_id: machine_id.to_string(),
                name: gpui_remote_machine_name_from_settings(machine_id)
                    .unwrap_or_else(|| "the remote computer".to_string()),
            },
        }
    }

    pub(crate) fn render_remote_browser_placeholder(
        &self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let name = gpui_remote_machine_name_from_settings(machine_id)
            .unwrap_or_else(|| "Remote computer".into());
        let connected = self.remote_gxserver_connections.contains_key(machine_id);
        let error = self.remote_browser.errors.get(machine_id).cloned();
        let pending = self.remote_browser.pending.contains(machine_id);
        let detail = error.unwrap_or_else(|| {
            if !connected {
                "Connect this computer to open its local sites.".into()
            } else if pending {
                "Connecting the browser to this computer…".into()
            } else {
                "Preparing the remote browser…".into()
            }
        });
        let id = machine_id.to_string();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .p(px(24.0))
            .bg(glass_clear(chrome_color(0x101010, 0xffffff).into()))
            .child(
                svg()
                    .path(BROWSER_ICON_WORLD)
                    .size(px(28.0))
                    .text_color(chrome_color(0xaaaaaa, 0x666666)),
            )
            .child(
                div()
                    .text_size(px(20.0))
                    .text_color(chrome_color(0xeeeeee, 0x252525))
                    .child(name),
            )
            .child(
                div()
                    .max_w(px(480.0))
                    .text_size(px(12.0))
                    .text_color(chrome_color(0xaaaaaa, 0x666666))
                    .child(detail),
            )
            .when(!pending, |body| {
                body.child(
                    div()
                        .id("remote-browser-retry")
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(glass_divider(chrome_color(0x3b3b3b, 0xd4d4d4).into()))
                        .bg(glass_card(chrome_color(0x252525, 0xf0f0f0).into(), 1.5))
                        .text_color(chrome_color(0xeeeeee, 0x252525))
                        .cursor_pointer()
                        .child(if connected { "Retry" } else { "Connect" })
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if connected {
                                app.ensure_remote_browser_tunnel(&id, true, cx);
                                app.sync_active_browser_tab_to_surface(window, cx);
                            } else {
                                let command = serde_json::json!({ "remoteMachineId": id });
                                app.handle_gpui_reconnect_remote_machine_message(
                                    command.as_object().expect("object"),
                                    cx,
                                );
                            }
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// The CEF profile a page loaded from another computer opens in; `None` while the way there is
    /// not ready.
    pub(crate) fn remote_page_profile(
        &mut self,
        machine_id: &str,
        profile_id: BrowserProfileId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<String> {
        use sha2::{Digest, Sha256};
        let tunnel = self.ensure_remote_browser_tunnel(machine_id, false, cx)?;
        let identity = hex::encode(Sha256::digest(machine_id.as_bytes()));
        let profile = cef::remote_browser_profile(&identity[..16], profile_id.0);
        self.prepare_remote_browser_context(machine_id, &profile, tunnel.port, cx)
            .then_some(profile)
    }

    pub(crate) fn prepare_remote_browser_context(
        &mut self,
        machine_id: &str,
        profile: &str,
        port: u16,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match cef::prepare_remote_browser_context(profile, port) {
            Ok(true) => return true,
            Err(error) => {
                self.remote_browser
                    .errors
                    .insert(machine_id.to_string(), error.to_string());
                return false;
            }
            Ok(false) => {}
        }
        if !self
            .remote_browser
            .context_pending
            .insert(profile.to_string())
        {
            return false;
        }
        let profile = profile.to_string();
        let machine_id = machine_id.to_string();
        cx.spawn(async move |this, cx| {
            for _ in 0..200 {
                cx.background_executor().timer(Duration::from_millis(25)).await;
                let done = this.update_in(cx, |app, window, cx| {
                    if app.remote_browser.tunnels.get(&machine_id).is_none_or(|tunnel| tunnel.port != port) {
                        app.remote_browser.context_pending.remove(&profile); return true;
                    }
                    match cef::prepare_remote_browser_context(&profile, port) {
                        Ok(false) => false,
                        result => {
                            app.remote_browser.context_pending.remove(&profile);
                            if let Err(error) = result {
                                app.remote_browser.errors.insert(machine_id.clone(), error.to_string());
                                app.pending_startup_browser_remote_machines.remove(&machine_id);
                            } else {
                                if app.active_mode == TitlebarMode::Browser
                                    && app
                                        .project_editor_shell
                                        .is_mode_awake(TitlebarMode::Browser)
                                {
                                    app.sync_active_browser_tab_to_surface(window, cx);
                                }
                                app.reload_pending_startup_browser_tabs_for_remote_machine(&machine_id, cx);
                            }
                            cx.notify(); true
                        }
                    }
                }).unwrap_or(true);
                if done { return; }
            }
            let _ = this.update(cx, |app, cx| {
                app.remote_browser.context_pending.remove(&profile);
                app.pending_startup_browser_remote_machines.remove(&machine_id);
                app.remote_browser.errors.insert(machine_id, "The remote browser network did not initialize. Reconnect the computer to try again.".into());
                cx.notify();
            });
        }).detach();
        false
    }
    pub(crate) fn fetch_remote_tab_favicon(
        &self,
        runtime_key: u64,
        tab_id: BrowserTabId,
        favicon_url: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let tabs = match self.browser_runtime_owner_for_key(runtime_key) {
            Some(BrowserRuntimeOwner::Live) => &self.browser_tabs,
            Some(BrowserRuntimeOwner::Parked(ref id)) => {
                match self.parked_browser_tabs_by_project.get(id) {
                    Some(tabs) => tabs,
                    None => return,
                }
            }
            None => return,
        };
        let Some(tab) = tabs.tab(tab_id) else {
            return;
        };
        let Some(machine_id) = tab.remote_machine_id.as_deref() else {
            return;
        };
        let Some(tunnel) = self.remote_browser.tunnels.get(machine_id).cloned() else {
            return;
        };
        let page_url = tab.url.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let image = background
                .spawn(async move { fetch_remote_browser_favicon(&favicon_url, tunnel.port) })
                .await;
            let Some(image) = image else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let tabs = match app.browser_runtime_owner_for_key(runtime_key) {
                    Some(BrowserRuntimeOwner::Live) => &mut app.browser_tabs,
                    Some(BrowserRuntimeOwner::Parked(ref id)) => {
                        match app.parked_browser_tabs_by_project.get_mut(id) {
                            Some(tabs) => tabs,
                            None => return,
                        }
                    }
                    None => return,
                };
                if let Some(tab) = tabs
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == tab_id && tab.url == page_url)
                {
                    if let Some(cache_key) =
                        browser_favicon_cache_key(&tab.url, tab.remote_machine_id.as_deref())
                    {
                        browser_favicon_cache_store_image(&cache_key, &image);
                    }
                    tab.runtime_favicon_image = Some(image);
                    app.record_browser_history_page(runtime_key, tab_id, "", false);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn ensure_remote_browser_tunnel(
        &mut self,
        machine_id: &str,
        retry: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Arc<RemoteBrowserTunnel>> {
        if let Some(tunnel) = self.remote_browser.tunnels.get(machine_id)
            && tunnel.is_alive()
        {
            return Some(tunnel.clone());
        }
        if self.remote_browser.tunnels.contains_key(machine_id) {
            self.stop_remote_browser_tunnel(machine_id);
        }
        if let Some(tunnel) = shared_remote_browser_tunnel(machine_id) {
            if let Some(target) = self.gpui_remote_gxserver_request_target(machine_id) {
                tunnel.use_gxserver_route(&target);
            }
            self.remote_browser.errors.remove(machine_id);
            self.remote_browser
                .tunnels
                .insert(machine_id.to_string(), tunnel.clone());
            return Some(tunnel);
        }
        if retry {
            self.remote_browser.errors.remove(machine_id);
        }
        if self.remote_browser.pending.contains(machine_id)
            || self.remote_browser.errors.contains_key(machine_id)
        {
            return None;
        }
        let target = self.gpui_remote_gxserver_request_target(machine_id)?;
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let config = gpui_remote_machine_config_from_settings(settings.object(), machine_id)?;
        let generation = self
            .remote_gxserver_connect_generations
            .get(machine_id)
            .copied();
        let route = gpui_remote_browser_route_for_machine(machine_id);
        let previous_port = last_remote_browser_tunnel_port(machine_id);
        let machine_id = machine_id.to_string();
        self.remote_browser.pending.insert(machine_id.clone());
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    start_remote_browser_tunnel(&config, &target, route, previous_port)
                        .map(Arc::new)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this
                    .remote_gxserver_connect_generations
                    .get(&machine_id)
                    .copied()
                    != generation
                    || !this.remote_gxserver_connections.contains_key(&machine_id)
                {
                    return;
                }
                this.remote_browser.pending.remove(&machine_id);
                match result {
                    Ok(tunnel) => {
                        // Another window may have started the computer's tunnel meanwhile: use
                        // that one, so the shared Browser profile keeps one port.
                        let tunnel = match shared_remote_browser_tunnel(&machine_id) {
                            Some(shared) => {
                                if let Some(target) =
                                    this.gpui_remote_gxserver_request_target(&machine_id)
                                {
                                    shared.use_gxserver_route(&target);
                                }
                                release_remote_browser_tunnel(tunnel);
                                shared
                            }
                            None => {
                                remember_shared_remote_browser_tunnel(&machine_id, &tunnel);
                                open_passed_on_ports(&machine_id, &tunnel, cx);
                                tunnel
                            }
                        };
                        this.remote_browser
                            .tunnels
                            .insert(machine_id.clone(), tunnel);
                        if this.active_mode == TitlebarMode::Browser
                            && this
                                .project_editor_shell
                                .is_mode_awake(TitlebarMode::Browser)
                        {
                            this.sync_active_browser_tab_to_surface(window, cx);
                        }
                        this.reload_pending_startup_browser_tabs_for_remote_machine(
                            &machine_id,
                            cx,
                        );
                    }
                    Err(message) => {
                        this.remote_browser
                            .errors
                            .insert(machine_id.clone(), message);
                        this.pending_startup_browser_remote_machines
                            .remove(&machine_id);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        None
    }

    pub(crate) fn remote_browser_tunnel_starts(&self, machine_id: &str) -> bool {
        self.remote_browser.pending.contains(machine_id)
    }

    /// Starts the tunnels again that ended while a page of theirs is open in the default browser,
    /// so its tab goes on working, and opens a port again whose number was taken for a while.
    /// Nothing else asks for them.
    pub(crate) fn keep_passed_on_ports(&mut self, cx: &mut gpui::Context<Self>) {
        let connected: Vec<String> = self.remote_gxserver_connections.keys().cloned().collect();
        for machine_id in connected {
            if !passed_on_ports(&machine_id).is_empty()
                && let Some(tunnel) = self.ensure_remote_browser_tunnel(&machine_id, true, cx)
            {
                open_passed_on_ports(&machine_id, &tunnel, cx);
            }
        }
    }

    pub(crate) fn stop_remote_browser_tunnel(&mut self, machine_id: &str) {
        if let Some(tunnel) = self.remote_browser.tunnels.remove(machine_id) {
            release_remote_browser_tunnel(tunnel);
        }
        self.remote_browser.pending.remove(machine_id);
        self.remote_browser.errors.remove(machine_id);
        self.browser_surfaces.retain(|tab_id, _| {
            self.browser_tabs
                .tab(*tab_id)
                .is_none_or(|tab| tab.remote_machine_id.as_deref() != Some(machine_id))
        });
        for (project_id, runtime) in &mut self.parked_browser_runtimes_by_project {
            if let Some(tabs) = self.parked_browser_tabs_by_project.get(project_id) {
                runtime.surfaces.retain(|tab_id, _| {
                    tabs.tab(*tab_id)
                        .is_none_or(|tab| tab.remote_machine_id.as_deref() != Some(machine_id))
                });
            }
        }
    }

    /// CDXC:Browser 2026-09-05 DECISION:
    /// User: open remote localhost sites in the embedded GPUI browser from a globe button to the left of Resources, grouped by machine with page titles and favicons where available.
    pub(crate) fn open_local_dev_server(
        &mut self,
        site: RemoteBrowserSite,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            self.copy_path_for_disabled_project_workarea(&site.url, "Browser", cx);
            return;
        }
        if self.islands_open_site(None, &site, cx) {
            return;
        }
        let profile = self.browser_profiles.active_profile_id();
        if let Some(tab_id) = self.browser_tabs.open_loaded_popup_tab(
            site.url.clone(),
            profile,
            cef::BrowserPopupPlacement::Selected,
        ) {
            if let Some(tab) = self
                .browser_tabs
                .tabs
                .iter_mut()
                .find(|tab| tab.id == tab_id)
            {
                tab.remote_machine_id = None;
                tab.runtime_page_title = site.title;
                tab.runtime_favicon_image = site.favicon;
            }
            self.open_gpui_browser_action_url(site.url, window, cx);
            self.reveal_new_browser_tab(tab_id);
            self.persist_shell_layout_state();
            cx.notify();
        }
    }

    pub(crate) fn open_remote_browser_site(
        &mut self,
        machine_id: String,
        site: RemoteBrowserSite,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            self.copy_path_for_disabled_project_workarea(&site.url, "Browser", cx);
            return;
        }
        if self
            .ensure_remote_browser_tunnel(&machine_id, true, cx)
            .is_none()
        {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "Remote browser unavailable",
                "Reconnect the machine and recheck its sites before opening.",
                cx,
            );
            return;
        }
        if self.islands_open_site(Some(machine_id.clone()), &site, cx) {
            return;
        }
        let profile = self.browser_profiles.active_profile_id();
        if let Some(tab_id) = self.browser_tabs.open_loaded_popup_tab(
            site.url.clone(),
            profile,
            cef::BrowserPopupPlacement::Selected,
        ) {
            if let Some(tab) = self
                .browser_tabs
                .tabs
                .iter_mut()
                .find(|tab| tab.id == tab_id)
            {
                tab.remote_machine_id = Some(machine_id);
                tab.runtime_page_title = site.title;
                tab.runtime_favicon_image = site.favicon;
            }
            self.open_gpui_browser_action_url(site.url, window, cx);
            self.reveal_new_browser_tab(tab_id);
            self.persist_shell_layout_state();
            cx.notify();
        }
    }
}
