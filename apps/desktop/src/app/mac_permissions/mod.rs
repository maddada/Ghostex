//! What macOS lets Ghostex do on this Mac, kept current for Settings > System > Permissions, for the
//! other computers and phones that look at this Mac (through gxserver), and for the one notice
//! when something that was allowed goes away.
//!
//! The app reads it and not gxserver, because macOS ties each permission to an app: Ghostex.app
//! holds the screen, the microphone, notifications and the folders, and only a process of
//! Ghostex.app gets a true answer about them.
//!
//! SEE-ALSO: packages/gx-protocol/src/mac_permissions.rs (the rows, their words and the user's
//! decisions), server/src/mac_permissions.rs, window/settings_modal/tabs/mac_permissions.rs.

mod kept;
mod native;
mod notice;
mod read;
mod walk;

use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ghostex_gx_protocol::mac_permissions::{
    MAC_PERMISSIONS_ENDPOINT, MAC_PERMISSIONS_SETTINGS_TAB, MacPermissionId, MacPermissions,
};
use gpui::{AsyncApp, WeakEntity};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::consts::GPUI_APP_QUIT_IN_PROGRESS;
use crate::app::helpers::{gpui_gxserver_rpc_result, gpui_macos_version};

#[cfg(target_os = "macos")]
pub(crate) use read::answer_permission_probe_instead_of_app;
#[cfg(target_os = "macos")]
pub(crate) use read::may_open_every_folder;
pub(crate) use walk::WalkFrom;

/// After the start, so the first check never slows the first window down.
const FIRST_READ_AFTER: Duration = Duration::from_secs(12);
/// How soon after the start a restart that was part of allowing something goes on.
const RESUME_AFTER: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(5);
/// With nobody looking, once in a while, and when the user comes back to Ghostex.
const READ_EVERY: Duration = Duration::from_secs(10 * 60);
const READ_ON_RETURN_AFTER: Duration = Duration::from_secs(60);
/// The page asks every 2 seconds while it is open.
const WATCHED_FOR: Duration = Duration::from_secs(6);
/// How long "Restarting Ghostex" shows before it does.
const RESTART_AFTER: Duration = Duration::from_millis(900);

/// The step Allow or Allow all is on, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WalkStep {
    id: MacPermissionId,
    step: usize,
    steps: usize,
}

