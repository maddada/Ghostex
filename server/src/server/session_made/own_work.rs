//! Everything a worker did on this computer, for one that goes to another (coordinator_move/): what
//! its chat's agents did in every conversation it had here, and their helper agents.
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! `left_work` asks whether a chat may close, and a miss there leaves files where they are. Here a
//! folder that is missed is left behind without a word, so what can't be read is an error, and a
//! doubt about a shared folder counts as the worker's own.

use std::time::SystemTime;

use regex::Regex;

use super::*;
use crate::joined_chat::record::JoinedChat;

/// Marks of a line that changes the file or folder it names.
const WRITES: &[&str] = &[
    "\"Edit\"",
    "\"Write\"",
    "\"MultiEdit\"",
    "\"NotebookEdit\"",
    "apply_patch",
    "*** Update File",
    "*** Add File",
    "\"edit_file\"",
    "\"write_file\"",
    "replace_file_content\"",
    "\"write_to_file\"",
    "sed -i",
    "perl -",
    "cat >",
    "tee ",
    "mv ",
    "write_text",
    "writeFileSync",
];
/// What makes a commit.
const COMMITS: &[&str] = &["commit", "am", "cherry-pick", "merge", "rebase", "revert"];
/// What else git changes in the folder it is told.
const CHANGES: &[&str] = &[
    "add", "apply", "mv", "push", "reset", "restore", "rm", "stash",
];
/// How many names one search looks for.
const NAMES_AT_ONCE: usize = 400;
/// How deep a conversation's own folder holds the files of its helper agents.
const HELPERS_DEPTH: usize = 5;

/// The worker, and where its project is on this computer: real paths of checkouts.
pub(crate) struct Asked<'a> {
    pub(crate) session: &'a Value,
    pub(crate) folder: &'a Path,
    /// The main checkout, which `folder` is one of the worktrees of, or itself.
    pub(crate) main: &'a Path,
    /// The other repositories inside the project.
    pub(crate) repositories: &'a [PathBuf],
    /// The folders it came with from another computer.
    pub(crate) came_with: &'a [PathBuf],
}

#[derive(Debug, Default)]
pub(crate) struct OwnWork {
    /// Worktrees, clones and copies it made, came with, worked in or wrote in.
    pub(crate) folders: BTreeSet<PathBuf>,
    /// Worktrees of the project it names and did nothing in.
    pub(crate) named: BTreeSet<PathBuf>,
    /// Repositories it worked in that were there before, besides the project's own.
    pub(crate) visited: BTreeSet<PathBuf>,
    pub(crate) branches: BTreeSet<String>,
    /// Repositories named in a commit command.
    pub(crate) committed_in: BTreeSet<PathBuf>,
    /// It ran a commit command that named no known repository (so its own folder, or a visited one).
    pub(crate) committed_unnamed: bool,
    /// By repository that others use too: a file there that isn't committed and may be its own.
    pub(crate) open: Vec<(PathBuf, String)>,
    /// Every file that isn't committed in the project's own folder.
    pub(crate) uncommitted: Vec<String>,
}

