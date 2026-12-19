//! IOKit power assertions, which `pmset -g assertions` lists and macOS drops with the process.
//! They hold off idle sleep only: closing the lid, the Apple menu's Sleep and Lock Screen still work.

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
