//! Dictate's recordings API (`recordings.rs` keeps them, `transcribe.rs` transcribes them):
//!
//! - `/api/saveDictationRecording` `{id, offset, chunk (base64), done?, createdAt, durationMs,
//!   client, dismissed?, language?, transcribe?}`: one piece of a recording's WAV (pieces under
//!   1 MiB, so the ordinary body limit holds); answers `{received, partialText?, partialMs?}` and, after `done`,
//!   `{dictation}`. `partialText` is what Hex heard so far while the client still records
//!   (`speech/hex_live.rs`). `transcribe` with the last piece starts the transcription at once: the
//!   client's `/api/transcribeDictation` then waits for that one.
//! - `/api/transcribeDictation` `{id}` or `{latest: true}`: transcribes it (Transcribe again,
//!   Recover, Transcribe previous) and answers `{dictation}` with its text or why it failed.
//! - `/api/dismissDictation` `{id}`: the reader cancelled; the recording is kept as dismissed.
//! - `/api/listDictations` `{query?, id?, limit?}`: the recordings, newest first (only `id`'s when
//!   given), and `latestUntranscribed` (what Transcribe previous takes). `audioKept` says the audio
//!   file is there, `waitingForHex` that it is transcribed by itself once Hex is ready.
//! - `/api/readDictationAudio` `{id}`: the audio as base64, for a client on another device.
//! - `/api/deleteDictation` `{id}`.
//! - `/api/noteDictationRequest` `{id, request?: {text, note, pictures: [{number, path}]}, sentTo?}`:
//!   what Hey Ghostex made of a recording and which chat got it. Only from this computer: the
//!   pictures are files of its own.

use axum::http::StatusCode;
use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::recordings::{self, Finished, Piece, Saved, Status};
use super::speech::settings::Engine;
use super::speech::{dictate, hex, hex_live};
use super::transcribe;
use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

/// Base64 of a piece may not exceed the 1 MiB JSON limit.
const MAX_PIECE_BYTES: usize = 640 * 1024;
const MAX_REQUEST_BYTES: usize = 64 * 1024;

fn failure(code: &'static str, message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code,
        message: message.into(),
    }
}

fn respond(
    endpoint_path: String,
    request_id: String,
    result: Result<Value, DomainStateError>,
) -> RoutedResponse {
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn id_param(params: &Map<String, Value>) -> Result<String, DomainStateError> {
    params
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| recordings::valid_id(id))
        .map(str::to_string)
        .ok_or_else(|| failure("invalidParams", "id must name a recording."))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, DomainStateError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| failure("internalError", error.to_string()))?
        .map_err(|message| failure("internalError", message))
}

/// Every recordings route (the paths listed above).
pub(crate) async fn handle_dictation_recordings_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let result = route(state, &endpoint_path, body).await;
    respond(endpoint_path, request_id, result)
}

async fn route(state: &AppState, path: &str, body: &Value) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let paths = state.paths.clone();
    {
        let paths = paths.clone();
        blocking(move || {
            recordings::ensure_recovered(&paths);
            Ok(())
        })
        .await?;
    }
    match path {
        "/api/saveDictationRecording" => save(state, &params).await,
        "/api/transcribeDictation" => {
            let id = if params.get("latest").and_then(Value::as_bool) == Some(true) {
                let paths = paths.clone();
                blocking(move || Ok(recordings::latest_awaiting_text(&paths)))
                    .await?
                    .map(|recording| recording.id)
                    .ok_or_else(|| {
                        failure(
                            "notFound",
                            "There is no recording waiting to be transcribed.",
                        )
                    })?
            } else {
                id_param(&params)?
            };
            let here = params.get("onThisComputer").and_then(Value::as_bool) == Some(true);
            let transcribed = if here {
                transcribe::transcribe_here(state, &id).await
            } else {
                transcribe::transcribe(state, &id).await
            };
            let recording = transcribed.map_err(|message| failure("notFound", message))?;
            Ok(json!({"dictation": recording.to_client(&paths)}))
        }
        "/api/dismissDictation" => {
            let id = id_param(&params)?;
            hex_live::cancel(&id);
            let recording = {
                let paths = paths.clone();
                let id = id.clone();
                blocking(move || recordings::dismiss(&paths, &id)).await?
            };
            transcribe::compress_soon(&paths, &id);
            Ok(json!({"dictation": recording.to_client(&paths)}))
        }
        "/api/listDictations" => {
            let query = params
                .get("query")
                .and_then(Value::as_str)
                .map(|query| query.trim().to_lowercase())
                .unwrap_or_default();
            let only = params.get("id").and_then(Value::as_str);
            let all = {
                let paths = paths.clone();
                blocking(move || Ok(recordings::list(&paths))).await?
            };
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .map_or(usize::MAX, |limit| limit as usize);
            let latest = all.iter().find(|recording| recording.awaiting_text());
            let total_bytes: u64 = all.iter().map(|recording| recording.audio_bytes).sum();
            let shown: Vec<Value> = all
                .iter()
                .filter(|recording| only.is_none_or(|id| id == recording.id))
                .filter(|recording| {
                    query.is_empty()
                        || recording
                            .text
                            .as_deref()
                            .is_some_and(|text| text.to_lowercase().contains(&query))
                })
                .take(limit)
                .map(|recording| recording.to_client(&paths))
                .collect();
            Ok(json!({
                "dictations": shown,
                "latestUntranscribed": latest.map(|recording| recording.to_client(&paths)),
                "count": all.len(),
                "totalBytes": total_bytes,
                "folder": recordings::folder(&paths).to_string_lossy(),
            }))
        }
        "/api/readDictationAudio" => {
            let id = id_param(&params)?;
            let recording = recordings::read(&paths, &id)
                .ok_or_else(|| failure("notFound", "That recording no longer exists."))?;
            let audio = tokio::fs::read(recordings::folder(&paths).join(&recording.audio_file))
                .await
                .map_err(|error| failure("notFound", format!("The audio is missing: {error}")))?;
            let format = recording.to_client(&paths)["format"].clone();
            Ok(json!({
                "format": format,
                "audioBase64": base64::engine::general_purpose::STANDARD.encode(audio),
            }))
        }
        "/api/noteDictationRequest" => {
            let id = id_param(&params)?;
            let request = params
                .get("request")
                .filter(|request| request.is_object())
                .cloned();
            if request
                .as_ref()
                .is_some_and(|request| request.to_string().len() > MAX_REQUEST_BYTES)
            {
                return Err(failure("badRequest", "That request is too long."));
            }
            let sent_to = params
                .get("sentTo")
                .and_then(Value::as_str)
                .map(str::to_string);
            let recording = {
                let paths = paths.clone();
                blocking(move || recordings::note_request(&paths, &id, request, sent_to.as_deref()))
                    .await?
            };
            Ok(json!({"dictation": recording.to_client(&paths)}))
        }
        "/api/deleteDictation" => {
            let id = id_param(&params)?;
            hex_live::cancel(&id);
            blocking(move || recordings::delete(&paths, &id)).await?;
            Ok(json!({"deleted": true}))
        }
        _ => Err(failure("notFound", "Unknown dictation route.")),
    }
}

