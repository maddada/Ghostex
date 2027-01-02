//! A remote machine's Ghostex version and its Update button: reads and drives that machine's `/api/appUpdate*` (server/src/app_update/) through the machine's tunnel.
//!
//! CDXC:RemoteMachines 2026-10-16 DECISION:
//! User (#245): show each remote machine's Ghostex version, that an update is available, and an Update button with progress where the machines are listed (Settings > Devices and the sidebar's machine tabs), and reconnect cleanly when the machine's gxserver comes back. The install is that machine's own updater; this file only asks, follows the install through the restart (the tunnel drops while the new build replaces gxserver, so failed reads are waited out), and says how it ended.
//! SEE-ALSO: apps/desktop/src/app/os_integration/app_update_remote_control.rs (the far side), apps/desktop/src/app/window/settings_modal/tabs/remote/machines.rs, apps/desktop/src/app/native_sidebar/machines.rs.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::update_available_modal::EndingSessions;
use crate::prelude::*;
use crate::{GhostexGpuiApp, shared_settings};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const FOLLOW_POLL: Duration = Duration::from_secs(2);
/// An install is followed this long, through the machine's restart, before it is given up on.
const FOLLOW_LIMIT: Duration = Duration::from_secs(20 * 60);
/// A gxserver waits this long for its app to take an install and records it only then (`ACTION_TIMEOUT_MS` in server/src/app_update/status.rs), so until then "nothing runs" isn't the last word on an install whose answer got lost.
const LOST_INSTALL_WAIT: Duration = Duration::from_secs(16);
/// How often a connected machine's version and update are read again.
const REFRESH_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// A read that failed (the machine was restarting, its tunnel was replaced) is tried again after this long, not after `REFRESH_INTERVAL`, so the version shown never outlives the next answer by half an hour.
const ERROR_RETRY: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, Default)]
pub(crate) struct RemoteAppUpdate {
    /// The machine's last `/api/appUpdateStatus` (or action) answer.
    pub(crate) status: Option<Value>,
    /// Why the last request failed, in words for the user.
    pub(crate) error: Option<String>,
    /// A request is in flight.
    pub(crate) busy: bool,
    /// An install is being followed through the restart.
    pub(crate) following: bool,
    /// Its question before an update that ends what runs there (app_update_question.rs), since the update was last asked for.
    pub(crate) question: Option<UpdateQuestion>,
    refreshed_at: Option<Instant>,
}

impl RemoteAppUpdate {
    /// A request failed. `starts_update`: it was one of an update's own and that update didn't start, as far as we know. Without the note, a computer that lost its connection at the yes read as "Updating…" for good once it was back, since only `error` said otherwise and the next good read clears that.
    fn request_failed(&mut self, error: String, starts_update: bool) {
        self.error = Some(error);
        if starts_update {
            self.question = Some(UpdateQuestion::Declined);
        }
    }
}

/// Where the question before a computer's update stands. An answered yes leaves none: the update runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateQuestion {
    Open,
    /// Not updated: a Cancel, or the update couldn't be started there.
    Declined,
}

impl UpdateQuestion {
    /// An update item's `question` (Settings > Updates).
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Declined => "declined",
        }
    }
}

/// What follows a request that was answered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AfterRequest {
    Nothing,
    /// The check or the install is followed until it is over.
    Follow,
    /// The install, once the user knows what it ends; with what they were already told
    /// (app_update_question.rs).
    AskThenInstall(EndingSessions),
}

/// Every workspace window and the Settings window read the same machines.
static REMOTE_APP_UPDATES: LazyLock<Mutex<HashMap<String, RemoteAppUpdate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn with_updates<T>(f: impl FnOnce(&mut HashMap<String, RemoteAppUpdate>) -> T) -> T {
    let mut updates = REMOTE_APP_UPDATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut updates)
}

pub(super) fn set_update_question(machine_id: &str, question: Option<UpdateQuestion>) {
    with_updates(|updates| updates.entry(machine_id.to_string()).or_default().question = question);
}

