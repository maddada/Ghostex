//! Remote screen, as the app follows it on every computer: this computer's status draws the
//! shared-screen bar and raises the ask-once prompt, a connected computer's decides whether its
//! Open screen entries show (the sidebar menu, the computer's dialog in Settings > Devices and
//! Quick Access).
//!
//! CDXC:RemoteScreen 2026-12-14 DECISION:
//! The user's picks on the Remote screen controls page: Open screen shows in the connected
//! computer's dialog, the sidebar's menu and Quick Access, and only for a computer with Remote
//! screen turned on (Q665). Since 2026-12-14 (Q1513, "Button on the computer's card"; supersedes
//! the part of Q665 that hid the row while off) a connected computer whose gxserver has
//! `remoteScreenSwitch` and has Remote screen off shows Turn on instead, on its card in the rail's
//! Remote view and in its dialog in Settings > Devices, so it can be turned on without being at that
//! computer (server/src/remote_screen/switch.rs). Since 2026-12-28 ("make screen control enabled by
//! default please for connected pcs") this app presses that Turn on by itself for a connected
//! computer where nobody ever touched the switch. The ask-once prompt is "Allow screen control?" with "<device> wants to
//! view and control this computer's screen. You can stop sharing at any time." and Decline, Allow
//! once, Always allow, as drawn (Q666); while someone views this computer a thin bar runs across
//! the top of the Ghostex window, "Your screen is shared with <device>", with Stop sharing (Q667).
//! Since 2026-12-17 ("we need to allow listening to audio on the screen we're accessing") the prompt
//! adds "and hear its sound" while this computer's Sound switch is on, and the bar says "Your screen
//! and sound are shared" while a viewer has its sound on.
//! The status comes from each computer's gxserver: read when its event stream goes live, then
//! from its `remoteScreenStateChanged` frames.
//! SEE-ALSO: packages/gx-protocol/src/remote_screen.rs, server/src/remote_screen/watch.rs.

#[cfg(target_os = "macos")]
mod guide;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ghostex_gx_core::MachineId;
use ghostex_gx_protocol::remote_screen::{
    MacosVersion, RemoteScreenPendingApproval, RemoteScreenScope, RemoteScreenStatus,
};
use gpui::AnyElement;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_gxserver_rpc_result_waiting_out_restart, gpui_gxserver_rpc_result_with_code,
    gpui_remote_gxserver_post_typed_operation, gxserver_post_typed_operation,
    parse_gpui_gxserver_rpc_result, titlebar_active_text_color, titlebar_inactive_text_color,
    titlebar_popup_menu_hover_color,
};
use crate::app::window::remote_screen::shared_bar::{
    SharedBarColors, SharedBarState, shared_screen_bar,
};
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, RemoteScreenDecision,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(10);
/// The ask-once notices' toast ids start with this, then the request's id.
const ASK_ID_PREFIX: &str = "remote-screen-ask-";

const ASK_BY_DEFAULT_EVERY: Duration = Duration::from_secs(10 * 60);

thread_local! {
    /// Each computer's last status (`""` is this computer, else the saved machine id).
    static STATUS: RefCell<HashMap<String, RemoteScreenStatus>> = RefCell::new(HashMap::new());
    static LOCAL_STATUS_REVISION: Cell<u64> = const { Cell::new(0) };
    /// An answer and its status read both lost contact. Recheck on the next local status.
    static RECHECK_ASKS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The connected computers whose Turn on is on its way.
    static TURNING_ON: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// When each connected computer was last asked to turn on by default.
    static ASKED_BY_DEFAULT: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
}

fn machine_key(machine: &MachineId) -> String {
    machine.remote_id().unwrap_or_default().to_string()
}

fn status_of(key: &str) -> Option<RemoteScreenStatus> {
    STATUS.with(|status| status.borrow().get(key).cloned())
}

