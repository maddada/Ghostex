//! Claude cloud sessions a worker opened as its subworkers: what they are told, how many a worker
//! may have, when their worker hears from them, and whether a worker rests because of them.
//!
//! CDXC:ClaudeCloud 2026-12-30 DECISION:
//! User: "i want the coordinator to run worker for each task locally, this local agent runs 1 or more cloud worker agents. this is so the local worker can do stuff/checks that the remote one can't do and we don't wake up the main coordinator on each switch here. so cloud have to be running as sub workers". Before that: "sometimes be cloud based", only by the user's rule or when asked.
//! From the final plan page they took: the local worker opens a regular pull request per subworker (Q3914; "regular pr so code reviewer can check then cloud fixes those too"), hands the code reviewer's comments to the cloud itself, all at once (Q3913), and the page's own additions: at most three subworkers per task, three rounds of review fixes, and a subworker's question goes to its worker first.
//! It is turned on "by talking to the main coordinator tho. not by going in ui at all", with a Boost (Q3915): no settings row or picker. SEE-ALSO: `claude-cloud` in packages/gx-chat-core/src/extras/boosts.rs and the `cloud-subworkers` switch in coordinators/control_direct.rs.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::github::{pull_request_review, PullRequestReview};
use super::record::{session_cloud_record, CloudRecord, CloudState};
use super::remote::{self, Turn};
use super::start::{load, open, save};
use crate::agents::subworker_links::{
    coordinator_above, create_makes_subworker, list_subworker_links, opener_for,
    read_subworker_link, read_subworkers_of, SubworkerLink,
};
use crate::coordinators::{agent_message, MessageSender, SessionKey};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

/// How many cloud subworkers one worker may have open at once.
const MAX_OPEN: usize = 3;
/// How often a pull request's review goes back to the cloud before the worker finishes it itself.
const REVIEW_ROUNDS: u64 = 3;
/// A code reviewer that said nothing this long after the checks were in is not coming.
const REVIEWER_WAIT: Duration = Duration::from_secs(15 * 60);
/// Checks still running after this long are told as they are.
const CHECKS_WAIT: Duration = Duration::from_secs(90 * 60);
/// A worker rests on a cloud session only while claude.ai was read this recently.
const READ_FRESH: Duration = Duration::from_secs(15 * 60);
/// A turn that ended this long ago without Claude's words is told as it is.
const SILENT_AFTER_MINUTES: i64 = 10;
/// A finished turn that could not be passed on for this long keeps no worker resting.
const PASS_ON_MINUTES: i64 = 30;
/// A new session that has not started by then has no task coming.
const DRAFT_MINUTES: i64 = 2;
/// The most of a subworker's last message passed on; the rest is read with `ghostex claude-cloud`.
const REPLY_MAX_CHARS: usize = 6_000;
/// The record key holding what the worker was already told.
const TOLD_KEY: &str = "workerTold";
/// The record key holding the last follow-up sent.
const FOLLOW_UP_KEY: &str = "followUp";

/// `ghostex claude-cloud guide`.
pub const SUBWORKER_GUIDE: &str = include_str!("subworker_guide.md");

/// Added to a worker's brief by `start-thread` when cloud subworkers are on for it.
pub const CLOUD_SUBWORKER_BRIEF: &str = "\n\nClaude cloud subworkers: the user wants the parts of this task that need only the code on GitHub done by Claude cloud subworkers, under you. Read `ghostex claude-cloud guide` first: it says which parts qualify, how to start them, and how their pull requests go. This is the user's go-ahead to push their branches and open those pull requests, not to merge. Do the rest, and the final check, yourself. A task with no part that qualifies you simply do yourself.";