/// When the chat began on this computer.
pub(crate) fn began(session: &Value) -> SystemTime {
    session["createdAt"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(UNIX_EPOCH, SystemTime::from)
}

/// Reads every conversation of the worker, each once in most cases. An error says what can't be told.
pub(crate) fn own_work(asked: &Asked<'_>) -> std::result::Result<OwnWork, String> {
    let began = began(asked.session);
    let conversations = Conversations::of(asked.session)?;
    let uncommitted = uncommitted_in(asked.folder)?;
    let mut shared = vec![(
        asked.folder.to_path_buf(),
        changed_since(asked.folder, &uncommitted, began),
    )];
    for repository in asked.repositories {
        let files = uncommitted_in(repository)?;
        shared.push((repository.clone(), changed_since(repository, &files, began)));
    }
    let mut worktrees = Vec::new();
    for repository in std::iter::once(asked.main).chain(asked.repositories.iter().map(|it| &**it)) {
        let all = worktrees_of(repository)
            .ok_or_else(|| format!("git can't list the worktrees of {}", repository.display()))?;
        worktrees.extend(all);
    }

    let mut shared_roots: Vec<&Path> = shared.iter().map(|(root, _)| root.as_path()).collect();
    if !shared_roots.contains(&asked.main) {
        shared_roots.push(asked.main);
    }
    let mut reading = Reading::new(&worktrees, &shared, shared_roots)?;
    let mut extractor = TranscriptExtractor::default();
    conversations.each_line(|agent, line| {
        extractor.read(line);
        reading.read(agent, line);
    })?;
    if conversations.helpers_unread && reading.has_helpers {
        return Err("the history of its helper agents can't be read".into());
    }
    let from: Vec<PathBuf> = [asked.session["cwd"].as_str().map(PathBuf::from)]
        .into_iter()
        .flatten()
        .chain([asked.folder.to_path_buf()])
        .collect();
    let made = (extractor.facts).resolve(&from, Some(asked.folder), Some(asked.main));

    let mut folders = made.folders;
    folders.extend(reading.written.iter().cloned());
    let came_with = asked.came_with.iter();
    folders.extend(came_with.filter_map(|folder| std::fs::canonicalize(folder).ok()));
    if made.unsure && folders.is_empty() {
        // A name kept in a variable or a script: a worktree it names anywhere is the one.
        folders = std::mem::take(&mut reading.named);
        if folders.is_empty() {
            return Err("it made a folder or a branch whose name can't be read".into());
        }
    }
    let mut named = reading.named;
    named.retain(|folder| !folders.contains(folder) && folder != asked.folder);
    let mut open = reading.open;

    let mut visited = made.visited;
    visited.retain(|root| root != asked.folder && !asked.repositories.contains(root));
    let mut others = Vec::new();
    for root in &visited {
        let files = changed_since(root, &uncommitted_in(root)?, began);
        others.extend((!files.is_empty()).then(|| (root.clone(), files)));
    }
    if !others.is_empty() {
        let mut reading = Reading::new(&[], &others, Vec::new())?;
        conversations.each_line(|agent, line| reading.read(agent, line))?;
        open.append(&mut reading.open);
    }
    Ok(OwnWork {
        folders,
        named,
        visited,
        branches: made.branches,
        committed_in: reading.committed_in,
        committed_unnamed: reading.committed_unnamed,
        open: open.into_iter().collect(),
        uncommitted,
    })
}

fn uncommitted_in(root: &Path) -> std::result::Result<Vec<String>, String> {
    uncommitted_files(root).ok_or_else(|| format!("git can't read {}", root.display()))
}

/// Those of `files` that changed since `began` or are gone: any other can't be the worker's.
fn changed_since(root: &Path, files: &[String], began: SystemTime) -> Vec<String> {
    let changed = |file: &&String| match std::fs::symlink_metadata(root.join(file)) {
        Ok(meta) => touched(&meta).is_none_or(|at| at >= began),
        Err(_) => true,
    };
    files.iter().filter(changed).cloned().collect()
}

/// When a file was last written, or moved to where it is: a moved one keeps its old time.
fn touched(meta: &std::fs::Metadata) -> Option<SystemTime> {
    let written = meta.modified().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let moved = std::time::Duration::from_secs(u64::try_from(meta.ctime()).unwrap_or(0));
        Some(written.max(UNIX_EPOCH + moved))
    }
    #[cfg(not(unix))]
    Some(written)
}

/// The files of everything the worker's agents said and did here.
struct Conversations {
    files: Vec<(PathBuf, Agent)>,
    /// Codex keeps in a database who helped whom, and that can't be read.
    helpers_unread: bool,
}

/// Who wrote a history, which says how to read its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agent {
    Claude,
    Codex,
    Antigravity,
    /// Another one, or one that Ghostex wrote (joined_chat/).
    Other,
}

