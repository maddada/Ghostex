//! Where the Agents card's rows come from: gxserver's `agentRoster` (every agent, on and off,
//! with when it was last used), the switches flipped here that have not come back yet, the
//! dragged order, and the split between the list and Add an agent.
use super::super::super::fields::keep_answer;
use super::super::super::store::store_gxserver_rpc;
use super::AgentsTab;
use super::model::{
    AgentButton, agents_from_hud, merge_ids, reconcile_draft_ids, roster_from_hud_answer,
};
use super::row_controls::permission_mode;
use super::still::{self, KnownRoster};
use gpui::Context;
use serde_json::{Value, json};
use std::time::Duration;

const ROSTER_TIMEOUT: Duration = Duration::from_secs(15);
/// How long after a switch write the roster is re-read to settle it.
const SETTLE_AFTER: Duration = Duration::from_millis(2500);

/// `all` with the places of `shown` taken by `order`, which holds the same ids.
fn refill(all: Vec<String>, shown: &[String], order: Vec<String>) -> Vec<String> {
    let mut order = order.into_iter();
    all.into_iter()
        .map(|id| {
            if shown.contains(&id) {
                order.next().unwrap_or(id)
            } else {
                id
            }
        })
        .collect()
}

impl AgentsTab {
    /// Reads `readSidebarHud { includeAgentRoster }`. An older gxserver answers without the
    /// roster, and the page keeps showing `hud.agents` (every row on, nothing under Add an agent).
    pub(super) fn roster_refresh(&mut self, cx: &mut Context<Self>) {
        self.roster_refresh_with(Vec::new(), cx);
    }

