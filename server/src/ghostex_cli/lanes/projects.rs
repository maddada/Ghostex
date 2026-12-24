//! `ghostex lanes projects`: where the project a new lane is for could be. This computer's projects
//! first, then the other folders in the projects folder, the other computers and GitHub.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ghostex_gx_core::flow_lanes::{flow_words, flow_words_fit};
use serde_json::{json, Value};

use crate::flow_lanes::{is_users, projects_folder};
use crate::ghostex_cli::args::{parse_args, Flags, ParsedArgs};
use crate::ghostex_cli::computers::relay_target;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::project_status::unpushed_work;
use crate::ghostex_cli::rpc::{
    local_gxserver_server_id, request_gxserver_rpc, resolve_local_gxserver_target, CliResult,
    Target,
};
use crate::project_git_state::checkout::normalize_origin;

use super::load::{load, Loaded};

/// Projects of other computers whose checkout is read there, which takes a moment each.
const CHECKED: usize = 6;
/// `gh` lists every repository the user can read.
const GITHUB_TIMEOUT_MS: &str = "120000";
const CHECKOUT_TIMEOUT_MS: &str = "120000";

struct Found {
    fit: usize,
    name: String,
    /// What follows the name.
    says: String,
    json: Value,
}

struct Part {
    title: String,
    key: &'static str,
    found: Vec<Found>,
}

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let words = flow_words(&parsed.rest.join(" "));
    let local = resolve_local_gxserver_target()?;
    let (loaded, github) = std::thread::scope(|scope| {
        let github = scope.spawn(|| {
            let params = json!({ "provider": "github" });
            let slow = timeout(GITHUB_TIMEOUT_MS);
            request_gxserver_rpc(&local, "/api/listRepositories", &params, &slow)
        });
        (load(), github.join())
    });
    let mut loaded = loaded?;
    let paths = crate::paths::get_gxserver_paths(None);
    let own_id = local_gxserver_server_id().unwrap_or_default();
    let here = projects_on(&local)?;
    let (folder, guessed) = projects_folder(&paths, &here);
    let mut origins = BTreeSet::new();
    let parts = [
        Part {
            title: format!(
                "In Ghostex on {} (this computer)",
                name_of(&loaded, &own_id)
            ),
            key: "here",
            found: on_this_computer(&loaded, &here, &own_id, &words, &mut origins),
        },
        Part {
            title: format!("Other folders in {folder}"),
            key: "folders",
            found: other_folders(Path::new(&folder), &here, &words, &mut origins),
        },
        Part {
            title: "On your other computers".to_string(),
            key: "otherComputers",
            found: on_other_computers(&local, &mut loaded, &own_id, &words, &mut origins),
        },
        Part {
            title: "On GitHub".to_string(),
            key: "github",
            found: on_github(
                github.ok().and_then(Result::ok),
                &words,
                &origins,
                &mut loaded,
            ),
        },
    ];
    let where_from = match guessed {
        true => {
            "no projects folder is set in Settings > Projects, so this is where most projects are"
        }
        false => "the projects folder in Settings > Projects",
    };
    if parsed.flags.truthy("json") {
        let mut answer = json!({
            "ok": true,
            "projectsFolder": folder,
            "projectsFolderGuessed": guessed,
            "notLookedAt": loaded.missing,
        });
        for part in parts {
            answer[part.key] = part.found.into_iter().map(|found| found.json).collect();
        }
        print_json(&answer);
        return Ok(());
    }
    let mut any = false;
    for part in parts.iter().filter(|part| !part.found.is_empty()) {
        any = true;
        println!("{}:", part.title);
        for found in &part.found {
            println!("  {}  {}", found.name, found.says);
        }
        println!();
    }
    if !any {
        println!("Nothing here, on your other computers or on GitHub is called that. Without words, `ghostex lanes projects` lists everything.\n");
    }
    println!("New projects and clones go in {folder} ({where_from}).");
    for missing in &loaded.missing {
        println!("Not looked at: {missing}.");
    }
    Ok(())
}

