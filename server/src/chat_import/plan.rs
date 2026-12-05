//! The import screen's filters, its live counts, and which chats an import takes.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Map, Value};

use super::{source_json, Candidate, Discovery, Known, Source};

/// What the user picked on the import screen.
#[derive(Clone, Debug)]
pub(crate) struct Filters {
    pub(crate) sources: HashSet<Source>,
    /// `7d`, `30d` or `all`.
    pub(crate) range: String,
    pub(crate) since: Option<DateTime<Utc>>,
    /// Leave out chats already in Ghostex. Off, an import refreshes them in place (a new title,
    /// a read-only copy's new messages) and still never makes a second one.
    pub(crate) skip_duplicates: bool,
    /// Also take chats whose folder is gone, as read-only history.
    pub(crate) include_missing_folders: bool,
    /// The project folders to take; `None` is all of them.
    pub(crate) projects: Option<HashSet<String>>,
    /// Project folders the user unticked on the import screen, so a project that a wider date
    /// range brings in starts ticked.
    pub(crate) exclude_projects: HashSet<String>,
}

impl Filters {
    pub(crate) fn read(params: &Map<String, Value>) -> Self {
        let sources = params
            .get("sources")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .filter_map(Source::parse)
                    .collect()
            })
            .unwrap_or_else(|| Source::ALL.into_iter().collect());
        let range = params
            .get("range")
            .and_then(Value::as_str)
            .filter(|range| ["7d", "30d", "all"].contains(range))
            .unwrap_or("30d")
            .to_string();
        let since = match range.as_str() {
            "7d" => Some(Utc::now() - Duration::days(7)),
            "30d" => Some(Utc::now() - Duration::days(30)),
            _ => None,
        };
        let flag =
            |key: &str, default: bool| params.get(key).and_then(Value::as_bool).unwrap_or(default);
        let projects = params
            .get("projects")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        let exclude_projects = params
            .get("excludeProjects")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            sources,
            range,
            since,
            skip_duplicates: flag("skipDuplicates", true),
            include_missing_folders: flag("includeMissingFolders", false),
            projects,
            exclude_projects,
        }
    }

    fn takes_project(&self, key: &str) -> bool {
        !self.exclude_projects.contains(key)
            && self
                .projects
                .as_ref()
                .is_none_or(|projects| projects.contains(key))
    }

    fn in_range(&self, candidate: &Candidate) -> bool {
        self.since.is_none_or(|since| candidate.updated >= since)
    }

    fn shown(&self, candidate: &Candidate) -> bool {
        self.in_range(candidate) && (candidate.folder_exists || self.include_missing_folders)
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct SourceCounts {
    pub(crate) new: usize,
    pub(crate) already: usize,
    pub(crate) resumable: usize,
    pub(crate) read_only: usize,
    pub(crate) missing_folders: usize,
}

/// The chats an import with `filters` takes, each with whether Ghostex already has it.
pub(crate) fn select<'a>(
    discovery: &'a Discovery,
    known: &Known,
    filters: &Filters,
) -> Vec<(&'a Candidate, bool)> {
    discovery
        .candidates
        .iter()
        .filter(|candidate| filters.sources.contains(&candidate.source) && filters.shown(candidate))
        .map(|candidate| (candidate, known.contains(candidate)))
        .filter(|(_, already)| !(*already && filters.skip_duplicates))
        .filter(|(candidate, _)| filters.takes_project(&candidate.project_key()))
        .collect()
}

/// The import screen's numbers: per source, per project, and in all.
pub(crate) fn summarize(
    discovery: &Discovery,
    known: &Known,
    filters: &Filters,
    allowed: bool,
) -> Value {
    let mut counts: BTreeMap<&'static str, SourceCounts> = BTreeMap::new();
    let mut projects: BTreeMap<String, (String, bool, usize)> = BTreeMap::new();
    let mut hidden_missing = 0;
    for candidate in &discovery.candidates {
        if !filters.in_range(candidate) {
            continue;
        }
        let already = known.contains(candidate);
        let entry = counts.entry(candidate.source.id()).or_default();
        if !candidate.folder_exists {
            entry.missing_folders += 1;
            if !filters.include_missing_folders {
                if filters.sources.contains(&candidate.source) && !already {
                    hidden_missing += 1;
                }
                continue;
            }
        }
        if already {
            entry.already += 1;
        } else {
            entry.new += 1;
            if candidate.resumable() {
                entry.resumable += 1;
            } else {
                entry.read_only += 1;
            }
        }
        if !filters.sources.contains(&candidate.source) || (already && filters.skip_duplicates) {
            continue;
        }
        let project = projects
            .entry(candidate.project_key())
            .or_insert_with(|| (candidate.cwd.clone(), candidate.folder_exists, 0));
        project.2 += 1;
    }
    let mut project_rows: Vec<Value> = projects
        .into_iter()
        .map(|(key, (path, folder_exists, chats))| {
            let name = std::path::Path::new(path.trim_end_matches(['/', '\\']))
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| path.clone());
            json!({
                "key": key,
                "name": name,
                "path": path,
                "folderExists": folder_exists,
                "chats": chats,
                "selected": filters.takes_project(&key),
            })
        })
        .collect();
    project_rows.sort_by(|a, b| {
        b["chats"]
            .as_u64()
            .cmp(&a["chats"].as_u64())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    let chats: u64 = project_rows
        .iter()
        .filter(|row| row["selected"] == true)
        .filter_map(|row| row["chats"].as_u64())
        .sum();
    let sources: Vec<Value> = Source::ALL
        .into_iter()
        .map(|source| {
            source_json(
                source,
                discovery.detected.contains(&source),
                counts.get(source.id()).unwrap_or(&SourceCounts::default()),
            )
        })
        .collect();
    json!({
        "allowed": allowed,
        "layout": discovery.layout.id(),
        "detected": !discovery.detected.is_empty(),
        "range": filters.range,
        "skipDuplicates": filters.skip_duplicates,
        "includeMissingFolders": filters.include_missing_folders,
        "sources": sources,
        "projects": project_rows,
        "chats": chats,
        "hiddenMissingFolders": hidden_missing,
        "errors": discovery.errors,
    })
}
