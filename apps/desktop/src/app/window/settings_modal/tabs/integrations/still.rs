//! What the page draws before its answers (fields/steady.rs): a likely status, which only gives the
//! skeletons their size, and as many rows as each list of this computer had the last time.
use super::skill_agents::{AGENT_LINE, agent_lines, skill_agents};
use super::*;

/// Lists of this computer (`SettingsStore::skeleton_rows`): the agents under its skills, its Tools,
/// and a tool's own rows: one when it is installed, two with the install command under it, none
/// where it can't run.
const SKILL_AGENTS: &str = "integrations/skillAgents";
const TOOLS: &str = "integrations/tools";
const FAST_COMPUTER_USE: &str = "integrations/fastComputerUse";
const SPACEO: &str = "integrations/spaceo";
/// Whether the notice about Windows' links stood above the page.
pub(super) const LINK_NOTICE: &str = "integrations/linkNotice";

/// How many tools a computer like most lists.
const LIKELY_TOOLS: usize = 8;
/// As long as an install command that fills its box.
const LIKELY_COMMAND: &str = "curl -fsSL https://example.com/scripts/install.sh | bash -s -- --yes";

/// A row's controls, or skeletons as large as they are while they are still to come.
pub(super) fn controls_to_come(
    p: &SettingsPalette,
    coming: bool,
    controls: Vec<AnyElement>,
) -> Vec<AnyElement> {
    if !coming {
        return controls;
    }
    controls
        .into_iter()
        .map(|control| skeleton(p, control).flex_shrink_0().into_any_element())
        .collect()
}

impl IntegrationsTab {
    /// The app's status as it likely is.
    pub(super) fn likely_status(&self, cx: &App) -> Value {
        let store = self.store.read(cx);
        let installed = |list: &str| store.skeleton_rows(list, 1) < 2;
        let mut status = json!({
            "installed": true,
            "cuaDriverInstalled": installed(FAST_COMPUTER_USE),
            "cuaDriverManagedUpdatesSupported": cfg!(target_os = "macos"),
            "cuaDriverInstallCommand": LIKELY_COMMAND,
            "spaceoSupported": store.skeleton_rows(SPACEO, 1) > 0,
            "spaceoInstalled": installed(SPACEO),
            "spaceoInstallCommand": LIKELY_COMMAND,
        });
        if store.skeleton_rows(SKILL_AGENTS, 1) > 0 {
            for key in (visible_skills().iter()).filter_map(|skill| skill_status_key(&skill.id)) {
                status[key] = json!(true);
            }
        }
        status
    }

    /// Whether the shown computer's skills, and which agents have them, are still to come.
    pub(super) fn skills_coming(&self) -> bool {
        self.remote.status.is_none() || (self.coming && self.shown_machine.is_none())
    }

    /// Keeps how long this computer's lists are, for the next visit's skeletons.
    pub(super) fn remember_lists(&self, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() {
            return;
        }
        let mut lists = Vec::new();
        let status = self.store.read(cx).host_payload("ghostexCliStatus");
        let answer = self.remote.status.as_ref();
        if status.is_some() {
            let rows = |installed: &str, command: &str| {
                let command =
                    flag(status, installed) != Some(true) && text(status, command).is_some();
                1 + usize::from(command)
            };
            let spaceo = if flag(status, "spaceoSupported") == Some(false) {
                0
            } else {
                rows("spaceoInstalled", "spaceoInstallCommand")
            };
            lists.push((SPACEO, spaceo));
            lists.push((
                FAST_COMPUTER_USE,
                rows("cuaDriverInstalled", "cuaDriverInstallCommand"),
            ));
            if answer.is_some() {
                let agents = visible_skills()
                    .iter()
                    .filter(|skill| skill_installed(&skill.id, status))
                    .map(|skill| skill_agents(answer, &skill.skill_name).len())
                    .sum();
                lists.push((SKILL_AGENTS, agents));
            }
        }
        if let Some(can_link) = self.remote.can_create_symlinks()
            && cfg!(target_os = "windows")
        {
            lists.push((LINK_NOTICE, usize::from(!can_link)));
        }
        self.keep_lists(lists, cx);
    }

