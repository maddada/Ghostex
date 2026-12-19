//! Windows power requests, which `powercfg /requests` lists and Windows drops with the process.
//! They hold off idle sleep only: closing the lid, the power button, Sleep in the Start menu and
//! Win+L still work. A laptop with Modern Standby on battery ends the awake request five minutes
//! after its sleep timeout; that is Windows' own rule.

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired,
    PowerSetRequest, POWER_REQUEST_TYPE,
};
use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows_sys::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};

use crate::{Hold, AWAKE_REASON, SCREEN_REASON};

struct Request {
    handle: HANDLE,
    kind: POWER_REQUEST_TYPE,
}

impl Request {
    fn new(kind: POWER_REQUEST_TYPE, reason: &str) -> Result<Self, String> {
        let mut reason: Vec<u16> = reason.encode_utf16().chain([0]).collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        unsafe {
            let handle = PowerCreateRequest(&context);
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(format!(
                    "Windows refused a power request (error {})",
                    GetLastError()
                ));
            }
            if PowerSetRequest(handle, kind) == 0 {
                let error = GetLastError();
                CloseHandle(handle);
                return Err(format!("Windows refused a power request (error {error})"));
            }
            Ok(Self { handle, kind })
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        unsafe {
            PowerClearRequest(self.handle, self.kind);
            CloseHandle(self.handle);
        }
    }
}

pub(crate) struct Holder {
    awake: Option<Request>,
    screen: Option<Request>,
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
            Request::new(PowerRequestSystemRequired, AWAKE_REASON)
        })?;
        keep(&mut self.screen, hold.screen(), || {
            Request::new(PowerRequestDisplayRequired, SCREEN_REASON)
        })
    }
}

fn keep(
    held: &mut Option<Request>,
    wanted: bool,
    take: impl FnOnce() -> Result<Request, String>,
) -> Result<(), String> {
    if !wanted {
        *held = None;
    } else if held.is_none() {
        *held = Some(take()?);
    }
    Ok(())
}
