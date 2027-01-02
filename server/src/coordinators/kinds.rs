//! The kinds of work threads start on, beyond the three fixed ones (setup_lineup.rs `KINDS`): the
//! user's own in Settings > Coordinators, and what one coordinator's Control panel has instead.
//!
//! A [`Kind`] is one row: its models in order, which of them a thread starts with, whether the
//! provider that did the work is skipped, and the computer. Settings keeps the own ones in the
//! shared setup (`kinds`, and `kindOptions` for what the fixed ones have beyond their models); a
//! Control panel keeps its rows beside its `config` (control.rs `OWN_ROWS`).
//!
//! CDXC:Coordinators 2027-01-02 DECISION:
//! User (GitHub #3686, Q4252 to Q4255, Q4275 to Q4277, "Yes, build it"): own kinds of work go in Settings below the three fixed kinds, each with a name, when it counts and its models. Review by another provider is a switch on an own kind (off at first), and starting with the model that would waste most at its reset is a choice on every kind (in order stays the start). "whatever we have in the settings, general settings, should be able to be overridden in the specific coordinator. So it's the same settings exactly, same look": a Control panel row follows Settings until it is changed there, then it counts only in that coordinator until "Use Settings"; a kind can also be added or left out there. Only "I'm away after" and the memory and storage kept free stay in Settings. What goes first: the user's word, this coordinator's own kinds and changes, the own kinds in Settings, the three fixed kinds. Supersedes the Control panel's cases and its Everything else: each case is now a kind only in its coordinator.
//! SEE-ALSO: server/src/ghostex_cli/coordinator/work_pick.rs (which model a thread starts on), server/src/coordinators/settings.rs, server/src/coordinators/control.rs, apps/desktop/src/app/window/work_kinds.rs (the rows).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::setup_lineup::{tokens, Agent, Pick, Setup, KINDS, MODELS_MAX};
use super::{playbook::digest, setup_lineup::on_lineup};
use crate::domain::DomainStateError;

type Result<T> = std::result::Result<T, DomainStateError>;

/// How many own kinds Settings can hold.
pub(crate) const KINDS_MAX: usize = 30;
/// The rows of one Control panel: the cases from before could be a hundred.
const PANEL_KINDS_MAX: usize = 140;
const NAME_MAX: usize = 80;
const WHEN_MAX: usize = 2000;
/// The words of a Control panel case that fit on its row's title.
const CASE_NAME: usize = 48;

/// What the rows of the fixed kinds are called on the page.
pub const FIXED_NAMES: [&str; 3] = [
    "Large and complex work",
    "Hard, focused work",
    "Simple work",
];

/// One kind of work.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Kind {
    /// `large`, `hard`, `simple`, or an own one's.
    pub id: String,
    pub name: String,
    /// When it counts, in the user's words.
    pub when: String,
    /// In order. Empty only in a Control panel: as in Settings, or the focused work's for a kind
    /// that is only there.
    pub models: Vec<Pick>,
    /// Skip the models of the provider that did the work.
    pub other_provider: bool,
    /// Start with the model that would waste most at its reset, not with the first.
    pub most_left: bool,
    /// Where its threads start: "" for the coordinator's own computer, `auto`, `main` or a
    /// computer's server id.
    pub computer: String,
    /// In a Control panel: a kind added there, not a changed one of Settings.
    #[serde(skip_serializing_if = "is_false")]
    pub only: bool,
    /// In a Control panel: this coordinator does not use it.
    #[serde(skip_serializing_if = "is_false")]
    pub unused: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(DomainStateError::bad_request(message.into()))
}

fn same_models(one: &[Pick], two: &[Pick]) -> bool {
    let ids = |picks: &[Pick]| -> Vec<[String; 3]> {
        picks
            .iter()
            .map(|pick| [pick.agent.clone(), pick.model.clone(), pick.effort.clone()])
            .collect()
    };
    ids(one) == ids(two)
}

impl Kind {
    pub(crate) fn fixed(&self) -> bool {
        fixed_index(&self.id).is_some()
    }

    /// What `--work` takes for it.
    pub(crate) fn word(&self) -> String {
        match self.id.as_str() {
            "hard" => "focused".to_string(),
            _ if self.fixed() => self.id.clone(),
            _ => self.name.clone(),
        }
    }

