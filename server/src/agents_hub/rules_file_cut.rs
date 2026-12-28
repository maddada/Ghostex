//! Rules files an agent doesn't read to the end: how much of AGENTS.md (and GEMINI.md) each agent
//! takes in, and what falls away in this project, for the card under Needs attention.
//!
//! CDXC:AgentLauncher 2026-12-28 DECISION:
//! User picked a card in the Agents Hub (answer "card" on "AGENTS.md is too long: how to fix it"):
//! only for an agent the person uses in the project, only when part of the file never reaches it.
//! No toast, dot or Inbox item. An agent whose limit isn't proven gets no card, so [`READ_LIMITS`]
//! names a source for every row and nothing else in the code knows a limit.
//! SEE-ALSO: apps/desktop/src/app/window/agents_hub/library_rules_file.rs and the phone's
//! apps/mobile/app/src/screens/settings/agentsHub/RulesFileCard.tsx (they word the card from these
//! facts in the person's language; the English here is for phones from before the card).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::model::{HubAgent, HubProblem, HubRulesFile, HubRulesReader};
use crate::paths::GxserverPaths;
use crate::session_chat_skills::normalize_agent_id;

/// How an agent counts what it reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Counts {
    /// All the project's files together, from the repository's top folder down to the project.
    Together,
    /// Each file on its own; the cut falls at a line end.
    EachFile,
}

struct ReadLimit {
    agent_id: &'static str,
    bytes: usize,
    counts: Counts,
}

/// CDXC:AgentLauncher 2026-12-28 WHY:
/// Every limit, with its proof (all checked 2026-12-28).
/// Codex: `project_doc_max_bytes`, 32,768 unless its config says otherwise; learn.chatgpt.com's
/// "Custom instructions with AGENTS.md", codex-rs `core/src/agents_md.rs`, and an offline prompt
/// preview with made-up files. `~/.codex/AGENTS.md` is not counted.
/// Antigravity: 24,000 bytes a file, measured after `@[label](path)` includes;
/// antigravity.google/docs/rules ("Size limits and token budgets") and 282 saved chats, which kept
/// whole lines up to that byte. Its second limit (20,000 tokens for all rules together) is left out:
/// Ghostex can't count that maker's tokens.
/// Without a row on purpose: Claude (reads a project's CLAUDE.md whole up to 4 MiB; 40,000
/// characters is only a warning, and the cut for files in folders depends on the model), Grok (its
/// docs say no cut, and a saved chat held an 84 KB file whole), OpenCode and Pi (none found in their
/// source), Cursor, Copilot, Droid, Amp and Hermes (not known).
const READ_LIMITS: &[ReadLimit] = &[
    ReadLimit {
        agent_id: "codex",
        bytes: 32_768,
        counts: Counts::Together,
    },
    ReadLimit {
        agent_id: "antigravity",
        bytes: 24_000,
        counts: Counts::EachFile,
    },
];

/// An agent counts as used in a project when it had a chat there this recently.
const USED_WITHIN_DAYS: i64 = 30;
/// A longer heading is shortened on the card.
const HEADING_CHARS: usize = 60;
/// An included file bigger than this is left out of the count.
const MAX_INCLUDE_BYTES: u64 = 1024 * 1024;

pub(crate) fn hidden_id(project: &Path) -> String {
    format!("rulesFileCut:{}", project.display())
}

/// Where one agent stops reading one file.
struct Cut {
    path: PathBuf,
    /// The file's size as the agent counts it, and how much of that it reads.
    size: usize,
    read: usize,
    /// Where what is lost starts in the file itself.
    lost_from: usize,
    text: String,
    /// The other files that fill the same limit.
    with: Vec<PathBuf>,
}

