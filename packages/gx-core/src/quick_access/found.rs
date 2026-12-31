//! What the search's rows do: open, reopen, run or insert the thing they name, and the actions
//! each offers.

use serde_json::{json, Value};

use super::controller::{
    QuickAccessContext, QuickAccessController, QuickAccessEffect, QuickAccessTab,
};
use super::names::{machine_of, parse_history_id};
use super::row_actions::{action_item, item, separator, tidy, ACTIVATE_ACTION_ID};
use super::search::for_machine;
use super::search_rows::{project_machine, FoundChat, FOUND};
use super::sessions::chat_find_query;
use super::text::format_hotkey_label;
use super::wire::QuickAccessMenuItem;

/// The kind that runs a row and the row's key there: a found command, project, file or prompt is
/// the same row the kind of its own lists.
pub(crate) enum Home<'a> {
    Tab(QuickAccessTab, &'a str),
    Chat { message_id: &'a str, chat: &'a str },
    Other(&'a str),
}

impl QuickAccessController {
    pub(crate) fn row_home<'a>(&self, key: &'a str) -> Home<'a> {
        if let Some((message_id, chat)) = Self::chat_of_row(key) {
            return Home::Chat { message_id, chat };
        }
        let Some(found) = key.strip_prefix(FOUND) else {
            // Before anything is typed, All lists the commands.
            return Home::Tab(
                if self.tab == QuickAccessTab::All {
                    QuickAccessTab::Commands
                } else {
                    self.tab
                },
                key,
            );
        };
        if let Some(command) = found.strip_prefix("command:") {
            return Home::Tab(QuickAccessTab::Commands, command);
        }
        for (prefix, tab) in [
            ("project:", QuickAccessTab::RecentProjects),
            ("file:", QuickAccessTab::Files),
            ("prompt:", QuickAccessTab::SavedPrompts),
        ] {
            if found.starts_with(prefix) {
                return Home::Tab(tab, found);
            }
        }
        Home::Other(found)
    }

    /// Enter on a chat or message row.
    ///
    /// CDXC:Sessions 2026-12-25 DECISION:
    /// User picked "open" for a closed chat: picking it opens it and closes the search, like every other row; Cmd+Enter (Ctrl+Enter elsewhere) reopens it and keeps the search open, so several can be reopened one after another, and the row leaves the list. This replaces the 2026-10-29 decision that a plain click or Enter kept the search open.
    pub(crate) fn activate_chat(
        &mut self,
        message_id: &str,
        key: &str,
        keep_open: bool,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        let Some(mut message) = self.open_chat_message(key, context) else {
            return;
        };
        if !message_id.is_empty() {
            message["messageId"] = json!(message_id);
            if let Some(words) = self
                .search
                .messages
                .values()
                .flat_map(|search| &search.hits)
                .find(|hit| hit["messageId"].as_str() == Some(message_id))
                .and_then(|hit| chat_find_query(&self.query, hit))
            {
                message["chatSearchQuery"] = json!(words);
            }
        }
        let closed = key.strip_prefix("closed:");
        effects.push(QuickAccessEffect::Post(message));
        match closed.filter(|_| keep_open) {
            Some(history_id) => self.leave_list(history_id),
            None => self.close(effects),
        }
    }

    fn open_chat_message(&self, key: &str, context: &QuickAccessContext<'_>) -> Option<Value> {
        if let Some(sidebar_id) = key.strip_prefix("open:") {
            return Some(json!({ "sessionId": sidebar_id, "type": "focusSession" }));
        }
        let history_id = key.strip_prefix("closed:")?;
        // A second click on a row a slow frame still shows reopens nothing.
        if self.search.gone.contains(history_id) {
            return None;
        }
        // The Chats list's own row first: gxserver says there whether it can be reopened.
        let (title, icon, can_open) = match self.sessions.closed_row(history_id) {
            Some(row) => (
                super::sessions::card_title(row),
                row["agentIcon"].as_str().unwrap_or("").to_string(),
                row["isRestorable"] == Value::Bool(true),
            ),
            None => match self.find_chat(key, context.data)? {
                FoundChat::Closed { chat, .. } => (
                    chat.title.text.clone(),
                    chat.agent_icon.clone(),
                    !chat.cannot_open,
                ),
                FoundChat::Open { .. } => return None,
            },
        };
        if !can_open {
            return None;
        }
        let mut message = json!({
            "historyId": history_id,
            "title": title,
            "type": "restorePreviousSession",
        });
        if !icon.is_empty() {
            message["agentIcon"] = json!(icon);
        }
        Some(message)
    }

    /// Takes a closed chat off the list, the highlight moving to the row that takes its place.
    fn leave_list(&mut self, history_id: &str) {
        self.selected_key = self.search.next_row(&self.selected_key);
        self.row_chosen = true;
        self.search.hold_order();
        self.search.gone.insert(history_id.to_string());
        if let Some(row) = self.sessions.closed_row(history_id).cloned() {
            self.sessions.mark_restored(&row);
        }
    }

    pub(crate) fn delete_chat(&mut self, key: &str, effects: &mut Vec<QuickAccessEffect>) {
        let Some(history_id) = key.strip_prefix("closed:") else {
            return;
        };
        let title = self.closed_title(history_id);
        self.leave_list(history_id);
        self.set_chat_unlisted(history_id, true);
        effects.push(QuickAccessEffect::Post(json!({
            "historyId": history_id,
            "title": title,
            "type": "deletePreviousSession",
        })));
    }

    fn closed_title(&self, history_id: &str) -> String {
        if let Some(row) = self.sessions.closed_row(history_id) {
            return super::sessions::card_title(row);
        }
        parse_history_id(history_id)
            .and_then(|session| {
                let names = self.search.names.get(&machine_of(&session))?;
                Some(
                    names
                        .chat(&session.project_id, &session.session_id)?
                        .title
                        .text
                        .clone(),
                )
            })
            .unwrap_or_default()
    }

    fn set_chat_unlisted(&mut self, history_id: &str, unlisted: bool) {
        if let Some(session) = parse_history_id(history_id) {
            if let Some(names) = self.search.names.get_mut(&machine_of(&session)) {
                names.set_unlisted(&session, unlisted);
            }
        }
    }

    /// A deleted chat is back, by Undo or because it could not be deleted: its row returns to its
    /// place.
    pub(crate) fn chat_is_back(
        &mut self,
        history_id: &str,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        if !self.search.gone.remove(history_id) {
            return;
        }
        if let Some(row) = self.sessions.closed_row(history_id).cloned() {
            self.sessions.unmark_restored(&row);
        }
        self.set_chat_unlisted(history_id, false);
        // The list named while it was deleted doesn't have it.
        self.request_names(context, effects);
    }

    /// Whether the computer of a closed chat can bring a deleted one back
    /// (gx-protocol `delete_session`). Search offers no Delete where it can't.
    fn can_delete(&self, key: &str, context: &QuickAccessContext<'_>) -> bool {
        (key.strip_prefix("closed:").and_then(parse_history_id))
            .is_some_and(|session| context.data.deletes_chats.contains(&machine_of(&session)))
    }

    /// Enter on a page, Inbox item, work item, Space, GBot, automation or setting.
    pub(crate) fn activate_other(
        &mut self,
        found: &str,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        let Some((kind, id)) = found.split_once(':') else {
            return;
        };
        let mut parts = id.split('\u{1f}');
        let first = parts.next().unwrap_or("");
        let second = parts.next().unwrap_or("");
        let effect = match kind {
            "inbox" => {
                QuickAccessEffect::Post(json!({ "itemId": id, "type": "openSearchInboxItem" }))
            }
            "page" => {
                let Some((url, session_ref)) = self.page_link(first, second) else {
                    return;
                };
                QuickAccessEffect::Post(for_machine(
                    json!({
                        "sessionRef": session_ref,
                        "type": "openSearchPage",
                        "url": url,
                    }),
                    first,
                ))
            }
            // The chat that worked on it, or the one that asked.
            "work" | "answered" => QuickAccessEffect::Post(for_machine(
                json!({
                    "projectId": second,
                    "sessionId": parts.next().unwrap_or(""),
                    "type": "openSearchChat",
                }),
                first,
            )),
            "space" => QuickAccessEffect::Post(json!({ "spaceId": id, "type": "openSearchSpace" })),
            "bot" => QuickAccessEffect::Post(for_machine(
                json!({ "botId": second, "type": "openSearchBot" }),
                first,
            )),
            "automation" => QuickAccessEffect::Post(for_machine(
                json!({
                    "automationId": parts.next().unwrap_or(""),
                    "projectId": second,
                    "type": "openSearchAutomation",
                }),
                first,
            )),
            "setting" => {
                let mut message = json!({
                    "initialTab": first,
                    "modal": "settings",
                    "type": "open",
                });
                if let Some(setting) = super::settings_names::shown_settings(context.data)
                    .into_iter()
                    .find(|setting| !second.is_empty() && setting.key == second)
                {
                    message["initialSearchQuery"] = json!(setting.title.text);
                }
                self.close(effects);
                effects.push(QuickAccessEffect::OpenModal(message));
                return;
            }
            _ => return,
        };
        effects.push(effect);
        self.close(effects);
    }

    /// The actions of a chat or message row, Return's first.
    pub(crate) fn chat_action_items(
        &self,
        message_id: &str,
        key: &str,
        context: &QuickAccessContext<'_>,
    ) -> Vec<QuickAccessMenuItem> {
        let platform = context.data.platform();
        let closed = key.starts_with("closed:");
        let label = if !message_id.is_empty() {
            "Open at Message"
        } else if closed {
            "Reopen Chat"
        } else {
            "Open Chat"
        };
        let can_open = self.open_chat_message(key, context).is_some();
        let mut menu = vec![action_item(
            ACTIVATE_ACTION_ID,
            label,
            if closed { "player-play" } else { "focus-2" },
            None,
            false,
            !can_open,
            platform,
        )];
        if closed && can_open {
            menu.push(action_item(
                "chat:keepOpen",
                "Reopen and Keep Search Open",
                "player-play",
                Some(format_hotkey_label("cmd+enter", platform)),
                false,
                false,
                platform,
            ));
        }
        menu.push(action_item(
            "chat:preview",
            if self.search.preview.on {
                "Hide Preview"
            } else {
                "Show Preview"
            },
            "eye",
            Some(format_hotkey_label("space", platform)),
            false,
            false,
            platform,
        ));
        if closed && self.can_delete(key, context) {
            menu.push(separator());
            menu.push(action_item(
                "remove",
                "Delete Chat",
                "trash",
                None,
                true,
                false,
                platform,
            ));
        }
        tidy(menu)
    }

    pub(crate) fn other_action_items(
        &self,
        found: &str,
        context: &QuickAccessContext<'_>,
    ) -> Vec<QuickAccessMenuItem> {
        let (label, icon) = match found.split_once(':').map_or("", |(kind, _)| kind) {
            "page" => ("Open Page", "file-type-html"),
            "inbox" => ("Open", "inbox"),
            "work" => ("Open Its Chat", "message"),
            "answered" => ("Open the Chat That Asked", "message"),
            "space" => ("Go to Space", "stack"),
            "bot" => ("Open GBot", "robot"),
            "automation" => ("Open Automation", "settings-automation"),
            "setting" => ("Open Settings", "settings"),
            _ => return Vec::new(),
        };
        vec![item(
            ACTIVATE_ACTION_ID,
            label,
            icon,
            context.data.platform(),
        )]
    }

    /// Enter on a project of another computer, which only the sidebar lists.
    pub(crate) fn activate_sidebar_project(
        &mut self,
        key: &str,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        let Some(project_id) = key
            .strip_prefix("project:")
            .filter(|id| project_machine(id).is_some())
        else {
            return;
        };
        effects.push(QuickAccessEffect::Post(
            json!({ "projectId": project_id, "type": "focusRecentProject" }),
        ));
        self.close(effects);
    }
}
