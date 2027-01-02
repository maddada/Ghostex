//! The Control panel switches a coordinator changes itself (`ghostex coordinator panel set`), the
//! record of who changed them, and Undo.
//!
//! CDXC:CoordinatorControl 2026-12-24 DECISION:
//! User, asked to approve the Fresh-chat rollover switch by hand: "You enable it for yourself. Add commands so you can control this kind of stuff my friend". So a coordinator turns the panel's harmless switches on and off itself. Anything it could use to get around a limit the user set stays the user's: turning off a check on the coordinator itself (`Switch::guard`), a switch the user turned back, thread rules, playbook text, standing rules, the hard guards, the rules for each computer, approvals, limit resets, security and pairing. Those keep going through a proposal or the app. Supersedes Q23 (2026-12-12, every agent edit is a proposal) for these switches only.
//! SEE-ALSO: server/src/coordinators/control.rs (the panel and proposals), server/src/coordinators/control_history.rs (every other change, and the list of both), server/src/ghostex_cli/coordinator/control.rs (the commands), apps/desktop/src/app/window/coordinator_control.rs and the phone's CoordinatorControl.tsx (Latest changes).

use super::{
    control::{storage, Config, Draft},
    control_history as history,
    playbook::{digest, read_metadata, write_metadata},
    records::{now_iso, SessionKey},
};
use crate::domain::DomainStateError as Error;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

type Result<T> = std::result::Result<T, Error>;

const CHANGES_KEPT: usize = 20;
const BY_COORDINATOR: &str = "coordinator";
const BY_USER: &str = "you";

pub(super) struct Switch {
    /// The field of `Config`, and of the panel's `defaults`.
    pub key: &'static str,
    /// What the command calls it.
    pub name: &'static str,
    /// What the panel calls it.
    pub label: &'static str,
    /// A check on the coordinator itself: it may turn it on, only the user turns it off.
    pub guard: bool,
}

pub(super) const SWITCHES: [Switch; 8] = [
    Switch {
        key: "workItems",
        name: "work-items",
        label: "Work items",
        guard: false,
    },
    Switch {
        key: "inboxAndPages",
        name: "inbox-and-pages",
        label: "Inbox and Live pages",
        guard: false,
    },
    Switch {
        key: "autoHeal",
        name: "automatic-recovery",
        label: "Automatic recovery",
        guard: false,
    },
    // Off until the user asks for it (claude_cloud/subworker.rs).
    Switch {
        key: "cloudSubworkers",
        name: "cloud-subworkers",
        label: "Claude cloud subworkers",
        guard: false,
    },
    Switch {
        key: "reminders",
        name: "follow-up-reminders",
        label: "Follow-up reminders",
        guard: true,
    },
    Switch {
        key: "replyLengthCheck",
        name: "reply-length-check",
        label: "Check reply length",
        guard: true,
    },
    Switch {
        key: "blockSubagents",
        name: "keep-work-in-threads",
        label: "Keep work in Ghostex threads",
        guard: true,
    },
    // "Say less" and "say more": the coordinator turns these off and on when the user asks.
    Switch {
        key: "stepLines",
        name: "updates-in-chat",
        label: "Updates in the chat",
        guard: false,
    },
];

impl Switch {
    fn slot<'a>(&self, config: &'a mut Config) -> &'a mut Option<bool> {
        match self.key {
            "workItems" => &mut config.work_items,
            "inboxAndPages" => &mut config.inbox_and_pages,
            "autoHeal" => &mut config.auto_heal,
            "cloudSubworkers" => &mut config.cloud_subworkers,
            "reminders" => &mut config.reminders,
            "replyLengthCheck" => &mut config.reply_length_check,
            "stepLines" => &mut config.step_lines,
            _ => &mut config.block_subagents,
        }
    }

    /// What this coordinator has set itself, `None` while it follows the default.
    fn own(&self, config: &Config) -> Option<bool> {
        *self.slot(&mut config.clone())
    }

    fn default(&self, defaults: &Value) -> bool {
        defaults[self.key].as_bool().unwrap_or(false)
    }

    fn is_on(&self, config: &Config, defaults: &Value) -> bool {
        self.own(config).unwrap_or_else(|| self.default(defaults))
    }
}

/// One change of a switch, as the panel's Latest changes lists it.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Change {
    number: u64,
    at: String,
    by: String,
    setting: String,
    /// The coordinator's own value before and after (`None` follows the default).
    from: Option<bool>,
    to: Option<bool>,
    was_on: bool,
    is_on: bool,
    /// The coordinator's suggestion, which the user applied.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    suggested: bool,
    undone_at: String,
    undone_by: String,
}

fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// The row with the changes of the switches, and every other one (`edits`, control_history.rs).
pub(super) fn changes_key(k: &SessionKey) -> String {
    format!("{}/changes", storage(k))
}

fn read_changes(db: &Connection, k: &SessionKey) -> Result<Vec<Change>> {
    Ok(read_metadata(db, &changes_key(k))?
        .get("changes")
        .cloned()
        .and_then(|rows| serde_json::from_value(rows).ok())
        .unwrap_or_default())
}

fn write_changes(db: &Connection, k: &SessionKey, mut changes: Vec<Change>) -> Result<()> {
    // The newest change of each switch each way stays: it says whether the user turned that back
    // (`refusal`). There are fewer of those than are kept, so an older one always goes instead.
    while changes.len() > CHANGES_KEPT {
        let repeated = |at: usize, change: &Change| {
            changes[at + 1..]
                .iter()
                .any(|later| later.setting == change.setting && later.is_on == change.is_on)
        };
        let Some(oldest) = (0..changes.len()).find(|at| repeated(*at, &changes[*at])) else {
            break;
        };
        changes.remove(oldest);
    }
    let key = changes_key(k);
    let mut row = read_metadata(db, &key)?;
    row["changes"] = json!(changes);
    write_metadata(db, &key, &row)
}

/// The next number of a change, of a switch or of anything else. The newest of both is always
/// kept, so none is used twice.
pub(super) fn next_number(db: &Connection, k: &SessionKey) -> Result<u64> {
    let row = read_metadata(db, &changes_key(k))?;
    let newest = ["changes", "edits"]
        .iter()
        .filter_map(|list| row[list].as_array()?.last()?["number"].as_u64())
        .max();
    Ok(newest.unwrap_or(0) + 1)
}

/// Copies the record of changes to a handoff successor while keeping `from` intact.
pub(super) fn copy_for_handoff(db: &Connection, from: &SessionKey, to: &SessionKey) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let row = history::for_project(read_metadata(db, &changes_key(from))?, from, to);
    if has_changes(&row) {
        write_metadata(db, &changes_key(to), &row)?;
    }
    Ok(())
}

pub(super) fn has_changes(row: &Value) -> bool {
    ["changes", "edits"]
        .iter()
        .any(|list| row[list].as_array().is_some_and(|rows| !rows.is_empty()))
}

/// The record moves with the settings to the coordinator's next chat, so what the user turned
/// back stays theirs there too. Replaces any stale history at `to` and removes `from`'s row.
pub(super) fn carry(db: &Connection, from: &SessionKey, to: &SessionKey) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let row = history::for_project(read_metadata(db, &changes_key(from))?, from, to);
    db.execute("DELETE FROM metadata WHERE key = ?1", [changes_key(to)])
        .map_err(super::records::sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [changes_key(from)])
        .map_err(super::records::sql_error)?;
    if has_changes(&row) {
        write_metadata(db, &changes_key(to), &row)?;
    }
    Ok(())
}

/// The newest change of `switch`, when it still stands: not undone, and nothing changed it since.
fn standing<'a>(changes: &'a [Change], switch: &Switch, config: &Config) -> Option<&'a Change> {
    changes
        .iter()
        .rev()
        .find(|change| change.setting == switch.key)
        .filter(|change| change.undone_at.is_empty() && change.to == switch.own(config))
}

/// Every setting of the panel with its value now, its default and who may change it.
pub(super) fn settings_view(config: &Config, defaults: &Value) -> Value {
    let mut rows: Vec<Value> = SWITCHES
        .iter()
        .map(|switch| {
            json!({
                "name": switch.name,
                "label": switch.label,
                "value": on_off(switch.is_on(config, defaults)),
                "default": on_off(switch.default(defaults)),
                "setHere": switch.own(config).is_some(),
                "change": if switch.guard { "on: direct, off: ask" } else { "direct" },
            })
        })
        .collect();
    let mode = defaults["mode"].as_str().unwrap_or("ghostex");
    rows.push(json!({
        "name": "coordinator-mode",
        "label": "Coordinator mode",
        "value": if config.mode.is_empty() { mode } else { &config.mode },
        "default": mode,
        "setHere": !config.mode.is_empty(),
        "change": "ask",
    }));
    for (name, label, set_here) in [
        (
            "playbook-sections",
            "Playbook sections",
            !config.sections.is_empty(),
        ),
        (
            "additional-rules",
            "Additional rules",
            config.extra_rules.is_some(),
        ),
        (
            "custom-prompt",
            "Custom prompt",
            config.custom_prompt.is_some(),
        ),
        (
            "worker-prompt",
            "Worker prompt",
            config.worker_rules.is_some(),
        ),
        ("thread-models", "Thread models", config.has_own_models()),
    ] {
        rows.push(json!({
            "name": name,
            "label": label,
            "value": if set_here { "set here" } else { "default" },
            "default": "default",
            "setHere": set_here,
            "change": "ask",
        }));
    }
    json!(rows)
}

