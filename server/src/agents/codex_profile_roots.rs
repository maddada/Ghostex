//! The folders Ghostex's Codex permission profiles list on Linux besides their fixed entries: the
//! chat's folder where it needs an entry of its own, and the folders above a denied path that have
//! to stay where they are.

use std::path::{Path, PathBuf};

/// The folders Codex itself keeps read-only, and in place, right under every writable root.
const KEPT_BY_CODEX: [&str; 3] = [".git", ".codex", ".agents"];

/// The Codex config flag a launch on a deny profile gets on Linux, Terminal-based or Native: the
/// chat's commands run with `TMPDIR=/tmp`.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #896, finding 2: `:workspace` has a `":tmpdir"` entry, which Codex resolves from the command's `TMPDIR` each time it builds a sandbox. A `TMPDIR` two or more folders deep inside the home folder is a path the chat's own commands can rename or re-link, and one that then led into a denied folder opened it (measured, codex-cli 0.172.0). A Native chat's Codex is started without `TMPDIR` (`spawn_and_init_codex`) and gets this flag as well (`deny_launch_flags` in server/src/acp/driver_codex_keep_default.rs); a launch line cannot unset a variable without changing its first word, which the launch code reads as the program, so it sets the variable for the commands instead: with this flag the entry names `/tmp`, which the profile makes writable anyway and no command can replace (measured: the denied folder stayed closed with `TMPDIR` a link to it before the start, and with the folder above `TMPDIR` swapped during the chat). A dotted key, so a `shell_environment_policy` of the user's own keeps its other keys.
pub(crate) const CODEX_TMPDIR_FLAG: &str = "shell_environment_policy.set.TMPDIR=\"/tmp\"";

/// What one of Ghostex's Codex profiles lists as writable besides its fixed entries. Empty outside
/// Linux.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// A deny entry is a path, and Codex's Linux sandbox closes it by mounting over that path for each command. A folder above the denied one that is an ordinary folder in a writable place could be renamed by a command, and the next command found the secrets under the new name with no entry naming them (measured on codex-cli 0.172.0 with `~/.config` above `~/.config/gh`, on the workspace and the full level). A folder that is a writable root of its own is a mount and cannot be renamed ("Device or resource busy"), so every folder between a writable root and a denied path is listed as one (`held`), by its real path. Listing only the folder right above is not enough: with `~/.local/share` listed and `~/.local` not, `~/.local` was renamed.
/// Never listed: `.git`, `.codex` and `.agents` right under a writable root, and anything below them. Codex keeps those read-only and in place by itself, and an entry for one would make it writable (with `~/.codex` listed a command could write Codex's own `config.toml`).
/// The same holds for the chat's folder on the workspace level: `:workspace` makes the chat's folder writable by its path, so a folder above it that a command can rename, or a link on the way to it that a command can re-point, decides what that path names. A chat whose folder is inside `/tmp`, or is reached through a link, gets the workspace level written out instead (`written_out`): `/` readable, `/tmp` writable, and the folder by its real path only when `/tmp` does not cover it. That is what the full level does for the home folder and `/tmp` (`codex_full_chat_root`).
/// One spelling for every path: the denied paths are written by their real paths (`codex_deny_paths`), so each writable folder a denied path can lie in is written by its real path too, the home folder (`codex_home_root`) and the chat's folder included. Security review of PR #900, finding 1: with a home folder reached through a link, the denied paths were real paths and the home folder was still `~`, which Codex mounted by the link's name over the denied folders right under it, and they were readable. For the same reason the workspace level is written out for any chat folder whose path has a link in it, wherever the link is kept, and a gbot API chat's folder is listed by its real path.
/// Linux only: macOS's sandbox has no mounts, so an entry there holds nothing in place.
/// SEE-ALSO: `check_thread_reply` in server/src/acp/driver_codex_keep_default.rs accepts exactly these roots in a thread open's reply; the profiles are written in server/src/acp/driver_codex/ (Native), server/src/agents/home_secret_folders.rs (Terminal-based) and `build_cli_switch_argv_with_options` in server/src/acp/spec.rs (Switch to Terminal).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CodexProfileRoots {
    /// The chat's folder as a root of its own, by its real path.
    pub(crate) chat_root: Option<String>,
    /// The folders above a denied path that are roots of their own so they stay in place, by
    /// their real paths, outermost first.
    pub(crate) held: Vec<String>,
    /// The workspace level is written out, without `extends = ":workspace"`.
    pub(crate) written_out: bool,
    /// The folders the user's own Codex config makes writable on the workspace level
    /// (`CodexWorkspaceExtras`), as the profile lists them.
    pub(crate) user_roots: Vec<String>,
    /// The user's own Codex config turns the network on for the workspace level.
    pub(crate) network: bool,
    /// The user's own Codex config keeps `/tmp` out of the workspace level.
    pub(crate) excludes_slash_tmp: bool,
    /// The user's own Codex config keeps `$TMPDIR` out of the workspace level.
    pub(crate) excludes_tmpdir: bool,
}

