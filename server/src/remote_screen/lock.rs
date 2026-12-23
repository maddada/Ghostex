//! Cross-platform host lock-screen detection and verified lock-on-end execution.
//!
//! Viewers see a clean locked state instead of a black/frozen frame, agent input is refused while
//! the screen is locked, and a lock-on-end request only reports `Locked` after `is_screen_locked()`
//! actually observes the locked state.

use std::time::{Duration, Instant};

use ghostex_gx_protocol::remote_screen::RemoteScreenLockStatus;

/// How long [`lock_screen_and_verify`] polls [`is_screen_locked`] after invoking the OS lock API.
const LOCK_VERIFY_TIMEOUT: Duration = Duration::from_secs(3);
const LOCK_VERIFY_POLL: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LockResult {
    pub(crate) status: RemoteScreenLockStatus,
    pub(crate) locked: bool,
    pub(crate) error: Option<String>,
}

/// Returns `true` when this computer's interactive session is currently locked (or, on Windows,
/// switched to the Winlogon/UAC secure desktop).
pub(crate) fn is_screen_locked() -> bool {
    #[cfg(test)]
    if let Some(forced) = test_locked_override() {
        return forced;
    }
    #[cfg(target_os = "linux")]
    {
        linux_screen_locked()
    }
    #[cfg(target_os = "macos")]
    {
        macos_screen_locked()
    }
    #[cfg(windows)]
    {
        windows_screen_locked()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        false
    }
}

/// [`is_screen_locked`] from async code: on Linux it runs short commands.
pub(crate) async fn is_screen_locked_off_thread() -> bool {
    #[cfg(test)]
    if let Some(forced) = test_locked_override() {
        return forced;
    }
    tokio::task::spawn_blocking(is_screen_locked)
        .await
        .unwrap_or(false)
}

#[cfg(test)]
thread_local! {
    static TEST_LOCKED_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn test_locked_override() -> Option<bool> {
    if let Some(forced) = TEST_LOCKED_OVERRIDE.with(std::cell::Cell::get) {
        return Some(forced);
    }
    match std::env::var("GX_TEST_SCREEN_LOCKED").ok().as_deref() {
        Some("1" | "true") => Some(true),
        Some("0" | "false") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) struct TestLockOverrideGuard {
    previous: Option<bool>,
}

#[cfg(test)]
impl Drop for TestLockOverrideGuard {
    fn drop(&mut self) {
        TEST_LOCKED_OVERRIDE.with(|cell| cell.set(self.previous));
    }
}

/// Overrides [`is_screen_locked`] on the current test thread until the returned guard drops, so
/// unit tests stay deterministic whether the developer's machine is currently locked or unlocked.
#[cfg(test)]
pub(crate) fn set_test_locked_override(locked: bool) -> TestLockOverrideGuard {
    let previous = TEST_LOCKED_OVERRIDE.with(|cell| cell.replace(Some(locked)));
    TestLockOverrideGuard { previous }
}

/// Locks this computer's screen and waits up to [`LOCK_VERIFY_TIMEOUT`] for [`is_screen_locked`]
/// to confirm that the screen actually locked. Blocking: run via `spawn_blocking`.
pub(crate) fn lock_screen_and_verify() -> LockResult {
    // On Windows an administrator prompt or a screen saver also reads as locked, so the lock is
    // always asked for there and the reading only confirms it.
    #[cfg(windows)]
    if let Err(error) = windows_lock_screen() {
        return LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(error),
        };
    }
    lock_and_verify_with(
        trigger_os_lock,
        is_screen_locked,
        LOCK_VERIFY_TIMEOUT,
        LOCK_VERIFY_POLL,
    )
}

fn lock_and_verify_with<T, C>(
    trigger: T,
    mut check_locked: C,
    timeout: Duration,
    poll: Duration,
) -> LockResult
where
    T: FnOnce() -> Result<(), String>,
    C: FnMut() -> bool,
{
    if check_locked() {
        return LockResult {
            status: RemoteScreenLockStatus::AlreadyLocked,
            locked: true,
            error: None,
        };
    }
    if let Err(err) = trigger() {
        if check_locked() {
            return LockResult {
                status: RemoteScreenLockStatus::Locked,
                locked: true,
                error: None,
            };
        }
        return LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(err),
        };
    }
    let deadline = Instant::now() + timeout;
    loop {
        if check_locked() {
            return LockResult {
                status: RemoteScreenLockStatus::Locked,
                locked: true,
                error: None,
            };
        }
        let now = Instant::now();
        if now >= deadline {
            return LockResult {
                status: RemoteScreenLockStatus::Unknown,
                locked: false,
                error: Some(
                    "Lock was requested, but this computer did not confirm it is locked."
                        .to_string(),
                ),
            };
        }
        std::thread::sleep(poll.min(deadline - now));
    }
}