pub(crate) fn remote_app_update(machine_id: &str) -> Option<RemoteAppUpdate> {
    with_updates(|updates| updates.get(machine_id).cloned())
}

/// Every machine whose version and update have been read (Settings > Updates, app/updates/items.rs).
pub(crate) fn remote_app_update_machine_ids() -> Vec<String> {
    with_updates(|updates| updates.keys().cloned().collect())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The version that machine's Ghostex is running, the one its About screen shows: the app's own (`appVersion`, sent while the app is open there), else its gxserver's. A gxserver of an older build can keep running beside a newer app, so `version` alone read as the old number (the reported "Ghostex 10.45.0" beside an About of 11.2.1).
pub(crate) fn remote_running_version(status: &Value) -> Option<&str> {
    text(status, "appVersion").or_else(|| text(status, "version"))
}

/// The machine's background service (gxserver) when it runs another build than its app, as `(short, plain sentence)`.
fn remote_service_mismatch(status: &Value) -> Option<(String, String)> {
    let app = text(status, "appVersion")?;
    let service = text(status, "version")?;
    (app != service).then(|| {
        (
            format!("background service {service}"),
            format!(
                "Its background service still runs {service}, not {app}. Quit and reopen Ghostex there to bring it up to date."
            ),
        )
    })
}

/// What the machine's row shows: `{ versionText, serviceVersionText, serviceNote, detail, tone, action, busy, progress, autoUpdate, updateAvailable }`.
pub(crate) fn remote_app_update_view(update: &RemoteAppUpdate) -> Value {
    let Some(status) = update.status.as_ref() else {
        return json!({
            "versionText": null,
            "serviceVersionText": null,
            "serviceNote": null,
            "detail": update.error,
            "tone": "warning",
            "action": update.error.as_ref().map(|_| json!({ "label": "Retry", "op": "refresh", "enabled": !update.busy })),
            "busy": update.busy,
            "progress": null,
            "autoUpdate": null,
            "updateAvailable": false,
        });
    };
    let version = remote_running_version(status);
    let service_mismatch = remote_service_mismatch(status);
    let available = text(status, "availableVersion");
    let mut phase = text(status, "phase").unwrap_or("idle");
    // A Linux server runs gxserver without the app; its package is updated from Settings > Devices's Update gxserver instead.
    if phase == "appNotRunning" && text(status, "platform") == Some("linux") {
        phase = "idle";
    }
    let supported = status.get("supported").and_then(Value::as_bool) == Some(true);
    let progress = status.get("progress").and_then(Value::as_f64);
    // "Updated to …" is news for a day, not a permanent label.
    let last_result = status.get("lastResult").filter(|result| {
        text(result, "finishedAt")
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| {
                chrono::Utc::now().signed_duration_since(at) < chrono::Duration::hours(24)
            })
    });
    let in_progress = matches!(phase, "downloading" | "installing" | "restarting")
        || (phase == "checking" && update.following);
    let mut tone = "muted";
    let detail: Option<String> = if let Some(error) = update.error.as_ref() {
        tone = "warning";
        Some(error.clone())
    } else {
        match phase {
            "downloading" => Some(match progress {
                Some(progress) => format!("Downloading {}%", (progress * 100.0).round() as i64),
                None => "Downloading the update…".to_string(),
            }),
            "installing" => Some("Installing the update…".to_string()),
            "restarting" => Some("Restarting Ghostex there…".to_string()),
            "checking" => Some("Checking for updates…".to_string()),
            "appNotRunning" => {
                tone = "warning";
                Some(
                    "Ghostex is not open on this computer; open it there to update from here."
                        .to_string(),
                )
            }
            "failed" => {
                tone = "warning";
                Some(
                    text(status, "message")
                        .unwrap_or("The update failed.")
                        .to_string(),
                )
            }
            _ if last_result.is_some_and(|result| text(result, "outcome") == Some("installed")) => {
                tone = "success";
                last_result
                    .and_then(|result| text(result, "toVersion"))
                    .map(|to| format!("Updated to {to}"))
            }
            _ if last_result.is_some_and(|result| text(result, "outcome") == Some("failed")) => {
                tone = "warning";
                last_result
                    .and_then(|result| text(result, "message"))
                    .map(str::to_string)
            }
            _ if available.is_some() && !supported => text(status, "unsupportedReason")
                .map(|reason| format!("{} is out. {reason}", available.unwrap_or_default())),
            _ if phase == "ready"
                && available.is_some()
                && status.get("autoUpdate").and_then(Value::as_bool) == Some(true) =>
            {
                Some(format!(
                    "Ghostex {} is downloaded; waits until you're away",
                    available.unwrap_or_default()
                ))
            }
            // updates/ends_sessions.rs
            _ if available.is_some() && update_ends_sessions(status) => Some(format!(
                "Ghostex {} is available. Updating ends the terminals and agents running there.",
                available.unwrap_or_default()
            )),
            _ if available.is_some() => Some(format!(
                "Ghostex {} is available",
                available.unwrap_or_default()
            )),
            "upToDate" => Some("Up to date".to_string()),
            // Why there is no Update button (a build without its updater, a Linux package).
            _ if !supported => text(status, "unsupportedReason").map(str::to_string),
            _ => None,
        }
    };
    let action = if in_progress {
        None
    } else if let (Some(available), true) = (available, supported) {
        Some(
            json!({ "label": format!("Update to {available}"), "op": "install", "enabled": !update.busy }),
        )
    } else if supported || phase == "appNotRunning" {
        Some(json!({ "label": "Check for updates", "op": "check", "enabled": !update.busy }))
    } else {
        None
    };
    json!({
        "versionText": version.map(|version| format!("Ghostex {version}")),
        "serviceVersionText": service_mismatch.as_ref().map(|(short, _)| short),
        "serviceNote": service_mismatch.as_ref().map(|(_, note)| note),
        "detail": detail,
        "tone": tone,
        "action": action,
        "busy": update.busy || in_progress,
        "progress": progress,
        "autoUpdate": supported.then(|| status.get("autoUpdate").and_then(Value::as_bool).unwrap_or(false)),
        "updateAvailable": available.is_some() && supported && !in_progress,
        "endsSessions": update_ends_sessions(status),
    })
}

