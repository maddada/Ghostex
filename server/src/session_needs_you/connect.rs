//! Asks the user to connect something, with a card made for it: `ghostex needs-you connect`, and a
//! Claude cloud start whose account can't read the repository (claude_cloud/start.rs).
//!
//! The row is an ordinary to-do in Ghostex's own words. What the card says and where its buttons
//! go is in packages/gx-chat-core/src/extras/connect_card.rs, with the user's decision on it;
//! connect_watch.rs looks whether it works and settles the row.

use ghostex_gx_chat_core::extras::connect_card::{GithubToClaude, CURRENT_LOGIN, NOT_NOW};
use ghostex_gx_chat_core::menus::native_accounts::account_text;
use serde_json::{json, Map, Value};

use super::store::NeedsYouRecord;
use crate::claude_cloud::{account_facts, pick_claude_account, repository_access, RepoAccess};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

/// How long after a Not now the same connection isn't asked for again.
const NOT_NOW_REST: chrono::Duration = chrono::Duration::minutes(10);

/// What asking for a connection came to.
pub(crate) enum Asked {
    /// The user has the card, as this tag ("Q5").
    Card(String),
    /// They just said Not now to the same one.
    NotNow,
}

/// The email of the connection's Claude account, or its name while no email is known.
pub(super) fn account_label(db: &rusqlite::Connection, account: &str) -> String {
    if account == CURRENT_LOGIN {
        let home = crate::paths::get_gxserver_paths(None).home_dir;
        return crate::accounts::claude_login_email(&home).unwrap_or_default();
    }
    let facts = account_facts(db, account);
    ["accountEmail", "accountName"]
        .iter()
        .find_map(|key| facts.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

/// The row's text for `connection`, with the address masked while Hide emails is on: an app from
/// before the card and notifications show it as it is.
fn detail_of(db: &rusqlite::Connection, connection: &GithubToClaude) -> String {
    connection.detail(&account_text(
        crate::session_chat_notice::account_emails_hidden(),
        &account_label(db, &connection.account),
    ))
}

/// Why a to-do that carries a connection's command is refused, or `None` when its words are
/// Ghostex's own. Its card shows none of the agent's words, so words of its own would be lost.
pub(super) fn words_refusal(
    db: &rusqlite::Connection,
    title: &str,
    detail: &str,
    command: &str,
) -> Option<&'static str> {
    let connection = GithubToClaude::parse(command)?;
    let own = title == GithubToClaude::TITLE && detail == detail_of(db, &connection);
    (!own).then_some(
        "Ask for a connection with `ghostex needs-you connect`. Ghostex writes the card itself.",
    )
}

/// Puts the card above the chat of `session_id` (on its coordinator's item for a coordinator's
/// thread), or answers that it is there already. `answers` is false for a chat whose agent can't
/// be answered, which then only puts it away.
pub(crate) fn ask(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    connection: &GithubToClaude,
    answers: bool,
) -> Result<Asked, DomainStateError> {
    let command = connection.command();
    if let Some(asked) = asked_before(db, repository, project_id, session_id, &command)? {
        super::connect_watch::wake();
        return Ok(asked);
    }
    let mut params = Map::new();
    for (key, value) in [
        ("projectId", json!(project_id)),
        ("sessionId", json!(session_id)),
        ("op", json!("add")),
        ("title", json!(GithubToClaude::TITLE)),
        ("detail", json!(detail_of(db, connection))),
        ("command", json!(command)),
    ] {
        params.insert(key.to_string(), value);
    }
    if answers {
        params.insert("answers".to_string(), json!(["Done", NOT_NOW]));
    }
    let added = super::api::handle_needs_you_request_with_window(
        state,
        &Principal::LocalAgent,
        db,
        repository,
        &params,
        None,
    )?;
    super::connect_watch::wake();
    Ok(Asked::Card(
        added["tag"].as_str().unwrap_or_default().to_string(),
    ))
}

/// The same connection's open row, or the Not now it just got.
fn asked_before(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    command: &str,
) -> Result<Option<Asked>, DomainStateError> {
    let just_now = |at: &str| {
        chrono::DateTime::parse_from_rfc3339(at)
            .is_ok_and(|at| chrono::Utc::now().signed_duration_since(at) < NOT_NOW_REST)
    };
    let key = (project_id.to_string(), session_id.to_string());
    if let Some(thread) = super::thread::coordinator_of(db, &key) {
        let items = crate::coordinators::list_work_items(db, &thread.coordinator_key())?;
        let asks: Vec<_> = items
            .iter()
            .filter(|item| item.dropped_at.is_none())
            .flat_map(|item| &item.asks)
            .filter(|ask| ask.command == command)
            .filter(|ask| {
                ask.from_thread.as_ref().is_some_and(|from| {
                    from.project_id == project_id && from.session_id == session_id
                })
            })
            .collect();
        if let Some(open) = asks.iter().find(|ask| ask.is_open()) {
            return Ok(Some(Asked::Card(open.tag.clone())));
        }
        return Ok(asks
            .iter()
            .any(|ask| ask.answered == NOT_NOW && ask.settled_at.as_deref().is_some_and(just_now))
            .then_some(Asked::NotNow));
    }
    let chat = super::api::session_of(repository, project_id, session_id)?;
    // An automation's run asks on the chat it reports to.
    let record = match super::api::reports_to(repository, &chat, project_id, session_id) {
        Some(target) => NeedsYouRecord::of(&super::api::session_of(
            repository,
            &target.project_id,
            &target.session_id,
        )?),
        None => NeedsYouRecord::of(&chat),
    };
    if let Some(open) = record.open.iter().find(|item| item.command == command) {
        return Ok(Some(Asked::Card(open.tag.clone())));
    }
    Ok(record
        .settled
        .iter()
        .any(|item| {
            item.command == command
                && (item.outcome == "dismissed" || item.answer == NOT_NOW)
                && just_now(&item.at)
        })
        .then_some(Asked::NotNow))
}

/// `connect` (`connect`, and optionally `account`: a saved Claude account's email, number or id,
/// and `repo`): without them, the account a cloud session of the project would start on, and the
/// project's own repository.
pub(super) fn handle(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    if text("connect") != "github-claude" {
        return Err(DomainStateError::bad_request(
            "Ghostex has a card for one connection so far: `ghostex needs-you connect github-claude`. For anything else, sign in with `ghostex connectors` or add a to-do with `ghostex needs-you add`.",
        ));
    }
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    let project = repository
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found("The session's project does not exist."))?;
    let account = match text("account") {
        "" => pick_claude_account(db, &project, None, &Map::new())?
            .get("accountId")
            .and_then(Value::as_str)
            .unwrap_or(CURRENT_LOGIN)
            .to_string(),
        wanted => crate::accounts::saved_claude_account(db, wanted).ok_or_else(|| {
            DomainStateError::not_found(format!(
                "No saved Claude account is called {wanted}. `ghostex accounts` lists them."
            ))
        })?,
    };
    let repo = match text("repo") {
        "" => project["path"]
            .as_str()
            .and_then(crate::work_mode::work_repo_of)
            .ok_or_else(|| {
                DomainStateError::bad_request(
                    "This project has no GitHub repository. Name one with --repo owner/name.",
                )
            })?,
        named => named.to_string(),
    };
    let connection = GithubToClaude::new(&account, &repo)
        .ok_or_else(|| DomainStateError::bad_request("Write the repository as owner/name."))?;
    let access = repository_access(&state.paths.home_dir, db, &account, &repo);
    let answer = |outcome: &str, tag: &str| {
        json!({
            "outcome": outcome,
            "tag": tag,
            "title": GithubToClaude::TITLE,
            "account": account_label(db, &account),
            "repo": repo,
            "checked": access != RepoAccess::Unknown,
        })
    };
    if access == RepoAccess::Readable {
        return Ok(answer("connected", ""));
    }
    Ok(
        match ask(
            state,
            db,
            repository,
            project_id,
            session_id,
            &connection,
            true,
        )? {
            Asked::Card(tag) => answer("asked", &tag),
            Asked::NotNow => answer("notNow", ""),
        },
    )
}
