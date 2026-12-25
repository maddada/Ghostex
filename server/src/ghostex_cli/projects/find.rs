//! `ghostex projects find [words]`: where a project could be. This computer's projects first, then
//! the other folders in the projects folder, the other computers and GitHub.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ghostex_gx_chat_core::transcript::item_references::project_link;
use serde_json::{json, Value};

use super::{parked, text};
use crate::ghostex_cli::args::{parse_args, Flags, ParsedArgs};
use crate::ghostex_cli::computers::{connected_computers, relay_target, ConnectedComputer};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::project_status::unpushed_work;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_local_gxserver_target, CliResult, Target,
};
use crate::project_chat::{is_users, projects_folder};
use crate::project_git_state::checkout::normalize_origin;

/// Projects of other computers whose checkout is read there, which takes a moment each.
const CHECKED: usize = 6;
/// `gh` lists every repository the user can read.
const GITHUB_TIMEOUT_MS: &str = "120000";
const CHECKOUT_TIMEOUT_MS: &str = "60000";
/// Words that say nothing about which project it is.
const FILLER: [&str; 12] = [
    "the", "my", "our", "a", "an", "of", "for", "and", "app", "repo", "project", "code",
];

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

/// The repositories that are on this computer, or on another one that was looked at.
type Origins = BTreeSet<String>;

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let words = words_of(&parsed.rest.join(" "));
    let local = resolve_local_gxserver_target()?;
    let computers = connected_computers(&local);
    let (here, elsewhere, github) = std::thread::scope(|scope| {
        let github = scope.spawn(|| {
            let params = json!({ "provider": "github" });
            let slow = timeout(GITHUB_TIMEOUT_MS);
            request_gxserver_rpc(&local, "/api/listRepositories", &params, &slow)
        });
        let elsewhere: Vec<_> = computers
            .iter()
            .map(|computer| {
                let target = relay_target(&local, &computer.server_id);
                let asks = computer.agent_access && computer.waiting.is_none();
                scope.spawn(move || asks.then(|| projects_on(&target).ok()))
            })
            .collect();
        let here = projects_on(&local);
        let elsewhere: Vec<_> = elsewhere
            .into_iter()
            .map(|answer| answer.join().unwrap_or(Some(None)))
            .collect();
        (here, elsewhere, github.join().ok().and_then(Result::ok))
    });
    let here = here?;
    let mut missing = Vec::new();
    let mut away: Vec<(&ConnectedComputer, Value)> = Vec::new();
    for (computer, projects) in computers.iter().zip(elsewhere) {
        match projects {
            Some(Some(projects)) => {
                away.extend(projects.into_iter().map(|project| (computer, project)))
            }
            Some(None) => missing.push(format!("{} (it did not answer)", computer.name)),
            None => missing.push(format!("{} (Agent access is off)", computer.name)),
        }
    }
    let (folder, guessed) = projects_folder(&crate::paths::get_gxserver_paths(None), &here);
    let mut origins = Origins::new();
    let parts = [
        Part {
            title: "In Ghostex on this computer".to_string(),
            key: "here",
            found: on_this_computer(&here, &words, &mut origins),
        },
        Part {
            title: format!("Other folders in {folder}"),
            key: "folders",
            found: other_folders(Path::new(&folder), &here, &words, &mut origins),
        },
        Part {
            title: "On your other computers".to_string(),
            key: "otherComputers",
            found: on_other_computers(&local, away, &here, &words, &mut origins),
        },
        Part {
            title: "On GitHub".to_string(),
            key: "github",
            found: on_github(github, &words, &origins, &mut missing),
        },
    ];
    if parsed.flags.truthy("json") {
        let mut answer = json!({
            "ok": true,
            "projectsFolder": folder,
            "projectsFolderGuessed": guessed,
            "notLookedAt": missing,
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
            println!("  {}  {}", one_line(&found.name), one_line(&found.says));
        }
        println!();
    }
    if !any {
        println!("Nothing here, on your connected computers or on GitHub is called that. Without words, `ghostex projects find` lists everything.\n");
    }
    println!("New projects and clones go in {folder}.");
    for missing in &missing {
        println!("Not looked at: {missing}.");
    }
    Ok(())
}

fn on_this_computer(here: &[Value], words: &[String], origins: &mut Origins) -> Vec<Found> {
    let mut found = Vec::new();
    for project in here.iter().filter(|project| is_users(project)) {
        let (id, name, path) = (
            text(project, "projectId"),
            text(project, "name"),
            text(project, "path"),
        );
        origins.extend(origin_of(Path::new(path)));
        let Some(fit) = fits(words, &[name, folder_name(path)]) else {
            continue;
        };
        let closed = parked(project);
        let state = if closed { "  (closed in Ghostex)" } else { "" };
        found.push(Found {
            fit,
            name: name.to_string(),
            says: format!("{id}  {path}{state}"),
            json: json!({ "name": name, "projectId": id, "path": path, "closed": closed }),
        });
    }
    best_first(found)
}

fn other_folders(
    folder: &Path,
    here: &[Value],
    words: &[String],
    origins: &mut Origins,
) -> Vec<Found> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let known: BTreeSet<PathBuf> = here
        .iter()
        .map(|project| real(Path::new(text(project, "path"))))
        .collect();
    let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = folders.map(|entry| entry.path());
    let mut found = Vec::new();
    for path in folders.filter(|path| path.is_dir() && !known.contains(&real(path))) {
        // A plain folder is no project to offer, but one of that name is in a clone's way.
        let repository = path.join(".git").exists();
        if !repository && words.is_empty() {
            continue;
        }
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
                None if repository => shown.to_string(),
                None => format!("{shown}  (not a git repository)"),
            },
            json: json!({ "name": name, "path": shown, "origin": origin, "repository": repository }),
            name,
        });
    }
    best_first(found)
}

