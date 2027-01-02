//! Which Native Antigravity chats may share one `agy`, and what belongs to one chat alone.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::acp::codex_share::identity::{
    file_stamp, is_per_chat, path_for_key, program_environment, program_files, ShareSpec,
    SHARE_PROTOCOL,
};
use crate::acp::AcpApprovalLevel;
use crate::paths::GxserverPaths;

/// Turns sharing on.
///
/// CDXC:AgentProviders 2027-01-01 WHY: off until someone turns it on, as the shared Codex is (the 2026-12-29 DECISION in acp/codex_share/identity.rs) and for the same reasons: it has not run with a real Google login yet, and a fault in it stops every chat in it. It is asked at every start, so a chat changes over the next time it starts, in both directions.
const SHARE_SETTING: &str = "antigravitySharedByNativeChats";

/// Only a saved `true` turns it on.
fn is_on(settings: Option<&Value>) -> bool {
    settings.and_then(|settings| settings.get(SHARE_SETTING)) == Some(&Value::Bool(true))
}

/// What the chat's host knows about it.
pub(in crate::acp) struct HostFacts<'a> {
    pub(in crate::acp) family: &'a str,
    pub(in crate::acp) level: Option<AcpApprovalLevel>,
    pub(in crate::acp) read_only: bool,
    /// Antigravity's private profile (acp/antigravity_profile.rs).
    pub(in crate::acp) private_profile: bool,
    /// The chat runs a command of the user's own in place of `agy`.
    pub(in crate::acp) own_command: bool,
    /// A GBot's chat, or one that people outside write in.
    pub(in crate::acp) gbot: bool,
}

/// Whether the host starts the link in place of `agy`. The rest is the link's to say
/// ([`share_or_own`]).
///
/// CDXC:Security 2027-01-01 WHY: only chats at Full permissions, because the chats of one `agy` can act through each other (the DECISION in `mod.rs`). A read-only chat, a GBot and a chat strangers write in are kept from things the others may do, and the private profile has a folder and a login of its own.
pub(in crate::acp) fn may_share(chat: &HostFacts) -> bool {
    cfg!(target_os = "linux")
        && is_among_equals(chat)
        && is_on(
            crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(
                None,
            ))
            .as_ref(),
        )
}

fn is_among_equals(chat: &HostFacts) -> bool {
    chat.family == "antigravity"
        && chat.level == Some(AcpApprovalLevel::FullAccess)
        && !(chat.read_only || chat.private_profile || chat.own_command || chat.gbot)
}

/// A chat that may share: the program to join, and the chat's own variables.
pub(super) struct Shared {
    pub(super) spec: ShareSpec,
    pub(super) variables: BTreeMap<String, String>,
}

