//! CDXC:AgentProviders 2026-11-30 WHY:
//! Command Code's `/model <id>` switches the session's model at once and `/effort <level>` sets the reasoning level directly (1.88 and 1.93 alike). Both also save the choice in `~/.commandcode/config.json` (`model`, `reasoningEffort[<model>]`), but that file is every session's default, not this session's model: a session keeps the model it started on while another session saves a different one. So a pick is skipped only when this session's own conversation file already records it (`model_change`, `effort_change` and each reply's `model` and `effort`), and it counts as applied when that file records it; `config.json` confirms a pick only for a session that has recorded nothing yet, because Command Code writes the file with its first reply. An unknown model is answered `Unknown model "<id>"` with Command Code's own model list opened, and an effort the model lacks `Unknown effort "<level>". Supported: …`; both change nothing. The command is pasted, not typed, so a typed `/` cannot open Command Code's completion list. This supersedes the 2026-11-28 version, which compared a pick with `config.json` alone, so picking the model another session had saved did nothing here.
//! SEE-ALSO: server/src/session_chat_commandcode_models.rs (the lineup and the reading), packages/gx-chat-core/src/menus/option_catalog.rs (the menu).

use super::*;
use crate::session_chat_commandcode_models::{
    configured_effort, configured_model, transcript_model_and_effort,
};

/// The session's conversation file, where its own model and effort are recorded.
pub(crate) fn plan_transcript(agent: Option<&str>, session: &Value) -> Option<std::path::PathBuf> {
    if agent != Some("command-code") {
        return None;
    }
    crate::session_chat::resolve_session_chat_transcript_path(
        crate::session_chat::SessionChatTranscriptAgent::CommandCode,
        crate::server::read_runtime_text(session, "agentSessionId").as_deref(),
        crate::server::read_runtime_text(session, "agentSessionPath").as_deref(),
    )
}

/// Whether Command Code took the pasted command: its input box is empty again. Until then the
/// command is still being run, and what it saves is not there to read yet.
fn command_taken(screen: &str) -> bool {
    session_chat_composer_input("command-code", screen).is_some_and(|input| input.is_empty())
}

/// The mode Command Code's screen shows, once its input box is ready.
fn commandcode_mode(screen: &str) -> Option<String> {
    if detect_session_chat_composer_readiness(Some("command-code"), screen, None).state
        != SessionChatComposerState::Ready
    {
        return None;
    }
    crate::session_chat_options::detect_session_chat_selection(
        SessionChatOptionAgent::CommandCode,
        screen,
    )?
    .mode
    .map(|mode| mode.value)
}

/// How many rows of `screen` hold `notice`. A notice answers the command just run only when there
/// are more of them than before it: an earlier command's notice can still be on screen.
fn notice_rows(screen: &str, notice: &str) -> usize {
    screen.lines().filter(|line| line.contains(notice)).count()
}

/// CDXC:AgentProviders 2026-12-17 WHY:
/// GitHub #1749: Command Code refuses a slash command while it works ("Cannot run /model while Command Code is working..."), yet keeps its input box ready, so a pick sent mid-turn timed out and was reported as "Check that your plan offers it" (one session logged 298 such tries). A pick now waits while the session's activity says Command Code is working (held by the queue like Codex's, session_chat_queue_runtime/scheduler.rs), and a refusal on screen answers `TURN_RUNNING_CODE`, so the pick goes in once the turn ends and is never shown as a failed change.
const BUSY_REFUSAL: &str = "while Command Code is working";

fn commandcode_working() -> DomainStateError {
    DomainStateError {
        code: crate::session_chat_codex_picker::TURN_RUNNING_CODE,
        message: "Command Code is working, so its settings were not changed while it runs."
            .to_string(),
    }
}

/// What a settings command's wait ended with.
enum CommandOutcome<T> {
    Done(T),
    Busy,
}

