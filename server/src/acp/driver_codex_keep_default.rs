//! Which sandbox Codex itself would run a chat's folder under, for a Keep default chat that
//! Ghostex has to start on one of its own deny profiles.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The profile a Keep default chat starts on when the user's own Codex profile is one they
/// defined themselves: it extends theirs and adds Ghostex's denies.
pub(super) const KEEP_CUSTOM_PROFILE: &str = "ghostex-keep";

/// The sandbox Codex's own config asks for in one folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CodexOwnSandbox {
    ReadOnly,
    Workspace,
    FullAccess,
    /// A profile the user defined under `[permissions]` and named in `default_permissions`.
    Custom(String),
}

/// CDXC:AgentSandbox 2026-11-29 DECISION:
/// User (agent GUI picks, item 2): "Keep default sandbox: match Codex. Read the effective Codex config for the chat's folder (project config included) so Ghostex uses the same sandbox Codex itself would."
/// A Keep default chat that needs Ghostex's secret denies (No project, a gbot chat) cannot leave the sandbox to Codex: the denies live in Ghostex's own permission profiles, and naming one overrides whatever the user configured. Before this it asked `config/read` without a folder and took `ghostex-ws` for everything but `danger-full-access`, so a user or project `sandbox_mode = "read-only"` ran as workspace-write, a folder Codex had never been told to trust (read-only in Codex) ran as workspace-write, and that write access made Codex mark the folder trusted on its own.
/// The rule below is Codex's own (`resolve_permission_config` and `default_builtin_permission_profile_name`, codex-rs 0.172): walk the config layers from lowest to highest, the highest layer naming `sandbox_mode` or `default_permissions` wins, and `default_permissions` wins inside one layer. With neither anywhere, a folder Codex has a trust entry for gets workspace-write and any other folder read-only.
/// Which layers count: every layer `config/read` returns enabled for the chat's folder (system and managed files, the user's `config.toml`, and each `.codex/config.toml` between the folder and its repository root). Codex returns a project layer with a `disabledReason` until the user trusted that project, and those are skipped, so a repository cannot change the sandbox of a folder its user never trusted. The `sessionFlags` layer is skipped too: Native passes none of the user's flags, so it holds only Ghostex's own `-c` profiles. Anything unreadable is read-only, never wider.
/// SEE-ALSO: `spawn_and_init_codex` in driver_codex.rs picks the profile from this and checks it again once the thread is open.
pub(super) fn codex_own_sandbox(config_read: &Value, cwd: &Path) -> CodexOwnSandbox {
    enum Pick {
        Mode(String),
        Profile(String),
    }
    let mut pick: Option<Pick> = None;
    match config_read.get("layers").and_then(Value::as_array) {
        // `config/read` lists layers from highest to lowest.
        Some(layers) => {
            for layer in layers.iter().rev() {
                if layer.pointer("/name/type").and_then(Value::as_str) == Some("sessionFlags")
                    || layer.get("disabledReason").is_some_and(|r| !r.is_null())
                {
                    continue;
                }
                let text = |key: &str| {
                    layer
                        .pointer(&format!("/config/{key}"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                };
                if let Some(mode) = text("sandbox_mode") {
                    pick = Some(Pick::Mode(mode));
                }
                if let Some(profile) = text("default_permissions") {
                    pick = Some(Pick::Profile(profile));
                }
            }
        }
        // No layer list: the merged value already leaves disabled layers out, and the merged
        // `default_permissions` is Ghostex's own flag, so only `sandbox_mode` can be read.
        None => {
            pick = config_read
                .pointer("/config/sandbox_mode")
                .and_then(Value::as_str)
                .map(|mode| Pick::Mode(mode.trim().to_string()));
        }
    }
    match pick {
        Some(Pick::Mode(mode)) => match mode.as_str() {
            "danger-full-access" => CodexOwnSandbox::FullAccess,
            "workspace-write" => CodexOwnSandbox::Workspace,
            _ => CodexOwnSandbox::ReadOnly,
        },
        Some(Pick::Profile(profile)) => match profile.as_str() {
            ":danger-full-access" => CodexOwnSandbox::FullAccess,
            ":workspace" => CodexOwnSandbox::Workspace,
            ":read-only" => CodexOwnSandbox::ReadOnly,
            // An unknown built-in name: Codex would refuse it, so nothing wider than read-only.
            name if name.starts_with(':') => CodexOwnSandbox::ReadOnly,
            _ => CodexOwnSandbox::Custom(profile),
        },
        None => {
            if folder_has_trust_entry(config_read.pointer("/config/projects"), cwd) {
                CodexOwnSandbox::Workspace
            } else {
                CodexOwnSandbox::ReadOnly
            }
        }
    }
}

/// Whether Codex's `[projects]` table has a trust level (trusted or untrusted, Codex treats both
/// the same here) for the folder or its repository root, the two keys Codex looks up.
fn folder_has_trust_entry(projects: Option<&Value>, cwd: &Path) -> bool {
    let Some(projects) = projects.and_then(Value::as_object) else {
        return false;
    };
    let mut keys: Vec<PathBuf> = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        keys.push(real);
    }
    if let Some(root) = repository_root(cwd) {
        if let Ok(real) = root.canonicalize() {
            keys.push(real);
        }
        keys.push(root);
    }
    keys.iter().any(|key| {
        projects
            .get(key.to_string_lossy().as_ref())
            .and_then(|project| project.get("trust_level"))
            .and_then(Value::as_str)
            .is_some_and(|level| matches!(level, "trusted" | "untrusted"))
    })
}

/// The main checkout's root for `cwd`: the nearest folder holding `.git`, and for a linked
/// worktree (whose `.git` is a file) the repository that worktree belongs to.
fn repository_root(cwd: &Path) -> Option<PathBuf> {
    let holder = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    let dot_git = holder.join(".git");
    if dot_git.is_dir() {
        return Some(holder.to_path_buf());
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let git_dir = PathBuf::from(text.lines().next()?.strip_prefix("gitdir:")?.trim());
    let git_dir = if git_dir.is_absolute() {
        git_dir
    } else {
        holder.join(git_dir)
    };
    // `<main>/.git/worktrees/<name>`.
    let common = git_dir.parent()?.parent()?;
    (common.file_name()? == ".git")
        .then(|| common.parent().map(Path::to_path_buf))
        .flatten()
}

/// The `config` a Keep default thread opens with for `sandbox`: the Ghostex profile as tight as
/// the user's own Codex setting. `api` is a gbot API chat, whose two profiles have no full-access
/// twin and cannot extend a profile of the user's, so it never goes wider than its workspace one.
pub(super) fn keep_default_thread_config(
    sandbox: &CodexOwnSandbox,
    api: bool,
    deny_paths: &[String],
) -> (&'static str, Value) {
    let named = |profile: &'static str| (profile, json!({ "default_permissions": profile }));
    match (sandbox, api) {
        (CodexOwnSandbox::ReadOnly | CodexOwnSandbox::Custom(_), true) => named("ghostex-api-ro"),
        (CodexOwnSandbox::Workspace | CodexOwnSandbox::FullAccess, true) => named("ghostex-api-ws"),
        (CodexOwnSandbox::ReadOnly, false) => named("ghostex-ro"),
        (CodexOwnSandbox::Workspace, false) => named("ghostex-ws"),
        (CodexOwnSandbox::FullAccess, false) => named("ghostex-full"),
        (CodexOwnSandbox::Custom(parent), false) => {
            let filesystem: Map<String, Value> = deny_paths
                .iter()
                .map(|path| (path.clone(), json!("deny")))
                .collect();
            (
                KEEP_CUSTOM_PROFILE,
                json!({
                    format!("permissions.{KEEP_CUSTOM_PROFILE}"): {
                        "extends": parent,
                        "filesystem": filesystem,
                    },
                    "default_permissions": KEEP_CUSTOM_PROFILE,
                }),
            )
        }
    }
}
