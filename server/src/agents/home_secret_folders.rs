//! The secret folders an agent Ghostex starts in the home folder is kept out of, handed to the
//! agent through its own deny or permission settings on that one launch: Claude Code's
//! `permissions.deny` rules in its `--settings` flag, and a Codex permission profile whose
//! filesystem denies them. No file is written into the home folder (`~/.claude` is the user's own
//! settings folder) or into the agent's shared config.
//!
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1915, "deny list"): agents Ghostex starts in the home folder are kept out of secret folders: ~/.ssh, ~/.aws, ~/.gnupg, ~/.config/gh, keychains, password stores, browser profiles, ~/.netrc and the like, through each agent's own deny or permission settings at start, listed and editable in Settings (`homeSecretFolders`). What each agent can be held to: Claude Code's deny rules stop its own file tools (Read, Edit, Write, Glob, Grep) but not a shell command such as `cat`; Codex's profile denies reads and writes to every command it runs, and so replaces a bypass (`--yolo`) launch with "never ask" inside that profile (full disk and network minus the denied folders); every other agent can't be held to the list.
//! SEE-ALSO: packages/settings-catalog/src/data/defaults.rs (`homeSecretFolders`), apps/desktop/src/app/window/settings_modal/fields/home_secret_folders.rs (the Settings list), server/src/agents/launch_plan.rs and resume_plan.rs (where it is applied).

use serde_json::{json, Map, Value};

use super::quote_shell_arg;

/// The setting that lists the folders, `~/`-relative or absolute.
pub(crate) const HOME_SECRET_FOLDERS_SETTING: &str = "homeSecretFolders";

/// The Codex permission profile the list is handed over in, by its plain name. Codex is given
/// it under a name of its own for each launch (`codex_profile_run_name`).
const CODEX_PROFILE: &str = "ghostex-home";

/// The name Codex knows one of Ghostex's permission profiles by for one launch of the Codex app:
/// the plain name and 122 random bits.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding N1, for Terminal-based Codex chats and Switch to Terminal: Codex merges config tables across layers key by key, so a lower layer can add keys to a table a higher one defines. The profile had one fixed name, `ghostex-home`, and a trusted project's `.codex/config.toml` holding `[permissions.ghostex-home.filesystem]` with `"<home>" = "write"` widened the chat without naming a sandbox anywhere. Every launch and every resume now defines the profile under a new name no file written beforehand can hold. The saved command of a session never held the profile (it is added to the command on each run), and one that did is cleaned first (`without_ghostex_profile_flags`). A saved Codex thread resumes under the new name because Codex passes a launch's `-c default_permissions` to the resume as its permission choice (`ResumePermissions` in codex-rs/tui, 0.172; `codex exec resume` checked the same way), so the name the thread was saved under does not have to exist any more.
/// The name is not a secret once the chat runs: the launch line is typed into the session's own terminal and sits on the process's command line. It only has to be unknown before that launch.
/// What the chat shows is the plain name (`codex_profile_plain_name`).
/// SEE-ALSO: `build_cli_switch_argv_with_options` in server/src/acp/spec.rs (Switch to Terminal), `codex_permissions_choice` in server/src/session_chat_options/agent_matchers.rs.
pub(crate) fn codex_profile_run_name(plain: &str) -> String {
    format!("{plain}-{}", uuid::Uuid::new_v4().simple())
}

/// A Ghostex profile's plain name from the name one launch gave it (`ghostex-home` from
/// `ghostex-home-<32 hex digits>`); any other name as it is.
pub(crate) fn codex_profile_plain_name(name: &str) -> &str {
    let Some((plain, suffix)) = name.rsplit_once('-') else {
        return name;
    };
    let random = suffix.len() == 32
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if random && plain.starts_with("ghostex-") {
        plain
    } else {
        name
    }
}

/// The plain name of one of the two profiles this file writes, from the name a run gave it
/// (`ghostex-home`, `ghostex-home-<32 hex digits>`, and the same for the gbot API profile).
/// `None` for every other name, a profile of the user's own that starts with `ghostex-` included.
fn own_profile(name: &str) -> Option<&'static str> {
    [CODEX_PROFILE, CODEX_API_PROFILE]
        .into_iter()
        .find(|plain| name == *plain || codex_profile_plain_name(name) == *plain)
}

/// One `-c` flag of a Codex command that defines or names a permission profile: the text before
/// the profile's name, the name, and the text after it.
struct ProfileFlag<'a> {
    before: &'static str,
    name: &'a str,
    after: &'a str,
}

