//! GPUI support logging under the resolved Ghostex logs directory, porting the macOS writer
//! conventions (SidebarRefreshDebugLog.swift and siblings):
//!
//! - JSON-line entries `[timestamp] {"event":..., "details":...}`.
//! - Routine breadcrumbs require the shared `debuggingMode` ("Show debug UI
//!   controls") gate and the matching `diagnosticLogging.scenarios` entry.
//!   Warning/error/failure-like events and crash reports always persist.
//! - 25 MB per-file cap with three rotations, plus a one-minute-after-startup
//!   retention pass trimming each retained file to 25,000 lines.
//! - Every GPUI file is `gpui-*`-prefixed so the macOS app's writers in the
//!   same shared logs directory are never rotated or pruned by this process.
//!
//! Privacy: callers may pass only bounded ids, enums, counts, and durations.
//! The writer additionally redacts path-like or long string values so no
//! paths, titles, commands, URLs, tokens, or terminal content can persist.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::shared_settings;

const MAX_LOG_FILE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_ROTATED_LOG_FILES: u32 = 3;
const MAX_RETAINED_LOG_LINES: usize = 25_000;
pub const RETENTION_STARTUP_DELAY: Duration = Duration::from_secs(60);
/// Repeat GPUI support-log retention daily for long-running desktop sessions (Q1709, 2026-12-16).
pub const RETENTION_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const SESSION_CHAT_SEND_FAILURES_LOG_FILE: &str = "gpui-session-chat-send-failures.jsonl";
const MAX_SANITIZED_STRING_CHARS: usize = 120;
const MAX_CRASH_MESSAGE_CHARS: usize = 1_000;
#[cfg(target_os = "macos")]
const MAX_CRASH_STACK_FRAMES: usize = 64;
const MAX_CRASH_FRAME_CHARS: usize = 300;
const MAX_CRASH_BACKTRACE_LINES: usize = 160;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GpuiSupportLog {
    HostLifecycle,
    RemoteGxserverInstall,
    SidebarRefresh,
    TerminalFocus,
    SessionChat,
    ProjectBoard,
    AppModal,
    ExtensionPanels,
    CrashReports,
    Performance,
    HelpChatTiming,
    StartupTiming,
}

impl GpuiSupportLog {
    fn file_name(self) -> &'static str {
        match self {
            Self::HostLifecycle => "gpui-host-lifecycle.log",
            Self::RemoteGxserverInstall => "gpui-remote-gxserver-install-debug.log",
            Self::SidebarRefresh => "gpui-sidebar-refresh-debug.log",
            Self::TerminalFocus => "gpui-terminal-focus-debug.log",
            Self::SessionChat => "gpui-session-chat-debug.jsonl",
            Self::ProjectBoard => "gpui-project-board-debug.log",
            Self::AppModal => "gpui-app-modal-debug.jsonl",
            Self::ExtensionPanels => "gpui-extension-panels-debug.jsonl",
            Self::CrashReports => "gpui-crash-reports.log",
            Self::Performance => "gpui-performance.jsonl",
            Self::HelpChatTiming => "gpui-help-chat-timing.log",
            Self::StartupTiming => "gpui-startup-timing.log",
        }
    }

    fn scenario(self) -> Option<GpuiDiagnosticScenario> {
        match self {
            Self::HostLifecycle => Some(GpuiDiagnosticScenario::HostLifecycle),
            Self::RemoteGxserverInstall => Some(GpuiDiagnosticScenario::RemoteGxserverInstall),
            Self::SidebarRefresh => Some(GpuiDiagnosticScenario::SidebarRefresh),
            Self::TerminalFocus => Some(GpuiDiagnosticScenario::TerminalFocus),
            Self::SessionChat => Some(GpuiDiagnosticScenario::SessionChat),
            Self::ProjectBoard => Some(GpuiDiagnosticScenario::ProjectBoard),
            Self::AppModal => Some(GpuiDiagnosticScenario::AppModal),
            Self::ExtensionPanels => Some(GpuiDiagnosticScenario::ExtensionPanels),
            // Crash reports are always-on failure diagnostics, and `--profile` is the performance
            // log's own opt-in (`append_profile_sample`).
            // The Help chat's step timings are always on (`append_help_chat_timing`), and so are
            // the launch's (`append_startup_timing`).
            Self::CrashReports | Self::Performance | Self::HelpChatTiming | Self::StartupTiming => {
                None
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GpuiDiagnosticScenario {
    HostLifecycle,
    RemoteGxserverInstall,
    SidebarRefresh,
    TerminalFocus,
    SessionChat,
    ProjectBoard,
    AppModal,
    ExtensionPanels,
}

impl GpuiDiagnosticScenario {
    /// The id the settings file spells this scenario with, which is also what
    /// [`append_for_scenario`] takes for a log whose own scenario is a different one.
    pub fn scenario_id(self) -> &'static str {
        match self {
            Self::HostLifecycle => "native.host.lifecycle",
            Self::RemoteGxserverInstall => "native.remote.gxserver.install",
            Self::SidebarRefresh => "native.sidebar.refresh",
            Self::TerminalFocus => "native.terminal.focus",
            Self::SessionChat => "gpui.sessionChat.viewState",
            Self::ProjectBoard => "native.project.board",
            Self::AppModal => "gpui.app.modal",
            Self::ExtensionPanels => "native.extension.panels",
        }
    }
}

pub fn scenario_enabled(scenario: GpuiDiagnosticScenario) -> bool {
    scenario_id_enabled(scenario.scenario_id())
}

pub fn scenario_id_enabled(scenario_id: &str) -> bool {
    scenario_id_enabled_in(
        &shared_settings::shared_sidebar_settings_snapshot(),
        scenario_id,
    )
}

fn scenario_id_enabled_in(
    settings: &shared_settings::SharedSidebarSettingsSnapshot,
    scenario_id: &str,
) -> bool {
    let Some(state) = settings
        .object()
        .get("diagnosticLogging")
        .and_then(serde_json::Value::as_object)
        .and_then(|logging| logging.get("scenarios"))
        .and_then(serde_json::Value::as_object)
        .and_then(|scenarios| scenarios.get(scenario_id))
    else {
        return false;
    };
    if let Some(enabled) = state.as_bool() {
        return enabled;
    }
    let Some(state) = state.as_object() else {
        return false;
    };
    if state.get("enabled").and_then(serde_json::Value::as_bool) != Some(true) {
        return false;
    }
    let Some(expires_at) = state
        .get("expiresAt")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    iso8601_to_epoch_seconds(expires_at).is_some_and(|expiry| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|now| (now.as_secs() as i64) < expiry)
    })
}

