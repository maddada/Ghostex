//! One coordinator's overrides. The shared setup remains the fallback for every unset field.
//! CDXC:CoordinatorControl 2026-12-12 DECISION: Profiles exclude personal memory. Agent
//! edits are proposals (Q23), reviewed against the exact version the agent read, except the
//! harmless switches a coordinator sets itself since 2026-12-24 (control_direct.rs).
use super::{
    control_direct as direct,
    customize::{CoordinatorMode, ResolvedCustomization},
    playbook::{digest, in_write_transaction, read_metadata, write_metadata},
    records::*,
};
use crate::{
    domain::{DomainRepository, DomainStateError as Error},
    server::AppState,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, Error>;
const PROFILES: &str = "coordinatorControl/profiles/v1";
pub(super) fn storage(k: &SessionKey) -> String {
    format!("coordinatorControl/v1/{}/{}", k.0, k.1)
}
fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Rule {
    pub when: String,
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub computer: String,
    /// The models to go on with once the ones before have no room, in order. Saved beside
    /// `config`, never in it (`write_config`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<RuleModel>,
}
/// One more model of a case.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct RuleModel {
    pub agent: String,
    pub model: String,
    pub effort: String,
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Config {
    pub profile: String,
    pub rules: Vec<Rule>,
    pub fallback: Rule,
    pub mode: String,
    pub sections: BTreeMap<String, String>,
    pub extra_rules: Option<String>,
    pub custom_prompt: Option<String>,
    pub worker_rules: Option<String>,
    pub work_items: Option<bool>,
    pub inbox_and_pages: Option<bool>,
    pub auto_heal: Option<bool>,
    pub reminders: Option<bool>,
    pub reply_length_check: Option<bool>,
    pub block_subagents: Option<bool>,
    /// Its workers may use Claude cloud subworkers without being told each time. Saved beside
    /// `config`, never in it (`write_config`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_subworkers: Option<bool>,
    /// Ghostex's own one-line updates in the coordinator's chat (step_lines.rs). Saved beside
    /// `config`, never in it (`write_config`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_lines: Option<bool>,
    /// Fresh-chat rollover, removed on 2026-12-24 (rollover.rs): read so an app that still sends it is not refused (`deny_unknown_fields`), never kept or used.
    #[serde(rename = "freshChatRollover", skip_serializing)]
    _fresh_chat_rollover: serde::de::IgnoredAny,
}
impl Config {
    pub(super) fn customize(&self, c: &mut ResolvedCustomization) {
        if self.mode == "custom" {
            c.mode = CoordinatorMode::Custom
        } else if self.mode == "ghostex" {
            c.mode = CoordinatorMode::Ghostex
        }
        if let Some(v) = &self.custom_prompt {
            c.custom_coordinator_prompt = v.clone()
        }
        if let Some(v) = &self.worker_rules {
            c.worker_rules = v.clone()
        }
        if let Some(v) = &self.extra_rules {
            c.extra_rules = v.clone()
        }
        if let Some(v) = self.work_items {
            c.work_items = v
        }
        if let Some(v) = self.inbox_and_pages {
            c.inbox_and_pages = v
        }
        if let Some(v) = self.auto_heal {
            c.auto_heal = v
        }
        if let Some(v) = self.reminders {
            c.reminders = v;
            c.has_explicit_reminders = true
        }
        if let Some(v) = self.reply_length_check {
            c.reply_length_check = v;
            c.has_explicit_reply_length = true
        }
        if let Some(v) = self.cloud_subworkers {
            c.cloud_subworkers = v
        }
        if let Some(v) = self.block_subagents {
            c.block_subagents = v;
            c.has_explicit_block_subagents = true
        }
    }
    fn validate(&self) -> Result<()> {
        if !matches!(self.mode.as_str(), "" | "ghostex" | "custom")
            || self.profile.chars().count() > 80
            || self.rules.len() > 100
            || self.sections.len() > 64
        {
            return Err(bad("Invalid profile, mode or number of rules."));
        }
        if self.mode == "custom"
            && self
                .custom_prompt
                .as_deref()
                .is_some_and(|s| s.trim().is_empty())
        {
            return Err(bad("Enter a custom coordinator prompt."));
        }
        let mut seen = std::collections::HashSet::new();
        for r in &self.rules {
            let case = r.when.trim().to_lowercase();
            if case.is_empty() || case.len() > 2000 || !seen.insert(case) {
                return Err(bad("Give each case a distinct description."));
            }
        }
        for r in self.rules.iter().chain([&self.fallback]) {
            if (!r.effort.is_empty() && r.model.is_empty())
                || (!r.model.is_empty() && r.agent.is_empty())
                || [&r.model, &r.agent, &r.effort, &r.computer]
                    .iter()
                    .any(|s| s.len() > 512 || s.chars().any(char::is_control))
            {
                return Err(bad("Choose a valid agent, model, effort and computer."));
            }
            if r.then.len() >= super::setup_lineup::MODELS_MAX
                || (r.agent.is_empty() && !r.then.is_empty())
                || r.then.iter().any(|m| {
                    m.agent.is_empty()
                        || [&m.model, &m.agent, &m.effort]
                            .iter()
                            .any(|s| s.len() > 512 || s.chars().any(char::is_control))
                })
            {
                return Err(bad("Choose up to six valid models for a case."));
            }
        }
        if self.sections.values().any(|s| s.trim().is_empty())
            || json!(self).to_string().len() > 100_000
        {
            return Err(bad("Check empty sections or shorten the profile."));
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Draft {
    pub config: Config,
    pub goal: String,
    pub instructions: String,
    pub memory: Vec<String>,
    pub first_request: String,
    /// Generic event-triggered Standing Rules (`generic-model = triggered-rules`, W181). Stored
    /// in `coordinatorStandingRules/v1/<pid>/<sid>`, never inside `row["config"]`, and never
    /// copied into shared profiles. `None` when omitted by an older client or partial draft, in
    /// which case stored rules remain untouched (W218 review M2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing_rules: Option<Vec<super::standing_rules::StandingRule>>,
    /// Project-level shared memory notes (`PM1`, `PM2`, ...) inherited by every coordinator in
    /// the project (MEM-1). `None` when omitted by an older client, leaving shared memory intact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_memory: Option<Vec<String>>,
    /// Project-level shared Standing Rules (`PSR1`, `PSR2`, ...) inherited by every coordinator
    /// in the project (MEM-1). `None` when omitted by an older client, leaving shared rules intact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_standing_rules: Option<Vec<super::standing_rules::StandingRule>>,
}
impl Draft {
    /// `now` is what is saved: a list that is longer than allowed already may stay as long.
    fn parse(v: &Value, now: &Self) -> Result<Self> {
        let mut d: Self = serde_json::from_value(v.clone())
            .map_err(|e| bad(format!("Invalid control panel edit: {e}")))?;
        d.config.validate()?;
        // Left out, not null: a profile never holds them, and an older app doesn't know them.
        if v["config"].get("stepLines").is_none() {
            d.config.step_lines = now.config.step_lines;
        }
        if v["config"].get("cloudSubworkers").is_none() {
            d.config.cloud_subworkers = now.config.cloud_subworkers;
        }
        let config = &mut d.config;
        let sent = v["config"]["rules"].as_array().into_iter().flatten();
        for (rule, sent) in config
            .rules
            .iter_mut()
            .zip(sent)
            .chain([(&mut config.fallback, &v["config"]["fallback"])])
        {
            let kept = now.config.rules.iter().chain([&now.config.fallback]);
            if sent.get("then").is_none() {
                rule.then = kept
                    .filter(|kept| case_name(kept) == case_name(rule) && kept.agent == rule.agent)
                    .find_map(|kept| Some(kept.then.clone()).filter(|then| !then.is_empty()))
                    .unwrap_or_default();
            }
        }
        if let Some(rules) = d.standing_rules.take() {
            let now = now.standing_rules.as_ref().map_or(0, Vec::len);
            d.standing_rules = Some(super::standing_rules::validate_standing_rules(&rules, now)?);
        }
        if let Some(rules) = d.shared_standing_rules.take() {
            d.shared_standing_rules =
                Some(super::standing_rules::validate_standing_rules(&rules, 0)?);
        }
        if let Some(shared) = &d.shared_memory {
            if shared.len() > super::project_shared::PROJECT_SHARED_MEMORY_MAX_NOTES
                || shared.iter().any(|m| {
                    m.trim().is_empty() || m.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS
                })
            {
                return Err(bad(format!(
                    "Shared project memory holds at most {} notes, each 1–{} characters.",
                    super::project_shared::PROJECT_SHARED_MEMORY_MAX_NOTES,
                    COORDINATOR_MEMORY_NOTE_MAX_CHARS
                )));
            }
        }
        if d.goal.chars().count() > COORDINATOR_GOAL_MAX_CHARS
            || d.instructions.chars().count() > COORDINATOR_INSTRUCTIONS_MAX_CHARS
            || d.memory.len() > COORDINATOR_MEMORY_MAX_NOTES.max(now.memory.len())
            || d.memory.iter().any(|m| {
                m.trim().is_empty() || m.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS
            })
            || d.first_request.len() > 16000
        {
            return Err(bad("Check the goal, instructions and opening message lengths. Each memory must be 1–600 characters."));
        }
        Ok(d)
    }
}
/// Puts coordinator `k`'s own controls over the customization of its project.
pub fn apply_controls(
    db: &Connection,
    k: &SessionKey,
    custom: &mut ResolvedCustomization,
) -> Result<()> {
    config(db, k)?.customize(custom);
    Ok(())
}
pub(crate) fn config(db: &Connection, k: &SessionKey) -> Result<Config> {
    let row = read_metadata(db, &storage(k))?;
    let mut config: Config =
        serde_json::from_value(row.get("config").cloned().unwrap_or(json!({})))
            .map_err(|_| bad("Could not read coordinator controls. Reopen the control panel."))?;
    config.cloud_subworkers = row["cloudSubworkers"].as_bool();
    config.step_lines = row["stepLines"].as_bool().or(config.step_lines);
    for rule in config.rules.iter_mut().chain([&mut config.fallback]) {
        if let Some(then) = row[CASE_MODELS].get(case_name(rule)) {
            rule.then = serde_json::from_value(then.clone()).unwrap_or_default();
        }
    }
    Ok(config)
}

/// Where a saved panel keeps the further models of its cases, by the case's own words.
const CASE_MODELS: &str = "caseModels";

/// What a case's further models are saved under; everything else has no words.
fn case_name(rule: &Rule) -> String {
    rule.when.trim().to_lowercase()
}

/// The models of the case `case` (its number, or `default`) of `k`'s panel, and its words.
pub(crate) fn case_models(
    db: &Connection,
    k: &SessionKey,
    case: &str,
) -> Result<(String, Vec<RuleModel>)> {
    let config = config(db, k)?;
    let rule = matching_case(&config, case)?;
    let first = RuleModel {
        agent: rule.agent.clone(),
        model: rule.model.clone(),
        effort: rule.effort.clone(),
    };
    let models = std::iter::once(first)
        .filter(|first| !first.agent.is_empty())
        .chain(rule.then.iter().cloned())
        .collect();
    Ok((rule.when.clone(), models))
}

/// Gives the case with the words `when` (none for everything else) `models`, in order.
pub(crate) fn set_case_models(
    db: &Connection,
    k: &SessionKey,
    when: &str,
    models: &[RuleModel],
) -> Result<()> {
    let mut draft = read(db, k)?;
    let name = when.trim().to_lowercase();
    let config = &mut draft.config;
    let rule = if name.is_empty() {
        &mut config.fallback
    } else {
        config
            .rules
            .iter_mut()
            .find(|rule| case_name(rule) == name)
            .ok_or_else(|| bad("That case is no longer in the Control panel."))?
    };
    let first = models.first().cloned().unwrap_or_default();
    (rule.agent, rule.model, rule.effort) = (first.agent, first.model, first.effort);
    rule.then = models.iter().skip(1).cloned().collect();
    draft.config.validate()?;
    write_config(db, k, &draft.config, &draft.first_request)
}
fn read(db: &Connection, k: &SessionKey) -> Result<Draft> {
    if k.1.is_empty() {
        return Ok(Draft::default());
    }
    let c = read_coordinator(db, &k.0, &k.1)?.ok_or_else(|| bad("Coordinator not found."))?;
    let row = read_metadata(db, &storage(k))?;
    Ok(Draft {
        config: config(db, k)?,
        goal: c.goal,
        instructions: c.instructions,
        memory: c.memory.into_iter().map(|n| n.text).collect(),
        first_request: row["firstRequest"].as_str().unwrap_or_default().into(),
        standing_rules: Some(super::standing_rules::read_standing_rules(db, k)),
        shared_memory: Some(
            super::project_shared::read_shared_memory(db, &k.0)
                .into_iter()
                .map(|n| n.text)
                .collect(),
        ),
        shared_standing_rules: Some(super::project_shared::read_shared_standing_rules(db, &k.0)),
    })
}
pub(crate) fn validate_create(v: &Value) -> Result<Draft> {
    Draft::parse(v, &Draft::default())
}
pub(super) fn save(db: &Connection, k: &SessionKey, d: &Draft) -> Result<()> {
    let _ = save_with_stale_tags(db, k, d, false)?;
    Ok(())
}
fn save_with_stale_tags(
    db: &Connection,
    k: &SessionKey,
    d: &Draft,
    from_proposal: bool,
) -> Result<Vec<(String, String)>> {
    let mut c = read_coordinator(db, &k.0, &k.1)?.ok_or_else(|| bad("Coordinator not found."))?;
    let update = json!({"goal":d.goal,"instructions":d.instructions,"memory":d.memory});
    super::endpoint::apply_update(db, &mut c, update.as_object().unwrap())?;
    write_coordinator(db, &c)?;
    let mut stale_tags: Vec<(String, String)> = if let Some(rules) = &d.standing_rules {
        super::standing_rules::save_owner_standing_rules(db, k, rules.clone(), from_proposal)?
            .1
            .into_iter()
            .map(|tag| (tag, String::new()))
            .collect()
    } else {
        Vec::new()
    };
    if let Some(shared_notes) = &d.shared_memory {
        super::project_shared::save_owner_shared_memory(db, &k.0, shared_notes)?;
    }
    if let Some(shared_rules) = &d.shared_standing_rules {
        let (_, shared_stale) = super::project_shared::save_owner_shared_standing_rules(
            db,
            &k.0,
            shared_rules.clone(),
            from_proposal,
        )?;
        stale_tags.extend(shared_stale);
    }
    write_config(db, k, &d.config, &d.first_request)?;
    Ok(stale_tags)
}

fn stale_confirm_tags_json(stale_tags: Vec<(String, String)>) -> Value {
    Value::Array(
        stale_tags
            .into_iter()
            .map(|(tag, session_id)| json!({ "tag": tag, "sessionId": session_id }))
            .collect(),
    )
}
fn write_config(
    db: &Connection,
    k: &SessionKey,
    config: &Config,
    first_request: &str,
) -> Result<()> {
    let mut payload = json!({
        "config": without_newer_fields(config),
        "firstRequest": first_request,
        "nonce": uuid::Uuid::new_v4().to_string(),
    });
    if let Some(on) = config.cloud_subworkers {
        payload["cloudSubworkers"] = json!(on);
    }
    if let Some(on) = config.step_lines {
        payload["stepLines"] = json!(on);
    }
    let lists: Map<String, Value> = config
        .rules
        .iter()
        .chain([&config.fallback])
        .filter(|rule| !rule.then.is_empty())
        .map(|rule| (case_name(rule), json!(rule.then)))
        .collect();
    if !lists.is_empty() {
        payload[CASE_MODELS] = Value::Object(lists);
    }
    write_metadata(db, &storage(k), &payload)
}

/// `config` as a Ghostex from before 15.1 can read it: `deny_unknown_fields` there refuses all of
/// a `config` that holds one field it doesn't know, and with it the coordinator's panel and status.
fn without_newer_fields(config: &Config) -> Config {
    let mut config = Config {
        cloud_subworkers: None,
        step_lines: None,
        ..config.clone()
    };
    for rule in config.rules.iter_mut().chain([&mut config.fallback]) {
        rule.then.clear();
    }
    config
}
pub(super) fn has_custom_config(db: &Connection, k: &SessionKey) -> bool {
    read_metadata(db, &storage(k))
        .ok()
        .is_some_and(|row| row.get("config").is_some())
}

/// Computes a content fingerprint of `from`'s Control panel config and direct change history
/// without mutating `to`, returning `None` when `from` has no custom Control panel state.
pub(super) fn handoff_fingerprint(db: &Connection, from: &SessionKey) -> Result<Option<String>> {
    let row = read_metadata(db, &storage(from))?;
    let changes_raw = read_metadata(db, &format!("{}/changes", storage(from)))?;
    let has_config = row.get("config").is_some();
    let has_changes = changes_raw
        .get("changes")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());
    if !has_config && !has_changes {
        return Ok(None);
    }
    Ok(Some(super::handoff::handoff_item_fingerprint(&[
        "control",
        &row.to_string(),
        &changes_raw.to_string(),
    ])))
}

/// Copies a coordinator's Control panel settings and direct change history onto a handoff
/// successor while keeping `from` intact until commit so cancel/resume remain lossless.
/// Returns `(had_config, content_fingerprint)`.
pub(super) fn copy_for_handoff(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    dry_run: bool,
) -> Result<(bool, String)> {
    let row = read_metadata(db, &storage(from))?;
    let changes_raw = read_metadata(db, &format!("{}/changes", storage(from)))?;
    let has_config = row.get("config").is_some();
    let has_changes = changes_raw
        .get("changes")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());
    if !has_config && !has_changes {
        return Ok((false, String::new()));
    }
    let fp = super::handoff::handoff_item_fingerprint(&[
        "control",
        &row.to_string(),
        &changes_raw.to_string(),
    ]);
    if !dry_run && from != to {
        if has_config {
            write_metadata(db, &storage(to), &row)?;
        }
        direct::copy_for_handoff(db, from, to)?;
    }
    Ok((true, fp))
}

pub(super) fn carry(db: &Connection, from: &SessionKey, to: &SessionKey) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let row = read_metadata(db, &storage(from))?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [storage(to)])
        .map_err(sql_error)?;
    if row.get("config").is_some() {
        write_metadata(db, &storage(to), &row)?;
    }
    db.execute("DELETE FROM metadata WHERE key = ?1", [storage(from)])
        .map_err(sql_error)?;
    direct::carry(db, from, to)?;
    Ok(())
}
/// The computers a case may name. One the user set to Never is not `available`; `never` says that
/// is the only reason, for the official release installs it still takes (free_computers/rules.rs).
fn computers(
    state: &AppState,
    rules: &crate::free_computers::rules::ComputerRules,
) -> Result<Value> {
    let group = crate::settings_sync::group_view(state)?;
    let main = group.primary.map(|p| p.server_id);
    let local = state.metadata.server_id.clone();
    let mut rows = vec![];
    let mut add = |id: &str, name: &str, available: bool| {
        let never = rules.rule(id, name, id == local) == crate::free_computers::rules::Rule::Never;
        let mut row = json!({"id":id,"name":name,"available":available&&!never});
        if available && never {
            row["never"] = json!(true);
        }
        rows.push(row)
    };
    add(
        &local,
        &crate::connected_computers::this_computer_name(),
        true,
    );
    for c in crate::connected_computers::list() {
        if c.server_id != local {
            add(
                &c.server_id,
                &c.name,
                c.agent_access && c.waiting_message().is_none(),
            )
        }
    }
    rows.sort_by_key(|r| r["id"].as_str().unwrap_or_default().to_owned());
    Ok(json!({"host":local,"main":main,"rows":rows}))
}
/// A case's or `--computer`'s "any free computer".
pub const AUTO_COMPUTER: &str = "auto";
fn text<'a>(v: &'a Map<String, Value>, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim()
}
pub(crate) fn checks(
    paths: &crate::paths::GxserverPaths,
    repo: &DomainRepository<'_>,
    pid: &str,
    sid: &str,
) -> super::ProjectChecks {
    let mut checks = super::project_checks(paths, repo, pid);
    if let Ok(c) = config(repo.connection(), &(pid.into(), sid.into())) {
        if let Some(v) = c.reminders {
            checks.reminders = v
        }
        if let Some(v) = c.reply_length_check {
            checks.reply_length_check = v
        }
    }
    checks
}

