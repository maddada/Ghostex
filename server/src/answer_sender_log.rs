//! Records who submitted a Live page or in-chat question/approval answer and which window or
//! surface it came from.
//!
//! CDXC:SessionChat 2026-12-08 WHY:
//! Autopilot answered eight Live pages in-process in 294 ms without leaving a line in
//! `gxserver.jsonl`, so neither the user nor Arch PM could tell from the server logs who sent
//! them. Routine answers (user clicks on desktop, web, phone, browser, voice agent, CLI, imports,
//! shared/collab pages) write under the existing Chat diagnostic log area
//! (`DiagnosticLogScenario::SessionChatDrafts`, Settings > Diagnostics > Chat). Autopilot
//! submits write unconditionally via `log_record` so automated answers are always traceable.

use axum::http::HeaderMap;
use serde_json::{json, Map, Value};

use crate::{
    logging::{DiagnosticLogScenario, GxserverLogInput, LogLevel},
    security::Principal,
    server::AppState,
};

pub(crate) const HEADER_ANSWER_SENDER: &str = "x-ghostex-answer-sender";
pub(crate) const HEADER_ANSWER_SURFACE: &str = "x-ghostex-answer-surface";

const MAX_KEYS_LOGGED: usize = 40;
const MAX_KEY_CHARS: usize = 120;

/// Who submitted an answer and which window/surface it came from.
#[derive(Clone, Debug)]
pub(crate) struct AnswerOrigin {
    pub sender: String,
    pub surface: String,
    /// Only true for Autopilot submits: persists unconditionally even with diagnostics off.
    pub unconditional: bool,
}

impl AnswerOrigin {
    pub(crate) fn autopilot(surface: &str) -> Self {
        Self {
            sender: "autopilot".to_string(),
            surface: surface.to_string(),
            unconditional: true,
        }
    }

    pub(crate) fn autopilot_supervisor(surface: &str) -> Self {
        Self {
            sender: "autopilot_supervisor".to_string(),
            surface: surface.to_string(),
            unconditional: true,
        }
    }

    pub(crate) fn voice_agent(surface: &str) -> Self {
        Self {
            sender: "voice_agent".to_string(),
            surface: surface.to_string(),
            unconditional: false,
        }
    }

    pub(crate) fn routine(sender: &str, surface: &str) -> Self {
        Self {
            sender: sender.to_string(),
            surface: surface.to_string(),
            unconditional: false,
        }
    }

    pub(crate) fn is_autopilot(&self) -> bool {
        matches!(self.sender.as_str(), "autopilot" | "autopilot_supervisor")
    }

    pub(crate) fn autopilot_label(&self) -> &'static str {
        if self.sender == "autopilot_supervisor" {
            "Autopilot supervisor"
        } else {
            "Autopilot"
        }
    }

    /// Infers origin for an HTTP `POST /visual/<id>/answers` request from optional client headers,
    /// optional JSON `meta` (`{"sender", "surface"}`), or `User-Agent` fallback (keeping 11.2.1+
    /// phones and older browsers working with zero CORS preflight).
    pub(crate) fn from_page_http(headers: &HeaderMap, body_meta: Option<&Value>) -> Self {
        let header_sender = header_token(headers, HEADER_ANSWER_SENDER);
        let header_surface = header_token(headers, HEADER_ANSWER_SURFACE);
        let meta_sender = body_meta
            .and_then(|meta| meta.get("sender"))
            .and_then(Value::as_str)
            .and_then(sanitize_token);
        let meta_surface = body_meta
            .and_then(|meta| meta.get("surface"))
            .and_then(Value::as_str)
            .and_then(sanitize_token);

        let (fallback_sender, fallback_surface) = infer_from_user_agent(headers);
        let sender = header_sender
            .or(meta_sender)
            .unwrap_or_else(|| fallback_sender.to_string());
        let surface = header_surface
            .or(meta_surface)
            .unwrap_or_else(|| fallback_surface.to_string());

        Self {
            sender,
            surface,
            unconditional: false,
        }
    }

    /// Infers origin for an authenticated chat RPC (`/api/answerSessionChatPrompt`,
    /// `/api/sendSessionChatMessage`, `/api/queueSessionChatPrompt`) from the caller's principal
    /// and optional params (`clientId`, `originClientId`, `sendRequestId`).
    pub(crate) fn from_chat_rpc(
        caller: &Principal,
        params: Option<&Map<String, Value>>,
        default_surface: &str,
    ) -> Self {
        let client_id = params
            .and_then(|p| {
                p.get("clientId")
                    .or_else(|| p.get("originClientId"))
                    .and_then(Value::as_str)
            })
            .unwrap_or_default();
        let send_request_id = params
            .and_then(|p| p.get("sendRequestId"))
            .and_then(Value::as_str)
            .unwrap_or_default();

        if send_request_id.starts_with("voice-") {
            return Self::voice_agent("voice_agent");
        }
        let (sender, surface) = match caller {
            Principal::Owner { .. } => {
                if client_id.contains("gpui-web") || client_id.starts_with("web-") {
                    ("web", default_surface)
                } else {
                    ("desktop", default_surface)
                }
            }
            Principal::Device { .. } => ("phone", default_surface),
            Principal::LocalAgent | Principal::Session { .. } => ("cli", "cli"),
            Principal::Peer { .. } => ("remote_peer", default_surface),
            Principal::Guest { .. } => ("collab_guest", "collab_page"),
            Principal::Extension { .. } => ("extension", "extension"),
            Principal::Anonymous => ("unknown", default_surface),
        };
        Self {
            sender: sender.to_string(),
            surface: surface.to_string(),
            unconditional: false,
        }
    }
}

