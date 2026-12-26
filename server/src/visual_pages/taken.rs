//! Whose answers the owner put on their own page (kit/people.js), as the page tells it with a
//! submission: `{"<question key>": {"pick": "Ben", "notes": ["Ben", "Chloe"]}}`. The agent reads it
//! in the envelope: `answers-from="Q1: Ben's answer; Q2: Chloe's note"`.
//!
//! CDXC:Sharing 2026-12-26 WHY:
//! The answers are the owner's own either way: they chose to send them. So the names stand beside the answers, never as keys inside them: a new key would show as a row of the answers card and as a change when an answer is taken back and sent again (answer_changes.rs). Only names that really answered this page are passed on, since a page's own script reaches this route too.
//! SEE-ALSO: server/src/ghostex_cli/visual_guide.md tells agents about the attribute.

use std::collections::BTreeMap;

use serde_json::Value;

/// Question keys with the words the agent gets, such as "Ben's answer, Chloe's note".
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Taken(BTreeMap<String, String>);

impl Taken {
    /// Reads what a page sent, against the people `record` knows.
    pub(super) fn read(asked: Option<&Value>, record: &Value) -> Self {
        let people: Vec<&str> = record["outsideAnswers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["by"].as_str())
            .collect();
        let known = |name: &Value| {
            let name = name.as_str()?.trim();
            people.iter().find(|person| person.trim() == name).copied()
        };
        let mut taken = BTreeMap::new();
        for (key, from) in asked.and_then(Value::as_object).into_iter().flatten() {
            let pick = known(&from["pick"]);
            let mut words: Vec<String> = pick.iter().map(|by| format!("{by}'s answer")).collect();
            for by in from["notes"].as_array().into_iter().flatten() {
                let Some(by) = known(by).filter(|by| Some(*by) != pick) else {
                    continue;
                };
                let note = format!("{by}'s note");
                if !words.contains(&note) {
                    words.push(note);
                }
            }
            if !words.is_empty() {
                taken.insert(key.clone(), words.join(", "));
            }
        }
        Self(taken)
    }

    /// Whose answer the question `key` has, or "".
    pub(super) fn on(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }

    /// `message` with the names of the answers it carries, `sent` by question key and `keys` the
    /// questions' tags.
    pub(super) fn mark(&self, message: String, sent: &Value, keys: &[(String, String)]) -> String {
        let attribute = attribute(self.0.iter().filter_map(|(key, words)| {
            sent.get(key)?;
            let tag = keys
                .iter()
                .find(|(asked, tag)| asked == key && !tag.is_empty())
                .map_or(key, |(_, tag)| tag);
            Some((tag.clone(), words.as_str()))
        }));
        let mut message = message;
        if let Some(end) = message.find('>') {
            message.insert_str(end, &attribute);
        }
        message
    }
}

/// ` answers-from="…"` for questions by name with whose answer each has; "" when none has one.
pub(super) fn attribute<'a>(from: impl Iterator<Item = (String, &'a str)>) -> String {
    let named: Vec<String> = from
        .filter(|(_, words)| !words.is_empty())
        .map(|(name, words)| format!("{name}: {words}"))
        .collect();
    if named.is_empty() {
        return String::new();
    }
    format!(
        " answers-from=\"{}\"",
        ghostex_gx_visual::questions::escape_title(&named.join("; "))
    )
}