/// Appends a support event. Routine breadcrumbs require both "Show debug UI
/// controls" and the log's scenario; important diagnostics bypass both gates.
pub fn append(log: GpuiSupportLog, event: &str, details: serde_json::Value) {
    // Every event's name is kept in memory for a crash report, written to the log or not.
    crate::crash_report::note_event(event);
    let important = is_important_diagnostic(log, event, &details);
    if !important {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let debug_ui_on = settings.debugging_mode();
        note_area_silenced(
            log,
            log.scenario().map(GpuiDiagnosticScenario::scenario_id),
            debug_ui_on,
            &settings,
        );
        if !debug_ui_on {
            return;
        }
        if let Some(scenario) = log.scenario()
            && !scenario_id_enabled_in(&settings, scenario.scenario_id())
        {
            return;
        }
    }
    append_unconditionally(log, event, details);
}

/// CDXC:Diagnostics 2026-12-03 WHY:
/// A diagnostic area can stay on in the settings file while "Show debug UI controls" is off, and then its log stays empty although the area reads as on (#1116: two areas on for 44 hours, both logs silent). The first routine event each such area drops writes one warning line naming it into the log it was dropped from (once per area and log per run, until the switch is back on), so every empty log in a support report says why. gxserver does the same (`note_diagnostic_areas_silenced` in server/src/logging/logger.rs).
fn note_area_silenced(
    log: GpuiSupportLog,
    scenario_id: Option<&str>,
    debug_ui_on: bool,
    settings: &shared_settings::SharedSidebarSettingsSnapshot,
) {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    static ANY_ANNOUNCED: AtomicBool = AtomicBool::new(false);
    static ANNOUNCED: OnceLock<Mutex<HashSet<(&'static str, String)>>> = OnceLock::new();
    let announced = || {
        ANNOUNCED
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    if debug_ui_on {
        if ANY_ANNOUNCED.swap(false, Ordering::Relaxed) {
            announced().clear();
        }
        return;
    }
    let Some(scenario_id) = scenario_id else {
        return;
    };
    if !scenario_id_enabled_in(settings, scenario_id)
        || !announced().insert((log.file_name(), scenario_id.to_string()))
    {
        return;
    }
    ANY_ANNOUNCED.store(true, Ordering::Relaxed);
    append_unconditionally(
        log,
        "gpui.diagnostics.areaSilenced",
        serde_json::json!({
            "level": "warning",
            "reason": "debugUiControlsOff",
            "area": scenario_id,
        }),
    );
}

/// Appends a routine event whose scenario is selected by its caller. Missing,
/// disabled, or expired scenarios never write; important diagnostics remain
/// unconditional.
pub fn append_for_scenario(
    log: GpuiSupportLog,
    scenario_id: &str,
    event: &str,
    details: serde_json::Value,
) {
    crate::crash_report::note_event(event);
    let important = is_important_diagnostic(log, event, &details);
    if !important {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let debug_ui_on = settings.debugging_mode();
        note_area_silenced(log, Some(scenario_id), debug_ui_on, &settings);
        if !debug_ui_on || !scenario_id_enabled_in(&settings, scenario_id) {
            return;
        }
    }
    append_unconditionally(log, event, details);
}

/// Appends one `--profile` timing sample. Launching with `--profile` is this log's only opt-in,
/// so it skips the Settings switches.
pub fn append_profile_sample(details: serde_json::Value) {
    append_unconditionally(
        GpuiSupportLog::Performance,
        "gpui.performance.sample",
        details,
    );
}

/// Appends one milestone of a launch (the first frame, the sidebar drawn from stored state, the
/// live presentation arriving). A handful of lines per launch, so it needs no Settings switch; each
/// line carries `sinceLaunchMs` so two launches can be compared from the file alone.
pub fn append_startup_timing(event: &str, mut details: serde_json::Value) {
    crate::crash_report::note_event(event);
    if let Some(object) = details.as_object_mut() {
        object.insert("pid".into(), std::process::id().into());
        object.insert("sinceLaunchMs".into(), ms_since_launch().into());
    }
    append_unconditionally(GpuiSupportLog::StartupTiming, event, details);
}

/// Appends one step of an Ask Ghostex open (gx_store/create/help_chat_timing.rs). A handful of
/// lines per Help menu pick, so it needs no Settings switch.
pub fn append_help_chat_timing(event: &str, details: serde_json::Value) {
    append_unconditionally(GpuiSupportLog::HelpChatTiming, event, details);
}

fn is_important_diagnostic(log: GpuiSupportLog, event: &str, details: &serde_json::Value) -> bool {
    log == GpuiSupportLog::CrashReports
        || event_is_important_diagnostic(event)
        || details_contain_important_diagnostic(details)
}

/// Warning/error/failure events persist without either routine-log gate.
fn event_is_important_diagnostic(event: &str) -> bool {
    let lowered = event.to_ascii_lowercase();
    [
        "error", "fail", "warning", "crash", "abort", "fatal", "panic",
    ]
    .iter()
    .any(|marker| lowered.contains(marker))
}

fn details_contain_important_diagnostic(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => object.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase();
            let diagnostic_key = [
                "error", "fail", "warning", "crash", "abort", "fatal", "panic",
            ]
            .iter()
            .any(|marker| key.contains(marker));
            let diagnostic_level = matches!(key.as_str(), "level" | "severity" | "status")
                && value.as_str().is_some_and(event_is_important_diagnostic);
            (diagnostic_key && diagnostic_value_present(value))
                || diagnostic_level
                || details_contain_important_diagnostic(value)
        }),
        serde_json::Value::Array(values) => values.iter().any(details_contain_important_diagnostic),
        _ => false,
    }
}

