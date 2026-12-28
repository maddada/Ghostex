use super::*;

impl PickerDriver<'_> {
    /// CDXC:SessionChat 2026-09-27 DECISION:
    /// User: Codex uses its own "this session only" choice, which Codex 0.157 added to its reasoning lists as `s session`. A session pick highlights the reasoning row with arrows and answers `s`, and succeeds only on Codex's "Model changed to <model> <effort> for this conversation".
    /// A row digit is never used for it (a digit saves the default), nor the Shift+Up/Down reasoning shortcut, whose effect on `~/.codex/config.toml` is unverified.
    /// SEE-ALSO: server/src/session_chat_model_selection.rs read_scope, packages/gx-chat-core/src/menus/picker/model_picker.rs model_picker_supports_session_scope.
    ///
    /// Each press is read back before the next, because Codex can coalesce a burst of keys.
    async fn answer_codex_row_for_session(
        &self,
        step: &str,
        model: &str,
        wanted: &str,
        rows: impl Fn(&str) -> Option<Vec<PickerRow>>,
    ) -> Result<(), DomainStateError> {
        // CDXC:AgentScreenDetection 2026-12-12 WHY: In Codex 0.177.3, selecting Max or Ultra
        // leaves "More reasoning…" highlighted on the next visit. That navigation row has
        // no "s session" hint. Check the actual effort row on the same screen as its hint.
        let highlighted = |screen: &str| {
            let rows = rows(screen)?;
            let from = rows.iter().find(|row| row.selected)?.number;
            let to = rows.iter().find(|row| row_names(row, wanted))?.number;
            Some((from, to, effort_picker_offers_session(screen, model)))
        };
        for _ in 0..CODEX_ROW_STEP_LIMIT {
            let (from, to, offers_session) = self.wait_for(step, highlighted).await?;
            if from == to {
                if !offers_session {
                    return Err(unsupported_selection(
                        "Codex does not offer a session-only choice for this effort. Choose another effort or update Codex.",
                    ));
                }
                return self.write(CODEX_SESSION_KEY).await;
            }
            self.write(if to > from {
                CODEX_ARROW_DOWN
            } else {
                CODEX_ARROW_UP
            })
            .await?;
            self.wait_for(step, |screen| {
                highlighted(screen).filter(|(landed, _, _)| *landed != from)
            })
            .await?;
        }
        Err(dialog_mismatch(
            step,
            "the highlight never reached the row, so it was not applied.",
        ))
    }

    /// CDXC:AgentScreenDetection 2026-12-16 WHY:
    /// GitHub #1690: a model past the visible rows of a long list (or past row 9) has no digit to
    /// type, and reading only the visible rows failed with "Codex's model picker lists <8 models>".
    /// The highlight walks the list with arrows, one read-back per press, until the model is
    /// highlighted, then Enter selects it. Codex wraps at both ends, so coming back to the first
    /// highlighted row means the whole list was seen.
    async fn choose_model_by_arrows(&self, model: &str) -> Result<(), DomainStateError> {
        let selected_text = |screen: &str| {
            model_picker_rows(screen)?
                .into_iter()
                .find(|row| row.selected)
                .map(|row| row.text)
        };
        let mut seen: Vec<String> = Vec::new();
        let mut start: Option<String> = None;
        for _ in 0..CODEX_MODEL_LIST_STEP_LIMIT {
            let rows = self.wait_for("open", model_picker_rows).await?;
            for row in &rows {
                let name = row.text.split(' ').next().unwrap_or_default().to_string();
                if !seen.contains(&name) {
                    seen.push(name);
                }
            }
            let Some(from) = rows.iter().position(|row| row.selected) else {
                return Err(dialog_mismatch("model", "no row is highlighted."));
            };
            let target = rows.iter().position(|row| row_names(row, model));
            if target == Some(from) {
                return self.write(CODEX_SUBMIT).await;
            }
            let current = rows[from].text.clone();
            match start.as_ref() {
                None => start = Some(current.clone()),
                Some(first) if target.is_none() && *first == current => {
                    return Err(unsupported_selection(format!(
                        "Codex's model picker has no {model} in its {} models.",
                        seen.len()
                    )));
                }
                Some(_) => {}
            }
            let up = target.is_some_and(|to| to < from);
            self.write(if up { CODEX_ARROW_UP } else { CODEX_ARROW_DOWN })
                .await?;
            self.wait_for("model", |screen| {
                selected_text(screen).filter(|text| *text != current)
            })
            .await?;
        }
        Err(dialog_mismatch(
            "model",
            "the highlight never reached the model, so it was not applied.",
        ))
    }

    pub(super) async fn run(
        &self,
        plan: &CodexPickerPlan,
    ) -> Result<CodexPickOutcome, DomainStateError> {
        let mut error = match self.drive(plan).await {
            Ok(outcome) => return Ok(outcome),
            Err(error) => error,
        };
        if error.code == "agentBusy" || (self.cancelled)() {
            return Err(error);
        }
        if error.code == "timeout" && plan.session_only {
            if let Some((model, effort)) = live_codex_pick(self.zmx_name).await {
                if model == plan.model && effort == plan.effort {
                    return Ok(CodexPickOutcome::Applied);
                }
                error.message.push_str(&format!(
                    " Codex shows {model} {effort}. You requested {} {}. Choose the model and effort to use for this session.",
                    plan.model, plan.effort,
                ));
            }
        }
        self.cancel_dialog().await;
        Err(error)
    }

    async fn drive(&self, plan: &CodexPickerPlan) -> Result<CodexPickOutcome, DomainStateError> {
        // Re-checked here, one instant before the first keystroke, because the
        // handler's check ran before this job reached the front of the queue.
        let screen = crate::session_chat_send::capture_session_terminal_text_vt(self.zmx_name)
            .await
            .ok_or_else(|| {
                session_not_running(
                    "The session's screen could not be read, so the model was not changed.",
                )
            })?;
        let composer = crate::session_chat_composer::detect_session_chat_composer_readiness(
            Some("codex"),
            &screen,
            None,
        );
        if composer.state != crate::session_chat_composer::SessionChatComposerState::Ready {
            return Err(input_box_refusal(
                &composer,
                "Codex is not showing its input box, so the model was not changed.",
            ));
        }

        if !empty_codex_input(&screen) {
            return Err(agent_busy(
                "Waiting for an empty Codex input box before changing the model.",
            ));
        }

        let selection = detect_session_chat_selection(SessionChatOptionAgent::Codex, &screen)
            .ok_or_else(|| {
                state_unreadable(
                    "Codex's current model could not be read, so its settings were not changed.",
                )
            })?;
        // A footer that names no effort (`<model> default`, or a /statusline with the model name
        // only) relies on a fresh change line to confirm the effort; whenever the confirmation
        // screen's footer does name an effort, require it to match `plan.effort`.
        let changed_before =
            changed_line_count(&screen, &plan.model, &plan.effort, plan.session_only);
        let session_changes_before = (!plan.session_only)
            .then(|| changed_line_count(&screen, &plan.model, &plan.effort, true));
        if selection
            .model
            .as_ref()
            .is_some_and(|model| model.value == plan.model)
        {
            // Codex with no `model_reasoning_effort` set (a fresh install) paints `<model> default`,
            // which names no effort: the `/model` list below picks the model and effort rows
            // explicitly instead of failing the pick as unreadable.
            if let Some(effort) = selection.effort.as_ref() {
                // Only a session-only pick can short-circuit on the current footer: a default pick
                // must still go through `/model` so Codex saves it as its default even when the
                // session temporarily matches.
                if plan.session_only && effort.value == plan.effort {
                    return Ok(CodexPickOutcome::Applied);
                }
                // A session pick always goes through the list's `s`: the reasoning shortcut is not
                // known to leave the saved default alone.
                if !plan.session_only
                    && effort.value != plan.effort
                    && !matches!(plan.effort.as_str(), "max" | "ultra")
                {
                    self.change_effort(plan, &effort.value).await?;
                    return Ok(CodexPickOutcome::Applied);
                }
            }
        }

        self.type_command_or_erase(
            SessionChatOptionAgent::Codex,
            "type command",
            CODEX_MODEL_COMMAND,
            CODEX_MODEL_COMMAND,
            |screen| {
                screen_lines(screen)
                    .iter()
                    .rev()
                    .find_map(|line| {
                        line.strip_prefix(CODEX_CURSOR)
                            .or_else(|| line.strip_prefix(CODEX_ULTRA_CURSOR))
                    })
                    .is_some_and(|text| text.trim() == CODEX_MODEL_COMMAND)
                    .then_some(())
            },
        )
        .await?;
        self.write(CODEX_SUBMIT).await?;

        let model_rows = self.wait_for("open", model_picker_rows).await?;
        match model_rows.iter().find(|row| row_names(row, &plan.model)) {
            Some(row) if (1..=9).contains(&row.number) => {
                self.write(&row_key(row, "model")?).await?
            }
            _ => self.choose_model_by_arrows(&plan.model).await?,
        }

        let effort_label = effort_row_label(&plan.effort)
            .ok_or_else(|| invalid_params(format!("Unknown Codex effort {}.", plan.effort)))?;
        let effort_rows = self
            .wait_for("effort", |screen| effort_picker_rows(screen, &plan.model))
            .await?;
        if let Some(row) = effort_rows.iter().find(|row| row_names(row, effort_label)) {
            if plan.session_only {
                self.answer_codex_row_for_session("effort", &plan.model, effort_label, |screen| {
                    effort_picker_rows(screen, &plan.model)
                })
                .await?;
            } else {
                self.write(&row_key(row, "effort")?).await?;
            }
        } else if let Some(more) = effort_rows
            .iter()
            .find(|row| row.text.starts_with(CODEX_MORE_REASONING_ROW))
        {
            // Max and Ultra sit behind "More reasoning…"; open it and pick there.
            self.write(&row_key(more, "effort")?).await?;
            let row = self
                .wait_for("more reasoning", |screen| {
                    advanced_effort_picker_rows(screen)
                        .and_then(|rows| rows.into_iter().find(|row| row_names(row, effort_label)))
                })
                .await?;
            if plan.session_only {
                self.answer_codex_row_for_session(
                    "more reasoning",
                    &plan.model,
                    effort_label,
                    advanced_effort_picker_rows,
                )
                .await?;
            } else {
                self.write(&row_key(&row, "more reasoning")?).await?;
            }
        } else {
            let listed = effort_rows
                .iter()
                .map(|row| row.text.clone())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(unsupported_selection(format!(
                "Codex's {} offers {listed}, not {effort_label}.",
                plan.model
            )));
        }

        self.wait_for("confirm", |screen| {
            confirm_codex_pick(screen, plan, changed_before, session_changes_before)
        })
        .await
    }
}

