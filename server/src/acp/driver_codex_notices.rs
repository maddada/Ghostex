//! Codex chat notices for read-only starts, hooks, Auto-review denials and replies from another model.

use serde_json::{json, Value};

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
                "Codex could not report its sandbox settings, so this chat can read files but not change them. Pick a level under Mode in the model list to change that.",
                error,
            ),
            Self::ProfileNotUsed(why) => (
                "Ghostex could not use your Codex permission profile for this chat, so it can read files but not change them. Pick a level under Mode in the model list to change that.",
                why,
            ),
        }
    }
}

struct Reroute {
    to: String,
    safety_check: bool,
}

/// The model as a sentence names it. The model menu shows OpenAI's models as "5.4", which says nothing in "This reply came from 5.4."
fn model_name(id: &str) -> String {
    let name = ghostex_gx_chat_core::transcript::noise::shown_model_name(id);
    if name.starts_with(|first: char| first.is_ascii_digit()) {
        format!("GPT-{name}")
    } else {
        name
    }
}

/// CDXC:SessionChat 2026-11-29 DECISION: Show hook stops and Auto-review denials in chat.
/// MCP startup failures moved to Settings (connectors/codex_mcp.rs).
#[derive(Default)]
pub(super) struct CodexNotices {
    hook_stop: Option<(String, String)>,
    hook_warnings: Vec<(String, String)>,
    denials: Vec<(String, String)>,
    denials_at: Option<String>,
    /// The model that writes the reply instead of the chat's own, and when Codex said so.
    ///
    /// CDXC:SessionChat 2026-12-24 DECISION:
    /// User (Q2705, T3 Code comparison page, "The same note for Codex"): when Codex sends a reply to another model because a safety check flagged the message, the chat says so. Codex tells it only in `model/rerouted`, which its saved chat leaves out, so the card stands until the next reply starts or the user closes it.
    rerouted: Option<(Reroute, String)>,
    /// Why the chat started read-only, and when (`set_read_only_start`).
    read_only_start: Option<(ReadOnlyStart, String)>,
    /// Since when the chat can't go on, because Codex does not stop its last reply.
    not_stopped: Option<String>,
    /// The notices the person closed, by the time each was first seen (`close`).
    closed: Vec<String>,
}

impl CodexNotices {
    /// Whether `method` is one of the notifications kept here.
    pub(super) fn handles(method: &str) -> bool {
        matches!(
            method,
            "hook/completed" | "item/autoApprovalReview/completed" | "model/rerouted"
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
                self.hook_stop.as_ref().map(|(_, at)| at.as_str()),
                self.denials_at.as_deref(),
                self.rerouted.as_ref().map(|(_, at)| at.as_str()),
                self.read_only_start.as_ref().map(|(_, at)| at.as_str()),
                self.not_stopped.as_deref(),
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
        // Five fixed notices, hook warnings and closed times can be taken, so one step more finds a free one.
        for _ in 0..=(5 + MAX_HOOK_WARNINGS + MAX_CLOSED) {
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
            "model/rerouted" => {
                let Some(to) = text("/toModel").filter(|to| Some(*to) != text("/fromModel")) else {
                    return false;
                };
                self.rerouted = None;
                self.rerouted = Some((
                    Reroute {
                        to: model_name(to),
                        safety_check: text("/reason") == Some("highRiskCyberActivity"),
                    },
                    self.own_time(now),
                ));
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

    /// The chat's last reply still runs in the shared Codex, so the chat could not go on at `now`
    /// (`codex_share::NOT_STOPPED`); `None` once it tries again.
    pub(super) fn set_not_stopped(&mut self, now: Option<&str>) {
        self.not_stopped = None;
        self.not_stopped = now.map(|now| self.own_time(now));
    }

    /// A new reply starts: the last one's hook reason and denials are no longer about it.
    pub(super) fn start_turn(&mut self) {
        self.hook_stop = None;
        self.hook_warnings.clear();
        self.denials.clear();
        self.denials_at = None;
        self.rerouted = None;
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
        if let Some(at) = &self.not_stopped {
            notices.push(json!({
                "severity": "warning",
                "title": "Codex did not stop",
                "detail": super::codex_share::NOT_STOPPED,
                "detectedAt": at,
            }));
        }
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
        if let Some((reroute, at)) = self.rerouted.as_ref() {
            let to = &reroute.to;
            notices.push(json!({
                "severity": "info",
                "title": "Codex used another model",
                "detail": if reroute.safety_check {
                    format!("This reply came from {to}, because a safety check flagged your message.")
                } else {
                    format!("This reply came from {to}.")
                },
                "detectedAt": at,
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
