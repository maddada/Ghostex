//! `ghostex-screen`: the remote screen helper gxserver starts while a viewer watches or controls
//! this computer (server/src/remote_screen/). It runs voxl, which captures the screen, encodes it
//! as H.264 and applies the viewer's mouse and keyboard, on a loopback port only gxserver dials.
//!
//! CDXC:RemoteScreen 2026-11-26 DECISION:
//! User (plan page, Q5110): build remote control on voxl, and "it's fine to use gpl code in ghostex as long as it's a external lib or linked from outside basically". voxl links x264 (GPL-2.0-or-later), so it lives in this separate program that gxserver launches, never compiled into gxserver or the app; deny.toml and THIRD_PARTY_NOTICES.md say so.
//! SEE-ALSO: server/src/remote_screen/helper.rs (starts it), deny.toml (the licence exception).

/// Flags gxserver may not override: the helper answers on loopback only (gxserver is its one
/// client) and never plays the viewer's microphone here. Sound is always built in but captured only
/// while a viewer listens and gxserver allows it ([`SOUND_FLAG`]).
const FIXED_FLAGS: &[&str] = &[
    "--addr=127.0.0.1",
    "--title=Ghostex",
    "--audio-enabled=true",
    "--microphone-enabled=false",
];

/// `--ghostex-sound=true`: viewers may hear this computer (the owner's Sound switch, off unless
/// given). While the helper runs gxserver changes it with a `sound on` or `sound off` line on
/// stdin.
///
/// CDXC:RemoteScreen 2026-12-17 WHY: the switch comes over stdin, not HTTP, because the viewer
/// reaches every HTTP route of this helper through gxserver's ticket proxy, and whoever is watching
/// must not be able to turn the sound back on.
const SOUND_FLAG: &str = "--ghostex-sound=";

/// `motion-framerate <n> <roomy>` on stdin: the most frames a second while big areas of the screen
/// change, and the same while the connection has room to spare, as the computer's Remote screen
/// quality says (server/src/remote_screen/gate.rs); gxserver starts
/// the helper with `--motion-framerate` and sends this line when the quality changes while it runs.
const MOTION_FRAMERATE_LINE: &str = "motion-framerate ";