/// One per process: every window shows the same Mac.
#[derive(Default)]
struct State {
    now: Option<MacPermissions>,
    /// The list gxserver has.
    reported: Option<MacPermissions>,
    reading: bool,
    last_read: Option<Instant>,
    watched: Option<Instant>,
    walk: Option<WalkStep>,
    restarting: bool,
    frontmost: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// Reads `ids` off the main thread and takes the answers in; `None` once the window is gone.
async fn read_rows(
    this: &WeakEntity<GhostexGpuiApp>,
    ids: Vec<MacPermissionId>,
    cx: &mut AsyncApp,
) -> Option<Vec<read::RowReading>> {
    let facts = read::Facts {
        remote_screen_on: crate::app::remote_screen_state::remote_screen_on_here(),
        freefall_on: crate::app::freefall::freefall_on(),
    };
    let whole = ids.len() == MacPermissionId::ALL.len();
    let readings = cx
        .background_executor()
        .spawn(async move { read::read(&ids, facts) })
        .await;
    this.update(cx, |app, cx| {
        app.take_mac_permissions(&readings, whole, cx);
    })
    .ok()?;
    Some(readings)
}

impl GhostexGpuiApp {
    /// Starts with every window; the shared state above keeps them from reading twice.
    pub(crate) fn start_mac_permissions_watch(&mut self, lead: bool, cx: &mut gpui::Context<Self>) {
        if !cfg!(target_os = "macos") {
            return;
        }
        cx.spawn(async move |this, cx| {
            if lead {
                cx.background_executor().timer(RESUME_AFTER).await;
                let _ = this.update(cx, |app, cx| app.resume_mac_permissions(cx));
            }
            cx.background_executor().timer(FIRST_READ_AFTER).await;
            loop {
                let due = this.update(cx, |_, cx| {
                    let frontmost = crate::app::window_activation::ghostex_is_frontmost(cx);
                    STATE.with(|state| state.borrow_mut().read_is_due(frontmost))
                });
                match due {
                    Ok(true) => {
                        let _ = this.update(cx, |app, cx| app.read_mac_permissions(cx));
                    }
                    Ok(false) => {}
                    Err(_) => return,
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// Reads the whole list, unless a read or a walk is already doing it.
    pub(crate) fn read_mac_permissions(&mut self, cx: &mut gpui::Context<Self>) {
        let busy = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let busy = state.reading || state.walk.is_some() || state.restarting;
            if !busy {
                state.reading = true;
            }
            busy
        });
        if busy {
            return;
        }
        cx.spawn(async move |this, cx| {
            read_rows(&this, MacPermissionId::ALL.to_vec(), cx).await;
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                state.reading = false;
                state.last_read = Some(Instant::now());
            });
        })
        .detach();
    }

    /// New answers from macOS: to the page, to gxserver, and into the notice when something that
    /// was allowed no longer is.
    fn take_mac_permissions(
        &mut self,
        readings: &[read::RowReading],
        whole: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let rows: Vec<_> = readings.iter().map(|reading| reading.row).collect();
        let (now, quiet) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let before = match (whole, state.now.take()) {
                (false, Some(before)) => before,
                _ => MacPermissions::default(),
            };
            let mut now = before.with_rows(&rows);
            let macos = gpui_macos_version();
            now.macos_major = macos.map(|macos| macos.major);
            now.macos_minor = macos.and_then(|macos| macos.minor);
            now.read_at_ms = now_ms();
            state.now = Some(now.clone());
            // The user is looking at the list, or doing it right now.
            (now, state.walk.is_some() || state.is_watched())
        });
        self.publish_mac_permissions(cx);
        self.report_mac_permissions(now.clone(), cx);
        if !whole {
            return;
        }
        let gone = kept::with(|kept| {
            let before = kept.last.clone().unwrap_or_default();
            let gone = now.went_away_since(&before);
            let next = now.remembering(&before);
            if !next.same_as(&before) {
                kept.last = Some(next);
            }
            gone
        });
        if !quiet && !gone.is_empty() {
            self.tell_mac_permissions_went_away(&gone, cx);
        }
    }

    /// Hands an open Settings window the list as it is now.
    fn publish_mac_permissions(&mut self, cx: &mut gpui::Context<Self>) {
        let payload = STATE.with(|state| {
            let state = state.borrow();
            json!({
                "type": "macPermissions",
                "permissions": state.now,
                "walk": state.walk.map(|walk| json!({
                    "id": walk.id,
                    "step": walk.step,
                    "steps": walk.steps,
                })),
                "restarting": state.restarting,
            })
        });
        self.dispatch_open_gpui_app_modal_sidebar_state_payload(payload, cx);
    }

    /// Gives gxserver the list when it changed: other computers and phones read it there.
    fn report_mac_permissions(&mut self, now: MacPermissions, cx: &mut gpui::Context<Self>) {
        let known = STATE.with(|state| {
            state
                .borrow()
                .reported
                .as_ref()
                .is_some_and(|reported| reported.same_as(&now))
        });
        if known {
            return;
        }
        let params = json!({ "op": "report", "permissions": now });
        let sent = cx.background_executor().spawn(async move {
            gpui_gxserver_rpc_result(MAC_PERMISSIONS_ENDPOINT, &params, Duration::from_secs(10))
        });
        cx.spawn(async move |_, _| {
            // A gxserver that didn't take it gets it with the next read.
            if sent.await.is_ok() {
                STATE.with(|state| state.borrow_mut().reported = Some(now));
            }
        })
        .detach();
    }

