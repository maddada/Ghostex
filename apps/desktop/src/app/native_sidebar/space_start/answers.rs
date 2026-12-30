//! What this computer remembers about starting with Spaces: one small file in Ghostex's state
//! folder, as the star card's (github_star.rs). A computer that cannot write it never sees the
//! card, because it could never keep "Not now".

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Answers {
    /// The step the card was last answered at (gx-core `space_suggestion_step`), 0 for never.
    answered_at: usize,
    /// The first Space was made in the sidebar's own place, so this person's Spaces keep that
    /// simpler look: names beside the icons, a plus at the row's end, no star before the third.
    started_here: bool,
}

#[derive(Default)]
struct State {
    /// `None` until first read; `Some(None)` when this computer cannot keep answers.
    answers: Option<Option<Answers>>,
    /// The Spaces switch as last seen.
    switch: Option<bool>,
    /// The switch was just turned on by hand without a Space to show, which the card answers.
    asked: bool,
    /// This computer kept the answers once in this run, so it can keep "Not now" too.
    kept: bool,
}

/// Shared by every window, so whatever changes it redraws them all (`refresh_windows`).
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(change: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(State::default))
}

fn path() -> std::path::PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join("spaces-start.json")
}

fn read() -> Option<Answers> {
    match std::fs::read(path()) {
        Ok(bytes) => Some(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Answers::default()),
        Err(error) => {
            log::warn!("Could not read what was answered about Spaces: {error}");
            None
        }
    }
}

fn write(answers: &Answers) -> std::io::Result<()> {
    let path = path();
    let bytes = serde_json::to_vec_pretty(answers).map_err(std::io::Error::other)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&path, bytes)
}

/// Saves `answers`; a computer that cannot is not asked again.
fn keep(state: &mut State, answers: Answers) {
    let written = write(&answers);
    state.kept = written.is_ok();
    state.answers = Some(written.is_ok().then_some(answers));
    if let Err(error) = written {
        log::warn!("Could not save what was answered about Spaces: {error}");
    }
}

fn change(edit: impl FnOnce(&mut Answers)) {
    with_state(|state| {
        if let Some(mut answers) = *state.answers.get_or_insert_with(read) {
            edit(&mut answers);
            keep(state, answers);
        }
    });
}

/// The card at `projects` projects was answered.
fn answer_step(answers: &mut Answers, projects: usize) {
    if let Some(step) = ghostex_gx_core::space_suggestion_step(projects, answers.answered_at) {
        answers.answered_at = step;
    }
}

/// Whether the card is due for someone without a Space who has `projects` projects.
pub(super) fn card_due(projects: usize) -> bool {
    with_state(|state| {
        let Some(answers) = *state.answers.get_or_insert_with(read) else {
            return false;
        };
        let due = state.asked
            || ghostex_gx_core::space_suggestion_step(projects, answers.answered_at).is_some();
        // Tried once before the card shows: where "Not now" can't be kept, it would come back at
        // every start.
        if due && !state.kept {
            keep(state, answers);
        }
        due && state.kept
    })
}

/// Not now, with `projects` projects.
pub(super) fn not_now(projects: usize) {
    with_state(|state| state.asked = false);
    change(|answers| answer_step(answers, projects));
}

/// A Space was made in the sidebar, by someone who had `projects` projects without one. That
/// answers the card too, so it does not come back when they delete their last Space.
pub(super) fn note_started_here(projects: usize) {
    with_state(|state| state.asked = false);
    change(|answers| {
        answers.started_here = true;
        answer_step(answers, projects);
    });
}

pub(crate) fn started_here() -> bool {
    with_state(|state| {
        state
            .answers
            .get_or_insert_with(read)
            .is_some_and(|answers| answers.started_here)
    })
}

/// The Spaces switch as the settings have it now. Turning it on while there is no Space brings the
/// card, so the switch never seems to do nothing. Making a Space turns it on too, which asks for
/// nothing (`any_space`).
pub(crate) fn note_switch(on: bool, any_space: bool) {
    with_state(|state| {
        let before = state.switch.replace(on);
        state.asked = on && !any_space && (state.asked || before == Some(false));
    });
}