fn trigger_os_lock() -> Result<(), String> {
    // A test must never lock the screen of whoever runs it.
    if cfg!(test) {
        return Err("Tests never lock the screen.".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        macos_lock_screen()
    }
    #[cfg(target_os = "linux")]
    {
        linux_lock_screen()
    }
    #[cfg(windows)]
    {
        windows_lock_screen()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err("Locking the screen is not supported on this platform.".to_string())
    }
}

#[cfg(target_os = "linux")]
fn linux_screen_locked() -> bool {
    linux::locked()
}

#[cfg(target_os = "linux")]
fn linux_lock_screen() -> Result<(), String> {
    linux::lock()
}

/// CDXC:RemoteScreen 2026-12-23 WHY: gxserver's own `XDG_SESSION_ID` is often not the desktop's (it may have been started over SSH or outlive a login), and `loginctl lock-session` answers success although nothing listens for it: on Omarchy the screen stayed open while Ghostex said it had asked for the lock. So the graphical login session is looked up, a lock counts only when it is seen, and the desktop's own locker runs when logind's request changed nothing.
/// logind's `LockedHint` is set by GNOME and KDE only; elsewhere a running lock program says it, and on Hyprland the compositor (Omarchy's lock has no process of its own).
#[cfg(target_os = "linux")]
mod linux {
    use std::os::unix::fs::MetadataExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use crate::platform::linux_desktop_env::{get, systemd_user_environment};
    use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};

    const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
    /// How long logind's request may take to lock before the desktop's own locker is run.
    const LOGIND_WAIT: Duration = Duration::from_millis(1200);

    const LOCK_PROGRAMS: &[&str] = &[
        "hyprlock",
        "swaylock",
        "gtklock",
        "waylock",
        "i3lock",
        "xsecurelock",
        "kscreenlocker_g",
    ];

    /// The lockers a desktop without a logind listener comes with, most specific first.
    const LOCKERS: &[&[&str]] = &[
        &["omarchy-system-lock"],
        &["hyprlock"],
        &["swaylock", "-f"],
        &["xdg-screensaver", "lock"],
    ];

    type Environment = Vec<(String, String)>;

    fn answer(mut command: Command, environment: &Environment) -> Option<String> {
        command.envs(environment.iter().map(|(key, value)| (key, value)));
        let limits = RunLimits {
            timeout: COMMAND_TIMEOUT,
            stdin: None,
            stdout: Keep::Head(256 * 1024),
            stderr: Keep::Head(0),
        };
        run_bounded(command, limits)
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    }

    /// The user's graphical login session.
    fn desktop_session(environment: &Environment) -> Option<String> {
        let uid = unsafe { libc::getuid() }.to_string();
        let mut command = background_command("loginctl");
        command.args(["show-user", &uid, "-p", "Display", "--value"]);
        answer(command, &Vec::new())
            .or_else(|| get(environment, "XDG_SESSION_ID").map(str::to_string))
            .or_else(|| std::env::var("XDG_SESSION_ID").ok())
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
    }

    fn lock_program_runs() -> bool {
        let uid = unsafe { libc::getuid() };
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit()))
            })
            .any(|entry| {
                std::fs::read_to_string(entry.path().join("comm"))
                    .is_ok_and(|comm| LOCK_PROGRAMS.contains(&comm.trim()))
                    && entry.metadata().is_ok_and(|meta| meta.uid() == uid)
            })
    }

    /// Hyprland names the session lock among the reasons a monitor can't show one window alone.
    fn hyprland_locked(environment: &Environment) -> bool {
        if get(environment, "HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            return false;
        }
        let mut command = background_command("hyprctl");
        command.args(["-j", "monitors"]);
        answer(command, environment)
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|monitors| {
                monitors.as_array().is_some_and(|monitors| {
                    monitors.iter().any(|monitor| {
                        monitor["solitaryBlockedBy"]
                            .as_array()
                            .is_some_and(|reasons| reasons.iter().any(|reason| reason == "LOCK"))
                    })
                })
            })
    }

    pub(super) fn locked() -> bool {
        if lock_program_runs() {
            return true;
        }
        let environment = systemd_user_environment().unwrap_or_default();
        let hinted = desktop_session(&environment).is_some_and(|session| {
            let mut command = background_command("loginctl");
            command.args(["show-session", &session, "-p", "LockedHint", "--value"]);
            answer(command, &Vec::new()).as_deref() == Some("yes")
        });
        hinted || hyprland_locked(&environment)
    }

    fn becomes_locked(within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            if locked() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    pub(super) fn lock() -> Result<(), String> {
        let environment = systemd_user_environment().unwrap_or_default();
        if let Some(session) = desktop_session(&environment) {
            let mut command = background_command("loginctl");
            command.args(["lock-session", &session]);
            let _ = answer(command, &Vec::new());
            if becomes_locked(LOGIND_WAIT) {
                return Ok(());
            }
        }
        let path = get(&environment, "PATH")
            .map(str::to_string)
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();
        for locker in LOCKERS {
            let Some(program) = std::env::split_paths(&path)
                .map(|folder| folder.join(locker[0]))
                .find(|program| program.is_file())
            else {
                continue;
            };
            let mut command = background_command(program);
            command
                .args(&locker[1..])
                .envs(environment.iter().map(|(key, value)| (key, value)))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // A locker may run for as long as the screen is locked: it is not waited for here.
            if let Ok(mut child) = command.spawn() {
                let _ = std::thread::Builder::new()
                    .name("gx-screen-locker".to_string())
                    .spawn(move || child.wait());
                return Ok(());
            }
        }
        Err("This desktop has no screen locker Ghostex knows.".to_string())
    }
}

