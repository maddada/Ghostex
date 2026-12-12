//! Setting your agents up: what Next on the first screen does before sign-in. The first agent
//! picked becomes the default and every picked agent is turned on for new chats; then each picked
//! agent in turn has a missing CLI installed through gxserver's own install jobs (agent_cli.rs,
//! `/api/agentCliMaintenance`) and, once installed, Ghostex's helper put in (`installAgentHooks`).
//! The screen shows only while one of those runs.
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
    /// The clock has to come back (the helper install's deadline).
    pub(crate) fn waiting(&self) -> bool {
        matches!(self.phase, Phase::Hooks { .. })
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(self.phase, Phase::Failed { .. })
    }
}

/// The agents gxserver can run a quick task on (server/src/server/title_generation/title_command.rs
/// `read_title_generation_command`).
const QUICK_TASK_AGENTS: &[&str] = &["claude", "codex", "cursor", "grok", "pi", "empryo"];

fn row_key(agent_id: &str) -> String {
    format!("setup:{agent_id}")
}

impl GpuiOnboardingWindow {
    /// Next on Pick your agents.
    pub(super) fn start_setup(&mut self, cx: &mut Context<Self>) {
        let Some((first, rest)) = self.picked.split_first() else {
            return;
        };
        let (agent_id, waiting) = (first.clone(), rest.to_vec());
        if self.settings.default_prompt_agent_id != agent_id {
            self.update_one(
                "defaultPromptAgentId",
                serde_json::Value::String(agent_id.clone()),
                cx,
            );
        }
        // The starred default also runs the quick tasks (titles, Catch me up) when it can
        // (CDXC:Onboarding 2026-12-10 in pick.rs); its model goes back to the agent's quick default.
        if QUICK_TASK_AGENTS.contains(&agent_id.as_str()) {
            let mut patch = serde_json::Map::new();
            patch.insert(
                "sessionTitleGenerationAgent".to_string(),
                serde_json::Value::String(agent_id.clone()),
            );
            patch.insert(
                "sessionTitleGenerationModel".to_string(),
                serde_json::Value::String(String::new()),
            );
            patch.insert(
                "sessionTitleGenerationEffort".to_string(),
                serde_json::Value::String(String::new()),
            );
            self.update_settings(patch, cx);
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
                };
                cx.notify();
                return;
            }
            if !self.cli_available {
                self.setup.phase = Phase::Failed {
                    error: format!("Ghostex can't install {name} right now."),
                    run_in_terminal: None,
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
        self.go(Screen::SignIn, cx);
    }

    /// Skip on a failed setup of one of several picked agents: the others go on without it, and
    /// when it was the default, the next picked agent becomes the default instead.
    fn skip_failed_setup(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.setup.agent_id.clone();
        self.setup.skipped.push(agent_id.clone());
        if self.settings.default_prompt_agent_id == agent_id
            && let Some(next) = self.chat_agent().map(str::to_string)
        {
            self.update_one("defaultPromptAgentId", serde_json::Value::String(next), cx);
        }
        self.setup_done(cx);
    }

    /// The agent new chats start with once setup ran: the first picked agent not skipped.
    pub(super) fn chat_agent(&self) -> Option<&str> {
        self.picked
            .iter()
            .find(|agent_id| !self.setup.skipped.contains(agent_id))
            .map(String::as_str)
    }

    /// Whether Skip shows on a failed setup: another picked agent is still set up after or before
    /// it, so skipping never leaves none.
    fn can_skip_setup(&self) -> bool {
        self.picked.iter().any(|agent_id| {
            *agent_id != self.setup.agent_id && !self.setup.skipped.contains(agent_id)
        })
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
                agent_id, error, ..
            } if agent_id == self.setup.agent_id && self.setup.phase == Phase::Installing => {
                let run_in_terminal = self
                    .cli_rows
                    .get(&row_key(&agent_id))
                    .and_then(|row| row.run_in_terminal());
                self.setup.phase = Phase::Failed {
                    error,
                    run_in_terminal,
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
        let title = if failed {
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
                            .child(tr_text(self.setup_line(&agent.name))),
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
        if self.setup.phase == Phase::Paused {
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
        if let Phase::Failed {
            run_in_terminal, ..
        } = &self.setup.phase
        {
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
            // One of several picked agents can be left out; the only one left cannot.
            if self.can_skip_setup() {
                right.push(ui::big_button(
                    &p,
                    "onboarding-setup-skip",
                    format!("Skip {}", agent.name),
                    ModalButtonTone::Neutral,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.skip_failed_setup(cx)),
                ));
            }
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
        (body, footer_row(Some(back), right))
    }
}
