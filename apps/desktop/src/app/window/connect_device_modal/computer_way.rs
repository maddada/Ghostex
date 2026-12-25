//! Connect a computer: this computer's code to copy, a box for the other computer's code, and the
//! pairing that follows on the computer that entered the code (the words, signing in, Connect both
//! ways), each in plain words with one button that fixes what went wrong.
//!
//! CDXC:RemotePairing 2026-11-14 DECISION:
//! User, on the Easy Connect page ("the flow we have now for connecting my machine to another pc is super confusing and dumb... there's no clear guidance, we have 2 windows for it"): Q1 "A. One window, both ways": both computers open the same Connect a computer window, which opens on this computer's code with a box for the other computer's code under it; pasting there pairs this computer with that one, the other approves its three words, and one progress list shows each step until "<computer> is connected". Q2 "Connect back after", named "Connect both ways": that Done screen offers Connect both ways, which makes the other computer connect back with no second code (server/src/remote_access/connect_back.rs). Q3 "Key first, password fallback": no password is asked unless the other computer runs an older Ghostex that didn't keep this computer's key; then the window asks for that computer's password once. Q4 "Two items": Connect a Phone and Connect a Computer are separate items in the sidebar menu and on Settings > Devices, and Add a computer opens this window too, with SSH details one quiet link away. Errors follow the card wording rule: a short title, at most two sentences, one button that fixes it.
//! SEE-ALSO: apps/desktop/src/app/connect_computer_lifecycle.rs (the gxserver calls), server/src/remote_access/computer_pairing.rs.
use super::unreachable::{approved_unreachable, lost_touch_unreachable};
use super::*;
use gpui_component::input::{InputEvent, InputState};
use std::time::Instant;

const ICON_ALERT_COMPUTER: &str = "modals/settings/alert-triangle.svg";
const ICON_STEP_DONE: &str = "modals/settings/circle-check-filled.svg";
/// How often the window asks how a pairing or a sign-in stands.
const JOIN_POLL_EVERY: Duration = Duration::from_secs(1);
/// How many asks a failure left from the attempt before a password or Reconnect is not taken as
/// the new attempt's answer (the new attempt starts within a second or two).
const STALE_FAILURE_POLLS: u8 = 8;
/// How long signing in to a computer that let this one in may only wait (not install).
const SIGN_IN_PATIENCE: Duration = Duration::from_secs(90);

/// What the headless server's terminal runs to print its code.
const HEADLESS_COMMAND: &str = "ghostex computer-code";

/// The tabs of the Connect a computer pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputerTab {
    /// This computer's code, and the box for the other computer's code.
    Code,
    /// A computer with no screen: run `ghostex computer-code` in its terminal.
    Headless,
    /// The Add a computer form (ssh_tab.rs).
    Ssh,
}

impl ComputerTab {
    fn index(self) -> usize {
        match self {
            Self::Code => 0,
            Self::Headless => 1,
            Self::Ssh => 2,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Headless,
            2 => Self::Ssh,
            _ => Self::Code,
        }
    }
}

/// The other computer, as its code names it: what saving it after the approval needs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JoinTarget {
    pub(crate) name: String,
    pub(crate) address: String,
    pub(crate) user: String,
    pub(crate) ssh_port: u16,
}

/// Where Connect both ways stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackStep {
    /// Asking the other computer to connect back.
    Asking,
    /// Approving its request here.
    Approving,
    /// Waiting for it to add this computer.
    Adding,
}

/// The one button a failure offers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum JoinFix {
    /// Back to the code screen, for a new code.
    NewCode,
    /// Sign in to the saved computer again.
    Reconnect(String),
    /// Run Connect both ways again.
    ConnectBackAgain(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JoinFailure {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) fix: JoinFix,
    /// Also offers Use SSH details (unreachable.rs).
    pub(crate) ssh_details: bool,
}

/// The pairing this computer started by entering the other computer's code.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum JoinStep {
    /// Asking the other computer to let this one in.
    Asking,
    /// The 4-character PIN (or legacy three words); waiting for Approve there.
    Waiting {
        pending_id: String,
        pin: Option<String>,
        words: Vec<String>,
    },
    /// Approved: saved here and signing in.
    SigningIn {
        remote_machine_id: String,
        /// When this sign-in started, for [`SIGN_IN_PATIENCE`].
        since: Instant,
    },
    /// The other computer runs an older Ghostex: its password, once.
    NeedsPassword {
        remote_machine_id: String,
        error: Option<String>,
        saving: bool,
    },
    /// This computer can open the other one.
    Connected {
        remote_machine_id: String,
    },
    ConnectingBack {
        remote_machine_id: String,
        step: BackStep,
    },
    /// Both computers can open each other.
    BothWays,
    Failed(JoinFailure),
}

impl JoinStep {
    /// Which screen it is, for sizing the window again when it changes.
    pub(super) fn screen(&self) -> u8 {
        match self {
            Self::Asking => 0,
            Self::Waiting { .. } => 1,
            Self::SigningIn { .. } => 2,
            Self::NeedsPassword { error: None, .. } => 3,
            Self::NeedsPassword { .. } => 4,
            Self::Connected { .. } => 5,
            Self::ConnectingBack { .. } => 6,
            Self::BothWays => 7,
            Self::Failed(_) => 8,
        }
    }
}

pub(crate) struct JoinFlow {
    pub(crate) computer_name: String,
    pub(crate) target: Option<JoinTarget>,
    pub(crate) step: JoinStep,
    /// That computer's terminal let this one in while only its own app owned it: once connected,
    /// this computer asks once to manage it (CDXC:Security 2026-11-17 DECISION at
    /// `terminal_may_approve` in server/src/security/policy.rs).
    pub(crate) looks_after: bool,
    /// The words of that ask, to match in that computer's terminal; `Some("")` once it is in.
    pub(crate) manage_words: Option<String>,
    /// Why that ask couldn't be made or proven.
    pub(crate) manage_failure: Option<String>,
    /// That computer's one-time secret for the ask, sent once through this app's SSH login there.
    pub(crate) handover: Option<String>,
    /// That computer's terminal let this one in: the connection only, so this computer signs in
    /// with the user's own SSH login there (no key of its own).
    pub(crate) tunnel_only: bool,
}

/// The fields the Connect a computer pane types into.
pub(crate) struct ComputerInputs {
    pub(crate) code: Entity<InputState>,
    pub(crate) user: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl ComputerInputs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<GpuiConnectDeviceWindow>) -> Self {
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Paste it here"));
        let user = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &code,
                window,
                |this: &mut GpuiConnectDeviceWindow, _, event: &InputEvent, window, cx| match event
                {
                    InputEvent::Change => {
                        this.code_error = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.join(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &password,
                window,
                |this: &mut GpuiConnectDeviceWindow, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_password(window, cx);
                    }
                },
            ),
        ];
        Self {
            code,
            user,
            password,
            _subscriptions: subscriptions,
        }
    }
}

