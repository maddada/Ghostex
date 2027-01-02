//! A click on a terminal of a computer that is still connecting: the terminal opens once the
//! computer is there.
//!
//! CDXC:RemoteMachines 2026-12-31 WHY:
//! Right after a start, a new network or a sleep, the sidebar shows the rows of the user's other computers while the app is still connecting to them. In Classic a click on one did nothing, or said to reconnect the computer, and had to be made again. A chat opens at once with its saved messages (CDXC:RemoteMachines 2026-12-24 in remote_conn/chat_from_row.rs), and Flow asks for a terminal once its computer is there (islands/terminals.rs). What is left is a terminal in Classic, which has nothing to show before. Its click is kept, and the row's icon turns meanwhile, in the icon's own place, because rows never move while a computer connects (the user's words are in packages/gx-core/src/sidebar_view/machine_connection.rs). The user goes first: another press, a key or another session in front ends it, so nothing opens under somebody who went on elsewhere.

use std::time::{Duration, Instant};

use ghostex_gx_core::SessionKey;
use gpui::Context;
use serde_json::json;

use crate::app::core::*;
use crate::app::helpers::gpui_remote_scoped_project_id;
use crate::app::helpers::remote::cloud_box_attach::gpui_is_cloud_box_machine;
use crate::app::helpers::remote::config::gpui_remote_machine_name_from_settings;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::row_open::RowOpen;

/// How long a click is kept for a computer that doesn't connect.
const KEPT_FOR: Duration = Duration::from_secs(30);
/// How often it is looked whether the user went on elsewhere.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// The one click that is kept.
pub(crate) struct RowWait {
    row_id: String,
    machine_id: String,
    /// What the click asked for, and where it opens; `None` when it was no click on the row.
    asked: GpuiSidebarNativeProjectPathActionMessage,
    clicked: Option<(SessionKey, RowOpen)>,
    since: Instant,
    /// The session in front and the one that goes there once its row arrives.
    in_front: [Option<SessionKey>; 2],
    /// The last press in the app so far.
    press: u64,
    _keys: gpui::Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The computer is there, or needs the user, which opening it says.
    Open,
    Wait,
    Forget,
    SayNotConnected,
}

fn next(connecting: bool, went_on_elsewhere: bool, kept_for: Duration) -> Next {
    match (went_on_elsewhere, connecting) {
        (true, _) => Next::Forget,
        (false, false) => Next::Open,
        (false, true) if kept_for >= KEPT_FOR => Next::SayNotConnected,
        (false, true) => Next::Wait,
    }
}

/// Whether another session came to the front than the ones of the click. The first one of a start
/// is the app's own doing.
fn another_in_front(then: &[Option<SessionKey>; 2], now: Option<&SessionKey>) -> bool {
    then[0].is_some() && now.is_some() && then.iter().all(|then| then.as_ref() != now)
}

impl GhostexGpuiApp {
    /// The row whose click is kept.
    pub(crate) fn row_waiting_for_its_computer(&self) -> Option<&str> {
        self.row_wait.as_ref().map(|wait| wait.row_id.as_str())
    }

    /// Whether a click on a row whose computer is out of reach opens it, now or in a moment.
    pub(crate) fn row_opens_while_away(&mut self, row_id: &str) -> bool {
        let click = json!({"type": "selectSession", "sessionId": row_id, "mode": "focus"});
        let Some(plan) = self.gx_store_plan_remote_row_focus(&click) else {
            return false;
        };
        let Some(machine_id) = plan.session.machine.remote_id() else {
            return false;
        };
        // A row stays faded until its computer's list is there, a moment after the connection.
        self.gpui_remote_gxserver_request_target(machine_id)
            .is_some()
            || self.is_connecting_to(machine_id)
            || plan.preferred_interface.as_deref() == Some("chat")
                && self.chat_opens_while_away(&GpuiRemoteAttachSessionKey {
                    remote_machine_id: machine_id.to_string(),
                    project_id: plan.session.project_id.clone(),
                    session_id: plan.session.session_id.clone(),
                })
    }

    /// Whether `machine_id` is being connected, or will be by itself.
    pub(crate) fn is_connecting_to(&self, machine_id: &str) -> bool {
        let state = self.remote_machine_connect_states.get(machine_id);
        let is_there = state.is_some_and(|state| state == "connected")
            && self
                .gpui_remote_gxserver_request_target(machine_id)
                .is_some();
        // A Cloud Box and a shared link say in their own words why they are away.
        !is_there
            && !gpui_is_cloud_box_machine(machine_id)
            && crate::app::gx_store::linked::server(machine_id).is_none()
            && (state.is_some_and(|state| ghostex_gx_core::machine_state_is_busy(state))
                || self.gx_store.remote_reconnect.is_trying(machine_id))
    }

    /// Whether the user clicked a row after `then` whose computer is still connecting.
    pub(crate) fn row_waits_since(&self, then: Instant) -> bool {
        self.row_wait.as_ref().is_some_and(|wait| wait.since > then)
    }