/// The agents with a chat in this project lately, by the Hub's ids.
fn used_agents(paths: &GxserverPaths, project: &Path) -> BTreeSet<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(USED_WITHIN_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let folder = project.to_string_lossy();
    let read = || -> Option<BTreeSet<String>> {
        let db = crate::storage::open_gxserver_database(paths).ok()?;
        let mut statement = db
            .prepare(
                "SELECT DISTINCT s.agentId FROM sessions s
                 JOIN projects p ON p.projectId = s.projectId
                 WHERE rtrim(p.path, '/') = ?1 AND s.agentId IS NOT NULL
                   AND COALESCE(s.lastActiveAt, s.updatedAt) >= ?2",
            )
            .ok()?;
        let rows = statement
            .query_map([folder.trim_end_matches('/'), since.as_str()], |row| {
                row.get::<_, String>(0)
            })
            .ok()?;
        Some(rows.flatten().map(|id| normalize_agent_id(&id)).collect())
    };
    read().unwrap_or_default()
}

/// The folders from the nearest one holding one of `markers` down to `project`, or `project` alone.
fn folders_from_root(project: &Path, markers: &[String]) -> Vec<PathBuf> {
    let has_marker = |folder: &Path| markers.iter().any(|marker| folder.join(marker).exists());
    match project.ancestors().find(|folder| has_marker(folder)) {
        Some(root) => {
            let mut folders: Vec<PathBuf> = project
                .ancestors()
                .take_while(|folder| folder.starts_with(root))
                .map(Path::to_path_buf)
                .collect();
            folders.reverse();
            folders
        }
        None => vec![project.to_path_buf()],
    }
}

/// What Codex's own settings change about its rules files.
struct CodexConfig {
    max_bytes: usize,
    fallback_names: Vec<String>,
    root_markers: Vec<String>,
}

fn codex_config(home: &Path, project: &Path, default_bytes: usize) -> CodexConfig {
    let mut config = CodexConfig {
        max_bytes: default_bytes,
        fallback_names: Vec::new(),
        root_markers: vec![".git".to_string()],
    };
    let strings = |item: &toml_edit::Item| -> Option<Vec<String>> {
        Some(
            item.as_array()?
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect(),
        )
    };
    // The project's own settings win over the person's. Codex takes the root markers only from the
    // person's.
    for (folder, own) in [(home, true), (project, false)] {
        let Some(document) = fs::read_to_string(folder.join(".codex").join("config.toml"))
            .ok()
            .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
        else {
            continue;
        };
        if let Some(bytes) = document
            .get("project_doc_max_bytes")
            .and_then(toml_edit::Item::as_integer)
        {
            config.max_bytes = usize::try_from(bytes).unwrap_or(0);
        }
        if let Some(names) = document
            .get("project_doc_fallback_filenames")
            .and_then(strings)
        {
            config.fallback_names = names;
        }
        if let Some(markers) = document
            .get("project_root_markers")
            .filter(|_| own)
            .and_then(strings)
        {
            config.root_markers = markers;
        }
    }
    config
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Codex: one file a folder, added up from the top folder down; the file the limit falls in is cut.
fn codex_cut(home: &Path, project: &Path, limit: usize) -> Option<(usize, Cut)> {
    let config = codex_config(home, project, limit);
    // 0 is how a person turns project files off, which is no surprise to them.
    if config.max_bytes == 0 {
        return None;
    }
    let names: Vec<&str> = ["AGENTS.override.md", "AGENTS.md"]
        .into_iter()
        .chain(config.fallback_names.iter().map(String::as_str))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .collect();
    let files: Vec<(PathBuf, String)> = folders_from_root(project, &config.root_markers)
        .iter()
        .filter_map(|folder| {
            names
                .iter()
                .map(|name| folder.join(name))
                .find(|path| path.is_file())
        })
        .filter_map(|path| read_text(&path).map(|text| (path, text)))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect();
    let mut left = config.max_bytes;
    for (index, (path, text)) in files.iter().enumerate() {
        if text.len() > left {
            return Some((
                config.max_bytes,
                Cut {
                    path: path.clone(),
                    size: text.len(),
                    read: left,
                    lost_from: left,
                    text: text.clone(),
                    with: files
                        .iter()
                        .enumerate()
                        .filter(|(other, _)| *other != index)
                        .map(|(_, (path, _))| path.clone())
                        .collect(),
                },
            ));
        }
        left -= text.len();
    }
    None
}

/// `text` with Antigravity's `@[label](path)` includes filled in, and for each include where it
/// ends in the result and in `text`.
fn with_includes(text: &str, folder: &Path, home: &Path) -> (String, Vec<(usize, usize, usize)>) {
    let mut full = String::with_capacity(text.len());
    let mut includes = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find("@[").map(|offset| at + offset) {
        let target = text[start..].find("](").and_then(|middle| {
            let path_start = start + middle + 2;
            let end = path_start + text[path_start..].find(')')?;
            let span = &text[start..end];
            (!span.contains('\n')).then(|| (text[path_start..end].trim(), end + 1))
        });
        let included = target.and_then(|(path, end)| {
            let path = match path.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => folder.join(path),
            };
            let meta = fs::metadata(&path).ok()?;
            (meta.is_file() && meta.len() <= MAX_INCLUDE_BYTES)
                .then(|| read_text(&path))
                .flatten()
                .map(|content| (content, end))
        });
        match included {
            Some((content, end)) => {
                full.push_str(&text[at..start]);
                let from = full.len();
                full.push_str(&content);
                includes.push((from, full.len(), end));
                at = end;
            }
            None => {
                full.push_str(&text[at..start + 2]);
                at = start + 2;
            }
        }
    }
    full.push_str(&text[at..]);
    (full, includes)
}