impl Conversations {
    fn of(session: &Value) -> std::result::Result<Self, String> {
        let mut all = Self {
            files: Vec::new(),
            helpers_unread: false,
        };
        let joined = JoinedChat::of_session(session);
        // One that came from another computer and wasn't told anything yet did nothing here.
        let is_new = (joined.as_ref().and_then(|joined| joined.lead_in.as_ref()))
            .is_some_and(|lead_in| lead_in.sent_at.is_none());
        if !is_new || transcript_of(session).is_some() {
            all.add_agent(session)?;
        }
        if let Some(joined) = joined {
            all.add(PathBuf::from(&joined.history), Agent::Other)?;
            for part in &joined.parts {
                let mut runtime = part.runtime_settings.clone();
                runtime.insert("agentSessionId".into(), json!(part.agent_session_id));
                runtime.insert("agentSessionPath".into(), json!(part.agent_session_path));
                all.add_agent(&json!({ "agentId": part.agent_id, "runtimeSettings": runtime }))?;
            }
        }
        Ok(all)
    }

    fn add(&mut self, file: PathBuf, agent: Agent) -> std::result::Result<(), String> {
        if !file.is_file() {
            return Err(Self::unread());
        }
        if !self.files.iter().any(|(it, _)| *it == file) {
            self.files.push((file, agent));
        }
        Ok(())
    }

    fn unread() -> String {
        "its history can't be read".to_string()
    }

    /// The conversation `session` is in, and the ones its agent had in the same chat before.
    fn add_agent(&mut self, session: &Value) -> std::result::Result<(), String> {
        use crate::session_chat::{
            resolve_session_chat_transcript_agent, SessionChatTranscriptAgent,
        };
        let agent = crate::session_chat_follower::session_chat_agent_for_session(session);
        let agent = match resolve_session_chat_transcript_agent(agent.as_deref()) {
            Some(SessionChatTranscriptAgent::Claude) => Agent::Claude,
            Some(SessionChatTranscriptAgent::Codex) => Agent::Codex,
            Some(SessionChatTranscriptAgent::Antigravity) => Agent::Antigravity,
            _ => Agent::Other,
        };
        self.add_with_helpers(session, agent)?;
        let earlier = session["runtimeSettings"]["previousAgentSessionIds"].as_array();
        for id in earlier.into_iter().flatten() {
            let mut before = session.clone();
            before["runtimeSettings"]["agentSessionId"] = id.clone();
            before["runtimeSettings"]["agentSessionPath"] = Value::Null;
            self.add_with_helpers(&before, agent)?;
        }
        Ok(())
    }

    fn add_with_helpers(
        &mut self,
        session: &Value,
        agent: Agent,
    ) -> std::result::Result<(), String> {
        fn find(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
            for entry in std::fs::read_dir(folder)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    if depth > 1 {
                        find(&entry.path(), depth - 1, found)?;
                    }
                } else if entry.path().extension().is_some_and(|kind| kind == "jsonl") {
                    found.push(entry.path());
                }
            }
            Ok(())
        }
        let id = crate::presentation::read_runtime_text(session, "agentSessionId");
        let id = id.unwrap_or_default();
        let mut helpers = Vec::new();
        let file = match agent {
            // Its own log: what Ghostex makes of it for the chat has less in it.
            Agent::Antigravity => {
                let log = crate::session_chat_antigravity_mirror::find_antigravity_transcript(&id);
                let logs = crate::session_chat_antigravity_fleet::antigravity_helpers(&id);
                helpers = logs.map_err(|_| Self::unread())?;
                log
            }
            _ => transcript_of(session),
        };
        let file = file.ok_or_else(Self::unread)?;
        if agent == Agent::Codex {
            match crate::session_chat_subagent::codex_helpers(&file, &id) {
                Ok(files) => helpers = files,
                Err(_) => self.helpers_unread = true,
            }
        }
        // Claude: `<conversation>/subagents/`, and its workflows below that.
        let folder = file.with_extension("");
        if agent != Agent::Antigravity && folder.is_dir() {
            find(&folder, HELPERS_DEPTH, &mut helpers).map_err(|_| Self::unread())?;
        }
        self.add(file, agent)?;
        for helper in helpers {
            self.add(helper, agent)?;
        }
        Ok(())
    }

    fn each_line(&self, mut take: impl FnMut(Agent, &str)) -> std::result::Result<(), String> {
        for (file, agent) in &self.files {
            let file = std::fs::File::open(file).map_err(|_| Self::unread())?;
            let reader = std::io::BufReader::with_capacity(256 * 1024, file);
            let whole = each_line(reader, |line| {
                take(*agent, line);
                true
            });
            if !whole {
                return Err(Self::unread());
            }
        }
        Ok(())
    }
}

