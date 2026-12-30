//! Undo for Settings > Agents > Delete agent.
//!
//! CDXC:AgentLauncher 2026-12-29 DECISION:
//! User, on the Settings pages: Delete agent goes at once and gets a notice with Undo. The page
//! sends the writes that make the agent what it was (its row, off if it was off) with the delete,
//! and the agents' order then. Undo runs them one after the other and puts the agent back beside
//! its neighbour in the order there is now, so what was dragged meanwhile stays.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_gxserver_rpc_result;
use crate::app::helpers::sidebar::metadata_apply::gpui_apply_sidebar_agent_metadata_write;
use crate::app::helpers::sidebar::metadata_write_builders::gpui_sidebar_agent_metadata_write_from_command;
use crate::app::helpers::sidebar::sidebar_defaults_types::{
    GpuiSidebarAgentMetadataWrite, GpuiSidebarMetadataWriteKind,
};

thread_local! {
    /// The order each delete since the start knew ([`DeletedAgent::order`]).
    static ORDERS: RefCell<Vec<Vec<String>>> = RefCell::default();
}

/// An agent that is being deleted, and what brings it back.
#[derive(Clone)]
pub(super) struct DeletedAgent {
    agent_id: String,
    name: String,
    writes: Vec<GpuiSidebarAgentMetadataWrite>,
    /// Every agent's id in the order they had when it was deleted.
    order: Vec<String>,
}

impl DeletedAgent {
    /// `None` for any other command, and for a delete that came without its way back.
    pub(super) fn from_command(command: &Map<String, Value>) -> Option<Self> {
        if command.get("type")?.as_str()? != "deleteSidebarAgent" {
            return None;
        }
        let writes = command
            .get("restore")?
            .as_array()?
            .iter()
            .map(|write| gpui_sidebar_agent_metadata_write_from_command(write.as_object()?).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            agent_id: command.get("agentId")?.as_str()?.to_string(),
            name: command.get("name")?.as_str()?.to_string(),
            writes,
            order: ids(command.get("order")?, |id| id.as_str()),
        })
    }

    /// Saves the agent again, then gives it its place.
    fn bring_back(self, active_project_id: Option<String>) -> Result<(), String> {
        for write in self.writes {
            gpui_apply_sidebar_agent_metadata_write(write, active_project_id.clone())?;
        }
        // An older gxserver doesn't say the whole order.
        if !self.order.contains(&self.agent_id) {
            return Ok(());
        }
        let hud = gpui_gxserver_rpc_result(
            "/api/readSidebarHud",
            &json!({ "includeAgentRoster": true }),
            Duration::from_secs(10),
        )?;
        let now = ids(&hud["agentRoster"], |agent| agent["agentId"].as_str());
        let write = GpuiSidebarAgentMetadataWrite::SyncOrder {
            agent_ids: put_back(now, &self.agent_id, &self.order),
            request_id: String::new(),
        };
        gpui_apply_sidebar_agent_metadata_write(write, active_project_id).map(drop)
    }
}

fn ids(list: &Value, id: impl Fn(&Value) -> Option<&str>) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|item| id(item).map(str::to_string))
        .collect()
}

/// `order` with the agents that were deleted already when it was read, each where it stood: two
/// that stood together are neighbours still, whichever comes back first. The newest order counts.
fn with_the_deleted(mut order: Vec<String>, others: &[Vec<String>]) -> Vec<String> {
    for other in others.iter().rev() {
        for id in other {
            if !order.contains(id) {
                order = put_back(order, id, other);
            }
        }
    }
    order
}

/// `now` with `agent` right after the one that stood before it in `former`: the nearest that is
/// still there, or else on top.
fn put_back(mut now: Vec<String>, agent: &str, former: &[String]) -> Vec<String> {
    now.retain(|id| id != agent);
    let place = former
        .iter()
        .take_while(|id| *id != agent)
        .filter_map(|id| now.iter().position(|other| other == id))
        .last()
        .map_or(0, |before| before + 1);
    now.insert(place, agent.to_string());
    now
}

impl GhostexGpuiApp {
    /// The agent is gone: its row goes too, and the notice offers it back.
    pub(super) fn agent_was_deleted(&mut self, agent: DeletedAgent, cx: &mut gpui::Context<Self>) {
        self.agent_list_changed(cx);
        ORDERS.with_borrow_mut(|orders| orders.push(agent.order.clone()));
        let title = ghostex_i18n::tr_args("{name} deleted", &[("name", &agent.name)]);
        let app = cx.weak_entity();
        // Raised here, not by the page's `toast_with_undo`: the delete is known to have worked.
        // Each has its own, so two deleted right after each other can both come back.
        self.show_settings_undo(
            &format!("agent-deleted-{}", agent.agent_id),
            "success",
            title,
            String::new(),
            Some(Rc::new(move |cx| {
                let agent = agent.clone();
                let _ = app.update(cx, |app, cx| app.bring_agent_back(agent, cx));
            })),
            cx,
        );
    }

    fn bring_agent_back(&mut self, mut agent: DeletedAgent, cx: &mut gpui::Context<Self>) {
        // An older gxserver doesn't say the whole order (`bring_back`).
        if agent.order.contains(&agent.agent_id) {
            agent.order = ORDERS.with_borrow(|orders| with_the_deleted(agent.order, orders));
        }
        let active_project_id = self.gpui_app_modal_active_project_id();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { agent.bring_back(active_project_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.finish_gpui_sidebar_metadata_write(
                    GpuiSidebarMetadataWriteKind::Agents,
                    result.map(|()| None),
                    None,
                    cx,
                );
                this.agent_list_changed(cx);
            });
        })
        .detach();
    }

    /// Settings > Agents reads its list again. It follows the agents that are on by itself; one
    /// that is off comes and goes without a trace there.
    fn agent_list_changed(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_open_gpui_app_modal_message(json!({ "type": "agentRosterChanged" }), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{put_back, with_the_deleted};

    #[test]
    fn a_deleted_agent_comes_back_beside_its_neighbour_and_leaves_the_rest_as_it_is_now() {
        let order = |ids: &str| -> Vec<String> { ids.chars().map(String::from).collect() };
        let back = |now: &str, former: &str| put_back(order(now), "x", &order(former)).concat();
        // Saved again it stands last.
        assert_eq!(back("abcdx", "axbcd"), "axbcd");
        // The others were dragged meanwhile.
        assert_eq!(back("dcbax", "axbcd"), "dcbax");
        assert_eq!(back("cabdx", "abxcd"), "cabxd");
        // Its neighbour is gone too, or it was the first.
        assert_eq!(back("acdx", "abxcd"), "axcd");
        assert_eq!(back("abcx", "xabc"), "xabc");
        assert_eq!(back("cdx", "abxcd"), "xcd");
    }

    #[test]
    fn two_deleted_neighbours_stand_as_before_whichever_comes_back_first() {
        let order = |ids: &str| -> Vec<String> { ids.chars().map(String::from).collect() };
        // "r" and "n" stood together: the second delete no longer knew the first agent.
        for (r, n) in [("crnx", "cnx"), ("crx", "crnx")] {
            let known = [order(r), order(n)];
            for first in ["r", "n"] {
                let mut now = order("cx");
                for id in [first, if first == "r" { "n" } else { "r" }] {
                    let own = if id == "r" { r } else { n };
                    now = put_back(now, id, &with_the_deleted(order(own), &known));
                }
                assert_eq!(now.concat(), "crnx", "{r} {n}, {first} first");
            }
        }
    }
}
