//! Live pages whose question is over leave Pings by themselves: the pull request a page asks about
//! was merged, or the release it is about shipped, after the page was made. The page goes to Recent
//! the way the reader's own Dismiss moves it (`session_chat_open_questions::set_removed`), with the
//! reason instead of "Dismissed"; it still opens, can be answered, and Mark as unread brings it back
//! for good.
//!
//! CDXC:LivePages 2026-12-24 DECISION:
//! User, of a page about Ghostex 13.9.0 in Pings four days after that release: "we released this version looong ago why am i seeing this f'ing live page now in my pings???". A page leaves only on a sign the data proves: every question on it is about merging and the pull requests it names were merged after it was made, or its title names a version (or its question says the work is already merged) and a release came out after it was made. Anything less sure stays, and so does a page with answers picked or typed and not sent (the 2026-12-23 decision that a page that asks stays in Pings).
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! A finished work item is no sign: `item done` is often called right after its thread published the page that asks (W952 finished a minute after its page asked which way to go). Nor is a work item the page only mentions.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use regex::Regex;
use serde_json::Value;

use crate::{
    domain::DomainRepository, server::AppState, session_git_status::run_gh_command,
    storage::open_gxserver_database, visual_pages::PageAsks,
};

const PASS_INTERVAL: Duration = Duration::from_secs(60);
/// How long a pull request that is not merged is taken to stay so.
const PULL_REQUEST_TTL: Duration = Duration::from_secs(300);
/// A page naming more pull requests than this is a list, not a question about one of them.
const MAX_PULL_REQUESTS: usize = 6;

/// A release that came out: its version (`13.9.0`) and when (epoch ms).
type Release = (String, i64);

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}

/// Whether every question on the page asks if something should be merged: a single pick that opens
/// with "Merge", asks if it may be merged or what should happen with a pull request, or offers
/// "Merge it" as an answer. One that only mentions a merge or a pull request still asks.
fn asks_about_merging(page: &PageAsks) -> bool {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    static CONDITION: OnceLock<Regex> = OnceLock::new();
    static CHOICE: OnceLock<Regex> = OnceLock::new();
    let words = regex(
        &WORDS,
        r"(?i)^\s*(?:merge\b|what should happen (?:with|to) (?:PR\b|#\d|this (?:PR|pull request)\b)|((?:should|shall|can|may|is|are|ok(?:ay)?|ready|do you approve)\b.*?)\bmerged?\b)",
    );
    let condition = regex(
        &CONDITION,
        r"(?i)\b(?:before|after|once|when|if|until|since)\b",
    );
    let choice = regex(
        &CHOICE,
        r"(?i)^(?:[a-z][.):]\s*)?(?:yes,?\s+)?merge(?:\s+(?:it|this|them|both|all|now|as is|PR|#\d+)\b.*)?[.!]?$",
    );
    !page.questions.is_empty()
        && page.questions.iter().all(|question| {
            let asks = words.captures(&question.title).is_some_and(|found| {
                found
                    .get(1)
                    .is_none_or(|before| !condition.is_match(before.as_str()))
            });
            !question.multiple
                && (asks
                    || question
                        .choices
                        .iter()
                        .any(|answer| choice.is_match(answer.label.trim())))
        })
}

/// Whether every question opens by saying its work is merged already ("This is merged. Keep it, or
/// change something?").
fn says_already_merged(page: &PageAsks) -> bool {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    let words = regex(
        &WORDS,
        r"(?i)^\s*(?:this|it|that|everything)\s+(?:is|was|has been)\s+(?:already\s+)?merged\s*[.,:;!]",
    );
    !page.questions.is_empty()
        && page
            .questions
            .iter()
            .all(|question| words.is_match(&question.title))
}

/// The version a page's title is about: "Ghostex 13.9.0: …", "Release v13.9.0". A beta's title
/// names no release here.
fn title_version(title: &str) -> Option<String> {
    static VERSION: OnceLock<Regex> = OnceLock::new();
    static EARLY: OnceLock<Regex> = OnceLock::new();
    let found = regex(
        &VERSION,
        r"(?i)^\s*(?:release\s+)?(?:ghostex\s+)?v?(\d+\.\d+\.\d+)(?:[\s:,;)]|$)",
    )
    .captures(title)?;
    let rest = &title[found.get(1)?.end()..];
    let early = regex(&EARLY, r"(?i)^\s*\(?(?:alpha|beta|rc|preview)\b");
    (!early.is_match(rest)).then(|| found[1].to_string())
}

