//! One coordinator's overrides. The shared setup remains the fallback for every unset field.
//! CDXC:CoordinatorControl 2026-12-12 DECISION: Profiles exclude personal memory. Agent
//! edits are proposals (Q23), reviewed against the exact version the agent read, except the
//! harmless switches a coordinator sets itself since 2026-12-24 (control_direct.rs). The user's own
//! edits count at once and can be undone since 2027-01-02 (control_history.rs); what a coordinator
//! suggests still waits for them.
use super::{
    control_direct as direct, control_history as history,
    customize::{CoordinatorMode, ResolvedCustomization},
    kinds::{self, Kind},
    playbook::{digest, in_write_transaction, read_metadata, write_metadata},
    records::*,
    setup_lineup::{Agent, Pick, Setup, KINDS, MODELS_MAX},
};
use crate::{
    domain::{DomainRepository, DomainStateError as Error},
    server::AppState,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
type Result<T> = std::result::Result<T, Error>;
const PROFILES: &str = "coordinatorControl/profiles/v1";
pub(super) fn storage(k: &SessionKey) -> String {
    format!("coordinatorControl/v1/{}/{}", k.0, k.1)
}
fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}
/// A case, as the Control panel had them before kinds of work. An older Ghostex or app still reads
/// and writes them: [`Config::rules`] mirrors the kinds that are only in this coordinator.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq)]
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
/// What this coordinator has instead of Settings' When usage runs low.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LowUsage {
    pub carry_on: Option<bool>,
    /// One of `LOW_USAGE_CHOICES` (settings.rs).
    pub choice: Option<String>,
    pub other_agent: Option<String>,
}
/// What this coordinator has instead of Settings' rule for one computer.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ComputerRule {
    pub name: String,
    /// `always`, `away` or `never`.
    pub rule: String,
}
/// The rows of Settings > Coordinators this coordinator has changed, and its own kinds of work
/// (CDXC:Coordinators 2027-01-02 DECISION in kinds.rs). Saved beside `config`, never in it.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct OwnRows {
    work: Vec<Kind>,
    low_usage: LowUsage,
    computer_rules: BTreeMap<String, ComputerRule>,
    continue_workers: Option<bool>,
    close_finished: Option<bool>,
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
    /// The changed and the own kinds of work ([`OwnRows`], as the four below).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work: Vec<Kind>,
    #[serde(skip_serializing_if = "is_default")]
    pub low_usage: LowUsage,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub computer_rules: BTreeMap<String, ComputerRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continue_workers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_finished: Option<bool>,
    /// Fresh-chat rollover, removed on 2026-12-24 (rollover.rs): read so an app that still sends it is not refused (`deny_unknown_fields`), never kept or used.
    #[serde(rename = "freshChatRollover", skip_serializing)]
    _fresh_chat_rollover: serde::de::IgnoredAny,
}
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}
impl Config {
    /// The kinds of work that are only in this coordinator, in the order they are tried.
    pub(super) fn only_here(&self) -> impl Iterator<Item = &Kind> {
        self.work.iter().filter(|kind| kind.only)
    }

    /// `setup`, the shared one, with what this coordinator has instead.
    pub(super) fn over(&self, mut setup: Setup, agents: &[Agent], follow: bool) -> Setup {
        setup.with_rows(&self.work, agents, follow);
        if let Some(on) = self.low_usage.carry_on {
            setup.carry_on = on;
        }
        setup.low_usage_instead(
            self.low_usage.choice.as_deref(),
            self.low_usage
                .other_agent
                .as_deref()
                .and_then(|id| super::setup_lineup::find_agent(agents, id)),
        );
        for (id, row) in &self.computer_rules {
            if let Some(rule) = crate::free_computers::rules::Rule::from_word(&row.rule) {
                let row = (row.name.clone(), rule);
                setup.rules.by_id.insert(id.clone(), row);
            }
        }
        setup
    }

    /// The kinds of work of an edit: its `work`, or what an older app changed in `rules` and
    /// `fallback`, which carries `work` along as it got it, or not at all.
    fn rows_from(&mut self, sent: &Value, now: &Config) {
        let untouched = sent.get("work").is_none_or(|work| *work == json!(now.work));
        if !untouched {
            self.mirror_cases();
            return;
        }
        let mut before = now.clone();
        before.mirror_cases();
        // An app that doesn't know further models sends its cases without them.
        for (rule, sent) in self
            .rules
            .iter_mut()
            .zip(sent["rules"].as_array().into_iter().flatten())
        {
            if sent.get("then").is_none() {
                rule.then = before
                    .rules
                    .iter()
                    .find(|kept| case_name(kept) == case_name(rule) && kept.agent == rule.agent)
                    .map(|kept| kept.then.clone())
                    .unwrap_or_default();
            }
        }
        self.work = now.work.clone();
        if self.rules == before.rules && self.fallback == Rule::default() {
            self.mirror_cases();
        } else {
            self.take_cases();
        }
    }

    fn own_rows(&self) -> OwnRows {
        OwnRows {
            work: self.work.clone(),
            low_usage: self.low_usage.clone(),
            computer_rules: self.computer_rules.clone(),
            continue_workers: self.continue_workers,
            close_finished: self.close_finished,
        }
    }

    /// Whether anything about the models differs from Settings.
    pub(super) fn has_own_models(&self) -> bool {
        !self.work.is_empty()
            || self.low_usage != LowUsage::default()
            || !self.computer_rules.is_empty()
    }
    pub(super) fn has_own_rows(&self) -> bool {
        self.has_own_models() || self.continue_workers.is_some() || self.close_finished.is_some()
    }

