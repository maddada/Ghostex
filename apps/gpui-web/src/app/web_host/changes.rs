//! The page's side of the Changes view (the desktop's `app/native_changes/`, compiled here
//! unchanged): a view of the side panel (`side_panel.rs`), and the page's
//! answers to what the view asks for. Comments go into the open chat's composer; opening a file in
//! Files or its folder needs the desktop, so those answer with a toast.

use gpui::{AnyElement, AppContext as _, Context, IntoElement, Window};

use crate::GhostexGpuiApp;
use crate::app::native_changes::{
    ChangesHostFn, ChangesHostInfo, ChangesPreset, ChangesRequest, ChangesView,
};
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};

impl GhostexGpuiApp {
    pub(crate) fn render_web_changes_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = match self.native_changes.clone() {
            Some(view) => view,
            None => {
                let app = cx.weak_entity();
                let host: ChangesHostFn = std::rc::Rc::new(move |request, window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.web_handle_changes_request(request, window, cx)
                    });
                });
                let view = cx.new(|cx| ChangesView::new(host, cx));
                self.native_changes = Some(view.clone());
                view
            }
        };
        let (agents, default_agent_id) = self.changes_commit_agents();
        let info = ChangesHostInfo {
            palette: self.gpui_native_modal_palette(),
            agents,
            default_agent_id,
            // The page cannot save settings, so the toolbar's toggle lasts while the page is open.
            hide_test_files: crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get("changesHideTestFiles")
                .and_then(serde_json::Value::as_bool)
                == Some(true),
            git_provider: self.git_active_provider(),
        };
        let target = self.changes_target_for_active_project();
        // It waits until the project it is about is the one shown.
        let is_for = |preset: &mut ChangesPreset| preset.is_for(target.as_ref());
        let preset = self.native_changes_preset.take_if(is_for);
        view.update(cx, |view, cx| view.sync(target, info, preset, window, cx));
        view.into_any_element()
    }

    /// What the Git entry points call on the desktop to open the Changes tab.
    pub(crate) fn open_changes_view(
        &mut self,
        preset: Option<ChangesPreset>,
        cx: &mut Context<Self>,
    ) {
        if self.web_open_view(crate::app::model::TitlebarMode::Changes, cx) {
            self.native_changes_preset = preset;
        } else {
            // As the desktop's `reviewChanges` says it when no view is on to show them.
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: "gpui-file-changes-no-view".to_string(),
                    level: GpuiAppToastLevel::Info,
                    title: "No view to show file changes in".to_string(),
                    description: Some(
                        "Turn on the Changes view in Settings > Extensions.".to_string(),
                    ),
                    copy_text: None,
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    action: Some(GpuiAppToastAction::OpenViewSettings),
                    epoch: 0,
                },
                cx,
            );
        }
    }

    fn web_handle_changes_request(
        &mut self,
        request: ChangesRequest,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            ChangesRequest::Commit {
                project_key,
                action,
                message,
                agent_id,
                file_paths,
                new_branch,
                multi_repo,
                done,
            } => self.changes_commit(
                &project_key,
                action,
                message,
                agent_id,
                file_paths,
                new_branch,
                multi_repo,
                done,
                cx,
            ),
            ChangesRequest::MultipleCommits {
                project_key,
                agent_id,
            } => self.changes_multiple_commits(&project_key, agent_id, cx),
            ChangesRequest::MergeIntoMain {
                project_key,
                message,
                agent_id,
                file_paths,
                repo_count,
            } => self.changes_merge_into_main(
                &project_key,
                message,
                agent_id,
                file_paths,
                repo_count,
                cx,
            ),
            ChangesRequest::Comment { text, pill, done } => {
                let chat = self
                    .open_session
                    .as_ref()
                    .and_then(|session| self.native_chats.get(session))
                    .map(|(_, view)| view.clone());
                match chat {
                    Some(view) => {
                        view.update(cx, |view, cx| view.append_prompt(&pill, cx));
                        done("the open chat".to_string(), cx);
                    }
                    None => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        self.dispatch_gpui_app_modal_toast(
                            "info",
                            "Comment copied to the clipboard",
                            "Open a session's chat to add comments to its composer.",
                            cx,
                        );
                        done("the clipboard".to_string(), cx);
                    }
                }
            }
            ChangesRequest::OpenInFiles { .. } | ChangesRequest::RevealFile { .. } => {
                self.dispatch_gpui_app_modal_toast(
                    "info",
                    "Open the desktop app to open files",
                    "",
                    cx,
                );
            }
            ChangesRequest::AgentPicked(_)
            | ChangesRequest::Copied
            | ChangesRequest::HideTestFiles(_) => {}
            ChangesRequest::Toast {
                title,
                description,
                error,
            } => self.dispatch_gpui_app_modal_toast(
                if error { "error" } else { "info" },
                &title,
                description.as_deref().unwrap_or(""),
                cx,
            ),
            ChangesRequest::WorkingTreeChanged { project_key } => {
                self.git_refresh_scoped(&project_key, true, cx)
            }
        }
    }
}
