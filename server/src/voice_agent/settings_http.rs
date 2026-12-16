//! `/api/setVoiceAgentSettings`: the voice picker and speed buttons of a voice screen on another
//! device (the phone) save the computer's `voiceAgentProvider`, `voiceAgentXaiVoice` / `voiceAgentOpenaiVoice`,
//! `voiceAgentSpeed`, `voiceAgentCallMode`, `voiceAgentWaitForReply`, `voiceAgentLanguage`,
//! `voiceAgentTurnWords` (`call_language.rs`) and the six read-out settings (`readOut`,
//! `read_out.rs`), which only the user's own devices may send (`voice_read_out_refused` in
//! server/security_gates.rs).
//!
//! CDXC:VoiceMode 2026-11-30 WHY:
//! The voice, the speed and the other voice settings are the computer's, shared by every client, so the phone saves them here instead of keeping its own. This endpoint checks the values and hands the patch to the save every API settings write uses (`save_settings_patch` in server/zmx_http.rs): the running desktop app's `updateSettingsPatch` (CDXC:Settings 2026-09-09: settings writes go through the app), or gxserver itself on a computer that never had the app (headless_settings.rs, the user's Q1653). So the phone's Settings › Voice also saves on a computer that runs gxserver only, which matters most for the six read-out settings: this route is the only one in Ghostex that changes them there. Supersedes the 2026-10-20 note, when this route reached the desktop app only and answered 503 without it.

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::call_language;
use super::keys;
use super::provider::Provider;
use crate::domain::read_domain_rpc_params;
use crate::protocol::{rpc_error, rpc_success};
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

const RENDERER_TIMEOUT_MS: u64 = 5_000;

fn bad_request(endpoint_path: String, request_id: String, message: String) -> RoutedResponse {
    routed_json(
        Some(endpoint_path),
        StatusCode::BAD_REQUEST,
        rpc_error("badRequest", message, Some(request_id)),
    )
}

