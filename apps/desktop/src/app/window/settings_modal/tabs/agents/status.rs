//! What Settings > Agents says about an agent that doesn't work: Needs you on top of the page for
//! the agents that are on and were used before (its CLI is missing, its last update failed, its
//! hook is off), each with the button that fixes it, and a quiet word on the row of one that is on
//! but was never used. An available update is an Update button and no problem.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, MenuRow, card_inset, settings_button_sized, settings_icon,
    settings_section, settings_text_width,
};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::cli::{CliSlot, cli_definition, update_button_width};
use super::icons;
use super::model::{AgentButton, HookStatus, hook_agent_id};
use super::roster::RowLayout;
use ghostex_settings_catalog::agents_in_terminal;
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px, rgb,
};
use gpui_component::h_flex;
use serde_json::Value;

/// The amber of a problem: (text, icon).
pub(super) fn amber(p: &SettingsPalette) -> (gpui::Rgba, gpui::Rgba) {
    if p.light {
        (rgb(0x92400e), rgb(0x92400e))
    } else {
        (rgb(0xfcd34d), rgb(0xfbbf24))
    }
}

/// The emerald of a healthy state: (text, icon).
pub(super) fn emerald(p: &SettingsPalette) -> (gpui::Rgba, gpui::Rgba) {
    if p.light {
        (rgb(0x047857), rgb(0x047857))
    } else {
        (rgb(0x6ee7b7), rgb(0x34d399))
    }
}

/// What is wrong with an agent that is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowProblem {
    /// Its CLI is not on this computer.
    CliMissing,
    /// Its CLI is here but its session resume hook is not (or is out of date).
    HookOff { update: bool },
    /// Its last update failed, so it still runs on the version before.
    UpdateFailed,
}

impl RowProblem {
    fn label(self) -> &'static str {
        match self {
            Self::CliMissing => "Not installed",
            Self::HookOff { update: false } => "Resume hook off",
            Self::HookOff { update: true } => "Hook needs update",
            Self::UpdateFailed => "Update failed",
        }
    }
}

/// What a row of Needs you holds beside its words and its button: borders, sides, logo, menu and
/// gaps.
const PROBLEM_ROW_AROUND: f32 = 2.0 + 24.0 + 64.0 + 48.0;
/// What a row's hook button holds beside its words: borders, sides, icon and gap.
const HOOK_BUTTON_AROUND: f32 = 2.0 + 8.0 + 16.0 + 4.0 + 12.0;

/// The button that installs a hook; without `long`, the words beside it say that it is the hook.
fn hook_button_label(update: bool, long: bool) -> &'static str {
    match (update, long) {
        (true, true) => "Update hook",
        (false, true) => "Install hook",
        (true, false) => "Update",
        (false, false) => "Install",
    }
}

/// A row's problem, as a muted word.
///
/// CDXC:DesignSystem 2026-12-09 DECISION: User picked "Glow and colour: tone these down?" on the UI
/// consistency page ("Settings, Agents: an amber warning on most rows → muted word"): a row says
/// what is wrong in the grey of its other details, with no amber and no triangle.
pub(super) fn problem_label(p: &SettingsPalette, text: &'static str) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .text_size(px(12.5))
        .line_height(px(16.0))
        .text_color(hsla(p.muted))
        .child(tr_text(text))
        .into_any_element()
}

