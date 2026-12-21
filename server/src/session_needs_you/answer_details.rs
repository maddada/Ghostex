//! A short description an agent can give one answer of an ask (`--answer-detail "<label>=<text>"`
//! on `ghostex needs-you add` and `ghostex coordinator item ask`), which every Inbox shows behind
//! a small "i" on that answer's button.
//!
//! CDXC:Coordinators 2026-12-12 DECISION:
//! User: "if agent wants to explain more an option it can show an i icon on the right side of that
//! button so it can put a description there which i can hover to read more". Optional per answer,
//! capped short so the label stays the choice and the description only explains it. Stored with
//! the ask as label → text and sent as an optional field (`answerDetails` on a to-do, `detail` on a
//! work ask's choice), so older clients ignore it and older gxservers drop the flag.
//! SEE-ALSO: server/src/coordinators/work.rs (`WorkAsk::answer_details`, `ask_value`),
//! packages/gx-chat-core/src/extras/needs_you.rs and extras/work_cards/actions.rs (`description` on the
//! answer buttons), apps/desktop/src/app/native_chat/work_actions.rs (`answer_info_icon`),
//! apps/mobile/app/src/chat/native/cards/workItemParts.tsx (the phone's "i").

use std::collections::BTreeMap;

/// The longest description one answer may carry.
pub(crate) const MAX_ANSWER_DETAIL_CHARS: usize = 200;

/// `--answer-detail` values (`"<label>=<text>"`) checked against the ask's answers: each names one
/// of them (case-insensitive, a recommended answer's trailing `*` ignored) and is stored under that
/// answer's own label. A label holding `=` still matches, since every split is tried.
pub(crate) fn checked_answer_details(
    raw: &[String],
    answers: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let mut details = BTreeMap::new();
    let raw: Vec<&str> = raw
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect();
    if raw.is_empty() {
        return Ok(details);
    }
    let labels: Vec<&str> = answers
        .iter()
        .map(|answer| answer.trim().trim_end_matches('*').trim())
        .filter(|answer| !answer.is_empty())
        .collect();
    if labels.is_empty() {
        return Err(
            "--answer-detail describes one of the answers: pass each choice as --answer \"<label>\" too."
                .to_string(),
        );
    }
    for value in raw {
        let found = value.match_indices('=').find_map(|(at, _)| {
            let label = value[..at].trim();
            labels
                .iter()
                .find(|known| known.eq_ignore_ascii_case(label))
                .map(|known| (known.to_string(), value[at + 1..].trim().to_string()))
        });
        let Some((label, text)) = found else {
            return Err(format!(
                "--answer-detail \"{value}\" names none of the answers ({}). Write it as --answer-detail \"<answer label>=<short description>\".",
                labels.join(", ")
            ));
        };
        if text.is_empty() {
            return Err(format!(
                "--answer-detail for \"{label}\" is empty: write a short description after the =."
            ));
        }
        if text.chars().count() > MAX_ANSWER_DETAIL_CHARS {
            return Err(format!(
                "Keep each --answer-detail under {MAX_ANSWER_DETAIL_CHARS} characters (\"{label}\" has {}). Put the longer explanation in --detail.",
                text.chars().count()
            ));
        }
        if details.insert(label.clone(), text).is_some() {
            return Err(format!(
                "\"{label}\" has more than one --answer-detail: give each answer one."
            ));
        }
    }
    Ok(details)
}

/// The stored details back as `--answer-detail` values, the shape the coordinator's `item ask`
/// takes (session_needs_you/thread.rs forwards a thread's to-do with them).
pub(crate) fn answer_detail_params(details: &BTreeMap<String, String>) -> Vec<String> {
    details
        .iter()
        .map(|(label, text)| format!("{label}={text}"))
        .collect()
}