    /// The page's messages (window/settings_modal/tabs/mac_permissions.rs).
    pub(crate) fn handle_mac_permissions_message(
        &mut self,
        command_type: &str,
        command: &serde_json::Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = command
            .get("id")
            .and_then(Value::as_str)
            .and_then(MacPermissionId::from_id);
        match (command_type, id) {
            ("requestMacPermissions", _) => {
                STATE.with(|state| state.borrow_mut().watched = Some(Instant::now()));
                self.publish_mac_permissions(cx);
                if cfg!(target_os = "macos") {
                    self.read_mac_permissions(cx);
                }
            }
            ("allowMacPermission", Some(id)) => {
                self.allow_mac_permissions(vec![id], WalkFrom::Page, cx);
            }
            ("allowAllMacPermissions", _) => {
                let missing = STATE.with(|state| {
                    let state = state.borrow();
                    state.now.as_ref().map(MacPermissions::missing)
                });
                self.allow_mac_permissions(missing.unwrap_or_default(), WalkFrom::Page, cx);
            }
            ("stopMacPermissions", _) => self.stop_mac_permissions_walk(cx),
            ("restartForMacPermission", Some(MacPermissionId::ComputerUse)) => {
                self.restart_gpui_cua_driver(cx);
            }
            ("restartForMacPermission", Some(MacPermissionId::Spaceo)) => {
                self.restart_gpui_spaceo(cx);
            }
            ("restartForMacPermission", _) => self.restart_for_mac_permissions(None, cx),
            ("showMacPermissionList", Some(id)) => {
                if let Some(url) = read::first_list_url(id) {
                    self.open_gpui_macos_system_settings_url(url, "showMacPermissionList", cx);
                }
            }
            ("openMacPermissions", id) => self.open_mac_permissions_page(id, cx),
            _ => {}
        }
    }

    /// Allow beside something the user just used, outside Settings: it ends there too.
    pub(crate) fn allow_mac_permission_here(
        &mut self,
        id: MacPermissionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.allow_mac_permissions(vec![id], WalkFrom::Notice(id), cx);
    }

    /// Settings > System > Permissions, with `row` open.
    pub(crate) fn open_mac_permissions_page(
        &mut self,
        row: Option<MacPermissionId>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut open = json!({
            "type": "open",
            "modal": "settings",
            "initialTab": MAC_PERMISSIONS_SETTINGS_TAB,
        });
        if let Some(row) = row {
            open["initialSection"] = json!(row.id());
        }
        self.open_app_modal_from_bridge(open, cx);
    }

    /// Restarts Ghostex so it gets what macOS allowed, and comes back to where this began.
    /// Agents keep running: their sessions live outside the app.
    fn restart_for_mac_permissions(
        &mut self,
        notice: Option<MacPermissionId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if !cfg!(target_os = "macos") {
            return;
        }
        kept::plan_resume(&[], notice);
        STATE.with(|state| state.borrow_mut().restarting = true);
        self.publish_mac_permissions(cx);
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(RESTART_AFTER).await;
            GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
            cx.update(|cx| cx.restart());
        })
        .detach();
    }

    /// Ghostex is back after a restart that was part of allowing something.
    fn resume_mac_permissions(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(resume) = kept::take_resume() else {
            return;
        };
        let id = |id: &String| MacPermissionId::from_id(id);
        if let Some(notice) = resume.notice.as_ref().and_then(id) {
            self.check_mac_permission_after_restart(notice, cx);
            return;
        }
        self.open_mac_permissions_page(None, cx);
        let left: Vec<_> = resume.left.iter().filter_map(id).collect();
        self.allow_mac_permissions(left, WalkFrom::Page, cx);
    }
}

impl State {
    fn is_watched(&self) -> bool {
        self.watched.is_some_and(|at| at.elapsed() < WATCHED_FOR)
    }

    fn read_is_due(&mut self, frontmost: bool) -> bool {
        let was_frontmost = std::mem::replace(&mut self.frontmost, frontmost);
        let came_back = frontmost && !was_frontmost;
        let Some(read) = self.last_read else {
            return !self.reading;
        };
        read.elapsed() >= READ_EVERY || (came_back && read.elapsed() >= READ_ON_RETURN_AFTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_again_when_the_user_comes_back() {
        let mut state = State::default();
        assert!(state.read_is_due(true));
        state.last_read = Some(Instant::now());
        assert!(!state.read_is_due(false));
        // Back right after a read: that answer still holds.
        assert!(!state.read_is_due(true));
        state.last_read = Instant::now().checked_sub(READ_ON_RETURN_AFTER);
        assert!(!state.read_is_due(true));
        assert!(!state.read_is_due(false));
        assert!(state.read_is_due(true));
    }
}
