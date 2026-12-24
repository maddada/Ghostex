//! The orchestrator playbook in effect: the playbook Ghostex ships (role.rs `coordinator_playbook`),
//! followed by the user's playbook overrides (one text for every coordinator). `ghostex
//! orchestrator guide` prints it, and `ghostex orchestrator status` says when it changed since the
//! orchestrator last read it.
//!
//! Until 2026-11-07 the user edited full copies of the playbook, for all projects or for one
//! project (whose copy also covers its worktrees). A copy saved then stays in effect until the user
//! moves to Ghostex's playbook (`retireOldCopies`), which saves each copy as a Markdown file first;
//! no new copy can be saved.
//!
//! CDXC:Coordinators 2026-11-07 DECISION:
//! User: "Too complex man. Not many people will adjust this. Let us actually make people override parts of the original playbook, not edit it ok? So they have a section for overriding any part of the playbook so this way updates still work". One overrides text for every coordinator replaces the full-copy editor (role.rs `coordinator_guide_for` puts it last, ranked above the playbook). Migration: a copy saved before keeps working until the user switches, so no coordinator changes how it works without the user knowing; the editors say a copy is still in use and switching saves it as a file, so nothing the user wrote is lost.
//!
//! CDXC:Coordinators 2026-10-19 DECISION:
//! User: "ok i want to have a button to click on to set the orchestrator prompt and i want to be able to set a different orchestrator prompt for a specific project too (the orchestrator prompt that gets overriden for a project should apply for all it's worktrees too please)". Q310 "Edit the playbook itself": the editor shows the full playbook, changeable for all projects or for one project and its worktrees, and Reset to Default goes back to the playbook Ghostex ships (for a project, to the all-projects one). Q311 "Yes, existing ones too": orchestrators that already exist take an edited playbook at their next guide read. Q312 "Replace them with the playbook editor": the default standing instructions built first are gone; the same buttons (Settings > Chat, Settings > Projects, the New Orchestrator dialog) edit the playbook, and each orchestrator's own Goal & Instructions stay as they are. Also asked: Reset to Default needs a confirming second click and is disabled while the text matches its default, saving text equal to the default stores no edited copy, and an on/off switch turns an edited copy off without losing it.
//! SEE-ALSO: server/src/coordinators/role.rs (`coordinator_guide`, the shipped playbook), server/src/ghostex_cli/coordinator/playbook.rs (the CLI verbs), apps/desktop/src/app/window/settings_modal/tabs/orchestrator_playbook.rs and apps/desktop/src/app/window/new_coordinator_modal.rs (the editors), gx-chat-core `COORDINATOR_GUIDE_LINE` (the first line that sends the coordinator to the guide), server/src/coordinators/playbook.md (the playbook the guide prints).

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::records::{now_iso, sql_error, SessionKey};
use super::role::{coordinator_guide_for_version, coordinator_playbook};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

/// `{ all?: Copy, projects: { <projectId>: Copy }, overrides?: { text, updatedAt }, sectionOverrides?: { <slug>: SectionOverride }, projectSectionOverrides?: { <projectId>: { <slug>: SectionOverride } } }`;
/// a copy is `{ text, enabled, base, updatedAt }` (saved before 2026-11-07, see the module note).
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User picked `section-overrides` on the Coordinators v2 options page (also addresses GitHub #1354):
/// per-section replace overrides for named `## ` playbook sections, global or scoped to one project
/// (and its worktrees). Replacing a section in place avoids conflicting rules and extra context
/// while untouched sections continue to receive upstream Ghostex updates. Existing appended
/// `overrides.text` remains supported and additive for 11.2.1+ phones and older settings sync.
const PLAYBOOKS_METADATA_KEY: &str = "coordinatorPlaybooks";
/// Set once the old `coordinatorPlaybooks.overrides` text was copied into the v2 Extra rules.
const OVERRIDES_MOVED_METADATA_KEY: &str = "coordinatorOverridesMovedToExtraRules";
/// `{ "<projectId>:<sessionId>": "<guide version>" }`: the guide each orchestrator read last.
const GUIDE_READS_METADATA_KEY: &str = "coordinatorGuideReads";
/// `{ "<projectId>:<sessionId>": "<guide version>" | "new" }`: the guide version each orchestrator
/// was last told to re-read under a message, or `new` for one whose first prompt sends it to the
/// guide.
const GUIDE_NOTES_METADATA_KEY: &str = "coordinatorGuideNotes";
/// `{ "<guide version>": "<guide text>" }`: the text of each version some orchestrator read last, so
/// `guide --changes` can show what differs from it (guide_changes.rs). Versions no orchestrator's
/// last read names any more are dropped at every read.
const GUIDE_TEXTS_METADATA_KEY: &str = "coordinatorGuideTexts";
/// The note record of an orchestrator created since the notes existed, before its first guide read.
const NEW_COORDINATOR_NOTE: &str = "new";
/// An edited playbook never grows past this (the shipped one is about 16 KB).
pub const COORDINATOR_PLAYBOOK_MAX_CHARS: usize = 100_000;
/// The user's playbook overrides never grow past this, the same room an edited playbook had.
///
/// CDXC:Coordinators 2026-11-13 DECISION:
/// GitHub #584 (sebastianarena): overrides were capped at 20,000 characters while a real workflow
/// already fills 17,000 ("Please remove the cap, or make it a setting ... a warning past a size
/// would let the user decide instead of a hard refusal"). The user picked "raise it to 100,000
/// with a size warning": the cap matches `COORDINATOR_PLAYBOOK_MAX_CHARS`, and past
/// `COORDINATOR_PLAYBOOK_OVERRIDES_LONG_CHARS` the CLI and the desktop's overrides rows say how
/// long they are, because every coordinator reads them in full at each guide.
pub const COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS: usize = 100_000;
/// Overrides past this many characters are long: saving them works, with a warning.
pub const COORDINATOR_PLAYBOOK_OVERRIDES_LONG_CHARS: usize = 20_000;

/// The warning for overrides longer than `COORDINATOR_PLAYBOOK_OVERRIDES_LONG_CHARS`, or none.
pub fn overrides_length_warning(text: &str) -> Option<String> {
    let length = text.trim().chars().count();
    (length > COORDINATOR_PLAYBOOK_OVERRIDES_LONG_CHARS).then(|| {
        format!(
            "Long overrides: {} characters. Every coordinator reads them in full at each guide, so they take that much of its context. The limit is {}.",
            group_thousands(length),
            group_thousands(COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS)
        )
    })
}

/// `23400` as `23,400`.
fn group_thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}
/// Where `retireOldCopies` saves the full copies it removes, under gxserver's root folder.
const OLD_PLAYBOOKS_DIR: &str = "coordinators/old-playbooks";

pub const COORDINATOR_PLAYBOOK_ENDPOINTS: &[&str] = &[
    "/api/readCoordinatorPlaybook",
    "/api/setCoordinatorPlaybook",
    "/api/readCoordinatorGuide",
];

/// One edited copy of the playbook.
#[derive(Clone, Debug, Default)]
struct EditedPlaybook {
    text: String,
    enabled: bool,
    /// Hash of the playbook this copy replaced when it was saved, to tell when that one changed.
    base: String,
    updated_at: String,
}

impl EditedPlaybook {
    fn from_value(value: &Value) -> Option<Self> {
        let text = value.get("text")?.as_str()?.to_string();
        Some(Self {
            text,
            enabled: value.get("enabled").and_then(Value::as_bool) != Some(false),
            base: value
                .get("base")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            updated_at: value
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "text": self.text,
            "enabled": self.enabled,
            "base": self.base,
            "updatedAt": self.updated_at,
        })
    }
}

/// Where the playbook in effect comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybookSource {
    Project,
    AllProjects,
    Shipped,
}

impl PlaybookSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::AllProjects => "allProjects",
            Self::Shipped => "shipped",
        }
    }
}

pub(super) fn digest(text: &str) -> String {
    let hash = Sha256::digest(text.trim().as_bytes());
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn read_metadata(db: &Connection, key: &str) -> Result<Value, DomainStateError> {
    Ok(db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({})))
}

pub(super) fn write_metadata(
    db: &Connection,
    key: &str,
    value: &Value,
) -> Result<(), DomainStateError> {
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![key, value.to_string(), now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// One per-section replacement override stored under `sectionOverrides` or
/// `projectSectionOverrides[<ownerProjectId>]`.
#[derive(Clone, Debug, Default)]
struct SectionOverride {
    heading: String,
    text: String,
    /// Digest of the section body this override replaced when saved, to flag upstream updates.
    base: String,
    updated_at: String,
}

impl SectionOverride {
    fn from_value(value: &Value) -> Option<Self> {
        let text = value.get("text")?.as_str()?.trim().to_string();
        if text.is_empty() {
            return None;
        }
        Some(Self {
            heading: value
                .get("heading")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
            text,
            base: value
                .get("base")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            updated_at: value
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "heading": self.heading,
            "text": self.text,
            "base": self.base,
            "updatedAt": self.updated_at,
        })
    }
}

/// One `## ` section parsed out of a playbook Markdown document.
#[derive(Clone, Debug)]
struct PlaybookSection {
    id: String,
    heading: String,
    body: String,
}

/// Deterministic lowercase ASCII slug for a `## ` playbook heading (trailing parenthetical dropped).
fn section_slug(heading: &str) -> String {
    let base = heading.split('(').next().unwrap_or(heading).trim();
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "section".to_string()
    } else {
        out
    }
}

/// Splits Markdown into `(preamble, sections)` on top-level `## ` headings (skipping fenced code).
fn parse_playbook_sections(markdown: &str) -> (String, Vec<PlaybookSection>) {
    let mut preamble = Vec::<&str>::new();
    let mut sections = Vec::<PlaybookSection>::new();
    let mut current_heading: Option<String> = None;
    let mut current_lines = Vec::<&str>::new();
    let mut used_ids = std::collections::HashSet::<String>::new();
    let mut fenced = false;

    let flush = |heading: String,
                 lines: &mut Vec<&str>,
                 used: &mut std::collections::HashSet<String>,
                 out: &mut Vec<PlaybookSection>| {
        let base_id = section_slug(&heading);
        let mut id = base_id.clone();
        let mut suffix = 2usize;
        while !used.insert(id.clone()) {
            id = format!("{base_id}-{suffix}");
            suffix += 1;
        }
        let body = lines.join("\n").trim().to_string();
        lines.clear();
        out.push(PlaybookSection { id, heading, body });
    };

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && trimmed.starts_with("## ") && !trimmed.starts_with("###") {
            let heading = trimmed[3..].trim().to_string();
            if !heading.is_empty() {
                if let Some(prev) = current_heading.take() {
                    flush(prev, &mut current_lines, &mut used_ids, &mut sections);
                }
                current_heading = Some(heading);
                continue;
            }
        }
        if current_heading.is_some() {
            current_lines.push(line);
        } else {
            preamble.push(line);
        }
    }
    if let Some(prev) = current_heading.take() {
        flush(prev, &mut current_lines, &mut used_ids, &mut sections);
    }
    (preamble.join("\n").trim().to_string(), sections)
}

/// Replaces matching `## ` section bodies in place (`project` takes precedence over `global`).
/// Overrides whose section id no longer exists in `markdown` are appended under
/// `## Custom section overrides` so user rules are never silently dropped on an upstream rename.
fn apply_section_overrides(
    markdown: &str,
    global: &Map<String, Value>,
    project: Option<&Map<String, Value>>,
) -> (String, bool) {
    let has_global = global
        .values()
        .any(|v| SectionOverride::from_value(v).is_some());
    let has_project = project.is_some_and(|map| {
        map.values()
            .any(|v| SectionOverride::from_value(v).is_some())
    });
    if !has_global && !has_project {
        return (markdown.trim().to_string(), false);
    }
    let (preamble, sections) = parse_playbook_sections(markdown);
    let mut matched = std::collections::HashSet::<String>::new();
    let mut parts = Vec::<String>::new();
    let mut applied = false;
    if !preamble.is_empty() {
        parts.push(preamble);
    }
    for section in &sections {
        let proj = project
            .and_then(|map| map.get(&section.id))
            .and_then(SectionOverride::from_value);
        let glob = global
            .get(&section.id)
            .and_then(SectionOverride::from_value);
        if proj.is_some() || glob.is_some() {
            matched.insert(section.id.clone());
            applied = true;
        }
        let body = proj
            .or(glob)
            .map(|entry| entry.text)
            .unwrap_or_else(|| section.body.clone());
        if body.is_empty() {
            parts.push(format!("## {}", section.heading));
        } else {
            parts.push(format!("## {}\n\n{body}", section.heading));
        }
    }
    let mut orphan_keys = std::collections::BTreeSet::<String>::new();
    for (key, value) in global {
        if !matched.contains(key) && SectionOverride::from_value(value).is_some() {
            orphan_keys.insert(key.clone());
        }
    }
    if let Some(map) = project {
        for (key, value) in map {
            if !matched.contains(key) && SectionOverride::from_value(value).is_some() {
                orphan_keys.insert(key.clone());
            }
        }
    }
    if !orphan_keys.is_empty() {
        applied = true;
        let mut custom = vec!["## Custom section overrides".to_string()];
        for key in orphan_keys {
            let entry = project
                .and_then(|map| map.get(&key))
                .and_then(SectionOverride::from_value)
                .or_else(|| global.get(&key).and_then(SectionOverride::from_value));
            if let Some(entry) = entry {
                let heading = if entry.heading.is_empty() {
                    key.as_str()
                } else {
                    entry.heading.as_str()
                };
                custom.push(format!("### {heading}\n\n{}", entry.text));
            }
        }
        parts.push(custom.join("\n\n"));
    }
    (parts.join("\n\n"), applied)
}