/// Whether an update of the computer that sent `status` ends its terminals and agents. `platform` is its gxserver's own system: in WSL the sessions run inside Linux. A Windows computer that keeps them says so (server/src/app_update/ends_sessions.rs).
pub(crate) fn update_ends_sessions(status: &Value) -> bool {
    status["platform"] == "windows" && status["updateKeepsSessions"] != true
}

/// Why a request brought no status, in words for the user.
struct RequestFailure {
    message: String,
    /// No answer came at all: what was asked may still have happened there.
    lost: bool,
}

/// The machine's answer, or why there is none.
fn remote_app_update_request(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &Value,
) -> Result<Value, RequestFailure> {
    let failure = |message: String, lost| RequestFailure { message, lost };
    let (status_code, body) =
        gpui_remote_gxserver_post_typed_operation(target, path, params, REQUEST_TIMEOUT)
            .map_err(|message| failure(message, true))?;
    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if (200..300).contains(&status_code) {
        return parsed
            .get("result")
            .and_then(|result| result.get("status"))
            .cloned()
            .ok_or_else(|| {
                failure(
                    "The machine sent an unreadable update status.".to_string(),
                    true,
                )
            });
    }
    // A gxserver from before these endpoints does not know the path.
    if status_code == 404 {
        return Err(failure(
            "This computer's Ghostex is too old to update from here; update it there once."
                .to_string(),
            false,
        ));
    }
    let message = parsed
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("The machine did not accept the update request.");
    // 502 is the relay's own answer when that computer's got lost (server/src/connected_computers/relay.rs).
    Err(failure(message.to_string(), status_code == 502))
}