/// The one place that decides whether this chat joins a shared `agy`; the error says why it has one
/// of its own. Asked at every start: the login, `agy` or a setting may have changed since the last.
///
/// CDXC:AgentProviders 2027-01-01 WHY:
/// Two chats that differ in anything `agy` takes for the whole process get two programs, so all of it is in the key: `agy` itself (a new version starts a new one), its arguments, the environment, this Ghostex and its home, the Google account, and the saved permission rules, which agy reads once (a rule added later had no effect, not even in a new conversation). Checked with agy 1.6.7, as is what stays per conversation: folder, model, mode, the tool servers a chat brings along, questions and approvals.
/// A chat keeps an `agy` of its own:
/// - When the user has a tool server that is a command, in their own config or a plugin: agy starts that one once per process, so chats that each had their own (a browser, for example) would work in the same one.
/// - When no file names the Google account: nothing would tell a switched one.
/// - When a path or a variable can't be passed on.
#[cfg(unix)]
pub(super) fn share_or_own(prog: &str, argv: &[String], cwd: &Path) -> Result<Shared, String> {
    let all = std::env::vars_os()
        .map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect::<Option<BTreeMap<_, _>>>()
        .ok_or("a variable of this chat is not text")?;
    let variables = chat_variables(&all);
    let env = program_environment(all);
    let paths = crate::paths::get_gxserver_paths(None);
    let home = crate::resume_lookup::home_dir();
    if !super::guard::installed(&paths, &home) {
        return Err("Antigravity hooks are not ready".into());
    }
    if has_command_server(&home, cwd) {
        return Err("a tool server of the user's own runs once per Antigravity".into());
    }
    let login = login(&paths, &home).ok_or("no file tells which Google account it is")?;
    if crashed_often(&read_crashes(&paths), chrono::Utc::now().timestamp()) {
        return Err("the shared one ended by itself more than once a short while ago".into());
    }
    let spec = ShareSpec {
        program: &super::ANTIGRAVITY,
        key: group_key(prog, argv, &env, &login, &paths, &home),
        prog: prog.to_string(),
        argv: argv.to_vec(),
        env,
        login,
    };
    let files = crate::acp::codex_share::connect::ShareFiles::of(spec.program, &spec.key);
    if !files.socket_path_fits() {
        return Err("the path of the state folder is too long for a socket".into());
    }
    if files.unfit.exists() {
        return Err("this Antigravity is too old to share".into());
    }
    Ok(Shared { spec, variables })
}

