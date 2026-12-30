//! A slow project's background Git answer is given again for a while before Git is asked anew.
//!
//! CDXC:Git 2026-12-30 DECISION:
//! User (Q4013, GitHub #3524, a repository with about 180,000 files where one `git status` costs
//! about a second of processor time): slow projects wait longer. While an agent works, its files
//! change all the time, so every poll of the sidebar and the Git button read the whole repository
//! again. A poll (`paced: true`) whose Git took [`SLOW`] or longer now rests [`REST_PER_READ`]
//! times that, at most [`MAX_REST`]. Everything else asks right away, and so does a poll once a
//! turn ended, a Git action ran, or HEAD moved (a commit or a switch in a terminal).

use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::session_git_status::git_stamp::{self, HeadInfo};

/// Git that answers sooner than this is asked on every poll, as before.
const SLOW: Duration = Duration::from_millis(250);
/// How many times its own length a slow read rests.
const REST_PER_READ: u32 = 240;
/// The longest rest, so numbers never stay old for longer.
const MAX_REST: Duration = Duration::from_secs(60);

/// What ends a rest early, per repository: its invalidation generation and its HEAD.
type Mark = Vec<(u64, Option<HeadInfo>)>;

struct Rest {
    answer: Value,
    mark: Mark,
    /// When the read started: what the answer knows is as old as that.
    read_at: Instant,
    rest: Duration,
}

/// How long polls rest after a read that took `took`, or `None` when it was quick.
fn rest_after(took: Duration) -> Option<Duration> {
    (took >= SLOW).then(|| took.saturating_mul(REST_PER_READ).min(MAX_REST))
}

fn rests() -> &'static Mutex<HashMap<String, Rest>> {
    static RESTS: OnceLock<Mutex<HashMap<String, Rest>>> = OnceLock::new();
    RESTS.get_or_init(Default::default)
}

pub(super) enum Paced {
    /// The project rests: its last answer.
    Resting(Value),
    /// Git may be asked.
    Ask(PacedRead),
}

/// One read that may run Git, and how long that took.
pub(super) struct PacedRead {
    key: String,
    mark: Mark,
    ran: Mutex<Option<(Instant, Duration)>>,
}

/// Looks whether the poll `kind` of the project over `repos` (its folder first) rests. A read that
/// is not a poll (`paced` false) ends the rest, so a later poll never answers with older numbers
/// than it showed.
pub(super) async fn look(kind: &str, repos: Vec<String>, paced: bool) -> Paced {
    let key = format!("{}\n{kind}", repos.first().cloned().unwrap_or_default());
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
    if let Ok(mut rests) = rests().lock() {
        let resting = rests
            .get(&key)
            .filter(|rest| paced && rest.mark == mark && rest.read_at.elapsed() < rest.rest)
            .map(|rest| rest.answer.clone());
        match resting {
            Some(answer) => return Paced::Resting(answer),
            None => rests.remove(&key),
        };
    }
    Paced::Ask(PacedRead {
        key,
        mark,
        ran: Mutex::new(None),
    })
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

    /// Lets the project rest on `answer` when Git was slow to give it.
    pub(super) fn keep(self, answer: &Value) {
        let Some((read_at, took)) = self.ran.into_inner().ok().flatten() else {
            return;
        };
        let Some(rest) = rest_after(took) else {
            return;
        };
        if let Ok(mut rests) = rests().lock() {
            rests.retain(|_, rest| rest.read_at.elapsed() < rest.rest);
            rests.insert(
                self.key,
                Rest {
                    answer: answer.clone(),
                    mark: self.mark,
                    read_at,
                    rest,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_slow_reads_rest_and_never_past_a_minute() {
        assert_eq!(rest_after(Duration::from_millis(249)), None);
        assert_eq!(rest_after(SLOW), Some(Duration::from_secs(60)));
        assert_eq!(rest_after(Duration::from_secs(9)), Some(MAX_REST));
    }

    #[tokio::test]
    async fn a_poll_rests_on_a_slow_answer_until_something_else_asks() {
        let repos = || vec!["/nowhere/w1622-slow-reads".to_string()];
        let slow = Value::from("slow");
        let Paced::Ask(read) = look("test", repos(), true).await else {
            panic!("nothing was read yet");
        };
        read.time(tokio::time::sleep(SLOW)).await;
        read.keep(&slow);
        assert!(
            matches!(look("test", repos(), true).await, Paced::Resting(answer) if answer == slow)
        );
        assert!(matches!(look("test", repos(), false).await, Paced::Ask(_)));
        assert!(matches!(look("test", repos(), true).await, Paced::Ask(_)));
    }
}