/// The direct changes, newest first, each saying whether Undo still applies.
pub(super) fn changes_view(db: &Connection, k: &SessionKey, config: &Config) -> Result<Value> {
    let changes = read_changes(db, k)?;
    let rows = changes
        .iter()
        .rev()
        .filter_map(|change| {
            let switch = SWITCHES.iter().find(|s| s.key == change.setting)?;
            let can_undo =
                standing(&changes, switch, config).is_some_and(|last| last.number == change.number);
            let mut row = json!(change);
            row["name"] = json!(switch.name);
            row["label"] = json!(switch.label);
            row["canUndo"] = json!(can_undo);
            Some(row)
        })
        .collect::<Vec<_>>();
    Ok(json!(rows))
}

/// What an open panel compares to know it must read again.
pub(super) fn stamp(
    current: &Draft,
    row: &Value,
    pending: &Value,
    defaults: &Value,
    db: &Connection,
    k: &SessionKey,
) -> Result<String> {
    let changes = read_metadata(db, &changes_key(k))?;
    Ok(digest(
        &json!([
            current,
            row["nonce"],
            pending["id"],
            pending["revision"],
            settings_view(&current.config, defaults),
            super::setup_default(db)?,
            changes
        ])
        .to_string(),
    ))
}

fn plain(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

const PROPOSE: &str =
    "A coordinator can suggest it with `ghostex coordinator panel propose`, for the user to review.";

fn find_switch(name: &str) -> Result<&'static Switch> {
    let wanted = plain(name);
    if let Some(switch) = SWITCHES
        .iter()
        .find(|s| [s.key, s.name, s.label].iter().any(|n| plain(n) == wanted))
    {
        return Ok(switch);
    }
    let where_to = |what: &str, place: &str| {
        Err(bad(format!(
            "Not changed. Only the user can change {what}, in {place}. {PROPOSE}"
        )))
    };
    match wanted.as_str() {
        "rules" | "threadrules" | "cases" | "case" | "fallback" | "everythingelse" | "agent"
        | "model" | "effort" | "computer" | "threadmodels" | "models" | "kinds" | "kind"
        | "work" => where_to(
            "the thread models",
            "Control panel > Models (`ghostex coordinator setup kind` asks them for a tap)",
        ),
        "mode" | "coordinatormode" | "sections" | "playbook" | "playbooksections" | "extrarules"
        | "additionalrules" | "customprompt" => {
            where_to("the playbook", "Control panel > Playbook")
        }
        "workerrules" | "workerprompt" => {
            where_to("what every thread is told", "Control panel > Playbook")
        }
        "profile" | "profiles" => where_to("the profile", "Control panel"),
        "goal" | "instructions" | "standinginstructions" | "memory" => Err(bad(
            "Not changed here. Use `ghostex coordinator set-goal` or `set-instructions`, and `ghostex coordinator remember` or `forget` for memory.",
        )),
        "standingrules" | "standingrule" => Err(bad(
            "Not changed here. Use `ghostex coordinator rule add`: a rule that acts on its own waits for the user to confirm it. The user edits rules in Control panel > Memory.",
        )),
        "hardguards" | "requireuiapprovalbeforemerge" | "serialhealthcheckedrestarts"
        | "autopilotdraftonly" => Err(bad(
            "Not changed. This safety guard is always on and can't be turned off.",
        )),
        "computerrules" | "wherethreadsrun" | "never" | "onlywhenimaway" => Err(bad(
            "Not changed. Only the user can set where threads may run, in Settings > Coordinators > Where threads run or Control panel > Models.",
        )),
        "limitresets" | "limitreset" => Err(bad(
            "Not changed. Only the user can spend a limit reset, in Settings > Accounts.",
        )),
        "approvals" | "approval" | "permissions" | "security" => Err(bad(
            "Not changed. Only the user can change approvals and security, in Settings > Agent Permissions.",
        )),
        "pairing" | "devices" => Err(bad(
            "Not changed. Only the user can pair devices, in Settings > Devices.",
        )),
        _ => Err(bad(format!(
            "No Control panel switch is called \"{}\". Use one of: {}.",
            name.trim(),
            SWITCHES.map(|s| s.name).join(", ")
        ))),
    }
}