/// Resolves a user-supplied section id or heading title against parsed `sections` (also allowing
/// existing stored keys so orphaned overrides can be cleared).
fn match_section_id(
    input: &str,
    sections: &[PlaybookSection],
    existing: &Map<String, Value>,
) -> Option<(String, String, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let slug = section_slug(trimmed);
    let slug_no_and = slug.replace("-and-", "-");
    if let Some(section) = sections.iter().find(|s| {
        s.id.eq_ignore_ascii_case(trimmed)
            || s.heading.eq_ignore_ascii_case(trimmed)
            || s.id == slug
            || s.id == slug_no_and
    }) {
        return Some((
            section.id.clone(),
            section.heading.clone(),
            section.body.clone(),
        ));
    }
    if let Some((key, value)) = existing
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&lower) || k.as_str() == slug)
    {
        let heading = SectionOverride::from_value(value)
            .map(|entry| entry.heading)
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| key.clone());
        return Some((key.clone(), heading, String::new()));
    }
    None
}

/// Clean `{ id: { heading, text, updatedAt } }` summary map for RPC responses.
fn section_overrides_summary(map: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for (key, value) in map {
        if let Some(entry) = SectionOverride::from_value(value) {
            out.insert(
                key.clone(),
                json!({
                    "heading": entry.heading,
                    "text": entry.text,
                    "updatedAt": entry.updated_at,
                }),
            );
        }
    }
    Value::Object(out)
}

/// Summary of stored playbook overrides for `customize::summary_badge` and `customize_view`.
pub struct PlaybooksSnapshot {
    pub global_section_overrides: usize,
    pub project_section_override_projects: usize,
    pub project_section_override_ids: Vec<String>,
}

/// The stored copies: the all-projects one and each project's, plus global/project section
/// overrides and legacy appended overrides.
struct Playbooks {
    all: Option<EditedPlaybook>,
    projects: Map<String, Value>,
    /// The user's appended overrides, `{ text, updatedAt }`, read from and written to the v2
    /// Extra rules for All projects (see [`Playbooks::read`]).
    overrides: Option<Value>,
    /// The overrides text as read, so [`Playbooks::write`] saves Extra rules only when they changed
    /// and never undoes an Extra rules edit saved in between.
    loaded_overrides: String,
    /// All-projects per-section replace overrides, `{ <slug>: SectionOverride }`.
    section_overrides: Map<String, Value>,
    /// Per-project (owner checkout) per-section replace overrides,
    /// `{ <projectId>: { <slug>: SectionOverride } }`.
    project_section_overrides: Map<String, Value>,
}

impl Playbooks {
    fn read(db: &Connection) -> Result<Self, DomainStateError> {
        let stored = read_metadata(db, PLAYBOOKS_METADATA_KEY)?;
        let section_overrides = stored
            .get("sectionOverrides")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter(|(_, v)| SectionOverride::from_value(v).is_some())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let project_section_overrides = stored
            .get("projectSectionOverrides")
            .and_then(Value::as_object)
            .map(|projects| {
                projects
                    .iter()
                    .filter_map(|(pid, inner)| {
                        let cleaned: Map<String, Value> = inner
                            .as_object()?
                            .iter()
                            .filter(|(_, v)| SectionOverride::from_value(v).is_some())
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect();
                        (!cleaned.is_empty()).then(|| (pid.clone(), Value::Object(cleaned)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            all: stored.get("all").and_then(EditedPlaybook::from_value),
            projects: stored
                .get("projects")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            overrides: None,
            loaded_overrides: String::new(),
            section_overrides,
            project_section_overrides,
        }
        .with_extra_rules(db, &stored)
    }

    /// Loads the overrides from the v2 Extra rules for All projects, after copying any text still
    /// in the old `coordinatorPlaybooks.overrides` field over once.
    ///
    /// CDXC:Coordinators 2026-12-15 DECISION:
    /// User (issue #1664, Q1121 "b-unify-extra-rules", Q1122 "copy-once-clear-mine"): the playbook overrides and the v2 Extra rules are one store, the All projects Extra rules, so `playbook --add-override`, the Coordinator details overrides box, the phone and settings sync all reach v2 coordinators, whose guide prints them under "The user's overrides". Old overrides text is copied into Extra rules once (a metadata marker stops a later re-import after the user clears Extra rules) and removed from the old field. Supersedes the 2026-12-12 rule (Q1 `retire-v1-override-no-emoji`) that kept the old overrides for v1 coordinators only.
    fn with_extra_rules(
        mut self,
        db: &Connection,
        stored: &Value,
    ) -> Result<Self, DomainStateError> {
        let mut store = super::customize::CustomizationStore::read(db)?;
        let legacy = stored
            .get("overrides")
            .map(|value| text_of(value, "text").trim().to_string())
            .unwrap_or_default();
        if !legacy.is_empty() {
            if read_metadata(db, OVERRIDES_MOVED_METADATA_KEY)?
                .get("at")
                .is_none()
            {
                let extra = store.all_projects.extra_rules.clone().unwrap_or_default();
                let extra = extra.trim();
                if !extra.contains(&legacy) {
                    store.all_projects.extra_rules = Some(if extra.is_empty() {
                        legacy.clone()
                    } else {
                        format!("{extra}\n\n{legacy}")
                    });
                    store.all_projects.updated_at = now_iso();
                    store.write(db)?;
                }
                write_metadata(
                    db,
                    OVERRIDES_MOVED_METADATA_KEY,
                    &json!({ "at": now_iso() }),
                )?;
            }
            let mut cleared = stored.clone();
            if let Some(map) = cleared.as_object_mut() {
                map.remove("overrides");
            }
            write_metadata(db, PLAYBOOKS_METADATA_KEY, &cleared)?;
        } else if read_metadata(db, OVERRIDES_MOVED_METADATA_KEY)?
            .get("at")
            .is_none()
        {
            write_metadata(
                db,
                OVERRIDES_MOVED_METADATA_KEY,
                &json!({ "at": now_iso() }),
            )?;
        }
        let text = store
            .all_projects
            .extra_rules
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_string();
        if !text.is_empty() {
            self.overrides =
                Some(json!({ "text": text, "updatedAt": store.all_projects.updated_at }));
        }
        self.loaded_overrides = text;
        Ok(self)
    }

    fn write(&self, db: &Connection) -> Result<(), DomainStateError> {
        let mut value = json!({ "projects": Value::Object(self.projects.clone()) });
        if let Some(all) = &self.all {
            value["all"] = all.to_value();
        }
        let text = self.overrides_text();
        if text != self.loaded_overrides {
            let mut store = super::customize::CustomizationStore::read(db)?;
            store.all_projects.extra_rules = (!text.is_empty()).then_some(text);
            store.all_projects.updated_at = now_iso();
            store.write(db)?;
        }
        if !self.section_overrides.is_empty() {
            value["sectionOverrides"] = Value::Object(self.section_overrides.clone());
        }
        if !self.project_section_overrides.is_empty() {
            value["projectSectionOverrides"] =
                Value::Object(self.project_section_overrides.clone());
        }
        write_metadata(db, PLAYBOOKS_METADATA_KEY, &value)
    }

    fn project_sections(&self, owner_id: &str) -> Option<&Map<String, Value>> {
        self.project_section_overrides
            .get(owner_id)
            .and_then(Value::as_object)
    }

    fn total_override_chars(&self, owner_id: Option<&str>) -> usize {
        let mut total = self.overrides_text().chars().count();
        for value in self.section_overrides.values() {
            if let Some(entry) = SectionOverride::from_value(value) {
                total += entry.text.chars().count();
            }
        }
        if let Some(owner_id) = owner_id {
            if let Some(map) = self.project_sections(owner_id) {
                for value in map.values() {
                    if let Some(entry) = SectionOverride::from_value(value) {
                        total += entry.text.chars().count();
                    }
                }
            }
        }
        total
    }

    fn overrides_text(&self) -> String {
        self.overrides
            .as_ref()
            .map(|value| text_of(value, "text").trim().to_string())
            .unwrap_or_default()
    }

    /// Stores `text` as the overrides; blank text removes them.
    fn set_overrides(&mut self, text: &str) {
        let text = text.trim();
        self.overrides = (!text.is_empty())
            .then(|| json!({ "text": text, "updatedAt": Utc::now().to_rfc3339() }));
    }

    fn snapshot(&self) -> PlaybooksSnapshot {
        let project_ids: Vec<String> = self
            .project_section_overrides
            .iter()
            .filter(|(_, v)| {
                v.as_object()
                    .is_some_and(|m| m.values().any(|e| SectionOverride::from_value(e).is_some()))
            })
            .map(|(k, _)| k.clone())
            .collect();
        PlaybooksSnapshot {
            global_section_overrides: self
                .section_overrides
                .values()
                .filter(|v| SectionOverride::from_value(v).is_some())
                .count(),
            project_section_override_projects: project_ids.len(),
            project_section_override_ids: project_ids,
        }
    }

    fn project(&self, project_id: &str) -> Option<EditedPlaybook> {
        self.projects
            .get(project_id)
            .and_then(EditedPlaybook::from_value)
    }

    /// What every project without its own copy uses, and what a project's Reset goes back to.
    fn all_projects_in_effect(&self) -> (String, PlaybookSource) {
        match &self.all {
            Some(all) if all.enabled => (all.text.clone(), PlaybookSource::AllProjects),
            _ => (shipped_playbook(), PlaybookSource::Shipped),
        }
    }
}

/// The edited copies as settings sync carries them, `{text, enabled}`: the all-projects one and
/// each project's, by project id.
pub fn synced_playbooks(
    db: &Connection,
) -> Result<(Option<Value>, Vec<(String, Value)>), DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let carried = |copy: &EditedPlaybook| json!({ "text": copy.text, "enabled": copy.enabled });
    let projects = playbooks
        .projects
        .keys()
        .filter_map(|project_id| {
            Some((project_id.clone(), carried(&playbooks.project(project_id)?)))
        })
        .collect();
    Ok((playbooks.all.as_ref().map(carried), projects))
}

/// Writes copies settings sync brought from another computer: `all` when it changed (`Some(None)`
/// removes it) and each changed project's (`None` removes it). Each is based on the playbook it
/// replaces here, as an edit made here would be.
pub fn write_synced_playbooks(
    db: &Connection,
    all: Option<Option<&Value>>,
    projects: &[(String, Option<&Value>)],
) -> Result<(), DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let copy = |value: &Value, base: String| {
        Some(EditedPlaybook {
            text: value.get("text")?.as_str()?.to_string(),
            enabled: value.get("enabled").and_then(Value::as_bool) != Some(false),
            base,
            updated_at: now_iso(),
        })
    };
    if let Some(all) = all {
        playbooks.all = all.and_then(|value| copy(value, digest(&shipped_playbook())));
    }
    for (project_id, value) in projects {
        let base = digest(&playbooks.all_projects_in_effect().0);
        match value.and_then(|value| copy(value, base)) {
            Some(copy) => {
                playbooks
                    .projects
                    .insert(project_id.clone(), copy.to_value());
            }
            None => {
                playbooks.projects.remove(project_id);
            }
        }
    }
    playbooks.write(db)
}

/// The user's overrides as settings sync carries them, `{text, sectionOverrides?}`, when there are
/// any. `sectionOverrides` is omitted when empty so older computers see the exact `{text}` shape.
pub fn synced_playbook_overrides(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let text = playbooks.overrides_text();
    let mut synced_sections = Map::new();
    for (key, value) in &playbooks.section_overrides {
        if let Some(entry) = SectionOverride::from_value(value) {
            synced_sections.insert(
                key.clone(),
                json!({ "heading": entry.heading, "text": entry.text }),
            );
        }
    }
    if text.is_empty() && synced_sections.is_empty() {
        return Ok(None);
    }
    let mut out = json!({ "text": text });
    if !synced_sections.is_empty() {
        out["sectionOverrides"] = Value::Object(synced_sections);
    }
    Ok(Some(out))
}

/// Writes overrides settings sync brought from another computer (`None` removes both appended and
/// global section overrides; a payload without `sectionOverrides` from an older computer updates
/// only `text` so newer section overrides are preserved).
pub fn write_synced_playbook_overrides(
    db: &Connection,
    value: Option<&Value>,
) -> Result<(), DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let mut changed = false;
    match value {
        None => {
            if !playbooks.overrides_text().is_empty() || !playbooks.section_overrides.is_empty() {
                playbooks.set_overrides("");
                playbooks.section_overrides.clear();
                changed = true;
            }
        }
        Some(value) => {
            let text = text_of(value, "text");
            if playbooks.overrides_text() != text.trim() {
                playbooks.set_overrides(text);
                changed = true;
            }
            if let Some(incoming) = value.get("sectionOverrides").and_then(Value::as_object) {
                let (_, shipped_sections) = parse_playbook_sections(&shipped_playbook());
                let mut next = Map::new();
                for (key, item) in incoming {
                    let body = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default();
                    if body.is_empty() {
                        continue;
                    }
                    let shipped_match = shipped_sections.iter().find(|s| s.id == *key);
                    let heading = item
                        .get("heading")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|h| !h.is_empty())
                        .map(str::to_string)
                        .or_else(|| shipped_match.map(|s| s.heading.clone()))
                        .unwrap_or_else(|| key.clone());
                    let base = shipped_match.map(|s| digest(&s.body)).unwrap_or_default();
                    next.insert(
                        key.clone(),
                        SectionOverride {
                            heading,
                            text: body.to_string(),
                            base,
                            updated_at: now_iso(),
                        }
                        .to_value(),
                    );
                }
                let same_keys = next.len() == playbooks.section_overrides.len()
                    && next.iter().all(|(k, v)| {
                        playbooks
                            .section_overrides
                            .get(k)
                            .and_then(|old| old.get("text"))
                            == v.get("text")
                    });
                if !same_keys {
                    playbooks.section_overrides = next;
                    changed = true;
                }
            }
        }
    }
    if !changed {
        return Ok(());
    }
    playbooks.write(db)
}

/// The user's playbook overrides (empty when there are none).
pub fn playbook_overrides(db: &Connection) -> Result<String, DomainStateError> {
    Ok(Playbooks::read(db)?.overrides_text())
}

/// The playbook Ghostex ships (role.rs `COORDINATOR_PLAYBOOK_MD`).
pub fn shipped_playbook() -> String {
    coordinator_playbook().trim().to_string()
}

/// Whether `text` explicitly allows the coordinator itself to verify, test, build, or edit work
/// directly (for example in a playbook override, standing instructions, or coordinator memory).
fn text_allows_self_work(text: &str) -> bool {
    const PROHIBITIONS: [&str; 15] = [
        "never re-test",
        "never retest",
        "never verify",
        "never do coding",
        "never run builds",
        "never run tests",
        "don't verify",
        "do not verify",
        "don't run tests",
        "do not run tests",
        "never edit",
        "don't edit",
        "do not edit",
        "nicht selbst",
        "niemals selbst",
    ];
    const EXPLICIT_PHRASES: [&str; 17] = [
        "self-verify",
        "self verify",
        "self-check",
        "self check",
        "self-test",
        "self test",
        "selbst prüfen",
        "selbst pruefen",
        "selbst testen",
        "selbst verifizieren",
        "selbst bauen",
        "selbst editieren",
        "eigenständig prüfen",
        "eigenständig testen",
        "coordinator verifies",
        "coordinator tests",
        "allow self-work",
    ];
    const ACTIONS: [&str; 22] = [
        "verify",
        "verifies",
        "verification",
        "verifizieren",
        "re-test",
        "retest",
        "run tests",
        "run the tests",
        "run build",
        "run cargo",
        "run pytest",
        "run npm",
        "run bun",
        "test it",
        "tests",
        "testing",
        "testen",
        "compile",
        "edit files",
        "edit code",
        "prüf",
        "pruef",
    ];
    const SELF_ACTORS: [&str; 16] = [
        "yourself",
        "itself",
        "myself",
        "directly",
        "without a thread",
        "without starting a thread",
        "ohne thread",
        "selbst",
        "direkt",
        "eigenständig",
        "coordinator may",
        "coordinator can",
        "coordinator must",
        "coordinator should",
        "allow coordinator",
        "allow the coordinator",
    ];

    for clause in text.split(['\n', '.', '!', '?', ';']) {
        let lower = clause.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        if PROHIBITIONS.iter().any(|p| lower.contains(p)) {
            continue;
        }
        if EXPLICIT_PHRASES.iter().any(|p| lower.contains(p)) {
            return true;
        }
        if (lower.contains("with the user") || lower.contains("with user"))
            && !lower.contains("run ")
            && !lower.contains("test")
            && !lower.contains("edit ")
        {
            continue;
        }
        if ACTIONS.iter().any(|a| lower.contains(a))
            && SELF_ACTORS.iter().any(|s| lower.contains(s))
        {
            return true;
        }
    }
    false
}

/// Whether any section override in `map` replaces the coordinator verification/delegation guidance
/// without keeping the shipped "never re-test / never verify" prohibition.
fn section_override_allows_self_work(map: &Map<String, Value>) -> bool {
    for section_id in ["when-you-wake-up", "when-a-report-arrives"] {
        if let Some(entry) = map.get(section_id).and_then(SectionOverride::from_value) {
            let lower = entry.text.to_ascii_lowercase();
            if !lower.contains("never re-test")
                && !lower.contains("never retest")
                && !lower.contains("never verify")
            {
                return true;
            }
        }
    }
    map.values()
        .filter_map(SectionOverride::from_value)
        .any(|entry| text_allows_self_work(&entry.text))
}

/// Whether this coordinator or its project has explicitly overridden the shipped "never verify /
/// never do work yourself" rule (full custom playbook, section override on `when-you-wake-up`,
/// global overrides, standing instructions, or coordinator memory).
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// User picked `fix-all-three` on GitHub #1536 (`Q1084`): add a "Project rules win" rule to the v2
/// playbook and stop `DriftSlip::WorkedItself` from nagging coordinators whose project or
/// coordinator overrides explicitly allow self-verification or direct work.
pub fn overrides_self_work_rule(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    if let Ok((_, source)) = resolve_playbook(db, repository, Some(&key.0)) {
        if source != PlaybookSource::Shipped {
            return true;
        }
    }
    if let Ok(playbooks) = Playbooks::read(db) {
        if section_override_allows_self_work(&playbooks.section_overrides) {
            return true;
        }
        let owner_id = playbook_owner(repository, &key.0)
            .ok()
            .map(|owner| text_of(&owner, "projectId").to_string())
            .unwrap_or_else(|| key.0.clone());
        if let Some(project_map) = playbooks.project_sections(&owner_id) {
            if section_override_allows_self_work(project_map) {
                return true;
            }
        }
        if text_allows_self_work(&playbooks.overrides_text()) {
            return true;
        }
    }
    if let Ok(Some(coord)) = super::records::read_coordinator(db, &key.0, &key.1) {
        if text_allows_self_work(&coord.instructions)
            || coord
                .memory
                .iter()
                .any(|note| text_allows_self_work(&note.text))
        {
            return true;
        }
    }
    false
}

/// The project whose copy covers `project_id`: the project itself, or the parent checkout of a
/// worktree project (when that parent still exists).
fn playbook_owner(
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Result<Value, DomainStateError> {
    let project = repository.get_project(project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("No project matched \"{project_id}\"."))
    })?;
    let parent_id = project
        .pointer("/worktree/parentProjectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(parent_id) = parent_id {
        if let Some(parent) = repository.get_project(parent_id)? {
            return Ok(parent);
        }
    }
    Ok(project)
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The playbook in effect for an orchestrator in `project_id` (none: outside any project): the
/// project's copy if on, else the all-projects copy if on, else the shipped one.
pub fn resolve_playbook(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: Option<&str>,
) -> Result<(String, PlaybookSource), DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    if let Some(project_id) = project_id.filter(|id| !id.trim().is_empty()) {
        if let Ok(owner) = playbook_owner(repository, project_id) {
            if let Some(own) = playbooks.project(text_of(&owner, "projectId")) {
                if own.enabled {
                    return Ok((own.text, PlaybookSource::Project));
                }
            }
        }
    }
    Ok(playbooks.all_projects_in_effect())
}

