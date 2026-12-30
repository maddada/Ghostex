//! What waits while the page still shows the agents it knew last (still.rs `recall`).
//!
//! gxserver saves an agent as a whole row, so a change of one field also sends the other ones.
//! Those come from the list as it was read on this visit, never from what was kept: until it is
//! there, nothing that saves a row runs. It usually is before anyone can click, so what waits is
//! dimmed only once the answer takes long or failed.

use super::AgentsTab;
use super::model::AgentButton;
use gpui::{Context, SharedString};
use std::time::Duration;

pub(super) const LATE_AFTER: Duration = Duration::from_millis(300);
/// A read that failed runs again, as the page has no button for it.
const READ_AGAIN_AFTER: Duration = Duration::from_secs(5);

impl AgentsTab {
    /// The list was read on this visit, or it is the app's own (an older gxserver has no roster).
    pub(super) fn list_is_current(&self) -> bool {
        self.roster_fresh || self.roster.is_none()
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
            let id = SharedString::from(format!("agent-{field}-{agent_id}"));
            self.inline_committed.get(&id).cloned()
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
