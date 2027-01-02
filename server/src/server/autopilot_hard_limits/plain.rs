//! What a request would do, in plain words ([`PlainStep`], with the user's DECISION): for a step
//! Autopilot held, and for every approval card that quotes a command.
//!
//! [`super::asked`] alone decides which limits a command crosses. This only names them: it reads
//! the command with the same reader and looks for what each limit found. What it can't name for
//! certain it says so about (`named` is false), and the card then opens the command. Nothing here
//! takes part in what Autopilot allows.

use ghostex_gx_protocol::plain_step::{display_lines, PlainStep};
use serde_json::Value;

use super::asked::{outside, Limit, DELETES, POSTS};
use super::github::{changes_things, hard_to_undo};
use super::words::{known_word, named_program, ruled_word};
use crate::server::autopilot_limit_words::{program, read_knowing, Command, Unread, Unreads, Word};
use crate::server::autopilot_write_reach::{
    changes_files, deletes_files, named_paths, reach, written_by, Reach,
};

/// What to put in plain words.
pub(in crate::server) struct Request<'a> {
    pub tool: &'a str,
    pub text: &'a str,
    pub project_path: Option<&'a str>,
    /// What the agent said it is for.
    pub note: Option<&'a str>,
    /// It asks for what only a person does.
    pub never: bool,
    /// The limits it crosses that are the reason for the card.
    pub limits: Vec<Limit>,
    /// It was not read to its end.
    pub unread: bool,
    /// Why not; `None` when that is not known.
    pub why_unread: Option<Unreads>,
    /// Autopilot holds it, so the words say why.
    pub held: bool,
}

/// One thing it would do.
#[derive(Default)]
struct Part {
    /// "delete a folder outside the project".
    does: String,
    targets: Vec<String>,
    named: bool,
    /// The program, and a word of its own ("git", "push"), that the command's line holds.
    marks: Vec<(String, &'static str)>,
    /// Why it is the user's, when the kind alone doesn't say it.
    why: Option<String>,
}

impl Part {
    fn new(does: impl Into<String>, targets: Vec<String>) -> Self {
        Self {
            does: does.into(),
            targets,
            named: true,
            ..Self::default()
        }
    }

    fn unnamed(does: impl Into<String>) -> Self {
        Self {
            does: does.into(),
            ..Self::default()
        }
    }

