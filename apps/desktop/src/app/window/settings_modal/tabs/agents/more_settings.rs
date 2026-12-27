//! The More settings fold of an agent's open row (panel.rs): what shows in front of it and what
//! waits in it.
//!
//! CDXC:Settings 2026-12-27 DECISION:
//! User: "i wanna simplify ghostex a lot", and picked "Short agent settings: Permission and model in front, everything else in a fold", under "Nothing is deleted: the rest is one click or a search away." So the open row of an agent that is on shows Permission mode and Default model (its effort is in the same picker), then one closed More settings fold with the rest of its groups. An agent with neither (any ACP agent, or a plain command whose permission mode Ghostex can't set) shows Name, Works like and Command there instead, so its panel never opens on a lone fold. What needs the user stays outside the fold: the row's own header names the problem with its button, and the CLI group comes first while the CLI is missing or its last install failed. A search that finds a folded row holds the fold open. This changes only where the rows sit, not the 2026-11-14 decision about an agent that is off (`off_note` in panel.rs).
use super::super::super::fields::{FoldFrame, FoldRow, settings_fold_row};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::model::HookStatusItem;
use super::panel::{group_title, panel_child};
use gpui::{AnyElement, Context, SharedString};

/// The search rows of the agent list that an open row shows in front of the fold, or that are not
/// in a row's panel at all.
const IN_FRONT: &[&str] = &[
    "agentSwitches",
    "addCustomAgent",
    "agentDefaultModels",
    "agentDefaultEfforts",
];

/// What an agent that is on shows in front of More settings, and what starts the fold: `start` is
/// Name, Works like and Command, `rest` the other rows and groups.
pub(super) fn arrange_groups(
    p: &SettingsPalette,
    front: Vec<AnyElement>,
    start: Vec<AnyElement>,
    rest: Vec<AnyElement>,
) -> (Vec<AnyElement>, Vec<AnyElement>) {
    if front.is_empty() {
        return (start, rest);
    }
    let mut folded = vec![group_title(p, "Start")];
    folded.extend(start);
    folded.extend(rest);
    (front, folded)
}

impl AgentsTab {
    /// A search found a row that sits in More settings, so every open row's fold is held open.
    fn search_opens_more_settings(&self, cx: &Context<Self>) -> bool {
        let search = self
            .store
            .read(cx)
            .tab_search(super::SettingsTabId::Agents)
            .section("agentList");
        search.is_searching
            && search
                .visible_keys
                .iter()
                .any(|key| !IN_FRONT.contains(&key.as_ref()))
    }

    fn more_settings_open(&self, agent_id: &str, cx: &Context<Self>) -> bool {
        self.more_open.iter().any(|open| open == agent_id) || self.search_opens_more_settings(cx)
    }

    /// The CLI group belongs in front: the CLI is missing, or its last install or update failed
    /// while the fold is closed (one that fails in the open fold stays where the user started it).
    pub(super) fn cli_group_in_front(
        &self,
        agent_id: &str,
        cli_agent: &str,
        hook_status: Option<&HookStatusItem>,
        cx: &Context<Self>,
    ) -> bool {
        self.cli_missing(cli_agent, hook_status.map(|status| status.status.as_str()))
            || (!self.more_settings_open(agent_id, cx) && self.cli_job_failed(cli_agent))
    }

    /// The panel's rows: `front`, the fold, and `folded` under it while it is open.
    pub(super) fn with_more_settings(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        front: Vec<AnyElement>,
        folded: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let open = self.more_settings_open(agent_id, cx);
        let held_open = self
            .search_opens_more_settings(cx)
            .then_some("Stays open while your search matches something in it.");
        let id = agent_id.to_string();
        let fold = settings_fold_row(
            p,
            FoldRow {
                id: SharedString::from(format!("agent-more-settings-{agent_id}")),
                label: "More settings".into(),
                open,
                frame: FoldFrame::SectionRow,
                trailing: None,
                held_open,
            },
            move |page: &mut Self, _window, cx| {
                if let Some(position) = page.more_open.iter().position(|open| *open == id) {
                    page.more_open.remove(position);
                } else {
                    page.more_open.push(id.clone());
                }
                cx.notify();
            },
            cx,
        );
        let mut rows = front;
        rows.push(panel_child(fold));
        if open {
            rows.extend(folded);
        }
        rows
    }
}