/// Reads `permissions.<name>=<table>` and `default_permissions="<name>"`. A dotted key under a
/// profile (`permissions.<name>.filesystem...`) and anything written another way is not one.
fn profile_flag(value: &str) -> Option<ProfileFlag<'_>> {
    if let Some(rest) = value.strip_prefix("permissions.") {
        let (name, _) = rest.split_once('=')?;
        return Some(ProfileFlag {
            before: "permissions.",
            name,
            after: &rest[name.len()..],
        });
    }
    let rest = value.strip_prefix("default_permissions=\"")?;
    let name = rest.strip_suffix('"')?;
    Some(ProfileFlag {
        before: "default_permissions=\"",
        name,
        after: "\"",
    })
}

/// `command` without the `-c` flags an earlier run added for one of Ghostex's two profiles (its
/// table and the `default_permissions` naming it), whatever name that run used. Every other word
/// and its quoting stays as it was.
fn without_ghostex_profile_flags(command: &str) -> String {
    // The flag that comes with the profile on Linux (`CODEX_TMPDIR_FLAG`) goes with it.
    map_own_profile_flags(command, |_, _| None).replace(
        &format!(" -c {}", quote_shell_arg(super::CODEX_TMPDIR_FLAG)),
        "",
    )
}

/// `command` with Ghostex's profile in it under a new name for this run: a saved launch command
/// or restore script that is run again as it is (a chat woken before its first message, Try again
/// after a failed start, an automation that continues a conversation) would otherwise keep the
/// name it was saved with, the fixed `ghostex-home` of an older Ghostex included. The profile's
/// contents stay as saved, and so does everything else in the text.
pub(crate) fn with_fresh_codex_profile_names(command: &str) -> String {
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut text = map_own_profile_flags(command, |flag, plain| {
        let fresh = match renamed.iter().find(|(old, _)| old == flag.name) {
            Some((_, fresh)) => fresh.clone(),
            None => {
                let fresh = codex_profile_run_name(plain);
                renamed.push((flag.name.to_string(), fresh.clone()));
                fresh
            }
        };
        Some(format!("{}{fresh}{}", flag.before, flag.after))
    });
    // A restore script also prints its command, as one quoted word the walk above does not read
    // as flags (`wrap_restored_terminal_resume_command`): the line shows the names the command
    // now runs under, not the ones it was saved with.
    for (old, fresh) in &renamed {
        text = text
            .replace(
                &format!("permissions.{old}="),
                &format!("permissions.{fresh}="),
            )
            .replace(
                &format!("default_permissions=\"{old}\""),
                &format!("default_permissions=\"{fresh}\""),
            );
    }
    text
}