impl GpuiConnectDeviceWindow {
    // ---- the host's answers ----------------------------------------------------------------------

    /// `/api/pairComputer` answered: the PIN/words, or why it didn't start.
    pub(crate) fn join_started(
        &mut self,
        result: Result<(String, Option<String>, Vec<String>, JoinTarget), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        if flow.step != JoinStep::Asking {
            return;
        }
        match result {
            Ok((pending_id, pin, words, target)) => {
                flow.computer_name = target.name.clone();
                flow.target = Some(target);
                flow.step = JoinStep::Waiting {
                    pending_id,
                    pin,
                    words,
                };
                self.start_join_polling(cx);
            }
            Err(message) => {
                let name = flow.computer_name.clone();
                flow.step = JoinStep::Failed(start_failure(&name, &message));
            }
        }
        cx.notify();
    }

    /// The ask to manage the computer this one just joined: its words to match in that computer's
    /// terminal, `Ok(None)` when this computer manages it already, or why it couldn't ask.
    pub(crate) fn join_manage_answer(
        &mut self,
        answer: Result<Option<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let mut asked = None;
        if let Some(flow) = self.join.as_mut() {
            if let (Ok(_), JoinStep::Connected { remote_machine_id }) = (&answer, &flow.step) {
                asked = Some(remote_machine_id.clone());
            }
            flow.manage_words = Some(match answer {
                Ok(Some(words)) => words,
                Ok(None) => "in".to_string(),
                Err(message) => {
                    flow.manage_failure = Some(message);
                    "failed".to_string()
                }
            });
        }
        if let Some(remote_machine_id) = asked {
            self.bring_in(remote_machine_id, cx);
        }
        cx.notify();
    }

    /// `/api/computerPairingStatus` answered (`status`, and whether that computer kept this one's
    /// key and which user it signs in as).
    pub(crate) fn join_status(&mut self, answer: Result<Value, String>, cx: &mut Context<Self>) {
        self.join_poll_in_flight = false;
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        let JoinStep::Waiting { .. } = &flow.step else {
            return;
        };
        let name = flow.computer_name.clone();
        let status = answer
            .as_ref()
            .ok()
            .and_then(|answer| answer.get("status")?.as_str().map(str::to_string));
        match (status.as_deref(), answer) {
            (Some("pending"), _) => {}
            (Some("approved"), Ok(answer)) => {
                flow.looks_after = answer.get("looksAfter").and_then(Value::as_bool) == Some(true);
                flow.tunnel_only = answer.get("tunnelOnly").and_then(Value::as_bool) == Some(true);
                flow.handover = answer
                    .get("handover")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let key_installed =
                    answer.get("sshKeyInstalled").and_then(Value::as_bool) == Some(true);
                let mut target = flow.target.clone();
                if let (Some(target), Some(user)) =
                    (target.as_mut(), answer.get("user").and_then(Value::as_str))
                {
                    if !user.trim().is_empty() {
                        target.user = user.trim().to_string();
                    }
                }
                if let Some(target) = target {
                    (self.host)(
                        ConnectDeviceCommand::SaveJoined {
                            target,
                            key_installed,
                        },
                        cx,
                    );
                }
            }
            (Some("denied"), _) => {
                flow.step = JoinStep::Failed(JoinFailure {
                    title: format!("{name} said no"),
                    message: format!(
                        "Someone turned this computer down (Deny in Ghostex or on a phone, or n in its terminal). {}",
                        new_code_hint(&name)
                    ),
                    fix: JoinFix::NewCode,
                    ssh_details: false,
                });
            }
            // gxserver asked again for a minute and heard nothing: it may have been approved there
            // (CDXC:RemotePairing 2026-12-06 in server/src/remote_access/computer_pairing.rs).
            (Some("unreachable"), _) => {
                flow.step = JoinStep::Failed(lost_touch_unreachable(&name));
            }
            (_, Err(message)) => {
                flow.step = JoinStep::Failed(JoinFailure {
                    title: format!("Lost touch with {name}"),
                    message: format!("{message} {}", new_code_hint(&name)),
                    fix: JoinFix::NewCode,
                    ssh_details: false,
                });
            }
            _ => {
                flow.step = JoinStep::Failed(JoinFailure {
                    title: "Nobody approved in time".to_string(),
                    message: new_code_hint(&name),
                    fix: JoinFix::NewCode,
                    ssh_details: false,
                });
            }
        }
        cx.notify();
    }

    /// The other computer is saved here (`remote_machine_id`): signing in with this computer's key,
    /// or asking for its password when it didn't keep the key.
    pub(crate) fn join_saved(
        &mut self,
        remote_machine_id: String,
        key_installed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        if key_installed {
            flow.step = JoinStep::SigningIn {
                remote_machine_id,
                since: Instant::now(),
            };
        } else {
            let user = flow
                .target
                .as_ref()
                .map(|target| target.user.clone())
                .unwrap_or_default();
            flow.step = JoinStep::NeedsPassword {
                remote_machine_id,
                error: None,
                saving: false,
            };
            self.computer_inputs
                .user
                .update(cx, |input, cx| input.set_value(user, window, cx));
        }
        cx.notify();
    }

