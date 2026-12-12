//! What Codex's app-server reports beside a reply and a Native chat used to drop: MCP servers that
//! failed to start, hook warnings and stops, and why Auto-review denied a command.

use serde_json::{json, Value};
use std::collections::BTreeMap;

/// How many Auto-review denials one reply keeps for its notice.
const MAX_DENIALS: usize = 5;
const MAX_HOOK_WARNINGS: usize = 5;
/// A reason longer than this, or of several lines, goes behind the card's Details.
const MAX_INLINE_REASON: usize = 220;
/// How many closed notices one host remembers.
const MAX_CLOSED: usize = 32;

/// Why a Keep default chat started read-only instead of on the level Codex's config asks for.
pub(super) enum ReadOnlyStart {
    /// Codex could not report its sandbox settings; holds Codex's error.
    Unreadable(String),
    /// A permission profile of the user's own could not be used; holds the reason.
    ProfileNotUsed(String),
}

impl ReadOnlyStart {
    /// The card's sentences and the text behind its Details.
    ///
    /// CDXC:AgentSandbox 2026-11-30 DECISION:
    /// User (W58 Q269, on the card for a chat that starts read-only because Ghostex could not use the user's own Codex permission profile): "Use the new wording". That card used the sentence written for a failed read, "Codex could not report its sandbox settings", which is not what happened there. The failed read keeps its own sentence.
    fn card_text(&self) -> (&'static str, &str) {
        match self {
            Self::Unreadable(error) => (
                "Codex could not report its sandbox settings, so this chat can read files but not change them. Pick a level on the Mode button to change that.",
                error,
            ),
            Self::ProfileNotUsed(why) => (
                "Ghostex could not use your Codex permission profile for this chat, so it can read files but not change them. Pick a level on the Mode button to change that.",
                why,
            ),
        }
    }
}

struct McpFailure {
    error: String,
    needs_sign_in: bool,
}

/// CDXC:SessionChat 2026-11-29 DECISION:
/// User (agent GUI picks, item 3): "Notices we drop: show MCP servers that failed to start, a hook's stop reason, and why Auto-review denied a command, as notices in the chat (reuse the existing notice look, no new UI)."
/// Codex sends all three as notifications no rollout records (`mcpServer/startupStatus/updated`, `hook/completed`, `item/autoApprovalReview/completed`), so a Native chat showed a reply that stopped short, a command that never ran or a missing tool with no reason. The host keeps them and its state lists them as `notices`; gxserver draws the first as the chat's notice card (`acp_terminal_notice`), under the kind `agentNote`, which no recovery or queue rule reads (an `agentError` would make account recovery retry the reply).
/// A hook's reason and the denials belong to one reply and go when the next one starts. A failed MCP server stays listed until Codex reports it ready or the app-server starts again; the card keeps the time of the first failure, so dismissing it holds.
#[derive(Default)]
pub(super) struct CodexNotices {
    mcp_failed: BTreeMap<String, McpFailure>,
    mcp_failed_at: Option<String>,
    hook_stop: Option<(String, String)>,
    hook_warnings: Vec<(String, String)>,
    denials: Vec<(String, String)>,
    denials_at: Option<String>,
    /// Why the chat started read-only, and when (`set_read_only_start`).
    read_only_start: Option<(ReadOnlyStart, String)>,
    /// The notices the person closed, by the time each was first seen (`close`).
    closed: Vec<String>,
}

impl CodexNotices {
    /// Whether `method` is one of the three notifications kept here.
    pub(super) fn handles(method: &str) -> bool {
        matches!(
            method,
            "mcpServer/startupStatus/updated"
                | "hook/completed"
                | "item/autoApprovalReview/completed"
        )
    }