    /// Gives the models the names this computer's agents have for them.
    fn name_models(&mut self, agents: &[Agent]) {
        for kind in &mut self.work {
            kind.models = std::mem::take(&mut kind.models)
                .into_iter()
                .map(|pick| super::setup_lineup::on_lineup(agents, pick, false))
                .collect();
        }
    }

    /// Writes down the cases an older Ghostex or app reads.
    fn mirror_cases(&mut self) {
        self.fallback = Rule::default();
        self.rules = self.only_here().map(case_of).collect();
    }

    /// Takes over `rules` and `fallback` as an older Ghostex or app has them: each case is a kind
    /// of work only here, and Everything else what the three fixed kinds use here. `work` keeps
    /// what those don't say.
    fn take_cases(&mut self) {
        let fallback = std::mem::take(&mut self.fallback);
        let before = std::mem::take(&mut self.work);
        let (only, changed): (Vec<Kind>, Vec<Kind>) =
            before.into_iter().partition(|kind| kind.only);
        self.work = changed;
        // A case named the coordinator's own computer `default`; empty was Everything else's.
        let computer = |own: &str| {
            let named = if own.is_empty() {
                fallback.computer.as_str()
            } else {
                own
            };
            match named {
                "default" => String::new(),
                named => named.to_string(),
            }
        };
        for rule in &self.rules {
            let known = only
                .iter()
                .find(|kind| case_name(&case_of(kind)) == case_name(rule));
            let mut kind = known.cloned().unwrap_or_else(|| {
                Kind::from_case(&rule.when, picks_of(rule), &computer(&rule.computer))
            });
            if known.is_some_and(|known| case_of(known) != *rule) {
                kind.models = picks_of(rule);
                kind.computer = computer(&rule.computer);
            }
            if self.work.iter().any(|other| other.id == kind.id) {
                continue;
            }
            // Two long cases can begin with the same words.
            let name = kind.name.clone();
            let mut number = 2;
            while self
                .work
                .iter()
                .any(|other| other.only && other.name.eq_ignore_ascii_case(&kind.name))
            {
                kind.name = format!("{name} {number}");
                number += 1;
            }
            self.work.push(kind);
        }
        if !fallback.agent.is_empty() || !fallback.computer.is_empty() {
            for (key, ..) in KINDS {
                let mut kind = match self.work.iter().position(|kind| kind.id == key) {
                    Some(at) => self.work.remove(at),
                    None => Kind {
                        id: key.to_string(),
                        ..Kind::default()
                    },
                };
                if !fallback.agent.is_empty() {
                    kind.models = picks_of(&fallback);
                    kind.most_left = false;
                }
                kind.computer = computer("");
                self.work.push(kind);
            }
        }
        self.mirror_cases();
    }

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
    /// Makes an edit of what is saved ready to be saved again (control_history.rs).
    pub(super) fn settle(&mut self) -> Result<()> {
        self.mirror_cases();
        self.validate()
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
        kinds::validate_list(&self.work, true)?;
        let low = &self.low_usage;
        if low
            .choice
            .as_deref()
            .is_some_and(|choice| !super::settings::LOW_USAGE_CHOICES.contains(&choice))
            || low.other_agent.as_ref().is_some_and(|id| id.len() > 512)
            || self.computer_rules.len() > 200
            || self.computer_rules.iter().any(|(id, row)| {
                id.is_empty()
                    || id.len() > 512
                    || row.name.len() > 512
                    || crate::free_computers::rules::Rule::from_word(&row.rule).is_none()
            })
        {
            return Err(bad(
                "Choose what happens when usage runs low and when each computer may be used.",
            ));
        }
        // Count the coordinator's cases once. The older app's rules are a mirror of work.
        let mut size = json!(self);
        if let Some(fields) = size.as_object_mut().filter(|_| !self.work.is_empty()) {
            fields.remove("rules");
        }
        if self.sections.values().any(|s| s.trim().is_empty()) || size.to_string().len() > 100_000 {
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
        // Left out, not null: a profile never holds them, and an older app doesn't know them.
        if v["config"].get("stepLines").is_none() {
            d.config.step_lines = now.config.step_lines;
        }
        if v["config"].get("cloudSubworkers").is_none() {
            d.config.cloud_subworkers = now.config.cloud_subworkers;
        }
        let sent = &v["config"];
        let missing = |key: &str| sent.get(key).is_none();
        if missing("lowUsage") {
            d.config.low_usage = now.config.low_usage.clone();
        }
        if missing("computerRules") {
            d.config.computer_rules = now.config.computer_rules.clone();
        }
        if missing("continueWorkers") {
            d.config.continue_workers = now.config.continue_workers;
        }
        if missing("closeFinished") {
            d.config.close_finished = now.config.close_finished;
        }
        d.config.rows_from(sent, &now.config);
        d.config.validate()?;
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
    let row = super::setup::read_part(db, &storage(k))?.unwrap_or_else(|| json!({}));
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
    match serde_json::from_value::<OwnRows>(row[OWN_ROWS].clone()) {
        Ok(own) => {
            config.work = own.work;
            config.low_usage = own.low_usage;
            config.computer_rules = own.computer_rules;
            config.continue_workers = own.continue_workers;
            config.close_finished = own.close_finished;
            config.mirror_cases();
        }
        // Saved by a Ghostex from before kinds of work.
        Err(_) if row.get(OWN_ROWS).is_none() => config.take_cases(),
        Err(_) => return Err(bad("Could not read the coordinator’s settings.")),
    }
    Ok(config)
}

/// When a coordinator may use each computer instead of what Settings says, by server id, with the
/// computer's name; empty for any other session.
pub(crate) fn computer_rules(
    db: &Connection,
    k: &SessionKey,
) -> Result<BTreeMap<String, (String, crate::free_computers::rules::Rule)>> {
    if read_coordinator(db, &k.0, &k.1)?.is_none() {
        return Ok(BTreeMap::new());
    }
    let rules = config(db, k)?.computer_rules;
    rules
        .into_iter()
        .map(|(id, row)| {
            let rule = crate::free_computers::rules::Rule::from_word(&row.rule)
                .ok_or_else(|| bad("Could not read the coordinator’s computer rule."))?;
            Ok((id, (row.name, rule)))
        })
        .collect()
}

/// Coordinators overriding Settings. None keeps workers open, a timestamp closes workers
/// finished after this coordinator turned the rule on.
pub(crate) fn close_finished_rules(db: &Connection) -> Result<HashMap<SessionKey, Option<String>>> {
    const AT: &str = "coordinatorControl/v1/";
    let mut statement = db
        .prepare(
            "SELECT key, json_extract(value, '$.ownRows.closeFinished') AS closes,
                    COALESCE(json_extract(value, '$.closeFinishedSince'), updatedAt) FROM metadata
             WHERE key >= ?1 AND key < 'coordinatorControl/v10' AND closes IS NOT NULL",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([AT], |row| {
            let since = if row.get::<_, bool>(1)? {
                Some(row.get::<_, String>(2)?)
            } else {
                None
            };
            Ok((row.get::<_, String>(0)?, since))
        })
        .map_err(sql_error)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, closes)| {
            let (project, session) = key.strip_prefix(AT)?.rsplit_once('/')?;
            Some(((project.to_string(), session.to_string()), closes))
        })
        .collect())
}

