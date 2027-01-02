//! An account that keeps its conversations and project memory to itself ("Keep its chats apart" in
//! Settings > Accounts), for an account of another workspace than Personal.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! User (Q3737, GitHub #3352): "we must keep the sharing for all accounts that are not marked as work. ... If you mark an account as a work account or mark it as part of a workspace ... then he can also pick that these settings would work in this case. I want all of the personal workspace account to share the chats". So the switch is off until the person turns it on, only an account outside Personal has it, and an account can't go back to Personal while it is on. Narrows the 2026-09-11 DECISION in history.rs, which shared every account's conversations.
//! A chat of such an account stays on it and no other account's chat moves to it, by hand or automatically: moving would put the conversation in the other account's history. A chat nothing was said in may still switch. Chats from before stay in the shared history and go on under both names (files.rs).
//! The choice is this computer's (settings sync leaves it out) and has a metadata key of its own, so an older Ghostex that rewrites the accounts does not drop it.
//! SEE-ALSO: membership.rs, model.rs (`SavedAccount::keep_apart`), launch.rs (`history_flag`), endpoint.rs (`setKeepApart`, `select`), wake_account.rs, Settings > Accounts (`workspace.rs`).

pub(crate) mod files;
pub(crate) mod leaving;
pub(crate) mod own_files;
mod place;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::{
    claude_resets::ClaudeSlot, conversation_link, drafts, endpoint, helpers, launch, model::*,
    store, wake_account,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use own_files::OwnFiles;
use place::Place;

pub(super) const KEY: &str = "agents.accounts.apart.v1";

/// The ids of the accounts kept apart, one removed from Ghostex included: its chats stay put.
pub(super) fn kept(db: &Connection) -> Result<BTreeSet<String>, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key=?1", [KEY], |row| {
            row.get(0)
        })
        .optional()
        .map_err(store::error)?;
    raw.map_or(Ok(BTreeSet::new()), |text| {
        serde_json::from_str(&text).map_err(store::error)
    })
}

pub(crate) fn save(db: &Connection, id: &str, apart: bool) -> Result<(), DomainStateError> {
    let mut ids = kept(db)?;
    if apart {
        ids.insert(id.to_string());
    } else {
        ids.remove(id);
    }
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        params![KEY, serde_json::to_string(&ids).map_err(store::error)?, chrono::Utc::now().to_rfc3339()],
    )
    .map_err(store::error)?;
    Ok(())
}

pub(super) fn fill(db: &Connection, registry: &mut Registry) -> Result<(), DomainStateError> {
    let ids = kept(db)?;
    for account in &mut registry.accounts {
        account.keep_apart = ids.contains(&account.id);
    }
    registry.kept_apart = ids;
    Ok(())
}

fn data_dir() -> PathBuf {
    #[cfg(test)]
    if let Some((_, data)) = TEST_PLACES.with_borrow(Clone::clone) {
        return data;
    }
    crate::paths::get_gxserver_paths(None).app_data_dir
}

/// The person's home, where the agents and their account helpers keep their files.
fn user_home() -> Result<PathBuf, DomainStateError> {
    #[cfg(test)]
    if let Some((home, _)) = TEST_PLACES.with_borrow(Clone::clone) {
        return Ok(home);
    }
    launch::home()
}

#[cfg(test)]
thread_local! {
    /// The home and data folder of a test's own computer, for this thread.
    static TEST_PLACES: std::cell::RefCell<Option<(PathBuf, PathBuf)>> = Default::default();
}

#[cfg(test)]
pub(crate) fn use_places_for_test(paths: &crate::paths::GxserverPaths) {
    let places = (paths.home_dir.clone(), paths.app_data_dir.clone());
    TEST_PLACES.set(Some(places));
}