fn diagnostic_value_present(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(value) => *value,
        serde_json::Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        serde_json::Value::String(value) => {
            let value = value.trim();
            !value.is_empty()
                && !matches!(
                    value.to_ascii_lowercase().as_str(),
                    "0" | "false" | "none" | "ok" | "passed" | "success"
                )
        }
        serde_json::Value::Array(values) => !values.is_empty(),
        serde_json::Value::Object(values) => !values.is_empty(),
    }
}

/// Appends an event that is kept whatever the debug switches say, for the few lines a later
/// reader needs to see that something happened at all (a connect that started and how it ended).
pub fn append_always(log: GpuiSupportLog, event: &str, details: serde_json::Value) {
    crate::crash_report::note_event(event);
    append_unconditionally(log, event, details);
}

/// `append_always` for a failure whose own message is what a reader needs: `error` is kept under
/// `"error"` (`redact_error_text`), while the rest of `details` goes through the generic sanitizer
/// as usual.
///
/// CDXC:CefRuntime 2027-01-01 WHY: the generic sanitizer replaces any text holding a slash or
/// longer than 120 characters with `[redacted]`, and every load error names a file, so
/// `gpui.cefRuntime.startFailed` on an Intel Mac said `"error":"[redacted]"` while macOS was
/// refusing the framework's code signature (errno 85), and finding that took a separate manual
/// test.
pub fn append_always_with_error(
    log: GpuiSupportLog,
    event: &str,
    details: serde_json::Value,
    error: &str,
) {
    crate::crash_report::note_event(event);
    let mut details = sanitize_json_value(details, 0);
    if let Some(object) = details.as_object_mut() {
        object.insert("error".to_string(), redact_error_text(error).into());
    }
    write_entry(log, event, details);
}

/// A failure's message as the log keeps it: the app's own location becomes its name, every
/// remaining path becomes `[path]` whole (`redact_path_runs`), then `redact_crash_text` as for a
/// panic's message (up to 1,000 characters).
fn redact_error_text(error: &str) -> String {
    let mut text = error.to_string();
    if let Some(app) = own_app_location() {
        let shown = app.display().to_string();
        if let Some(name) = app
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        {
            text = text.replace(&shown, &name);
        }
    }
    redact_crash_text(&redact_path_runs(&text), MAX_CRASH_MESSAGE_CHARS)
}

/// The app bundle this process runs from on macOS (`….app`), else its executable's folder.
fn own_app_location() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    executable
        .ancestors()
        .find(|folder| {
            folder
                .extension()
                .is_some_and(|extension| extension == "app")
        })
        .or_else(|| executable.parent())
        .map(Path::to_path_buf)
}