pub(crate) fn remote_machine_name(machine_id: &str) -> String {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .and_then(|machines| {
            machines
                .iter()
                .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id))
        })
        .and_then(|machine| text(machine, "name").map(str::to_string))
        .unwrap_or_else(|| "The remote machine".to_string())
}

impl GhostexGpuiApp {
    /// A machine just connected (or reconnected after its restart): read its version and update.
    pub(crate) fn refresh_remote_app_update(
        &mut self,
        machine_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if remote_app_update(&machine_id).is_some_and(|update| update.busy || update.following) {
            return;
        }
        self.run_remote_app_update_request(
            machine_id,
            "/api/appUpdateStatus",
            json!({}),
            AfterRequest::Nothing,
            cx,
        );
    }

    /// Hands an open Settings window every saved machine's connection state (the wire slug, e.g.
    /// `connected`), which Settings > Devices counts on its Remote machines tab.
    pub(crate) fn publish_remote_machine_connect_states(&mut self, cx: &mut gpui::Context<Self>) {
        let states: serde_json::Map<String, Value> = self
            .remote_machine_connect_states
            .iter()
            .map(|(machine_id, state)| (machine_id.clone(), json!(state)))
            .collect();
        // The machines that are this computer (no Install/Update for them) and each failing
        // machine's sanitized reason, which the Settings tiles draw.
        let this_computer: Vec<&String> = self
            .remote_gxserver_connections
            .iter()
            .filter(|(_, connection)| connection.this_computer)
            .map(|(machine_id, _)| machine_id)
            .collect();
        self.dispatch_open_gpui_app_modal_message(
            json!({
                "type": "remoteMachineConnectStates",
                "states": states,
                "thisComputer": this_computer,
                // The computers whose macOS permissions can be looked at from here
                // (window/settings_modal/tabs/mac_permissions.rs).
                "macs": self
                    .remote_machine_systems()
                    .into_iter()
                    .filter(|(_, system)| *system == "macos")
                    .map(|(machine_id, _)| machine_id)
                    .collect::<Vec<_>>(),
                "messages": self.remote_machine_status_messages,
                // The connected computers with Remote screen on: their dialog shows Open screen.
                "remoteScreen": self
                    .remote_screen_open_machines()
                    .into_iter()
                    .map(|(machine_id, _)| machine_id)
                    .collect::<Vec<_>>(),
                // The connected computers with Remote screen off that can turn it on from here:
                // their dialog shows Turn on (remote_screen_state.rs), or Turning on while asked.
                "remoteScreenOff": self.remote_screen_turn_on_machines(),
                "remoteScreenTurningOn": self
                    .remote_screen_turn_on_machines()
                    .into_iter()
                    .filter(|machine_id| self.remote_screen_turning_on(machine_id))
                    .collect::<Vec<_>>(),
            }),
            cx,
        );
    }

    /// Settings > Devices opened: every connected machine read once more if its answer is old.
    pub(crate) fn refresh_stale_remote_app_updates(&mut self, cx: &mut gpui::Context<Self>) {
        self.publish_remote_machine_connect_states(cx);
        let machine_ids: Vec<String> = self.remote_gxserver_connections.keys().cloned().collect();
        for machine_id in machine_ids {
            let fresh = remote_app_update(&machine_id).is_some_and(|update| {
                update
                    .refreshed_at
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
            });
            if fresh {
                self.publish_remote_app_update(&machine_id, cx);
            } else {
                self.refresh_remote_app_update(machine_id, cx);
            }
        }
    }

    /// Re-reads connected machines whose answer is older than `REFRESH_INTERVAL` (the lead window's periodic pass).
    pub(crate) fn refresh_expired_remote_app_updates(&mut self, cx: &mut gpui::Context<Self>) {
        let machine_ids: Vec<String> = self.remote_gxserver_connections.keys().cloned().collect();
        for machine_id in machine_ids {
            let expired = remote_app_update(&machine_id).is_none_or(|update| {
                update
                    .refreshed_at
                    .is_none_or(|at| at.elapsed() >= REFRESH_INTERVAL)
            });
            if expired {
                self.refresh_remote_app_update(machine_id, cx);
            }
        }
    }