fn refused(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// Makes sure what `account` writes from its next start on stays its own. Changes nothing when it
/// is so already, and refuses when it can't be.
pub(super) fn ready(home: &Path, account: &SavedAccount) -> Result<(), String> {
    match account.provider {
        Provider::Claude => {}
        // Codex Swap remembers it, and refuses the main login itself.
        Provider::Codex => return Ok(()),
        Provider::Grok => return Err(GROK_SHARES.to_string()),
    }
    let slot = ClaudeSlot::read(home, &account.selector)?;
    if super::session_identity::is_shared_claude_login(home, &slot) {
        return Err(MAIN_LOGIN.to_string());
    }
    let store = files::store(&data_dir(), &account.id);
    files::settle(&store, Path::new(&slot.session_dir())).map_err(|reason| {
        format!("its chats can't be kept apart right now ({reason}). Close every Claude that runs on it, then try again")
    })
}

/// Every added Grok account's `sessions` is a link to the computer's own `~/.grok/sessions`.
const GROK_SHARES: &str = "Grok Build accounts on a computer always share their chats";

pub(crate) const MAIN_LOGIN: &str = "it is this computer's main login now, whose chats every account shares. Make another account the main login, or turn off Keep its chats apart in Settings > Accounts";

pub(crate) fn private_launch_refused(text: &str) -> bool {
    text.contains("is the active default login") && text.contains("would run plain claude")
}

/// Before `session` starts: its account's history is its own, and a conversation from before that
/// is in it.
pub(crate) fn before_start(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Result<(), DomainStateError> {
    let runtime = &session["runtimeSettings"];
    let Some(id) = runtime["accountId"].as_str() else {
        return Ok(());
    };
    if !kept(repository.db)?.contains(id) {
        finish_sharing(repository.db, id)?;
        return Ok(());
    }
    let registry = store::read(repository.db)?;
    let Some(account) = registry
        .accounts
        .iter()
        .find(|a| a.id == id && !a.user_disabled && !a.selector.is_empty())
    else {
        return Ok(());
    };
    if launch::session_uses_own_login(account.provider, session) {
        return Ok(());
    }
    let home = launch::home()?;
    ready(&home, account)
        .and_then(|()| bring_conversation(&home, account, session))
        .map_err(|reason| {
            launch::account_refusal(
                session,
                Some(account.provider),
                &format!("{}, and {reason}", launch::saved_account_label(account)),
            )
        })
}

fn bring_conversation(home: &Path, account: &SavedAccount, session: &Value) -> Result<(), String> {
    let Some(id) = session["runtimeSettings"]["agentSessionId"]
        .as_str()
        .filter(|id| conversation_link::is_conversation_id(id))
    else {
        return Ok(());
    };
    let (source, own_root, below) = match account.provider {
        Provider::Claude => {
            let own = files::store(&data_dir(), &account.id).join("projects");
            let name = format!("{id}.jsonl");
            if conversation_link::newest_copy(std::slice::from_ref(&own), &name).is_some() {
                return Ok(());
            }
            let roots = conversation_link::projects_roots(home);
            let Some(source) = conversation_link::newest_copy(&roots, &name) else {
                return Ok(());
            };
            let Some(project) = source.parent().and_then(Path::file_name) else {
                return Ok(());
            };
            let below = Path::new(project).join(&name);
            (source, own, below)
        }
        Provider::Codex => {
            let own = codex_home(home, &account.selector)?;
            let Some(source) = crate::agent_transcripts::find_codex_transcript(id) else {
                return Ok(());
            };
            // `sessions/2026/12/30/rollout-….jsonl`, the same place in the account's own folder.
            let Some(below) = below_history(&source) else {
                return Ok(());
            };
            (source, own, below)
        }
        Provider::Grok => return Err(GROK_SHARES.to_string()),
    };
    files::bring_conversation(&source, &own_root, &below)
        .map_err(|error| format!("this conversation can't be opened on it ({error})"))
}

fn below_history(rollout: &Path) -> Option<PathBuf> {
    let folder = rollout.ancestors().find(|folder| {
        folder
            .file_name()
            .is_some_and(|name| name == "sessions" || name == "archived_sessions")
    })?;
    rollout
        .strip_prefix(folder.parent()?)
        .ok()
        .map(Path::to_path_buf)
}

/// The folder Codex Swap runs a saved account in.
fn codex_home(home: &Path, selector: &str) -> Result<PathBuf, String> {
    let read = || -> Option<PathBuf> {
        let raw = std::fs::read(launch::xswap_root(home).join("accounts.json")).ok()?;
        let data: Value = serde_json::from_slice(&raw).ok()?;
        let row = data["accounts"].as_array()?.iter().find(|row| {
            row["number"].as_u64().map(|n| n.to_string()).as_deref() == Some(selector)
        })?;
        row["home"].as_str().map(PathBuf::from)
    };
    read().ok_or_else(|| "Codex Swap's list of accounts can't be read".to_string())
}

/// The account `session`'s conversation belongs to: the one it runs on, unless only another
/// account's own history has it (place.rs), or for a chat without one (found on disk, Import
/// Chats) the account kept apart whose own history holds it.
fn owner(
    ids: &BTreeSet<String>,
    registry: &Registry,
    session: &Value,
    data: &Path,
) -> Option<String> {
    let runtime = &session["runtimeSettings"];
    if let Some(id) = runtime["accountId"].as_str() {
        let place = user_home().map(|home| place::of_chat(&home, data, ids, registry, session));
        return Some(match place {
            Ok(Place::OnlyIn(other)) => other,
            _ => id.to_string(),
        });
    }
    let transcript = runtime["agentSessionPath"]
        .as_str()
        .and_then(|path| resolved(Path::new(path)))
        .or_else(|| {
            // The path a switch would find, when the stored one is gone or was never known.
            let id = runtime["agentSessionId"]
                .as_str()
                .filter(|id| conversation_link::is_conversation_id(id))?;
            let found = crate::agent_transcripts::find_claude_transcript(id)
                .or_else(|| crate::agent_transcripts::find_codex_transcript(id))?;
            resolved(&found)
        })?;
    let inside = |folder: PathBuf| {
        std::fs::canonicalize(folder).is_ok_and(|folder| transcript.starts_with(folder))
    };
    // A removed Claude account's too.
    if let Some(id) = ids.iter().find(|id| inside(files::store(data, id))) {
        return Some(id.clone());
    }
    let home = user_home().ok()?;
    registry
        .accounts
        .iter()
        .filter(|a| a.provider == Provider::Codex && !a.selector.is_empty() && ids.contains(&a.id))
        .find(|a| codex_home(&home, &a.selector).is_ok_and(inside))
        .map(|a| a.id.clone())
}

/// Where a conversation's file really lies. Codex packs one that is idle for a week into
/// `<name>.zst`, and gxserver reads that through a plain copy in a folder of its own.
fn resolved(transcript: &Path) -> Option<PathBuf> {
    let source = crate::codex_rollout_archive::source_rollout_path(transcript);
    let file = std::fs::canonicalize(source.parent()?)
        .ok()?
        .join(source.file_name()?);
    match std::fs::canonicalize(&file) {
        Ok(real) => Some(real),
        Err(_) => file.with_extension("jsonl.zst").is_file().then_some(file),
    }
}

/// Gives a chat without an account the account kept apart that its conversation belongs to, so it
/// starts there instead of in a bare profile folder, which Claude Swap may have deleted.
///
/// Whether `runtime` changed.
pub(crate) fn claim(
    db: &Connection,
    runtime: &mut Map<String, Value>,
) -> Result<bool, DomainStateError> {
    let ids = kept(db)?;
    if ids.is_empty() || runtime.get("accountId").is_some_and(Value::is_string) {
        return Ok(false);
    }
    let registry = store::read(db)?;
    let session = json!({ "runtimeSettings": &*runtime });
    let Some(id) = owner(&ids, &registry, &session, &data_dir()) else {
        return Ok(false);
    };
    let Some(account) = registry
        .accounts
        .iter()
        .find(|a| a.id == id && !a.selector.is_empty())
    else {
        return Ok(false);
    };
    if launch::session_uses_own_login(account.provider, &session) {
        return Ok(false);
    }
    let command = launch::command(&launch::home()?, account)?;
    launch::assign(runtime, account, command)?;
    // The account's command names the folder now.
    runtime.remove("externalAgentHome");
    Ok(true)
}

/// [`claim`] for a chat that is about to start, and for one that has an account already whatever
/// an older Ghostex left wrong ([`corrected`]).
pub(crate) fn claimed(
    repository: &DomainRepository<'_>,
    session: Value,
) -> Result<Value, DomainStateError> {
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if claim(repository.db, &mut runtime)? {
        return endpoint::update_session_changes(repository, &session, &runtime, Map::new());
    }
    let Ok(home) = launch::home() else {
        return Ok(session);
    };
    corrected(repository, session, &home, &data_dir())
}

/// Puts a chat back on the account whose own history alone has its conversation, and gives it the
/// start command that fits its account's switch.
///
/// CDXC:AgentProviders 2026-12-30 WHY:
/// The switch rewrites the command of every chat there is (`endpoint::reassign_sessions`), but a chat made after going back to 15.0.2, or restored from before the switch was changed, still carries the other one. Codex Swap follows the option it is given: `--share-history` on an account kept apart shared its folder again, or refused the chat once the account had chats of its own.
fn corrected(
    repository: &DomainRepository<'_>,
    session: Value,
    home: &Path,
    data: &Path,
) -> Result<Value, DomainStateError> {
    let runtime = &session["runtimeSettings"];
    let Some(saved) = runtime["accountId"].as_str() else {
        return Ok(session);
    };
    let ids = kept(repository.db)?;
    let started_with = started_with(runtime);
    if ids.is_empty() && !started_with.contains(&launch::OWN_HISTORY) {
        return Ok(session);
    }
    let registry = store::read(repository.db)?;
    let find = |id: &str| {
        let mut accounts = registry.accounts.iter();
        accounts.find(|a| a.id == id && !a.selector.is_empty())
    };
    if !drafts::needs_fresh_launch(&session) {
        match place::of_chat(home, data, &ids, &registry, &session) {
            Place::OnlyIn(id) => {
                if let Some(account) = find(&id) {
                    let command = launch::command(home, account)?;
                    return wake_account::move_conversation(repository, session, account, command);
                }
            }
            Place::Several(having) => {
                let names: Vec<String> = having
                    .iter()
                    .filter_map(|id| find(id))
                    .map(SavedAccount::display_name)
                    .collect();
                let label = launch::account_label(
                    runtime["accountSlot"].as_str().unwrap_or_default(),
                    runtime["accountName"].as_str().unwrap_or_default(),
                );
                return Err(launch::account_refusal(
                    &session,
                    find(&having[0]).map(|a| a.provider),
                    &format!(
                        "{label}, which doesn't have this conversation. These accounts keep their chats apart and each have one: {}. Nothing was changed. To choose one, turn off Keep its chats apart for it in Settings > Accounts",
                        names.join(", ")
                    ),
                ));
            }
            Place::Reached | Place::Nowhere => {}
        }
    }
    let Some(account) = find(saved) else {
        return Ok(session);
    };
    let fits = launch::history_flag(account.keep_apart);
    let require_session = account.provider == Provider::Claude && account.keep_apart;
    let commands_match = ["agentCommand", "accountCommand"]
        .iter()
        .filter_map(|key| runtime[*key].as_str())
        .all(|command| {
            let mut flags = command.split_whitespace().take_while(|word| *word != "--");
            let private = flags.clone().any(|word| word == launch::OWN_HISTORY);
            !private || flags.any(|word| word == launch::REQUIRE_SESSION) == require_session
        });
    if commands_match
        && started_with.iter().all(|flag| *flag == fits)
        && (!require_session || started_with.contains(&launch::OWN_HISTORY))
    {
        return Ok(session);
    }
    let command = match launch::command(home, account) {
        Ok(command) => command,
        // The checks of the start itself say what is wrong with this account.
        Err(_) if !account.keep_apart => return Ok(session),
        Err(error) => return Err(error),
    };
    let (runtime, settings) = endpoint::relaunched(repository, &session, account, command)?;
    let settings = Map::from_iter([("launchSettings".to_string(), Value::Object(settings))]);
    endpoint::update_session_changes(repository, &session, &runtime, settings)
}

/// The history options in the account commands a chat has stored; none for Grok.
fn started_with(runtime: &Value) -> Vec<&'static str> {
    let shared = launch::history_flag(false);
    ["agentCommand", "accountCommand"]
        .iter()
        .filter_map(|key| runtime[*key].as_str())
        // What follows `--` is the agent's own.
        .flat_map(|command| command.split_whitespace().take_while(|word| *word != "--"))
        .filter_map(|word| {
            [shared, launch::OWN_HISTORY]
                .into_iter()
                .find(|flag| *flag == word)
        })
        .collect()
}

/// Refuses to move a conversation off an account kept apart, or onto one.
pub(crate) fn refuse_move(
    db: &Connection,
    registry: &Registry,
    session: &Value,
    to: Option<&str>,
) -> Result<(), DomainStateError> {
    match Moves::of(db, registry, session)?.refusal(to) {
        Some(message) => Err(refused(message)),
        None => Ok(()),
    }
}

/// `agents::session_has_no_conversation`, except that a conversation only an own history has is
/// found by its id, also when the path the chat saved leads nowhere.
pub(crate) fn has_no_conversation(
    db: &Connection,
    registry: &Registry,
    session: &Value,
) -> Result<bool, DomainStateError> {
    Ok(crate::agents::session_has_no_conversation(db, session)
        && Moves::of(db, registry, session)?.holder().is_none())
}

/// The own histories on this computer, for the step that links a conversation's file.
pub(super) fn own_files(registry: &Registry) -> Result<OwnFiles, DomainStateError> {
    Ok(OwnFiles::read(&user_home()?, &data_dir(), registry))
}

/// Why the chat of a removed account can't go on with this computer's login.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stays {
    /// It can.
    #[default]
    No,
    /// The removed account kept its chats apart: adding it again helps.
    WithRemoved,
    /// The conversation belongs to this account of Ghostex, which it may switch to.
    With(String),
    /// It was kept apart, and no account can be named that has it.
    Unclear,
}

