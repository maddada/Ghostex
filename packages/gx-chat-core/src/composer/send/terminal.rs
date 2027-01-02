//! Draft handoff, interrupt and keystrokes for the terminal.

use super::*;

/// `handoff`: the draft is parked here and handed to the terminal.
pub fn handoff(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
) -> Vec<Effect> {
    crate::composer::draft_sync::cancel_pending_push(state);
    let submission = Submission {
        text: text.to_string(),
        version: version.clone(),
        mode: SubmissionMode::Send,
        cancelled: false,
        image_paths: Vec::new(),
        phases: vec![
            SendPhase::WriteDraft,
            SendPhase::PushDraft,
            SendPhase::ParkDraft,
        ],
        request: None,
        storage: None,
        pending_id: None,
        marker: None,
        refresh_after_send: false,
        handoff: true,
        awaiting_gate: false,
        drawn: true,
        send_request_id: None,
        interrupt: false,
        draft_unsaved: false,
        typed: None,
        auto_compact: false,
        attaching: None,
        retry: None,
        slow: false,
        unanswered_since: None,
        sent_at_ms: context.now_millis(),
        tried: false,
        past_held: false,
        resend: false,
        unsend: None,
        start_paused: false,
        pairing: crate::session::computer::pairing(state),
    };
    // The head phase writes the unsubmitted record a handoff parks from.
    start_or_wait(state, context, submission)
}

/// `receiveHandoff`: a draft arrives from the terminal or from another client.
///
/// The disposition is decided here rather than by the host: `classifyDraftHandoff` is a pure rule
/// and the core already holds the stored entry and the composer's current text, so the host's job
/// is only the durable write and the recovery checkpoint it keeps anyway.
pub fn receive_handoff(
    state: &mut ChatState,
    context: &ChatContext,
    handoff_id: &str,
    content: &str,
    current: &str,
    version: Option<crate::composer::queue::DraftVersion>,
) -> Vec<Effect> {
    if state
        .composer
        .receiving_handoffs
        .iter()
        .any(|id| id == handoff_id)
    {
        return Vec::new();
    }
    let consumed = version
        .as_ref()
        .is_some_and(|version| is_consumed(state, version));
    state
        .composer
        .receiving_handoffs
        .push(handoff_id.to_string());
    let mut effects = Vec::new();
    if !state
        .composer
        .received_handoffs
        .iter()
        .any(|id| id == handoff_id)
        && !consumed
    {
        let stored = state
            .composer
            .stored_draft
            .as_ref()
            .map(|record| StoredDraft {
                text: record.text.clone(),
                version: record.version.clone(),
                parked: record.parked,
            });
        let parked = state
            .composer
            .stored_draft
            .as_ref()
            .is_some_and(|record| record.parked);
        let disposition =
            classify_draft_handoff(content, version.as_ref(), current, stored.as_ref(), parked);
        match disposition {
            HandoffDisposition::Conflict => {
                // The bar now offers this transfer, which the synced-draft rule must not withdraw.
                state.composer.draft_sync.offered_at = None;
                state.composer.incoming_draft = Some(crate::document::IncomingDraft {
                    content: content.to_string(),
                    version: match serde_json::to_value(&version) {
                        Ok(Value::Null) | Err(_) => ghostex_gx_protocol::Tri::Absent,
                        Ok(value) => ghostex_gx_protocol::Tri::Value(value),
                    },
                    extra: Default::default(),
                });
            }
            HandoffDisposition::Accept => {
                let record = StoredDraftRecord {
                    text: content.to_string(),
                    updated_at: Some(context.now_millis() as f64),
                    version: version.clone(),
                    submitted: false,
                    parked: false,
                };
                state.composer.stored_draft = Some(record);
                effects.push(Effect::HostAction {
                    action: "draftReceived".to_string(),
                    params: Box::new(json!({
                        "content": content,
                        "version": version,
                        "previous": current,
                    })),
                });
            }
            HandoffDisposition::Current => {}
        }
        state
            .composer
            .received_handoffs
            .push(handoff_id.to_string());
    }
    // One host round trip whatever the disposition: `composer('receive')` always writes the
    // recovery checkpoint and flushes the save outbox before it answers.
    effects.insert(
        0,
        Effect::WriteStorage {
            key: operation_key(state, DRAFT_RECEIVE_STORE),
            value: Some(
                json!({ "text": content, "version": version, "current": current }).to_string(),
            ),
            durable: true,
        },
    );
    let request_id = state.core.allocate_request_id();
    state.composer.handoff_acknowledgement = Some((request_id, handoff_id.to_string()));
    effects.push(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AcknowledgeSessionChatDraftHandoff,
        params: Box::new(json!({ "handoffId": handoff_id })),
    });
    effects
}

/// The acknowledgement answered: the transfer is over on both sides.
pub fn settle_handoff_acknowledgement(
    state: &mut ChatState,
    request_id: u64,
) -> Option<Vec<Effect>> {
    let (pending, handoff_id) = state.composer.handoff_acknowledgement.clone()?;
    if pending != request_id {
        return None;
    }
    state.composer.handoff_acknowledgement = None;
    state
        .composer
        .receiving_handoffs
        .retain(|id| id != &handoff_id);
    Some(vec![Effect::HostAction {
        action: "draftHandoffToChatComplete".to_string(),
        params: Box::new(json!({ "handoffId": handoff_id })),
    }])
}

/// The timer that ends a first Escape's wait for its confirmation.
pub const INTERRUPT_CONFIRM_TIMER: &str = "composer.interruptConfirm";

/// The timer that takes the red "Agent was interrupted" toast down.
pub const INTERRUPTED_TOAST_TIMER: &str = "composer.interruptedToast";