    /// `now`, or the first millisecond after it that no notice was first seen at, listed or
    /// closed. A notice is told apart by its time (the chat closes one by it, and so does
    /// `close`), and two can arise in the same millisecond: a failed config read and the MCP
    /// failure right behind it did, and closing the first then closed both. The step is taken on
    /// the time itself, so one that ends in `.999` moves into the next second.
    fn own_time(&self, now: &str) -> String {
        let taken = |time: &str| {
            [
                self.mcp_failed_at.as_deref(),
                self.hook_stop.as_ref().map(|(_, at)| at.as_str()),
                self.denials_at.as_deref(),
                self.read_only_start.as_ref().map(|(_, at)| at.as_str()),
            ]
            .contains(&Some(time))
                || self.hook_warnings.iter().any(|(_, at)| at == time)
                || self.closed.iter().any(|closed| closed == time)
        };
        if !taken(now) {
            return now.to_string();
        }
        let Ok(mut at) = chrono::DateTime::parse_from_rfc3339(now) else {
            return now.to_string();
        };
        // Four fixed notices, hook warnings and closed times can be taken, so one step more finds a free one.
        for _ in 0..=(4 + MAX_HOOK_WARNINGS + MAX_CLOSED) {
            at += chrono::Duration::milliseconds(1);
            let time = at
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            if !taken(&time) {
                return time;
            }
        }
        now.to_string()
    }