/// Where one chat may move. The card of a removed account, the account menu and the switch itself
/// all ask this, so none offers what another refuses. Whose conversation it is takes a look
/// through folders, so it is asked once for all the accounts a menu lists.
pub(super) struct Moves<'a> {
    db: &'a Connection,
    registry: &'a Registry,
    session: &'a Value,
    ids: BTreeSet<String>,
    owner: Option<String>,
    /// The account kept apart that alone has the conversation, whichever the chat is saved with.
    holder: std::cell::OnceCell<Option<String>>,
    empty: std::cell::OnceCell<bool>,
}

impl<'a> Moves<'a> {
    pub(super) fn of(
        db: &'a Connection,
        registry: &'a Registry,
        session: &'a Value,
    ) -> Result<Self, DomainStateError> {
        let ids = kept(db)?;
        let owner = if ids.is_empty() {
            None
        } else {
            owner(&ids, registry, session, &data_dir())
        };
        Ok(Self {
            db,
            registry,
            session,
            ids,
            owner,
            holder: Default::default(),
            empty: Default::default(),
        })
    }

    /// Asked only when the saved account doesn't settle it: this looks through folders.
    fn holder(&self) -> Option<&str> {
        let find = || {
            let home = user_home().ok()?;
            let own = own_files(self.registry).ok()?;
            conversation_link::held_by(&home, &own, self.session)
        };
        self.holder.get_or_init(find).as_deref()
    }

