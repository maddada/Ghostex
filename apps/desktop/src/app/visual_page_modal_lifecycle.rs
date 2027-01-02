//! Where a chat page card opens its page (Settings > Chat > Open Ghostex pages in), and the open and
//! close plumbing for the floating window, the default.
//! SEE-ALSO: apps/desktop/src/app/window/visual_page_modal.rs (the window entity), apps/desktop/src/app/native_docs/published_page.rs (the page in the Files view), apps/desktop/src/app/native_app_modal_lifecycle.rs (the shared window path), apps/desktop/src/app/cef_deferred_startup.rs (an open that waits for the web runtime).
use crate::app::core::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::machine_urls::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::app::helpers::web_runtime::{web_runtime_available, web_runtime_loading};
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::app::native_chat::minimized_pages::PageOwnerChat;
use crate::app::open_link_outside::LinkIn;
use crate::app::visual_page_hidden::same_page;
use crate::app::window::titlebar_panels::*;
use crate::app::window::visual_page_modal;
use crate::app::window::visual_page_modal::*;
use crate::cef;
use crate::prelude::*;
use crate::shared_settings;
use crate::web_bridge_types::AppModalHostBridgeEvent;
use ghostex_gx_chat_core::PageStep;

/// Where a session's Live page address resolves on this computer, shared by every surface that
/// opens, embeds, exports or pictures one (page cards, Inbox, Pop out, Catch up, background
/// pictures).
pub(crate) enum ResolvedVisualPageUrl {
    /// Ready to load on this computer (for another computer, rewritten onto this computer's tunnel
    /// to its gxserver).
    Ready {
        url: String,
        remote_project: Option<GpuiRemoteProjectReference>,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
    },
    /// Another loopback port on the remote computer, which only its remote Browser reaches.
    MachineLoopback {
        url: String,
        remote_project: GpuiRemoteProjectReference,
    },
    /// The remote computer that holds the page is not connected right now.
    Disconnected { machine_name: String },
}

/// Resolves `url` for a chat on `machine_id` (`"local"` for this computer) using `target` when
/// remote. Never falls back to this computer's 127.0.0.1 for a disconnected remote computer.
pub(crate) fn resolve_visual_page_url_with_target(
    machine_id: &str,
    project_id: &str,
    target: Option<&GpuiRemoteGxserverRequestTarget>,
    url: &str,
) -> ResolvedVisualPageUrl {
    let url = url.trim().to_string();
    if machine_id.is_empty() || machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID {
        return ResolvedVisualPageUrl::Ready {
            url,
            remote_project: None,
            remote: None,
        };
    }
    let remote_project = GpuiRemoteProjectReference {
        remote_machine_id: machine_id.to_string(),
        project_id: project_id.to_string(),
    };
    let Some(request_target) = target else {
        let machine_name = gpui_remote_machine_name_from_settings(machine_id)
            .unwrap_or_else(|| "the remote computer".to_string());
        return ResolvedVisualPageUrl::Disconnected { machine_name };
    };
    match gpui_remote_machine_url(&url, request_target) {
        GpuiRemoteMachineUrl::Gxserver(rewritten) => ResolvedVisualPageUrl::Ready {
            url: rewritten,
            remote_project: Some(remote_project),
            remote: Some(request_target.clone()),
        },
        GpuiRemoteMachineUrl::MachineLoopback => ResolvedVisualPageUrl::MachineLoopback {
            url,
            remote_project,
        },
        GpuiRemoteMachineUrl::AsWritten => ResolvedVisualPageUrl::Ready {
            url,
            remote_project: Some(remote_project),
            remote: Some(request_target.clone()),
        },
    }
}

impl GhostexGpuiApp {
    /// Resolves a Live page's address for the computer `machine_id` (using its live tunnel target).
    pub(crate) fn resolve_machine_visual_page_url(
        &self,
        machine_id: &str,
        project_id: &str,
        url: &str,
    ) -> ResolvedVisualPageUrl {
        let target = (!machine_id.is_empty()
            && machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID)
            .then(|| self.gpui_remote_gxserver_request_target(machine_id))
            .flatten();
        resolve_visual_page_url_with_target(machine_id, project_id, target.as_ref(), url)
    }

    /// Resolves a Live page's address for `session_id` through the computer that owns the session.
    pub(crate) fn resolve_session_visual_page_url(
        &self,
        session_id: TerminalSessionId,
        url: &str,
    ) -> ResolvedVisualPageUrl {
        match self
            .remote_project_for_terminal_target(GpuiEngineTerminalEventTarget::Agents(session_id))
        {
            Some(remote_project) => self.resolve_machine_visual_page_url(
                &remote_project.remote_machine_id,
                &remote_project.project_id,
                url,
            ),
            None => ResolvedVisualPageUrl::Ready {
                url: url.trim().to_string(),
                remote_project: None,
                remote: None,
            },
        }
    }

