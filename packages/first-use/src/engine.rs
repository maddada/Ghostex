//! Fetching a part, retrying it, and saying how far it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::install::{self, InstalledPart, Working};
use crate::{find, DownloadFailureReason, Part, SealedPart};

/// How long a failed download waits before it is tried again, by how many tries in a row failed;
/// the same waits as the browser component's (apps/desktop/src/app/web_runtime_install.rs). A
/// computer that is offline keeps trying at the last one; any other failure stops there until Try
/// again or the next start.
pub const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(2 * 60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
];

/// Why a part isn't here: the kind (its sentence is what people read) and the raw error for logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub reason: DownloadFailureReason,
    pub detail: String,
}

impl Failure {
    pub fn new(reason: DownloadFailureReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is running: the part is here, or nobody has asked for it.
    Idle,
    Downloading {
        done_bytes: u64,
        total_bytes: u64,
    },
    Installing,
    /// The last try failed. `retries` says whether it is tried again without being asked.
    Failed {
        failure: Failure,
        retries: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// What can be used now, an older version included.
    pub installed: Option<InstalledPart>,
    /// Whether this build knows where to get the part.
    pub offered: bool,
    pub size_bytes: Option<u64>,
    pub phase: Phase,
}

impl Status {
    /// How much has arrived, in whole percent, while it downloads.
    pub fn percent(&self) -> Option<u8> {
        match self.phase {
            Phase::Downloading {
                done_bytes,
                total_bytes,
            } => Some(percent(done_bytes, total_bytes)),
            _ => None,
        }
    }
}

fn percent(done: u64, total: u64) -> u8 {
    done.saturating_mul(100)
        .checked_div(total)
        .unwrap_or(0)
        .min(100) as u8
}

/// Why [`Parts::wait`] has no part to give.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotReady {
    /// This build sealed none, or there is none for this computer.
    NotOffered,
    /// It goes on downloading; the caller's patience ended first.
    StillDownloading,
    Failed(Failure),
}

/// The program that uses the parts.
pub trait Host: Send + Sync + 'static {
    /// The component store.
    fn store_root(&self) -> Option<PathBuf>;
    /// The app's sealed `on-demand-resources.json`, when this build has one.
    fn manifest(&self) -> Option<PathBuf>;
    /// Downloads `part.url` to `to`, saying how many bytes are there. It checks nothing: the size,
    /// SHA-256 and signature are checked here.
    fn fetch(&self, part: &SealedPart, to: &Path, progress: &dyn Fn(u64)) -> Result<(), Failure>;
    /// The part's status changed (at most once per percent). Called from the download's thread.
    fn changed(&self, _part: &'static Part) {}
    /// One line for the program's log.
    fn log(&self, part: &'static Part, line: &str);
}

struct Job {
    phase: Phase,
    running: bool,
    /// Try again was pressed while the job waits for its next try.
    again: bool,
    /// Tries that have failed, so a waiter can tell a new failure from the one it found.
    failures: u64,
}

/// The parts one program uses.
pub struct Parts<H: Host> {
    host: H,
    jobs: Mutex<HashMap<&'static str, Job>>,
    woken: Condvar,
    sealed: Mutex<HashMap<&'static str, Option<SealedPart>>>,
    /// The folders whose contents this run has looked at, and whether they were whole.
    compared: Mutex<HashMap<PathBuf, bool>>,
}

impl<H: Host> Parts<H> {
    pub fn new(host: H) -> Arc<Self> {
        Arc::new(Self {
            host,
            jobs: Mutex::new(HashMap::new()),
            woken: Condvar::new(),
            sealed: Mutex::new(HashMap::new()),
            compared: Mutex::new(HashMap::new()),
        })
    }

    fn jobs(&self) -> MutexGuard<'_, HashMap<&'static str, Job>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What this build sealed for `part`, read once: the files under a running program can already
    /// be the next version's.
    fn sealed(&self, part: &'static Part) -> Option<SealedPart> {
        self.sealed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(part.name.as_str())
            .or_insert_with(|| {
                part.holds()?;
                SealedPart::read(&self.host.manifest()?, part)
            })
            .clone()
    }

    fn compared(&self) -> MutexGuard<'_, HashMap<PathBuf, bool>> {
        self.compared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The part to use now, an older version included. Never starts a download, and sees only
    /// damage that changed a file's size: something about to load the part asks [`Parts::checked`].
    pub fn installed(&self, name: &str) -> Option<InstalledPart> {
        self.installed_at(&self.host.store_root()?, find(name))
    }

    fn installed_at(&self, root: &Path, part: &'static Part) -> Option<InstalledPart> {
        install::installed(root, part, self.sealed(part).as_ref(), &|folder| {
            self.compared().get(folder) != Some(&false)
        })
    }

    /// The part to load or run now, once its contents were compared with what was installed (the
    /// first time in this run; some milliseconds). A damaged one is not given out again and the
    /// sealed version is downloaded in its place.
    pub fn checked(self: &Arc<Self>, name: &str) -> Option<InstalledPart> {
        let part = find(name);
        let (whole, damaged) = self.whole_at(&self.host.store_root()?, part);
        if damaged {
            self.start(part, false);
        }
        whole
    }

    /// The newest part whose contents are whole, and whether a damaged one was found on the way.
    fn whole_at(&self, root: &Path, part: &'static Part) -> (Option<InstalledPart>, bool) {
        let mut damaged = false;
        while let Some(installed) = self.installed_at(root, part) {
            let known = self.compared().get(&installed.path).copied();
            let whole = known.unwrap_or_else(|| {
                let whole = install::intact(&installed.path);
                // A new copy that was put there meanwhile has had its say.
                *self
                    .compared()
                    .entry(installed.path.clone())
                    .or_insert(whole)
            });
            if whole {
                return (Some(installed), damaged);
            }
            self.host.log(
                part,
                &format!("{} is damaged on the disk", installed.version),
            );
            damaged = true;
        }
        (None, damaged)
    }

    pub fn status(&self, name: &str) -> Status {
        let part = find(name);
        let sealed = self.sealed(part);
        Status {
            installed: self.installed(name),
            offered: sealed.is_some(),
            size_bytes: sealed.map(|sealed| sealed.size_bytes),
            phase: self
                .jobs()
                .get(part.name.as_str())
                .map_or(Phase::Idle, |job| job.phase.clone()),
        }
    }

    /// The part is needed: remembers that, and downloads the sealed version if it isn't here. A
    /// failed download keeps its own time; [`Parts::again`] is what tries at once.
    pub fn want(self: &Arc<Self>, name: &str) {
        self.start(find(name), false);
    }

    /// Someone pressed Try again, or came back to what the part is for.
    pub fn again(self: &Arc<Self>, name: &str) {
        self.start(find(name), true);
    }

    /// At the program's start: downloads the new version of every part in use, and those that were
    /// damaged, and removes old ones. `had_every_part` is true on a computer that ran Ghostex before
    /// the parts left the app: it had all of them, so it keeps all of them.
    pub fn keep(self: &Arc<Self>, names: &[&str], had_every_part: bool) {
        let Some(root) = self.host.store_root() else {
            return;
        };
        for name in names {
            let part = find(name);
            let Some(sealed) = self.sealed(part) else {
                continue;
            };
            if !install::is_known(&root, part) {
                let _ = if had_every_part {
                    install::mark_wanted(&root, part)
                } else {
                    install::mark_known(&root, part)
                };
            }
            let (installed, _) = self.whole_at(&root, part);
            let current = installed
                .as_ref()
                .is_some_and(|installed| installed.current);
            install::tidy(&root, part, current.then_some(sealed.version.as_str()));
            if !current && install::is_wanted(&root, part) {
                self.start(part, false);
            }
        }
    }

    /// The part, waiting up to `patience` for a download when it isn't here. Blocks: call it off
    /// the main thread. A new failure ends the wait at once; the download goes on trying.
    pub fn wait(
        self: &Arc<Self>,
        name: &str,
        patience: Duration,
    ) -> Result<InstalledPart, NotReady> {
        let part = find(name);
        let seen = self
            .jobs()
            .get(part.name.as_str())
            .map_or(0, |job| job.failures);
        self.again(name);
        let deadline = Instant::now() + patience;
        loop {
            if let Some(installed) = self.checked(name) {
                return Ok(installed);
            }
            let jobs = self.jobs();
            let Some(job) = jobs.get(part.name.as_str()) else {
                // It may have finished since the look above.
                drop(jobs);
                return self.checked(name).ok_or(NotReady::NotOffered);
            };
            if let Phase::Failed { failure, .. } = &job.phase {
                if job.failures > seen {
                    return Err(NotReady::Failed(failure.clone()));
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(NotReady::StillDownloading);
            }
            // Woken by every change; the short limit covers one that lands between the two locks.
            let _ = self
                .woken
                .wait_timeout(jobs, left.min(Duration::from_millis(500)));
        }
    }

    fn start(self: &Arc<Self>, part: &'static Part, now: bool) {
        let (Some(root), Some(sealed)) = (self.host.store_root(), self.sealed(part)) else {
            return;
        };
        if let Err(error) = install::mark_wanted(&root, part) {
            self.host
                .log(part, &format!("could not remember it is in use: {error}"));
        }
        if self
            .installed_at(&root, part)
            .is_some_and(|installed| installed.current)
        {
            return;
        }
        {
            let mut jobs = self.jobs();
            let job = jobs.entry(part.name.as_str()).or_insert(Job {
                phase: Phase::Idle,
                running: false,
                again: false,
                failures: 0,
            });
            if job.running {
                job.again |= now && matches!(job.phase, Phase::Failed { .. });
                self.woken.notify_all();
                return;
            }
            // A download that gave up stays that way until it is asked for again.
            if !now && matches!(job.phase, Phase::Failed { .. }) {
                return;
            }
            job.running = true;
            job.again = false;
            job.phase = Phase::Downloading {
                done_bytes: 0,
                total_bytes: sealed.size_bytes,
            };
        }
        self.host.changed(part);
        let parts = self.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("first-use {}", part.name))
            .spawn(move || parts.run(part, &root, &sealed));
        if let Err(error) = spawned {
            self.fail(
                part,
                Failure::new(DownloadFailureReason::Other, error.to_string()),
                false,
            );
        }
    }

    fn run(self: Arc<Self>, part: &'static Part, root: &Path, sealed: &SealedPart) {
        let mut failed = 0_usize;
        loop {
            self.host.log(
                part,
                &format!(
                    "downloading {} ({} bytes)",
                    sealed.version, sealed.size_bytes
                ),
            );
            match self.fetch_and_place(part, root, sealed) {
                Ok(()) => {
                    self.host.log(part, &format!("{} is ready", sealed.version));
                    let mut jobs = self.jobs();
                    jobs.remove(part.name.as_str());
                    drop(jobs);
                    self.woken.notify_all();
                    self.host.changed(part);
                    return;
                }
                Err(failure) => {
                    let delay = RETRY_DELAYS[failed.min(RETRY_DELAYS.len() - 1)];
                    let retries = failed < RETRY_DELAYS.len()
                        || failure.reason == DownloadFailureReason::Offline;
                    failed += 1;
                    self.host.log(
                        part,
                        &format!(
                            "try {failed} failed ({}): {}{}",
                            failure.reason.code(),
                            failure.detail,
                            if retries {
                                format!("; trying again in {}s", delay.as_secs())
                            } else {
                                String::new()
                            }
                        ),
                    );
                    self.fail(part, failure, retries);
                    if !retries || !self.rest(part, delay) {
                        return;
                    }
                }
            }
        }
    }

    /// Records a failed try and wakes whoever waits for it.
    fn fail(&self, part: &'static Part, failure: Failure, retries: bool) {
        if let Some(job) = self.jobs().get_mut(part.name.as_str()) {
            job.phase = Phase::Failed { failure, retries };
            job.running = retries;
            job.failures += 1;
        }
        self.woken.notify_all();
        self.host.changed(part);
    }

    /// Waits `delay`, or until Try again, then marks the next try as running.
    fn rest(&self, part: &'static Part, delay: Duration) -> bool {
        let key = part.name.as_str();
        let (mut jobs, _) = self
            .woken
            .wait_timeout_while(self.jobs(), delay, |jobs| {
                jobs.get(key).is_some_and(|job| !job.again)
            })
            .unwrap_or_else(PoisonError::into_inner);
        let Some(job) = jobs.get_mut(key) else {
            return false;
        };
        job.again = false;
        job.phase = Phase::Downloading {
            done_bytes: 0,
            total_bytes: self.sealed(part).map_or(0, |sealed| sealed.size_bytes),
        };
        drop(jobs);
        self.host.changed(part);
        true
    }

    fn fetch_and_place(
        &self,
        part: &'static Part,
        root: &Path,
        sealed: &SealedPart,
    ) -> Result<(), Failure> {
        // The signature covers the sealed name, version, size and SHA-256, so nothing is fetched
        // for an entry Ghostex did not sign.
        sealed.check_signature().map_err(|refused| {
            Failure::new(
                DownloadFailureReason::Checksum,
                format!("Ghostex's signature: {refused:?}"),
            )
        })?;
        let working = Working::new(root, part)?;
        let shown = std::cell::Cell::new(0_u8);
        self.host.fetch(sealed, &working.archive, &|done_bytes| {
            let done_bytes = done_bytes.min(sealed.size_bytes);
            let now = percent(done_bytes, sealed.size_bytes);
            if shown.replace(now) != now {
                self.set_phase(
                    part,
                    Phase::Downloading {
                        done_bytes,
                        total_bytes: sealed.size_bytes,
                    },
                );
            }
        })?;
        self.set_phase(part, Phase::Installing);
        install::check_archive(&working.archive, sealed)?;
        let placed = install::place(root, part, sealed, &working)?;
        self.compared().insert(placed.path, true);
        Ok(())
    }

    fn set_phase(&self, part: &'static Part, phase: Phase) {
        if let Some(job) = self.jobs().get_mut(part.name.as_str()) {
            job.phase = phase;
        }
        self.woken.notify_all();
        self.host.changed(part);
    }
}
