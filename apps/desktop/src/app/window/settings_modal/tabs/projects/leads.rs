//! "Enable leads for this project", under Power User Flags on a project's page
//! (CDXC:LeadLinks 2026-12-29 DECISION in server/src/agents/lead_links/project_switch.rs). The page
//! asks gxserver itself, never through a command of the app: agents can send those too.
use super::super::super::fields::{RowSpec, settings_section, toggle_field_with};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::ProjectsTab;
use super::items::ProjectItem;
use gpui::{AnyElement, Context};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

const ENDPOINT: &str = "/api/projectLeads";
const RPC_TIMEOUT: Duration = Duration::from_secs(15);
/// Its catalog section and row (packages/settings-catalog/src/pages/projects.rs).
pub(super) const SECTION: &str = "projectPowerUserFlags";
pub(super) const ROW: &str = "projectLeads";
const LABEL: &str = "Enable leads for this project";

#[derive(Default)]
pub(super) struct ProjectLeads {
    requested: bool,
    /// The projects with the switch on; `None` until read, and then there is no row.
    on: Option<HashSet<String>>,
    /// The newest click: an answer to an older one doesn't move the switch.
    click: u64,
}

fn project_ids(answer: &Value) -> Option<HashSet<String>> {
    Some(
        answer
            .get("projectIds")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

impl ProjectsTab {
    /// Reads which projects have the switch on, once per page.
    pub(super) fn ensure_project_leads(&mut self, cx: &mut Context<Self>) {
        if self.leads.requested || !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        self.leads.requested = true;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "list" }),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    if tab.leads.on.is_none() {
                        tab.leads.on = result.ok().as_ref().and_then(project_ids);
                        // Unread: the page asks again the next time it is drawn.
                        tab.leads.requested = tab.leads.on.is_some();
                        if tab.leads.requested {
                            cx.notify();
                        }
                    }
                });
            },
            cx,
        );
    }

    pub(super) fn leads_on(&self, project_id: &str) -> bool {
        self.leads
            .on
            .as_ref()
            .is_some_and(|on| on.contains(project_id))
    }

    fn show_leads(&mut self, project_id: &str, on: bool) {
        if let Some(projects) = &mut self.leads.on {
            if on {
                projects.insert(project_id.to_string());
            } else {
                projects.remove(project_id);
            }
        }
    }

    pub(super) fn set_leads(&mut self, project_id: String, on: bool, cx: &mut Context<Self>) {
        self.show_leads(&project_id, on);
        self.leads.click += 1;
        let click = self.leads.click;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "set", "projectId": project_id, "on": on }),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    match result {
                        Ok(answer) if tab.leads.click == click => {
                            if let Some(projects) = project_ids(&answer) {
                                tab.leads.on = Some(projects);
                            }
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tab.show_leads(&project_id, !on);
                            tab.toast_error(
                                &ghostex_i18n::tr_args(
                                    "Couldn't save {setting}",
                                    &[("setting", ghostex_i18n::tr(LABEL))],
                                ),
                                &error,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The row on `project`'s page. None on a worktree's: it follows its project.
    pub(super) fn leads_row(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        worktree: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if worktree || self.leads.on.is_none() {
            return None;
        }
        let project_id = project.project_id.clone();
        Some(toggle_field_with(
            p,
            ROW,
            RowSpec::new(LABEL)
                .description("Any chat in this project and its worktrees may start leads, without you asking for it in each chat. A lead works with you and starts other chats that report back to it.")
                .hint("Off at first, because leads use far more tokens than coordinators."),
            self.leads_on(&project.project_id),
            None,
            move |tab: &mut Self, next, _window, cx| {
                tab.set_leads(project_id.clone(), next, cx);
            },
            cx,
        ))
    }

    /// The Power User Flags of `project`'s page.
    pub(super) fn flag_blocks(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        worktree: bool,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let rows = self
            .leads_row(p, project, worktree, cx)
            .into_iter()
            .collect();
        settings_section(p, "", None, None, rows)
            .map(|section| PageBlock::section(SECTION, section))
            .into_iter()
            .collect()
    }
}