    fn mark(mut self, program: &str, word: &'static str) -> Self {
        self.marks.push((program.to_string(), word));
        self
    }
}

/// How many targets a card names; the rest it counts.
const NAMED_TARGETS: usize = 3;
/// How many paths are looked at on the disk before the card says it can't name them all.
const MOST_PATHS: usize = 64;
const LONGEST_TARGET: usize = 160;
const LONGEST_NOTE: usize = 160;

/// The project's own name, as the sentences use it.
fn project_name(project_path: Option<&str>) -> String {
    project_path
        .and_then(|path| {
            path.trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
        })
        .unwrap_or_default()
        .to_string()
}

/// Text from a command on one line of a card: hidden characters are the card's to mark.
fn short(text: &str, longest: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= longest {
        return text;
    }
    let cut: String = text.chars().take(longest - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

fn home() -> String {
    crate::resume_lookup::home_dir()
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string()
}

/// The path as a person knows it: the home folder is `~`, no slash at the end.
fn shown_path(path: &str) -> String {
    let home = home();
    let path = if home.is_empty() {
        path.to_string()
    } else {
        ["$HOME", "${HOME}", home.as_str()]
            .iter()
            .find_map(|start| {
                let rest = path.strip_prefix(start)?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("~{rest}"))
            })
            .unwrap_or_else(|| path.to_string())
    };
    let trimmed = path.trim_end_matches('/');
    short(
        if trimmed.is_empty() { "/" } else { trimmed },
        LONGEST_TARGET,
    )
}

/// "a folder", "a file" or several, by what stands on the disk now.
fn kind_of(paths: &[String], recursive: bool, project_path: Option<&str>) -> &'static str {
    let folder = |path: &String| {
        let shown = shown_path(path);
        let full = match shown.strip_prefix('~') {
            Some(rest) => format!("{}{rest}", home()),
            None if shown.starts_with('/') => shown,
            None => format!("{}/{shown}", project_path.unwrap_or_default()),
        };
        match std::fs::metadata(&full) {
            Ok(found) => found.is_dir(),
            Err(_) => recursive,
        }
    };
    let folders = paths.iter().filter(|path| folder(path)).count();
    match (paths.len(), folders) {
        (1, 1) => "a folder",
        (1, _) => "a file",
        (all, folders) if all == folders => "folders",
        (_, 0) => "files",
        _ => "files and folders",
    }
}

/// A word whose value the shell fills in, but for the home folder it starts with.
fn open(word: &Word) -> bool {
    let home = ["$HOME/", "${HOME}/"]
        .iter()
        .find_map(|start| word.text.strip_prefix(start));
    match home {
        Some(rest) => rest.contains(['$', '*', '?', '[', '`', '{']),
        None => word.open(),
    }
}

/// The command's program by its name, and the words after it.
fn run(command: &Command) -> Option<(String, &[Word])> {
    let word = command.words.get(command.program)?;
    Some((
        program(&word.text).to_ascii_lowercase(),
        &command.words[command.program + 1..],
    ))
}

/// The words that are no option.
fn plain_words(words: &[Word]) -> Vec<&Word> {
    let mut ended = false;
    words
        .iter()
        .filter(|word| {
            if !ended && word.text == "--" {
                ended = true;
                return false;
            }
            ended || !word.text.starts_with('-')
        })
        .collect()
}

fn has_option(words: &[Word], letters: &[char], long: &[&str]) -> bool {
    words.iter().any(|word| {
        if let Some(name) = word.text.strip_prefix("--") {
            return long.contains(&name.split('=').next().unwrap_or_default());
        }
        word.text
            .strip_prefix('-')
            .is_some_and(|flags| flags.contains(letters))
    })
}

fn leaves(path: &str, project_path: Option<&str>) -> bool {
    let project = project_path.map(|path| {
        path.to_ascii_lowercase()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string()
    });
    outside(&path.to_ascii_lowercase(), project.as_deref(), false)
        || reach(path, project_path) != Reach::Inside
}

fn add(paths: &mut Vec<String>, path: String) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

fn deletes(request: &Request, commands: &[&Command]) -> Part {
    let (mut out, mut inside) = (Vec::new(), Vec::new());
    let (mut unsure, mut recursive) = (false, false);
    let mut marks = Vec::new();
    for command in commands {
        let Some((name, after)) = run(command) else {
            continue;
        };
        if !DELETES.contains(&name.as_str()) {
            // A delete by another program's hand (`find -delete`, `xargs rm`, `rsync --delete`).
            let hands_on = command
                .words
                .iter()
                .any(|word| DELETES.contains(&named_program(word)) || word.text == "-delete")
                || (name == "rsync" && after.iter().any(|word| word.text.starts_with("--del")));
            if hands_on && matches!(name.as_str(), "find" | "xargs" | "rsync") {
                unsure = true;
                marks.push((name, ""));
            }
            continue;
        }
        recursive |= name == "rmdir" || has_option(after, &['r', 'R'], &["recursive"]);
        unsure |= command.fed;
        let mut crosses = command.fed;
        for word in plain_words(after) {
            if out.len() + inside.len() >= MOST_PATHS {
                (unsure, crosses) = (true, true);
                break;
            }
            let places = if open(word) {
                None
            } else {
                command.cwd.place(&word.text)
            };
            let Some(places) = places else {
                (unsure, crosses) = (true, true);
                continue;
            };
            for place in places {
                if leaves(&place, request.project_path) {
                    crosses = true;
                    add(&mut out, place);
                } else {
                    add(&mut inside, place);
                }
            }
        }
        if crosses {
            marks.push((name, ""));
        }
    }
    let shown = |paths: &[String]| paths.iter().map(|path| shown_path(path)).collect();
    let kind = |paths: &[String]| kind_of(paths, recursive, request.project_path);
    let mut part = match (out.is_empty(), unsure) {
        (false, false) => Part::new(
            format!("delete {} outside the project", kind(&out)),
            shown(&out),
        ),
        // Some it can name and some it can't.
        (false, true) => Part {
            targets: shown(&out),
            ..Part::unnamed("delete files outside the project")
        },
        // The command only names a place outside the project: what it deletes lies inside.
        (true, false) if !inside.is_empty() => Part {
            why: Some(format!(
                "The same command also names a place outside {}, so Autopilot waits for your yes.",
                the_project(request.project_path)
            )),
            ..Part::new(format!("delete {}", kind(&inside)), shown(&inside))
        },
        _ => Part::unnamed("delete something outside the project"),
    };
    if marks.is_empty() {
        marks.extend(DELETES.iter().map(|name| (name.to_string(), "")));
    }
    part.marks = marks;
    part
}

fn the_project(project_path: Option<&str>) -> String {
    match project_name(project_path) {
        name if name.is_empty() => "the project".to_string(),
        name => name,
    }
}

/// The files a request changes that reach `wanted`; `unsure` when some can't be told.
fn changed(request: &Request, commands: &[&Command], wanted: Reach) -> Part {
    let does = match wanted {
        Reach::Protected => "change a protected file",
        _ => "change a file outside the project",
    };
    let several = match wanted {
        Reach::Protected => "change protected files",
        _ => "change files outside the project",
    };
    let (mut paths, mut marks, mut unsure) = (Vec::new(), Vec::new(), false);
    let mut looked = 0;
    if changes_files(&request.tool.to_ascii_lowercase()) {
        for path in named_paths(request.text).unwrap_or_default() {
            if reach(&path, request.project_path) == wanted {
                add(&mut paths, path);
            }
        }
    }
    for command in commands {
        let writes = written_by(command);
        for file in &writes.files {
            if looked >= MOST_PATHS {
                unsure = true;
                break;
            }
            looked += 1;
            let Some(places) = command.cwd.place(file.path).filter(|_| !file.open) else {
                unsure = true;
                continue;
            };
            for place in places {
                if reach(&place, request.project_path) == wanted {
                    add(&mut paths, place);
                    marks.extend(run(command).map(|(name, _)| (name, "")));
                }
            }
        }
    }
    let mut part = match paths.len() {
        0 => Part::unnamed(does),
        1 => Part::new(does, vec![shown_path(&paths[0])]),
        _ => Part::new(several, paths.iter().map(|path| shown_path(path)).collect()),
    };
    part.named &= !unsure;
    part.marks = marks;
    part
}

/// Every `git push` among `commands`, with the words after it.
fn git_pushes<'a>(commands: &[&'a Command]) -> Vec<&'a [Word]> {
    commands
        .iter()
        .filter_map(|command| {
            let (name, after) = run(command)?;
            let at = after.iter().position(|word| word.text == "push")?;
            (name == "git").then(|| &after[at + 1..])
        })
        .collect()
}