    /// A chat page card's Open for the session `session_id`, where Settings > Chat > Open chat
    /// pages in says (`ChatPageOpenTarget`). A page a remote machine's session published lives on
    /// that machine's gxserver, so its address is resolved for the machine
    /// (`resolve_session_visual_page_url`) first; the open message then carries the machine
    /// (`remoteMachineId`, `remoteProjectId`) for the window's picture and its links.
    pub(crate) fn open_session_chat_visual_page(
        &mut self,
        session_id: TerminalSessionId,
        message: &serde_json::Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = ChatPageOpenTarget::from_settings();
        if target == ChatPageOpenTarget::Popup {
            visual_page_modal::open_timing::start(
                cef::context_initialized(),
                message["url"].as_str().unwrap_or_default(),
                message["title"].as_str().unwrap_or_default(),
            );
        }
        let url = message["url"].as_str().unwrap_or_default();
        match self.resolve_session_visual_page_url(session_id, url) {
            ResolvedVisualPageUrl::Ready {
                url,
                remote_project,
                ..
            } => {
                let mut message = message.clone();
                message["url"] = url.into();
                if let Some(remote_project) = remote_project {
                    message["remoteMachineId"] = remote_project.remote_machine_id.into();
                    message["remoteProjectId"] = remote_project.project_id.into();
                }
                self.open_resolved_visual_page(target, Some(session_id), &message, window, cx);
            }
            ResolvedVisualPageUrl::MachineLoopback {
                url,
                remote_project,
            } => {
                if target == ChatPageOpenTarget::SystemBrowser {
                    self.open_link_outside(&url, Some(&remote_project.remote_machine_id), cx);
                    return;
                }
                self.open_remote_machine_loopback_link(&url, remote_project, cx);
            }
            ResolvedVisualPageUrl::Disconnected { machine_name } => {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    "This page is on another computer",
                    &format!("Connect {machine_name} to open it."),
                    cx,
                );
            }
        }
    }

    /// A page card's one-time Open in External Browser (`external`: the system default browser,
    /// as Open Live pages in > System browser opens it) or Open in Internal Browser (the
    /// project's Ghostex Browser, by the chat link's path, which reaches a remote session's page
    /// through that computer). Neither changes a setting (CDXC:SessionChat 2026-12-12 in
    /// native_chat/page_card.rs `other_browser_row`).
    pub(crate) fn open_session_chat_visual_page_in_other_browser(
        &mut self,
        session_id: TerminalSessionId,
        url: &str,
        external: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if external {
            let message = serde_json::json!({ "type": "open", "modal": "visualPage", "url": url });
            match self.resolve_session_visual_page_url(session_id, url) {
                ResolvedVisualPageUrl::Ready { url, .. } => {
                    let mut message = message;
                    message["url"] = url.into();
                    self.open_resolved_visual_page(
                        ChatPageOpenTarget::SystemBrowser,
                        Some(session_id),
                        &message,
                        window,
                        cx,
                    );
                }
                ResolvedVisualPageUrl::MachineLoopback {
                    url,
                    remote_project,
                } => self.open_link_outside(&url, Some(&remote_project.remote_machine_id), cx),
                ResolvedVisualPageUrl::Disconnected { machine_name } => self
                    .dispatch_gpui_app_modal_toast(
                        "warning",
                        "This page is on another computer",
                        &format!("Connect {machine_name} to open it."),
                        cx,
                    ),
            }
            return;
        }
        let light = self.gpui_native_modal_palette().light;
        let reader_url = visual_page_reader_url(url, light).unwrap_or_else(|| url.to_string());
        self.open_session_chat_link(&reader_url, Some(session_id), false, true, window, cx);
    }

    /// Opens a page card's page, its address already resolved for this computer, in `target`.
    ///
    /// CDXC:SessionChat 2026-10-26 DECISION:
    /// User: "Add a setting with 3 options for opening inline htmls (popup, embedded files, system browser)" (2026-10-24), then "My setting wins for every page", after "i have pop up selected on windows but inline html pages keep opening in the browser in the side panel". Settings > Chat > Open Ghostex pages in (`chatPageOpenTarget`) sends every page card's click on the desktop, and a plain link to a published page, to the floating page window (Popup, the default), a page document in the Files view (Files, native_docs/published_page.rs) or the computer's default browser (System browser). This supersedes the 2026-10-24 rule that a card the agent marked for the browser (`ghostex show --browser`, no `"open": "popup"`) kept opening there: the block's `"open"` no longer decides anything on the desktop. Every mode reacts to the click at once, and a page's answers come back to the chat that published it in all three, because the page itself posts them to gxserver. The phone keeps its own page viewer.
    fn open_resolved_visual_page(
        &mut self,
        target: ChatPageOpenTarget,
        session_id: Option<TerminalSessionId>,
        message: &serde_json::Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            message
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let remote_project =
            text("remoteMachineId").map(|remote_machine_id| GpuiRemoteProjectReference {
                remote_machine_id,
                project_id: text("remoteProjectId").unwrap_or_default(),
            });
        match target {
            ChatPageOpenTarget::Popup => {
                // The chat whose pills bar shows the page's pill while it is hidden, by the ids
                // gxserver knows it by (CDXC:SessionChat 2026-12-05 in
                // native_chat/minimized_pages.rs).
                let mut message = message.clone();
                if let Some(owner) = session_id
                    .and_then(|session_id| self.native_chat_view_for_shell_session(session_id))
                    .and_then(|chat| PageOwnerChat::of_chat(&chat.read(cx).config))
                {
                    message["ownerMachineId"] = owner.machine_id.into();
                    message["ownerProjectId"] = owner.project_id.into();
                    message["ownerSessionId"] = owner.session_id.into();
                }
                self.receive_app_modal_host_bridge_event(
                    AppModalHostBridgeEvent::Message(message.to_string()),
                    window,
                    cx,
                )
            }
            ChatPageOpenTarget::SystemBrowser => {
                let light = self.gpui_native_modal_palette().light;
                let opened = text("url")
                    .and_then(|url| visual_page_reader_url(&url, light))
                    .ok_or_else(|| "The page's address is not valid.".to_string())
                    .and_then(|url| gpui_open_external_http_url(&url));
                if let Err(error) = opened {
                    self.dispatch_gpui_app_modal_toast(
                        "warning",
                        "The page could not be opened in your browser",
                        &error,
                        cx,
                    );
                }
            }
            // Gx Air has no Files view.
            ChatPageOpenTarget::Files if self.gx_air_on() => self.open_resolved_visual_page(
                ChatPageOpenTarget::Popup,
                session_id,
                message,
                window,
                cx,
            ),
            ChatPageOpenTarget::Files => {
                let Some(url) = text("url")
                    .filter(|url| crate::app::window::visual_page_modal::page_id(url).is_some())
                else {
                    // Only a page gxserver serves has an id to open in Files.
                    return self.open_resolved_visual_page(
                        ChatPageOpenTarget::Popup,
                        session_id,
                        message,
                        window,
                        cx,
                    );
                };
                if gpui_titlebar_mode_hidden_from_settings(TitlebarMode::Manage)
                    || !self.titlebar_mode_available(TitlebarMode::Manage)
                {
                    self.dispatch_gpui_app_modal_toast(
                        "warning",
                        "The Files view is turned off",
                        "Turn the Files view on, or pick another place under Settings > Chat > Open Live pages in.",
                        cx,
                    );
                    return;
                }
                self.switch_workarea_from_hotkey(TitlebarMode::Manage, window, cx);
                self.mark_project_editor_mode_awake(TitlebarMode::Manage, cx);
                self.focus_project_editor_surface(TitlebarMode::Manage, window, cx);
                let origin = session_id.and_then(|id| self.workspace_terminal_session_key(id));
                self.native_docs_open_page(
                    crate::app::native_docs::published_page::DocsPendingPage {
                        source: crate::app::native_docs::published_page::DocsPageSource {
                            url,
                            remote_project,
                        },
                        title: text("title").unwrap_or_else(|| "Live page".to_string()),
                        origin,
                    },
                    cx,
                );
                if !cef::context_initialized() && web_runtime_available() {
                    self.request_cef_runtime(cx);
                }
            }
        }
    }

    /// A link a published page opened, shown outside the floating window (the Files view): it
    /// opens where a chat link opens (`open_visual_page_web_link`), unless it names the page's
    /// machine's own localhost, which only the Browser on that machine's network reaches.
    pub(crate) fn open_visual_page_link(
        &mut self,
        url: String,
        remote_project: Option<GpuiRemoteProjectReference>,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = remote_project.as_ref().and_then(|remote_project| {
            self.gpui_remote_gxserver_request_target(&remote_project.remote_machine_id)
        });
        let url = match (remote_project.clone(), target) {
            (Some(remote_project), Some(target)) => {
                match gpui_remote_machine_page_link_url(&url, &target) {
                    GpuiRemoteMachineUrl::Gxserver(url) => url,
                    GpuiRemoteMachineUrl::MachineLoopback => {
                        if !shared_settings::shared_sidebar_settings_snapshot()
                            .web_links_open_in_app()
                        {
                            let machine = &remote_project.remote_machine_id;
                            self.open_link_outside(&url, Some(machine), cx);
                            return;
                        }
                        self.open_remote_machine_loopback_link(&url, remote_project, cx);
                        return;
                    }
                    GpuiRemoteMachineUrl::AsWritten => url,
                }
            }
            (Some(_), None) if gpui_remote_link_is_loopback(&url) => return,
            _ => url,
        };
        if crate::app::window::visual_page_modal::page_id(&url).is_some() {
            self.open_linked_visual_page(url, remote_project, cx);
            return;
        }
        self.open_visual_page_web_link(url, cx);
    }

    /// A Live page's link that goes to the default browser. One on this computer's own tunnel to the
    /// page's machine already is an address the browser reaches.
    pub(crate) fn open_page_link_outside(
        &mut self,
        from: LinkIn,
        url: &str,
        remote_project: Option<&GpuiRemoteProjectReference>,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine_id = remote_project.map(|project| project.remote_machine_id.as_str());
        let reached = machine_id
            .and_then(|machine_id| self.gpui_remote_gxserver_request_target(machine_id))
            .and_then(
                |target| match gpui_remote_machine_page_link_url(url, &target) {
                    GpuiRemoteMachineUrl::Gxserver(url) => Some(url),
                    GpuiRemoteMachineUrl::MachineLoopback | GpuiRemoteMachineUrl::AsWritten => None,
                },
            );
        match reached {
            Some(url) => self.open_link_outside_from(from, &url, None, cx),
            None => self.open_link_outside_from(from, url, machine_id, cx),
        }
    }

    /// A link from one Live page to another (`…/visual/<32 hex>`), its address already made one
    /// this computer reaches: it opens as a Live page, where Settings > Chat > Open Live pages in
    /// says, with the machine that serves it.
    ///
    /// CDXC:RemoteMachines 2026-12-10 WHY:
    /// User, on the MacBook: "this doesn't load from my macbook pls fix http://127.0.0.1:51878/visual/a597dda6…", a link inside m7-arch's "While you were away" page to another of its pages. The link was rightly moved onto this computer's tunnel to m7-arch (51878), then opened as a web link in the Browser of the remote project on screen, which sends every 127.0.0.1 address through that computer (helpers/remote/browser_route.rs), so it dialled 51878 on m7-arch, where nothing listens. A page's link to a page now opens as the page it is, as a chat link to one does (CDXC:SessionChat 2026-10-26 in session_chat/host_actions.rs).
    /// SEE-ALSO: server/src/visual_pages/theme.rs `PAGE_BOOTSTRAP` (gxserver sends such a link to the address that served the page).
    pub(crate) fn open_linked_visual_page(
        &mut self,
        url: String,
        remote_project: Option<GpuiRemoteProjectReference>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut message = serde_json::json!({ "type": "open", "modal": "visualPage", "url": url });
        if let Some(remote_project) = remote_project {
            message["remoteMachineId"] = remote_project.remote_machine_id.into();
            message["remoteProjectId"] = remote_project.project_id.into();
        }
        let app = cx.weak_entity();
        // The open needs the main window, which a page window's command does not carry.
        cx.defer(move |cx| {
            let _ = app.update_in(cx, |app, window, cx| {
                let target = ChatPageOpenTarget::from_settings();
                app.open_resolved_visual_page(target, None, &message, window, cx);
            });
        });
    }

    /// CDXC:SessionChat 2026-11-10 DECISION: User: "links inside the inline html need to open it inside the app's browser if i pick that in settings for opening links please". A web link clicked in a Ghostex page (the floating window or the Files view) takes the chat link's path (`open_session_chat_link`), so "Open links in embedded browser" decides between the app's Browser and the system browser, as it does for a link in the transcript. The page's own anchors and other schemes never get here: the page bootstrap (server/src/visual_pages/theme.rs `PAGE_BOOTSTRAP`) only sends other http(s) documents out as new windows.
    ///
    /// CDXC:SessionChat 2026-11-11 DECISION: a link that opens in the app's browser puts the shown page aside (app/visual_page_hidden.rs), so the link's page is not under it; one that leaves for the system browser leaves the page as it is.
    fn open_visual_page_web_link(&mut self, url: String, cx: &mut gpui::Context<Self>) {
        // The page stays as it is: nothing opens over it.
        if crate::app::slack_links::open_clicked(&url, None, cx) {
            return;
        }
        // The thread that works on a card the reader sent on its own (server/src/visual_pages/
        // cards.rs): its chat opens here, with the page put aside, not through the website.
        if let Some(link) = ghostex_gx_protocol::session_link_of_page(&url) {
            self.hide_visual_page_modal(cx);
            let app = cx.weak_entity();
            // The open needs the main window, which a page window's command does not carry.
            cx.defer(move |cx| {
                let _ = app.update_in(cx, |app, window, cx| {
                    app.open_session_deep_link(&link, window, cx);
                });
            });
            return;
        }
        if shared_settings::shared_sidebar_settings_snapshot().web_links_open_in_app()
            && !crate::app::helpers::web_runtime_removed::web_runtime_removed()
        {
            self.hide_visual_page_modal(cx);
        }
        let app = cx.weak_entity();
        // The link path needs the main window, which this command does not carry.
        cx.defer(move |cx| {
            let _ = app.update_in(cx, |app, window, cx| {
                app.open_session_chat_link(&url, None, false, false, window, cx);
            });
        });
    }

    /// Opens the floating window for the `visualPage` open message the chat's page card sends
    /// (`url`, `title`, and the published file's name as `file`). The window opens at once; its
    /// page needs the web runtime, so when the runtime is installed but not running yet it is
    /// started and the page created once it is up (`sync_visual_page_modal_with_web_runtime`);
    /// while it is still downloading the window says the browser component is loading and gets
    /// its page the same way once it is in. When it failed the open is held behind its Retry
    /// dialog instead.
    pub(crate) fn open_gpui_visual_page_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        self.cancel_pending_open_reading_restore();
        let text = |key: &str| {
            message
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let Some(url) = text("url").filter(|url| {
            gpui::http_client::Url::parse(url)
                .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        }) else {
            return;
        };
        let web_runtime_ready = cef::context_initialized();
        if !web_runtime_ready && !web_runtime_available() && !web_runtime_loading() {
            visual_page_modal::open_timing::finish("webRuntimeNotInstalled");
            self.defer_gpui_app_modal_open_for_cef(
                GpuiAppModalKind::VisualPage,
                message.clone(),
                cx,
            );
            return;
        }
        let step = serde_json::from_value::<PageStep>(message["step"].clone()).ok();
        let replaced = step.and_then(|_| self.shown_resources_page(cx));
        let place = self.gx_air_page_place(message);
        if self.gx_air_page_already_beside(&url, &place, cx) {
            visual_page_modal::open_timing::finish("shownAgain");
            return;
        }
        // The same page put aside comes back as it was instead of opening a second time.
        if let Some(key) = self.hidden_visual_page_showing(&url, cx)
            && place.beside.is_some()
        {
            self.close_hidden_visual_page(key, cx);
        } else if let Some(key) = self.hidden_visual_page_showing(&url, cx) {
            visual_page_modal::open_timing::finish("shownAgain");
            self.show_hidden_visual_page(key, cx);
            if step.is_some() {
                let _ = self.update_native_app_modal(
                    GpuiAppModalKind::VisualPage,
                    cx,
                    |modal: &mut GpuiVisualPageModalWindow, _, cx| modal.set_step(step, cx),
                );
                if let Some(replaced) = replaced {
                    self.close_hidden_visual_page(replaced, cx);
                }
            }
            return;
        }
        let shown_already =
            (self.shown_visual_page_url(cx)).is_some_and(|shown| same_page(&shown, &url));
        if replaced.is_some() && self.resources_page_there_already(&url, shown_already, step, cx) {
            visual_page_modal::open_timing::finish("shownAgain");
            return;
        }
        // The page shown now is opened again in a new window, as before, not put aside twice.
        if shown_already {
            self.remove_native_app_modal_window(cx);
        }
        // A plain link to a page's address brings no title; the window takes the page's own.
        let title = text("title");
        let owner_chat = match (
            text("ownerMachineId"),
            text("ownerProjectId"),
            text("ownerSessionId"),
        ) {
            (Some(machine_id), Some(project_id), Some(session_id)) => Some(PageOwnerChat {
                machine_id,
                project_id,
                session_id,
            }),
            _ => None,
        };
        let key = next_visual_page_key();
        let remote_project =
            text("remoteMachineId").map(|remote_machine_id| GpuiRemoteProjectReference {
                remote_machine_id,
                project_id: text("remoteProjectId").unwrap_or_default(),
            });
        let remote = remote_project.as_ref().and_then(|remote_project| {
            self.gpui_remote_gxserver_request_target(&remote_project.remote_machine_id)
        });
        let palette = self.gpui_native_modal_palette();
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_visual_page_modal_command(command, key, remote_project.clone(), cx);
        });
        let beside = place.beside.clone();
        let owner = owner_chat.clone();
        let build = move |window: &mut Window, cx: &mut gpui::App| {
            cx.new(|cx| {
                let mut page = GpuiVisualPageModalWindow::new(
                    url,
                    title,
                    palette,
                    host,
                    key,
                    owner_chat,
                    remote,
                    web_runtime_ready,
                    place,
                    window,
                    cx,
                );
                page.set_step(step, cx);
                page
            })
        };
        if let Some(area) = beside {
            self.gx_air_show_page_beside(key, owner, area, build, cx);
        } else if replaced.is_some() && web_runtime_ready {
            self.load_next_resources_page(build, cx);
        } else {
            let (width, height) = self.chat_preview_modal_size(cx);
            self.open_native_app_modal(GpuiAppModalKind::VisualPage, width, height, build, cx);
            if let Some(replaced) = replaced {
                self.close_hidden_visual_page(replaced, cx);
            }
        }
        visual_page_modal::open_timing::mark("windowOpened");
        if !web_runtime_ready {
            self.request_cef_runtime(cx);
        }
    }

    /// Previous or Next on a page: its chat opens the neighbour in its Chat Resources list
    /// (gx-chat-core `step_page`), by the way a click on that row takes.
    fn step_visual_page(
        &mut self,
        owner: PageOwnerChat,
        from: String,
        back: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let chat = self
            .native_chat_views
            .values()
            .chain(self.side_panel_chat_views())
            .chain(self.island_chat_views())
            .find(|view| PageOwnerChat::of_chat(&view.read(cx).config).as_ref() == Some(&owner))
            .cloned();
        let Some(chat) = chat else {
            self.dispatch_gpui_app_modal_toast(
                "info",
                "This page's chat is closed",
                "Open the chat, then go through its pages.",
                cx,
            );
            return;
        };
        let action = serde_json::json!({ "type": "stepPage", "from": from, "back": back });
        // The page's window is busy with the press, and the open needs the main one.
        cx.defer(move |cx| chat.update(cx, |chat, cx| chat.invoke(action, cx)));
    }

    /// The web runtime changed (`refresh_web_runtime_views`): a page window opened before it was
    /// up gets its page now, says why it failed, or keeps saying it is loading.
    pub(crate) fn sync_visual_page_modal_with_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        // The first page window after the app started needs no storage read either.
        visual_page_modal::kept_draft::warm_kept_index(cx.background_executor());
        let _ = self.update_native_app_modal(
            GpuiAppModalKind::VisualPage,
            cx,
            |modal: &mut GpuiVisualPageModalWindow, window, cx| {
                modal.web_runtime_changed(window, cx)
            },
        );
        self.gx_air_page_web_runtime_changed(cx);
    }

    /// Closes the right-click menu open over the page window `page_window`, if one is
    /// (CDXC:ContextMenus 2026-11-18 in window/visual_page_modal.rs).
    fn dismiss_page_window_context_menu(
        &mut self,
        page_window: gpui::AnyWindowHandle,
        cx: &mut gpui::Context<Self>,
    ) {
        let open_over_page = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::ContextMenu)
            && self
                .context_menu
                .as_ref()
                .is_some_and(|menu| menu.source_window() == Some(page_window));
        if !open_over_page {
            return;
        }
        let app = cx.entity();
        cx.defer(move |cx| {
            let _ = page_window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.close_gpui_titlebar_popup(
                        Some(GpuiTitlebarPopupKind::ContextMenu),
                        window,
                        cx,
                    );
                });
            });
        });
    }

    /// `remote_project` is the machine whose session published the open page, `None` for this
    /// computer's.
    /// `key` is the page window that sent it (`GpuiVisualPageModalWindow::key`): a hidden page's
    /// commands only repaint its pill.
    fn handle_gpui_visual_page_modal_command(
        &mut self,
        command: VisualPageModalCommand,
        key: u64,
        remote_project: Option<GpuiRemoteProjectReference>,
        cx: &mut gpui::Context<Self>,
    ) {
        if matches!(command, VisualPageModalCommand::TabChanged) {
            self.notify_minimized_page_chats(cx);
            return;
        }
        if let VisualPageModalCommand::PictureStalePage { url, remote } = command {
            self.picture_stale_opened_page(&url, remote, cx);
            return;
        }
        if matches!(command, VisualPageModalCommand::Arrived) {
            self.show_next_resources_page(key, cx);
            return;
        }
        // Also from a page window being hidden, so before the shown-page check below.
        if let VisualPageModalCommand::DismissContextMenu {
            window: page_window,
        } = command
        {
            self.dismiss_page_window_context_menu(page_window, cx);
            return;
        }
        // The Keep open pin, saved for every page window after this one and synced
        // (CDXC:SessionChat 2026-11-26 DECISION on `keep_open` in window/visual_page_modal.rs).
        if let VisualPageModalCommand::KeepOpen { on } = command {
            self.handle_gpui_app_modal_update_settings_patch_message(
                &serde_json::json!({
                    "patch": { "chatPageKeepOpen": on },
                    "source": "visualPage:keepOpen",
                }),
                cx,
            );
            return;
        }
        // The page's zoom, applied to every page window after this one
        // (CDXC:SessionChat 2026-12-10 DECISION on `page_zoom_level` in window/visual_page_modal.rs).
        if let VisualPageModalCommand::Zoomed { level } = command {
            self.handle_gpui_app_modal_update_settings_patch_message(
                &serde_json::json!({
                    "patch": { "chatPageZoomLevel": level },
                    "source": "visualPage:zoom",
                }),
                cx,
            );
            return;
        }
        if let VisualPageModalCommand::Step { owner, from, back } = command {
            self.step_visual_page(owner, from, back, cx);
            return;
        }
        let beside = self.gx_air_page_key() == Some(key);
        if matches!(command, VisualPageModalCommand::MovePlace) {
            if beside || self.shown_visual_page_key(cx) == Some(key) {
                self.gx_air_move_page(remote_project, cx);
            }
            return;
        }
        if beside {
            match command {
                VisualPageModalCommand::Close | VisualPageModalCommand::Hide => {
                    self.gx_air_close_page(cx);
                    return;
                }
                VisualPageModalCommand::OpenInBrowser { url } => {
                    self.open_visual_page_outside(url, key, cx);
                    return;
                }
                VisualPageModalCommand::OpenSender {
                    project_id,
                    session_id,
                    open,
                    beside,
                } => {
                    self.open_page_sender(
                        remote_project,
                        (project_id, session_id),
                        open,
                        beside,
                        cx,
                    );
                    return;
                }
                _ => {}
            }
        }
        // A page put aside while its answers were on their way closes itself once they are sent,
        // which takes its pill away too (CDXC:SessionChat 2026-11-11 in visual_page_hidden.rs).
        if matches!(command, VisualPageModalCommand::Close)
            && self.shown_visual_page_key(cx) != Some(key)
        {
            self.close_hidden_visual_page(key, cx);
            return;
        }
        if !beside && self.shown_visual_page_key(cx) != Some(key) {
            return;
        }
        let url = match command {
            VisualPageModalCommand::TabChanged
            | VisualPageModalCommand::Step { .. }
            | VisualPageModalCommand::MovePlace
            | VisualPageModalCommand::KeepOpen { .. }
            | VisualPageModalCommand::Zoomed { .. }
            | VisualPageModalCommand::PictureStalePage { .. } => return,
            VisualPageModalCommand::Hide => {
                self.hide_visual_page_modal(cx);
                return;
            }
            VisualPageModalCommand::TryWebRuntimeDownloadAgain => {
                self.try_web_runtime_download_again(cx);
                return;
            }
            VisualPageModalCommand::Close => {
                self.close_native_app_modal_from_bridge(cx);
                return;
            }
            // Run as the hotkey runs in the main window, which this command does not carry.
            VisualPageModalCommand::OpenSettings => {
                let Some(main) = self.main_window_handle else {
                    return;
                };
                let app = cx.weak_entity();
                gpui::App::defer(cx, move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.run_configured_ghostex_hotkey("openSettings", window, cx)
                        });
                    });
                });
                return;
            }
            VisualPageModalCommand::OpenInBrowser { url } => {
                self.open_visual_page_outside(url, key, cx);
                return;
            }
            // The page stays at hand as its pill while its sender's chat is read.
            VisualPageModalCommand::OpenSender {
                project_id,
                session_id,
                open,
                beside,
            } => {
                self.hide_visual_page_modal(cx);
                self.open_page_sender(remote_project, (project_id, session_id), open, beside, cx);
                return;
            }
            // The exported page is saved where the reader picks; the page stays open.
            VisualPageModalCommand::ExportPage { url } => {
                self.export_visual_page_to_file(url, cx);
                return;
            }
            VisualPageModalCommand::SendToClaude { url } => {
                self.send_visual_page_to_claude(url, cx);
                return;
            }
            VisualPageModalCommand::ExportPdf { surface } => {
                self.export_page_as_pdf(surface, cx);
                return;
            }
            VisualPageModalCommand::DismissContextMenu { .. } => return,
            VisualPageModalCommand::ContextMenu {
                menu,
                window: page_window,
                position,
            } => {
                let app = cx.entity();
                cx.defer(move |cx| {
                    let _ = page_window.update(cx, |_, window, cx| {
                        crate::app::workspace_reconcile::browser_page_gpui_context_menu(menu)
                            .show_for_app(app, position, window, cx);
                    });
                });
                return;
            }
            VisualPageModalCommand::Notice {
                level,
                title,
                message,
            } => {
                self.dispatch_gpui_app_modal_toast(level, &title, &message, cx);
                return;
            }
            VisualPageModalCommand::RefreshFailed { message } => {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    "The page could not be refreshed",
                    &message,
                    cx,
                );
                return;
            }
            // A link the page opened opens where a chat link opens (`open_visual_page_web_link`)
            // and leaves the page open, unless it names the page's machine's own localhost, which
            // only the Browser on that machine's network reaches.
            VisualPageModalCommand::OpenLink { url, outside } => {
                let remote = remote_project.as_ref();
                if outside {
                    self.open_page_link_outside(LinkIn::PagePopup, &url, remote, cx);
                    return;
                }
                let target = remote_project.as_ref().and_then(|remote_project| {
                    self.gpui_remote_gxserver_request_target(&remote_project.remote_machine_id)
                });
                let url = match (remote_project.clone(), target) {
                    (Some(remote_project), Some(target)) => {
                        match gpui_remote_machine_page_link_url(&url, &target) {
                            GpuiRemoteMachineUrl::Gxserver(url) => url,
                            GpuiRemoteMachineUrl::MachineLoopback => {
                                if !shared_settings::shared_sidebar_settings_snapshot()
                                    .web_links_open_in_app()
                                {
                                    self.open_page_link_outside(
                                        LinkIn::PagePopup,
                                        &url,
                                        Some(&remote_project),
                                        cx,
                                    );
                                    return;
                                }
                                // It opens in the app's Browser, so the page steps aside.
                                self.hide_visual_page_modal(cx);
                                self.open_remote_machine_loopback_link(&url, remote_project, cx);
                                return;
                            }
                            GpuiRemoteMachineUrl::AsWritten => url,
                        }
                    }
                    (Some(_), None) if gpui_remote_link_is_loopback(&url) => return,
                    _ => url,
                };
                if crate::app::window::visual_page_modal::page_id(&url).is_some() {
                    self.open_linked_visual_page(url, remote_project, cx);
                    return;
                }
                url
            }
        };
        self.open_visual_page_web_link(url, cx);
    }
}