/// Replaces each path in `text` with `[path]`, from its start (`/`, `~/`, `\\` or a drive
/// letter, at the start of the text or after a space, quote or bracket) to the quote, bracket,
/// comma, semicolon or `": "` that ends it, so a folder name with spaces in it is dropped whole.
/// The word-level pass in `redact_crash_text` alone would keep the words after each space.
fn redact_path_runs(text: &str) -> String {
    const OPENERS: [char; 6] = [' ', '\'', '"', '(', '<', '\t'];
    const CLOSERS: [char; 8] = ['\'', '"', '(', ')', '<', '>', ',', ';'];
    let chars: Vec<char> = text.chars().collect();
    let starts_path = |index: usize| {
        let rest = &chars[index..];
        let after_opener = index == 0 || OPENERS.contains(&chars[index - 1]);
        after_opener
            && (rest.first() == Some(&'/')
                || rest.starts_with(&['~', '/'])
                || rest.starts_with(&['\\', '\\'])
                || (rest.len() > 2
                    && rest[0].is_ascii_alphabetic()
                    && rest[1] == ':'
                    && (rest[2] == '\\' || rest[2] == '/')))
    };
    let mut redacted = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if !starts_path(index) {
            redacted.push(chars[index]);
            index += 1;
            continue;
        }
        let mut end = index + 1;
        while end < chars.len()
            && !CLOSERS.contains(&chars[end])
            && !(chars[end] == ':' && chars.get(end + 1) == Some(&' '))
            && !chars[end].is_control()
        {
            end += 1;
        }
        redacted.push_str("[path]");
        index = end;
    }
    redacted
}

fn append_unconditionally(log: GpuiSupportLog, event: &str, details: serde_json::Value) {
    write_entry(log, event, sanitize_json_value(details, 0));
}

/// Writes `details` as given: callers have already made them safe to keep.
fn write_entry(log: GpuiSupportLog, event: &str, details: serde_json::Value) {
    let payload = serde_json::json!({
        "event": sanitize_string_value(event),
        "details": details,
    });
    let line = format!("[{}] {}\n", timestamp_now(), payload);
    let logs_directory = logs_directory();
    if fs::create_dir_all(&logs_directory).is_err() {
        return;
    }
    let log_path = logs_directory.join(log.file_name());
    let _ = rotate_log_if_needed(&log_path, line.len() as u64);
    let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    else {
        return;
    };
    let _ = file.write_all(line.as_bytes());
}

/// When this process started, as close to `main` as it can be taken, for launch timings.
static LAUNCHED_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Called first thing in `main`.
pub fn note_launch() {
    LAUNCHED_AT.get_or_init(std::time::Instant::now);
}

/// Milliseconds since `note_launch`.
pub fn ms_since_launch() -> u64 {
    LAUNCHED_AT
        .get()
        .map_or(0, |launched| launched.elapsed().as_millis() as u64)
}

pub fn logs_directory() -> PathBuf {
    shared_settings::ghostex_storage_paths().logs_dir.clone()
}

/// CDXC:SessionChat 2026-09-16 SEE-ALSO:
/// server/src/session_chat_send_diagnostics.rs records server refusals and the active screen. This file keeps client failures too, including draft saves and requests that never reach gxserver.
pub fn append_session_chat_send_failure(details: serde_json::Value) {
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().unwrap_or_else(|error| error.into_inner());
    let write = || -> std::io::Result<()> {
        let directory = logs_directory();
        fs::create_dir_all(&directory)?;
        let path = directory.join(SESSION_CHAT_SEND_FAILURES_LOG_FILE);
        let line = serde_json::json!({
            "ts": timestamp_now(),
            "event": "sessionChat.sendFailure",
            "details": details,
        })
        .to_string();
        rotate_log_if_needed(&path, line.len() as u64 + 1)?;
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        writeln!(options.open(path)?, "{line}")
    };
    if let Err(error) = write() {
        eprintln!("session chat send diagnostic could not be written: {error}");
        append(
            GpuiSupportLog::SessionChat,
            "sessionChat.sendDiagnosticWriteFailed",
            serde_json::json!({ "error": error.to_string() }),
        );
    }
}

/// Installs the process panic hook writing crash reports to
/// `gpui-crash-reports.log` before delegating to the previous hook. macOS
/// counterpart: NativeCrashDiagnostics; GPUI previously lost panics to stderr.
///
/// CDXC:CrashReports 2026-12-04 WHY: the Markdown parser catches its own panics and gives that
/// text back plain (`.dependencies/markdown-rs/GHOSTEX-PATCH.md`; GitHub #1161 closed the app twice
/// on one chat message). Such a panic is written to the chat log as `gxChat.markdownParserPanic`
/// and is not saved as a crash, or the crash window would offer a report for an app that never closed.
pub fn install_panic_hook() {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let message = panic_info
            .payload()
            .downcast_ref::<&str>()
            .map(|value| (*value).to_string())
            .or_else(|| panic_info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_string());
        if markdown::panicking_inside_parse() {
            let mut details = panic_crash_details(
                panic_info
                    .location()
                    .map(|location| (location.file(), location.line())),
                &message,
                "",
            );
            if let Some(details) = details.as_object_mut() {
                details.remove("backtrace");
            }
            write_entry(
                GpuiSupportLog::SessionChat,
                "gxChat.markdownParserPanic",
                details,
            );
            return;
        }
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let details = panic_crash_details(
            panic_info
                .location()
                .map(|location| (location.file(), location.line())),
            &message,
            &backtrace,
        );
        // The crash window offers it at the next open (crash_report/capture.rs).
        crate::crash_report::record_panic(&details);
        write_entry(GpuiSupportLog::CrashReports, "gpui.panic", details);
        previous_hook(panic_info);
    }));
}