    pub(super) fn stays(&self) -> Stays {
        if self.refusal(None).is_none() {
            return Stays::No;
        }
        let known = |id: &str| self.registry.accounts.iter().find(|a| a.id == id);
        let saved = self.session["runtimeSettings"]["accountId"].as_str();
        let owner = self.owner.as_deref().filter(|id| self.ids.contains(*id));
        match owner {
            Some(id) if known(id).is_some() => Stays::With(
                known(id)
                    .map(SavedAccount::display_name)
                    .unwrap_or_default(),
            ),
            // Unless accounts still in Ghostex have the conversation, more than one of them.
            Some(_) if owner == saved && self.holder().is_none_or(|id| known(id).is_none()) => {
                Stays::WithRemoved
            }
            _ => Stays::Unclear,
        }
    }

    pub(super) fn refusal(&self, to: Option<&str>) -> Option<String> {
        let owner = self.owner.as_deref();
        if self.ids.is_empty() || owner == to {
            return None;
        }
        let apart = |id: &&str| self.ids.contains(*id);
        let from = owner.filter(apart).or_else(|| self.holder());
        if from.is_none() && to.filter(apart).is_none() {
            return None;
        }
        let empty = || crate::agents::session_has_no_conversation(self.db, self.session);
        // A chat whose saved path leads nowhere looks empty, also when its file lies elsewhere.
        if *self.empty.get_or_init(empty) && self.holder().is_none() {
            return None;
        }
        let name = |id: &str| {
            let account = self.registry.accounts.iter().find(|a| a.id == id);
            account.map_or("This account".to_string(), SavedAccount::display_name)
        };
        Some(match (from, to) {
            (Some(from), _) => format!(
                "{} keeps its chats apart, so this chat stays on it. Start a new chat to use another account.",
                name(from)
            ),
            (None, to) => format!(
                "{} keeps its chats apart, so this chat can't move to it. Start a new chat on it instead.",
                name(to.unwrap_or_default())
            ),
        })
    }
}

