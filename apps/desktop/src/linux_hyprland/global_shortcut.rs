//! One key of the whole desktop for Ghostex on Hyprland: Hyprland sends an event for it on the
//! socket Ghostex listens to already. Nothing is written to the user's config, and a key the user
//! has there already stays theirs.
//!
//! CDXC:HeyGhostex 2026-12-26 WHY: a reload of the config drops what was added while it ran, so the key is asked for again after each (`renew`), like the window rules. It is given back through what Hyprland answered for it (Lua) and never by its name alone, which would take the user's own binding of the same key with it.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::Value;

use super::{instance_directory, send_request};
use crate::app::hey_ghostex::shortcut::{self, Chord, Refused};

const EVENT: &str = "ghostex-hey";
/// Only the key Ghostex took itself.
const FORGET: &str =
    "eval if ghostex_hey then pcall(function() ghostex_hey:unbind() end) ghostex_hey = nil end";

static TAKEN: Mutex<Option<Chord>> = Mutex::new(None);

/// Hyprland's name of the key.
fn key_name(key: &str) -> Option<String> {
    let name = match key {
        "space" | "tab" | "left" | "right" | "up" | "down" => key,
        "enter" => "Return",
        "-" => "minus",
        "=" => "equal",
        "[" => "bracketleft",
        "]" => "bracketright",
        ";" => "semicolon",
        "'" => "apostrophe",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        "\\" => "backslash",
        "`" => "grave",
        _ => {
            // It goes into a line Hyprland runs.
            let plain = key.chars().all(|letter| letter.is_ascii_alphanumeric());
            return (plain && !key.is_empty()).then(|| key.to_uppercase());
        }
    };
    Some(name.to_string())
}

fn modifiers(chord: &Chord) -> Vec<(&'static str, u64)> {
    [
        (chord.command, "SUPER", 64),
        (chord.control, "CTRL", 4),
        (chord.option, "ALT", 8),
        (chord.shift, "SHIFT", 1),
    ]
    .into_iter()
    .filter_map(|(held, name, bit)| held.then_some((name, bit)))
    .collect()
}

/// The user, or their desktop, has something on this key.
fn in_use(directory: &PathBuf, chord: &Chord, key: &str) -> bool {
    let binds = send_request(directory, "j/binds").ok();
    let binds = binds.and_then(|answer| serde_json::from_str::<Value>(&answer).ok());
    let mask: u64 = modifiers(chord).iter().map(|(_, bit)| bit).sum();
    binds
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|binds| {
            binds.iter().any(|bind| {
                bind["modmask"].as_u64() == Some(mask)
                    && bind["submap"].as_str().unwrap_or_default().is_empty()
                    && bind["key"]
                        .as_str()
                        .is_some_and(|bound| bound.eq_ignore_ascii_case(key))
                    && !bind.to_string().contains(EVENT)
            })
        })
}

fn accepted(directory: &PathBuf, request: &str) -> bool {
    send_request(directory, request).is_ok_and(|answer| answer.trim() == "ok")
}

fn bind(directory: &PathBuf, chord: &Chord) -> Result<(), Refused> {
    let key = key_name(&chord.key).ok_or(Refused::Key)?;
    // One that a Ghostex which crashed left there. Its list of keys doesn't say whose one is.
    accepted(directory, FORGET);
    if in_use(directory, chord, &key) {
        return Err(Refused::Taken);
    }
    let names: Vec<&str> = modifiers(chord).into_iter().map(|(name, _)| name).collect();
    let lua = format!(
        r#"eval ghostex_hey = hl.bind("{} + {key}", hl.dsp.event("{EVENT}"))"#,
        names.join(" + ")
    );
    let older = format!("keyword bind {}, {key}, event, {EVENT}", names.join(" "));
    match accepted(directory, &lua) || accepted(directory, &older) {
        true => Ok(()),
        false => Err(Refused::Desktop),
    }
}

fn unbind(directory: &PathBuf, chord: &Chord) {
    if accepted(directory, FORGET) {
        return;
    }
    // Hyprland before Lua knows a binding by its key only, which was free when it was taken.
    if let Some(key) = key_name(&chord.key) {
        let names: Vec<&str> = modifiers(chord).into_iter().map(|(name, _)| name).collect();
        accepted(
            directory,
            &format!("keyword unbind {}, {key}", names.join(" ")),
        );
    }
}

pub(crate) fn take(chord: &Chord) -> Result<(), Refused> {
    let directory = instance_directory().ok_or(Refused::Desktop)?;
    // Held until Hyprland answered, here and below, so none of the three gets between another's steps.
    let mut taken = TAKEN.lock().map_err(|_| Refused::Desktop)?;
    bind(&directory, chord)?;
    *taken = Some(chord.clone());
    Ok(())
}

pub(crate) fn give_back() {
    let Ok(mut taken) = TAKEN.lock() else {
        return;
    };
    if let (Some(chord), Some(directory)) = (taken.take(), instance_directory()) {
        unbind(&directory, &chord);
    }
}

/// The config was read again.
pub(super) fn renew(directory: &PathBuf) {
    if let Ok(taken) = TAKEN.lock()
        && let Some(chord) = taken.as_ref()
    {
        // When the new config has the keys itself, the next one may not.
        let _ = bind(directory, chord);
    }
}

pub(super) fn note_event(line: &str) {
    if line
        .split_once(">>")
        .is_some_and(|(event, data)| event == "custom" && data.trim() == EVENT)
    {
        shortcut::pressed();
    }
}
