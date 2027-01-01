//! What a Native Claude chat does with a permission request Claude Code itself flagged.
//!
//! CDXC:NativeApprovals 2026-11-29 DECISION:
//! User, on the page comparing Native chats with another open source agent GUI (pick 4, "Requests Claude itself flags (reads outside the project, dangerous removals)"): "do what [the other agent GUI] does. Autopilot can approve those anyways." That GUI runs Full access as Claude's own bypass mode and treats whatever Claude still sends it there as something bypass refused: a dangerous removal is refused without asking, anything else (an ask rule of the user's, another safety check) is asked; below Full access it asks on everything Claude sends, reads outside the project included. Ghostex keeps Claude in its default mode and decides here, so it reads why Claude asked from the request itself. Supersedes the rule that a read was never asked and that Full permissions approved everything: before this, a Native chat approved `rm -rf ~` at Full permissions and read any file on the computer at every level without a card. The cards are ordinary approval cards, so Autopilot settles them like any other.
//! WHY the request's own fields: Claude Code 2.1.332 was run against a stand-in API in each permission mode and every request written down. Bypass mode still sends its host exactly the requests carrying `classifier_approvable: false` (a safety check a person must pass: `rm -rf ~`, `rm -rf .`, also inside `cd x && …` and `sh -c`) or a matched ask rule (`decision_reason_type: "rule"`, or `matched_ask_rule` when the rule sits inside a compound command). It runs a read or write outside the project (`workingDir`) and a write to `.git/config`, `.claude/settings.json` or `~/.bashrc` (`safetyCheck` with `classifier_approvable: true`) without asking, where accept-edits mode asks on all three.
//! CDXC:Permissions 2026-12-06 DECISION: the Permissions design page replaces this decision's refusal at Full permissions (now Skip permissions): "Skip permissions passes ask rules through and sends delete commands to the supervisor; catastrophic wipes still stay refused outright". While "Check delete commands with the supervisor" is on, a removal Claude flags becomes a card the supervisor checks (acp/delete_check.rs, server/src/server/delete_check.rs); a removal of a whole home, system or project folder by Ghostex's own reading is still refused without a card, and with the check off the refusal below stands. Below Full permissions nothing changes.
//! CDXC:NativeApprovals 2026-11-30 WHY (security review of PR #880): three things the fields alone got wrong at Full permissions. A removal with an ask rule on any command of the same line arrives with the warning and the rule together, so the removal is tested first and refused whatever rule matched. A removal behind `cd` with an ask rule on `rm` arrives with no warning at all, so Ghostex also reads the command itself (acp/claude_removal.rs) and refuses a removal of a whole home, system or project folder. And a bare compound command may hide an ask rule that bypass mode would have asked about, so Ghostex asks Claude which ask rules are in force (`get_settings`) and checks each part of a bare compound against the shell ones itself (acp/claude_ask_rules.rs, since 2026-12-05; before, every bare compound got a card while any shell ask rule was in force); people without ask rules see no change.
//! WHY not Claude's own bypass mode for Full permissions, which would make the set of asked requests exact: bypass can only be entered by a Claude launched with `--allow-dangerously-skip-permissions` (measured: `set_permission_mode` fails otherwise), Claude refuses that as root, an administrator can switch it off, and a chat raised to Full permissions later would need a restart. Each of those falls back to this file's reading of a default-mode request, so that reading has to be safe on its own first; and even in bypass mode the bare compound carries no warning, so the refusal would still need Ghostex's own look at the command. Running Full permissions as bypass stays a separate change.
//! SEE-ALSO: server/src/acp/driver_claude/ (the `can_use_tool` reader, `refresh_claude_ask_rules`), server/src/acp/claude_ask_rules.rs (which ask rule a command's parts match), server/src/acp/claude_removal.rs (Ghostex's own reading of a removal), server/src/acp/claude_add_dirs.rs (the folders Claude does not flag), server/src/acp/approval/evaluate.rs `evaluate_permission` (the levels' own rules), server/src/server/autopilot_answers.rs (Autopilot's answers).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::approval::{resolve_path_with_symlinks, AcpApprovalLevel};
use super::claude_ask_rules::AskRuleCheck;

/// The longest reason text a card's note carries.
const NOTE_REASON_MAX_CHARS: usize = 400;

