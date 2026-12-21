//! Add a skill: search skills.sh, look at a skill from GitHub before adding it, add it for every
//! project (`~/.agents/skills`, linked into the agents that don't read that folder) or for one
//! project (`<project>/.agents/skills`, linked into `.claude/skills` for Claude), or write a new one.
//!
//! CDXC:AgentLauncher 2026-12-21 WHY:
//! Design A's Add skill (Q2129) shows what a skill does and who gets it before anything is written,
//! and the button names where it goes. A download is a plain HTTPS fetch of the repository's
//! archive (no Node, no `npx skills`, which needs both on the app's PATH, see agent_skills_remote.rs),
//! kept in memory for a while so Add doesn't fetch it twice. Only regular files are written, never
//! links or paths that climb out of the skill's folder.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde_json::{json, Map, Value};

use super::agents::installed_agents;
use super::frontmatter;
use super::read::project_param;
use super::skills::shared_skills_root;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

const USER_AGENT: &str = "Ghostex";
const SEARCH_URL: &str = "https://skills.sh/api/search";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ARCHIVE_BYTES: u64 = 60 * 1024 * 1024;
const MAX_SKILL_FILE_BYTES: u64 = 5 * 1024 * 1024;
const ARCHIVE_FRESH_FOR: Duration = Duration::from_secs(15 * 60);

fn failed(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

fn short_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(status) => format!("HTTP {status}"),
        other => other.to_string(),
    }
}

/// `/api/searchAgentsHubSkills {query}`: skills.sh's results that live on GitHub.
pub(crate) fn search_agents_hub_skills(
    _paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if query.len() < 2 {
        return Ok(json!({ "results": [] }));
    }
    let response = crate::http_agent::agent()
        .get(SEARCH_URL)
        .query("q", query)
        .query("limit", "12")
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .call()
        .map_err(|error| failed(format!("skills.sh didn't answer ({}).", short_error(error))))?;
    let value: Value = crate::http_agent::read_json(response)
        .map_err(|_| failed("skills.sh answered with something Ghostex can't read."))?;
    let results: Vec<Value> = value["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|skill| {
            let source = skill["source"].as_str()?;
            let (owner, repo) = source.split_once('/')?;
            if !valid_github_part(owner) || !valid_github_part(repo) {
                return None;
            }
            Some(json!({
                "id": skill["id"],
                "name": skill["name"].as_str().or(skill["skillId"].as_str())?,
                "skillId": skill["skillId"],
                "source": source,
                "installs": skill["installs"],
            }))
        })
        .collect();
    Ok(json!({ "results": results }))
}

fn valid_github_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// A GitHub skill source: the repository, the ref, the folder inside it, and a skill name hint.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Source {
    owner: String,
    repo: String,
    reference: Option<String>,
    folder: Option<String>,
    skill: Option<String>,
}

/// Reads `owner/repo`, `owner/repo/skill` (a skills.sh id), or a github.com link, with
/// `/tree/<ref>/<folder>` when it names one.
fn parse_source(source: &Value) -> Result<Source, DomainStateError> {
    let unreadable =
        || failed("Paste a GitHub link to a repository or a folder with a SKILL.md in it.");
    let (text, from_search) = match source["kind"].as_str() {
        Some("skillsSh") => (source["id"].as_str().unwrap_or(""), true),
        _ => (source["url"].as_str().unwrap_or(""), false),
    };
    let text = text.trim().trim_end_matches('/').trim_end_matches(".git");
    let text = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let text = text.strip_prefix("www.").unwrap_or(text);
    let text = text.strip_prefix("github.com/").unwrap_or(text);
    let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 || !valid_github_part(parts[0]) || !valid_github_part(parts[1]) {
        return Err(unreadable());
    }
    let mut out = Source {
        owner: parts[0].to_string(),
        repo: parts[1].to_string(),
        reference: None,
        folder: None,
        skill: None,
    };
    if from_search {
        out.skill = parts.get(2).map(|skill| skill.to_string());
    } else if matches!(parts.get(2), Some(&"tree") | Some(&"blob")) && parts.len() >= 4 {
        out.reference = Some(parts[3].to_string());
        let rest: Vec<&str> = parts[4..].to_vec();
        let rest: Vec<&str> = if rest.last() == Some(&"SKILL.md") {
            rest[..rest.len() - 1].to_vec()
        } else {
            rest
        };
        if !rest.is_empty() {
            out.folder = Some(rest.join("/"));
        }
    }
    if let Some(reference) = &out.reference {
        if !reference
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        {
            return Err(unreadable());
        }
    }
    Ok(out)
}

/// One archive's files, by path inside the repository.
type Files = HashMap<String, Vec<u8>>;