    /// How signing in to the saved computer stands (its sidebar state, and why it failed).
    pub(crate) fn sign_in_state(
        &mut self,
        state: Option<String>,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.join_poll_in_flight = false;
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        let JoinStep::SigningIn {
            remote_machine_id,
            since,
        } = &flow.step
        else {
            return;
        };
        let remote_machine_id = remote_machine_id.clone();
        let since = *since;
        let name = flow.computer_name.clone();
        // Right after a password or a Reconnect the last attempt's failure still stands until the
        // new attempt starts: it is not this attempt's answer.
        let failed = state
            .as_deref()
            .is_some_and(ghostex_gx_core::machine_state_is_failure);
        if self.stale_failure_polls > 0 {
            if failed {
                self.stale_failure_polls -= 1;
                return;
            }
            self.stale_failure_polls = 0;
        }
        match state.as_deref() {
            Some("connected") => {
                // The user's own connect: ask once to manage that computer where it offers it.
                if flow.looks_after && flow.manage_words.is_none() {
                    flow.manage_words = Some(String::new());
                    (self.host)(
                        ConnectDeviceCommand::AskToManage {
                            remote_machine_id: remote_machine_id.clone(),
                            handover: flow.handover.take(),
                        },
                        cx,
                    );
                }
                // CDXC:RemotePairing 2026-12-13 DECISION: default on for new
                // code pairings. Only continue after the first login really worked.
                // A re-pair, a retry, or opening an old entry never grants a return.
                let continue_pairing = std::mem::take(&mut self.start_return)
                    && !flow.tunnel_only
                    && !flow.looks_after;
                // One that is yet to let this app manage it comes in once this app asked.
                let ready = !flow.tunnel_only && !flow.looks_after;
                flow.step = JoinStep::Connected {
                    remote_machine_id: remote_machine_id.clone(),
                };
                if ready {
                    self.bring_in(remote_machine_id, cx);
                }
                if continue_pairing && !self.own_code_needs_ssh() && self.code.is_some() {
                    self.connect_back(cx);
                    return;
                }
            }
            // The key didn't work and no password is saved: the other computer didn't keep it.
            Some("authFailed") => {
                flow.step = JoinStep::NeedsPassword {
                    remote_machine_id,
                    error: None,
                    saving: false,
                };
            }
            // That computer let this one in, and it can't be reached to sign in.
            Some("sshFailed" | "tunnelFailed") => {
                flow.step = JoinStep::Failed(approved_unreachable(&name, remote_machine_id));
            }
            Some(state) if ghostex_gx_core::machine_state_is_failure(state) => {
                let (_, reason) = ghostex_gx_core::machine_state_copy(state);
                flow.step = JoinStep::Failed(JoinFailure {
                    title: format!("Can't sign in to {name}"),
                    message: message
                        .or_else(|| reason.map(str::to_string))
                        .unwrap_or_else(|| "The connection didn't work.".to_string()),
                    fix: JoinFix::Reconnect(remote_machine_id),
                    ssh_details: false,
                });
            }
            // Installing gxserver there takes as long as it takes; a sign-in that only waits
            // stops at `SIGN_IN_PATIENCE` (CDXC:RemotePairing 2026-12-06 at `approved_unreachable`).
            Some("installing" | "downloadingRemoteServerPackage") => {}
            _ if since.elapsed() >= SIGN_IN_PATIENCE => {
                flow.step = JoinStep::Failed(approved_unreachable(&name, remote_machine_id));
            }
            _ => {}
        }
        cx.notify();
    }

    /// Connect both ways moved on a step, or ended.
    pub(crate) fn connect_back_progress(
        &mut self,
        result: Result<Option<BackStep>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        let JoinStep::ConnectingBack {
            remote_machine_id, ..
        } = &flow.step
        else {
            return;
        };
        let remote_machine_id = remote_machine_id.clone();
        let name = flow.computer_name.clone();
        flow.step = match result {
            Ok(Some(step)) => JoinStep::ConnectingBack {
                remote_machine_id,
                step,
            },
            Ok(None) => JoinStep::BothWays,
            // That computer hasn't let this app manage it yet: the message says where to approve
            // "Let <this computer> manage <that computer>?" (link_computers::ask_refusal), and
            // says it whole, the card's two sentences.
            Err(message) if message.contains("approve \"Let ") => JoinStep::Failed(JoinFailure {
                title: "One approval needed".to_string(),
                message,
                fix: JoinFix::ConnectBackAgain(remote_machine_id),
                ssh_details: false,
            }),
            Err(message) => JoinStep::Failed(JoinFailure {
                title: if message.starts_with("Update Ghostex on") {
                    format!("Update Ghostex on {name}")
                } else {
                    "Connected one way".to_string()
                },
                message: format!(
                    "You can still open {name}. The return connection needs attention. {message}"
                ),
                fix: JoinFix::ConnectBackAgain(remote_machine_id),
                ssh_details: false,
            }),
        };
        cx.notify();
    }

    // ---- actions ---------------------------------------------------------------------------------

