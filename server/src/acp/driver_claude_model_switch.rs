//! The model a typed `/model` switched a Native Claude chat to.
//!
//! CDXC:AgentProviders 2026-12-22 WHY:
//! After a typed `/model` the chat box kept the model from before the switch until the next
//! message (the 14.0.0 release smoke, three times out of three). Claude Code reports a turn's model
//! on its `system/init` line, which it writes before it runs the slash command, and the switch
//! itself comes back only as a synthetic reply, "Set model to `Opus 5.5` for this session only".
//! The driver took the model from `init` and from real replies alone, so every switch showed one
//! switch late. Claude's confirmation is now read as the chat's model at once.
//! SEE-ALSO: server/src/session_chat_claude_model_list.rs (the same reply on a terminal chat's
//! screen), packages/gx-chat-core/src/transcript/noise.rs (how the chat shows that reply).

use serde_json::Value;

const SWITCHED: &str = "Set model to ";

/// The switch a synthetic `assistant` message confirms: Claude's model id for the model named in
/// "Set model to `…`", and the effort when the reply names one ("… with low effort").
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TypedSwitch {
    pub model: String,
    pub effort: Option<String>,
}

/// The chat's model after the switch `msg` confirms, from `current` (the 1M context carries over
/// as it does for the next turn's `init`), and the effort the reply names.
pub(super) fn switched(
    current: Option<&str>,
    window_tokens: Option<u64>,
    msg: &Value,
) -> Option<TypedSwitch> {
    let switch = typed_switch(msg)?;
    Some(TypedSwitch {
        model: crate::agent_model_catalog::preserve_claude_1m_context(
            current,
            &switch.model,
            window_tokens,
        ),
        effort: switch.effort,
    })
}

/// The switch `msg` confirms, when it is Claude's synthetic reply to a typed `/model`.
pub(super) fn typed_switch(msg: &Value) -> Option<TypedSwitch> {
    if msg.pointer("/message/model").and_then(Value::as_str) != Some("<synthetic>") {
        return None;
    }
    let text = msg
        .pointer("/message/content")
        .and_then(Value::as_array)?
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .find_map(|block| block.get("text").and_then(Value::as_str))?;
    switch_in(text)
}

/// [`typed_switch`] over the reply's text.
fn switch_in(text: &str) -> Option<TypedSwitch> {
    let line = text.lines().next()?.trim();
    let rest = line.strip_prefix(SWITCHED)?;
    let (name, after) = match rest.strip_prefix('`') {
        Some(quoted) => quoted.split_once('`')?,
        None => {
            let end = [" for this session", " with "]
                .iter()
                .filter_map(|stop| rest.find(stop))
                .min()
                .unwrap_or(rest.len());
            rest.split_at(end)
        }
    };
    let model = model_id(name.trim())?;
    let effort = after
        .split_once(" with ")
        .and_then(|(_, tail)| tail.split_once(" effort"))
        .map(|(level, _)| level.trim().trim_matches('`').to_ascii_lowercase())
        .filter(|level| !level.is_empty() && !level.contains(' '));
    Some(TypedSwitch { model, effort })
}

/// The model a picker switch (`set_model`) left Claude on, from Claude's answer to it.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// A picked alias row (`sonnet`) runs whatever version this Claude Code means by it: Sonnet 5.5 on
/// 2.1.353, Sonnet 5.6 on 2.1.354. The driver kept the alias as the chat's model, so the chat
/// showed the model list's label for it (Sonnet 5.6) until the next turn's `system/init` named the
/// real one. Claude Code answers `set_model` with the id it chose (`{"model":
/// "claude-sonnet-5-5"}`, checked on 2.1.353 and 2.1.354), without the `[1m]` a 1M row asked for,
/// which is kept as the next `init` keeps it. An answer that names no model (an older Claude
/// Code) leaves what was asked.
pub(super) fn picked_model(requested: &str, answer: &Value) -> String {
    let Some(answered) = answer
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
    else {
        return requested.to_string();
    };
    let long = |model: &str| model.to_ascii_lowercase().ends_with("[1m]");
    if long(requested) && !long(answered) {
        format!("{answered}[1m]")
    } else {
        answered.to_string()
    }
}

/// Claude's model id for a name in its reply: an id as it is (`claude-opus-5-6`, `opus[1m]`), a
/// label as the id it names ("Opus 5.5" is `claude-opus-5-5`, "Opus 5.6 (1M context)" is
/// `claude-opus-5-6[1m]`, a bare "Opus" is the `opus` alias). `None` for a name that is no Claude
/// model.
fn model_id(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !lower.contains(' ') {
        return crate::session_chat_options::claude_transcript_model_choice(&lower)
            .map(|_| lower.clone());
    }
    let words: Vec<&str> = lower
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.'))
        .filter(|word| !word.is_empty())
        .collect();
    let at = words
        .iter()
        .position(|word| matches!(*word, "fable" | "opus" | "sonnet" | "haiku"))?;
    let version = words
        .get(at + 1)
        .filter(|word| word.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
        .map(|version| version.trim_matches('.').replace('.', "-"));
    let long = words.contains(&"1m");
    let base = match version {
        Some(version) if !version.is_empty() => format!("claude-{}-{version}", words[at]),
        _ => words[at].to_string(),
    };
    Some(if long { format!("{base}[1m]") } else { base })
}

#[cfg(test)]
#[path = "driver_claude_model_switch_tests.rs"]
mod tests;
