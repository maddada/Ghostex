//! A Claude chat on the computer's own login (no saved account in Settings > Accounts) whose
//! Claude reported a sign-in error: whether it is such a chat, and whether Claude on this computer
//! reads signed in again.
//!
//! CDXC:AgentProviders 2026-12-15 WHY: GitHub #1629: a Claude chat on the computer's own login
//! answered "Not logged in · Please run /login", and every message the user sent afterwards, a typed
//! `/login` included, waited behind "account recovery", which never acts on a chat without a saved
//! account, so the long prompt waited two days without a word. Such a chat's messages wait for the
//! sign-in instead and say so (session_chat_queue_runtime/scheduler.rs), a typed `/login` reaches
//! a Terminal-based Claude (session_chat_send/send_http.rs), and once Claude reads signed in again
//! (the user ran `/login`, or signed in anywhere else on the computer) the old error stops holding
//! the chat (session_chat_notice_progress.rs), so the waiting messages go out.
//! SEE-ALSO: session_chat_account_sign_in.rs (the card's Sign in on such a chat types `/login`),
//! agent_sign_in.rs (`read_signed_in`, the `claude auth status --json` read).

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::accounts::model::Provider;
use crate::domain::DomainRepository;

/// How long one `claude auth status` read is trusted; a stale one is read again in the background.
const READ_FRESH_FOR: Duration = Duration::from_secs(20);

#[derive(Default)]
struct OwnLogin {
    read_at: Option<Instant>,
    signed_in: Option<bool>,
    /// When a read first said signed in after none, or after one said signed out, in milliseconds.
    signed_in_since: Option<i64>,
    reading: bool,
}

static OWN_LOGIN: Mutex<OwnLogin> = Mutex::new(OwnLogin {
    read_at: None,
    signed_in: None,
    signed_in_since: None,
    reading: false,
});

static CODEX_OWN_LOGIN: Mutex<OwnLogin> = Mutex::new(OwnLogin {
    read_at: None,
    signed_in: None,
    signed_in_since: None,
    reading: false,
});

/// Whether the session is a `provider` chat with no saved account behind it (plain CLI on the
/// computer's own login, or a command with its own profile).
pub(crate) fn uses_own_provider_login_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    provider: Provider,
    session: &Value,
) -> bool {
    let has_account_id = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if has_account_id {
        return false;
    }
    let Some(project_id) = session["projectId"].as_str() else {
        return false;
    };
    let Ok(Some(project)) = repository.get_project(project_id) else {
        return false;
    };
    crate::accounts::launch::provider(&project, session) == Some(provider)
        && crate::session_chat_account_sign_in::session_account_in(
            repository.db,
            provider,
            session,
            home,
        )
        .is_none()
}

/// Whether the session is a Claude chat with no saved account behind it (a plain `claude` on the
/// computer's login, or a command with its own profile), the chats whose sign-in card offers
/// Sign in rather than an account's Sign in again (session_chat_account_sign_in.rs).
pub(crate) fn uses_own_claude_login(repository: &DomainRepository<'_>, session: &Value) -> bool {
    let home = crate::resume_lookup::home_dir();
    uses_own_claude_login_in(repository, &home, session)
}

pub(crate) fn uses_own_claude_login_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    session: &Value,
) -> bool {
    uses_own_provider_login_in(repository, home, Provider::Claude, session)
}

/// What the CLI's own login status check last reported for the computer's default login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwnLoginStatus {
    /// No reading has finished yet (e.g. right after a server restart): callers that would move a
    /// chat away from its own login must wait for the first reading.
    Unknown,
    SignedOut,
    SignedInSince(i64),
}

