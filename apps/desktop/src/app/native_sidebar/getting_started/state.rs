//! What gxserver says about the steps and the card (`/api/achievements`), shared by every window.

use super::steps::{FIRST_STEPS, STEPS};
use crate::GhostexGpuiApp;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

/// How often an unfinished card asks where the steps stand.
const ASK_EVERY: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Board {
    /// Per step of [`STEPS`]: earned, and how far a step that counts has come.
    pub(super) earned: [bool; STEPS.len()],
    pub(super) counts: [Option<(u64, u64)>; STEPS.len()],
    pub(super) folded: bool,
    pub(super) removed: bool,
}

impl Board {
    fn read(answer: &Value) -> Option<Self> {
        let achievements = answer["achievements"].as_array()?;
        let mut board = Self {
            folded: answer["card"]["folded"] == true,
            removed: answer["card"]["removed"] == true,
            ..Self::default()
        };
        for (index, step) in STEPS.iter().enumerate() {
            let Some(entry) = achievements.iter().find(|entry| entry["id"] == step.id) else {
                continue;
            };
            board.earned[index] = !entry["earnedAt"].is_null();
            let needed = entry["needed"].as_u64().unwrap_or(1);
            board.counts[index] =
                (needed > 1).then(|| (entry["progress"].as_u64().unwrap_or(0), needed));
        }
        Some(board)
    }

    pub(super) fn all_done(&self) -> bool {
        self.earned.iter().all(|earned| *earned)
    }

    /// Whether only the last row (Connect phone, Feedback or Bug) is left of the card.
    pub(super) fn ended(&self) -> bool {
        self.removed || self.all_done()
    }

    /// The part being worked on: its name and where its steps are in [`STEPS`].
    pub(super) fn part(&self) -> (&'static str, std::ops::Range<usize>) {
        if self.earned[..FIRST_STEPS].iter().all(|earned| *earned) {
            ("Going further", FIRST_STEPS..STEPS.len())
        } else {
            ("Getting started", 0..FIRST_STEPS)
        }
    }

    pub(super) fn percent(&self) -> u8 {
        let (_, part) = self.part();
        let total = part.len();
        let done = self.earned[part].iter().filter(|earned| **earned).count();
        ((done * 100 + total / 2) / total) as u8
    }
}

#[derive(Default)]
pub(super) struct CardState {
    pub(super) board: Option<Board>,
    /// gxserver could not say (it is older, or still starting).
    pub(super) unanswered: bool,
    asking: bool,
    /// The user opened the card while a notice above it, or a low window, had it folded.
    pub(super) opened_over: bool,
}

static STATE: Mutex<Option<CardState>> = Mutex::new(None);

pub(super) fn with_state<R>(change: impl FnOnce(&mut CardState) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(CardState::default))
}

impl GhostexGpuiApp {
    /// Asks gxserver now and then while the card has steps left; one window asks for all.
    pub(super) fn keep_getting_started_fresh(&self, cx: &mut gpui::Context<Self>) {
        let start = with_state(|state| {
            let ended = state.board.as_ref().is_some_and(Board::ended);
            !ended && !std::mem::replace(&mut state.asking, true)
        });
        if !start {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut say_shown = true;
            loop {
                let answer = gx_achievements(json!({})).await;
                if this.upgrade().is_none() {
                    break;
                }
                let board = answer.as_ref().and_then(Board::read);
                let ended = board.as_ref().is_some_and(Board::ended);
                if with_state(|state| take_answer(state, board)) {
                    let _ = this.update(cx, |_, cx| cx.refresh_windows());
                }
                if ended {
                    break;
                }
                if answer.is_some() && std::mem::take(&mut say_shown) {
                    let _ = gx_achievements(json!({ "card": "shown" })).await;
                }
                cx.background_executor().timer(ASK_EVERY).await;
            }
            // Another window may ask instead.
            with_state(|state| state.asking = false);
        })
        .detach();
    }

    /// Changes the card here at once and tells gxserver, which keeps it.
    pub(super) fn act_on_getting_started(
        &self,
        action: &'static str,
        step: Option<&'static str>,
        change: impl FnOnce(&mut CardState),
        cx: &mut gpui::Context<Self>,
    ) {
        with_state(change);
        cx.refresh_windows();
        cx.spawn(async move |_, _| {
            let mut params = json!({ "card": action });
            if let Some(step) = step {
                params["step"] = step.into();
            }
            let _ = gx_achievements(params).await;
        })
        .detach();
    }
}

/// Keeps an answer (`None`: none came). Returns whether it draws anything new.
fn take_answer(state: &mut CardState, board: Option<Board>) -> bool {
    let Some(board) = board else {
        let changed = state.board.is_none() && !state.unanswered;
        state.unanswered = true;
        return changed;
    };
    let changed = state.unanswered || state.board.as_ref() != Some(&board);
    state.unanswered = false;
    state.board = Some(board);
    changed
}

async fn gx_achievements(params: Value) -> Option<Value> {
    crate::app::gx_store::gx_rpc(None, "/api/achievements", params)
        .await
        .ok()
}

/// Counts what only an app sees: a Live page opened from the Inbox.
pub(crate) fn note_page_opened_from_inbox(cx: &mut gpui::Context<GhostexGpuiApp>) {
    let done = with_state(|state| {
        state.board.as_ref().is_some_and(|board| {
            STEPS
                .iter()
                .zip(board.earned)
                .any(|(step, earned)| step.id == "first-look" && earned)
        })
    });
    if done {
        return;
    }
    cx.spawn(async move |_, _| {
        let _ = gx_achievements(json!({ "note": "first-look" })).await;
    })
    .detach();
}
