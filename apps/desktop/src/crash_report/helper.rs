//! Compact, privacy-safe ring buffer of recent Chromium helper process crashes (renderer and GPU).
//!
//! CDXC:CrashReports 2026-12-28 WHY:
//! System crash stores (such as Linux `systemd-coredump`) evict dumps rapidly under load or disk
//! pressure, leaving helper crash causes unknown days later. Keeping the last 20 helper crashes in
//! `<logs>/crash-reports/helper-crashes.json` preserves fixed labels, numeric termination/error
//! codes, app view/CEF/event breadcrumbs (`context::snapshot`), and — on Linux when `coredumpctl`
//! is available — the crashing signal and top 16 basename-only stack frames, while staying small
//! (~10-25 KiB) and excluding URLs, page titles, command lines, environment variables, and paths.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, mpsc};

use serde::{Deserialize, Serialize};

use super::context;
use super::record;
use super::system;

/// Maximum helper crash records retained on disk (newest first).
pub(crate) const HELPER_CRASH_MAX_ENTRIES: usize = 20;
/// Maximum stack frames stored per helper crash (crashing thread only).
pub(crate) const HELPER_STACK_MAX_FRAMES: usize = 16;
const HELPER_SIGNAL_MAX_CHARS: usize = 40;
const HELPER_FRAME_MAX_CHARS: usize = 160;
const HELPER_SYMBOL_MAX_CHARS: usize = 96;
const HELPER_MODULE_MAX_CHARS: usize = 48;
const WORKER_QUEUE_CAPACITY: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum HelperKind {
    Renderer,
    Gpu,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HelperCrashRecord {
    pub(crate) at_ms: u64,
    pub(crate) version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
    pub(crate) os: String,
    pub(crate) uptime_ms: u64,
    pub(crate) helper: HelperKind,
    /// Fixed static label (`processCrashed`, `outOfMemory`, `gpuProcessRestarted`, ...).
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) restart_count: Option<u32>,
    pub(crate) windowless: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) screen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cef: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) recent_events: Vec<String>,
    /// Fatal signal reported by the OS crash store (e.g. `11 (SEGV)`), when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) signal: Option<String>,
    /// Top crashing-thread frames with directory paths stripped (`symbol (module + 0x...)`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) stack: Vec<String>,
}

impl Default for HelperCrashRecord {
    fn default() -> Self {
        Self {
            at_ms: 0,
            version: String::new(),
            commit: None,
            os: String::new(),
            uptime_ms: 0,
            helper: HelperKind::Renderer,
            reason: String::new(),
            status_code: None,
            error_code: None,
            restart_count: None,
            windowless: false,
            screen: None,
            cef: None,
            recent_events: Vec::new(),
            signal: None,
            stack: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct HelperDumpSummary {
    signal: Option<String>,
    stack: Vec<String>,
}

enum WorkerMessage {
    Record(HelperCrashRecord),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Enrich {
        at_ms: u64,
        summary: HelperDumpSummary,
    },
}

static LAST_AT_MS: AtomicU64 = AtomicU64::new(0);
static WORKER: OnceLock<mpsc::SyncSender<WorkerMessage>> = OnceLock::new();

fn next_unique_at_ms() -> u64 {
    let now = record::now_ms();
    let mut prev = LAST_AT_MS.load(Ordering::Relaxed);
    loop {
        let next = if now > prev {
            now
        } else {
            prev.saturating_add(1)
        };
        match LAST_AT_MS.compare_exchange_weak(prev, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(observed) => prev = observed,
        }
    }
}

fn worker_sender() -> &'static mpsc::SyncSender<WorkerMessage> {
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<WorkerMessage>(WORKER_QUEUE_CAPACITY);
        let _ = std::thread::Builder::new()
            .name("helper-crash-log".to_string())
            .spawn(move || run_worker(rx));
        tx
    })
}

fn run_worker(rx: mpsc::Receiver<WorkerMessage>) {
    let os = system::os_description();
    while let Ok(message) = rx.recv() {
        let path = helper_crashes_path();
        match message {
            WorkerMessage::Record(mut entry) => {
                if entry.os.is_empty() {
                    entry.os = os.clone();
                }
                let _ = save_helper_crash_to(&path, entry);
            }
            WorkerMessage::Enrich { at_ms, summary } => {
                let _ = enrich_helper_crash_in(&path, at_ms, summary);
            }
        }
    }
}

pub(crate) fn helper_crashes_path() -> PathBuf {
    record::crash_reports_dir().join("helper-crashes.json")
}