/// Whether the coordinator's Control panel says if its workers continue by themselves, `None` when
/// it goes by Settings.
pub(crate) fn continues_workers(db: &Connection, k: &SessionKey) -> Option<bool> {
    config(db, k).ok()?.continue_workers
}

/// Only a successful lookup with no override lets the card change shared Settings.
/// Update just this switch so a concurrent edit to the panel survives.
pub(crate) fn set_continues_workers(db: &Connection, k: &SessionKey, on: bool) -> Result<bool> {
    in_write_transaction(db, |db| write_continues_workers(db, k, on))
}
fn write_continues_workers(db: &Connection, k: &SessionKey, on: bool) -> Result<bool> {
    // The panel's settings alone: this changes nothing else, so nothing else can stand in its way.
    let settings = || -> Result<Draft> {
        Ok(Draft {
            config: config(db, k)?,
            ..Draft::default()
        })
    };
    let before = settings()?;
    let changed = db
        .execute(
            "UPDATE metadata
         SET value = json_set(value, '$.ownRows.continueWorkers', json(?2), '$.nonce', ?3),
             updatedAt = ?4
         WHERE key = ?1 AND json_type(value, '$.ownRows.continueWorkers') IN ('true', 'false')",
            rusqlite::params![
                storage(k),
                on.to_string(),
                uuid::Uuid::new_v4().to_string(),
                now_iso()
            ],
        )
        .map_err(sql_error)?
        != 0;
    if changed {
        note_change(db, k, &before, &settings()?, true)?;
    }
    Ok(changed)
}

/// Writes down a change made from outside the panel.
fn note_change(
    db: &Connection,
    k: &SessionKey,
    before: &Draft,
    after: &Draft,
    own: bool,
) -> Result<()> {
    let author = history::Author {
        own,
        suggested: false,
    };
    history::note(db, k, before, after, &json!({}), author, None)
}

/// A rule the coordinator heard and the user kept on its card counts from now on, so it is on the
/// panel's list of changes too.
pub(super) fn note_kept_rule(
    db: &Connection,
    k: &SessionKey,
    rule: &super::standing_rules::StandingRule,
    shared: bool,
) -> Result<()> {
    let of = |rules: Vec<super::standing_rules::StandingRule>| {
        let mut draft = Draft::default();
        if shared {
            draft.shared_standing_rules = Some(rules);
        } else {
            draft.standing_rules = Some(rules);
        }
        draft
    };
    note_change(db, k, &of(Vec::new()), &of(vec![rule.clone()]), true)
}

/// Where a saved panel keeps its rows of Settings > Coordinators ([`OwnRows`]).
const OWN_ROWS: &str = "ownRows";

/// Where a saved panel keeps the further models of its cases, by the case's own words.
const CASE_MODELS: &str = "caseModels";

/// What a case's further models are saved under; everything else has no words.
fn case_name(rule: &Rule) -> String {
    rule.when.trim().to_lowercase()
}

/// A kind of work that is only here, as the case an older Ghostex or app reads.
fn case_of(kind: &Kind) -> Rule {
    let mut models = kind.models.iter().map(|pick| RuleModel {
        agent: pick.agent.clone(),
        model: pick.model.clone(),
        effort: pick.effort.clone(),
    });
    let first = models.next().unwrap_or_default();
    Rule {
        when: kind.case_words(),
        agent: first.agent,
        model: first.model,
        effort: first.effort,
        computer: kind.computer.clone(),
        then: models.collect(),
    }
}