    /// Connect: pairs this computer with the one whose code is in the box.
    pub(crate) fn join(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.join.is_some() {
            return;
        }
        let code = self
            .computer_inputs
            .code
            .read(cx)
            .value()
            .trim()
            .to_string();
        if code.is_empty() {
            self.code_error = Some("Paste the other computer's code first.".to_string());
            cx.notify();
            return;
        }
        if self
            .code
            .as_ref()
            .is_some_and(|own| own.text.trim() == code)
        {
            self.code_error = Some(
                "That is this computer's own code. Paste the code the other computer shows."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let Some(target) = join_target(&code) else {
            self.code_error = Some(
                "That isn't a computer's code. On the other computer, click Connect a Computer and copy its code. If it has no screen, run ghostex computer-code on it."
                    .to_string(),
            );
            cx.notify();
            return;
        };
        self.start_return = self.both_ways;
        self.brings_in = true;
        self.brought_in = None;
        self.join = Some(JoinFlow {
            computer_name: target.name.clone(),
            target: Some(target),
            step: JoinStep::Asking,
            looks_after: false,
            manage_words: None,
            manage_failure: None,
            handover: None,
            tunnel_only: false,
        });
        cx.notify();
        (self.host)(ConnectDeviceCommand::JoinComputer { code }, cx);
    }

    /// The preview binary's `computer-*` states: `code` pasted and Connect pressed.
    #[allow(dead_code)]
    pub(crate) fn preview_join(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.join.is_some() {
            return;
        }
        let code = code.to_string();
        self.computer_inputs
            .code
            .update(cx, |input, cx| input.set_value(code, window, cx));
        self.join(window, cx);
    }

    /// The preview binary's `refused-headless` state: the Headless server tab picked.
    #[allow(dead_code)]
    pub(crate) fn preview_headless_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_computer_tab(ComputerTab::Headless, window, cx);
    }

    /// The preview binary's `computer-both` state: Connect both ways pressed.
    #[allow(dead_code)]
    pub(crate) fn preview_connect_back(&mut self, cx: &mut Context<Self>) {
        self.connect_back(cx);
    }

    fn start_join_polling(&mut self, cx: &mut Context<Self>) {
        if self.join_polling.is_some() {
            return;
        }
        self.join_polling = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(JOIN_POLL_EVERY).await;
                let Ok(keep_going) = this.update(cx, |this, cx| this.poll_join(cx)) else {
                    break;
                };
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// One ask about the pairing or the sign-in; `false` once nothing is in flight any more.
    fn poll_join(&mut self, cx: &mut Context<Self>) -> bool {
        let command = match self.join.as_ref().map(|flow| &flow.step) {
            Some(JoinStep::Waiting { pending_id, .. }) => ConnectDeviceCommand::JoinStatus {
                pending_id: pending_id.clone(),
            },
            Some(JoinStep::SigningIn {
                remote_machine_id, ..
            }) => ConnectDeviceCommand::ReadSignIn {
                remote_machine_id: remote_machine_id.clone(),
            },
            Some(JoinStep::Asking | JoinStep::NeedsPassword { .. }) => return true,
            _ => {
                self.join_polling = None;
                return false;
            }
        };
        if !self.join_poll_in_flight {
            self.join_poll_in_flight = true;
            (self.host)(command, cx);
        }
        true
    }

    pub(crate) fn submit_password(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        let JoinStep::NeedsPassword {
            remote_machine_id,
            saving: false,
            ..
        } = &flow.step
        else {
            return;
        };
        let remote_machine_id = remote_machine_id.clone();
        let user = self
            .computer_inputs
            .user
            .read(cx)
            .value()
            .trim()
            .to_string();
        let password = self.computer_inputs.password.read(cx).value().to_string();
        if user.is_empty() || password.is_empty() {
            flow.step = JoinStep::NeedsPassword {
                remote_machine_id,
                error: Some("Enter the username and password you sign in with there.".to_string()),
                saving: false,
            };
            cx.notify();
            return;
        }
        flow.step = JoinStep::SigningIn {
            remote_machine_id: remote_machine_id.clone(),
            since: Instant::now(),
        };
        self.stale_failure_polls = STALE_FAILURE_POLLS;
        self.start_join_polling(cx);
        cx.notify();
        (self.host)(
            ConnectDeviceCommand::SubmitPassword {
                remote_machine_id,
                user,
                password,
            },
            cx,
        );
    }

    pub(crate) fn keep_saved_direction(&mut self) {
        self.start_return = false;
        self.brings_in = false;
    }

    /// A saved machine goes straight to the explicit return action, never the
    /// original pairing call. Merely opening this window cannot sign a request.
    pub(crate) fn show_return_action(&mut self, id: String, name: String) {
        self.start_return = false;
        self.brings_in = false;
        self.join = Some(JoinFlow {
            computer_name: name,
            target: None,
            step: JoinStep::Connected {
                remote_machine_id: id,
            },
            looks_after: false,
            manage_words: None,
            manage_failure: None,
            handover: None,
            tunnel_only: false,
        });
    }

    /// The host brought the computer this window connected in with the others, or not. Returns
    /// whether the window shows it.
    pub(crate) fn joined_others(
        &mut self,
        machine_id: &str,
        done: Result<bool, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let shows = self.join.as_ref().is_some_and(|flow| match &flow.step {
            JoinStep::Connected { remote_machine_id }
            | JoinStep::ConnectingBack {
                remote_machine_id, ..
            } => remote_machine_id == machine_id,
            JoinStep::BothWays => true,
            _ => false,
        });
        self.brought_in = Some(done);
        cx.notify();
        shows
    }

    /// Starts bringing the computer in (CDXC:RemotePairing 2026-12-25 DECISION in
    /// native_sidebar/device_checks/mesh.rs). Only the pairing the user just started here, never
    /// a retry.
    fn bring_in(&mut self, remote_machine_id: String, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.brings_in) {
            self.brought_in = None;
            (self.host)(ConnectDeviceCommand::BringIn { remote_machine_id }, cx);
        }
    }

    /// What the computer can use now, once that is known.
    fn others_line(&self, name: &str) -> Option<Div> {
        Some(self.muted(match self.brought_in.as_ref()? {
            Ok(true) => "It can use all your computers, and they can use it.".to_string(),
            // Its own app does it: there it has others, and this computer has none.
            Ok(false) => ghostex_i18n::tr_args(
                "{name} connects this computer to its others.",
                &[("name", &name)],
            ),
            Err(error) => ghostex_i18n::tr_args(
                "It can’t use your other computers yet. {error}",
                &[("error", error)],
            ),
        }))
    }

    /// How "Fall back to Easy Connect" is on the user's computers now. The switch, as it shows.
    pub(crate) fn easy_is(&mut self, now: EasyPick, cx: &mut Context<Self>) -> EasyPick {
        self.easy.read_again(now);
        cx.notify();
        self.easy
    }

    /// "Fall back to Easy Connect", on every tab that connects a computer.
    pub(super) fn easy_row(&self, cx: &mut Context<Self>) -> AnyElement {
        easy_fallback_row(
            &self.palette,
            "connect-computer-easy",
            self.easy.on,
            false,
            |this: &mut Self, cx| {
                this.easy.flip();
                (this.host.clone())(ConnectDeviceCommand::EasyFallback(this.easy), cx);
            },
            cx,
        )
    }

    /// What connecting a computer gives it, said before the click.
    pub(super) fn agents_line(&self) -> Div {
        self.muted("Agents on it can then use all your computers.")
            .text_size(px(12.0))
    }

    fn both_ways_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let on = self.both_ways;
        let title = "Connect both ways";
        let help = if on {
            "Let the other computer open chats and terminals here too. Each side may ask for approval. New computers normally have Agent access on."
        } else {
            "Only open the other computer from here. Add the return later in Settings → Devices. Existing access stays as it is."
        };
        // Keep the direction visible on the action even with Advanced closed.
        use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
        let more = self.pairing_more;
        let header = h_flex()
            .gap(px(6.))
            .id("pair-disclosure")
            .role(gpui::Role::Button)
            .aria_label(if more {
                "Collapse Advanced"
            } else {
                "Expand Advanced"
            })
            .cursor_pointer()
            .on_press(cx, move |this: &mut Self, _, cx| {
                this.pairing_more = !more;
                this.pairing_info = false;
                cx.notify();
            })
            .child(modal_icon(
                if more {
                    "modals/settings/chevron-down.svg"
                } else {
                    "modals/settings/chevron-right.svg"
                },
                14.,
                p.muted,
            ))
            .child(self.label("Advanced"));
        let mut body = v_flex().gap(px(6.)).w_full().child(header);
        if more {
            let info = modal_icon_button(
                &p,
                "pair-both-info",
                "modals/settings/info-circle.svg",
                17.,
                |this: &mut Self, _, cx| {
                    this.pairing_info = !this.pairing_info;
                    cx.notify();
                },
                cx,
            )
            .aria_label("What Connect both ways does")
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Right, move |window, cx| {
                crate::app::screenshot_mode::tooltip(help).build(window, cx)
            });
            let switch = h_flex()
                .id("pair-both-ways")
                .role(gpui::Role::Switch)
                .aria_toggled(a11y_toggled(on))
                .aria_label(title)
                .switch_row_press(
                    switch_row_wash(p.foreground),
                    false,
                    bind_press(cx, move |this: &mut Self, _window, cx| {
                        this.both_ways = !on;
                        cx.notify();
                    }),
                )
                .child(modal_switch(&p, on, false));
            body = body.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .child(self.label(title))
                    .child(info)
                    .child(div().flex_1())
                    .child(switch),
            );
            if self.pairing_info {
                body = body.child(self.muted(help));
            }
        }
        body.into_any_element()
    }

    fn connect_back(&mut self, cx: &mut Context<Self>) {
        let Some(flow) = self.join.as_mut() else {
            return;
        };
        let remote_machine_id = match &flow.step {
            JoinStep::Connected { remote_machine_id } => remote_machine_id.clone(),
            JoinStep::Failed(JoinFailure {
                fix: JoinFix::ConnectBackAgain(remote_machine_id),
                ssh_details: false,
                ..
            }) => remote_machine_id.clone(),
            _ => return,
        };
        let Some(code) = self.code.as_ref().map(|code| code.text.clone()) else {
            // The code may have expired while the retry was on screen.
            flow.step = JoinStep::Connected { remote_machine_id };
            cx.notify();
            return;
        };
        flow.step = JoinStep::ConnectingBack {
            remote_machine_id: remote_machine_id.clone(),
            step: BackStep::Asking,
        };
        cx.notify();
        (self.host)(
            ConnectDeviceCommand::ConnectBack {
                remote_machine_id,
                code,
            },
            cx,
        );
    }

    pub(super) fn apply_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(JoinStep::Failed(failure)) = self.join.as_ref().map(|flow| flow.step.clone())
        else {
            return;
        };
        match failure.fix {
            JoinFix::NewCode => {
                self.join = None;
                self.join_polling = None;
                self.computer_inputs
                    .code
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            }
            JoinFix::Reconnect(remote_machine_id) => {
                if let Some(flow) = self.join.as_mut() {
                    flow.step = JoinStep::SigningIn {
                        remote_machine_id: remote_machine_id.clone(),
                        since: Instant::now(),
                    };
                }
                self.stale_failure_polls = STALE_FAILURE_POLLS;
                self.start_join_polling(cx);
                cx.notify();
                (self.host)(ConnectDeviceCommand::Reconnect { remote_machine_id }, cx);
            }
            JoinFix::ConnectBackAgain(_) => self.connect_back(cx),
        }
    }

    fn cancel_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(JoinStep::Waiting { pending_id, .. }) =
            self.join.as_ref().map(|flow| flow.step.clone())
        {
            (self.host)(ConnectDeviceCommand::CancelJoin { pending_id }, cx);
        }
        self.join = None;
        self.join_polling = None;
        self.computer_inputs
            .code
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    // ---- drawing ---------------------------------------------------------------------------------

    /// The window's title while a pairing this computer started runs.
    pub(super) fn join_title(&self) -> Option<String> {
        let flow = self.join.as_ref()?;
        let name = &flow.computer_name;
        Some(match &flow.step {
            JoinStep::Asking | JoinStep::SigningIn { .. } => format!("Connecting to {name}"),
            JoinStep::Waiting { pin, .. } => {
                if pin.as_deref().is_some_and(|pin| !pin.trim().is_empty()) {
                    "Check the PIN".to_string()
                } else {
                    "Check the words".to_string()
                }
            }
            JoinStep::NeedsPassword { .. } => format!("Sign in to {name}"),
            JoinStep::Connected { .. } => format!("{name} is connected"),
            JoinStep::ConnectingBack { .. } => "Connecting both ways".to_string(),
            JoinStep::BothWays => format!("{name} is connected"),
            JoinStep::Failed(failure) => failure.title.clone(),
        })
    }

    pub(super) fn label(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(self.palette.foreground))
            .child(text.into())
    }

    fn or_divider(&self) -> AnyElement {
        let p = self.palette;
        let rule = || div().flex_1().h(px(1.0)).bg(hsla(p.hairline));
        h_flex()
            .w_full()
            .gap(px(10.0))
            .items_center()
            .child(rule())
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child("or"),
            )
            .child(rule())
            .into_any_element()
    }

    /// The three tabs over the computer's pane: Code, Headless server and SSH details.
    fn computer_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let items = [
            ModalSegmentedItem {
                icon: None,
                label: "Code",
            },
            ModalSegmentedItem {
                icon: None,
                label: "Headless server",
            },
            ModalSegmentedItem {
                icon: None,
                label: "SSH details",
            },
        ];
        modal_segmented_control(
            &p,
            "connect-computer-tabs",
            &items,
            self.computer_tab.index(),
            |this: &mut Self, index, window, cx| {
                this.set_computer_tab(ComputerTab::from_index(index), window, cx);
            },
            cx,
        )
    }

    /// The Connect a computer pane: its tabs, and the picked tab's content.
    pub(super) fn computer_way(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = self.computer_tabs(cx);
        let content = match self.computer_tab {
            ComputerTab::Code => self.code_tab(window, cx),
            ComputerTab::Headless => self.headless_tab(window, cx),
            ComputerTab::Ssh => self.ssh_tab(window, cx),
        };
        v_flex()
            .w_full()
            .gap(px(14.0))
            .child(tabs)
            .child(content)
            .into_any_element()
    }

    /// The box for the other computer's code with Connect (shared by the Code and Headless server
    /// tabs, so a code pasted on one stays when the tab changes).
    fn paste_row(&mut self, ready: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // The other computer's pasted code is a pairing secret: dots while broadcasting.
        super::super::settings_modal::tabs::remote::mask_input_while_broadcasting(
            &self.computer_inputs.code,
            window,
            cx,
        );
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(self.label("The other computer's code"))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(modal_text_input(
                        &p,
                        &self.computer_inputs.code,
                        !ready,
                        window,
                        cx,
                    )))
                    .child(div().flex_shrink_0().child(modal_action_button(
                        &p,
                        "connect-computer-connect",
                        if self.both_ways {
                            "Connect both ways"
                        } else {
                            "Connect one way"
                        },
                        None,
                        ModalButtonTone::Primary,
                        !ready,
                        |this: &mut Self, window, cx| this.join(window, cx),
                        cx,
                    ))),
            )
            .children(self.code_error.clone().map(|error| {
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error))
            }))
    }

    /// Code: this computer's code to copy, and the box for the other computer's code.
    fn code_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let ready = self.stage == Stage::Ready && self.code.is_some();
        // Pasting the other computer's code doesn't need this one's (`/api/pairComputer` isn't a
        // door call), so a code this app may not show yet doesn't hold up the box.
        let can_join = self.stage == Stage::Ready;
        let own_code: AnyElement = if ready {
            let mut text = self
                .code
                .as_ref()
                .map(|code| code.text.clone())
                .unwrap_or_default();
            // The code is this computer's pairing secret: Broadcast mode shows none of it, and
            // Copy still copies it (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
            if crate::app::screenshot_mode::screenshot_mode_on() {
                text = "••••••••".to_string();
            }
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(self.label(format!(
                    "{}'s code",
                    crate::host_name::local_computer_name()
                )))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("connect-computer-own-code")
                                .flex_1()
                                .min_w_0()
                                .h(px(MODAL_CONTROL_HEIGHT))
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .rounded(px(MODAL_RADIUS_CONTROL))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .bg(hsla(p.panel))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .font_family(MODAL_MONO_FONT)
                                        .text_size(px(12.0))
                                        .text_color(hsla(p.muted))
                                        .child(text),
                                ),
                        )
                        .child(
                            div().flex_shrink_0().child(modal_action_button(
                                &p,
                                "connect-computer-copy",
                                if self.copied { "Copied" } else { "Copy" },
                                Some(
                                    modal_icon(
                                        if self.copied { ICON_CHECK } else { ICON_COPY },
                                        14.0,
                                        p.foreground,
                                    )
                                    .into_any_element(),
                                ),
                                ModalButtonTone::Neutral,
                                false,
                                |this: &mut Self, _window, cx| this.copy_code(cx),
                                cx,
                            )),
                        ),
                )
                .child(
                    self.muted("Works once, for three minutes.")
                        .text_size(px(12.0)),
                )
                .into_any_element()
        } else {
            self.code_placeholder(120.0, cx)
        };
        let paste = self.paste_row(can_join, window, cx);
        v_flex()
            .w_full()
            .gap(px(14.0))
            .child(own_code)
            .child(self.or_divider())
            .child(paste)
            .child(self.both_ways_control(cx))
            .child(self.easy_row(cx))
            .child(self.agents_line())
            .child(
                self.muted(
                    "Copy one code to the other computer, or paste its code here. Either way works.",
                )
                .text_size(px(12.0)),
            )
            .into_any_element()
    }

    /// One numbered step whose line wraps inside the window.
    fn numbered_step(&self, number: usize, text: &'static str) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .items_start()
            .gap(px(10.0))
            .child(
                div()
                    .mt(px(0.5))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(SharedString::from(number.to_string())),
            )
            .child(self.muted(text).flex_1().min_w_0())
            .into_any_element()
    }

    /// Headless server: a computer with no screen, reached through a terminal, in four steps.
    ///
    /// CDXC:RemotePairing 2026-11-16 DECISION:
    /// User picked variant A on the Headless server page (Q3594, "A. A Headless server tab beside the code"), and on SSH details: "i like ssh details being a tab there". Connect a computer opens on three tabs: Code (this computer's code and the box for the other's), Headless server (what it means, then four steps: gxserver must be running there, run `ghostex computer-code` in its terminal, paste the code it prints, compare the three words and approve there) and SSH details (the address, username and password form, which lives in Settings > Devices's Add a computer). The paste box is the same one on Code and Headless server.
    fn headless_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // The tab never shows this computer's code, so it waits only for Easy Connect to be on.
        let ready = self.stage == Stage::Ready;
        if !ready {
            return self.code_placeholder(120.0, cx);
        }
        let command = h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(MODAL_CONTROL_HEIGHT))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.panel))
                    .font_family(MODAL_MONO_FONT)
                    .text_size(px(12.0))
                    .text_color(hsla(p.foreground))
                    .child(HEADLESS_COMMAND),
            )
            .child(
                div().flex_shrink_0().child(modal_action_button(
                    &p,
                    "connect-computer-copy-command",
                    if self.copied { "Copied" } else { "Copy" },
                    Some(
                        modal_icon(
                            if self.copied { ICON_CHECK } else { ICON_COPY },
                            14.0,
                            p.foreground,
                        )
                        .into_any_element(),
                    ),
                    ModalButtonTone::Neutral,
                    false,
                    |this: &mut Self, _window, cx| this.copy_text(HEADLESS_COMMAND.to_string(), cx),
                    cx,
                )),
            );
        let paste = self.paste_row(ready, window, cx);
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(self.muted(
                "A computer with no screen that you use through a terminal, such as a VPS or a Raspberry Pi. You run one command on it.",
            ))
            .child(self.numbered_step(
                1,
                "Ghostex's server, gxserver, must be running there. Not installed? Use the SSH details tab and Ghostex installs it.",
            ))
            .child(self.numbered_step(2, "In its terminal, run:"))
            .child(command)
            .child(
                self.muted("Add --copy to put the code on that terminal's clipboard too.")
                    .text_size(px(12.0))
                    .line_height(px(17.0)),
            )
            .child(self.numbered_step(3, "Paste the code it prints:"))
            .child(paste)
            .child(self.both_ways_control(cx))
            .child(self.easy_row(cx))
            .child(self.agents_line())
            .child(self.numbered_step(
                4,
                "Compare the 4-character PIN on both screens, then approve: type y in its terminal while it has no owner yet; once it has one, approve in Ghostex on a computer or phone that owns it (its terminal names them).",
            ))
            .into_any_element()
    }

    /// One line of the progress list: done (a check), running (a spinner) or still to come.
    fn progress_row(&self, text: String, state: Option<bool>) -> AnyElement {
        let p = self.palette;
        let mark: AnyElement = match state {
            Some(true) => modal_icon(ICON_STEP_DONE, 16.0, p.success).into_any_element(),
            Some(false) => modal_spinner(p.muted).into_any_element(),
            None => div()
                .size(px(14.0))
                .m(px(1.0))
                .rounded_full()
                .border_1()
                .border_color(hsla(p.hairline))
                .into_any_element(),
        };
        h_flex()
            .w_full()
            .gap(px(10.0))
            .items_center()
            .child(div().w(px(16.0)).flex_shrink_0().child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(if state == Some(true) {
                        p.foreground
                    } else {
                        p.muted
                    }))
                    .child(crate::app::screenshot_mode::masked_string(text)),
            )
            .into_any_element()
    }

    fn progress_list(&self, rows: Vec<(String, Option<bool>)>) -> AnyElement {
        v_flex()
            .w_full()
            .gap(px(8.0))
            .children(
                rows.into_iter()
                    .map(|(text, state)| self.progress_row(text, state)),
            )
            .into_any_element()
    }

    /// The window while a pairing this computer started runs.
    pub(super) fn join_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(flow) = self.join.as_ref() else {
            return div().into_any_element();
        };
        let name = flow.computer_name.clone();
        let this_computer = self.computer_name.clone();
        let manage_words = flow.manage_words.clone();
        let manage_failure = flow.manage_failure.clone();
        let tunnel_only = flow.tunnel_only;
        let step = flow.step.clone();
        let approved = "Approved".to_string();
        let opens = format!(
            "{} can open {name}",
            crate::host_name::local_computer_name()
        );
        match step {
            JoinStep::Asking => v_flex()
                .w_full()
                .gap(px(16.0))
                .child(self.progress_list(vec![
                    (format!("Asking to connect to {name}"), Some(false)),
                    (approved, None),
                    (opens, None),
                ]))
                .into_any_element(),
            JoinStep::Waiting { pin, words, .. } => {
                let has_pin = pin.as_deref().is_some_and(|pin| !pin.trim().is_empty());
                let code_phrase = if has_pin { "this PIN" } else { "these words" };
                v_flex()
                    .w_full()
                    .gap(px(16.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(modal_icon(ICON_COMPUTER, 16.0, p.foreground))
                            .child(name.clone()),
                    )
                    .child(pairing_code_boxes(&p, pin.as_deref(), &words, false))
                    // CDXC:Security 2026-11-17 at `approvers_here` in server/src/server/security_http.rs:
                    // the Approve is wherever {name}'s owners are, not necessarily on its screen.
                    .child(self.muted(format!(
                        "Approve in Ghostex on a computer or phone that owns {name}. It asks \"Let {this_computer} connect to {name}?\" with {code_phrase}. If you ran ghostex computer-code on {name}, its terminal says where, or asks you to type y there."
                    )))
                    .child(self.progress_list(vec![
                        ("Waiting for you to approve".to_string(), Some(false)),
                        (opens, None),
                    ]))
                    .child(modal_footer(vec![modal_action_button(
                        &p,
                        "connect-computer-cancel",
                        "Cancel",
                        None,
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, window, cx| this.cancel_join(window, cx),
                        cx,
                    )]))
                    .into_any_element()
            }
            JoinStep::SigningIn { .. } => v_flex()
                .w_full()
                .gap(px(16.0))
                .child(self.progress_list(vec![
                    (approved, Some(true)),
                    (format!("Signing in to {name}"), Some(false)),
                ]))
                .into_any_element(),
            JoinStep::NeedsPassword { error, saving, .. } => v_flex()
                .w_full()
                .gap(px(14.0))
                .child(self.muted(if tunnel_only {
                    // CDXC:Security 2026-11-17 DECISION at `terminal_may_approve` in
                    // server/src/security/policy.rs: a computer let in from a terminal gets the
                    // connection only, never a key of its own.
                    format!(
                        "{name}'s terminal let this computer connect, so sign in with your own login there once."
                    )
                } else {
                    format!(
                        "{name} runs an older Ghostex, so this computer signs in with its password. Update Ghostex there to skip this next time."
                    )
                }))
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(self.label("Username"))
                        .child(modal_text_input(
                            &p,
                            &self.computer_inputs.user,
                            saving,
                            window,
                            cx,
                        )),
                )
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(self.label("Password"))
                        .child(modal_text_input(
                            &p,
                            &self.computer_inputs.password,
                            saving,
                            window,
                            cx,
                        )),
                )
                .children(error.map(|error| modal_error(&p, error)))
                .child(modal_footer(vec![modal_action_button(
                    &p,
                    "connect-computer-sign-in",
                    "Sign in",
                    None,
                    ModalButtonTone::Primary,
                    saving,
                    |this: &mut Self, window, cx| this.submit_password(window, cx),
                    cx,
                )]))
                .into_any_element(),
            JoinStep::Connected { .. } => v_flex()
                .w_full()
                .gap(px(20.0))
                .child(self.progress_list(vec![
                    (approved, Some(true)),
                    (
                        format!("This computer can open {name}'s chats and terminals"),
                        Some(true),
                    ),
                ]))
                .child(self.muted(format!("Connect both ways lets {name} open this computer’s chats and terminals. Approvals still apply.")).text_size(px(12.5)))
                .when(self.code.is_none() && !self.own_code_needs_ssh(), |v| v.child(self.muted("This computer needs its own pairing code to connect back. Check owner permissions if it doesn’t appear.")))
                .children(self.others_line(&name))
                // The one ask to manage that computer, where its terminal let this one in
                // (CDXC:Security 2026-11-17 DECISION at `terminal_may_approve`).
                .children(manage_words.as_deref().map(|words| match words {
                    "" => self.muted(format!("Asking to manage {name}…")).into_any_element(),
                    "in" => self
                        .muted(format!(
                            "This computer manages {name}: approve its new phones and computers from here."
                        ))
                        .into_any_element(),
                    "failed" => self
                        .muted(match &manage_failure {
                            Some(why) => format!(
                                "This computer couldn't ask to manage {name} ({why}). It can still open it."
                            ),
                            None => format!(
                                "This computer couldn't ask to manage {name}. It can still open it."
                            ),
                        })
                        .into_any_element(),
                    code => {
                        let trimmed = code.trim();
                        let is_pin = trimmed.len() == ghostex_gx_protocol::pairing::PAIRING_PIN_LENGTH
                            && trimmed
                                .chars()
                                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit());
                        v_flex()
                            .w_full()
                            .gap(px(8.0))
                            .child(self.muted(format!(
                                "{name}'s terminal asks \"Let {this_computer} manage {name}?\". Type y there if it shows {}:",
                                if is_pin { "this PIN" } else { "these words" }
                            )))
                            .child(if is_pin {
                                pairing_pin(&p, trimmed, false)
                            } else {
                                pairing_words(
                                    &p,
                                    &trimmed
                                        .split_whitespace()
                                        .map(str::to_string)
                                        .collect::<Vec<_>>(),
                                    false,
                                )
                            })
                            .into_any_element()
                    }
                }))
                // Connect both ways has the other computer connect to this one, which needs SSH
                // access here: while it is off, the window says so and offers Turn on SSH first
                // (CDXC:RemotePairing 2026-11-18 DECISION in connect_device_modal.rs).
                .when(self.own_code_needs_ssh(), |this| {
                    this.child(match &self.ssh {
                        SshAccess::Failed(message) => v_flex()
                            .w_full()
                            .gap(px(8.0))
                            .child(modal_error(&p, message.clone()))
                            .children(self.ssh_run_in_terminal_button(cx))
                            .into_any_element(),
                        _ => self
                            .muted(format!(
                                "To connect both ways, {name} connects to this computer over SSH, which is off here. {}",
                                self.ssh_turn_on_line()
                            ))
                            .text_size(px(12.5))
                            .into_any_element(),
                    })
                    // Linux without an OpenSSH server: its install command to copy (the footer's
                    // button installs it; CDXC:RemotePairing 2026-11-18 in connect_device_modal.rs).
                    .children(self.ssh_install_command_row(cx))
                })
                .child(modal_footer(
                    // Connect both ways sends this computer's code: without one (this app may not
                    // show it yet) the button would do nothing.
                    if self.own_code_needs_ssh() {
                        let busy = self.ssh_busy();
                        let install =
                            self.ssh_server_missing() && self.ssh_server.install_command.is_some();
                        Some(modal_action_button(
                            &p,
                            "connect-computer-turn-on-ssh",
                            match (&self.ssh, install) {
                                (SshAccess::Installing, _) => "Installing SSH…",
                                (SshAccess::TurningOn, _) => "Turning on SSH…",
                                (_, true) => "Install SSH",
                                _ => "Turn on SSH",
                            },
                            busy.then(|| modal_spinner(p.foreground)),
                            ModalButtonTone::Neutral,
                            busy,
                            move |this: &mut Self, _window, cx| {
                                if install {
                                    this.install_ssh(cx)
                                } else {
                                    this.turn_on_ssh(cx)
                                }
                            },
                            cx,
                        ))
                    } else {
                        self.code.is_some().then(|| {
                            modal_action_button(
                                &p,
                                "connect-computer-both-ways",
                                "Connect both ways",
                                None,
                                ModalButtonTone::Neutral,
                                false,
                                |this: &mut Self, _window, cx| this.connect_back(cx),
                                cx,
                            )
                        })
                    }
                    .into_iter()
                        .chain([modal_action_button(
                            &p,
                            "connect-computer-done",
                            "Done",
                            None,
                            ModalButtonTone::Primary,
                            false,
                            |this: &mut Self, window, cx| this.close(window, cx),
                            cx,
                        )])
                        .collect(),
                ))
                .into_any_element(),
            JoinStep::ConnectingBack { step, .. } => {
                let state = |at: BackStep| match (step, at) {
                    (now, at) if now == at => Some(false),
                    (BackStep::Approving, BackStep::Asking)
                    | (BackStep::Adding, BackStep::Asking | BackStep::Approving) => Some(true),
                    _ => None,
                };
                v_flex()
                    .w_full()
                    .gap(px(16.0))
                    .child(self.progress_list(vec![
                        (opens, Some(true)),
                        (
                            format!("Asking {name} to connect back"),
                            state(BackStep::Asking),
                        ),
                        (
                            format!("Approving {name} on this computer"),
                            state(BackStep::Approving),
                        ),
                        (
                            format!("{name} can open {this_computer}"),
                            state(BackStep::Adding),
                        ),
                    ]))
                    .into_any_element()
            }
            JoinStep::BothWays => v_flex()
                .w_full()
                .gap(px(20.0))
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(10.0))
                        .child(
                            div()
                                .mt(px(1.0))
                                .flex_shrink_0()
                                .child(modal_icon(ICON_STEP_DONE, 18.0, p.success)),
                        )
                        .child(
                            self.others_line(&name)
                                .unwrap_or_else(|| {
                                    self.muted(format!("{name} saved {this_computer}."))
                                })
                                .flex_1()
                                .min_w_0(),
                        ),
                )
                .child(modal_footer(vec![modal_action_button(
                    &p,
                    "connect-computer-both-done",
                    "Done",
                    None,
                    ModalButtonTone::Primary,
                    false,
                    |this: &mut Self, window, cx| this.close(window, cx),
                    cx,
                )]))
                .into_any_element(),
            JoinStep::Failed(failure) => v_flex()
                .w_full()
                .gap(px(16.0))
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(10.0))
                        .child(
                            div()
                                .mt(px(1.0))
                                .flex_shrink_0()
                                .child(modal_icon(ICON_ALERT_COMPUTER, 18.0, p.destructive)),
                        )
                        .child(self.muted(failure.message.clone()).flex_1().min_w_0()),
                )
                .child(self.failure_footer(&failure, cx))
                .into_any_element(),
        }
    }
}