/// Antigravity: every file on its own, cut after the last whole line that fits.
fn antigravity_cuts(home: &Path, project: &Path, limit: usize) -> Vec<Cut> {
    let global = home.join(".gemini");
    let folders = folders_from_root(project, &[".git".to_string()])
        .into_iter()
        .flat_map(|folder| [folder.join(".agents"), folder])
        .chain([global.join("config"), global]);
    let mut seen = BTreeSet::new();
    let mut cuts = Vec::new();
    for folder in folders {
        for name in ["AGENTS.md", "GEMINI.md"] {
            let path = folder.join(name);
            // One can be a link to the other.
            let Ok(real) = fs::canonicalize(&path) else {
                continue;
            };
            if !real.is_file() || !seen.insert(real) {
                continue;
            }
            let Some(text) = read_text(&path) else {
                continue;
            };
            let (full, includes) = with_includes(&text, &folder, home);
            if full.len() <= limit {
                continue;
            }
            let read = full.as_bytes()[..limit]
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(limit, |newline| newline + 1);
            // Back to a place in the file itself: an include before the cut is longer than its line.
            let mut lost_from = read;
            for (from, to, end) in &includes {
                if read >= *to {
                    lost_from = end + (read - to);
                } else if read > *from {
                    lost_from = *end;
                }
            }
            cuts.push(Cut {
                path,
                size: full.len(),
                read,
                lost_from,
                text,
                with: Vec::new(),
            });
        }
    }
    cuts
}

/// The first Markdown heading at or after byte `from`, outside code blocks, and its line (from 1).
/// Without one, the line `from` is on.
fn first_heading_after(text: &str, from: usize) -> (Option<String>, usize) {
    let mut offset = 0;
    let mut fence: Option<&str> = None;
    let mut cut_line = 1;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += line.len();
        if start <= from {
            cut_line = index + 1;
        }
        let trimmed = line.trim();
        if let Some(mark) = ["```", "~~~"]
            .into_iter()
            .find(|mark| trimmed.starts_with(mark))
        {
            fence = match fence {
                None => Some(mark),
                Some(open) if open == mark => None,
                open => open,
            };
            continue;
        }
        if fence.is_some() || start < from {
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        let Some(title) = trimmed
            .get(hashes..)
            .filter(|rest| (1..=6).contains(&hashes) && rest.starts_with([' ', '\t']))
        else {
            continue;
        };
        let title = title
            .trim()
            .trim_end_matches('#')
            .replace("**", "")
            .replace('`', "");
        let title = title.trim();
        if title.is_empty() {
            continue;
        }
        let mut short: String = title.chars().take(HEADING_CHARS).collect();
        if short.len() < title.len() {
            short = format!("{}…", short.trim_end());
        }
        return (Some(short), index + 1);
    }
    (None, cut_line)
}