/// CDXC:AgentScreenDetection 2026-12-28 WHY:
/// Since Codex 0.178 (`picker_scope` in `tui/src/chatwidget/session_model_selection.rs`), changing effort on the same model in a chat that already had a turn (and Ultra since 0.177.3, or any non-default provider) applies to that chat only and prints `for this session only` / `for this conversation` even when the caller asked for Default. Failing the pick raised a red dot and "Model change failed" although the effort had already changed; returning `AppliedSessionOnly` instead marks the change done for this chat, updates its resume pin without overwriting the saved default, and notes that Codex kept its default.
fn confirm_codex_pick(
    screen: &str,
    plan: &CodexPickerPlan,
    changed_before: usize,
    session_changes_before: Option<usize>,
) -> Option<CodexPickOutcome> {
    let selection = detect_session_chat_selection(SessionChatOptionAgent::Codex, screen)?;
    // Earlier visits can leave the same confirmation line in scrollback, so require a new
    // confirmation line (plus matching effort whenever the footer names one).
    let fresh_change =
        changed_line_count(screen, &plan.model, &plan.effort, plan.session_only) > changed_before;
    let effort_ok = selection
        .effort
        .as_ref()
        .is_none_or(|effort| effort.value == plan.effort);
    if !effort_ok || any_picker_open(screen) || selection.model.as_ref()?.value != plan.model {
        return None;
    }
    if fresh_change {
        return Some(CodexPickOutcome::Applied);
    }
    session_changes_before
        .filter(|before| changed_line_count(screen, &plan.model, &plan.effort, true) > *before)
        .map(|_| CodexPickOutcome::AppliedSessionOnly)
}