/// The models of a case.
fn picks_of(rule: &Rule) -> Vec<Pick> {
    std::iter::once((&rule.agent, &rule.model, &rule.effort))
        .chain(
            rule.then
                .iter()
                .map(|next| (&next.agent, &next.model, &next.effort)),
        )
        .filter(|(agent, ..)| !agent.is_empty())
        .take(MODELS_MAX)
        .map(|(agent, model, effort)| Pick {
            agent: agent.clone(),
            model: model.clone(),
            effort: effort.clone(),
            ..Pick::default()
        })
        .collect()
}

/// The models of the kind of work `case` names, one that is only in `k`'s panel, by its number in
/// `panel show` or its name; answers its words too.
pub(crate) fn case_models(
    db: &Connection,
    k: &SessionKey,
    case: &str,
) -> Result<(String, Vec<RuleModel>)> {
    let config = config(db, k)?;
    let kind = only_here_called(&config, case)
        .ok_or_else(|| bad("No kind of work only in this coordinator has that number or name."))?;
    let models = kind
        .models
        .iter()
        .map(|pick| RuleModel {
            agent: pick.agent.clone(),
            model: pick.model.clone(),
            effort: pick.effort.clone(),
        })
        .collect();
    Ok((kind.case_words(), models))
}

fn only_here_called<'a>(config: &'a Config, case: &str) -> Option<&'a Kind> {
    let wanted = case.trim().to_lowercase();
    if let Ok(number) = wanted.parse::<usize>() {
        return config.only_here().nth(number.checked_sub(1)?);
    }
    config.only_here().find(|kind| {
        [&kind.id, &kind.name, &kind.case_words()]
            .iter()
            .any(|text| text.trim().to_lowercase() == wanted)
    })
}

/// What `k`'s panel has of a kind of work, by its id: one that is only there, or its changes to
/// one of Settings.
pub(crate) fn kind_row(db: &Connection, k: &SessionKey, id: &str) -> Result<Option<Kind>> {
    let rows = config(db, k)?.work;
    Ok(rows.into_iter().find(|kind| kind.id == id))
}

/// Saves a change the coordinator asked for and the user said yes to.
fn save_asked(db: &Connection, k: &SessionKey, agents: &[Agent], mut next: Draft) -> Result<()> {
    next.config.settle()?;
    let named = |mut draft: Draft| {
        draft.config.name_models(agents);
        draft
    };
    let before = named(read(db, k)?);
    write_config(db, k, &next.config, &next.first_request)?;
    note_change(db, k, &before, &named(next), false)
}

/// Puts `row` in `k`'s panel over the one with its id, or takes that one out.
pub(crate) fn put_kind_row(
    db: &Connection,
    repo: &DomainRepository<'_>,
    k: &SessionKey,
    id: &str,
    row: Option<Kind>,
) -> Result<()> {
    let agents = super::settings::agents_here(repo)?;
    // One with the read: a save of the panel in between would be taken back.
    in_write_transaction(db, |db| {
        let mut draft = read(db, k)?;
        let rows = &mut draft.config.work;
        let at = rows.iter().position(|kind| kind.id == id);
        match (at, row) {
            (Some(at), Some(row)) => rows[at] = row,
            (Some(at), None) => drop(rows.remove(at)),
            (None, Some(row)) => rows.push(row),
            (None, None) => {}
        }
        save_asked(db, k, &agents, draft)
    })
}

