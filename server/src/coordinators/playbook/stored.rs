//! The saved overrides and edited copies, and their length limits.

use super::*;

/// `{ all?: Copy, projects: { <projectId>: Copy }, overrides?: { text, updatedAt }, sectionOverrides?: { <slug>: SectionOverride }, projectSectionOverrides?: { <projectId>: { <slug>: SectionOverride } } }`;
/// a copy is `{ text, enabled, base, updatedAt }` (saved before 2026-11-07, see the module note).
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User picked `section-overrides` on the Coordinators v2 options page (also addresses GitHub #1354):
/// per-section replace overrides for named `## ` playbook sections, global or scoped to one project
/// (and its worktrees). Replacing a section in place avoids conflicting rules and extra context
/// while untouched sections continue to receive upstream Ghostex updates. Existing appended
/// `overrides.text` remains supported and additive for 11.2.1+ phones and older settings sync.
pub(super) const PLAYBOOKS_METADATA_KEY: &str = "coordinatorPlaybooks";
/// Set once the old `coordinatorPlaybooks.overrides` text was copied into the v2 Extra rules.
const OVERRIDES_MOVED_METADATA_KEY: &str = "coordinatorOverridesMovedToExtraRules";
/// `{ "<projectId>:<sessionId>": "<guide version>" }`: the guide each orchestrator read last.
pub(super) const GUIDE_READS_METADATA_KEY: &str = "coordinatorGuideReads";
/// `{ "<projectId>:<sessionId>": "<guide version>" | "new" }`: the guide version each orchestrator
/// was last told to re-read under a message, or `new` for one whose first prompt sends it to the
/// guide.
pub(super) const GUIDE_NOTES_METADATA_KEY: &str = "coordinatorGuideNotes";
/// `{ "<guide version>": "<guide text>" }`: the text of each version some orchestrator read last, so
/// `guide --changes` can show what differs from it (guide_changes.rs). Versions no orchestrator's
/// last read names any more are dropped at every read.
pub(super) const GUIDE_TEXTS_METADATA_KEY: &str = "coordinatorGuideTexts";
/// The note record of an orchestrator created since the notes existed, before its first guide read.
pub(super) const NEW_COORDINATOR_NOTE: &str = "new";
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
pub(super) fn group_thousands(number: usize) -> String {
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
pub(super) const OLD_PLAYBOOKS_DIR: &str = "coordinators/old-playbooks";

pub const COORDINATOR_PLAYBOOK_ENDPOINTS: &[&str] = &[
    "/api/readCoordinatorPlaybook",
    "/api/setCoordinatorPlaybook",
    "/api/readCoordinatorGuide",
];

/// One edited copy of the playbook.
#[derive(Clone, Debug, Default)]
pub(super) struct EditedPlaybook {
    pub(super) text: String,
    pub(super) enabled: bool,
    /// Hash of the playbook this copy replaced when it was saved, to tell when that one changed.
    pub(super) base: String,
    pub(super) updated_at: String,
}

impl EditedPlaybook {
    pub(super) fn from_value(value: &Value) -> Option<Self> {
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

    pub(super) fn to_value(&self) -> Value {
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

pub(in crate::coordinators) fn digest(text: &str) -> String {
    let hash = Sha256::digest(text.trim().as_bytes());
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn read_metadata(db: &Connection, key: &str) -> Result<Value, DomainStateError> {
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

pub(crate) fn write_metadata(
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

/// Summary of stored playbook overrides for `customize::summary_badge` and `customize_view`.
pub struct PlaybooksSnapshot {
    pub global_section_overrides: usize,
    pub project_section_override_projects: usize,
    pub project_section_override_ids: Vec<String>,
}

/// The stored copies: the all-projects one and each project's, plus global/project section
/// overrides and legacy appended overrides.
pub(super) struct Playbooks {
    pub(super) all: Option<EditedPlaybook>,
    pub(super) projects: Map<String, Value>,
    /// The user's appended overrides, `{ text, updatedAt }`, read from and written to the v2
    /// Extra rules for All projects (see [`Playbooks::read`]).
    pub(super) overrides: Option<Value>,
    /// The overrides text as read, so [`Playbooks::write`] saves Extra rules only when they changed
    /// and never undoes an Extra rules edit saved in between.
    loaded_overrides: String,
    /// All-projects per-section replace overrides, `{ <slug>: SectionOverride }`.
    pub(super) section_overrides: Map<String, Value>,
    /// Per-project (owner checkout) per-section replace overrides,
    /// `{ <projectId>: { <slug>: SectionOverride } }`.
    pub(super) project_section_overrides: Map<String, Value>,
}

impl Playbooks {
    pub(super) fn read(db: &Connection) -> Result<Self, DomainStateError> {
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

    pub(super) fn write(&self, db: &Connection) -> Result<(), DomainStateError> {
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

    pub(super) fn project_sections(&self, owner_id: &str) -> Option<&Map<String, Value>> {
        self.project_section_overrides
            .get(owner_id)
            .and_then(Value::as_object)
    }

    pub(super) fn total_override_chars(&self, owner_id: Option<&str>) -> usize {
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

    pub(super) fn overrides_text(&self) -> String {
        self.overrides
            .as_ref()
            .map(|value| text_of(value, "text").trim().to_string())
            .unwrap_or_default()
    }

    /// Stores `text` as the overrides; blank text removes them.
    pub(super) fn set_overrides(&mut self, text: &str) {
        let text = text.trim();
        self.overrides = (!text.is_empty())
            .then(|| json!({ "text": text, "updatedAt": Utc::now().to_rfc3339() }));
    }

    pub(super) fn snapshot(&self) -> PlaybooksSnapshot {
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

    pub(super) fn project(&self, project_id: &str) -> Option<EditedPlaybook> {
        self.projects
            .get(project_id)
            .and_then(EditedPlaybook::from_value)
    }

    /// What every project without its own copy uses, and what a project's Reset goes back to.
    pub(super) fn all_projects_in_effect(&self) -> (String, PlaybookSource) {
        match &self.all {
            Some(all) if all.enabled => (all.text.clone(), PlaybookSource::AllProjects),
            _ => (shipped_playbook(), PlaybookSource::Shipped),
        }
    }
}