/// What the switch did.
pub(super) enum Switched {
    /// Nothing yet: this many chats run on the account.
    WaitsForChats(usize),
    Done(Option<files::Brought>),
}

/// Turns "Keep its chats apart" on or off for `account`, putting its running chats to sleep first
/// when `sleep` says so. Callers hold the accounts' mutation gate.
pub(super) fn switch(
    state: &AppState,
    repository: &DomainRepository<'_>,
    account: &SavedAccount,
    apart: bool,
    sleep: bool,
) -> Result<Switched, DomainStateError> {
    let home = &state.paths.home_dir;
    if account.selector.is_empty() {
        return Err(refused("Sign in to this account on this computer first."));
    }
    // Everything that can refuse comes before a chat is put to sleep.
    launch::validate_identity(home, account)?;
    if apart {
        check(home, account)?;
    }
    let running: Vec<Value> = repository
        .list_sessions(None)?
        .into_iter()
        .filter(|session| {
            session["lifecycleState"] == "running"
                && session["runtimeSettings"]["accountId"] == account.id.as_str()
                && !launch::session_uses_own_login(account.provider, session)
        })
        .collect();
    if !running.is_empty() && !sleep {
        return Ok(Switched::WaitsForChats(running.len()));
    }
    for session in &running {
        super::endpoint::cycle(state, repository, session, "/api/sleepSession")?;
    }
    // Turning it on, the choice comes first: stopped halfway, the account's next start finishes it
    // (`ready`). Saved last, the account could already write into its own folder while Ghostex says
    // its chats are shared. Turning it off, the chats are back before the choice changes.
    if apart {
        save(repository.db, &account.id, true)?;
    }
    let brought = match switch_history(state, account, apart) {
        Ok(brought) => brought,
        Err(refusal) => {
            if apart && back_to_shared(state, account) {
                save(repository.db, &account.id, false)?;
            }
            return Err(refusal);
        }
    };
    if !apart {
        save(repository.db, &account.id, false)?;
        finish_sharing(repository.db, &account.id)?;
    }
    Ok(Switched::Done(brought))
}

