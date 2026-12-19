//! The pass at gxserver's start over the Codex rule files that are there already, and the bell row
//! for one the user changed.
//!
//! CDXC:AgentSandbox 2026-12-19 DECISION:
//! User (Q1998, Q1999): an older rule text of Ghostex's own becomes the short list; a file the user changed is left alone, and Ghostex tells them. It does so once per change, and only when the file still allows every `ghostex` command: a rule of their own that asks, or that lists fewer commands, is their choice and needs no word.

use crate::notification_feed::store::{
    bounded_notification_body, insert_notification_feed_row, NewNotificationFeedRow,
    NOTIFICATION_FEED_KIND_SECURITY, SECURITY_NOTIFICATION_PROJECT_ID,
};
use crate::server::AppState;

use super::codex_ghostex_rule::{update_rule_files, ChangedRule};

const NOTIFICATION_SESSION_ID: &str = "security:codexRule";
/// Names the changed files already told, so a restart says nothing again.
const MARKER_FILE: &str = "codex-rule-notice";

/// Run once when gxserver starts, off the async threads.
pub(crate) fn update_codex_ghostex_rules(state: &AppState) {
    let home = crate::resume_lookup::home_dir();
    let changed = update_rule_files(&home);
    let marker = state.paths.app_state_dir.join(MARKER_FILE);
    let told = std::fs::read_to_string(&marker).unwrap_or_default();
    let key = |rule: &ChangedRule| format!("{} {}", rule.fingerprint, rule.path.display());
    let news: Vec<String> = changed
        .iter()
        .map(key)
        .filter(|key| !told.lines().any(|line| line == key))
        .collect();
    if news.is_empty() {
        return;
    }
    let shown = |rule: &ChangedRule| match rule.path.strip_prefix(&home) {
        Ok(inside) => format!("~{}{}", std::path::MAIN_SEPARATOR, inside.display()),
        Err(_) => rule.path.display().to_string(),
    };
    let body = match changed.as_slice() {
        [] => return,
        [one] => format!(
            "You changed {}, so Ghostex left it alone. Codex runs every ghostex command without asking; delete the file to get Ghostex's shorter list.",
            shown(one)
        ),
        several => format!(
            "You changed {}, so Ghostex left them alone. Codex runs every ghostex command without asking; delete the files to get Ghostex's shorter list.",
            several.iter().map(shown).collect::<Vec<_>>().join(" and ")
        ),
    };
    let added = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: SECURITY_NOTIFICATION_PROJECT_ID.to_string(),
                    session_id: NOTIFICATION_SESSION_ID.to_string(),
                    kind: NOTIFICATION_FEED_KIND_SECURITY,
                    title: "Your Codex rule was kept".to_string(),
                    subtitle: "Ghostex has a shorter one now".to_string(),
                    body: bounded_notification_body(&body),
                    agent_name: None,
                    attention_event_id: None,
                },
            )
            .map_err(|error| error.message)
        });
    match added {
        Ok(_) => {
            // The older lines stay, for a file that could not be read this time.
            let _ = std::fs::write(&marker, format!("{told}{}\n", news.join("\n")));
            crate::notification_feed::broadcast_notification_feed_changed(state);
        }
        Err(error) => eprintln!("Could not tell about a changed Codex rule file: {error}"),
    }
}