/// Under the task of a cloud subworker.
const RULES: &str = "---\nYou work in Claude's cloud for another agent, which reads your last message and passes the result on.\n- You have a fresh copy of the repository from GitHub and no `ghostex` command: ignore any \"Reply to\" line. Your last message is your report.\n- Work on the branch this session was given, commit, and push only that branch. Never push to the default branch, never merge, and don't open a pull request: the other agent does.\n- Do only this task. If it needs something you don't have here (a password, a device, a running app, files that are not in the repository), say so instead of working around it.\n- Run the checks this computer can run. End with what you changed, what you ran and its result, and what you did not test. Ask in your last message when you can't go on.";

/// The task a cloud subworker starts with.
pub(super) fn with_rules(task: &str) -> String {
    format!("{}\n\n{RULES}", task.trim_end())
}

pub(super) fn is_subworker(db: &Connection, project_id: &str, session_id: &str) -> bool {
    read_subworker_link(db, "", project_id, session_id).is_some()
}

/// The chat whose subworker this cloud session is.
pub(super) fn opener_of(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Option<(String, String)> {
    read_subworker_link(db, "", project_id, session_id).map(|link| link.opener_key())
}

/// Refuses a worker's fourth open cloud subworker, before its session is made, and one that would
/// not be counted: a coordinator's worker starts cloud sessions only as its subworkers.
pub(crate) fn refuse_one_more_subworker(
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let Some(opener) = opener_for(db, repository, caller) else {
        return Ok(());
    };
    if !create_makes_subworker(params) && coordinator_above(db, &opener).is_some() {
        return Err(DomainStateError::bad_request(
            "A Claude cloud session you start for a coordinator's task is always your subworker. Start it with `ghostex agents create claude-cloud`, without --standalone or --lead.",
        ));
    }
    let open = open_cloud_subworkers(db, repository, &opener).len();
    if open < MAX_OPEN {
        return Ok(());
    }
    Err(DomainStateError::bad_request(format!(
        "You already have {open} cloud subworkers, the most for one task. Give the part to one of them, do it yourself, or close a finished one first with `ghostex agents close <ref>`."
    )))
}

/// Refuses an agent's cloud session in a new worktree: it works on claude.ai, not in a folder here,
/// and would get past [`refuse_one_more_subworker`].
pub(crate) fn refuse_worktree_subworker(
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    if !super::create::is_cloud_create(params) || opener_for(db, repository, caller).is_none() {
        return Ok(());
    }
    Err(DomainStateError::bad_request(
        "A Claude cloud session has a branch of its own on claude.ai and takes no worktree here. Start it with `ghostex agents create claude-cloud`.",
    ))
}

/// A worker's cloud subworkers that are not closed and still do something on claude.ai.
fn open_cloud_subworkers(
    db: &Connection,
    repository: &DomainRepository<'_>,
    opener: &SessionKey,
) -> Vec<(SubworkerLink, CloudRecord)> {
    read_subworkers_of(db, opener)
        .unwrap_or_default()
        .into_iter()
        .filter(|link| !link.is_remote() && link.closed_at.is_none())
        .filter_map(|link| {
            let session = repository
                .get_session(&link.project_id, &link.session_id)
                .ok()??;
            // Its link says closed only a few seconds later.
            if session.get("lifecycleState").and_then(Value::as_str) == Some("stopped") {
                return None;
            }
            let record = session_cloud_record(&session)?;
            (!matches!(record.state, CloudState::Moved | CloudState::Failed))
                .then_some((link, record))
        })
        .collect()
}

/// When claude.ai last answered for each cloud session.
fn reads() -> &'static Mutex<HashMap<SessionKey, Instant>> {
    static READS: OnceLock<Mutex<HashMap<SessionKey, Instant>>> = OnceLock::new();
    READS.get_or_init(Default::default)
}

/// Since when this server could have read claude.ai.
fn first_look() -> Instant {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    *FIRST.get_or_init(Instant::now)
}

pub(super) fn note_read(project_id: &str, session_id: &str) {
    if let Ok(mut reads) = reads().lock() {
        reads.insert(
            (project_id.to_string(), session_id.to_string()),
            Instant::now(),
        );
    }
}