    /// `settle`: the agents of a write that had time to land; their switches and What it may do
    /// show what gxserver stored afterwards (a write that failed snaps back).
    fn roster_refresh_with(&mut self, settle: Vec<String>, cx: &mut Context<Self>) {
        if !self.active || !self.cli_connected(cx) {
            return;
        }
        self.roster_seq += 1;
        let seq = self.roster_seq;
        self.roster_reading = true;
        let hud = self.hud_agents_signature(cx);
        self.roster_hud_signature = Some(hud.clone());
        let weak = cx.entity().downgrade();
        let store = self.store.clone();
        store_gxserver_rpc(
            &store,
            "/api/readSidebarHud",
            json!({ "includeAgentRoster": true }),
            ROSTER_TIMEOUT,
            move |result, cx| {
                let _ = weak.update(cx, |page, cx| {
                    if page.roster_seq != seq {
                        return;
                    }
                    page.roster_reading = false;
                    let read = result.is_ok();
                    if !page.roster_answered {
                        page.roster_answered = true;
                        cx.notify();
                    }
                    if let Ok(answer) = result
                        && let Some(roster) = roster_from_hud_answer(&answer)
                    {
                        for agent_id in &settle {
                            page.pending_enabled.remove(agent_id);
                            page.pending_modes.remove(agent_id);
                        }
                        page.pending_modes.retain(|agent_id, mode| {
                            roster
                                .iter()
                                .find(|agent| &agent.agent_id == agent_id)
                                .is_some_and(|agent| permission_mode(agent) != mode)
                        });
                        page.pending_enabled.retain(|agent_id, enabled| {
                            roster
                                .iter()
                                .find(|agent| &agent.agent_id == agent_id)
                                .is_some_and(|agent| agent.enabled != *enabled)
                        });
                        page.roster = Some(roster);
                        page.roster_fresh = true;
                        if let Some(pins) = answer
                            .get("agentModelPins")
                            .and_then(Value::as_object)
                        {
                            page.agent_model_pins = pins
                                .iter()
                                .filter_map(|(family, pin)| {
                                    let model = pin.get("model").and_then(Value::as_str)?;
                                    (!ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(
                                        model,
                                    ))
                                    .then(|| (family.clone(), model.to_string()))
                                })
                                .collect();
                        }
                        let known = KnownRoster {
                            hud,
                            agents: page.roster.clone().unwrap_or_default(),
                            pins: page.agent_model_pins.clone(),
                        };
                        keep_answer(still::PAGE, None, still::ROSTER, known);
                        cx.notify();
                    } else if read {
                        // An older gxserver has no roster: the page falls back to `hud.agents`.
                        page.roster = None;
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    pub(super) fn hud_agents_signature(&self, cx: &Context<Self>) -> String {
        self.store
            .read(cx)
            .hud()
            .and_then(|hud| hud.get("agents"))
            .map(Value::to_string)
            .unwrap_or_default()
    }

    /// Any agent write (here, in the launcher or on another client) changes `hud.agents`, so the
    /// roster is re-read whenever that changes.
    pub(super) fn roster_follow_hud(&mut self, cx: &mut Context<Self>) {
        if !self.active || self.roster_hud_signature.is_none() {
            return;
        }
        if self.roster_hud_signature.as_deref() != Some(self.hud_agents_signature(cx).as_str()) {
            self.roster_refresh(cx);
        }
    }

    /// Settings > General shows agents that run in a terminal (Daily).
    pub(super) fn terminal_agents_shown(&self, cx: &Context<Self>) -> bool {
        use ghostex_settings_catalog::agents_in_terminal;
        agents_in_terminal::answer(Some(&self.store.read(cx).string(agents_in_terminal::KEY)))
            .shows_agents_in_terminal()
    }

    /// Every agent in the shared order, with what was just changed here applied.
    pub(super) fn all_agents(&self, cx: &Context<Self>) -> Vec<AgentButton> {
        let mut agents = match &self.roster {
            Some(roster) => roster.clone(),
            None => agents_from_hud(self.store.read(cx).hud()),
        };
        // Agents that only run in a terminal have no row while those are hidden (CDXC:Experience
        // 2026-12-27 in packages/settings-catalog/src/agents_in_terminal.rs). The user's own stay:
        // one made of a plain command would vanish the moment it is added, so its row says why no
        // chat offers it (roster.rs `row_note`).
        if !self.terminal_agents_shown(cx) {
            agents.retain(|agent| !agent.terminal_only || !agent.is_default);
        }
        for agent in &mut agents {
            if let Some(enabled) = self.pending_enabled.get(&agent.agent_id) {
                agent.enabled = *enabled;
            }
            if let Some(mode) = self.pending_modes.get(&agent.agent_id) {
                agent.accept_all_mode = Some(mode.clone());
            }
        }
        agents
    }

    /// The rows of the list (on, used before, or custom) in display order, reconciling a dragged
    /// order with the synced roster first (`reconcileDraftIds` on every roster change).
    pub(super) fn ordered_agents(&mut self, cx: &Context<Self>) -> Vec<AgentButton> {
        let agents: Vec<AgentButton> = self
            .all_agents(cx)
            .into_iter()
            .filter(AgentButton::listed)
            .collect();
        let synced: Vec<String> = agents.iter().map(|agent| agent.agent_id.clone()).collect();
        if synced != self.synced_agent_ids {
            self.draft_agent_ids = reconcile_draft_ids(self.draft_agent_ids.as_deref(), &synced);
            self.synced_agent_ids = synced.clone();
        }
        let order = match &self.draft_agent_ids {
            Some(draft) => merge_ids(draft, &synced),
            None => synced,
        };
        order
            .iter()
            .filter_map(|id| agents.iter().find(|agent| &agent.agent_id == id).cloned())
            .collect()
    }

    /// The tiles of Add an agent: built-in agents that are off and were never used, the ones whose
    /// CLI was already known to be on this computer first (still.rs: they don't change places in
    /// sight).
    pub(super) fn unlisted_agents(&mut self, cx: &Context<Self>) -> Vec<AgentButton> {
        let mut agents: Vec<AgentButton> = self
            .all_agents(cx)
            .into_iter()
            .filter(|agent| !agent.listed())
            .collect();
        agents.sort_by_key(|agent| !self.cli_found(&self.cli_agent_id(agent)));
        self.hold_order(&mut agents, |agent| &agent.agent_id);
        agents
    }

    /// The CLI an agent runs: a custom agent that works like a built-in runs that built-in's CLI.
    pub(super) fn cli_agent_id(&self, agent: &AgentButton) -> String {
        super::model::default_agent_by_icon(agent.icon.as_deref())
            .map(|default| super::model::cli_agent_of(&default.agent_id).to_string())
            .unwrap_or_else(|| agent.agent_id.clone())
    }

    /// The CLI check found the agent's executable on this computer.
    pub(super) fn cli_found(&self, cli_agent: &str) -> bool {
        self.cli
            .list
            .get(cli_agent)
            .is_some_and(|state| state.executable_path.is_some())
    }

    /// A drop in the list. `from` and `to` count the rows the list shows; an agent under Needs you
    /// is not one of them and keeps its place in the order.
    pub(super) fn move_agent(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if !self.list_is_current() {
            return;
        }
        let ids = |agents: Vec<AgentButton>| -> Vec<String> {
            agents.into_iter().map(|agent| agent.agent_id).collect()
        };
        let all = ids(self.ordered_agents(cx));
        let shown = ids(self.listed_agents(cx));
        let moved = super::super::super::fields::move_index(&shown, from, to);
        let next = refill(all, &shown, moved);
        self.draft_agent_ids = Some(next.clone());
        self.post(
            json!({ "agentIds": next, "requestId": super::model::reorder_request_id(), "type": "syncSidebarAgentOrder" }),
            cx,
        );
        cx.notify();
    }

    /// Every agent's id in the order the user sees now: a drop counts before the list is read
    /// again, and the agents the list leaves out keep their places.
    pub(super) fn order_now(&mut self, cx: &Context<Self>) -> Vec<String> {
        let ids = |agents: &[AgentButton]| -> Vec<String> {
            agents.iter().map(|agent| agent.agent_id.clone()).collect()
        };
        let all = ids(self.roster.as_deref().unwrap_or_default());
        let order: Vec<String> = ids(&self.ordered_agents(cx))
            .into_iter()
            .filter(|id| all.contains(id))
            .collect();
        refill(all, &order.clone(), order)
    }

    /// Turns agents on or off through gxserver (`setSidebarAgentsEnabled`): the row keeps its
    /// settings and its slot in the order.
    pub(super) fn set_agents_enabled(
        &mut self,
        agent_ids: Vec<String>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if agent_ids.is_empty() {
            return;
        }
        for agent_id in &agent_ids {
            self.pending_enabled.insert(agent_id.clone(), enabled);
            if !enabled {
                self.turn_on.remove(agent_id);
            }
        }
        self.post(
            json!({ "agentIds": agent_ids.clone(), "enabled": enabled, "type": "setSidebarAgentsEnabled" }),
            cx,
        );
        self.settle_after_write(agent_ids, cx);
        cx.notify();
    }

    /// Reads the roster again once a write for `agent_ids` had time to land.
    pub(super) fn settle_after_write(&self, agent_ids: Vec<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE_AFTER).await;
            let _ = this.update(cx, |page, cx| page.roster_refresh_with(agent_ids, cx));
        })
        .detach();
    }
}