/// What only this chat's commands and hooks may see, and what they would miss in the shared
/// program's environment.
fn chat_variables(all: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let wanted = |name: &str, value: &str| {
        name != crate::acp::channel::ACP_CHANNEL_SECRET_ENV
            && (is_per_chat(name)
                || name == "GHOSTEX_HOME"
                || (name == "PATH" && path_for_key(value) != value))
    };
    all.iter()
        .filter(|(name, value)| wanted(name, value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

#[cfg(unix)]
fn group_key(
    prog: &str,
    argv: &[String],
    env: &BTreeMap<String, String>,
    login: &str,
    paths: &GxserverPaths,
    home: &Path,
) -> String {
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    };
    add(super::ANTIGRAVITY.agent);
    add(&SHARE_PROTOCOL.to_string());
    let ghostex = crate::ghostex_cli::launchers::running_program();
    add(&ghostex.map(|exe| file_stamp(&exe)).unwrap_or_default());
    add(&paths.runtime_dir.to_string_lossy());
    for file in program_files(prog, env.get("PATH")) {
        add(&file_stamp(&file));
    }
    add(prog);
    add(&argv.len().to_string());
    argv.iter().for_each(|arg| add(arg));
    for (name, value) in env {
        add(name);
        add(&if name == "PATH" {
            path_for_key(value)
        } else {
            value.clone()
        });
    }
    add(login);
    add(&settings_read_once(argv, home));
    // Short, because it is part of a socket's path (`ShareFiles::socket_path_fits`).
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The settings `agy` reads when it starts and never again: the folder Ghostex's agy uses holds the
/// user's permission rules (acp/antigravity_rules.rs). The hooks' file goes along.
fn settings_read_once(argv: &[String], home: &Path) -> String {
    let gemini = home.join(".gemini");
    let folder = argv
        .iter()
        .position(|arg| arg == "--cli_dir_name")
        .and_then(|at| argv.get(at + 1))
        .map(String::as_str)
        .unwrap_or_default();
    [
        gemini
            .join("antigravity-cli")
            .join(folder)
            .join("settings.json"),
        gemini.join("config").join("hooks.json"),
    ]
    .iter()
    .map(|file| std::fs::read_to_string(file).unwrap_or_default())
    .collect::<Vec<_>>()
    .join("\0")
}

/// Which sign-in `agy` starts with: the account scope it keeps in a file (no secret, and no login
/// is read here), and when Ghostex last finished an Antigravity sign-in ([`note_sign_in`]).
fn login(paths: &GxserverPaths, home: &Path) -> Option<String> {
    let scope = crate::accounts::usage_only::antigravity_account_scope(home)?;
    Some(format!("{scope} {}", file_stamp(&sign_in_file(paths))))
}

/// [`login`] from inside the sharing program, which runs with the environment of the group.
#[cfg(unix)]
pub(super) fn login_of_this_program() -> String {
    login(
        &crate::paths::get_gxserver_paths(None),
        &crate::resume_lookup::home_dir(),
    )
    .unwrap_or_default()
}

fn sign_in_file(paths: &GxserverPaths) -> std::path::PathBuf {
    paths
        .auth_dir
        .join(format!("{}.sign-in", super::ANTIGRAVITY.folder))
}

/// An Antigravity sign-in just finished on this computer: chats that start from now on must not
/// join an `agy` that began with the one before.
pub(crate) fn note_sign_in() {
    let paths = crate::paths::get_gxserver_paths(None);
    let file = sign_in_file(&paths);
    let now = chrono::Utc::now().to_rfc3339();
    if let Err(error) =
        std::fs::create_dir_all(&paths.auth_dir).and_then(|()| std::fs::write(&file, now))
    {
        eprintln!("Could not note the Antigravity sign-in: {error}");
    }
}

/// How long the chats stay apart after the shared `agy` crashed twice within that time.
const APART_SECONDS: i64 = 30 * 60;

fn crashes_file(paths: &GxserverPaths) -> std::path::PathBuf {
    paths
        .runtime_dir
        .join(format!("{}.crashes", super::ANTIGRAVITY.folder))
}

/// When a shared `agy` crashed, as Unix seconds, oldest first.
fn read_crashes(paths: &GxserverPaths) -> Vec<i64> {
    std::fs::read_to_string(crashes_file(paths))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect()
}

/// The shared `agy` ended by itself, with every chat in it.
///
/// CDXC:AgentProviders 2027-01-01 WHY: the chats start again by themselves and come together again, so one conversation that ends `agy` each time would end the replies of all the others over and over. After the second crash each chat has an `agy` of its own for a while, where that one ends only itself.
#[cfg(unix)]
pub(super) fn note_crash() {
    if cfg!(test) {
        return;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let mut crashes = read_crashes(&paths);
    crashes.push(chrono::Utc::now().timestamp());
    let last = crashes.len().saturating_sub(5);
    let text: String = crashes[last..].iter().map(|at| format!("{at}\n")).collect();
    let _ = std::fs::write(crashes_file(&paths), text);
}

fn crashed_often(crashes: &[i64], now: i64) -> bool {
    crashes
        .iter()
        .filter(|at| (0..APART_SECONDS).contains(&(now - **at)))
        .count()
        >= 2
}

/// Whether `agy` would start a command as a tool server by itself: from the user's own config, a
/// plugin of theirs, or a folder this chat works in. A file that can't be read counts as one.
fn has_command_server(home: &Path, cwd: &Path) -> bool {
    let config = home.join(".gemini").join("config");
    let plugins = std::fs::read_dir(config.join("plugins"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    let of_folders = cwd.ancestors().map(|folder| folder.join(".agents"));
    [config.clone()]
        .into_iter()
        .chain(plugins)
        .chain(of_folders)
        .flat_map(|folder| {
            ["mcp_config.json", "mcp.json", ".mcp.json"].map(|name| folder.join(name))
        })
        .any(|file| match std::fs::read_to_string(&file) {
            Ok(text) if text.trim().is_empty() => false,
            Ok(text) => serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
                .map_or(true, |config| names_command(&config)),
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        })
}

fn names_command(config: &Value) -> bool {
    let servers = config.get("mcpServers").unwrap_or(config);
    servers.as_object().is_some_and(|servers| {
        servers
            .values()
            .any(|server| server.get("command").is_some() && server["disabled"] != true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chat() -> HostFacts<'static> {
        HostFacts {
            family: "antigravity",
            level: Some(AcpApprovalLevel::FullAccess),
            read_only: false,
            private_profile: false,
            own_command: false,
            gbot: false,
        }
    }

    /// Off is what everyone has who never touched the switch.
    #[test]
    fn chats_share_only_when_it_was_turned_on() {
        assert!(is_on(Some(&json!({ SHARE_SETTING: true }))));
        for settings in [
            json!({}),
            json!({ SHARE_SETTING: false }),
            json!({ SHARE_SETTING: "true" }),
        ] {
            assert!(!is_on(Some(&settings)), "{settings}");
        }
        assert!(!is_on(None) && !may_share(&chat()));
    }

    /// A chat that has to ask could get a command run through one that does not.
    #[test]
    fn only_chats_with_full_permissions_come_together() {
        assert!(is_among_equals(&chat()));
        let levels = [
            None,
            Some(AcpApprovalLevel::Ask),
            Some(AcpApprovalLevel::AutoEdits),
            Some(AcpApprovalLevel::Auto),
        ];
        for level in levels {
            assert!(
                !is_among_equals(&HostFacts { level, ..chat() }),
                "{level:?}"
            );
        }
        for kept_apart in [
            HostFacts {
                read_only: true,
                ..chat()
            },
            HostFacts {
                private_profile: true,
                ..chat()
            },
            HostFacts {
                own_command: true,
                ..chat()
            },
            HostFacts {
                gbot: true,
                ..chat()
            },
            HostFacts {
                family: "gemini",
                ..chat()
            },
        ] {
            assert!(!is_among_equals(&kept_apart));
        }
    }

    /// A session's token in the shared program would let every other chat there speak as that one.
    #[test]
    fn the_shared_program_holds_no_chats_variables_and_the_chat_keeps_them() {
        let secret = crate::acp::channel::ACP_CHANNEL_SECRET_ENV;
        let all: BTreeMap<String, String> = [
            ("GHOSTEX_SESSION_TOKEN", "gxs_of_a"),
            ("ZMX_SESSION", "S1-P1-G1"),
            ("GOOGLE_CLOUD_PROJECT", "mine"),
            ("PATH", "/usr/bin"),
            (secret, "channel"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .into();
        let chat = chat_variables(&all);
        assert_eq!(chat["GHOSTEX_SESSION_TOKEN"], "gxs_of_a");
        assert_eq!(chat["ZMX_SESSION"], "S1-P1-G1");
        assert!(!chat.contains_key(secret) && !chat.contains_key("PATH"));
        let program = program_environment(all);
        assert_eq!(program["GOOGLE_CLOUD_PROJECT"], "mine");
        for name in ["GHOSTEX_SESSION_TOKEN", "ZMX_SESSION", secret] {
            assert!(!program.contains_key(name), "{name}");
        }
    }

    #[test]
    fn after_two_crashes_chats_stay_apart_for_a_while() {
        let now = 1_000_000;
        assert!(!crashed_often(&[], now) && !crashed_often(&[now - 5], now));
        assert!(crashed_often(&[now - 600, now - 5], now));
        assert!(!crashed_often(&[now - APART_SECONDS, now - 5], now));
        // A clock that was set back must not keep them apart for good.
        assert!(!crashed_often(&[now + 50, now + 60], now));
    }

    #[test]
    fn a_command_server_of_the_users_own_keeps_chats_apart() {
        let command = json!({ "mcpServers": { "browser": { "command": "npx" } } });
        assert!(names_command(&command));
        assert!(names_command(
            &json!({ "browser": { "command": "npx", "args": [] } })
        ));
        for config in [
            json!({}),
            json!({ "mcpServers": {} }),
            json!({ "mcpServers": { "docs": { "serverUrl": "https://example.com" } } }),
            json!({ "mcpServers": { "browser": { "command": "npx", "disabled": true } } }),
        ] {
            assert!(!names_command(&config), "{config}");
        }
    }
}