/// Many names, looked for at once.
struct Names<T> {
    searches: Vec<Regex>,
    of: HashMap<String, Vec<T>>,
}

impl<T> Names<T> {
    fn new(all: impl Iterator<Item = (String, T)>) -> std::result::Result<Self, String> {
        let mut of: HashMap<String, Vec<T>> = HashMap::new();
        for (name, it) in all {
            of.entry(name).or_default().push(it);
        }
        // The longest first: `shop-door-2` isn't `shop-door`.
        let mut names: Vec<&String> = of.keys().collect();
        names.sort_by_key(|name| (std::cmp::Reverse(name.len()), *name));
        let searches = names.chunks(NAMES_AT_ONCE).map(|names| {
            let names: Vec<String> = names.iter().map(|name| regex::escape(name)).collect();
            Regex::new(&names.join("|")).map_err(|error| error.to_string())
        });
        let searches = searches.collect::<std::result::Result<_, _>>()?;
        Ok(Self { searches, of })
    }

    fn any(&self, line: &str) -> bool {
        self.searches.iter().any(|search| search.is_match(line))
    }

    /// Where in `text` each name is, and what it stands for.
    fn found<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (std::ops::Range<usize>, &'a T)> {
        let found = self
            .searches
            .iter()
            .flat_map(|search| search.find_iter(text));
        found.flat_map(|found| {
            let of = self.of.get(found.as_str()).into_iter().flatten();
            of.map(move |it| (found.range(), it))
        })
    }
}

/// What the lines of a conversation say about the folders and files it is asked about.
struct Reading<'a> {
    worktrees: Names<&'a Path>,
    /// Open files by their bare name: the repository and the whole name in it.
    files: Names<(&'a Path, &'a str)>,
    /// Shared repositories whose full paths count when a commit command names one.
    shared_roots: Vec<&'a Path>,
    written: BTreeSet<PathBuf>,
    named: BTreeSet<PathBuf>,
    open: std::collections::BTreeMap<PathBuf, String>,
    committed_in: BTreeSet<PathBuf>,
    committed_unnamed: bool,
    has_helpers: bool,
}

impl<'a> Reading<'a> {
    fn new(
        worktrees: &'a [(PathBuf, String)],
        open: &'a [(PathBuf, Vec<String>)],
        shared_roots: Vec<&'a Path>,
    ) -> std::result::Result<Self, String> {
        let bare = |file: &str| file.rsplit('/').next().unwrap_or(file).to_string();
        let files = open.iter().flat_map(|(root, files)| {
            let files = files.iter().map(String::as_str);
            files.map(move |file| (bare(file), (root.as_path(), file)))
        });
        let worktrees = worktrees.iter();
        Ok(Self {
            worktrees: Names::new(worktrees.map(|(at, name)| (name.clone(), at.as_path())))?,
            files: Names::new(files)?,
            shared_roots,
            written: BTreeSet::new(),
            named: BTreeSet::new(),
            open: Default::default(),
            committed_in: BTreeSet::new(),
            committed_unnamed: false,
            has_helpers: false,
        })
    }

    fn read(&mut self, agent: Agent, line: &str) {
        self.has_helpers |= line.contains("spawn_agent");
        let may_commit = line.contains("git") && COMMITS.iter().any(|it| line.contains(it));
        if !may_commit && !self.worktrees.any(line) && !self.files.any(line) {
            return;
        }
        match said(agent, line) {
            Said::Nothing => {}
            Said::ToIt => self.read_text(line, false),
            Said::ByIt(parts) if parts.is_empty() => self.read_text(line, true),
            Said::ByIt(parts) => parts.iter().for_each(|part| self.read_text(part, true)),
        }
    }