fn read_lately(key: &SessionKey) -> bool {
    reads()
        .lock()
        .ok()
        .and_then(|reads| reads.get(key).copied())
        // Not read yet after a restart: a dropped rest would wake the coordinator.
        .unwrap_or_else(first_look)
        .elapsed()
        < READ_FRESH
}

fn raw_text<'a>(record: &'a CloudRecord, key: &str) -> &'a str {
    record
        .raw
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn told<'a>(record: &'a CloudRecord, key: &str) -> &'a str {
    record
        .raw
        .get(TOLD_KEY)
        .and_then(|told| told[key].as_str())
        .unwrap_or_default()
}

/// The head commit of the branch's open pull request, as last read on GitHub (`githubSeen` is
/// `head|ahead|number:STATE`).
fn open_pull_request_head(record: &CloudRecord) -> Option<&str> {
    let seen = raw_text(record, "githubSeen");
    seen.ends_with(":OPEN")
        .then(|| seen.split('|').next())
        .flatten()
        .filter(|head| !head.is_empty())
}

/// How long ago the session last changed on claude.ai; long ago when it does not say.
fn quiet_minutes(record: &CloudRecord) -> i64 {
    minutes_since(raw_text(record, "remoteUpdatedAt"))
}

fn minutes_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map_or(i64::MAX, |at| {
        (chrono::Utc::now().timestamp() - at.timestamp()) / 60
    })
}

/// Notes a follow-up on its way: until claude.ai shows a change the session still reads as the
/// finished turn, and the worker that sent it would wake its coordinator.
pub(super) fn note_follow_up(record: &mut CloudRecord) {
    let follow_up = json!({ "after": turn_stamp(record), "sentAt": crate::domain::now_iso() });
    record.raw.insert(FOLLOW_UP_KEY.to_string(), follow_up);
}

pub(super) fn forget_follow_up(record: &mut CloudRecord) {
    record.raw.remove(FOLLOW_UP_KEY);
}

fn follow_up_is_unread(record: &CloudRecord) -> bool {
    record.raw.get(FOLLOW_UP_KEY).is_some_and(|follow_up| {
        follow_up["after"] == turn_stamp(record).as_str()
            && minutes_since(follow_up["sentAt"].as_str().unwrap_or_default()) < PASS_ON_MINUTES
    })
}

/// Whether Ghostex will wake the worker about this session without anyone doing anything.
fn news_is_coming(record: &CloudRecord) -> bool {
    match record.state {
        CloudState::Starting => true,
        // Just made: its task is on the way and starts it (chat.rs).
        CloudState::Draft => minutes_since(raw_text(record, "createdAt")) < DRAFT_MINUTES,
        CloudState::Running => {
            // Not read yet, working, or its finished turn is about to be passed on.
            matches!(raw_text(record, "remoteStatus"), "" | "working")
                || follow_up_is_unread(record)
                || (told(record, "at") != turn_stamp(record)
                    && quiet_minutes(record) < PASS_ON_MINUTES)
                || open_pull_request_head(record).is_some_and(|head| told(record, "review") != head)
        }
        _ => false,
    }
}

/// Whether the worker rests because of its cloud subworkers: it is not nudged, and its "still
/// waiting" turns don't wake its coordinator. Never on a session claude.ai no longer answers for,
/// so a worker can't rest forever.
pub(crate) fn waits_on_cloud_subworkers(
    db: &Connection,
    repository: &DomainRepository<'_>,
    worker: &SessionKey,
) -> bool {
    open_cloud_subworkers(db, repository, worker)
        .iter()
        .any(|(link, record)| {
            news_is_coming(record)
                && (matches!(record.state, CloudState::Draft | CloudState::Starting)
                    || read_lately(&link.key()))
        })
}

