//! What waits while the page still shows the agents it knew last (still.rs `recall`), or the ones
//! the app knows by itself.
//!
//! gxserver saves an agent as a whole row, so a change of one field also sends the other ones.
//! Those come from the list as it was read on this visit, never from what was kept: until it is
//! there, nothing that saves a row runs. It usually is before anyone can click, so what waits is
//! dimmed only once the answer takes long or failed.

use super::super::super::fields::{LATE_AFTER, say_unread, unread_line};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::model::AgentButton;
use gpui::{Context, SharedString};
use std::collections::HashMap;
use std::time::Duration;

/// A read that failed runs again, as the page has no button for it.
const READ_AGAIN_AFTER: Duration = Duration::from_secs(5);

impl AgentsTab {
    /// The list was read on this visit, or it is the app's own (an older gxserver has no roster).
    pub(super) fn list_is_current(&self) -> bool {
        self.roster_fresh || (self.roster.is_none() && !self.roster_unread)
    }

    /// Why what saves a row is dimmed.
    pub(super) fn list_waits(&self) -> Option<SharedString> {
        (self.roster_late && !self.list_is_current()).then(|| {
            if self.roster_answered {
                ghostex_i18n::tr("Couldn't check").to_string().into()
            } else {
                ghostex_i18n::tr("Checking\u{2026}").to_string().into()
            }
        })
    }

    /// Why the list, or what its rows say about the programs, couldn't be read, in the room of the
    /// line under the page's title. The rows stay where they are.
    pub(super) fn say_what_is_unread(&self, p: &SettingsPalette, cx: &mut Context<Self>) {
        let list = (self.roster_error.as_ref()).filter(|_| !self.list_is_current());
        let programs = (self.cli.list_error.as_ref()).filter(|_| self.cli.list.is_empty());
        let (error, reading_again) = match (list, programs) {
            // It is read again by itself, which needs no word.
            (Some(error), _) => (error, false),
            (None, Some(error)) => (error, self.cli.list_reading),
            (None, None) => return,
        };
        let line = unread_line(
            p,
            "agents-unread",
            error,
            reading_again,
            |page: &mut Self, _window, cx| {
                if page.roster_error.is_some() {
                    page.roster_refresh(cx);
                }
                if page.cli.list_error.is_some() {
                    page.cli_list_refresh(cx);
                }
                cx.notify();
            },
            cx,
        );
        say_unread(line, cx);
    }

    /// Runs from every [`Self::recall`] of this computer's list until it was read or the page shows
    /// something else.
    pub(super) fn watch_kept_list(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut wait = LATE_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                let waits = this.update(cx, |page, cx| {
                    if !page.active || page.shown_machine.is_some() || page.list_is_current() {
                        return false;
                    }
                    if !page.roster_late {
                        page.roster_late = true;
                        cx.notify();
                    } else if !page.roster_reading {
                        page.roster_refresh(cx);
                    }
                    true
                });
                if !matches!(waits, Ok(true)) {
                    break;
                }
                wait = READ_AGAIN_AFTER;
            }
        })
        .detach();
    }

    /// The agent as it is now, for a change of one of its fields. A name or command typed a moment
    /// ago counts before the list has it.
    pub(super) fn row_to_save(&self, agent_id: &str, cx: &Context<Self>) -> Option<AgentButton> {
        if !self.list_is_current() {
            return None;
        }
        let mut agent = self
            .all_agents(cx)
            .into_iter()
            .find(|agent| agent.agent_id == agent_id)?;
        let typed = |field: &str| {
            self.inline_committed
                .get(&typed_text_id(field, agent_id))
                .cloned()
        };
        if let Some(name) = typed("name") {
            agent.name = name;
        }
        if let Some(command) = typed("command") {
            agent.command = Some(command);
        }
        Some(agent)
    }
}

/// The box an agent's `field` ("name" or "command") is typed in.
pub(super) fn typed_text_id(field: &str, agent_id: &str) -> SharedString {
    format!("agent-{field}-{agent_id}").into()
}

/// Takes out of `sent` what `roster` has by now: left in, it would be saved over a later change.
pub(super) fn forget_saved_texts(sent: &mut HashMap<SharedString, String>, roster: &[AgentButton]) {
    for agent in roster {
        for (field, saved) in [
            ("name", Some(agent.name.as_str())),
            ("command", agent.command.as_deref()),
        ] {
            let id = typed_text_id(field, &agent.agent_id);
            if sent.get(&id).map(String::as_str) == saved {
                sent.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::agents_from_hud;
    use super::{forget_saved_texts, typed_text_id};
    use std::collections::HashMap;

    #[test]
    fn a_typed_text_counts_only_until_the_list_has_it() {
        let list = |command: &str| {
            let agent =
                serde_json::json!({ "agentId": "codex", "name": "Codex", "command": command });
            agents_from_hud(Some(&serde_json::json!({ "agents": [agent] })))
        };
        let command = typed_text_id("command", "codex");
        let mut sent = HashMap::from([(command.clone(), "codex --fast".to_string())]);
        forget_saved_texts(&mut sent, &list("codex"));
        assert!(sent.contains_key(&command));
        forget_saved_texts(&mut sent, &list("codex --fast"));
        assert!(sent.is_empty());
    }
}
