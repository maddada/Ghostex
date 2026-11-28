//! CDXC:AgentProviders 2026-11-28 WHY:
//! Command Code 1.88's `/model <id>` switches the session's model at once and `/effort <level>` sets the reasoning level directly; both also save the choice in `~/.commandcode/config.json` (`model`, `reasoningEffort[<model>]`), which is where a pick is confirmed, because `/model` prints no line of its own and the screen's `# models:` header scrolls away. An effort the model lacks is answered `◼ Unknown effort "<level>". Supported: …` and changes nothing. The command is pasted, not typed, so a typed `/` cannot open Command Code's completion list.
//! SEE-ALSO: server/src/session_chat_commandcode_models.rs (the lineup and the reading), packages/gx-chat-core/src/menus/option_catalog.rs (the menu).

use super::*;

/// Whether Command Code's screen refused `level` (`◼ Unknown effort "<level>". Supported: …`).
fn refused_effort(screen: &str, level: &str) -> bool {
    screen.contains(&format!("Unknown effort \"{level}\""))
}

impl PickerDriver<'_> {
    async fn run_commandcode_command(&self, command: &str) -> Result<(), DomainStateError> {
        self.write(&crate::session_chat_send::wrap_terminal_bracketed_paste_text(command))
            .await?;
        // Let the paste land before Enter, so Enter runs the command instead of ending the paste.
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.write(CODEX_SUBMIT).await
    }

    pub(super) async fn drive_commandcode(
        &self,
        plan: &CodexPickerPlan,
    ) -> Result<(), DomainStateError> {
        use crate::session_chat_commandcode_models::{configured_effort, configured_model};
        if !plan.model.is_empty() && configured_model().as_deref() != Some(plan.model.as_str()) {
            self.composer_ready("command-code").await?;
            self.run_commandcode_command(&format!("/model {}", plan.model))
                .await?;
            self.wait_for("applied Command Code model", |_| {
                (configured_model().as_deref() == Some(plan.model.as_str())).then_some(())
            })
            .await
            .map_err(|_| {
                unsupported_selection(format!(
                    "Command Code did not switch to {}. Check that your plan offers it.",
                    plan.model
                ))
            })?;
        }
        let model = if plan.model.is_empty() {
            configured_model().unwrap_or_default()
        } else {
            plan.model.clone()
        };
        if plan.effort.is_empty() || configured_effort(&model).as_deref() == Some(&plan.effort) {
            return Ok(());
        }
        self.composer_ready("command-code").await?;
        self.run_commandcode_command(&format!("/effort {}", plan.effort))
            .await?;
        let refused = self
            .wait_for("applied Command Code effort", |screen| {
                if refused_effort(screen, &plan.effort) {
                    return Some(true);
                }
                (configured_effort(&model).as_deref() == Some(&plan.effort)).then_some(false)
            })
            .await
            .map_err(|_| {
                unsupported_selection(format!(
                    "Command Code did not set the reasoning effort to {}.",
                    plan.effort
                ))
            })?;
        if refused {
            return Err(unsupported_selection(format!(
                "Command Code's {model} has no {} reasoning effort.",
                plan.effort
            )));
        }
        Ok(())
    }
}
