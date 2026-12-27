//! Setting your agents up: what Next on the first screen does before sign-in. The first agent
//! picked becomes the default and every picked agent is turned on for new chats; then each picked
//! agent in turn has a missing CLI installed through gxserver's own install jobs (agent_cli.rs,
//! `/api/agentCliMaintenance`) and, once installed, Ghostex's helper put in (`installAgentHooks`).
//! The screen shows only while one of those runs.
//!
//! CDXC:Onboarding 2026-12-15 DECISION:
//! User (Q1590, fresh-install audit): when an agent can't be set up, "Explain it and let them continue", "and do b also" (check for a connection before downloading). Offline, setup says "You're offline" with Check again and Set up agents later, which goes on with the agents already installed (straight to Integrations & Permissions when none is). Any other failure says "Couldn't set up {Name}" in plain words with Try again and Continue without it, shown even for the only picked agent; a relaunch on this step offers Continue without it beside Continue. Settings > Agents installs the agent later. Supersedes, for failed installs, CDXC:Onboarding 2026-12-09 in pick.rs ("the picked agent must be the default, be on, and a chat must open").
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{MODAL_MONO_FONT, ModalButtonTone, bind_press, hsla};
use super::agent_cli::InstallEvent;
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div, px};
use std::time::{Duration, Instant};

/// How long setup waits for gxserver to answer the helper install before going on to sign-in
/// anyway (the chat works without it; Settings > Agents offers it again).
const HOOKS_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Phase {
    /// Not running (never started, finished, or left with Back).
    #[default]
    Idle,
    /// Relaunch: do not replay a CLI install or a hook write. Continue rescans first.
    Paused,
    /// Waiting for the agent scan to say what the computer has.
    WaitingScan,
    /// The agent's CLI is installing.
    Installing,
    /// The install finished; the scan is checking the agent again.
    Rescanning,
    /// Ghostex's helper is going into the agent's settings.
    Hooks { deadline: Instant },
    Failed {
        error: String,
        run_in_terminal: Option<String>,
        /// gxserver found the computer offline: "You're offline" instead of "Couldn't set up".
        offline: bool,
    },
}

#[derive(Default)]
pub(crate) struct SetupState {
    /// The picked agent being set up now.
    pub(crate) agent_id: String,
    /// The picked agents still to set up after it, in order.
    pub(crate) waiting: Vec<String>,
    /// Picked agents whose setup failed and the user skipped; Sign in leaves them out.
    pub(crate) skipped: Vec<String>,
    pub(crate) phase: Phase,
}

impl SetupState {
    /// When the clock has to come back (the helper install's deadline).
    pub(crate) fn due(&self) -> Option<Instant> {
        match self.phase {
            Phase::Hooks { deadline } => Some(deadline),
            _ => None,
        }
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(self.phase, Phase::Failed { .. })
    }

    /// The install stopped because the computer is offline.
    pub(crate) fn offline(&self) -> bool {
        matches!(self.phase, Phase::Failed { offline: true, .. })
    }
}

/// The agents gxserver can run a quick task on (server/src/server/title_generation/title_command.rs
/// `read_title_generation_command`).
const QUICK_TASK_AGENTS: &[&str] = &["claude", "codex", "grok", "pi", "empryo"];

fn row_key(agent_id: &str) -> String {
    format!("setup:{agent_id}")
}

impl GpuiOnboardingWindow {
    /// A first setup is done: the installed agents it did not pick are turned off for new chats, as
    /// Settings > Agents turns one off. A setup opened again leaves the user's agents alone.
    pub(super) fn turn_off_unpicked_agents(&mut self, cx: &mut Context<Self>) {
        if !self.first_run || matches!(self.screen, Screen::Welcome | Screen::Look | Screen::Pick) {
            return;
        }
        let unpicked: Vec<String> = self
            .agents
            .iter()
            .filter(|agent| agent.installed && !self.picked.contains(&agent.agent_id))
            .map(|agent| agent.agent_id.clone())
            .collect();
        if !unpicked.is_empty() {
            self.send(OnboardingCommand::DisableAgents(unpicked), cx);
        }
    }