    /// Whether `self`, a Control panel's row, says the same as Settings' `base`.
    pub(crate) fn same_as(&self, base: &Kind) -> bool {
        !self.unused
            && self.when == base.when
            && self.other_provider == base.other_provider
            && self.most_left == base.most_left
            && self.computer == base.computer
            && (self.models.is_empty() || same_models(&self.models, &base.models))
    }

    /// The words an older Ghostex shows as the case of a kind that is only in a Control panel.
    pub(crate) fn case_words(&self) -> String {
        let when = self.when.trim();
        if when.is_empty() {
            self.name.clone()
        } else if case_name(when) == self.name || when.eq_ignore_ascii_case(&self.name) {
            when.to_string()
        } else {
            format!("{}: {when}", self.name)
        }
    }

    /// A Control panel's case from before kinds of work.
    pub(crate) fn from_case(when: &str, models: Vec<Pick>, computer: &str) -> Kind {
        let when = when.trim();
        let id = format!("case-{}", digest(&when.to_lowercase()));
        // "Large" alone is the word for a fixed kind.
        let own = match fixed_word(when) {
            Some(_) => format!("{when} work"),
            None => when.to_string(),
        };
        let when = own.as_str();
        let name = case_name(when);
        Kind {
            id,
            when: if name == when {
                String::new()
            } else {
                when.to_string()
            },
            name,
            models,
            computer: computer.to_string(),
            only: true,
            ..Kind::default()
        }
    }

    /// Its models on this computer's agents; one that isn't offered here stays as it was saved.
    fn on_lineup(mut self, agents: &[Agent], follow: bool) -> Kind {
        self.models = self
            .models
            .into_iter()
            .take(MODELS_MAX)
            .map(|pick| on_lineup(agents, pick, follow))
            .collect();
        self
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let name = self.name.trim();
        if !self.fixed() {
            if name.is_empty() {
                return bad("Give the kind of work a name.");
            }
            if name.chars().count() > NAME_MAX {
                return bad(format!(
                    "A kind of work's name has up to {NAME_MAX} letters."
                ));
            }
            // A Control panel's row of a kind from Settings carries the name it has there.
            if fixed_word(name).is_some() {
                return bad(format!(
                    "\"{name}\" is one of the three fixed kinds. Choose another name."
                ));
            }
        }
        if self.when.chars().count() > WHEN_MAX {
            return bad("Say in fewer words when this kind of work counts.");
        }
        let odd = |text: &String| text.len() > 512 || text.chars().any(char::is_control);
        if self.models.len() > MODELS_MAX {
            return bad(format!(
                "A kind of work can name {MODELS_MAX} models. Remove one first."
            ));
        }
        if odd(&self.computer)
            || self.models.iter().any(|pick| {
                pick.agent.is_empty()
                    || [&pick.agent, &pick.model, &pick.effort]
                        .into_iter()
                        .any(odd)
            })
        {
            return bad("Choose a valid agent, model, effort and computer.");
        }
        if let Some(twice) = self
            .models
            .iter()
            .enumerate()
            .find(|(at, pick)| {
                self.models[..*at].iter().any(|before| {
                    same_models(std::slice::from_ref(before), std::slice::from_ref(pick))
                })
            })
            .map(|(_, pick)| pick)
        {
            return bad(format!(
                "{} is already in this list.",
                super::copy_from::pick_label(&twice.to_json())
            ));
        }
        Ok(())
    }
}