/// `{selectedProvider?, provider?, voice?, speed?}`: `selectedProvider` (`xai` or `openai`) is the
/// provider calls use; `voice` is one of `provider`'s voices (the selected provider
/// when omitted), `speed` one of 1, 1.2, 1.4, 1.6, 1.8, 2, `callMode` `regular` or
/// `pushToTalk` (switches the running calls at once, too), `waitForReply` true or false (read when
/// a call starts, keys.rs), `language` `device` or a supported code, and `turnWordsLanguage` with
/// `turnWords` the words for that language (1 to 8, each 1 to 40 characters once trimmed; none
/// goes back to the defaults), and `readOut` an object with any of `questions` (`whole`,
/// `summarize` or `omit`), `diffs`, `commands`, `code`, `paths` and `longAnswers` (`summarize` or
/// `omit`). Answers the saved values.
pub(crate) async fn handle_set_voice_agent_settings_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let provider = match params.get("provider").and_then(Value::as_str) {
        Some(id) => match Provider::from_id(id) {
            Some(provider) => provider,
            None => {
                return bad_request(
                    endpoint_path,
                    request_id,
                    "provider must be xai or openai.".to_string(),
                )
            }
        },
        None => keys::selected_provider(&state.paths),
    };
    let mut patch = Map::new();
    // Which provider calls use (`voiceAgentProvider`), so a computer without the app can be
    // switched from another device (`providerChoice` in `/api/readVoiceAgent`).
    if let Some(selected) = params.get("selectedProvider") {
        let Some(selected) = selected.as_str().and_then(Provider::from_id) else {
            return bad_request(
                endpoint_path,
                request_id,
                "selectedProvider must be xai or openai.".to_string(),
            );
        };
        patch.insert(keys::PROVIDER_SETTING.to_string(), json!(selected.id()));
    }
    if let Some(voice) = params.get("voice").and_then(Value::as_str) {
        let voice = voice.trim().to_ascii_lowercase();
        if !provider.voices().contains(&voice.as_str()) {
            return bad_request(
                endpoint_path,
                request_id,
                format!("{voice} is not a {} voice.", provider.label()),
            );
        }
        patch.insert(keys::voice_setting(provider).to_string(), json!(voice));
    }
    if let Some(speed) = params.get("speed") {
        let wanted = speed
            .as_f64()
            .or_else(|| speed.as_str().and_then(|text| text.trim().parse().ok()));
        let Some(speed) = wanted.and_then(|wanted| {
            keys::SPEEDS
                .into_iter()
                .find(|speed| (speed - wanted).abs() < 0.01)
        }) else {
            return bad_request(
                endpoint_path,
                request_id,
                "speed must be 1, 1.2, 1.4, 1.6, 1.8 or 2.".to_string(),
            );
        };
        // Stored the way Settings stores it: "1", "1.2", … "2".
        let text = format!("{speed:.1}");
        let text = text.strip_suffix(".0").unwrap_or(&text).to_string();
        patch.insert(keys::SPEED_SETTING.to_string(), json!(text));
    }
    if let Some(mode) = params.get("callMode") {
        let Some(mode) = mode
            .as_str()
            .filter(|mode| matches!(*mode, "regular" | "pushToTalk"))
        else {
            return bad_request(
                endpoint_path,
                request_id,
                "callMode must be regular or pushToTalk.".to_string(),
            );
        };
        patch.insert(keys::CALL_MODE_SETTING.to_string(), json!(mode));
    }
    if let Some(wait) = params.get("waitForReply") {
        let Some(wait) = wait.as_bool() else {
            return bad_request(
                endpoint_path,
                request_id,
                "waitForReply must be true or false.".to_string(),
            );
        };
        patch.insert(keys::WAIT_FOR_REPLY_SETTING.to_string(), json!(wait));
    }
    if let Some(language) = params.get("language") {
        let Some(language) = language.as_str().and_then(|language| {
            (language == call_language::DEVICE)
                .then_some(call_language::DEVICE)
                .or_else(|| call_language::supported(language))
        }) else {
            return bad_request(
                endpoint_path,
                request_id,
                format!(
                    "language must be one of: {}.",
                    call_language::accepted_languages()
                ),
            );
        };
        patch.insert(call_language::LANGUAGE_SETTING.to_string(), json!(language));
    }
    let words_language = params.get("turnWordsLanguage");
    let words = params.get("turnWords");
    if words_language.is_some() || words.is_some() {
        let (Some(words_language), Some(words)) = (words_language, words) else {
            return bad_request(
                endpoint_path,
                request_id,
                "Send turnWordsLanguage and turnWords together.".to_string(),
            );
        };
        let Some(code) = words_language.as_str().and_then(call_language::supported) else {
            return bad_request(
                endpoint_path,
                request_id,
                format!(
                    "turnWordsLanguage must be one of: {}.",
                    call_language::LANGUAGES.join(", ")
                ),
            );
        };
        let checked = match words.as_array() {
            Some(words) if words.is_empty() => Some(None),
            Some(words) => call_language::checked_turn_words(words).map(Some),
            None => None,
        };
        let Some(checked) = checked else {
            return bad_request(
                endpoint_path,
                request_id,
                "turnWords must be 1 to 8 words or phrases, each 1 to 40 characters.".to_string(),
            );
        };
        // The whole object is written, since a patch replaces a setting's value.
        let mut saved = keys::read_settings(&state.paths)
            .get(call_language::TURN_WORDS_SETTING)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match checked {
            Some(words) => {
                saved.insert(code.to_string(), json!(words));
            }
            // No words: the language goes back to its defaults.
            None => {
                saved.remove(code);
            }
        }
        patch.insert(
            call_language::TURN_WORDS_SETTING.to_string(),
            Value::Object(saved),
        );
    }
    if let Some(read_out) = params.get("readOut") {
        match super::read_out::settings_patch(read_out) {
            Ok(read_out) => patch.extend(read_out),
            Err(message) => return bad_request(endpoint_path, request_id, message),
        }
    }
    if patch.is_empty() {
        return bad_request(
            endpoint_path,
            request_id,
            "Send selectedProvider, a voice, a speed, a callMode, waitForReply, language, turnWords or readOut."
                .to_string(),
        );
    }
    let mut payload = Map::new();
    payload.insert("patch".to_string(), Value::Object(patch.clone()));
    payload.insert("source".to_string(), json!("voiceAgent:remote"));
    match crate::server::save_settings_patch(state, payload, RENDERER_TIMEOUT_MS).await {
        Ok(_) => {
            // Every running call follows the new mode at once (`Conversation::set_call_mode`).
            if let Some(mode) = patch.get(keys::CALL_MODE_SETTING).and_then(Value::as_str) {
                let push_to_talk = mode == "pushToTalk";
                for tx in super::registry::senders() {
                    let _ = tx.send(super::conversation::Input::CallMode(push_to_talk));
                }
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({"provider": provider.id(), "saved": Value::Object(patch)}),
                ),
            )
        }
        Err(failure) => routed_json(
            Some(endpoint_path),
            failure.status,
            rpc_error(failure.code, failure.message, Some(request_id)),
        ),
    }
}