/// Records a Chromium renderer helper termination off the calling thread.
/// Only fixed labels, numeric codes, and sanitized app breadcrumbs are stored.
pub(crate) fn record_renderer_helper_crash(
    reason: &'static str,
    status_code: i32,
    error_code: i32,
) {
    let at_ms = next_unique_at_ms();
    let (screen, cef, recent_events) = context::snapshot();
    let entry = HelperCrashRecord {
        at_ms,
        version: system::APP_VERSION.to_string(),
        commit: system::build_commit().map(str::to_string),
        os: String::new(),
        uptime_ms: crate::support_logs::ms_since_launch(),
        helper: HelperKind::Renderer,
        reason: reason.to_string(),
        status_code: Some(status_code),
        error_code: Some(error_code),
        restart_count: None,
        windowless: crate::cef::windowless_pages(),
        screen,
        cef,
        recent_events,
        signal: None,
        stack: Vec::new(),
    };
    let _ = worker_sender().try_send(WorkerMessage::Record(entry));
    #[cfg(target_os = "linux")]
    if reason != "evictedForMemory" {
        linux_enrich::schedule(at_ms);
    }
}

/// Records a Chromium GPU helper restart or repeated-loss fallback both in the always-on crash
/// support log and in `<logs>/crash-reports/helper-crashes.json`.
pub(crate) fn record_gpu_helper_crash(reason: &'static str, restart_count: u32) {
    let event_name = if reason == "gpuRepeatedLossFallback" {
        "gpui.cefSurface.gpuRepeatedLossFallback"
    } else {
        "gpui.cefSurface.gpuProcessRestarted"
    };
    let windowless = crate::cef::windowless_pages();
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::CrashReports,
        event_name,
        serde_json::json!({
            "reason": reason,
            "restartCount": restart_count,
            "windowless": windowless,
        }),
    );

    let at_ms = next_unique_at_ms();
    let (screen, cef, recent_events) = context::snapshot();
    let entry = HelperCrashRecord {
        at_ms,
        version: system::APP_VERSION.to_string(),
        commit: system::build_commit().map(str::to_string),
        os: String::new(),
        uptime_ms: crate::support_logs::ms_since_launch(),
        helper: HelperKind::Gpu,
        reason: reason.to_string(),
        status_code: None,
        error_code: None,
        restart_count: Some(restart_count),
        windowless,
        screen,
        cef,
        recent_events,
        signal: None,
        stack: Vec::new(),
    };
    let _ = worker_sender().try_send(WorkerMessage::Record(entry));
    #[cfg(target_os = "linux")]
    linux_enrich::schedule(at_ms);
}

fn read_records_from(path: &Path) -> Vec<HelperCrashRecord> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_records_atomic(path: &Path, records: &[HelperCrashRecord]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(records).map_err(std::io::Error::other)?;
    let tmp_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| format!(".{name}.tmp"))
        .unwrap_or_else(|| ".helper-crashes.json.tmp".to_string());
    let tmp_path = path.with_file_name(tmp_name);
    record::write_private(&tmp_path, &text)?;
    fs::rename(&tmp_path, path)
}

fn save_helper_crash_to(path: &Path, record: HelperCrashRecord) -> std::io::Result<()> {
    let mut records = read_records_from(path);
    records.insert(0, record);
    records.truncate(HELPER_CRASH_MAX_ENTRIES);
    write_records_atomic(path, &records)
}

fn enrich_helper_crash_in(
    path: &Path,
    at_ms: u64,
    summary: HelperDumpSummary,
) -> std::io::Result<bool> {
    if summary.signal.is_none() && summary.stack.is_empty() {
        return Ok(false);
    }
    let mut records = read_records_from(path);
    let Some(entry) = records.iter_mut().find(|entry| entry.at_ms == at_ms) else {
        return Ok(false);
    };
    if entry.signal.is_none() {
        entry.signal = summary.signal;
    }
    if entry.stack.is_empty() {
        entry.stack = summary.stack;
    }
    write_records_atomic(path, &records)?;
    Ok(true)
}

fn sanitize_signal(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '(' | ')' | '-' | '_'))
        .take(HELPER_SIGNAL_MAX_CHARS)
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

fn sanitize_ascii_token(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_graphic() && !matches!(c, '/' | '\\'))
        .take(max_chars)
        .collect()
}