impl PickerDriver<'_> {
    async fn run_commandcode_command(&self, command: &str) -> Result<(), DomainStateError> {
        self.write(&crate::session_chat_send::wrap_terminal_bracketed_paste_text(command))
            .await?;
        // Let the paste land before Enter, so Enter runs the command instead of ending the paste.
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.write(CODEX_SUBMIT).await
    }

    async fn commandcode_notice_rows(&self, notice: &str) -> usize {
        self.capture()
            .await
            .map_or(0, |screen| notice_rows(&screen, notice))
    }

    pub(super) async fn drive_commandcode(
        &self,
        plan: &CodexPickerPlan,
    ) -> Result<(), DomainStateError> {
        // The session's own record (`transcript_model_and_effort` reads the file only when it changed).
        let recorded = || {
            plan.commandcode_transcript
                .as_deref()
                .map(transcript_model_and_effort)
                .unwrap_or_default()
        };
        let session_model = recorded().0;
        let switch_model =
            !plan.model.is_empty() && session_model.as_deref() != Some(plan.model.as_str());
        let set_effort = !plan.effort.is_empty()
            && (switch_model || recorded().1.as_deref() != Some(plan.effort.as_str()));
        if (switch_model || set_effort) && plan.agent_working {
            return Err(commandcode_working());
        }
        if switch_model {
            self.composer_ready("command-code").await?;
            let unknown = format!("Unknown model \"{}\"", plan.model);
            let unknown_before = self.commandcode_notice_rows(&unknown).await;
            let busy_before = self.commandcode_notice_rows(BUSY_REFUSAL).await;
            self.run_commandcode_command(&format!("/model {}", plan.model))
                .await?;
            let applied = self
                .wait_for("applied Command Code model", |screen| {
                    if notice_rows(screen, BUSY_REFUSAL) > busy_before {
                        return Some(CommandOutcome::Busy);
                    }
                    if notice_rows(screen, &unknown) > unknown_before {
                        return Some(CommandOutcome::Done(false));
                    }
                    let model = recorded().0.or_else(configured_model);
                    (command_taken(screen) && model.as_deref() == Some(plan.model.as_str()))
                        .then_some(CommandOutcome::Done(true))
                })
                .await
                .map_err(|_| {
                    unsupported_selection(format!(
                        "Command Code did not switch to {}. Check that your plan offers it.",
                        plan.model
                    ))
                })?;
            let CommandOutcome::Done(applied) = applied else {
                return Err(commandcode_working());
            };
            if !applied {
                // Command Code opened its own model list on the unknown name; close it, so the
                // next message reaches the input box.
                self.write(SESSION_CHAT_INTERRUPT).await?;
                return Err(unsupported_selection(format!(
                    "Command Code does not know the model {}.",
                    plan.model
                )));
            }
        }
        let model = if plan.model.is_empty() {
            session_model.or_else(configured_model).unwrap_or_default()
        } else {
            plan.model.clone()
        };
        // A model switch also moves the session to that model's saved level, so the level is set
        // again after one instead of trusting what the file recorded before it.
        if plan.effort.is_empty()
            || (!switch_model && recorded().1.as_deref() == Some(plan.effort.as_str()))
        {
            return Ok(());
        }
        self.composer_ready("command-code").await?;
        let unknown = format!("Unknown effort \"{}\"", plan.effort);
        let unknown_before = self.commandcode_notice_rows(&unknown).await;
        let busy_before = self.commandcode_notice_rows(BUSY_REFUSAL).await;
        self.run_commandcode_command(&format!("/effort {}", plan.effort))
            .await?;
        let refused = self
            .wait_for("applied Command Code effort", |screen| {
                if notice_rows(screen, BUSY_REFUSAL) > busy_before {
                    return Some(CommandOutcome::Busy);
                }
                if notice_rows(screen, &unknown) > unknown_before {
                    return Some(CommandOutcome::Done(true));
                }
                let effort = recorded().1.or_else(|| configured_effort(&model));
                (command_taken(screen) && effort.as_deref() == Some(plan.effort.as_str()))
                    .then_some(CommandOutcome::Done(false))
            })
            .await
            .map_err(|_| {
                unsupported_selection(format!(
                    "Command Code did not set the reasoning effort to {}.",
                    plan.effort
                ))
            })?;
        let CommandOutcome::Done(refused) = refused else {
            return Err(commandcode_working());
        };
        if refused {
            return Err(unsupported_selection(format!(
                "Command Code's {model} has no {} reasoning effort.",
                plan.effort
            )));
        }
        Ok(())
    }

    /// Runs `/mode <mode>` and waits for the screen to show that mode.
    async fn commandcode_mode_command(&self, mode: &str) -> Result<(), DomainStateError> {
        self.composer_ready("command-code").await?;
        self.run_commandcode_command(&format!("/mode {mode}"))
            .await?;
        self.wait_for("mode change", |screen| {
            (command_taken(screen) && commandcode_mode(screen).as_deref() == Some(mode))
                .then_some(())
        })
        .await
        .map_err(|_| {
            unsupported_selection(format!("Command Code did not switch to its {mode} mode."))
        })
    }

    /// CDXC:SessionChat 2026-11-30 WHY:
    /// Command Code's Shift+Tab walks default → accept edits → plan → bypass, so reaching a mode by pressing it passed through the ones in between: Plan to Default went through Bypass, and Default to Plan through Accept edits, each live for a moment (and a mode change answers a permission prompt that is waiting). `/mode <name>` (in Command Code since 1.0.0) jumps straight to Default, Plan or Accept edits and changes nothing else. It refuses Bypass, which Command Code takes from Shift+Tab alone; Bypass is one press after Plan, so the pick goes to Plan first and presses once, with the input box ready so the press cannot answer a prompt. A Command Code that does not take `/mode` leaves the pick refused; the modes are never walked.
    /// SEE-ALSO: `mode_needs_owner` in session_chat_model_selection.rs (who may pick Accept edits and Bypass).
    pub(super) async fn drive_commandcode_mode(
        &self,
        plan: &CodexPickerPlan,
    ) -> Result<(), DomainStateError> {
        let Some(target) = plan.options.mode.as_deref() else {
            return Ok(());
        };
        let screen = self
            .option_screen(SessionChatOptionAgent::CommandCode)
            .await?;
        let current = commandcode_mode(&screen)
            .ok_or_else(|| state_unreadable("Ghostex could not read the agent's current mode."))?;
        if current == target {
            return Ok(());
        }
        if target != "bypass" {
            return self.commandcode_mode_command(target).await;
        }
        if current != "plan" {
            self.commandcode_mode_command("plan").await?;
        }
        self.composer_ready("command-code").await?;
        self.write(crate::session_chat_send::SESSION_CHAT_SHIFT_TAB)
            .await?;
        let reached = self
            .wait_for("mode change", |screen| {
                commandcode_mode(screen).filter(|mode| mode != "plan")
            })
            .await?;
        if reached != "bypass" {
            return Err(unsupported_selection(
                "Command Code does not offer Bypass in this session.",
            ));
        }
        Ok(())
    }
}
