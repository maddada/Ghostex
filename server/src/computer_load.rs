//! `/api/readComputerLoad`: whether this computer is short of memory or free disk, for the
//! warning the apps show before the agents slow down or a worktree fails to write.
//!
//! CDXC:Resources 2026-12-16 DECISION:
//! User: "move disk full and similar notifications to the bottom of the sidebar please and show it as notification on phone and pc also for which machine has this issue. make clicking on it start a session in "no project" folder with text written but not sent about fixing the storage being full -> safe actions done automatically, stuff not sure about it gives a live page about what can be done to fix those". The warning sits at the bottom of the sidebar, one per computer, naming the computer; gxserver also raises one notification per episode in the bell and on the paired phones (`notice.rs`); clicking either starts a No project session with the fix message (`fixDraft`) typed but not sent. That message has the agent do the clearly safe cleanups itself and put everything it is unsure about on a Live page. Supersedes the 2026-12-03 placement (Q5900, a chip in the sidebar's top row that opened Resources). Kept from 2026-12-03 (Q5399, Q5901): memory is low at the system's own warning level (macOS memory pressure yellow or red, Linux PSI or under 10% available; `memory_guard/pressure.rs`); disk is low under 20 GB free on the volume of the home folder, where projects and their worktrees live. Windows reads neither yet.
//! SEE-ALSO: apps/desktop/src/app/computer_load_warning.rs (the desktop notice), apps/mobile/app (the phone's notice), packages/shared/notification-feed/notification-feed-contract.ts (`computerLoad` rows).

mod notice;

pub(crate) use notice::{disk_episode_told, dismiss, start};

use serde_json::{json, Value};

use crate::memory_guard::PressureLevel;

/// Whether Low memory and disk warnings is on in this computer's settings (Settings >
/// Extensions > Experimental, off by default; CDXC:Resources 2026-12-17 in
/// packages/settings-catalog/src/data/official_extensions.rs). Off, nothing reads as low: no
/// sidebar notice on any client, no bell row and no phone push. Read fresh, so the switch acts
/// within a minute without a restart.
pub(crate) fn warnings_on(paths: &crate::paths::GxserverPaths) -> bool {
    let settings = crate::session_lifecycle::read_sidebar_settings(paths);
    ghostex_settings_catalog::built_in_extensions::on_with(
        ghostex_settings_catalog::built_in_extensions::COMPUTER_LOAD_WARNINGS,
        |key| {
            settings
                .as_ref()
                .and_then(|settings| settings.get(key))
                .and_then(Value::as_bool)
        },
    )
}

/// Free disk under this is low.
pub(crate) const LOW_DISK_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// Free bytes on the volume holding `path`, for this user (`f_bavail`).
#[cfg(unix)]
fn free_bytes(path: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(not(unix))]
fn free_bytes(_path: &std::path::Path) -> Option<u64> {
    None
}

/// The free disk to judge: the home folder's volume.
///
/// A debug build (the throwaway `cargo xtask test-server`) reads the number from the file named by
/// `GHOSTEX_COMPUTER_LOAD_TEST_FREE_DISK_FILE` when it is set, so the warning can be shown and
/// taken away without filling the test computer's disk. Release builds never read it.
pub(crate) fn free_disk_bytes() -> Option<u64> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("GHOSTEX_COMPUTER_LOAD_TEST_FREE_DISK_FILE") {
        return std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok());
    }
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|home| home.is_dir())?;
    free_bytes(&home)
}

/// One reading of this computer's memory and free disk.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ComputerLoad {
    pub(crate) pressure: Option<PressureLevel>,
    pub(crate) free_disk: Option<u64>,
}

impl ComputerLoad {
    pub(crate) fn read() -> Self {
        Self {
            pressure: crate::memory_guard::read_pressure_level(),
            free_disk: free_disk_bytes(),
        }
    }

    pub(crate) fn low_memory(self) -> bool {
        self.pressure
            .is_some_and(|level| level >= PressureLevel::Warning)
    }

    pub(crate) fn low_disk(self) -> bool {
        self.free_disk.is_some_and(|bytes| bytes < LOW_DISK_BYTES)
    }
}

/// The reading the apps show: `{computerName, memoryPressure, lowMemory, freeDiskBytes, lowDisk,
/// lowDiskBytes, fixDraft, fixSession}`. `lowMemory` and `lowDisk` are false for a low the user
/// dismissed (`notice::dismiss`), so every client hides it, older ones too. `fixDraft` is the
/// unsent message a click on the warning or its bell row starts a No project session with, null
/// while nothing is low; `fixSession` (`{projectId, sessionId}`) is the session such a click
/// already started this episode, which a second click opens instead of starting another.
pub(crate) fn read_endpoint_value(state: &crate::server::AppState) -> Value {
    let raw = ComputerLoad::read();
    let name = crate::connected_computers::this_computer_name();
    let (disk_dismissed, memory_dismissed) = notice::dismissed();
    // Warnings off: nothing reads as low, so every client (older phones too) hides the notice;
    // the raw figures stay for whoever shows them.
    let load = if warnings_on(&state.paths) {
        raw
    } else {
        ComputerLoad {
            pressure: None,
            free_disk: None,
        }
    };
    let draft = fix_draft(&name, load);
    let fix_session = draft
        .as_ref()
        .and_then(|_| existing_fix_session(state, &name, load));
    json!({
        "computerName": name,
        "memoryPressure": raw.pressure.map(|level| level.as_str()),
        "lowMemory": load.low_memory() && !memory_dismissed,
        "freeDiskBytes": raw.free_disk,
        "lowDisk": load.low_disk() && !disk_dismissed,
        "lowDiskBytes": LOW_DISK_BYTES,
        "fixDraft": draft,
        "fixSession": fix_session,
    })
}

