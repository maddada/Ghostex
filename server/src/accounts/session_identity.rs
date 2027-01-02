use super::model::{Provider, Registry};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn match_account_by_identity<'a>(
    registry: &'a Registry,
    provider: Provider,
    identity: &str,
) -> Option<&'a str> {
    let accounts = || {
        registry
            .accounts
            .iter()
            .filter(|account| account.provider == provider)
    };
    // An exact identity first, so a legacy workspace-only Codex identity never takes a session that a member's own account matches.
    accounts()
        .find(|account| !identity.is_empty() && account.identity == identity)
        .or_else(|| {
            accounts().find(|account| {
                super::codex_identity::identity_matches(provider, &account.identity, identity)
            })
        })
        .map(|account| account.id.as_str())
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .zip(std::fs::canonicalize(b).ok())
            .is_some_and(|(a, b)| a == b)
}

/// CDXC:AgentProviders 2026-09-09 WHY:
/// Imported and older CLI sessions can use a saved login without a Ghostex accountId binding.
/// Resolve display stats by the configured home's login identity, never by the default account or transcript folder's slot number; shared history can cross account homes.
/// This read-only association does not change the session's launch command or continuation policy.
pub(crate) fn display_account_id<'a>(
    registry: &'a Registry,
    provider: Provider,
    session: &'a Value,
    home: &Path,
) -> Option<&'a str> {
    if let Some(id) = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return Some(id);
    }
    let root = configured_home(session, provider)?;
    // A shared-history Claude Swap session links its `projects/` folder into `~/.claude/projects`,
    // so an unbound transcript path cannot identify which slot actually ran it.
    if provider == Provider::Claude
        && session
            .pointer("/runtimeSettings/externalAgentHome")
            .and_then(Value::as_str)
            .is_none()
        && std::fs::symlink_metadata(root.join("projects"))
            .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return None;
    }
    let identity = login_identity(provider, &root, home)?;
    match_account_by_identity(registry, provider, &identity)
}

/// The saved account a session actually runs on: its `accountId`, else the account of a
/// non-default profile folder (`configured_home`), never a match through the computer's default
/// `~/.claude` or `~/.codex` folder.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// GitHub #3251: a chat with no `accountId` that runs plain `claude` (Ghostex AI, Autopilot
/// supervisor, chats from before an account was added) uses the computer's own `~/.claude` login,
/// not any Claude Swap slot. `display_account_id` matched `~/.claude.json` to a saved account for
/// usage display, so Reconnect renewed that saved account's slot instead of `~/.claude` (or
/// skipped signing in when the slot worked), and `login_expired` marked the saved account "Needs
/// sign-in" although only `~/.claude` had expired. Keep `display_account_id` for read-only usage
/// display; sign-in, marks and holds use this.
pub(crate) fn running_account_id<'a>(
    registry: &'a Registry,
    provider: Provider,
    session: &'a Value,
    home: &Path,
) -> Option<&'a str> {
    if let Some(id) = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return Some(id);
    }
    let root = configured_home(session, provider)?;
    // A shared-history Claude Swap session links its `projects/` folder into `~/.claude/projects`,
    // so an unbound transcript path cannot identify which slot actually ran it.
    if provider == Provider::Claude
        && session
            .pointer("/runtimeSettings/externalAgentHome")
            .and_then(Value::as_str)
            .is_none()
        && std::fs::symlink_metadata(root.join("projects"))
            .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return None;
    }
    let default_home = match provider {
        Provider::Claude => ghostex_paths::agent_homes::claude_default_home(home),
        Provider::Codex => ghostex_paths::agent_homes::codex_default_home(home),
        Provider::Grok => super::usage_only::grok::grok_home(),
    };
    if same_folder(&root, &default_home) {
        return None;
    }
    let identity = login_identity(provider, &root, home)?;
    match_account_by_identity(registry, provider, &identity)
}

/// The Codex login in the folder `root`, by name.
pub(crate) fn codex_login_identity(root: &Path, home: &Path) -> Option<String> {
    login_identity(Provider::Codex, root, home)
}

/// The short-lived status hook can only use the label. It has no persistent Keychain cache.
pub(crate) fn claude_label(root: &Path, home: &Path) -> Option<String> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    let path = if root == ghostex_paths::agent_homes::claude_default_home(home) {
        ghostex_paths::agent_homes::claude_json_path(home)
    } else {
        root.join(".claude.json")
    };
    super::claude_json_cache::read_claude_json_summary(&path)?.login_identity()
}