/// What one look at a session stands for, so it is read again only once it changed.
fn turn_stamp(record: &CloudRecord) -> String {
    format!(
        "{}@{}",
        raw_text(record, "remoteStatus"),
        raw_text(record, "remoteUpdatedAt")
    )
}

/// Claude's last words, when the turn is Claude's and not a follow-up it has yet to read.
fn last_reply(turns: &[Turn]) -> Option<&Turn> {
    turns.last().filter(|turn| turn.from != "user")
}

/// Identifies a finished turn: its words, and how many came before it.
fn turn_id(status: &str, turns: &[Turn]) -> Option<String> {
    let last = last_reply(turns)?;
    let count = turns.iter().filter(|turn| turn.from != "user").count();
    let digest = hex::encode(Sha256::digest(
        format!("{status}\n{count}\n{}", last.text).as_bytes(),
    ));
    Some(digest[..16].to_string())
}

fn clip(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= REPLY_MAX_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(REPLY_MAX_CHARS).collect();
    format!("{kept}…\n(cut here)")
}

/// The news of a turn that ended.
fn turn_news(record: &CloudRecord, reference: &str, words: &str) -> String {
    let link = record.url.as_deref().unwrap_or("claude.ai/code");
    let branch = record.branch.as_deref().unwrap_or("not pushed yet");
    let (headline, next) = match raw_text(record, "remoteStatus") {
        "needsInput" => (
            "Your Claude cloud subworker asks something.",
            format!("Answer it with `ghostex agents send {reference} \"<answer>\"`. Only when you can't answer it, ask the user."),
        ),
        "blocked" => (
            "Your Claude cloud subworker waits for an answer that can only be given on its claude.ai page.",
            format!("Ask the user with `ghostex needs-you add`, with the link {link}."),
        ),
        "failed" | "archived" => (
            "Your Claude cloud subworker stopped before it was done.",
            "Ask the user with `ghostex needs-you add`, answers \"Try again\" and \"Run it here\". Don't start it again or take the part over before they answer.".to_string(),
        ),
        _ => (
            "Your Claude cloud subworker finished its turn.",
            "Check its branch on GitHub against what you asked for, then carry on as `ghostex claude-cloud guide` says.".to_string(),
        ),
    };
    format!(
        "{headline}\nBranch: {branch}\nPage: {link}\n\n{}\n\n{next}",
        clip(words)
    )
}

fn failed_start_news(record: &CloudRecord) -> String {
    if record.raw.get(super::start::ASKED_TO_CONNECT) == Some(&json!(true)) {
        return format!(
            "Your Claude cloud subworker could not start.\n\n{}",
            record.error.as_deref().unwrap_or_default()
        );
    }
    format!(
        "Your Claude cloud subworker could not start.\n\n{}\n\nAsk the user with `ghostex needs-you add`, answers \"Try again\" and \"Run it here\". Don't take the part over before they answer.",
        record.error.as_deref().unwrap_or("Claude gave no reason.")
    )
}

fn review_news(review: &PullRequestReview, round: u64, reference: &str) -> String {
    let checks = match review.checks.as_str() {
        "SUCCESS" => "passed",
        "FAILURE" | "ERROR" => "failed",
        "" => "none ran",
        _ => "still running after a long wait",
    };
    let reviewer = match (review.reviewed, review.wrote, review.wants_changes) {
        (_, _, true) => "asks for changes",
        (true, true, _) => "has reviewed it and wrote a summary: read it",
        (true, false, _) => "has reviewed it",
        (false, ..) => "said nothing",
    };
    let next = if review.checks == "SUCCESS"
        && review.open_comments == 0
        && !review.wants_changes
        && !review.wrote
    {
        "Nothing is left to fix from the review. Do your own final check now, then report."
            .to_string()
    } else if round > REVIEW_ROUNDS {
        format!("It went back to the cloud {REVIEW_ROUNDS} times already: fix what is left yourself on its branch.")
    } else {
        format!("Read the comments and failed checks on GitHub, drop the ones that are wrong, and send the rest in one message to the same subworker: `ghostex agents send {reference} --body-file <file>`. This is round {round} of {REVIEW_ROUNDS}. If nothing is worth fixing, do your final check and report.")
    };
    format!(
        "The pull request of your Claude cloud subworker is ready to look at: {}\nChecks: {checks}. The code reviewer {reviewer}. Open comments: {}.\n\n{next}",
        review.url, review.open_comments
    )
}