impl AgentsTab {
    /// What is wrong with a row's agent, for the start of its second line: beside its button and
    /// the dropdowns the word left no room for the agent's name.
    pub(super) fn row_problem_word(
        &self,
        agent: &AgentButton,
        status: Option<&HookStatus>,
        loading: bool,
    ) -> Option<&'static str> {
        if self.turn_on.contains_key(&agent.agent_id) {
            return None;
        }
        self.row_problem(agent, status, loading)
            .filter(|problem| *problem != RowProblem::UpdateFailed)
            .map(|problem| ghostex_i18n::tr(problem.label()))
    }

    /// This computer's hook status, with agents whose Session mode is Native marked as not
    /// needing their hook (CDXC:AgentHooks 2026-11-30 in server/src/agent_hooks/native_mode.rs).
    pub(super) fn local_hook_status(&self, cx: &gpui::App) -> Option<HookStatus> {
        let store = self.store.read(cx);
        let status = HookStatus::parse(&self.hook_payload(cx)?);
        // Every agent with a native chat runs Native while agents in the terminal are hidden, so no
        // hook is a problem then.
        Some(status.with_session_modes(
            &Value::Object(agents_in_terminal::session_modes(store.settings())),
            &store.value("agentAcpMode"),
        ))
    }

    /// Whether `agent`'s hook matters: it has one and its Session mode is not Native.
    pub(super) fn agent_hook_matters(&self, agent: &AgentButton, cx: &gpui::App) -> bool {
        let Some(hook) = hook_agent_id(agent) else {
            return false;
        };
        self.local_hook_status(cx)
            .and_then(|status| status.item(&hook).map(|item| !item.native_mode))
            .unwrap_or_else(|| {
                let store = self.store.read(cx);
                !super::model::non_cli_mode_family(&agent.agent_id, agent.icon.as_deref())
                    .is_some_and(|family| {
                        super::model::session_mode_native(
                            &Value::Object(agents_in_terminal::session_modes(store.settings())),
                            &store.value("agentAcpMode"),
                            family,
                        )
                    })
            })
    }

    /// The problem a row that is on shows, if any.
    pub(super) fn row_problem(
        &self,
        agent: &AgentButton,
        status: Option<&HookStatus>,
        loading: bool,
    ) -> Option<RowProblem> {
        if !agent.enabled {
            return None;
        }
        let cli_agent = self.cli_agent_id(agent);
        let hook = hook_agent_id(agent);
        let hook_status = hook
            .as_deref()
            .and_then(|hook| status.and_then(|status| status.item(hook)));
        if cli_definition(&cli_agent).is_some()
            && self.cli_missing(&cli_agent, hook_status.map(|status| status.status.as_str()))
        {
            return Some(RowProblem::CliMissing);
        }
        if self.cli_update_failed(&cli_agent) {
            return Some(RowProblem::UpdateFailed);
        }
        if loading && status.is_none() {
            return None;
        }
        let hook_status = hook_status?;
        match hook_status.status.as_str() {
            "installed" | "notRequired" | "cliMissing" => None,
            "updateRequired" => Some(RowProblem::HookOff { update: true }),
            _ => Some(RowProblem::HookOff { update: false }),
        }
    }

    /// The room the widest button on these agents' rows takes, Update or where a hook is off the
    /// longer one that installs it, and whether that one has its long words: not where they leave
    /// too little room to say beside them that the hook is off.
    pub(super) fn row_button_width(
        &self,
        agents: &[AgentButton],
        status: Option<&HookStatus>,
        loading: bool,
        permission: f32,
        window: &Window,
    ) -> (f32, bool) {
        let hooks: Vec<(bool, &'static str)> = agents
            .iter()
            .filter_map(|agent| match self.row_problem(agent, status, loading) {
                Some(problem @ RowProblem::HookOff { update }) => Some((update, problem.label())),
                _ => None,
            })
            .collect();
        let text = |word: &'static str, size: f32| {
            settings_text_width(ghostex_i18n::tr(word), size, FontWeight::NORMAL, window)
        };
        let width = |long: bool| {
            hooks
                .iter()
                .map(|(update, _)| {
                    HOOK_BUTTON_AROUND + text(hook_button_label(*update, long), 14.0)
                })
                .fold(update_button_width(window), f32::max)
        };
        let room = RowLayout::least_words(self.list_width.get(), width(true), permission);
        let long = !hooks.is_empty() && hooks.iter().all(|(_, off)| text(off, 13.0) <= room);
        (width(long), long)
    }

    /// The button at the right of a row that helps its agent: nothing when all is well.
    pub(super) fn render_row_status(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        status: Option<&HookStatus>,
        loading: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !agent.enabled || self.turn_on.contains_key(&agent.agent_id) {
            return Vec::new();
        }
        let cli_agent = self.cli_agent_id(agent);
        let problem = self.row_problem(agent, status, loading);
        let show_cli_action =
            self.cli_row_action_shown(&cli_agent, problem == Some(RowProblem::CliMissing), cx);
        if !show_cli_action {
            self.cli_unmount(CliSlot::Row, &cli_agent);
        }
        // The built-in agent's own row updates the program the two share.
        let updated_above = !agent.is_default
            && self
                .all_agents(cx)
                .iter()
                .any(|other| other.is_default && other.enabled && other.agent_id == cli_agent);
        let mut items = Vec::new();
        match problem {
            Some(RowProblem::CliMissing) => {
                if let Some(action) = self.render_cli_row_action(p, &cli_agent, true, cx) {
                    items.push(action);
                }
            }
            Some(RowProblem::HookOff { update }) => {
                if let Some(hook) = hook_agent_id(agent) {
                    let label = hook_button_label(update, self.long_hook_button());
                    items.push(settings_button_sized(
                        p,
                        SharedString::from(format!("agent-inline-install-{}", agent.agent_id)),
                        label,
                        Some(icons::DOWNLOAD),
                        ButtonVariant::Outline,
                        ButtonSize::Sm,
                        loading,
                        Some("Hook status is being checked.".into()),
                        move |page: &mut Self, _window, cx| {
                            page.install_hooks(Some(vec![hook.clone()]), cx);
                            cx.notify();
                        },
                        cx,
                    ));
                }
            }
            Some(RowProblem::UpdateFailed) | None if show_cli_action && !updated_above => {
                if let Some(action) = self.render_cli_row_action(p, &cli_agent, false, cx) {
                    items.push(action);
                }
            }
            _ => {}
        }
        items
    }

    /// The agents that are on, were used before and have a problem, one per CLI (a custom agent
    /// that works like a built-in shares its CLI and hook).
    ///
    /// CDXC:AgentHooks 2026-10-06 DECISION:
    /// User: the summary line and Fix all only count agents that are on AND were used before; unused agents' rows still show their own Install CLI. Built-in agents start on, so counting every agent that is on made Fix all install CLIs nobody uses.
    pub(super) fn problems(
        &self,
        agents: &[AgentButton],
        status: Option<&HookStatus>,
        loading: bool,
    ) -> Vec<(AgentButton, RowProblem)> {
        let mut seen: Vec<String> = Vec::new();
        let mut problems = Vec::new();
        for agent in agents.iter().filter(|agent| agent.used_before()) {
            let Some(problem) = self.row_problem(agent, status, loading) else {
                continue;
            };
            let key = self.cli_agent_id(agent);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            problems.push((agent.clone(), problem));
        }
        problems
    }

    /// Fix all: install every missing CLI (its hook follows) and every missing hook.
    fn fix_all(&mut self, cx: &mut Context<Self>) {
        let agents = self.ordered_agents(cx);
        let status = self.local_hook_status(cx);
        let shown = self.needs_you(cx).agents;
        let problems = self.problems(&agents, status.as_ref(), self.hook_status_loading);
        let mut hooks = Vec::new();
        for (agent, problem) in problems
            .into_iter()
            .filter(|(agent, _)| shown.contains(&agent.agent_id))
        {
            match problem {
                RowProblem::CliMissing => {
                    let cli_agent = self.cli_agent_id(&agent);
                    if self.agent_hook_matters(&agent, cx) {
                        self.hook_after_cli.insert(cli_agent.clone());
                    }
                    self.cli_install(CliSlot::Row, &cli_agent, cx);
                }
                RowProblem::UpdateFailed => {
                    let cli_agent = self.cli_agent_id(&agent);
                    self.cli_retry_update(&cli_agent, cx);
                }
                RowProblem::HookOff { .. } => {
                    if let Some(hook) = hook_agent_id(&agent)
                        && !hooks.contains(&hook)
                    {
                        hooks.push(hook);
                    }
                }
            }
        }
        if !hooks.is_empty() {
            self.install_hooks(Some(hooks), cx);
        }
        cx.notify();
    }

    /// The agents turned on from another computer whose CLI isn't on this one, one per CLI.
    pub(super) fn missing_from_sync(
        &self,
        agents: &[AgentButton],
        status: Option<&HookStatus>,
        loading: bool,
    ) -> Vec<AgentButton> {
        let mut seen: Vec<String> = Vec::new();
        let mut missing = Vec::new();
        // One used here already is in the summary line.
        for agent in agents
            .iter()
            .filter(|agent| agent.synced_from.is_some() && !agent.used_before())
        {
            if self.row_problem(agent, status, loading) != Some(RowProblem::CliMissing) {
                continue;
            }
            let key = self.cli_agent_id(agent);
            if !seen.contains(&key) {
                seen.push(key);
                missing.push(agent.clone());
            }
        }
        missing
    }

    /// Install all missing: each agent's own installer, the one its Install CLI button runs.
    /// Nothing installs until this is clicked.
    fn install_all_missing(&mut self, cx: &mut Context<Self>) {
        let agents = self.ordered_agents(cx);
        let status = self.local_hook_status(cx);
        for agent in self.missing_from_sync(&agents, status.as_ref(), self.hook_status_loading) {
            let cli_agent = self.cli_agent_id(&agent);
            if self.agent_hook_matters(&agent, cx) {
                self.hook_after_cli.insert(cli_agent.clone());
            }
            self.cli_install(CliSlot::Row, &cli_agent, cx);
        }
        cx.notify();
    }

    /// The last row of Needs you when agents came from another computer without their CLI here:
    /// how many, and Install all missing.
    ///
    /// CDXC:SettingsSync 2026-11-07 WHY:
    /// Synced agents were never used here, so the summary line (only agents used before, CDXC:AgentHooks 2026-10-06) leaves them out; this line names them on their own and never installs anything until clicked.
    pub(super) fn render_missing_from_sync_line(
        &mut self,
        p: &SettingsPalette,
        agents: &[AgentButton],
        status: Option<&HookStatus>,
        loading: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.shown_machine.is_some() || !self.cli_connected(cx) {
            return None;
        }
        // The line stays once they are installed, until the next visit.
        let shown = self.needs_you(cx).from_sync;
        if shown.is_empty() {
            return None;
        }
        let mut missing = self.missing_from_sync(agents, status, loading);
        let done = missing.is_empty();
        if done {
            missing = shown;
        }
        let first = missing.first()?;
        let from = first.synced_from.clone().unwrap_or_default();
        let (text, icon) = if done {
            (p.foreground, p.muted)
        } else {
            amber(p)
        };
        let names: Vec<String> = missing
            .iter()
            .take(3)
            .map(|agent| agent.name.clone())
            .collect();
        let mut details = names.join(", ");
        if missing.len() > 3 {
            details = ghostex_i18n::tr_args(
                "{names} and {count} more",
                &[
                    ("names", &details),
                    ("count", &(missing.len() - 3).to_string()),
                ],
            );
        }
        let install = settings_button_sized(
            p,
            "agents-install-all-missing",
            "Install all missing",
            Some(icons::DOWNLOAD),
            ButtonVariant::Outline,
            ButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.install_all_missing(cx),
            cx,
        );
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(10.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .child(settings_icon(icons::DOWNLOAD, 15.0, icon).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(hsla(p.muted))
                        .child(div().text_color(hsla(text)).child(if done {
                            ghostex_i18n::tr("Installed").to_string()
                        } else if missing.len() == 1 {
                            ghostex_i18n::tr_args(
                                "1 agent from {from} isn't installed here",
                                &[("from", &from)],
                            )
                        } else {
                            ghostex_i18n::tr_args(
                                "{count} agents from your other computers aren't installed here",
                                &[("count", &missing.len().to_string())],
                            )
                        }))
                        .child(details),
                )
                .children((!done).then_some(install))
                .into_any_element(),
        )
    }

    /// Needs you, on top of the page: each agent that doesn't work, why, and the button that fixes
    /// it. Nothing while all is well. An agent here leaves the list until the next visit after it
    /// works again (roster.rs `listed_agents`): once it does, its row here says Ready. One found
    /// broken after the page was drawn waits in its row of the list for the next visit (still.rs).
    ///
    /// CDXC:Settings 2026-12-28 DECISION:
    /// User, on the Agents page layouts: picked `A. On top, under "Needs you"` for where a broken
    /// agent shows ("You see at once which agent, why, and the button. It leaves its place in the
    /// list meanwhile."), over a word in its row with one summary line. It replaces that line and
    /// the row's word from 2026-10-06; which agents count stays as decided then (see `problems`).
    pub(super) fn render_needs_you(
        &mut self,
        p: &SettingsPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = self.needs_you(cx).agents;
        let status = self.local_hook_status(cx);
        let loading = self.hook_status_loading;
        // The rows' lines count from this first drawing on.
        let listed = self.listed_agents(cx);
        self.held_button_room(&listed, status.as_ref(), loading, window, cx);
        let agents = self.ordered_agents(cx);
        let mut broken = 0;
        let mut rows: Vec<AnyElement> = Vec::new();
        for agent in agents
            .iter()
            .filter(|agent| agent.enabled && shown.contains(&agent.agent_id))
        {
            let problem = self.row_problem(agent, status.as_ref(), loading);
            broken += usize::from(problem.is_some());
            rows.push(self.render_problem_row(p, agent, problem, loading, window, cx));
        }
        let count = rows.len();
        if let Some(line) =
            self.render_missing_from_sync_line(p, &agents, status.as_ref(), loading, cx)
        {
            rows.push(card_inset(line));
        }
        let fix_all = (count > 1).then(|| {
            settings_button_sized(
                p,
                "agents-fix-all",
                "Fix all",
                None,
                ButtonVariant::Outline,
                ButtonSize::Sm,
                loading || broken == 0,
                loading.then(|| "Hook status is being checked.".into()),
                |page: &mut Self, _window, cx| page.fix_all(cx),
                cx,
            )
        });
        settings_section(p, "Needs you", None, fix_all, rows)
    }

    fn render_problem_row(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        problem: Option<RowProblem>,
        loading: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cli_agent = self.cli_agent_id(agent);
        let note = match problem {
            None => ghostex_i18n::tr("Ready").to_string(),
            Some(RowProblem::CliMissing) if self.cli_install_failed(&cli_agent) => {
                "The last install failed, so its chats can't start.".to_string()
            }
            Some(RowProblem::CliMissing) => {
                "Not installed on this computer, so its chats can't start.".to_string()
            }
            Some(RowProblem::UpdateFailed) => match self.cli_version(&cli_agent) {
                Some(version) => ghostex_i18n::tr_args(
                    "The last update failed. It still runs on version {version}.",
                    &[("version", &version)],
                ),
                None => "The last update failed. It still runs on the version before.".to_string(),
            },
            Some(RowProblem::HookOff { update: false }) => {
                "Its resume hook is off, so its chats start over after a restart.".to_string()
            }
            Some(RowProblem::HookOff { update: true }) => {
                "Its resume hook is out of date, so its chats may start over after a restart."
                    .to_string()
            }
        };
        let fix = match problem {
            None => None,
            Some(RowProblem::CliMissing | RowProblem::UpdateFailed) => self.render_cli_row_action(
                p,
                &cli_agent,
                problem == Some(RowProblem::CliMissing),
                cx,
            ),
            Some(RowProblem::HookOff { update }) => hook_agent_id(agent).map(|hook| {
                settings_button_sized(
                    p,
                    SharedString::from(format!("agent-inline-install-{}", agent.agent_id)),
                    hook_button_label(update, true),
                    Some(icons::DOWNLOAD),
                    ButtonVariant::Outline,
                    ButtonSize::Sm,
                    loading,
                    Some("Hook status is being checked.".into()),
                    move |page: &mut Self, _window, cx| {
                        page.install_hooks(Some(vec![hook.clone()]), cx);
                        cx.notify();
                    },
                    cx,
                )
            }),
        };
        let list = self.list_width.get().map_or(0.0, f32::from);
        let note = self.hold_lines(
            &format!("needs-{}", agent.agent_id),
            note.into(),
            list - PROBLEM_ROW_AROUND - update_button_width(window),
            window,
        );
        let name = self.agent_row_name(
            p,
            &agent.agent_id,
            &agent.name,
            agent.icon.as_deref(),
            super::roster::custom_tag(p, agent),
            note,
            false,
            cx,
        );
        // Whoever doesn't use it any more turns it off right here.
        let open = agent.agent_id.clone();
        let off = agent.agent_id.clone();
        let menu = self.render_more_menu(
            p,
            &format!("needs-{}", agent.agent_id),
            "More",
            vec![
                MenuRow::action("Open its settings", move |page: &mut Self, cx| {
                    page.open_agent(&open, cx)
                }),
                MenuRow::action("Turn it off", move |page: &mut Self, cx| {
                    page.set_agents_enabled(vec![off.clone()], false, cx)
                }),
            ],
            cx,
        );
        h_flex()
            .w_full()
            .px(px(8.0))
            .pr(px(16.0))
            .py(px(6.0))
            .min_h(px(56.0))
            .gap(px(10.0))
            .items_center()
            .child(name)
            .children(fix)
            .child(menu)
            .into_any_element()
    }
}