/// The pull requests the page asks about, as addresses: the ones its questions name when each names
/// its own (the page may mention issues and other work), else every one on the page, in links and as
/// "PR #12", "PR 12" and "#12", taken as one of `repo`.
fn pull_requests(page: &PageAsks, markup: &str, repo: Option<&str>) -> Vec<String> {
    static ANCHOR: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let in_questions: Vec<Vec<String>> = page
        .questions
        .iter()
        .map(|question| numbered(&question.title, repo))
        .collect();
    if in_questions.iter().all(|named| !named.is_empty()) {
        return in_questions.concat();
    }
    let link = regex(&LINK, r"github\.com/([\w.-]+/[\w.-]+)/pull/(\d+)");
    let mut found: Vec<String> = Vec::new();
    let mut add = |url: String| {
        if !found.iter().any(|known| known.eq_ignore_ascii_case(&url)) {
            found.push(url);
        }
    };
    for link in link.captures_iter(markup) {
        add(format!("https://github.com/{}/pull/{}", &link[1], &link[2]));
    }
    // A link's own words ("PR #12") name what it links to, whichever repository that is in.
    let text = regex(
        &ANCHOR,
        r#"(?is)<a\b[^>]*github\.com/[\w.-]+/[\w.-]+/pull/\d+[^>]*>.*?</a>"#,
    )
    .replace_all(markup, " ");
    let text = link.replace_all(&text, " ");
    let mut text = regex(&TAG, r"(?s)<[^>]*>")
        .replace_all(&text, " ")
        .into_owned();
    for question in page.questions.iter() {
        text.push('\n');
        text.push_str(&question.title);
        for answer in &question.choices {
            text.push('\n');
            text.push_str(&answer.label);
        }
    }
    for url in numbered(&text, repo) {
        add(url);
    }
    found
}

/// The pull requests `text` names by number, as addresses in `repo`.
fn numbered(text: &str, repo: Option<&str>) -> Vec<String> {
    static NUMBER: OnceLock<Regex> = OnceLock::new();
    regex(
        &NUMBER,
        r"(?i)\b(?:PRs?|pull requests?)\s*#?(\d+)\b|(?:^|[\s(,/])#(\d+)\b",
    )
    .captures_iter(text)
    .filter_map(|found| found.get(1).or_else(|| found.get(2)))
    // A number whose repository is not known cannot be looked up, so the page stays.
    .map(|number| match repo {
        Some(repo) => format!("https://github.com/{repo}/pull/{}", number.as_str()),
        None => String::new(),
    })
    .collect()
}

/// Why the page's question is over, in the words of its Recent row, or `None` while it is not
/// certain. `merged_at` answers when a pull request was merged (epoch ms), `None` when it was not
/// or nobody can say.
fn over_because(
    page: &PageAsks,
    markup: &dyn Fn() -> Option<String>,
    created_ms: i64,
    repo: Option<&str>,
    releases: &[Release],
    merged_at: &dyn Fn(&str) -> Option<i64>,
) -> Option<String> {
    let shipped = |version: Option<&str>| {
        releases
            .iter()
            .filter(|(name, at)| *at > created_ms && version.is_none_or(|wanted| wanted == name))
            .min_by_key(|(_, at)| *at)
            .map(|(name, _)| format!("{name} is out"))
    };
    if let Some(reason) = title_version(&page.title).and_then(|version| shipped(Some(&version))) {
        return Some(reason);
    }
    if says_already_merged(page) {
        return shipped(None);
    }
    if !asks_about_merging(page) {
        return None;
    }
    let named = pull_requests(page, &markup()?, repo);
    if named.is_empty() || named.len() > MAX_PULL_REQUESTS {
        return None;
    }
    let mut merged_since = false;
    for url in &named {
        // One merged before the page was made is background; one not merged keeps the page.
        merged_since |= merged_at(url)? > created_ms;
    }
    merged_since.then(|| "Merged".to_string())
}

/// When the pull request at `url` was merged. A merged one is remembered; another is asked again
/// after [`PULL_REQUEST_TTL`].
fn read_merged_at(url: &str) -> Option<i64> {
    static KNOWN: OnceLock<Mutex<HashMap<String, (Instant, Option<i64>)>>> = OnceLock::new();
    if url.is_empty() {
        return None;
    }
    let known = KNOWN.get_or_init(Default::default);
    if let Some((read, merged)) = known.lock().ok()?.get(url).copied() {
        if merged.is_some() || read.elapsed() < PULL_REQUEST_TTL {
            return merged;
        }
    }
    let merged = run_gh_command(None, &["pr", "view", url, "--json", "mergedAt"])
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
        .and_then(|answer| epoch_ms(answer["mergedAt"].as_str()?));
    known
        .lock()
        .ok()?
        .insert(url.to_string(), (Instant::now(), merged));
    merged
}

