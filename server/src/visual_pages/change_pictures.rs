//! Pictures that were still being saved when the reader sent a change request: the page may be gone
//! before they are, so the request brings their bytes and its boxes name each as
//! `[Image #N](gx-image:<token>)` (`withPictures`, kit/setup.js). They are saved like any picture
//! added to a page (images.rs) and the text gets their paths.

use std::collections::HashMap;

use base64::Engine as _;
use serde_json::Value;

use super::images::looks_like_image;
use crate::{
    server::AppState,
    session_chat_files::{write_session_chat_image, SESSION_CHAT_IMAGE_MAX_BYTES},
};

/// Room for a couple of the largest pictures as base64, beside the page's draft.
pub(super) const BODY_MAX_BYTES: usize = 96 * 1024 * 1024;
const MAX_PICTURES: usize = 40;
const NAMED: &str = "](gx-image:";
const NOT_SENT: &str = " was not sent]";

/// Saves the pictures `body` brings and writes their paths where its text names them. False when it
/// names one that did not come along (an app closed before it got through keeps no large picture) or
/// can't be saved; that one is then named as not sent.
pub(super) fn save(state: &AppState, body: &mut Value) -> bool {
    let pictures = body
        .as_object_mut()
        .and_then(|fields| fields.remove("images"));
    let mut paths = HashMap::new();
    for picture in pictures
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_PICTURES)
    {
        let (Some(token), Some(data)) = (picture["token"].as_str(), picture["data"].as_str())
        else {
            continue;
        };
        let Some(bytes) = base64::engine::general_purpose::STANDARD
            .decode(data)
            .ok()
            .filter(|bytes| bytes.len() <= SESSION_CHAT_IMAGE_MAX_BYTES && looks_like_image(bytes))
        else {
            continue;
        };
        if let Ok(path) = write_session_chat_image(&state.paths.app_data_dir, &bytes, None) {
            paths.insert(token.to_string(), path.to_string_lossy().into_owned());
        }
    }
    name_paths(body, &paths)
}

fn name_paths(value: &mut Value, paths: &HashMap<String, String>) -> bool {
    match value {
        Value::String(text) if text.contains(NAMED) => {
            *text = with_paths(text, paths);
            !text.contains(NOT_SENT)
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(true, |all, item| name_paths(item, paths) && all),
        Value::Object(fields) => fields
            .values_mut()
            .fold(true, |all, field| name_paths(field, paths) && all),
        _ => true,
    }
}

fn with_paths(text: &str, paths: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(NAMED) {
        out.push_str(&rest[..at]);
        let tail = &rest[at + NAMED.len()..];
        let Some(end) = tail.find(')') else {
            rest = &rest[at..];
            break;
        };
        match paths.get(&tail[..end]) {
            Some(path) => out.push_str(&format!("]({path})")),
            None => out.push_str(NOT_SENT),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}