/// A case's title: its words, or how they start.
fn case_name(when: &str) -> String {
    if when.chars().count() <= CASE_NAME {
        return when.to_string();
    }
    let mut name = String::new();
    for word in when.split_whitespace() {
        if name.chars().count() + word.chars().count() >= CASE_NAME {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    if name.is_empty() {
        name = when.chars().take(CASE_NAME - 1).collect();
    }
    format!("{}…", name.trim_end_matches([',', '.', ';', ':']))
}

pub(crate) fn new_id() -> String {
    format!("kind-{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

pub fn fixed_index(id: &str) -> Option<usize> {
    KINDS.iter().position(|(key, ..)| *key == id)
}

/// The fixed kind a word of `--work` or of a request means.
pub(crate) fn fixed_word(word: &str) -> Option<usize> {
    match word.trim().to_ascii_lowercase().as_str() {
        "large" => Some(0),
        "focused" | "hard" => Some(1),
        "simple" | "small" => Some(2),
        _ => None,
    }
}

/// Checks a list of own kinds: each by itself, and no two with one name. In a Control panel
/// (`panel`) a changed row of Settings has the name it has there.
pub(crate) fn validate_list(kinds: &[Kind], panel: bool) -> Result<()> {
    let most = if panel { PANEL_KINDS_MAX } else { KINDS_MAX };
    if kinds.len() > most {
        return bad(format!(
            "There is room for {most} kinds of work. Remove one first."
        ));
    }
    for (at, kind) in kinds.iter().enumerate() {
        kind.validate()?;
        let before = &kinds[..at];
        if kind.id.is_empty() || before.iter().any(|other| other.id == kind.id) {
            return bad("Two kinds of work have the same id. Open the page again.");
        }
        let name = kind.name.trim().to_lowercase();
        let counts = |kind: &Kind| !panel || kind.only;
        if counts(kind)
            && before
                .iter()
                .any(|other| counts(other) && other.name.trim().to_lowercase() == name)
        {
            return bad(format!(
                "There is already a kind of work called \"{}\".",
                kind.name.trim()
            ));
        }
    }
    Ok(())
}

impl Setup {
    /// A kind of work by its id.
    pub(crate) fn kind(&self, id: &str) -> Option<Kind> {
        match fixed_index(id) {
            Some(index) if self.unused[index] => None,
            Some(index) => Some(Kind {
                id: id.to_string(),
                name: FIXED_NAMES[index].to_string(),
                models: self.models(index),
                most_left: self.most_left[index],
                computer: self.computer[index].clone(),
                ..Kind::default()
            }),
            None => self.kinds.iter().find(|kind| kind.id == id).cloned(),
        }
    }

    /// The kind a word means: an own one by id or name, or one of the fixed ones.
    pub(crate) fn kind_called(&self, word: &str) -> Option<Kind> {
        let wanted = word.trim();
        self.kinds
            .iter()
            .find(|kind| kind.id == wanted)
            .or_else(|| {
                self.kinds
                    .iter()
                    .find(|kind| kind.name.trim().to_lowercase() == wanted.to_lowercase())
            })
            .cloned()
            .or_else(|| self.kind(KINDS[fixed_word(wanted)?].0))
    }

    /// The fixed kinds, then the own ones, as the page lists them.
    pub(crate) fn all_kinds(&self) -> Vec<Kind> {
        KINDS
            .iter()
            .filter_map(|(key, ..)| self.kind(key))
            .chain(self.kinds.iter().cloned())
            .collect()
    }

    /// Saves `kind` over the one with its id, or as a new one.
    pub(crate) fn set_kind(&mut self, kind: Kind) {
        if let Some(index) = fixed_index(&kind.id) {
            self.set_models(index, kind.models);
            self.most_left[index] = kind.most_left;
            self.unused[index] = kind.unused;
            self.computer[index] = kind.computer;
            return;
        }
        match self.kinds.iter_mut().find(|own| own.id == kind.id) {
            Some(own) => *own = kind,
            None => self.kinds.push(kind),
        }
    }

    /// The `kinds` and `kindOptions` of a setup being written. Left out when there is nothing to
    /// say, as an older Ghostex writes it.
    pub(super) fn write_kinds(&self, setup: &mut Value) {
        if !self.kinds.is_empty() {
            setup["kinds"] = json!(self.kinds);
        }
        for (index, (key, ..)) in KINDS.iter().enumerate() {
            if self.most_left[index] {
                setup["kindOptions"][*key]["mostLeft"] = json!(true);
            }
            if !self.computer[index].is_empty() {
                setup["kindOptions"][*key]["computer"] = json!(self.computer[index]);
            }
        }
    }

    pub(super) fn read_kinds(&mut self, setup: &Value, agents: &[Agent], follow: bool) {
        for (index, (key, ..)) in KINDS.iter().enumerate() {
            let options = &setup["kindOptions"][*key];
            self.most_left[index] = options["mostLeft"] == true;
            self.computer[index] = options["computer"].as_str().unwrap_or_default().to_string();
        }
        self.kinds = setup["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|kind| serde_json::from_value::<Kind>(kind.clone()).ok())
            .filter(|kind| !kind.id.is_empty() && !kind.fixed() && !kind.models.is_empty())
            .take(KINDS_MAX)
            .map(|kind| kind.on_lineup(agents, follow))
            .collect();
    }

    /// This setup with the rows a coordinator's Control panel has instead. Its own kinds come
    /// before those of Settings, and one it doesn't use is gone.
    pub(crate) fn with_rows(&mut self, rows: &[Kind], agents: &[Agent], follow: bool) {
        for row in rows.iter().filter(|row| !row.only) {
            let Some(base) = self.kind(&row.id) else {
                // Removed in Settings since.
                continue;
            };
            let mut row = row.clone().on_lineup(agents, follow);
            row.name = base.name;
            if row.models.is_empty() {
                row.models = base.models;
            }
            self.set_kind(row);
        }
        self.kinds.retain(|kind| !kind.unused);
        let focused = self.models(1);
        let only = rows.iter().filter(|row| row.only).map(|row| {
            let mut row = row.clone().on_lineup(agents, follow);
            if row.models.is_empty() {
                row.models = focused.clone();
            }
            row
        });
        let only: Vec<Kind> = only.collect();
        self.kinds.splice(0..0, only);
    }
}

/// Who makes a model: what "another provider" compares, so Opus inside Antigravity counts as
/// Claude. `family` is the agent's, for a model that doesn't say or no model at all.
pub fn maker(family: &str, model: &str) -> String {
    const MAKERS: [(&str, &[&str]); 12] = [
        (
            "Claude",
            &["claude", "opus", "sonnet", "haiku", "fable", "anthropic"],
        ),
        ("GPT", &["gpt", "codex", "chatgpt", "openai"]),
        ("Gemini", &["gemini", "gemma", "google"]),
        ("Grok", &["grok", "xai"]),
        ("GLM", &["glm", "zai", "zhipu", "zhipuai"]),
        ("DeepSeek", &["deepseek"]),
        ("Kimi", &["kimi", "moonshot", "moonshotai"]),
        ("Qwen", &["qwen", "alibaba"]),
        ("MiniMax", &["minimax"]),
        (
            "Mistral",
            &["mistral", "mistralai", "devstral", "codestral", "magistral"],
        ),
        ("Llama", &["llama", "meta"]),
        ("Cursor", &["composer"]),
    ];
    let words = tokens(model);
    let named = |words: &[String]| {
        MAKERS
            .iter()
            .find(|(_, names)| {
                words.iter().any(|word| {
                    // "gpt5" and "qwen3" carry their version.
                    let word = word.trim_end_matches(|c: char| c.is_ascii_digit());
                    names.contains(&word)
                })
            })
            .map(|(maker, _)| (*maker).to_string())
    };
    // The model's own name says more than the route it comes over.
    let own = tokens(model.rsplit('/').next().unwrap_or(model));
    named(&own).or_else(|| named(&words)).unwrap_or_else(|| {
        match family {
            "claude" => "Claude",
            "codex" => "GPT",
            "antigravity" | "gemini" => "Gemini",
            "grok" => "Grok",
            "zcode" => "GLM",
            other => other,
        }
        .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_models_maker_is_who_makes_it_not_the_agent_it_runs_in() {
        for (family, model, expected) in [
            ("claude", "opus[1m]", "Claude"),
            ("antigravity", "claude-opus-5-6", "Claude"),
            ("antigravity", "gemini-4-neon", "Gemini"),
            ("antigravity", "", "Gemini"),
            ("cursor", "gpt-6.2-sol", "GPT"),
            ("opencode", "openrouter/qwen/qwen3-max", "Qwen"),
            ("opencode", "zai-coding-plan/glm-5.4", "GLM"),
            ("codex", "", "GPT"),
            ("opencode", "house/own-9", "opencode"),
        ] {
            assert_eq!(maker(family, model), expected, "{family} {model}");
        }
    }

    #[test]
    fn a_case_keeps_its_words_on_the_way_back_to_an_older_ghostex() {
        let long = "Design pages, mockups and anything a person looks at before it is built";
        for words in ["Design", long] {
            let kind = Kind::from_case(words, Vec::new(), "");
            assert_eq!(kind.case_words(), words);
            assert!(kind.name.chars().count() <= CASE_NAME, "{}", kind.name);
        }
        let own = Kind {
            name: "Writing".into(),
            when: "Articles and emails".into(),
            ..Kind::default()
        };
        assert_eq!(own.case_words(), "Writing: Articles and emails");
    }
}
