//! What an agent's own command says about itself (`claude --help`, `codex --version`), for the
//! launches that need to know.
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! These questions were asked in line, once per process, so a `claude --help` that never answered held every new chat (68 to 746 s on a Mac, 5 s each time after the time limit), and each Native chat's host asked again although the server had just asked. A question now runs on a thread of its own with a time limit. The launch waits a moment (`Question::wait`) for an answer nobody has, and not at all for a program that said nothing last time; it then starts without the optional flags. The answer is kept in a file, so the hosts and a restarted server read it instead of asking.
//! SEE-ALSO: server/src/managed_tools/probe_cache.rs (the same for the tools in Settings, whose callers may wait).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::managed_tools::probe_cache::backoff_pause;

/// `Question::wait` where an agent that starts without its optional flags does no harm.
pub(crate) const SHORT_WAIT: Duration = Duration::from_secs(1);
/// A program that has not answered by then is ended, with everything it started.
const LIMIT: Duration = Duration::from_secs(10);
/// The pause before a program that said nothing is asked again, doubling up to the longest.
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(10 * 60);
/// Most answers kept: every path a program was found at has its own.
const MOST_FILES: usize = 64;

/// One question Ghostex asks agents' programs.
#[derive(Clone, Copy)]
pub(crate) struct Question {
    /// The start of its files' names.
    pub id: &'static str,
    /// How long an answer stands. The next launch then asks again: a shim, however large, stays the
    /// same file when the program behind it is updated.
    pub stands: Duration,
    /// How long a launch waits for an answer nobody has yet, counted from when it was asked.
    pub wait: Duration,
    /// An older answer can stop the agent from starting (a feature that is gone), so a launch waits
    /// for the new one, and goes on without any when it doesn't come. Otherwise it goes on with the
    /// older one.
    pub can_mislead: bool,
}

/// The answer to `question` from `program`, which `run` asks within the time it is given. Waits
/// for it `Question::wait` at most, and not at all when the program said nothing last time. `None`
/// when nobody knows.
pub(crate) fn ask(
    question: Question,
    program: &Path,
    run: impl FnOnce(Duration) -> Option<String> + Send + 'static,
) -> Option<String> {
    ANSWERS.ask(question, program, run, false)
}

/// [`ask`] for a caller that holds nobody up: it waits until the program answered or was ended,
/// and gets no older answer.
pub(crate) fn ask_patiently(
    question: Question,
    program: &Path,
    run: impl FnOnce(Duration) -> Option<String> + Send + 'static,
) -> Option<String> {
    ANSWERS.ask(question, program, run, true)
}

/// Whether `program`, as its file is now, has answered `question` in this process or one before it.
pub(crate) fn is_answered(question: Question, program: &Path) -> bool {
    let slot = lock(&ANSWERS.slots)
        .get(&(question.id, program.to_path_buf()))
        .cloned();
    let (Some(slot), Some(stamp)) = (slot, Stamp::of(program)) else {
        return false;
    };
    let state = lock(&slot.state);
    let answer = state.known.answer.as_ref();
    answer.is_some_and(|answer| answer.of == stamp)
}

/// Asks a program that failed to answer `question` again at once, for a user who just repaired it.
pub(crate) fn forget_failures(question: Question) {
    ANSWERS.forget_failures(question);
}

static ANSWERS: LazyLock<Answers> = LazyLock::new(|| Answers {
    folder: (!cfg!(test)).then(|| {
        crate::paths::get_gxserver_paths(None)
            .root_dir
            .join("agent-answers")
    }),
    slots: Mutex::default(),
});

