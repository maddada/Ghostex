//! `ghostex-screen`: the remote screen helper gxserver starts while a viewer watches or controls
//! this computer (server/src/remote_screen/). It runs voxl, which captures the screen, encodes it
//! as H.264 and applies the viewer's mouse and keyboard, on a loopback port only gxserver dials.
//!
//! CDXC:RemoteScreen 2026-11-26 DECISION:
//! User (plan page, Q5110): build remote control on voxl, and "it's fine to use gpl code in ghostex as long as it's a external lib or linked from outside basically". voxl links x264 (GPL-2.0-or-later), so it lives in this separate program that gxserver launches, never compiled into gxserver or the app; deny.toml and THIRD_PARTY_NOTICES.md say so.
//! SEE-ALSO: server/src/remote_screen/helper/launch.rs (starts it), deny.toml (the licence exception).

/// Flags gxserver may not override: the helper answers on loopback only (gxserver is its one
/// client). Both desktop sound (`SOUND_FLAG`) and viewer microphone (`MIC_FLAG`) are compiled in
/// but stay gated off until gxserver explicitly allows them over flags or stdin.
const FIXED_FLAGS: &[&str] = &[
    "--addr=127.0.0.1",
    "--title=Ghostex",
    "--audio-enabled=true",
    "--microphone-enabled=true",
];

/// `--ghostex-sound=true`: viewers may hear this computer (the owner's Sound switch, off unless
/// given). While the helper runs gxserver changes it with a `sound on` or `sound off` line on
/// stdin.
///
/// CDXC:RemoteScreen 2026-12-17 WHY: the switch comes over stdin, not HTTP, because the viewer
/// reaches every HTTP route of this helper through gxserver's ticket proxy, and whoever is watching
/// must not be able to turn the sound back on.
const SOUND_FLAG: &str = "--ghostex-sound=";

/// `--ghostex-mic=true`: viewers may feed their microphone into this computer's virtual microphone
/// (the owner's Phone microphone switch, off unless given). While the helper runs gxserver changes
/// it with `mic on` / `mic off` on stdin, and may update the Linux FIFO path with
/// `mic-fifo <path>`. Same stdin security boundary as `SOUND_FLAG`.
const MIC_FLAG: &str = "--ghostex-mic=";
const MIC_FIFO_LINE: &str = "mic-fifo ";

/// `--ghostex-wake-display=true`: gxserver starts this helper for a person (a viewer), not for an
/// agent, so a sleeping display is turned on before the capture starts. Read here, never passed on.
const WAKE_DISPLAY_FLAG: &str = "--ghostex-wake-display=";

/// How long a woken display may take to come on before the capture starts anyway.
#[cfg(target_os = "macos")]
const WAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// `motion-framerate <n> <roomy>` on stdin: the most frames a second while big areas of the screen
/// change, and the same while the connection has room to spare, as the computer's Remote screen
/// quality says (server/src/remote_screen/gate.rs); gxserver starts the helper with
/// `--motion-framerate` and `--roomy-motion-framerate` and sends this line when the quality changes
/// while it runs.
const MOTION_FRAMERATE_LINE: &str = "motion-framerate ";

