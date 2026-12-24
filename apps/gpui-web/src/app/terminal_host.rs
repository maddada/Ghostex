//! The session terminal in the work area: the desktop's `TerminalView`, attached to the session's daemon through gxserver.
use futures::StreamExt as _;
use ghostex_gx_core::SessionKey;
use gpui::{
    AnyElement, AppContext as _, Corners, Entity, Hsla, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::GhostexGpuiApp;
use crate::app::helpers::{
    chrome_uses_light_appearance, floating_glass_active, floating_glass_backdrop,
    titlebar_active_text_color, titlebar_popup_menu_background, titlebar_popup_menu_border_color,
    titlebar_text_color,
};
use crate::terminal_element::{TerminalFontConfig, TerminalView, TerminalViewEvent};
use crate::terminal_model::{TerminalAttachConfig, TerminalLinkState, TerminalModel};

impl GhostexGpuiApp {
    pub(crate) fn ensure_terminal(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        if let Some(view) = self.terminals.get(session) {
            return Some(view.clone());
        }
        // The wake attaches it when it ends; gxserver would refuse one made now.
        if self.web_host.waking_terminals.contains(session) {
            return None;
        }
        // A Cloud Box session's terminal is on the box's own gxserver (`gx_store/cloud_boxes.rs`).
        let endpoint = match session.machine.remote_id() {
            Some(machine_id) => crate::app::gx_store::cloud_box_endpoint(machine_id)?,
            None => self.gx_store.endpoint.clone()?,
        };
        crate::terminal_gpui_engine::register_gpui_terminal_engine_fonts(cx);
        let (sink, events) = TerminalView::event_channel();
        let escape_endpoint = endpoint.clone();
        let escape_project_id = session.project_id.clone();
        let escape_session_id = session.session_id.clone();
        // The notice over the terminal follows its connection.
        let (link_changed, mut link_changes) = futures::channel::mpsc::unbounded::<()>();
        cx.spawn(async move |app, cx| {
            while link_changes.next().await.is_some() {
                if app.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        let machine = session.machine.clone();
        let model = TerminalModel::attach(
            TerminalAttachConfig {
                // A Cloud Box's address and sign-in change while it sleeps and wakes.
                endpoint: Box::new(move || {
                    let endpoint = match machine.remote_id() {
                        Some(machine_id) => crate::app::gx_store::cloud_box_endpoint(machine_id)?,
                        None => endpoint.clone(),
                    };
                    Some((endpoint.base_url, endpoint.auth_token))
                }),
                link_changed: Box::new(move || {
                    let _ = link_changed.unbounded_send(());
                }),
                project_id: session.project_id.clone(),
                session_id: session.session_id.clone(),
                // Provisional: the element's first prepaint resizes to the real bounds.
                cols: 80,
                rows: 24,
                max_scrollback: 10_000,
            },
            sink,
        )
        .inspect_err(|error| log::error!("terminal attach failed: {error}"))
        .ok()?;
        let mut font = TerminalFontConfig {
            family: "JetBrainsMono Nerd Font".into(),
            size: px(13.0),
            ..TerminalFontConfig::default()
        };
        // The page has no Ghostty config, so only the Settings switch decides the bold weight.
        let bold_uses_heavier_font = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("terminalBoldUsesHeavierFont")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        font.resolve_bold_weight(None, bold_uses_heavier_font);
        let view = cx.new(|cx| {
            TerminalView::from_model(model, events, font, Box::new(|_, _, _, _, _| {}), cx)
        });
        /*
        CDXC:WebGpui 2026-09-28 WHY:
        Command-click on a terminal link opens it in a new browser tab. The desktop routes `OpenUrlRequested` through its own opener; the page never subscribed, so a link click did nothing, and in Codex's fullscreen view (which captures the mouse) the click used to reach Codex, which opened the URL on the computer running the session instead of the one holding the page.
        */
        cx.subscribe(
            &view,
            move |_, _, event: &TerminalViewEvent, _| match event {
                TerminalViewEvent::OpenUrlRequested(url) => {
                    if (url.starts_with("https://") || url.starts_with("http://"))
                        && let Some(window) = web_sys::window()
                    {
                        let _ = window.open_with_url_and_target(url, "_blank");
                    }
                }
                TerminalViewEvent::EscapePressed => {
                    let endpoint = escape_endpoint.clone();
                    let project_id = escape_project_id.clone();
                    let session_id = escape_session_id.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        let _ = crate::app::gx_store::web_transport::rpc_envelope(
                            &endpoint,
                            "/api/updateAgentActivity",
                            serde_json::json!({
                                "projectId": project_id,
                                "sessionId": session_id,
                                "event": "escape",
                            }),
                        )
                        .await;
                    });
                }
                _ => {}
            },
        )
        .detach();
        self.terminals.insert(session.clone(), view.clone());
        Some(view)
    }

    /// The notice over `session`'s terminal while its connection is down: what happened, and what
    /// happens to what is typed.
    pub(crate) fn render_web_terminal_notice(
        &self,
        session: &SessionKey,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let (title, body) = match self.terminals.get(session)?.read(cx).model().link_state() {
            TerminalLinkState::Fine => return None,
            TerminalLinkState::Reconnecting => (
                "Reconnecting the terminal…",
                "It comes back by itself. What you type meanwhile isn't sent.",
            ),
            TerminalLinkState::NotRunning => (
                "The terminal isn't running",
                "It shows here again once the agent runs.",
            ),
            TerminalLinkState::Gone => (
                "This terminal is gone",
                "Open the agent again from the sidebar.",
            ),
            TerminalLinkState::Refused => {
                ("The terminal can't connect", "Reload this page to go on.")
            }
        };
        let fill = Hsla::from(titlebar_popup_menu_background());
        let backdrop = floating_glass_active(window)
            .then(|| {
                floating_glass_backdrop(Corners::all(px(8.0)), fill, chrome_uses_light_appearance())
            })
            .flatten();
        Some(
            div()
                .absolute()
                .bottom(px(16.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .max_w(px(420.0))
                        .font_family(crate::ui_fonts::UI_FONT)
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(titlebar_popup_menu_border_color())
                        .shadow_lg()
                        .when(backdrop.is_none(), |card| card.bg(fill.opacity(1.0)))
                        .children(backdrop)
                        .child(
                            div()
                                .relative()
                                .text_size(px(13.0))
                                .text_color(titlebar_active_text_color())
                                .child(title),
                        )
                        .child(
                            div()
                                .relative()
                                .text_size(px(12.0))
                                .text_color(titlebar_text_color())
                                .child(body),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Tells each terminal this page keeps attached what its zmx client is: `visible` for the open
    /// session shown as its terminal, `chat` for the open session shown as its chat, `parked` for
    /// the rest. Cheap when nothing changed; called every render, before the shown terminal's
    /// prepaint.
    pub(crate) fn web_sync_terminal_zmx_visibility(&mut self, cx: &mut gpui::Context<Self>) {
        let open = self.web_visible_session().cloned();
        let shows_terminal = open
            .as_ref()
            .is_some_and(|session| self.web_shows_terminal(session));
        // Keep the drafts and in-flight sends. Pause the same document work a
        // hidden desktop pane pauses. A terminal viewer can simply reattach.
        let side = self.web_side_chat_shown().cloned();
        // Apply the desktop idle and oversized thresholds to clean, hidden
        // chats. A tab keeps its drafts and any work the server hasn't recorded.
        self.native_chats.retain(|key, (_, view)| {
            if Some(key) == open.as_ref()
                || Some(key) == side.as_ref()
                || !self.paused_chats.contains(key)
            {
                return true;
            }
            let view = view.read(cx);
            let limit = if view.items.len() > 1200
                || view.runtime.as_ref().is_some_and(|r| r.is_oversized())
            {
                60
            } else {
                300
            };
            !view
                .last_render
                .is_some_and(|at| at.elapsed().as_secs() >= limit)
                || !view.draft.is_empty()
                || view.holds_unrecorded_send()
                || view.has_unfinished_composer_uploads()
        });
        self.paused_chats
            .retain(|key| self.native_chats.contains_key(key));
        for (session, (_, view)) in &self.native_chats {
            let paused = (Some(session) != open.as_ref() || shows_terminal)
                && Some(session) != side.as_ref();
            if paused == self.paused_chats.contains(session) {
                continue;
            }
            if view.read(cx).runtime.is_none() {
                continue;
            }
            if paused {
                self.paused_chats.insert(session.clone());
            } else {
                self.paused_chats.remove(session);
            }
            view.update(cx, |view, cx| {
                if let Some(runtime) = &view.runtime {
                    runtime.set_paused(paused);
                }
                if paused {
                    view.trim_caches_for_pause(cx);
                } else {
                    cx.notify();
                }
            });
        }
        for (session, view) in &self.terminals {
            let state = match open.as_ref() {
                Some(open) if open == session && shows_terminal => "visible",
                Some(open) if open == session => "chat",
                _ => "parked",
            };
            view.update(cx, |view, cx| {
                if view.set_displayed(state == "visible") {
                    cx.notify();
                }
                if let Some((cols, rows)) = view.model_mut().set_zmx_visibility(state) {
                    view.resize_grid(cols, rows, cx);
                    view.model_mut().announce_zmx_visibility();
                }
            });
        }
        self.terminals
            .retain(|key, _| Some(key) == open.as_ref() || Some(key) == side.as_ref());
    }
}