/// Why Claude asked, read from one `can_use_tool` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClaudeFlag {
    /// Only the permission mode asked: an ordinary command or edit.
    None,
    /// A path outside the project folder and the chat's extra folders.
    OutsideFolders,
    /// A safety check Claude's bypass mode passes by itself and its accept-edits mode asks about:
    /// a write to a sensitive file (`.git/config`, `.claude/settings.json`, a shell profile).
    SensitiveFile,
    /// A safety check Claude takes to a person in every mode, bypass included.
    SafetyCheck,
    /// A removal that safety check called dangerous (`rm -rf ~`, `rm -rf .`).
    DangerousRemoval,
    /// One of the user's own ask rules matches.
    AskRule,
    /// A hook asked, or Claude says only a person may answer.
    PersonOnly,
}

impl ClaudeFlag {
    /// Whether Claude's own bypass mode would still have asked.
    fn survives_bypass(self) -> bool {
        matches!(
            self,
            Self::SafetyCheck | Self::DangerousRemoval | Self::AskRule | Self::PersonOnly
        )
    }
}

/// The fields of a `can_use_tool` request that say why Claude asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ClaudeAsk {
    reason_type: Option<String>,
    /// Claude's own sentence, with control characters removed.
    reason: String,
    classifier_approvable: Option<bool>,
    matched_ask_rule: bool,
    /// The rule `matched_ask_rule` names, when Claude sends it as text.
    matched_rule_text: Option<String>,
    requires_user_interaction: bool,
}