async fn save(state: &AppState, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let id = id_param(params)?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let chunk = base64::engine::general_purpose::STANDARD
        .decode(
            params
                .get("chunk")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
        .map_err(|_| failure("invalidParams", "chunk must be base64."))?;
    if chunk.len() > MAX_PIECE_BYTES {
        return Err(failure(
            "invalidParams",
            format!("A piece may carry at most {MAX_PIECE_BYTES} bytes."),
        ));
    }
    let done = params
        .get("done")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        .then(|| Finished {
            created_at: params.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
            duration_ms: params
                .get("durationMs")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            client: match params.get("client").and_then(Value::as_str) {
                Some("phone") => "phone",
                _ => "desktop",
            }
            .to_string(),
            dismissed: params.get("dismissed").and_then(Value::as_bool) == Some(true),
            language: params
                .get("language")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|language| {
                    !language.is_empty()
                        && language.len() <= 16
                        && language
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
                .map(str::to_string),
        });
    // Hey Ghostex hears "over" in the live words, so it asks for them whatever Dictate's engine is.
    let live_words = params.get("liveWords").and_then(Value::as_bool) == Some(true);
    let transcribe_now = params.get("transcribe").and_then(Value::as_bool) == Some(true);
    let paths = state.paths.clone();
    let (saved, heard, until) = {
        let paths = paths.clone();
        let id = id.clone();
        blocking(move || {
            let last = done.is_some();
            let saved = recordings::save_piece(
                &paths,
                Piece {
                    id: &id,
                    offset,
                    bytes: &chunk,
                    done,
                },
            )?;
            let heard =
                hex_live::piece(&id, offset, &chunk, last, || live_start(&paths, live_words));
            Ok(match hex_live::heard_until(&id) {
                Some((text, until)) => (saved, (!text.is_empty()).then_some(text), Some(until)),
                None => (saved, heard, None),
            })
        })
        .await?
    };
    Ok(match saved {
        Saved::Partial(received) => {
            let mut answer = json!({"received": received});
            if let Some(heard) = heard {
                answer["partialText"] = json!(heard);
            }
            // Up to where in the recording those words go.
            if let Some(until) = until {
                answer["partialMs"] = json!(until.as_millis() as u64);
            }
            answer
        }
        Saved::Complete(recording) => {
            match recording.status {
                Status::Dismissed => {
                    hex_live::cancel(&id);
                    transcribe::compress_soon(&paths, &id);
                }
                Status::Recorded if transcribe_now => {
                    let state = state.clone();
                    tokio::spawn(async move {
                        let _ = transcribe::transcribe(&state, &id).await;
                    });
                }
                _ => {}
            }
            json!({
                "received": recording.audio_bytes,
                "dictation": recording.to_client(&paths),
            })
        }
    })
}

/// What a live transcription starts with, when Hex is what transcribes or `always` asks for it.
fn live_start(paths: &crate::paths::GxserverPaths, always: bool) -> Option<hex_live::Start> {
    let settings = dictate::current_settings(paths);
    (always || settings.engine == Engine::Hex).then(|| hex_live::Start {
        discovery: hex::discovery_file(&paths.home_dir),
        model: settings.hex_model.clone(),
        language: settings.language_hint().map(str::to_string),
        words_needed: always,
    })
}