/// Whether another device looks at this computer's screen now, and so may be what clicks on it.
pub(crate) fn this_screen_is_viewed() -> bool {
    status_of("").is_some_and(|status| status.viewer_count > 0)
}

fn answerable_asks(
    status: &RemoteScreenStatus,
) -> impl Iterator<Item = &RemoteScreenPendingApproval> {
    let now = chrono::Utc::now().timestamp_millis() as u64;
    status
        .pending_approvals
        .iter()
        .filter(move |pending| status.enabled && pending.expires_at_ms > now)
}

fn post(
    target: Option<crate::app::model::GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: &Value,
) -> Result<Value, String> {
    let (_, body) = match &target {
        None => gxserver_post_typed_operation(path, params, RPC_TIMEOUT)?,
        Some(target) => {
            gpui_remote_gxserver_post_typed_operation(target, path, params, RPC_TIMEOUT)?
        }
    };
    parse_gpui_gxserver_rpc_result(&body)
}

/// That computer's lock screen is up (`""` is this computer, else the saved machine id): its
/// remote screen window shows the locked strip (window/remote_screen/window.rs).
pub(crate) fn remote_screen_locked(key: &str) -> bool {
    status_of(key).is_some_and(|status| status.locked)
}

/// Why that computer's stream that started at `started_at_ms` ended by itself, if it did: the
/// remote screen window then says so in place of the last picture.
pub(crate) fn remote_screen_stop_problem(
    key: &str,
    started_at_ms: u64,
) -> Option<ghostex_gx_protocol::remote_screen::RemoteScreenProblem> {
    let status = status_of(key)?;
    if status.running || status.stop_problem_at_ms? < started_at_ms {
        return None;
    }
    status.stop_problem
}

/// What works only in part on that computer's stream that started at `started_at_ms`, as its
/// gxserver says now (the Accessibility problem goes once it is allowed, CDXC:RemoteScreen
/// 2026-12-18 in server/src/remote_screen/watch.rs); `None` when the status is about another
/// stream or the computer's gxserver doesn't say.
/// That computer's Picture while things move (`sharp`, `balanced` or `smooth`), from a gxserver
/// that has the setting; the remote screen window's Quality menu shows it.
pub(crate) fn remote_screen_quality(key: &str) -> Option<String> {
    status_of(key)?.quality
}

pub(crate) fn remote_screen_live_problems(
    key: &str,
    started_at_ms: u64,
) -> Option<Vec<ghostex_gx_protocol::remote_screen::RemoteScreenProblem>> {
    let status = status_of(key)?;
    if !status.running || status.started_at_ms != Some(started_at_ms) {
        return None;
    }
    status.problems
}

/// What a connected Mac with Remote screen on still has to allow before you can see or control it
/// ("MacBook 14 still needs Accessibility …"), from its status; `None` when nothing is off or it
/// can't say (CDXC:RemoteScreen 2026-12-17 in server/src/remote_screen/permissions.rs).
pub(crate) fn remote_screen_permission_hint(machine_id: &str, name: &str) -> Option<String> {
    let status = status_of(machine_id)?;
    if !status.enabled {
        return None;
    }
    let macos = status
        .macos_version
        .as_deref()
        .and_then(MacosVersion::parse);
    crate::app::window::settings_modal::tabs::remote::still_needs(status.permissions?, macos, name)
}

/// Remote screen is on for this computer.
pub(crate) fn remote_screen_on_here() -> bool {
    status_of("").is_some_and(|status| status.enabled)
}

/// Closes this Mac's own Remote screen guide, whose card Settings > System > Permissions shows its
/// steps in (mac_permissions/walk.rs).
pub(crate) fn stop_remote_screen_guide() {
    #[cfg(target_os = "macos")]
    guide::stop();
}