/// A private launch must be safe under both the label-based and live-login versions of cswap.
/// Bypass the display cache here. The launch itself also asks cswap to require a session.
pub(super) fn is_shared_claude_login(home: &Path, slot: &super::claude_resets::ClaudeSlot) -> bool {
    if !crate::agent_data_access::sign_ins_allowed() {
        // Only cswap itself can do the final check when Ghostex cannot inspect logins.
        return false;
    }
    let identity = slot.identity();
    let root = super::claude_resets::swap_root(home);
    let label = claude_label(&ghostex_paths::agent_homes::claude_default_home(home), home);
    if label.as_ref() == Some(&identity) {
        return true;
    }
    super::claude_resets::forget_keychain_reads();
    let (live, _) = resolve_default_claude_identity_with(
        &root,
        label,
        || super::restore::default_login(home),
        |num, email| super::restore::saved_login_in_root(&root, num, email),
    );
    live.as_ref() == Some(&identity)
}

pub(crate) fn login_identity(provider: Provider, root: &Path, home: &Path) -> Option<String> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    if provider == Provider::Grok {
        return super::grok_homes::identity_in(root);
    }
    if provider == Provider::Claude {
        let is_default = root == ghostex_paths::agent_homes::claude_default_home(home);
        let labelled = claude_label(root, home);
        if is_default {
            return resolve_default_claude_identity(home, labelled);
        }
        return labelled;
    }
    let path = root.join("auth.json");
    let stamp = std::fs::metadata(&path)
        .ok()
        .map(|meta| (meta.modified().ok(), meta.len()));
    let memo = || LOGIN_MEMO.get_or_init(Default::default);
    if let (Some(stamp), Ok(memo)) = (stamp, memo().lock()) {
        if let Some((_, identity)) = memo.get(&path).filter(|(known, _)| *known == stamp) {
            return identity.clone();
        }
    }
    let identity = read_codex_login_identity(&path);
    if let (Some(stamp), Ok(mut memo)) = (stamp, memo().lock()) {
        memo.insert(path, (stamp, identity.clone()));
    }
    identity
}

/// The login each Codex `auth.json` file named when it had this modification time and size.
///
/// CDXC:AgentProviders 2026-11-10 WHY: the status probe of every working chat asked for its login
/// each second, and each ask parsed a whole `.claude.json` (136 to 420 KB here) for two fields:
/// 179 of 3,605 busy samples of gxserver. Claude `.claude.json` reads now share
/// `accounts::claude_json_cache`, while Codex `auth.json` stays memoized here.
type LoginStamp = (Option<std::time::SystemTime>, u64);
static LOGIN_MEMO: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, (LoginStamp, Option<String>)>>,
> = std::sync::OnceLock::new();

fn read_codex_login_identity(path: &Path) -> Option<String> {
    let data: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    super::codex_identity::codex_auth_identity(&data)
}

/// The login of the CLI home the session's current transcript was written in, which is the login the running CLI uses whatever account the session is assigned to.
///
/// CDXC:AgentProviders 2026-12-10 WHY: `cswap run <N> --share-history` links the account's session profile `projects/` to the default `~/.claude/projects`, and the transcript path Ghostex records is that shared folder, so its home is the default Claude folder whatever account wrote it. Its `.claude.json` names the computer's default login, not the session's, so for a Claude session on a shared-history saved account the transcript names no login (`None`). On 2026-12-10 account 70's session hit "OAuth session expired" on Linux while the default login was account ST: the mismatch read as "another login wrote this", so the account was never marked Needs sign-in and the session never moved to a ready account.
pub(crate) fn transcript_login_identity(
    provider: Provider,
    session: &Value,
    home: &Path,
) -> Option<String> {
    // Every Grok account shares its conversations: where one lies says nothing about the login.
    if provider == Provider::Grok {
        return None;
    }
    let root = transcript_home(session, provider)?;
    if provider == Provider::Claude
        && root == ghostex_paths::agent_homes::claude_default_home(home)
        && session
            .pointer("/runtimeSettings/accountCommand")
            .and_then(Value::as_str)
            .is_some_and(|command| {
                // `--no-share-history` too: a chat from before its account was kept apart.
                command.contains("-share-history")
            })
    {
        return None;
    }
    login_identity(provider, &root, home)
}

/// The provider folder a session's agent runs in (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`): the one its
/// transcript lives under, else the one its command sets. `None` means the CLI's default folder.
pub(crate) fn session_home(session: &Value, provider: Provider) -> Option<PathBuf> {
    configured_home(session, provider).or_else(|| command_home(session, provider))
}