/// Full lines kept per `log` call site before its repeats are only counted.
const LOG_RECORD_FULL_LINES_PER_SITE: u64 = 3;

/// CDXC:Diagnostics 2026-10-26 WHY:
/// The app installed no `log` logger, so every `log::error!` from GPUI and the other crates went
/// nowhere; on 2026-10-25 the renderer failed every frame ("missing path intermediate texture")
/// with a frozen window and an empty log. Errors from any crate and warnings from GPUI's own
/// crates (`gpui*` targets: lost GPU device, fonts that fail to load, a11y tree faults) now go to
/// `gpui-host-lifecycle.log` like the host's other unconditional errors. Warnings from the other
/// crates stay off: usvg, html5ever, notify and the like warn about routine malformed input.
/// Info and debug are cut by `log::set_max_level`, so those macros cost one atomic load. A call
/// site writes its first three records in full, then one line with the count at 10, 100,
/// 1,000 and so on, so a per-frame error adds a handful of lines, never a flood. A call site is
/// its owned (target, file, line): `ResultExt::log_err` (gpui_util), GPUI's main error path,
/// builds records whose file and module path are not `'static`, so a key on the static ones
/// lost the file and made `log_err` errors from different files on the same line share a count.
struct SupportLogRecords {
    repeats: std::sync::Mutex<std::collections::HashMap<(String, String, u32), u64>>,
}

impl log::Log for SupportLogRecords {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Error
            || (metadata.level() == log::Level::Warn && metadata.target().starts_with("gpui"))
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let file = record.file().or(record.module_path()).unwrap_or("unknown");
        let line = record.line().unwrap_or(0);
        let occurrence = {
            let mut repeats = self
                .repeats
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let count = repeats
                .entry((record.target().to_owned(), file.to_owned(), line))
                .or_insert(0);
            *count += 1;
            *count
        };
        let repeated = occurrence > LOG_RECORD_FULL_LINES_PER_SITE;
        if repeated && !is_power_of_ten(occurrence) {
            return;
        }
        let level = if record.level() == log::Level::Error {
            "error"
        } else {
            "warning"
        };
        let event = if repeated {
            format!("gpui.log.{level}Repeated")
        } else {
            format!("gpui.log.{level}")
        };
        write_entry(
            GpuiSupportLog::HostLifecycle,
            &event,
            serde_json::json!({
                "target": redact_crash_text(record.target(), MAX_SANITIZED_STRING_CHARS),
                "location": format!("{}:{line}", redact_source_location(file)),
                "message": redact_crash_text(&record.args().to_string(), MAX_CRASH_MESSAGE_CHARS),
                "occurrence": occurrence,
            }),
        );
    }

    fn flush(&self) {}
}

fn is_power_of_ten(mut value: u64) -> bool {
    while value >= 10 && value % 10 == 0 {
        value /= 10;
    }
    value == 1
}

/// Routes `log` records into the support logs (see [`SupportLogRecords`]). Called once at
/// startup, next to [`install_panic_hook`].
pub fn install_log_records_sink() {
    static LOGGER: std::sync::OnceLock<SupportLogRecords> = std::sync::OnceLock::new();
    let logger = LOGGER.get_or_init(|| SupportLogRecords {
        repeats: std::sync::Mutex::new(std::collections::HashMap::new()),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn GhostexGpuiInstallUncaughtExceptionHandler();
}

/// Installs the uncaught Objective-C exception handler (native/macos/GpuiCrashReports.m), the
/// [`install_panic_hook`] counterpart for exceptions AppKit or other Objective-C code throws
/// and nothing catches. It records them in `gpui-crash-reports.log` and lets the process end.
pub fn install_uncaught_exception_handler() {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiInstallUncaughtExceptionHandler()
    };
}

/// Called by GpuiCrashReports.m right before an uncaught Objective-C exception ends the process.
/// The generic sanitizer would replace the reason and every frame whole (each is longer than a
/// bounded id), so this keeps the text and replaces only path-like words.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub extern "C" fn GhostexGpuiRecordUncaughtException(
    name: *const std::ffi::c_char,
    reason: *const std::ffi::c_char,
    call_stack: *const std::ffi::c_char,
    executable_load_address: u64,
) {
    let text = |value: *const std::ffi::c_char| {
        if value.is_null() {
            String::new()
        } else {
            // SAFETY: GpuiCrashReports.m passes NUL-terminated UTF-8 strings (or null) that live
            // for the duration of this call.
            unsafe { std::ffi::CStr::from_ptr(value) }
                .to_string_lossy()
                .into_owned()
        }
    };
    let call_stack: Vec<serde_json::Value> = text(call_stack)
        .lines()
        .take(MAX_CRASH_STACK_FRAMES)
        .map(|frame| redact_crash_text(frame, MAX_CRASH_FRAME_CHARS).into())
        .collect();
    let name = redact_crash_text(&text(name), MAX_SANITIZED_STRING_CHARS);
    let reason = redact_crash_text(&text(reason), MAX_CRASH_MESSAGE_CHARS);
    let frames: Vec<String> = call_stack
        .iter()
        .filter_map(|frame| frame.as_str().map(str::to_string))
        .collect();
    crate::crash_report::record_uncaught_exception(&name, &reason, &frames);
    write_entry(
        GpuiSupportLog::CrashReports,
        "gpui.uncaughtException",
        serde_json::json!({
            "name": name,
            "reason": reason,
            "callStack": call_stack,
            "executableLoadAddress": format!("{executable_load_address:#x}"),
            "pid": std::process::id(),
        }),
    );
}