    /// Takes one notification; `true` when the listed notices changed.
    pub(super) fn on_notification(&mut self, method: &str, params: &Value, now: &str) -> bool {
        let text = |pointer: &str| {
            params
                .pointer(pointer)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        match method {
            "mcpServer/startupStatus/updated" => {
                let Some(name) = text("/name") else {
                    return false;
                };
                match text("/status") {
                    Some("failed") => {
                        let another = self
                            .mcp_failed
                            .insert(
                                name.to_string(),
                                McpFailure {
                                    error: text("/error")
                                        .unwrap_or("It gave no reason.")
                                        .to_string(),
                                    needs_sign_in: text("/failureReason")
                                        == Some("reauthenticationRequired"),
                                },
                            )
                            .is_none();
                        // Another server failing makes it a new card, also when the person
                        // closed the one that named fewer.
                        if another || self.mcp_failed_at.is_none() {
                            self.mcp_failed_at = None;
                            self.mcp_failed_at = Some(self.own_time(now));
                        }
                        true
                    }
                    Some("ready") => {
                        let had = self.mcp_failed.remove(name).is_some();
                        if self.mcp_failed.is_empty() {
                            self.mcp_failed_at = None;
                        }
                        had
                    }
                    _ => false,
                }
            }
            "hook/completed" => {
                let Some(entries) = params.pointer("/run/entries").and_then(Value::as_array) else {
                    return false;
                };
                let lines = |kind: &str| {
                    entries
                        .iter()
                        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some(kind))
                        .filter_map(|entry| entry.get("text").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let mut changed = false;
                if text("/run/status") == Some("stopped") {
                    let reason = lines("stop");
                    if !reason.is_empty() {
                        self.hook_stop = Some((reason, self.own_time(now)));
                        changed = true;
                    }
                }
                if text("/turnId").is_some() {
                    let warning = lines("warning");
                    if !warning.is_empty() {
                        // A hook may fire more than once with the same handler id.
                        let at = self.own_time(now);
                        if self.hook_warnings.len() == MAX_HOOK_WARNINGS {
                            self.hook_warnings.remove(0);
                        }
                        let details =
                            crate::session_chat_send_failure::displayable_reason(&warning);
                        self.hook_warnings.push((details, at));
                        changed = true;
                    }
                }
                changed
            }
            "item/autoApprovalReview/completed" => {
                if text("/review/status") != Some("denied") {
                    return false;
                }
                let Some(rationale) = text("/review/rationale") else {
                    return false;
                };
                let what = match text("/action/type") {
                    Some("command") => text("/action/command").unwrap_or_default().to_string(),
                    Some("execve") => params
                        .pointer("/action/argv")
                        .and_then(Value::as_array)
                        .map(|argv| {
                            argv.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default(),
                    Some("applyPatch") => params
                        .pointer("/action/files")
                        .and_then(Value::as_array)
                        .map(|files| {
                            files
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                if self.denials.len() == MAX_DENIALS {
                    self.denials.remove(0);
                }
                self.denials.push((what, rationale.to_string()));
                self.denials_at = None;
                self.denials_at = Some(self.own_time(now));
                true
            }
            _ => false,
        }
    }

    /// Why a Keep default chat started read-only (`Some`), or `None` once it starts on the level
    /// Codex's config asks for or a level was picked.
    ///
    /// CDXC:AgentSandbox 2026-11-30 WHY:
    /// Security review of PR #877: a failed read starts the chat on the read-only profile, which is the safe side, but the only sign was a line in the host's terminal: the person saw a chat that could not write, with no reason. The card says what happened and where to change it (the Mode button). It keeps the time of the first start with the same cause, so dismissing it holds through restarts; the host sets it once per start, after both causes are known.
    pub(super) fn set_read_only_start(&mut self, cause: Option<ReadOnlyStart>, now: &str) {
        // CDXC:AgentSandbox 2026-11-30 WHY:
        // Security review of PR #890, finding 3: Codex's error for a config it cannot parse goes on to quote the line of the file, which can hold a token, and the text went into the chat's state and to every client of the chat. Only its first line is kept, cut to the length a card's own sentence may have.
        let first_line = |text: String| {
            let first = text.lines().next().unwrap_or_default().trim();
            match first.char_indices().nth(MAX_INLINE_REASON) {
                Some((cut, _)) => format!("{}...", &first[..cut]),
                None => first.to_string(),
            }
        };
        let cause = cause.map(|cause| match cause {
            ReadOnlyStart::Unreadable(error) => ReadOnlyStart::Unreadable(first_line(error)),
            ReadOnlyStart::ProfileNotUsed(why) => ReadOnlyStart::ProfileNotUsed(first_line(why)),
        });
        self.read_only_start = match (cause, self.read_only_start.take()) {
            (Some(cause), Some((before, since)))
                if std::mem::discriminant(&cause) == std::mem::discriminant(&before) =>
            {
                Some((cause, since))
            }
            (Some(cause), _) => Some((cause, self.own_time(now))),
            (None, _) => None,
        };
    }

    /// A new reply starts: the last one's hook reason and denials are no longer about it.
    pub(super) fn start_turn(&mut self) {
        self.hook_stop = None;
        self.hook_warnings.clear();
        self.denials.clear();
        self.denials_at = None;
    }

    /// The app-server started again and reports its MCP servers afresh.
    pub(super) fn restart(&mut self) {
        self.mcp_failed.clear();
        self.mcp_failed_at = None;
    }

    /// The person closed the notice first seen at `detected_at`.
    ///
    /// CDXC:SessionChat 2026-11-30 WHY:
    /// Security review of PR #890, finding 4: gxserver draws the first notice of the list, and a chat's own Dismiss was kept in that client only, so a notice that stays for the whole chat ("Chat started read-only") hid the one behind it ("MCP server did not start") for good, also after it was closed. The chat now tells gxserver when one of these cards is closed (`dismissAgentNote`, taken only from one of the person's own devices), the host stops listing it, and the next one shows. A host started again lists it once more: nothing here is saved.
    pub(super) fn close(&mut self, detected_at: &str) {
        let listed = self
            .all_notices()
            .iter()
            .any(|notice| notice.get("detectedAt").and_then(Value::as_str) == Some(detected_at));
        if !listed || self.closed.iter().any(|closed| closed == detected_at) {
            return;
        }
        if self.closed.len() == MAX_CLOSED {
            self.closed.remove(0);
        }
        self.closed.push(detected_at.to_string());
    }

    /// The notices for the host's state, the one to show first, without those the person closed.
    pub(super) fn to_json(&self) -> Value {
        Value::Array(self.open_notices())
    }

    fn open_notices(&self) -> Vec<Value> {
        let mut notices = self.all_notices();
        notices.retain(|notice| {
            notice
                .get("detectedAt")
                .and_then(Value::as_str)
                .is_none_or(|at| !self.closed.iter().any(|closed| closed == at))
        });
        notices
    }

    fn all_notices(&self) -> Vec<Value> {
        let mut notices: Vec<Value> = Vec::new();
        if let Some((_, rationale)) = self.denials.last() {
            let count = self.denials.len();
            let title = if count == 1 {
                "Auto-review denied a command".to_string()
            } else {
                format!("Auto-review denied {count} commands")
            };
            let inline = (count == 1).then(|| inline_reason(rationale)).flatten();
            let detail = match (count, inline) {
                (1, Some(reason)) => format!("It was not run. Codex's reviewer said: {reason}"),
                (1, None) => {
                    "It was not run. What Codex's reviewer said is under Details.".to_string()
                }
                _ => "They were not run. What Codex's reviewer said is under Details.".to_string(),
            };
            let details = self
                .denials
                .iter()
                .map(|(what, why)| {
                    if what.is_empty() {
                        why.clone()
                    } else {
                        format!("{what}\n{why}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            notices.push(json!({
                "severity": "warning",
                "title": title,
                "detail": detail,
                "details": details,
                "detectedAt": self.denials_at,
            }));
        }
        if let Some((reason, at)) = self.hook_stop.as_ref() {
            let detail = match inline_reason(reason) {
                Some(reason) => format!("One of your Codex hooks ended this reply: {reason}"),
                None => "One of your Codex hooks ended this reply. Its reason is under Details."
                    .to_string(),
            };
            notices.push(json!({
                "severity": "info",
                "title": "A hook stopped Codex",
                "detail": detail,
                "details": reason,
                "detectedAt": at,
            }));
        }
        for (warning, at) in &self.hook_warnings {
            notices.push(json!({
                "severity": "warning",
                "title": "Codex hook raised a warning",
                "detail": "Open Details to read the warning.",
                "details": warning,
                "detectedAt": at,
            }));
        }
        if let Some((cause, at)) = self.read_only_start.as_ref() {
            let (detail, details) = cause.card_text();
            notices.push(json!({
                "severity": "warning",
                "title": "Chat started read-only",
                "detail": detail,
                "details": details,
                "detectedAt": at,
            }));
        }
        if !self.mcp_failed.is_empty() {
            let names: Vec<&str> = self.mcp_failed.keys().map(String::as_str).collect();
            let title = if names.len() == 1 {
                "MCP server did not start".to_string()
            } else {
                format!("{} MCP servers did not start", names.len())
            };
            let sign_in: Vec<&str> = self
                .mcp_failed
                .iter()
                .filter(|(_, failure)| failure.needs_sign_in)
                .map(|(name, _)| name.as_str())
                .collect();
            let fix = match sign_in.first() {
                Some(name) => format!("Sign in to it again with `codex mcp login {name}`."),
                None => "Check its setup in your Codex config.".to_string(),
            };
            let detail = format!(
                "Codex could not start {}, so {} tools are missing in this chat. {fix}",
                join_names(&names),
                if names.len() == 1 { "its" } else { "their" },
            );
            let details = self
                .mcp_failed
                .iter()
                .map(|(name, failure)| format!("{name}: {}", failure.error))
                .collect::<Vec<_>>()
                .join("\n");
            notices.push(json!({
                "severity": "warning",
                "title": title,
                "detail": detail,
                "details": details,
                "detectedAt": self.mcp_failed_at,
            }));
        }
        notices
    }
}

/// A reason short enough to sit in the card's own sentence, with its closing full stop.
fn inline_reason(reason: &str) -> Option<String> {
    let reason = reason.trim();
    if reason.is_empty() || reason.contains('\n') || reason.chars().count() > MAX_INLINE_REASON {
        return None;
    }
    Some(if reason.ends_with(['.', '!', '?']) {
        reason.to_string()
    } else {
        format!("{reason}.")
    })
}

/// "a", "a and b", "a, b and c".
fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