fn on_this_computer(
    loaded: &Loaded,
    here: &[Value],
    own_id: &str,
    words: &[String],
    origins: &mut BTreeSet<String>,
) -> Vec<Found> {
    let mut found = Vec::new();
    for project in here.iter().filter(|project| is_users(project)) {
        let (id, path) = (text(project, "projectId"), text(project, "path"));
        origins.extend(origin_of(Path::new(path)));
        let Some(fit) = fits(words, &[text(project, "name"), folder_name(path)]) else {
            continue;
        };
        let lane = loaded.list.lanes().find(|lane| {
            let mut copies = lane.projects.iter().flat_map(|project| &project.copies);
            copies.any(|copy| copy.server_id == own_id && copy.project_id == id)
        });
        let lead = lane.and_then(|lane| lane.coordinator.as_ref());
        let is_closed = is_parked(project);
        let says = match (lane, lead) {
            _ if is_closed => {
                "closed in Ghostex, `lanes open` with its folder opens it".to_string()
            }
            (Some(lane), Some(lead)) => {
                format!("lane \"{}\", led by \"{}\"", lane.name, lead.title)
            }
            (Some(lane), None) => format!("lane \"{}\", nobody leads it", lane.name),
            (None, _) => "not in the lanes".to_string(),
        };
        found.push(Found {
            fit,
            name: text(project, "name").to_string(),
            says: format!("{id}  {path}  ({says})"),
            json: json!({
                "name": text(project, "name"),
                "projectId": id,
                "path": path,
                "closed": is_closed,
                "lane": lane.map(|lane| lane.name.clone()),
                "ledBy": lead.map(|lead| lead.title.clone()),
            }),
        });
    }
    best_first(found)
}

fn other_folders(
    folder: &Path,
    here: &[Value],
    words: &[String],
    origins: &mut BTreeSet<String>,
) -> Vec<Found> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let known: BTreeSet<PathBuf> = here
        .iter()
        .map(|project| real(Path::new(text(project, "path"))))
        .collect();
    let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = folders.map(|entry| entry.path());
    let mut found = Vec::new();
    for path in folders.filter(|path| path.join(".git").exists() && !known.contains(&real(path))) {
        let origin = origin_of(&path);
        origins.extend(origin.clone());
        let shown = path.to_string_lossy();
        let name = folder_name(&shown).to_string();
        let Some(fit) = fits(words, &[&name]) else {
            continue;
        };
        found.push(Found {
            fit,
            says: match &origin {
                Some(origin) => format!("{shown}  ({origin})"),
                None => shown.to_string(),
            },
            json: json!({ "name": name, "path": shown, "origin": origin }),
            name,
        });
    }
    best_first(found)
}

fn on_other_computers(
    local: &Target,
    loaded: &mut Loaded,
    own_id: &str,
    words: &[String],
    origins: &mut BTreeSet<String>,
) -> Vec<Found> {
    // What is on this computer as well is listed there.
    let mut elsewhere: Vec<(usize, String, String, String)> = Vec::new();
    for project in loaded.list.lanes().flat_map(|lane| &lane.projects) {
        let is_here = project.copies.iter().any(|copy| copy.server_id == own_id);
        let Some(fit) = fits(words, &[&project.label]).filter(|_| !is_here) else {
            continue;
        };
        for copy in &project.copies {
            elsewhere.push((
                fit,
                project.label.clone(),
                copy.server_id.clone(),
                copy.project_id.clone(),
            ));
        }
    }
    elsewhere.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    let checks = elsewhere.len() <= CHECKED || !words.is_empty();
    let slow = timeout(CHECKOUT_TIMEOUT_MS);
    let checkouts: Vec<Option<Value>> = std::thread::scope(|scope| {
        let reads: Vec<_> = elsewhere
            .iter()
            .enumerate()
            .map(|(index, (_, _, server_id, project_id))| {
                let slow = &slow;
                scope.spawn(move || {
                    if !checks || index >= CHECKED {
                        return None;
                    }
                    let params = json!({ "projectId": project_id, "checkout": true });
                    let target = relay_target(local, server_id);
                    let answer =
                        request_gxserver_rpc(&target, "/api/readProjectGitState", &params, slow);
                    answer.ok()?.get("checkout").cloned()
                })
            })
            .collect();
        reads
            .into_iter()
            .map(|read| read.join().ok().flatten())
            .collect()
    });
    let mut found = Vec::new();
    for ((fit, name, server_id, project_id), checkout) in elsewhere.into_iter().zip(checkouts) {
        let computer = name_of(loaded, &server_id);
        let checkout = checkout.as_ref();
        let origin = checkout.and_then(|checkout| checkout["originUrl"].as_str());
        origins.extend(origin.map(normalize_origin));
        let work = checkout.and_then(unpushed_work);
        let state = match (checkout, origin) {
            (None, _) => "what is pushed there was not checked".to_string(),
            (Some(_), None) => "it has no git remote, so it can't be cloned".to_string(),
            (Some(_), Some(origin)) => match work {
                None => format!("{origin}, everything is pushed"),
                Some((files, commits)) => format!(
                    "{origin}, NOT all pushed: {files} uncommitted files, {commits} commits not on origin"
                ),
            },
        };
        let path = checkout.and_then(|checkout| checkout["path"].as_str());
        found.push(Found {
            fit,
            says: format!("on {computer} ({project_id})  {state}"),
            json: json!({
                "name": name,
                "computer": computer,
                "serverId": server_id,
                "projectId": project_id,
                "path": path,
                "origin": origin,
                "checked": checkout.is_some(),
                "uncommittedFiles": work.map(|(files, _)| files),
                "commitsNotOnOrigin": work.map(|(_, commits)| commits),
            }),
            name,
        });
    }
    best_first(found)
}