/// CDXC:CrashReports 2026-10-24 WHY:
/// The generic sanitizer replaced the panic message, location and backtrace whole (each holds a
/// slash or runs past 120 characters), so every panic was saved as `[redacted]`. Panics now keep
/// them: path-like words in the message and frames become `[path]`, and source locations keep a
/// relative source path (this repository's crates) but only the file name of an absolute one
/// (dependencies and the standard library, whose paths name the build machine's home folder).
fn panic_crash_details(
    location: Option<(&str, u32)>,
    message: &str,
    backtrace: &str,
) -> serde_json::Value {
    let backtrace: Vec<serde_json::Value> = backtrace
        .lines()
        .take(MAX_CRASH_BACKTRACE_LINES)
        .map(|line| {
            let line = line.trim_end();
            let indent = &line[..line.len() - line.trim_start().len()];
            match line.trim_start().strip_prefix("at ") {
                Some(source) => format!("{indent}at {}", redact_source_location(source)),
                None => redact_crash_text(line, MAX_CRASH_FRAME_CHARS),
            }
            .into()
        })
        .collect();
    serde_json::json!({
        "location": location
            .map(|(file, line)| format!("{}:{line}", redact_source_location(file)))
            .unwrap_or_else(|| "unknown".to_string()),
        "message": redact_crash_text(message, MAX_CRASH_MESSAGE_CHARS),
        "backtrace": backtrace,
        "pid": std::process::id(),
    })
}

/// A source file (optionally followed by `:line:column`): kept when relative, reduced to its file
/// name when absolute.
fn redact_source_location(source: &str) -> String {
    let absolute = source.starts_with(['/', '\\', '~']) || source.as_bytes().get(1) == Some(&b':');
    let kept = if absolute {
        source.rsplit(['/', '\\']).next().unwrap_or_default()
    } else {
        source
    };
    kept.chars()
        .filter(|character| !character.is_control())
        .take(MAX_CRASH_FRAME_CHARS)
        .collect()
}

/// A Rust source location word (`…/file.rs:12` or `…/file.rs:12:5`, optionally followed by
/// punctuation such as `;`), split into the location and that trailing punctuation.
fn split_source_location_word(word: &str) -> Option<(&str, &str)> {
    let location = word.trim_end_matches([';', ',', '.', ')', ']', '\'', '"', '`']);
    let mut parts = location.rsplitn(3, ':');
    let last = parts.next()?;
    let middle = parts.next()?;
    let file = match parts.next() {
        Some(file) if middle.bytes().all(|byte| byte.is_ascii_digit()) => file,
        _ => middle,
    };
    (!last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()) && file.ends_with(".rs"))
        .then(|| (location, &word[location.len()..]))
}

/// Replaces every whitespace-separated word holding a path separator with `[path]`, turns control
/// characters into spaces and caps the length.
///
/// CDXC:CrashReports 2026-12-11 WHY: a source location inside the message keeps its file name
/// and line, as [`redact_source_location`] does for the panic's own location. GPUI's
/// "RefCell already borrowed" panic names the line that tried to borrow App and the line whose
/// borrow was still open, and both became `[path]`, so GitHub #1559 named no code at all.
fn redact_crash_text(text: &str, max_chars: usize) -> String {
    let mut redacted = String::with_capacity(text.len());
    for word in text.split_inclusive(char::is_whitespace) {
        let trimmed = word.trim_end();
        if let Some((location, punctuation)) = split_source_location_word(trimmed) {
            redacted.push_str(&redact_source_location(location));
            redacted.push_str(punctuation);
            redacted.push_str(&word[trimmed.len()..]);
        } else if trimmed.contains('/') || trimmed.contains('\\') {
            redacted.push_str("[path]");
            redacted.push_str(&word[trimmed.len()..]);
        } else {
            redacted.push_str(word);
        }
    }
    redacted
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(max_chars)
        .collect()
}