    /// Next on Pick your agents.
    pub(super) fn start_setup(&mut self, cx: &mut Context<Self>) {
        let Some((first, rest)) = self.picked.split_first() else {
            return;
        };
        let (agent_id, waiting) = (first.clone(), rest.to_vec());
        if !self.settings.default_agent_saved || self.settings.default_agent_id != agent_id {
            self.save_default_agent(&agent_id, cx);
        }
        // Seed Quick tasks once. Back, resume and a later setup run must keep an
        // independent choice, including Off or a custom model and effort.
        if self.first_run
            && !self.settings.quick_tasks_explicit
            && QUICK_TASK_AGENTS.contains(&agent_id.as_str())
        {
            self.update_one("sessionTitleGenerationAgent", agent_id.clone().into(), cx);
        }
        self.send(OnboardingCommand::EnableAgents(self.picked.clone()), cx);
        self.sign_in_index = 0;
        self.setup.skipped.clear();
        self.setup.agent_id = agent_id;
        self.setup.waiting = waiting;
        self.setup.phase = Phase::WaitingScan;
        self.go(Screen::SettingUp, cx);
        if !self.agents_loading {
            self.setup_step(cx);
        }
    }

    /// A scan payload landed: the next step when the setup was waiting for one.
    pub(super) fn advance_setup(&mut self, scan_complete: bool, cx: &mut Context<Self>) {
        if !scan_complete || self.agents_loading {
            return;
        }
        match self.setup.phase {
            Phase::WaitingScan | Phase::Rescanning => self.setup_step(cx),
            Phase::Hooks { .. } => self.setup_done(cx),
            _ => {}
        }
    }

    /// Decides what the picked agent still needs, from the scan and its install row.
    fn setup_step(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.setup.agent_id.clone();
        let name = self.face(&agent_id).name;
        let key = row_key(&agent_id);
        let found = self.agent(&agent_id).cloned();
        let row_installed = self.cli_rows.get(&key).is_some_and(|row| row.installed());
        let installed = found.as_ref().is_some_and(|agent| agent.installed) || row_installed;
        if !installed {
            if self.setup.phase == Phase::Rescanning {
                self.setup.phase = Phase::Failed {
                    error: format!(
                        "{name} installed, but Ghostex can't find it yet. Try again, or run the install in a terminal."
                    ),
                    run_in_terminal: None,
                    offline: false,
                };
                cx.notify();
                return;
            }
            if !self.cli_available {
                self.setup.phase = Phase::Failed {
                    error: format!("Ghostex can't install {name} right now."),
                    run_in_terminal: None,
                    offline: false,
                };
                cx.notify();
                return;
            }
            self.setup.phase = Phase::Installing;
            self.ensure_cli_row(&key, &agent_id, cx);
            self.cli_install(&key, cx);
            cx.notify();
            return;
        }
        if let Some(agent) = found
            && !agent.hooks_installed
            && !agent.update_required
        {
            self.setup.phase = Phase::Hooks {
                deadline: Instant::now() + HOOKS_WAIT,
            };
            self.send(OnboardingCommand::InstallAgentHooks(vec![agent_id]), cx);
            cx.notify();
            return;
        }
        self.setup_done(cx);
    }

    /// The agent being set up is ready: the next picked agent, or Sign in once all are.
    fn setup_done(&mut self, cx: &mut Context<Self>) {
        if !self.setup.waiting.is_empty() {
            self.setup.agent_id = self.setup.waiting.remove(0);
            self.checkpoint();
            self.setup.phase = Phase::WaitingScan;
            if !self.agents_loading {
                self.setup_step(cx);
            }
            cx.notify();
            return;
        }
        self.setup.phase = Phase::Idle;
        // Nothing to sign in to when every picked agent was left out.
        let next = if self.sign_in_agents().is_empty() {
            self.after_agents()
        } else {
            Screen::SignIn
        };
        self.go(next, cx);
    }

    /// Continue without it on a failed setup: the other picked agents go on without it, and when
    /// it was the default, the next one set up becomes the default instead (with none, the
    /// default stays the first picked agent).
    fn skip_failed_setup(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.setup.agent_id.clone();
        self.skip_setup_of(vec![agent_id], cx);
        self.setup_done(cx);
    }