/// One scope in the editor's view: its edited copy (if any), the text Reset goes back to, and
/// whether that default changed since the copy was saved.
fn scope_view(copy: Option<&EditedPlaybook>, default: &str) -> Value {
    match copy {
        Some(copy) => json!({
            "edited": true,
            "text": copy.text,
            "enabled": copy.enabled,
            "updatedAt": copy.updated_at,
            "defaultText": default,
            "defaultChanged": !copy.base.is_empty() && copy.base != digest(default),
        }),
        None => json!({
            "edited": false,
            "text": "",
            "enabled": true,
            "defaultText": default,
            "defaultChanged": false,
        }),
    }
}

fn playbook_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: Option<&str>,
) -> Result<Value, DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let shipped = shipped_playbook();
    let (all_in_effect, _) = playbooks.all_projects_in_effect();
    let mut view = json!({
        "allProjects": scope_view(playbooks.all.as_ref(), &shipped),
    });
    let mut owner_id_opt: Option<String> = None;
    if let Some(project_id) = project_id {
        let owner = playbook_owner(repository, project_id)?;
        let owner_id = text_of(&owner, "projectId");
        owner_id_opt = Some(owner_id.to_string());
        let mut project = scope_view(playbooks.project(owner_id).as_ref(), &all_in_effect);
        project["projectId"] = json!(owner_id);
        project["name"] = json!(text_of(&owner, "name"));
        project["requestedProjectId"] = json!(project_id);
        project["isWorktree"] = json!(owner_id != project_id);
        view["project"] = project;
    }
    let (base_playbook, source) = resolve_playbook(db, repository, project_id)?;
    let project_map = owner_id_opt
        .as_deref()
        .and_then(|id| playbooks.project_sections(id));
    let (effective_text, _) =
        apply_section_overrides(&base_playbook, &playbooks.section_overrides, project_map);
    let (_, parsed_sections) = parse_playbook_sections(&base_playbook);
    let mut seen_ids = std::collections::HashSet::<String>::new();
    let mut sections_view = Vec::<Value>::new();
    for section in &parsed_sections {
        seen_ids.insert(section.id.clone());
        let global_entry = playbooks
            .section_overrides
            .get(&section.id)
            .and_then(SectionOverride::from_value);
        let project_entry = project_map
            .and_then(|map| map.get(&section.id))
            .and_then(SectionOverride::from_value);
        let global_default_changed = global_entry
            .as_ref()
            .is_some_and(|e| !e.base.is_empty() && e.base != digest(&section.body));
        let project_default_body = global_entry
            .as_ref()
            .map(|e| e.text.as_str())
            .unwrap_or(section.body.as_str());
        let (scope_name, active_text, updated_at, default_changed, overridden) =
            if let Some(ref proj) = project_entry {
                let changed = !proj.base.is_empty() && proj.base != digest(project_default_body);
                (
                    "project",
                    proj.text.as_str(),
                    proj.updated_at.as_str(),
                    changed || global_default_changed,
                    true,
                )
            } else if let Some(ref glob) = global_entry {
                (
                    "allProjects",
                    glob.text.as_str(),
                    glob.updated_at.as_str(),
                    global_default_changed,
                    true,
                )
            } else {
                ("shipped", section.body.as_str(), "", false, false)
            };
        sections_view.push(json!({
            "id": section.id,
            "heading": section.heading,
            "defaultText": section.body,
            "text": active_text,
            "overridden": overridden,
            "scope": scope_name,
            "defaultChanged": default_changed,
            "updatedAt": updated_at,
            "globalOverridden": global_entry.is_some(),
            "globalText": global_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "projectOverridden": project_entry.is_some(),
            "projectText": project_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "orphaned": false,
        }));
    }
    let mut orphan_keys = std::collections::BTreeSet::<String>::new();
    for key in playbooks.section_overrides.keys() {
        if !seen_ids.contains(key) {
            orphan_keys.insert(key.clone());
        }
    }
    if let Some(map) = project_map {
        for key in map.keys() {
            if !seen_ids.contains(key) {
                orphan_keys.insert(key.clone());
            }
        }
    }
    for key in orphan_keys {
        let global_entry = playbooks
            .section_overrides
            .get(&key)
            .and_then(SectionOverride::from_value);
        let project_entry = project_map
            .and_then(|map| map.get(&key))
            .and_then(SectionOverride::from_value);
        let active = project_entry.as_ref().or(global_entry.as_ref());
        let Some(active) = active else { continue };
        let heading = if active.heading.is_empty() {
            key.as_str()
        } else {
            active.heading.as_str()
        };
        sections_view.push(json!({
            "id": key,
            "heading": heading,
            "defaultText": "",
            "text": active.text,
            "overridden": true,
            "scope": if project_entry.is_some() { "project" } else { "allProjects" },
            "defaultChanged": true,
            "updatedAt": active.updated_at,
            "globalOverridden": global_entry.is_some(),
            "globalText": global_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "projectOverridden": project_entry.is_some(),
            "projectText": project_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "orphaned": true,
        }));
    }
    view["source"] = json!(source.as_str());
    view["overrides"] = playbooks
        .overrides
        .clone()
        .unwrap_or_else(|| json!({ "text": "" }));
    view["sections"] = Value::Array(sections_view);
    view["sectionOverrides"] = section_overrides_summary(&playbooks.section_overrides);
    if let Some(map) = project_map {
        view["projectSectionOverrides"] = section_overrides_summary(map);
    } else if owner_id_opt.is_some() {
        view["projectSectionOverrides"] = json!({});
    }
    view["effectiveText"] = json!(effective_text);
    view["oldCopies"] = Value::Array(old_copies(&playbooks, repository));
    let paths = crate::paths::get_gxserver_paths(None);
    // The overrides are the All projects Extra rules (`Playbooks::with_extra_rules`), which
    // `customize_view` appends to this preview itself.
    let ghostex_guide = coordinator_guide_for_version(
        &effective_text,
        "",
        &paths,
        super::v2_rollout::CoordinatorVersion::V2,
    );
    let snap = playbooks.snapshot();
    view["customize"] =
        super::customize::customize_view(db, repository, &paths, project_id, &ghostex_guide, &snap);
    Ok(view)
}

