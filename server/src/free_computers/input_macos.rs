//! Input, lock and in-use signs on a Mac, read by gxserver in the user's login session. None of
//! these asks for a permission: they are counters and states, never what was typed or shown.

use std::ffi::{c_char, c_void, CStr};
use std::process::{Command, Stdio};

use super::presence::{now_ms, Input, Look};

/// `kCGEventSourceStateCombinedSessionState`: every input of this login session, a program's too.
const SESSION_STATE: i32 = 0;
/// `kCGEventSourceStateHIDSystemState`: the real keyboard, mouse and trackpad.
const HARDWARE_STATE: i32 = 1;
/// `kCGAnyInputEventType`.
const ANY_INPUT: u32 = u32::MAX;
const UTF8: u32 = 0x0800_0100;
/// `kCFNumberDoubleType`.
const NUMBER_DOUBLE: isize = 13;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
    fn CGSessionCopyCurrentDictionary() -> *const c_void;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, kind: isize, value: *mut c_void) -> u8;
    fn CFGetTypeID(value: *const c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: *const c_void) -> u8;
    fn CFRelease(value: *const c_void);
}

#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C" {
    fn CMIOObjectGetPropertyDataSize(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn CMIOObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        used: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

const GLOBAL: u32 = code(b"glob");
/// `kAudioDevicePropertyDeviceIsRunningSomewhere` and CoreMediaIO's property of the same name.
const RUNNING_SOMEWHERE: u32 = code(b"gone");

pub(super) struct Watch {
    since: i64,
}

impl Watch {
    pub(super) fn new() -> Self {
        Self { since: now_ms() }
    }

    pub(super) fn input(&mut self) -> Input {
        if session_value(c"kCGSSessionOnConsoleKey") != Some(true) {
            // Started outside the login session, or another user is at the screen.
            return Input::Unknown;
        }
        match seconds_since(SESSION_STATE) {
            Some(idle) => Input::At(now_ms() - idle),
            None => Input::Unknown,
        }
    }

    pub(super) fn look(&mut self, input: Input, quiet: bool) -> Look {
        let known = input != Input::Unknown;
        Look {
            input,
            hardware_at: known
                .then(|| seconds_since(HARDWARE_STATE))
                .flatten()
                .map(|idle| now_ms() - idle),
            watching_since: self.since,
            screen_off: known
                && (unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } != 0
                    || session_value(c"CGSSessionScreenIsLocked") == Some(true)),
            busy: known && quiet && busy(),
        }
    }
}

/// Milliseconds since the last input; a Mac that has had none yet answers a huge number.
fn seconds_since(state: i32) -> Option<i64> {
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(state, ANY_INPUT) };
    (seconds.is_finite() && (0.0..31_536_000.0).contains(&seconds))
        .then_some((seconds * 1_000.0) as i64)
}

/// A yes or no of the login session's own record; `None` when it has no such entry.
fn session_value(key: &CStr) -> Option<bool> {
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return None;
        }
        let key = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), UTF8);
        let mut answer = None;
        if !key.is_null() {
            let value = CFDictionaryGetValue(session, key);
            if !value.is_null() && CFGetTypeID(value) == CFBooleanGetTypeID() {
                answer = Some(CFBooleanGetValue(value) != 0);
            }
            CFRelease(key);
        }
        CFRelease(session);
        answer
    }
}

/// A call (the microphone or a camera is on), or a film or game: sound plays while a window fills
/// the screen or a player keeps the screen on.
fn busy() -> bool {
    (audio_running(b"dIn ") == Some(true) && !only_ghostex_listens())
        || camera_running()
        || (audio_running(b"dOut") == Some(true) && (screen_filled() || player_keeps_screen_on()))
}

/// The numbers a CoreAudio property holds, at most `most` of them.
fn audio_values(object: u32, selector: u32, scope: u32, most: usize) -> Option<Vec<u32>> {
    let address = PropertyAddress {
        selector,
        scope,
        element: 0,
    };
    let mut values = vec![0u32; most];
    let mut size = most as u32 * 4;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            std::ptr::null(),
            &mut size,
            values.as_mut_ptr().cast(),
        )
    };
    values.truncate(size as usize / 4);
    (status == 0).then_some(values)
}

fn audio_value(object: u32, selector: u32) -> Option<u32> {
    audio_values(object, selector, GLOBAL, 1)?.first().copied()
}

/// `kAudioObjectSystemObject`.
const AUDIO_SYSTEM: u32 = 1;

fn audio_running(default_device: &[u8; 4]) -> Option<bool> {
    audio_value(default_audio_device(default_device)?, RUNNING_SOMEWHERE)
        .map(|running| running != 0)
}

fn default_audio_device(kind: &[u8; 4]) -> Option<u32> {
    audio_value(AUDIO_SYSTEM, code(kind)).filter(|device| *device != 0)
}