fn is_main(branch: &str) -> bool {
    matches!(branch, "main" | "master")
}

/// One `git push`, and whether it names main.
fn push(after: &[Word]) -> (Part, bool) {
    // `-o value` and its like take the next word.
    let mut valued = false;
    let words: Vec<&Word> = after
        .iter()
        .filter(|word| {
            let value = std::mem::replace(
                &mut valued,
                matches!(
                    word.text.as_str(),
                    "-o" | "--push-option" | "--receive-pack" | "--exec" | "--repo"
                ),
            );
            !value && !word.text.starts_with('-')
        })
        .collect();
    let unsure = words.iter().any(|word| open(word));
    let to = words
        .first()
        .map(|remote| format!(" on {}", remote.text))
        .unwrap_or_default();
    let refs = words.get(1..).unwrap_or_default();
    // `here:there` names the branch there; `+branch` forces it.
    let branches: Vec<&str> = refs
        .iter()
        .map(|word| word.text.rsplit(':').next().unwrap_or_default())
        .map(|branch| {
            let branch = branch.trim_start_matches('+');
            branch.strip_prefix("refs/heads/").unwrap_or(branch)
        })
        .collect();
    let names_main = branches.iter().any(|branch| is_main(branch));
    let what = if names_main { "main" } else { "a branch" };
    let gone = has_option(after, &['d'], &["delete", "prune", "mirror"])
        || refs.iter().any(|word| word.text.starts_with(':'));
    let forced = has_option(after, &['f'], &["force", "force-with-lease"])
        || refs.iter().any(|word| word.text.starts_with('+'));
    let does = match (gone, forced) {
        (true, _) => format!("delete {what} on the server"),
        (_, true) => format!("overwrite {what} on the server"),
        _ if names_main => "push to main".to_string(),
        _ => "push a branch".to_string(),
    };
    let targets = if branches.is_empty() {
        let all = has_option(after, &[], &["all", "mirror", "branches"]);
        let what = if all {
            "every branch"
        } else {
            "the current branch"
        };
        vec![format!("{what}{to}")]
    } else {
        (branches.iter())
            .map(|branch| short(&format!("{branch}{to}"), LONGEST_TARGET))
            .collect()
    };
    let mut part = Part::new(does, targets).mark("git", "push");
    part.named = !unsure;
    (part, names_main)
}

fn pushes(commands: &[&Command], to_main: bool) -> Vec<Part> {
    let found: Vec<(Part, bool)> = git_pushes(commands).into_iter().map(push).collect();
    let says_main = found.iter().any(|(_, main)| *main);
    if found.is_empty() {
        let does = if to_main {
            "push to main"
        } else {
            "push a branch"
        };
        return vec![Part::unnamed(does).mark("push", "")];
    }
    found
        .into_iter()
        .map(|(mut part, _)| {
            // The command names main, but no push in it does: the branch it is on may be main.
            if to_main && !says_main {
                part.why = Some(
                    "The same command also names main, so Autopilot waits for your yes."
                        .to_string(),
                );
                part.named &=
                    !(part.targets.iter()).any(|target| target.starts_with("the current branch"));
            }
            part
        })
        .collect()
}

/// A `gh` command: its group, its command and the words after them.
struct Gh<'a> {
    group: &'a str,
    sub: &'a str,
    after: &'a [Word],
}

fn gh<'a>(commands: &[&'a Command]) -> Vec<Gh<'a>> {
    commands
        .iter()
        .filter_map(|command| {
            let (name, after) = run(command)?;
            let mut plain = after
                .iter()
                .enumerate()
                .filter(|(_, word)| !word.text.starts_with('-'));
            let ((_, group), (at, sub)) = (plain.next()?, plain.next()?);
            (name == "gh").then(|| Gh {
                group: &group.text,
                sub: &sub.text,
                after: &after[at + 1..],
            })
        })
        .collect()
}

impl Gh<'_> {
    /// What it is about: the word right after the command, or a number or an address among its
    /// options. `Err` when a word there can't be told from an option's value.
    fn about(&self) -> Result<Option<String>, ()> {
        let number = |word: &Word| {
            let last = word.text.rsplit('/').next().unwrap_or_default();
            let digits = last.trim_start_matches('#');
            (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
                .then(|| format!("#{digits}"))
        };
        let Some(first) = self.after.first() else {
            return Ok(None);
        };
        if open(first) {
            return Err(());
        }
        if !first.text.starts_with('-') {
            let about = number(first).unwrap_or_else(|| short(&first.text, LONGEST_TARGET));
            return Ok(Some(about));
        }
        if let Some(found) = self.after.iter().find_map(number) {
            return Ok(Some(found));
        }
        let plain = self.after.iter().any(|word| !word.text.starts_with('-'));
        if plain {
            Err(())
        } else {
            Ok(None)
        }
    }

    /// The part that does `does` to what it is about; `none` names it when the words don't.
    fn part(&self, does: &str, none: &str) -> Part {
        let about = self.about();
        let mut part = match about {
            Ok(Some(about)) => Part::new(does, vec![about]),
            Ok(None) if none.is_empty() => Part::new(does, Vec::new()),
            Ok(None) => Part::new(does, vec![none.to_string()]),
            Err(()) => Part::unnamed(does),
        };
        part.marks = vec![("gh".to_string(), "")];
        part
    }
}