impl ClaudeAsk {
    pub(super) fn from_request(req: &Value) -> Self {
        Self {
            reason_type: req
                .get("decision_reason_type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            reason: plain_text(
                req.get("decision_reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            classifier_approvable: req.get("classifier_approvable").and_then(Value::as_bool),
            matched_ask_rule: req.get("matched_ask_rule").is_some_and(|v| !v.is_null()),
            matched_rule_text: req
                .get("matched_ask_rule")
                .and_then(Value::as_str)
                .map(plain_text)
                .filter(|s| !s.is_empty()),
            requires_user_interaction: req
                .get("requires_user_interaction")
                .and_then(Value::as_bool)
                == Some(true),
        }
    }

    /// `is_shell` is a tool that runs a command (Bash, and PowerShell on Windows).
    pub(super) fn flag(&self, is_shell: bool) -> ClaudeFlag {
        let reason_type = self.reason_type.as_deref().unwrap_or_default();
        let ask_rule = self.matched_ask_rule || reason_type == "rule";
        // The warning text is the only thing that tells a removal from the other safety checks,
        // and all an older Claude Code sends. It is tested before the ask rule: with a rule on
        // any command of the line (`git push origin main; rm -rf ~` and a rule on `git push`),
        // Claude Code 2.1.332 sends the warning and the rule together, and a removal its safety
        // check stops is one whether or not a rule matched too (security review of PR #880).
        if is_shell && self.classifier_approvable != Some(true) && is_removal_warning(&self.reason)
        {
            return ClaudeFlag::DangerousRemoval;
        }
        if self.classifier_approvable == Some(false) {
            return ClaudeFlag::SafetyCheck;
        }
        if ask_rule {
            return ClaudeFlag::AskRule;
        }
        if reason_type == "hook" || self.requires_user_interaction {
            return ClaudeFlag::PersonOnly;
        }
        if self.classifier_approvable == Some(true) {
            return ClaudeFlag::SensitiveFile;
        }
        match reason_type {
            // A safety check that does not say a mode may pass it is one a person passes.
            "safetyCheck" => ClaudeFlag::SafetyCheck,
            "workingDir" => ClaudeFlag::OutsideFolders,
            _ => ClaudeFlag::None,
        }
    }
}

impl ClaudeAsk {
    /// A compound command (`cd x && …`) Claude sent with nothing but its kind: no warning, no
    /// verdict of a safety check, no matched rule. Bypass mode runs most of these by itself, but
    /// sends the same bare request when an ask rule matches one of the commands inside.
    fn is_bare_compound(&self) -> bool {
        self.reason_type.as_deref() == Some("subcommandResults")
            && self.classifier_approvable.is_none()
            && !self.matched_ask_rule
    }
}

/// What Ghostex itself knows about a shell command.
#[derive(Clone, Debug, Default)]
pub(super) struct ShellFacts {
    /// Ghostex's own reading of the command for removals (acp/claude_removal.rs).
    pub(super) removal: super::claude_removal::RemovalScan,
    /// What the Claude ask rules for shell commands in force, as Claude's `get_settings` said,
    /// make of each part of the command (acp/claude_ask_rules.rs); `None` when it did not answer.
    pub(super) ask_rules: Option<AskRuleCheck>,
}

/// Claude Code's warnings for a removal its safety check stops (2.1.332: "Dangerous rm operation
/// on critical path: …", "Dangerous rm operation on working directory or its ancestor: …",
/// "Dangerous rmdir operation on critical path: …", and the two `sh -c` sentences).
fn is_removal_warning(reason: &str) -> bool {
    let lower = reason.trim().to_ascii_lowercase();
    let after = |prefix: &str| {
        lower.strip_prefix(prefix).is_some_and(|rest| {
            !rest.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
        })
    };
    after("dangerous rm")
        || after("dangerous rmdir")
        || lower.contains("dangerous removal")
        || lower == "this shell -c script runs rm and could not be checked"
        || lower == "a permission rule denies a command in this shell -c script"
}

/// One line of plain text: escape sequences and control characters out, runs of spaces folded.
pub(super) fn plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            // CSI (`ESC [ … final`) and OSC (`ESC ] … BEL` or `ESC \`), else the one byte after ESC.
            match chars.next() {
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str) -> String {
    if text.chars().count() <= NOTE_REASON_MAX_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(NOTE_REASON_MAX_CHARS).collect();
    format!("{} …", kept.trim_end())
}

/// What one request gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ClaudeAskDecision {
    /// Allow it once, without a card.
    Approve,
    /// Show the approval card, with this note on it.
    Ask { note: Option<String> },
    /// Deny it without a card, with this message for Claude.
    Refuse { message: String },
}

/// What the chat's level makes of one request.
///
/// `native_bypass` is Claude itself running in bypass mode (Keep default with the user's own
/// `permissions.defaultMode`): whatever it still sends was refused by bypass. `level_approves` is
/// what the level alone says (`evaluate_permission`: an edit inside the project at Auto-edits,
/// everything at Full permissions). `is_read` is a tool that only reads, and `ghostex_file` a read
/// of a file Ghostex itself gave this chat: one the user attached, or one its coordinator handed
/// it with its brief.
pub(super) fn decide(
    level: AcpApprovalLevel,
    native_bypass: bool,
    flag: ClaudeFlag,
    ask: &ClaudeAsk,
    is_read: bool,
    ghostex_file: bool,
    level_approves: bool,
    shell: Option<&ShellFacts>,
) -> ClaudeAskDecision {
    let full_access = level == AcpApprovalLevel::FullAccess;
    let own_removal = shell.and_then(|shell| shell.removal.critical.as_deref());
    if full_access || native_bypass {
        if flag == ClaudeFlag::DangerousRemoval {
            // Skip permissions with its delete check: the supervisor model checks it first
            // (server/src/server/never_stop.rs hands the card over), unless Ghostex's own reading
            // finds a whole home, system or project folder, which stays refused.
            if full_access && own_removal.is_none() && super::delete_check::delete_check_active() {
                return ClaudeAskDecision::Ask {
                    note: Some(format!(
                        "{} Claude's warning: {}",
                        super::delete_check::DELETE_CHECK_NOTE,
                        cut(&plain_text(&ask.reason))
                    )),
                };
            }
            return ClaudeAskDecision::Refuse {
                message: removal_refusal(&ask.reason),
            };
        }
        // Claude's own words are not always there (claude_removal.rs), so Ghostex's reading of
        // the command refuses too.
        if let Some(target) = own_removal {
            return ClaudeAskDecision::Refuse {
                message: own_removal_refusal(target),
            };
        }
    }
    let rule = named_ask_rule(ask, shell);
    if flag.survives_bypass() || native_bypass {
        return ClaudeAskDecision::Ask {
            note: note(flag, ask, full_access || native_bypass, own_removal, rule),
        };
    }
    if full_access {
        // A bare compound command may hide one of the user's ask rules, which Claude's bypass
        // mode would have asked about. Ghostex checks each part against the shell ask rules in
        // force (claude_ask_rules.rs) and asks when one matches or a part cannot be read; when
        // Claude did not say what rules there are, it asks about those that remove files.
        if let Some(shell) = shell.filter(|_| ask.is_bare_compound()) {
            let why = match &shell.ask_rules {
                Some(AskRuleCheck::Matches { rule, part }) => Some(format!(
                    "{}.",
                    ask_rule_words((rule.as_str(), Some(part.as_str())), "it")
                )),
                Some(AskRuleCheck::Unsure { part, why }) => Some(format!(
                    "Ghostex could not tell whether your Claude ask rules match \"{part}\": {why}."
                )),
                Some(AskRuleCheck::NoMatch) => None,
                None if shell.removal.names_removal => Some("it removes files inside a longer command, and Claude did not say whether one of your ask rules matches it.".to_string()),
                None => None,
            };
            if let Some(why) = why {
                return ClaudeAskDecision::Ask {
                    note: Some(format!("{}{why}", super::CLAUDE_FULL_PERMISSIONS_NOTE)),
                };
            }
        }
        return if level_approves {
            ClaudeAskDecision::Approve
        } else {
            ClaudeAskDecision::Ask { note: None }
        };
    }
    // Below Full permissions Claude sends a read only when it flags it, and a sensitive file is
    // asked even where the level approves edits.
    if is_read {
        return if ghostex_file && flag == ClaudeFlag::OutsideFolders {
            ClaudeAskDecision::Approve
        } else {
            ClaudeAskDecision::Ask {
                note: note(flag, ask, false, None, rule),
            }
        };
    }
    if flag == ClaudeFlag::None && level_approves && own_removal.is_none() {
        return ClaudeAskDecision::Approve;
    }
    ClaudeAskDecision::Ask {
        note: note(flag, ask, false, own_removal, rule),
    }
}

/// The ask rule a card names, and the part of the command it matches when Ghostex found it:
/// the rule Claude names first, else the first one Ghostex's own reading matched.
fn named_ask_rule<'a>(
    ask: &'a ClaudeAsk,
    shell: Option<&'a ShellFacts>,
) -> Option<(&'a str, Option<&'a str>)> {
    let found = match shell.and_then(|shell| shell.ask_rules.as_ref()) {
        Some(AskRuleCheck::Matches { rule, part }) => Some((rule.as_str(), part.as_str())),
        _ => None,
    };
    match (ask.matched_rule_text.as_deref(), found) {
        (Some(named), Some((rule, part))) if named == rule => Some((rule, Some(part))),
        (Some(named), _) => Some((named, None)),
        (None, Some((rule, part))) => Some((rule, Some(part))),
        (None, None) => None,
    }
}

