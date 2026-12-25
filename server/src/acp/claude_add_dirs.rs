//! The extra folders of a Native Claude chat: `--add-dir` in the agent's own command.
//!
//! CDXC:NativeApprovals 2026-11-29 DECISION:
//! User (agent GUI picks, pick 4): Native Claude matches the other agent GUI "including passing extra folders with --add-dir so reads there don't start asking". A Native chat now asks before a read outside the project (acp/claude_flagged.rs), and it used to drop an `--add-dir` typed into the agent's command (Settings > Agents) with only the "Custom flags ignored" card, so a folder the same command reads freely in Terminal mode would have started asking. Native now passes those folders to Claude as `--add-dir`, the one other flag of the owner's command it honors besides the bypass flag (acp/spec.rs `owner_command_requests_full_access`).
//! WHY only as Claude's own extra folders, not as folders Ghostex's Auto-edits may edit in: Ghostex's own levels keep Claude in its default mode, where an added folder only stops the read cards (and Claude's read-only shell commands such as `cat`) there; an edit there is still asked below Full permissions. On Keep default with Claude in its own accept-edits or auto mode, Claude decides by itself and edits in an added folder without asking, as it does in Terminal-based mode (measured on Claude Code 2.1.332 in the security review of PR #880; the guide says so).
//! WHY only the user's own devices can save it, and never the root or the home folder: the security review found that an agent's session token could save `claude --add-dir /`, which switched the read cards off for every later chat of that agent. Saving a command with `--add-dir` is gated like a bypass flag (`approval::command_widens_agent_reach`), and `resolve` leaves out `/`, the home folder and anything above it.
//! WHY Ghostex's own attachment folders are not passed this way: Claude Code loads skills from every added folder (agent_skills_session.rs), and those folders are shared by every chat, so a file one chat saved there would become a skill in the next. The driver approves a read of an attached file itself (`claude_flagged::read_stays_inside`).
//! SEE-ALSO: server/src/acp/spec.rs (`AcpLaunchProfile::claude_add_dirs`, `ignored_owner_command_tokens`), server/src/acp/host/args.rs (`--add-dir`), server/src/acp/driver_claude/start.rs `spawn_and_init_claude`, server/src/agents/launch_plan.rs, resume_plan.rs and fork.rs (where a launch reads the command).

use std::path::{Path, PathBuf};

use super::spec::{split_leading_env_assignments, tokenize_cli_command};

/// The most extra folders one chat passes on.
const MAX_ADD_DIRS: usize = 16;

/// How many tokens from `tokens[i]` on belong to an `--add-dir` (the flag and the folders after
/// it, up to the next flag, as Claude Code reads it); 0 when `tokens[i]` is not that flag.
pub(crate) fn flag_width<S: AsRef<str>>(tokens: &[S], i: usize) -> usize {
    let Some(tok) = tokens.get(i).map(AsRef::as_ref) else {
        return 0;
    };
    if tok.starts_with("--add-dir=") {
        return 1;
    }
    if tok != "--add-dir" {
        return 0;
    }
    1 + tokens[i + 1..]
        .iter()
        .take_while(|next| !next.as_ref().starts_with('-'))
        .count()
}

fn is_plain_folder_text(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 4096
        && !raw.starts_with('-')
        && !raw.chars().any(char::is_control)
}

/// The folders `--add-dir` names in the owner's saved command for `family`, as typed. Empty for
/// every family but Claude.
pub(crate) fn from_owner_command(family: &str, owner_command: Option<&str>) -> Vec<String> {
    if family != "claude" {
        return Vec::new();
    }
    let Some(raw) = owner_command.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let (_, tokens) = split_leading_env_assignments(tokenize_cli_command(raw));
    let mut folders: Vec<String> = Vec::new();
    let mut i = 1;
    while i < tokens.len() {
        let width = flag_width(&tokens, i);
        if width == 0 {
            i += 1;
            continue;
        }
        let named: Vec<&str> = match tokens[i].strip_prefix("--add-dir=") {
            Some(value) => vec![value],
            None => tokens[i + 1..i + width]
                .iter()
                .map(String::as_str)
                .collect(),
        };
        for folder in named.into_iter().map(str::trim) {
            if is_plain_folder_text(folder)
                && folders.len() < MAX_ADD_DIRS
                && !folders.iter().any(|seen| seen == folder)
            {
                folders.push(folder.to_string());
            }
        }
        i += width;
    }
    folders
}

/// The folders a launch passes to Claude: each of `raw` that is a folder on this computer, as its
/// full path (`~` is the home folder, a relative path starts at the chat's folder). What is not a
/// folder, and the root, the home folder or anything above it, is left out and returned second,
/// for the host's log line.
pub(crate) fn resolve(
    raw: &[String],
    cwd: &Path,
    home: Option<&Path>,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut skipped = Vec::new();
    for text in raw.iter().map(|s| s.trim()) {
        if !is_plain_folder_text(text) {
            continue;
        }
        let expanded = match (text, home) {
            ("~", Some(home)) => home.to_path_buf(),
            (_, Some(home)) if text.starts_with("~/") || text.starts_with("~\\") => {
                home.join(&text[2..])
            }
            _ => PathBuf::from(text),
        };
        let absolute = if expanded.is_absolute() {
            expanded
        } else {
            cwd.join(expanded)
        };
        // Never the whole computer or the whole home folder (or anything above it): with one of
        // those added Claude flags no read at all, and in its own accept-edits mode edits there
        // too. Checked on the resolved folder, so a link to `/` does not pass either.
        let resolved = std::fs::canonicalize(&absolute).unwrap_or_else(|_| absolute.clone());
        let home_resolved =
            home.map(|home| std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf()));
        let too_wide = resolved.parent().is_none()
            || home_resolved
                .as_deref()
                .is_some_and(|home| home.starts_with(&resolved));
        // The path as typed: Claude Code resolves it itself, and a canonical Windows path
        // (`\\?\C:\…`) is not one its launcher takes.
        match std::fs::metadata(&absolute) {
            Ok(meta) if meta.is_dir() && !too_wide => {
                if folders.len() < MAX_ADD_DIRS && !folders.contains(&absolute) {
                    folders.push(absolute);
                }
            }
            _ => skipped.push(text.to_string()),
        }
    }
    (folders, skipped)
}