fn signed_in_status(
    book_mutex: &'static Mutex<OwnLogin>,
    agent_id: &'static str,
) -> OwnLoginStatus {
    let mut book = book_mutex.lock().unwrap_or_else(|e| e.into_inner());
    let stale = book
        .read_at
        .is_none_or(|read_at| read_at.elapsed() >= READ_FRESH_FOR);
    if stale && !book.reading {
        book.reading = true;
        std::thread::spawn(move || {
            let signed_in =
                crate::agent_sign_in::read_signed_in(&crate::resume_lookup::home_dir(), agent_id);
            let mut book = book_mutex.lock().unwrap_or_else(|e| e.into_inner());
            book.reading = false;
            book.read_at = Some(Instant::now());
            match signed_in {
                Some(true) => {
                    if book.signed_in != Some(true) {
                        book.signed_in_since = Some(chrono::Utc::now().timestamp_millis());
                    }
                }
                Some(false) => book.signed_in_since = None,
                // Unreadable keeps what the last read said.
                None => return,
            }
            book.signed_in = signed_in;
        });
    }
    match book.signed_in {
        None => OwnLoginStatus::Unknown,
        Some(false) => OwnLoginStatus::SignedOut,
        Some(true) => match book.signed_in_since {
            Some(since) => OwnLoginStatus::SignedInSince(since),
            None => OwnLoginStatus::Unknown,
        },
    }
}

/// Current reading of Claude's own login on this computer (starts a background refresh when stale).
pub(crate) fn claude_signed_in_status() -> OwnLoginStatus {
    signed_in_status(&OWN_LOGIN, "claude")
}

/// Current reading of Codex's own login on this computer (starts a background refresh when stale).
pub(crate) fn codex_signed_in_status() -> OwnLoginStatus {
    signed_in_status(&CODEX_OWN_LOGIN, "codex")
}

/// Since when Claude on this computer's own login reads signed in, in milliseconds, or `None`
/// while it reads signed out or has not been read yet. Never waits on Claude: a stale reading is
/// renewed on a thread of its own and the kept one is answered meanwhile.
pub(crate) fn claude_signed_in_since() -> Option<i64> {
    match claude_signed_in_status() {
        OwnLoginStatus::SignedInSince(since) => Some(since),
        OwnLoginStatus::Unknown | OwnLoginStatus::SignedOut => None,
    }
}

/// Since when Codex on this computer's own login reads signed in, in milliseconds, or `None`
/// while it reads signed out or has not been read yet.
pub(crate) fn codex_signed_in_since() -> Option<i64> {
    match codex_signed_in_status() {
        OwnLoginStatus::SignedInSince(since) => Some(since),
        OwnLoginStatus::Unknown | OwnLoginStatus::SignedOut => None,
    }
}

/// Whether the session's `provider` runs on the computer's default login (`~/.claude` /
/// `~/.codex`): no saved account, and no command of its own that points the CLI at another
/// profile.
pub(crate) fn runs_default_provider_login_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    provider: Provider,
    session: &Value,
) -> bool {
    uses_own_provider_login_in(repository, home, provider, session)
        && !crate::accounts::launch::session_uses_own_login(provider, session)
}

/// Whether the session's Claude runs on the computer's default login, the one
/// [`claude_signed_in_since`] reads: no saved account, and no command of its own that points
/// Claude at another profile.
pub(crate) fn runs_default_claude_login(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> bool {
    let home = crate::resume_lookup::home_dir();
    runs_default_claude_login_in(repository, &home, session)
}

pub(crate) fn runs_default_claude_login_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    session: &Value,
) -> bool {
    runs_default_provider_login_in(repository, home, Provider::Claude, session)
}

#[cfg(test)]
pub(crate) fn set_claude_signed_in_for_test(signed_in_since: Option<i64>) {
    let mut book = OWN_LOGIN.lock().unwrap_or_else(|e| e.into_inner());
    book.read_at = Some(Instant::now());
    book.reading = false;
    book.signed_in = Some(signed_in_since.is_some());
    book.signed_in_since = signed_in_since;
}

#[cfg(test)]
pub(crate) fn set_claude_unknown_for_test() {
    let mut book = OWN_LOGIN.lock().unwrap_or_else(|e| e.into_inner());
    book.read_at = Some(Instant::now());
    book.reading = false;
    book.signed_in = None;
    book.signed_in_since = None;
}

#[cfg(test)]
pub(crate) fn set_codex_signed_in_for_test(signed_in_since: Option<i64>) {
    let mut book = CODEX_OWN_LOGIN.lock().unwrap_or_else(|e| e.into_inner());
    book.read_at = Some(Instant::now());
    book.reading = false;
    book.signed_in = Some(signed_in_since.is_some());
    book.signed_in_since = signed_in_since;
}