/// "your Claude ask rule Bash(git push:*) matches "git push origin main"", or `fallback` for
/// what it matches when the part is not known.
fn ask_rule_words(rule: (&str, Option<&str>), fallback: &str) -> String {
    let (rule, part) = rule;
    let rule = cut(&plain_text(rule));
    match part {
        Some(part) => format!("your Claude ask rule {rule} matches \"{part}\""),
        None => format!("your Claude ask rule {rule} matches {fallback}"),
    }
}

/// The note on a flagged request's card. `own_removal` is the target Ghostex's own reading of
/// the command called dangerous. A removal's note starts with
/// [`super::CLAUDE_FLAGGED_REMOVAL_NOTE`], which is how Autopilot knows the card.
fn note(
    flag: ClaudeFlag,
    ask: &ClaudeAsk,
    full_access: bool,
    own_removal: Option<&str>,
    rule: Option<(&str, Option<&str>)>,
) -> Option<String> {
    let safety = || {
        if ask.reason.is_empty() {
            String::new()
        } else {
            format!(": {}", cut(&ask.reason))
        }
    };
    if flag == ClaudeFlag::DangerousRemoval {
        let detail = safety();
        return Some(if detail.is_empty() {
            super::CLAUDE_FLAGGED_REMOVAL_NOTE.to_string()
        } else {
            format!(
                "{} Claude's own safety check says{detail}",
                super::CLAUDE_FLAGGED_REMOVAL_NOTE
            )
        });
    }
    if let Some(target) = own_removal {
        return Some(format!(
            "{} {} could be a whole home, system or project folder.",
            super::CLAUDE_FLAGGED_REMOVAL_NOTE,
            cut(target)
        ));
    }
    if full_access {
        let why = match flag {
            ClaudeFlag::None => "Claude asks about it in every mode.".to_string(),
            ClaudeFlag::OutsideFolders => super::CLAUDE_FULL_OUTSIDE_FOLDER.to_string(),
            ClaudeFlag::AskRule => match rule {
                Some(rule) => format!("{}.", ask_rule_words(rule, "it")),
                None => "one of your Claude ask rules matches it.".to_string(),
            },
            ClaudeFlag::PersonOnly => "it needs your own answer.".to_string(),
            ClaudeFlag::SensitiveFile | ClaudeFlag::SafetyCheck | ClaudeFlag::DangerousRemoval => {
                let detail = safety();
                if detail.is_empty() {
                    format!("{}.", super::CLAUDE_FULL_SAFETY_CHECK)
                } else {
                    format!("{}{detail}", super::CLAUDE_FULL_SAFETY_CHECK)
                }
            }
        };
        return Some(format!("{}{why}", super::CLAUDE_FULL_PERMISSIONS_NOTE));
    }
    match flag {
        ClaudeFlag::None => None,
        ClaudeFlag::OutsideFolders => Some(super::CLAUDE_OUTSIDE_FOLDER_NOTE.to_string()),
        ClaudeFlag::AskRule => Some(match rule {
            Some(rule) => format!(
                "Claude asked because {}.{}",
                ask_rule_words(rule, "this"),
                super::CLAUDE_OWN_RULE_NOTE_END
            ),
            None => format!(
                "One of your own Claude rules asks before this.{}",
                super::CLAUDE_OWN_RULE_NOTE_END
            ),
        }),
        ClaudeFlag::PersonOnly => {
            Some("Claude asked because this needs your own answer.".to_string())
        }
        ClaudeFlag::SensitiveFile | ClaudeFlag::SafetyCheck | ClaudeFlag::DangerousRemoval => {
            let detail = safety();
            Some(if detail.is_empty() {
                format!("{}.", super::CLAUDE_SAFETY_CHECK_NOTE)
            } else {
                format!("{}{detail}", super::CLAUDE_SAFETY_CHECK_NOTE)
            })
        }
    }
}

