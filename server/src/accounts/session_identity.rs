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
fn resolve_default_claude_identity(home: &Path, labelled: Option<String>) -> Option<String> {
    resolve_default_claude_identity_in_root(home, &super::claude_resets::swap_root(home), labelled)
}

fn resolve_default_claude_identity_in_root(
    home: &Path,
    swap_root: &Path,
    labelled: Option<String>,
) -> Option<String> {
    let Some(live) = read_default_claude_live_credentials(home) else {
        return labelled;
    };
    let Ok(raw) = std::fs::read(swap_root.join("sequence.json")) else {
        return labelled;
    };
    let Ok(data) = serde_json::from_slice::<Value>(&raw) else {
        return labelled;
    };
    let Some(accounts) = data.get("accounts").and_then(Value::as_object) else {
        return labelled;
    };
    if accounts.is_empty() {
        return labelled;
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
                return Some(id);
            }
        }
        for (num, account) in accounts {
            if fits(account) == Some(false) {
                ruled_out.insert(num.as_str());
            }
        }
    }

    let Some(live_fp) = credential_lineage_fingerprint(&live) else {
        return labelled;
    };
    let holds = |num: &str| -> bool {
        let Some(email) = accounts
            .get(num)
            .and_then(|a| a.get("email"))
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty() && !e.contains(['/', '\\', '\0']) && !e.contains(".."))
        else {
            return false;
        };
        match super::restore::saved_login_in_root(swap_root, num, email) {
            Ok(super::restore::SavedLogin::Present(saved)) => {
                saved == live || credential_lineage_fingerprint(&saved).as_deref() == Some(&live_fp)
            }
            _ => false,
        }
    };

    if let Some(slot) = label_slot {
        if !ruled_out.contains(slot) && holds(slot) {
            return labelled;
        }
    }

    let mut holders: Vec<&str> = accounts
        .keys()
        .map(String::as_str)
        .filter(|num| Some(*num) != label_slot && !ruled_out.contains(*num) && holds(num))
        .collect();
    if holders.len() == 1 {
        if let Some(id) = accounts.get(holders.pop().unwrap()).and_then(slot_identity) {
            return Some(id);
        }
    }

    if label_slot.is_some_and(|slot| ruled_out.contains(slot)) {
        None
    } else {
        labelled
    }
}

fn read_default_claude_live_credentials(home: &Path) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(user) = std::env::var("USER") {
            if !user.is_empty() {
                if let Ok(Some(text)) =
                    super::claude_resets::keychain_read("Claude Code-credentials", &user)
                {
                    if !text.trim().is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }
    let path = ghostex_paths::agent_homes::claude_default_home(home).join(".credentials.json");
    std::fs::read_to_string(path)
        .ok()
        .filter(|text| !text.trim().is_empty())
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

        assert_eq!(
            resolve_default_claude_identity_in_root(home, &swap_root, label_b.clone()).as_deref(),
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
            resolve_default_claude_identity_in_root(home, &swap_root, label_b.clone()).as_deref(),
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
        assert_eq!(
            resolve_default_claude_identity_in_root(home, &swap_root, label_b.clone()),
            None
        );

        // Without any live credential file, falls back to the ~/.claude.json label.
        std::fs::remove_file(default_dir.join(".credentials.json")).unwrap();
        assert_eq!(
            resolve_default_claude_identity_in_root(home, &swap_root, label_b.clone()),
            label_b
        );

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
}