/// The projects of other computers that aren't on this one as well.
fn on_other_computers(
    local: &Target,
    away: Vec<(&ConnectedComputer, Value)>,
    here: &[Value],
    words: &[String],
    origins: &mut Origins,
) -> Vec<Found> {
    let mut away: Vec<(usize, &ConnectedComputer, Value)> = away
        .into_iter()
        .filter(|(_, project)| is_users(project))
        .filter_map(|(computer, project)| {
            let names = [text(&project, "name"), folder_name(text(&project, "path"))];
            Some((fits(words, &names)?, computer, project))
        })
        .collect();
    away.sort_by_key(|(fit, ..)| std::cmp::Reverse(*fit));
    let checks = away.len() <= CHECKED || !words.is_empty();
    let slow = timeout(CHECKOUT_TIMEOUT_MS);
    let checkouts: Vec<Option<Value>> = std::thread::scope(|scope| {
        let reads: Vec<_> = away
            .iter()
            .enumerate()
            .map(|(index, (_, computer, project))| {
                let slow = &slow;
                scope.spawn(move || {
                    if !checks || index >= CHECKED {
                        return None;
                    }
                    let id = text(project, "projectId");
                    let params = json!({ "projectId": id, "checkout": true });
                    let target = relay_target(local, &computer.server_id);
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
    let on_this_one = origins.clone();
    let mut found = Vec::new();
    for ((fit, computer, project), checkout) in away.into_iter().zip(checkouts) {
        let (id, name, path) = (
            text(&project, "projectId"),
            text(&project, "name"),
            text(&project, "path"),
        );
        let checkout = checkout.as_ref();
        let origin = checkout.and_then(|checkout| checkout["originUrl"].as_str());
        let is_here = match origin {
            Some(origin) => on_this_one.contains(&normalize_origin(origin)),
            // Not checked, so its name has to do.
            None if checkout.is_none() => here
                .iter()
                .any(|project| text(project, "name").eq_ignore_ascii_case(name)),
            None => false,
        };
        if is_here {
            continue;
        }
        origins.extend(origin.map(normalize_origin));
        let work = checkout.and_then(unpushed_work);
        let state = match (checkout, origin) {
            (None, _) => "what is pushed there was not checked".to_string(),
            (Some(_), None) => "it has no git remote, so it can't be cloned".to_string(),
            (Some(_), Some(origin)) => match work {
                None => format!("{origin}, everything is pushed"),
                Some((files, commits)) => format!(
                    "{origin}, NOT all pushed (uncommitted files: {files}, commits not on origin: {commits})"
                ),
            },
        };
        let link = project_link(name, &computer.server_id, id);
        let closed = parked(&project);
        found.push(Found {
            fit,
            name: name.to_string(),
            says: format!(
                "on {} ({})  {path}  {state}  link: {link}",
                computer.name, computer.server_id
            ),
            json: json!({
                "name": name,
                "computer": computer.name,
                "serverId": computer.server_id,
                "projectId": id,
                "link": link,
                "closed": closed,
                "path": path,
                "origin": origin,
                "checked": checkout.is_some(),
                "uncommittedFiles": work.map(|(files, _)| files),
                "commitsNotOnOrigin": work.map(|(_, commits)| commits),
            }),
        });
    }
    best_first(found)
}

fn on_github(
    answer: Option<Value>,
    words: &[String],
    origins: &Origins,
    missing: &mut Vec<String>,
) -> Vec<Found> {
    let answer = answer.unwrap_or_default();
    if answer["status"].as_str() != Some("ready") {
        missing.push(match answer["status"].as_str() {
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

/// Names are other people's words too: none of them gets a line of its own.
fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn words_of(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric());
    let words = words.map(str::to_lowercase).filter(|word| !word.is_empty());
    words
        .filter(|word| !FILLER.contains(&word.as_str()))
        .collect()
}

/// How many of `words` the best of `names` has, however it is spelled ("web shop" finds
/// "webshop"); `None` leaves it out. Without words everything fits.
fn fits(words: &[String], names: &[&str]) -> Option<usize> {
    if words.is_empty() {
        return Some(0);
    }
    let fit = |name: &&str| {
        let letters = name.chars().filter(|letter| letter.is_alphanumeric());
        let plain = letters.collect::<String>().to_lowercase();
        words.iter().filter(|word| plain.contains(*word)).count()
    };
    names.iter().map(fit).max().filter(|fit| *fit > 0)
}

fn best_first(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by_key(|found| std::cmp::Reverse(found.fit));
    found
}

pub(super) fn projects_on(target: &Target) -> CliResult<Vec<Value>> {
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
    let args = ["remote", "get-url", "origin"];
    let answer = crate::platform::git_program::git_command(folder, &args).output();
    let answer = answer.ok().filter(|answer| answer.status.success())?;
    Some(normalize_origin(&String::from_utf8_lossy(&answer.stdout)))
}

fn folder_name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn timeout(ms: &str) -> Flags {
    parse_args(&["--timeout".to_string(), ms.to_string()]).flags
}