/// Gives the kind of work with the words `when`, one that is only in `k`'s panel, `models`.
pub(crate) fn set_case_models(
    db: &Connection,
    repo: &DomainRepository<'_>,
    k: &SessionKey,
    when: &str,
    models: &[RuleModel],
) -> Result<()> {
    let agents = super::settings::agents_here(repo)?;
    in_write_transaction(db, |db| {
        let mut draft = read(db, k)?;
        let config = &mut draft.config;
        let id = only_here_called(config, when)
            .map(|kind| kind.id.clone())
            .ok_or_else(|| bad("That kind of work is no longer in the Control panel."))?;
        for kind in config.work.iter_mut().filter(|kind| kind.id == id) {
            kind.models = models
                .iter()
                .map(|model| Pick {
                    agent: model.agent.clone(),
                    model: model.model.clone(),
                    effort: model.effort.clone(),
                    ..Pick::default()
                })
                .collect();
        }
        save_asked(db, k, &agents, draft)
    })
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
/// The goal and the instructions before a save from outside the panel (`ghostex coordinator
/// set-goal`, an older phone app), so that it is on the panel's list of changes too.
pub(crate) struct TextsBefore(SessionKey, String, String);

pub(crate) fn texts_before(
    db: &Connection,
    endpoint: &str,
    params: &Map<String, Value>,
) -> Result<Option<TextsBefore>> {
    let changes = params.contains_key("goal") || params.contains_key("instructions");
    if endpoint != "/api/updateCoordinator" || !changes {
        return Ok(None);
    }
    let (project, session) = (text(params, "projectId"), text(params, "sessionId"));
    let now = read_coordinator(db, project, session)?;
    Ok(now.map(|now| TextsBefore(now.key(), now.goal, now.instructions)))
}

impl TextsBefore {
    pub(crate) fn note(self, db: &Connection, own: bool) -> Result<()> {
        let TextsBefore(k, goal, instructions) = self;
        let Some(now) = read_coordinator(db, &k.0, &k.1)? else {
            return Ok(());
        };
        let of = |goal: String, instructions: String| Draft {
            goal,
            instructions,
            ..Draft::default()
        };
        let (before, after) = (of(goal, instructions), of(now.goal, now.instructions));
        note_change(db, &k, &before, &after, own)
    }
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
    if config.has_own_rows() {
        payload[OWN_ROWS] = json!(config.own_rows());
        if config.close_finished == Some(true) {
            let saved = read_metadata(db, &storage(k))?;
            payload["closeFinishedSince"] = saved["closeFinishedSince"]
                .as_str()
                .map_or_else(|| json!(super::records::now_iso()), |since| json!(since));
        }
    }
    let lists: Map<String, Value> = config
        .rules
        .iter()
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
        work: Vec::new(),
        low_usage: LowUsage::default(),
        computer_rules: BTreeMap::new(),
        continue_workers: None,
        close_finished: None,
        ..config.clone()
    };
    for rule in &mut config.rules {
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
    let has_changes = direct::has_changes(&changes_raw);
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
    let has_changes = direct::has_changes(&changes_raw);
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
    // What this coordinator has instead is part of its draft, so the revision goes by the shared
    // rules, and everything else by its own.
    let machines = computers(state, &setup.rules)?;
    let read = |db: &Connection, k: &SessionKey| -> Result<Draft> {
        let mut draft = read(db, k)?;
        draft.config.name_models(&agents);
        Ok(draft)
    };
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
        // `pending` is the suggestion on top of what is saved now, `waiting` as it was made.
        let waiting = read_metadata(db, &pending_key)?;
        let pending = history::on_top(&waiting, &current, &rev);
        let note = |author: history::Author, together: Option<history::Together<'_>>| {
            let after = read(db, &k)?;
            history::note(db, &k, &current, &after, &defaults, author, together)
        };
        let by_caller = history::Author {
            own,
            suggested: false,
        };
        match op {
            "resolve" => {
                let chosen = choose(&current.config, &setup, &agents, params)?;
                let checks_work = chosen
                    .as_ref()
                    .is_some_and(|chosen| chosen.kind.other_provider);
                if let Some(number) = super::work::item_number_of(text(params, "item"))
                    .filter(|_| params.get("newThread") != Some(&Value::Bool(true)) && !checks_work)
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
                let rules = current.config.over(setup.clone(), &agents, false).rules;
                let machines = computers(state, &rules)?;
                let mut picked =
                    resolve(&current.config, chosen.as_ref(), &machines, &rev, params)?;
                if checks_work || !text(params, "reviews").is_empty() {
                    let makers = super::work_makers::makers(
                        repo,
                        &agents,
                        &k,
                        text(params, "item"),
                        text(params, "reviews"),
                    )?;
                    picked["madeBy"] = json!(makers.names);
                    picked["madeElsewhere"] = json!(makers.elsewhere);
                }
                // The user's rule for that computer, with what it said last (`start-thread` asks
                // it first).
                let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
                let refused = crate::free_computers::refusal_with(
                    state,
                    &rules,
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
                return Ok(json!({
                    "changes": direct::changes_view(db, &k, &current.config)?,
                    "history": history::view(db, &k, &current)?,
                }));
            }
            "set" | "undo" if !k.1.is_empty() => {
                let undone = match op {
                    "undo" => history::undo(db, &k, &current, params, own)?,
                    _ => None,
                };
                if let Some(undone) = undone {
                    let next = &undone.draft;
                    let stale_tags = save_with_stale_tags(db, &k, next, false)?;
                    let (was, is) = (&current.config, &next.config);
                    direct::note_user_save(db, &k, was, is, &defaults, false, false)?;
                    history::mark_undone(db, &k, undone.number)?;
                    return Ok(json!({
                        "undone": undone.number,
                        "text": undone.text,
                        "changed": true,
                        "_staleConfirmTags": stale_confirm_tags_json(stale_tags),
                    }));
                }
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
                        let now = read(db, &k)?;
                        proposal["revision"] = json!(revision(&now, &row));
                        if waiting["base"].is_object() {
                            proposal["base"] = history::whole(&now);
                        }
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
                note(by_caller, None)?;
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
                note(by_caller, None)?;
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
                    note(by_caller, None)?;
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
                note(by_caller, None)?;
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
                let mut rows = read_metadata(db, PROFILE_ROWS)?;
                rows[name] = json!(c.own_rows());
                write_metadata(db, PROFILE_ROWS, &rows)?;
                return Ok(json!({"profiles": with_rows(profiles, &rows)}));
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
                    // One at a time: the one that waits is usable on top of what changed since.
                    if pending["id"].is_string() && pending["revision"] == rev {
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
                        &json!({
                            "id": id,
                            "revision": rev,
                            "base": history::whole(&current),
                            "draft": history::whole(&next),
                            "fields": fields,
                        }),
                    )?;
                    return Ok(
                        json!({"pending":id,"message":"Awaiting user review in Control panel. Nothing applied."}),
                    );
                }
                // Every change counts at once, so one of the user's own doesn't wait for what they
                // say to a suggestion: that stays, on top of what is saved then.
                let proposal_id = text(params, "proposalId");
                let suggested = !proposal_id.is_empty();
                if suggested {
                    if proposal_id != pending["id"].as_str().unwrap_or_default() {
                        return Err(bad("The suggestion changed. Look at it again."));
                    }
                    if pending["revision"] != rev {
                        return Err(bad("This suggestion is out of date. Dismiss it first."));
                    }
                }
                let together = match text(params, "together") {
                    "profile" => Some(history::Together::Profile(&next.config.profile)),
                    "settings" => Some(history::Together::Settings),
                    _ => None,
                };
                let stale_tags = save_with_stale_tags(db, &k, &next, suggested)?;
                let each = together.is_none();
                let (was, is) = (&current.config, &next.config);
                direct::note_user_save(db, &k, was, is, &defaults, suggested, each)?;
                note(history::Author { own, suggested }, together)?;
                if suggested {
                    write_metadata(db, &pending_key, &json!({}))?;
                }
                let saved_row = read_metadata(db, &storage(&k))?;
                let saved_draft = read(db, &k)?;
                let next_rev = revision(&saved_draft, &saved_row);
                let waiting = read_metadata(db, &pending_key)?;
                let pending = history::on_top(&waiting, &saved_draft, &next_rev);
                if waiting["id"].is_string() && pending["id"].is_null() {
                    write_metadata(db, &pending_key, &json!({}))?;
                }
                let waiting = read_metadata(db, &pending_key)?;
                let next_stamp =
                    direct::stamp(&saved_draft, &saved_row, &waiting, &defaults, db, &k)?;
                return Ok(json!({
                    "saved": true,
                    "pending": history::told(pending, &saved_draft, &defaults),
                    "history": history::view(db, &k, &saved_draft)?,
                    "_staleConfirmTags": stale_confirm_tags_json(stale_tags),
                    "draft": saved_draft,
                    "revision": next_rev,
                    "stamp": next_stamp,
                }));
            }
            "dismiss" if own && !k.1.is_empty() => {
                if waiting["id"] != text(params, "proposalId") {
                    return Err(bad("Reload the latest proposal."));
                }
                write_metadata(db, &pending_key, &json!({}))?;
                let next_stamp = direct::stamp(&current, &row, &json!({}), &defaults, db, &k)?;
                return Ok(json!({"dismissed": true, "stamp": next_stamp}));
            }
            _ => return Err(bad("Unknown or unavailable control panel action.")),
        }
        let rules = current.config.over(setup.clone(), &agents, false).rules;
        let mut response = json!({
            "draft": current,
            "revision": rev,
            "computers": computers(state, &rules)?,
            "computerRules": super::settings::computers_view(&setup, &repo.server_id),
            "lowUsageChoices": super::settings::LOW_USAGE_CHOICES,
            "kindsOfWork": kinds_view(&current.config, &setup, &agents),
            "shared": shared,
            "pending": history::told(pending, &current, &defaults),
            "agents": lineup,
            "hardGuards": super::standing_rules::STANDING_RULE_HARD_GUARDS,
            "settings": direct::settings_view(&current.config, &defaults),
            "changes": direct::changes_view(db, &k, &current.config)?,
            "history": history::view(db, &k, &current)?,
        });
        if k.1.is_empty() {
            // Beside the draft and not in it: a new coordinator starts with these, and its start
            // must not write the project's lists back as they were when its panel was opened.
            response["projectShared"] = json!({
                "sharedStandingRules": super::project_shared::active_shared_standing_rules(db, &k.0),
                "sharedMemory": super::project_shared::read_shared_memory(db, &k.0)
                    .into_iter()
                    .map(|note| note.text)
                    .collect::<Vec<_>>(),
            });
        } else {
            response["stamp"] = json!(direct::stamp(&current, &row, &waiting, &defaults, db, &k)?);
        }
        if own {
            response["profiles"] = with_rows(profiles, &read_metadata(db, PROFILE_ROWS)?);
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

/// The kind of work a launch named.
struct Chosen {
    kind: Kind,
    /// Its number in `panel show`, for one that is only here.
    only_here: bool,
    /// The fixed kind whose models it takes, for one without any of its own.
    models_from: Option<String>,
}

/// Resolve the implicit focused kind before looking up its computer, both at permission
/// time and at launch. An explicit agent without a kind stays independent of Settings.
pub fn launch_work<'a>(rule: &str, work: &'a str, agent: &str) -> &'a str {
    if work.is_empty() && agent.is_empty() && matches!(rule, "" | "default") {
        "focused"
    } else {
        work
    }
}