pub(crate) fn handle(
    state: &AppState,
    db: &Connection,
    repo: &DomainRepository<'_>,
    params: &Map<String, Value>,
    own: bool,
    caller: Option<(&str, &str)>,
) -> Result<Value> {
    let k = (
        text(params, "projectId").to_owned(),
        text(params, "sessionId").to_owned(),
    );
    let op = text(params, "op");
    let agent = caller == Some((k.0.as_str(), k.1.as_str())) && !k.1.is_empty();
    // CDXC:Coordinators 2026-12-27 WK-5: sibling sessions/coordinators in the same project may
    // inspect another coordinator's Control panel read-only (`show`, `read`, `ruleList`,
    // `changes`) without being able to mutate or propose edits on it.
    let same_project_reader = caller.is_some_and(|(proj, _)| proj == k.0.as_str())
        && !k.1.is_empty()
        && matches!(op, "show" | "read" | "ruleList" | "changes");
    if !own
        && !same_project_reader
        && !(agent
            && matches!(
                op,
                "show"
                    | "stamp"
                    | "resolve"
                    | "propose"
                    | "set"
                    | "undo"
                    | "changes"
                    | "ruleList"
                    | "ruleAdd"
                    | "ruleRemove"
            ))
    {
        if matches!(op, "set" | "undo") {
            return Err(Error {
                code: "forbidden",
                message: "Not changed. A coordinator can only change its own Control panel. The user can change any of them, in that coordinator's Control panel or from their own terminal.".to_string(),
            });
        }
        return Err(Error {
            code: "forbidden",
            message:
                "Only the user can apply changes. A coordinator can propose edits to its own panel."
                    .to_string(),
        });
    }
    // An open panel asks this every few seconds, so it skips the computers and models below.
    if op == "stamp" {
        let row = read_metadata(db, &storage(&k))?;
        let pending = read_metadata(db, &format!("{}/pending", storage(&k)))?;
        let defaults = super::playbook::panel_defaults(db, repo, &state.paths, &k)?;
        let stamp = direct::stamp(&read(db, &k)?, &row, &pending, &defaults, db, &k)?;
        return Ok(json!({ "stamp": stamp }));
    }
    let agents = super::settings::agents_here(repo)?;
    let (setup, stored) = super::settings::shared_setup_as_saved(db, &agents)?;
    let machines = computers(state, &setup.rules)?;
    let mut shared = super::settings::setup_view(&setup, stored.as_ref());
    // Setup::to_json stamps each read. Only effective values should invalidate an open editor.
    if let Some(m) = shared.as_object_mut() {
        m.remove("updatedAt");
    }
    let lineup = super::settings::lineup_view(&agents, true);
    let run = |db: &Connection| {
        let current = read(db, &k)?;
        let mut profiles = read_metadata(db, PROFILES)?;
        let row = read_metadata(db, &storage(&k))?;
        let defaults = super::playbook::panel_defaults(db, repo, &state.paths, &k)?;
        let revision = |draft: &Draft, row: &Value| {
            digest(&json!([draft, row["nonce"], machines, shared, defaults, lineup]).to_string())
        };
        let rev = revision(&current, &row);
        let check = || {
            if text(params, "revision") != rev {
                Err(bad("The coordinator, rules or computers changed. Reload and review the latest settings."))
            } else {
                Ok(())
            }
        };
        let pending_key = format!("{}/pending", storage(&k));
        let pending = read_metadata(db, &pending_key)?;
        match op {
            "resolve" => {
                if let Some(number) = super::work::item_number_of(text(params, "item"))
                    .filter(|_| params.get("newThread") != Some(&Value::Bool(true)))
                {
                    if let Some(item) = super::work::list_work_items(db, &k)?
                        .into_iter()
                        .find(|w| w.number == number && !w.threads.is_empty())
                    {
                        let threads = item
                            .threads
                            .iter()
                            .map(|t| {
                                format!(
                                    "{}:{}:{}",
                                    if t.server_id.is_empty() {
                                        state.metadata.server_id.as_str()
                                    } else {
                                        t.server_id.as_str()
                                    },
                                    t.project_id,
                                    t.session_id
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(bad(format!("W{number} already has {threads}. Continue there with ghostex agents send, including an approved design’s implementation. If unavailable, wait or ask once. Use --new-thread only for a separate assignment or requested handoff.")));
                    }
                }
                let picked = resolve(&current.config, &machines, &rev, params)?;
                // The user's rule for that computer, with what it said last (`start-thread` asks
                // it first).
                let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
                let refused = crate::free_computers::refusal_for(
                    state,
                    picked["computer"]["id"].as_str().unwrap_or_default(),
                    picked["computer"]["name"].as_str().unwrap_or_default(),
                    crate::free_computers::rules::Claim {
                        light: flag("light"),
                        release_install: flag("releaseInstall"),
                    },
                );
                return match refused.filter(|_| picked["auto"] != true) {
                    Some(message) => Err(bad(message)),
                    None => Ok(picked),
                };
            }
            "show" | "read" => {}
            "changes" => {
                return Ok(json!({"changes": direct::changes_view(db, &k, &current.config)?}));
            }
            "set" | "undo" if !k.1.is_empty() => {
                let apply = if op == "set" {
                    direct::set
                } else {
                    direct::undo
                };
                let applied = apply(db, &k, &current.config, &defaults, params, own)?;
                if applied.changed {
                    write_config(db, &k, &applied.config, &current.first_request)?;
                    if op == "set" && !own {
                        crate::agent_controls::note_panel_switch(state, db, &k, &applied.answer);
                    }
                }
                let mut answer = applied.answer.clone();
                match direct::settle_pending(&pending, &current, &applied, &rev) {
                    direct::Pending::Clear => {
                        write_metadata(db, &pending_key, &json!({}))?;
                        answer["clearedProposal"] = json!(true);
                    }
                    direct::Pending::Rebase(mut proposal) => {
                        let row = read_metadata(db, &storage(&k))?;
                        proposal["revision"] = json!(revision(&read(db, &k)?, &row));
                        write_metadata(db, &pending_key, &proposal)?;
                    }
                    direct::Pending::Keep => {}
                }
                return Ok(answer);
            }
            "ruleList" => {
                let shared_rules = super::project_shared::read_shared_standing_rules(db, &k.0);
                let shared_rev = super::project_shared::shared_rules_revision_of(&shared_rules);
                return Ok(json!({
                    "rules": super::standing_rules::read_standing_rules(db, &k),
                    "sharedRules": shared_rules,
                    "sharedRulesRevision": shared_rev,
                    "hardGuards": super::standing_rules::STANDING_RULE_HARD_GUARDS,
                }));
            }
            "ruleAdd" if !k.1.is_empty() => {
                let when = super::standing_rules::RuleTrigger::parse(text(params, "when"))?;
                let rule_text = text(params, "text");
                let is_shared = params.get("shared").and_then(Value::as_bool) == Some(true);
                let (rule, needs_confirm) = if is_shared {
                    super::project_shared::add_shared_standing_rule(db, &k.0, when, rule_text, own)?
                } else {
                    super::standing_rules::add_standing_rule(db, &k, when, rule_text, own)?
                };
                return Ok(json!({
                    "rule": rule,
                    "shared": is_shared,
                    "needsConfirm": needs_confirm,
                    "active": !needs_confirm,
                }));
            }
            "ruleRemove" if !k.1.is_empty() => {
                let selector = text(params, "id");
                let is_shared = params.get("shared").and_then(Value::as_bool) == Some(true)
                    || selector.to_ascii_uppercase().starts_with("PSR");
                let removed = if is_shared {
                    super::project_shared::remove_shared_standing_rule(db, &k.0, selector, own)?
                } else {
                    super::standing_rules::remove_standing_rule(db, &k, selector, own)?
                };
                return Ok(json!({
                    "removed": removed,
                    "shared": is_shared,
                }));
            }
            "ruleSave" if own && !k.1.is_empty() => {
                let is_shared = params.get("shared").and_then(Value::as_bool) == Some(true);
                let raw = params
                    .get("rules")
                    .ok_or_else(|| bad("Missing rules list."))?;
                let own_rules = current.standing_rules.as_ref().filter(|_| !is_shared);
                let parsed = super::standing_rules::parse_standing_rules_value(
                    raw,
                    own_rules.map_or(0, Vec::len),
                )?;
                if is_shared {
                    let expected_rev = params
                        .get("expectedRevision")
                        .or_else(|| params.get("sharedStandingRulesRevision"))
                        .and_then(Value::as_str);
                    let (saved, stale_tags, next_rev) =
                        super::project_shared::save_owner_shared_standing_rules_checked(
                            db,
                            &k.0,
                            parsed,
                            false,
                            expected_rev,
                        )?;
                    return Ok(json!({
                        "rules": saved,
                        "shared": true,
                        "sharedRulesRevision": next_rev,
                        "saved": true,
                        "_staleConfirmTags": stale_confirm_tags_json(stale_tags),
                    }));
                }
                let (saved, stale_tags) =
                    super::standing_rules::save_owner_standing_rules(db, &k, parsed, false)?;
                let stale_pairs: Vec<(String, String)> = stale_tags
                    .into_iter()
                    .map(|tag| (tag, String::new()))
                    .collect();
                return Ok(json!({
                    "rules": saved,
                    "shared": false,
                    "saved": true,
                    "_staleConfirmTags": stale_confirm_tags_json(stale_pairs),
                }));
            }
            "preview" if own => {
                let d = Draft::parse(
                    params.get("draft").ok_or_else(|| bad("Missing draft."))?,
                    &current,
                )?;
                let mut custom =
                    super::customize::resolve_customization(db, repo, &state.paths, Some(&k.0));
                d.config.customize(&mut custom);
                let worker = super::brief::thread_brief_with_custom(
                    &super::brief::BriefContext {
                        goal: &d.goal,
                        instructions: &d.instructions,
                        worktree: false,
                    },
                    &super::brief::WorkerBriefCustom {
                        custom_mode: custom.mode == super::customize::CoordinatorMode::Custom,
                        worker_rules: &custom.worker_rules,
                        work_items: custom.work_items,
                        inbox_and_pages: custom.inbox_and_pages,
                        owns_ticket: k.1.is_empty() || super::v2_rollout::is_coordinator_v2(db, &k),
                        tells: k.1.is_empty() || super::v2_rollout::is_coordinator_v2(db, &k),
                    },
                    "[Task]",
                );
                return Ok(
                    json!({"worker":worker,"guide":super::playbook::panel_preview(db,repo,&state.paths,&k,&d.config)?}),
                );
            }
            "validate" if own => {
                let d = Draft::parse(
                    params.get("draft").ok_or_else(|| bad("Missing draft."))?,
                    &current,
                )?;
                return Ok(json!({"draft":d}));
            }
            "saveProfile" if own => {
                let name = text(params, "name");
                if name.is_empty() || name.chars().count() > 80 || profiles.get(name).is_some() {
                    return Err(bad("Choose an unused profile name."));
                }
                let mut c = Draft::parse(
                    params.get("draft").ok_or_else(|| bad("Missing draft."))?,
                    &current,
                )?
                .config;
                c.profile = name.into();
                profiles[name] = json!(without_newer_fields(&c));
                write_metadata(db, PROFILES, &profiles)?;
                return Ok(json!({"profiles":profiles}));
            }
            "propose" | "save" if !k.1.is_empty() => {
                check()?;
                let mut value = json!(current);
                let mut fields: Vec<String> = Vec::new();
                if op == "propose" {
                    let patch = params
                        .get("patch")
                        .and_then(Value::as_object)
                        .ok_or_else(|| bad("Supply a JSON object of changed fields."))?;
                    for (key, v) in patch {
                        if key == "standingRules" || key == "sharedStandingRules" {
                            return Err(bad(
                                "Use `ghostex coordinator rule add [--shared]` to propose a standing rule so the user gets a 1-click confirmation card.",
                            ));
                        }
                        if key == "config" {
                            let map = v
                                .as_object()
                                .ok_or_else(|| bad("config must be an object."))?;
                            fields.extend(map.keys().map(|name| format!("config.{name}")));
                            value["config"].as_object_mut().unwrap().extend(map.clone())
                        } else {
                            fields.push(key.clone());
                            value[key] = v.clone()
                        }
                    }
                } else if own {
                    value = params
                        .get("draft")
                        .cloned()
                        .ok_or_else(|| bad("Missing draft."))?
                } else {
                    return Err(bad("Review required."));
                }
                let mut next = Draft::parse(&value, &current)?;
                if next.first_request != current.first_request {
                    return Err(bad("The opening message has already been sent."));
                }
                if op == "propose" {
                    if pending["revision"] == rev {
                        return Err(bad("A change already awaits review in the control panel."));
                    }
                    if let Some(rules) = next.standing_rules.as_mut() {
                        super::standing_rules::sanitize_agent_proposed_rules(db, &k, rules);
                    }
                    if let Some(rules) = next.shared_standing_rules.as_mut() {
                        super::project_shared::sanitize_agent_proposed_shared_rules(
                            db, &k.0, rules,
                        );
                    }
                    let id = uuid::Uuid::new_v4().to_string();
                    write_metadata(
                        db,
                        &pending_key,
                        &json!({"id":id,"revision":rev,"draft":next,"fields":fields}),
                    )?;
                    return Ok(
                        json!({"pending":id,"message":"Awaiting user review in Control panel. Nothing applied."}),
                    );
                }
                if pending["id"].is_string() && pending["revision"] != rev {
                    return Err(bad("Dismiss the outdated proposal first."));
                }
                let proposal_id = text(params, "proposalId");
                if proposal_id != pending["id"].as_str().unwrap_or_default() {
                    return Err(bad("The pending edit changed. Refresh the panel."));
                }
                let stale_tags = save_with_stale_tags(db, &k, &next, !proposal_id.is_empty())?;
                direct::note_user_save(db, &k, &current.config, &next.config, &defaults)?;
                write_metadata(db, &pending_key, &json!({}))?;
                let saved_row = read_metadata(db, &storage(&k))?;
                let saved_draft = read(db, &k)?;
                let next_rev = revision(&saved_draft, &saved_row);
                let next_stamp =
                    direct::stamp(&saved_draft, &saved_row, &json!({}), &defaults, db, &k)?;
                return Ok(json!({
                    "saved": true,
                    "_staleConfirmTags": stale_confirm_tags_json(stale_tags),
                    "draft": saved_draft,
                    "revision": next_rev,
                    "stamp": next_stamp,
                }));
            }
            "dismiss" if own && !k.1.is_empty() => {
                check()?;
                if pending["id"] != text(params, "proposalId") {
                    return Err(bad("Reload the latest proposal."));
                }
                write_metadata(db, &pending_key, &json!({}))?;
                let next_stamp = direct::stamp(&current, &row, &json!({}), &defaults, db, &k)?;
                return Ok(json!({"dismissed": true, "stamp": next_stamp}));
            }
            _ => return Err(bad("Unknown or unavailable control panel action.")),
        }
        let mut response = json!({
            "draft": current,
            "revision": rev,
            "computers": machines,
            "shared": shared,
            "pending": pending,
            "agents": lineup,
            "hardGuards": super::standing_rules::STANDING_RULE_HARD_GUARDS,
            "settings": direct::settings_view(&current.config, &defaults),
            "changes": direct::changes_view(db, &k, &current.config)?,
        });
        if !k.1.is_empty() {
            response["stamp"] = json!(direct::stamp(&current, &row, &pending, &defaults, db, &k)?);
        }
        if own {
            response["profiles"] = profiles;
            response["defaults"] = defaults;
        }
        Ok(response)
    };
    // Before the read, so the revision it returns already counts the new card's tag.
    // Skip for read-only sibling coordinator inspections so a sibling read never mutates the
    // target coordinator's board or rule store (WK-5).
    if !same_project_reader && matches!(op, "read" | "show" | "ruleList") {
        post_missing_confirm_cards(state, db, repo, &k);
    }
    let mut answer = if matches!(
        op,
        "read" | "show" | "changes" | "resolve" | "preview" | "validate" | "ruleList"
    ) {
        run(db)?
    } else {
        in_write_transaction(db, run)?
    };
    // Post-transaction Inbox/chat 1-click confirmation card management (`smart-confirm`, W181).
    if op == "ruleAdd" && answer["needsConfirm"] == true {
        let rule_id = text_of(&answer["rule"]["id"]);
        let is_shared = answer["shared"] == true;
        match post_confirm_card(state, db, repo, &k, &rule_id, is_shared) {
            Ok((tag, confirm_session_id, already_existed)) => {
                answer["confirmTag"] = json!(tag);
                answer["rule"]["confirmTag"] = json!(tag);
                if is_shared {
                    let sid = if confirm_session_id.is_empty() {
                        k.1.as_str()
                    } else {
                        confirm_session_id.as_str()
                    };
                    answer["rule"]["confirmSessionId"] = json!(sid);
                }
                answer["message"] = json!(if already_existed {
                    "Confirmation card is already open in chat and Inbox. Rule activates once the user clicks Confirm rule."
                } else {
                    "Confirmation card posted in chat and Inbox. Rule activates once the user clicks Confirm rule."
                });
            }
            Err(error) => {
                answer["confirmError"] = json!(error.message);
                answer["message"] = json!(
                    "Rule saved as pending, but its confirmation card could not be posted. Add the same rule again to retry."
                );
            }
        }
    } else if op == "ruleRemove" {
        if let Some(tag) = answer["removed"]["confirmTag"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            let target_sid = if answer["shared"] == true {
                answer["removed"]["confirmSessionId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(k.1.as_str())
            } else {
                k.1.as_str()
            };
            let _ =
                crate::session_needs_you::drop_ghostex_item(state, db, repo, &k.0, target_sid, tag);
        }
    } else if let Some(obj) = answer.as_object_mut() {
        if let Some(stale) = obj.remove("_staleConfirmTags") {
            for entry in stale.as_array().into_iter().flatten() {
                if let Some(tag) = entry.as_str().filter(|s| !s.is_empty()) {
                    let _ = crate::session_needs_you::drop_ghostex_item(
                        state, db, repo, &k.0, &k.1, tag,
                    );
                } else if let Some(tag) = entry
                    .get("tag")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let target_sid = entry
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(k.1.as_str());
                    let _ = crate::session_needs_you::drop_ghostex_item(
                        state, db, repo, &k.0, target_sid, tag,
                    );
                }
            }
        }
    }
    Ok(answer)
}
fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// Posts the "Save standing rule?" card of a pending rule and records its tag on the rule, or
/// returns `(tag, confirm_session_id, already_existed)` of the card it already has.
fn post_confirm_card(
    state: &AppState,
    db: &Connection,
    repo: &DomainRepository<'_>,
    k: &SessionKey,
    rule_id: &str,
    shared: bool,
) -> Result<(String, String, bool)> {
    // Two requests at once must not post two cards for one rule.
    static POSTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _posting = POSTING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let rules = if shared {
        super::project_shared::read_shared_standing_rules(db, &k.0)
    } else {
        super::standing_rules::read_standing_rules(db, k)
    };
    let rule = rules
        .into_iter()
        .find(|rule| !rule.confirmed && rule.id == rule_id)
        .ok_or_else(|| bad("This standing rule no longer waits for confirmation."))?;
    if !rule.confirm_tag.is_empty() {
        return Ok((rule.confirm_tag, rule.confirm_session_id, true));
    }
    let tag = crate::session_needs_you::add_ghostex_question_item(
        state,
        db,
        repo,
        &k.0,
        &k.1,
        "Save standing rule?",
        &super::standing_rules::confirm_card_detail_for(&rule, shared),
        &["Confirm rule", "Reject"],
        "Confirm rule",
    )?;
    if shared {
        super::project_shared::attach_shared_confirm_tag(db, &k.0, &k.1, rule_id, &tag);
        Ok((tag, k.1.clone(), false))
    } else {
        super::standing_rules::attach_confirm_tag(db, k, rule_id, &tag);
        Ok((tag, String::new(), false))
    }
}

/// Posts the card of every pending rule that has none: one refused by 13.7.0 and older (#1884),
/// or carried onto a restored coordinator. A failure leaves the rule as it is for the next read.
fn post_missing_confirm_cards(
    state: &AppState,
    db: &Connection,
    repo: &DomainRepository<'_>,
    k: &SessionKey,
) {
    for rule in super::standing_rules::read_standing_rules(db, k) {
        if !rule.confirmed && rule.confirm_tag.is_empty() {
            let _ = post_confirm_card(state, db, repo, k, &rule.id, false);
        }
    }
    if !k.0.is_empty() && !k.1.is_empty() {
        for rule in super::project_shared::read_shared_standing_rules(db, &k.0) {
            if !rule.confirmed && rule.confirm_tag.is_empty() {
                let _ = post_confirm_card(state, db, repo, k, &rule.id, true);
            }
        }
    }
}

fn resolve(c: &Config, machines: &Value, rev: &str, p: &Map<String, Value>) -> Result<Value> {
    let case = text(p, "rule");
    let inherited = c.rules.is_empty() && case.is_empty();
    if (!inherited || !text(p, "revision").is_empty()) && text(p, "revision") != rev {
        return Err(bad("Read ghostex coordinator panel show before starting work. Pass its --revision and --rule <number|default>."));
    }
    let rule = matching_case(c, case)?;
    let model = if rule.agent.is_empty() {
        &c.fallback
    } else {
        rule
    };
    // Any free computer: the CLI picks one from the readings and asks again with its id.
    let Some(target) = picked_computer(c, rule, machines, p)? else {
        return Ok(
            json!({"revision":rev,"rule":rule.when,"agent":model.agent,"model":model.model,"effort":model.effort,"then":model.then,"computer":{"id":AUTO_COMPUTER,"name":"Any free computer"},"local":false,"auto":true}),
        );
    };
    Ok(
        json!({"revision":rev,"rule":rule.when,"agent":model.agent,"model":model.model,"effort":model.effort,"then":model.then,"computer":target,"local":target["id"]==machines["host"]}),
    )
}

/// The case `--rule` names: its number, or `default` (also what no case at all means).
fn matching_case<'a>(c: &'a Config, case: &str) -> Result<&'a Rule> {
    if case == "default" || c.rules.is_empty() && case.is_empty() {
        return Ok(&c.fallback);
    }
    case.parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| c.rules.get(i))
        .ok_or_else(|| bad("Choose the first matching case by number or --rule default."))
}