/// What a Codex config's `[sandbox_workspace_write]` table adds to the workspace level, as
/// `config/read` reports it (driver_codex_keep_default.rs reads it for Keep default chats).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CodexWorkspaceExtras {
    pub(crate) network_access: bool,
    pub(crate) writable_roots: Vec<String>,
    pub(crate) exclude_slash_tmp: bool,
    pub(crate) exclude_tmpdir_env_var: bool,
}

impl CodexProfileRoots {
    /// Every root, the chat's folder first.
    pub(crate) fn listed(&self) -> impl Iterator<Item = &str> {
        self.chat_root
            .iter()
            .chain(self.held.iter())
            .chain(self.user_roots.iter())
            .map(String::as_str)
    }

    /// The roots as `"<path>"="write"` entries of a profile's `filesystem` table.
    pub(crate) fn write_entries(&self) -> Vec<String> {
        self.listed()
            .map(|root| format!("{}=\"write\"", super::codex_toml_string(root)))
            .collect()
    }
}

fn real(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok()
}

/// The roots of the full-access profile: the chat's folder when the home folder and `/tmp` do not
/// cover it, and the folders held in place under the three.
pub(crate) fn codex_full_roots(
    cwd: Option<&str>,
    deny_paths: &[String],
    linux: bool,
) -> CodexProfileRoots {
    if !linux {
        return CodexProfileRoots::default();
    }
    let chat_root = super::codex_full_chat_root(cwd);
    let home = crate::accounts::launch::home().ok();
    let writable: Vec<PathBuf> = [
        home.as_deref().and_then(real),
        real(Path::new("/tmp")),
        chat_root.as_deref().map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .collect();
    CodexProfileRoots {
        held: codex_held_folders(&writable, deny_paths),
        chat_root,
        ..CodexProfileRoots::default()
    }
}

/// The roots of the workspace profile, and whether it is written out instead of extending
/// `:workspace`.
pub(crate) fn codex_workspace_roots(
    cwd: Option<&str>,
    deny_paths: &[String],
    linux: bool,
) -> CodexProfileRoots {
    codex_workspace_roots_with(cwd, deny_paths, linux, &CodexWorkspaceExtras::default())
}

/// [`codex_workspace_roots`] with what the user's own Codex config adds to the workspace level.
///
/// CDXC:AgentSandbox 2026-11-30 DECISION:
/// User (W58 Q247): "Match Codex exactly no need to be more secure than them", which the coordinator confirmed covers `[sandbox_workspace_write]`: a Keep default chat on the workspace level gets the network, the extra writable folders and the two temporary-folder exclusions Codex gives for that table. They sit in Ghostex's own workspace profile, so the deny list and the held folders stay on top: a writable folder of the user's is listed by its real path on Linux, the folders between it and a denied path are held in place like any other, and one that is a denied path or lies inside one is left out. A folder that does not exist is left out on Linux too (its real path cannot be read; Codex lists it). So is one that lies inside a place the chat can already write (its folder, `/tmp`, another extra root). That folder is writable either way; the one difference from Codex is `.git`, `.codex` and `.agents` right under a writable folder, which Codex keeps read-only unless they are listed and which stay read-only here. Also left out is one whose path follows a link kept in such a place: the chat's own commands could point that link at another folder, and Codex itself refuses to run a command with such a root ("crosses writable symlink", measured on codex-cli 0.172.0).
pub(crate) fn codex_workspace_roots_with(
    cwd: Option<&str>,
    deny_paths: &[String],
    linux: bool,
    extras: &CodexWorkspaceExtras,
) -> CodexProfileRoots {
    let denied = denied_places(deny_paths);
    let chat = cwd
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .and_then(|cwd| real(Path::new(cwd)));
    // Where each extra root is now. On Linux the places the chat can write decide which of them
    // are listed: its folder, `/tmp` unless that is kept out, and the extra roots themselves.
    let places: Vec<(PathBuf, Option<PathBuf>)> = extras
        .writable_roots
        .iter()
        .map(|root| PathBuf::from(root.trim()))
        .filter(|root| root.is_absolute())
        .map(|root| {
            let place = real(&root);
            (root, place)
        })
        .collect();
    let mut chat_writes: Vec<PathBuf> = chat.iter().cloned().collect();
    if !extras.exclude_slash_tmp {
        chat_writes.extend(real(Path::new("/tmp")));
    }
    let mut user_roots: Vec<PathBuf> = Vec::new();
    for (index, (root, place)) in places.iter().enumerate() {
        let shown = match (place, linux) {
            (Some(place), true) => place.clone(),
            (None, true) => continue,
            (_, false) => root.clone(),
        };
        let compared = place.clone().unwrap_or_else(|| root.clone());
        if denied.iter().any(|path| compared.starts_with(path)) || user_roots.contains(&shown) {
            continue;
        }
        if linux {
            // A root inside a place the chat can write is writable already, and one named
            // through a link kept in such a place is the chat's to point at another folder.
            let others = places
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .filter_map(|(_, (_, place))| place.as_ref())
                .filter(|other| **other != compared);
            let writes: Vec<&PathBuf> = chat_writes.iter().chain(others).collect();
            let inside = writes.iter().any(|folder| compared.starts_with(folder));
            if inside || crosses_writable_link(root, &writes) {
                continue;
            }
        }
        user_roots.push(shown);
    }
    let with_extras = |roots: CodexProfileRoots| CodexProfileRoots {
        user_roots: user_roots
            .iter()
            .map(|root| root.to_string_lossy().into_owned())
            .filter(|root| roots.chat_root.as_ref() != Some(root))
            .collect(),
        network: extras.network_access,
        excludes_slash_tmp: extras.exclude_slash_tmp,
        // On Linux the only `TMPDIR` a command of these chats can have is `/tmp`
        // (`CODEX_TMPDIR_FLAG`), so keeping `/tmp` out keeps `":tmpdir"` out with it.
        excludes_tmpdir: extras.exclude_tmpdir_env_var || (linux && extras.exclude_slash_tmp),
        ..roots
    };
    if !linux {
        return with_extras(CodexProfileRoots::default());
    }
    // The one temporary folder of these chats: Codex runs them with no `TMPDIR` of its own
    // (`CODEX_TMPDIR_FLAG`, and `spawn_and_init_codex` for a Native chat). The user's config can
    // keep it out of the workspace level.
    let temporary: Vec<PathBuf> = real(Path::new("/tmp"))
        .into_iter()
        .filter(|_| !extras.exclude_slash_tmp)
        .collect();
    let cwd = cwd.map(str::trim).filter(|cwd| !cwd.is_empty());
    let chat = cwd.and_then(|cwd| real(Path::new(cwd)));
    let covered = chat
        .as_ref()
        .is_some_and(|chat| temporary.iter().any(|folder| chat.starts_with(folder)));
    let as_named = match (cwd, &chat) {
        // Named by its own real path, outside `/tmp`: `:workspace` and the profile's real paths
        // mean the same folder, and nothing above it is the chat's to rename.
        (Some(cwd), Some(chat)) => !covered && Path::new(cwd) == chat.as_path(),
        // No folder given, or one that does not resolve (Codex cannot start in it): nothing
        // to read a real path from, so the profile stays as Codex's own level.
        _ => true,
    };
    let chat_root = match &chat {
        Some(chat) if !as_named && !covered => Some(chat.to_string_lossy().into_owned()),
        _ => None,
    };
    let mut writable = temporary;
    // Either way the chat's folder is writable: through `:workspace`, its own entry, or `/tmp`.
    writable.extend(chat);
    writable.extend(user_roots.iter().cloned());
    let held = codex_held_folders(&writable, deny_paths)
        .into_iter()
        .filter(|folder| !user_roots.iter().any(|root| root == Path::new(folder)))
        .collect();
    with_extras(CodexProfileRoots {
        held,
        chat_root,
        written_out: !as_named,
        ..CodexProfileRoots::default()
    })
}

/// The roots of a gbot API chat's workspace profile, whose only writable folder is the chat's: that
/// folder by its real path, and the folders held in place under it.
pub(crate) fn codex_api_workspace_roots(
    cwd: Option<&str>,
    deny_paths: &[String],
    linux: bool,
) -> CodexProfileRoots {
    if !linux {
        return CodexProfileRoots::default();
    }
    let chat = cwd
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .and_then(|cwd| real(Path::new(cwd)));
    CodexProfileRoots {
        held: codex_held_folders(chat.as_slice(), deny_paths),
        chat_root: chat.map(|chat| chat.to_string_lossy().into_owned()),
        ..CodexProfileRoots::default()
    }
}

/// The `filesystem={...}` entries of a gbot API chat's workspace profile: `/` readable, the chat's
/// folder writable (by the real path `roots` has for it, else as given), the held folders, the
/// denies.
pub(crate) fn codex_api_workspace_filesystem(
    cwd: Option<&str>,
    roots: &CodexProfileRoots,
    deny_paths: &[String],
) -> String {
    let mut entries = vec!["\"/\"=\"read\"".to_string()];
    if roots.chat_root.is_none() {
        if let Some(cwd) = cwd.map(str::trim).filter(|cwd| !cwd.is_empty()) {
            entries.push(format!("{}=\"write\"", super::codex_toml_string(cwd)));
        }
    }
    entries.extend(roots.write_entries());
    entries.extend(
        deny_paths
            .iter()
            .map(|path| format!("{}=\"deny\"", super::codex_toml_string(path))),
    );
    entries.join(", ")
}

/// The home folder as the Linux full-access profile lists it: `~`, or its real path when a link
/// lies on the way to it (see [`CodexProfileRoots`]).
pub(crate) fn codex_home_root() -> String {
    crate::accounts::launch::home()
        .ok()
        .and_then(|home| {
            let resolved = real(&home)?;
            (resolved != home).then(|| resolved.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "~".to_string())
}

/// The workspace profile's inline table for `roots`: Codex's `:workspace` with the denies, or the
/// same level written out (`CodexProfileRoots::written_out`; no `":tmpdir"` entry there, the chat's
/// Codex has no `TMPDIR` besides `/tmp`). `network_key` writes
/// `network={enabled=false}` on the extending form too (the written-out form always has it:
/// without `:workspace` nothing else says the network is off).
pub(crate) fn codex_workspace_profile(
    roots: &CodexProfileRoots,
    deny_paths: &[String],
    network_key: bool,
) -> String {
    let denies = deny_paths
        .iter()
        .map(|path| format!("{}=\"deny\"", super::codex_toml_string(path)));
    let network = if roots.network { "true" } else { "false" };
    if roots.written_out {
        let mut entries = vec!["\"/\"=\"read\"".to_string()];
        if !roots.excludes_slash_tmp {
            entries.push("\"/tmp\"=\"write\"".to_string());
        }
        entries.extend(roots.write_entries());
        entries.extend(denies);
        return format!(
            "{{filesystem={{{}}}, network={{enabled={network}}}}}",
            entries.join(", ")
        );
    }
    let mut entries = roots.write_entries();
    // `:workspace` has both temporary folders in; "read" takes one out again (measured,
    // codex-cli 0.172.0: the thread then reports its exclude flag true).
    if roots.excludes_slash_tmp {
        entries.push("\":slash_tmp\"=\"read\"".to_string());
    }
    if roots.excludes_tmpdir {
        entries.push("\":tmpdir\"=\"read\"".to_string());
    }
    entries.extend(denies);
    format!(
        "{{extends=\":workspace\", filesystem={{{}}}{}}}",
        entries.join(", "),
        if network_key || roots.network {
            format!(", network={{enabled={network}}}")
        } else {
            String::new()
        }
    )
}

/// The folders above each of `deny_paths` that lie inside one of the `writable` folders (real
/// paths), by their real paths: the ones a command could otherwise rename. `deny_paths` are the
/// ones a profile gets (`codex_deny_paths`), so each one exists.
pub(crate) fn codex_held_folders(writable: &[PathBuf], deny_paths: &[String]) -> Vec<String> {
    let denied = denied_places(deny_paths);
    let mut held: Vec<PathBuf> = Vec::new();
    for above in denied.iter().filter_map(|path| path.parent()) {
        for root in writable {
            let Ok(rest) = above.strip_prefix(root) else {
                continue;
            };
            let mut folder = root.clone();
            for part in rest.components() {
                if KEPT_BY_CODEX.iter().any(|kept| part.as_os_str() == *kept) {
                    break;
                }
                folder.push(part);
                // A folder that is denied itself is closed already, and so is everything below.
                if denied.iter().any(|other| folder.starts_with(other)) {
                    break;
                }
                if !held.contains(&folder) {
                    held.push(folder.clone());
                }
            }
        }
    }
    held.into_iter()
        .map(|folder| folder.to_string_lossy().into_owned())
        .collect()
}

/// A TOML value as JSON; `None` for a date or a number with a fraction.
fn toml_as_json(value: &toml_edit::Value) -> Option<serde_json::Value> {
    Some(match value {
        toml_edit::Value::String(text) => serde_json::Value::String(text.value().clone()),
        toml_edit::Value::Boolean(flag) => serde_json::Value::Bool(*flag.value()),
        toml_edit::Value::Integer(number) => serde_json::Value::from(*number.value()),
        toml_edit::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(toml_as_json).collect::<Option<Vec<_>>>()?)
        }
        toml_edit::Value::InlineTable(table) => serde_json::Value::Object(
            table
                .iter()
                .map(|(key, value)| Some((key.to_string(), toml_as_json(value)?)))
                .collect::<Option<serde_json::Map<_, _>>>()?,
        ),
        toml_edit::Value::Float(_) | toml_edit::Value::Datetime(_) => return None,
    })
}

/// A profile's inline TOML table (the text a `-c permissions.<name>=...` flag carries) as the JSON
/// value a Codex app-server request takes for the same table. `None` when the text is not one
/// inline table of strings, booleans, whole numbers, arrays and tables.
pub(crate) fn codex_profile_table(body: &str) -> Option<serde_json::Value> {
    let document = format!("profile = {body}")
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    let table = document.get("profile")?.as_value()?;
    table
        .is_inline_table()
        .then(|| toml_as_json(table))
        .flatten()
}

/// The value of a `-c key=value` argument as an app-server request takes it. Like Codex, text that
/// is no TOML value stands for itself. `None` for a value JSON can't say exactly.
pub(crate) fn codex_config_value(raw: &str) -> Option<serde_json::Value> {
    match format!("value = {raw}").parse::<toml_edit::DocumentMut>() {
        Ok(document) => toml_as_json(document.get("value")?.as_value()?),
        Err(_) => Some(serde_json::Value::String(raw.trim().to_string())),
    }
}

/// Where each of `deny_paths` is now, by its real path. One that does not resolve is left out.
fn denied_places(deny_paths: &[String]) -> Vec<PathBuf> {
    let home = crate::accounts::launch::home().ok();
    deny_paths
        .iter()
        .filter_map(|path| match path.strip_prefix("~/") {
            Some(rest) => home.as_ref().map(|home| home.join(rest)),
            None => Some(PathBuf::from(path)).filter(|path| path.is_absolute()),
        })
        .filter_map(|path| real(&path))
        .collect()
}

/// Whether resolving `path` follows a link that is kept in one of the `writable` folders (real
/// paths), where a command of the chat can point it somewhere else.
fn crosses_writable_link(path: &Path, writable: &[&PathBuf]) -> bool {
    // `at` is always a real path: a plain part is added to one, a link is resolved.
    let mut at = PathBuf::from("/");
    for part in path.components() {
        match part {
            std::path::Component::Normal(name) => {
                let next = at.join(name);
                let is_link = next
                    .symlink_metadata()
                    .is_ok_and(|entry| entry.file_type().is_symlink());
                if !is_link {
                    at = next;
                    continue;
                }
                if writable.iter().any(|folder| at.starts_with(folder)) {
                    return true;
                }
                match real(&next) {
                    Some(target) => at = target,
                    None => return true,
                }
            }
            std::path::Component::ParentDir => {
                at.pop();
            }
            _ => {}
        }
    }
    false
}