impl GhostexGpuiApp {
    /// A page card's Export: the page's address as the session's computer wrote it, made one this
    /// computer can reach (a remote computer's goes through its tunnel, as Open does), then
    /// exported (`export_visual_page_to_file`), or sent to Claude (`send_visual_page_to_claude`).
    pub(crate) fn export_session_chat_visual_page(
        &mut self,
        session_id: TerminalSessionId,
        url: &str,
        to_claude: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        match self.resolve_session_visual_page_url(session_id, url) {
            ResolvedVisualPageUrl::Ready { url, .. }
            | ResolvedVisualPageUrl::MachineLoopback { url, .. } => match to_claude {
                true => self.send_visual_page_to_claude(url, cx),
                false => self.export_visual_page_to_file(url, cx),
            },
            ResolvedVisualPageUrl::Disconnected { machine_name } => {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    "This page is on another computer",
                    &format!("Connect {machine_name} and try again."),
                    cx,
                );
            }
        }
    }

    /// Export page: this computer's gxserver builds the exported file (`/api/exportVisualPage`
    /// `{url}`, server/src/visual_pages/exported.rs), from its own copy of the page or from the page
    /// as its computer serves it, so a page on a computer with an older Ghostex exports too; the
    /// file is saved where the reader picks (Downloads first), and a toast says where.
    ///
    /// CDXC:SessionChat 2026-11-13 WHY:
    /// Export used to hand the page's `/export` address to the system browser. For a page on another computer that is a tunnel port on this machine (`http://127.0.0.1:50423/…`), which the other computer's 11.5.0 gxserver answered with a 404, and a tunnel address has no business in a browser anyway.
    pub(crate) fn export_visual_page_to_file(&mut self, url: String, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            // The films go into the file too, and may come from another computer.
            let exported = crate::app::gx_store::gx_rpc_with_timeout(
                None,
                "/api/exportVisualPage",
                serde_json::json!({ "url": url, "filmBytes": 24 * 1024 * 1024 }),
                std::time::Duration::from_secs(300),
            )
            .await;
            let exported = match exported {
                Ok(exported) => exported,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "The page could not be exported",
                            &error.message,
                            cx,
                        )
                    });
                    return;
                }
            };
            let html = exported["html"].as_str().unwrap_or_default().to_string();
            let name = exported["fileName"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or("ghostex-page.html")
                .to_string();
            let left_out = match exported["filmsLeftOut"].as_u64().unwrap_or(0) {
                0 => "",
                1 => ". One video did not go in the file. The page says why in its place.",
                _ => ". Some videos did not go in the file. The page says why in their place.",
            };
            let folder = crate::app::visual_page_pdf::page_export_folder();
            let picked = cx.update(|cx| cx.prompt_for_new_path(&folder, Some(name.as_str())));
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = std::fs::write(&path, html);
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.dispatch_gpui_app_modal_toast(
                    "success",
                    "Page exported",
                    &format!("Saved to {}{left_out}", path.display()),
                    cx,
                ),
                Err(error) => this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "The page could not be saved",
                    &error.to_string(),
                    cx,
                ),
            });
        })
        .detach();
    }
}

