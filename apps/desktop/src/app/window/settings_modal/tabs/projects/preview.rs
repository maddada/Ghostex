//! What the demo window's `projects-…` states open on the page (their data is
//! apps/desktop/src/bin/native_modal_demo/settings_projects.rs).
use super::ProjectsTab;
use super::own_values::OwnValue;
use gpui::Context;

impl ProjectsTab {
    pub(super) fn apply_preview(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.preview_applied, true) {
            return;
        }
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            return;
        };
        match state.as_str() {
            "projects-find" => self.find = "infra".to_string(),
            "projects-shared-open" => self.shared_open = true,
            "projects-project"
            | "projects-file"
            | "projects-file-untrusted"
            | "projects-wrong"
            | "projects-one-change" => self.open_project = Some("project-ghostex".to_string()),
            "projects-same" => self.open_project = Some("project-web".to_string()),
            "projects-edit" => {
                self.open_project = Some("project-ghostex".to_string());
                let key = format!("project-ghostex:{}", OwnValue::WorktreeCommand.row_key());
                self.open_text(&key, "bun install\ncp ../ghostex/.env .env".to_string(), cx);
            }
            _ => {}
        }
    }
}