    /// `remoteAppUpdate` from Settings or the sidebar: `op` is `refresh`, `check`, `install` or `setAuto`.
    pub(crate) fn handle_remote_app_update_command(
        &mut self,
        command: &serde_json::Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        if command.get("op").and_then(Value::as_str) == Some("refreshAll") {
            self.refresh_stale_remote_app_updates(cx);
            return;
        }
        let Some(machine_id) = command
            .get("remoteMachineId")
            .and_then(Value::as_str)
            .and_then(gpui_normalize_remote_machine_id)
        else {
            return;
        };
        match command.get("op").and_then(Value::as_str) {
            Some("refresh") => self.run_remote_app_update_request(
                machine_id,
                "/api/appUpdateStatus",
                json!({}),
                AfterRequest::Nothing,
                cx,
            ),
            Some("check") => self.run_remote_app_update_request(
                machine_id,
                "/api/appUpdateCheck",
                json!({}),
                AfterRequest::Follow,
                cx,
            ),
            Some("install") => {
                self.start_remote_app_update(machine_id, EndingSessions::None, cx);
            }
            Some("setAuto") => {
                let enabled = command.get("enabled").and_then(Value::as_bool) == Some(true);
                self.run_remote_app_update_request(
                    machine_id,
                    "/api/appUpdateSetAuto",
                    json!({ "enabled": enabled }),
                    AfterRequest::Nothing,
                    cx,
                )
            }
            _ => {}
        }
    }