/// A new page window's key (`GpuiVisualPageModalWindow::key`).
fn next_visual_page_key() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Where a chat page card opens its page: Settings > Chat > Open Ghostex pages in
/// (`chatPageOpenTarget`, the options in packages/settings-catalog `CHAT_PAGE_OPEN_TARGET_OPTIONS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatPageOpenTarget {
    /// The floating page window over the chat.
    Popup,
    /// A page document in the Files view.
    Files,
    /// The computer's default browser.
    SystemBrowser,
}

impl ChatPageOpenTarget {
    /// The setting, or the default browser while the user has the built-in browser uninstalled
    /// (CDXC:CefRuntime 2026-12-08 in app/helpers/web_runtime_removed.rs): the floating window and
    /// the Files view both draw the page with it.
    fn from_settings() -> Self {
        if crate::app::helpers::web_runtime_removed::web_runtime_removed() {
            return Self::SystemBrowser;
        }
        match shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("chatPageOpenTarget")
            .and_then(serde_json::Value::as_str)
        {
            Some("files") => Self::Files,
            Some("system-browser") => Self::SystemBrowser,
            _ => Self::Popup,
        }
    }
}

/// A page's address for a reader that loads it by itself (the Files view, the reader's browser):
/// asking gxserver for the floating window's page script (`?gx-page-script=1`,
/// server/src/visual_pages/serve.rs) and carrying the app's theme (`#gx-theme=`), which the page
/// reads before its first paint as it does in the floating window.
pub(crate) fn visual_page_reader_url(url: &str, light: bool) -> Option<String> {
    let mut url = gpui::http_client::Url::parse(url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !url
        .query_pairs()
        .any(|(key, value)| key == "gx-page-script" && value == "1")
    {
        url.query_pairs_mut().append_pair("gx-page-script", "1");
    }
    let answers = crate::app::window::visual_page_modal::to_new_answers(url.as_str());
    let theme = if light { "light" } else { "dark" };
    url.set_fragment(Some(&format!("gx-theme={theme}{answers}")));
    Some(url.into())
}