/// What `--rule` (a number in `panel show`) or `--work` (a name) means; `None` for neither.
fn choose(
    c: &Config,
    setup: &Setup,
    agents: &[Agent],
    p: &Map<String, Value>,
) -> Result<Option<Chosen>> {
    let (rule, work) = (text(p, "rule"), text(p, "work"));
    let here = c.over(setup.clone(), agents, false);
    if !rule.is_empty() && rule != "default" {
        let own = rule
            .parse::<usize>()
            .ok()
            .and_then(|number| c.only_here().nth(number.checked_sub(1)?))
            .ok_or_else(|| {
                bad("No kind of work only in this coordinator has that number. Name one with --work \"<name>\".")
            })?;
        let models_from = own
            .models
            .is_empty()
            .then(|| kinds::fixed_word(work).map(|index| KINDS[index].0.to_string()))
            .flatten();
        return Ok(here.kind(&own.id).map(|kind| Chosen {
            kind,
            only_here: true,
            models_from,
        }));
    }
    if work.is_empty() {
        return Ok(None);
    }
    let kind = here.kind_called(work).ok_or_else(|| {
        let names: Vec<String> = here
            .all_kinds()
            .iter()
            .map(|kind| format!("\"{}\"", kind.word()))
            .collect();
        bad(format!(
            "No kind of work is called \"{work}\". Use one of: {}.",
            names.join(", ")
        ))
    })?;
    Ok(Some(Chosen {
        only_here: c.only_here().any(|own| own.id == kind.id),
        kind,
        models_from: None,
    }))
}

