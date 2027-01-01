use super::*;
use crate::session_chat_queue::SessionChatQueuedPrompt;

fn row(startup_send: bool, age_hours: i64) -> SessionChatQueuedPrompt {
    let created = (Utc::now() - chrono::Duration::hours(age_hours)).to_rfc3339();
    SessionChatQueuedPrompt {
        id: "Q1".to_string(),
        text: "<ghostex-page-answers page=\"p\" title=\"T\">…</ghostex-page-answers>".to_string(),
        startup_send,
        image_paths: Vec::new(),
        state: "queued".to_string(),
        error_message: None,
        wait_reason: None,
        wait_label: None,
        send_now: false,
        slow_start: None,
        created_at: created.clone(),
        updated_at: created,
        version: None,
        paused: false,
        comes_back: false,
        send_request_id: None,
        compact_reason: None,
        after_restart: false,
        suggestions: Vec::new(),
        suggestion_edited: false,
        hold_until: String::new(),
    }
}

#[test]
fn a_row_held_for_the_input_box_is_logged_once_after_a_minute() {
    let start = Utc::now();
    let after = |seconds: i64| start + chrono::Duration::seconds(seconds);
    let mut hold = None;
    assert_eq!(input_box_hold_log_due(&mut hold, "Q1", start), (0, false));
    assert_eq!(
        input_box_hold_log_due(&mut hold, "Q1", after(59)),
        (59_000, false)
    );
    assert_eq!(
        input_box_hold_log_due(&mut hold, "Q1", after(60)),
        (60_000, true)
    );
    assert_eq!(
        input_box_hold_log_due(&mut hold, "Q1", after(8 * 3600)),
        (8 * 3600 * 1000, false)
    );
    // The next head row starts its own minute.
    assert_eq!(
        input_box_hold_log_due(&mut hold, "Q2", after(8 * 3600)),
        (0, false)
    );
    assert_eq!(
        input_box_hold_log_due(&mut hold, "Q2", after(8 * 3600 + 60)),
        (60_000, true)
    );
}

#[test]
fn a_delivery_verdict_about_an_earlier_message_fails_no_row() {
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_DELIVERY_FAILED,
        SESSION_CHAT_NOTICE_USAGE_LIMIT,
    };
    let notice = |kind| {
        SessionChatTerminalNotice::new(
            kind,
            SessionChatTerminalNoticeSeverity::Warning,
            SessionChatTerminalNoticeSource::Watchdog,
            "Your message might not have reached the agent",
        )
    };
    assert!(!notice_fails_a_row(&notice(
        SESSION_CHAT_NOTICE_DELIVERY_FAILED
    )));
    assert!(notice_fails_a_row(&notice(SESSION_CHAT_NOTICE_USAGE_LIMIT)));
}

#[test]
fn a_cached_notice_fails_a_row_only_after_a_fresh_read_still_shows_it() {
    let start = Utc::now();
    let after = |ms: i64| start + chrono::Duration::milliseconds(ms);
    let mut check = None;
    assert!(!notice_check_confirmed(&mut check, "Q1", "Trust", start));
    assert!(!notice_check_confirmed(
        &mut check,
        "Q1",
        "Trust",
        after(2_999)
    ));
    assert!(notice_check_confirmed(
        &mut check,
        "Q1",
        "Trust",
        after(3_000)
    ));
    // Another notice, or the same one coming back much later, is read fresh again first.
    assert!(!notice_check_confirmed(
        &mut check,
        "Q1",
        "Login",
        after(4_000)
    ));
    assert!(!notice_check_confirmed(
        &mut check,
        "Q1",
        "Login",
        after(40_000)
    ));
    assert!(notice_check_confirmed(
        &mut check,
        "Q1",
        "Login",
        after(43_000)
    ));
}

#[test]
fn page_answers_and_queued_rows_wake_a_sleeping_session() {
    assert_eq!(
        not_running_head(Some("sleeping"), Some(&row(false, 0))),
        NotRunningHead::HoldAndWake("Q1")
    );
}

#[test]
fn a_held_message_keeps_its_wake_backoff() {
    for lifecycle in [Some("sleeping"), Some("stopped"), None] {
        assert_eq!(
            not_running_head(lifecycle, Some(&row(true, 0))),
            NotRunningHead::CheckWake("Q1")
        );
    }
}

