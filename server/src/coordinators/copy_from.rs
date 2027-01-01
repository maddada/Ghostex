//! Settings > Coordinators' Copy from <main computer>: this computer takes another computer's
//! Thread models, When usage runs low and Playbook switches. The page asks the main computer for
//! what it has (`{ op: "source" }`), hands that to the edited computer (`preview`, then `apply`),
//! and the edited computer's gxserver works out the changes, saves them and keeps the setup it
//! had for Undo (`undo`). Desktop, web and phone send the same calls, so they get one behaviour.
//!
//! CDXC:Coordinators 2026-12-19 DECISION:
//! User (issue #1814, Live page Q1933 "copy-where=card", Q1934 "copy-what=list"): a "Copy from <main>" button beside the computer picker's heading, shown while the page edits a computer that isn't the main one. It previews the list of changes first (Cancel is the default) and offers Undo afterwards. Each page copies its own list; for Coordinators that is Thread models, When usage runs low and the Playbook switches. Sign-ins, keys and installs never copy, and an agent not installed on the edited computer is named and left as it is. The copy is done by Ghostex on the edited computer, so an older Ghostex there (no such request) says to update it.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/coordinators/copy_from.rs, apps/mobile/app/src/screens/settings/CoordinatorsPage.tsx, apps/desktop/src/app/remote_conn/settings_rpc.rs.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::records::{now_iso, sql_error};
use super::settings::{agents_here, apply_change, shared_setup_as_saved};
use super::setup_lineup::{find_agent, short_name};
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

/// "Claude Opus 5.5 · High, then Codex GPT 6.2 Sol · High".
fn models_label(picks: &[Value]) -> String {
    picks
        .iter()
        .map(pick_label)
        .collect::<Vec<_>>()
        .join(", then ")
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
    let setup = setup.to_json();
    let playbook: Map<String, Value> = PLAYBOOK_KEYS
        .iter()
        .map(|(key, _)| (key.to_string(), setting(settings, key)))
        .collect();
    Ok(
        json!({ "version": 1, "computer": crate::connected_computers::this_computer_name(), "setup": setup, "settings": playbook }),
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
    for (key, kind, title) in [
        ("large", "large", "Large and complex work"),
        ("hard", "focused", "Hard, focused work"),
        ("simple", "simple", "Simple work"),
    ] {
        let wanted = models_of(&source["setup"], key);
        let current = models_of(&here, key);
        let ids = |picks: &[Value]| -> Vec<[String; 3]> {
            picks
                .iter()
                .map(|pick| ["agent", "model", "effort"].map(|field| text(pick, field).to_string()))
                .collect()
        };
        if ids(&wanted) == ids(&current) || wanted.is_empty() {
            continue;
        }
        let missing: Vec<&Value> = wanted
            .iter()
            .filter(|pick| find_agent(&agents, text(pick, "agent")).is_none())
            .collect();
        if let Some(missing) = missing.first() {
            plan.left.push(format!(
                "{title}: {} isn't installed here, so it stays {}.",
                short_name(text(missing, "agentLabel")),
                models_label(&current)
            ));
            continue;
        }
        change(
            &mut plan,
            "Thread models",
            title,
            models_label(&current),
            models_label(&wanted),
        );
        // What isn't named keeps the usual one, so an empty model or effort is left out.
        let list: Vec<Value> = wanted
            .iter()
            .map(|pick| {
                ["agent", "model", "effort"]
                    .into_iter()
                    .filter(|field| !text(pick, field).is_empty())
                    .map(|field| (field.to_string(), json!(text(pick, field))))
                    .collect::<Map<_, _>>()
                    .into()
            })
            .collect();
        plan.setup_changes
            .push(json!({ "work": { "kind": kind, "list": list } }));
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
            write_undo(
                db,
                Some(&json!({ "setup": setup_default(db)?, "settings": before })),
            )?;
            for change in &plan.setup_changes {
                if let Some(change) = change.as_object() {
                    apply_change(db, repository, change)?;
                }
            }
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
            set_setup_default(db, setup)?;
            write_undo(db, None)?;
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
