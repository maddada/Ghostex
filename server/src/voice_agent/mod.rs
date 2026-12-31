//! The manager voice agent and Grok dictation: a spoken conversation about the user's agent
//! sessions (`/api/voice`, conversation mode) and the chat composer's dictation microphone, whose
//! recordings gxserver keeps and transcribes (`recordings.rs`, `transcribe.rs`,
//! `recordings_http.rs`; the older streaming `/api/voice?mode=dictation` is `dictation.rs`), all
//! sent to xAI or OpenAI with the keys kept on this computer. Client contract: docs/2026-10-20/voice-mode/voice-agent-client-contract.md.

mod announcements;
mod approvals;
mod attention;
pub(crate) mod call_language;
mod chatgpt_signin;
mod clip;
mod computers;
#[cfg(test)]
mod computers_tests;
mod control;
#[cfg(test)]
mod control_tests;
mod conversation;
mod dictation;
mod feature;
#[cfg(test)]
mod feature_tests;
mod focus;
#[cfg(test)]
mod focus_tests;
mod gbot_call;
mod hex_waiting;
mod hey_ghostex;
mod hey_ghostex_about;
mod http;
mod inbox;
mod interrupted;
mod keys;
mod loopback;
mod memory;
mod paragraphs;
mod prompt;
mod provider;
#[cfg(test)]
mod provider_tests;
pub(crate) mod question_forms;
mod read_out;
mod recordings;
mod recordings_http;
mod registry;
mod screen;
mod sessions;
mod settings_http;
mod show;
mod socket;
pub(crate) mod speech;
mod talk;
#[cfg(test)]
mod talk_tests;
mod tool_runs;
mod tools;
mod transcribe;
#[cfg(test)]
mod transcribe_tests;
mod when;

pub(crate) use clip::{handle_voice_agent_clip_http, handle_voice_agent_text_http};
pub(crate) use gbot_call::voice_choices as gbot_voice_choices;
pub(crate) use hey_ghostex::handle_hey_ghostex_http;
pub(crate) use http::{
    handle_forget_voice_agent_memory_http, handle_read_voice_agent_http,
    handle_read_voice_agent_shape_http, handle_set_voice_agent_key_http,
};
pub(crate) use keys::any_key_saved;
pub(crate) use memory::recover_after_restart as recover_voice_agent_memory;
pub(crate) use read_out::request_fields as read_out_request_fields;
pub(crate) use recordings::prune_old_recordings as prune_old_dictations;
pub(crate) use recordings_http::handle_dictation_recordings_http;
pub(crate) use sessions::open_chats;
pub(crate) use settings_http::handle_set_voice_agent_settings_http;
pub(crate) use socket::handle_voice;
pub(crate) use speech::{
    dictate_uses_hex, handle_dictate_http, local_dictation_installed,
    spawn_old_speech_models_delete,
};

/// Whether a voice conversation is currently open on this gxserver.
pub(crate) fn has_active_call() -> bool {
    registry::count() > 0
}

/// The OpenAI API key saved for the voice agent, for Freefall's brain (server/src/freefall/keys.rs),
/// which shares it. `None` when none is saved, or when OpenAI uses the ChatGPT sign-in, which is
/// not an API key the brain's other OpenAI calls take. Blocking.
pub(crate) fn openai_api_key(
    paths: &crate::paths::GxserverPaths,
) -> Result<Option<String>, String> {
    if keys::uses_chatgpt_signin(paths, provider::Provider::OpenAi) {
        return Ok(None);
    }
    keys::read_key(paths, provider::Provider::OpenAi)
}

/// Whether the voice agent has an OpenAI API key Freefall can use (see [`openai_api_key`]),
/// without opening it or asking 1Password.
pub(crate) fn openai_api_key_saved(paths: &crate::paths::GxserverPaths) -> bool {
    !keys::uses_chatgpt_signin(paths, provider::Provider::OpenAi)
        && keys::key_state(paths, provider::Provider::OpenAi) == keys::KeyState::Saved
}

/// Runs one voice tool as a call about all sessions on this computer runs it, with nothing kept
/// from an earlier call: for the end-to-end checks in `server/tests/voice_remote_sessions.rs`.
#[cfg(test)]
pub(crate) async fn run_tool_for_tests(
    state: &std::sync::Arc<crate::server::AppState>,
    name: &str,
    args: serde_json::Value,
) -> serde_json::Value {
    computers::reset_for_tests();
    tools::run(state, &tools::ToolMemory::new(false), name, &args)
        .await
        .output
}

/// A warning whose `error` (kept by the log, unlike a `message` detail) holds a provider's own
/// explanation, such as an HTTP 402 body. Never pass a key, audio or transcript text here.
fn warn_error(
    state: &crate::server::AppState,
    event: &str,
    error: &str,
    details: serde_json::Value,
) {
    log_warn_error(
        &state.logger,
        &state.metadata.server_id,
        event,
        error,
        details,
    );
}

fn log_warn_error(
    logger: &crate::logging::GxserverLogger,
    server_id: &str,
    event: &str,
    error: &str,
    details: serde_json::Value,
) {
    let _ = logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: event.to_string(),
        server_id: Some(server_id.to_string()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: Some(details),
    });
}

/// A warning in gxserver's log (warnings are written whatever the diagnostic switches say). Never
/// pass a key, audio or transcript text here.
/// An `info` line (shown while the voice area's diagnostic logs are on).
fn info(state: &crate::server::AppState, event: &str, details: serde_json::Value) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Info,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

fn warn(state: &crate::server::AppState, event: &str, details: serde_json::Value) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

/// Logs an `error` event a Realtime provider sent (a rejected `session.update`, a refused voice, a
/// failed reply) as `event`, with the provider, the event type, code and parameter in the details and
/// the provider's sentence in `error`, so `ghostex logs --grep voice` shows why a call failed. The
/// sentence goes in `error` because the log hides a `message` detail. Returns what the event said.
fn warn_provider_error(
    state: &crate::server::AppState,
    event: &str,
    provider: provider::Provider,
    provider_event: &serde_json::Value,
) -> provider::ProviderError {
    let report = provider.describe_error(provider_event);
    log_warn_error(
        &state.logger,
        &state.metadata.server_id,
        event,
        &report.message,
        report.details.clone(),
    );
    report
}