fn main() {
    let passed: Vec<String> = std::env::args().skip(1).collect();
    // `--ghostex-permissions=mic`: probe CoreAudio for Ghostex Microphone and any fallback
    // loopback device as JSON and exit (no TCC privacy identity needed, and safe on older helpers
    // where the `--ghostex-permissions` prefix exits without launching the server).
    if passed.iter().any(|arg| arg == MIC_DEVICES_FLAG) {
        #[cfg(target_os = "macos")]
        println!("{}", voxl::probe_mac_mic_devices_json());
        #[cfg(not(target_os = "macos"))]
        println!("{{\"driverLoaded\":false,\"fallbackDevice\":null}}");
        return;
    }
    // `--ghostex-input=get` / `--ghostex-input=set:<uid>`: read or set the computer's default input
    // as JSON and exit, for gxserver's default-input switch (server/src/remote_screen/mic/input_route.rs).
    // Like the probe above it needs no privacy identity: reading and choosing a default device
    // records nothing.
    if let Some(action) = passed.iter().find_map(|arg| arg.strip_prefix(INPUT_FLAG)) {
        #[cfg(target_os = "macos")]
        match (action, action.strip_prefix("set:")) {
            (_, Some(uid)) => println!("{}", voxl::set_mac_default_input_json(uid)),
            ("listeners", None) => println!("{}", voxl::mac_listeners_json()),
            _ => println!("{}", voxl::mac_inputs_json()),
        }
        #[cfg(not(target_os = "macos"))]
        match action.strip_prefix("set:") {
            Some(_) => println!("{{\"ok\":false,\"error\":\"unsupported\"}}"),
            None => println!("{{\"default\":null,\"inputs\":[]}}"),
        }
        return;
    }
    #[cfg(target_os = "macos")]
    become_own_privacy_identity();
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
                    Ok("mic on") => voxl::allow_mic(true),
                    Ok("mic off") => voxl::allow_mic(false),
                    Ok(line) if line.starts_with(MIC_FIFO_LINE) => {
                        let value = line[MIC_FIFO_LINE.len()..].trim();
                        voxl::set_mic_sink((!value.is_empty()).then(|| value.to_string()));
                    }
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
            // A viewer may be holding a key or a mouse button.
            voxl::let_go_and_leave();
        });
    }
    voxl::allow_audio(
        passed
            .iter()
            .filter_map(|arg| arg.strip_prefix(SOUND_FLAG))
            .next_back()
            == Some("true"),
    );
    voxl::allow_mic(
        passed
            .iter()
            .filter_map(|arg| arg.strip_prefix(MIC_FLAG))
            .next_back()
            == Some("true"),
    );
    #[cfg(target_os = "macos")]
    if flag_is_true(&passed, WAKE_DISPLAY_FLAG) {
        if ghostex_power_hold::wake_sleeping_display(WAKE_WAIT) {
            eprintln!("ghostex-screen: the display is awake for the viewer");
        } else {
            eprintln!(
                "ghostex-screen: the display did not come on within {} s",
                WAKE_WAIT.as_secs()
            );
        }
    }
    hold_display_while_watched();
    voxl::run(voxl_args(passed));
}

/// The last `<prefix>true|false` among the flags gxserver passed is `true`.
fn flag_is_true(passed: &[String], prefix: &str) -> bool {
    passed
        .iter()
        .filter_map(|arg| arg.strip_prefix(prefix))
        .next_back()
        == Some("true")
}

/// What voxl gets: gxserver's flags without the ones read here, then the fixed ones.
fn voxl_args(passed: Vec<String>) -> Vec<String> {
    let mut args: Vec<String> = passed
        .into_iter()
        .filter(|arg| {
            !arg.starts_with(SOUND_FLAG)
                && !arg.starts_with(MIC_FLAG)
                && !arg.starts_with(WAKE_DISPLAY_FLAG)
                && !FIXED_FLAGS
                    .iter()
                    .any(|fixed| arg.split('=').next() == fixed.split('=').next())
        })
        .collect();
    args.extend(FIXED_FLAGS.iter().map(|flag| flag.to_string()));
    args
}

/// CDXC:RemoteScreen 2026-12-22 WHY: a person in another room who only talks into the computer or
/// watches it sends no input, so the display went dark after the computer's own timer (one minute
/// on a Mac) and the usual password-on-wake setting locked it; nobody away can unlock it.
/// So while at least one viewer socket is open the display stays on and the computer awake, as
/// Chrome Remote Desktop (`HostPowerSaveBlocker`), RustDesk (`keep-awake-during-incoming-sessions`)
/// and Jump Desktop do. This process holds it, so the hold ends with the last viewer and also when
/// the helper stops or crashes (the system drops a process's requests with it). Agents open no
/// viewer socket, so they never hold the display.
/// A person who comes back to a helper that still runs (joining it, or the page reconnecting
/// while the lease lives) can find a display that slept after the last viewer left, so the first
/// arrival also wakes it; the wake at launch covers only a fresh start.
/// SEE-ALSO: vendor/voxl-server-0.4.0/src/presence.rs (who counts as watching),
/// packages/power-hold (the request on each system).
fn hold_display_while_watched() {
    // Compositors without a session service (Hyprland, Sway) are asked over the Wayland socket.
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let Ok(power) = ghostex_power_hold::PowerHold::new(wayland, |problem| {
        eprintln!("ghostex-screen: could not keep the display on: {problem}");
    }) else {
        return;
    };
    voxl::on_viewers_present(move |present| {
        let (hold, wake) = on_presence(present);
        power.set(hold);
        if wake {
            wake_display_now();
        }
    });
}