/// Walks the `-c '<value>'` flags of `command` that define or name one of Ghostex's two profiles
/// (`own_profile`), written the way `quote_shell_arg` writes them outside Windows (where no
/// profile is added). `change` answers the value to write in its place, or `None` to take the
/// flag out. Every other word stays, a profile of the user's own whose name starts with
/// `ghostex-` included: renaming that one would point the command at a profile no file defines.
fn map_own_profile_flags(
    command: &str,
    mut change: impl FnMut(&ProfileFlag<'_>, &'static str) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(index) = rest.find("-c '") {
        let word_start = index + "-c ".len();
        let at_word = index == 0 || rest[..index].ends_with(char::is_whitespace);
        let word = at_word
            .then(|| single_quoted_word(&rest[word_start..]))
            .flatten();
        let ours = word.as_ref().and_then(|(value, length)| {
            let flag = profile_flag(value)?;
            let plain = own_profile(flag.name)?;
            Some((change(&flag, plain), *length))
        });
        match ours {
            Some((Some(value), length)) => {
                out.push_str(&rest[..word_start]);
                out.push('\'');
                out.push_str(&value.replace('\'', "'\\''"));
                out.push('\'');
                rest = &rest[word_start + length..];
            }
            Some((None, length)) => {
                out.push_str(rest[..index].trim_end());
                rest = &rest[word_start + length..];
            }
            None => {
                out.push_str(&rest[..word_start]);
                rest = &rest[word_start..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The value of the shell word `quote_shell_arg` wrote at the start of `text` (single quotes, a
/// quote inside written as `'\''`), and how many bytes the word takes.
fn single_quoted_word(text: &str) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut rest = text.strip_prefix('\'')?;
    let mut length = 1;
    loop {
        let end = rest.find('\'')?;
        value.push_str(&rest[..end]);
        length += end + 1;
        rest = &rest[end + 1..];
        match rest.strip_prefix("\\''") {
            Some(after) => {
                value.push('\'');
                length += 3;
                rest = after;
            }
            None => return Some((value, length)),
        }
    }
}

/// The list from this computer's settings, else its default.
pub(crate) fn home_secret_folders() -> Vec<String> {
    let saved =
        crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
            .and_then(|settings| settings.get(HOME_SECRET_FOLDERS_SETTING).cloned());
    match saved {
        Some(value) => folders_in(
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        ),
        None => folders_in(
            ghostex_settings_catalog::default_value(HOME_SECRET_FOLDERS_SETTING)
                .map(|value| value.as_array())
                .unwrap_or_default()
                .iter()
                .filter_map(|folder| folder.as_str()),
        ),
    }
}

/// The usable entries: `~/`-relative or absolute, without a trailing separator, once each. A `*`
/// stays as written: Claude's deny rules take it as a pattern, and Codex gets it expanded
/// ([`codex_paths`]).
fn folders_in<'a>(entries: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for folder in entries
        .map(|folder| folder.trim().trim_end_matches(['/', '\\']).to_string())
        .filter(|folder| folder.starts_with("~/") || std::path::Path::new(folder).is_absolute())
    {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// `folders` as the plain paths a Codex permission profile takes: each entry with a `*` replaced by
/// the paths on disk it matches now.
fn codex_paths(folders: &[String]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for path in folders.iter().flat_map(|folder| {
        if folder.contains('*') {
            expand_star(folder)
        } else {
            vec![folder.clone()]
        }
    }) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// The real path of everything on the list that exists now.
pub(crate) fn home_secret_paths() -> Vec<std::path::PathBuf> {
    let home = crate::accounts::launch::home().ok();
    codex_paths(&home_secret_folders())
        .iter()
        .filter_map(|path| match path.strip_prefix("~/") {
            Some(rest) => Some(home.as_ref()?.join(rest)),
            None => Some(std::path::PathBuf::from(path)),
        })
        .filter_map(|path| path.canonicalize().ok())
        .collect()
}

/// `folders` as the paths a Codex permission profile denies: [`codex_paths`], and on Linux only
/// the ones that exist, each by its real path.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Codex's Linux sandbox closes a denied path with a mount, and for a path that does not exist it puts an empty file on the disk at the first part that is missing and mounts over that. Measured on codex-cli 0.172.0, on the workspace and the full level, that breaks in ways Ghostex cannot steer: with two denied paths under one folder that does not exist (`~/Library/Keychains` and `~/Library/Cookies` in a Linux home; the default list has seven under `~/Library` and three under `~/AppData`) no thread opens ("bwrap: Can't bind mount tmpfile on ~/Library"); a missing `~/.aws` stops it too ("Destination is not a file"), and so does a missing `~/.codex/auth.json` in a home whose Codex login is kept elsewhere ("Can't create file ... Read-only file system"); two sandboxes set up at once trip over each other's files ("Can't mkdir parents ... Not a directory"), and one that fails leaves its empty files behind in the home folder, under names like `.gnupg` and `.password-store`. So a path that does not exist when the chat's Codex starts is not written. What that gives up: a secret folder first made while a chat is running stays open to that chat until its Codex starts again, which reads the list anew.
/// A path that exists is written by its real path when a link lies on the way to it: with the link kept in a writable folder (`~/.config` a link into a dotfiles folder) Codex refused to start at all ("cannot enforce sandbox deny-read path ... because it crosses writable symlink"), and the real path is the one that stays closed when the link is pointed somewhere else.
/// macOS keeps the list as written: its sandbox matches paths and makes no mount points.
pub(crate) fn codex_deny_paths(folders: &[String]) -> Vec<String> {
    let paths = codex_paths(folders);
    if !cfg!(target_os = "linux") {
        return paths;
    }
    let home = crate::accounts::launch::home().ok();
    let mut closed: Vec<String> = Vec::new();
    for path in paths
        .iter()
        .filter_map(|path| linux_deny_path(path, home.as_deref()))
    {
        if !closed.contains(&path) {
            closed.push(path);
        }
    }
    closed
}

/// One denied path for Codex's Linux sandbox ([`codex_deny_paths`]): as written, or its real path
/// when that differs; `None` for a path that does not exist.
fn linux_deny_path(path: &str, home: Option<&std::path::Path>) -> Option<String> {
    let absolute = match path.strip_prefix("~/") {
        Some(rest) => home?.join(rest),
        None => std::path::PathBuf::from(path),
    };
    if !absolute.is_absolute() {
        return Some(path.to_string());
    }
    let real = absolute.canonicalize().ok()?;
    Some(if real == absolute {
        path.to_string()
    } else {
        real.to_string_lossy().into_owned()
    })
}

/// Whether `name` matches `pattern`, where each `*` stands for any run of characters (none too).
fn star_match(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return name == pattern;
    }
    if name.len() < first.len() + last.len() || !name.starts_with(first) || !name.ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

/// `pattern` with each segment holding a `*` (`ghostex-*`) replaced by the names on disk that
/// match it, keeping a leading `~/`.
///
/// CDXC:Chief 2026-11-19 WHY: the CLIProxyAPI hub profile folders (`~/.claude-profiles/ghostex-<hub>`, `~/.codex-profiles/ghostex-<hub>`) hold a hub's client key in a file of their own, so the default list names them with `ghostex-*` (security review of the hub work): Claude's deny rules take the pattern as written, a Codex profile gets the paths it matches at launch; the other profiles there are Claude Swap's and Codex Swap's, which their own sessions use, so the whole folders stay open.
fn expand_star(pattern: &str) -> Vec<String> {
    let (home, rest) = match pattern.strip_prefix("~/") {
        Some(rest) => match crate::accounts::launch::home() {
            Ok(home) => (Some(home), rest.to_string()),
            Err(_) => return Vec::new(),
        },
        None => (None, pattern.to_string()),
    };
    // `C:\…` starts with its drive, everything else that isn't in the home folder with `/`.
    let root = if rest.as_bytes().get(1) == Some(&b':') {
        ""
    } else {
        "/"
    };
    let mut found = vec![String::new()];
    for segment in rest
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
    {
        let mut next = Vec::new();
        for prefix in &found {
            if segment.contains('*') {
                let base = match &home {
                    Some(home) => home.join(prefix),
                    None => std::path::PathBuf::from(format!("{root}{prefix}/")),
                };
                for entry in std::fs::read_dir(&base).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if star_match(segment, &name) {
                        next.push(join(prefix, &name));
                    }
                }
            } else {
                next.push(join(prefix, segment));
            }
        }
        found = next;
    }
    found
        .into_iter()
        .filter(|path| !path.is_empty())
        .map(|path| match home {
            Some(_) => format!("~/{path}"),
            None => format!("{root}{path}"),
        })
        .collect()
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// Whether `runtime_settings` mark a GBot chat: `runtimeSettings.gbot` (server/src/gbots/session.rs
/// `CHAT_KEY`) on the GBot's own computer, or `runtimeSettings.gbotHome` on a computer it was given
/// (server/src/gbots/computer/remote_chat.rs `HOME_KEY`), which knows nothing else of the GBot.
pub(crate) fn is_gbot_chat(runtime_settings: Option<&Map<String, Value>>) -> bool {
    runtime_settings.is_some_and(|runtime| {
        ["gbot", "gbotHome"]
            .iter()
            .any(|key| runtime.get(*key).is_some_and(Value::is_object))
    })
}

/*
CDXC:GBots 2026-11-09 DECISION:
User: a Codex GBot at Full is still kept out of the secret folders. Full, or following a computer on Skip permissions (server/src/gbots/level.rs), is outside the home folder `--yolo` with no sandbox at all, so a Codex GBot chat launched at Full gets the same `ghostex-home` profile wherever its folder is: never ask, write anywhere and network on (so `ghostex` reaches gxserver), minus the denied folders. Only Codex at Full: Codex GBots at Ask or Edits and Claude GBots keep their launch as it was. A Windows Codex has no such profile here, so there a Codex GBot at Full is not held to the list.
*/
/// `command` with the secret folders denied, when the session starts in the home folder (or is a
/// Codex GBot chat at Full, `gbot_chat`) and the agent has a way to be held to them; otherwise unchanged.
pub(crate) fn with_home_secret_folders_denied(
    family: Option<&str>,
    cwd: Option<&str>,
    gbot_chat: bool,
    command: &str,
) -> String {
    if cfg!(test) || command.trim().is_empty() {
        return command.to_string();
    }
    let at_home = cwd.is_some_and(crate::chief::is_home_folder);
    let gbot_at_full = gbot_chat && family == Some("codex") && codex_bypass(command);
    if !at_home && !gbot_at_full {
        return command.to_string();
    }
    let folders = home_secret_folders();
    if folders.is_empty() {
        return command.to_string();
    }
    match family {
        Some("claude") => with_claude_denies(command, &folders).unwrap_or_else(|| {
            eprintln!(
                "Ghostex could not hand Claude its home-folder deny list: the command already names its own --settings."
            );
            command.to_string()
        }),
        // A Windows Codex sandboxes differently; the profile below is the macOS and Linux one.
        Some("codex") if !cfg!(windows) => with_codex_denies(command, cwd, &folders),
        _ => command.to_string(),
    }
}

/// Claude's rules for `folders`: each path itself and everything under it, for reading and
/// editing (`Read` covers Glob and Grep, `Edit` covers Write).
fn claude_rules(folders: &[String]) -> Vec<Value> {
    folders
        .iter()
        .flat_map(|folder| {
            // Claude writes an absolute path as `//abs`; `~/` is the home folder.
            let path = if folder.starts_with("~/") {
                folder.clone()
            } else {
                format!("/{}", folder.replace('\\', "/"))
            };
            ["Read", "Edit"].into_iter().flat_map(move |tool| {
                [
                    json!(format!("{tool}({path})")),
                    json!(format!("{tool}({path}/**)")),
                ]
            })
        })
        .collect()
}

/// Adds the deny rules to the command's one `--settings` JSON (Claude keeps only the last
/// `--settings`, and the Connectors and Bypass steps put theirs there), or appends one. `None` when
/// the command names a `--settings` that isn't inline JSON (a file of the user's).
fn with_claude_denies(command: &str, folders: &[String]) -> Option<String> {
    with_claude_deny_rules(command, claude_rules(folders))
}

/// Adds Claude deny `rules` to the command's one `--settings` JSON, or appends one (as
/// [`with_claude_denies`] does for the folders; gbot_computer_use.rs adds its tools the same way).
pub(super) fn with_claude_deny_rules(command: &str, rules: Vec<Value>) -> Option<String> {
    with_claude_settings(command, |settings| {
        let permissions = settings
            .entry("permissions")
            .or_insert_with(|| json!({}))
            .as_object_mut()?;
        let deny = permissions
            .entry("deny")
            .or_insert_with(|| json!([]))
            .as_array_mut()?;
        for rule in rules {
            if !deny.contains(&rule) {
                deny.push(rule);
            }
        }
        Some(())
    })
}

/// Lets `edit` change the command's one `--settings` JSON (Claude keeps only the last
/// `--settings`), or an empty one appended to the command. `None` when the command names a
/// `--settings` that isn't inline JSON (a file of the user's), or `edit` gives up.
pub(crate) fn with_claude_settings(
    command: &str,
    edit: impl FnOnce(&mut Map<String, Value>) -> Option<()>,
) -> Option<String> {
    let command = command.trim_end();
    let Some(start) = command.rfind("--settings ") else {
        let mut settings = Map::new();
        edit(&mut settings)?;
        return Some(for_launch_program(format!(
            "{command} --settings {}",
            quote_shell_arg(&Value::Object(settings).to_string())
        )));
    };
    let value_start = start + "--settings ".len();
    let (text, end) = read_quoted_word(command, value_start)?;
    let mut settings: Map<String, Value> = serde_json::from_str(&text).ok()?;
    edit(&mut settings)?;
    let settings = Value::Object(settings).to_string();
    Some(for_launch_program(format!(
        "{}{}{}",
        &command[..value_start],
        quote_shell_arg(&settings),
        &command[end..]
    )))
}

/// The settings written for the program the command runs: a `claude.cmd` takes the batch form of
/// the PowerShell expression (`agent_cli/launch_path.rs`, `with_batch_native_args`, GitHub #737).
fn for_launch_program(command: String) -> String {
    #[cfg(windows)]
    return crate::agent_cli::launch_path::with_batch_native_args(&command);
    #[cfg(not(windows))]
    command
}

/// The single-quoted shell word that starts at `start` (as `quote_shell_arg` writes it) and the
/// index just past it.
fn read_quoted_word(command: &str, start: usize) -> Option<(String, usize)> {
    let rest = command.get(start..)?;
    // PowerShell: a single-quoted literal, or the expression a value holding `"` is written as.
    #[cfg(windows)]
    return crate::platform::shell::read_powershell_native_arg(rest)
        .filter(|(_, len)| rest[*len..].chars().next().is_none_or(char::is_whitespace))
        .map(|(text, len)| (text, start + len));
    #[cfg(not(windows))]
    read_posix_quoted_word(rest, start)
}

#[cfg_attr(windows, allow(dead_code))]
fn read_posix_quoted_word(rest: &str, start: usize) -> Option<(String, usize)> {
    let mut chars = rest.char_indices().peekable();
    let mut text = String::new();
    let mut quoted = false;
    let mut end = rest.len();
    while let Some((index, character)) = chars.next() {
        match (quoted, character) {
            (false, '\'') => quoted = true,
            (true, '\'') => quoted = false,
            // POSIX `'\''`: close, an escaped quote, reopen.
            (false, '\\') => {
                let (_, escaped) = chars.next()?;
                text.push(escaped);
            }
            (false, character) if character.is_whitespace() => {
                end = index;
                break;
            }
            (false, _) => return None,
            (true, character) => text.push(character),
        }
    }
    (!quoted).then_some((text, start + end))
}

fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Codex in a permission profile that denies `folders`. A bypass launch (`--yolo`) would switch
/// the sandbox off and with it the denies, so it becomes "never ask" in a profile that may write
/// and reach the network, minus the denied folders; a `--sandbox read-only` launch keeps
/// read-only + no network with the denies added; any other launch keeps Codex's workspace
/// profile with the denies added.
///
/// CDXC:Chief 2026-11-23 FIX:
/// GitHub #726: On Linux, Codex's bubblewrap sandbox protects Git metadata at each writable root,
/// so granting `"/"="write"` made `bwrap` try to create `/.git` and fail with Permission denied.
/// Keep `"/"="read"` on Linux and grant write access to `~`, `/tmp`, and `cwd` (when distinct and
/// not `/`), leaving macOS (`"/"="write"`) and Windows unchanged.
fn with_codex_denies(command: &str, cwd: Option<&str>, folders: &[String]) -> String {
    let bypass = codex_bypass(command);
    let read_only = !bypass && codex_read_only(command);
    let profile = if bypass {
        format!(
            "{{filesystem={{{}}}, network={{enabled=true}}}}",
            codex_bypass_filesystem(cwd, folders, cfg!(target_os = "linux"))
        )
    } else if read_only {
        let denies: Vec<String> = codex_deny_paths(folders)
            .iter()
            .map(|folder| format!("{}=\"deny\"", toml_string(folder)))
            .collect();
        format!(
            "{{filesystem={{\"/\"=\"read\", {}}}, network={{enabled=false}}}}",
            denies.join(", ")
        )
    } else {
        let paths = codex_deny_paths(folders);
        let roots = super::codex_workspace_roots(cwd, &paths, cfg!(target_os = "linux"));
        super::codex_workspace_profile(&roots, &paths, false)
    };
    let base = if bypass {
        let mut base = command.trim_end().to_string();
        for flag in ["--dangerously-bypass-approvals-and-sandbox", "--yolo"] {
            base = without_flag(&base, flag);
        }
        format!("{base} --ask-for-approval never")
    } else {
        command.trim_end().to_string()
    };
    let base = without_ghostex_profile_flags(&base);
    let name = codex_profile_run_name(CODEX_PROFILE);
    format!(
        "{base} -c {} -c {}{}",
        quote_shell_arg(&format!("permissions.{name}={profile}")),
        quote_shell_arg(&format!("default_permissions=\"{name}\"")),
        codex_tmpdir_flag()
    )
}

/// ` -c '<CODEX_TMPDIR_FLAG>'` for a launch line on Linux, nothing elsewhere.
fn codex_tmpdir_flag() -> String {
    if cfg!(target_os = "linux") {
        format!(" -c {}", quote_shell_arg(super::CODEX_TMPDIR_FLAG))
    } else {
        String::new()
    }
}

/// The `filesystem={...}` entries for a bypass Codex `ghostex-home` profile. Deduplicated by key
/// (with later `deny` entries taking precedence) so the inline TOML table never carries duplicate
/// keys.
pub(crate) fn codex_bypass_filesystem(
    cwd: Option<&str>,
    folders: &[String],
    linux: bool,
) -> String {
    let roots = super::codex_full_roots(cwd, &codex_deny_paths(folders), linux);
    codex_bypass_filesystem_for(&roots, folders, linux)
}

/// [`codex_bypass_filesystem`] for roots worked out beforehand (`codex_full_roots`), so the caller
/// knows which roots the profile lists.
pub(crate) fn codex_bypass_filesystem_for(
    roots: &super::CodexProfileRoots,
    folders: &[String],
    linux: bool,
) -> String {
    let mut entries: Vec<(String, &'static str)> = Vec::new();
    let mut set_entry = |path: String, access: &'static str| {
        if let Some((_, existing)) = entries.iter_mut().find(|(key, _)| *key == path) {
            *existing = access;
        } else {
            entries.push((path, access));
        }
    };
    if linux {
        set_entry("/".to_string(), "read");
        set_entry(super::codex_home_root(), "write");
        set_entry("/tmp".to_string(), "write");
        for root in roots.listed() {
            set_entry(root.to_string(), "write");
        }
    } else {
        set_entry("/".to_string(), "write");
    }
    for folder in codex_deny_paths(folders) {
        set_entry(folder, "deny");
    }
    entries
        .into_iter()
        .map(|(path, access)| format!("{}={}", toml_string(&path), toml_string(access)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The chat's folder as the Linux full-access profile lists it, as a writable root of its own:
/// its real path, and only when that is outside the home folder and `/tmp`. `None` when the two
/// roots the profile always has cover it already.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security re-review of PR #893, finding B: the profile's entries are paths, and Codex follows links in them each time it builds a command's sandbox. The chat's folder used to be listed as written whenever it was not the home folder itself. Inside the home folder or `/tmp` it was writable without its own entry, and the folders leading to it were the agent's to rename, so the entry could be made to name another place than the one Ghostex meant, the denied folders included. So the entry is written only for a folder that resolves outside both (nothing above it is writable then), and as the resolved path, so a link on the way to it is not part of the profile. A folder that holds the home folder or `/tmp` gets no entry either, like `/`: the folders between it and them would be the agent's to rename. A folder that cannot be resolved gets none: what its first missing part will point at is not known yet.
/// SEE-ALSO: `check_thread_reply` in server/src/acp/driver_codex_keep_default.rs, which accepts this root and no other spelling of the chat's folder.
pub(crate) fn codex_full_chat_root(cwd: Option<&str>) -> Option<String> {
    use std::path::Path;
    let cwd = cwd.map(str::trim).filter(|cwd| !cwd.is_empty())?;
    let real = Path::new(cwd).canonicalize().ok()?;
    let home = crate::accounts::launch::home().ok();
    let covered = [home.as_deref(), Some(Path::new("/tmp"))]
        .into_iter()
        .flatten()
        .any(|always| {
            let always = always
                .canonicalize()
                .unwrap_or_else(|_| always.to_path_buf());
            real.starts_with(&always) || always.starts_with(&real)
        });
    (!covered).then(|| real.to_string_lossy().into_owned())
}

/// Whether a Codex `command` explicitly asks for a read-only sandbox (`--sandbox read-only` / `-s read-only`).
fn codex_read_only(command: &str) -> bool {
    let tokens: Vec<&str> = command
        .split_whitespace()
        .map(|tok| tok.trim_matches(['"', '\'']))
        .collect();
    tokens.iter().enumerate().any(|(idx, tok)| {
        *tok == "--sandbox=read-only"
            || *tok == "-s=read-only"
            || (matches!(*tok, "--sandbox" | "-s") && tokens.get(idx + 1) == Some(&"read-only"))
    })
}

/// Server-side Claude `permissions.deny` rules for a Non-CLI session, computed directly from
/// Ghostex's own settings (`homeSecretFolders` and `gxserver_private_paths()`
/// for GBot API chats) instead of scraping any user/agent command string.
pub(crate) fn claude_deny_rules_for_session(cwd: Option<&str>, gbot_api_chat: bool) -> Vec<Value> {
    if cfg!(test) {
        return Vec::new();
    }
    if gbot_api_chat {
        let mut folders = home_secret_folders();
        for path in gxserver_private_paths() {
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
        return claude_rules(&folders);
    }
    let at_home = cwd.is_some_and(crate::chief::is_home_folder);
    if !at_home {
        return Vec::new();
    }
    let folders = home_secret_folders();
    if folders.is_empty() {
        return Vec::new();
    }
    claude_rules(&folders)
}

/// Server-side Codex deny paths for a Non-CLI session (`Some((is_api_chat, paths))` when a Ghostex
/// deny profile applies, else `None`). Computed directly from Ghostex's structured flags and
/// settings, never from a command string.
pub(crate) fn codex_deny_paths_for_session(
    cwd: Option<&str>,
    gbot_chat: bool,
    gbot_api_chat: bool,
) -> Option<(bool, Vec<String>)> {
    if cfg!(test) || cfg!(windows) {
        return None;
    }
    if gbot_api_chat {
        let mut folders = home_secret_folders();
        for path in gxserver_private_paths() {
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
        return Some((true, codex_deny_paths(&folders)));
    }
    let at_home = cwd.is_some_and(crate::chief::is_home_folder);
    if !at_home && !gbot_chat {
        return None;
    }
    let folders = home_secret_folders();
    // Whether the chat gets the profiles depends on the list, not on what exists right now: a
    // chat whose list names nothing that exists yet still gets them, with nothing denied, so the
    // next start of its Codex can deny what has appeared since.
    if codex_paths(&folders).is_empty() {
        return None;
    }
    Some((false, codex_deny_paths(&folders)))
}

/// Format a Codex TOML string literal (used by `driver_codex` when synthesizing Ghostex-generated
/// permission profiles server-side).
pub(crate) fn codex_toml_string(value: &str) -> String {
    toml_string(value)
}

/// Whether a Codex `command` runs without its sandbox (`--yolo`).
fn codex_bypass(command: &str) -> bool {
    command.split_whitespace().any(|token| {
        matches!(
            token.trim_matches(['"', '\'']),
            "--yolo" | "--dangerously-bypass-approvals-and-sandbox"
        )
    })
}

/// `command` without the whole word `flag`, leaving every other word and its quoting as it was.
fn without_flag(command: &str, flag: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(index) = rest.find(flag) {
        let before_ok = index == 0 || rest[..index].ends_with(char::is_whitespace);
        let after = &rest[index + flag.len()..];
        let after_ok = after.is_empty() || after.starts_with(char::is_whitespace);
        if before_ok && after_ok {
            out.push_str(rest[..index].trim_end());
            rest = after;
        } else {
            out.push_str(&rest[..index + flag.len()]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Whether `runtime_settings` mark a GBot API chat (`runtimeSettings.gbot.openedBy` or
/// `runtimeSettings.gbotHome.openedBy` is `api:<keyId>`, server/src/gbots/api/chat.rs).
pub(crate) fn is_gbot_api_chat(runtime_settings: Option<&Map<String, Value>>) -> bool {
    runtime_settings.is_some_and(|runtime| {
        ["gbot", "gbotHome"].iter().any(|key| {
            runtime
                .get(*key)
                .and_then(|gbot| gbot.get("openedBy"))
                .and_then(Value::as_str)
                .is_some_and(|by| by.starts_with("api:"))
        })
    })
}

/// gxserver's own files an API chat is kept out of on top of the secret folders: its auth folder
/// (the token file and `security.json`), its database and logs, every GBot's folder (memory,
/// instructions), the memory journal, shared preferences and presets.
fn gxserver_private_paths() -> Vec<String> {
    let paths = crate::paths::get_gxserver_paths(None);
    let gbots = crate::gbots::gbots_folder(&paths);
    let mut out = vec![
        paths.auth_dir.clone(),
        paths.state_db_file.clone(),
        paths.logs_dir.clone(),
        crate::accounts::grok_homes::root(&paths),
        paths
            .app_data_dir
            .join(crate::connectors::CONNECTOR_ANSWERS_DIR),
        gbots.join("bots"),
        gbots.join("journal"),
        gbots.join("PREFERENCES.md"),
        gbots.join("presets.json"),
        gbots.join("rooms"),
    ];
    let db = paths.state_db_file.to_string_lossy().to_string();
    out.push(format!("{db}-wal").into());
    out.push(format!("{db}-shm").into());
    out.into_iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect()
}

/// Resolved paths for `gxserver_private_paths()` (plus their raw forms when not yet on disk), used
/// by read-only worker allowlists so gxserver auth, SQLite state, logs and GBot folders stay denied
/// (CDXC:Coordinators 2026-12-27 SAF-3).
pub(crate) fn gxserver_private_paths_resolved() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for raw in gxserver_private_paths() {
        let path = std::path::PathBuf::from(raw);
        if let Ok(real) = path.canonicalize() {
            out.push(real);
        }
        out.push(path);
    }
    out
}

/*
CDXC:GBots 2026-11-09 WHY:
Security review of the GBot API (finding 1): "Ask" alone kept an API chat from editing without asking but not from reading. Codex's sandbox below Full reads the whole disk and runs plain reads (`cat`, `ls`) without asking, and the secret-folder list applied only at the home folder or to Codex at Full, so a message relayed from outside could have the reply carry ~/.ssh or the GBot's memory back out. So every API chat starts held to the list whatever its folder and whether Main Hub is on, with gxserver's own files added: Codex in a profile that reads everywhere but the denied paths, writes only its own folder, reaches the network (so `ghostex` reaches gxserver) and never asks, so text from outside can't raise it; Claude with its deny rules (its file tools; a shell `cat` still asks first, and only the user answers an API chat). Other agents can't be held to the list, so the Bot API is for Claude and Codex GBots only (gbots/api/chat.rs).
*/
/// `command` for a GBot API chat (`cwd` its own folder): held to the secret folders and gxserver's
/// own files. `None` when this agent can't be held to them.
pub(crate) fn with_api_chat_sandbox(
    family: Option<&str>,
    cwd: Option<&str>,
    command: &str,
) -> Option<String> {
    if cfg!(test) {
        return Some(command.to_string());
    }
    let mut folders = home_secret_folders();
    for path in gxserver_private_paths() {
        if !folders.contains(&path) {
            folders.push(path);
        }
    }
    match family {
        Some("claude") => with_claude_denies(command, &folders),
        Some("codex") if !cfg!(windows) => {
            let mut base = command.trim_end().to_string();
            for flag in [
                "--dangerously-bypass-approvals-and-sandbox",
                "--yolo",
                "--full-auto",
            ] {
                base = without_flag(&base, flag);
            }
            let paths = codex_deny_paths(&folders);
            let roots = super::codex_api_workspace_roots(cwd, &paths, cfg!(target_os = "linux"));
            let filesystem = super::codex_api_workspace_filesystem(cwd, &roots, &paths);
            let profile = format!("{{filesystem={{{filesystem}}}, network={{enabled=true}}}}");
            // A name of its own for this launch, as for the home profile
            // (`codex_profile_run_name`); the last profile named is the one Codex runs on, so one
            // an earlier step of this run added goes.
            let base = without_ghostex_profile_flags(&base);
            let name = codex_profile_run_name(CODEX_API_PROFILE);
            Some(format!(
                "{base} --ask-for-approval never -c {} -c {}{}",
                quote_shell_arg(&format!("permissions.{name}={profile}")),
                quote_shell_arg(&format!("default_permissions=\"{name}\"")),
                codex_tmpdir_flag()
            ))
        }
        _ => None,
    }
}

/// Whether `command` starts an agent the way a GBot API chat's runs (`with_api_chat_sandbox`, or a
/// Native host told so). A fork of such a chat keeps that sandbox and has no mark of its own.
pub(crate) fn starts_in_api_chat_sandbox(command: &str) -> bool {
    [CODEX_API_PROFILE, crate::acp::GBOT_API_CHAT_FLAG]
        .iter()
        .any(|mark| command.contains(mark))
}

/// The Codex permission profile a GBot API chat runs in.
const CODEX_API_PROFILE: &str = "ghostex-gbot-api";