#[cfg(target_os = "macos")]
fn macos_screen_locked() -> bool {
    if let Some(locked) = macos_screen_locked_via_cg_session() {
        return locked;
    }
    macos_screen_locked_via_ioreg_plist().unwrap_or(false)
}

#[cfg(target_os = "macos")]
struct CgSessionApi {
    copy_current_dict: unsafe extern "C" fn() -> *const libc::c_void,
    dict_get_value:
        unsafe extern "C" fn(*const libc::c_void, *const libc::c_void) -> *const libc::c_void,
    string_from_cstr:
        unsafe extern "C" fn(*const libc::c_void, *const libc::c_char, u32) -> *const libc::c_void,
    get_type_id: unsafe extern "C" fn(*const libc::c_void) -> usize,
    bool_type_id: unsafe extern "C" fn() -> usize,
    bool_value: unsafe extern "C" fn(*const libc::c_void) -> u8,
    number_type_id: unsafe extern "C" fn() -> usize,
    number_value: unsafe extern "C" fn(*const libc::c_void, isize, *mut libc::c_void) -> u8,
    cf_release: unsafe extern "C" fn(*const libc::c_void),
}

#[cfg(target_os = "macos")]
fn cg_session_api() -> Option<&'static CgSessionApi> {
    use std::ffi::CString;
    use std::sync::OnceLock;

    static API: OnceLock<Option<CgSessionApi>> = OnceLock::new();
    API.get_or_init(|| {
        const CG_FRAMEWORK: &str = "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics";
        const CF_FRAMEWORK: &str =
            "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
        let cg_path = CString::new(CG_FRAMEWORK).ok()?;
        let cf_path = CString::new(CF_FRAMEWORK).ok()?;
        // SAFETY: System frameworks are opened once with valid NUL-terminated paths and kept
        // resident for the lifetime of the process; every looked-up symbol matches Apple's C ABI.
        unsafe {
            let cg = libc::dlopen(cg_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            let cf = libc::dlopen(cf_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            if cg.is_null() || cf.is_null() {
                return None;
            }
            macro_rules! load_sym {
                ($handle:expr, $name:literal, $ty:ty) => {{
                    let sym_c = CString::new($name).ok()?;
                    let ptr = libc::dlsym($handle, sym_c.as_ptr());
                    if ptr.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut libc::c_void, $ty>(ptr)
                }};
            }
            Some(CgSessionApi {
                copy_current_dict: load_sym!(
                    cg,
                    "CGSessionCopyCurrentDictionary",
                    unsafe extern "C" fn() -> *const libc::c_void
                ),
                dict_get_value: load_sym!(
                    cf,
                    "CFDictionaryGetValue",
                    unsafe extern "C" fn(
                        *const libc::c_void,
                        *const libc::c_void,
                    ) -> *const libc::c_void
                ),
                string_from_cstr: load_sym!(
                    cf,
                    "CFStringCreateWithCString",
                    unsafe extern "C" fn(
                        *const libc::c_void,
                        *const libc::c_char,
                        u32,
                    ) -> *const libc::c_void
                ),
                get_type_id: load_sym!(
                    cf,
                    "CFGetTypeID",
                    unsafe extern "C" fn(*const libc::c_void) -> usize
                ),
                bool_type_id: load_sym!(cf, "CFBooleanGetTypeID", unsafe extern "C" fn() -> usize),
                bool_value: load_sym!(
                    cf,
                    "CFBooleanGetValue",
                    unsafe extern "C" fn(*const libc::c_void) -> u8
                ),
                number_type_id: load_sym!(cf, "CFNumberGetTypeID", unsafe extern "C" fn() -> usize),
                number_value: load_sym!(
                    cf,
                    "CFNumberGetValue",
                    unsafe extern "C" fn(*const libc::c_void, isize, *mut libc::c_void) -> u8
                ),
                cf_release: load_sym!(cf, "CFRelease", unsafe extern "C" fn(*const libc::c_void)),
            })
        }
    })
    .as_ref()
}

/// Queries macOS's in-process CoreGraphics session dictionary (`CGSessionCopyCurrentDictionary`).
/// Returns `None` when no Aqua GUI session is attached to the calling process (falling back to
/// `ioreg -n Root -d1 -a` plist parsing).
#[cfg(target_os = "macos")]
fn macos_screen_locked_via_cg_session() -> Option<bool> {
    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const CF_NUMBER_SINT64_TYPE: isize = 4;

    let api = cg_session_api()?;
    // SAFETY: `copy_current_dict` returns an owned `CFDictionaryRef` (or NULL). We release both
    // the dictionary and every temporary `CFStringRef` key before returning.
    unsafe {
        let dict = (api.copy_current_dict)();
        if dict.is_null() {
            return None;
        }
        let read_bool = |key_bytes: &[u8]| -> Option<bool> {
            let key = (api.string_from_cstr)(
                std::ptr::null(),
                key_bytes.as_ptr() as *const libc::c_char,
                CF_STRING_ENCODING_UTF8,
            );
            if key.is_null() {
                return None;
            }
            let val = (api.dict_get_value)(dict, key);
            (api.cf_release)(key);
            if val.is_null() {
                return None;
            }
            let tid = (api.get_type_id)(val);
            if tid == (api.bool_type_id)() {
                return Some((api.bool_value)(val) != 0);
            }
            if tid == (api.number_type_id)() {
                let mut n: i64 = 0;
                let ok = (api.number_value)(
                    val,
                    CF_NUMBER_SINT64_TYPE,
                    (&mut n as *mut i64).cast::<libc::c_void>(),
                );
                if ok != 0 {
                    return Some(n != 0);
                }
            }
            None
        };

        let screen_locked = read_bool(b"CGSSessionScreenIsLocked\0");
        let on_console = read_bool(b"kCGSSessionOnConsoleKey\0");
        (api.cf_release)(dict);

        if screen_locked == Some(true) || on_console == Some(false) {
            Some(true)
        } else {
            Some(false)
        }
    }
}

/// Fallback macOS lock check using Apple's structured XML plist output (`ioreg -n Root -d1 -a`),
/// independent of human-readable text formatting or whitespace.
#[cfg(target_os = "macos")]
fn macos_screen_locked_via_ioreg_plist() -> Option<bool> {
    let output = std::process::Command::new("ioreg")
        .args(["-n", "Root", "-d1", "-a"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let xml = String::from_utf8_lossy(&output.stdout);
    // SAFETY: `geteuid()` is always safe to call on Unix.
    let uid = unsafe { libc::geteuid() };
    parse_macos_ioreg_plist_locked(&xml, Some(uid))
}

/// Parses `ioreg -n Root -d1 -a` XML plist output and determines whether the active macOS console
/// session (preferring `current_uid` when present, otherwise the `kCGSSessionOnConsoleKey` entry)
/// is locked.
#[cfg(any(target_os = "macos", test))]
fn parse_macos_ioreg_plist_locked(xml: &str, current_uid: Option<u32>) -> Option<bool> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options).ok()?;
    let plist = doc
        .root()
        .children()
        .find(|n| n.is_element() && n.has_tag_name("plist"))?;
    let top = plist.children().find(|n| n.is_element())?;
    let root_dict = if top.has_tag_name("dict") {
        top
    } else if top.has_tag_name("array") {
        top.children()
            .find(|n| n.is_element() && n.has_tag_name("dict"))?
    } else {
        return None;
    };

    let console_users =
        plist_dict_value(root_dict, "IOConsoleUsers").filter(|n| n.has_tag_name("array"))?;

    struct ConsoleUser {
        uid: Option<u32>,
        on_console: Option<bool>,
        screen_locked: Option<bool>,
    }

    let mut users = Vec::new();
    for entry in console_users
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("dict"))
    {
        users.push(ConsoleUser {
            uid: plist_dict_value(entry, "kCGSSessionUserIDKey").and_then(plist_u32),
            on_console: plist_dict_value(entry, "kCGSSessionOnConsoleKey").and_then(plist_bool),
            screen_locked: plist_dict_value(entry, "CGSSessionScreenIsLocked").and_then(plist_bool),
        });
    }

    if users.is_empty() {
        return Some(false);
    }

    if let Some(uid) = current_uid {
        if let Some(mine) = users.iter().find(|u| u.uid == Some(uid)) {
            return Some(mine.screen_locked == Some(true) || mine.on_console == Some(false));
        }
    }

    let active = users
        .iter()
        .find(|u| u.on_console == Some(true))
        .unwrap_or(&users[0]);
    Some(active.screen_locked == Some(true))
}