fn on_github(
    answer: Option<Value>,
    words: &[String],
    origins: &BTreeSet<String>,
    loaded: &mut Loaded,
) -> Vec<Found> {
    let answer = answer.unwrap_or_default();
    if answer["status"].as_str() != Some("ready") {
        loaded.missing.push(match answer["status"].as_str() {
            Some("signedOut" | "missing") => {
                "your GitHub (the gh tool is not signed in on this computer)".to_string()
            }
            _ => "your GitHub (it did not answer)".to_string(),
        });
        return Vec::new();
    }
    let viewer = answer["viewer"].as_str().unwrap_or_default();
    let repositories = answer["repositories"].as_array();
    let mut found = Vec::new();
    for repository in repositories.into_iter().flatten() {
        let (owner, name) = (text(repository, "owner"), text(repository, "name"));
        let url = text(repository, "url");
        if origins.contains(&normalize_origin(url)) {
            continue;
        }
        let Some(fit) = fits(words, &[name]) else {
            continue;
        };
        let whose = match text(repository, "ownerKind") {
            "organization" => format!("of the organisation {owner}"),
            _ if owner.eq_ignore_ascii_case(viewer) => "the user's own".to_string(),
            _ => format!("{owner}'s, shared with the user"),
        };
        found.push(Found {
            fit,
            name: format!("{owner}/{name}"),
            says: format!("{url}  ({whose})"),
            json: json!({
                "name": format!("{owner}/{name}"),
                "url": url,
                "whose": whose,
                "private": repository["private"],
                "pushedAt": repository["pushedAt"],
            }),
        });
    }
    best_first(found)
}

/// How well one of `names` fits; `None` leaves it out. Without words everything does.
fn fits(words: &[String], names: &[&str]) -> Option<usize> {
    if words.is_empty() {
        return Some(0);
    }
    let fit = |name: &&str| {
        let plain: String = name
            .chars()
            .filter(|letter| letter.is_alphanumeric())
            .collect();
        let plain = plain.to_lowercase();
        // "webshop" is found by "shop" too.
        let inside = words.iter().filter(|word| plain.contains(word.as_str()));
        flow_words_fit(words, name).max(inside.count())
    };
    names.iter().map(fit).max().filter(|fit| *fit > 0)
}

fn best_first(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by_key(|found| std::cmp::Reverse(found.fit));
    found
}

fn projects_on(target: &Target) -> CliResult<Vec<Value>> {
    let params = json!({ "slim": true });
    let mut answer = request_gxserver_rpc(target, "/api/listProjects", &params, &Flags::default())?;
    let projects = answer.get_mut("projects").map(Value::take);
    Ok(match projects {
        Some(Value::Array(projects)) => projects,
        _ => Vec::new(),
    })
}

/// The repository a folder was cloned from, as every computer spells it.
fn origin_of(folder: &Path) -> Option<String> {
    let mut git = crate::platform::process::background_command("git");
    let git = git
        .current_dir(folder)
        .args(["remote", "get-url", "origin"]);
    let answer = git.output().ok().filter(|answer| answer.status.success())?;
    Some(normalize_origin(&String::from_utf8_lossy(&answer.stdout)))
}

fn is_parked(project: &Value) -> bool {
    let flag = &project["isRecentProject"];
    flag.as_bool() == Some(true) || flag.as_i64() == Some(1)
}

fn folder_name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn name_of(loaded: &Loaded, server_id: &str) -> String {
    let name = loaded.computers.get(server_id);
    name.cloned().unwrap_or_else(|| server_id.to_string())
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn timeout(ms: &str) -> Flags {
    parse_args(&["--timeout".to_string(), ms.to_string()]).flags
}
