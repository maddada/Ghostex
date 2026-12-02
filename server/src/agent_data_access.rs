//! What Ghostex reads from the agents on this computer: the Claude and Codex sign-ins choice and the
//! Read chats from outside Ghostex switch, both shown in the What Ghostex reads section of Settings ›
//! Accounts (desktop and phone).
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION:
//! User (Q5481, Q191-Q192, then Q227 on the built section): "make it not "got it" make the user
//! able to not accept this to not use the accounts feature / if he doesn't use the accoutns feature
//! and doesn't accept ... he can keep using ghostex but without showing him his account usage
//! numbers", "the text is too long and scary ... let's please make it simpler", and "don't say
//! "one ok counts on all your computers"". So the row is a short, calm sentence with Allow and
//! Don't allow (the list of files behind Details). The choice is one synced setting
//! (`agentSignIns`, "make that accept work accross all my machines not just 1 machine pls"), so it
//! holds on every computer and the phone, without the page saying so. Don't allow stops every read
//! of the sign-ins ([`sign_ins_allowed`]): no account usage numbers, no free limit reset claims, no
//! Claude cloud sessions, no voice through the ChatGPT sign-in; everything else keeps working and
//! Allow on the same row turns them back on. Before any choice Ghostex reads them as it always has,
//! so nobody loses their usage numbers on update. Supersedes the one OK of the same day.
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION:
//! Coordinator, on the user's behalf (security review of #841): the choice must really hold
//! everywhere. Settings sync carries `agentSignIns` (gx-core `settings_patch_value_allowed`), a
//! computer that updates takes the two settings in as seeds so it never overrides a choice made
//! elsewhere (settings_sync/categories.rs), and gxserver holds them itself when no desktop app is
//! open to save them, from sync or the phone (held_settings.rs, settings_sync/engine.rs
//! `GXSERVER_APPLIES`). Don't allow also stops every `cswap list` /
//! `xswap list` run (accounts/helpers.rs), the automatic login restore (accounts/restore.rs), the
//! default-login checks before `cswap run` (accounts/default_login.rs), the Codex sign-in on cloud
//! boxes, copied in and written back (cloud_boxes/boot_steps.rs, agent_logins.rs), and the
//! agentbox status look at `~/.codex/auth.json`; with no accounts read, switching accounts at a
//! limit and account badges stop too, as does swapping two saved accounts. Cursor, Copilot and Antigravity (on Linux and macOS) stay.
//! A settings file that can't be read keeps the last answer, or reads nothing until it can be
//! read; one restored from an old copy or set aside keeps the last answer too.
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION:
//! User (Q5482 "one global switch", then Q193-Q194): one switch, Read chats from outside Ghostex
//! (`readChatsOutsideGhostex`), on by default, never asked about, synced to every computer, on
//! Settings › Accounts. Off means "only chats Ghostex started": Search by Prompt, Import Sessions
//! (Quick Access › Sessions › External), session search and the Last 30 days chart read only the
//! conversations of sessions Ghostex started, and conversations imported earlier are hidden while
//! it is off. Ghostex still reads the history of the chats it starts, since that is how it shows
//! them.
//!
//! SEE-ALSO: packages/find/src/scan/scope.rs (`SessionScope`), server/src/agent_prompt_search.rs,
//! server/src/external_sessions.rs, server/src/chat_search/, server/src/accounts/history.rs,
//! apps/desktop/src/app/window/settings_modal/tabs/accounts/agent_reads.rs,
//! apps/mobile/app/src/accounts/AgentReadsSection.tsx, packages/gx-core/src/settings_sync/settings_keys.rs.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use ghostex_find::scan::SessionScope;
use serde_json::{json, Value};

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// The sign-ins choice: `{}` until someone chooses, then `{ "choice": "allow"|"deny", "computer", "at" }`.
pub(crate) const SIGN_INS_SETTING: &str = "agentSignIns";
/// Read chats from outside Ghostex (on by default).
pub(crate) const OUTSIDE_CHATS_SETTING: &str = "readChatsOutsideGhostex";