    pub(super) fn run_remote_app_update_request(
        &mut self,
        machine_id: String,
        path: &'static str,
        params: Value,
        after: AfterRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let starts_update =
            path == "/api/appUpdateInstall" || matches!(after, AfterRequest::AskThenInstall(_));
        let Some(target) = self.gpui_remote_gxserver_request_target(&machine_id) else {
            with_updates(|updates| {
                updates
                    .entry(machine_id.clone())
                    .or_default()
                    .request_failed("Connect to this machine first.".to_string(), starts_update);
            });
            self.publish_remote_app_update(&machine_id, cx);
            if starts_update {
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| app.publish_updates(cx));
                });
            }
            return;
        };
        with_updates(|updates| updates.entry(machine_id.clone()).or_default().busy = true);
        self.publish_remote_app_update(&machine_id, cx);
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { remote_app_update_request(&target, path, &params) })
                .await;
            let answered = result.is_ok();
            // The install may run there although its answer got lost: following it finds out.
            let install = path == "/api/appUpdateInstall";
            let lost_install = install && result.as_ref().is_err_and(|failure| failure.lost);
            let follow = after == AfterRequest::Follow && (answered || lost_install);
            with_updates(|updates| {
                let entry = updates.entry(machine_id.clone()).or_default();
                entry.busy = false;
                entry.refreshed_at = Some(Instant::now());
                match result {
                    Ok(status) => {
                        entry.status = Some(status);
                        entry.error = None;
                    }
                    Err(failure) => {
                        entry.request_failed(failure.message, starts_update && !lost_install);
                        // The version kept from before this failed read is only a guess; read again soon.
                        entry.refreshed_at =
                            Instant::now().checked_sub(REFRESH_INTERVAL - ERROR_RETRY);
                    }
                }
                if follow {
                    entry.following = true;
                }
            });
            let _ = this.update(cx, |this, cx| {
                this.publish_remote_app_update(&machine_id, cx);
                if follow {
                    this.follow_remote_app_update(machine_id, install, answered, cx);
                } else if let (AfterRequest::AskThenInstall(said), true) = (after, answered) {
                    this.ask_then_install_remote_app_update(machine_id, said, cx);
                } else if starts_update {
                    this.publish_updates(cx);
                }
            });
        })
        .detach();
    }

    /// Polls the machine until the check or the install is over; through the restart the tunnel is gone or replaced, so a missing target or failed read only waits for the next poll.
    fn follow_remote_app_update(
        &mut self,
        machine_id: String,
        install: bool,
        answered: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let started = Instant::now();
        // An install whose answer got lost is only known to run once that computer says so.
        let mut ran = answered;
        let from_version = remote_app_update(&machine_id)
            .and_then(|update| update.status)
            .and_then(|status| remote_running_version(&status).map(str::to_string));
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                background.timer(FOLLOW_POLL).await;
                let target = this
                    .update(cx, |this, _| {
                        this.gpui_remote_gxserver_request_target(&machine_id)
                    })
                    .ok()
                    .flatten();
                let Some(target) = target else {
                    if started.elapsed() > FOLLOW_LIMIT {
                        break;
                    }
                    continue;
                };
                let read = background
                    .spawn(async move {
                        remote_app_update_request(&target, "/api/appUpdateStatus", &json!({}))
                    })
                    .await;
                let Ok(status) = read else {
                    if started.elapsed() > FOLLOW_LIMIT {
                        break;
                    }
                    continue;
                };
                let phase = text(&status, "phase").unwrap_or_default().to_string();
                let pending = status
                    .get("pendingInstall")
                    .is_some_and(|pending| !pending.is_null());
                let updating = pending
                    || matches!(phase.as_str(), "downloading" | "installing" | "restarting");
                ran |= updating
                    || (from_version.is_some()
                        && remote_running_version(&status) != from_version.as_deref());
                let done = !updating
                    && phase != "checking"
                    && (ran || started.elapsed() >= LOST_INSTALL_WAIT);
                with_updates(|updates| {
                    let entry = updates.entry(machine_id.clone()).or_default();
                    entry.status = Some(status.clone());
                    entry.error = None;
                    entry.refreshed_at = Some(Instant::now());
                    if done {
                        entry.following = false;
                    }
                });
                let finished = (done && install && ran).then(|| status.clone());
                let machine = machine_id.clone();
                let from = from_version.clone();
                let _ = this.update(cx, |this, cx| {
                    this.publish_remote_app_update(&machine, cx);
                    if let Some(status) = finished {
                        this.announce_remote_app_update_result(
                            &machine,
                            from.as_deref(),
                            &status,
                            cx,
                        );
                    }
                });
                if done || started.elapsed() > FOLLOW_LIMIT {
                    break;
                }
            }
            with_updates(|updates| {
                if let Some(entry) = updates.get_mut(&machine_id) {
                    entry.following = false;
                    // It is over, so an update still offered there isn't running. A question asked meanwhile keeps its own word.
                    if install {
                        entry.question.get_or_insert(UpdateQuestion::Declined);
                    }
                }
            });
            let _ = this.update(cx, |this, cx| {
                this.publish_remote_app_update(&machine_id, cx);
                // Settings > Updates is only read every few seconds while an update runs, so without this it kept "Updating…" for up to five minutes after the end.
                this.publish_updates(cx);
            });
        })
        .detach();
    }

    fn announce_remote_app_update_result(
        &mut self,
        machine_id: &str,
        from_version: Option<&str>,
        status: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let name = remote_machine_name(machine_id);
        let result = status.get("lastResult").filter(|result| !result.is_null());
        let version = remote_running_version(status);
        let installed = result.is_some_and(|result| text(result, "outcome") == Some("installed"))
            || (from_version.is_some() && version != from_version);
        if installed {
            self.dispatch_gpui_sidebar_toast(
                "success",
                ghostex_i18n::tr("Ghostex updated"),
                &ghostex_i18n::tr_args(
                    "{name} now runs Ghostex {version}.",
                    &[("name", &name), ("version", &version.unwrap_or_default())],
                ),
                cx,
            );
        } else if let Some(message) = result
            .filter(|result| text(result, "outcome") == Some("failed"))
            .and_then(|result| text(result, "message"))
            .or_else(|| {
                (text(status, "phase") == Some("failed"))
                    .then(|| text(status, "message"))
                    .flatten()
            })
        {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                ghostex_i18n::tr("Update did not finish"),
                &format!("{name}: {}", ghostex_i18n::tr_sent(message)),
                cx,
            );
        }
    }

    /// Redraws every window's machine tabs and hands the row to an open Settings window.
    pub(crate) fn publish_remote_app_update(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let view = remote_app_update(machine_id)
            .map(|update| remote_app_update_view(&update))
            .unwrap_or(Value::Null);
        let message =
            json!({ "type": "remoteAppUpdateState", "remoteMachineId": machine_id, "view": view });
        // The Settings window belongs to whichever workspace window opened it.
        self.dispatch_open_gpui_app_modal_message(message.clone(), cx);
        cx.notify();
        self.update_other_workspace_windows(cx, move |app, cx| {
            app.dispatch_open_gpui_app_modal_message(message.clone(), cx);
            cx.notify();
        });
    }
}

