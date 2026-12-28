//! When agents may start work on each computer: the user's rule for it, how long without input
//! counts as away, and how much memory and storage stays free. Kept inside the setup every
//! coordinator shares (coordinators/setup_lineup.rs), so it is one setting, synced to every
//! computer, that Settings > Coordinators, `start-thread`, `agents create --computer` and the
//! computer being started on all read.
//!
//! CDXC:FreeComputers 2026-12-26 DECISION:
//! User, answering "Knowing which computers are free for agents": a rule per computer (Always, Only when I'm away, Never) replaces the on/off switch under Where threads run; away after 15 minutes without input (2 after a quick touch since 2026-12-26, presence.rs); on a computer in use only light work ("Reading and writing, no builds or tests. The agent judges what is light"); agents pick the computer themselves among the free ones and say where the work ran; when the user comes back, running work keeps going at low priority and new work stops. Never also covers coordinators' threads. One exception stays: installing an official Ghostex release on a computer set to Never when the user asks for all their computers. The user's own rules (m7-arch Always, the Macs Only when I'm away, M7-Desktop Never, 4 GB and 20 GB kept free) are theirs, not defaults.
//! CDXC:FreeComputers 2026-12-23 WHY:
//! Defaults for a computer nobody chose a rule for: the computer the coordinator runs on is Always (people work beside their agents there, as before), every other computer is Only when I'm away. A computer whose Ghostex is too old to say whether it is in use, and that has no rule of its own, starts work when named, as it did before; it is never picked by itself.
//! SEE-ALSO: packages/settings-catalog/src/pages/coordinators.rs (the page's rows), server/src/coordinators/settings.rs (reads and saves it).

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::presence::Use;

pub(crate) const DEFAULT_AWAY_AFTER_MINUTES: u64 = 15;
/// Kept free on another computer until the user picks a number. Small enough for a laptop with
/// 8 GB; the coordinator's own computer is only held to a number the user picked.
pub(crate) const DEFAULT_KEEP_MEMORY_GB: u64 = 2;
pub(crate) const DEFAULT_KEEP_STORAGE_GB: u64 = 10;
/// The setup's keys that hold the rules. Only the user changes them.
pub(crate) const SETUP_KEYS: [&str; 5] = [
    "computerRules",
    "unlistedComputers",
    "awayAfterMinutes",
    "keepFree",
    "computers",
];
const GB: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Always,
    WhenAway,
    Never,
}

impl Rule {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Rule::Always => "always",
            Rule::WhenAway => "away",
            Rule::Never => "never",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "always" => Rule::Always,
            "away" => Rule::WhenAway,
            "never" => Rule::Never,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Rule::Always => "Always",
            Rule::WhenAway => "Only when I'm away",
            Rule::Never => "Never",
        }
    }
}

/// The saved rules. Every field a setup from an older Ghostex lacks stays unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputerRules {
    /// By server id, with the name the computer had, for a page that lists it while it is off.
    pub(crate) by_id: BTreeMap<String, (String, Rule)>,
    /// The rule of computers not listed, when the list came from an older Ghostex's on/off
    /// switches that had some computers off: those stay off.
    unlisted: Option<Rule>,
    /// Names an older Ghostex's switches allow; read only while `by_id` was never saved.
    older: Option<Vec<String>>,
    pub(crate) away_after_minutes: Option<u64>,
    pub(crate) keep_memory_gb: Option<u64>,
    pub(crate) keep_storage_gb: Option<u64>,
}

impl ComputerRules {
    /// From a saved setup. `older` is its `computers` list, which every version writes.
    pub(crate) fn from_setup(setup: &Value, older: Option<&Vec<String>>) -> Self {
        let saved = setup.get("computerRules").and_then(Value::as_object);
        let number = |value: &Value| value.as_u64();
        Self {
            by_id: saved
                .into_iter()
                .flatten()
                .filter_map(|(id, entry)| {
                    let rule = Rule::from_word(entry["rule"].as_str()?)?;
                    let name = entry["name"].as_str().unwrap_or_default().to_string();
                    Some((id.clone(), (name, rule)))
                })
                .collect(),
            unlisted: setup["unlistedComputers"]
                .as_str()
                .and_then(Rule::from_word),
            older: if saved.is_none() {
                older.cloned()
            } else {
                None
            },
            away_after_minutes: number(&setup["awayAfterMinutes"]),
            keep_memory_gb: number(&setup["keepFree"]["memoryGb"]),
            keep_storage_gb: number(&setup["keepFree"]["storageGb"]),
        }
    }

