//! What Live pages and their recordings take on disk, per project, and deleting the ones a project
//! no longer needs (`storage_extension/space.rs`, the Storage page's "Live pages and recordings").
//!
//! CDXC:Storage 2026-12-26 DECISION:
//! User picked "Space used by Live pages, per project" (#2588, Q3076): the group shows sizes per project with a look before deleting, and never takes a page that waits for an answer or is starred. The clean-ups that already run (90 days, 7 days once retired; store.rs) stay as they are, and no automatic Storage clean-up deletes pages.
//! WHY: a page also stays while it holds words the reader did not send, its answers or a change request are on their way, or a share link still shows it: each of those would be lost or break without a word. Whatever can't be read is kept.
//! WHY: a recording is deleted only when it is Ghostex's own copy (`visual-page-videos/clips/`) and no page or share link that stays plays it; the reader's original file is never touched.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::store::{is_page_id, read_record_uncached, visual_pages_dir};
use super::videos::files;
use crate::server::AppState;
use crate::storage_cleanup::Tally;

/// A recording linked this recently may belong to a page that is being published right now.
const CLIP_SETTLES_AFTER: Duration = Duration::from_secs(10 * 60);

/// Why a page stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// It waits for the reader: an answer, a look, or words not sent yet.
    Waiting,
    /// Its answers or a change request are on their way to the agent.
    Sending,
    Starred,
    Shared,
    /// Its record can't be read.
    Unreadable,
}

/// Pages that go, or stay, together.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageGroup {
    pub(crate) pages: usize,
    /// Whether recordings are among the bytes.
    pub(crate) recordings: bool,
    pub(crate) bytes: u64,
    /// When the newest of the pages was published.
    pub(crate) newest_ms: i64,
}

/// One project's pages.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProjectPages {
    /// Empty for pages whose chat belongs to no project here.
    pub(crate) project_id: String,
    pub(crate) removable: PageGroup,
    pub(crate) kept: PageGroup,
    pub(crate) kept_waiting: usize,
    pub(crate) kept_sending: usize,
    pub(crate) kept_starred: usize,
    pub(crate) kept_shared: usize,
    pub(crate) kept_unreadable: usize,
}

struct Page {
    id: String,
    project_id: String,
    bytes: u64,
    published_ms: i64,
    /// The recordings it plays.
    clips: Vec<String>,
    keep: Option<Keep>,
}

struct Clip {
    record: PathBuf,
    file: PathBuf,
    bytes: u64,
}

impl Clip {
    /// Whether no page that is being published now can be about to play it: publishing touches the
    /// record, so it is read again here.
    fn settled(&self, now: SystemTime) -> bool {
        std::fs::metadata(&self.record)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|linked_at| now.duration_since(linked_at).ok())
            .is_some_and(|age| age > CLIP_SETTLES_AFTER)
    }
}

struct Survey {
    pages: Vec<Page>,
    /// By token.
    clips: HashMap<String, Clip>,
    /// Recordings share links play.
    shared_clips: HashSet<String>,
}

fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The recordings `page` mentions anywhere, by token.
fn clip_tokens(page: &[u8]) -> Vec<String> {
    static LINK: OnceLock<regex::bytes::Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| {
        regex::bytes::Regex::new(r"visual/video/([0-9a-f]{32})").expect("a valid pattern")
    });
    let mut tokens: Vec<String> = link
        .captures_iter(page)
        .map(|found| String::from_utf8_lossy(&found[1]).into_owned())
        .collect();
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

type SeenTokens = HashMap<PathBuf, (u64, Option<SystemTime>, Vec<String>)>;

/// [`clip_tokens`] of a stored page, read again only when its file changed: pages are up to 8 MB.
/// `None` when it can't be read.
fn page_clips(path: &Path, metadata: &std::fs::Metadata) -> Option<Vec<String>> {
    static SEEN: OnceLock<Mutex<SeenTokens>> = OnceLock::new();
    let seen = SEEN.get_or_init(Mutex::default);
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if let Some((known_len, known_modified, tokens)) = seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
    {
        if *known_len == len && *known_modified == modified {
            return Some(tokens.clone());
        }
    }
    let tokens = clip_tokens(&std::fs::read(path).ok()?);
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    seen.insert(path.to_path_buf(), (len, modified, tokens.clone()));
    Some(tokens)
}

