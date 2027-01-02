//! The clock, the timezone and the random source, which the chat host reads and the core never does.
//!
//! One of three files `apps/gpui-web/src/app/gx_chat/` replaces with a browser twin (with
//! `worker.rs` and `storage_backend.rs`); every other file of this folder is compiled by both apps.

/// Milliseconds since the Unix epoch.
pub(super) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}

/// Minutes east of UTC on this computer right now.
pub(super) fn utc_offset_minutes() -> i32 {
    chrono::Local::now().offset().local_minus_utc() / 60
}

/// Sixteen bytes from the OS random source a v4 UUID uses.
pub(crate) fn random_bytes() -> [u8; 16] {
    uuid::Uuid::new_v4().into_bytes()
}

/// A fresh v4 UUID in its canonical spelling, which is what `crypto.randomUUID()` gives.
pub(super) fn uuid_v4() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Gets the colours of the code in new rows ready before they are drawn.
///
/// CDXC:SessionChat 2026-12-27 WHY: a language's colouring rules are compiled the first time code in it is drawn, which held the window for up to 50 ms: a chat stopped for a moment whenever a scroll reached the first block of Rust or TypeScript. The rows pass here before the view has them, so a thread compiles the rules meanwhile. Only the languages a chat really has: all of them would cost memory nobody uses.
pub(super) fn prepare_code(rows: &ghostex_gx_chat_core::ItemsSplice) {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};
    static SEEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    /// More names than there are languages: past it, what comes is made up.
    const MOST: usize = 200;

    let mut found = HashSet::new();
    ghostex_gx_chat_core::transcript::code_languages::collect(&rows.items, &mut found);
    {
        let mut seen = SEEN.lock().unwrap_or_else(|seen| seen.into_inner());
        found.retain(|name| seen.len() < MOST && seen.insert(name.clone()));
    }
    if found.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("code-colours".into())
        .spawn(move || crate::app::native_docs::code_grammars::prepare(found));
}

/// How this computer writes dates and times, for the chat's timestamps (GitHub #1417).
///
/// The date's order and separator are read from the OS at most once a minute, so a changed region
/// shows within a minute without the chat reading the OS on every turn; day/month when the OS
/// answers nothing. The time of day is as Settings > General > Time format says, read each time, so
/// a change there shows at once (CDXC:TimeFormat 2026-12-31 in packages/i18n/src/clock.rs).
pub(crate) fn clock_format() -> ghostex_gx_chat_core::ClockFormat {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, ghostex_gx_chat_core::ClockFormat)>> = Mutex::new(None);
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let cached = {
        let cache = CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache
    };
    struct RefreshGuard(&'static AtomicBool);
    impl Drop for RefreshGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    if let Some((read_at, format)) = cached {
        if read_at.elapsed() >= Duration::from_secs(60) && !REFRESHING.swap(true, Ordering::AcqRel)
        {
            if std::thread::Builder::new()
                .name("ghostex-clock-format".into())
                .spawn(|| {
                    let _guard = RefreshGuard(&REFRESHING);
                    let next = os_clock_format().unwrap_or_default();
                    let mut cache = CACHE
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *cache = Some((Instant::now(), next));
                })
                .is_err()
            {
                REFRESHING.store(false, Ordering::Release);
            }
        }
        return format.with_time_from_settings();
    }
    let format = os_clock_format().unwrap_or_default();
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *cache = Some((Instant::now(), format));
    format.with_time_from_settings()
}

/// macOS: the region and the Date & Time overrides in the global preferences, the keys the
/// system's own formatters read (`AppleLocale`, `AppleICUForce24HourTime`,
/// `AppleICUForce12HourTime`, and a custom short date in `AppleICUDateFormatStrings`).
#[cfg(target_os = "macos")]
fn os_clock_format() -> Option<ghostex_gx_chat_core::ClockFormat> {
    use ghostex_gx_chat_core::ClockFormat;
    let path = std::path::Path::new(&std::env::var_os("HOME")?)
        .join("Library/Preferences/.GlobalPreferences.plist");
    let prefs = plist::Value::from_file(path).ok()?;
    let prefs = prefs.as_dictionary()?;
    let flag = |key: &str| {
        prefs.get(key).is_some_and(|value| {
            value.as_boolean().unwrap_or(false)
                || value.as_signed_integer().is_some_and(|number| number != 0)
                || value
                    .as_string()
                    .is_some_and(|text| text == "1" || text == "true")
        })
    };
    let short = |key: &str| {
        prefs
            .get(key)
            .and_then(plist::Value::as_dictionary)
            .and_then(|patterns| patterns.get("1"))
            .and_then(plist::Value::as_string)
            .unwrap_or_default()
            .to_string()
    };
    let locale = prefs
        .get("AppleLocale")
        .and_then(plist::Value::as_string)
        .map(ClockFormat::for_locale)
        .unwrap_or_default();
    let mut format = ClockFormat::from_patterns(
        &short("AppleICUDateFormatStrings"),
        &short("AppleICUTimeFormatStrings"),
        locale,
    );
    if flag("AppleICUForce24HourTime") {
        format.hour24 = true;
    } else if flag("AppleICUForce12HourTime") {
        format.hour24 = false;
    }
    Some(format)
}

/// Linux: the C library's date and time patterns for this process's `LC_TIME` (`locale d_fmt
/// t_fmt`), which is what the desktop's region setting writes.
#[cfg(target_os = "linux")]
fn os_clock_format() -> Option<ghostex_gx_chat_core::ClockFormat> {
    use ghostex_gx_chat_core::ClockFormat;
    let name = ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())?;
    // The C locale's month-first, 24-hour patterns are nobody's region.
    if matches!(name.as_str(), "C" | "POSIX") || name.starts_with("C.") {
        return None;
    }
    let output = crate::bounded_command::timed(
        std::process::Command::new("locale").args(["d_fmt", "t_fmt"]),
        None,
        std::time::Duration::from_secs(2),
        4096,
    )
    .ok()
    .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let (date, time) = (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    );
    Some(ClockFormat::from_patterns(
        date,
        time,
        ClockFormat::for_locale(&name),
    ))
}

/// Windows: the short date and short time the Region settings store for this user.
#[cfg(target_os = "windows")]
fn os_clock_format() -> Option<ghostex_gx_chat_core::ClockFormat> {
    use ghostex_gx_chat_core::ClockFormat;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let read = |name: &str| -> Option<String> {
        let key: Vec<u16> = "Control Panel\\International\0".encode_utf16().collect();
        let value: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buffer = vec![0u16; 256];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: the buffer and its size in bytes describe the same allocation, and both names
        // are NUL-terminated.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buffer[..end]))
    };
    let locale = read("LocaleName")
        .map(|name| ClockFormat::for_locale(&name))
        .unwrap_or_default();
    Some(ClockFormat::from_patterns(
        &read("sShortDate").unwrap_or_default(),
        &read("sShortTime")
            .or_else(|| read("sTimeFormat"))
            .unwrap_or_default(),
        locale,
    ))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn os_clock_format() -> Option<ghostex_gx_chat_core::ClockFormat> {
    None
}