fn archive_cache(
) -> &'static Mutex<HashMap<(String, String, String), (Instant, std::sync::Arc<Files>)>> {
    static CACHE: OnceLock<
        Mutex<HashMap<(String, String, String), (Instant, std::sync::Arc<Files>)>>,
    > = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The repository's regular files (each under the size cap), from the archive GitHub serves.
fn repository_files(source: &Source) -> Result<std::sync::Arc<Files>, DomainStateError> {
    let reference = source.reference.clone().unwrap_or_else(|| "HEAD".into());
    let key = (source.owner.clone(), source.repo.clone(), reference.clone());
    if let Ok(cache) = archive_cache().lock() {
        if let Some((at, files)) = cache.get(&key) {
            if at.elapsed() < ARCHIVE_FRESH_FOR {
                return Ok(files.clone());
            }
        }
    }
    let url = format!(
        "https://codeload.github.com/{}/{}/tar.gz/{}",
        source.owner, source.repo, reference
    );
    let response = crate::http_agent::agent()
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(404) => failed(format!(
                "GitHub has no public repository {}/{}.",
                source.owner, source.repo
            )),
            other => failed(format!("GitHub didn't answer ({}).", short_error(other))),
        })?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| failed(format!("The download was cut short: {error}")))?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(failed(
            "That repository is too big to add skills from here.",
        ));
    }
    let mut archive = tar::Archive::new(GzDecoder::new(bytes.as_slice()));
    let mut files = Files::new();
    let entries = archive
        .entries()
        .map_err(|_| failed("GitHub's download couldn't be read."))?;
    for entry in entries.flatten() {
        let mut entry = entry;
        if !entry.header().entry_type().is_file() || entry.size() > MAX_SKILL_FILE_BYTES {
            continue;
        }
        let Ok(path) = entry.path() else {
            continue;
        };
        // Archives hold `<repo>-<sha>/…`; drop that first folder.
        let mut parts = path.components();
        parts.next();
        let relative = parts.as_path();
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            continue;
        }
        let relative = relative.to_string_lossy().replace('\\', "/");
        let mut content = Vec::new();
        if entry.read_to_end(&mut content).is_ok() {
            files.insert(relative, content);
        }
    }
    let files = std::sync::Arc::new(files);
    if let Ok(mut cache) = archive_cache().lock() {
        cache.retain(|_, (at, _)| at.elapsed() < ARCHIVE_FRESH_FOR);
        cache.insert(key, (Instant::now(), files.clone()));
    }
    Ok(files)
}

/// The skill folders in `files` that match the source's folder and name hint.
fn skill_folders(files: &Files, source: &Source) -> Vec<String> {
    let mut folders: Vec<String> = files
        .keys()
        .filter_map(|path| {
            if path == "SKILL.md" {
                Some(String::new())
            } else {
                path.strip_suffix("/SKILL.md").map(str::to_string)
            }
        })
        .filter(|folder| {
            source
                .folder
                .as_deref()
                .is_none_or(|wanted| folder == wanted || folder.starts_with(&format!("{wanted}/")))
        })
        .collect();
    if let Some(skill) = &source.skill {
        let named: Vec<String> = folders
            .iter()
            .filter(|folder| {
                folder.rsplit('/').next() == Some(skill.as_str())
                    || files
                        .get(&skill_file_key(folder))
                        .and_then(|bytes| {
                            frontmatter::value(&String::from_utf8_lossy(bytes), "name")
                        })
                        .as_deref()
                        == Some(skill.as_str())
            })
            .cloned()
            .collect();
        if !named.is_empty() {
            folders = named;
        }
    }
    folders.sort();
    folders
}

fn skill_file_key(folder: &str) -> String {
    if folder.is_empty() {
        "SKILL.md".into()
    } else {
        format!("{folder}/SKILL.md")
    }
}

/// The name a skill installs under: its front matter `name` when that is a plain folder name, else
/// its folder's name.
fn install_name(files: &Files, folder: &str, repo: &str) -> String {
    let declared = files
        .get(&skill_file_key(folder))
        .and_then(|bytes| frontmatter::value(&String::from_utf8_lossy(bytes), "name"));
    declared
        .filter(|name| valid_skill_name(name))
        .or_else(|| {
            folder
                .rsplit('/')
                .next()
                .filter(|name| valid_skill_name(name))
                .map(str::to_string)
        })
        .unwrap_or_else(|| repo.to_string())
}

