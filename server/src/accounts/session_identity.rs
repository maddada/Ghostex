use super::model::{Provider, Registry};
use serde_json::Value;
use std::path::{Path, PathBuf};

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
    let identity = login_identity(provider, &root, home)?;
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
                super::codex_identity::identity_matches(provider, &account.identity, &identity)
            })
        })
        .map(|account| account.id.as_str())
}

pub(crate) fn login_identity(provider: Provider, root: &Path, home: &Path) -> Option<String> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    if provider == Provider::Claude {
        let is_default = root == ghostex_paths::agent_homes::claude_default_home(home);
        let path = if is_default {
            ghostex_paths::agent_homes::claude_json_path(home)
        } else {
            root.join(".claude.json")
        };
        let labelled = super::claude_json_cache::read_claude_json_summary(&path)
            .and_then(|summary| summary.login_identity());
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
    let root = transcript_home(session, provider)?;
    if provider == Provider::Claude
        && root == ghostex_paths::agent_homes::claude_default_home(home)
        && session
            .pointer("/runtimeSettings/accountCommand")
            .and_then(Value::as_str)
            .is_some_and(|command| command.contains("--share-history"))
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
        Provider::Codex => "sessions",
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
type DefaultClaudeKey = (Option<String>, Option<LoginStamp>, Option<LoginStamp>);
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
        || read_default_claude_live_credentials(home),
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
    read_saved: impl FnMut(&str, &str) -> Result<super::restore::SavedLogin, ()>,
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
    if cacheable {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            entry_key,
            (key, now + DEFAULT_CLAUDE_MEMO_TTL, resolved.clone()),
        );
    }
    resolved
}

fn resolve_default_claude_identity_with(
    swap_root: &Path,
    labelled: Option<String>,
    mut read_live: impl FnMut() -> Result<Option<String>, ()>,
    mut read_saved: impl FnMut(&str, &str) -> Result<super::restore::SavedLogin, ()>,
) -> (Option<String>, bool) {
    let live = match read_live() {
        Ok(Some(text)) => text,
        Ok(None) => return (labelled, true),
        // Locked / timed-out Keychain: fall back to the label without caching so unlocking recovers.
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
    if let Some((acct_uuid, org_uuid)) = live_credential_account_ids(&live) {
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
            Ok(super::restore::SavedLogin::Present(saved)) => {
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

fn read_default_claude_live_credentials(home: &Path) -> Result<Option<String>, ()> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(user) = std::env::var("USER") {
            if !user.is_empty() {
                match super::claude_resets::keychain_read("Claude Code-credentials", &user) {
                    Ok(Some(text)) if !text.trim().is_empty() => return Ok(Some(text)),
                    Ok(_) => {}
                    Err(()) => {
                        let path = ghostex_paths::agent_homes::claude_default_home(home)
                            .join(".credentials.json");
                        if let Some(text) = std::fs::read_to_string(path)
                            .ok()
                            .filter(|text| !text.trim().is_empty())
                        {
                            return Ok(Some(text));
                        }
                        return Err(());
                    }
                }
            }
        }
    }
    let path = ghostex_paths::agent_homes::claude_default_home(home).join(".credentials.json");
    Ok(std::fs::read_to_string(path)
        .ok()
        .filter(|text| !text.trim().is_empty()))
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
mod tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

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
                || read_default_claude_live_credentials(home),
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
                        return Ok(super::super::restore::SavedLogin::Present(cached.clone()));
                    }
                    match kc.real_slots.get(num).cloned() {
                        Some(fresh) => {
                            kc.cached_slots.insert(num.to_string(), fresh.clone());
                            Ok(super::super::restore::SavedLogin::Present(fresh))
                        }
                        None => Ok(super::super::restore::SavedLogin::Absent),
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
