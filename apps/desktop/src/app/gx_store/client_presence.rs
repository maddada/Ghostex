//! Throttled user-interaction pings from Ghostex (desktop and GPUI web) to its local gxserver,
//! so gxserver knows you are actively using Ghostex and can keep phone push notifications quiet
//! (CDXC:Notifications 2026-12-06 in server/src/client_presence.rs).
//!
//! Web-ready: `gx_rpc` only; compiled by both `apps/desktop` and `apps/gpui-web`.

use std::sync::{Mutex, Once, OnceLock, PoisonError};
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use serde_json::json;

use crate::app::gx_store::gx_rpc;

/// Minimum spacing between `/api/reportClientActivity` pings while input continues (well inside
/// gxserver's 2-minute active window, never per keystroke).
const ACTIVITY_PING_INTERVAL: Duration = Duration::from_secs(25);

const REPORT_CLIENT_ACTIVITY_ENDPOINT: &str = "/api/reportClientActivity";

fn last_ping_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

/// Watches every keystroke across all Ghostex windows in this process, once per process.
pub(crate) fn watch_keystrokes(cx: &mut gpui::App) {
    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| {
        cx.intercept_keystrokes(|_event, _window, cx| {
            note_user_interaction(cx);
        })
        .detach();
    });
}

/// Notes typing, clicking or focusing Ghostex and sends a throttled ping to gxserver.
/// If a ping fails (for example before gxserver is connected), the throttle slot is cleared so
/// the next interaction retries immediately.
pub(crate) fn note_user_interaction(cx: &gpui::App) {
    let now = Instant::now();
    {
        let mut last = last_ping_at()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|at| now.saturating_duration_since(at) < ACTIVITY_PING_INTERVAL) {
            return;
        }
        *last = Some(now);
    }
    cx.background_executor()
        .spawn(async move {
            let source = if cfg!(target_family = "wasm") {
                "web"
            } else {
                "desktop"
            };
            if gx_rpc(
                None,
                REPORT_CLIENT_ACTIVITY_ENDPOINT,
                json!({ "source": source }),
            )
            .await
            .is_err()
            {
                let mut last = last_ping_at()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if *last == Some(now) {
                    *last = None;
                }
            }
        })
        .detach();
}