    /// Adds the saved rules to a setup being written.
    pub(crate) fn write(&self, setup: &mut Value) {
        // An untouched older list is written back as it was, by the caller.
        if self.older.is_none() && (!self.by_id.is_empty() || self.unlisted.is_some()) {
            setup["computerRules"] = Value::Object(
                self.by_id
                    .iter()
                    .map(|(id, (name, rule))| {
                        (id.clone(), json!({ "name": name, "rule": rule.word() }))
                    })
                    .collect::<Map<_, _>>(),
            );
        }
        if let Some(rule) = self.unlisted {
            setup["unlistedComputers"] = json!(rule.word());
        }
        if let Some(minutes) = self.away_after_minutes {
            setup["awayAfterMinutes"] = json!(minutes);
        }
        if self.keep_memory_gb.is_some() || self.keep_storage_gb.is_some() {
            setup["keepFree"] =
                json!({ "memoryGb": self.keep_memory_gb, "storageGb": self.keep_storage_gb });
        }
    }

    /// The rule the user chose for a computer; `None` leaves it to the default.
    pub(crate) fn chosen(&self, server_id: &str, name: &str) -> Option<Rule> {
        if let Some((_, rule)) = self.by_id.get(server_id) {
            return Some(*rule);
        }
        if let Some(allowed) = &self.older {
            return (!allowed.iter().any(|picked| picked == name)).then_some(Rule::Never);
        }
        self.unlisted
    }

    /// `host`: the computer the work is started from.
    pub(crate) fn rule(&self, server_id: &str, name: &str, host: bool) -> Rule {
        self.chosen(server_id, name)
            .unwrap_or(if host { Rule::Always } else { Rule::WhenAway })
    }

    /// Sets one computer's rule. `known` are the computers the page lists (`id`, `name`), whose
    /// rules are written down as it shows them: the setup is shared, and what is a default on one
    /// computer (its own is Always) would read differently on the next.
    pub(crate) fn set(
        &mut self,
        server_id: &str,
        name: &str,
        rule: Rule,
        known: &[(String, String)],
        host_id: &str,
    ) {
        for (id, name) in known {
            let shown = self.rule(id, name, id == host_id);
            self.by_id
                .entry(id.clone())
                .or_insert_with(|| (name.clone(), shown));
        }
        // An older Ghostex had some computers off: the ones not connected now stay off.
        if self.older.take().is_some() {
            self.unlisted = Some(Rule::Never);
        }
        self.by_id
            .insert(server_id.to_string(), (name.to_string(), rule));
    }

    /// The names list older Ghostex versions read: every known computer that is not Never, or
    /// `None` (all) while none is.
    pub(crate) fn older_list(&self, known: &[(String, String)]) -> Option<Vec<String>> {
        if let Some(allowed) = &self.older {
            return Some(allowed.clone());
        }
        let mut never = self.unlisted == Some(Rule::Never);
        let mut allowed = Vec::new();
        for (id, name) in known {
            match self.chosen(id, name) {
                Some(Rule::Never) => never = true,
                _ => allowed.push(name.clone()),
            }
        }
        for (id, (name, rule)) in &self.by_id {
            if known.iter().any(|(known, _)| known == id) {
                continue;
            }
            match rule {
                Rule::Never => never = true,
                _ => allowed.push(name.clone()),
            }
        }
        never.then_some(allowed)
    }

    pub(crate) fn away_after_ms(&self) -> i64 {
        self.away_after_minutes
            .unwrap_or(DEFAULT_AWAY_AFTER_MINUTES)
            .clamp(1, 24 * 60) as i64
            * 60_000
    }

    /// Bytes of memory and storage a computer must have free before work starts there.
    pub(crate) fn keep_free(&self, host: bool) -> (u64, u64) {
        let gb = |chosen: Option<u64>, default: u64| {
            chosen.unwrap_or(if host { 0 } else { default }) * GB
        };
        (
            gb(self.keep_memory_gb, DEFAULT_KEEP_MEMORY_GB),
            gb(self.keep_storage_gb, DEFAULT_KEEP_STORAGE_GB),
        )
    }
}

/// What a start needs to know about the computer it wants.
#[derive(Clone, Debug)]
pub(crate) enum Seen {
    Reading {
        state: Use,
        since: Option<i64>,
        memory_free: Option<u64>,
        storage_free: Option<u64>,
    },
    /// It is connected but its Ghostex can't say.
    OlderGhostex,
    /// It did not answer, or has not said anything for a minute.
    Silent,
}