/// Ghostex's own copies of recordings.
fn own_clips() -> HashMap<String, Clip> {
    let dir = files::records_dir();
    let copies = dir.join("clips");
    let mut clips = HashMap::new();
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let token = entry.file_name().to_string_lossy().into_owned();
        if !is_page_id(&token) {
            continue;
        }
        let record = entry.path();
        let Ok(file) = std::fs::read_to_string(&record).map(PathBuf::from) else {
            continue;
        };
        if file.parent() != Some(copies.as_path()) {
            continue;
        }
        let Ok(of_file) = file.symlink_metadata() else {
            continue;
        };
        if of_file.is_file() {
            let bytes = of_file.len();
            clips.insert(
                token,
                Clip {
                    record,
                    file,
                    bytes,
                },
            );
        }
    }
    clips
}

/// What the pages' readers did with them, over every chat.
struct Marks {
    starred: HashSet<String>,
    /// The files starred pages came from: a star follows the newer versions of its file.
    starred_files: HashSet<String>,
    dismissed: HashSet<String>,
    shared: HashSet<String>,
}

fn keep_reason(root: &Path, id: &str, record: &Value, marks: &Marks) -> Option<Keep> {
    let file = record["sourcePath"].as_str().unwrap_or_default();
    if marks.starred.contains(id) || (!file.is_empty() && marks.starred_files.contains(file)) {
        return Some(Keep::Starred);
    }
    if marks.shared.contains(id) {
        return Some(Keep::Shared);
    }
    if super::delivery::is_sending(record) || record["changeRequest"].is_object() {
        return Some(Keep::Sending);
    }
    if marks.dismissed.contains(id) {
        return None;
    }
    if super::draft_carry::record_has_unsent_edits(root, id, record) {
        return Some(Keep::Waiting);
    }
    if super::questions::answered_in(record) {
        // A card opened again to change what was sent.
        return super::cards::has_unsent_change(record).then_some(Keep::Waiting);
    }
    if !record["retiredAt"].is_null() {
        return None;
    }
    if record["awaitsSeen"] == true {
        return Some(Keep::Waiting);
    }
    match super::questions::stored_page_asks(root, id) {
        Some(false) => None,
        Some(true) => Some(Keep::Waiting),
        None => Some(Keep::Unreadable),
    }
}

/// Every stored page and whether it may go. `None` when the chats can't be read: then nothing is
/// known about stars, so nothing may go. Blocking.
fn survey(state: &AppState) -> Option<Survey> {
    let root = &state.paths.root_dir;
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let (starred, dismissed) =
        crate::session_chat_open_questions::starred_and_removed_pages(&db).ok()?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let projects: HashSet<String> = (repository.list_projects_without_session_history().ok()?)
        .iter()
        .filter_map(|project| project["projectId"].as_str().map(str::to_string))
        .collect();
    let links = crate::sharing::shared_pages(root).ok()?;

    let mut sizes: HashMap<String, u64> = HashMap::new();
    let mut stored: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
    for entry in std::fs::read_dir(visual_pages_dir(root))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((id, rest)) = name.split_once('.').filter(|(id, _)| is_page_id(id)) else {
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        *sizes.entry(id.to_string()).or_default() += metadata.len();
        if rest == "html" {
            stored.push((id.to_string(), entry.path(), metadata));
        }
    }
    let records: HashMap<String, std::sync::Arc<Value>> = stored
        .iter()
        .filter_map(|(id, _, _)| Some((id.clone(), read_record_uncached(root, id)?)))
        .collect();
    let marks = Marks {
        starred_files: starred
            .iter()
            .filter_map(|id| records.get(id)?["sourcePath"].as_str())
            .filter(|file| !file.is_empty())
            .map(str::to_string)
            .collect(),
        starred,
        dismissed,
        shared: links.iter().map(|link| link.page_id.clone()).collect(),
    };
    let pages = stored
        .into_iter()
        .map(|(id, path, metadata)| {
            let record = records.get(&id);
            let clips = page_clips(&path, &metadata);
            let keep = match record {
                Some(record) if clips.is_some() => keep_reason(root, &id, record, &marks),
                _ => Some(Keep::Unreadable),
            };
            let chat = record.and_then(|record| record["sessionRef"].as_str());
            let project =
                chat.and_then(|chat| crate::agent_hooks::probing::parse_global_session_ref(chat).0);
            Page {
                project_id: project
                    .filter(|project| projects.contains(project))
                    .unwrap_or_default(),
                bytes: sizes.get(&id).copied().unwrap_or(0),
                published_ms: metadata.modified().map(millis).unwrap_or(0),
                clips: clips.unwrap_or_default(),
                keep,
                id,
            }
        })
        .collect();
    Some(Survey {
        pages,
        clips: own_clips(),
        shared_clips: links
            .iter()
            .flat_map(|link| clip_tokens(link.file.as_slice()))
            .collect(),
    })
}