/// Escape: cancel a send that has not left, then ask the agent to stop.
///
/// `confirm` is the renderer's "Press Escape twice to interrupt" setting.
///
/// CDXC:SessionChat 2026-09-30 DECISION:
/// User: "hitting Escape once, if it's going to interrupt, [should] show a toast at the bottom of the chat view ... saying, 'Press Escape again to interrupt.'" A second Escape within 2 seconds interrupts; a Settings toggle (`sessionChatConfirmEscapeInterrupt`, on by default) turns it off so the first Escape interrupts. Only an Escape that would stop a working agent waits: closing a terminal dialog, or an idle agent, stays one press.
pub fn interrupt(state: &mut ChatState, context: &ChatContext, confirm: bool) -> Vec<Effect> {
    if confirm
        && !state.composer.interrupt_confirm_armed
        && cancellable_dialog(state).is_none()
        && crate::session::working::is_working(state)
    {
        state.composer.interrupt_confirm_armed = true;
        state.core.timers.arm(
            INTERRUPT_CONFIRM_TIMER,
            context.now_ms,
            crate::composer::policy::INTERRUPT_CONFIRM_WINDOW_MS as f64,
        );
        state.core.request_publish();
        return Vec::new();
    }
    if std::mem::take(&mut state.composer.interrupt_confirm_armed) {
        state.core.timers.cancel(INTERRUPT_CONFIRM_TIMER);
        state.core.request_publish();
    }
    // Stop: a message still waiting out its Unsend never leaves, so it is the chat box's again.
    let mut unsent = crate::composer::unsend::unsend_all(state);
    unsent.extend(crate::composer::unsend::drop_leaving_copies(state));
    let mut parked = false;
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.cancelled = true;
        // A send still waiting for its pictures has nothing in flight to notice the cancel either.
        // Nor has one waiting to go again after a failure.
        parked = submission.awaiting_gate
            || submission.attaching.is_some()
            || (submission.retry.is_some() && submission.request.is_none());
    }
    for waiting in &mut state.composer.waiting {
        waiting.cancelled = true;
    }
    // A send parked behind the gate has no answer coming to notice the cancel, so it ends here.
    let mut effects = unsent;
    // One whose host waits for the connection does not go out when that comes.
    effects.extend(crate::session::computer::give_up_send(state));
    if parked {
        effects.extend(run_head(state, context));
    }
    // CDXC:SessionChat 2026-09-08 DECISION:
    // User: Escape closing /usage or a similar dialog must not report "Interrupted the agent" when
    // no turn was interrupted. The dialog's cancel lane verifies the live screen and avoids the
    // stop lane's queue cancellation and activity reset.
    if let Some(dialog) = cancellable_dialog(state) {
        // Closing is optimistic, like the card's Close button (questions/actions.rs `closes_dialog`).
        state.questions.answered_notice_key = state.questions.active_notice_key.clone();
        state.core.request_publish();
        let request_id = state.core.allocate_request_id();
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::AnswerSessionChatPrompt,
            params: Box::new(json!({
                "kind": "terminalDialog",
                "dialogId": dialog,
                "dialogAction": "cancel",
            })),
        });
        return effects;
    }
    // CDXC:SessionChat 2026-10-01 DECISION:
    // User: "when the user interrupts show a red one that says 'Agent was interrupted' same spot and look as the 'Press escape again..' one". Raised by every interrupt that stopped a working turn (Escape or the Stop button, desktop and phone), for 2 seconds.
    if sends::begin_interrupt(state, context) {
        raise_interrupted_toast(state, context);
        crate::extras::composer_cards::note_stop(state, context);
    }
    let request_id = state.core.allocate_request_id();
    effects.push(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::InterruptSessionChat,
        params: Box::new(json!({})),
    });
    effects
}

/// The open terminal dialog's id, when it offers a cancel action.
fn cancellable_dialog(state: &ChatState) -> Option<String> {
    let dialog = state.session.terminal_notice.as_ref()?.get("dialog")?;
    let offers_cancel = dialog
        .get("actions")
        .and_then(Value::as_array)
        .is_some_and(|actions| {
            actions
                .iter()
                .any(|action| action.as_str() == Some("cancel"))
        });
    offers_cancel
        .then(|| dialog.get("id").and_then(Value::as_str))
        .flatten()
        .map(str::to_string)
}

/// `sendKey`: a raw keystroke, with its marker recorded only after the write is accepted.
pub fn send_key(state: &mut ChatState, key: &str, marker: &str) -> (Option<u64>, Vec<Effect>) {
    // `transport.sendKey` is optional and `chat.sendKey` is only offered when the host has it, so
    // a host without the endpoint drops the keystroke rather than calling something that 404s.
    if !state.menus.can_send_key {
        return (None, Vec::new());
    }
    let request_id = state.core.allocate_request_id();
    state.composer.key_send = Some((request_id, key.to_string(), marker.to_string()));
    (
        Some(request_id),
        vec![Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::SendSessionChatMessage,
            params: Box::new(json!({ "key": key })),
        }],
    )
}

/// The keystroke was accepted: a non-empty marker becomes a chat row.
///
/// Multi-key setting adjustments pass an empty marker so their implementation keystrokes do not.
pub fn settle_key_send(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &crate::wire::RpcOutcome,
) -> Option<Vec<Effect>> {
    let (pending, key, marker) = state.composer.key_send.clone()?;
    if pending != request_id {
        return None;
    }
    state.composer.key_send = None;
    match outcome {
        crate::wire::RpcOutcome::Ok { .. } => {
            sends::record_key_marker(state, context, &key, &marker);
        }
        crate::wire::RpcOutcome::Err { message, code, .. } => {
            state.core.fail(message.clone(), code.clone());
        }
    }
    Some(Vec::new())
}