/// What Claude is told when Ghostex's own reading of a command stops a removal at Full
/// permissions.
fn own_removal_refusal(target: &str) -> String {
    format!(
        "Ghostex stopped this removal: {} could be a whole home, system or project folder. The user did not reject it: this chat runs with full permissions, so nobody was asked. The command did not run. Do not try the removal another way (in parts, from a script, or with another tool or shell). If you meant one folder inside it, run the removal again with that folder's exact path, without a variable or a wildcard at the top of the path, and it is checked again. Otherwise go on with the rest of the task without the removal, and tell the user what you wanted to delete and why.",
        cut(target)
    )
}

/// What Claude is told when a flagged removal is refused at Full permissions.
fn removal_refusal(reason: &str) -> String {
    let warning = if reason.is_empty() {
        String::new()
    } else {
        format!(" Warning: {}", cut(reason))
    };
    format!(
        "Claude Code's own safety check stopped this removal. The user did not reject it: this chat runs with full permissions, so nobody was asked. The command did not run. Do not try the removal another way (in parts, from a script, or with another tool or shell). If the warning names a safer command, use that one and let the same check judge it. Otherwise go on with the rest of the task without the removal, and tell the user what you wanted to delete and why.{warning}"
    )
}

/// Whether a Glob pattern tries to escape the base directory via an absolute path, home tilde,
/// Windows drive prefix, parent-directory `..` segment, or brace-expanded escape.
pub(super) fn glob_pattern_escapes_base(pat: &str) -> bool {
    if pat != pat.trim()
        || Path::new(pat).is_absolute()
        || pat.starts_with(['/', '\\', '~'])
        || pat.as_bytes().get(1) == Some(&b':')
    {
        return true;
    }
    if pat
        .split(['{', '}', ','])
        .any(|branch| branch.starts_with(['/', '\\', '~']) || Path::new(branch).is_absolute())
    {
        return true;
    }
    pat.split(['/', '\\', '{', '}', ','])
        .any(|seg| seg == ".." || seg.starts_with('~') || seg.as_bytes().get(1) == Some(&b':'))
}