fn header_token(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(sanitize_token)
}

/// Keeps client-supplied sender/surface hints short, lowercase ASCII tokens and rejects any
/// logger-importance marker word so a routine client cannot force unconditional persistence.
fn sanitize_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    const FORBIDDEN: &[&str] = &[
        "error", "fail", "warning", "crash", "abort", "fatal", "panic",
    ];
    if FORBIDDEN.iter().any(|word| trimmed.contains(word)) {
        return None;
    }
    Some(trimmed)
}

fn infer_from_user_agent(headers: &HeaderMap) -> (&'static str, &'static str) {
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ua.contains("cfnetwork")
        || ua.contains("darwin")
        || ua.contains("okhttp")
        || ua.contains("expo")
        || ua.contains("iphone")
        || ua.contains("android")
    {
        ("phone", "phone_page_sheet")
    } else if ua.contains("mozilla/") || ua.contains("chrome/") || ua.contains("safari/") {
        ("browser", "browser_tab")
    } else {
        ("unknown", "http")
    }
}

/// Extracts bounded question key names from an answers JSON object (never answer values).
pub(crate) fn answer_keys_from_value(answers: &Value) -> Vec<String> {
    let Some(map) = answers.as_object() else {
        return Vec::new();
    };
    map.keys()
        .take(MAX_KEYS_LOGGED)
        .map(|key| {
            let mut clipped: String = key.chars().take(MAX_KEY_CHARS).collect();
            if key.chars().count() > MAX_KEY_CHARS {
                clipped.push('…');
            }
            clipped
        })
        .collect()
}

/// Extracts `page="<id>"` from a `<ghostex-page-answers ...>` chat message, if present.
pub(crate) fn page_id_from_answers_envelope(text: &str) -> Option<String> {
    let start = text.find("<ghostex-page-answers")?;
    let head_end = text[start..].find('>')?;
    let head = &text[start..start + head_end];
    let attr = head.find("page=\"")?;
    let rest = &head[attr + 6..];
    let end = rest.find('"')?;
    let id = rest[..end].trim();
    (!id.is_empty() && id.len() <= 64).then(|| id.to_string())
}

/// Writes an `answer.submitted` log entry: unconditionally for Autopilot submits, and under the
/// existing Chat diagnostic log area (`SessionChatDrafts`) for routine submissions.
pub(crate) fn log_answer_submitted(
    state: &AppState,
    origin: &AnswerOrigin,
    kind: &str,
    mut details: Map<String, Value>,
) {
    if origin.sender == "phone" {
        crate::achievements::note(state, "on-the-go");
    }
    details.insert("kind".to_string(), json!(kind));
    details.insert("sender".to_string(), json!(origin.sender));
    details.insert("surface".to_string(), json!(origin.surface));
    let entry = GxserverLogInput {
        level: LogLevel::Info,
        event: "answer.submitted".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(Value::Object(details)),
    };
    if origin.unconditional {
        let _ = state.logger.log_record(entry);
    } else {
        let _ = state
            .logger
            .log_routine(DiagnosticLogScenario::SessionChatDrafts, entry);
    }
}
