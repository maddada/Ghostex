//! The Library's one thread: it takes in new files as they are shown, and when there are none, a
//! bit of what was made before the folder. One file at a time, so a hundred agents finishing at
//! once wait in line here and not on the disk.
//!
//! CDXC:Library 2026-12-30 DECISION:
//! User (Q3779 to Q3783): "i really want everything agents do in ghostex here as much as possible to avoid losing files", with test pictures and pasted pictures too "in a folder of their own"; "bring in what agents showed" from before, "old links keep working"; a Library in the app, which Media Gen becomes part of. Promised with it: code and documents of a project stay in the project, nothing is overwritten, Ghostex never deletes from the folder by itself, lock links and sign-ins never go there, each computer has its own folder.

use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

use super::chats::{self, NewRows};
use super::index::{self, Index};
use super::keep::Keeper;
use super::old_files::{OldFiles, Progress};
use super::{folders, media, pages, place};
use crate::domain::DomainRepository;
use crate::server::AppState;

/// Jobs waiting for the thread. More are dropped, and the slow run finds what they named
/// (old_files.rs).
const JOBS_WAITING: usize = 64;
/// How long a page stays as published before its file is made.
const PAGE_SETTLES: Duration = Duration::from_secs(5 * 60);
/// How long after the start the files from before the folder begin.
/// The server has the most to do in its first minutes.
const OLD_FILES_WAIT: Duration = Duration::from_secs(5 * 60);
/// How often a file that waits for room tries again.
const WAITING_EVERY: Duration = Duration::from_secs(10 * 60);
/// The least time between two looks at the folder, and between two news to the apps.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const TELL_EVERY: Duration = Duration::from_secs(1);
const REST_AFTER_TROUBLE: Duration = Duration::from_secs(60);
/// How long the list of projects is good for.
const PROJECTS_KNOWN_FOR: Duration = Duration::from_secs(5 * 60);

pub(super) enum Job {
    Rows(NewRows),
    Page(String),
    Media(String),
    MediaDeleted(String),
    /// A file one of the apps saved (Ghostex Capture).
    Saved {
        path: PathBuf,
        source: &'static str,
    },
    /// Someone opened the list: see what else happened in the folder.
    Look,
}

static JOBS: OnceLock<SyncSender<Job>> = OnceLock::new();

/// Hands a job to the thread. Never waits; nothing happens before [`start`].
pub(super) fn send(job: Job) {
    if let Some(jobs) = JOBS.get() {
        if let Err(TrySendError::Full(Job::Page(_) | Job::Media(_))) = jobs.try_send(job) {
            super::old_files::note_missed();
        }
    }
}

/// How far the files from before the folder are.
pub(super) fn progress() -> Progress {
    PROGRESS
        .lock()
        .map(|progress| *progress)
        .unwrap_or_default()
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress {
    done: false,
    left: 0,
});

/// Starts the thread, once.
pub(crate) fn start(state: Arc<AppState>) {
    let (sender, receiver) = sync_channel(JOBS_WAITING);
    if JOBS.set(sender).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("gx-library".to_string())
        .spawn(move || Worker::new(state).run(&receiver));
}

/// A time a try in a sealed test server may shorten.
fn waits(usual: Duration) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(seconds) = std::env::var("GHOSTEX_LIBRARY_TEST_WAIT_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
    {
        return usual.min(Duration::from_secs(seconds));
    }
    usual
}

struct Worker {
    state: Arc<AppState>,
    /// Pages that still settle.
    pages: Vec<(Instant, String)>,
    old: OldFiles,
    projects: Option<(Instant, Vec<PathBuf>)>,
    /// What Media Gen made before is in the list since this start.
    media_listed: bool,
    looked: Option<Instant>,
    look_wanted: bool,
    retry_at: Instant,
    told: (Instant, u64, Progress),
}

impl Worker {
    fn new(state: Arc<AppState>) -> Self {
        let now = Instant::now();
        Self {
            state,
            pages: Vec::new(),
            old: OldFiles::new(now + waits(OLD_FILES_WAIT)),
            projects: None,
            media_listed: false,
            looked: None,
            look_wanted: false,
            retry_at: now + waits(WAITING_EVERY),
            told: (now, index::changes(), Progress::default()),
        }
    }

    fn run(mut self, jobs: &Receiver<Job>) {
        loop {
            let job = match jobs.recv_timeout(self.wait()) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // One file nobody can read must not end the Library until the next start.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.work(job)));
            if done.is_err() {
                self.old.skip();
            }
            self.tell();
        }
    }

    /// Until something is due.
    fn wait(&self) -> Duration {
        let mut due = self.retry_at.min(self.old.next_at());
        for (at, _) in &self.pages {
            due = due.min(*at);
        }
        if self.look_wanted {
            due = due.min(self.looked.map_or_else(Instant::now, |at| at + LOOK_EVERY));
        }
        if self.told.1 != index::changes() || self.told.2 != progress() {
            due = due.min(self.told.0 + TELL_EVERY);
        }
        due.saturating_duration_since(Instant::now())
    }

    /// Nothing can be done now (the database or the disk doesn't answer): later, not at once.
    fn rest(&mut self, pages: Vec<(Instant, String)>) {
        let later = Instant::now() + REST_AFTER_TROUBLE;
        self.pages
            .extend(pages.into_iter().map(|(_, id)| (later, id)));
        self.old.pause(REST_AFTER_TROUBLE);
        self.retry_at = self.retry_at.max(later);
        self.looked = Some(Instant::now());
    }

