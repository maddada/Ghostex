//! Opens a coordinator's Control panel, from its menu, its chat or `ghostex open-page`.
//! SEE-ALSO: apps/desktop/src/app/window/coordinator_control.rs (the window), apps/desktop/src/app/gx_store/coordinator_actions.rs (what was known of it before it opened).
use crate::app::gx_store::coordinator_actions::{CoordinatorCacheKey, coordinator_machine_key};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::native_chat::state::NativeChatView;
use crate::app::window::coordinator_control::{
    ControlPanel, ControlPanelCacheHooks, PanelAction, PanelHeading, PanelPage,
};
use crate::app::window::*;
use crate::*;
use ghostex_gx_core::{MachineId, SessionKey};
use serde_json::{Value, json};
use std::rc::Rc;

/// A coordinator that isn't started yet: its chat, and what was picked for it before.
pub(crate) struct NewCoordinatorPanel {
    pub(crate) chat: gpui::WeakEntity<NativeChatView>,
    pub(crate) initial: Option<Value>,
}

impl GhostexGpuiApp {
    /// `session` has no session id while the coordinator isn't started (`new`).
    pub(crate) fn open_coordinator_control(
        &mut self,
        session: SessionKey,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        page: PanelPage,
        new: Option<NewCoordinatorPanel>,
        cx: &mut gpui::Context<Self>,
    ) {
        let palette = self.gpui_native_dialog_palette();
        let cache_key: CoordinatorCacheKey = (
            coordinator_machine_key(&session.machine),
            session.project_id.clone(),
            session.session_id.clone(),
        );
        let cached = self
            .gx_store
            .coordinator_cache
            .get_control_panel(&cache_key)
            .cloned();
        let heading = PanelHeading {
            name: match new {
                Some(_) => String::new(),
                None => self.coordinator_title(&session).unwrap_or_default(),
            },
            project: self
                .gx_store
                .core
                .presentation()
                .loaded(&session.machine)
                .and_then(|loaded| {
                    let mut all = loaded.projects().iter();
                    all.find(|project| project.project_id == session.project_id)
                })
                .map(|project| project.title.clone())
                .unwrap_or_default(),
            page,
        };
        let app_weak = cx.weak_entity();
        let gen_app_weak = app_weak.clone();
        let gen_cache_key = cache_key.clone();
        let cache_hooks = ControlPanelCacheHooks {
            read_details_gen: Rc::new(move |cx: &gpui::App| {
                gen_app_weak
                    .upgrade()
                    .map(|app| {
                        app.read(cx)
                            .gx_store
                            .coordinator_cache
                            .saves_of(&gen_cache_key)
                    })
                    .unwrap_or(0)
            }),
            on_cache: Rc::new(
                move |data: Value, from_save: bool, started: Option<u64>, cx: &mut gpui::App| {
                    let _ = app_weak.update(cx, |app, _| {
                        app.gx_store
                            .coordinator_cache
                            .record_control_panel(&cache_key, data, from_save, started);
                    });
                },
            ),
        };
        let ids = json!({ "projectId": session.project_id, "sessionId": session.session_id });
        let (chat, initial) = match new {
            Some(new) => (Some(new.chat), new.initial),
            None => (None, None),
        };
        let host = self.native_app_modal_host(cx, move |app, action: PanelAction, cx| {
            if app.native_app_modal_kind() == Some(GpuiAppModalKind::CoordinatorDetails) {
                app.remove_native_app_modal_window(cx);
            }
            match action {
                PanelAction::Close => {}
                PanelAction::Launch(draft) => {
                    let Some(chat) = chat.as_ref().and_then(gpui::WeakEntity::upgrade) else {
                        return;
                    };
                    chat.update(cx, |view, cx| {
                        view.coordinator_control = draft;
                        cx.notify();
                    });
                }
                PanelAction::Chat => app.change_control_panel_in_chat(&session, cx),
            }
        });
        let (width, height) = settings_dialog_modal_size(
            settings_modal::SETTINGS_MODAL_WIDTH,
            settings_modal::SETTINGS_MODAL_HEIGHT,
        );
        self.open_native_app_modal(
            GpuiAppModalKind::CoordinatorDetails,
            width,
            height,
            move |window, cx| {
                cx.new(|cx| {
                    ControlPanel::new(
                        palette,
                        host,
                        remote,
                        ids,
                        heading,
                        initial,
                        cached,
                        Some(cache_hooks),
                        window,
                        cx,
                    )
                })
            },
            cx,
        );
    }

    /// "Change it in the chat": the coordinator's chat with the beginning of a message in its box,
    /// which the user finishes. A coordinator knows from its playbook how it changes its panel.
    fn change_control_panel_in_chat(&mut self, session: &SessionKey, cx: &mut gpui::Context<Self>) {
        let sidebar_id = session.to_sidebar_session_id();
        #[cfg(not(ghostex_web))]
        let opened = self.dispatch_gpui_status_activation(&sidebar_id, cx);
        #[cfg(ghostex_web)]
        let opened = {
            self.dispatch_native_sidebar_command(
                json!({ "type": "focusSession", "sessionId": sidebar_id }),
                cx,
            );
            true
        };
        if !opened {
            return self.dispatch_gpui_sidebar_toast(
                "warning",
                "That chat is not open in Ghostex any more.",
                "",
                cx,
            );
        }
        let words = format!("{} ", ghostex_i18n::tr("Change your Control panel:"));
        #[cfg(ghostex_web)]
        self.add_to_native_panel_coordinator_draft(session, &words, cx);
        // In Flow, in Classic or in its own window; a chat that is still opening gets them once its box is there.
        #[cfg(not(ghostex_web))]
        match self
            .session_on_show(session)
            .or_else(|| self.session_popup_shell_session(session))
        {
            Some(shell) => self.append_to_session_chat_composer(shell, &words, cx),
            None => {
                self.hold_for_chat_composer_of(crate::app::islands::workspace_key(session), &words)
            }
        }
    }
}
