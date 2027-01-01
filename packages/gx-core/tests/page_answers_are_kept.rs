//! The answers to a Live page, once its Send was pressed, arrive once whatever happens to the app or
//! to the page's computer meanwhile (user, 2026-12-30: "whatever I sent, I have to send it again").
//! The page's own half is in server/src/visual_pages/hand_over_tests.rs.

use ghostex_gx_core::pending_actions::{
    pending_action_not_through, pending_action_outcome, pending_action_row, PendingAction,
    PendingActionKind, PendingActionOutcome,
};
use ghostex_gx_core::{InboxList, InboxProject, InboxRun, MachineId};
use serde_json::json;

/// The page's gxserver: it takes one answer per page.
#[derive(Default)]
struct Computer {
    away: bool,
    arrived: Vec<String>,
}

impl Computer {
    fn post(&mut self, body: &str) -> Option<u16> {
        if self.away {
            return None;
        }
        if !self.arrived.is_empty() {
            return Some(409);
        }
        self.arrived.push(body.to_string());
        Some(200)
    }
}

fn sent(kind: PendingActionKind) -> PendingAction {
    PendingAction {
        id: "page\u{1f}local\u{1f}abc".into(),
        kind,
        subject: "Pick a logo".into(),
        machine_id: None,
        url: "http://127.0.0.1:1/visual/abc/answers".into(),
        body: r#"{"answers":{"logo":"B"}}"#.into(),
        created_at_ms: 0,
        attempts: 0,
        failure: None,
        still_tried: false,
        waits: None,
        draft: Some(r#"{"draft":{"kit":{"logo":"B"}}}"#.into()),
    }
}

/// One try, as the app's queue makes it. The wait before the next one, `None` once it is over.
fn try_once(action: &mut PendingAction, computer: &mut Computer) -> Option<u64> {
    match pending_action_outcome(action.kind, computer.post(&action.body), None) {
        PendingActionOutcome::Done => None,
        PendingActionOutcome::TryAgain(why) => {
            let wait = pending_action_not_through(action, why);
            assert!(wait.is_some(), "it gave up");
            wait
        }
        PendingActionOutcome::Failed(why) => panic!("refused: {why}"),
    }
}

/// The app is closed and opened again: all it has is what it wrote down.
fn restarted(action: &PendingAction) -> PendingAction {
    serde_json::from_str(&serde_json::to_string(action).unwrap()).unwrap()
}

#[test]
fn answers_arrive_once_after_a_long_time_away_and_a_restart() {
    for kind in [PendingActionKind::PageSend, PendingActionKind::PageArchive] {
        let mut computer = Computer {
            away: true,
            ..Default::default()
        };
        let mut action = sent(kind);
        for _ in 0..40 {
            let wait = try_once(&mut action, &mut computer).unwrap();
            assert!(wait <= 30_000, "it is soon there once the computer is back");
        }
        let row = pending_action_row(&action);
        assert!(row.failure.is_some(), "the reader sees that it waits");

        let mut action = restarted(&action);
        assert!(action.still_tried && !action.needs_a_new_click());
        assert_eq!(action.draft, sent(kind).draft);
        assert!(try_once(&mut action, &mut computer).is_some());
        computer.away = false;
        assert!(try_once(&mut action, &mut computer).is_none());

        // The reply got lost, or the app was closed before it wrote down that they are there.
        let mut again = restarted(&action);
        assert!(try_once(&mut again, &mut computer).is_none());
        assert_eq!(computer.arrived, [action.body]);
    }
}

#[test]
fn a_share_link_is_not_tried_for_ever() {
    let mut action = sent(PendingActionKind::ShareLink);
    let tries = (1..100)
        .find(|_| pending_action_not_through(&mut action, "no".into()).is_none())
        .expect("it ends");
    assert!(tries > 1 && action.failure.is_some() && !action.still_tried);
}

/// Inbox run over two Live pages: one whose Send left cards open is there to be answered again as
/// soon as its computer has the answers (`PageAsk::NotSent`), also while the list still names it.
#[test]
fn a_page_sent_with_cards_left_open_stays_in_the_inbox_run() {
    let page = |id: &str| {
        json!({
            "id": format!("page:{id}"),
            "sessionId": "chat",
            "kind": "page",
            "title": id,
            "page": { "pageId": id },
        })
    };
    let list = |pages: &[&str]| InboxList {
        projects: vec![InboxProject {
            same: None,
            machine: MachineId::Local,
            computer: None,
            project_id: "project".to_string(),
            name: "Project".to_string(),
            muted: false,
            muted_by_space: false,
            left_out: false,
            unread: pages.len(),
            pings: pages.iter().map(|id| page(id)).collect(),
            review: Vec::new(),
            finished: Vec::new(),
            suggestions: Vec::new(),
            snoozed: Vec::new(),
            marks_pings_read: true,
        }],
        loaded: true,
        ..InboxList::default()
    };
    let mut run = InboxRun::new(&list(&["left-open", "done"]));
    run.begin(None);
    assert_eq!(run.left(), 2);

    run.page_sent("left-open", false);
    run.sync(&list(&["left-open", "done"]));
    assert_eq!(run.left(), 1, "gone with the press");
    run.page_not_sent("left-open");
    run.sync(&list(&["left-open", "done"]));
    assert_eq!(run.left(), 2, "its other cards still ask");

    run.page_sent("done", false);
    run.sync(&list(&["left-open"]));
    assert_eq!(run.left(), 1, "the other one is over");
}