/// Every kind of work as `panel show` lists it, in the order it is matched: what is only here, the
/// user's own from Settings, the three fixed ones.
fn kinds_view(c: &Config, setup: &Setup, agents: &[Agent]) -> Vec<Value> {
    let here = c.over(setup.clone(), agents, false);
    let mut number = 0;
    here.kinds
        .iter()
        .cloned()
        .chain(KINDS.iter().filter_map(|(key, ..)| here.kind(key)))
        .map(|kind| {
            let only = c.only_here().any(|own| own.id == kind.id);
            let mut row = json!({
                "work": kind.word(),
                "models": kind.models.iter().map(|pick| super::copy_from::pick_label(&pick.to_json())).collect::<Vec<_>>(),
            });
            let when = match kinds::fixed_index(&kind.id) {
                Some(index) => KINDS[index].2,
                None => kind.when.trim(),
            };
            if !when.is_empty() {
                row["when"] = json!(when);
            }
            if kind.models.len() > 1 {
                row["startsWith"] = json!(if kind.most_left {
                    "the one that would waste most at its reset"
                } else {
                    "the first with room"
                });
            }
            if kind.other_provider {
                row["anotherProviderThanTheWork"] = json!(true);
            }
            if !kind.computer.is_empty() {
                row["computer"] = json!(kind.computer);
            }
            if only {
                number += 1;
                row["rule"] = json!(number);
            }
            row
        })
        .collect()
}

/// Where the rows of a saved profile are kept that an older Ghostex can't read, by its name.
const PROFILE_ROWS: &str = "coordinatorControl/profiles/v1/ownRows";

/// The profiles with everything they hold.
fn with_rows(mut profiles: Value, rows: &Value) -> Value {
    for (name, profile) in profiles.as_object_mut().into_iter().flatten() {
        let Ok(mut config) = serde_json::from_value::<Config>(profile.clone()) else {
            continue;
        };
        match serde_json::from_value::<OwnRows>(rows[name.as_str()].clone()) {
            Ok(own) => {
                config.work = own.work;
                config.low_usage = own.low_usage;
                config.computer_rules = own.computer_rules;
                config.continue_workers = own.continue_workers;
                config.close_finished = own.close_finished;
                config.mirror_cases();
            }
            Err(_) => config.take_cases(),
        }
        let own = config.own_rows();
        *profile = json!(config);
        // Said also when empty: loading it takes away what the coordinator had.
        for (key, value) in json!(own).as_object().into_iter().flatten() {
            profile[key] = value.clone();
        }
    }
    profiles
}

/// What a launch uses: the kind of work, whose models the caller picks from (work_pick.rs), and
/// the computer.
fn resolve(
    c: &Config,
    chosen: Option<&Chosen>,
    machines: &Value,
    rev: &str,
    p: &Map<String, Value>,
) -> Result<Value> {
    let given = text(p, "revision");
    // The coordinator's own kinds go first, so it has to have read them before it takes another.
    let unread = c.only_here().next().is_some()
        && !chosen.is_some_and(|chosen| !chosen.kind.fixed() || chosen.only_here);
    if (!given.is_empty() || !text(p, "rule").is_empty() || unread) && given != rev {
        return Err(bad("Read ghostex coordinator panel show before starting work. Pass --work \"<the kind that fits>\" with its --revision."));
    }
    let mut answer = json!({
        "revision": rev,
        "rule": chosen.map_or("", |chosen| chosen.kind.name.as_str()),
        "kind": chosen.map(|chosen| &chosen.kind.id),
        "modelsFrom": chosen.and_then(|chosen| chosen.models_from.as_ref()),
    });
    // Any free computer: the CLI picks one from the readings and asks again with its id.
    match picked_computer(chosen.map(|chosen| &chosen.kind), machines, p)? {
        None => {
            answer["computer"] = json!({"id": AUTO_COMPUTER, "name": "Any free computer"});
            answer["local"] = json!(false);
            answer["auto"] = json!(true);
        }
        Some(target) => {
            answer["computer"] = target.clone();
            answer["local"] = json!(target["id"] == machines["host"]);
        }
    }
    Ok(answer)
}

