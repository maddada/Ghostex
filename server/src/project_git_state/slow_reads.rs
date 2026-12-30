//! A slow project's background Git answer is given again for a while before Git is asked anew.
//!
//! CDXC:Git 2026-12-30 DECISION:
//! User (Q4013, GitHub #3524, a repository with about 180,000 files where one `git status` costs
//! about a second of processor time): slow projects wait longer. While an agent works, its files
//! change all the time, so every poll of the sidebar and the Git button read the whole repository
//! again. A poll (`paced: true`) whose Git took [`SLOW`] or longer now gets that answer again for
//! [`REST`]. Everything else asks right away, and so does a poll once a turn ended, a Git action
//! ran, or HEAD moved (a commit or a switch in a terminal).
//!
//! No poll goes back to older numbers than the app already had: a read that is not a poll ends
//! every rest of its folder, also one a poll still running would start, and the sidebar takes its
//! numbers out of the full state while that rests.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::session_git_status::git_stamp::{self, HeadInfo};

/// Git that answers sooner than this is asked on every poll, as before.
const SLOW: Duration = Duration::from_millis(250);
/// How long polls get a slow answer again, counted from the start of its read.
const REST: Duration = Duration::from_secs(60);
/// A folder nobody asked about for this long is forgotten. Longer than any read runs
/// (`diff_stats_cache::MAX_GIT_READ_TIME`), so a read still finds what happened since it started.
const FORGET_AFTER: Duration = Duration::from_secs(5 * 60);

/// What a read answers with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    /// The full state (the Git button).
    State,
    /// A project header's numbers.
    DiffStats { count_untracked: bool },
}

/// What ends a rest early, per repository: its invalidation generation and its HEAD.
type Mark = Vec<(u64, Option<HeadInfo>)>;

struct Rest {
    answer: Value,
    mark: Mark,
    /// When the read started: what the answer knows is as old as that.
    read_at: Instant,
}

impl Rest {
    fn holds(&self, mark: &Mark) -> bool {
        self.mark == *mark && self.read_at.elapsed() < REST
    }
}

struct Folder {
    rests: HashMap<Kind, Rest>,
    /// The last read that was not a poll. What was read before it is never given again.
    asked_at: Option<Instant>,
    used_at: Instant,
}

fn folders() -> &'static Mutex<HashMap<String, Folder>> {
    static FOLDERS: OnceLock<Mutex<HashMap<String, Folder>>> = OnceLock::new();
    FOLDERS.get_or_init(Default::default)
}

/// Runs `with` on what is known of `folder`.
fn with_folder<T>(folder: &str, with: impl FnOnce(&mut Folder) -> T) -> Option<T> {
    let mut folders = folders().lock().ok()?;
    folders.retain(|_, known| known.used_at.elapsed() < FORGET_AFTER);
    let known = folders.entry(folder.to_string()).or_insert_with(|| Folder {
        rests: HashMap::new(),
        asked_at: None,
        used_at: Instant::now(),
    });
    known.used_at = Instant::now();
    Some(with(known))
}

/// The header's numbers out of a full state, or `None` when they need a read of their own
/// (`diffStats` is null, or lines of new files are to be counted).
fn header_out_of(state: &Value, count_untracked: bool) -> Option<Value> {
    let stats = state.get("diffStats").filter(|stats| !stats.is_null())?;
    let changed = stats["additions"] != 0 || stats["deletions"] != 0;
    (changed || !count_untracked).then(|| json!({ "diffStats": stats, "isRepo": true }))
}

/// The answer a poll of `kind` gets without asking Git.
fn resting(known: &Folder, kind: Kind, mark: &Mark) -> Option<Value> {
    let rest = |kind| {
        known
            .rests
            .get(&kind)
            .filter(|rest: &&Rest| rest.holds(mark))
    };
    let own = rest(kind).map(|rest| (rest.read_at, rest.answer.clone()));
    let shared = match kind {
        Kind::State => None,
        Kind::DiffStats { count_untracked } => rest(Kind::State)
            .and_then(|rest| Some((rest.read_at, header_out_of(&rest.answer, count_untracked)?))),
    };
    own.into_iter()
        .chain(shared)
        .max_by_key(|(read_at, _)| *read_at)
        .map(|(_, answer)| answer)
}

pub(super) enum Paced {
    /// The project rests: its last answer.
    Resting(Value),
    /// Git may be asked.
    Ask(PacedRead),
}

/// One read that may run Git, and how long that took.
pub(super) struct PacedRead {
    folder: String,
    kind: Kind,
    mark: Mark,
    ran: Mutex<Option<(Instant, Duration)>>,
}