#[cfg(any(target_os = "macos", test))]
fn plist_dict_value<'a, 'input>(
    dict: roxmltree::Node<'a, 'input>,
    target_key: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    let mut children = dict.children().filter(|n| n.is_element());
    while let Some(key_node) = children.next() {
        let value_node = children.next()?;
        if key_node.has_tag_name("key") && key_node.text().map(str::trim) == Some(target_key) {
            return Some(value_node);
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn plist_bool(node: roxmltree::Node<'_, '_>) -> Option<bool> {
    if node.has_tag_name("true") {
        Some(true)
    } else if node.has_tag_name("false") {
        Some(false)
    } else if node.has_tag_name("integer") {
        node.text()?.trim().parse::<i64>().ok().map(|n| n != 0)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn plist_u32(node: roxmltree::Node<'_, '_>) -> Option<u32> {
    if node.has_tag_name("integer") {
        node.text()?.trim().parse::<u32>().ok()
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn resolve_macos_lock_fn() -> Result<unsafe extern "C" fn(), String> {
    use std::ffi::CString;

    const LOGIN_FRAMEWORK: &str =
        "/System/Library/PrivateFrameworks/login.framework/Versions/Current/login";
    let path = CString::new(LOGIN_FRAMEWORK).map_err(|_| "Invalid framework path.".to_string())?;
    let sym_name =
        CString::new("SACLockScreenImmediate").map_err(|_| "Invalid symbol name.".to_string())?;
    // SAFETY: `dlopen` / `dlsym` are called with valid NUL-terminated C strings. We intentionally
    // leave the system framework loaded for the lifetime of gxserver rather than unloading a
    // system PrivateFramework.
    unsafe {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        if handle.is_null() {
            return Err("macOS login framework is unavailable on this system.".to_string());
        }
        let sym = libc::dlsym(handle, sym_name.as_ptr());
        if sym.is_null() {
            return Err("SACLockScreenImmediate is unavailable on this macOS version.".to_string());
        }
        Ok(std::mem::transmute::<
            *mut libc::c_void,
            unsafe extern "C" fn(),
        >(sym))
    }
}

/// Immediately locks the active macOS GUI session via `login.framework`'s
/// `SACLockScreenImmediate` (no root, no Accessibility prompt, does not sleep or switch users).
#[cfg(target_os = "macos")]
fn macos_lock_screen() -> Result<(), String> {
    let lock_fn = resolve_macos_lock_fn()?;
    // SAFETY: `SACLockScreenImmediate` takes no arguments and locks the current Aqua session.
    unsafe {
        lock_fn();
    }
    Ok(())
}

#[cfg(windows)]
fn windows_screen_locked() -> bool {
    use std::ffi::c_void;
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    const UOI_NAME: i32 = 2;

    unsafe extern "system" {
        fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> *mut c_void;
        fn CloseDesktop(h_desktop: *mut c_void) -> i32;
        fn GetUserObjectInformationW(
            h_obj: *mut c_void,
            n_index: i32,
            pv_info: *mut c_void,
            n_length: u32,
            lpn_length_needed: *mut u32,
        ) -> i32;
    }

    unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            // Access denied on Winlogon / UAC Secure Desktop from a standard user process.
            return true;
        }
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * 2) as u32,
            &mut needed,
        );
        CloseDesktop(desk);
        if ok == 0 {
            return true;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..len]);
        !name.eq_ignore_ascii_case("Default")
    }
}

#[cfg(windows)]
fn windows_lock_screen() -> Result<(), String> {
    unsafe extern "system" {
        fn LockWorkStation() -> i32;
    }
    // SAFETY: Standard Win32 user32 API with no arguments.
    let ok = unsafe { LockWorkStation() };
    if ok != 0 {
        Ok(())
    } else {
        Err("Windows refused LockWorkStation.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn already_locked_does_not_retrigger() {
        let called = AtomicBool::new(false);
        let result = lock_and_verify_with(
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
            || true,
            Duration::from_millis(50),
            Duration::from_millis(5),
        );
        assert!(!called.load(Ordering::SeqCst));
        assert_eq!(result.status, RemoteScreenLockStatus::AlreadyLocked);
        assert!(result.locked);
        assert!(result.error.is_none());
    }

    #[test]
    fn confirms_lock_once_os_reports_locked() {
        let checks = AtomicUsize::new(0);
        let result = lock_and_verify_with(
            || Ok(()),
            || checks.fetch_add(1, Ordering::SeqCst) >= 3,
            Duration::from_millis(200),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Locked);
        assert!(result.locked);
        assert!(result.error.is_none());
    }

    #[test]
    fn unconfirmed_lock_reports_unknown_not_locked() {
        let result = lock_and_verify_with(
            || Ok(()),
            || false,
            Duration::from_millis(30),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Unknown);
        assert!(!result.locked);
        assert!(result.error.is_some());
    }

    #[test]
    fn trigger_failure_reports_failed() {
        let result = lock_and_verify_with(
            || Err("no locker".to_string()),
            || false,
            Duration::from_millis(30),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Failed);
        assert!(!result.locked);
        assert_eq!(result.error.as_deref(), Some("no locker"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_lock_symbol_resolves_without_invoking() {
        assert!(resolve_macos_lock_fn().is_ok());
    }

    #[test]
    fn parse_macos_ioreg_plist_detects_locked_unlocked_and_multi_user_sessions() {
        let locked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>IOConsoleLocked</key><true/>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>CGSSessionScreenIsLocked</key><true/>
    <key>kCGSSessionOnConsoleKey</key><true/>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(locked_xml, Some(501)),
            Some(true)
        );
        assert_eq!(parse_macos_ioreg_plist_locked(locked_xml, None), Some(true));

        let unlocked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>kCGSSessionOnConsoleKey</key><true/>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(unlocked_xml, Some(501)),
            Some(false)
        );

        let int_locked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>CGSSessionScreenIsLocked</key><integer>1</integer>
    <key>kCGSSessionOnConsoleKey</key><integer>1</integer>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(int_locked_xml, Some(501)),
            Some(true)
        );

        // Fast User Switching: uid 501 switched off console while uid 502 is active -> 501 sees locked.
        let fus_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array>
    <dict>
      <key>kCGSSessionOnConsoleKey</key><false/>
      <key>kCGSSessionUserIDKey</key><integer>501</integer>
    </dict>
    <dict>
      <key>kCGSSessionOnConsoleKey</key><true/>
      <key>kCGSSessionUserIDKey</key><integer>502</integer>
    </dict>
  </array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(fus_xml, Some(501)),
            Some(true)
        );
        assert_eq!(
            parse_macos_ioreg_plist_locked(fus_xml, Some(502)),
            Some(false)
        );

        assert_eq!(
            parse_macos_ioreg_plist_locked("<not-plist/>", Some(501)),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_session_dict_and_ioreg_plist_agree_on_live_host() {
        let ioreg_locked = macos_screen_locked_via_ioreg_plist()
            .expect("ioreg -n Root -d1 -a must parse cleanly on macOS");
        let cg_locked = macos_screen_locked_via_cg_session();
        let live_locked = macos_screen_locked();
        if let Some(cg) = cg_locked {
            assert_eq!(
                cg, ioreg_locked,
                "CGSessionCopyCurrentDictionary ({cg}) and ioreg plist ({ioreg_locked}) must agree"
            );
            assert_eq!(live_locked, cg);
        } else {
            assert_eq!(live_locked, ioreg_locked);
        }
        // Read-only live verification when the host screen is currently locked: calling
        // lock_screen_and_verify() short-circuits at check_locked() -> AlreadyLocked without
        // invoking SACLockScreenImmediate, and authorize_screen_caller refuses with 423.
        if live_locked {
            let receipt = lock_screen_and_verify();
            assert_eq!(receipt.status, RemoteScreenLockStatus::AlreadyLocked);
            assert!(receipt.locked);
            assert!(receipt.error.is_none());

            let temp = tempfile::tempdir().unwrap();
            let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
            std::fs::create_dir_all(&paths.app_config_dir).unwrap();
            std::fs::write(
                crate::shared_settings_file::shared_settings_path(&paths),
                r#"{"remoteScreenEnabled":true}"#,
            )
            .unwrap();
            let owner = crate::security::Principal::Owner {
                device_id: "owner-mac".into(),
            };
            let err = super::super::windows::authorize_screen_caller(&paths, &owner, false, None)
                .unwrap_err();
            assert_eq!(err.0, axum::http::StatusCode::LOCKED);
            assert_eq!(err.1, "remoteScreenLocked");
        }
        eprintln!(
            "live macOS lock probe (read-only): cg_session={cg_locked:?}, ioreg_plist={ioreg_locked}, is_screen_locked={live_locked}"
        );
    }
}