/// The full copies saved before overrides (see the module note): `{ scope: "allProjects" |
/// "project", projectId?, name?, enabled }`, the all-projects one first.
fn old_copies(playbooks: &Playbooks, repository: &DomainRepository<'_>) -> Vec<Value> {
    let mut copies = Vec::new();
    if let Some(all) = &playbooks.all {
        copies.push(json!({ "scope": "allProjects", "enabled": all.enabled }));
    }
    for project_id in playbooks.projects.keys() {
        let Some(copy) = playbooks.project(project_id) else {
            continue;
        };
        let name = repository
            .get_project(project_id)
            .ok()
            .flatten()
            .map(|project| text_of(&project, "name").to_string())
            .unwrap_or_default();
        copies.push(json!({
            "scope": "project",
            "projectId": project_id,
            "name": name,
            "enabled": copy.enabled,
        }));
    }
    copies
}

/// A file name made of `name`'s letters and digits, for an old copy's Markdown file.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if stem.is_empty() {
        "project".to_string()
    } else {
        stem
    }
}

/// Saves every full copy as a Markdown file in `dir` and removes them all, so every coordinator
/// follows Ghostex's playbook (and the overrides). Returns the files written.
fn retire_old_copies(
    db: &Connection,
    repository: &DomainRepository<'_>,
    dir: &std::path::Path,
) -> Result<Vec<String>, DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let mut copies: Vec<(String, String)> = Vec::new();
    if let Some(all) = &playbooks.all {
        copies.push(("all-projects".to_string(), all.text.clone()));
    }
    for project_id in playbooks.projects.keys() {
        if let Some(copy) = playbooks.project(project_id) {
            let name = repository
                .get_project(project_id)
                .ok()
                .flatten()
                .map(|project| text_of(&project, "name").to_string())
                .unwrap_or_else(|| project_id.clone());
            copies.push((format!("project-{}", file_stem(&name)), copy.text));
        }
    }
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(dir).map_err(|error| {
        DomainStateError::bad_request(format!(
            "Could not make {} for the old playbooks: {error}",
            dir.display()
        ))
    })?;
    let date = Utc::now().format("%Y-%m-%d").to_string();
    let mut saved = Vec::new();
    for (stem, text) in copies {
        let mut path = dir.join(format!("{stem}-{date}.md"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem}-{date}-{n}.md"));
            n += 1;
        }
        std::fs::write(&path, format!("{}\n", text.trim())).map_err(|error| {
            DomainStateError::bad_request(format!(
                "Could not save the old playbook to {}: {error}",
                path.display()
            ))
        })?;
        saved.push(path.display().to_string());
    }
    playbooks.all = None;
    playbooks.projects.clear();
    playbooks.write(db)?;
    Ok(saved)
}

fn param_text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Resolves which scope a section-override write targets (`None` = all projects, `Some(ownerId)` =
/// one project and its worktrees). Keeps `params["projectId"]` usable as caller identity when a
/// coordinator calls `/api/setCoordinatorPlaybook` with `sessionId` to edit a global section.
fn section_target_owner(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    explicit: Option<&Map<String, Value>>,
) -> Result<Option<String>, DomainStateError> {
    let scope = explicit
        .and_then(|map| param_text(map, "scope"))
        .or_else(|| param_text(params, "scope"));
    if scope == Some("allProjects") {
        return Ok(None);
    }
    let target_project = explicit
        .and_then(|map| param_text(map, "projectId"))
        .or_else(|| param_text(params, "targetProjectId"))
        .or_else(|| {
            if scope == Some("project") || param_text(params, "sessionId").is_none() {
                param_text(params, "projectId")
            } else {
                None
            }
        });
    match target_project {
        Some(project_id) => Ok(Some(
            text_of(&playbook_owner(repository, project_id)?, "projectId").to_string(),
        )),
        None => Ok(None),
    }
}

/// Applies `/api/setCoordinatorPlaybook`: `sectionOverride` replaces or resets one `## ` section
/// (global or scoped to one project + its worktrees), `clearSectionOverrides: true` clears all
/// section overrides in that scope, `overrides` saves appended overrides, `reset: true` removes an
/// old full copy, `enabled` turns an existing old copy on or off.
fn set_playbook(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    if let (Some(pid), Some(sid)) = (
        param_text(params, "projectId"),
        param_text(params, "sessionId"),
    ) {
        if super::records::read_thread(db, pid, sid)?.is_some() {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Worker threads cannot change the coordinator playbook.".to_string(),
            });
        }
    }
    let mut playbooks = Playbooks::read(db)?;
    if params.get("clearSectionOverrides").and_then(Value::as_bool) == Some(true) {
        let owner_id = section_target_owner(repository, params, None)?;
        match owner_id {
            Some(owner_id) => {
                playbooks.project_section_overrides.remove(&owner_id);
            }
            None => playbooks.section_overrides.clear(),
        }
        return playbooks.write(db);
    }
    if let Some(section_val) = params.get("sectionOverride") {
        let Some(entry) = section_val.as_object() else {
            return Err(DomainStateError::bad_request(
                "Pass sectionOverride as { section, text?, reset?, scope?, projectId? }.",
            ));
        };
        let Some(raw_section) = param_text(entry, "section") else {
            return Err(DomainStateError::bad_request(
                "Name the playbook section to override (run `ghostex coordinator playbook --sections` to list them).",
            ));
        };
        let owner_id = section_target_owner(repository, params, Some(entry))?;
        let (base_playbook, _) = resolve_playbook(db, repository, owner_id.as_deref())?;
        let (_, sections) = parse_playbook_sections(&base_playbook);
        let scope_existing = match owner_id.as_deref() {
            Some(id) => playbooks.project_sections(id).cloned().unwrap_or_default(),
            None => playbooks.section_overrides.clone(),
        };
        let Some((section_id, heading, shipped_body)) =
            match_section_id(raw_section, &sections, &scope_existing)
        else {
            let valid: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
            return Err(DomainStateError::bad_request(format!(
                "No playbook section matched \"{raw_section}\". Sections: {}.",
                valid.join(", ")
            )));
        };
        let reset = entry.get("reset").and_then(Value::as_bool) == Some(true);
        let next_text = if reset {
            ""
        } else {
            match entry.get("text") {
                Some(Value::String(text)) => text.trim(),
                Some(Value::Null) | None => "",
                Some(_) => {
                    return Err(DomainStateError::bad_request(
                        "Pass sectionOverride.text as text.",
                    ));
                }
            }
        };
        let default_body = match owner_id.as_deref() {
            Some(_) => playbooks
                .section_overrides
                .get(&section_id)
                .and_then(SectionOverride::from_value)
                .map(|g| g.text)
                .unwrap_or_else(|| shipped_body.clone()),
            None => shipped_body.clone(),
        };
        let remove = reset
            || next_text.is_empty()
            || (!default_body.is_empty() && next_text == default_body.trim());
        match owner_id.as_deref() {
            Some(id) => {
                let mut map = playbooks.project_sections(id).cloned().unwrap_or_default();
                if remove {
                    map.remove(&section_id);
                } else {
                    map.insert(
                        section_id,
                        SectionOverride {
                            heading,
                            text: next_text.to_string(),
                            base: digest(&default_body),
                            updated_at: Utc::now().to_rfc3339(),
                        }
                        .to_value(),
                    );
                }
                if map.is_empty() {
                    playbooks.project_section_overrides.remove(id);
                } else {
                    playbooks
                        .project_section_overrides
                        .insert(id.to_string(), Value::Object(map));
                }
            }
            None => {
                if remove {
                    playbooks.section_overrides.remove(&section_id);
                } else {
                    playbooks.section_overrides.insert(
                        section_id,
                        SectionOverride {
                            heading,
                            text: next_text.to_string(),
                            base: digest(&default_body),
                            updated_at: Utc::now().to_rfc3339(),
                        }
                        .to_value(),
                    );
                }
            }
        }
        let total = playbooks.total_override_chars(owner_id.as_deref());
        if total > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The playbook overrides are limited to {} characters in total (this would be {}).",
                group_thousands(COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS),
                group_thousands(total),
            )));
        }
        return playbooks.write(db);
    }
    if let Some(overrides) = params.get("overrides") {
        let Some(text) = overrides.as_str() else {
            return Err(DomainStateError::bad_request("Pass the overrides as text."));
        };
        if text.trim().chars().count() > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The playbook overrides are limited to {} characters.",
                group_thousands(COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS)
            )));
        }
        // Saved as the All projects Extra rules (`Playbooks::with_extra_rules`, issue #1664).
        playbooks.set_overrides(text);
        return playbooks.write(db);
    }
    let owner_id = match param_text(params, "projectId") {
        Some(project_id) => {
            Some(text_of(&playbook_owner(repository, project_id)?, "projectId").to_string())
        }
        None => None,
    };
    let default = match &owner_id {
        Some(_) => playbooks.all_projects_in_effect().0,
        None => shipped_playbook(),
    };
    let mut copy = match &owner_id {
        Some(owner_id) => playbooks.project(owner_id),
        None => playbooks.all.clone(),
    };
    let reset = params.get("reset").and_then(Value::as_bool) == Some(true);
    let text = params.get("text").and_then(Value::as_str);
    let enabled = params.get("enabled").and_then(Value::as_bool);
    if !reset && text.is_none() && enabled.is_none() {
        return Err(DomainStateError::bad_request(
            "Pass sectionOverride, clearSectionOverrides: true, overrides, retireOldCopies: true, reset: true, or enabled: true or false.",
        ));
    }
    if !reset && text.is_some() {
        return Err(DomainStateError::bad_request(
            "Ghostex's playbook is no longer edited as a full copy, so updates keep arriving: override a section (`ghostex coordinator playbook --set-section <id>`) or add rules (`--set-overrides`) instead.",
        ));
    }
    if reset {
        copy = None;
    } else if let Some(text) = text {
        let text = text.trim();
        if text.chars().count() > COORDINATOR_PLAYBOOK_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The coordinator playbook is limited to {COORDINATOR_PLAYBOOK_MAX_CHARS} characters."
            )));
        }
        if text.is_empty() {
            return Err(DomainStateError::bad_request(
                "An empty playbook would leave coordinators without their role. Use Reset to Default to go back to the default playbook.",
            ));
        }
        copy = if text == default.trim() {
            None
        } else {
            Some(EditedPlaybook {
                text: text.to_string(),
                enabled: enabled.unwrap_or_else(|| copy.as_ref().is_none_or(|copy| copy.enabled)),
                base: digest(&default),
                updated_at: Utc::now().to_rfc3339(),
            })
        };
    } else if let Some(enabled) = enabled {
        let Some(existing) = copy.as_mut() else {
            return Err(DomainStateError::bad_request(
                "There is no edited playbook to turn on or off here; it already uses the default one.",
            ));
        };
        existing.enabled = enabled;
    }
    match owner_id {
        Some(owner_id) => match copy {
            Some(copy) => {
                playbooks.projects.insert(owner_id, copy.to_value());
            }
            None => {
                playbooks.projects.remove(&owner_id);
            }
        },
        None => playbooks.all = copy,
    }
    playbooks.write(db)
}

