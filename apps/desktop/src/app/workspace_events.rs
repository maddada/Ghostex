// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: project-workarea + sidebar bridge events, agents chat/find surfaces

use crate::app::browser_parked_runtime::{TargetedBrowserOpenRoute, targeted_browser_open_route};
use std::rc::Rc;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Window;

use crate::app::helpers::*;
use crate::app::model::*;
use crate::*;
/// Whether a link has no Ghostex Browser to open in (CDXC:CefRuntime 2026-09-28 in
/// `open_browser_url_door`).
pub(crate) fn link_needs_system_browser(
    message: &GpuiSidebarOpenBrowserUrlMessage,
    remote_machine_id: Option<&str>,
) -> bool {
    let new_tab_wants_browser = cfg!(not(ghostex_web)) && message.is_new_browser_tab();
    // After the user uninstalled the runtime, links go to the system browser even while
    // Chromium still runs until the next launch (CDXC:CefRuntime 2026-12-08 in
    // app/helpers/web_runtime_removed.rs).
    remote_machine_id.is_none()
        && !new_tab_wants_browser
        && (!crate::app::helpers::web_runtime::web_runtime_available()
            || crate::app::helpers::web_runtime_removed::web_runtime_removed())
}

impl GhostexGpuiApp {
    /// `page` is the address of the page this handler is made for, so an answer can find the page
    /// that asked (`dispatch_manage_files_answer`).
    pub(crate) fn project_workarea_bridge_event_handler(
        &self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
        page: ProjectWorkareaRealRuntimeUrl,
        loaded: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cx: &mut gpui::Context<Self>,
    ) -> cef::ProjectWorkareaBridgeEventHandler {
        let app = cx.entity().downgrade();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();

        Rc::new(move |event: cef::ProjectWorkareaBridgeEvent| {
            let app = app.clone();
            let (page, loaded) = (page.clone(), loaded.clone());
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update_in(&mut async_cx, |this, window, cx| {
                        let pane = this.view_scope_of_page(slot_key, &loaded);
                        this.in_view_scope(pane.as_ref(), |this| {
                            this.receive_project_workarea_bridge_event(
                                slot_key, page, event, window, cx,
                            );
                        });
                    });
                })
                .detach();
        })
    }

    pub(crate) fn receive_project_workarea_bridge_event(
        &mut self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
        page: ProjectWorkareaRealRuntimeUrl,
        event: cef::ProjectWorkareaBridgeEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:CefRuntime 2026-06-24-11:03:
        Runtime workarea bridge events are accepted only from the CefSurface that owns the current slot. Manage file events resolve against the explicit in-memory project root from the sidebar snapshot, Kanban/Automate Beads and board events call gxserver's typed Project Board endpoints, and response dispatch stays inside the owning CEF surface without WKWebView/WebKit handlers, shelling out to bd, fallback project detection, logs, persistence, or generic IPC.
        */
        match (slot_key, event) {
            // CDXC:Clipboard 2026-09-15 SEE-ALSO: The Kanban, Automate, and Docs pages have no app-modal host shim, so packages/core-ui/copy-sound.ts posts the copy-sound request through the project-board bridge function every project workarea page receives; it needs no response.
            (_, cef::ProjectWorkareaBridgeEvent::ProjectBoardRequest(payload))
                if serde_json::from_str::<serde_json::Value>(&payload)
                    .ok()
                    .and_then(|request| manage_request_string(&request, "action"))
                    .as_deref()
                    == Some("playCopySound") =>
            {
                gpui_copy_feedback(cx);
            }
            (
                ProjectWorkareaCefSurfaceSlotKey::Manage,
                cef::ProjectWorkareaBridgeEvent::ManageFilesRequest(payload),
            ) => {
                // The embed page shows one file and may only ask for what that takes
                // (CDXC:Docs 2026-11-14 in app/helpers/manage_embed_page_rules.rs).
                let Ok(request) = serde_json::from_str::<serde_json::Value>(&payload) else {
                    return;
                };
                if let Err(reason) =
                    crate::app::helpers::manage_embed_page_rules::manage_embed_request_allowed(
                        &page.value,
                        &request,
                    )
                {
                    let response = serde_json::json!({
                        "action": manage_request_string(&request, "action").unwrap_or_default(),
                        "requestId": manage_request_string(&request, "requestId").unwrap_or_default(),
                        "error": reason,
                    });
                    self.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                    return;
                }
                let request_scroll = |req: &serde_json::Value| {
                    let x = req.get("scrollX").and_then(serde_json::Value::as_f64)?;
                    let y = req.get("scrollY").and_then(serde_json::Value::as_f64)?;
                    crate::app::native_docs::history::DocsScrollPosition::from_js(x, y)
                };
                // Native Docs' browser area: a link in an HTML file opens that file in Docs.
                if manage_request_string(&request, "action").as_deref() == Some("openDocsFile") {
                    if let Some(scroll) = request_scroll(&request)
                        && let Some(source_path) =
                            crate::app::helpers::manage_embed_page_rules::manage_embed_url_param(
                                &page.value,
                                "path",
                            )
                    {
                        self.native_docs_update_html_scroll(&source_path, scroll);
                    }
                    if let Some(path) = manage_request_string(&request, "path") {
                        // A link inside an outside file names a file beside it on the resource
                        // origin; it opens by its real path, through a grant of its own.
                        let outside = self.native_docs.project.as_ref().and_then(|project| {
                            manage_chat_file_real_path(&project.project_id, &path)
                        });
                        match outside {
                            Some(real) => {
                                self.native_docs_open_absolute_path(
                                    std::path::Path::new(&real),
                                    cx,
                                );
                            }
                            None => self.native_docs_open_external(path, cx),
                        }
                    }
                    return;
                }
                // Rendered HTML scroll updates and Back/Forward hotkey requests from the embed page.
                if let Some(action) = manage_request_string(&request, "action")
                    && matches!(action.as_str(), "scrollPosition" | "navigateDocsHistory")
                {
                    let request_id =
                        manage_request_string(&request, "requestId").unwrap_or_default();
                    let path = manage_request_string(&request, "path").unwrap_or_default();
                    if let Some(scroll) = request_scroll(&request) {
                        self.native_docs_update_html_scroll(&path, scroll);
                    }
                    if action == "navigateDocsHistory"
                        && let Some(direction) = manage_request_string(&request, "direction")
                        && matches!(direction.as_str(), "back" | "forward")
                    {
                        self.native_docs_navigate_history(direction == "back", cx);
                    }
                    let response = serde_json::json!({ "action": action, "requestId": request_id });
                    self.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                    return;
                }
                // Annotate on an HTML file (native_docs/annotate.rs): its state, notes, Copy and
                // switch are app state, answered here.
                if let Some(action) = manage_request_string(&request, "action")
                    && matches!(
                        action.as_str(),
                        "annotateLoad"
                            | "annotateState"
                            | "annotateNotes"
                            | "annotateToggle"
                            | "copyPageAnnotation"
                    )
                {
                    let response = self.native_docs_annotate_request(&action, &request, cx);
                    self.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                    return;
                }
                // Annotation feedback never touches the file system: the target
                // session and the delivery are app state, so both requests are
                // answered here instead of through the git-backed file bridge.
                if let Ok(request) = serde_json::from_str::<serde_json::Value>(&payload)
                    && let Some(action) = manage_request_string(&request, "action")
                    && matches!(
                        action.as_str(),
                        "annotationSendTarget" | "sendAnnotationFeedback" | "sendPageAnnotation"
                    )
                {
                    let request_id =
                        manage_request_string(&request, "requestId").unwrap_or_default();
                    if action == "sendPageAnnotation" {
                        // Annotate's Send in an HTML file (app/page_annotations.rs); answered
                        // at once, the delivery reports itself (chat, terminal or clipboard).
                        let path = manage_request_string(&request, "path").unwrap_or_default();
                        let annotation = self
                            .native_docs_annotate_on(&path)
                            .then(|| {
                                crate::app::page_annotations::page_annotation_from_fields(&request)
                            })
                            .flatten();
                        let response = match annotation {
                            Some(_) => {
                                serde_json::json!({"action": action, "requestId": request_id})
                            }
                            None => serde_json::json!({
                                "action": action,
                                "requestId": request_id,
                                "error": "There is nothing to send.",
                            }),
                        };
                        if let Some(annotation) = annotation {
                            // Files follow the strip, so there is no other project to go to.
                            self.deliver_page_annotation(annotation, None, cx);
                        }
                        self.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                    } else if action == "annotationSendTarget" {
                        let response =
                            self.docs_annotation_send_target_response(&action, &request_id, cx);
                        self.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                    } else {
                        let content =
                            manage_request_string(&request, "content").unwrap_or_default();
                        self.send_docs_annotation_feedback(action, request_id, content, cx);
                    }
                    return;
                }
                let page_save = serde_json::from_str::<serde_json::Value>(&payload)
                    .ok()
                    .filter(|request| {
                        manage_request_string(request, "action").as_deref() == Some("save")
                    })
                    .and_then(|request| manage_request_string(&request, "path"));
                if let Some(path) = page_save.as_deref() {
                    self.native_docs_begin_page_save(path);
                }
                self.run_docs_files_request(payload, cx, move |this, response, cx| {
                    if let Some(path) = page_save.as_deref() {
                        this.native_docs_finish_page_save(path, &response);
                    }
                    this.dispatch_manage_files_answer(&page, &response.to_string(), cx);
                });
            }
            // Canvas's page is the Files embed page on one drawing: it reads and saves that file
            // and nothing else (manage_embed_request_allowed), through the Files bridge (which
            // answers No project's `.ghostex/drawings` from `~/.ghostex/drawings`).
            (
                ProjectWorkareaCefSurfaceSlotKey::Extension(id),
                cef::ProjectWorkareaBridgeEvent::ManageFilesRequest(payload),
            ) if TitlebarMode::Extension(id).is_canvas() => {
                let Ok(request) = serde_json::from_str::<serde_json::Value>(&payload) else {
                    return;
                };
                let allowed =
                    crate::app::helpers::manage_embed_page_rules::manage_embed_request_allowed(
                        &page.value,
                        &request,
                    )
                    .and_then(|()| {
                        match manage_request_string(&request, "action").as_deref() {
                            Some("read" | "save") => Ok(()),
                            _ => Err("This page cannot do that."),
                        }
                    });
                if let Err(reason) = allowed {
                    let response = serde_json::json!({
                        "action": manage_request_string(&request, "action").unwrap_or_default(),
                        "requestId": manage_request_string(&request, "requestId").unwrap_or_default(),
                        "error": reason,
                    });
                    self.dispatch_files_answer_to_slot(slot_key, &page, &response.to_string(), cx);
                    return;
                }
                self.run_docs_files_request(payload, cx, move |this, response, cx| {
                    this.dispatch_files_answer_to_slot(slot_key, &page, &response.to_string(), cx);
                });
            }
            // The Work page's requests (app/work_view/bridge.rs).
            (
                ProjectWorkareaCefSurfaceSlotKey::Work,
                cef::ProjectWorkareaBridgeEvent::ProjectBoardRequest(payload),
            ) => {
                self.receive_work_view_request(payload, cx);
            }
            // Same rule as a clicked chat link (CDXC:SessionChat 2026-09-09 in
            // cef/shell/request_handling.rs).
            (_, cef::ProjectWorkareaBridgeEvent::RefusedPageNavigation(url)) => {
                self.open_session_chat_link(&url, None, false, false, window, cx);
            }
            _ => {}
        }
    }

    /// Hands a Files answer to the embed page that asked, found by its address: the page in the
    /// Files slot, or one parked while it waits for its project (`project_keep_alive.rs`).
    ///
    /// CDXC:Docs 2026-11-07 WHY:
    /// Answers used to go to whatever page the Files slot showed at the moment they arrived (`dispatch_project_workarea_json_event`). A drawing's page asks for its file the moment it loads, while the project switch that `ghostex open` or a chat link starts is still settling, so the page could be parked or the slot could briefly have no address when the answer came back: the answer was dropped, the page came back from the park still waiting, showed "Files request timed out." and every later open of that drawing reused the same stuck page. HTML files escaped only because their page waits for gxserver's Ghostex page check. An agent's published page never matches, because it has its own address and no Files bridge.
    pub(crate) fn dispatch_manage_files_answer(
        &mut self,
        page: &ProjectWorkareaRealRuntimeUrl,
        json: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_files_answer_to_slot(
            ProjectWorkareaCefSurfaceSlotKey::Manage,
            page,
            json,
            cx,
        );
    }

    /// `dispatch_manage_files_answer` for the embed page in `slot_key` (Files, or Canvas).
    pub(crate) fn dispatch_files_answer_to_slot(
        &mut self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
        page: &ProjectWorkareaRealRuntimeUrl,
        json: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let surface = self
            .project_workarea_runtime_cef_surfaces
            .get(&slot_key)
            .filter(|owned| owned.matches_runtime_url(page))
            .or_else(|| {
                self.parked_project_workarea_surfaces
                    .iter()
                    .find(|parked| {
                        parked.slot_key == slot_key && parked.owned.matches_runtime_url(page)
                    })
                    .map(|parked| &parked.owned)
            })
            .or_else(|| self.island_view_page_at(slot_key, page))
            .map(|owned| owned.surface.clone());
        let Some(surface) = surface else {
            return;
        };
        let script = format!(
            "window.dispatchEvent(new CustomEvent('ghostex-manage-files-response', {{ detail: {json} }})); undefined;"
        );
        surface.update(cx, |surface, _| {
            surface.execute_app_owned_script(&script);
        });
    }

    pub(crate) fn dispatch_project_workarea_json_event(
        &mut self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
        event_name: &str,
        json: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // A page an agent published may be showing in the Files slot (native_docs/published_page.rs);
        // a Files answer still on its way to the embed page it replaced must not reach it.
        if slot_key == ProjectWorkareaCefSurfaceSlotKey::Manage
            && self.native_docs_active_page().is_some()
        {
            return;
        }
        let Some(runtime_url) = self.project_workarea_runtime_url_for_slot(slot_key) else {
            return;
        };
        let Some(owned_surface) = self.project_workarea_runtime_cef_surfaces.get(&slot_key) else {
            return;
        };
        if !owned_surface.matches_runtime_url(&runtime_url) {
            return;
        }
        let surface = owned_surface.surface.clone();
        let script = format!(
            "window.dispatchEvent(new CustomEvent('{}', {{ detail: {} }})); undefined;",
            event_name, json
        );
        surface.update(cx, |surface, _| {
            surface.execute_app_owned_script(&script);
        });
    }

    pub(crate) fn receive_sidebar_project_board_conversation_response_payload(
        &mut self,
        payload: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        The store (gx_store/create/board.rs) answers board conversation requests
        here; the check and the native board's share run in that file
        (`gx_store_route_board_conversation_response`, shared with the web build),
        and any other valid response travels back to native Automate or to any
        tasks CEF workarea as the standard `ghostex-project-board-response` event,
        matched by the page on its own requestId.
        */
        let Some(response) = self.gx_store_route_board_conversation_response(payload, cx) else {
            return;
        };
        if self.route_native_automate_board_response(&response, cx) {
            return;
        }
        let response_json = response.to_string();
        for slot_key in [
            ProjectWorkareaCefSurfaceSlotKey::Kanban,
            ProjectWorkareaCefSurfaceSlotKey::Automate,
        ] {
            self.dispatch_project_workarea_json_event(
                slot_key,
                "ghostex-project-board-response",
                &response_json,
                cx,
            );
        }
    }

    pub(crate) fn open_browser_url_from_renderer_command(
        &mut self,
        message: GpuiSidebarOpenBrowserUrlMessage,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote_machine_id = self.renderer_open_remote_machine_id(&message);
        self.open_browser_url_from_renderer_command_with_machine(
            message,
            remote_machine_id,
            window,
            cx,
        );
    }

    /// The remote computer whose page `message` opens, or `None` for this computer's.
    pub(crate) fn renderer_open_remote_machine_id(
        &self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
    ) -> Option<String> {
        let project_id = message.project_id.clone();
        let project_id = project_id.or_else(|| self.islands_link_project(message));
        match project_id.as_deref() {
            Some(project_id) => gpui_remote_project_reference_from_project_id(project_id)
                .map(|reference| reference.remote_machine_id),
            None if !message.from_quick_header => self.browser_project_remote_machine_id(),
            None => None,
        }
    }

    pub(crate) fn reveal_agent_browser_tab(
        &mut self,
        project_id: &str,
        tab_id: BrowserTabId,
        agent: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.islands_on() {
            if self.agent_show_press
                && !self.islands_auto_show_keeps_chat(
                    project_id,
                    TitlebarMode::Browser,
                    Some((tab_id, agent)),
                    window,
                    cx,
                )
            {
                return false;
            }
            return self.islands_reveal_agent_page(project_id, tab_id, agent, cx);
        }
        let Some(pane_id) = (self.browser_tabs_project_id.as_deref() == Some(project_id)
            && self.browser_tabs.tab(tab_id).is_some())
        .then(|| find_browser_leaf_id_for_tab(&self.browser_tabs.root, tab_id))
        .flatten() else {
            return false;
        };
        self.browser_tabs.select_tab_in_pane(pane_id, tab_id);
        self.change_active_mode_with_pane_state(TitlebarMode::Browser, cx);
        self.mark_project_editor_mode_awake(TitlebarMode::Browser, cx);
        self.sync_active_browser_tab_to_surface(window, cx);
        self.scroll_focused_browser_pane_active_tab();
        self.persist_shell_layout_state();
        cx.notify();
        true
    }

    /// `ghostex browser open` while this computer has no web runtime: the page's tab opens in the
    /// Browser behind its Install prompt, never in the system browser (`OpenBrowser` in
    /// gx_store/renderer_commands/perform.rs answers the caller that the runtime is not installed).
    pub(crate) fn open_browser_url_behind_install_prompt(
        &mut self,
        message: GpuiSidebarOpenBrowserUrlMessage,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote_machine_id = self.renderer_open_remote_machine_id(&message);
        self.open_browser_url_door(message, remote_machine_id, false, window, cx);
    }

    /// CDXC:Browser 2026-10-31 WHY:
    /// An explicit project target that is not on screen gets the page in its own Browser in the background (`open_browser_url_in_parked_project`). Swapping the live tab model to the target, the 2026-07-12 rule this supersedes, showed that project's pages in the panel of the project on screen, and `ghostex browser open` targets the agent's own project by default.
    /// Any project switch still settling lands first, whichever project it goes to, so the open is routed against the project that will be on screen: routed against the one being left, an agent's page opened in its Browser on screen and vanished when the switch landed (Discord report, 2026-10-27); a sidebar project header still opens its page on screen. Supersedes the 2026-10-25 rule that landed only a switch to the target. Explicit real-project targets always have the Browser workarea, so the availability gate only applies to untargeted opens.
    pub(crate) fn open_browser_url_from_renderer_command_with_machine(
        &mut self,
        message: GpuiSidebarOpenBrowserUrlMessage,
        remote_machine_id: Option<String>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_browser_url_door(message, remote_machine_id, true, window, cx);
    }

    /// `link_fallback`: without the web runtime, a link goes to the system browser (below).
    fn open_browser_url_door(
        &mut self,
        message: GpuiSidebarOpenBrowserUrlMessage,
        remote_machine_id: Option<String>,
        link_fallback: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        macOS `openNativeBrowserPaneFromCli` parity for `ghostex browser open` /
        `openBrowser(Pane)` renderer commands: reuse an exact or same-origin tab
        by navigating it, otherwise create a new loaded
        tab in the focused pane (the reviewed popup-tab path). The URL goes
        through the same toolbar normalization as typed addresses.
        */
        /*
        CDXC:Extensions 2026-08-23:
        This is the one door every embedded-browser open goes through — chat
        and terminal links, saved Action links, sidebar project and Quick
        headers, `ghostex browser open`. With Browser turned off in Settings →
        Customize none of them may open a tab, and that includes the two routes
        that bypass the availability gate below (an explicit project target and
        the projectless Quick header), so the Customize refusal is checked
        first and answers with the copied link rather than a dead click.
        */
        let address = self.browser_open_address(&message);
        if gpui_titlebar_mode_hidden_from_settings(TitlebarMode::Browser) {
            self.copy_path_for_disabled_project_workarea(&address, "Browser", cx);
            return;
        }
        /*
        CDXC:CefRuntime 2026-09-28 WHY:
        Until the web runtime is installed (it downloads on its own after launch, CDXC:CefRuntime 2026-12-03 in app/helpers/web_runtime.rs) a link opened here would land on the Browser's loading card, so it opens in the system browser instead; the Open links in setting keeps its value and applies again once the runtime is installed. A remote computer's own localhost is the exception: the system browser cannot reach it, so that link still opens the Browser, which shows the page once the runtime is in.

        CDXC:CefRuntime 2026-11-28 WHY:
        12.5.0 smoke: the ☰ menu's Browser row (and a project header's New Browser Tab) showed nothing on a fresh home while Cmd+T showed the Browser's Install prompt, because the row's launch page took the link fallback above and went to the system browser. A New Browser Tab is the user asking for the Browser, not a link, so it opens the Browser here like Cmd+T, which says the browser component is loading until it is in. The web page keeps its own browser's tab. `ghostex browser open` never falls back either (`open_browser_url_behind_install_prompt`).
        */
        // CDXC:GxAir 2026-12-26 DECISION: User: no internal browser in Gx Air, so a link opens in the system's. A page that one cannot reach (another computer's localhost) needs Gx Max, and says so. A page an agent opens for itself still loads in the Browser, out of sight.
        let system_browser = link_needs_system_browser(&message, remote_machine_id.as_deref())
            || (self.gx_air_on() && remote_machine_id.is_none());
        if link_fallback && !system_browser && self.gx_air_keeps_out(cx) {
            return;
        }
        if link_fallback && system_browser {
            if let Some(url) = normalize_address(&address) {
                let _ = gpui_open_external_http_url(&url);
            }
            return;
        }
        if self.islands_open_link(&message, cx) {
            return;
        }
        if let Some(project_id) = message.project_id.as_deref() {
            if !self.project_switch_pending_requests.is_empty() {
                self.flush_coalesced_project_switch_requests(window, cx);
            }
            let route = targeted_browser_open_route(
                project_id,
                self.agents_workspace_project_id.as_deref(),
                self.browser_tabs_project_id.as_deref(),
            );
            if let TargetedBrowserOpenRoute::Background {
                realign_browser_model,
            } = route
            {
                if realign_browser_model {
                    self.swap_browser_tabs_to_project_id(
                        self.agents_workspace_project_id.clone(),
                        cx,
                    );
                }
                if let Some(url) = normalize_address(&address) {
                    self.open_browser_url_in_parked_project(
                        project_id,
                        url,
                        message.reuse,
                        remote_machine_id,
                        cx,
                    );
                }
                return;
            }
            if self.browser_tabs_project_id.as_deref() != Some(project_id) {
                self.swap_browser_tabs_to_project_id(Some(project_id.to_string()), cx);
            }
        } else if !message.from_quick_header && !self.titlebar_mode_available(TitlebarMode::Browser)
        {
            return;
        }
        let Some(url) = normalize_address(&address) else {
            return;
        };
        if let Some((pane_id, tab_id)) = self.browser_tabs.find_renderer_open_reuse_tab(
            &url,
            message.reuse,
            remote_machine_id.as_deref(),
        ) {
            self.browser_tabs.select_tab_in_pane(pane_id, tab_id);
            self.change_active_mode_with_pane_state(TitlebarMode::Browser, cx);
            self.focus_shell_target(
                ShellFocusTarget::BrowserPane(self.browser_tabs.focused_pane),
                cx,
            );
            self.commit_browser_address(url, cx);
            self.sync_active_browser_tab_to_surface(window, cx);
            self.scroll_focused_browser_pane_active_tab();
            return;
        }
        /*
        CDXC:Browser 2026-10-10 DECISION:
        User: "when i click on this button to open in a new github tab or on the linear button to open on linear tab in the embedded browser we're opening a useless empty new browser tab pls fix", then "pls fix this for all similar cases in the app". Every project's Browser carries an empty "New Tab" placeholder even if it never opened the Browser, and appending here left it beside the page once the Browser came on screen. Every open through this door therefore loads the link into that sole placeholder, as page popups already do (`open_loaded_popup_tab`).
        */
        let created_tab_id = self.browser_tabs.open_loaded_popup_tab(
            url,
            self.browser_profiles.active_profile_id(),
            cef::BrowserPopupPlacement::Selected,
        );
        let Some(created_tab_id) = created_tab_id else {
            return;
        };
        if let Some(tab) = self
            .browser_tabs
            .tabs
            .iter_mut()
            .find(|tab| tab.id == created_tab_id)
        {
            tab.remote_machine_id = remote_machine_id;
        }
        self.reveal_new_browser_tab(created_tab_id);
        self.change_active_mode_with_pane_state(TitlebarMode::Browser, cx);
        self.mark_project_editor_mode_awake(TitlebarMode::Browser, cx);
        self.focus_shell_target(
            ShellFocusTarget::BrowserPane(self.browser_tabs.focused_pane),
            cx,
        );
        self.sync_active_browser_tab_to_surface(window, cx);
        self.scroll_focused_browser_pane_active_tab();
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// CDXC:Browser 2026-11-26 DECISION:
    /// User (Q4999, #762): `ghostex browser open --background` (and the `ghostex_open_page` browser tool) loads the page in a tab of `project_id` without changing what the user is looking at: no view switch, no tab selected on screen, no keyboard focus, no toast, and never the system browser in its place. A project off screen gets the page in its parked Browser, as any targeted open does, minus the toast. The project on screen gets a new tab that is not selected, or the agent's own earlier page when that is not on screen, navigated in place (the 2026-11-26 decision below). A tab on screen is never navigated: one already at the address is reused as it is, otherwise a new tab opens beside it. The page is made at once, hidden and sized like the Browser panel (`size_background_browser_page`), so the agent's tools can drive it.
    /// CDXC:Browser 2026-11-26 DECISION (#762 review B5, B6): a background open changes nothing the user sees now or next, in any project. The page always gets a new tab beside the others, never selected, so the Browser comes back on the tab it was on (it no longer takes the empty placeholder either), and an off-screen project's saved view and pending page stay as they were. The only tab it reuses is `agent_tab`, the page this same agent session opened before (`agent_background_open_reuse_tab`); any other tab is the user's and is never navigated. The toast's Always (`agentPagesOpenWithoutAsking`) is the other road, the one where an agent's open does switch the view, because the user chose it.
    /// Answers the tab that is now the agent's page, or why nothing opened.
    pub(crate) fn open_browser_url_in_background(
        &mut self,
        project_id: &str,
        url: &str,
        reuse: GpuiBrowserRendererOpenReuse,
        agent_tab: Option<BrowserTabId>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Result<BrowserTabId, &'static str> {
        if gpui_titlebar_mode_hidden_from_settings(TitlebarMode::Browser) {
            return Err("The Browser is turned off in Settings");
        }
        let remote_machine_id = gpui_remote_project_reference_from_project_id(project_id)
            .map(|reference| reference.remote_machine_id);
        if remote_machine_id.is_none()
            && (!crate::app::helpers::web_runtime::web_runtime_available()
                || crate::app::helpers::web_runtime_removed::web_runtime_removed())
        {
            return Err(crate::app::helpers::web_runtime::web_runtime_not_ready_agent_message());
        }
        let url = normalize_address(url).ok_or("Not a page address")?;
        if self.islands_on() {
            return self
                .islands_open_unseen_page(project_id, url, reuse, agent_tab, cx)
                .ok_or("The page could not be opened");
        }
        if !self.project_switch_pending_requests.is_empty() {
            self.flush_coalesced_project_switch_requests(window, cx);
        }
        let route = targeted_browser_open_route(
            project_id,
            self.agents_workspace_project_id.as_deref(),
            self.browser_tabs_project_id.as_deref(),
        );
        if let TargetedBrowserOpenRoute::Background {
            realign_browser_model,
        } = route
        {
            if realign_browser_model {
                self.swap_browser_tabs_to_project_id(self.agents_workspace_project_id.clone(), cx);
            }
            return self
                .open_browser_url_in_parked_project_background(
                    project_id,
                    url,
                    reuse,
                    agent_tab,
                    remote_machine_id,
                    cx,
                )
                .ok_or("The page could not be opened");
        }
        if self.browser_tabs_project_id.as_deref() != Some(project_id) {
            self.swap_browser_tabs_to_project_id(Some(project_id.to_string()), cx);
        }
        let browser_on_screen = self.browser_surfaces_may_be_visible();
        let shown = self.browser_tabs.rendered_active_loaded_tab_ids();
        let reused = self.browser_tabs.agent_background_open_reuse_tab(
            agent_tab,
            &url,
            reuse,
            remote_machine_id.as_deref(),
        );
        let reused = match reused {
            Some(tab_id) if browser_on_screen && shown.contains(&tab_id) => {
                if self
                    .browser_tabs
                    .tab(tab_id)
                    .is_some_and(|tab| tab.url == url)
                {
                    return Ok(tab_id);
                }
                None
            }
            other => other,
        };
        let tab_id = match reused {
            Some(tab_id) => {
                self.browser_tabs
                    .load_tab_url(tab_id, url.clone())
                    .ok_or("The page could not be opened")?;
                if let Some(surface) = self.browser_surfaces.get(&tab_id) {
                    surface.update(cx, |surface, _| surface.load_url(&url));
                }
                tab_id
            }
            None => {
                let profile_id = self.browser_profiles.active_profile_id();
                let placement = cef::BrowserPopupPlacement::Background;
                let tab_id = self
                    .browser_tabs
                    .add_loaded_popup_tab(url.clone(), profile_id, placement)
                    .ok_or("The page could not be opened")?;
                if let Some(tab) = self
                    .browser_tabs
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == tab_id)
                {
                    tab.remote_machine_id = remote_machine_id;
                }
                self.record_open_view_tab(TitlebarMode::Browser);
                tab_id
            }
        };
        self.run_browser_page_in_background(project_id, tab_id, cx);
        self.persist_shell_layout_state();
        cx.notify();
        Ok(tab_id)
    }

    /// Makes a tab's page, hidden, for the agent that opened it.
    pub(crate) fn run_browser_page_in_background(
        &mut self,
        project_id: &str,
        tab_id: BrowserTabId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.browser_tabs_project_id.as_deref() != Some(project_id) {
            if !self.start_parked_browser_page(project_id, tab_id, cx) {
                self.waiting_parked_browser_pages
                    .insert((project_id.to_string(), tab_id));
            }
            return;
        }
        if !self.browser_surfaces.contains_key(&tab_id)
            && let Some((cef_url, profile_id)) = self
                .browser_tabs
                .tab(tab_id)
                .map(|tab| (tab.cef_url(), tab.profile_id))
            && let Some(surface) =
                self.ensure_browser_surface_for_tab(tab_id, cef_url, profile_id, cx)
        {
            self.size_background_browser_page(surface, cx);
        }
    }

    /*
    CDXC:SessionTitles 2026-07-29:
    Rename-command delivery shares this exact focus/attach pipeline with
    sidebar session clicks: selecting a tab alone never mounts its Ghostty
    surface (mount slots consume one-shot attach payloads), so any flow that
    must type into a session's terminal first routes through the same
    focus-existing / gxserver-attach owner as a real selection.
    */
    pub(crate) fn focus_local_workspace_terminal_from_message(
        &mut self,
        message: &GpuiSidebarWorkspaceTerminalFocusMessage,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.islands_take_workspace_focus(message, cx) {
            return;
        }
        let key = GpuiLocalWorkspaceSessionKey::from(message);
        /*
        CDXC:Navigation 2026-09-04 DECISION:
        User: restart must restore the last active project, the last active view, and the last visible sessions.
        The restored shell state already put this session on its pane as the active tab, and `attach_surfaced_local_workspace_terminals` attaches it there.
        The replay stops here while a view panel is open; `local_workspace_latest_focus_key` stays untouched so the pending surfaced-restore attach completes as a silent restore rather than being promoted to a click.

        CDXC:Workarea 2026-09-20 WHY:
        The clause about the ordinary focus path switching the app to Agents no longer applies: opening
        a session cannot close the view panel any more. The early return is kept for the other half of
        the rule, which is that a restore must not be promoted to a click.
        */
        if message.startup_restore
            && self.view_panel_open()
            && !self.should_keep_project_editor_open_for_local_workspace_terminal_focus(&key)
        {
            support_logs::append(
                support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.terminalFocus.startupRestoreKeptView",
                serde_json::json!({
                    "projectId": key.project_id,
                    "sessionId": key.session_id,
                }),
            );
            return;
        }
        /*
        CDXC:SessionChat 2026-09-20 WHY:
        Every sidebar focus now carries the session's effective Default Agent View, not only the creation flows, so a
        restore can open its chat surface while the wake and attach run behind it instead of showing the terminal until
        the runtime is live. A session that already has a tab carries its own recorded view in
        `agents_chat_mode_sessions`, and arming the launch intent for it would pull a tab the user deliberately put back
        in Terminal into Chat on the next click, so only a session with no tab yet takes the intent.
        */
        let mapped_tab = self
            .local_workspace_session_mappings
            .get(&key)
            .and_then(|&id| {
                self.agents_workspace
                    .pane_id_for_session(id)
                    .map(|pane| (pane, id))
            });
        if message.preferred_interface == GpuiPreferredAgentInterface::Chat && mapped_tab.is_none()
        {
            self.pending_agents_chat_launch_intents
                .insert(GpuiWorkspaceTerminalSessionKey::Local(key.clone()));
        }
        /*
        CDXC:Navigation 2026-09-11 DECISION:
        User: landing on another project keeps that project's remembered view; only a session click inside the active project still opens Agents.
        The project swap that preceded this focus already restored the destination's view, so a keep-view focus must not overwrite it: the tab is selected in the background and attached silently when it has no live terminal yet.
        A project with no view panel open takes the ordinary path below.

        CDXC:Workarea 2026-09-20 WHY:
        The decision's second clause has no object any more: a session click inside the active project
        never opens or closes the view panel, because the sessions are on screen beside it. What
        survives is its first clause, which this branch still implements — landing on another project
        selects the session in the background and leaves that project's remembered view alone.
        */
        let keeps_view = message.keep_view
            && self.view_panel_open()
            && !self.should_keep_project_editor_open_for_local_workspace_terminal_focus(&key);
        if message.keep_sleeping
            && !message.force_remount
            && self.select_sleeping_local_workspace_tab(&key, keeps_view, cx)
        {
            return;
        }
        // A deferred Native draft already has a chat tab, so it skips the launch preview.
        // CLI focus must show that chat like a sidebar click even if provider startup fails.
        if let Some((pane_id, session_id)) = mapped_tab
            && !message.startup_restore
            && !message.force_remount
            && !message.wake_sleeping
            && message.placement_target_session_id.is_none()
            && self.agents_chat_mode_sessions.contains(&session_id)
            && self.agents_tab_selected_local_runtime_missing(pane_id, session_id)
            && self.gx_store_selection_names_local_session(&key)
        {
            self.stage_mapped_local_session_tab(&key, pane_id, session_id, keeps_view, cx);
        }
        if keeps_view {
            self.select_local_workspace_terminal_keeping_view(&key, message.wake_sleeping, cx);
            return;
        }
        // macOS TerminalFocusDebugLog parity (scenario native.terminal.focus):
        // bounded gxserver ids only.
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalFocus.workspaceFocusRequested",
            serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
            }),
        );
        /*
        CDXC:SessionFork 2026-07-10:
        Ordinary sidebar focus keeps targeting the currently focused Agents
        pane. Fork may additionally name the clicked source session; resolve
        that bounded gxserver id through the process-local map so the returned
        session is appended to the source tab group even if another pane was
        focused while gxserver was preparing it.
        */
        let placement_target_pane_id = message
            .placement_target_session_id
            .as_ref()
            .and_then(|session_id| {
                self.local_workspace_session_mappings
                    .get(&GpuiLocalWorkspaceSessionKey {
                        project_id: message.project_id.clone(),
                        session_id: session_id.clone(),
                    })
                    .copied()
            })
            .and_then(|session_id| self.agents_workspace.pane_id_for_session(session_id));
        let requested_pane_id =
            placement_target_pane_id.unwrap_or(self.agents_workspace.focused_pane);
        let force_requested_pane_placement = placement_target_pane_id.is_some();
        self.begin_sidebar_focus_border_handoff(cx);
        self.local_workspace_latest_focus_key = Some(key.clone());
        self.refresh_sidebar_gxserver_bootstrap_if_changed(cx);
        /*
        CDXC:CefRuntime 2026-07-12:
        Full reload kills the zmx daemon before this focus arrives, so the
        mounted terminal owner is a dead attach client that map-presence
        liveness would happily re-select. `forceRemount` drops the stale engine
        record synchronously (keeping the tab mapping for in-place reuse) and
        skips the focus-existing short-circuit so the ordinary attach pipeline
        re-attaches the reused tab to the freshly respawned provider.
        */
        if message.force_remount {
            if let Some(shell_session_id) = self.local_workspace_session_mappings.get(&key).copied()
            {
                self.agents_gpui_terminal_viewer_recipes
                    .remove(&shell_session_id);
                self.agents_terminal_chat_claims.remove(&shell_session_id);
                self.agents_gpui_engine_terminals.remove(&shell_session_id);
                cx.notify();
            }
        /*
        CDXC:FocusRouting 2026-09-20 WHY:
        A session the sidebar reports asleep never reuses its mapped tab in place: the daemon behind that tab is dead,
        so reusing it shows a terminal nothing is attached to. It goes to the attach plan below, whose Wake intent
        revives the provider and rebuilds the attach payload for the same tab. This is what the sidebar's own wake used
        to guarantee by running before this message was ever posted.
        */
        } else if !message.wake_sleeping
            && self.focus_existing_gpui_local_workspace_terminal(&key, cx)
        {
            self.reconcile_preferred_agents_chat_launch_intents(cx);
            return;
        }
        let mapped_attach_intent = self.local_workspace_attach_intent_for_key(&key);
        // A session the sidebar knows is asleep wakes through this one plan (`wake_sleeping` on the message), whether
        // or not it still has a mapped tab to read a Sleeping presentation state from.
        let attach_intent = if message.wake_sleeping {
            GpuiLocalWorkspaceAttachIntent::Wake
        } else {
            mapped_attach_intent
        };
        // A mapped tab with nothing live behind it is re-attached where it is, so it is brought to
        // the focused pane first, as the focus-existing path above does (session_pane_placement.rs).
        if !force_requested_pane_placement
            && let Some(shell_session_id) = self.local_workspace_session_mappings.get(&key).copied()
            && let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id)
        {
            self.pull_workspace_session_into_focused_pane(pane_id, shell_session_id);
        }
        let created_here = self.gx_store_is_created_attach(&key);
        self.spawn_local_workspace_attach_plan(
            key,
            attach_intent,
            requested_pane_id,
            force_requested_pane_placement,
            match message.placement_target_session_id {
                Some(_) => GpuiLocalWorkspaceAttachOrigin::Fork,
                None if created_here => GpuiLocalWorkspaceAttachOrigin::Fork,
                None => GpuiLocalWorkspaceAttachOrigin::SidebarFocus,
            },
            cx,
        );
    }

    pub(crate) fn receive_sidebar_create_project_agent_payload(
        &mut self,
        payload: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.receive_sidebar_create_project_agent_payload_with_draft_move(payload, None, cx);
    }

    pub(crate) fn receive_sidebar_create_project_agent_payload_with_draft_move(
        &mut self,
        payload: &str,
        draft_move: Option<crate::app::gx_store::unified_new_session::PendingDraftMove>,
        cx: &mut gpui::Context<Self>,
    ) {
        let _profile = crate::profiling::span(crate::profiling::Metric::AgentCreate);
        let Ok(message) = gpui_sidebar_create_project_agent_from_json(payload) else {
            return;
        };
        // Only the Windows arm below drives a workspace agent from this payload.
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (message, draft_move, cx);
        }
        #[cfg(target_os = "windows")]
        {
            if message.preferred_interface == GpuiPreferredAgentInterface::Chat {
                self.request_windows_agent_chat_launch(message, draft_move, cx);
                return;
            }
            /*
            CDXC:PlatformSupport 2026-08-11:
            Project-header agents on Windows use one Rust-owned WSL operation
            from gxserver row creation through provider startup and terminal
            attachment. CEF supplies only the clicked project id, selected
            agent id, and bounded interface preference; gxserver resolves the
            authoritative project path, configured command, launch policy,
            and attach metadata.
            */
            let start = self.gx_store_start_of_agent(
                &message.project_id,
                &message.agent_id,
                message.account_id.as_deref(),
                message.first_input_draft.as_deref(),
                draft_move.clone(),
            );
            let account_id = message.account_id;
            let agent_effort = message.agent_effort;
            let agent_id = message.agent_id;
            let agent_model = message.agent_model;
            let first_input_draft = message.first_input_draft;
            let preferred_interface = message.preferred_interface;
            let project_id = message.project_id;
            let request_id = message.request_id;
            let background = cx.background_executor().clone();
            let asked = self.gx_store_asked_from();
            cx.spawn(async move |this, cx| {
                let result = background
                    .spawn(async move {
                        gpui_create_local_project_workspace_agent(
                            project_id.as_str(),
                            agent_id.as_str(),
                            account_id.as_deref(),
                            first_input_draft.as_deref(),
                            agent_model.as_deref(),
                            agent_effort.as_deref(),
                        )
                    })
                    .await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok((key, plan)) => {
                        // Its text is in the new chat now, wherever the user is.
                        this.gx_store_finish_draft_move(draft_move, cx);
                        // It runs already, and waits in the sidebar for a user who went elsewhere.
                        if !this.gx_store_created_session_opens(&asked, &key) {
                            if let Some(request_id) = request_id.as_deref() {
                                this.dispatch_gpui_first_launch_create_project_session_result(
                                    request_id, true, None, cx,
                                );
                            }
                            return;
                        }
                        this.gx_store_take_created_session(&key, cx);
                        let requested_pane_id = this.agents_workspace.focused_pane;
                        this.local_workspace_latest_focus_key = Some(key.clone());
                        let cleanup_key = key.clone();
                        let workspace_key = GpuiWorkspaceTerminalSessionKey::Local(key.clone());
                        if preferred_interface == GpuiPreferredAgentInterface::Chat {
                            this.pending_agents_chat_launch_intents
                                .insert(workspace_key.clone());
                        }
                        // CDXC:Workarea 2026-09-20 WHY:
                        // A newly created agent lands in the Agents column, which is beside whatever
                        // the view panel shows, so there is no longer a keep-view variant to choose.
                        let opened = this.open_gpui_local_workspace_terminal(
                            key,
                            plan,
                            requested_pane_id,
                            false,
                            cx,
                        );
                        if !opened {
                            this.pending_agents_chat_launch_intents
                                .remove(&workspace_key);
                            this.compensate_unmaterialized_created_workspace_terminal(
                                &cleanup_key,
                                cx,
                            );
                        }
                        if let Some(request_id) = request_id.as_deref() {
                            this.dispatch_gpui_first_launch_create_project_session_result(
                                request_id,
                                opened,
                                (!opened)
                                    .then_some("Ghostex could not open the new agent session."),
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        this.gx_store_native_start_failed(start, &error, cx);
                        if let Some(request_id) = request_id.as_deref() {
                            this.dispatch_gpui_first_launch_create_project_session_result(
                                request_id,
                                false,
                                Some(error.message.as_str()),
                                cx,
                            );
                        }
                    }
                });
            })
            .detach();
        }
    }

    pub(crate) fn receive_sidebar_create_project_terminal_payload(
        &mut self,
        payload: &str,
        _cx: &mut gpui::Context<Self>,
    ) {
        let Ok(message) = gpui_sidebar_create_project_terminal_from_json(payload) else {
            return;
        };
        #[cfg(not(target_os = "windows"))]
        {
            let _ = message;
        }
        #[cfg(target_os = "windows")]
        {
            /*
            CDXC:PlatformSupport 2026-07-26:
            A Windows project-heading terminal uses the same host-owned
            gxserver create-plus-attach operation as New Terminal. The renderer
            supplies only the bounded clicked project id; gxserver resolves the
            project's authoritative WSL cwd and attach command, and the selected
            WSL backend launches it. Capability negotiation inside that
            host-owned operation selects the atomic endpoint when the installed
            daemon supports it. Do not translate a renderer path, start a host
            PowerShell process, or route creation back through CEF.
            */
            let project_id = message.project_id;
            let start = crate::app::gx_store::Start::terminal(
                ghostex_gx_core::ProjectKey::local(project_id.as_str()),
                None,
            )
            .asked_from(self.gx_store_asked_from());
            let request_id = message.request_id;
            let background = _cx.background_executor().clone();
            let asked = self.gx_store_asked_from();
            _cx.spawn(async move |this, cx| {
                let result = background
                    .spawn(async move {
                        gpui_create_local_project_workspace_terminal(project_id.as_str())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok((key, plan)) => {
                        // It runs already, and waits in the sidebar for a user who went elsewhere.
                        if !this.gx_store_created_session_opens(&asked, &key) {
                            if let Some(request_id) = request_id.as_deref() {
                                this.dispatch_gpui_first_launch_create_project_session_result(
                                    request_id, true, None, cx,
                                );
                            }
                            return;
                        }
                        this.gx_store_take_created_session(&key, cx);
                        let requested_pane_id = this.agents_workspace.focused_pane;
                        this.local_workspace_latest_focus_key = Some(key.clone());
                        let cleanup_key = key.clone();
                        let opened = this.open_gpui_local_workspace_terminal(
                            key,
                            plan,
                            requested_pane_id,
                            false,
                            cx,
                        );
                        if !opened {
                            this.compensate_unmaterialized_created_workspace_terminal(
                                &cleanup_key,
                                cx,
                            );
                        }
                        if let Some(request_id) = request_id.as_deref() {
                            this.dispatch_gpui_first_launch_create_project_session_result(
                                request_id,
                                opened,
                                (!opened)
                                    .then_some("Ghostex could not open the new terminal session."),
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        this.gx_store_native_start_failed(start, &error, cx);
                        if let Some(request_id) = request_id.as_deref() {
                            this.dispatch_gpui_first_launch_create_project_session_result(
                                request_id,
                                false,
                                Some(error.message.as_str()),
                                cx,
                            );
                        }
                    }
                });
            })
            .detach();
        }
    }

    /// CDXC:AppModal 2026-10-24 WHY:
    /// The restore pass (`attach_surfaced_local_workspace_terminals`) runs on every sidebar snapshot and re-asked gxserver to attach the shown tab of a session whose account was removed; its refusal came back as the sidebar focus it had turned into and raised "Terminal didn't open" again each time, a stream of the same toast. gxserver's `accountUnavailable` refusal cannot change until the session's account does, so the pass waits for that: the account the row names now differs from the one refused, or the user clicks, forks or wakes the session. Other refusals (a restart, a slow wake) still retry on their own.
    pub(crate) fn local_workspace_attach_refused_still(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
    ) -> bool {
        let Some(refused_account) = self.local_workspace_attach_refused.get(key) else {
            return false;
        };
        let account_now = self
            .gx_store_local_server_session(&key.project_id, &key.session_id)
            .map(|session| session.account_id);
        if !account_refusal_still_applies(refused_account, account_now.as_ref()) {
            self.local_workspace_attach_refused.remove(key);
            return false;
        }
        true
    }

    /// gxserver's refusal names the session, the agent and the account; the toast adds Open
    /// Accounts on that agent's page (CDXC:AgentProviders 2026-10-24 in server/src/accounts/launch.rs).
    fn show_local_workspace_account_refusal_toast(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let provider = self
            .gx_store_local_server_session(&key.project_id, &key.session_id)
            .and_then(|session| session.agent_icon.or(session.agent_id))
            .filter(|agent| agent == "claude" || agent == "codex");
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: format!("gpui-app-toast-{}", self.app_toast_id_counter),
                level: GpuiAppToastLevel::Warning,
                title: "Account unavailable".to_string(),
                description: Some(message.to_string()),
                copy_text: None,
                action: Some(GpuiAppToastAction::OpenAccounts { provider }),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// The early chat of a Chat launch: the session's `attachSessionMetadata` names its agent, and
    /// the chat tab opens on it (`show_pending_agents_chat_launch`) while the attach plan, which
    /// starts the terminal, is still on its way.
    fn local_workspace_attach_chat_preview(
        &mut self,
        key: GpuiLocalWorkspaceSessionKey,
        requested_pane_id: WorkspacePaneId,
        origin: GpuiLocalWorkspaceAttachOrigin,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<()> {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let preview_key = key.clone();
            let preview = background
                .spawn(async move {
                    gpui_gxserver_rpc_result(
                        "/api/attachSessionMetadata",
                        &serde_json::json!({
                            "projectId": preview_key.project_id,
                            "sessionId": preview_key.session_id,
                        }),
                        std::time::Duration::from_secs(15),
                    )
                })
                .await;
            let _ = this.update(cx, |this, _| {
                this.help_chat_timing_session_step(
                    &key.project_id,
                    &key.session_id,
                    "attachMetadataAnswered",
                    serde_json::json!({ "ok": preview.is_ok() }),
                )
            });
            if let Ok(metadata) = preview {
                let _ = this.update(cx, |this, cx| {
                    if this.local_workspace_latest_focus_key.as_ref() == Some(&key) {
                        this.show_pending_agents_chat_launch(
                            GpuiWorkspaceTerminalSessionKey::Local(key.clone()),
                            &metadata,
                            requested_pane_id,
                            origin == GpuiLocalWorkspaceAttachOrigin::BackgroundSelect
                                || this.should_keep_project_editor_open_for_local_workspace_terminal_focus(&key),
                            cx,
                        );
                    }
                });
            }
        })
    }

    pub(crate) fn spawn_local_workspace_attach_plan(
        &mut self,
        key: GpuiLocalWorkspaceSessionKey,
        attach_intent: GpuiLocalWorkspaceAttachIntent,
        requested_pane_id: WorkspacePaneId,
        force_requested_pane_placement: bool,
        origin: GpuiLocalWorkspaceAttachOrigin,
        cx: &mut gpui::Context<Self>,
    ) {
        // One that was never made (start_failure_panes.rs).
        if ghostex_gx_core::is_pending_session_id(&key.session_id) {
            return;
        }
        // A restore pass runs on every sidebar snapshot; it does not ask again for a session whose
        // account gxserver refused, while that account is unchanged. A click, fork or wake asks.
        if origin == GpuiLocalWorkspaceAttachOrigin::SurfacedRestore {
            if self.local_workspace_attach_refused_still(&key) {
                return;
            }
        } else {
            self.local_workspace_attach_refused.remove(&key);
        }
        let chat_intent = self
            .pending_agents_chat_launch_intents
            .contains(&GpuiWorkspaceTerminalSessionKey::Local(key.clone()));
        if !self.local_workspace_attach_pending.insert(key.clone()) {
            /*
            CDXC:Onboarding 2026-11-07 WHY:
            An attach already running for this session started before its Chat intent was armed:
            a create in another project switches the workspace first (which drops the pending
            intents, `park_all_agents_chat_surfaces`), and the store's focus publish starts the
            attach right then. That attach skipped the early chat, so the chat and its staged draft
            waited for the whole attach plan. Measured on Ask Ghostex in the real app
            (gpui-help-chat-timing.log): from another project the draft appeared at 988 ms, behind
            the attach plan; from inside the Help project at 337 ms through this preview. The
            preview now starts when the intent arrives, beside the running attach.
            */
            if chat_intent
                && self
                    .local_workspace_attach_chat_previewed
                    .insert(key.clone())
            {
                self.local_workspace_attach_chat_preview(key, requested_pane_id, origin, cx)
                    .detach();
            }
            return;
        }

        let focused_at_request = self.gx_store_focused_session();
        let open_chat_early = chat_intent
            && self
                .local_workspace_attach_chat_previewed
                .insert(key.clone());
        let preview = open_chat_early.then(|| {
            self.local_workspace_attach_chat_preview(key.clone(), requested_pane_id, origin, cx)
        });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            if let Some(preview) = preview {
                preview.await;
            }
            let prepare_key = key.clone();
            let result = background
                .spawn(async move {
                    gpui_prepare_local_workspace_attach_terminal_plan_waiting_for_gxserver(
                        &prepare_key,
                        attach_intent,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.help_chat_timing_session_step(
                    &key.project_id,
                    &key.session_id,
                    "attachPlanAnswered",
                    serde_json::json!({ "ok": result.is_ok() }),
                );
                this.local_workspace_attach_pending.remove(&key);
                this.local_workspace_attach_chat_previewed.remove(&key);
                match &result {
                    Err(error) if error.code.as_deref() == Some("accountUnavailable") => {
                        let account_id = this
                            .gx_store_local_server_session(&key.project_id, &key.session_id)
                            .and_then(|session| session.account_id);
                        this.local_workspace_attach_refused
                            .insert(key.clone(), account_id);
                    }
                    Ok(_) => {
                        this.local_workspace_attach_refused.remove(&key);
                        let of = GpuiWorkspaceTerminalSessionKey::Local(key.clone());
                        if this.terminals_not_attached.remove(&of).is_some() {
                            cx.notify();
                        }
                    }
                    Err(_) => {}
                }
                // The store's newest selection, not the workspace's focus state copy, which lags
                // it while a project switch is coalesced (gx_store_selection_names_local_session).
                let selected = this.gx_store_selection_names_local_session(&key);
                let completion_origin = if origin == GpuiLocalWorkspaceAttachOrigin::SurfacedRestore
                    && this.local_workspace_latest_focus_key.as_ref() == Some(&key)
                    && selected
                {
                    GpuiLocalWorkspaceAttachOrigin::SidebarFocus
                } else {
                    origin
                };
                match completion_origin {
                    GpuiLocalWorkspaceAttachOrigin::SidebarFocus => {
                        if this.local_workspace_latest_focus_key.as_ref() != Some(&key) || !selected
                        {
                            return;
                        }
                    }
                    GpuiLocalWorkspaceAttachOrigin::Fork => {
                        // A newer focus request, a project switch, or a selection the store took
                        // since the fork was requested wins over it. The runtime's focus copy is
                        // not consulted: it still names the source session until it is told.
                        let focused = this.gx_store_focused_session();
                        if this.local_workspace_latest_focus_key.as_ref() != Some(&key)
                            || this.agents_workspace_project_id.as_deref()
                                != Some(key.project_id.as_str())
                            || (focused != focused_at_request
                                && focused.as_ref().is_none_or(|focused| {
                                    !focused.machine.is_local()
                                        || focused.project_id != key.project_id
                                        || focused.session_id != key.session_id
                                }))
                        {
                            return;
                        }
                    }
                    GpuiLocalWorkspaceAttachOrigin::SurfacedRestore => {
                        let Some(shell_session_id) =
                            this.local_workspace_session_mappings.get(&key).copied()
                        else {
                            return;
                        };
                        if this.agents_workspace.pane_id_for_session(shell_session_id)
                            != Some(requested_pane_id)
                            || this
                                .agents_workspace
                                .active_session_in_pane(requested_pane_id)
                                != Some(shell_session_id)
                            || !this.agents_tab_selected_local_runtime_missing(
                                requested_pane_id,
                                shell_session_id,
                            )
                        {
                            return;
                        }
                    }
                    GpuiLocalWorkspaceAttachOrigin::WakeRecovery => {
                        // A wake-origin attach revives an already-selected
                        // mapped tab; the sidebar highlight is irrelevant, but
                        // the tab must still exist so a close during the RPC
                        // cannot resurrect it as a fresh tab.
                        if !this.local_workspace_session_mappings.contains_key(&key) {
                            return;
                        }
                    }
                    GpuiLocalWorkspaceAttachOrigin::BackgroundSelect => {
                        // The view stayed on another mode while the plan was
                        // prepared, so `local_workspace_latest_focus_key` was
                        // never set for this request. The workspace must still
                        // belong to the project and the sidebar must still show
                        // the session as focused, or the tab would land in the
                        // wrong workspace or override a newer selection.
                        if this.agents_workspace_project_id.as_deref()
                            != Some(key.project_id.as_str())
                            || !selected && !this.gx_store_is_created_attach(&key)
                        {
                            return;
                        }
                    }
                }
                match result {
                    Ok(plan) => match completion_origin {
                        GpuiLocalWorkspaceAttachOrigin::SurfacedRestore => {
                            if attach_gpui_surfaced_local_workspace_terminal(
                                &mut this.agents_workspace,
                                &mut this.agents_terminal_runtime_sessions,
                                &mut this.agents_terminal_launch_payload_source,
                                &this.local_workspace_session_mappings,
                                requested_pane_id,
                                &key,
                                plan,
                            )
                            .is_ok()
                            {
                                this.persist_shell_layout_state();
                                cx.notify();
                            }
                        }
                        GpuiLocalWorkspaceAttachOrigin::BackgroundSelect => {
                            let _ = this.open_gpui_local_workspace_terminal_keeping_view(
                                key,
                                plan,
                                requested_pane_id,
                                cx,
                            );
                        }
                        GpuiLocalWorkspaceAttachOrigin::SidebarFocus
                        | GpuiLocalWorkspaceAttachOrigin::Fork
                        | GpuiLocalWorkspaceAttachOrigin::WakeRecovery => {
                            let _ = this.open_gpui_local_workspace_terminal(
                                key,
                                plan,
                                requested_pane_id,
                                force_requested_pane_placement,
                                cx,
                            );
                        }
                    },
                    Err(error) => {
                        if matches!(
                            completion_origin,
                            GpuiLocalWorkspaceAttachOrigin::SurfacedRestore
                                | GpuiLocalWorkspaceAttachOrigin::BackgroundSelect
                        ) {
                            this.say_surfaced_terminal_not_attached(&key, &error, cx);
                            return;
                        }
                        this.cancel_sidebar_focus_border_handoff();
                        if error.code.as_deref() == Some("accountUnavailable") {
                            this.show_local_workspace_account_refusal_toast(
                                &key,
                                &error.message,
                                cx,
                            );
                            return;
                        }
                        this.show_local_workspace_terminal_open_failure(
                            &key,
                            &error,
                            matches!(
                                completion_origin,
                                GpuiLocalWorkspaceAttachOrigin::SidebarFocus
                            ),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }
}

/// Whether an attach refused on `refused_account` would be refused again: the session's row
/// (`account_now`, `None` when the row is gone) still names that account.
pub(crate) fn account_refusal_still_applies(
    refused_account: &Option<String>,
    account_now: Option<&Option<String>>,
) -> bool {
    account_now == Some(refused_account)
}

#[cfg(test)]
mod account_refusal_tests {
    use super::account_refusal_still_applies;

    #[test]
    fn a_refused_attach_waits_until_the_account_changes() {
        let refused = Some("acct-removed".to_string());
        // Every restore pass while the row still names the removed account stays quiet.
        for _ in 0..5 {
            assert!(account_refusal_still_applies(&refused, Some(&refused)));
        }
        // The user picked another account: the next pass attaches again.
        assert!(!account_refusal_still_applies(
            &refused,
            Some(&Some("acct-new".to_string()))
        ));
        // The row lost its account or is gone: try again.
        assert!(!account_refusal_still_applies(&refused, Some(&None)));
        assert!(!account_refusal_still_applies(&refused, None));
    }
}
