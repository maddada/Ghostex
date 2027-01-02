//! The steps after a box has a machine, shared by create and resume: install the Linux package,
//! boot box mode, send logins and ticked secrets, and prepare the session. Every function blocks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ghostex_gx_protocol::cloud_box::{
    box_files, box_private_dir, box_verbs, BoxBootResult, BoxBootTicket, BoxInjectedAccount,
    BoxPrepareSessionRequest, BoxPrepareSessionResult, BoxSecretFile, BoxSecretVar, BoxSecretsFile,
    CloudBoxDraftRef, CloudProviderId, ProjectCloudBoxSettings, BOX_BOOT_TICKET_VERSION,
    BOX_GHOSTEX_BIN, DEFAULT_IDLE_STOP_MINUTES,
};
use serde_json::Value;

use super::ops::{Ops, Target};
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// The idle minutes setting (Q1011).
pub(super) fn idle_stop_minutes(state: &AppState) -> u64 {
    crate::shared_settings_file::read_shared_settings(&state.paths)
        .and_then(|settings| {
            settings
                .get(ghostex_gx_protocol::cloud_box::setting_keys::IDLE_STOP_MINUTES)
                .and_then(Value::as_u64)
        })
        .filter(|minutes| *minutes > 0)
        .unwrap_or(DEFAULT_IDLE_STOP_MINUTES)
}

/// Tailcat client keys allowed to reach a box (Q1021 private only): every paired device's key, and
/// this computer's own keys for its boxes (CDXC:CloudBoxes 2026-11-21 in home_keys.rs).
pub(super) fn allowed_device_keys(state: &AppState) -> Vec<String> {
    let mut keys: Vec<String> = paired_device_keys(&state.paths)
        .unwrap_or_default()
        .into_iter()
        .chain(super::home_keys::public_keys(&state.paths))
        .filter(|key| !key.trim().is_empty())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Every paired device's tailcat client key; `None` when the paired devices can't be read.
pub(super) fn paired_device_keys(paths: &GxserverPaths) -> Option<Vec<String>> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let devices = crate::remote_access::RemotePairingRepository::new(&db)
        .list_devices()
        .ok()?;
    Some(
        devices
            .into_iter()
            .filter_map(|device| device.tailcat_client_key)
            .filter(|key| !key.trim().is_empty())
            .collect(),
    )
}

/// The boot ticket of a box.
pub(super) fn ticket(
    state: &AppState,
    box_id: &str,
    provider: &CloudProviderId,
    home_project_id: Option<String>,
) -> BoxBootTicket {
    BoxBootTicket {
        version: BOX_BOOT_TICKET_VERSION,
        box_id: box_id.to_string(),
        provider: provider.clone(),
        home_machine_id: Some(state.metadata.server_id.clone()),
        home_project_id,
        allow_device_keys: if *provider == CloudProviderId::Local {
            Vec::new()
        } else {
            allowed_device_keys(state)
        },
        idle_stop_minutes: idle_stop_minutes(state),
        // Boat has no idle timer, so its boxes stop themselves; Instabox pauses idle boxes itself.
        self_stop: *provider == CloudProviderId::Boat,
        tailcat: *provider != CloudProviderId::Local,
    }
}

/// Puts this gxserver's version of the Linux package on the box unless it has it (real
/// providers download the release asset; `local` boxes get the package copied at create).
pub(super) fn install_package(ops: &Ops, target: &Target) -> Result<(), String> {
    if matches!(ops, Ops::Local { .. }) {
        return Ok(());
    }
    let script = ghostex_gx_cloud::install::install_script(crate::constants::GXSERVER_VERSION);
    let output = ops.exec(target, &["sh", "-c", &script], None, 600)?;
    if output.exit_code != 0 {
        return Err(format!(
            "Couldn't install Ghostex on the box: {}",
            output.failure_tail()
        ));
    }
    Ok(())
}

/// Runs a `ghostex box` verb on the box and reads its JSON answer.
pub(super) fn run_box_verb(
    ops: &Ops,
    target: &Target,
    verb: &str,
    extra: &[&str],
    timeout_seconds: u64,
) -> Result<Value, String> {
    let mut argv = vec![BOX_GHOSTEX_BIN, "box", verb];
    argv.extend_from_slice(extra);
    let output = ops.exec(target, &argv, None, timeout_seconds)?;
    match output.json_object() {
        Some(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => Ok(value),
        Some(value) => Err(value
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("ghostex box {verb} failed."))),
        None => Err(output.box_verb_failure(verb)),
    }
}

