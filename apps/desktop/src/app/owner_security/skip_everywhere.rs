//! "Stop asking… > In all chats" on an approval card (gx-chat-core `questions/approval_why.rs`): the
//! system's own prompt, every time, then this computer's Skip permissions as Settings > Agent
//! Permissions saves it (settings_modal/tabs/permissions.rs `confirm_notice`). The card's request
//! goes to gxserver only after the level is on disk, because gxserver reads it there and raises
//! nothing for the computer itself (server/src/stop_asking/everywhere.rs).

use ghostex_settings_catalog::permission_level::{PermissionLevel, computer_level};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::model::TerminalSessionId;
use crate::app::window::settings_modal::SettingsModalCommand;

const REASON: &str =
    "turn on Skip permissions for all chats, so agents run commands and edits without asking you";

impl GhostexGpuiApp {
    pub(crate) fn skip_permissions_on_this_computer(
        &mut self,
        session_id: TerminalSessionId,
        request: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(id) = request["id"].as_str().map(str::to_string) else {
            return;
        };
        // Another computer's level is never this one's to raise; the core doesn't offer it there.
        if request["machineId"] != crate::app::gx_chat::LOCAL_MACHINE_ID {
            return;
        }
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let presence = background
                .spawn(async move { ghostex_owner_keys::confirm_presence(REASON) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let refused = match presence {
                    // "Back", or a request that ended while the prompt was open.
                    Ok(_) if !this.still_asks_to_skip(session_id, &id, cx) => return,
                    Ok(_) => this.save_skip_permissions(cx),
                    Err(ghostex_owner_keys::KeyError::Cancelled) => {
                        Some("Nothing was changed: the confirmation was cancelled.".to_string())
                    }
                    Err(other) => Some(format!(
                        "Nothing was changed: this computer could not confirm it's you ({other})."
                    )),
                };
                let answer = match refused {
                    None => json!({ "type": "stopAsking", "op": "raised", "id": id }),
                    Some(message) => {
                        json!({ "type": "stopAsking", "op": "notRaised", "id": id, "message": message })
                    }
                };
                if let Some(chat) = this.native_chat_view_for_shell_session(session_id) {
                    chat.update(cx, |chat, cx| chat.invoke(answer, cx));
                }
            });
        })
        .detach();
    }

    /// Whether the chat still shows the notice that asked, for this very request.
    fn still_asks_to_skip(
        &self,
        session_id: TerminalSessionId,
        id: &str,
        cx: &gpui::Context<Self>,
    ) -> bool {
        self.native_chat_view_for_shell_session(session_id)
            .is_some_and(|chat| asks(&chat.read(cx).snapshot, id))
    }

    /// Saves the level the way Settings does; what to say when it is not saved.
    fn save_skip_permissions(&mut self, cx: &mut gpui::Context<Self>) -> Option<String> {
        let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.save_gpui_settings_modal_command(
            SettingsModalCommand::SavePatch {
                patch: PermissionLevel::SkipPermissions.preset_patch(&at),
                source: "settings:control".to_string(),
            },
            cx,
        );
        let saved = crate::shared_settings::shared_sidebar_settings_snapshot();
        (computer_level(saved.object()) != PermissionLevel::SkipPermissions)
            .then(|| "Nothing was changed: the setting could not be saved.".to_string())
    }
}

/// Whether `document` holds an open "In all chats" notice that waits for the prompt, for `id`.
fn asks(document: &Value, id: &str) -> bool {
    match document {
        Value::Object(fields) => {
            (fields.get("asking") == Some(&Value::Bool(true))
                && fields
                    .get("confirmCommand")
                    .is_some_and(|command| command["type"] == "stopAsking" && command["id"] == id))
                || fields.values().any(|value| asks(value, id))
        }
        Value::Array(items) => items.iter().any(|item| asks(item, id)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_open_notice_of_this_request_counts() {
        let document = |asking: bool| {
            json!({ "dock": { "rows": [{ "approvalWhy": { "notice": {
                "asking": asking,
                "confirmCommand": { "type": "stopAsking", "op": "confirm", "id": "t1" },
            } } }] } })
        };
        assert!(asks(&document(true), "t1"));
        assert!(!asks(&document(true), "t2"));
        assert!(!asks(&document(false), "t1"));
        assert!(!asks(&json!({ "dock": null }), "t1"));
    }
}