/// True when every file this read names is one of `files` or inside one of `folders`, with
/// symlinks resolved on both sides. A read that names no file is not.
///
/// The folders are Ghostex's own attachment folders, this chat's own saved connector-answers folder
/// (connectors/agent/long_answer.rs), and what this chat's coordinator handed it
/// (coordinators/read_grants.rs): the file its brief came from and that file's folder. Only a
/// read is ever let through this way, and only one Claude flagged for being outside the project.
pub(super) fn read_stays_inside(
    tool_name: &str,
    input: &Value,
    cwd: &Path,
    folders: &[PathBuf],
    files: &[PathBuf],
) -> bool {
    if folders.is_empty() && files.is_empty() {
        return false;
    }
    if tool_name == "Glob" {
        if let Some(pat) = input.get("pattern").and_then(Value::as_str) {
            if !pat.is_empty() && glob_pattern_escapes_base(pat) {
                return false;
            }
        }
    }
    let mut named = 0;
    for key in ["file_path", "path", "notebook_path"] {
        let Some(raw) = input
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if raw != raw.trim() {
            return false;
        }
        named += 1;
        let Some(resolved) = resolve_path_with_symlinks(Path::new(raw), cwd) else {
            return false;
        };
        if !folders.iter().any(|folder| resolved.starts_with(folder)) && !files.contains(&resolved)
        {
            return false;
        }
    }
    named > 0
}

#[cfg(test)]
mod read_stays_inside_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn chat_can_read_only_its_own_connector_answers_folder() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cwd = tmp.path().join("project");
        std::fs::create_dir_all(&cwd).unwrap();

        let paths = crate::paths::get_gxserver_paths(Some(tmp.path().to_path_buf()));
        let body = "x".repeat(30_005);

        let out_a = crate::connectors::save_long_answer_for_test(
            &paths,
            "proj-1",
            "sess-a",
            json!({ "content": [{ "type": "text", "text": body }], "isError": false }),
        );
        let out_b = crate::connectors::save_long_answer_for_test(
            &paths,
            "proj-1",
            "sess-b",
            json!({ "content": [{ "type": "text", "text": body }], "isError": false }),
        );

        let dir_a = crate::connectors::connector_answers_dir_if_present(&paths, "proj-1", "sess-a")
            .expect("dir a");
        let dir_b = crate::connectors::connector_answers_dir_if_present(&paths, "proj-1", "sess-b")
            .expect("dir b");
        let file_a = std::fs::read_dir(&dir_a)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let file_b = std::fs::read_dir(&dir_b)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(out_a["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(&file_a.display().to_string()));
        assert!(out_b["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(&file_b.display().to_string()));

        // Chat A may read and glob its own folder.
        assert!(read_stays_inside(
            "Read",
            &json!({ "file_path": file_a.to_string_lossy() }),
            &cwd,
            std::slice::from_ref(&dir_a),
            &[],
        ));
        assert!(read_stays_inside(
            "Glob",
            &json!({ "path": dir_a.to_string_lossy(), "pattern": "*.txt" }),
            &cwd,
            std::slice::from_ref(&dir_a),
            &[],
        ));

        // Chat B may NOT read Chat A's file, nor traverse out of its own folder with Glob.
        assert!(!read_stays_inside(
            "Read",
            &json!({ "file_path": file_a.to_string_lossy() }),
            &cwd,
            std::slice::from_ref(&dir_b),
            &[],
        ));
        assert!(!read_stays_inside(
            "Glob",
            &json!({ "path": dir_b.to_string_lossy(), "pattern": "../*/*" }),
            &cwd,
            std::slice::from_ref(&dir_b),
            &[],
        ));

        // A symlink inside Chat B's folder pointing at Chat A's file is refused.
        #[cfg(unix)]
        {
            let link = dir_b.join("escape.txt");
            std::os::unix::fs::symlink(&file_a, &link).unwrap();
            assert!(!read_stays_inside(
                "Read",
                &json!({ "file_path": link.to_string_lossy() }),
                &cwd,
                std::slice::from_ref(&dir_b),
                &[],
            ));
        }
    }
}