    /// Keeps the open of a session its computer has to be there for. `false` when it isn't
    /// connecting.
    pub(crate) fn keep_open_until_connected(
        &mut self,
        session: &GpuiRemoteAttachSessionReference,
        asked: &GpuiSidebarNativeProjectPathActionMessage,
        cx: &mut Context<Self>,
    ) -> bool {
        let machine_id = session.remote_machine_id.clone();
        if !self.is_connecting_to(&machine_id) {
            return false;
        }
        let key = SessionKey::remote(
            session.remote_machine_id.as_str(),
            session.project_id.as_str(),
            session.session_id.as_str(),
        );
        // Its tab is on screen already and gets its terminal with the connection
        // (workspace_terminals/surfaced_terminals.rs).
        if self.remote_tab_is_on_screen(session) {
            return true;
        }
        let clicked = self.take_row_open(&key).map(|open| (key.clone(), open));
        let app = cx.entity().downgrade();
        let since = Instant::now();
        self.row_wait = Some(RowWait {
            row_id: key.to_sidebar_session_id(),
            machine_id: machine_id.clone(),
            asked: asked.clone(),
            clicked,
            since,
            in_front: [
                self.gx_store.session_in_front().cloned(),
                self.gx_store.session_without_a_row_yet().cloned(),
            ],
            press: crate::app::window::menu_press::latest_press(),
            _keys: cx.intercept_keystrokes(move |event, _, cx| {
                // Letting go of the Option of an Option-click is one, too.
                if event.keystroke.is_modifier_key() {
                    return;
                }
                let app = app.clone();
                // By then the key can have picked the next row, whose wait is another.
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        if app.kept_click_is_from(since) {
                            app.forget_kept_click(cx);
                        }
                    });
                });
            }),
        });
        // Between two tries, this one is worth the next at once.
        self.remote_reconnect_try_now(&machine_id, cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                let goes_on = this.update(cx, |this, cx| {
                    let mine = this.kept_click_is_from(since);
                    if mine {
                        this.look_after_kept_click(cx);
                    }
                    mine
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        true
    }

    fn remote_tab_is_on_screen(&self, session: &GpuiRemoteAttachSessionReference) -> bool {
        // Tab numbers are per project.
        let project =
            gpui_remote_scoped_project_id(&session.remote_machine_id, &session.project_id);
        if self.agents_workspace_project_id.as_deref() != Some(project.as_str()) {
            return false;
        }
        let tab = self
            .remote_attach_sessions
            .get(&GpuiRemoteAttachSessionKey::from(session))
            .copied();
        tab.is_some_and(|tab| {
            let pane = self.agents_workspace.pane_id_for_session(tab);
            pane.and_then(|pane| self.agents_workspace.active_session_in_pane(pane)) == Some(tab)
        })
    }

    fn kept_click_is_from(&self, since: Instant) -> bool {
        self.row_wait
            .as_ref()
            .is_some_and(|wait| wait.since == since)
    }

    /// The user went on elsewhere.
    pub(crate) fn forget_kept_click(&mut self, cx: &mut Context<Self>) {
        if self.row_wait.take().is_some() {
            cx.notify();
        }
    }

    /// A press that GPUI doesn't see, for which macOS says when it was.
    #[cfg(target_os = "macos")]
    pub(crate) fn forget_click_kept_before(&mut self, pressed_at: Instant, cx: &mut Context<Self>) {
        if self
            .row_wait
            .as_ref()
            .is_some_and(|wait| wait.since < pressed_at)
        {
            self.forget_kept_click(cx);
        }
    }

    /// `machine_id` has just connected.
    pub(crate) fn open_kept_click_of(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        if self
            .row_wait
            .as_ref()
            .is_none_or(|wait| wait.machine_id != machine_id)
        {
            return;
        }
        // Once everybody else has heard of the connection.
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.look_after_kept_click(cx));
        });
    }

    fn look_after_kept_click(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = &self.row_wait else {
            return;
        };
        let elsewhere = crate::app::window::menu_press::latest_press() != wait.press
            || crate::cef::page_pressed_since(wait.since)
            || another_in_front(&wait.in_front, self.gx_store.session_in_front());
        let connecting = self.is_connecting_to(&wait.machine_id);
        match next(connecting, elsewhere, wait.since.elapsed()) {
            Next::Wait => {}
            Next::Forget => self.forget_kept_click(cx),
            Next::Open => {
                let Some(wait) = self.row_wait.take() else {
                    return;
                };
                let shows = wait.clicked.is_some()
                    && self
                        .gpui_remote_gxserver_request_target(&wait.machine_id)
                        .is_some();
                self.row_open = wait.clicked;
                self.handle_gpui_remote_session_native_action(wait.asked, cx);
                if shows {
                    self.reveal_floating_sessions(cx);
                }
                cx.notify();
            }
            Next::SayNotConnected => {
                let name = gpui_remote_machine_name_from_settings(&wait.machine_id)
                    .unwrap_or_else(|| "That computer".to_string());
                self.forget_kept_click(cx);
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    &format!("{name} isn't connected yet"),
                    "Ghostex keeps trying. Open the terminal again once it is connected.",
                    cx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_never_lost_without_a_word() {
        let now = Duration::ZERO;
        assert_eq!(next(true, false, now), Next::Wait);
        assert_eq!(next(true, false, KEPT_FOR), Next::SayNotConnected);
        for kept_for in [now, KEPT_FOR] {
            assert_eq!(next(false, false, kept_for), Next::Open);
            // Only by the user, who went on elsewhere.
            assert_eq!(next(false, true, kept_for), Next::Forget);
            assert_eq!(next(true, true, kept_for), Next::Forget);
        }
    }

    #[test]
    fn only_a_session_the_user_went_to_ends_the_wait() {
        let session = |id: &str| Some(SessionKey::local("P1", id));
        let (one, two, three) = (session("s1"), session("s2"), session("s3"));
        let then = [one.clone(), two.clone()];
        assert!(!another_in_front(&then, one.as_ref()));
        assert!(!another_in_front(&then, two.as_ref()));
        assert!(another_in_front(&then, three.as_ref()));
        // Its last session was closed; the app's first one after a start.
        assert!(!another_in_front(&then, None));
        assert!(!another_in_front(&[None, None], one.as_ref()));
    }
}