impl GhostexGpuiApp {
    /// The machine tab's update mark: its tooltip and the menu item, while an update is available or running there.
    pub(crate) fn remote_app_update_tab_badge(
        &self,
        machine_id: &str,
    ) -> Option<RemoteAppUpdateBadge> {
        let view = remote_app_update_view(&remote_app_update(machine_id)?);
        let busy = view.get("busy").and_then(Value::as_bool) == Some(true);
        let available = view.get("updateAvailable").and_then(Value::as_bool) == Some(true);
        if !busy && !available {
            return None;
        }
        let detail = text(&view, "detail")
            .unwrap_or("Ghostex update")
            .to_string();
        let menu_label = (!busy)
            .then(|| {
                view.get("action")
                    .and_then(|action| text(action, "label"))
                    .map(|label| format!("{label} on this machine"))
            })
            .flatten();
        Some(RemoteAppUpdateBadge {
            busy,
            tooltip: detail,
            menu_label,
        })
    }
}

impl GhostexGpuiApp {
    /// Each remote computer's system as far as this app knows it (`"windows"`, `"macos"` or
    /// `"linux"`), by machine id, for its icon in the sidebar (native_sidebar/machines.rs). A
    /// connected computer says it through its connection (a Windows shell, WSL included, or the
    /// editor platform its probe found); otherwise a computer saved with a WSL distribution is
    /// Windows, and the rest say what their gxserver's update status reported once it was read. A
    /// computer that has never answered is missing, and the sidebar shows the generic remote icon.
    pub(crate) fn remote_machine_systems(&self) -> HashMap<String, &'static str> {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let mut systems: HashMap<String, &'static str> = remote_app_update_machine_ids()
            .into_iter()
            .filter_map(|id| {
                let status = remote_app_update(&id)?.status?;
                let system = match text(&status, "platform")? {
                    "windows" => "windows",
                    "macos" => "macos",
                    "linux" => "linux",
                    _ => return None,
                };
                Some((id, system))
            })
            .collect();
        for machine in settings
            .object()
            .get("remoteMachines")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let wsl = text(machine, "wslDistribution").is_some_and(|name| !name.trim().is_empty());
            if wsl && let Some(id) = gpui_remote_machine_id_from_value(machine) {
                systems.insert(id, "windows");
            }
        }
        for (id, connection) in &self.remote_gxserver_connections {
            let system = match &connection.execution_target {
                GpuiRemoteExecutionTarget::WindowsPowerShell
                | GpuiRemoteExecutionTarget::WindowsWsl { .. } => Some("windows"),
                GpuiRemoteExecutionTarget::PosixHost => {
                    match connection.code_server_component_platform.as_deref() {
                        Some(platform) if platform.starts_with("darwin-") => Some("macos"),
                        Some(platform) if platform.starts_with("linux-") => Some("linux"),
                        _ => None,
                    }
                }
            };
            if let Some(system) = system {
                systems.insert(id.clone(), system);
            }
        }
        systems.extend(self.linked_computer_systems());
        systems
    }
}