pub(super) fn boot(
    ops: &Ops,
    target: &Target,
    ticket: &BoxBootTicket,
) -> Result<BoxBootResult, String> {
    let encoded = ghostex_gx_cloud::ticket::encode_ticket(ticket);
    let value = run_box_verb(ops, target, box_verbs::BOOT, &["--ticket", &encoded], 180)?;
    serde_json::from_value(value)
        .map_err(|error| format!("ghostex box boot answered something unexpected: {error}"))
}

/// The Codex accounts allowed on boxes, with their `auth.json` from xswap's saved login (D6).
fn codex_accounts(state: &AppState) -> Vec<BoxInjectedAccount> {
    // Don't allow on Settings › Accounts: no Codex login is read or copied, so Codex on a box asks
    // to sign in there (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs).
    if !crate::agent_data_access::sign_ins_allowed() {
        return Vec::new();
    }
    let allowed = super::agent_logins::allowed_codex_account_ids(state);
    if allowed.is_empty() {
        return Vec::new();
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let Ok(registry) = crate::accounts::store::read(&db) else {
        return Vec::new();
    };
    drop(db);
    let homes = codex_account_homes(&state.paths.home_dir);
    registry
        .accounts
        .into_iter()
        .filter(|account| allowed.contains(&account.id))
        .filter_map(|account| {
            let auth =
                std::fs::read_to_string(homes.get(&account.selector)?.join("auth.json")).ok()?;
            Some(BoxInjectedAccount {
                account_id: account.id,
                agent: "codex".to_string(),
                name: account.name,
                kind: "codexAuthJson".to_string(),
                value: auth,
            })
        })
        .collect()
}

/// Each codex-swap account's Codex home by its number (a Codex account's `selector`), the way
/// codex-swap finds it: `xswap list --json` answers each account's `home`, which is the main
/// `~/.codex` for the account signed in there and the account's own folder
/// (`accounts/<number>-<suffix>`) otherwise. Without xswap, the saved homes in codex-swap's
/// `accounts.json`. Blocking.
///
/// CDXC:CloudBoxes 2026-11-07 WHY:
/// Boxes read `accounts/<number>/auth.json`, a folder codex-swap never makes (its folders are
/// `2-hfB4GL`), so no Codex login reached a box and Codex there asked to sign in.
pub(super) fn codex_account_homes(home: &Path) -> HashMap<String, PathBuf> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return HashMap::new();
    }
    if crate::accounts::helpers::executable(home, "xswap").is_some() {
        if let Ok(listed) =
            crate::accounts::helpers::json_command(home, "xswap", &["list", "--json"])
        {
            let homes = homes_by_number(&listed);
            if !homes.is_empty() {
                return homes;
            }
        }
    }
    std::fs::read(crate::accounts::launch::xswap_root(home).join("accounts.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .map(|saved| homes_by_number(&saved))
        .unwrap_or_default()
}

/// `{accounts: [{number, home}]}` (both `xswap list --json` and `accounts.json`) by number.
fn homes_by_number(value: &Value) -> HashMap<String, PathBuf> {
    value["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let number = row["number"].as_u64()?;
            let home = PathBuf::from(row["home"].as_str()?);
            home.is_absolute().then(|| (number.to_string(), home))
        })
        .collect()
}

/// A ticked variable's value: from the project's `.env*` files (last one wins), else this
/// process's environment.
fn var_value(root: Option<&Path>, files: &[String], name: &str) -> Option<String> {
    let from_files = root.and_then(|root| {
        files.iter().rev().find_map(|file| {
            let text = std::fs::read_to_string(root.join(file)).ok()?;
            text.lines().rev().find_map(|line| {
                let line = line.trim().trim_start_matches("export ");
                let (key, value) = line.split_once('=')?;
                (key.trim() == name).then(|| {
                    value
                        .trim()
                        .trim_matches('"')
                        .trim_matches('\'')
                        .to_string()
                })
            })
        })
    });
    from_files.or_else(|| std::env::var(name).ok())
}