/// The folder an agent command assigns before its executable (`CODEX_HOME=~/.codex-hub codex`).
fn command_home(session: &Value, provider: Provider) -> Option<PathBuf> {
    let variable = match provider {
        Provider::Codex => "CODEX_HOME=",
        Provider::Claude => "CLAUDE_CONFIG_DIR=",
        Provider::Grok => "GROK_HOME=",
    };
    let command = session
        .pointer("/runtimeSettings/agentCommand")
        .and_then(Value::as_str)?;
    let start = command
        .match_indices(variable)
        .map(|(at, _)| at)
        .find(|&at| {
            command[..at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace)
        })?;
    let rest = &command[start + variable.len()..];
    // A quoted value runs to its closing quote (`CODEX_HOME="/Users/a/Codex Work"`); anything
    // that does not parse whole gives no folder rather than part of one.
    let value = match rest.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let inner = &rest[1..];
            &inner[..inner.find(quote)?]
        }
        _ => {
            let word = rest.split(char::is_whitespace).next().unwrap_or_default();
            if word.contains(['\'', '"', '\\']) {
                return None;
            }
            word
        }
    };
    let path = match value.strip_prefix("~/") {
        Some(rest) => ghostex_paths::user_home_dir().join(rest),
        None => PathBuf::from(value),
    };
    path.is_absolute().then_some(path)
}

fn configured_home(session: &Value, provider: Provider) -> Option<PathBuf> {
    if let Some(root) = session
        .pointer("/runtimeSettings/externalAgentHome")
        .and_then(Value::as_str)
    {
        return Path::new(root).is_absolute().then(|| PathBuf::from(root));
    }
    // Every Grok account writes to the same conversations, so only the command names its folder.
    if provider == Provider::Grok {
        return command_home(session, provider)
            .or_else(|| Some(super::usage_only::grok::grok_home()));
    }
    transcript_home(session, provider)
}

fn transcript_home(session: &Value, provider: Provider) -> Option<PathBuf> {
    let transcript = Path::new(
        session
            .pointer("/runtimeSettings/agentSessionPath")?
            .as_str()?,
    );
    if !transcript.is_absolute() {
        return None;
    }
    let directory = match provider {
        Provider::Codex | Provider::Grok => "sessions",
        Provider::Claude => "projects",
    };
    let home = transcript
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == directory))?
        .parent()?;
    // A coordinator's worker keeps its chat apart from the Codex folder whose login it uses
    // (codex_workers/), which is the one its command names, else Codex's own.
    if provider == Provider::Codex
        && crate::resume_lookup::codex_worker_history().is_some_and(|history| history == home)
    {
        return command_home(session, provider).or_else(|| {
            Some(ghostex_paths::agent_homes::codex_default_home(
                &crate::resume_lookup::home_dir(),
            ))
        });
    }
    Some(home.to_path_buf())
}

/// Resolves the Claude default folder's active login identity, matching Claude Swap 1.8.0's
/// `_active_slot` precedence (`realiti4/claude-swap#642`): when another host (such as Claude
/// Desktop's Code tab) rewrites `~/.claude.json` to name account B while the live default
/// credential belongs to account A, `cswap run A` launches plain `claude` on the default folder,
/// so the live credential decides which managed account is actually running.
///
/// Order:
/// 1. Account/organization UUIDs carried inside the live credential (`claudeAiOauth.accountUuid`),
///    when they fit exactly one slot in `sequence.json`.
/// 2. Refresh-token (or full-credential) lineage match against saved slot credentials: the
///    labelled slot first (fast path), else another non-ruled-out slot when unique.
/// 3. The `~/.claude.json` label (or `None` if step 1 explicitly ruled out the labelled slot).
///
/// Memoized against the parsed `~/.claude.json` label (`labelled`) plus the `(mtime, len)` stamps
/// of `sequence.json` and `~/.claude/.credentials.json`, for at most 5 minutes. Keying on the
/// parsed label rather than `~/.claude.json`'s mtime avoids cache misses when Claude rewrites
/// `~/.claude.json` for project history or settings while the account stays the same, while any
/// `cswap switch` or Claude Desktop relabel changes `labelled` (and/or `sequence.json`),
/// triggering `forget_keychain_reads()` before reading so a switch from A to B is never shadowed
/// by a stale kept macOS Keychain read. The cache lock is never held across Keychain or file I/O.
const DEFAULT_CLAUDE_MEMO_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);
type DefaultClaudeKey = (Option<String>, bool, Option<LoginStamp>, Option<LoginStamp>);
type DefaultClaudeCacheMap = std::collections::HashMap<
    (PathBuf, PathBuf),
    (DefaultClaudeKey, std::time::Instant, Option<String>),
>;

static DEFAULT_CLAUDE_MEMO: std::sync::OnceLock<std::sync::Mutex<DefaultClaudeCacheMap>> =
    std::sync::OnceLock::new();

fn file_stamp(path: &Path) -> Option<LoginStamp> {
    std::fs::metadata(path)
        .ok()
        .map(|meta| (meta.modified().ok(), meta.len()))
}