/// The row of `machines` a thread starts on: `--computer`'s, else the case's; `None` for any free
/// computer.
fn picked_computer<'a>(
    c: &Config,
    rule: &Rule,
    machines: &'a Value,
    p: &Map<String, Value>,
) -> Result<Option<&'a Value>> {
    let computer = if !text(p, "computer").is_empty() {
        text(p, "computer")
    } else if rule.computer.is_empty() {
        &c.fallback.computer
    } else {
        &rule.computer
    };
    if computer == AUTO_COMPUTER {
        return Ok(None);
    }
    let id = match computer {
        "" | "default" => machines["host"].as_str(),
        "main" => machines["main"].as_str(),
        s => Some(s),
    }
    .ok_or_else(|| bad("No Main machine is set in Ghostex."))?;
    let rows = machines["rows"].as_array().unwrap();
    let target = rows
        .iter()
        .find(|v| v["id"] == id)
        .or_else(|| {
            if text(p, "computer").is_empty() {
                return None;
            }
            let mut matches = rows.iter().filter(|v| {
                v["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(id))
            });
            let first = matches.next();
            if matches.next().is_some() {
                None
            } else {
                first
            }
        })
        .ok_or_else(|| {
            bad(format!(
                "Computer {id} is offline or unavailable. No thread started."
            ))
        })?;
    let install = p.get("releaseInstall").and_then(Value::as_bool) == Some(true);
    if target["available"] != true && target["never"] == true && !install {
        return Err(bad(format!(
            "Not started. {} is set to Never.",
            text_of(&target["name"])
        )));
    }
    if target["available"] != true && target["never"] != true {
        return Err(bad(format!(
            "{} is unavailable or not allowed for workers.",
            target["name"]
        )));
    }
    Ok(Some(target))
}