fn empty_codex_input(screen: &str) -> bool {
    crate::session_chat_composer::session_chat_composer_input("codex", screen)
        .is_some_and(|input| input.is_empty() && !input.shell_mode && !input.text_unreadable())
}

// CDXC:AgentScreenDetection 2026-12-12 WHY: #1596 timed out at "open" although the
// terminal had already returned to the composer. The model matched but xhigh was
// selected instead of high. Require both values from the live, idle input box.
// Captured transcript lines, the option cache and a model name alone cannot prove it.
async fn live_codex_pick(zmx_name: &str) -> Option<(String, String)> {
    use crate::session_chat_composer::{
        detect_session_chat_composer_readiness, SessionChatComposerState,
    };
    let screen = crate::session_chat_send::capture_session_terminal_text_vt(zmx_name).await?;
    if !empty_codex_input(&screen)
        || any_picker_open(&screen)
        || codex_turn_running(&screen)
        || detect_session_chat_composer_readiness(Some("codex"), &screen, None).state
            != SessionChatComposerState::Ready
    {
        return None;
    }
    let selection = detect_session_chat_selection(SessionChatOptionAgent::Codex, &screen)?;
    Some((selection.model?.value, selection.effort?.value))
}

/// A send behind a failed session pick can observe a late or manual correction.
/// Never drive the picker, dismiss a prompt or write to the terminal on this path.
pub(crate) async fn confirm_failed_pick(
    state: &AppState,
    target: &crate::session_chat_send::SessionChatSendTarget,
    failed: &crate::session_chat_model_selection::PendingModelSelection,
) {
    use crate::session_chat_model_selection as selections;
    let (project, session) = (&target.project_id, &target.session_id);
    let can_check = |current: &Value| {
        failed.can_confirm_from_codex(current)
            && !crate::acp::channel::is_switching(project, session)
            && !crate::agents::draft_agent_switch_in_progress(project, session)
            && !selections::agent_turn_running(current, &chrono::Utc::now().to_rfc3339())
    };
    if !can_check(&target.session) {
        return;
    }
    let Some(_guard) = PickInFlightGuard::claim(project, session) else {
        return;
    };
    let Some((model, effort)) = live_codex_pick(&target.zmx_name).await else {
        return;
    };
    if model != failed.model || effort != failed.effort {
        return;
    }
    let pin = crate::agent_model_pins::ModelPin {
        model,
        effort: Some(effort),
        ..Default::default()
    };
    let confirmed =
        selections::clear_failed_selection_if(state, project, session, |db, pending| {
            if pending.id != failed.id
                || pending.model != failed.model
                || pending.effort != failed.effort
            {
                return false;
            }
            let repository = crate::domain::DomainRepository::new(db, &state.metadata.server_id);
            let Ok(Some(current)) = repository.get_session(project, session) else {
                return false;
            };
            can_check(&current)
                && pending.can_confirm_from_codex(&current)
                && [
                    "/agentId",
                    "/runtimeSettings/agentSessionId",
                    "/runtimeSettings/agentCommand",
                    "/runtimeSettings/accountId",
                ]
                .iter()
                .all(|path| current.pointer(path) == target.session.pointer(path))
                && crate::zmx::provider_zmx_session_name(&current)
                    .ok()
                    .as_ref()
                    == Some(&target.zmx_name)
                && save_resume_pin(&repository, target, &current, "codex", &pin, true).is_ok()
        });
    if confirmed {
        crate::agent_model_pins::record_session_choice(project, session, "codex", pin);
        crate::session_chat_options::schedule_session_chat_option_redetect(
            state,
            project,
            session,
            Some("codex"),
        );
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(model: &str, effort: &str, session_only: bool) -> CodexPickerPlan {
        CodexPickerPlan {
            model: model.to_string(),
            effort: effort.to_string(),
            session_only,
            ..Default::default()
        }
    }

    #[test]
    fn default_pick_applied_for_session_only_succeeds_as_default_kept() {
        let screen = concat!(
            "• Model changed to gpt-6.3-astra medium for this session only\n",
            "\n",
            "› Ask Codex to do anything\n",
            "  gpt-6.3-astra medium · proj · main · Context 5% used\n",
        );
        let default_plan = plan("gpt-6.3-astra", "medium", false);
        assert_eq!(
            confirm_codex_pick(screen, &default_plan, 0, Some(0)),
            Some(CodexPickOutcome::AppliedSessionOnly)
        );
        // Earlier identical change line in scrollback does not confirm a new pick.
        assert_eq!(confirm_codex_pick(screen, &default_plan, 0, Some(1)), None);

        let session_plan = plan("gpt-6.3-astra", "medium", true);
        assert_eq!(
            confirm_codex_pick(screen, &session_plan, 0, None),
            Some(CodexPickOutcome::Applied)
        );
    }

    #[test]
    fn default_pick_for_ultra_conversation_only_and_saved_default_are_distinguished() {
        let ultra_screen = concat!(
            "• Model changed to gpt-6.3-astra ultra for this conversation\n",
            "\n",
            "» Ask Codex to do anything\n",
            "  gpt-6.3-astra ultra\n",
        );
        assert_eq!(
            confirm_codex_pick(
                ultra_screen,
                &plan("gpt-6.3-astra", "ultra", false),
                0,
                Some(0)
            ),
            Some(CodexPickOutcome::AppliedSessionOnly)
        );

        let saved_default_screen = concat!(
            "• Model changed to gpt-6.3-astra medium\n",
            "\n",
            "› Ask Codex to do anything\n",
            "  gpt-6.3-astra medium · proj · main · Context 5% used\n",
        );
        assert_eq!(
            confirm_codex_pick(
                saved_default_screen,
                &plan("gpt-6.3-astra", "medium", false),
                0,
                Some(0)
            ),
            Some(CodexPickOutcome::Applied)
        );
        assert_eq!(
            codex_default_kept_notice("medium"),
            "Effort changed to Medium for this chat. Codex kept its default."
        );
    }
}
