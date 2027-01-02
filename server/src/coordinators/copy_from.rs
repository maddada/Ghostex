//! Settings > Coordinators' Copy from <main computer>: this computer takes another computer's
//! Thread models (the user's own kinds of work too), When usage runs low and Playbook switches. The page asks the main computer for
//! what it has (`{ op: "source" }`), hands that to the edited computer (`preview`, then `apply`),
//! and the edited computer's gxserver works out the changes, saves them and keeps the setup it
//! had for Undo (`undo`). Desktop, web and phone send the same calls, so they get one behaviour.
//!
//! CDXC:Coordinators 2026-12-19 DECISION:
//! User (issue #1814, Live page Q1933 "copy-where=card", Q1934 "copy-what=list"): a "Copy from <main>" button beside the computer picker's heading, shown while the page edits a computer that isn't the main one. It previews the list of changes first (Cancel is the default) and offers Undo afterwards. Each page copies its own list; for Coordinators that is Thread models, When usage runs low and the Playbook switches. Sign-ins, keys and installs never copy, and an agent not installed on the edited computer is named and left as it is. The copy is done by Ghostex on the edited computer, so an older Ghostex there (no such request) says to update it.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/coordinators/copy_from.rs, apps/mobile/app/src/screens/settings/CoordinatorsPage.tsx, apps/desktop/src/app/remote_conn/settings_rpc.rs.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::kinds::Kind;
use super::records::{now_iso, sql_error};
use super::settings::{agents_here, apply_change, shared_setup_as_saved};
use super::setup_lineup::{find_agent, short_name, Pick, KINDS};
use super::{set_setup_default, setup_default};
use crate::domain::{DomainRepository, DomainStateError};

pub const COPY_COORDINATOR_SETTINGS_ENDPOINT: &str = "/api/copyCoordinatorSettings";

/// The Playbook switches that copy, with their row titles.
pub const PLAYBOOK_KEYS: [(&str, &str); 2] = [
    (
        "coordinatorContinueWorkersAfterRestart",
        "Continue worker threads after Ghostex closes",
    ),
    ("closeFinishedWorkers", "Close finished workers"),
];

/// What this computer had before the last copy, for Undo.
const UNDO_KEY: &str = "coordinatorCopyFromUndo";

/// The request's answer and the settings-file patch the caller saves (`save_settings_patch`).
pub struct CopyOutcome {
    pub answer: Value,
    pub settings_patch: Option<Map<String, Value>>,
}

/// A settings-file value, or its default.
fn setting(settings: Option<&Value>, key: &str) -> Value {
    settings
        .and_then(|settings| settings.get(key))
        .cloned()
        .or_else(|| {
            use ghostex_settings_catalog::ToJson as _;
            ghostex_settings_catalog::default_value(key).map(|value| value.to_json().to_value())
        })
        .unwrap_or(Value::Null)
}