/// The computer a `start-thread` with this `--rule` and `--computer` (`params`' `rule` and
/// `computer`) starts its thread on, as `{ id, name }` and whether it is this one. `None` for any
/// free computer. What a permission card's Always allow is tied to (ghostex_tools/scope.rs).
pub(crate) fn start_thread_computer(
    state: &AppState,
    repo: &DomainRepository<'_>,
    k: &SessionKey,
    params: &Map<String, Value>,
) -> Result<Option<(Value, bool)>> {
    let db = repo.connection();
    let agents = super::settings::agents_here(repo)?;
    let (setup, _) = super::settings::shared_setup_as_saved(db, &agents)?;
    let machines = computers(state, &setup.rules)?;
    let config = config(db, k)?;
    let rule = matching_case(&config, text(params, "rule"))?;
    let target = picked_computer(&config, rule, &machines, params)?;
    Ok(target.map(|target| (target.clone(), target["id"] == machines["host"])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fields of `Config` in 15.0.2, which refuses any other.
    const KNOWN_IN_15_0: [&str; 14] = [
        "profile",
        "rules",
        "fallback",
        "mode",
        "sections",
        "extraRules",
        "customPrompt",
        "workerRules",
        "workItems",
        "inboxAndPages",
        "autoHeal",
        "reminders",
        "replyLengthCheck",
        "blockSubagents",
    ];

    #[test]
    fn a_saved_panel_can_be_read_by_an_older_ghostex() {
        let mut db = Connection::open_in_memory().expect("a database");
        crate::storage::run_gxserver_migrations(&mut db).expect("its tables");
        let k: SessionKey = ("P1".into(), "G1".into());
        for choice in [Some(false), Some(true), None] {
            let config = Config {
                reminders: Some(false),
                step_lines: choice,
                cloud_subworkers: choice,
                rules: vec![Rule {
                    when: "Design".into(),
                    agent: "claude".into(),
                    then: vec![RuleModel {
                        agent: "codex".into(),
                        ..RuleModel::default()
                    }],
                    ..Rule::default()
                }],
                ..Config::default()
            };
            write_config(&db, &k, &config, "").expect("saved");
            let row = read_metadata(&db, &storage(&k)).expect("the row");
            for key in row["config"].as_object().expect("a config").keys() {
                assert!(KNOWN_IN_15_0.contains(&key.as_str()), "15.0 refuses {key}");
            }
            let case = row["config"]["rules"][0].as_object().expect("a case");
            assert!(!case.contains_key("then"), "15.0 refuses it");
            let read = super::config(&db, &k).expect("read back");
            assert_eq!((read.step_lines, read.reminders), (choice, Some(false)));
            assert_eq!(read.cloud_subworkers, choice);
            assert_eq!(read.rules[0].then[0].agent, "codex");
        }
    }

    #[test]
    fn a_profile_leaves_the_updates_as_they_are() {
        let now = Draft {
            config: Config {
                step_lines: Some(false),
                ..Config::default()
            },
            ..Draft::default()
        };
        let mut draft = json!(now);
        let after = |draft: &Value| Draft::parse(draft, &now).expect("read").config.step_lines;
        assert_eq!(after(&draft), Some(false));
        draft["config"] = json!(without_newer_fields(&now.config));
        assert_eq!(after(&draft), Some(false), "a profile does not hold it");
        draft["config"]["stepLines"] = Value::Null;
        assert_eq!(after(&draft), None, "back to the default");
    }
}