/// The computer a pasted code names; `None` for anything but a computer's code with its secret.
pub(crate) fn join_target(code: &str) -> Option<JoinTarget> {
    let (name, address, user, ssh_port) =
        super::super::settings_modal::tabs::remote::easy_connect_join_target(code)?;
    Some(JoinTarget {
        name,
        address,
        user,
        ssh_port,
    })
}

// CDXC:RemotePairing 2026-11-16 DECISION:
// User, on the Connect a Computer gaps page ("Fix all"): this window's words assumed the other
// computer shows a Connect a Computer window, but a server with no screen has only a terminal
// (`ghostex computer-code`, server/src/ghostex_cli/computer_code.rs). The words under the three
// words and every failure that sends the person back to the other computer now name that terminal
// too, in one plain clause, so nothing says "click Approve there" to someone who has no button.
/// How to get a fresh code on the other computer: its window, or its terminal when it has no screen.
fn new_code_hint(name: &str) -> String {
    format!(
        "Copy a new code on {name} and try again. If it has no screen, run ghostex computer-code there again."
    )
}

/// Why `/api/pairComputer` didn't start, in the window's words.
fn start_failure(name: &str, message: &str) -> JoinFailure {
    if message.contains("different PIN")
        || message.contains("different verification code")
        || message.contains("different words")
    {
        return JoinFailure {
            title: "The PIN didn't match".to_string(),
            message: format!(
                "Pairing stopped to keep this computer safe. {}",
                new_code_hint(name)
            ),
            fix: JoinFix::NewCode,
            ssh_details: false,
        };
    }
    if message.contains("expired")
        || message.contains("already used")
        || message.contains("used up")
    {
        return JoinFailure {
            title: "That code ran out".to_string(),
            message: format!(
                "A code works once, for three minutes. {}",
                new_code_hint(name)
            ),
            fix: JoinFix::NewCode,
            ssh_details: false,
        };
    }
    if message.contains("did not answer") || message.contains("tunnel") {
        return JoinFailure {
            title: format!("Can't reach {name}"),
            message: format!(
                "Keep Connect a Computer open on {name} (or ghostex computer-code running, if it has no screen), check both computers are online, then try again."
            ),
            fix: JoinFix::NewCode,
            ssh_details: false,
        };
    }
    JoinFailure {
        title: format!("Can't connect to {name}"),
        message: message.to_string(),
        fix: JoinFix::NewCode,
        ssh_details: false,
    }
}
