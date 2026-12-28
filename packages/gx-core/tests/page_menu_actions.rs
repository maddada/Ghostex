//! Dismiss and Snooze in a Live page's ⋯ menu close its window on the press, so the queue has to
//! end each of them: landed, tried again, or failed with a row that says what did not happen.

use ghostex_gx_core::pending_actions::{
    pending_action_call_outcome, pending_action_row, PendingAction, PendingActionKind,
    PendingActionOutcome,
};

fn action(kind: PendingActionKind, failure: Option<&str>) -> PendingAction {
    PendingAction {
        id: "pageMenu\u{1f}local\u{1f}abc".into(),
        kind,
        subject: "Pick a logo".into(),
        machine_id: None,
        url: "/api/answerSessionChatPrompt".into(),
        body: "{}".into(),
        created_at_ms: 0,
        attempts: 0,
        failure: failure.map(str::to_string),
        waits: None,
    }
}

#[test]
fn a_page_menu_choice_is_tried_again_and_says_when_it_failed() {
    for (kind, on_its_way, failed) in [
        (
            PendingActionKind::PageDismiss,
            "Dismissing page",
            "Page not dismissed",
        ),
        (
            PendingActionKind::PageSnooze,
            "Snoozing page",
            "Page not snoozed",
        ),
    ] {
        // An authenticated call, not a post to the page, and never read as the page's answers.
        assert!(kind.is_gxserver_call() && !kind.is_page());
        assert_eq!(
            pending_action_call_outcome(kind, Ok(())),
            PendingActionOutcome::Done
        );
        assert!(matches!(
            pending_action_call_outcome(kind, Err((true, ""))),
            PendingActionOutcome::TryAgain(_)
        ));
        let refused = "This page is already answered.";
        assert_eq!(
            pending_action_call_outcome(kind, Err((false, refused))),
            PendingActionOutcome::Failed(refused.into())
        );
        assert_eq!(pending_action_row(&action(kind, None)).title, on_its_way);
        let row = pending_action_row(&action(kind, Some(refused)));
        assert_eq!((row.title, row.failure.as_deref()), (failed, Some(refused)));
        assert_eq!(row.subject, "Pick a logo");
    }
}