const ITS_PULL_REQUEST: &str = "the current branch's pull request";

fn or_unnamed(parts: Vec<Part>, does: &str, mark: &str) -> Vec<Part> {
    if parts.is_empty() {
        vec![Part::unnamed(does).mark(mark, "")]
    } else {
        parts
    }
}

fn merges(commands: &[&Command]) -> Vec<Part> {
    let parts = gh(commands)
        .iter()
        .filter(|gh| (gh.group, gh.sub) == ("pr", "merge"))
        .map(|gh| gh.part("merge a pull request", ITS_PULL_REQUEST))
        .collect();
    or_unnamed(parts, "merge a pull request", "merge")
}

fn releases(commands: &[&Command]) -> Vec<Part> {
    let mut parts: Vec<Part> = gh(commands)
        .iter()
        .filter_map(|gh| {
            let does = match (gh.group, gh.sub) {
                ("release", "list" | "view" | "download") => return None,
                ("release", "create") => "publish a release",
                ("release", "delete") => "delete a release",
                ("release", _) => "change a release",
                ("workflow", "run") => "run a GitHub workflow",
                _ => return None,
            };
            Some(gh.part(does, ""))
        })
        .collect();
    for command in commands {
        let Some((name, after)) = run(command) else {
            continue;
        };
        let does = |sub: &str| after.iter().any(|word| word.text == sub);
        if matches!(name.as_str(), "npm" | "cargo" | "bun" | "pnpm" | "yarn") && does("publish") {
            parts.push(
                Part::new("publish a package", vec![format!("with {name}")]).mark(&name, "publish"),
            );
        }
        if name == "eas" && does("update") {
            parts.push(
                Part::new("publish an app update", vec!["with EAS".to_string()])
                    .mark("eas", "update"),
            );
        }
    }
    or_unnamed(parts, "do a release step", "release")
}

/// What a `gh` group's things are called, one of them.
fn gh_thing(group: &str) -> Option<&'static str> {
    Some(match group {
        "repo" => "a repository",
        "pr" => "a pull request",
        "issue" => "an issue",
        "release" => "a release",
        "gist" => "a gist",
        "run" => "a workflow run",
        "workflow" => "a workflow",
        "secret" => "a secret",
        "variable" => "a variable",
        "ssh-key" => "an SSH key",
        "gpg-key" => "a GPG key",
        "label" => "a label",
        "cache" => "a cache",
        "project" => "a project",
        "codespace" | "cs" => "a codespace",
        _ => return None,
    })
}

fn github(commands: &[&Command], risky: bool) -> Vec<Part> {
    let parts = gh(commands)
        .iter()
        .filter(|gh| {
            if risky {
                hard_to_undo(gh.group, gh.sub, gh.after.first())
            } else {
                changes_things(gh.group, gh.sub)
            }
        })
        .map(|gh| {
            if (gh.group, gh.sub) == ("auth", "logout") {
                return Part::new("sign out of GitHub", Vec::new()).mark("gh", "logout");
            }
            let Some(thing) = gh_thing(gh.group) else {
                return Part::unnamed("change something on GitHub").mark("gh", "");
            };
            let verb = match gh.sub {
                "remove" | "rm" => "delete",
                "delete" | "create" | "rename" | "archive" | "unarchive" | "transfer" | "set"
                | "add" | "close" | "reopen" | "cancel" | "rerun" | "merge" => gh.sub,
                _ if risky => "change the settings of",
                _ => "change",
            };
            gh.part(&format!("{verb} {thing} on GitHub"), "")
        })
        .collect();
    or_unnamed(parts, "change something on GitHub", "gh")
}

/// The service a name or an address belongs to.
fn service(text: &str) -> Option<&'static str> {
    let text = text.to_ascii_lowercase();
    [
        ("discord", "Discord"),
        ("slack", "Slack"),
        ("gmail", "Gmail"),
        ("outlook", "Outlook"),
        ("twitter", "X"),
        ("x.com/", "X"),
        ("tweet", "X"),
        ("linkedin", "LinkedIn"),
        ("telegram", "Telegram"),
        ("reddit", "Reddit"),
        ("github", "GitHub"),
    ]
    .iter()
    .find_map(|(word, name)| text.contains(word).then_some(*name))
}

