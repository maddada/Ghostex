//! Tells this Windows computer's gxserver how long nobody touched the keyboard or mouse, for a
//! gxserver that can't read it itself (one in WSL, or outside the user's login session).
//!
//! SEE-ALSO: server/src/free_computers/mod.rs (`report_endpoint_value`, which keeps only the newest
//! report, in memory).

use std::sync::Once;
use std::time::Duration;

use serde_json::json;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};

use super::{computer_presence, gx_rpc};

const REPORT_EVERY: Duration = Duration::from_secs(15);
/// After a gxserver said it reads the input itself.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(600);
/// After a report that got no answer: gxserver is still starting, or is too old to take one.
const RETRY_AFTER: Duration = Duration::from_secs(60);

pub(crate) fn start(cx: &gpui::App) {
    static ONCE: Once = Once::new();
    let mut first = false;
    ONCE.call_once(|| first = true);
    if !first {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            let locked = computer_presence::read(cx.background_executor()).await.away;
            let wait = match idle_ms() {
                Some(idle) => match gx_rpc(
                    None,
                    "/api/reportComputerInput",
                    json!({
                        "idleMs": idle,
                        "screenOff": locked,
                        "fullScreen": full_screen(),
                    }),
                )
                .await
                {
                    Ok(answer) if answer["taken"] == true => REPORT_EVERY,
                    Ok(_) => ASK_AGAIN_AFTER,
                    Err(_) => RETRY_AFTER,
                },
                None => RETRY_AFTER,
            };
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

fn idle_ms() -> Option<u32> {
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // Both are the same 32-bit tick count, which wraps after 49 days.
    (unsafe { GetLastInputInfo(&mut last) } != 0)
        .then(|| unsafe { GetTickCount() }.wrapping_sub(last.dwTime))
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