/// The pages of each project, by project id.
pub(crate) fn pages_by_project(state: &AppState) -> Vec<ProjectPages> {
    let Some(survey) = survey(state) else {
        return Vec::new();
    };
    let mut projects: BTreeMap<String, ProjectPages> = BTreeMap::new();
    // A recording several pages play counts once, with a page that keeps it if there is one.
    let mut counted: HashSet<&str> = HashSet::new();
    let now = SystemTime::now();
    let (kept, removable): (Vec<&Page>, Vec<&Page>) =
        survey.pages.iter().partition(|page| page.keep.is_some());
    for page in kept.into_iter().chain(removable) {
        let project = projects.entry(page.project_id.clone()).or_default();
        match page.keep {
            Some(Keep::Waiting) => project.kept_waiting += 1,
            Some(Keep::Sending) => project.kept_sending += 1,
            Some(Keep::Starred) => project.kept_starred += 1,
            Some(Keep::Shared) => project.kept_shared += 1,
            Some(Keep::Unreadable) => project.kept_unreadable += 1,
            None => {}
        }
        let group = match page.keep {
            Some(_) => &mut project.kept,
            None => &mut project.removable,
        };
        group.pages += 1;
        group.bytes += page.bytes;
        group.newest_ms = group.newest_ms.max(page.published_ms);
        for token in &page.clips {
            let Some(clip) = survey.clips.get(token) else {
                continue;
            };
            // A page that may go leaves these behind (`delete_project_pages`).
            let stays = survey.shared_clips.contains(token) || !clip.settled(now);
            if (page.keep.is_some() || !stays) && counted.insert(token) {
                group.recordings = true;
                group.bytes += clip.bytes;
            }
        }
    }
    projects
        .into_iter()
        .map(|(project_id, pages)| ProjectPages {
            project_id,
            ..pages
        })
        .collect()
}

/// Deletes the pages of `project_id` that may go now, looked up again, and the recordings only they
/// played. Blocking.
pub(crate) fn delete_project_pages(state: &AppState, project_id: &str) -> Result<Tally, String> {
    let root = &state.paths.root_dir;
    let Some(survey) = survey(state) else {
        return Err("Ghostex could not check which pages are still needed".to_string());
    };
    let (going, staying): (Vec<&Page>, Vec<&Page>) = survey
        .pages
        .iter()
        .partition(|page| page.project_id == project_id && page.keep.is_none());
    if going.is_empty() {
        return Err("every page left is still needed".to_string());
    }
    let ids: Vec<&str> = going.iter().map(|page| page.id.as_str()).collect();
    let (gone, mut tally) = super::store::delete_pages(root, &ids);
    let needed: HashSet<&str> = staying
        .into_iter()
        .chain(
            going
                .iter()
                .copied()
                .filter(|page| !gone.contains(&page.id)),
        )
        .flat_map(|page| page.clips.iter())
        .chain(&survey.shared_clips)
        .map(String::as_str)
        .collect();
    let now = SystemTime::now();
    let mut played: Vec<&String> = going.iter().flat_map(|page| &page.clips).collect();
    played.sort_unstable();
    played.dedup();
    for token in played {
        let Some(clip) = survey.clips.get(token) else {
            continue;
        };
        if needed.contains(token.as_str()) || !clip.settled(now) {
            continue;
        }
        if let Ok(metadata) = clip.file.symlink_metadata() {
            crate::storage_cleanup::remove_file(&clip.file, &metadata, &mut tally);
            let _ = std::fs::remove_file(&clip.record);
        }
    }
    Ok(tally)
}