fn switch_history(
    state: &AppState,
    account: &SavedAccount,
    apart: bool,
) -> Result<Option<files::Brought>, DomainStateError> {
    let home = &state.paths.home_dir;
    Ok(match account.provider {
        Provider::Codex => {
            codex_swap(home, account, apart)?;
            None
        }
        // Never on (`check`), so there is nothing to turn off.
        Provider::Grok => None,
        Provider::Claude => {
            let slot = ClaudeSlot::read(home, &account.selector).map_err(refused)?;
            let profile = PathBuf::from(slot.session_dir());
            wait_until_quiet(&profile)?;
            if apart {
                ready(home, account)
                    .map_err(|reason| refused(format!("Not turned on: {reason}.")))?;
                None
            } else {
                let store = files::store(&state.paths.app_data_dir, &account.id);
                share_again(home, &store, &profile).map_err(|error| {
                    refused(format!("Its chats couldn't be shared again ({error}). Nothing is lost: they are still in {}.", store.display()))
                })?
            }
        }
    })
}

/// A chat that started while its account was being shared again could still read the old choice and
/// set the account apart once more. Its history joins the shared one as soon as nothing runs on the
/// account: right after the choice is saved, else at a later start.
fn finish_sharing(db: &Connection, id: &str) -> Result<(), DomainStateError> {
    let store = files::store(&data_dir(), id);
    if !store.is_dir() {
        return Ok(());
    }
    let registry = store::read(db)?;
    let account = registry
        .accounts
        .iter()
        .find(|a| a.id == id && a.provider == Provider::Claude && !a.selector.is_empty());
    let home = launch::home()?;
    if let Some(slot) = account.and_then(|a| ClaudeSlot::read(&home, &a.selector).ok()) {
        share_when_quiet(&home, &store, Path::new(&slot.session_dir()));
    }
    Ok(())
}

