//! Input, lock and in-use signs on Windows. Windows keeps the last input per login session, so a
//! gxserver started inside the user's session reads it itself; one that runs outside it (or in
//! WSL) hears it from the Ghostex app (app_report.rs).

use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, DESKTOP_SWITCHDESKTOP,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};

use super::presence::{now_ms, Input, Look};

pub(super) struct Watch {
    since: i64,
    own_session: bool,
}

impl Watch {
    pub(super) fn new() -> Self {
        let mut session = 0u32;
        // Session 0 is where services live; no input ever arrives there.
        let own_session =
            unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } != 0
                && session != 0;
        Self {
            since: now_ms(),
            own_session,
        }
    }

    pub(super) fn input(&mut self) -> Input {
        if !self.own_session {
            return Input::Unknown;
        }
        let mut last = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if unsafe { GetLastInputInfo(&mut last) } == 0 {
            return Input::Unknown;
        }
        // Both are the same 32-bit tick count, which wraps after 49 days.
        let idle = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
        Input::At(now_ms() - i64::from(idle))
    }

    pub(super) fn look(&mut self, input: Input, quiet: bool) -> Look {
        let known = input != Input::Unknown;
        Look {
            input,
            hardware_at: None,
            watching_since: self.since,
            screen_off: known && screen_is_locked(),
            busy: known && quiet && full_screen(),
        }
    }
}

/// The lock screen runs on a desktop of its own that no program of the user may open.
fn screen_is_locked() -> bool {
    unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if desktop.is_null() {
            return true;
        }
        CloseDesktop(desktop);
    }
    false
}

/// A full-screen game, film or presentation, as Windows itself decides it before it shows a
/// notification.
fn full_screen() -> bool {
    let mut state = 0;
    (unsafe { SHQueryUserNotificationState(&mut state) }) == 0
        && matches!(
            state,
            QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN
        )
}