/// `/api/dismissComputerLoad`: hides what is low now until it clears, then answers the new reading.
pub(crate) fn dismiss_endpoint_value(state: &crate::server::AppState) -> Value {
    notice::dismiss(state, true);
    read_endpoint_value(state)
}

/// The session a click on the warning started this episode, found by the fix message it was
/// created with.
///
/// CDXC:Resources 2026-12-16 WHY: the fix session is recognised by its staged draft (its message, see `fix_draft_ending`) rather than recorded at launch, because the desktop, the web build and the phone each start it through the ordinary create-agent call, which knows nothing of the warning; only sessions created since the episode began count, so an old fix chat never stands in for a new episode.
fn existing_fix_session(
    state: &crate::server::AppState,
    name: &str,
    load: ComputerLoad,
) -> Option<Value> {
    let ending = fix_draft_ending(load.low_disk(), load.low_memory());
    let since = notice::episode_since_ms()?;
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    repository
        .list_sessions(None)
        .ok()?
        .into_iter()
        .filter(|session| {
            session["createdAt"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at.timestamp_millis() >= since)
        })
        .find(|session| {
            crate::agents::helpers::read_first_user_input_draft(session)
                .is_some_and(|draft| draft.starts_with(name) && draft.ends_with(ending))
        })
        .map(|session| {
            json!({
                "projectId": session["projectId"],
                "sessionId": session["sessionId"],
            })
        })
}

/// The last sentence of [`fix_draft`]'s message for these lows: a fix session counts for the
/// episode only while its message covers what is low now, so memory going low after a disk fix
/// started gets a session that frees memory too.
fn fix_draft_ending(disk: bool, memory: bool) -> &'static str {
    match (disk, memory) {
        (true, true) => FIX_DRAFT_ENDINGS[0],
        (true, false) => FIX_DRAFT_ENDINGS[1],
        _ => FIX_DRAFT_ENDINGS[2],
    }
}

const FIX_DRAFT_ENDINGS: [&str; 3] = [
    "End by saying how much disk space and memory are free now.",
    "End by saying how much space is free now.",
    "End by saying how much memory is free now.",
];

/// A size in the GB the warning uses (1024³ bytes), with one decimal under 10 GB.
pub(crate) fn format_gigabytes(bytes: u64) -> String {
    let gigabytes = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

/// The message a click on the warning (sidebar, bell or phone) types, unsent, into a new No
/// project session on `name`, the computer that is low: the one place its words live.
pub(crate) fn fix_draft(name: &str, load: ComputerLoad) -> Option<String> {
    let disk = load.low_disk();
    let memory = load.low_memory();
    if !disk && !memory {
        return None;
    }
    let free = load.free_disk.map(format_gigabytes).unwrap_or_default();
    let opening = match (disk, memory) {
        (true, true) => format!(
            "{name} is running out of disk space (only {free} free on the disk that holds the home folder) and is short of memory, which slows the agents down. Please free up both, safely."
        ),
        (true, false) => format!(
            "{name} is running out of disk space: only {free} free on the disk that holds the home folder. Please free up space, safely."
        ),
        _ => format!(
            "{name} is short of memory, which slows the agents down. Please free up memory, safely."
        ),
    };
    let disk_steps = "\
1. Find what is using the space: package-manager and build caches, build outputs such as target/ and node_modules folders in projects, Docker images and build cache, old logs, and the trash.
2. Do the clearly safe cleanups yourself, without asking: anything that rebuilds or downloads again on its own, and emptying the trash. Leave alone the build outputs of projects an agent is working in right now (`ghostex sessions` lists them). Say how much each cleanup freed.
3. Don't delete anything you are not sure about (personal files, documents, downloads, virtual machines, app data, whole projects).";
    let memory_steps = "\
1. Find what is using the memory: the processes using the most, grouped by app.
2. Stop what is clearly safe to stop yourself, without asking: leftover dev servers, watchers and build processes that agents started and no longer need. Never stop an agent's session or one of my own apps. Say how much memory each one freed.
3. Don't stop anything you are not sure about.";
    let steps = match (disk, memory) {
        (true, true) => format!("Disk space:\n{disk_steps}\n\nMemory:\n{memory_steps}"),
        (true, false) => disk_steps.to_string(),
        _ => memory_steps.to_string(),
    };
    let page = match (disk, memory) {
        (true, true) => "Put everything you left alone on one Live page made with `ghostex show`: for each item, its size or the memory it uses, what it is and how to remove or close it, so I can choose.",
        (true, false) => "Put everything you left alone on a Live page made with `ghostex show`: for each item, its size, what it is and how to remove it, so I can choose.",
        _ => "Put everything you left alone on a Live page made with `ghostex show`: for each item, how much memory it uses, what it is and how to close it, so I can choose.",
    };
    let ending = fix_draft_ending(disk, memory);
    Some(format!("{opening}\n\n{steps}\n\n{page}\n\n{ending}"))
}
