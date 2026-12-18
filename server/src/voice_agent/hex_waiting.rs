//! Recordings Hex couldn't take because it wasn't ready (it didn't open in time, isn't installed,
//! or has no model downloaded). They go again by themselves once Hex can transcribe, for up to an
//! hour, so nobody has to find them in Past recordings. Clients read `waitingForHex` on a
//! recording (`Recording::to_client`) and type its words in when they arrive.
//!
//! Kept in memory only: after a gxserver restart, Transcribe again still works.
//!
//! CDXC:Dictate 2026-12-18 WHY: The retry asks no other engine. When the user picks another one meanwhile, the recordings stop waiting instead of being sent to a cloud service nobody chose for them.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

use super::recordings::{self, Problem, Status};
use super::speech::settings::Engine;
use super::speech::{dictate, hex};
use super::transcribe;
use crate::server::AppState;

const CHECK_EVERY: Duration = Duration::from_secs(3);
const WAIT_LIMIT: Duration = Duration::from_secs(60 * 60);
const MAX_TRIES: u32 = 5;

#[derive(Clone)]
struct Waiting {
    /// Why Hex couldn't take it: one it wasn't installed for also goes once Hex is.
    code: String,
    generation: u64,
    since: Instant,
    tries: u32,
}

#[derive(Default)]
struct Queue {
    recordings: HashMap<String, Waiting>,
    watching: bool,
}

fn queue() -> MutexGuard<'static, Queue> {
    static QUEUE: OnceLock<Mutex<Queue>> = OnceLock::new();
    QUEUE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether `id` goes again by itself once Hex is ready.
pub(super) fn is_waiting(id: &str) -> bool {
    queue().recordings.contains_key(id)
}

/// Its transcription began, whoever asked for it.
pub(super) fn forget(id: &str) {
    queue().recordings.remove(id);
}

/// Whether a recording that failed with `problem` goes again once Hex is ready.
pub(super) async fn waits_for(state: &AppState, problem: &Problem) -> bool {
    match problem.code.as_str() {
        "hexNotRunning" | "hexNotInstalled" => true,
        // Also said when the model can't do the language, which waiting doesn't fix.
        "hexNoModels" | "hexModelNotReady" => !hex_is_ready(state).await.unwrap_or(true),
        _ => false,
    }
}

/// Keeps recording `id`, which failed with `code` ([`waits_for`]), until Hex is ready. Called as
/// the failure is saved, so no client reads it as failed for good in between.
pub(super) fn add(state: &AppState, id: &str, code: &str) {
    let start = {
        let mut queue = queue();
        queue.recordings.insert(
            id.to_string(),
            Waiting {
                code: code.to_string(),
                generation: recordings::generation(id),
                since: Instant::now(),
                tries: 0,
            },
        );
        !std::mem::replace(&mut queue.watching, true)
    };
    if start {
        tokio::spawn(watch(state.clone()));
    }
}

/// Whether Hex can transcribe now; `None` when Dictate uses another engine.
async fn hex_is_ready(state: &AppState) -> Option<bool> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let settings = dictate::current_settings(&paths);
        (settings.engine == Engine::Hex)
            .then(|| hex::can_transcribe_now(&paths.home_dir, settings.hex_model.as_deref()))
    })
    .await
    .unwrap_or(Some(false))
}

async fn watch(state: AppState) {
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        {
            let mut queue = queue();
            queue
                .recordings
                .retain(|_, waiting| waiting.since.elapsed() < WAIT_LIMIT);
            if queue.recordings.is_empty() {
                queue.watching = false;
                return;
            }
        }
        let Some(ready) = hex_is_ready(&state).await else {
            queue().recordings.clear();
            continue;
        };
        // Installed since: the transcription opens it, whoever installed it.
        let installed = !ready && {
            let home = state.paths.home_dir.clone();
            tokio::task::spawn_blocking(move || hex::opens_by_itself(&home))
                .await
                .unwrap_or(false)
        };
        let due: Vec<(String, Waiting)> = queue()
            .recordings
            .iter()
            .filter(|(_, waiting)| ready || (installed && waiting.code == "hexNotInstalled"))
            .map(|(id, waiting)| (id.clone(), waiting.clone()))
            .collect();
        for (id, waiting) in due {
            try_again(&state, &id, waiting).await;
        }
    }
}

async fn try_again(state: &AppState, id: &str, waiting: Waiting) {
    // Transcribe again, a dismissal or a delete got there first.
    if !is_waiting(id)
        || recordings::generation(id) != waiting.generation
        || recordings::read(&state.paths, id)
            .is_none_or(|recording| recording.status != Status::Failed)
    {
        forget(id);
        return;
    }
    let result = transcribe::transcribe(state, id).await;
    super::info(
        state,
        "voiceAgent.dictationRetriedForHex",
        json!({
            "waitedMs": waiting.since.elapsed().as_millis() as u64,
            "transcribed": result.is_ok_and(|recording| recording.status == Status::Transcribed),
        }),
    );
    // Failed the same way again: it keeps its place in the hour, and stops after a few tries.
    let mut queue = queue();
    if let Some(again) = queue.recordings.get_mut(id) {
        again.since = waiting.since;
        again.tries = waiting.tries + 1;
        if again.tries >= MAX_TRIES {
            queue.recordings.remove(id);
        }
    }
}
