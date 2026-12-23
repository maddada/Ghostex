//! IOKit power assertions, which `pmset -g assertions` lists and macOS drops with the process.
//! The ordinary holds only prevent idle sleep. RemoteDisplay runs during a separate lid lease.

use std::ffi::{c_char, c_void, CStr, CString};

use crate::{Hold, AWAKE_REASON, SCREEN_REASON};

const ASSERTION_LEVEL_ON: u32 = 255;
const UTF8: u32 = 0x0800_0100;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: *const c_void,
        level: u32,
        name: *const c_void,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

struct Assertion(u32);

impl Assertion {
    fn new(kind: &CStr, reason: &str) -> Result<Self, String> {
        let reason = CString::new(reason).map_err(|error| error.to_string())?;
        unsafe {
            let kind = CFStringCreateWithCString(std::ptr::null(), kind.as_ptr(), UTF8);
            let reason = CFStringCreateWithCString(std::ptr::null(), reason.as_ptr(), UTF8);
            let mut id = 0;
            let result = IOPMAssertionCreateWithName(kind, ASSERTION_LEVEL_ON, reason, &mut id);
            CFRelease(kind);
            CFRelease(reason);
            if result == 0 {
                Ok(Self(id))
            } else {
                Err(format!("macOS refused a power assertion ({result:#x})"))
            }
        }
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

pub(crate) struct Holder {
    awake: Option<Assertion>,
    screen: Option<Assertion>,
}

impl Holder {
    pub(crate) fn new(_wayland_display: Option<String>) -> Self {
        Self {
            awake: None,
            screen: None,
        }
    }

    pub(crate) fn apply(&mut self, hold: Hold) -> Result<(), String> {
        keep(&mut self.awake, hold.awake(), || {
            Assertion::new(c"PreventUserIdleSystemSleep", AWAKE_REASON)
        })?;
        keep(&mut self.screen, hold.screen(), || {
            Assertion::new(c"PreventUserIdleDisplaySleep", SCREEN_REASON)
        })
    }
}

fn keep(
    held: &mut Option<Assertion>,
    wanted: bool,
    take: impl FnOnce() -> Result<Assertion, String>,
) -> Result<(), String> {
    if !wanted {
        *held = None;
    } else if held.is_none() {
        *held = Some(take()?);
    }
    Ok(())
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(class: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: *const c_void,
        allocator: *const c_void,
        options: u32,
    ) -> *const c_void;
    fn IOObjectRelease(entry: u32) -> i32;
    fn IOPMAssertionDeclareUserActivity(name: *const c_void, user: u32, id: *mut u32) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
    fn CGDisplayIsBuiltin(display: u32) -> u32;
}

unsafe extern "C" {
    static kCFBooleanTrue: *const c_void;
}

fn lid_closed() -> bool {
    unsafe {
        let root = IOServiceGetMatchingService(0, IOServiceMatching(c"IOPMrootDomain".as_ptr()));
        if root == 0 {
            return false;
        }
        let key =
            CFStringCreateWithCString(std::ptr::null(), c"AppleClamshellState".as_ptr(), UTF8);
        let value = IORegistryEntryCreateCFProperty(root, key, std::ptr::null(), 0);
        CFRelease(key);
        IOObjectRelease(root);
        if value.is_null() {
            return false;
        }
        let closed = value == kCFBooleanTrue;
        CFRelease(value);
        closed
    }
}

/// Dropping the only sender wakes the worker and releases both process-owned assertions.
pub struct RemoteDisplay {
    _stop: std::sync::mpsc::Sender<()>,
}

impl RemoteDisplay {
    pub fn start() -> std::io::Result<Self> {
        let (stop, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("remote-display".into())
            .spawn(move || {
                let mut display = None;
                let mut wake: Option<Assertion> = None;
                loop {
                    if lid_closed() {
                        if let Err(error) = keep(&mut display, true, || {
                            Assertion::new(c"PreventUserIdleDisplaySleep", "Ghostex Remote screen")
                        }) {
                            eprintln!("[keep-awake] {error}");
                        }
                        wake_display(&mut wake);
                    } else {
                        wake = None;
                        display = None;
                    }
                    if !matches!(
                        rx.recv_timeout(std::time::Duration::from_secs(1)),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self { _stop: stop })
    }
}

/// The idle assertion cannot wake an already sleeping panel. macOS can
/// still list a built-in display as active during a lid transition, so
/// request a wake once then, and renew only if it falls asleep again.
fn wake_display(wake: &mut Option<Assertion>) {
    const REMOTE_USER: u32 = 1;
    unsafe {
        let main = CGMainDisplayID();
        if main != 0
            && CGDisplayIsAsleep(main) == 0
            && (wake.is_some() || CGDisplayIsBuiltin(main) == 0)
        {
            return;
        }
        let name =
            CFStringCreateWithCString(std::ptr::null(), c"Ghostex Remote screen".as_ptr(), UTF8);
        let mut id = wake.as_ref().map_or(0, |a| a.0);
        let result = IOPMAssertionDeclareUserActivity(name, REMOTE_USER, &mut id);
        CFRelease(name);
        if result == 0 {
            // IOKit may replace the ID when the previous activity expired.
            wake.get_or_insert_with(|| Assertion(id)).0 = id;
        }
    }
}

/// Turns a sleeping main display on for a person about to watch this computer from elsewhere, and
/// waits up to `wait` for it to come on (a zero wait only asks). Returns whether the display is
/// awake.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: ScreenCaptureKit leaves a sleeping display out, so opening the
/// screen from another room after the display went dark failed with "wake the display there".
/// IOPMLib.h says declaring user activity causes the display to power on, and that the user type
/// changes which parts are powered; the local type is the one for someone at the computer, which
/// the capture needs, and the viewer's own clicks and keys reach macOS as local events anyway.
/// SEE-ALSO: apps/screen-helper/src/main.rs (`--ghostex-wake-display`), server/src/remote_screen/helper/launch.rs.
pub fn wake_sleeping_display(wait: std::time::Duration) -> bool {
    const LOCAL_USER: u32 = 0;
    // SAFETY: plain IOKit and CoreGraphics calls; the name is created and released here.
    unsafe {
        let main = CGMainDisplayID();
        if main == 0 || CGDisplayIsAsleep(main) == 0 {
            return true;
        }
        let name =
            CFStringCreateWithCString(std::ptr::null(), c"Ghostex Remote screen".as_ptr(), UTF8);
        let mut id = 0;
        let result = IOPMAssertionDeclareUserActivity(name, LOCAL_USER, &mut id);
        CFRelease(name);
        if result != 0 {
            return false;
        }
    }
    let deadline = std::time::Instant::now() + wait;
    loop {
        // SAFETY: as above.
        if unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } == 0 {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
