//! Whether a cloud start would get its code from GitHub, asked before Claude Code runs. Why:
//! `UPLOAD_QUESTION` in crate::cloud_runner.

use std::path::Path;

use rusqlite::Connection;
use serde_json::json;

use super::record::{CloudRecord, CloudState};
use super::remote::{login_for, repo_access, Login, RepoAccess};
use super::subworker;
use crate::cloud_runner::NOT_FROM_GITHUB;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_needs_you::connect::{self, Asked};
use ghostex_gx_chat_core::extras::connect_card::{GithubToClaude, CURRENT_LOGIN};

/// The record's mark of a refused start the user was asked to connect GitHub for: the card's tag, or
/// "" when they had just said Not now.
pub(super) const ASKED_TO_CONNECT: &str = "askedToConnect";

/// What claude.ai says about the way of a saved Claude account (or of [`CURRENT_LOGIN`]) to a
/// repository on GitHub. BLOCKING: it asks claude.ai.
pub(crate) fn repository_access(
    home: &Path,
    db: &Connection,
    account: &str,
    repo: &str,
) -> RepoAccess {
    let mut record = CloudRecord::new(CloudState::Draft);
    if account != CURRENT_LOGIN {
        record.raw.insert("accountId".to_string(), json!(account));
    }
    login_for(home, db, &record).map_or(RepoAccess::Unknown, |login| repo_access(&login, repo))
}

/// Shows the card for connecting GitHub after a start its account can't read the repository for:
/// to the worker whose subworker it is, above the cloud chat itself otherwise. Answers what the
/// refused start then says, or `None` when there is no card.
pub(super) fn ask_to_connect(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    record: &mut CloudRecord,
    project_id: &str,
    session_id: &str,
) -> Option<String> {
    let account = record
        .raw
        .get("accountId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(CURRENT_LOGIN)
        .to_string();
    let repo = record.repo.clone()?;
    let connection = GithubToClaude::new(&account, &repo)?;
    // Claude Code refuses for other reasons too. With claude.ai saying that it can read the
    // repository the card would close at once and start the same refused session again.
    if !matches!(
        repository_access(&state.paths.home_dir, db, &account, &repo),
        RepoAccess::NoGithub | RepoAccess::NoApp
    ) {
        return None;
    }
    let worker = subworker::opener_of(db, project_id, session_id);
    let (on_project, on_session) = worker
        .as_ref()
        .map_or((project_id, session_id), |key| (&key.0, &key.1));
    let asked = connect::ask(
        state,
        db,
        repository,
        on_project,
        on_session,
        &connection,
        worker.is_some(),
    )
    .ok()?;
    let refused = format!(
        "This Claude account can't read {repo} on GitHub, so nothing was started or uploaded."
    );
    let (tag, error) = match (asked, worker.is_some()) {
        (Asked::Card(tag), true) => (
            tag,
            format!("{refused} The card for connecting it is in its agent's chat."),
        ),
        (Asked::Card(tag), false) => (
            tag,
            format!("{refused} Connect GitHub on the card, and it starts by itself."),
        ),
        (Asked::NotNow, true) => (String::new(), refused),
        (Asked::NotNow, false) => return None,
    };
    record.raw.insert(ASKED_TO_CONNECT.to_string(), json!(tag));
    Some(error)
}

/// What the worker of a cloud subworker hears about a start that was refused for the connection,
/// or `None` for every other refusal. The record's own error is the user's to read.
pub(super) fn refused_news(record: &CloudRecord) -> Option<String> {
    let tag = record.raw.get(ASKED_TO_CONNECT)?.as_str()?;
    let repo = record.repo.as_deref().unwrap_or("the repository");
    let next = match tag {
        "" => "The user just said Not now to connecting it, so do this part here and say so in your report.".to_string(),
        tag => format!("The user now has a card for connecting it ({tag}), so don't ask them again. \"{tag}: Done\" reaches you when it works: send this subworker its task again then. On \"{tag}: Not now\", do this part here."),
    };
    Some(format!("Your Claude cloud subworker could not start: its Claude account can't read {repo} on GitHub. Nothing was uploaded.\n\n{next}"))
}

/// Refuses a start whose Claude account can't read `repo` on GitHub. Without a clear answer a
/// start the user made goes on (Claude Code still asks before it uploads, and the start stops
/// there), and an agent's subworker does not: nobody watches it, and "don't ask again" would
/// upload work that was never pushed.
pub(super) fn check(
    login: Result<Login, String>,
    repo: Option<&str>,
    subworker: bool,
) -> Result<(), String> {
    let access = match (&login, repo) {
        (Ok(login), Some(repo)) => repo_access(login, repo),
        _ => RepoAccess::Unknown,
    };
    match access {
        RepoAccess::Readable => Ok(()),
        RepoAccess::NoGithub | RepoAccess::NoApp => Err(NOT_FROM_GITHUB.to_string()),
        RepoAccess::Unknown if subworker => Err(format!(
            "Ghostex could not check that this Claude account reads the repository from GitHub, so nothing was started or uploaded. {}",
            // Waiting helps only when Claude's servers gave no answer.
            login.err().unwrap_or_else(|| "Try again in a minute.".to_string())
        )),
        RepoAccess::Unknown => Ok(()),
    }
}