/// The hold, and whether to wake a sleeping display, when the first viewer arrives (`true`) or the
/// last one leaves. Only people open viewer sockets (agents use snapshots and input calls), so an
/// arrival is always a person.
fn on_presence(present: bool) -> (ghostex_power_hold::Hold, bool) {
    if present {
        (ghostex_power_hold::Hold::AwakeAndScreen, true)
    } else {
        (ghostex_power_hold::Hold::Nothing, false)
    }
}

/// Turns a sleeping display on without waiting for it: this runs under voxl's viewer count, inside
/// the socket that just opened, and the capture is already running.
#[cfg(target_os = "macos")]
fn wake_display_now() {
    let _ = ghostex_power_hold::wake_sleeping_display(std::time::Duration::ZERO);
}

#[cfg(not(target_os = "macos"))]
fn wake_display_now() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(flags: &[&str]) -> Vec<String> {
        flags.iter().map(|flag| flag.to_string()).collect()
    }

    #[test]
    fn the_wake_flag_is_read_here_and_not_passed_to_voxl() {
        let passed = strings(&[
            "--port=4000",
            "--ghostex-wake-display=true",
            "--ghostex-mic=false",
        ]);
        assert!(flag_is_true(&passed, WAKE_DISPLAY_FLAG));
        let args = voxl_args(passed);
        assert!(args.iter().all(|arg| !arg.starts_with(WAKE_DISPLAY_FLAG)));
        assert!(args.iter().any(|arg| arg == "--port=4000"));
    }

    #[test]
    fn a_person_arriving_holds_and_wakes_the_display_and_the_last_one_leaving_lets_go() {
        assert_eq!(
            on_presence(true),
            (ghostex_power_hold::Hold::AwakeAndScreen, true)
        );
        assert_eq!(
            on_presence(false),
            (ghostex_power_hold::Hold::Nothing, false)
        );
    }

    #[test]
    fn a_missing_or_false_wake_flag_never_wakes() {
        assert!(!flag_is_true(&strings(&["--port=4000"]), WAKE_DISPLAY_FLAG));
        assert!(!flag_is_true(
            &strings(&[
                "--ghostex-wake-display=true",
                "--ghostex-wake-display=false"
            ]),
            WAKE_DISPLAY_FLAG
        ));
    }
}

/// The permission and virtual-microphone probes gxserver runs (`permissions.rs`, `mic/macos.rs`).
const PERMISSIONS_FLAG: &str = "--ghostex-permissions";
const MIC_DEVICES_FLAG: &str = "--ghostex-permissions=mic";
const INPUT_FLAG: &str = "--ghostex-input=";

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
    #[cfg(target_os = "macos")]
    let persistent = mac_permissions::has_persistent_content_capture();
    #[cfg(not(target_os = "macos"))]
    let persistent = false;
    // `remoteDesktop` is always null: no API reads it without a prompt (server permissions.rs).
    println!(
        "{{\"screenRecording\":{screen},\"accessibility\":{input},\"persistentContentCapture\":{persistent},\"remoteDesktop\":null}}"
    );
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
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const std::ffi::c_char,
            encoding: u32,
        ) -> *const c_void;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTaskCreateFromSelf(allocator: *const c_void) -> *const c_void;
        fn SecTaskCopyValueForEntitlement(
            task: *const c_void,
            entitlement: *const c_void,
            error: *mut *const c_void,
        ) -> *const c_void;
    }

    /// Whether this program is signed with Apple's Persistent Content Capture entitlement, read
    /// from its own signature (no prompt). It is not in the shipped build until Apple grants it
    /// (apps/screen-helper/GhostexScreen.persistent-content-capture.entitlements).
    pub(super) fn has_persistent_content_capture() -> bool {
        const UTF8: u32 = 0x0800_0100;
        // SAFETY: CF objects created here are released here; the value is compared, not used.
        unsafe {
            let task = SecTaskCreateFromSelf(std::ptr::null());
            if task.is_null() {
                return false;
            }
            let key = CFStringCreateWithCString(
                std::ptr::null(),
                c"com.apple.developer.persistent-content-capture".as_ptr(),
                UTF8,
            );
            let value = if key.is_null() {
                std::ptr::null()
            } else {
                SecTaskCopyValueForEntitlement(task, key, std::ptr::null_mut())
            };
            let entitled = !value.is_null() && value == kCFBooleanTrue;
            if !value.is_null() {
                CFRelease(value);
            }
            if !key.is_null() {
                CFRelease(key);
            }
            CFRelease(task);
            entitled
        }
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