/// Why the coordinator may not make this change itself, or `None`. `is_on` is what it would become.
fn refusal(switch: &Switch, to: Option<bool>, is_on: bool, changes: &[Change]) -> Option<String> {
    let page = "Control panel > Playbook";
    if switch.guard && to != Some(true) {
        return Some(format!(
            "Not changed. \"{}\" keeps the coordinator in check, so only the user can turn it off, in {page}. {PROPOSE}",
            switch.label
        ));
    }
    let turned_back = changes
        .iter()
        .rev()
        .find(|change| change.setting == switch.key && change.is_on == is_on)
        .is_some_and(|last| last.undone_by == BY_USER);
    turned_back.then(|| {
        format!(
            "Not changed. The user turned {} back {}, so only they can turn it {} again, in {page}. {PROPOSE}",
            switch.label,
            on_off(!is_on),
            on_off(is_on)
        )
    })
}

/// Who is changing the panel: the user (their app or own terminal), or the coordinator itself.
pub(super) fn author(own: bool) -> &'static str {
    if own {
        BY_USER
    } else {
        BY_COORDINATOR
    }
}

/// What `set` and `undo` did, before the caller writes it.
pub(super) struct Applied {
    pub config: Config,
    pub answer: Value,
    pub changed: bool,
    switch: &'static Switch,
    is_on: bool,
}

pub(super) fn set(
    db: &Connection,
    k: &SessionKey,
    config: &Config,
    defaults: &Value,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Applied> {
    let given = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let switch = find_switch(given("setting"))?;
    let to = match given("value").to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        "default" => None,
        _ => {
            return Err(bad(format!(
                "Say on, off or default: ghostex coordinator panel set {} on",
                switch.name
            )))
        }
    };
    apply(db, k, config, defaults, switch, to, own, None)
}