#[test]
fn closed_sessions_and_old_rows_do_not_wake_on_their_own() {
    assert_eq!(
        not_running_head(Some("stopped"), Some(&row(false, 0))),
        NotRunningHead::Wait
    );
    assert_eq!(
        not_running_head(Some("sleeping"), Some(&row(false, 25))),
        NotRunningHead::Wait
    );
    assert_eq!(
        not_running_head(Some("sleeping"), None),
        NotRunningHead::Wait
    );
}

#[test]
fn a_message_sent_during_an_omp_tool_approval_waits_for_the_answer() {
    // An open approval that shows its request is a permission card with rows, so a send meets
    // the chat's "Answer it in chat before sending" refusal (`is_answerable`, send.rs; checked in
    // session_chat_tests/omp_tool_approval.rs). With a message typed into it in OMP's terminal it
    // is the card that passes keys through.
    for screen in [
        include_str!("../session_chat_tests/fixtures/omp-tool-approval-draft-pi.txt"),
        include_str!("../session_chat_tests/fixtures/omp-tool-approval-draft-box.txt"),
    ] {
        let notice =
            crate::session_chat_notice::classify_session_chat_terminal_notice(Some("omp"), screen)
                .expect("the approval with a draft is a notice");
        let reason = startup_notice_wait(&notice).expect("the row waits for the approval");
        // The row says the agent waits for the user, not that its input box is unreadable,
        // and the input-box ladder (redraws, "send anyway", the five-minute "box gone"
        // words and the watchdog) leaves it alone.
        assert_eq!(reason.text(), "Answer the agent’s question first.");
        assert!(!reason.is_input_box());
        assert!(!reason.escalates());
    }
}

/// A standing question card holds the queue (also once its attention was acknowledged) while
/// the screen shows the question, and lets go when the screen shows the input box instead.
#[test]
fn a_question_card_holds_the_queue_until_the_screen_shows_the_input_box() {
    let prompt = serde_json::json!({
        "kind": "question",
        "questions": [{ "question": "Which one?", "multiSelect": false, "options": [{ "label": "A" }] }],
    })
    .to_string();
    let session = serde_json::json!({
        "lifecycleState": "running",
        "providerState": { "lifecycleState": "exists" },
        "runtimeSettings": { "agentActivity": {
            "activity": "idle",
            "isAcknowledged": true,
            "sessionChatPrompt": prompt,
        } },
    });
    // Seen in the chat: the question's attention was acknowledged, the card still stands.
    assert!(crate::session_approval::session_awaits_answer(&session));
    let rule = "─".repeat(76);
    let input_box = crate::session_chat_composer::session_composer_verdict(
        Some("claude"),
        &format!("{rule} Main Coordinator ─\n❯ \n{rule}\n  Opus 5.5 | xhigh\n"),
    );
    assert!(question_card_left_standing(&session, &input_box));
    let picker = crate::session_chat_composer::session_composer_verdict(
        Some("claude"),
        include_str!("../../tests/fixtures/claude-question-preview.txt"),
    );
    assert!(!question_card_left_standing(&session, &picker));
    // No card: nothing to outrank.
    let mut bare = session.clone();
    bare["runtimeSettings"]["agentActivity"]
        .as_object_mut()
        .unwrap()
        .remove("sessionChatPrompt");
    assert!(!question_card_left_standing(&bare, &input_box));
    assert!(!crate::session_approval::session_awaits_answer(&bare));
}

#[test]
fn account_recovery_waiting_holds_while_account_switch_is_switching_or_resuming() {
    for phase in ["switching", "resuming"] {
        let session = serde_json::json!({
            "runtimeSettings": { "accountSwitch": { "phase": phase } }
        });
        assert!(
            account_recovery_waiting(&session),
            "phase {phase} must hold queued rows until the new agent starts"
        );
    }
    for phase in ["continuing", "success", "failed", "cancelled"] {
        let session = serde_json::json!({
            "runtimeSettings": { "accountSwitch": { "phase": phase } }
        });
        assert!(
            !account_recovery_waiting(&session),
            "phase {phase} without accountRecovery should not hold queued rows"
        );
    }
}
