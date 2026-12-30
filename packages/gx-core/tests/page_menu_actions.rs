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
        still_tried: false,
        waits: None,
        draft: None,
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

/// After a restart a share link waits for a new press, and Dismiss and Snooze go again only as
/// their menu sends them.
#[test]
fn a_kept_call_goes_again_only_as_its_menu_sends_it() {
    let dropped = |kind, url: &str, body: &str| {
        let kept = PendingAction {
            url: url.into(),
            body: body.into(),
            ..action(kind, None)
        };
        kept.needs_a_new_click()
    };
    let (link, dismiss, snooze) = (
        PendingActionKind::ShareLink,
        PendingActionKind::PageDismiss,
        PendingActionKind::PageSnooze,
    );
    let menu = "/api/answerSessionChatPrompt";
    let removed = r#"{"kind":"questionRemove","dismissed":true,"questionId":"q"}"#;
    let later = r#"{"kind":"questionForLater","later":true,"questionId":"q"}"#;
    assert!(!dropped(dismiss, menu, removed));
    assert!(!dropped(snooze, menu, later));
    for body in ["{}", "", r#"{"kind":"approval"}"#] {
        assert!(dropped(dismiss, menu, body) && dropped(snooze, menu, body));
    }
    assert!(dropped(dismiss, menu, later) && dropped(snooze, menu, removed));
    assert!(dropped(dismiss, "/api/sharing", removed));
    for body in [
        r#"{"op":"createPage"}"#,
        r#"{"op":"createPage","online":true}"#,
    ] {
        assert!(dropped(link, "/api/sharing", body));
    }
}