/// Its last card, once both lists are done: the check of Remote Desktop, which macOS can't answer.
pub(crate) fn show_remote_desktop_check(cx: &mut gpui::Context<GhostexGpuiApp>) {
    #[cfg(target_os = "macos")]
    guide::open(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

impl GhostexGpuiApp {
    /// Reads a computer's status when its event stream goes live. A connected computer whose
    /// gxserver has no Remote screen is not asked.
    pub(crate) fn remote_screen_refresh_status(
        &mut self,
        machine: MachineId,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = match machine.remote_id() {
            None => None,
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) if target.capabilities.remote_screen => Some(target),
                _ => return,
            },
        };
        let read = cx.background_executor().spawn(async move {
            post(target, "/api/remoteScreenStatus", &json!({}))
                .ok()
                .and_then(|value| serde_json::from_value::<RemoteScreenStatus>(value).ok())
        });
        cx.spawn(async move |this, cx| {
            if let Some(status) = read.await {
                let _ = this.update(cx, |this, cx| {
                    this.remote_screen_apply_status(machine, status, cx)
                });
            }
        })
        .detach();
    }

    /// A computer's status, from a read or a `remoteScreenStateChanged` frame.
    pub(crate) fn remote_screen_apply_status(
        &mut self,
        machine: MachineId,
        status: RemoteScreenStatus,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = machine_key(&machine);
        if machine.is_local() {
            LOCAL_STATUS_REVISION.set(LOCAL_STATUS_REVISION.get().wrapping_add(1));
            self.remote_screen_sync_asks(&status, cx);
            #[cfg(target_os = "macos")]
            if status.open_permission_guide {
                guide::open(cx);
            }
            // Broadcast mode follows this computer's screen being shared (broadcast_auto.rs). The
            // first status after a start also turns off a Broadcast mode this computer turned on
            // for a sharing that ended while the app was closed.
            let previous = status_of(&key);
            let was_running = previous.as_ref().is_some_and(|old| old.running);
            if status.running != was_running || previous.is_none() {
                self.broadcast_follow_remote_screen(status.running, cx);
            }
        }
        let enabled = status.enabled;
        let never_chosen = status.never_chosen;
        let was_enabled = STATUS
            .with(|all| all.borrow_mut().insert(key, status))
            .is_some_and(|old| old.enabled);
        // An open remote screen window shows that computer's locked strip.
        crate::app::window::remote_screen::window::notify_remote_screen_windows(cx);
        // An open Settings window shows Open screen in that computer's dialog.
        if !machine.is_local() && enabled != was_enabled {
            self.publish_remote_machine_connect_states(cx);
        }
        if let Some(machine_id) = machine.remote_id().filter(|_| !enabled && never_chosen) {
            self.remote_screen_turn_on_by_default(machine_id.to_string(), cx);
        }
        cx.notify();
    }

    /// Turns Remote screen on there while nobody has chosen (the CDXC 2026-12-28 decision in
    /// server/src/remote_screen/switch.rs; that gxserver checks it again).
    fn remote_screen_turn_on_by_default(
        &mut self,
        machine_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        // A saved entry can lead back to this computer, and a cloud box has no screen to share.
        let this_computer = self
            .remote_gxserver_connections
            .get(&machine_id)
            .is_some_and(|connection| connection.this_computer);
        if this_computer
            || ghostex_gx_core::cloud_boxes::is_cloud_box_machine(&MachineId::Remote(
                machine_id.clone(),
            ))
            || !self.remote_screen_can_turn_on(&machine_id)
        {
            return;
        }
        // One that couldn't save it is asked again when it next says how it is, but not all the time.
        let asked_lately = ASKED_BY_DEFAULT.with(|asked| {
            let mut asked = asked.borrow_mut();
            let lately = asked
                .get(&machine_id)
                .is_some_and(|at| at.elapsed() < ASK_BY_DEFAULT_EVERY);
            if !lately {
                asked.insert(machine_id.clone(), Instant::now());
            }
            lately
        });
        if asked_lately {
            return;
        }
        self.remote_screen_send_turn_on(machine_id, true, cx);
    }

    /// A connected computer has Remote screen turned on, so its Open screen entries show.
    pub(crate) fn remote_screen_open_available(&self, machine_id: &str) -> bool {
        self.gpui_remote_gxserver_request_target(machine_id)
            .is_some_and(|target| target.capabilities.remote_screen)
            && status_of(machine_id).is_some_and(|status| status.enabled)
    }

    /// The connected computers whose Open screen shows, as `(machine id, name)`.
    pub(crate) fn remote_screen_open_machines(&self) -> Vec<(String, String)> {
        let keys: Vec<String> = STATUS.with(|all| {
            all.borrow()
                .iter()
                .filter(|(key, status)| !key.is_empty() && status.enabled)
                .map(|(key, _)| key.clone())
                .collect()
        });
        let mut machines: Vec<(String, String)> = keys
            .into_iter()
            .filter(|machine_id| self.remote_screen_open_available(machine_id))
            .map(|machine_id| {
                let name = crate::app::helpers::gpui_remote_machine_name_from_settings(&machine_id)
                    .unwrap_or_else(|| machine_id.clone());
                (machine_id, name)
            })
            .collect();
        machines.sort_by(|a, b| a.1.cmp(&b.1));
        machines
    }

    /// A connected computer has Remote screen off and lets you turn it on from here, so its card
    /// shows Turn on (server/src/remote_screen/switch.rs).
    pub(crate) fn remote_screen_can_turn_on(&self, machine_id: &str) -> bool {
        self.gpui_remote_gxserver_request_target(machine_id)
            .is_some_and(|target| target.capabilities.remote_screen_switch)
            && status_of(machine_id).is_some_and(|status| !status.enabled)
    }

    /// That computer's Turn on is on its way.
    pub(crate) fn remote_screen_turning_on(&self, machine_id: &str) -> bool {
        TURNING_ON.with(|turning| turning.borrow().contains(machine_id))
    }

    /// The connected computers whose card shows Turn on, as machine ids.
    pub(crate) fn remote_screen_turn_on_machines(&self) -> Vec<String> {
        let keys: Vec<String> = STATUS.with(|all| {
            all.borrow()
                .iter()
                .filter(|(key, status)| !key.is_empty() && !status.enabled)
                .map(|(key, _)| key.clone())
                .collect()
        });
        keys.into_iter()
            .filter(|machine_id| self.remote_screen_can_turn_on(machine_id))
            .collect()
    }

    /// Turn on: asks that computer's gxserver to switch its Remote screen on, then shows Open
    /// screen from its answer.
    pub(crate) fn remote_screen_turn_on(
        &mut self,
        machine_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.remote_screen_send_turn_on(machine_id, false, cx);
    }

    /// `by_default`: nobody pressed anything, so it changes nothing where somebody has chosen and
    /// a failure stays quiet; Turn on is still there.
    fn remote_screen_send_turn_on(
        &mut self,
        machine_id: String,
        by_default: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_screen_turning_on(&machine_id) {
            return;
        }
        let Some(target) = self
            .gpui_remote_gxserver_request_target(&machine_id)
            .filter(|target| target.capabilities.remote_screen_switch)
        else {
            return;
        };
        TURNING_ON.with(|turning| turning.borrow_mut().insert(machine_id.clone()));
        self.publish_remote_machine_connect_states(cx);
        cx.notify();
        let set = cx.background_executor().spawn(async move {
            // The switch is saved through that computer's app and confirmed from its settings file.
            let (_, body) = gpui_remote_gxserver_post_typed_operation(
                &target,
                "/api/remoteScreenSwitch",
                &json!({ "action": "set", "on": true, "byDefault": by_default }),
                Duration::from_secs(30),
            )?;
            parse_gpui_gxserver_rpc_result(&body)
        });
        cx.spawn(async move |this, cx| {
            let answer = set.await;
            let _ = this.update(cx, |this, cx| {
                TURNING_ON.with(|turning| turning.borrow_mut().remove(&machine_id));
                match answer.and_then(|value| {
                    serde_json::from_value::<RemoteScreenStatus>(value).map_err(|e| e.to_string())
                }) {
                    Ok(status) => {
                        this.remote_screen_apply_status(
                            MachineId::Remote(machine_id.clone()),
                            status,
                            cx,
                        );
                    }
                    Err(_) if by_default => {}
                    Err(error) => {
                        let name = crate::app::helpers::gpui_remote_machine_name_from_settings(
                            &machine_id,
                        )
                        .unwrap_or_else(|| machine_id.clone());
                        this.dispatch_gpui_workspace_action_toast(
                            "warning",
                            "Remote screen didn't turn on",
                            &format!("{name} said: {error}"),
                            cx,
                        );
                    }
                }
                this.publish_remote_machine_connect_states(cx);
                this.refresh_native_machine_card(&machine_id);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a connected computer's screen in its own window (window/remote_screen/).
    pub(crate) fn remote_screen_open(&mut self, machine_id: String, cx: &mut gpui::Context<Self>) {
        if self.offer_link_access(&machine_id, cx) {
            return;
        }
        if let Err(error) = self.open_remote_screen_window(Some(machine_id), None, cx) {
            self.dispatch_gpui_workspace_action_toast("warning", "Screen did not open", &error, cx);
        }
    }

    /// Stop sharing on the bar: ends the stream for every viewer at once (`force`; without it
    /// gxserver ends only the caller's own viewer).
    fn remote_screen_stop_sharing(&mut self, cx: &mut gpui::Context<Self>) {
        let stop = cx
            .background_executor()
            .spawn(async move { post(None, "/api/remoteScreenStop", &json!({ "force": true })) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = stop.await {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_gpui_workspace_action_toast_with_details(
                        "warning",
                        "Sharing did not stop",
                        "Try again, or turn off “Show this screen on my other devices” in Settings > Devices.",
                        &error,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Mute or unmute the phone microphone for this sharing session only (does not change
    /// `remoteScreenMic` in Settings).
    fn remote_screen_set_session_mic_mute(&mut self, muted: bool, cx: &mut gpui::Context<Self>) {
        let call = cx.background_executor().spawn(async move {
            post(None, "/api/remoteScreenMicMute", &json!({ "muted": muted }))
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_gpui_workspace_action_toast_with_details(
                        "warning",
                        if muted {
                            "Microphone did not mute"
                        } else {
                            "Microphone did not unmute"
                        },
                        "Try again, or stop sharing.",
                        &error,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// One "Allow screen control?" notice per waiting request; a request answered or expired
    /// takes its notice down.
    fn remote_screen_sync_asks(
        &mut self,
        status: &RemoteScreenStatus,
        cx: &mut gpui::Context<Self>,
    ) {
        let old = status_of("");
        // Drop any stale retry entries whenever the host's sharing epoch advances across off/on.
        let epoch_changed = old
            .as_ref()
            .and_then(|o| o.sharing_epoch)
            .zip(status.sharing_epoch)
            .is_some_and(|(prev, next)| prev != next);
        let retry = if epoch_changed {
            let _ = RECHECK_ASKS.take();
            HashSet::new()
        } else {
            RECHECK_ASKS.take()
        };
        // The notice says whether the sound is asked for too (CDXC:RemoteScreen 2026-12-17), so
        // it follows the Sound switch.
        let same_sound = old
            .as_ref()
            .is_some_and(|old| old.sound_enabled == status.sound_enabled);
        let shown: Vec<String> = old
            .map(|old| {
                old.pending_approvals
                    .into_iter()
                    .map(|pending| pending.approval_id)
                    .collect()
            })
            .unwrap_or_default();
        for approval_id in &shown {
            if !answerable_asks(status).any(|pending| &pending.approval_id == approval_id) {
                self.remove_gpui_app_toast(&format!("{ASK_ID_PREFIX}{approval_id}"), cx);
            }
        }
        for pending in answerable_asks(status) {
            let already_shown_same =
                !epoch_changed && same_sound && shown.contains(&pending.approval_id);
            if already_shown_same && !retry.contains(&pending.approval_id) {
                continue;
            }
            self.show_remote_screen_ask(pending, status.sound_enabled, status.sharing_epoch, cx);
        }
    }

    fn show_remote_screen_ask(
        &mut self,
        pending: &RemoteScreenPendingApproval,
        sound_enabled: bool,
        sharing_epoch: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let device = if pending.device_name.trim().is_empty() {
            "A device".to_string()
        } else {
            pending.device_name.clone()
        };
        let description = if sound_enabled {
            format!(
                "{device} wants to view and control this computer's screen and hear its sound. You can stop sharing at any time."
            )
        } else {
            format!(
                "{device} wants to view and control this computer's screen. You can stop sharing at any time."
            )
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: format!("{ASK_ID_PREFIX}{}", pending.approval_id),
                level: GpuiAppToastLevel::Warning,
                title: "Allow screen control?".to_string(),
                description: Some(description),
                copy_text: None,
                action: Some(GpuiAppToastAction::RemoteScreenApproval {
                    approval_id: pending.approval_id.clone(),
                    decision: RemoteScreenDecision::Decline,
                    sharing_epoch,
                }),
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    // The same phone joins its pending request on reconnect. Only a fresh read can
    // confirm that the click didn't settle it; a newer event can still cancel it.
    fn retry_remote_screen_ask(
        &mut self,
        approval_id: String,
        refreshed: Option<RemoteScreenStatus>,
        revision: u64,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(current) = status_of("") else {
            return false;
        };
        if !answerable_asks(&current).any(|pending| pending.approval_id == approval_id) {
            return false;
        }
        let Some(refreshed) = refreshed else {
            RECHECK_ASKS.with(|ids| ids.borrow_mut().insert(approval_id));
            return false;
        };
        if let (Some(current_epoch), Some(refreshed_epoch)) =
            (current.sharing_epoch, refreshed.sharing_epoch)
            && current_epoch != refreshed_epoch
        {
            return false;
        }
        let Some(pending) =
            answerable_asks(&refreshed).find(|pending| pending.approval_id == approval_id)
        else {
            return false;
        };
        // A status event during the RPC may already have changed the notice’s sound wording.
        let newest = if LOCAL_STATUS_REVISION.get() == revision {
            &refreshed
        } else {
            &current
        };
        self.show_remote_screen_ask(pending, newest.sound_enabled, newest.sharing_epoch, cx);
        true
    }

    /// Decline, Allow once or Always allow on the ask-once notice.
    pub(crate) fn remote_screen_answer(
        &mut self,
        approval_id: String,
        decision: RemoteScreenDecision,
        card_sharing_epoch: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let revision = LOCAL_STATUS_REVISION.get();
        let sharing_epoch = effective_answer_sharing_epoch(
            card_sharing_epoch,
            status_of("").and_then(|status| status.sharing_epoch),
        );
        let mut params = json!({ "approvalId": approval_id, "decision": decision.wire() });
        if let Some(epoch) = sharing_epoch {
            params["sharingEpoch"] = json!(epoch);
        }
        let answer = cx.background_executor().spawn(async move {
            let error = gpui_gxserver_rpc_result_with_code(
                "/api/remoteScreenApprove",
                &params,
                RPC_TIMEOUT,
            )
            .err()?;
            let refreshed = match error.code.as_deref() {
                Some("notFound" | "remoteScreenOff") => None,
                _ => gpui_gxserver_rpc_result_waiting_out_restart(
                    "/api/remoteScreenStatus",
                    &json!({}),
                    RPC_TIMEOUT,
                )
                .ok()
                .and_then(|value| serde_json::from_value(value).ok()),
            };
            Some((error, refreshed))
        });
        cx.spawn(async move |this, cx| {
            if let Some((error, refreshed)) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    let message = match error.code.as_deref() {
                        Some("notFound" | "remoteScreenOff") => &error.message,
                        _ => {
                            if this.retry_remote_screen_ask(approval_id, refreshed, revision, cx) {
                                "Ghostex couldn't verify your answer. Choose again on this computer."
                            } else {
                                "Ghostex couldn't verify your answer. Try Open screen again on the other device."
                            }
                        }
                    };
                    this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Answer did not go through",
                        message,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// The thin bar across the top of the window while someone sees this computer's screen.
    pub(crate) fn render_remote_screen_shared_bar(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let status = status_of("")?;
        if !status.running && !status.agent_active {
            return None;
        }
        let viewer = status.running.then(|| {
            status
                .viewer_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "another device".to_string())
        });
        let other_viewers = (status.viewer_count as usize).saturating_sub(1);
        let (scope_label, scope_is_window) = shared_bar_scope_label(&status);
        let mic_muted = status.mic_enabled && status.mic_muted;
        let next_mute = !mic_muted;
        let on_toggle_mic_mute = (status.mic_active || mic_muted).then(|| {
            let listener = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                this.remote_screen_set_session_mic_mute(next_mute, cx);
            });
            Box::new(listener)
                as Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>
        });
        // The traffic lights sit at the window's top left on the Mac, over this bar.
        let leading = if cfg!(target_os = "macos") {
            78.0
        } else {
            12.0
        };
        Some(shared_screen_bar(
            SharedBarState {
                viewer: viewer.as_deref(),
                other_viewers,
                scope_label: scope_label.as_deref(),
                scope_is_window,
                listening: status.listening,
                mic_active: status.mic_active,
                mic_muted_for_session: mic_muted,
            },
            SharedBarColors {
                text: titlebar_active_text_color(),
                muted: titlebar_inactive_text_color(),
                wash: titlebar_popup_menu_hover_color(),
            },
            leading,
            on_toggle_mic_mute,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.remote_screen_stop_sharing(cx);
            }),
        ))
    }
}

fn shared_bar_scope_label(status: &RemoteScreenStatus) -> (Option<String>, bool) {
    match status.scope.as_ref() {
        Some(RemoteScreenScope::Window {
            title, app_name, ..
        }) => {
            let name = title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| app_name.as_deref().map(str::trim).filter(|s| !s.is_empty()));
            let label = match name {
                Some(name) => format!("Only {name}"),
                None => "Only this window".to_string(),
            };
            (Some(label), true)
        }
        Some(RemoteScreenScope::Display { name, display_id }) => {
            let label = match name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(n) if n.chars().all(|c| c.is_ascii_digit()) => format!("Display {n}"),
                Some(n) => n.to_string(),
                None => display_id
                    .map(|id| format!("Display {id}"))
                    .unwrap_or_default(),
            };
            if label.is_empty() {
                (None, false)
            } else {
                (Some(label), false)
            }
        }
        _ if status.window_id.is_some() || status.window_scope_locked => {
            (Some("Only this window".to_string()), true)
        }
        _ => (None, false),
    }
}

/// Picks the `sharingEpoch` sent with an approval card click: the card's own stamped epoch wins
/// over any newer `status_of("")` so a late click on a pre-off/on card cannot inherit the new epoch.
fn effective_answer_sharing_epoch(
    card_sharing_epoch: Option<u64>,
    live_status_epoch: Option<u64>,
) -> Option<u64> {
    card_sharing_epoch.or(live_status_epoch)
}

#[cfg(test)]
mod sharing_epoch_tests {
    use super::effective_answer_sharing_epoch;

    #[test]
    fn card_epoch_wins_over_newer_live_status_epoch() {
        assert_eq!(effective_answer_sharing_epoch(Some(3), Some(4)), Some(3));
        assert_eq!(effective_answer_sharing_epoch(None, Some(4)), Some(4));
        assert_eq!(effective_answer_sharing_epoch(None, None), None);
    }
}