/// Whether a settings object lets Ghostex read chats from outside Ghostex (absent: yes).
pub(crate) fn outside_chats_allowed_in(settings: Option<&Value>) -> bool {
    settings
        .and_then(|settings| settings.get(OUTSIDE_CHATS_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Whether a settings object lets Ghostex read the Claude and Codex sign-ins: yes unless someone
/// chose Don't allow.
pub(crate) fn sign_ins_allowed_in(settings: Option<&Value>) -> bool {
    settings
        .and_then(|settings| settings.pointer(&format!("/{SIGN_INS_SETTING}/choice")))
        .and_then(Value::as_str)
        != Some("deny")
}

/// The two answers, read from this computer's settings file and kept until it changes: Find asks on
/// every keystroke and the sign-in readers on every usage poll.
#[derive(Clone, Copy)]
struct Flags {
    outside_chats: bool,
    sign_ins: bool,
}

/// What the cached answers were read from: the file, its time and its size (a save within the
/// clock's resolution keeps the time but rarely the size), and the same of gxserver's held values
/// (held_settings.rs).
type Stamp = (
    PathBuf,
    Option<(SystemTime, u64)>,
    Option<(SystemTime, u64)>,
);

/// The answers when nothing could be read and nothing was read before: nothing is read until the
/// file can be.
const CLOSED: Flags = Flags {
    outside_chats: false,
    sign_ins: false,
};

fn flags(paths: &GxserverPaths) -> Flags {
    static CACHE: OnceLock<Mutex<Option<(Stamp, Flags)>>> = OnceLock::new();
    let file = paths
        .app_config_dir
        .join(crate::shared_settings_file::SETTINGS_FILE_NAME);
    let stamp: Stamp = (
        file.clone(),
        std::fs::metadata(&file)
            .ok()
            .and_then(|meta| Some((meta.modified().ok()?, meta.len()))),
        crate::held_settings::stamp(paths),
    );
    let cache = CACHE.get_or_init(Default::default);
    let last = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if let Some((cached, flags)) = &last {
        if *cached == stamp && stamp.1.is_some() {
            return *flags;
        }
    }
    // A file that is there but can't be read keeps the last answer (or reads nothing), never
    // the defaults, so a broken read can't turn Don't allow back into reading; a repaired file
    // and values the app's file doesn't say yet are held (CDXC:AgentDataAccess 2026-11-29 in this
    // file and in held_settings.rs).
    let flags = match crate::held_settings::read_with_held(paths) {
        Ok(settings) => Flags {
            outside_chats: outside_chats_allowed_in(settings.as_ref()),
            sign_ins: sign_ins_allowed_in(settings.as_ref()),
        },
        // Held values another process keeps locked too long: not allowed for this check.
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut => return CLOSED,
        Err(_) => return last.map_or(CLOSED, |(_, flags)| flags),
    };
    // Allow or Don't allow: the accounts are read again at once, not from a reading made before.
    if last.is_some_and(|(_, before)| before.sign_ins != flags.sign_ins) {
        crate::accounts::runtime::invalidate_snapshot();
    }
    *cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((stamp, flags));
    flags
}

/// [`sign_ins_allowed`] for the computer whose files are at `paths` (voice reads it this way).
pub(crate) fn sign_ins_allowed_at(paths: &GxserverPaths) -> bool {
    flags(paths).sign_ins
}

/// Whether this computer's settings let Ghostex read chats from outside Ghostex.
pub(crate) fn outside_chats_allowed(paths: &GxserverPaths) -> bool {
    flags(paths).outside_chats
}

/// Whether Ghostex may read the Claude and Codex sign-ins (no one chose Don't allow). Every reader of
/// them asks first: account discovery (accounts/runtime.rs), every `cswap list` / `xswap list`
/// (accounts/helpers.rs `json_command_env`), the Claude token reader that reset claims and Claude
/// cloud sessions use (accounts/claude_resets.rs), the ChatGPT requests of Codex accounts
/// (accounts/helpers.rs `codex_request`), a session's login identity
/// (accounts/session_identity.rs), the login restore and default-login checks
/// (accounts/restore.rs, accounts/default_login.rs), cloud boxes' Codex sign-in
/// (cloud_boxes/boot_steps.rs) and voice's ChatGPT sign-in (voice_agent/chatgpt_signin.rs).
pub(crate) fn sign_ins_allowed() -> bool {
    static PATHS: OnceLock<GxserverPaths> = OnceLock::new();
    flags(PATHS.get_or_init(|| crate::paths::get_gxserver_paths(None))).sign_ins
}

/// What a reader answers when Don't allow is chosen.
pub(crate) const SIGN_INS_NOT_ALLOWED: &str =
    "Ghostex isn't allowed to read your Claude and Codex sign-ins. Allow it in Settings > Accounts.";

/// The agent conversation ids of the sessions Ghostex started (current and earlier ones),
/// lowercase. Conversations imported from outside Ghostex are not among them.
pub(crate) fn ghostex_started_session_ids(paths: &GxserverPaths) -> HashSet<String> {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return HashSet::new();
    };
    // The query reads every row whatever server recorded it, so no server id is needed.
    DomainRepository::new(&db, "")
        .list_ghostex_started_agent_session_ids()
        .map(|ids| ids.into_iter().map(|id| id.to_lowercase()).collect())
        .unwrap_or_default()
}

/// The chats a history reader may read on this computer: all of them, or only Ghostex's own while
/// Read chats from outside Ghostex is off.
pub(crate) fn session_scope(paths: &GxserverPaths) -> SessionScope {
    if outside_chats_allowed(paths) {
        SessionScope::all()
    } else {
        SessionScope::only(ghostex_started_session_ids(paths))
    }
}

/// Whether a session row is a conversation imported from outside Ghostex.
pub(crate) fn is_imported_session(row: &Value) -> bool {
    row.pointer("/runtimeSettings/externalSession")
        .and_then(Value::as_bool)
        == Some(true)
}

/// `/api/readAgentDataAccess`: the choice and the switch as this computer has them, for the phone's
/// Accounts screen, which changes them with `updateSettingsPatch` like any settings write
/// (apps/mobile/app/src/accounts/AgentReadsSection.tsx). An older computer answers `notFound`, and
/// the phone then leaves the section out.
pub(crate) fn read_endpoint_value(paths: &GxserverPaths) -> Value {
    let settings = match crate::held_settings::read_with_held(paths) {
        Ok(settings) => settings,
        // Not read: what gxserver does meanwhile, which is not to read (`flags`).
        Err(_) => Some(json!({
            "agentSignIns": { "choice": "deny" },
            "readChatsOutsideGhostex": false,
        })),
    };
    let choice = settings
        .as_ref()
        .and_then(|settings| settings.get(SIGN_INS_SETTING))
        .filter(|choice| {
            matches!(
                choice.get("choice").and_then(Value::as_str),
                Some("allow" | "deny")
            )
        })
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "signIns": choice,
        "readChatsOutsideGhostex": outside_chats_allowed_in(settings.as_ref()),
    })
}