    /// The same for its Tools.
    pub(super) fn remember_tools(&self, rows: usize, cx: &mut Context<Self>) {
        if self.shown_machine.is_none() {
            self.keep_lists(vec![(TOOLS, rows)], cx);
        }
    }

    pub(super) fn keep_lists(&self, lists: Vec<(&'static str, usize)>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            for (list, rows) in lists {
                store.remember_rows(list, rows, cx);
            }
        });
    }

    pub(super) fn tools_to_come(&self, cx: &App) -> usize {
        if self.shown_machine.is_some() {
            return LIKELY_TOOLS;
        }
        self.store.read(cx).skeleton_rows(TOOLS, LIKELY_TOOLS)
    }

    /// The agents under a skill, while they are still to come.
    pub(super) fn agent_lines_to_come(&self, p: &SettingsPalette, cx: &App) -> Option<AnyElement> {
        // Without the background service nothing will say it.
        if self.shown_machine.is_none() && !self.managed_connected(cx) {
            return None;
        }
        let store = self.store.read(cx);
        let agents = agents_from_hud(store.hud()).len().max(1);
        let lines: Vec<AnyElement> = (0..store.skeleton_rows(SKILL_AGENTS, agents))
            .map(|index| {
                h_flex()
                    .w_full()
                    .h(px(AGENT_LINE))
                    .gap(px(8.0))
                    .items_center()
                    .child(skeleton(p, div().size(px(14.0))).flex_shrink_0())
                    .child(waiting_name(p, index, 18.0))
                    // "Installed".
                    .child(waiting_bar(p, 50.0, 18.0).flex_shrink_0().ml_auto())
                    .into_any_element()
            })
            .collect();
        (!lines.is_empty()).then(|| agent_lines(lines))
    }

    /// Why this computer's skills couldn't be read.
    pub(super) fn skills_unread_line(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.shown_machine.is_some() || !self.managed_connected(cx) {
            return None;
        }
        self.integrations_unread_line(p, cx)
    }

    /// Why the shown computer's integrations couldn't be read or changed.
    pub(super) fn integrations_unread_line(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let error = self.remote.error.clone()?;
        Some(unread_line(
            p,
            "integrations-unread",
            &error,
            self.remote.loading,
            |page: &mut Self, _window, cx| page.load_remote_integrations(cx),
            cx,
        ))
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::sync::tests::settings;
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn this_computers_lists_begin_as_long_as_the_last_time(cx: &mut TestAppContext) {
        let (store, _host) = settings(cx);
        let page = cx.update(|cx| {
            cx.new(|cx| IntegrationsTab::new(store.clone(), SettingsTabId::Integrations, cx))
        });
        page.update(cx, |page, cx| {
            page.shown_machine = None;
            assert_eq!(page.tools_to_come(cx), LIKELY_TOOLS);
            page.remember_tools(5, cx);
            assert_eq!(page.tools_to_come(cx), 5);

            // Another computer's are never kept.
            page.shown_machine = Some("other".to_string());
            page.remember_tools(2, cx);
            page.shown_machine = None;
            assert_eq!(page.tools_to_come(cx), 5);
        });
    }

    /// The likely status only sizes skeletons: a tool that wasn't installed the last time gets its
    /// install command's row again.
    #[gpui::test]
    fn a_missing_tool_keeps_the_room_of_its_command(cx: &mut TestAppContext) {
        let (store, _host) = settings(cx);
        let page = cx.update(|cx| {
            cx.new(|cx| IntegrationsTab::new(store.clone(), SettingsTabId::ComputerUse, cx))
        });
        page.update(cx, |page, cx| {
            let installed = |page: &IntegrationsTab, cx: &App| {
                flag(Some(&page.likely_status(cx)), "cuaDriverInstalled")
            };
            assert_eq!(installed(page, cx), Some(true));
            page.keep_lists(vec![(FAST_COMPUTER_USE, 2)], cx);
            assert_eq!(installed(page, cx), Some(false));
        });
    }
}
