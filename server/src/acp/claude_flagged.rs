//! What a Native Claude chat does with a permission request Claude Code itself flagged.
//!
//! CDXC:NativeApprovals 2026-11-29 DECISION:
//! User, on the page comparing Native chats with another open source agent GUI (pick 4, "Requests Claude itself flags (reads outside the project, dangerous removals)"): "do what [the other agent GUI] does. Autopilot can approve those anyways." That GUI runs Full access as Claude's own bypass mode and treats whatever Claude still sends it there as something bypass refused: a dangerous removal is refused without asking, anything else (an ask rule of the user's, another safety check) is asked; below Full access it asks on everything Claude sends, reads outside the project included. Ghostex keeps Claude in its default mode and decides here, so it reads why Claude asked from the request itself. Supersedes the rule that a read was never asked and that Full permissions approved everything: before this, a Native chat approved `rm -rf ~` at Full permissions and read any file on the computer at every level without a card. The cards are ordinary approval cards, so Autopilot settles them like any other.
//! WHY the request's own fields: Claude Code 2.1.332 was run against a stand-in API in each permission mode and every request written down. Bypass mode still sends its host exactly the requests carrying `classifier_approvable: false` (a safety check a person must pass: `rm -rf ~`, `rm -rf .`, also inside `cd x && …` and `sh -c`) or a matched ask rule (`decision_reason_type: "rule"`, or `matched_ask_rule` when the rule sits inside a compound command). It runs a read or write outside the project (`workingDir`) and a write to `.git/config`, `.claude/settings.json` or `~/.bashrc` (`safetyCheck` with `classifier_approvable: true`) without asking, where accept-edits mode asks on all three.
//! SEE-ALSO: server/src/acp/driver_claude.rs (the `can_use_tool` reader), server/src/acp/claude_add_dirs.rs (the folders Claude does not flag), server/src/acp/approval.rs `evaluate_permission` (the levels' own rules), server/src/server/autopilot_answers.rs (Autopilot's answers).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::approval::{resolve_path_with_symlinks, AcpApprovalLevel};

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
            requires_user_interaction: req
                .get("requires_user_interaction")
                .and_then(Value::as_bool)
                == Some(true),
        }
    }

    pub(super) fn flag(&self, tool_name: &str) -> ClaudeFlag {
        let reason_type = self.reason_type.as_deref().unwrap_or_default();
        let ask_rule = self.matched_ask_rule || reason_type == "rule";
        // The warning text is the only thing that tells a removal from the other safety checks,
        // and all an older Claude Code sends.
        if !ask_rule
            && tool_name == "Bash"
            && self.classifier_approvable != Some(true)
            && is_removal_warning(&self.reason)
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
fn plain_text(raw: &str) -> String {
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
) -> ClaudeAskDecision {
    let full_access = level == AcpApprovalLevel::FullAccess;
    if flag == ClaudeFlag::DangerousRemoval && (full_access || native_bypass) {
        return ClaudeAskDecision::Refuse {
            message: removal_refusal(&ask.reason),
        };
    }
    if flag.survives_bypass() || native_bypass {
        return ClaudeAskDecision::Ask {
            note: note(flag, ask, full_access || native_bypass),
        };
    }
    if full_access {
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
                note: note(flag, ask, false),
            }
        };
    }
    if flag == ClaudeFlag::None && level_approves {
        return ClaudeAskDecision::Approve;
    }
    ClaudeAskDecision::Ask {
        note: note(flag, ask, false),
    }
}

/// The note on a flagged request's card.
fn note(flag: ClaudeFlag, ask: &ClaudeAsk, full_access: bool) -> Option<String> {
    let safety = || {
        if ask.reason.is_empty() {
            String::new()
        } else {
            format!(": {}", cut(&ask.reason))
        }
    };
    if full_access {
        let why = match flag {
            ClaudeFlag::None => "Claude asks about it in every mode.".to_string(),
            ClaudeFlag::OutsideFolders => "it is outside the project folder.".to_string(),
            ClaudeFlag::AskRule => "one of your Claude ask rules matches it.".to_string(),
            ClaudeFlag::PersonOnly => "it needs your own answer.".to_string(),
            ClaudeFlag::SensitiveFile | ClaudeFlag::SafetyCheck | ClaudeFlag::DangerousRemoval => {
                let detail = safety();
                if detail.is_empty() {
                    "Claude's own safety check flagged it.".to_string()
                } else {
                    format!("Claude's own safety check flagged it{detail}")
                }
            }
        };
        return Some(format!(
            "Full permissions didn't approve this automatically because {why}"
        ));
    }
    match flag {
        ClaudeFlag::None => None,
        ClaudeFlag::OutsideFolders => {
            Some("Claude asked because this is outside the project folder.".to_string())
        }
        ClaudeFlag::AskRule => {
            Some("Claude asked because one of your Claude ask rules matches this.".to_string())
        }
        ClaudeFlag::PersonOnly => {
            Some("Claude asked because this needs your own answer.".to_string())
        }
        ClaudeFlag::SensitiveFile | ClaudeFlag::SafetyCheck | ClaudeFlag::DangerousRemoval => {
            let detail = safety();
            Some(if detail.is_empty() {
                "Claude's own safety check flagged this.".to_string()
            } else {
                format!("Claude's own safety check flagged this{detail}")
            })
        }
    }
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

/// True when every file this read names is one of `files` or inside one of `folders`, with
/// symlinks resolved on both sides. A read that names no file is not.
///
/// The folders are Ghostex's own attachment folders, and what this chat's coordinator handed it
/// (coordinators/read_grants.rs): the file its brief came from and that file's folder. Only a
/// read is ever let through this way, and only one Claude flagged for being outside the project.
pub(super) fn read_stays_inside(
    input: &Value,
    cwd: &Path,
    folders: &[PathBuf],
    files: &[PathBuf],
) -> bool {
    if folders.is_empty() && files.is_empty() {
        return false;
    }
    let mut named = 0;
    for key in ["file_path", "path", "notebook_path"] {
        let Some(raw) = input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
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