/// Whether the microphone is on for Ghostex alone, which plays nothing: Hey Ghostex waiting for
/// its name. A call with an agent also plays, and whoever dictates pressed a key for it.
///
/// CDXC:FreeComputers 2026-12-26 WHY:
/// Hey Ghostex keeps the microphone open for as long as it is on, so Mac16 read as in use for hours after the user had left: no agent could start work there and what ran stayed slowed. A call in any other app still counts.
/// SEE-ALSO: `ghostex_listens` in input_linux.rs. Windows is never asked about microphones.
fn only_ghostex_listens() -> bool {
    /// `kAudioHardwarePropertyProcessObjectList`, and of each process
    /// `kAudioProcessPropertyIsRunningInput`, `…IsRunningOutput`, `…PID` and, in the input
    /// scope, `…Devices`: Live Captions listens too, but to what the Mac plays.
    const PROCESSES: u32 = code(b"prs#");
    const INPUT: u32 = code(b"piri");
    const OUTPUT: u32 = code(b"piro");
    const PID: u32 = code(b"ppid");
    const DEVICES: u32 = code(b"pdv#");
    const INPUT_SCOPE: u32 = code(b"inpt");
    let Some(microphone) = default_audio_device(b"dIn ") else {
        return false;
    };
    let listening: Vec<u32> = audio_values(AUDIO_SYSTEM, PROCESSES, GLOBAL, 4096)
        .unwrap_or_default()
        .into_iter()
        .filter(|process| {
            audio_value(*process, INPUT) == Some(1)
                && audio_values(*process, DEVICES, INPUT_SCOPE, 64)
                    .is_some_and(|devices| devices.contains(&microphone))
        })
        .collect();
    !listening.is_empty()
        && listening.into_iter().all(|process| {
            audio_value(process, OUTPUT) == Some(0)
                && audio_value(process, PID).is_some_and(|pid| is_ghostex(pid as i32))
        })
}

fn is_ghostex(pid: i32) -> bool {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).unwrap_or(0));
    super::presence::is_ghostex_program(&String::from_utf8_lossy(&path))
}

fn camera_running() -> bool {
    /// `kCMIOObjectSystemObject`, `kCMIOHardwarePropertyDevices`.
    const SYSTEM: u32 = 1;
    let devices = PropertyAddress {
        selector: code(b"dev#"),
        scope: GLOBAL,
        element: 0,
    };
    let mut size = 0u32;
    unsafe {
        if CMIOObjectGetPropertyDataSize(SYSTEM, &devices, 0, std::ptr::null(), &mut size) != 0 {
            return false;
        }
        let mut ids = vec![0u32; size as usize / 4];
        let mut used = 0u32;
        if CMIOObjectGetPropertyData(
            SYSTEM,
            &devices,
            0,
            std::ptr::null(),
            size,
            &mut used,
            ids.as_mut_ptr().cast(),
        ) != 0
        {
            return false;
        }
        ids.truncate(used as usize / 4);
        ids.into_iter().any(|id| {
            let running = PropertyAddress {
                selector: RUNNING_SOMEWHERE,
                scope: GLOBAL,
                element: 0,
            };
            let mut on = 0u32;
            let mut used = 0u32;
            CMIOObjectGetPropertyData(
                id,
                &running,
                0,
                std::ptr::null(),
                4,
                &mut used,
                (&mut on as *mut u32).cast(),
            ) == 0
                && on != 0
        })
    }
}

/// Whether an ordinary window covers the whole main screen. Sizes only: window names need a
/// permission and are not asked for.
fn screen_filled() -> bool {
    /// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`.
    const ON_SCREEN: u32 = 1 | 16;
    unsafe {
        let display = CGMainDisplayID();
        let (wide, high) = (
            CGDisplayPixelsWide(display) as f64,
            CGDisplayPixelsHigh(display) as f64,
        );
        let windows = CGWindowListCopyWindowInfo(ON_SCREEN, 0);
        if windows.is_null() {
            return false;
        }
        let number = |from: *const c_void, key: &CStr| -> Option<f64> {
            let key = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), UTF8);
            if key.is_null() {
                return None;
            }
            let value = CFDictionaryGetValue(from, key);
            CFRelease(key);
            let mut out = 0f64;
            (!value.is_null()
                && CFNumberGetValue(value, NUMBER_DOUBLE, (&mut out as *mut f64).cast()) != 0)
                .then_some(out)
        };
        let bounds_key =
            CFStringCreateWithCString(std::ptr::null(), c"kCGWindowBounds".as_ptr(), UTF8);
        let filled = !bounds_key.is_null()
            && (0..CFArrayGetCount(windows)).any(|index| {
                let window = CFArrayGetValueAtIndex(windows, index);
                if window.is_null() || number(window, c"kCGWindowLayer") != Some(0.0) {
                    return false;
                }
                let bounds = CFDictionaryGetValue(window, bounds_key);
                !bounds.is_null()
                    && number(bounds, c"Width").is_some_and(|w| w >= wide)
                    && number(bounds, c"Height").is_some_and(|h| h >= high)
            });
        if !bounds_key.is_null() {
            CFRelease(bounds_key);
        }
        CFRelease(windows);
        filled
    }
}

/// A player holds "keep the display on". So do Ghostex's own Keep Awake, `caffeinate`, the apps
/// that only keep a Mac awake and remote desktops (TwinDesk holds it for hours on Mac16), which
/// say nothing about anybody watching.
fn player_keeps_screen_on() -> bool {
    Command::new("/usr/bin/pmset")
        .args(["-g", "assertions"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| {
            String::from_utf8_lossy(&output.stdout).lines().any(|line| {
                let line = line.trim();
                line.starts_with("pid ")
                    && (line.contains("PreventUserIdleDisplaySleep")
                        || line.contains("NoDisplaySleepAssertion"))
                    && ![
                        "(caffeinate)",
                        "(Ghostex",
                        "(ghostex",
                        "(gxserver",
                        "(cua-driver)",
                        "(TwinDesk",
                        "(Amphetamine",
                        "(KeepingYouAwake",
                        "(Lungo",
                    ]
                    .iter()
                    .any(|own| line.contains(own))
            })
        })
}