/// One message to a worker, and what it settles.
pub(super) struct News {
    link: SubworkerLink,
    text: String,
    /// Written into the record's `workerTold` once the message is in.
    told: Value,
}

/// When a pull request's head was first seen without checks, with running ones, and with finished
/// ones: the reviewer's time starts only with the last.
fn review_waits() -> &'static Mutex<HashMap<String, Instant>> {
    static WAITS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    WAITS.get_or_init(Default::default)
}

/// Whether the look at a pull request is worth telling: checks and reviewer are in, or have been
/// waited for long enough.
fn review_is_in(review: &PullRequestReview, waited: Duration) -> bool {
    let checks_run = matches!(review.checks.as_str(), "PENDING" | "EXPECTED");
    if checks_run {
        return waited >= CHECKS_WAIT;
    }
    // A check that has not been registered yet looks like no checks at all.
    review.reviewed && !review.checks.is_empty() || waited >= REVIEWER_WAIT
}

fn review_of(record: &CloudRecord) -> Option<(String, PullRequestReview)> {
    let head = open_pull_request_head(record)?;
    if told(record, "review") == head {
        return None;
    }
    let url = record.pr_url.as_deref()?;
    let review = pull_request_review(url)?;
    // Pushed since the branch was last read: its own head comes with the next look.
    if review.head != head {
        return None;
    }
    let waited = {
        let checks = match review.checks.as_str() {
            "" => "none",
            "PENDING" | "EXPECTED" => "running",
            _ => "in",
        };
        let mut waits = review_waits().lock().ok()?;
        waits.retain(|_, since| since.elapsed() < Duration::from_secs(24 * 60 * 60));
        waits
            .entry(format!("{url}@{head} {checks}"))
            .or_insert_with(Instant::now)
            .elapsed()
    };
    review_is_in(&review, waited).then(|| (head.to_string(), review))
}

/// BLOCKING. What the workers of cloud subworkers have not heard yet.
pub(super) fn news_for_workers(state: &AppState, look_at_reviews: bool) -> Vec<News> {
    let Ok(db) = open(state) else {
        return Vec::new();
    };
    let links: Vec<SubworkerLink> = list_subworker_links(&db)
        .into_iter()
        .filter(|link| !link.is_remote() && link.closed_at.is_none())
        .collect();
    drop(db);
    links
        .into_iter()
        .filter_map(|link| news_of(state, link, look_at_reviews))
        .collect()
}