    /// What it was told to do isn't what it did (`does`).
    fn read_text(&mut self, line: &str, does: bool) {
        let text = plain_text(line);
        let commits = does && git_does(&text, COMMITS);
        let writes = commits
            || (does
                && (WRITES.iter().any(|mark| line.contains(mark))
                    || git_does(&text, CHANGES)
                    || shell_writes(&text, |file| self.worktrees.any(file))));
        let found: Vec<PathBuf> = self
            .worktrees
            .found(&text)
            .map(|(_, folder)| folder.to_path_buf())
            .collect();
        if commits {
            let shared: Vec<PathBuf> = self
                .shared_roots
                .iter()
                .filter(|root| names_folder(&text, root))
                .map(|root| root.to_path_buf())
                .collect();
            if found.is_empty() && shared.is_empty() {
                self.committed_unnamed = true;
            } else {
                self.committed_in.extend(found.iter().cloned());
                self.committed_in.extend(shared);
            }
        }
        match writes {
            true => self.written.extend(found),
            false => self.named.extend(found),
        }
        for (at, (root, file)) in self.files.found(&text) {
            if !self.open.contains_key(*root) && is_file_of(&text, at, root) {
                self.open.insert(root.to_path_buf(), file.to_string());
            }
        }
    }
}

/// Whether `text` names `folder` as its own path, not as the start of another (`shop` vs `shop-door`).
fn names_folder(text: &str, folder: &Path) -> bool {
    let Some(needle) = folder.to_str().filter(|needle| !needle.is_empty()) else {
        return false;
    };
    let part_of_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    text.match_indices(needle).any(|(at, _)| {
        let before_ok = !text[..at].ends_with(|c: char| part_of_name(c) || matches!(c, '/' | '\\'));
        let after = &text[at + needle.len()..];
        let after_ok = !after.starts_with(part_of_name);
        before_ok && after_ok
    })
}

/// What a line of a history is.
enum Said {
    /// Its own words and commands; one by one when a line holds several, else the whole line.
    ByIt(Vec<String>),
    /// The words of whoever gave it its task.
    ToIt,
    /// What a command answered, and what the agent's program notes for itself. Claude Code writes
    /// the folder's git status and all its rules into every conversation.
    Nothing,
}

/// CDXC:Coordinators 2026-12-30 WHY:
/// A line of an agent known here that is of no known kind is a note of its program: new kinds of
/// those come with almost every version, and one with the git status in it would keep every worker
/// where it is. For an agent that isn't known here, any line counts.
fn said(agent: Agent, line: &str) -> Said {
    let by_it = || Said::ByIt(Vec::new());
    let Ok(row) = serde_json::from_str::<Value>(line) else {
        return by_it();
    };
    let is = |value: &Value, kind: &str| value.as_str() == Some(kind);
    let (kind, item) = (&row["type"], &row["payload"]);
    match agent {
        // Scan only the message content so the JSONL header's `"cwd"` never counts as a folder
        // named in a commit command.
        Agent::Claude if is(kind, "assistant") => match row.pointer("/message/content") {
            Some(content) => Said::ByIt(vec![content.to_string()]),
            None => by_it(),
        },
        Agent::Claude if is(kind, "user") => {
            let blocks = row["message"]["content"].as_array();
            let mut blocks = blocks.into_iter().flatten();
            match blocks.any(|block| is(&block["type"], "tool_result")) {
                true => Said::Nothing,
                false => Said::ToIt,
            }
        }
        // Sent while it worked.
        Agent::Claude if is(&row["attachment"]["type"], "queued_command") => Said::ToIt,
        Agent::Codex if is(kind, "response_item") => match item["type"].as_str() {
            Some("message") if is(&item["role"], "assistant") => by_it(),
            Some("message") if is(&item["role"], "user") => Said::ToIt,
            Some(call) if call.ends_with("_call") => by_it(),
            _ => Said::Nothing,
        },
        Agent::Antigravity if is(kind, "USER_INPUT") => Said::ToIt,
        Agent::Antigravity if is(kind, "PLANNER_RESPONSE") => {
            let calls = row["tool_calls"].as_array().into_iter().flatten();
            let mut parts: Vec<String> = calls.map(Value::to_string).collect();
            parts.push(row["content"].to_string());
            Said::ByIt(parts)
        }
        Agent::Other => {
            let answers = ["\"tool-result\"", "\"tool_result\"", "_call_output\""];
            let asks = ["\"type\":\"user\"", "\"role\":\"user\""];
            let has = |marks: &[&str]| marks.iter().any(|mark| line.contains(mark));
            match (has(&answers), has(&asks)) {
                (true, _) => Said::Nothing,
                (_, true) => Said::ToIt,
                _ => by_it(),
            }
        }
        _ if kind.is_string() => Said::Nothing,
        _ => by_it(),
    }
}