/// The guide (playbook in effect with per-section overrides applied, plus the reply format and any
/// legacy appended overrides) for an orchestrator, its version digest, its base source, and whether
/// any section override was applied.
#[cfg(test)]
fn guide_for_detailed(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    guide_for_detailed_version(
        db,
        repository,
        paths,
        project_id,
        super::v2_rollout::CoordinatorVersion::V2,
        None,
    )
}

pub(super) fn panel_defaults(
    db: &Connection,
    repo: &DomainRepository<'_>,
    paths: &GxserverPaths,
    k: &SessionKey,
) -> Result<Value, DomainStateError> {
    let pid = Some(k.0.as_str()).filter(|s| !s.is_empty());
    let c = super::customize::resolve_customization(db, repo, paths, pid);
    let playbooks = Playbooks::read(db)?;
    let version = panel_version(db, k);
    let (mut base, source) = resolve_playbook(db, repo, pid)?;
    if source == PlaybookSource::Shipped && version == super::v2_rollout::CoordinatorVersion::V1 {
        base = super::role::coordinator_playbook_v1().into();
    }
    let owner = pid.and_then(|id| playbook_owner(repo, id).ok());
    let project = owner
        .as_ref()
        .and_then(|v| playbooks.project_sections(text_of(v, "projectId")));
    let (effective, _) = apply_section_overrides(&base, &playbooks.section_overrides, project);
    let (preamble, sections) = parse_playbook_sections(&effective);
    let sections: Vec<_> = sections
        .into_iter()
        .map(|s| json!({"id":s.id,"label":s.heading,"body":s.body}))
        .collect();
    let checks = super::project_checks(paths, repo, &k.0);
    let legacy_overrides = if version == super::v2_rollout::CoordinatorVersion::V1 {
        playbooks.overrides_text()
    } else {
        String::new()
    };
    Ok(
        json!({"mode":c.mode.as_str(),"workerRules":c.worker_rules,"extraRules":c.extra_rules,"customPrompt":if c.custom_coordinator_prompt.is_empty(){super::customize::MINIMAL_CUSTOM_COORDINATOR_STARTER}else{&c.custom_coordinator_prompt},"workItems":c.work_items,"inboxAndPages":c.inbox_and_pages,"autoHeal":c.auto_heal,"replyLengthCheck":checks.reply_length_check,"reminders":checks.reminders,"blockSubagents":c.block_subagents,"sections":sections,"preamble":preamble,"overrides":legacy_overrides,"firstLine":super::role::coordinator_skill_line("")}),
    )
}

fn guide_for_detailed_version(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
    coord_version: super::v2_rollout::CoordinatorVersion,
    key: Option<&SessionKey>,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    let local = key
        .map(|k| super::control::config(db, k))
        .transpose()?
        .unwrap_or_default();
    guide_with_controls(db, repository, paths, project_id, coord_version, &local)
}
fn panel_version(db: &Connection, k: &SessionKey) -> super::v2_rollout::CoordinatorVersion {
    if k.1.is_empty() {
        super::versions::new_coordinator_generation()
    } else {
        super::v2_rollout::coordinator_version(db, k)
    }
}
pub(super) fn panel_preview(
    db: &Connection,
    repo: &DomainRepository<'_>,
    paths: &GxserverPaths,
    k: &SessionKey,
    c: &super::control::Config,
) -> Result<String, DomainStateError> {
    guide_with_controls(db, repo, paths, Some(&k.0), panel_version(db, k), c).map(|result| result.0)
}
fn guide_with_controls(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
    coord_version: super::v2_rollout::CoordinatorVersion,
    local: &super::control::Config,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    // CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1110):
    // When Custom Coordinator mode is active (globally for All projects or for this project),
    // return the user's custom coordinator prompt + opted-in Ghostex tools instead of the
    // shipped Ghostex playbook. Running coordinators still receive PLAYBOOK_CHANGED_NOTE on edits.
    // Read first: it moves old overrides into the Extra rules `resolve_customization` reads.
    let playbooks = Playbooks::read(db)?;
    let mut custom = super::customize::resolve_customization(db, repository, paths, project_id);
    local.customize(&mut custom);
    if custom.mode == super::customize::CoordinatorMode::Custom {
        let guide = super::customize::compose_custom_coordinator_guide(&custom);
        let version = digest(&guide);
        let source = if project_id.is_some() && !custom.inherits_mode {
            PlaybookSource::Project
        } else {
            PlaybookSource::AllProjects
        };
        return Ok((guide, version, source, false));
    }
    let (resolved_playbook, source) = resolve_playbook(db, repository, project_id)?;
    let base_playbook = if source == PlaybookSource::Shipped
        && coord_version == super::v2_rollout::CoordinatorVersion::V1
    {
        super::role::coordinator_playbook_v1().to_string()
    } else {
        resolved_playbook
    };
    let owner_id = project_id
        .filter(|id| !id.trim().is_empty())
        .and_then(|id| playbook_owner(repository, id).ok())
        .map(|owner| text_of(&owner, "projectId").to_string());
    let project_map = owner_id
        .as_deref()
        .and_then(|id| playbooks.project_sections(id));
    let (effective_playbook, has_section_override) =
        apply_section_overrides(&base_playbook, &playbooks.section_overrides, project_map);
    let mut replacements = Map::new();
    for (id, text) in &local.sections {
        replacements.insert(id.clone(), json!({"text":text,"heading":id}));
    }
    let (effective_playbook, local_override) =
        apply_section_overrides(&effective_playbook, &replacements, None);
    let has_section_override = has_section_override || local_override;
    // The overrides are the All projects Extra rules (`Playbooks::with_extra_rules`), which
    // `custom.extra_rules` already carries for v2; v1 keeps reading them as overrides.
    let mut overrides = if coord_version == super::v2_rollout::CoordinatorVersion::V2 {
        String::new()
    } else {
        playbooks.overrides_text()
    };
    if !custom.extra_rules.is_empty() && !overrides.contains(&custom.extra_rules) {
        if overrides.is_empty() {
            overrides = custom.extra_rules.clone();
        } else {
            overrides = format!("{}\n\n{}", overrides.trim_end(), custom.extra_rules);
        }
    }
    let guide =
        coordinator_guide_for_version(&effective_playbook, &overrides, paths, coord_version);
    let version = digest(&guide);
    Ok((guide, version, source, has_section_override))
}

/// The guide (playbook in effect plus the reply format) for an orchestrator, and its version.
#[cfg(test)]
fn guide_for(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
) -> Result<(String, String, PlaybookSource), DomainStateError> {
    let (guide, version, source, _) = guide_for_detailed(db, repository, paths, project_id)?;
    Ok((guide, version, source))
}

fn guide_read_key(key: &SessionKey) -> String {
    format!("{}:{}", key.0, key.1)
}

fn recorded<'a>(records: &'a Value, key: &SessionKey) -> Option<&'a str> {
    records.get(guide_read_key(key)).and_then(Value::as_str)
}

/// Whether this coordinator ever read its playbook (`ghostex coordinator guide`).
pub(crate) fn has_read_guide(db: &Connection, key: &SessionKey) -> Result<bool, DomainStateError> {
    Ok(recorded(&read_metadata(db, GUIDE_READS_METADATA_KEY)?, key).is_some())
}

/// The line `ghostex orchestrator status` prints when the guide changed since this orchestrator
/// last read it, or when it never read one (an orchestrator older than the read record).
pub fn playbook_status_notice(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    // CDXC:Coordinators 2026-12-16 DECISION (version_upgrades.rs): Coordinator v1 is deprecated
    // and frozen: never tell v1 sessions their playbook changed.
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(None);
    }
    let (_, version, _, _) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    Ok(match recorded(&reads, key) {
        Some(read) if read == version => None,
        Some(_) => Some("Your playbook changed since you last read it: run `ghostex coordinator guide --changes` now and follow it from here on.".to_string()),
        None => Some("You have not read your playbook yet: run `ghostex coordinator guide` now and follow it from here on.".to_string()),
    })
}

/// Whether coordinator `key` last read the guide it has now.
pub fn guide_read_is_current(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<bool, DomainStateError> {
    Ok(playbook_status_notice(db, repository, key)?.is_none())
}

/// Everything after the shipped playbook body in a composed guide: reply format, optional Grok Bot
/// note, and `## The user's overrides` (`role.rs` `coordinator_guide_for`).
fn guide_non_shipped_suffix(guide: &str) -> Option<&str> {
    guide.find("\n\nReply format:").map(|index| &guide[index..])
}

/// Records coordinator `key` as having read the guide it has now, when only the shipped playbook
/// changed since its last read: either there are no overrides/section overrides, or the guide's
/// non-shipped suffix (reply format + user overrides) is identical to the coordinator's last-read
/// guide text. Then everything that changed came with the Coordinator minor update note just
/// delivered (`version_upgrades.rs`), so no redundant "playbook changed" notice fires next.
/// Answers whether it recorded the read.
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// The guide's version is a digest of the whole text, overrides and the reply format included, so a shipped change and a change of the user's own overrides look the same to it.
/// CDXC:Coordinators 2026-12-09 WHY:
/// W187: users who keep static global overrides in `coordinatorPlaybooks.overrides` previously had
/// `record_shipped_guide_read` return `false` on every version upgrade, which caused a redundant
/// "Your playbook changed" nag right after the version-upgrade note. Comparing the non-shipped
/// suffix (`\n\nReply format:` onward, which holds the reply format and `## The user's overrides`)
/// against the coordinator's last-read guide text lets static overrides advance cleanly while still
/// notifying whenever the user actually edited their overrides or Marked handovers setting.
pub fn record_shipped_guide_read(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<bool, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    let (guide, version, source, has_section_override) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    if source != PlaybookSource::Shipped || has_section_override {
        return Ok(false);
    }
    let has_overrides = !playbook_overrides(db)?.is_empty();
    if has_overrides {
        let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
        let texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
        let last_suffix = recorded(&reads, key)
            .and_then(|last_version| texts.get(last_version)?.as_str())
            .and_then(guide_non_shipped_suffix);
        let current_suffix = guide_non_shipped_suffix(&guide);
        if last_suffix.is_none() || last_suffix != current_suffix {
            return Ok(false);
        }
    }
    in_write_transaction(db, |db| record_guide_read(db, key, &version, &guide))?;
    Ok(true)
}

/// `{ version: firstSeenAt }`: when each guide version in use was first seen, so Settings >
/// Coordinators can say since when a coordinator is behind.
const GUIDE_SINCE_METADATA_KEY: &str = "coordinatorGuideSince";

/// Whether a coordinator follows the newest rules: `{ state: "current" | "changed" | "unread",
/// since? }` (`since`: when the guide it has not read yet first appeared).
///
/// CDXC:Coordinators 2026-12-08 WHY: The desktop's Settings > Coordinators no longer lists coordinators with Tell it to re-read (user: "remove this section please", superseding Q400/Q402), but `/api/readCoordinatorSettings` keeps answering `rules` and `/api/tellCoordinatorReread` keeps working because phone apps already installed still show that list.
pub fn guide_read_state(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Value, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(json!({ "state": "current" }));
    }
    let (_, version, _, _) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let state = match recorded(&reads, key) {
        Some(read) if read == version => return Ok(json!({ "state": "current" })),
        Some(_) => "changed",
        None => "unread",
    };
    let since = in_write_transaction(db, |db| {
        let mut since = read_metadata(db, GUIDE_SINCE_METADATA_KEY)?;
        if let Some(at) = since.get(&version).and_then(Value::as_str) {
            return Ok(at.to_string());
        }
        let at = now_iso();
        since[version.as_str()] = json!(at);
        // Only a few versions are ever in use at once; keep the newest 20.
        if let Some(map) = since.as_object_mut() {
            while map.len() > 20 {
                let oldest = map
                    .iter()
                    .min_by(|a, b| a.1.as_str().cmp(&b.1.as_str()))
                    .map(|(version, _)| version.clone());
                match oldest {
                    Some(oldest) => {
                        map.remove(&oldest);
                    }
                    None => break,
                }
            }
        }
        write_metadata(db, GUIDE_SINCE_METADATA_KEY, &since)?;
        Ok(at)
    })?;
    Ok(json!({ "state": state, "since": since }))
}

/// Whether the next message to an orchestrator carries the note to re-read its guide: its last
/// read is not this version, it was not told about this version yet, and it is not a new
/// orchestrator still on its way to its first read (its first prompt sends it there).
fn guide_note_due(read: Option<&str>, noted: Option<&str>, version: &str) -> bool {
    if read == Some(version) || noted == Some(version) {
        return false;
    }
    !(read.is_none() && noted == Some(NEW_COORDINATOR_NOTE))
}