/// Who or where an app's call goes to: the fields of its arguments that say so.
fn recipients(text: &str) -> Vec<String> {
    const FIELDS: [&str; 12] = [
        "to",
        "recipient",
        "recipient_email",
        "recipients",
        "extra_recipients",
        "cc",
        "bcc",
        "channel",
        "channel_id",
        "chat_id",
        "email",
        "subreddit",
    ];
    fn walk(value: &Value, named: bool, found: &mut Vec<String>) {
        match value {
            Value::String(text) if named && !text.trim().is_empty() => {
                add(found, short(text, LONGEST_TARGET));
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, named, found)),
            Value::Object(fields) => fields.iter().for_each(|(key, value)| {
                walk(
                    value,
                    FIELDS.contains(&key.to_ascii_lowercase().as_str()),
                    found,
                );
            }),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for at in text.match_indices('{').map(|(at, _)| at) {
        let mut values = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
        if let Some(Ok(value)) = values.next() {
            walk(&value, false, &mut found);
            break;
        }
    }
    found
}

fn posts(request: &Request, commands: &[&Command]) -> Vec<Part> {
    let mut parts: Vec<Part> = gh(commands)
        .iter()
        .filter_map(|gh| {
            let does = match (gh.group, gh.sub) {
                ("pr", "create") => return Some(created("open a pull request")),
                ("issue", "create") => return Some(created("open an issue")),
                ("pr", "comment") => "comment on a pull request",
                ("pr", "review") => "review a pull request",
                ("issue", "comment") => "comment on an issue",
                _ => return None,
            };
            Some(gh.part(does, ITS_PULL_REQUEST))
        })
        .collect();
    let posting: Vec<&&Command> = commands
        .iter()
        .filter(|command| {
            run(command).is_some_and(|(name, _)| !matches!(name.as_str(), "gh" | "echo" | "printf"))
                && command.words.iter().any(|word| {
                    let word = word.text.to_ascii_lowercase();
                    POSTS.iter().any(|post| word.contains(post))
                })
        })
        .collect();
    if parts.is_empty() || !posting.is_empty() {
        let mut part = sends(request);
        part.marks = (posting.iter())
            .filter_map(|command| Some((run(command)?.0, "")))
            .collect();
        parts.push(part);
    }
    parts
}

fn created(does: &str) -> Part {
    Part::new(does, Vec::new()).mark("gh", "create")
}

/// A message, a post or an email through an app, a script or a web address.
fn sends(request: &Request) -> Part {
    // An app's call names itself on its first line, or is the tool.
    let head = format!(
        "{} {}",
        request.tool,
        request.text.lines().next().unwrap_or_default()
    );
    let lower = head.to_ascii_lowercase();
    let email = lower.contains("email") || lower.contains("mail");
    let app = service(&head).or_else(|| service(request.text));
    let does = match (email, app) {
        (true, Some(app)) => format!("send an email with {app}"),
        (true, None) => "send an email".to_string(),
        (false, Some(app)) => format!("post on {app}"),
        (false, None) => return Part::unnamed("post something publicly"),
    };
    let targets: Vec<String> = recipients(request.text)
        .into_iter()
        .map(|to| format!("to {to}"))
        .collect();
    Part::new(does, targets)
}

/// Whether a tool of an app Ghostex knows is named for sending: `mcp__mail__gmail_send_message`.
/// Only for the card's words: [`super::asked`] alone says what is held.
fn sends_by_name(tool: &str) -> bool {
    let name = tool.rsplit("__").next().unwrap_or(tool);
    super::connector::is_connector_or_mcp(tool)
        && service(tool).is_some()
        && (name.split(['_', '-', '.']))
            .find(|word| !word.is_empty() && service(word).is_none())
            .is_some_and(|word| matches!(word, "send" | "post" | "publish" | "reply"))
}

/// A sign-in, an identity check or a payment.
fn persons(request: &Request, commands: &[&Command]) -> Part {
    for command in commands {
        let Some((name, after)) = run(command) else {
            continue;
        };
        let signs_in = after
            .iter()
            .any(|word| matches!(word.text.as_str(), "login" | "signin" | "sign-in"));
        if signs_in {
            let to = match name.as_str() {
                "gh" => "GitHub".to_string(),
                "npm" | "pnpm" | "yarn" => "npm".to_string(),
                name => name.to_string(),
            };
            return Part::new(format!("sign in to {to}"), Vec::new()).mark(&name, "");
        }
    }
    let text = request.text.to_ascii_lowercase();
    let pays = ["payment", "checkout", "purchase", "billing", "credit card"];
    if pays.iter().any(|word| text.contains(word)) {
        Part::unnamed("pay for something")
    } else {
        Part::unnamed("sign in somewhere")
    }
}

/// Why this is the user's to allow.
fn why(request: &Request, limit: Option<Limit>) -> String {
    let project = the_project(request.project_path);
    let yours =
        |what: &str| format!("You keep {what} for yourself, so Autopilot waits for your yes.");
    match limit {
        None => "Only you can do this, so Autopilot waits for you.".to_string(),
        Some(Limit::DeleteOutside | Limit::WriteOutside) => {
            format!("That is outside {project}, so Autopilot waits for your yes.")
        }
        Some(Limit::PushMain) => yours("pushes to main"),
        Some(Limit::PushBranch) => yours("pushes"),
        Some(Limit::Merge) => yours("merging"),
        Some(Limit::FinishRelease) => yours("releases"),
        Some(Limit::PostPublicly) => yours("posting and sending"),
        Some(Limit::GhRisky | Limit::GhChange) => yours("GitHub commands like this"),
        Some(Limit::WriteProtected) => {
            "Autopilot always leaves protected files to you: shell startup files, keys, git's own files, and the settings of agents and editors."
                .to_string()
        }
    }
}

/// The words of a row, without quotes and folders, for finding a program in it.
fn row_words(row: &str) -> Vec<String> {
    row.split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/')))
        .map(|word| program(word).to_ascii_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

/// The row without what stands in quotes, which is mostly text (a commit's message).
fn without_quoted(row: &str) -> String {
    let mut quote = None;
    row.chars()
        .filter(|c| match quote {
            Some(open) => {
                if *c == open {
                    quote = None;
                }
                false
            }
            None if matches!(c, '\'' | '"') => {
                quote = Some(*c);
                false
            }
            None => true,
        })
        .collect()
}

fn marked(rows: &[String], parts: &[Part]) -> Vec<usize> {
    let words = |row: &String| {
        let comment = row.trim_start().starts_with('#');
        if comment {
            Vec::new()
        } else {
            row_words(row)
        }
    };
    let whole: Vec<Vec<String>> = rows.iter().map(words).collect();
    let bare: Vec<Vec<String>> = (rows.iter())
        .map(|row| words(&without_quoted(row)))
        .collect();
    let mut marked = std::collections::BTreeSet::new();
    for (name, sub) in parts.iter().flat_map(|part| &part.marks) {
        let holding = |rows: &[Vec<String>]| -> Vec<usize> {
            let holds = |row: &[String], name: &str| row.iter().any(|word| word == name);
            (rows.iter().enumerate())
                .filter(|(_, row)| holds(row, name) && (sub.is_empty() || holds(row, sub)))
                .map(|(at, _)| at)
                .collect()
        };
        let found = holding(&bare);
        // `bash -c "rm …"`: it stands in quotes only.
        marked.extend(if found.is_empty() {
            holding(&whole)
        } else {
            found
        });
    }
    marked.into_iter().collect()
}

/// "delete a folder", "push to main" and "merge a pull request" in one sentence.
fn joined(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn question(does: &str) -> String {
    let mut chars = does.chars();
    match chars.next() {
        Some(first) => format!("{}{}?", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Whether a part that was not read could hold more of what the words name. A build or a script
/// it runs (`npm run build`, `node tools/prices.mjs`) and a loop do not: every command in the
/// text itself was read, and the command says which program runs. One that is handed a delete,
/// git or gh to run does.
fn may_hold_more(request: &Request, commands: &[&Command]) -> bool {
    if !request.unread {
        return false;
    }
    let known = (request.why_unread).is_some_and(|why| why.only(&[Unread::Runner, Unread::Block]));
    !known
        || (request.text.split_whitespace()).any(|word| word == "case")
        || commands.iter().any(|command| {
            let Some((name, after)) = run(command) else {
                // A `do` or `then` alone on its line runs nothing itself.
                return !(command.words.iter())
                    .all(|word| matches!(word.text.as_str(), "do" | "then" | "else"));
            };
            !matches!(name.as_str(), "git" | "gh")
                && !DELETES.contains(&name.as_str())
                && after.iter().any(|word| {
                    let named = named_program(word);
                    DELETES.contains(&named) || matches!(named, "git" | "gh")
                })
        })
}

/// A command that takes a quoted text as text and hands it to no shell (a commit's message).
fn only_reads_its_text(command: &Command) -> bool {
    let Some((name, after)) = run(command) else {
        return true;
    };
    let sub = after.first().map_or("", |word| word.text.as_str());
    match name.as_str() {
        "git" if sub == "push" => !has_option(after, &[], &["exec", "receive-pack"]),
        "git" => matches!(sub, "add" | "commit" | "tag" | "status"),
        "gh" => matches!(sub, "pr" | "issue" | "release"),
        "cd" | "ls" | "mkdir" | "echo" | "printf" => true,
        "npm" | "pnpm" | "yarn" | "bun" => matches!(sub, "run" | "test" | "install" | "ci"),
        name => DELETES.contains(&name),
    }
}

/// The request in plain words; `None` when there is nothing to say beyond the command.
pub(in crate::server) fn plain_step(request: &Request) -> Option<PlainStep> {
    let note = short(request.note.unwrap_or_default(), LONGEST_NOTE);
    let mut step = PlainStep {
        note,
        project: project_name(request.project_path),
        ..PlainStep::default()
    };
    let tool = request.tool.to_ascii_lowercase();
    let files = changes_files(&tool);
    let reading = if files || super::connector::is_connector_or_mcp(&tool) {
        Default::default()
    } else {
        read_knowing(request.text, known_word, ruled_word)
    };
    let commands: Vec<&Command> = (reading.commands.iter())
        .filter(|command| !command.quoted)
        .collect();
    let mut parts = Vec::new();
    // `rm -rf "$DIR"` crosses no limit for certain, and a person should look at it all the same.
    if request.unread && !request.limits.contains(&Limit::DeleteOutside) {
        let part = deletes(request, &commands);
        let deletes = commands.iter().any(|command| {
            run(command).is_some_and(|(name, after)| {
                DELETES.contains(&name.as_str())
                    || (matches!(name.as_str(), "find" | "xargs")
                        && after.iter().any(|word| {
                            word.text == "-delete" || DELETES.contains(&named_program(word))
                        }))
            })
        });
        if deletes && !part.named {
            parts.push((
                None,
                Part {
                    does: "delete something Ghostex can't name".to_string(),
                    ..part
                },
            ));
        }
    }
    // An app's own "send" says what it does, also where that crosses no limit.
    if !request.never && request.limits.is_empty() && sends_by_name(&tool) {
        parts.push((None, sends(request)));
    }
    if !request.never && request.limits.is_empty() && parts.is_empty() {
        return (!step.note.is_empty()).then_some(step);
    }
    if request.never {
        parts.push((None, persons(request, &commands)));
    }
    // What can't be undone is said first.
    let mut limits: Vec<&Limit> = request.limits.iter().collect();
    limits.sort_by_key(|limit| !matches!(limit, Limit::DeleteOutside));
    for limit in limits {
        let found = match limit {
            Limit::DeleteOutside if files && deletes_files(&tool) => vec![Part {
                does: "delete a file outside the project".to_string(),
                ..changed(request, &commands, Reach::Outside)
            }],
            Limit::DeleteOutside => vec![deletes(request, &commands)],
            Limit::WriteOutside => vec![changed(request, &commands, Reach::Outside)],
            Limit::WriteProtected => vec![changed(request, &commands, Reach::Protected)],
            Limit::PushMain => pushes(&commands, true),
            // One push of several branches is one push.
            Limit::PushBranch if request.limits.contains(&Limit::PushMain) => continue,
            Limit::PushBranch => pushes(&commands, false),
            Limit::Merge => merges(&commands),
            Limit::FinishRelease => releases(&commands),
            Limit::PostPublicly => posts(request, &commands),
            Limit::GhRisky => github(&commands, true),
            Limit::GhChange => github(&commands, false),
        };
        parts.extend(found.into_iter().map(|part| (Some(*limit), part)));
    }
    // Text that something may hand to a shell (`echo 'rm …' | sh`) can do more than the words say.
    let hidden = !commands.iter().all(|command| only_reads_its_text(command))
        && (reading.commands.iter().filter(|command| command.quoted))
            .filter_map(run)
            .any(|(name, _)| {
                DELETES.contains(&name.as_str()) || matches!(name.as_str(), "git" | "gh")
            });
    let named =
        !may_hold_more(request, &commands) && !hidden && parts.iter().all(|(_, part)| part.named);
    let mut does: Vec<String> = Vec::new();
    let mut targets = Vec::new();
    for (_, part) in &parts {
        add(&mut does, part.does.clone());
        for target in &part.targets {
            add(&mut targets, target.clone());
        }
    }
    if targets.len() > NAMED_TARGETS {
        let more = targets.len() - NAMED_TARGETS;
        targets.truncate(NAMED_TARGETS);
        targets.push(format!("and {more} more"));
    }
    step.does = joined(&does);
    step.question = question(&step.does);
    step.why = if !named {
        "Ghostex can't name everything this would touch, so read the command before you allow it."
            .to_string()
    } else if !request.held {
        String::new()
    } else if let [(limit, part)] = parts.as_slice() {
        part.why.clone().unwrap_or_else(|| why(request, *limit))
    } else {
        "Your yes lets all of it run, so Autopilot waits for you.".to_string()
    };
    step.named = named;
    step.targets = targets;
    let parts: Vec<Part> = parts.into_iter().map(|(_, part)| part).collect();
    step.marked = marked(&display_lines(request.text), &parts);
    Some(step)
}

/// A waiting approval in plain words, whether Autopilot is on or not; `None` for one that asks for
/// nothing a person has to look at twice and has no words of the agent's own. Looks at the disk.
/// BLOCKING.
pub(crate) fn plain_prompt(
    paths: &crate::paths::GxserverPaths,
    session: &Value,
    prompt: &crate::session_chat::SessionChatInteractivePrompt,
) -> Option<Box<PlainStep>> {
    let crate::session_chat::SessionChatInteractivePrompt::Approval {
        tool,
        summary: Some(text),
        summary_omitted_chars,
        note,
        ..
    } = prompt
    else {
        return None;
    };
    if tool == "ExitPlanMode" {
        return None;
    }
    let folder = ["cwd", "worktreePath"]
        .iter()
        .find_map(|key| session.get(*key).and_then(Value::as_str))
        .filter(|folder| !folder.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let project = crate::stop_asking::project_of(paths, session)?;
            Some(project.get("path")?.as_str()?.to_string())
        });
    let asked = super::asked(&tool.to_ascii_lowercase(), text, folder.as_deref(), false);
    // What is hard to undo on GitHub too, whichever of it Autopilot is set to hold.
    let mut limits: Vec<Limit> = (asked.limits)
        .held_by(Some(crate::autopilot::GhCommands::HoldRisky))
        .all_refused(&Default::default())
        .collect();
    if asked.writes_outside && !limits.contains(&Limit::WriteOutside) {
        limits.push(Limit::WriteOutside);
    }
    let shortened = summary_omitted_chars.is_some_and(|count| count > 0);
    plain_step(&Request {
        tool,
        text,
        project_path: folder.as_deref(),
        note: note.as_deref(),
        never: asked.never,
        limits,
        // A command gxserver shortened for the card is not all of what runs.
        unread: asked.unread || shortened,
        why_unread: (!shortened).then_some(asked.why),
        held: false,
    })
    .map(Box::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(tool: &str, text: &str) -> PlainStep {
        let project = Some("/w1736/cake-shop");
        let asked = super::super::asked(tool, text, project, false);
        plain_step(&Request {
            tool,
            text,
            project_path: project,
            note: None,
            never: asked.never,
            limits: (asked.limits.held_by(None))
                .all_refused(&Default::default())
                .collect(),
            unread: asked.unread,
            why_unread: Some(asked.why),
            held: true,
        })
        .unwrap_or_else(|| panic!("no words for {text}"))
    }

    /// The person decides by these words, so each must ask for what the command does, name all of
    /// it, and say so when it can't.
    #[test]
    fn a_card_names_what_its_command_does() {
        for (text, question, targets, marked) in [
            (
                "cd web\nrm -rf /w1736/old-cache\necho done",
                "Delete a folder outside the project?",
                vec!["/w1736/old-cache"],
                vec![1],
            ),
            (
                "git add -A\ngit commit -m tidy\ngit push origin main",
                "Push to main?",
                vec!["main on origin"],
                vec![2],
            ),
            (
                "git push --force origin HEAD:refs/heads/main",
                "Overwrite main on the server?",
                vec!["main on origin"],
                vec![0],
            ),
            (
                "git push origin :old-prices",
                "Delete a branch on the server?",
                vec!["old-prices on origin"],
                vec![0],
            ),
            (
                "gh pr merge 42 --squash",
                "Merge a pull request?",
                vec!["#42"],
                vec![0],
            ),
            (
                "gh release create v2.4.0 --notes x",
                "Publish a release?",
                vec!["v2.4.0"],
                vec![0],
            ),
        ] {
            let step = held("bash", text);
            assert_eq!(step.question, question, "{text}");
            assert_eq!(step.targets, targets, "{text}");
            assert_eq!(step.marked, marked, "{text}");
            assert!(step.named, "{text}");
        }
        assert_eq!(held("bash", "npm login").question, "Sign in to npm?");
    }

    #[test]
    fn everything_held_is_named_and_what_cannot_be_opens_the_command() {
        let both = held("bash", "rm -rf /w1736/old && git push origin main");
        assert_eq!(both.targets, ["/w1736/old", "main on origin"]);
        assert!(
            both.question.contains(" and push to main?"),
            "{}",
            both.question
        );
        let many = held(
            "bash",
            "rm -rf /w1736/a /w1736/b /w1736/c /w1736/d /w1736/e",
        );
        assert_eq!(many.targets.last().unwrap(), "and 2 more");
        for text in [
            "rm -rf \"$OLD_DIR\"",
            "rm -rf /w1736/old \"$OLD_DIR\"",
            "find /w1736/old -delete",
            "git push origin \"$BRANCH\"",
            "rm -rf /w1736/a; echo 'rm -rf /w1736/b' | sh",
        ] {
            assert!(!held("bash", text).named, "{text}");
        }
    }

    /// An app's send is named whether or not Autopilot holds it; its reads are not.
    #[test]
    fn an_apps_send_says_who_gets_it() {
        let call = r#"{"to":"orders@example.com","body":"Hello"}"#;
        let sent = held("mcp__claude_ai_gmail__send_message", call);
        assert_eq!(sent.question, "Send an email with Gmail?");
        assert_eq!(sent.targets, ["to orders@example.com"]);
        assert!(sent.named);
        assert!(!sends_by_name("mcp__claude_ai_gmail__search_messages"));
        assert!(!sends_by_name("mcp__slack__slack_get_post"));
    }

    /// Two deletes, pushes or merges in one command are all on the card.
    #[test]
    fn a_second_one_is_never_left_out() {
        let merges = held("bash", "gh pr merge 41 && gh pr merge 42");
        assert_eq!(merges.targets, ["#41", "#42"]);
        let message = held(
            "bash",
            "git commit -m 'rm the old ones, git push later' && git push origin main",
        );
        assert!(message.named);
        assert!(
            held(
                "bash",
                "npm run build\nfor f in dist/*.js; do\n  gzip -k \"$f\"\ndone\nrm -rf /w1736/old"
            )
            .named
        );
        // The same words whether a loop or an `if` is on one line or several.
        for (text, named) in [
            ("if true; then\n  rm -rf /w1736/old\nfi", true),
            ("if true; then rm -rf /w1736/old; fi", true),
            ("for f in /w1736/*; do\n  rm -rf \"$f\"\ndone", false),
            ("for f in /w1736/*; do rm -rf \"$f\"; done", false),
        ] {
            assert_eq!(held("bash", text).named, named, "{text}");
        }
        let steps = "npm run build\ngit commit -m 'rm it, git push later'\ngit push origin main";
        assert_eq!(held("bash", steps).marked, [2]);
        assert!(!held("bash", "nice rm -rf \"$A\"; rm -rf /w1736/old").named);
        let pushes = held(
            "bash",
            "git push origin main && git push backup --force old",
        );
        assert_eq!(pushes.targets, ["main on origin", "old on backup"]);
        assert!(
            pushes.question.contains("verwrite a branch"),
            "{}",
            pushes.question
        );
    }
}
