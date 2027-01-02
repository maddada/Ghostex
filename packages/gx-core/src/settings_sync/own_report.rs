//! What a computer has of its own in the categories it doesn't sync (`group/own/<serverId>`), so
//! Settings > Sync can say what turning a switch on, or picking a main computer, would change on
//! each of the user's computers before it happens.
//!
//! CDXC:SettingsSync 2026-12-28 WHY:
//! The switches are the main computer's, but only the other computers know what they would lose. The report is an ordinary synced entry of the group, so it reaches every computer through whoever meets, also through a computer or phone with an older Ghostex, which keeps and passes on group keys it doesn't know. It holds only what differs from the default; a long value, a skill or an agent is a short fingerprint, never its contents.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::entries::SyncEntry;
use super::{
    category_setting_keys, key_category, setting_of_sync_key, setting_title, AGENT_KEY_PREFIX,
    AGENT_ORDER_KEY, BUNDLED_SKILL_KEY_PREFIX, OWN_SKILL_KEY_PREFIX,
};
use crate::settings_transfer::describe_transfer_value;

const OWN_REPORT_PREFIX: &str = "group/own/";
/// The longest text a report carries as it is.
const MAX_TEXT: usize = 80;

/// `group/own/<serverId>`: that computer's report.
pub fn own_report_key(server_id: &str) -> String {
    format!("{OWN_REPORT_PREFIX}{server_id}")
}

/// What one computer has: the categories it reports, and each key that isn't at its default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnReport {
    /// The computer's system, as Keybindings names it: shortcuts sync within one system only.
    pub system: String,
    /// The Sync switches it has on itself, by category.
    pub switches: Vec<String>,
    pub categories: Vec<String>,
    pub values: BTreeMap<String, Value>,
}

impl OwnReport {
    /// Adds category `prefix` as this computer has it: every value but the ones in `defaults`.
    pub fn add(
        &mut self,
        prefix: &str,
        values: &BTreeMap<String, Value>,
        defaults: &BTreeSet<String>,
    ) {
        self.categories.push(prefix.to_string());
        for (key, value) in values {
            if !defaults.contains(key) {
                self.values.insert(reported_key(key), compact(key, value));
            }
        }
    }

    /// Keeps what an earlier report said about category `prefix`.
    pub fn keep(&mut self, prefix: &str, earlier: &OwnReport) {
        self.categories.push(prefix.to_string());
        self.values.extend(
            earlier
                .values
                .iter()
                .filter(|(key, _)| key_category(key) == prefix)
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }

    pub fn to_value(&self) -> Value {
        json!({ "system": self.system, "switches": self.switches, "categories": self.categories, "values": self.values })
    }

    pub fn of(entries: &BTreeMap<String, SyncEntry>, server_id: &str) -> Option<OwnReport> {
        let value = entries.get(&own_report_key(server_id))?.value.as_ref()?;
        let texts = |key: &str| -> Option<Vec<String>> {
            Some(
                value
                    .get(key)?
                    .as_array()?
                    .iter()
                    .filter_map(|text| text.as_str().map(str::to_string))
                    .collect(),
            )
        };
        Some(OwnReport {
            switches: texts("switches").unwrap_or_default(),
            system: value
                .get("system")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            categories: texts("categories")?,
            values: value
                .get("values")?
                .as_object()?
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        })
    }

    pub fn covers(&self, prefix: &str) -> bool {
        self.categories.iter().any(|known| known == prefix)
    }
}

/// The key a report names a value by: a project's playbook is keyed by where the project is (a
/// folder of that computer, for one without a hosted repository), so it goes as a fingerprint.
fn reported_key(key: &str) -> String {
    const PLAYBOOK: &str = "coordinator/playbook/";
    match key.strip_prefix(PLAYBOOK) {
        Some(project) if project.contains('/') => {
            format!("{PLAYBOOK}{}", fingerprint(&json!(project)))
        }
        _ => key.to_string(),
    }
}

/// A value short enough to show as it is, else its fingerprint and name.
fn compact(key: &str, value: &Value) -> Value {
    match value {
        Value::Bool(_) | Value::Number(_) if setting_of_sync_key(key).is_some() => value.clone(),
        Value::String(text)
            if setting_of_sync_key(key).is_some() && text.chars().count() <= MAX_TEXT =>
        {
            value.clone()
        }
        value => {
            let mut short = Map::new();
            short.insert("print".into(), json!(fingerprint(value)));
            if key.starts_with(AGENT_KEY_PREFIX) {
                if let Some(name) = value.get("name").and_then(Value::as_str) {
                    let name: String = name.chars().take(MAX_TEXT).collect();
                    short.insert("name".into(), json!(name));
                }
            }
            Value::Object(short)
        }
    }
}

/// FNV-1a over the value as text (object keys are sorted in this crate's JSON maps).
fn fingerprint(value: &Value) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.to_string().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// One thing another computer would get instead of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnChange {
    pub category: String,
    pub key: String,
    pub title: String,
    pub from: String,
    pub to: String,
}