fn main() {
    #[cfg(target_os = "macos")]
    become_own_privacy_identity();
    let passed: Vec<String> = std::env::args().skip(1).collect();
    // `--ghostex-permissions` (or `=ask`): print whether this helper may capture the screen and
    // control input, as JSON, and exit; `ask` first shows macOS's own prompts.
    if let Some(mode) = passed
        .iter()
        .find_map(|arg| arg.strip_prefix(PERMISSIONS_FLAG))
    {
        print_permissions(mode == "=ask");
        return;
    }
    if passed
        .iter()
        .any(|arg| arg == "--help" || arg == "--version")
    {
        voxl::run(passed);
        return;
    }
    // gxserver holds this process's stdin open; when gxserver ends, however it ends, the pipe
    // closes and the screen stops being shared.
    if std::env::var_os("GHOSTEX_SCREEN_EXIT_ON_STDIN_EOF").is_some() {
        std::thread::spawn(|| {
            for line in std::io::stdin().lines() {
                match line.as_deref().map(str::trim) {
                    Ok("sound on") => voxl::allow_audio(true),
                    Ok("sound off") => voxl::allow_audio(false),
                    Ok(line) if line.starts_with(MOTION_FRAMERATE_LINE) => {
                        let mut rates = line[MOTION_FRAMERATE_LINE.len()..]
                            .split_whitespace()
                            .map_while(|rate| rate.parse().ok());
                        if let Some(fps) = rates.next() {
                            voxl::set_motion_framerate(fps, rates.next().unwrap_or(fps));
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            std::process::exit(0);
        });
    }
    voxl::allow_audio(
        passed
            .iter()
            .filter_map(|arg| arg.strip_prefix(SOUND_FLAG))
            .next_back()
            == Some("true"),
    );
    let mut args: Vec<String> = passed
        .into_iter()
        .filter(|arg| {
            !arg.starts_with(SOUND_FLAG)
                && !FIXED_FLAGS
                    .iter()
                    .any(|fixed| arg.split('=').next() == fixed.split('=').next())
        })
        .collect();
    args.extend(FIXED_FLAGS.iter().map(|flag| flag.to_string()));
    voxl::run(args);
}

/// The permission check gxserver runs (server/src/remote_screen/permissions.rs).
const PERMISSIONS_FLAG: &str = "--ghostex-permissions";

/// CDXC:RemoteScreen 2026-12-17 WHY: macOS answers "may this program record the screen / use
/// Accessibility" only for the program asking, and the grants belong to GhostexScreen.app, not to
/// gxserver or the Ghostex app. So gxserver asks this helper (after it has become its own privacy
/// identity) and shows the answer where you turn Remote screen on, instead of the viewer finding
/// out on connect. With `ask`, macOS's own prompts appear, which also list GhostexScreen in
/// System Settings so there is a switch to turn on. Other systems need no grant here.
fn print_permissions(ask: bool) {
    #[cfg(target_os = "macos")]
    let (screen, input) = mac_permissions::check(ask);
    #[cfg(not(target_os = "macos"))]
    let (screen, input) = {
        let _ = ask;
        (true, true)
    };
    println!("{{\"screenRecording\":{screen},\"accessibility\":{input}}}");
}

#[cfg(target_os = "macos")]
mod mac_permissions {
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
        static kAXTrustedCheckOptionPrompt: *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            count: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }

    /// (Screen Recording, Accessibility) for this program; `ask` shows the prompts for what is off.
    pub(super) fn check(ask: bool) -> (bool, bool) {
        // SAFETY: plain system calls; the dictionary is built from constant CF objects and released.
        unsafe {
            let mut screen = CGPreflightScreenCaptureAccess();
            if ask && !screen {
                screen = CGRequestScreenCaptureAccess();
            }
            let mut input = AXIsProcessTrusted();
            if ask && !input {
                let keys = [kAXTrustedCheckOptionPrompt];
                let values = [kCFBooleanTrue];
                let options = CFDictionaryCreate(
                    std::ptr::null(),
                    keys.as_ptr(),
                    values.as_ptr(),
                    1,
                    (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
                    (&raw const kCFTypeDictionaryValueCallBacks).cast(),
                );
                if !options.is_null() {
                    input = AXIsProcessTrustedWithOptions(options);
                    CFRelease(options);
                }
            }
            (screen, input)
        }
    }
}

/// CDXC:RemoteScreen 2026-11-27 WHY: macOS charges a child's Screen Recording and Accessibility
/// checks to its responsible process, so started by gxserver this helper would ask for (and use)
/// the grants of whatever app started gxserver, and System Settings would never list
/// ghostex-screen. Re-executing itself once with responsibility disclaimed makes it its own
/// privacy identity, the same pid with the same pipes (POSIX_SPAWN_SETEXEC replaces the image in
/// place), so gxserver's stdin pipe and child handle keep working. On failure it carries on as is.
/// SEE-ALSO: apps/desktop/src/app/helpers/os_cli/disclaimed_spawn.rs (the app's helpers do the same).
#[cfg(target_os = "macos")]
fn become_own_privacy_identity() {
    use std::{ffi::CString, os::unix::ffi::OsStringExt};

    const MARKER: &str = "GHOSTEX_SCREEN_DISCLAIMED";
    if std::env::var_os(MARKER).is_some() {
        return;
    }
    unsafe extern "C" {
        /// Private but stable since macOS 10.14 (libsystem `spawn_private.h`).
        fn responsibility_spawnattrs_setdisclaim(
            attrs: *mut libc::posix_spawnattr_t,
            disclaim: libc::c_int,
        ) -> libc::c_int;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Ok(program) = CString::new(exe.into_os_string().into_vec()) else {
        return;
    };
    let argv_owned: Vec<CString> = std::env::args_os()
        .filter_map(|arg| CString::new(arg.into_vec()).ok())
        .collect();
    let mut envp_owned: Vec<CString> = std::env::vars_os()
        .filter_map(|(key, value)| {
            let mut entry = key.into_vec();
            entry.push(b'=');
            entry.extend(value.into_vec());
            CString::new(entry).ok()
        })
        .collect();
    envp_owned.push(CString::new(format!("{MARKER}=1")).expect("no NUL"));
    let mut argv: Vec<*mut libc::c_char> =
        argv_owned.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let mut envp: Vec<*mut libc::c_char> =
        envp_owned.iter().map(|e| e.as_ptr().cast_mut()).collect();
    envp.push(std::ptr::null_mut());
    // SAFETY: the attribute object is initialised before use; argv and envp are null-terminated
    // arrays of live C strings. With SETEXEC a successful call does not return.
    unsafe {
        let mut attr: libc::posix_spawnattr_t = std::mem::zeroed();
        if libc::posix_spawnattr_init(&mut attr) != 0 {
            return;
        }
        libc::posix_spawnattr_setflags(&mut attr, libc::POSIX_SPAWN_SETEXEC as _);
        responsibility_spawnattrs_setdisclaim(&mut attr, 1);
        let mut pid: libc::pid_t = 0;
        libc::posix_spawn(
            &mut pid,
            program.as_ptr(),
            std::ptr::null(),
            &attr,
            argv.as_ptr(),
            envp.as_ptr(),
        );
        libc::posix_spawnattr_destroy(&mut attr);
    }
}