/// `secrets.json`: the logins allowed on boxes and the project's ticked secrets (Q1018, Q1020).
pub(super) fn secrets_file(
    state: &AppState,
    project_path: Option<&str>,
    settings: &ProjectCloudBoxSettings,
) -> BoxSecretsFile {
    let mut accounts = super::agent_logins::injected_claude_accounts(state);
    accounts.extend(codex_accounts(state));
    let root = project_path.map(Path::new);
    let all_env_files = root.map(super::secret_files::env_files).unwrap_or_default();
    let files = settings
        .secrets
        .files
        .iter()
        .filter(|file| !file.contains("..") && !file.starts_with('/'))
        .filter_map(|file| {
            let contents = std::fs::read_to_string(root?.join(file)).ok()?;
            Some(BoxSecretFile {
                path: file.clone(),
                contents,
            })
        })
        .collect();
    let vars = settings
        .secrets
        .vars
        .iter()
        .filter_map(|name| {
            Some(BoxSecretVar {
                name: name.clone(),
                value: var_value(root, &all_env_files, name)?,
            })
        })
        .collect();
    BoxSecretsFile {
        accounts,
        files,
        vars,
    }
}

/// The private folder a box's last boot reported (`BoxBootResult::private_dir`), else the
/// provider's usual one.
pub(super) fn private_dir(ops: &Ops, reported: Option<&str>) -> String {
    reported
        .filter(|dir| dir.starts_with('/'))
        .map(str::to_string)
        .unwrap_or_else(|| box_private_dir(&ops.provider()).to_string())
}

/// Writes `secrets.json` into the box's private folder. `false` when there was nothing to send: an
/// earlier file is emptied then, so that a token the user took back doesn't stay on the box.
pub(super) fn send_secrets(
    ops: &Ops,
    target: &Target,
    private_dir: &str,
    secrets: &BoxSecretsFile,
) -> Result<bool, String> {
    let path = format!("{private_dir}/{}", box_files::SECRETS);
    let bytes = serde_json::to_vec(secrets).map_err(|error| error.to_string())?;
    if secrets.accounts.is_empty() && secrets.files.is_empty() && secrets.vars.is_empty() {
        let _ = ops.write_file(target, &path, &bytes);
        return Ok(false);
    }
    ops.write_file(target, &path, &bytes)?;
    Ok(true)
}