/// Whether the bare name at `at` can be a file of `root`: it is the whole name of a file, and not
/// one with a whole path somewhere else.
fn is_file_of(text: &str, at: std::ops::Range<usize>, root: &Path) -> bool {
    let goes_on = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    if text[..at.start].ends_with(|c: char| goes_on(c) || c == '.')
        || text[at.end..].starts_with(goes_on)
    {
        return false;
    }
    let ends = |c: char| c.is_whitespace() || "\"'`=(),;<>|&".contains(c);
    let start = text[..at.start].rfind(ends).map_or(0, |found| {
        found + text[found..].chars().next().map_or(1, char::len_utf8)
    });
    let path = Path::new(&text[start..at.end]);
    if !path.is_absolute() {
        return true;
    }
    let folder = path.parent().unwrap_or(path);
    match git_root(folder) {
        Ok(its) => its.as_deref() == Some(root),
        // Gone, with everything in it.
        Err(_) => folder.starts_with(root),
    }
}

/// Whether `text` holds a git command with one of `verbs`: `git -C /x/shop commit` too.
fn git_does(text: &str, verbs: &[&str]) -> bool {
    let ends = |c: char| c.is_whitespace() || ";&|()[]{}\"'`,".contains(c);
    let mut words = text.split(ends).filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        if word != "git" && !word.ends_with("/git") && !word.ends_with("git.exe") {
            continue;
        }
        while let Some(word) = words.next() {
            if matches!(word, "-C" | "-c" | "--git-dir" | "--work-tree") {
                words.next();
            } else if word.starts_with('-') || word.contains(['/', '\\', '=', '$', '.']) {
                // Another option, or the rest of a path with a space.
                continue;
            } else if verbs.contains(&word) {
                return true;
            } else {
                break;
            }
        }
    }
    false
}

/// Whether a command in `text` copies or writes to a file that `is_its` knows, or to one by its name
/// alone after going into a folder: `cp a /x/shop/b`, `cd /x/shop && echo hi > a`.
fn shell_writes(text: &str, is_its: impl Fn(&str) -> bool) -> bool {
    let goes_in = text.contains("cd ");
    let ends = |c: char| c.is_whitespace() || ";&|\"')".contains(c);
    let is_target = |file: &str| match file.chars().next() {
        Some('/' | '~' | '$') => is_its(file),
        Some(c) if c.is_alphanumeric() || matches!(c, '.' | '_') => goes_in || is_its(file),
        _ => false,
    };
    let into = text.match_indices('>').any(|(at, _)| {
        // `->`, `=>`, `<br>` and `2>` write nothing of its own. `echo hi>a` does.
        let before = &text[..at];
        let word = before.rsplit(ends).next().unwrap_or_default();
        let is_number = !word.is_empty() && word.chars().all(|c| c.is_ascii_digit());
        if is_number || word.contains('<') || before.ends_with(['-', '=', '/', '>', '&']) {
            return false;
        }
        let rest = text[at + 1..].trim_start_matches('>');
        let rest = rest.trim_start_matches([' ', '"', '\'']);
        is_target(rest.split(ends).next().unwrap_or_default())
    });
    let commands = text.split([';', '&', '|', '\n', '(', ')', '"']);
    into || commands.map(str::split_whitespace).any(|mut words| {
        words.any(|word| matches!(word, "cp" | "rsync" | "install"))
            && words
                .last()
                .is_some_and(|last| is_target(last.trim_matches(['\'', '"'])))
    })
}

#[cfg(test)]
#[path = "own_work_tests.rs"]
mod tests;