/// One that fails stays where it is, and the next start tries again.
fn share_when_quiet(home: &Path, store: &Path, profile: &Path) -> bool {
    super::hub::launch::profile_is_quiescent(profile).is_ok()
        && share_again(home, store, profile).is_ok()
}

fn share_again(
    home: &Path,
    store: &Path,
    profile: &Path,
) -> std::io::Result<Option<files::Brought>> {
    let claude = ghostex_paths::agent_homes::claude_default_home(home);
    files::unsettle(store, profile)?;
    files::bring_back(store, &claude)
}

/// After turning it on was refused: whether the account shares its chats, with anything done
/// halfway undone. Otherwise the choice stays on, which is what the account does then.
fn back_to_shared(state: &AppState, account: &SavedAccount) -> bool {
    let home = &state.paths.home_dir;
    match account.provider {
        Provider::Claude => ClaudeSlot::read(home, &account.selector).is_ok_and(|slot| {
            let store = files::store(&state.paths.app_data_dir, &account.id);
            share_again(home, &store, Path::new(&slot.session_dir())).is_ok()
        }),
        // Codex Swap undoes its own half; only one that didn't answer in time may have done it.
        Provider::Codex => codex_home(home, &account.selector).map_or(true, |own| {
            let sessions = own.join("sessions");
            super::hub::launch::is_link(&sessions) || !sessions.exists()
        }),
        Provider::Grok => true,
    }
}

/// Whether `account` can be kept apart on this computer at all.
fn check(home: &Path, account: &SavedAccount) -> Result<(), DomainStateError> {
    if account.provider == Provider::Grok {
        return Err(refused(format!("{GROK_SHARES}.")));
    }
    let helper = account.provider.helper();
    let tool = helpers::tool_label(helper);
    let executable = helpers::executable(home, helper)
        .ok_or_else(|| refused(format!("Install {tool} in Settings > Accounts first.")))?;
    let main = match account.provider {
        Provider::Claude => super::session_identity::is_shared_claude_login(
            home,
            &ClaudeSlot::read(home, &account.selector).map_err(refused)?,
        ),
        Provider::Codex => is_main_codex_login(home, account),
        Provider::Grok => false,
    };
    if main {
        return Err(refused("This account is this computer's main login, whose chats every account shares. Make another account the main login first."));
    }
    let mut help = crate::platform::process::background_command(executable);
    help.args(["run", "--help"]).env("COLUMNS", "200");
    let knows =
        crate::managed_tools::run::output_within(help, Duration::from_secs(20)).is_ok_and(|out| {
            out.stdout.contains(launch::OWN_HISTORY)
                && (account.provider != Provider::Claude
                    || out.stdout.contains(launch::REQUIRE_SESSION))
        });
    if !knows {
        return Err(refused(format!(
            "{tool} on this computer is too old to keep an account's chats apart. Update it in Settings > Accounts, then try again."
        )));
    }
    Ok(())
}