    /// Set up agents later while offline: every picked agent still to set up that isn't installed
    /// is left out, and setup goes on with the ones that are.
    pub(super) fn skip_remaining_setup(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<String> = std::iter::once(self.setup.agent_id.clone())
            .chain(self.setup.waiting.iter().cloned())
            .collect();
        let missing: Vec<String> = pending
            .into_iter()
            .filter(|agent_id| !self.agent(agent_id).is_some_and(|agent| agent.installed))
            .collect();
        self.setup
            .waiting
            .retain(|agent_id| !missing.contains(agent_id));
        let current_missing = missing.contains(&self.setup.agent_id);
        self.skip_setup_of(missing, cx);
        if current_missing {
            self.setup_done(cx);
        } else {
            self.retry_setup(cx);
        }
    }

    fn skip_setup_of(&mut self, agent_ids: Vec<String>, cx: &mut Context<Self>) {
        let default_left_out = agent_ids.contains(&self.settings.default_agent_id);
        for agent_id in agent_ids {
            if !self.setup.skipped.contains(&agent_id) {
                self.setup.skipped.push(agent_id);
            }
        }
        if default_left_out && let Some(next) = self.chat_agent().map(str::to_string) {
            self.save_default_agent(&next, cx);
        }
        self.checkpoint();
    }

    /// Saves the star as Settings > Agents > Default agent and as the agent of Ghostex's own
    /// prompts (CDXC:AgentLauncher 2026-12-20 in packages/settings-catalog/src/default_agent.rs).
    fn save_default_agent(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        use ghostex_settings_catalog::default_agent::{
            DEFAULT_AGENT_SETTING_KEY, PROMPT_AGENT_SETTING_KEY,
        };
        let patch = [DEFAULT_AGENT_SETTING_KEY, PROMPT_AGENT_SETTING_KEY]
            .into_iter()
            .map(|key| (key.to_string(), serde_json::Value::String(agent_id.into())))
            .collect();
        self.update_settings(patch, cx);
    }

    /// The agent new chats start with once setup ran: the first picked agent not skipped.
    pub(super) fn chat_agent(&self) -> Option<&str> {
        self.picked
            .iter()
            .find(|agent_id| !self.setup.skipped.contains(agent_id))
            .map(String::as_str)
    }