/// Startup and daily retention pass (macOS `scheduleSupportLogLineRetentionAfterStartup` parity),
/// scoped strictly to this app's `gpui-*` files so the macOS app's writers in the same shared
/// directory are untouched.
pub fn prune_gpui_support_logs() {
    let logs_directory = logs_directory();
    let file_names = [
        GpuiSupportLog::HostLifecycle.file_name(),
        GpuiSupportLog::RemoteGxserverInstall.file_name(),
        GpuiSupportLog::SidebarRefresh.file_name(),
        GpuiSupportLog::TerminalFocus.file_name(),
        GpuiSupportLog::SessionChat.file_name(),
        GpuiSupportLog::ProjectBoard.file_name(),
        GpuiSupportLog::AppModal.file_name(),
        GpuiSupportLog::ExtensionPanels.file_name(),
        GpuiSupportLog::CrashReports.file_name(),
        GpuiSupportLog::Performance.file_name(),
        GpuiSupportLog::HelpChatTiming.file_name(),
        GpuiSupportLog::StartupTiming.file_name(),
        SESSION_CHAT_SEND_FAILURES_LOG_FILE,
    ];
    for file_name in file_names {
        let retained = logs_directory.join(file_name);
        for index in 1..=MAX_ROTATED_LOG_FILES {
            let rotated = rotated_log_path(&retained, index);
            if rotated.exists() {
                let _ = fs::remove_file(rotated);
            }
        }
        let _ = trim_log_to_retained_lines(&retained, MAX_RETAINED_LOG_LINES);
    }
}

/// The longest a diagnostic area stays on (Settings > Debugging, "Turn logs off after").
const DIAGNOSTIC_AREA_MAX_ON: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// Gives every diagnostic area that is on with no end time (the retired "Never" choice, or an
/// older client's) an end [`DIAGNOSTIC_AREA_MAX_ON`] from now, saved through the settings
/// service. Runs with the startup retention pass.
///
/// SEE-ALSO: packages/settings-catalog/src/data/diagnostic_logging.rs (CDXC:Diagnostics 2026-11-03).
pub fn bound_open_ended_diagnostic_areas() {
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    let mut object = snapshot.object().clone();
    let Some(scenarios) = object
        .get_mut("diagnosticLogging")
        .and_then(|logging| logging.get_mut("scenarios"))
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    let expires_at = iso8601_from_epoch_seconds(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .saturating_add(DIAGNOSTIC_AREA_MAX_ON)
            .as_secs() as i64,
    );
    let mut changed = false;
    for state in scenarios.values_mut() {
        let open_ended = match state {
            serde_json::Value::Bool(enabled) => *enabled,
            serde_json::Value::Object(fields) => {
                fields.get("enabled").and_then(serde_json::Value::as_bool) == Some(true)
                    && fields
                        .get("expiresAt")
                        .and_then(serde_json::Value::as_str)
                        .is_none_or(|value| value.trim().is_empty())
            }
            _ => false,
        };
        if open_ended {
            *state = serde_json::json!({ "enabled": true, "expiresAt": expires_at });
            changed = true;
        }
    }
    if changed {
        if let Err(error) = shared_settings::write_shared_sidebar_settings_object(object) {
            log::error!(
                "Could not give the open-ended diagnostic log areas an end time: {error:?}"
            );
        }
    }
}

fn iso8601_from_epoch_seconds(epoch_seconds: i64) -> String {
    let (year, month, day, hour, minute, second) = civil_from_epoch(epoch_seconds);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.000Z")
}

fn trim_log_to_retained_lines(path: &Path, max_lines: usize) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let contents = fs::read_to_string(path)?;
    let lines: Vec<&str> = contents.lines().collect();
    if lines.len() <= max_lines {
        return Ok(());
    }
    let retained = lines[lines.len() - max_lines..].join("\n");
    fs::write(path, format!("{retained}\n"))
}

fn rotate_log_if_needed(path: &Path, incoming_bytes: u64) -> std::io::Result<()> {
    let size = fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if size + incoming_bytes <= MAX_LOG_FILE_BYTES {
        return Ok(());
    }
    let oldest = rotated_log_path(path, MAX_ROTATED_LOG_FILES);
    if oldest.exists() {
        fs::remove_file(&oldest)?;
    }
    for index in (1..MAX_ROTATED_LOG_FILES).rev() {
        let source = rotated_log_path(path, index);
        if source.exists() {
            fs::rename(&source, rotated_log_path(path, index + 1))?;
        }
    }
    let first = rotated_log_path(path, 1);
    if first.exists() {
        fs::remove_file(&first)?;
    }
    fs::rename(path, first)
}

fn rotated_log_path(path: &Path, index: u32) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    path.with_file_name(format!("{file_name}.{index}"))
}