fn is_main_codex_login(home: &Path, account: &SavedAccount) -> bool {
    let main = ghostex_paths::agent_homes::codex_default_home(home);
    std::fs::read(main.join("auth.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|data| super::codex_identity::codex_auth_identity(&data))
        .is_some_and(|identity| {
            super::codex_identity::identity_matches(Provider::Codex, &account.identity, &identity)
        })
}

/// What Codex Swap says while something still holds the account: a Codex (platform/codex_blockers.rs
/// there keeps this wording for setup.rs), or on a system that can't name it, anything (fsutil.rs).
const ACCOUNT_BUSY: [&str; 2] = ["Codex is running (PID", "account or registry is busy"];

/// Codex Swap makes and takes out the links itself, remembers the choice, and refuses while a
/// Codex runs on the account.
fn codex_swap(home: &Path, account: &SavedAccount, apart: bool) -> Result<(), DomainStateError> {
    let executable = helpers::executable(home, account.provider.helper())
        .ok_or_else(|| refused("Install Codex Swap in Settings > Accounts first."))?;
    // A Codex that was just put to sleep takes a moment to end, as `wait_until_quiet` allows a
    // Claude, and Codex Swap needs the account to itself.
    let until = Instant::now() + Duration::from_secs(8);
    let output = loop {
        let mut command = crate::platform::process::background_command(&executable);
        command.args(["run", &account.selector, launch::history_flag(apart)]);
        if !apart {
            // Without it, Codex Swap refuses to show an account's own history to the others.
            command.arg("--merge-history");
        }
        command.args(["--", "--version"]);
        let output = crate::managed_tools::run::output_within(command, Duration::from_secs(60))
            .map_err(|_| refused("Codex Swap didn't answer. Try again."))?;
        if output.status.success() {
            return Ok(());
        }
        if Instant::now() >= until || !ACCOUNT_BUSY.iter().any(|said| output.stderr.contains(said))
        {
            break output;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    let line = output
        .stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty());
    Err(refused(format!(
        "Codex Swap refused: {}",
        line.unwrap_or("no reason given.")
    )))
}

/// A Claude that was just put to sleep takes a moment to end.
fn wait_until_quiet(profile: &Path) -> Result<(), DomainStateError> {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match super::hub::launch::profile_is_quiescent(profile) {
            Ok(()) => return Ok(()),
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(200)),
            Err(reason) => {
                return Err(refused(format!(
                    "A Claude still runs on this account ({reason}). Close it, then try again."
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat that started in between set the account apart again after its chats were back.
    #[cfg(unix)]
    #[test]
    fn a_chat_started_while_sharing_again_joins_the_others_later() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let shared = ghostex_paths::agent_homes::claude_default_home(&home).join("projects/p");
        let (store, profile) = (files::store(&home, "claude-work"), home.join("swap/2-a"));
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(profile.join("sessions")).unwrap();
        files::settle(&store, &profile).unwrap();
        std::fs::create_dir_all(profile.join("projects/p")).unwrap();
        std::fs::write(profile.join("projects/p/between.jsonl"), "between\n").unwrap();

        // An unreadable record counts as a Claude that may still run.
        let record = profile.join("sessions/1.json");
        std::fs::write(&record, "{").unwrap();
        assert!(!share_when_quiet(&home, &store, &profile));
        assert!(profile.join("projects/p/between.jsonl").is_file());
        assert!(!shared.join("between.jsonl").exists());

        std::fs::remove_file(record).unwrap();
        assert!(share_when_quiet(&home, &store, &profile));
        assert_eq!(
            std::fs::read_to_string(shared.join("between.jsonl")).unwrap(),
            "between\n"
        );
        assert!(!store.is_dir());
    }

    /// Import Chats and the outside-chat list keep no account with a chat they found.
    #[cfg(unix)]
    #[test]
    fn a_chat_found_in_an_accounts_own_history_belongs_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let own = files::store(&data, "claude-work").join("projects/p");
        let shared = dir.path().join("claude/projects/p");
        let profile = dir.path().join("swap/sessions/2-a");
        for folder in [&own, &shared, &profile] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(own.join("own.jsonl"), "own\n").unwrap();
        std::fs::write(shared.join("shared.jsonl"), "shared\n").unwrap();
        std::os::unix::fs::symlink(own.parent().unwrap(), profile.join("projects")).unwrap();

        let ids = BTreeSet::from(["claude-work".to_string()]);
        let of = |runtime: Value| {
            let session = json!({ "runtimeSettings": runtime });
            owner(&ids, &Registry::default(), &session, &data)
        };
        let at = |path: PathBuf| of(json!({ "agentSessionPath": path }));
        assert_eq!(at(own.join("own.jsonl")).as_deref(), Some("claude-work"));
        // By the account's profile, which only links there.
        let linked = profile.join("projects/p/own.jsonl");
        assert_eq!(at(linked.clone()).as_deref(), Some("claude-work"));
        assert_eq!(at(shared.join("shared.jsonl")), None);
        // Packed by Codex: only `<name>.zst` is there.
        std::fs::write(own.join("packed.jsonl.zst"), "").unwrap();
        assert_eq!(at(own.join("packed.jsonl")).as_deref(), Some("claude-work"));
        // The account a chat runs on decides, wherever its file lies.
        let runs_on = json!({ "accountId": "claude-other", "agentSessionPath": linked });
        assert_eq!(of(runs_on).as_deref(), Some("claude-other"));
    }
}