/// Turns one `coredumpctl info` stack frame line (`#0  0x00007f... sym (/opt/ghostex/libcef.so + 0x1234)`)
/// into a compact path-free frame (`#0 sym (libcef.so + 0x1234)`). Never keeps directory paths or
/// non-ASCII/control characters.
fn sanitize_coredump_frame(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('#') {
        return None;
    }
    let (index_raw, rest) = trimmed.split_once(char::is_whitespace)?;
    let index = sanitize_ascii_token(index_raw, 8);
    if !index.starts_with('#') || index.len() < 2 {
        return None;
    }
    let rest = rest.trim_start();
    // Split trailing `(<module> + <offset>)` or `(<module>)` when present.
    let (head, tail_paren) = match rest.rfind('(') {
        Some(pos) if rest.ends_with(')') => {
            (rest[..pos].trim(), Some(&rest[pos + 1..rest.len() - 1]))
        }
        _ => (rest, None),
    };

    // Drop the leading ASLR instruction pointer (`0x...`) from `head`.
    let mut head_parts = head.split_whitespace();
    let first = head_parts.next().unwrap_or_default();
    let symbol_raw = if first.starts_with("0x") || first.starts_with("0X") {
        head_parts.collect::<Vec<_>>().join(" ")
    } else {
        head.to_string()
    };
    let symbol = if symbol_raw.trim().eq_ignore_ascii_case("n/a") {
        String::new()
    } else {
        sanitize_ascii_token(&symbol_raw, HELPER_SYMBOL_MAX_CHARS)
    };

    let module_part = tail_paren.and_then(|inside| {
        let inside = inside.trim();
        let (mod_path, offset) = match inside.split_once(" + ") {
            Some((left, right)) => (left.trim(), Some(right.trim())),
            None => (inside, None),
        };
        // Keep only the basename (strip every `/` and `\` directory prefix).
        let basename = mod_path.rsplit(['/', '\\']).next().unwrap_or(mod_path);
        let module = sanitize_ascii_token(basename, HELPER_MODULE_MAX_CHARS);
        if module.is_empty() {
            return None;
        }
        match offset
            .map(|off| sanitize_ascii_token(off, 24))
            .filter(|off| !off.is_empty())
        {
            Some(off) => Some(format!("({module} + {off})")),
            None => Some(format!("({module})")),
        }
    });

    let mut out = index;
    if !symbol.is_empty() && symbol != "n/a" {
        out.push(' ');
        out.push_str(&symbol);
    }
    if let Some(module) = module_part {
        out.push(' ');
        out.push_str(&module);
    }
    if out.len() <= index_raw.len() {
        return None;
    }
    Some(out.chars().take(HELPER_FRAME_MAX_CHARS).collect())
}

/// Extracts ONLY `Signal:` and up to [`HELPER_STACK_MAX_FRAMES`] sanitized frames from the first
/// crashing thread's stack trace in `coredumpctl info` output. Discards executable paths, command
/// lines, hostnames, PIDs, UIDs, units, storage paths, and every other field.
fn parse_coredumpctl_info(output: &str) -> HelperDumpSummary {
    let mut summary = HelperDumpSummary::default();
    let mut in_first_stack = false;
    let mut captured_stack = false;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if summary.signal.is_none()
            && let Some(sig) = trimmed.strip_prefix("Signal:")
        {
            summary.signal = sanitize_signal(sig);
            continue;
        }
        if !captured_stack && trimmed.starts_with("Stack trace of thread ") {
            in_first_stack = true;
            continue;
        }
        if in_first_stack {
            if trimmed.starts_with('#') {
                if summary.stack.len() < HELPER_STACK_MAX_FRAMES
                    && let Some(frame) = sanitize_coredump_frame(trimmed)
                {
                    summary.stack.push(frame);
                }
            } else {
                in_first_stack = false;
                captured_stack = true;
            }
        }
    }
    summary
}

#[cfg(target_os = "linux")]
mod linux_enrich {
    use super::{HelperDumpSummary, WorkerMessage, parse_coredumpctl_info, worker_sender};
    use std::io::Read;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const ENRICH_DELAY: Duration = Duration::from_millis(1500);
    const COREDUMPCTL_TIMEOUT: Duration = Duration::from_secs(5);
    static ENRICH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

    struct ClearInFlight;
    impl Drop for ClearInFlight {
        fn drop(&mut self) {
            ENRICH_IN_FLIGHT.store(false, Ordering::Release);
        }
    }

    pub(super) fn schedule(at_ms: u64) {
        if ENRICH_IN_FLIGHT.swap(true, Ordering::AcqRel) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("helper-crash-enrich".to_string())
            .spawn(move || {
                let _guard = ClearInFlight;
                std::thread::sleep(ENRICH_DELAY);
                let Some(helper_exe) = helper_executable_path() else {
                    return;
                };
                let Some(summary) = query_coredumpctl(&helper_exe) else {
                    return;
                };
                if summary.signal.is_none() && summary.stack.is_empty() {
                    return;
                }
                let _ = worker_sender().try_send(WorkerMessage::Enrich { at_ms, summary });
            });
        if spawned.is_err() {
            ENRICH_IN_FLIGHT.store(false, Ordering::Release);
        }
    }