/// The note added under the next message to an orchestrator whose guide changed since it last
/// read it, and the guide version it is about; `None` when it is not due (see [`guide_note_due`]).
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User approved: "After an update changes the guide, every existing coordinator is told to re-read it at its next turn, with no action from the user." The status notice alone missed two cases: an orchestrator that never ran `ghostex coordinator guide` (it predates the read record) on the shipped playbook got none, and an old playbook may never send it to `status` again. So every message that reaches an orchestrator (the user's chat box, thread reports, `ghostex agents send`, queued rows) passes the chat send (session_chat_queue_runtime/send.rs), which adds this note under it, once per guide version: the note is recorded once the message is delivered, and reading the guide records the read, so neither repeats it. Idle orchestrators are not woken for it. A never-read orchestrator counts as changed on the shipped playbook too; one created since then is marked `new` at creation (`mark_new_coordinator`), because its first prompt already sends it to the guide.
pub fn playbook_update_note(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Option<(String, String)>, DomainStateError> {
    if super::records::read_coordinator(db, &key.0, &key.1)?.is_none() {
        return Ok(None);
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    // CDXC:Coordinators 2026-12-16 DECISION (version_upgrades.rs): Coordinator v1 is deprecated
    // and frozen: never append playbook-changed reminders onto v1 sessions.
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(None);
    }
    let (_, version, source, has_section_override) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
    if !guide_note_due(recorded(&reads, key), recorded(&notes, key), &version) {
        return Ok(None);
    }
    // Written in the chat core, which recognises the note under the turn the agent records
    // (packages/gx-chat-core/src/session/appended_notes.rs), so the user's message shows once.
    use ghostex_gx_chat_core::session::appended_notes::{
        PLAYBOOK_CHANGED_BY_UPDATE_NOTE, PLAYBOOK_CHANGED_NOTE,
    };
    // Ghostex's own playbook with no overrides can only have changed with an update.
    let note = match source {
        PlaybookSource::Shipped if !has_section_override && playbook_overrides(db)?.is_empty() => {
            PLAYBOOK_CHANGED_BY_UPDATE_NOTE
        }
        _ => PLAYBOOK_CHANGED_NOTE,
    };
    Ok(Some((note.to_string(), version)))
}

/// Records that an orchestrator was told about guide `version`, so later messages go without it.
pub fn record_playbook_update_note(
    db: &Connection,
    key: &SessionKey,
    version: &str,
) -> Result<(), DomainStateError> {
    in_write_transaction(db, |db| {
        let mut notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
        notes[guide_read_key(key)] = json!(version);
        write_metadata(db, GUIDE_NOTES_METADATA_KEY, &notes)
    })
}

/// Marks a just-created orchestrator, whose first prompt sends it to the guide, so its messages
/// before that first read carry no note.
pub fn mark_new_coordinator(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    in_write_transaction(db, |db| {
        let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
        let notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
        if recorded(&reads, key).is_some() || recorded(&notes, key).is_some() {
            return Ok(());
        }
        record_playbook_update_note(db, key, NEW_COORDINATOR_NOTE)
    })
}

/// Runs `work` in one `BEGIN IMMEDIATE` transaction, or inside the transaction `db` is already in.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// The guide records (`coordinatorGuideReads`, `coordinatorGuideNotes`, `coordinatorGuideTexts`) are each one JSON object for every coordinator, read, changed and written back whole, and gxserver serves requests on several SQLite connections at once. Two coordinators reading their guide together each wrote back the object they had read, so the later write dropped the other's last read: it was then told it had never read its playbook, or got the full guide instead of its changes. Every read-and-write of these records takes the write lock first, so the second one reads what the first wrote.
pub(crate) fn in_write_transaction<T>(
    db: &Connection,
    work: impl FnOnce(&Connection) -> Result<T, DomainStateError>,
) -> Result<T, DomainStateError> {
    if !db.is_autocommit() {
        return work(db);
    }
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    let value = work(&transaction)?;
    transaction.commit().map_err(sql_error)?;
    Ok(value)
}

/// Moves a coordinator's guide records (its last read and the last note it was told about) from
/// session `from` to session `to`, when `to` has none of its own: a restored coordinator and a
/// Chief of Staff's new chat keep their place, and the old key stops holding a guide text.
pub fn carry_guide_records(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    in_write_transaction(db, |db| {
        super::control::carry(db, from, to)?;
        for metadata_key in [GUIDE_READS_METADATA_KEY, GUIDE_NOTES_METADATA_KEY] {
            let mut records = read_metadata(db, metadata_key)?;
            let Some(records_map) = records.as_object_mut() else {
                continue;
            };
            let Some(value) = records_map.remove(&guide_read_key(from)) else {
                continue;
            };
            records_map.entry(guide_read_key(to)).or_insert(value);
            write_metadata(db, metadata_key, &records)?;
        }
        Ok(())
    })
}

/// The `projectId:sessionId` keys of every coordinator this computer has.
fn coordinator_keys(
    db: &Connection,
) -> Result<std::collections::HashSet<String>, DomainStateError> {
    let mut statement = db
        .prepare("SELECT projectId, sessionId FROM coordinators")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(format!(
                "{}:{}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// What `guide --changes` prints for orchestrator `key` instead of the full `guide`: only what
/// changed since its last read, or a line saying nothing did. `None` when it has to read the
/// whole guide: it never read one, the text it read was not kept (read before `--changes`
/// existed), or most of the guide changed.
fn changes_since_last_read(
    db: &Connection,
    key: &SessionKey,
    guide: &str,
) -> Result<Option<String>, DomainStateError> {
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
    let Some(last) = recorded(&reads, key).and_then(|version| texts.get(version)?.as_str()) else {
        return Ok(None);
    };
    Ok(match super::guide_changes::guide_changes(last, guide) {
        super::guide_changes::GuideChanges::Unchanged => Some(
            "Your playbook has not changed since you last read it: keep following it.\n"
                .to_string(),
        ),
        super::guide_changes::GuideChanges::Changed(text) => Some(text),
        super::guide_changes::GuideChanges::MostlyNew => None,
    })
}

/// Records that orchestrator `key` read guide `version`, keeps that version's text for its next
/// `--changes`, drops the records of sessions that are no longer coordinators, and drops the
/// texts no coordinator's last read names any more. Runs inside the caller's write transaction.
fn record_guide_read(
    db: &Connection,
    key: &SessionKey,
    version: &str,
    guide: &str,
) -> Result<(), DomainStateError> {
    let coordinators = coordinator_keys(db)?;
    let mut reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    reads[guide_read_key(key)] = json!(version);
    if let Some(reads) = reads.as_object_mut() {
        reads.retain(|key, _| coordinators.contains(key));
    }
    write_metadata(db, GUIDE_READS_METADATA_KEY, &reads)?;
    let mut notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
    if let Some(notes_map) = notes.as_object_mut() {
        let before = notes_map.len();
        notes_map.retain(|key, _| coordinators.contains(key));
        if notes_map.len() != before {
            write_metadata(db, GUIDE_NOTES_METADATA_KEY, &notes)?;
        }
    }
    let mut texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
    texts[version] = json!(guide);
    let read_versions: std::collections::HashSet<&str> = reads
        .as_object()
        .into_iter()
        .flat_map(|reads| reads.values().filter_map(Value::as_str))
        .collect();
    if let Some(texts) = texts.as_object_mut() {
        texts.retain(|version, _| read_versions.contains(version.as_str()));
    }
    write_metadata(db, GUIDE_TEXTS_METADATA_KEY, &texts)
}

/// The rules a coordinator is shown under its first message after a compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RulesShown {
    pub note: String,
    version: String,
    guide: String,
}

/// The guide and the memory notes as they stand now, for the message that follows a compaction;
/// `None` for Coordinator v1, which is frozen, or when they can't be read.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User (Q2585 "Yes, automatic"), asked whether a long chat keeps following old rules: after every compaction Ghostex shows the coordinator its current rules and memory notes instead of asking it to read them. In 30 of one coordinator's 44 compactions it had sent `ghostex coordinator guide` to /dev/null, which counted as read, and a rule its own summary had dropped was broken 26 times out of 27 until the guide was shown again. No setting, no button and no fresh chat ("so no need to start new chat yea?").
/// SEE-ALSO: server/src/acp/claude_session_start_hook.rs (what a compaction is told to keep), server/src/coordinators/versions.rs (`upgrade_message`).
pub(super) fn rules_after_compaction(
    db: &Connection,
    paths: &GxserverPaths,
    key: &SessionKey,
    session: &Value,
) -> Option<RulesShown> {
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return None;
    }
    let repository = DomainRepository::new(db, session["serverId"].as_str().unwrap_or_default());
    let (guide, version, _, _) = guide_for_detailed_version(
        db,
        &repository,
        paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )
    .ok()?;
    let record = super::records::read_coordinator(db, &key.0, &key.1).ok()??;
    let mut text = format!(
        "Your context was compacted. These are your current rules and memory notes. Where your summary says something else, follow these. Don't run `ghostex coordinator guide` or `status memory` again now.\n\n{}",
        guide.trim()
    );
    let instructions = record.instructions.trim();
    if !instructions.is_empty() {
        text.push_str(&format!("\n\n## Standing instructions\n\n{instructions}"));
    }
    if let Some(chapter) = crate::flow_lanes::new_lane_chapter(db, paths, session) {
        text.push_str(&format!("\n\n{}", chapter.trim()));
    }
    if !record.memory.is_empty() {
        text.push_str("\n\n## Memory notes\n");
        for (index, note) in record.memory.iter().enumerate() {
            text.push_str(&format!("\n{}. {}", index + 1, note.text.trim()));
        }
    }
    Some(RulesShown {
        // What a user or an agent wrote must not end the block it rides in.
        note: ghostex_gx_chat_core::session::appended_notes::neutralised_held_note(&text),
        version,
        guide,
    })
}

/// Records the rules shown as read, once the message that carried them is delivered.
pub(super) fn record_rules_shown(db: &Connection, key: &SessionKey, shown: &RulesShown) {
    let _ = in_write_transaction(db, |db| {
        record_guide_read(db, key, &shown.version, &shown.guide)
    });
}

/// `/api/readCoordinatorPlaybook` `{ projectId? }`, `/api/setCoordinatorPlaybook`
/// `{ overrides }` (blank removes them), `{ retireOldCopies: true }` (saves every old full copy
/// as a Markdown file, removes them all and answers their paths as `savedFiles`), or
/// `{ projectId?, reset? | enabled? }` for one old copy (a worktree's id means its project; no
/// `projectId`: the all-projects copy), and `/api/readCoordinatorGuide`
/// `{ projectId?, sessionId?, changes? }` (records the read for that orchestrator; `changes`
/// answers only what changed since its last read when it can, `changesOnly` says so).
pub fn handle_coordinator_playbook_endpoint(
    endpoint_path: &str,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = param_text(params, "projectId");
    match endpoint_path {
        "/api/readCoordinatorGuide" => {
            let paths = crate::paths::get_gxserver_paths(None);
            let reader = match (project_id, param_text(params, "sessionId")) {
                (Some(project_id), Some(session_id))
                    if super::records::read_coordinator(db, project_id, session_id)?.is_some() =>
                {
                    Some((project_id.to_string(), session_id.to_string()))
                }
                _ => None,
            };
            let explicit_version = param_text(params, "version")
                .and_then(super::v2_rollout::CoordinatorVersion::parse);
            let coord_version = explicit_version.unwrap_or_else(|| match &reader {
                Some(key) => super::v2_rollout::coordinator_version(db, key),
                None => super::v2_rollout::CoordinatorVersion::V2,
            });
            let (guide, version, source, _) = guide_for_detailed_version(
                db,
                repository,
                &paths,
                project_id,
                coord_version,
                reader.as_ref(),
            )?;
            let wants_changes = params.get("changes").and_then(Value::as_bool) == Some(true);
            let mut upgraded_release = None;
            let changes = match &reader {
                Some(key) => in_write_transaction(db, |db| {
                    let changes = if wants_changes {
                        changes_since_last_read(db, key, &guide)?
                    } else {
                        None
                    };
                    record_guide_read(db, key, &version, &guide)?;
                    // CDXC:Coordinators 2026-12-09 WHY: W187: when a coordinator reads the full
                    // current shipped playbook (e.g. on start or after context compaction),
                    // advance its recorded Coordinator release immediately so `status` shows the
                    // current version and `version_upgrades` does not send a duplicate note.
                    if explicit_version.is_none()
                        && source == PlaybookSource::Shipped
                        && changes.is_none()
                    {
                        let from = super::v2_rollout::coordinator_release(db, key);
                        let to = super::versions::latest_release(coord_version);
                        if from < to {
                            super::v2_rollout::set_coordinator_release(db, key, to)?;
                            upgraded_release = Some((from, to));
                        }
                    }
                    Ok(changes)
                })?,
                None => None,
            };
            if let (Some(key), Some((from, to))) = (&reader, upgraded_release) {
                if let Ok(Some(session)) = repository.get_session(&key.0, &key.1) {
                    super::versions::report_upgraded(&session, from, to);
                }
            }
            let changes_only = changes.is_some();
            // CDXC:Coordinators 2026-11-18 DECISION: GitHub #665, user: "no need to mention that model isn't best to the AI itself". The guide never mentions the model a coordinator runs on; a low-end pick is noted to the user in the model picker (gx-protocol `coordinator_model_may_degrade`).
            let mut guide = changes.unwrap_or(guide);
            // After the read was recorded: what is true of this chat alone is no change of the guide.
            if let Some(session) = reader
                .as_ref()
                .and_then(|key| repository.get_session(&key.0, &key.1).ok()?)
            {
                if let Some(chapter) = crate::flow_lanes::new_lane_chapter(db, &paths, &session) {
                    guide = format!("{}\n\n{chapter}", guide.trim_end());
                }
            }
            let release = match &reader {
                Some(key) if explicit_version.is_none() => {
                    super::v2_rollout::coordinator_release(db, key)
                }
                _ => super::versions::latest_release(coord_version),
            };
            Ok(json!({
                "guide": guide,
                "version": version,
                "coordinatorVersion": coord_version.as_str(),
                "coordinatorRelease": release.to_string(),
                "source": source.as_str(),
                "changesOnly": changes_only,
            }))
        }
        "/api/setCoordinatorPlaybook" => {
            if params.get("retireOldCopies").and_then(Value::as_bool) == Some(true) {
                let paths = crate::paths::get_gxserver_paths(None);
                let saved =
                    retire_old_copies(db, repository, &paths.root_dir.join(OLD_PLAYBOOKS_DIR))?;
                let mut view = playbook_view(db, repository, project_id)?;
                view["savedFiles"] = json!(saved);
                return Ok(view);
            }
            if let Some(customize_map) = params.get("customize").and_then(Value::as_object) {
                if let (Some(pid), Some(sid)) = (
                    param_text(params, "projectId"),
                    param_text(params, "sessionId"),
                ) {
                    if super::records::read_thread(db, pid, sid)?.is_some() {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "Worker threads cannot change coordinator customization."
                                .to_string(),
                        });
                    }
                }
                let paths = crate::paths::get_gxserver_paths(None);
                let mut playbooks = Playbooks::read(db)?;
                let (_global_extra_sync, exported_dir, target_owner_id) =
                    super::customize::apply_customize_update(
                        db,
                        repository,
                        &paths,
                        customize_map,
                        "",
                    )?;
                let mut pb_dirty = false;
                if customize_map
                    .get("resetProjectScope")
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    if let Some(ref oid) = target_owner_id {
                        if playbooks.project_section_overrides.remove(oid).is_some() {
                            pb_dirty = true;
                        }
                    }
                }
                if let Some(section_updates) = customize_map
                    .get("sectionOverrides")
                    .and_then(Value::as_array)
                {
                    if pb_dirty {
                        playbooks.write(db)?;
                        pb_dirty = false;
                    }
                    let scope_name = if target_owner_id.is_some() {
                        "project"
                    } else {
                        "allProjects"
                    };
                    for item in section_updates {
                        let Some(obj) = item.as_object() else {
                            continue;
                        };
                        let mut sec_entry = obj.clone();
                        sec_entry.insert("scope".to_string(), json!(scope_name));
                        if let Some(ref oid) = target_owner_id {
                            sec_entry.insert("projectId".to_string(), json!(oid));
                        }
                        let mut sub_params = Map::new();
                        sub_params.insert("sectionOverride".to_string(), Value::Object(sec_entry));
                        set_playbook(db, repository, &sub_params)?;
                    }
                    playbooks = Playbooks::read(db)?;
                }
                if pb_dirty {
                    playbooks.write(db)?;
                }
                let view_project = target_owner_id
                    .as_deref()
                    .or_else(|| param_text(params, "targetProjectId"))
                    .or(
                        if customize_map.get("scope").and_then(Value::as_str) == Some("allProjects")
                        {
                            None
                        } else {
                            project_id
                        },
                    );
                let mut view = playbook_view(db, repository, view_project)?;
                if let Some(dir) = exported_dir {
                    view["exportedDir"] = json!(dir);
                }
                return Ok(view);
            }
            set_playbook(db, repository, params)?;
            let view_project = param_text(params, "targetProjectId")
                .or_else(|| {
                    params
                        .get("sectionOverride")
                        .and_then(Value::as_object)
                        .and_then(|o| param_text(o, "projectId"))
                })
                .or(project_id);
            playbook_view(db, repository, view_project)
        }
        _ => playbook_view(db, repository, project_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::insert_coordinator;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

    fn params(entries: Value) -> Map<String, Value> {
        entries.as_object().cloned().expect("params object")
    }

    fn note(
        db: &Connection,
        repository: &DomainRepository<'_>,
        key: &SessionKey,
    ) -> Option<String> {
        playbook_update_note(db, repository, key)
            .expect("note")
            .map(|(note, _)| note)
    }

    fn read_guide(db: &Connection, repository: &DomainRepository<'_>, key: &SessionKey) {
        let mut request = Map::new();
        request.insert("projectId".into(), json!(key.0));
        request.insert("sessionId".into(), json!(key.1));
        handle_coordinator_playbook_endpoint("/api/readCoordinatorGuide", db, repository, &request)
            .expect("read guide");
    }

    #[test]
    fn the_note_is_due_for_an_unread_or_old_guide_once_per_version() {
        // Never read, older than the read record: due on the shipped playbook too.
        assert!(guide_note_due(None, None, "v2"));
        // Read an old version: due.
        assert!(guide_note_due(Some("v1"), None, "v2"));
        // Read the current version: not due.
        assert!(!guide_note_due(Some("v2"), None, "v2"));
        // Already told about this version: not due again.
        assert!(!guide_note_due(Some("v1"), Some("v2"), "v2"));
        assert!(!guide_note_due(None, Some("v2"), "v2"));
        // Told about an older version that changed again: due.
        assert!(guide_note_due(Some("v1"), Some("v1b"), "v2"));
        // A new orchestrator before its first read: not due; once it read, changes count.
        assert!(!guide_note_due(None, Some(NEW_COORDINATOR_NOTE), "v2"));
        assert!(guide_note_due(Some("v1"), Some(NEW_COORDINATOR_NOTE), "v2"));
    }

    #[test]
    fn orchestrators_are_told_to_reread_a_changed_guide_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Notes", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let old = (project_id.clone(), "OLD".to_string());
        let fresh = (project_id.clone(), "NEW".to_string());
        let stranger = (project_id.clone(), "NOTCOORD".to_string());
        insert_coordinator(&db, &old.0, &old.1, "", "").expect("old coordinator");
        insert_coordinator(&db, &fresh.0, &fresh.1, "", "").expect("new coordinator");
        super::super::v2_rollout::mark_coordinator_v2(&db, &old).expect("v2 old");
        super::super::v2_rollout::mark_coordinator_v2(&db, &fresh).expect("v2 fresh");
        mark_new_coordinator(&db, &fresh).expect("mark new");

        // An ordinary session never gets the note.
        assert_eq!(note(&db, &repository, &stranger), None);
        // Never read and on the shipped playbook: the old orchestrator is told, once.
        let (text, version) = playbook_update_note(&db, &repository, &old)
            .expect("note")
            .expect("due");
        assert!(text.starts_with("Ghostex was updated and your playbook changed"));
        record_playbook_update_note(&db, &old, &version).expect("record");
        assert_eq!(note(&db, &repository, &old), None);
        // The new orchestrator's first prompt sends it to the guide: no note before its first read.
        assert_eq!(note(&db, &repository, &fresh), None);

        // Both read the current guide: nothing due, and status is quiet.
        read_guide(&db, &repository, &old);
        read_guide(&db, &repository, &fresh);
        assert_eq!(note(&db, &repository, &old), None);
        assert_eq!(note(&db, &repository, &fresh), None);
        assert_eq!(
            playbook_status_notice(&db, &repository, &old).expect("status"),
            None
        );

        // New overrides change the guide: both are told (they read an old version).
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "Never push without asking." })),
        )
        .expect("set overrides");
        let (text, version) = playbook_update_note(&db, &repository, &fresh)
            .expect("note")
            .expect("due");
        assert!(text.starts_with("Your playbook changed"));
        assert!(note(&db, &repository, &old).is_some());
        assert!(playbook_status_notice(&db, &repository, &fresh)
            .expect("status")
            .is_some());
        record_playbook_update_note(&db, &fresh, &version).expect("record");
        assert_eq!(note(&db, &repository, &fresh), None);
        // Reading the edited guide settles the old one without a note.
        read_guide(&db, &repository, &old);
        assert_eq!(note(&db, &repository, &old), None);
    }

    fn guide_changes_for(
        db: &Connection,
        repository: &DomainRepository<'_>,
        key: &SessionKey,
    ) -> (String, bool) {
        let mut request = Map::new();
        request.insert("projectId".into(), json!(key.0));
        request.insert("sessionId".into(), json!(key.1));
        request.insert("changes".into(), json!(true));
        let answer = handle_coordinator_playbook_endpoint(
            "/api/readCoordinatorGuide",
            db,
            repository,
            &request,
        )
        .expect("read guide changes");
        (
            answer["guide"].as_str().expect("guide").to_string(),
            answer["changesOnly"].as_bool().expect("changesOnly"),
        )
    }

    fn set_overrides(db: &Connection, repository: &DomainRepository<'_>, overrides: &str) {
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            db,
            repository,
            &params(json!({ "overrides": overrides })),
        )
        .expect("set overrides");
    }

    /// Issue #1664: `playbook --add-override` saves through `overrides`, and a v2 coordinator's
    /// guide prints them under "The user's overrides"; old overrides text moves over once.
    #[test]
    fn v2_guide_prints_overrides_and_old_overrides_move_once() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Overrides", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id.clone(), "COORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &coordinator).expect("mark v2");
        let mut request = Map::new();
        request.insert("projectId".into(), json!(project_id));
        request.insert("version".into(), json!("v2"));
        let v2_guide = |db: &Connection| {
            handle_coordinator_playbook_endpoint(
                "/api/readCoordinatorGuide",
                db,
                &repository,
                &request,
            )
            .expect("guide")["guide"]
                .as_str()
                .expect("guide text")
                .to_string()
        };

        // Old overrides saved before this fix move into Extra rules on the next read.
        write_metadata(
            &db,
            PLAYBOOKS_METADATA_KEY,
            &json!({ "projects": {}, "overrides": { "text": "OLD-OVERRIDE-MARKER" } }),
        )
        .expect("old overrides");
        let text = v2_guide(&db);
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
        assert!(text.contains("OLD-OVERRIDE-MARKER"));
        assert!(read_metadata(&db, PLAYBOOKS_METADATA_KEY)
            .expect("pb")
            .get("overrides")
            .is_none());

        // The reporter's repro: an added override is in the v2 guide.
        set_overrides(
            &db,
            &repository,
            "OLD-OVERRIDE-MARKER\n\nTEST-OVERRIDE-MARKER",
        );
        let text = v2_guide(&db);
        let heading = text
            .find(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING)
            .expect("overrides heading");
        assert!(text[heading..].contains("TEST-OVERRIDE-MARKER"));
        assert_eq!(text.matches("OLD-OVERRIDE-MARKER").count(), 1);

        // Cleared, and old text written again later is not imported a second time.
        set_overrides(&db, &repository, "");
        write_metadata(
            &db,
            PLAYBOOKS_METADATA_KEY,
            &json!({ "projects": {}, "overrides": { "text": "OLD-OVERRIDE-MARKER" } }),
        )
        .expect("old overrides again");
        let text = v2_guide(&db);
        assert!(!text.contains("OLD-OVERRIDE-MARKER"));
        assert!(!text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
    }

    #[test]
    fn guide_changes_prints_only_what_changed_since_the_last_read() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Changes", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id.clone(), "COORD".to_string());
        let unread = (project_id.clone(), "UNREAD".to_string());
        let stranger = (project_id.clone(), "NOTCOORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        insert_coordinator(&db, &unread.0, &unread.1, "", "").expect("unread coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &coordinator).expect("mark v2");
        crate::coordinators::mark_coordinator_v2(&db, &unread).expect("mark v2");
        let full = shipped_playbook();

        // Never read: the whole guide, and the read is recorded with its text.
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(!changes_only);
        assert!(text.starts_with(full.lines().next().expect("heading")));
        // Read again with nothing changed: one line instead of the playbook.
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(changes_only);
        assert!(text.starts_with("Your playbook has not changed"));

        // The first extra rule via v2 Customize: its heading, precedence line and rule, nothing else
        // (the same store as `overrides`, issue #1664).
        let set_v2_extra = |text: &str| {
            handle_coordinator_playbook_endpoint(
                "/api/setCoordinatorPlaybook",
                &db,
                &repository,
                &params(json!({ "customize": { "scope": "allProjects", "extraRules": text } })),
            )
            .expect("set v2 extra rules");
        };
        set_v2_extra("Never push without asking.");
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(changes_only);
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));
        assert!(text.contains("Never push without asking."));
        assert!(!text.contains("## Starting threads"));
        assert!(text.len() < full.len() / 5);

        // A second rule: only that rule.
        set_v2_extra("Never push without asking.\n\nAsk before deleting branches.");
        let (text, _) = guide_changes_for(&db, &repository, &coordinator);
        assert!(text.contains("Ask before deleting branches."));
        assert!(!text.contains("Never push without asking."));
        assert!(!text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));

        // A rule removed: listed as removed, the rest left out.
        set_v2_extra("Ask before deleting branches.");
        let (text, _) = guide_changes_for(&db, &repository, &coordinator);
        assert!(text
            .contains("Removed (Under \"The user's overrides\"):\n\nNever push without asking."));
        assert!(!text.contains("New or changed"));

        // A coordinator that never read one, and an ordinary session, get the whole guide.
        let (text, changes_only) = guide_changes_for(&db, &repository, &unread);
        assert!(!changes_only);
        assert!(text.contains("## Starting threads"));
        let (text, changes_only) = guide_changes_for(&db, &repository, &stranger);
        assert!(!changes_only);
        assert!(text.contains("## Starting threads"));

        // Only the texts some coordinator last read are kept.
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let texts = read_metadata(&db, GUIDE_TEXTS_METADATA_KEY).expect("texts");
        let mut kept: Vec<&String> = texts.as_object().expect("texts object").keys().collect();
        let mut read: Vec<&str> = reads
            .as_object()
            .expect("reads object")
            .values()
            .filter_map(Value::as_str)
            .collect();
        kept.sort();
        read.sort();
        read.dedup();
        assert_eq!(kept, read);
    }

    #[test]
    fn the_status_notice_names_guide_changes_and_the_note_keeps_its_wire_text() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Note", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id, "COORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        super::super::v2_rollout::mark_coordinator_v2(&db, &coordinator).expect("v2 coordinator");
        read_guide(&db, &repository, &coordinator);
        set_overrides(&db, &repository, "Never push without asking.");
        // The note stays the text every phone already strips from the user's message
        // (packages/gx-chat-core/src/session/appended_notes.rs); `status` names `--changes`.
        let text = note(&db, &repository, &coordinator).expect("due");
        assert_eq!(
            text,
            ghostex_gx_chat_core::session::appended_notes::PLAYBOOK_CHANGED_NOTE
        );
        assert!(!text.contains("--changes"));
        let notice = playbook_status_notice(&db, &repository, &coordinator)
            .expect("status")
            .expect("changed");
        assert!(notice.contains("`ghostex coordinator guide --changes`"));
    }

    fn new_project(repository: &DomainRepository<'_>, name: &str) -> String {
        repository
            .create_project(&params(
                json!({ "name": name, "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string()
    }

    fn last_read<'a>(records: &'a Value, key: &SessionKey) -> Option<&'a str> {
        recorded(records, key)
    }

    #[test]
    fn a_guide_read_waits_for_another_coordinators_record_instead_of_dropping_it() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let setup = open_gxserver_database(&paths).expect("open db");
        let project_id = new_project(&DomainRepository::new(&setup, "S1"), "Overlap");
        let first = (project_id.clone(), "FIRST".to_string());
        let second = (project_id.clone(), "SECOND".to_string());
        insert_coordinator(&setup, &first.0, &first.1, "", "").expect("first");
        insert_coordinator(&setup, &second.0, &second.1, "", "").expect("second");
        drop(setup);

        // Connection B is mid-way through recording the second coordinator's read: it holds the
        // write lock and has written a record connection A cannot see yet.
        let other = open_gxserver_database(&paths).expect("open db B");
        other.execute_batch("BEGIN IMMEDIATE").expect("begin B");
        let mut reads = read_metadata(&other, GUIDE_READS_METADATA_KEY).expect("reads");
        reads[guide_read_key(&second)] = json!("second-version");
        write_metadata(&other, GUIDE_READS_METADATA_KEY, &reads).expect("write B");

        // Connection A records the first coordinator's read meanwhile.
        let reader_paths = paths.clone();
        let reader_key = first.clone();
        let reader = std::thread::spawn(move || {
            let db = open_gxserver_database(&reader_paths).expect("open db A");
            let repository = DomainRepository::new(&db, "S1");
            read_guide(&db, &repository, &reader_key);
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        other.execute_batch("COMMIT").expect("commit B");
        reader.join().expect("reader");

        let after = open_gxserver_database(&paths).expect("open db");
        let reads = read_metadata(&after, GUIDE_READS_METADATA_KEY).expect("reads");
        assert_eq!(last_read(&reads, &second), Some("second-version"));
        assert!(last_read(&reads, &first).is_some());
    }

    #[test]
    fn a_restored_coordinator_keeps_its_guide_record_and_gone_ones_are_dropped() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = new_project(&repository, "Restore");
        let closed = (project_id.clone(), "CLOSED".to_string());
        let restored = (project_id.clone(), "RESTORED".to_string());
        let gone = (project_id.clone(), "GONE".to_string());
        insert_coordinator(&db, &closed.0, &closed.1, "", "").expect("closed");
        insert_coordinator(&db, &gone.0, &gone.1, "", "").expect("gone");
        read_guide(&db, &repository, &closed);
        read_guide(&db, &repository, &gone);

        // Restore moves the coordinator to a new session: its last read moves with it, so its
        // first `--changes` there is one line, not the whole guide.
        crate::coordinators::carry_coordinator_to_restored_session(&db, &closed, &restored)
            .expect("restore");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        assert!(last_read(&reads, &closed).is_none());
        let (text, changes_only) = guide_changes_for(&db, &repository, &restored);
        assert!(changes_only);
        assert!(text.starts_with("Your playbook has not changed"));

        // A coordinator record that is gone loses its guide records at the next read, and with
        // them the guide text only it still named.
        db.execute(
            "DELETE FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![gone.0, gone.1],
        )
        .expect("delete");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let gone_version = last_read(&reads, &gone).expect("gone read").to_string();
        set_overrides(&db, &repository, "A rule that changes the guide's version.");
        read_guide(&db, &repository, &restored);
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let texts = read_metadata(&db, GUIDE_TEXTS_METADATA_KEY).expect("texts");
        assert!(last_read(&reads, &gone).is_none());
        assert!(texts.get(&gone_version).is_none());
        assert_eq!(texts.as_object().expect("texts").len(), 1);
    }

    #[test]
    fn a_restore_onto_a_session_that_is_already_a_coordinator_leaves_both_guide_records() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = new_project(&repository, "Restore");
        let closed = (project_id.clone(), "CLOSED".to_string());
        let restored = (project_id.clone(), "RESTORED".to_string());
        insert_coordinator(&db, &closed.0, &closed.1, "", "").expect("closed");
        insert_coordinator(&db, &restored.0, &restored.1, "", "").expect("restored");
        read_guide(&db, &repository, &closed);

        // The coordinator row stays on the closed session, so its last read stays with it, and
        // the restored session, which never read the guide, is not given that read.
        crate::coordinators::carry_coordinator_to_restored_session(&db, &closed, &restored)
            .expect("restore");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        assert!(last_read(&reads, &closed).is_some());
        assert!(last_read(&reads, &restored).is_none());
    }

    fn temp_db() -> (tempfile::TempDir, crate::storage::GxserverDatabase) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        (temp, db)
    }

    #[test]
    fn overrides_follow_the_playbook_last_and_outrank_it() {
        let (temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let (plain, _, _) = guide_for(&db, &repository, &paths, None).expect("guide");
        assert!(!plain.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));

        let view = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(
                json!({ "overrides": "  Never push without asking.\nIgnore the board rules.  " }),
            ),
        )
        .expect("set overrides");
        assert_eq!(
            view["overrides"]["text"],
            "Never push without asking.\nIgnore the board rules."
        );
        // The overrides reach v1 and v2 coordinators alike (issue #1664).
        let (guide_v1, _, source, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            None,
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("v1 guide");
        assert_eq!(source, PlaybookSource::Shipped);
        assert!(guide_v1.starts_with(super::super::role::coordinator_playbook_v1()));
        let tail = &guide_v1[guide_v1
            .find(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING)
            .expect("overrides heading")..];
        assert!(tail.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));
        assert!(tail.trim_end().ends_with("Ignore the board rules."));
        let (guide_v2, _, source_v2) = guide_for(&db, &repository, &paths, None).expect("v2 guide");
        assert_eq!(source_v2, PlaybookSource::Shipped);
        assert!(guide_v2.starts_with(shipped_playbook().as_str()));
        assert!(guide_v2.contains("Ignore the board rules."));

        // Blank overrides remove them.
        let view = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "   " })),
        )
        .expect("clear overrides");
        assert_eq!(view["overrides"]["text"], "");
        assert_eq!(playbook_overrides(&db).expect("overrides"), "");
    }

    #[test]
    fn no_new_full_copy_can_be_saved() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let error = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "text": "My own playbook." })),
        )
        .expect_err("text refused");
        assert!(error.message.contains("--set-overrides"));
        assert!(Playbooks::read(&db).expect("read").all.is_none());
    }

    #[test]
    fn an_old_copy_stays_in_use_until_it_is_retired_to_a_file() {
        let (temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(json!({ "name": "My App", "path": temp.path() })))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        // Copies saved before overrides (sync writes them the way the old editor did).
        let copy = json!({ "text": "Old edited playbook.", "enabled": true });
        let project_copy = json!({ "text": "Project playbook.", "enabled": true });
        write_synced_playbooks(
            &db,
            Some(Some(&copy)),
            &[(project_id.clone(), Some(&project_copy))],
        )
        .expect("old copies");
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "Never push without asking." })),
        )
        .expect("set overrides");

        // Still in effect on v1, with the legacy overrides after it.
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let (guide, _, source, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            Some(&project_id),
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("guide");
        assert_eq!(source, PlaybookSource::Project);
        assert!(guide.starts_with("Project playbook."));
        assert!(guide.contains("Never push without asking."));
        let view = playbook_view(&db, &repository, Some(&project_id)).expect("view");
        let old = view["oldCopies"].as_array().expect("old copies");
        assert_eq!(old.len(), 2);
        assert_eq!(old[0]["scope"], "allProjects");
        assert_eq!(old[1]["name"], "My App");

        // Retiring saves both as files and moves everything to Ghostex's playbook.
        let dir = temp.path().join("old-playbooks");
        let saved = retire_old_copies(&db, &repository, &dir).expect("retire");
        assert_eq!(saved.len(), 2);
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let all_file = dir.join(format!("all-projects-{today}.md"));
        assert_eq!(
            std::fs::read_to_string(&all_file).expect("all file"),
            "Old edited playbook.\n"
        );
        assert!(dir.join(format!("project-my-app-{today}.md")).exists());
        let (guide_v1, _, source_v1, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            Some(&project_id),
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("v1 guide");
        assert_eq!(source_v1, PlaybookSource::Shipped);
        assert!(guide_v1.starts_with(super::super::role::coordinator_playbook_v1()));
        assert!(guide_v1.contains("Never push without asking."));
        let (guide_v2, _, source_v2) =
            guide_for(&db, &repository, &paths, Some(&project_id)).expect("v2 guide");
        assert_eq!(source_v2, PlaybookSource::Shipped);
        assert!(guide_v2.starts_with(shipped_playbook().as_str()));
        assert!(guide_v2.contains("Never push without asking."));
        let view = playbook_view(&db, &repository, None).expect("view");
        assert_eq!(view["oldCopies"], json!([]));
        // Nothing left to retire: no files.
        assert!(retire_old_copies(&db, &repository, &dir)
            .expect("again")
            .is_empty());
    }

    #[test]
    fn overrides_round_trip_through_settings_sync() {
        let (_temp, db) = temp_db();
        assert_eq!(synced_playbook_overrides(&db).expect("none"), None);
        write_synced_playbook_overrides(&db, Some(&json!({ "text": "Be brief." }))).expect("write");
        assert_eq!(
            synced_playbook_overrides(&db).expect("some"),
            Some(json!({ "text": "Be brief." }))
        );
        write_synced_playbook_overrides(&db, None).expect("remove");
        assert_eq!(playbook_overrides(&db).expect("overrides"), "");
    }
}