pub(super) fn undo(
    db: &Connection,
    k: &SessionKey,
    config: &Config,
    defaults: &Value,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Applied> {
    let changes = read_changes(db, k)?;
    let stands = |change: &&Change| {
        SWITCHES
            .iter()
            .find(|s| s.key == change.setting)
            .and_then(|switch| standing(&changes, switch, config))
            .is_some_and(|last| last.number == change.number)
    };
    let number = params.get("number").and_then(Value::as_u64);
    let change = match number {
        Some(number) => changes
            .iter()
            .find(|change| change.number == number)
            .ok_or_else(|| {
                bad(format!(
                    "There is no change {number}. `ghostex coordinator panel changes` lists them."
                ))
            })
            .and_then(|change| {
                if !own && change.by == BY_USER {
                    return Err(bad(format!(
                        "The user made change {number}, so only they can undo it."
                    )));
                }
                stands(&change).then_some(change).ok_or_else(|| {
                    bad(format!(
                        "Change {number} was already undone or replaced by a later one."
                    ))
                })
            })?,
        None => changes
            .iter()
            .rev()
            .filter(|change| own || change.by == BY_COORDINATOR)
            .find(stands)
            .ok_or_else(|| bad("There is no change to undo."))?,
    };
    let switch = SWITCHES
        .iter()
        .find(|s| s.key == change.setting)
        .ok_or_else(|| bad("This setting is no longer in the Control panel."))?;
    apply(
        db,
        k,
        config,
        defaults,
        switch,
        change.from,
        own,
        Some(change.number),
    )
}

#[allow(clippy::too_many_arguments)]
fn apply(
    db: &Connection,
    k: &SessionKey,
    config: &Config,
    defaults: &Value,
    switch: &'static Switch,
    to: Option<bool>,
    own: bool,
    undoes: Option<u64>,
) -> Result<Applied> {
    let from = switch.own(config);
    let was_on = switch.is_on(config, defaults);
    let is_on = to.unwrap_or_else(|| switch.default(defaults));
    // Setting what it already is changes nothing, except going back to following the default.
    let changed = undoes.is_some() || was_on != is_on || (to.is_none() && from.is_some());
    let mut changes = read_changes(db, k)?;
    let mut next = config.clone();
    let mut answer = json!({
        "setting": switch.name,
        "label": switch.label,
        "value": on_off(is_on),
        "was": on_off(was_on),
        "changed": changed,
        "by": author(own),
        // Taking back a check on the coordinator would turn it off, which is the user's.
        "undoIsTheUsers": switch.guard,
    });
    if changed {
        if !own {
            if let Some(message) = refusal(switch, to, is_on, &changes) {
                return Err(bad(message));
            }
        }
        *switch.slot(&mut next) = to;
        if let Some(number) = undoes {
            for change in changes.iter_mut().filter(|c| c.number == number) {
                change.undone_at = now_iso();
                change.undone_by = author(own).into();
            }
            answer["undone"] = json!(number);
        } else {
            let turned_back = standing(&changes, switch, config)
                .filter(|last| own && last.by == BY_COORDINATOR && was_on != is_on)
                .map(|last| last.number);
            for change in changes
                .iter_mut()
                .filter(|change| Some(change.number) == turned_back)
            {
                change.undone_at = now_iso();
                change.undone_by = BY_USER.into();
            }
            let number = next_number(db, k)?;
            changes.push(Change {
                number,
                at: now_iso(),
                by: author(own).into(),
                setting: switch.key.into(),
                from,
                to,
                was_on,
                is_on,
                ..Change::default()
            });
            answer["number"] = json!(number);
        }
        write_changes(db, k, changes)?;
    }
    Ok(Applied {
        config: next,
        answer,
        changed,
        switch,
        is_on,
    })
}

/// The user saved the panel: every switch they changed is written down, and a coordinator's change
/// they turned back counts as undone by them, so the coordinator can't simply make it again.
/// `each` is false where the save changed everything together, which is one change of its own
/// (control_history.rs).
pub(super) fn note_user_save(
    db: &Connection,
    k: &SessionKey,
    before: &Config,
    after: &Config,
    defaults: &Value,
    suggested: bool,
    each: bool,
) -> Result<()> {
    let mut changes = read_changes(db, k)?;
    let mut number = next_number(db, k)?;
    let mut noted = false;
    for switch in &SWITCHES {
        let (from, to) = (switch.own(before), switch.own(after));
        let (was_on, is_on) = (
            switch.is_on(before, defaults),
            switch.is_on(after, defaults),
        );
        let turned_back = standing(&changes, switch, before)
            .filter(|change| change.by == BY_COORDINATOR && was_on != is_on)
            .map(|change| change.number);
        for change in changes
            .iter_mut()
            .filter(|change| Some(change.number) == turned_back)
        {
            change.undone_at = now_iso();
            change.undone_by = BY_USER.into();
            noted = true;
        }
        // Setting what it already is changes nothing, except going back to following the default.
        if each && from != to && (was_on != is_on || to.is_none()) {
            changes.push(Change {
                number,
                at: now_iso(),
                by: BY_USER.into(),
                setting: switch.key.into(),
                from,
                to,
                was_on,
                is_on,
                suggested,
                ..Change::default()
            });
            number += 1;
            noted = true;
        }
    }
    if noted {
        write_changes(db, k, changes)?;
    }
    Ok(())
}

/// What happens to the proposal waiting for review after a direct change.
pub(super) enum Pending {
    /// It asked for exactly this change.
    Clear,
    /// It asks for something else: the same proposal, on top of the change.
    Rebase(Value),
    /// It was already out of date.
    Keep,
}

pub(super) fn settle_pending(
    pending: &Value,
    before: &Draft,
    applied: &Applied,
    old_revision: &str,
) -> Pending {
    let Ok(proposed) = serde_json::from_value::<Draft>(pending["draft"].clone()) else {
        return Pending::Keep;
    };
    let switch = applied.switch;
    let fresh = pending["revision"] == old_revision;
    // `fields` is what the proposal named. One made before this existed has none, so its draft is
    // compared: memory notes come and go beside a waiting proposal, so an outdated one may differ.
    let only_this = match pending["fields"].as_array() {
        Some(fields) => fields
            .iter()
            .all(|field| field.as_str() == Some(&format!("config.{}", switch.key))),
        None => {
            let without = |config: &Config| {
                let mut config = config.clone();
                *switch.slot(&mut config) = None;
                json!(config)
            };
            without(&proposed.config) == without(&before.config)
                && proposed.goal == before.goal
                && proposed.instructions == before.instructions
                && (!fresh || proposed.memory == before.memory)
        }
    };
    // One that asks to follow the default is met only by following it, not by the same value now.
    let met = match switch.own(&proposed.config) {
        Some(on) => on == applied.is_on,
        None => switch.own(&applied.config).is_none(),
    };
    if only_this && met {
        return Pending::Clear;
    }
    if !applied.changed || !fresh {
        return Pending::Keep;
    }
    let mut next = proposed.clone();
    // A switch the proposal leaves alone follows the direct change.
    if switch.own(&proposed.config) == switch.own(&before.config) {
        *switch.slot(&mut next.config) = switch.own(&applied.config);
    }
    let mut rebased = pending.clone();
    // As whole as its `base`: a part left out here would count as one it takes away.
    rebased["draft"] = history::whole(&next);
    Pending::Rebase(rebased)
}