/// Conservative sanitizer at the writer boundary: strings that look path-like
/// or exceed the bounded-id length are redacted; numbers/bools pass through;
/// arrays/objects recurse with depth and size caps.
fn sanitize_json_value(value: serde_json::Value, depth: usize) -> serde_json::Value {
    if depth > 4 {
        return serde_json::Value::String("[depth-capped]".to_string());
    }
    match value {
        serde_json::Value::String(text) => serde_json::Value::String(sanitize_string_value(&text)),
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .into_iter()
                .take(32)
                .map(|item| sanitize_json_value(item, depth + 1))
                .collect(),
        ),
        serde_json::Value::Object(entries) => serde_json::Value::Object(
            entries
                .into_iter()
                .take(32)
                .map(|(key, item)| {
                    (
                        sanitize_string_value(&key),
                        sanitize_json_value(item, depth + 1),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

fn sanitize_string_value(text: &str) -> String {
    if text.chars().count() > MAX_SANITIZED_STRING_CHARS
        || text.contains('/')
        || text.contains('\\')
        || text.chars().any(char::is_control)
    {
        return "[redacted]".to_string();
    }
    text.to_string()
}

fn timestamp_now() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let millis = duration.subsec_millis();
    let (year, month, day, hour, minute, second) = civil_from_epoch(duration.as_secs() as i64);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03} +0000")
}

fn iso8601_to_epoch_seconds(value: &str) -> Option<i64> {
    // Accepts the ISO-8601 UTC forms shared settings persist
    // (yyyy-MM-ddTHH:mm:ss[.SSS]Z). Non-UTC offsets fail closed (scenario off).
    let value = value.trim();
    let rest = value.strip_suffix('Z')?;
    let (date, time) = rest.split_once('T')?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    let time = time.split('.').next()?;
    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second: i64 = time_parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    // Howard Hinnant's civil-days algorithm.
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_epoch(epoch_seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = epoch_seconds.div_euclid(86_400);
    let seconds_of_day = epoch_seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (
        year,
        month,
        day,
        (seconds_of_day / 3_600) as u32,
        ((seconds_of_day % 3_600) / 60) as u32,
        (seconds_of_day % 60) as u32,
    )
}

#[cfg(test)]
mod crash_text_tests {
    use super::{panic_crash_details, redact_crash_text, redact_path_runs};

    #[test]
    fn a_path_with_spaces_is_dropped_whole() {
        assert_eq!(
            redact_path_runs(
                "loaded from /Users/me/Client Acme Work/x.dylib: errno 85; dlopen(/Users/me/Client Acme Work/x.dylib, 0x0105): tried: '/Users/me/Client Acme Work/x.dylib' (no such file)"
            ),
            "loaded from [path]: errno 85; dlopen([path], 0x0105): tried: '[path]' (no such file)"
        );
        assert_eq!(
            redact_path_runs("open C:\\Users\\Jane Doe\\x.dll failed"),
            "open [path]"
        );
        assert_eq!(
            redact_path_runs("code signature invalid"),
            "code signature invalid"
        );
    }

    #[test]
    fn an_exception_reason_survives_and_paths_do_not() {
        // GitHub #291's reason is longer than the generic sanitizer's 120 characters.
        let reason = "Cannot remove an observer <_NSTouchBarFinderObservation 0x600> for the key path \"nextResponder\" from <NSView 0x700> because it is not registered as an observer.";
        assert_eq!(redact_crash_text(reason, 1_000), reason);
        assert_eq!(
            redact_crash_text("open /Users/someone/notes.txt\tC:\\Users\\x failed", 1_000),
            "open [path] [path] failed"
        );
        assert_eq!(redact_crash_text("abcdef", 3), "abc");
    }

    #[test]
    fn a_panic_keeps_its_message_location_and_backtrace() {
        let message = format!(
            "called `Option::unwrap()` on a `None` value while reading /Users/someone/.ghostex/state.json {}",
            "x".repeat(200)
        );
        let backtrace = "   0: std::backtrace::Backtrace::create\n             at /rustc/abc123/library/std/src/backtrace.rs:331:13\n   1: ghostex_gpui::app::render\n             at ./apps/desktop/src/app/render/root.rs:42:9\n   2: <unknown>";
        let details = panic_crash_details(
            Some(("apps/desktop/src/app/render/root.rs", 42)),
            &message,
            backtrace,
        );
        assert_eq!(
            details["location"],
            "apps/desktop/src/app/render/root.rs:42"
        );
        let saved = details["message"].as_str().unwrap_or_default();
        assert!(
            saved.starts_with(
                "called `Option::unwrap()` on a `None` value while reading [path] xxx"
            )
        );
        assert!(!saved.contains("someone"));
        assert_eq!(
            details["backtrace"],
            serde_json::json!([
                "   0: std::backtrace::Backtrace::create",
                "             at backtrace.rs:331:13",
                "   1: ghostex_gpui::app::render",
                "             at ./apps/desktop/src/app/render/root.rs:42:9",
                "   2: <unknown>",
            ])
        );
        let dependency = panic_crash_details(
            Some((
                "/Users/someone/.cargo/registry/src/gpui-0.2/src/window.rs",
                7,
            )),
            "boom",
            "",
        );
        assert_eq!(dependency["location"], "window.rs:7");
        assert_eq!(panic_crash_details(None, "boom", "")["location"], "unknown");
    }
}