    fn work(&mut self, job: Option<Job>) {
        match job {
            Some(Job::Page(id)) => {
                self.pages.push((Instant::now() + waits(PAGE_SETTLES), id));
                return;
            }
            Some(Job::Look) => {
                self.look_wanted = true;
                return;
            }
            _ => {}
        }
        let now = Instant::now();
        let (due, settling): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pages)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.pages = settling;
        let look = self.look_wanted
            && self
                .looked
                .is_none_or(|at| now.duration_since(at) >= LOOK_EVERY);
        let retry = self.retry_at <= now;
        let old = job.is_none() && self.old.next_at() <= now;
        if job.is_none() && due.is_empty() && !look && !retry && !old {
            return;
        }

        let paths = self.state.paths.clone();
        let Ok(db) = crate::storage::open_gxserver_database(&paths) else {
            return self.rest(due);
        };
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let Some(index) = Index::open(&paths, true) else {
            return self.rest(due);
        };
        if !matches!(&self.projects, Some((at, _)) if at.elapsed() < PROJECTS_KNOWN_FOR) {
            if let Some(folders) = project_folders(&paths, &repository, &index) {
                self.projects = Some((now, folders));
            }
        }
        let Some((_, projects)) = &self.projects else {
            // Without them nobody knows which files are a project's.
            return self.rest(due);
        };
        place::check_projects(&paths, projects);
        let root = place::root(&paths);
        let keeper = Keeper {
            paths: &paths,
            index: &index,
            root: &root,
            projects,
            old: false,
        };
        let since_ms = since(&index);
        if !self.media_listed {
            media::list_all(keeper, &repository);
            self.media_listed = true;
        }
        match job {
            Some(Job::Rows(rows)) => {
                let session = repository
                    .get_session(&rows.project_id, &rows.session_id)
                    .ok()
                    .flatten();
                let chat = session.as_ref().and_then(|session| {
                    let agent = chats::transcript_of(session)?.agent;
                    Some((chats::chat_of(&paths, &repository, session)?, agent))
                });
                if let Some((chat, agent)) = chat {
                    let known = index.read_to(&rows.transcript).unwrap_or(0);
                    let transcript = chats::Transcript {
                        agent,
                        path: rows.transcript.clone(),
                    };
                    // Left as unread, so the slow run comes to it.
                    if !chats::waits_for_the_slow_run(keeper, &transcript) {
                        chats::take_in(keeper, chat, &transcript, rows.rows, since_ms);
                        if rows.all_read && rows.from <= known && rows.to >= known {
                            let _ = index.set_read_to(&rows.transcript, rows.to);
                        }
                    }
                }
            }
            Some(Job::Media(id)) => {
                media::keep(keeper, &repository, &id);
            }
            Some(Job::MediaDeleted(id)) => super::actions::media_deleted(keeper, &id),
            Some(Job::Saved { path, source }) => {
                keeper.keep_saved(&path, source);
            }
            Some(Job::Page(_) | Job::Look) | None => {}
        }
        for (_, id) in due {
            pages::keep(keeper, &repository, &id);
        }
        if look {
            self.look_wanted = false;
            folders::look(keeper);
            self.looked = Some(Instant::now());
        }
        if retry {
            self.retry_at = Instant::now() + waits(WAITING_EVERY);
            for item in index.waiting(200).unwrap_or_default() {
                let old = item.created_ms < since_ms;
                if !(Keeper { old, ..keeper }).try_again(&item) {
                    break;
                }
            }
        }
        if old {
            self.old.step(
                Keeper {
                    old: true,
                    ..keeper
                },
                &repository,
                since_ms,
            );
            if let Ok(mut progress) = PROGRESS.lock() {
                *progress = self.old.progress();
            }
        }
    }

    /// Tells the apps that the list changed, at most once a second.
    fn tell(&mut self) {
        let (changes, progress) = (index::changes(), progress());
        if (self.told.1, self.told.2) == (changes, progress) || self.told.0.elapsed() < TELL_EVERY {
            return;
        }
        self.told = (Instant::now(), changes, progress);
        self.state
            .event_hub
            .broadcast(json!({ "type": "libraryChanged" }));
    }
}

/// When this computer got the folder. Of what was shown before, only answers' files come in.
fn since(index: &Index) -> i64 {
    if let Some(since) = index.state("since").and_then(|since| since.parse().ok()) {
        return since;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let _ = index.set_state("since", &now.to_string());
    now
}

/// The real folder of every project, and each project's name for the list. `None` when they can't
/// be read now.
fn project_folders(
    paths: &crate::paths::GxserverPaths,
    repository: &DomainRepository<'_>,
    index: &Index,
) -> Option<Vec<PathBuf>> {
    let home = place::real_place(&paths.home_dir);
    let projects = repository.list_projects_without_session_history().ok()?;
    let text = |project: &serde_json::Value, key: &str| {
        project
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let name_of = |id: &str| {
        projects
            .iter()
            .find(|project| project["projectId"] == id)
            .and_then(|project| text(project, "name"))
    };
    let mut folders = Vec::new();
    for project in &projects {
        if crate::no_project::is_no_project_project(project) {
            continue;
        }
        if let Some(id) = text(project, "projectId") {
            let parent = project
                .pointer("/worktree/parentProjectId")
                .and_then(serde_json::Value::as_str)
                .and_then(name_of);
            if let Some(name) = parent.or_else(|| text(project, "name")) {
                let _ = index.name_project(&id, &place::project_folder_name(Some(&name)));
            }
        }
        folders.extend(place::project_folder(project, &home));
    }
    Some(folders)
}
