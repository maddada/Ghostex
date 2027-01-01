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

pub(crate) fn login_identity(provider: Provider, root: &Path, home: &Path) -> Option<String> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    if provider == Provider::Grok {
        return super::grok_homes::identity_in(root);
    }
    if provider == Provider::Claude {
        let path = if root == ghostex_paths::agent_homes::claude_default_home(&home) {
            ghostex_paths::agent_homes::claude_json_path(&home)
        } else {
            root.join(".claude.json")
        };
        return super::claude_json_cache::read_claude_json_summary(&path)
            .and_then(|summary| summary.login_identity());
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