fn default_claude_key(home: &Path, swap_root: &Path, labelled: Option<&str>) -> DefaultClaudeKey {
    (
        labelled.map(str::to_string),
        swap_root.join("pin-proxy").exists(),
        file_stamp(&swap_root.join("sequence.json")),
        file_stamp(
            &ghostex_paths::agent_homes::claude_default_home(home).join(".credentials.json"),
        ),
    )
}

fn resolve_default_claude_identity(home: &Path, labelled: Option<String>) -> Option<String> {
    let swap_root = super::claude_resets::swap_root(home);
    let cache = DEFAULT_CLAUDE_MEMO.get_or_init(Default::default);
    resolve_default_claude_identity_cached(
        cache,
        home,
        &swap_root,
        labelled,
        std::time::Instant::now(),
        super::claude_resets::forget_keychain_reads,
        || super::restore::default_login(home),
        |num, email| super::restore::saved_login_in_root(&swap_root, num, email),
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_default_claude_identity_cached(
    cache: &std::sync::Mutex<DefaultClaudeCacheMap>,
    home: &Path,
    swap_root: &Path,
    labelled: Option<String>,
    now: std::time::Instant,
    mut forget_keychain: impl FnMut(),
    read_live: impl FnMut() -> Result<Option<String>, ()>,
    read_saved: impl FnMut(&str, &str) -> Result<Option<String>, ()>,
) -> Option<String> {
    let entry_key = (home.to_path_buf(), swap_root.to_path_buf());
    let key = default_claude_key(home, swap_root, labelled.as_deref());
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((known_key, expires_at, cached)) = guard.get(&entry_key) {
            if *known_key == key && now < *expires_at {
                return cached.clone();
            }
        }
    }
    // Cache miss (first read, expired 5-minute TTL, or label / sequence.json / .credentials.json
    // changed): drop kept macOS Keychain reads and perform I/O without holding the cache lock.
    forget_keychain();
    let (resolved, cacheable) =
        resolve_default_claude_identity_with(swap_root, labelled, read_live, read_saved);
    // A locked Keychain can take seconds per call. Retry sooner than a confirmed match,
    // but do not clear all kept reads again on every status refresh.
    let ttl = if cacheable {
        DEFAULT_CLAUDE_MEMO_TTL
    } else {
        std::time::Duration::from_secs(60)
    };
    {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(entry_key, (key, now + ttl, resolved.clone()));
    }
    resolved
}

fn resolve_default_claude_identity_with(
    swap_root: &Path,
    labelled: Option<String>,
    mut read_live: impl FnMut() -> Result<Option<String>, ()>,
    mut read_saved: impl FnMut(&str, &str) -> Result<Option<String>, ()>,
) -> (Option<String>, bool) {
    let live = match read_live() {
        Ok(Some(text)) => text,
        Ok(None) => return (labelled, true),
        // Locked / timed-out Keychain: retry the label after a short delay.
        Err(()) => return (labelled, false),
    };
    let Ok(raw) = std::fs::read(swap_root.join("sequence.json")) else {
        return (labelled, true);
    };
    let Ok(data) = serde_json::from_slice::<Value>(&raw) else {
        return (labelled, true);
    };
    let Some(accounts) = data.get("accounts").and_then(Value::as_object) else {
        return (labelled, true);
    };
    if accounts.is_empty() {
        return (labelled, true);
    }

    let slot_identity = |account: &Value| -> Option<String> {
        let email = account.get("email").and_then(Value::as_str)?.trim();
        let org = account
            .get("organizationUuid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if email.is_empty() {
            return None;
        }
        Some(format!("{}:{org}", email.to_lowercase()))
    };

    let label_slot = labelled.as_deref().and_then(|label| {
        accounts
            .iter()
            .find(|(_, account)| slot_identity(account).as_deref() == Some(label))
            .map(|(num, _)| num.as_str())
    });

    let mut ruled_out = std::collections::HashSet::new();
    // After cswap-pin has run, embedded IDs may belong to the pin. Like cswap, use
    // the login lineage without matching or excluding slots by those IDs.
    if let Some((acct_uuid, org_uuid)) =
        live_credential_account_ids(&live).filter(|_| !swap_root.join("pin-proxy").exists())
    {
        let fits = |account: &Value| -> Option<bool> {
            let own_uuid = account
                .get("uuid")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if own_uuid.is_empty() {
                return None;
            }
            if own_uuid != acct_uuid {
                return Some(false);
            }
            let own_org = account
                .get("organizationUuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            Some(org_uuid.is_empty() || own_org.is_empty() || org_uuid == own_org)
        };
        let mut matched: Vec<&str> = accounts
            .iter()
            .filter(|(_, account)| fits(account) == Some(true))
            .map(|(num, _)| num.as_str())
            .collect();
        if matched.len() > 1 && !org_uuid.is_empty() {
            matched.retain(|num| {
                accounts
                    .get(*num)
                    .and_then(|a| a.get("organizationUuid"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    == org_uuid
            });
        }
        if matched.len() == 1 {
            if let Some(id) = accounts.get(matched[0]).and_then(slot_identity) {
                return (Some(id), true);
            }
        }
        for (num, account) in accounts {
            if fits(account) == Some(false) {
                ruled_out.insert(num.as_str());
            }
        }
    }

    let Some(live_fp) = credential_lineage_fingerprint(&live) else {
        return (labelled, true);
    };
    let mut cacheable = true;
    let mut holds = |num: &str| -> bool {
        let Some(email) = accounts
            .get(num)
            .and_then(|a| a.get("email"))
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty() && !e.contains(['/', '\\', '\0']) && !e.contains(".."))
        else {
            return false;
        };
        match read_saved(num, email) {
            Ok(Some(saved)) => {
                saved == live || credential_lineage_fingerprint(&saved).as_deref() == Some(&live_fp)
            }
            Ok(_) => false,
            Err(()) => {
                cacheable = false;
                false
            }
        }
    };

    if let Some(slot) = label_slot {
        if !ruled_out.contains(slot) && holds(slot) {
            return (labelled, cacheable);
        }
    }

    let mut holders: Vec<&str> = accounts
        .keys()
        .map(String::as_str)
        .filter(|num| Some(*num) != label_slot && !ruled_out.contains(*num) && holds(num))
        .collect();
    if holders.len() == 1 {
        if let Some(id) = accounts.get(holders.pop().unwrap()).and_then(slot_identity) {
            return (Some(id), cacheable);
        }
    }

    let fallback = if label_slot.is_some_and(|slot| ruled_out.contains(slot)) {
        None
    } else {
        labelled
    };
    (fallback, cacheable)
}

fn live_credential_account_ids(credentials: &str) -> Option<(String, String)> {
    let value: Value = serde_json::from_str(credentials).ok()?;
    let oauth = value.get("claudeAiOauth")?;
    let account_uuid = oauth
        .get("accountUuid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let org_uuid = oauth
        .get("organizationUuid")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    Some((account_uuid, org_uuid))
}

fn credential_lineage_fingerprint(credentials: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    if credentials.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<Value>(credentials) {
        if let Some(refresh) = value
            .pointer("/claudeAiOauth/refreshToken")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(format!(
                "sha256:{}",
                hex::encode(Sha256::digest(refresh.as_bytes()))
            ));
        }
    }
    Some(format!(
        "sha256-full:{}",
        hex::encode(Sha256::digest(credentials.as_bytes()))
    ))
}

#[cfg(test)]
mod default_identity_tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

    #[test]
    fn a_locked_keychain_is_retried_after_a_minute() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cache = std::sync::Mutex::new(DefaultClaudeCacheMap::new());
        let start = std::time::Instant::now();
        let mut reads = 0;
        for elapsed in [0, 59, 61] {
            resolve_default_claude_identity_cached(
                &cache,
                home,
                home,
                None,
                start + std::time::Duration::from_secs(elapsed),
                || {},
                || {
                    reads += 1;
                    Err(())
                },
                |_, _| unreachable!(),
            );
        }
        assert_eq!(reads, 2);
    }

    #[test]
    fn private_launch_refuses_both_the_label_and_the_live_default_account() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let root = super::super::claude_resets::swap_root(home);
        let default_dir = ghostex_paths::agent_homes::claude_default_home(home);
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("sequence.json"),
            json!({"accounts":{
                "1":{"uuid":"a","email":"a@example.com","organizationUuid":"org"},
                "2":{"uuid":"b","email":"b@example.com","organizationUuid":"org"}
            }})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            ghostex_paths::agent_homes::claude_json_path(home),
            json!({"oauthAccount":{
                "emailAddress":"b@example.com","organizationUuid":"org"
            }})
            .to_string(),
        )
        .unwrap();
        let live = json!({"claudeAiOauth":{"accountUuid":"a","organizationUuid":"org","refreshToken":"made-up"}}).to_string();
        std::fs::write(default_dir.join(".credentials.json"), &live).unwrap();
        let slot = |n: &str| super::super::claude_resets::ClaudeSlot::read(home, n).unwrap();
        assert!(is_shared_claude_login(home, &slot("1")));
        assert!(is_shared_claude_login(home, &slot("2")));
        std::fs::create_dir(root.join("pin-proxy")).unwrap();
        write_slot(&root, "2", "b@example.com", &live);
        assert!(!is_shared_claude_login(home, &slot("1")));
        assert!(is_shared_claude_login(home, &slot("2")));
    }

    fn write_slot(swap_root: &Path, slot: &str, email: &str, creds: &str) {
        let dir = swap_root.join("credentials");
        std::fs::create_dir_all(&dir).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(creds);
        std::fs::write(dir.join(format!(".creds-{slot}-{email}.enc")), encoded).unwrap();
    }

    #[test]
    fn default_claude_identity_follows_live_credential_when_claude_json_names_another_account() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let default_dir = ghostex_paths::agent_homes::claude_default_home(home);
        std::fs::create_dir_all(&default_dir).unwrap();

        let creds_a = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-a-live",
                "refreshToken": "sk-ant-ort-a",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();
        let creds_b = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-b-live",
                "refreshToken": "sk-ant-ort-b",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();

        // sequence.json has slot 1 (A) and slot 2 (B) in a private swap_root under tmp.
        let swap_root = home.join("claude-swap");
        std::fs::create_dir_all(&swap_root).unwrap();
        std::fs::write(
            swap_root.join("sequence.json"),
            json!({
                "activeAccountNumber": 1,
                "accounts": {
                    "1": { "email": "alice@example.com", "uuid": "uuid-a", "organizationUuid": "org-a" },
                    "2": { "email": "bob@example.com", "uuid": "uuid-b", "organizationUuid": "org-b" }
                }
            })
            .to_string(),
        )
        .unwrap();
        write_slot(&swap_root, "1", "alice@example.com", &creds_a);
        write_slot(&swap_root, "2", "bob@example.com", &creds_b);

        // ~/.claude.json names B (e.g. rewritten by Claude Desktop's Code tab),
        // while the live default credential holds A's token.
        let label_b = Some("bob@example.com:org-b".to_string());
        std::fs::write(default_dir.join(".credentials.json"), &creds_a).unwrap();

        let resolve = |label: Option<String>| {
            let cache = std::sync::Mutex::new(DefaultClaudeCacheMap::new());
            resolve_default_claude_identity_cached(
                &cache,
                home,
                &swap_root,
                label,
                std::time::Instant::now(),
                || {},
                || super::super::restore::default_login(home),
                |num, email| super::super::restore::saved_login_in_root(&swap_root, num, email),
            )
        };

        assert_eq!(
            resolve(label_b.clone()).as_deref(),
            Some("alice@example.com:org-a")
        );

        // Even after A's refresh token rotates, embedded accountUuid + organizationUuid still
        // identifies slot 1 (A) over ~/.claude.json's B label.
        let rotated_a = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-a-rotated",
                "refreshToken": "sk-ant-ort-a-rotated",
                "accountUuid": "uuid-a",
                "organizationUuid": "org-a",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();
        std::fs::write(default_dir.join(".credentials.json"), &rotated_a).unwrap();
        assert_eq!(
            resolve(label_b.clone()).as_deref(),
            Some("alice@example.com:org-a")
        );

        // An unmanaged live login whose accountUuid rules out B returns None rather than B.
        let unmanaged = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-other",
                "refreshToken": "sk-ant-ort-other",
                "accountUuid": "uuid-unmanaged",
                "organizationUuid": "org-unmanaged",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();
        std::fs::write(default_dir.join(".credentials.json"), &unmanaged).unwrap();
        assert_eq!(resolve(label_b.clone()), None);

        // Without any live credential file, falls back to the ~/.claude.json label.
        std::fs::remove_file(default_dir.join(".credentials.json")).unwrap();
        assert_eq!(resolve(label_b.clone()), label_b);

        // Non-default profile reads its own .claude.json directly.
        let session_dir = swap_root.join("sessions/2-bob_example.com");
        std::fs::create_dir_all(&session_dir).unwrap();
        std::fs::write(
            session_dir.join(".claude.json"),
            json!({
                "oauthAccount": {
                    "emailAddress": "bob@example.com",
                    "accountUuid": "uuid-b",
                    "organizationUuid": "org-b"
                }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            login_identity(Provider::Claude, &session_dir, home).as_deref(),
            Some("bob@example.com:org-b")
        );
    }

    #[test]
    fn default_claude_identity_invalidates_keychain_cache_after_switch_and_memoizes_repeats() {
        use std::cell::RefCell;

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let default_dir = ghostex_paths::agent_homes::claude_default_home(home);
        std::fs::create_dir_all(&default_dir).unwrap();
        let swap_root = home.join("claude-swap");
        std::fs::create_dir_all(&swap_root).unwrap();

        let creds_a = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-a",
                "refreshToken": "sk-ant-ort-a",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();
        let creds_b = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-b",
                "refreshToken": "sk-ant-ort-b",
                "expiresAt": 2_000_000_000_000_i64
            }
        })
        .to_string();

        let claude_json = ghostex_paths::agent_homes::claude_json_path(home);
        let seq_json = swap_root.join("sequence.json");

        // Use distinct email lengths so ~/.claude.json and sequence.json sizes always differ
        // across switches even within the same filesystem mtime tick.
        let write_state = |active: u32, email: &str, org: &str, pad: &str| {
            std::fs::write(
                &claude_json,
                json!({
                    "oauthAccount": {
                        "emailAddress": email,
                        "organizationUuid": org
                    },
                    "pad": pad
                })
                .to_string(),
            )
            .unwrap();
            std::fs::write(
                &seq_json,
                json!({
                    "activeAccountNumber": active,
                    "lastUpdated": pad,
                    "accounts": {
                        "1": { "email": "alice@example.com", "uuid": "uuid-a", "organizationUuid": "org-a" },
                        "2": { "email": "bob-second@example.com", "uuid": "uuid-b", "organizationUuid": "org-b" }
                    }
                })
                .to_string(),
            )
            .unwrap();
        };

        // Simulated macOS Keychain with a 5-minute TTL cache that holds stale values until
        // `forget_keychain` clears it.
        struct FakeKeychain {
            real_live: String,
            cached_live: Option<String>,
            real_slots: std::collections::HashMap<String, String>,
            cached_slots: std::collections::HashMap<String, String>,
            forget_calls: usize,
            live_reads: usize,
            slot_reads: usize,
        }
        let kc = RefCell::new(FakeKeychain {
            real_live: creds_a.clone(),
            cached_live: None,
            real_slots: [
                ("1".to_string(), creds_a.clone()),
                ("2".to_string(), creds_b.clone()),
            ]
            .into_iter()
            .collect(),
            cached_slots: std::collections::HashMap::new(),
            forget_calls: 0,
            live_reads: 0,
            slot_reads: 0,
        });

        let call = |cache: &std::sync::Mutex<DefaultClaudeCacheMap>,
                    label: &str,
                    now: std::time::Instant| {
            resolve_default_claude_identity_cached(
                cache,
                home,
                &swap_root,
                Some(label.to_string()),
                now,
                || {
                    // Cache lock must NOT be held across forget/read I/O.
                    assert!(cache.try_lock().is_ok());
                    let mut kc = kc.borrow_mut();
                    kc.forget_calls += 1;
                    kc.cached_live = None;
                    kc.cached_slots.clear();
                },
                || {
                    assert!(cache.try_lock().is_ok());
                    let mut kc = kc.borrow_mut();
                    kc.live_reads += 1;
                    if let Some(cached) = &kc.cached_live {
                        return Ok(Some(cached.clone()));
                    }
                    let fresh = kc.real_live.clone();
                    kc.cached_live = Some(fresh.clone());
                    Ok(Some(fresh))
                },
                |num, _email| {
                    assert!(cache.try_lock().is_ok());
                    let mut kc = kc.borrow_mut();
                    kc.slot_reads += 1;
                    if let Some(cached) = kc.cached_slots.get(num) {
                        return Ok(Some(cached.clone()));
                    }
                    match kc.real_slots.get(num).cloned() {
                        Some(fresh) => {
                            kc.cached_slots.insert(num.to_string(), fresh.clone());
                            Ok(Some(fresh))
                        }
                        None => Ok(None),
                    }
                },
            )
        };

        let cache = std::sync::Mutex::new(DefaultClaudeCacheMap::new());
        let t0 = std::time::Instant::now();

        // 1. Active account is A; first read forgets stale cache and resolves A.
        write_state(1, "alice@example.com", "org-a", "t1");
        assert_eq!(
            call(&cache, "alice@example.com:org-a", t0).as_deref(),
            Some("alice@example.com:org-a")
        );
        assert_eq!(kc.borrow().forget_calls, 1);
        assert_eq!(kc.borrow().live_reads, 1);
        let slots_after_first = kc.borrow().slot_reads;

        // 2. Rewriting ~/.claude.json with the same account (e.g. Claude updating project history
        //    or settings) hits memoization: zero extra Keychain reads and zero forget calls.
        std::fs::write(
            &claude_json,
            json!({
                "oauthAccount": {
                    "emailAddress": "alice@example.com",
                    "organizationUuid": "org-a"
                },
                "projects": { "/some/project": { "lastSessionId": "abc-123-extra-bytes" } }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            call(
                &cache,
                "alice@example.com:org-a",
                t0 + std::time::Duration::from_secs(30)
            )
            .as_deref(),
            Some("alice@example.com:org-a")
        );
        assert_eq!(kc.borrow().forget_calls, 1);
        assert_eq!(kc.borrow().live_reads, 1);
        assert_eq!(kc.borrow().slot_reads, slots_after_first);

        // 3. `cswap switch B` on macOS: ~/.claude.json, sequence.json and real Keychain switch to B,
        //    while the kept Keychain cache STILL holds stale A!
        kc.borrow_mut().real_live = creds_b.clone();
        write_state(2, "bob-second@example.com", "org-b", "t2-switched-to-b");
        assert_eq!(
            call(
                &cache,
                "bob-second@example.com:org-b",
                t0 + std::time::Duration::from_secs(40)
            )
            .as_deref(),
            Some("bob-second@example.com:org-b")
        );
        assert_eq!(kc.borrow().forget_calls, 2);
        assert_eq!(kc.borrow().live_reads, 2);

        // 4. First-call-after-switch case: another caller populated the Keychain cache with stale A
        //    before this process ever populated DefaultClaudeCacheMap.
        let fresh_cache = std::sync::Mutex::new(DefaultClaudeCacheMap::new());
        kc.borrow_mut().cached_live = Some(creds_a.clone());
        assert_eq!(
            call(
                &fresh_cache,
                "bob-second@example.com:org-b",
                t0 + std::time::Duration::from_secs(45)
            )
            .as_deref(),
            Some("bob-second@example.com:org-b")
        );
        assert_eq!(kc.borrow().forget_calls, 3);

        // 5. Claude Desktop Code tab relabels ~/.claude.json to B while real Keychain stays A.
        kc.borrow_mut().real_live = creds_a.clone();
        assert_eq!(
            call(
                &cache,
                "alice@example.com:org-a",
                t0 + std::time::Duration::from_secs(50)
            )
            .as_deref(),
            Some("alice@example.com:org-a")
        );
        assert_eq!(
            call(
                &cache,
                "bob-second@example.com:org-b",
                t0 + std::time::Duration::from_secs(55)
            )
            .as_deref(),
            Some("alice@example.com:org-a")
        );

        // 6. After the 5-minute TTL elapses, even if label and sequence.json stay unchanged, a
        //    Keychain-only change is picked up on the next read.
        kc.borrow_mut().real_live = creds_b.clone();
        assert_eq!(
            call(
                &cache,
                "bob-second@example.com:org-b",
                t0 + std::time::Duration::from_secs(55) + DEFAULT_CLAUDE_MEMO_TTL
            )
            .as_deref(),
            Some("bob-second@example.com:org-b")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::model::SavedAccount;
    use serde_json::json;

    fn claude_account(id: &str, email: &str, org: &str) -> SavedAccount {
        SavedAccount {
            id: id.into(),
            provider: Provider::Claude,
            selector: "1".into(),
            identity: format!("{email}:{org}"),
            name: email.into(),
            color: String::new(),
            indicator: String::new(),
            show_in_titlebar: false,
            eligible: true,
            shared_history: true,
            disabled: None,
            user_disabled: false,
            rigid: false,
            login_expired_at: None,
            login_confirmed_at: None,
            signed_in_at: None,
            synced: None,
            sign_in_ignored: false,
            keep_apart: false,
        }
    }

    #[test]
    fn running_account_id_treats_default_claude_folder_as_own_login_while_display_keeps_match() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        std::fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"one@example.com","organizationUuid":"org-1"}}"#,
        )
        .unwrap();
        let default_transcript = home.join(".claude/projects/demo/s1.jsonl");
        std::fs::create_dir_all(default_transcript.parent().unwrap()).unwrap();
        std::fs::write(&default_transcript, "").unwrap();

        let slot_home = home.join(".local/share/claude-swap/sessions/account-1");
        let slot_transcript = slot_home.join("projects/demo/s2.jsonl");
        std::fs::create_dir_all(slot_transcript.parent().unwrap()).unwrap();
        std::fs::write(
            slot_home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"one@example.com","organizationUuid":"org-1"}}"#,
        )
        .unwrap();
        std::fs::write(&slot_transcript, "").unwrap();

        let mut registry = Registry::default();
        registry
            .accounts
            .push(claude_account("claude:1", "one@example.com", "org-1"));

        let default_session = json!({
            "runtimeSettings": { "agentSessionPath": default_transcript }
        });
        assert_eq!(
            display_account_id(&registry, Provider::Claude, &default_session, home),
            Some("claude:1")
        );
        assert_eq!(
            running_account_id(&registry, Provider::Claude, &default_session, home),
            None
        );

        let bound_session = json!({
            "runtimeSettings": {
                "accountId": "claude:1",
                "agentSessionPath": default_transcript,
            }
        });
        assert_eq!(
            running_account_id(&registry, Provider::Claude, &bound_session, home),
            Some("claude:1")
        );

        let slot_session = json!({
            "runtimeSettings": { "agentSessionPath": slot_transcript }
        });
        assert_eq!(
            running_account_id(&registry, Provider::Claude, &slot_session, home),
            Some("claude:1")
        );
    }
}
