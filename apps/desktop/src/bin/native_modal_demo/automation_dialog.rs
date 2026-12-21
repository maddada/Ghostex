//! The Automate view's create/edit dialog, drawn from the app's own dialog files with a stand-in
//! view. States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): default (a new automation on a schedule),
//! `event` (an event trigger: a session finishes a turn), `signal` (a script or CI step fires it).
#[path = "../../app/native_automate/dialog.rs"]
mod dialog;
#[path = "../../app/native_automate/dialog_render.rs"]
mod dialog_render;
#[path = "../../app/native_automate/drafts.rs"]
mod drafts;
#[allow(dead_code)]
#[path = "../../app/native_automate/model.rs"]
mod model;

/// The Automate view the dialog saves through: the demo prints the definition and quits.
mod view {
    use super::drafts::AutomationDraft;
    use gpui::Context;

    pub(crate) struct NativeAutomateView {
        pub(crate) dialog: Option<()>,
    }

    impl NativeAutomateView {
        pub(crate) fn save_draft(
            &mut self,
            draft: &AutomationDraft,
            cx: &mut Context<Self>,
        ) -> Result<(), String> {
            let definition = draft
                .to_definition_json("claude", &draft.project_id)
                .ok_or_else(|| "Name, agent, prompt, and schedule are required.".to_string())?;
            eprintln!("save: {definition}");
            cx.quit();
            Ok(())
        }

        pub(crate) fn request_sessions(&mut self, _project_id: &str, _cx: &mut Context<Self>) {}
    }
}

use dialog::{AutomationDialog, AutomationDialogConfig};
use drafts::{AutomationDraft, ScheduleMode, TriggerEvent};
use gpui::{App, AppContext as _};

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = model::AutomationState::from_json(&serde_json::json!({
        "agents": [
            { "agentId": "claude", "label": "Claude Code" },
            { "agentId": "codex", "label": "Codex" },
        ],
        "automations": [],
        "defaultAgentId": "claude",
        "projectCanUseWorktrees": true,
        "projectId": "P1",
        "projectName": "ghostex",
        "projectPath": "/Users/you/dev/ghostex",
        "projects": [],
        "runs": [],
    }));
    let sessions = model::parse_session_options(&serde_json::json!({
        "sessions": [
            { "sessionId": "G12", "label": "Coordinator: release prep", "agentId": "claude" },
            { "sessionId": "G31", "label": "Fix login card", "agentId": "codex" },
        ],
    }));
    let mut draft = AutomationDraft::new("claude".to_string(), "P1".to_string(), true);
    match demo.state.as_str() {
        "event" => {
            draft.name = "Review finished threads".to_string();
            draft.prompt =
                "A thread finished its turn. Read what it did and check its work.".to_string();
            draft.schedule_mode = ScheduleMode::Event;
            draft.trigger_event = TriggerEvent::SessionFinished;
        }
        "signal" => {
            draft.id = Some("automation-ci-watch".to_string());
            draft.name = "CI watcher".to_string();
            draft.prompt = "Look at what failed and say what to fix.".to_string();
            draft.schedule_mode = ScheduleMode::Event;
            draft.trigger_event = TriggerEvent::Signal;
        }
        _ => {}
    }
    let config = AutomationDialogConfig {
        palette: demo.palette,
        all_projects: false,
        project_name: "ghostex".to_string(),
        state,
        sessions,
        draft,
    };
    let view = cx.new(|_| view::NativeAutomateView { dialog: None });
    let weak = view.downgrade();
    // The stand-in view lives as long as the demo.
    std::mem::forget(view);
    let _ = super::open_modal_window(
        560.0,
        720.0,
        move |window, cx| cx.new(|cx| AutomationDialog::new(config, weak, window, cx)),
        cx,
    );
}