/// The prepare-session request for a home draft: its agent, account and first message, the
/// project's repository and remembered base branch.
pub(super) fn prepare_request(
    state: &AppState,
    box_id: &str,
    draft: &CloudBoxDraftRef,
    repo_url: Option<String>,
    project_name: &str,
    snapshot_id: Option<String>,
    worktree: bool,
    provider: CloudProviderId,
) -> Result<BoxPrepareSessionRequest, String> {
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(&draft.project_id, &draft.session_id)
        .map_err(|error| error.message)?
        .ok_or_else(|| {
            format!(
                "The draft {}/{} no longer exists.",
                draft.project_id, draft.session_id
            )
        })?;
    let text = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
    let project = repository.get_project(&draft.project_id).ok().flatten();
    let base_branch = project.as_ref().and_then(|project| {
        project
            .pointer("/runtimeSettings/newChatWorktree/baseBranch")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    // A draft keeps its first message in its runtime settings.
    let first_message = text("firstUserMessage").or_else(|| {
        session
            .pointer("/runtimeSettings/firstUserMessage")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let branch = session_branch(
        box_id,
        &draft.project_id,
        project
            .as_ref()
            .and_then(|project| project.get("path"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
        first_message.as_deref(),
    );
    let image_paths = session
        .pointer("/runtimeSettings/cloudBox/imagePaths")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let slug: String = project_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let agent_id = text("agentId").unwrap_or_else(|| "claude".to_string());
    let (agent_model, agent_effort) =
        draft_model_choice(&draft.project_id, &draft.session_id, &session, &agent_id);
    Ok(BoxPrepareSessionRequest {
        box_id: box_id.to_string(),
        repo_url,
        checkout_path: format!(
            "{}/code/{}",
            box_home(&provider),
            if slug.is_empty() { "project" } else { &slug }
        ),
        base_branch,
        branch: Some(branch),
        worktree,
        agent_id,
        agent_model,
        agent_effort,
        account_id: text("accountId"),
        title: text("title"),
        first_message,
        image_paths,
        home_project_id: Some(draft.project_id.clone()),
        home_machine_id: Some(state.metadata.server_id.clone()),
        home_session_id: Some(draft.session_id.clone()),
        snapshot_id,
    })
}

/// The model and effort a box session starts on, as its home draft would launch here: the pick
/// remembered for the draft (what its model pill shows, and what a resume runs), else the exact
/// `--model`/`--effort` (Codex: `-m`, `model_reasoning_effort`) its launch command names, else the
/// remembered default a new session of the agent starts on. Claude and Codex only.
///
/// CDXC:CloudBoxes 2026-11-07 WHY:
/// A box chat started on the box's own default: the draft was set to Opus 5.5, but the box's
/// gxserver created the session with no model, and its Claude (signed in with a box token, so
/// with no saved model of its own) ran Sonnet 5.5. The pick now travels in the prepare request
/// as `agentModel`/`agentEffort`, the way a local create pins it, and the box's pill reads it from
/// the box session's launch command.
/// SEE-ALSO: server/src/agents/launch_plan.rs (`pin_remembered_agent_model`,
/// `apply_requested_agent_model`), server/src/session_chat_options/launch_selection.rs (the pill),
/// server/src/cloud_boxes/box_mode/prepare_session.rs.
fn draft_model_choice(
    project_id: &str,
    session_id: &str,
    session: &Value,
    agent_id: &str,
) -> (Option<String>, Option<String>) {
    use crate::session_chat_options::{session_chat_option_agent, SessionChatOptionAgent};
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session)
        .unwrap_or_else(|| agent_id.to_string());
    let (agent, family) = match session_chat_option_agent(Some(&agent)) {
        Some(SessionChatOptionAgent::Claude) => (SessionChatOptionAgent::Claude, "claude"),
        Some(SessionChatOptionAgent::Codex) => (SessionChatOptionAgent::Codex, "codex"),
        _ => return (None, None),
    };
    let command = session
        .pointer("/launchSettings/agentLaunchPlan/command")
        .or_else(|| session.pointer("/runtimeSettings/agentCommand"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let command_effort = || {
        crate::session_chat_options::launch_command_selection(agent, command)
            .and_then(|selection| selection.effort)
            .map(|choice| choice.value)
    };
    let agent_session_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str);
    if let Some(pin) =
        crate::agent_model_pins::session_choice(project_id, session_id, family, agent_session_id)
    {
        return (Some(pin.model), pin.effort.or_else(command_effort));
    }
    let model = crate::accounts::wake_account::command_model(command, family);
    let effort = command_effort();
    if model.is_none() && effort.is_none() {
        if let Some(pin) = crate::agent_model_pins::launch_default(family) {
            return (Some(pin.model), pin.effort);
        }
    }
    (model, effort)
}

/// CDXC:CloudBoxes 2026-11-02 DECISION:
/// User (Q1005 "fetch new branch", Q1014 "push branch"): every box session works on its own new
/// branch cut from the freshly fetched base, named the way a new worktree's branch is (from the
/// first message: a ticket key and its title, else the message's words), so the agent can push it
/// and the box chip's Open PR and Pull find it. The box makes the name unique against its own and
/// origin's branches.
/// SEE-ALSO: server/src/worktree_branch_name.rs, server/src/cloud_boxes/box_mode/prepare_session.rs.
fn session_branch(
    box_id: &str,
    project_id: &str,
    cwd: &str,
    first_message: Option<&str>,
) -> String {
    let hint = first_message
        .filter(|message| !message.trim().is_empty())
        .map(|message| {
            crate::worktree_branch_name::worktree_name_hint(
                message,
                &crate::worktree_branch_name::ReferenceScope { project_id, cwd },
            )
        })
        .unwrap_or_default();
    let hint: String = hint
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches(|c| matches!(c, '-' | '/' | '.'))
        .to_string();
    if hint.is_empty() {
        format!("cloud-box-{}", box_id.trim_start_matches("gx_"))
    } else {
        hint
    }
}

/// Copies the first message's pictures from this computer into the box's private folder
/// (`images/`) and answers their paths on the box, in order. A picture that can't be read is
/// left out.
pub(super) fn send_images(
    ops: &Ops,
    target: &Target,
    private_dir: &str,
    local_paths: &[String],
) -> Result<Vec<String>, String> {
    let folder = format!("{private_dir}/images");
    let mut on_box = Vec::new();
    for (index, local) in local_paths.iter().enumerate() {
        let Ok(bytes) = std::fs::read(local) else {
            continue;
        };
        // Box file paths take letters, digits and `._-` only.
        let name: String = std::path::Path::new(local)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image.png".to_string())
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let path = format!("{folder}/{index}-{name}");
        ops.write_file(target, &path, &bytes)?;
        on_box.push(path);
    }
    Ok(on_box)
}

/// The box user's home: Instabox keeps it on its storage disk, Boat's user is `user`, a `local`
/// container runs as root.
fn box_home(provider: &CloudProviderId) -> &'static str {
    match provider {
        CloudProviderId::Instabox => "/data/home",
        CloudProviderId::Agent37 => "/home/node",
        CloudProviderId::Local => "/root",
        _ => "/home/user",
    }
}

/// Writes the request into the private folder and runs `prepare-session`.
pub(super) fn prepare_session(
    ops: &Ops,
    target: &Target,
    private_dir: &str,
    request: &BoxPrepareSessionRequest,
) -> Result<BoxPrepareSessionResult, String> {
    let path = format!("{private_dir}/{}", box_files::PREPARE_SESSION_REQUEST);
    let bytes = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    ops.write_file(target, &path, &bytes)?;
    let value = run_box_verb(
        ops,
        target,
        box_verbs::PREPARE_SESSION,
        &["--request", &path],
        600,
    )?;
    serde_json::from_value(value).map_err(|error| {
        format!("ghostex box prepare-session answered something unexpected: {error}")
    })
}

/// `last_refresh` of a Codex `auth.json` (ISO-8601), to tell which copy is newer.
fn codex_last_refresh(text: &str) -> Option<String> {
    serde_json::from_str::<Value>(text)
        .ok()?
        .get("last_refresh")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// D6 "copy and send back": takes the Codex logins the box refreshed (`ghostex box write-back`),
/// saves each into its account's saved login on this computer when the box's copy is newer, and
/// acknowledges them. Runs before a box stops, since a stopped box loses its private folder.
/// Returns how many logins came home.
pub(super) fn write_back_logins(
    state: &AppState,
    ops: &Ops,
    target: &Target,
) -> Result<usize, String> {
    // Don't allow: nothing a box refreshed is taken or written into this computer's Codex login.
    if !crate::agent_data_access::sign_ins_allowed() {
        return Ok(0);
    }
    let value = run_box_verb(ops, target, box_verbs::WRITE_BACK, &[], 120)?;
    let result: ghostex_gx_protocol::cloud_box::BoxWriteBackResult =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    if result.items.is_empty() {
        return Ok(0);
    }
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let registry = crate::accounts::store::read(&db).map_err(|error| error.message)?;
    drop(db);
    let homes = codex_account_homes(&state.paths.home_dir);
    let mut saved = 0;
    let mut acked = Vec::new();
    for item in result
        .items
        .iter()
        .filter(|item| item.kind == "codexAuthJson")
    {
        if serde_json::from_str::<Value>(&item.value).is_err() {
            continue;
        }
        let Some(account) = registry.accounts.iter().find(|account| {
            account.id == item.account_id
                && account.provider == crate::accounts::model::Provider::Codex
        }) else {
            // The account is gone from this computer: nothing to save it into.
            acked.push(item.id.clone());
            continue;
        };
        let Some(path) = homes
            .get(&account.selector)
            .map(|home| home.join("auth.json"))
        else {
            // codex-swap no longer lists the account: nowhere to save it.
            acked.push(item.id.clone());
            continue;
        };
        let current = std::fs::read_to_string(&path).ok();
        let box_newer = match (
            codex_last_refresh(&item.value),
            current.as_deref().and_then(codex_last_refresh),
        ) {
            (Some(from_box), Some(here)) => from_box > here,
            _ => true,
        };
        if box_newer {
            let temporary = path.with_extension("json.ghostex-write-back");
            {
                use std::io::Write as _;
                let mut file =
                    std::fs::File::create(&temporary).map_err(|error| error.to_string())?;
                crate::platform::owner_only::restrict_file(&temporary);
                file.write_all(item.value.as_bytes())
                    .map_err(|error| error.to_string())?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
            }
            std::fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
            saved += 1;
        }
        acked.push(item.id.clone());
    }
    if !acked.is_empty() {
        let ack = acked.join(",");
        run_box_verb(ops, target, box_verbs::WRITE_BACK, &["--ack", &ack], 120)?;
    }
    Ok(saved)
}

#[cfg(test)]
mod codex_home_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codex_homes_come_from_codex_swaps_own_list() {
        // `xswap list --json`: the account signed in to ~/.codex reports that home.
        let listed = json!({"schemaVersion": 1, "accounts": [
            {"number": 1, "home": "/Users/me/.local/share/codex-swap/accounts/1-gLfbI3",
                "savedHome": "/Users/me/.local/share/codex-swap/accounts/1-gLfbI3"},
            {"number": 2, "home": "/Users/me/.codex",
                "savedHome": "/Users/me/.local/share/codex-swap/accounts/2-hfB4GL"},
            {"number": 3, "home": "relative/is/ignored"},
        ]});
        let homes = homes_by_number(&listed);
        assert_eq!(
            homes.get("1"),
            Some(&PathBuf::from(
                "/Users/me/.local/share/codex-swap/accounts/1-gLfbI3"
            ))
        );
        assert_eq!(homes.get("2"), Some(&PathBuf::from("/Users/me/.codex")));
        assert_eq!(homes.get("3"), None);

        // codex-swap's accounts.json has the same shape for its saved homes.
        let saved = json!({"schemaVersion": 1, "mainHome": "/Users/me/.codex", "accounts": [
            {"number": 2, "home": "/Users/me/.local/share/codex-swap/accounts/2-hfB4GL"},
        ]});
        assert_eq!(
            homes_by_number(&saved).get("2"),
            Some(&PathBuf::from(
                "/Users/me/.local/share/codex-swap/accounts/2-hfB4GL"
            ))
        );
    }
}

#[cfg(test)]
mod draft_model_tests {
    use super::*;
    use crate::domain::DomainRepository;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};
    use serde_json::json;

    /// A box chat's model and effort are the ones its home draft shows, for Claude and Codex.
    #[test]
    fn a_box_session_starts_on_the_drafts_model_and_effort() {
        let home = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(home.path().join("ghostex")));
        initialize_gxserver_storage(&paths).unwrap();
        let db = open_gxserver_database(&paths).unwrap();
        let repository = DomainRepository::new(&db, "box-model-test");
        let project = repository
            .create_project(
                json!({"path": home.path(), "name": "Box Model Test"})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap().to_string();
        let draft = |agent: &str, command: &str| {
            let session = repository
                .create_session(
                    json!({
                        "projectId": project_id,
                        "agentId": agent,
                        "kind": "agent",
                        "runtimeSettings": {"agentCommand": command},
                    })
                    .as_object()
                    .unwrap(),
                    false,
                )
                .unwrap();
            let session_id = session["sessionId"].as_str().unwrap().to_string();
            let session = repository
                .get_session(&project_id, &session_id)
                .unwrap()
                .unwrap();
            (session_id, session)
        };
        let choice = |session_id: &str, session: &Value, agent: &str| {
            draft_model_choice(&project_id, session_id, session, agent)
        };

        let (claude, session) = draft("claude", "claude --model claude-opus-5-5 --effort high");
        assert_eq!(
            choice(&claude, &session, "claude"),
            (
                Some("claude-opus-5-5".to_string()),
                Some("high".to_string())
            )
        );

        let (codex, session) = draft(
            "codex",
            "codex --no-daemon -m gpt-6.1-sol -c model_reasoning_effort=xhigh",
        );
        assert_eq!(
            choice(&codex, &session, "codex"),
            (Some("gpt-6.1-sol".to_string()), Some("xhigh".to_string()))
        );

        // A pick made in the draft's pill after it was created wins over its launch command.
        crate::agent_model_pins::record_session_choice(
            &project_id,
            &claude,
            "claude",
            crate::agent_model_pins::ModelPin {
                model: "claude-fable-5-1".to_string(),
                effort: Some("medium".to_string()),
                ..Default::default()
            },
        );
        let session = repository
            .get_session(&project_id, &claude)
            .unwrap()
            .unwrap();
        assert_eq!(
            choice(&claude, &session, "claude"),
            (
                Some("claude-fable-5-1".to_string()),
                Some("medium".to_string())
            )
        );

        // Nothing named and no remembered default: the box's own default.
        let (plain, session) = draft("claude", "claude");
        assert_eq!(choice(&plain, &session, "claude"), (None, None));
    }
}
