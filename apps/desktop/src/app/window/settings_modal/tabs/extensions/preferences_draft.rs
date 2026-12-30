//! The preferences being edited on an installed extension's page. They are filled from this visit's
//! own read of the extensions, never from what the app remembers of an earlier one, and saving
//! sends only what was changed here: another window or the extension itself may have changed others.
use super::data::preference_string;
use serde_json::{Map, Value};

pub(crate) struct PreferencesDraft {
    pub(crate) id: String,
    /// What gxserver said last.
    read: Map<String, Value>,
    /// What the fields show.
    values: Map<String, Value>,
}

impl PreferencesDraft {
    pub(crate) fn new(id: String, read: Map<String, Value>) -> Self {
        Self {
            id,
            values: read.clone(),
            read,
        }
    }

    pub(crate) fn values(&self) -> &Map<String, Value> {
        &self.values
    }

    pub(crate) fn set(&mut self, name: &str, value: Value) {
        self.values.insert(name.to_string(), value);
    }

    /// Takes over a newer answer. What was changed here and isn't saved yet stays.
    pub(crate) fn follow(&mut self, read: Map<String, Value>) {
        if self.read == read {
            return;
        }
        let changed = self.changed();
        self.values = read.clone();
        self.values.extend(changed);
        self.read = read;
    }

    /// The values to save.
    pub(crate) fn changed(&self) -> Map<String, Value> {
        let was = |name: &String| self.read.get(name);
        self.values
            .iter()
            // A field that lost the focus writes its value back as text.
            .filter(|(name, value)| {
                was(name) != Some(*value)
                    && preference_string(was(name)) != preference_string(Some(*value))
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    fn draft() -> PreferencesDraft {
        let read = json!({ "token": "a", "team": "core", "count": 5 });
        PreferencesDraft::new("x".to_string(), map(read))
    }

    #[test]
    fn only_what_was_changed_is_saved() {
        let mut draft = draft();
        assert_eq!(draft.changed(), Map::new());
        draft.set("team", json!("web"));
        draft.set("count", json!("5"));
        draft.set("note", json!(""));
        assert_eq!(draft.changed(), map(json!({ "team": "web" })));
    }

    #[test]
    fn a_newer_answer_keeps_what_was_typed_and_takes_the_rest() {
        let mut draft = draft();
        draft.set("team", json!("web"));
        draft.follow(map(json!({ "token": "b", "team": "core", "count": 5 })));
        assert_eq!(draft.values()["token"], json!("b"));
        assert_eq!(draft.changed(), map(json!({ "team": "web" })));
    }

    #[test]
    fn after_a_save_the_old_value_can_be_saved_again() {
        let mut draft = draft();
        draft.set("team", json!("web"));
        draft.follow(map(json!({ "token": "a", "team": "web", "count": 5 })));
        assert_eq!(draft.changed(), Map::new());
        draft.set("team", json!("core"));
        assert_eq!(draft.changed(), map(json!({ "team": "core" })));
    }
}