/// Looks whether polls for `kind` rest in the project over `repos` (its folder first). A read that
/// is not a poll (`paced` false) ends every rest of the folder.
pub(super) async fn look(kind: Kind, repos: Vec<String>, paced: bool) -> Paced {
    let folder = repos.first().cloned().unwrap_or_default();
    let mark = tokio::task::spawn_blocking(move || {
        repos
            .iter()
            .filter_map(|repo| git_stamp::resolve_repo_layout(Path::new(repo)))
            .map(|layout| {
                (
                    git_stamp::invalidation_generation(&layout),
                    git_stamp::read_head_info(&layout),
                )
            })
            .collect::<Mark>()
    })
    .await
    .unwrap_or_default();
    let answer = with_folder(&folder, |known| {
        if paced {
            return resting(known, kind, &mark);
        }
        known.rests.clear();
        known.asked_at = Some(Instant::now());
        None
    });
    match answer.flatten() {
        Some(answer) => Paced::Resting(answer),
        None => Paced::Ask(PacedRead {
            folder,
            kind,
            mark,
            ran: Mutex::new(None),
        }),
    }
}

impl PacedRead {
    /// Runs the Git read and remembers its length. An answer out of a cache never comes here, so
    /// it starts no rest.
    pub(super) async fn time<T>(&self, read: impl Future<Output = T>) -> T {
        let started = Instant::now();
        let result = read.await;
        if let Ok(mut ran) = self.ran.lock() {
            *ran = Some((started, started.elapsed()));
        }
        result
    }

    /// Lets polls rest on `answer` when Git was slow to give it, unless something newer was asked
    /// for or read meanwhile.
    pub(super) fn keep(self, answer: &Value) {
        let Some((read_at, took)) = self.ran.into_inner().ok().flatten() else {
            return;
        };
        if took < SLOW {
            return;
        }
        with_folder(&self.folder, |known| {
            let asked_since = known.asked_at.is_some_and(|asked_at| asked_at > read_at);
            let newer_kept = known
                .rests
                .get(&self.kind)
                .is_some_and(|rest| rest.read_at > read_at);
            if !asked_since && !newer_kept {
                known.rests.insert(
                    self.kind,
                    Rest {
                        answer: answer.clone(),
                        mark: self.mark,
                        read_at,
                    },
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: Kind = Kind::DiffStats {
        count_untracked: false,
    };

    fn state(additions: i64) -> Value {
        json!({ "branch": "work", "diffStats": { "additions": additions, "deletions": 0 } })
    }

    async fn ask(folder: &str, kind: Kind, paced: bool) -> PacedRead {
        match look(kind, vec![folder.to_string()], paced).await {
            Paced::Ask(read) => read,
            Paced::Resting(answer) => panic!("rests on {answer}"),
        }
    }

    async fn rests_on(folder: &str, kind: Kind) -> Option<Value> {
        match look(kind, vec![folder.to_string()], true).await {
            Paced::Ask(_) => None,
            Paced::Resting(answer) => Some(answer),
        }
    }

    async fn read_slowly(read: PacedRead, answer: &Value) {
        read.time(tokio::time::sleep(SLOW)).await;
        read.keep(answer);
    }

    #[tokio::test]
    async fn polls_rest_on_a_slow_answer_only() {
        let folder = "/nowhere/w1622/slow-only";
        let read = ask(folder, Kind::State, true).await;
        read.time(async {}).await;
        read.keep(&state(1));
        assert_eq!(rests_on(folder, Kind::State).await, None);
        read_slowly(ask(folder, Kind::State, true).await, &state(2)).await;
        assert_eq!(rests_on(folder, Kind::State).await, Some(state(2)));
    }

    #[tokio::test]
    async fn a_read_that_is_no_poll_ends_every_rest_of_the_folder() {
        let folder = "/nowhere/w1622/every-kind";
        let header = json!({ "diffStats": { "additions": 1, "deletions": 0 }, "isRepo": true });
        read_slowly(ask(folder, HEADER, true).await, &header).await;
        assert_eq!(rests_on(folder, HEADER).await, Some(header));
        ask(folder, Kind::State, false).await;
        assert_eq!(rests_on(folder, HEADER).await, None);
    }

    #[tokio::test]
    async fn a_poll_that_was_overtaken_keeps_nothing() {
        let folder = "/nowhere/w1622/overtaken";
        let poll = ask(folder, Kind::State, true).await;
        poll.time(tokio::time::sleep(SLOW)).await;
        // Quicker than `SLOW`, so it keeps nothing itself.
        ask(folder, Kind::State, false).await.keep(&state(15));
        poll.keep(&state(10));
        assert_eq!(rests_on(folder, Kind::State).await, None);
    }

    #[tokio::test]
    async fn the_header_takes_the_newer_full_state() {
        let folder = "/nowhere/w1622/header";
        let old = json!({ "diffStats": { "additions": 1, "deletions": 0 }, "isRepo": true });
        read_slowly(ask(folder, HEADER, true).await, &old).await;
        read_slowly(ask(folder, Kind::State, true).await, &state(7)).await;
        let header = rests_on(folder, HEADER).await.expect("rests on the state");
        assert_eq!(header["diffStats"]["additions"], 7);
        assert_eq!(header_out_of(&json!({ "diffStats": null }), false), None);
        assert_eq!(header_out_of(&state(0), true), None);
    }
}
