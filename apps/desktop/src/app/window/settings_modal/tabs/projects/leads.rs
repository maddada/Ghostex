//! "Enable leads for this project", under Power User Flags on a project's page
//! (CDXC:LeadLinks 2026-12-29 DECISION in server/src/agents/lead_links/project_switch.rs). The page
//! asks gxserver itself, never through a command of the app: agents can send those too.
use super::super::super::fields::{
    RowSpec, keep_answer, last_answer, settings_section, toggle_field_with,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::items::ProjectItem;
use super::{PAGE, ProjectsTab};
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
    /// The projects with the switch on, at first as an earlier visit read them; `None` until read,
    /// and then the switch is a skeleton.
    on: Option<HashSet<String>>,
    /// Why they couldn't be read, until a read answers.
    failed: Option<String>,
    /// They weren't known when what is on screen was opened (the list, or a project).
    pub(super) came_late: bool,
    /// The newest click: an answer to an older one doesn't move the switch.
    click: u64,
}

impl ProjectLeads {
    /// What an earlier visit read, until this one's read answers.
    pub(super) fn last_known() -> Self {
        let on: Option<HashSet<String>> = last_answer(PAGE, None, "leads");
        Self {
            came_late: on.is_none(),
            on,
            ..Default::default()
        }
    }

    pub(super) fn unread(&self) -> bool {
        self.on.is_none()
    }

    /// Why nothing is known.
    pub(super) fn failed(&self) -> Option<String> {
        self.failed.clone().filter(|_| self.on.is_none())
    }

    pub(super) fn reads_again(&self) -> bool {
        self.failed.is_some() && self.requested
    }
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
        if !self.leads.requested && self.leads.failed.is_none() {
            self.read_leads(cx);
        }
    }

    /// Reads them again when nothing is known because the last read failed.
    pub(super) fn read_leads_again(&mut self, cx: &mut Context<Self>) {
        if !self.leads.requested && self.leads.failed().is_some() {
            self.read_leads(cx);
        }
    }

    fn read_leads(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        self.leads.requested = true;
        let click = self.leads.click;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "list" }),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    if tab.leads.click != click {
                        // A switch was pressed since: its own answer says how things are.
                        return;
                    }
                    let on = result.and_then(|answer| {
                        project_ids(&answer)
                            .ok_or_else(|| ghostex_i18n::tr("gxserver did not answer.").to_string())
                    });
                    match on {
                        Ok(on) => {
                            keep_answer(PAGE, None, "leads", on.clone());
                            tab.leads.on = Some(on);
                            tab.leads.failed = None;
                        }
                        Err(error) => {
                            tab.leads.failed = Some(error);
                            // Not asked again by itself: Try again does.
                            tab.leads.requested = false;
                        }
                    }
                    cx.notify();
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
                                keep_answer(PAGE, None, "leads", projects.clone());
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
        // Without a server no answer comes.
        let coming = self.leads.on.is_none();
        if worktree || (coming && !self.store.read(cx).request().gxserver_rpc_available) {
            return None;
        }
        let project_id = project.project_id.clone();
        Some(toggle_field_with(
            p,
            ROW,
            RowSpec::new(LABEL)
                .description("Any chat in this project and its worktrees may start leads, without you asking for it in each chat. A lead works with you and starts other chats that report back to it.")
                .subtitle("Off at first, because leads use far more tokens than coordinators.")
                .coming(coming),
            self.leads_on(&project.project_id),
            None,
            move |tab: &mut Self, next, _window, cx| {
                tab.set_leads(project_id.clone(), next, cx);
            },
            cx,
        ))
    }

    /// The Power User Flags of `project`'s page. They stand at its very end, also below what every
    /// project shares; a switch is a skeleton until its answer comes (CDXC:Settings 2026-12-30 in
    /// fields/steady.rs).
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

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::{AppContext as _, Entity, TestAppContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn open(
        store: &Entity<super::super::super::super::store::SettingsStore>,
        cx: &mut TestAppContext,
    ) -> Entity<ProjectsTab> {
        let page = cx.update(|cx| cx.new(|cx| ProjectsTab::new(store.clone(), cx)));
        page.update(cx, |page, cx| page.ensure_project_leads(cx));
        page
    }

    fn answer(host: &Rc<RefCell<Host>>, projects: &[&str], cx: &mut TestAppContext) {
        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, ENDPOINT);
        cx.update(|cx| reply(Ok(json!({ "projectIds": projects })), cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn the_page_opens_again_with_what_it_knew_and_reads_anew(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let first = open(&store, cx);
        assert!(first.read_with(cx, |page, _| page.leads.unread() && page.leads.came_late));
        answer(&host, &["P1"], cx);

        let again = open(&store, cx);
        assert!(again.read_with(cx, |page, _| page.leads_on("P1") && !page.leads.came_late));
        answer(&host, &["P2"], cx);
        assert!(again.read_with(cx, |page, _| !page.leads_on("P1") && page.leads_on("P2")));
    }

    #[gpui::test]
    fn a_failed_read_waits_for_try_again(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        let (_, reply) = host.borrow_mut().asked.remove(0);
        cx.update(|cx| reply(Err("no answer".to_string()), cx));
        cx.run_until_parked();
        let failed = |cx: &mut TestAppContext| page.read_with(cx, |page, _| page.leads.failed());
        assert_eq!(failed(cx).as_deref(), Some("no answer"));
        page.update(cx, |page, cx| page.ensure_project_leads(cx));
        assert!(host.borrow().asked.is_empty(), "drawing doesn't ask again");

        page.update(cx, |page, cx| page.read_leads_again(cx));
        assert!(page.read_with(cx, |page, _| page.leads.reads_again()));
        answer(&host, &["P1"], cx);
        assert_eq!(failed(cx), None);
        assert!(page.read_with(cx, |page, _| page.leads_on("P1")));
    }

    #[gpui::test]
    fn an_answer_from_before_a_click_does_not_move_the_switch(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        // Held until its answer came: a page that is gone keeps nothing for the next one.
        let _first = open(&store, cx);
        answer(&host, &[], cx);
        let page = open(&store, cx);
        page.update(cx, |page, cx| page.set_leads("P1".to_string(), true, cx));
        answer(&host, &[], cx);
        assert!(page.read_with(cx, |page, _| page.leads_on("P1")));
        answer(&host, &["P1"], cx);
        assert!(page.read_with(cx, |page, _| page.leads_on("P1")));
    }
}