fn news_of(state: &AppState, link: SubworkerLink, look_at_reviews: bool) -> Option<News> {
    let (record, login) = {
        let db = open(state).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let (session, record) = load(&repository, &link.project_id, &link.session_id).ok()?;
        // Nobody is left to tell, and asking claude.ai and GitHub again would never end.
        let opener = link.opener_key();
        let opener = repository.get_session(&opener.0, &opener.1).ok()??;
        if [&session, &opener]
            .iter()
            .any(|session| session["lifecycleState"] == "stopped")
        {
            return None;
        }
        // Only a turn not told yet is read on claude.ai.
        let login = (record.state == CloudState::Running
            && told(&record, "at") != turn_stamp(&record))
        .then(|| remote::login_for(&state.paths.home_dir, &db, &record).ok())
        .flatten();
        (record, login)
    };
    let reference = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &link.project_id,
        &link.session_id,
    );
    match record.state {
        CloudState::Failed => {
            let start = match raw_text(&record, "startRequestedAt") {
                "" => "never",
                at => at,
            };
            (told(&record, "start") != start).then(|| News {
                text: failed_start_news(&record),
                told: json!({ "start": start }),
                link,
            })
        }
        CloudState::Running if !matches!(raw_text(&record, "remoteStatus"), "" | "working") => {
            let stamp = turn_stamp(&record);
            if told(&record, "at") != stamp {
                let events = remote::read_events(&login?, &record.cloud_session_id()?).ok()?;
                let turns = remote::conversation(&events);
                // A follow-up claude.ai took but has not started on ends in the user's words.
                let id = turn_id(raw_text(&record, "remoteStatus"), &turns).or_else(|| {
                    (quiet_minutes(&record) >= SILENT_AFTER_MINUTES)
                        .then(|| format!("silent:{}:{stamp}", turns.len()))
                })?;
                if told(&record, "turn") != id {
                    let words = last_reply(&turns)
                        .map_or("(It ended without a message.)".to_string(), |turn| {
                            turn.text.clone()
                        });
                    return Some(News {
                        text: turn_news(&record, &reference, &words),
                        told: json!({ "at": stamp, "turn": id }),
                        link,
                    });
                }
                // Something else on claude.ai changed; the turn is the one already told.
                settle(state, &link, &json!({ "at": stamp }));
            }
            if !look_at_reviews {
                return None;
            }
            let (head, review) = review_of(&record)?;
            let round = record
                .raw
                .get(TOLD_KEY)
                .and_then(|told| told["rounds"].as_u64())
                .unwrap_or(0)
                + 1;
            Some(News {
                text: review_news(&review, round, &reference),
                told: json!({ "review": head, "rounds": round }),
                link,
            })
        }
        _ => None,
    }
}