    /// An install row's real job state (agent_cli.rs).
    pub(super) fn on_install_event(&mut self, event: InstallEvent, cx: &mut Context<Self>) {
        match event {
            InstallEvent::Succeeded { agent_id } if agent_id == self.setup.agent_id => {
                if self.setup.phase == Phase::Installing {
                    self.setup.phase = Phase::Rescanning;
                }
                // Installed into a folder that isn't on PATH: put it there (which rescans after),
                // so new chats find it too, instead of asking the user to.
                let key = row_key(&agent_id);
                if self
                    .cli_rows
                    .get(&key)
                    .is_some_and(|row| row.path_directory().is_some())
                {
                    self.cli_add_to_path(&key, cx);
                } else {
                    self.rescan_agents(cx);
                }
            }
            InstallEvent::Failed {
                agent_id,
                error,
                offline,
            } if agent_id == self.setup.agent_id && self.setup.phase == Phase::Installing => {
                let run_in_terminal = self
                    .cli_rows
                    .get(&row_key(&agent_id))
                    .and_then(|row| row.run_in_terminal());
                self.setup.phase = Phase::Failed {
                    error,
                    run_in_terminal,
                    offline,
                };
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn tick_setup(&mut self, now: Instant, cx: &mut Context<Self>) {
        if let Phase::Hooks { deadline } = self.setup.phase
            && now >= deadline
        {
            self.setup_done(cx);
        }
    }

    /// Try again on a failed setup: the scan first, then the install again.
    pub(super) fn retry_setup(&mut self, cx: &mut Context<Self>) {
        self.setup.phase = Phase::WaitingScan;
        self.rescan_agents(cx);
    }

    /// Back from the setup screen: the install keeps running on gxserver, and Next finds it.
    pub(super) fn leave_setup(&mut self) {
        self.setup.phase = Phase::Idle;
        self.setup.waiting.clear();
    }

    fn setup_line(&self, name: &str) -> String {
        let row = self.cli_rows.get(&row_key(&self.setup.agent_id));
        match &self.setup.phase {
            Phase::Installing if row.is_some_and(|row| row.queued()) => {
                "Waiting for another install to finish…".to_string()
            }
            Phase::Installing => format!("Installing {name}…"),
            Phase::Rescanning => format!("Checking {name}…"),
            Phase::Hooks { .. } => format!("Connecting {name} to Ghostex…"),
            Phase::Failed { offline: true, .. } => {
                "Agents need the internet to download. Finish setup now and install them when you're back online.".to_string()
            }
            Phase::Failed { error, .. } => error.clone(),
            Phase::Paused => format!("Continue to check {name} and finish setup."),
            Phase::WaitingScan | Phase::Idle => "Checking your computer…".to_string(),
        }
    }

    pub(super) fn render_setting_up(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let agent = self.face(&self.setup.agent_id);
        let failed = self.setup.failed();
        let progress = (self.setup.phase == Phase::Installing)
            .then(|| {
                self.cli_rows
                    .get(&row_key(&self.setup.agent_id))
                    .and_then(|row| row.progress_line())
            })
            .flatten();
        let offline = self.setup.offline();
        let title = if offline {
            "You're offline".to_string()
        } else if failed {
            format!("Couldn't set up {}", agent.name)
        } else {
            "Setting your agents up".to_string()
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title(title))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(18.0))
                    .child(ui::logo_tile(&agent, 76.0, &p))
                    .child(
                        div()
                            .max_w(px(560.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .text_size(px(15.0))
                            .line_height(px(22.0))
                            .when(self.setup.phase != Phase::Paused, |line| {
                                line.child(ui::status_mark(
                                    &p,
                                    if failed {
                                        ui::Mark::Warning
                                    } else {
                                        ui::Mark::Busy
                                    },
                                    18.0,
                                ))
                            })
                            // A long reason wraps inside the line instead of running past the window.
                            .child(div().min_w_0().child(tr_text(self.setup_line(&agent.name)))),
                    )
                    .when_some(progress, |this, line| {
                        this.child(
                            div()
                                .max_w(px(560.0))
                                .truncate()
                                .font_family(MODAL_MONO_FONT)
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(hsla(p.muted))
                                .child(line),
                        )
                    }),
            )
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-setup-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let mut right = Vec::new();
        let continue_without = |cx: &mut Context<Self>| {
            ui::big_button(
                &p,
                "onboarding-setup-skip",
                "Continue without it",
                ModalButtonTone::Neutral,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.skip_failed_setup(cx)),
            )
        };
        match &self.setup.phase {
            Phase::Paused => {
                right.push(continue_without(cx));
                right.push(ui::big_button(
                    &p,
                    "onboarding-setup-resume",
                    "Continue",
                    ModalButtonTone::Primary,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.retry_setup(cx)),
                ));
            }
            Phase::Failed { offline: true, .. } => {
                right.push(ui::big_button(
                    &p,
                    "onboarding-setup-retry",
                    "Check again",
                    ModalButtonTone::Neutral,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.retry_setup(cx)),
                ));
                right.push(ui::big_button(
                    &p,
                    "onboarding-setup-later",
                    "Set up agents later",
                    ModalButtonTone::Primary,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.skip_remaining_setup(cx)),
                ));
            }
            Phase::Failed {
                run_in_terminal, ..
            } => {
                if let Some(command_id) = run_in_terminal.clone() {
                    right.push(ui::big_button(
                        &p,
                        "onboarding-setup-terminal",
                        "Run in terminal",
                        ModalButtonTone::Neutral,
                        false,
                        false,
                        bind_press(cx, move |this: &mut Self, _, cx| {
                            this.send(
                                OnboardingCommand::OpenShownCommandTerminal(command_id.clone()),
                                cx,
                            )
                        }),
                    ));
                }
                right.push(continue_without(cx));
                right.push(ui::big_button(
                    &p,
                    "onboarding-setup-retry",
                    "Try again",
                    ModalButtonTone::Primary,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.retry_setup(cx)),
                ));
            }
            _ => {}
        }
        (body, footer_row(Some(back), right))
    }
}