fn epoch_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// The releases the coordinator's finished release work items name.
fn releases_of(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Vec<Release> {
    let read = || -> rusqlite::Result<Vec<(String, String)>> {
        db.prepare_cached(
            "SELECT release, finishedAt FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
             AND landed = 'release' AND status = 'finished' \
             AND release <> '' AND finishedAt IS NOT NULL",
        )?
        .query_map([project_id, session_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
    };
    read()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(name, at)| {
            Some((
                name.trim().trim_start_matches(['v', 'V']).to_string(),
                epoch_ms(&at)?,
            ))
        })
        .collect()
}

/// One pass over the pages waiting in the running sessions. Blocking.
pub(crate) fn pass(state: &AppState, merged_at: &dyn Fn(&str) -> Option<i64>) {
    let mut over: Vec<(String, String, String, String, String)> = Vec::new();
    let mut back: Vec<(String, String, String)> = Vec::new();
    {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        for session in repository.running_sessions().unwrap_or_default().iter() {
            let (Some(project_id), Some(session_id)) =
                (session["projectId"].as_str(), session["sessionId"].as_str())
            else {
                continue;
            };
            for id in crate::session_chat_open_questions::removed_ids(session) {
                if crate::visual_pages::over_page_waits(&state.paths.root_dir, &id) {
                    back.push((project_id.to_string(), session_id.to_string(), id));
                }
            }
            let waiting = crate::session_chat_open_questions::open_question_ids(session);
            if waiting.is_empty() {
                continue;
            }
            let mut releases: Option<Vec<Release>> = None;
            // A form's id names no page, so it is passed over.
            for id in &waiting {
                let Some((page, created_ms, revision)) =
                    crate::visual_pages::page_asks(&state.paths.root_dir, id)
                else {
                    continue;
                };
                let releases =
                    releases.get_or_insert_with(|| releases_of(&db, project_id, session_id));
                let repo = session["cwd"]
                    .as_str()
                    .and_then(crate::work_mode::cached_work_repo);
                let markup = || crate::visual_pages::page_markup(&state.paths.root_dir, id);
                if let Some(reason) = over_because(
                    &page,
                    &markup,
                    created_ms,
                    repo.as_deref(),
                    releases,
                    merged_at,
                ) {
                    over.push((
                        project_id.to_string(),
                        session_id.to_string(),
                        id.clone(),
                        revision,
                        reason,
                    ));
                }
            }
        }
    }
    for (project_id, session_id, id) in back {
        let _ =
            crate::session_chat_open_questions::unset_removed(state, &project_id, &session_id, &id);
    }
    for (project_id, session_id, id, revision, reason) in over {
        // The page is checked again under its record's lock: answers picked or a new version since
        // it was read keep it. One that could not be taken out is tried again on the next pass.
        let _ = crate::session_chat_open_questions::set_removed_when(
            state,
            &project_id,
            &session_id,
            &id,
            || crate::visual_pages::note_page_over(&state.paths.root_dir, &id, &revision, &reason),
        );
    }
}

pub(crate) fn spawn_finished_pages_task(state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(PASS_INTERVAL) => {}
            }
            let pass_state = state.clone();
            let _ = crate::server::blocking_background(move || pass(&pass_state, &read_merged_at))
                .await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_pages::written_questions;

    const MADE: i64 = 1_000;

    /// Why a page titled `title` with `body` is over, given the pull requests merged (by number)
    /// and the releases that came out.
    fn over(
        title: &str,
        body: &str,
        merged: &[(u32, i64)],
        releases: &[(&str, i64)],
    ) -> Option<String> {
        let page = PageAsks {
            title: title.to_string(),
            questions: Arc::new(written_questions(body)),
        };
        assert!(!page.questions.is_empty(), "the page asks");
        let releases: Vec<Release> = releases
            .iter()
            .map(|(name, at)| (name.to_string(), *at))
            .collect();
        over_because(
            &page,
            &|| Some(body.to_string()),
            MADE,
            Some("maddada/ghostex"),
            &releases,
            &|url| {
                merged
                    .iter()
                    .find(|(number, _)| {
                        url.eq_ignore_ascii_case(&format!(
                            "https://github.com/maddada/ghostex/pull/{number}"
                        ))
                    })
                    .map(|(_, at)| *at)
            },
        )
    }

    fn question(title: &str, choices: &[&str]) -> String {
        let choices: String = choices
            .iter()
            .map(|label| format!("<gx-choice value=\"{label}\">{label}</gx-choice>"))
            .collect();
        format!("<gx-questions><gx-question name=\"q\" title=\"{title}\">{choices}</gx-question></gx-questions>")
    }

    const LINK: &str = "<a href=\"https://github.com/maddada/Ghostex/pull/1730\">PR #1730</a>";

    /// The pages the user found in Pings on 2026-12-24.
    #[test]
    fn a_page_whose_pull_request_merged_or_release_shipped_is_over() {
        let merge = format!("{LINK}{}", question("Should this fix be merged?", &["Yes"]));
        assert_eq!(
            over("Windows", &merge, &[(1730, 2_000)], &[]).as_deref(),
            Some("Merged")
        );
        // Named in words, with no link.
        let named = question("What should happen with PR #1756?", &["Merge it", "Wait"]);
        assert_eq!(
            over("Windows popups", &named, &[(1756, 2_000)], &[]).as_deref(),
            Some("Merged")
        );
        // Its question names the one it is about; the issues it mentions do not matter.
        let issues = format!("Fixes #1739 and #1743.{named}");
        assert_eq!(
            over("Windows popups", &issues, &[(1756, 2_000)], &[]).as_deref(),
            Some("Merged")
        );
        let choice = format!(
            "{LINK}{}",
            question("Can this go in?", &["A. Merge it", "B. No"])
        );
        assert_eq!(
            over("Resources", &choice, &[(1730, 2_000)], &[]).as_deref(),
            Some("Merged")
        );
        let status = question(
            "If the slow fix is the only thing left, what should I do?",
            &["Wait"],
        );
        assert_eq!(
            over(
                "Ghostex 13.9.0: where every session stands",
                &status,
                &[],
                &[("13.9.0", 2_000), ("14.1.0", 3_000)]
            )
            .as_deref(),
            Some("13.9.0 is out")
        );
        let keep = question(
            "This is merged. Keep it, or change something?",
            &["Keep it"],
        );
        assert_eq!(
            over("Crash window", &keep, &[], &[("14.1.0", 2_000)]).as_deref(),
            Some("14.1.0 is out")
        );
    }

    /// Anything less sure stays: these still hold a decision, or nobody can say they do not.
    #[test]
    fn a_page_that_may_still_hold_a_decision_stays() {
        let releases = [("14.1.0", 2_000)];
        let merged = [(1730, 2_000)];
        let stays = |title: &str, body: &str, merged: &[(u32, i64)]| {
            assert_eq!(over(title, body, merged, &releases), None, "{title}");
        };
        let ask = question("Merge this fix?", &["Yes", "No"]);
        stays("Open pull request", &format!("{LINK}{ask}"), &[]);
        stays("No pull request named", &ask, &merged);
        stays(
            "One of two merged",
            &format!("{LINK} and PR #1800{ask}"),
            &merged,
        );
        stays(
            "Merged before the page was made",
            &format!("{LINK}{ask}"),
            &[(1730, 500)],
        );
        let backdrop = question("Which of these should change?", &["All", "None"]);
        stays("A design choice", &format!("{LINK}{backdrop}"), &merged);
        let two = format!(
            "{LINK}<gx-questions><gx-question name=\"m\" title=\"Merge it?\"><gx-choice>Yes</gx-choice></gx-question><gx-question name=\"c\" title=\"Which colour next?\"><gx-choice>Red</gx-choice></gx-question></gx-questions>"
        );
        stays("A second question", &two, &merged);
        stays("Ghostex 14.2.0: what goes in", &backdrop, &[]);
        stays("What 14.1.0 taught us", &backdrop, &[]);
        let later = question("Do this once #12 is merged?", &["Yes"]);
        stays("Not merged yet", &later, &[]);
        let condition = question("If PR #1800 is merged, should I enable it?", &["Yes"]);
        stays("A condition", &condition, &merged);
        let next = question("Which bug from PR #1730 should we fix next?", &["Crash"]);
        stays("Only names a merged one", &next, &merged);
        let before = question(
            "Should I fix the crash before PR #1730 is merged?",
            &["Yes"],
        );
        stays("Only mentions the merge", &before, &merged);
        let unhashed = format!("{LINK}{}", question("Merge PR 1800?", &["Yes"]));
        stays("An open one without its hash", &unhashed, &merged);
        let bare = format!("{LINK} needs #1800{ask}");
        stays("An open one by number alone", &bare, &merged);
        let other =
            format!("<a href=\"https://github.com/other/repo/pull/1730\">PR #1730</a>{ask}");
        stays("Another repository's", &other, &merged);
        stays("Ghostex 14.1.0-beta.1: what is left", &backdrop, &[]);
        stays("Ghostex 14.1.0 beta: what is left", &backdrop, &[]);
    }
}