pub(crate) fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// `/api/previewAgentsHubSkill {source}`: the skills found there, with each one's SKILL.md.
pub(crate) fn preview_agents_hub_skill(
    _paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let source = parse_source(params.get("source").unwrap_or(&Value::Null))?;
    let files = repository_files(&source)?;
    let folders = skill_folders(&files, &source);
    if folders.is_empty() {
        return Err(failed(
            "There's no SKILL.md there, so there's no skill to add.",
        ));
    }
    let skills: Vec<Value> = folders
        .iter()
        .take(50)
        .map(|folder| {
            let text = files
                .get(&skill_file_key(folder))
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                .unwrap_or_default();
            let prefix = if folder.is_empty() {
                String::new()
            } else {
                format!("{folder}/")
            };
            let file_count = files
                .keys()
                .filter(|path| path.starts_with(&prefix))
                .count();
            json!({
                "folder": folder,
                "name": install_name(&files, folder, &source.repo),
                "description": frontmatter::value(&text, "description").unwrap_or_default(),
                "content": text.chars().take(40_000).collect::<String>(),
                "fileCount": file_count,
            })
        })
        .collect();
    Ok(json!({
        "repository": format!("{}/{}", source.owner, source.repo),
        "skills": skills,
    }))
}

/// Where Add puts a skill and who it reaches.
fn destination(
    home: &Path,
    params: &Map<String, Value>,
    name: &str,
) -> Result<(PathBuf, Option<PathBuf>), DomainStateError> {
    match params.get("where").and_then(Value::as_str) {
        Some("project") => {
            let project = project_param(params)?.ok_or_else(|| failed("Pick a project first."))?;
            Ok((
                project.join(".agents").join("skills").join(name),
                Some(project),
            ))
        }
        _ => Ok((shared_skills_root(home).join(name), None)),
    }
}

/// Links a new skill to the agents that won't find it by themselves: for every project, each
/// installed agent that doesn't read `~/.agents/skills`; for one project, Claude's `.claude/skills`.
fn link_new_skill(home: &Path, dir: &Path, name: &str, project: Option<&Path>) -> Vec<String> {
    let mut linked = Vec::new();
    let mut link = |at: PathBuf| {
        if fs::symlink_metadata(&at).is_ok() {
            return;
        }
        if let Some(parent) = at.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let target = ghostex_agent_sync::fsx::link_target_for(&at, dir);
        if ghostex_agent_sync::fsx::create_dir_link(&target, &at).is_ok() {
            linked.push(at.to_string_lossy().into_owned());
        }
    };
    let agents = installed_agents(home);
    match project {
        Some(project) => {
            if agents.iter().any(|(agent, _)| agent.id == "claude") {
                link(project.join(".claude").join("skills").join(name));
            }
        }
        None => {
            for (_, spec) in agents {
                if spec.universal {
                    continue;
                }
                if let Some(skills_dir) = spec.skills_dir {
                    link(skills_dir.join(name));
                }
            }
        }
    }
    linked
}

/// `/api/addAgentsHubSkill {source, folder?, where, projectPath?}` or, to write a new one,
/// `{source: {kind: "new", name, description}, where, projectPath?}`.
pub(crate) fn add_agents_hub_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let home = &paths.home_dir;
    let source = params.get("source").cloned().unwrap_or(Value::Null);
    let (name, files): (String, Vec<(String, Vec<u8>)>) = if source["kind"] == "new" {
        let name = source["name"]
            .as_str()
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if !valid_skill_name(&name) {
            return Err(failed(
                "Use letters, numbers and dashes for the skill's name.",
            ));
        }
        let description = source["description"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or("Say what this skill does and when an agent should use it.");
        let text = format!(
            "---\nname: {name}\ndescription: {}\n---\n\n# {name}\n\nWrite the steps an agent should follow here.\n",
            description.replace('\n', " ")
        );
        (name, vec![("SKILL.md".into(), text.into_bytes())])
    } else {
        let parsed = parse_source(&source)?;
        let repository = repository_files(&parsed)?;
        let folder = params
            .get("folder")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| skill_folders(&repository, &parsed).into_iter().next())
            .ok_or_else(|| failed("There's no SKILL.md there, so there's no skill to add."))?;
        if !repository.contains_key(&skill_file_key(&folder)) {
            return Err(failed("That folder has no SKILL.md."));
        }
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let files = repository
            .iter()
            .filter_map(|(path, bytes)| {
                path.strip_prefix(&prefix)
                    .map(|relative| (relative.to_string(), bytes.clone()))
            })
            .collect();
        (install_name(&repository, &folder, &parsed.repo), files)
    };
    let (dir, project) = destination(home, params, &name)?;
    if fs::symlink_metadata(&dir).is_ok() {
        return Err(failed(format!(
            "There's already a skill named {name} there."
        )));
    }
    for (relative, bytes) in &files {
        let target = dir.join(relative);
        if !target.starts_with(&dir) {
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| failed(format!("Couldn't make the folder: {error}")))?;
        }
        fs::write(&target, bytes)
            .map_err(|error| failed(format!("Couldn't write {relative}: {error}")))?;
    }
    let linked = link_new_skill(home, &dir, &name, project.as_deref());
    Ok(json!({
        "name": name,
        "skillFile": dir.join("SKILL.md").to_string_lossy(),
        "linked": linked,
    }))
}