/// `AGENTS.md` for the project's own, `~/…` for one elsewhere under home.
fn shown_name(path: &Path, project: &Path, home: &Path) -> String {
    if let Ok(relative) = path.strip_prefix(project) {
        return relative.to_string_lossy().into_owned();
    }
    match path.strip_prefix(home) {
        Ok(relative) => format!("~/{}", relative.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// "24 KB", "32 KB": a limit the way its maker writes it.
fn kilobytes(bytes: usize) -> usize {
    if bytes % 1024 == 0 {
        bytes / 1024
    } else {
        bytes / 1000
    }
}

fn english_line(reader: &HubRulesReader) -> String {
    let HubRulesReader {
        name,
        limit_kb,
        percent,
        ..
    } = reader;
    let shared = !reader.with.is_empty();
    if *percent == 0 && shared {
        return format!("{name} reads {limit_kb} KB of rules in all, and other files fill that. It never sees this one.");
    }
    let read = if shared {
        format!("{name} reads {limit_kb} KB of rules in all, so only the first {percent}% of this file.")
    } else {
        format!("{name} reads the first {limit_kb} KB, {percent}% of this file.")
    };
    match &reader.heading {
        Some(heading) => format!("{read} It never sees “{heading}” and what comes after."),
        None => format!("{read} It never sees the end."),
    }
}

/// One card for each file that an agent used in this project doesn't read to the end.
pub(crate) fn rules_file_problems(
    paths: &GxserverPaths,
    agents: &[HubAgent],
    project: &Path,
) -> Vec<HubProblem> {
    let home = &paths.home_dir;
    let mut cuts: Vec<(&HubAgent, usize, Cut)> = Vec::new();
    let mut used = None;
    for limit in READ_LIMITS {
        let Some(agent) = agents.iter().find(|agent| agent.id == limit.agent_id) else {
            continue;
        };
        let found: Vec<(usize, Cut)> = match limit.counts {
            Counts::Together => codex_cut(home, project, limit.bytes).into_iter().collect(),
            Counts::EachFile => antigravity_cuts(home, project, limit.bytes)
                .into_iter()
                .map(|cut| (limit.bytes, cut))
                .collect(),
        };
        // The database is asked only once a file is really cut.
        if found.is_empty()
            || !used
                .get_or_insert_with(|| used_agents(paths, project))
                .contains(limit.agent_id)
        {
            continue;
        }
        cuts.extend(found.into_iter().map(|(bytes, cut)| (agent, bytes, cut)));
    }
    let mut files: Vec<HubRulesFile> = Vec::new();
    for (agent, limit, cut) in cuts {
        let (heading, line) = first_heading_after(&cut.text, cut.lost_from);
        let reader = HubRulesReader {
            agent_id: agent.id.clone(),
            name: agent.name.clone(),
            limit_bytes: limit,
            limit_kb: kilobytes(limit),
            percent: cut.read * 100 / cut.size,
            heading,
            line,
            with: cut
                .with
                .iter()
                .map(|path| shown_name(path, project, home))
                .collect(),
        };
        let path = cut.path.to_string_lossy().into_owned();
        match files.iter_mut().find(|file| file.path == path) {
            Some(file) => file.readers.push(reader),
            None => files.push(HubRulesFile {
                path,
                name: shown_name(&cut.path, project, home),
                size_bytes: cut.size,
                readers: vec![reader],
            }),
        }
    }
    files
        .into_iter()
        .map(|mut file| {
            // The agent that stops first comes first: the card opens the file there.
            file.readers
                .sort_by_key(|reader| (reader.line, reader.limit_bytes));
            let names: Vec<&str> = file.readers.iter().map(|r| r.name.as_str()).collect();
            let verb = if names.len() == 1 { "misses" } else { "miss" };
            HubProblem {
                id: format!("rulesFileCut:{}", file.path),
                kind: "rulesFileCut",
                title: format!("{} {verb} part of {}", names.join(" and "), file.name),
                detail: file
                    .readers
                    .iter()
                    .map(english_line)
                    .collect::<Vec<_>>()
                    .join(" "),
                agent_id: file.readers.first().map(|reader| reader.agent_id.clone()),
                // A phone from before the card draws one button for `action` and knows none of these.
                action: None,
                action_label: None,
                rules_file: Some(file),
            }
        })
        .collect()
}