/// The row of `machines` a thread starts on: `--computer`'s, else the kind of work's; `None` for
/// any free computer.
fn picked_computer<'a>(
    kind: Option<&Kind>,
    machines: &'a Value,
    p: &Map<String, Value>,
) -> Result<Option<&'a Value>> {
    let computer = match text(p, "computer") {
        "" => kind.map_or("", |kind| kind.computer.as_str()),
        named => named,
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
    let config = config(db, k)?;
    let chosen = choose(&config, &setup, &agents, params)?;
    let machines = computers(state, &config.over(setup, &agents, false).rules)?;
    let target = picked_computer(
        chosen.as_ref().map(|chosen| &chosen.kind),
        &machines,
        params,
    )?;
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
    fn continuing_workers_only_changes_an_existing_override() {
        let mut db = Connection::open_in_memory().expect("a database");
        crate::storage::run_gxserver_migrations(&mut db).expect("its tables");
        let k: SessionKey = ("P1".into(), "G1".into());
        let mut panel = Config {
            close_finished: Some(true),
            ..Config::default()
        };
        write_config(&db, &k, &panel, "first").unwrap();
        let since = close_finished_rules(&db).unwrap()[&k].clone().unwrap();
        assert!(!set_continues_workers(&db, &k, true).unwrap());
        panel.continue_workers = Some(false);
        write_config(&db, &k, &panel, "first").unwrap();
        assert!(set_continues_workers(&db, &k, true).unwrap());
        let saved = config(&db, &k).unwrap();
        assert_eq!(saved.continue_workers, Some(true));
        assert_eq!(saved.close_finished, Some(true));
        assert_eq!(close_finished_rules(&db).unwrap()[&k], Some(since));
        assert_eq!(
            read_metadata(&db, &storage(&k)).unwrap()["firstRequest"],
            "first"
        );
        db.execute_batch("PRAGMA query_only = ON").unwrap();
        assert!(set_continues_workers(&db, &k, false).is_err());
    }

    #[test]
    fn a_saved_panel_can_be_read_by_an_older_ghostex() {
        let mut db = Connection::open_in_memory().expect("a database");
        crate::storage::run_gxserver_migrations(&mut db).expect("its tables");
        let k: SessionKey = ("P1".into(), "G1".into());
        for choice in [Some(false), Some(true), None] {
            let mut config = Config {
                reminders: Some(false),
                step_lines: choice,
                cloud_subworkers: choice,
                close_finished: choice,
                work: vec![
                    Kind {
                        other_provider: true,
                        ..Kind::from_case("Design", picks(&["claude", "codex"]), "")
                    },
                    Kind {
                        id: "simple".into(),
                        most_left: true,
                        ..Kind::default()
                    },
                ],
                ..Config::default()
            };
            config.mirror_cases();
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
            assert_eq!(read.close_finished, choice);
            assert_eq!(read.rules[0].then[0].agent, "codex");
            assert!(read.work[0].other_provider && read.work[0].only);
            assert!(read.work[1].most_left && !read.work[1].only);
        }
    }

    #[test]
    fn the_cases_of_an_older_ghostex_become_kinds_of_work() {
        let mut db = Connection::open_in_memory().expect("a database");
        crate::storage::run_gxserver_migrations(&mut db).expect("its tables");
        let k: SessionKey = ("P1".into(), "G1".into());
        let saved = json!({
            "config": {
                "rules": [
                    {"when": "Design", "agent": "claude", "model": "opus", "computer": "main"},
                    {"when": "Tests", "agent": "", "computer": ""},
                    {"when": "Here", "agent": "claude", "computer": "default"},
                ],
                "fallback": {"agent": "codex", "computer": "auto"},
            },
            (CASE_MODELS): {"design": [{"agent": "codex"}]},
        });
        write_metadata(&db, &storage(&k), &saved).expect("saved by an older one");
        let config = super::config(&db, &k).expect("read");
        let rows: Vec<(String, Vec<&str>, &str, bool)> = config
            .work
            .iter()
            .map(|kind| {
                let agents = kind.models.iter().map(|pick| pick.agent.as_str());
                let name = if kind.only { &kind.name } else { &kind.id };
                (
                    name.clone(),
                    agents.collect(),
                    kind.computer.as_str(),
                    kind.only,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("Design".to_string(), vec!["claude", "codex"], "main", true),
                ("Tests".to_string(), vec![], "auto", true),
                ("Here".to_string(), vec!["claude"], "", true),
                ("large".to_string(), vec!["codex"], "auto", false),
                ("hard".to_string(), vec!["codex"], "auto", false),
                ("simple".to_string(), vec!["codex"], "auto", false),
            ]
        );
        config.validate().expect("it can be saved");
        // Saving and reading it again changes nothing.
        write_config(&db, &k, &config, "").expect("saved");
        let again = super::config(&db, &k).expect("read again");
        assert_eq!(json!(again.work), json!(config.work));
    }

    #[test]
    fn an_older_app_changes_a_case_and_loses_nothing_it_does_not_know() {
        let mut now = Config {
            work: vec![
                Kind {
                    other_provider: true,
                    ..Kind::from_case("Design", picks(&["claude", "codex"]), "")
                },
                Kind {
                    id: "simple".into(),
                    most_left: true,
                    ..Kind::default()
                },
            ],
            ..Config::default()
        };
        now.mirror_cases();
        let sent = json!({"rules": [{"when": "Design", "agent": "claude", "computer": "main"}]});
        let mut after: Config = serde_json::from_value(sent.clone()).expect("an edit");
        after.rows_from(&sent, &now);
        let design = after.work.iter().find(|kind| kind.only).expect("the case");
        assert_eq!(design.computer, "main");
        assert!(design.other_provider);
        assert_eq!(design.models.len(), 2, "the further model stays");
        assert!(after.work.iter().any(|kind| kind.most_left));
    }

    #[test]
    fn old_cases_with_awkward_names_can_still_be_saved() {
        let long = "Design pages, mockups and anything a person looks at";
        let case = |when: &str| Rule {
            when: when.into(),
            agent: "claude".into(),
            ..Rule::default()
        };
        let (one, two) = (format!("{long} on a phone"), format!("{long} on a desk"));
        let mut config = Config {
            rules: vec![case("Large"), case(&one), case(&two), case("large")],
            ..Config::default()
        };
        config.take_cases();
        config.validate().expect("it can be saved");
        assert_eq!(config.work.len(), 3);
        assert_eq!(config.work[0].name, "Large work");
        assert_eq!(config.work[2].when, two);
    }

    fn picks(agents: &[&str]) -> Vec<Pick> {
        let pick = |agent: &&str| Pick {
            agent: agent.to_string(),
            ..Pick::default()
        };
        agents.iter().map(pick).collect()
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