struct Answers {
    /// Where the answers are kept, for the next process.
    folder: Option<PathBuf>,
    slots: Mutex<HashMap<(&'static str, PathBuf), Arc<Slot>>>,
}

#[derive(Default)]
struct Slot {
    state: Mutex<State>,
    answered: Condvar,
}

#[derive(Default)]
struct State {
    known: Known,
    /// Since when it is being asked.
    asking: Option<Instant>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Known {
    program: String,
    answer: Option<Answer>,
    /// The asking that failed since `answer`.
    failed: Option<Failure>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Answer {
    of: Stamp,
    at: u64,
    text: String,
}

impl Answer {
    fn stands(&self, question: Question, now: u64) -> bool {
        age(self.at, now) < question.stands
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Failure {
    of: Stamp,
    at: u64,
    attempts: u32,
    /// How many seconds passed without an answer: none when it ended with an error at once.
    silent_for: u64,
}

impl Failure {
    /// Whether a launch would have waited for `question` in vain. One that failed sooner holds
    /// nobody up, so it is asked and waited for each time.
    fn outlasts(&self, question: Question) -> bool {
        self.silent_for >= question.wait.as_secs()
    }
}

impl Known {
    fn failed_again(&self, of: &Stamp, silent_for: u64) -> Failure {
        let before = self.failed.as_ref();
        let before = before.filter(|failed| failed.of == *of && failed.silent_for > 0);
        Failure {
            of: of.clone(),
            at: now(),
            attempts: before.map_or(1, |failed| failed.attempts.saturating_add(1)),
            silent_for,
        }
    }
}

/// Which state of the program's file an answer is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    modified: Option<u64>,
    len: u64,
}

impl Stamp {
    fn of(program: &Path) -> Option<Self> {
        let file = std::fs::metadata(program).ok()?;
        let since = |time: SystemTime| time.duration_since(SystemTime::UNIX_EPOCH).ok();
        Some(Self {
            modified: (file.modified().ok().and_then(since))
                .and_then(|time| u64::try_from(time.as_nanos()).ok()),
            len: file.len(),
        })
    }
}

/// What a launch does with what is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// Go on with it, or without.
    GoOn,
    /// Go on with it, or without, and ask for the next launch.
    AskBeside,
    /// Ask, and wait for the answer a moment.
    AskAndWait,
}

fn next(question: Question, known: &Known, stamp: &Stamp, now: u64) -> Next {
    let answer = known.answer.as_ref().filter(|answer| answer.of == *stamp);
    if answer.is_some_and(|answer| answer.stands(question, now)) {
        return Next::GoOn;
    }
    let failed = known.failed.as_ref();
    let silent = failed.filter(|failed| failed.of == *stamp && failed.outlasts(question));
    match silent {
        Some(silent) => {
            let pause = backoff_pause(silent.attempts, FIRST_PAUSE, LONGEST_PAUSE);
            if age(silent.at, now) < pause {
                Next::GoOn
            } else {
                Next::AskBeside
            }
        }
        None if answer.is_some() && !question.can_mislead => Next::AskBeside,
        None => Next::AskAndWait,
    }
}

fn age(at: u64, now: u64) -> Duration {
    Duration::from_secs(now.saturating_sub(at))
}

impl Answers {
    fn ask(
        &self,
        question: Question,
        program: &Path,
        run: impl FnOnce(Duration) -> Option<String> + Send + 'static,
        patiently: bool,
    ) -> Option<String> {
        let stamp = Stamp::of(program)?;
        let slot = lock(&self.slots)
            .entry((question.id, program.to_path_buf()))
            .or_default()
            .clone();
        let file = self.file(question, program);
        let now = now();
        let mut state = lock(&slot.state);
        let mut then = next(question, &state.known, &stamp, now);
        if then != Next::GoOn && state.asking.is_none() {
            // Another process may have asked since.
            if let Some(known) = file.as_deref().and_then(read) {
                state.known = known;
                then = next(question, &state.known, &stamp, now);
            }
        }
        if then == Next::AskAndWait && !patiently && self.is_silent(question, program, &stamp) {
            then = Next::AskBeside;
        }
        if then != Next::GoOn {
            if state.asking.is_none() {
                let asked = Asking {
                    slot: slot.clone(),
                    question,
                    program: program.to_path_buf(),
                    stamp: stamp.clone(),
                    file: file.clone(),
                    answer: None,
                };
                state.asking = Some(Instant::now());
                // Unlocked: a thread that can't start drops `asked` here, which locks it.
                drop(state);
                let _ = std::thread::Builder::new()
                    .name("agent-answer".to_string())
                    .spawn(move || {
                        let mut asked = asked;
                        asked.answer = run(LIMIT).filter(|answer| !answer.trim().is_empty());
                    });
                state = lock(&slot.state);
            }
            while let Some(since) = state.asking {
                let left = if patiently {
                    LIMIT
                } else if then == Next::AskAndWait {
                    question.wait.saturating_sub(since.elapsed())
                } else {
                    Duration::ZERO
                };
                if left.is_zero() {
                    break;
                }
                state = (slot.answered.wait_timeout(state, left))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            // The chat's own process asks the same next, and must not wait as well.
            if let (Next::AskAndWait, Some(_), Some(file)) = (then, state.asking, &file) {
                let mut known = state.known.clone();
                known.program = program.to_string_lossy().into_owned();
                known.failed = Some(known.failed_again(&stamp, question.wait.as_secs()));
                write(file, &known);
            }
        }
        let answer = state.known.answer.as_ref().filter(|answer| {
            let current = answer.of == stamp;
            if question.can_mislead {
                current && answer.stands(question, now)
            } else {
                current || !patiently
            }
        });
        answer.map(|answer| answer.text.clone())
    }

    fn forget_failures(&self, question: Question) {
        for ((id, _), slot) in lock(&self.slots).iter() {
            if *id == question.id {
                lock(&slot.state).known.failed = None;
            }
        }
        // Also those of a process before this one, which may not have asked yet.
        let its = format!("{}-", question.id);
        for file in self.files() {
            let is_its =
                (file.file_name()).is_some_and(|name| name.to_string_lossy().starts_with(&its));
            let Some(mut known) = is_its.then(|| read(&file)).flatten() else {
                continue;
            };
            if known.failed.take().is_some() {
                write(&file, &known);
            }
        }
    }

    fn files(&self) -> impl Iterator<Item = PathBuf> {
        let folder = self.folder.as_ref();
        let files = folder.and_then(|folder| std::fs::read_dir(folder).ok());
        let files = files
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.path());
        files.filter(|file| file.extension().is_some_and(|kind| kind == "json"))
    }

    /// Whether `program` said nothing to another question for as long as `question` would wait.
    fn is_silent(&self, question: Question, program: &Path, stamp: &Stamp) -> bool {
        let its = format!("-{}.json", name_of(program));
        self.files().any(|file| {
            let is_its =
                (file.file_name()).is_some_and(|name| name.to_string_lossy().ends_with(&its));
            let known = is_its.then(|| read(&file)).flatten();
            let failed = known.and_then(|known| known.failed);
            failed.is_some_and(|failed| failed.of == *stamp && failed.outlasts(question))
        })
    }

    fn file(&self, question: Question, program: &Path) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        Some(folder.join(format!("{}-{}.json", question.id, name_of(program))))
    }
}

/// A question under way. Dropped when it was answered or gave up, also by a panic.
struct Asking {
    slot: Arc<Slot>,
    question: Question,
    program: PathBuf,
    stamp: Stamp,
    file: Option<PathBuf>,
    answer: Option<String>,
}

impl Drop for Asking {
    fn drop(&mut self) {
        let mut state = lock(&self.slot.state);
        state.known.program = self.program.to_string_lossy().into_owned();
        match self.answer.take() {
            Some(text) => {
                state.known.answer = Some(Answer {
                    of: self.stamp.clone(),
                    at: now(),
                    text,
                });
                state.known.failed = None;
            }
            None => {
                let took = state.asking.map_or(Duration::ZERO, |since| since.elapsed());
                let took = took.as_secs();
                state.known.failed = Some(state.known.failed_again(&self.stamp, took));
                eprintln!(
                    "[agent-answers] no answer to {} from {} ({took} s)",
                    self.question.id,
                    self.program.display()
                );
            }
        }
        state.asking = None;
        let known = state.known.clone();
        drop(state);
        self.slot.answered.notify_all();
        if let Some(file) = &self.file {
            write(file, &known);
        }
    }
}

fn name_of(program: &Path) -> String {
    let name = Sha256::digest(program.to_string_lossy().as_bytes());
    name[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read(file: &Path) -> Option<Known> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn write(file: &Path, known: &Known) {
    let Some(folder) = file.parent() else { return };
    let Ok(text) = serde_json::to_vec(known) else {
        return;
    };
    let new = file.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::create_dir_all(folder);
    if std::fs::write(&new, text).is_err() || std::fs::rename(&new, file).is_err() {
        let _ = std::fs::remove_file(&new);
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
        })
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(MOST_FILES);
    for (_, old) in &files[..extra] {
        let _ = std::fs::remove_file(old);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