    fn helper_executable_path() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let helper = exe.parent()?.join("ghostex-gpui-cef-helper");
        Some(std::fs::canonicalize(&helper).unwrap_or(helper))
    }

    fn query_coredumpctl(helper_exe: &PathBuf) -> Option<HelperDumpSummary> {
        let mut child = Command::new("coredumpctl")
            .arg("info")
            .arg("--no-pager")
            .arg("--quiet")
            .arg("-1")
            .arg("--since=-30s")
            .arg(helper_exe)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        // Drain stdout on a short-lived reader thread so a verbose dump cannot fill the pipe buffer.
        let mut stdout = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            // Cap read at 128 KiB: signal + first thread trace always appear near the top.
            let _ = (&mut stdout).take(128 * 1024).read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        });

        let deadline = Instant::now() + COREDUMPCTL_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        if !status.success() {
            return None;
        }
        let text = reader.join().ok()?;
        Some(parse_coredumpctl_info(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(at_ms: u64, helper: HelperKind, reason: &str) -> HelperCrashRecord {
        HelperCrashRecord {
            at_ms,
            version: "14.4.0".to_string(),
            commit: Some("abc1234".to_string()),
            os: "Arch Linux".to_string(),
            uptime_ms: 12_345,
            helper,
            reason: reason.to_string(),
            status_code: Some(2),
            error_code: Some(11),
            restart_count: None,
            windowless: true,
            screen: Some("Browser view, keyboard in a browser pane".to_string()),
            cef: Some("phase contextInitialized".to_string()),
            recent_events: vec!["12:00:00 gpui.cefRuntime.ready".to_string()],
            signal: None,
            stack: Vec::new(),
        }
    }

    #[test]
    fn ring_buffer_caps_at_twenty_newest_first_and_enriches_by_timestamp() {
        let dir =
            std::env::temp_dir().join(format!("ghostex-helper-crash-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("helper-crashes.json");

        for i in 1..=25u64 {
            save_helper_crash_to(
                &path,
                sample_record(1000 + i, HelperKind::Renderer, "processCrashed"),
            )
            .unwrap();
        }

        let updated = enrich_helper_crash_in(
            &path,
            1025,
            HelperDumpSummary {
                signal: Some("11 (SEGV)".to_string()),
                stack: vec!["#0 crash_fn (libcef.so + 0x1234)".to_string()],
            },
        )
        .unwrap();
        assert!(updated);

        let saved = read_records_from(&path);
        assert_eq!(saved.len(), HELPER_CRASH_MAX_ENTRIES);
        assert_eq!(saved[0].at_ms, 1025);
        assert_eq!(saved[0].signal.as_deref(), Some("11 (SEGV)"));
        assert_eq!(saved[0].stack, vec!["#0 crash_fn (libcef.so + 0x1234)"]);
        assert_eq!(saved.last().unwrap().at_ms, 1006);

        let metadata = fs::metadata(&path).unwrap();
        assert!(metadata.len() < 32 * 1024);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn coredumpctl_parser_keeps_only_signal_and_path_free_first_thread_frames() {
        let sample = r#"           PID: 424242 (ghostex-gpui-ce)
           UID: 1000 (alice)
           GID: 1000 (alice)
        Signal: 11 (SEGV)
     Timestamp: Sun 2026-12-27 20:00:00 +04 (2s ago)
  Command Line: /home/alice/secret/ghostex-gpui-cef-helper --type=renderer --user-data-dir=/home/alice/private-token https://private.example.com/secret
    Executable: /home/alice/secret/ghostex-gpui-cef-helper
 Control Group: /user.slice/user-1000.slice
      Hostname: alice-workstation
       Storage: /var/lib/systemd/coredump/core.ghostex.1000.zst (present)
       Message: Process 424242 (ghostex-gpui-ce) of user 1000 dumped core.

                Stack trace of thread 424242:
                #0  0x00007f9912345678 blink::Document::Crash (/opt/ghostex/libcef.so + 0x89abcd)
                #1  0x000055aa00001234 n/a (/home/alice/secret/ghostex-gpui-cef-helper + 0x4200)
                #2  0x00007f8811112222 __libc_start_call_main (libc.so.6 + 0x276c1)

                Stack trace of thread 424243:
                #0  0x00007f8811113333 syscall (libc.so.6 + 0x99999)
"#;

        let parsed = parse_coredumpctl_info(sample);
        assert_eq!(parsed.signal.as_deref(), Some("11 (SEGV)"));
        assert_eq!(
            parsed.stack,
            vec![
                "#0 blink::Document::Crash (libcef.so + 0x89abcd)",
                "#1 (ghostex-gpui-cef-helper + 0x4200)",
                "#2 __libc_start_call_main (libc.so.6 + 0x276c1)",
            ]
        );
        let joined = format!("{:?} {:?}", parsed.signal, parsed.stack);
        assert!(!joined.contains("alice"));
        assert!(!joined.contains("secret"));
        assert!(!joined.contains("private.example.com"));
        assert!(!joined.contains("/opt/"));
        assert!(!joined.contains("syscall"));
    }
}