/// Whether work may start on a computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NewWork {
    Yes,
    /// Started when named, as before; nobody knows whether it is in use.
    Unknown,
    /// Reading and writing only. The reason: "in use", "can't tell".
    Light(&'static str),
    No(&'static str),
}

pub(crate) const REASON_IN_USE: &str = "in use";
pub(crate) const REASON_CANT_TELL: &str = "can't tell";
pub(crate) const REASON_RULE: &str = "your rule";
pub(crate) const REASON_MEMORY: &str = "low on memory";
pub(crate) const REASON_STORAGE: &str = "low on storage";

impl NewWork {
    pub(crate) fn word(&self) -> &'static str {
        match self {
            NewWork::Yes => "yes",
            NewWork::Unknown => "unknown",
            NewWork::Light(_) => "light",
            NewWork::No(_) => "no",
        }
    }

    pub(crate) fn reason(&self) -> Option<&'static str> {
        match self {
            NewWork::Light(reason) | NewWork::No(reason) => Some(reason),
            NewWork::Yes | NewWork::Unknown => None,
        }
    }
}

pub(crate) fn new_work(
    rules: &ComputerRules,
    server_id: &str,
    name: &str,
    host: bool,
    seen: &Seen,
) -> NewWork {
    let rule = rules.rule(server_id, name, host);
    if rule == Rule::Never {
        return NewWork::No(REASON_RULE);
    }
    match seen {
        Seen::Reading {
            state,
            memory_free,
            storage_free,
            ..
        } => {
            let (memory, storage) = rules.keep_free(host);
            if memory_free.is_some_and(|free| free < memory) {
                NewWork::No(REASON_MEMORY)
            } else if storage_free.is_some_and(|free| free < storage) {
                NewWork::No(REASON_STORAGE)
            } else {
                match (rule, state) {
                    (Rule::Always, _) | (_, Use::Away) => NewWork::Yes,
                    (_, Use::InUse) => NewWork::Light(REASON_IN_USE),
                    (_, Use::NotSure) => NewWork::Light(REASON_CANT_TELL),
                }
            }
        }
        Seen::OlderGhostex | Seen::Silent => {
            if rule == Rule::WhenAway && rules.chosen(server_id, name).is_some() {
                NewWork::Light(REASON_CANT_TELL)
            } else {
                NewWork::Unknown
            }
        }
    }
}

/// What the start said about itself (`startCheck` on a create).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Claim {
    /// Reading and writing only: no builds, no tests.
    pub(crate) light: bool,
    /// Installs an official Ghostex release the user asked for on all their computers.
    pub(crate) release_install: bool,
}

/// Why a start is refused, or `None` when it may go ahead.
pub(crate) fn refusal(
    rules: &ComputerRules,
    server_id: &str,
    name: &str,
    host: bool,
    seen: &Seen,
    claim: Claim,
) -> Option<String> {
    if claim.release_install {
        return None;
    }
    let gb = |bytes: u64| format!("{} GB", bytes / GB);
    let (memory, storage) = rules.keep_free(host);
    Some(match new_work(rules, server_id, name, host, seen) {
        NewWork::Yes | NewWork::Unknown => return None,
        NewWork::Light(_) if claim.light => return None,
        NewWork::Light(reason) => {
            let now = match (reason, seen) {
                (
                    REASON_IN_USE,
                    Seen::Reading {
                        since: Some(since), ..
                    },
                ) => format!("has been in use since {}", super::view::clock(*since)),
                (REASON_IN_USE, _) => "is in use".to_string(),
                _ => "can't tell whether it is in use".to_string(),
            };
            format!(
                "Not started. {name} {now}, and it is set to Only when I'm away. Light work may still start there: reading and writing, no builds or tests. If this is light work, say so with --light."
            )
        }
        NewWork::No(REASON_RULE) => format!("Not started. {name} is set to Never."),
        NewWork::No(REASON_MEMORY) => {
            let Seen::Reading {
                memory_free: Some(free),
                ..
            } = seen
            else {
                return None;
            };
            format!(
                "Not started. {name} has {} of memory free, and {} stays free for you.",
                super::view::size(*free),
                gb(memory)
            )
        }
        NewWork::No(_) => {
            let Seen::Reading {
                storage_free: Some(free),
                ..
            } = seen
            else {
                return None;
            };
            format!(
                "Not started. {name} has {} of storage free, and {} stays free for you.",
                super::view::size(*free),
                gb(storage)
            )
        }
    })
}