/// Writes what the worker now knows into the record.
fn settle(state: &AppState, link: &SubworkerLink, news: &Value) {
    let Ok(db) = open(state) else { return };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok((_, mut record)) = load(&repository, &link.project_id, &link.session_id) else {
        return;
    };
    let mut told = record
        .raw
        .get(TOLD_KEY)
        .filter(|told| told.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    for (key, value) in news.as_object().into_iter().flatten() {
        told[key] = value.clone();
    }
    record.raw.insert(TOLD_KEY.to_string(), told);
    let _ = save(
        state,
        &db,
        &repository,
        &link.project_id,
        &link.session_id,
        &record,
    );
}

/// Sends each worker its news; one that can't be reached now gets it on a later look.
pub(super) async fn tell_workers(state: &std::sync::Arc<AppState>, look_at_reviews: bool) {
    let reader = state.clone();
    let news = tokio::task::spawn_blocking(move || news_for_workers(&reader, look_at_reviews))
        .await
        .unwrap_or_default();
    for News { link, text, told } in news {
        let sender = MessageSender {
            session_id: link.session_id.clone(),
            global_ref: crate::ids::create_global_session_ref(
                state.metadata.server_id.as_str(),
                &link.project_id,
                &link.session_id,
            ),
            title: link.title.clone(),
            agent_name: "Claude (cloud)".to_string(),
            agent_id: super::CLAUDE_CLOUD_AGENT_ID.to_string(),
            ..Default::default()
        };
        // The same id for the same news, so a send that was not recorded is not sent twice.
        let request = hex::encode(Sha256::digest(
            format!("{}|{told}", sender.global_ref).as_bytes(),
        ));
        let sent = crate::server::send_to_coordinator(
            state,
            &link.opener_key(),
            &agent_message(&sender, &text),
            &format!("cloud-subworker-{}", &request[..24]),
        )
        .await;
        if sent.is_ok() {
            let state = state.clone();
            let _ = tokio::task::spawn_blocking(move || settle(&state, &link, &told)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(raw: Value) -> CloudRecord {
        let mut record = CloudRecord::new(CloudState::Running);
        record.raw = raw.as_object().cloned().unwrap_or_default();
        record
    }

    fn turn(from: &'static str, text: &str) -> Turn {
        Turn {
            from,
            text: text.to_string(),
        }
    }

    /// A lost wake-up leaves a worker resting forever, and a doubled one costs a turn each time.
    #[test]
    fn a_worker_rests_only_while_news_is_coming() {
        assert!(news_is_coming(&record(json!({}))));
        let mut draft = record(json!({ "createdAt": chrono::Utc::now().to_rfc3339() }));
        draft.state = CloudState::Draft;
        assert!(news_is_coming(&draft));
        draft.raw["createdAt"] = json!("2026-12-01T00:00:00Z");
        assert!(!news_is_coming(&draft));
        assert!(news_is_coming(&record(
            json!({ "remoteStatus": "working", "remoteUpdatedAt": "t1" })
        )));
        let now = chrono::Utc::now().to_rfc3339();
        let mut told = json!({ "remoteStatus": "idle", "remoteUpdatedAt": now });
        assert!(news_is_coming(&record(told.clone())));
        // It ended long ago and could not be passed on: the worker is watched again.
        told["remoteUpdatedAt"] = json!("2026-12-01T00:00:00Z");
        assert!(!news_is_coming(&record(told.clone())));
        told["remoteUpdatedAt"] = json!(now);
        told["workerTold"] = json!({ "at": format!("idle@{now}"), "turn": "x" });
        assert!(!news_is_coming(&record(told.clone())));
        // A follow-up went out and claude.ai does not show it yet.
        let mut asked = record(told.clone());
        note_follow_up(&mut asked);
        assert!(news_is_coming(&asked));
        forget_follow_up(&mut asked);
        assert!(!news_is_coming(&asked));
        told["githubSeen"] = json!("abc1234|2|12:OPEN");
        assert!(news_is_coming(&record(told.clone())));
        told["workerTold"]["review"] = json!("abc1234");
        assert!(!news_is_coming(&record(told.clone())));
        // A fix was pushed: its review is still to come.
        told["githubSeen"] = json!("def5678|3|12:OPEN");
        assert!(news_is_coming(&record(told.clone())));
        told["githubSeen"] = json!("def5678|3|12:MERGED");
        assert!(!news_is_coming(&record(told)));
    }

    #[test]
    fn a_turn_is_told_once_and_a_follow_up_it_has_not_read_is_no_turn() {
        let first = [turn("user", "Do it"), turn("claude", "Done.")];
        let id = turn_id("idle", &first);
        assert!(id.is_some());
        assert_eq!(id, turn_id("idle", &first));
        let mut asked = first.to_vec();
        asked.push(turn("user", "Fix the comments"));
        assert_eq!(turn_id("idle", &asked), None);
        // The same words again are a new turn.
        asked.push(turn("claude", "Done."));
        assert_ne!(turn_id("idle", &asked), id);
    }

    #[test]
    fn a_review_is_in_once_checks_and_reviewer_are() {
        let look = |checks: &str, reviewed: bool| PullRequestReview {
            url: String::new(),
            head: String::new(),
            checks: checks.to_string(),
            reviewed,
            wrote: false,
            wants_changes: false,
            open_comments: 0,
        };
        let soon = Duration::from_secs(60);
        assert!(!review_is_in(&look("PENDING", true), soon));
        assert!(!review_is_in(&look("", true), soon));
        assert!(!review_is_in(&look("SUCCESS", false), soon));
        assert!(review_is_in(&look("SUCCESS", true), soon));
        assert!(review_is_in(&look("FAILURE", true), soon));
        assert!(review_is_in(&look("SUCCESS", false), REVIEWER_WAIT));
        assert!(!review_is_in(&look("PENDING", true), REVIEWER_WAIT));
        assert!(review_is_in(&look("PENDING", true), CHECKS_WAIT));
    }
}