/// What `theirs` would lose if category `prefix` followed the computer that has `main`. A category
/// one of them doesn't report has no answer (`None`): it syncs already, or that Ghostex is older.
pub fn changes_for(main: &OwnReport, theirs: &OwnReport, prefix: &str) -> Option<Vec<OwnChange>> {
    if !main.covers(prefix) || !theirs.covers(prefix) {
        return None;
    }
    let settings = category_setting_keys(prefix);
    let mut changes = Vec::new();
    let keys: BTreeSet<&String> = main
        .values
        .keys()
        .chain(theirs.values.keys())
        .filter(|key| key_category(key) == prefix)
        .collect();
    for key in keys {
        if prefix == "keybindings"
            && (main.system != theirs.system
                || !key.starts_with(&format!("keybindings/setting/{}/", theirs.system)))
        {
            continue;
        }
        let (to, from) = (main.values.get(key), theirs.values.get(key));
        if to == from {
            continue;
        }
        let (title, from, to) = match setting_of_sync_key(key) {
            // A setting this version doesn't share.
            Some(setting) if !settings.contains(&setting) => continue,
            Some(setting) => setting_change(setting, from, to),
            // Agents and skills are kept item by item: only one both have is replaced.
            None if to.is_none() && item_by_item(key) => continue,
            None => (
                own_title(key, from.or(to)),
                if from.is_some() { "its own" } else { "none" }.to_string(),
                if to.is_some() {
                    "the main computer's"
                } else {
                    "none"
                }
                .to_string(),
            ),
        };
        changes.push(OwnChange {
            category: prefix.to_string(),
            title,
            key: key.clone(),
            from,
            to,
        });
    }
    Some(changes)
}

fn shown(setting: &str, value: Option<&Value>) -> String {
    let default = ghostex_settings_catalog::default_value(setting)
        .map(|default| ghostex_settings_catalog::ToJson::to_json(default).to_value());
    describe_transfer_value(setting, value.or(default.as_ref()))
}

/// The marks of the lists in an answer of `/api/previewSettingsSync`. A yes sends them back as
/// `seen`, so gxserver knows which list was shown. `counted`: the categories the yes is about.
pub fn preview_marks(answer: &Value, counted: impl Fn(&Value) -> bool) -> Vec<String> {
    let categories = answer["categories"].as_array();
    let categories = categories.into_iter().flatten();
    std::iter::once(answer)
        .chain(categories.filter(|category| counted(category)))
        .filter_map(|part| part["mark"].as_str().map(str::to_string))
        .collect()
}

/// A changed setting as a person reads it: its title, what it is and what it becomes. A setting
/// that hides something is told by what it hides ("VS Code view: off → on"), and a list or a set
/// of shortcuts, which reads the same for both, by whose it is.
pub fn setting_change(
    setting: &str,
    from: Option<&Value>,
    to: Option<&Value>,
) -> (String, String, String) {
    let (title, from, to) = (
        own_setting_title(setting),
        shown(setting, from),
        shown(setting, to),
    );
    let hides = title
        .strip_prefix("Hide ")
        .or_else(|| title.strip_prefix("Turn off the "))
        .or_else(|| title.strip_prefix("Turn off "))
        .filter(|_| setting.ends_with("Hidden"));
    if let Some(what) = hides {
        let mut letters = what.chars();
        let what = letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect())
            .unwrap_or_default();
        return (what, to, from);
    }
    if from == to {
        let (own, main) = ("its own".to_string(), "the main computer's".to_string());
        return (title, own, main);
    }
    (title, from, to)
}

/// Whether the computers keep each other's items under this key's list.
pub fn item_by_item(key: &str) -> bool {
    key.starts_with(AGENT_KEY_PREFIX)
        || key.starts_with(OWN_SKILL_KEY_PREFIX)
        || key.starts_with(BUNDLED_SKILL_KEY_PREFIX)
        || key.starts_with(super::ACCOUNT_KEY_PREFIX)
        || key.starts_with("boosts/")
}

/// What a setting is called in Settings; the shortcuts are a page, not a row.
fn own_setting_title(setting: &str) -> String {
    match setting {
        "hotkeys" => "Keyboard shortcuts".to_string(),
        setting => setting_title(setting),
    }
}

/// What a synced key is called in Settings.
pub fn own_title(key: &str, value: Option<&Value>) -> String {
    if let Some(setting) = setting_of_sync_key(key) {
        return own_setting_title(setting);
    }
    if let Some(id) = key.strip_prefix(AGENT_KEY_PREFIX) {
        let name = value
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        return format!("Agent {name}");
    }
    if let Some(skill) = key
        .strip_prefix(OWN_SKILL_KEY_PREFIX)
        .or_else(|| key.strip_prefix(BUNDLED_SKILL_KEY_PREFIX))
    {
        return format!("Skill {skill}");
    }
    if let Some(agent) = key.strip_prefix("agents/modelPin/") {
        return format!("Default model for {agent}");
    }
    if key == AGENT_ORDER_KEY {
        return "Order of your agents".to_string();
    }
    match key {
        "autopilot/config" => "How Autopilot answers".to_string(),
        "coordinator/setup/workKinds/v1" => "Coordinator kinds of work".to_string(),
        "coordinator/setup/defaults" => "Coordinator setup".to_string(),
        "coordinator/setup/flowSeen" => "Coordinator flow page seen".to_string(),
        key if key.starts_with("coordinator/playbook/") => "Coordinator playbook".to_string(),
        key if key.starts_with("accounts/") => "An account".to_string(),
        key if key.starts_with("boosts/") => "A Boost".to_string(),
        key => key.to_string(),
    }
}