fn shown(value: &Value) -> String {
    match value {
        Value::Bool(true) => "On".to_string(),
        Value::Bool(false) => "Off".to_string(),
        Value::String(text) => {
            let mut chars = text.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
        Value::Null => "None".to_string(),
        other => other.to_string(),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// "Opus 5.5 · High", else the agent's name.
pub(super) fn pick_label(pick: &Value) -> String {
    let model = text(pick, "modelLabel");
    let effort = text(pick, "effortLabel");
    let agent = short_name(text(pick, "agentLabel"));
    match (model.is_empty(), effort.is_empty()) {
        (true, _) => agent,
        (false, true) => format!("{agent} {model}"),
        (false, false) => format!("{agent} {model} · {effort}"),
    }
}

/// The models a setup names for a kind of work, in order.
fn models_of(setup: &Value, key: &str) -> Vec<Value> {
    std::iter::once(&setup["work"][key])
        .chain(setup["then"][key].as_array().into_iter().flatten())
        .filter(|pick| !text(pick, "agent").is_empty())
        .cloned()
        .collect()
}

/// The kinds of work of a source; one from before own kinds names the models of the fixed ones.
fn kinds_of(source: &Value) -> Vec<Kind> {
    if let Ok(kinds) = serde_json::from_value(source["allKinds"].clone()) {
        return kinds;
    }
    KINDS
        .iter()
        .enumerate()
        .map(|(index, (key, ..))| Kind {
            id: (*key).to_string(),
            name: super::kinds::FIXED_NAMES[index].to_string(),
            models: models_of(&source["setup"], key)
                .iter()
                .filter_map(Pick::from_json)
                .collect(),
            ..Kind::default()
        })
        .collect()
}

/// "Claude Opus 5.5 · High, then Codex GPT 6.2 Sol · High", and what else the row says.
fn kind_label(kind: &Kind, computers: &[(String, String)]) -> String {
    let picks: Vec<String> = kind
        .models
        .iter()
        .map(|pick| pick_label(&pick.to_json()))
        .collect();
    let mut label = picks.join(if kind.most_left { ", " } else { ", then " });
    let mut add = |words: &str| {
        label.push_str(". ");
        label.push_str(words);
    };
    if !kind.when.is_empty() {
        add(&format!("When: {}", kind.when));
    }
    if kind.other_provider {
        add("Another provider than the work");
    }
    if kind.most_left {
        add("Most left to use first");
    }
    match kind.computer.as_str() {
        "" => {}
        super::AUTO_COMPUTER => add("Any free computer"),
        id => add(&format!(
            "On {}",
            computers
                .iter()
                .find(|(known, _)| known == id)
                .map_or(id, |(_, name)| name.as_str())
        )),
    }
    label
}

fn low_label(choice: &str) -> &'static str {
    match choice {
        "switch" => "Switch agent",
        "stay" => "Wait for reset",
        _ => "Ask me",
    }
}

/// What this computer has that copies.
fn source(
    db: &Connection,
    repository: &DomainRepository<'_>,
    settings: Option<&Value>,
) -> Result<Value, DomainStateError> {
    let agents = agents_here(repository)?;
    let (setup, _) = shared_setup_as_saved(db, &agents)?;
    let kinds = setup.all_kinds();
    let setup = setup.to_json();
    let playbook: Map<String, Value> = PLAYBOOK_KEYS
        .iter()
        .map(|(key, _)| (key.to_string(), setting(settings, key)))
        .collect();
    Ok(
        json!({ "version": 1, "computer": crate::connected_computers::this_computer_name(), "setup": setup, "allKinds": kinds, "settings": playbook }),
    )
}

/// The changes `source` makes here: rows to show, the setup changes to apply, the settings patch,
/// and what is left (an agent not installed here).
struct Plan {
    changes: Vec<Value>,
    setup_changes: Vec<Value>,
    patch: Map<String, Value>,
    left: Vec<String>,
}

fn plan(
    db: &Connection,
    repository: &DomainRepository<'_>,
    settings: Option<&Value>,
    source: &Value,
) -> Result<Plan, DomainStateError> {
    if source["version"].as_u64() != Some(1) || !source["setup"].is_object() {
        return Err(DomainStateError::bad_request(
            "That computer sent settings this Ghostex can't read. Update Ghostex on both computers.",
        ));
    }
    let agents = agents_here(repository)?;
    let (setup, _) = shared_setup_as_saved(db, &agents)?;
    let here = setup.to_json();
    let mut plan = Plan {
        changes: Vec::new(),
        setup_changes: Vec::new(),
        patch: Map::new(),
        left: Vec::new(),
    };
    let change = |plan: &mut Plan, section: &str, title: &str, from: String, to: String| {
        plan.changes
            .push(json!({ "section": section, "title": title, "from": from, "to": to }));
    };
    let computers: Vec<(String, String)> =
        super::settings::computers_view(&setup, &repository.server_id)
            .iter()
            .map(|row| {
                (
                    text(row, "serverId").to_string(),
                    text(row, "name").to_string(),
                )
            })
            .collect();
    let whole = source["allKinds"].is_array();
    let incoming = kinds_of(source);
    // Exact matches take priority even if a renamed kind appears later in the source.
    let mut claimed = std::collections::BTreeSet::new();
    for mut wanted in incoming.iter().cloned() {
        if wanted.models.is_empty() {
            continue;
        }
        let current = match wanted.fixed() {
            true => setup.kind(&wanted.id),
            // Made on each computer by itself, a kind has the name in common.
            false => setup.kind(&wanted.id).or_else(|| {
                let name = wanted.name.trim().to_lowercase();
                let mut own = setup.kinds.iter();
                own.find(|kind| {
                    kind.name.trim().to_lowercase() == name
                        && !incoming.iter().any(|row| row.id == kind.id)
                })
                .cloned()
            }),
        };
        match &current {
            Some(current) => {
                wanted.id.clone_from(&current.id);
                if !whole {
                    wanted = Kind {
                        models: wanted.models,
                        ..current.clone()
                    };
                }
            }
            None => wanted.id = super::kinds::new_id(),
        }
        if !claimed.insert(wanted.id.clone()) {
            return Err(DomainStateError::bad_request(
                "Two kinds of work match the same row. Check their names before copying.",
            ));
        }
        let known = ["", super::AUTO_COMPUTER, "main"].contains(&wanted.computer.as_str())
            || computers.iter().any(|(id, _)| *id == wanted.computer);
        if !known {
            wanted.computer = current
                .as_ref()
                .map_or_else(String::new, |current| current.computer.clone());
        }
        if current
            .as_ref()
            .is_some_and(|current| wanted.same_as(current) && wanted.name == current.name)
        {
            continue;
        }
        let missing = wanted
            .models
            .iter()
            .find(|pick| find_agent(&agents, &pick.agent).is_none());
        if let Some(missing) = missing {
            plan.left.push(format!(
                "{}: {} isn't installed here, so it {}.",
                wanted.name,
                short_name(&missing.agent_label),
                match &current {
                    Some(current) => format!("stays {}", kind_label(current, &computers)),
                    None => "isn't added".to_string(),
                }
            ));
            continue;
        }
        change(
            &mut plan,
            "Thread models",
            &wanted.name,
            current.as_ref().map_or_else(
                || "Not here".to_string(),
                |current| kind_label(current, &computers),
            ),
            kind_label(&wanted, &computers),
        );
        // What isn't named keeps the usual one, so an empty model or effort is left out.
        let list: Vec<Value> = wanted
            .models
            .iter()
            .map(|pick| {
                let pick = pick.to_json();
                ["agent", "model", "effort"]
                    .into_iter()
                    .filter(|field| !text(&pick, field).is_empty())
                    .map(|field| (field.to_string(), json!(text(&pick, field))))
                    .collect::<Map<_, _>>()
                    .into()
            })
            .collect();
        let mut row = json!({
            "id": wanted.id, "models": list, "mostLeft": wanted.most_left, "computer": wanted.computer,
        });
        if !wanted.fixed() {
            row["name"] = json!(wanted.name);
            row["when"] = json!(wanted.when);
            row["otherProvider"] = json!(wanted.other_provider);
            row["restore"] = json!(true);
        }
        plan.setup_changes.push(json!({ "kind": row }));
    }
    // A computer from before several models answers none.
    if let Some(wanted) = source["setup"]["carryOn"].as_bool() {
        let current = here["carryOn"].as_bool().unwrap_or(true);
        if wanted != current {
            change(
                &mut plan,
                "When usage runs low",
                "Go on with the next model",
                shown(&json!(current)),
                shown(&json!(wanted)),
            );
            plan.setup_changes.push(json!({ "carryOn": wanted }));
        }
    }
    let wanted_low = text(&source["setup"]["lowUsage"], "choice");
    let current_low = text(&here["lowUsage"], "choice");
    if !wanted_low.is_empty()
        && wanted_low != current_low
        && super::settings::LOW_USAGE_CHOICES.contains(&wanted_low)
    {
        change(
            &mut plan,
            "When usage runs low",
            "When an agent runs low",
            low_label(current_low).to_string(),
            low_label(wanted_low).to_string(),
        );
        plan.setup_changes.push(json!({ "lowUsage": wanted_low }));
    }
    let wanted_other = text(&source["setup"]["lowUsage"], "otherAgent");
    let current_other = text(&here["lowUsage"], "otherAgent");
    if !wanted_other.is_empty() && wanted_other != current_other {
        let label = text(&source["setup"]["lowUsage"], "otherAgentLabel");
        if find_agent(&agents, wanted_other).is_some() {
            change(
                &mut plan,
                "When usage runs low",
                "Switch to",
                short_name(text(&here["lowUsage"], "otherAgentLabel")),
                short_name(label),
            );
            plan.setup_changes
                .push(json!({ "otherAgent": wanted_other }));
        } else {
            plan.left.push(format!(
                "Switch to: {} isn't installed here, so it stays as it is.",
                short_name(label)
            ));
        }
    }
    for (key, title) in PLAYBOOK_KEYS {
        let Some(wanted) = source["settings"].get(key) else {
            continue;
        };
        let current = setting(settings, key);
        if *wanted == current || !ghostex_gx_core::settings_patch_value_allowed(key, wanted) {
            continue;
        }
        change(&mut plan, "Playbook", title, shown(&current), shown(wanted));
        plan.patch.insert(key.to_string(), wanted.clone());
    }
    Ok(plan)
}

fn read_undo(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [UNDO_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

fn write_undo(db: &Connection, value: Option<&Value>) -> Result<(), DomainStateError> {
    match value {
        Some(value) => db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![UNDO_KEY, value.to_string(), now_iso()],
        ),
        None => db.execute("DELETE FROM metadata WHERE key = ?1", [UNDO_KEY]),
    }
    .map_err(sql_error)?;
    Ok(())
}

/// `{ op: "source" }` answers what this computer has that copies; `{ op: "preview", source }`
/// answers `{ changes, left }`; `{ op: "apply", source }` saves them, keeps what was here for
/// Undo, and answers `{ changes, left, applied, canUndo }`; `{ op: "undo" }` puts it back.
/// `settings` is this computer's settings file; the patch in the outcome is saved by the caller.
pub fn handle_copy_coordinator_settings(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    settings: Option<&Value>,
) -> Result<CopyOutcome, DomainStateError> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
    match op {
        "source" => Ok(CopyOutcome {
            answer: source(db, repository, settings)?,
            settings_patch: None,
        }),
        "preview" | "apply" => {
            let source = params.get("source").cloned().unwrap_or(Value::Null);
            let plan = plan(db, repository, settings, &source)?;
            let mut answer = json!({ "changes": plan.changes, "left": plan.left });
            if op == "preview" {
                answer["canUndo"] = json!(read_undo(db)?.is_some());
                return Ok(CopyOutcome {
                    answer,
                    settings_patch: None,
                });
            }
            let before: Map<String, Value> = plan
                .patch
                .keys()
                .map(|key| (key.clone(), setting(settings, key)))
                .collect();
            super::playbook::in_write_transaction(db, |db| {
                write_undo(
                    db,
                    Some(&json!({ "setup": setup_default(db)?, "settings": before })),
                )?;
                for change in &plan.setup_changes {
                    if let Some(change) = change.as_object() {
                        apply_change(db, repository, change)?;
                    }
                }
                Ok(())
            })?;
            answer["applied"] = json!(true);
            answer["canUndo"] = json!(true);
            Ok(CopyOutcome {
                answer,
                settings_patch: (!plan.patch.is_empty()).then_some(plan.patch),
            })
        }
        "undo" => {
            let Some(before) = read_undo(db)? else {
                return Err(DomainStateError::bad_request("There is nothing to undo."));
            };
            let setup = before.get("setup").filter(|setup| setup.is_object());
            super::playbook::in_write_transaction(db, |db| {
                set_setup_default(db, setup)?;
                write_undo(db, None)
            })?;
            let patch = before["settings"].as_object().cloned().unwrap_or_default();
            Ok(CopyOutcome {
                answer: json!({ "undone": true, "canUndo": false }),
                settings_patch: (!patch.is_empty()).then_some(patch),
            })
        }
        _ => Err(DomainStateError::bad_request(
            "op is source, preview, apply or undo.",
        )),
    }
}