/// What a machine tab shows for its Ghostex update.
pub(crate) struct RemoteAppUpdateBadge {
    pub(crate) busy: bool,
    pub(crate) tooltip: String,
    /// The context menu's Update item, absent while an update runs.
    pub(crate) menu_label: Option<String>,
}

/// What a notice card's update button does for a computer whose Ghostex is too old for something
/// (the board's links, the Agents page's hooks, Integrations' tools).
pub(crate) struct RemoteUpdateNoticeButton {
    /// The button's label and the `remoteAppUpdate` op it sends; none when that computer cannot be
    /// updated from here (a build without its updater, a Linux package).
    pub(crate) action: Option<(String, &'static str)>,
    /// An update or a check is running there.
    pub(crate) busy: bool,
    /// What happened, for the card's small line: progress, or why the last try failed.
    pub(crate) detail: Option<String>,
}

/// The card's button for `machine_id`, from the same answer Settings > Devices's Update button reads.
///
/// CDXC:RemoteMachines 2026-12-05 WHY: a card's Update sent `install` blindly, so on a computer
/// with no update downloaded yet the refusal went only to Settings > Devices and the card looked
/// unchanged. It installs only when that computer has an update; otherwise it checks first (the
/// button then turns into Update), and the card shows the progress and the reason it failed.
pub(crate) fn remote_update_notice_button(
    machine_id: &str,
    name: &str,
) -> RemoteUpdateNoticeButton {
    let id = gpui_normalize_remote_machine_id(machine_id).unwrap_or_else(|| machine_id.to_string());
    let Some(update) = remote_app_update(&id) else {
        return RemoteUpdateNoticeButton {
            action: Some((
                ghostex_i18n::tr_args("Check {name} for updates", &[("name", name)]),
                "check",
            )),
            busy: false,
            detail: None,
        };
    };
    let view = remote_app_update_view(&update);
    let busy = view.get("busy").and_then(Value::as_bool) == Some(true);
    let warning = text(&view, "tone") == Some("warning");
    let detail = (busy || warning)
        .then(|| text(&view, "detail").map(str::to_string))
        .flatten();
    let action = view.get("action").and_then(|action| {
        let op = match text(action, "op")? {
            "install" => "install",
            "check" => "check",
            "refresh" => "refresh",
            _ => return None,
        };
        let label = match op {
            "install" => ghostex_i18n::tr_args("Update {name}", &[("name", name)]),
            "check" => ghostex_i18n::tr_args("Check {name} for updates", &[("name", name)]),
            _ => "Try again".to_string(),
        };
        Some((label, op))
    });
    RemoteUpdateNoticeButton {
        action,
        busy,
        detail,
    }
}

/// Adds [`remote_update_notice_button`]'s button, progress and failure to `card`; `press` makes the
/// button send its `remoteAppUpdate` op the way the card's surface reaches the app.
pub(crate) fn with_remote_update_action(
    card: crate::app::window::native_modal_kit::NoticeCard,
    machine_id: &str,
    name: &str,
    press: impl Fn(&'static str) -> crate::app::window::native_modal_kit::BoundPress,
) -> crate::app::window::native_modal_kit::NoticeCard {
    use crate::app::window::native_modal_kit::NoticeAction;
    let button = remote_update_notice_button(machine_id, name);
    let card = card.detail(button.detail);
    match button.action {
        Some((label, op)) => card.action(NoticeAction::primary(label, press(op)).busy(button.busy)),
        None if button.busy => card.action(
            NoticeAction::primary(
                ghostex_i18n::tr_args("Updating {name}", &[("name", name)]),
                press("refresh"),
            )
            .busy(true),
        ),
        None => card,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_that_could_not_start_is_not_running() {
        let mut update = RemoteAppUpdate::default();
        update.request_failed("No answer.".to_string(), false);
        assert_eq!(update.question, None);
        update.request_failed("No answer.".to_string(), true);
        assert_eq!(update.question, Some(UpdateQuestion::Declined));
    }
}
