//! What happens beside a link that is still there: another one is opened when it falls silent, and
//! a gxserver that stays away behind it is started.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! A link whose network went away under it (another Wi-Fi, a sleep, a new address) was kept until
//! ssh gave up on it, and only then was the computer connected again: 52 s in the lab, and a third
//! of the links that ended on the user's computer in a week ended like that. A silent link can
//! also just be slow, and ending one that still works was GitHub #361. So nothing is decided about
//! it any earlier than before: another one is opened beside it at once, and takes over only when
//! it answers while the old one is still silent.
//! SEE-ALSO: helpers/remote/network_change.rs, helpers/remote/websocket_presentation.rs (the
//! pulse), reconnect.rs (the connect both share), reconnect_ladder.rs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;

use super::reconnect_ladder::is_stop_state;
use crate::app::core::*;
use crate::app::helpers::remote::connect::*;
use crate::app::helpers::remote::link_log::*;
use crate::app::helpers::remote::network_change::{NetworkChange, NetworkWatch};
use crate::app::helpers::remote::tunnel_liveness::gpui_remote_tunnel_last_answer;
use crate::app::helpers::*;
use crate::shared_settings;

/// How often a sleep or another network is looked for.
const LOOK_FOR_A_CHANGE_EVERY: Duration = Duration::from_secs(1);
/// How long a link may take to answer after a change before another one is opened beside it. Short,
/// because one too many costs a login and the old link is asked on meanwhile ([`OldLink`]).
const ANSWERS_AFTER_A_CHANGE_WITHIN: Duration = Duration::from_millis(300);
/// How long each later question may take.
const ANSWERS_WITHIN: Duration = Duration::from_millis(1500);
/// The least time the old link gets to answer, however fast the new one was there.
const OLD_LINK_ASKED_FOR: Duration = Duration::from_millis(300);
/// How old its last answer may be when the new one is there. One that answered before that is asked
/// once more and gets as long for it, so that a slow link that stalls for a while is kept (GitHub
/// #361).
const OLD_LINK_ANSWERED_WITHIN: Duration = Duration::from_secs(5);
/// How long a link that was silent after a change is asked again; the watchdog has decided by then.
const ASKED_AFTER_A_CHANGE_FOR: Duration = Duration::from_secs(60);
/// How long silence alone opens no other link after one that wasn't needed, and after one that took
/// over. A link that is always this slow would otherwise be replaced again and again (GitHub #361).
const REST_AFTER_ONE_TOO_MANY: Duration = Duration::from_secs(60);
const REST_AFTER_A_SWAP: Duration = Duration::from_secs(5 * 60);
/// The same after an answer that only the user can change, such as a refused login.
const REST_WITHOUT_THE_USER: Duration = Duration::from_secs(60 * 60);

/// Asks a link for a sign of life all the while another one is opened beside it. Signing in takes
/// several times as many round trips as one answer, so an old link that works has answered by then,
/// on a slow network too.
pub(crate) struct OldLink {
    local_port: u16,
    started: Instant,
    last_answer: Arc<Mutex<Option<Instant>>>,
    asked_enough: Arc<AtomicBool>,
}

impl OldLink {
    pub(crate) fn ask(local_port: u16) -> Self {
        let link = Self {
            local_port,
            started: Instant::now(),
            last_answer: Arc::default(),
            asked_enough: Arc::default(),
        };
        let (last_answer, asked_enough) = (link.last_answer.clone(), link.asked_enough.clone());
        let _ = std::thread::Builder::new()
            .name("ghostex-remote-probe".into())
            .spawn(move || {
                while !asked_enough.load(Ordering::SeqCst) {
                    let pause =
                        if ghostex_paths::port_conflict::open_health(local_port, ANSWERS_WITHIN)
                            .is_some()
                        {
                            *last_answer.lock().unwrap_or_else(|held| held.into_inner()) =
                                Some(Instant::now());
                            Duration::from_millis(500)
                        } else {
                            Duration::from_millis(100)
                        };
                    std::thread::sleep(pause);
                }
            });
        link
    }

    /// Whether it still answers, these questions or any other request since they began: a link too
    /// slow for them can still bring a chat (GitHub #361). Blocks for a moment when it was hardly
    /// asked yet, and for up to [`OLD_LINK_ANSWERED_WITHIN`] when it has answered but not lately.
    pub(crate) fn answered(self) -> bool {
        std::thread::sleep(OLD_LINK_ASKED_FOR.saturating_sub(self.started.elapsed()));
        let Some(last) = self.latest_answer() else {
            return false;
        };
        if last.elapsed() < OLD_LINK_ANSWERED_WITHIN {
            return true;
        }
        // Another request or the background probe can succeed while this last check waits.
        ghostex_paths::port_conflict::open_health(self.local_port, OLD_LINK_ANSWERED_WITHIN)
            .is_some()
            || self.latest_answer().is_some_and(|at| at > last)
    }

    fn latest_answer(&self) -> Option<Instant> {
        let probe = *self
            .last_answer
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        probe
            .max(gpui_remote_tunnel_last_answer(self.local_port))
            .filter(|at| *at >= self.started)
    }
}

impl Drop for OldLink {
    fn drop(&mut self) {
        self.asked_enough.store(true, Ordering::SeqCst);
    }
}

impl GhostexGpuiApp {
    /// Looks for a sleep or another network as long as this window is there. On a thread of its
    /// own, so that the window is woken only when there was one.
    pub(crate) fn start_network_watch(&mut self, cx: &mut gpui::Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let _ = std::thread::Builder::new()
            .name("ghostex-network-watch".into())
            .spawn(move || {
                let mut watch = NetworkWatch::default();
                while !tx.is_closed() {
                    if let Some(change) = watch.look(LOOK_FOR_A_CHANGE_EVERY) {
                        let _ = tx.unbounded_send(change);
                    }
                    std::thread::sleep(LOOK_FOR_A_CHANGE_EVERY);
                }
            });
        cx.spawn(async move |this, cx| {
            while let Some(change) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.note_network_change(change, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    fn note_network_change(&mut self, change: NetworkChange, cx: &mut gpui::Context<Self>) {
        gpui_log_remote_link_event(
            "networkChanged",
            serde_json::json!({ "slept": change == NetworkChange::Slept }),
        );
        let connected: Vec<(String, u16)> = self
            .remote_gxserver_connections
            .iter()
            .map(|(machine_id, connection)| (machine_id.clone(), connection.local_port))
            .collect();
        for (machine_id, local_port) in connected {
            self.check_remote_link_after_change(machine_id, local_port, cx);
        }
        self.remote_reconnect_waiting_ones_now(cx);
    }

    fn check_remote_link_after_change(
        &mut self,
        machine_id: String,
        local_port: u16,
        cx: &mut gpui::Context<Self>,
    ) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let spawned = std::thread::Builder::new()
            .name("ghostex-remote-probe".into())
            .spawn(move || {
                let started = Instant::now();
                let mut silent = false;
                while started.elapsed() < ASKED_AFTER_A_CHANGE_FOR && !tx.is_closed() {
                    let within = if silent {
                        ANSWERS_WITHIN
                    } else {
                        ANSWERS_AFTER_A_CHANGE_WITHIN
                    };
                    let answers =
                        ghostex_paths::port_conflict::open_health(local_port, within).is_some();
                    if silent == answers {
                        silent = !answers;
                        let _ = tx.unbounded_send(silent);
                    }
                    if answers {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Some(silent) = rx.next().await {
                let same = this.update(cx, |this, cx| {
                    let same = this
                        .remote_gxserver_connections
                        .get(&machine_id)
                        .is_some_and(|connection| connection.local_port == local_port);
                    if same {
                        this.note_remote_link_silent(&machine_id, silent, true, cx);
                    }
                    same
                });
                if !same.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(crate) fn note_remote_link_silent(
        &mut self,
        machine_id: &str,
        silent: bool,
        after_change: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(connection) = self.remote_gxserver_connections.get_mut(machine_id) else {
            return;
        };
        connection.silent = silent;
        // A forward in the user's own SSH master is as silent as that master.
        if silent && connection.child.is_some() {
            self.remote_reconnect_beside(machine_id, after_change, cx);
        }
    }

    /// Whether what attempt `number` beside a link brought is to be used, as any reconnect's is:
    /// not when the machine's own link is still there and answered meanwhile, or when nothing
    /// better came.
    pub(crate) fn take_link_beside(
        &mut self,
        machine_id: &str,
        number: u64,
        state: GpuiRemoteGxserverConnectState,
        old_link_answered: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let ladder = &mut self.gx_store.remote_reconnect;
        if !ladder.end_beside(machine_id, number) {
            return false;
        }
        if matches!(state, GpuiRemoteGxserverConnectState::Connected) {
            let taken =
                !old_link_answered || !self.remote_gxserver_connections.contains_key(machine_id);
            if taken {
                self.give_way_to_link_beside(machine_id, cx);
            }
            self.gx_store.remote_reconnect.rest_beside(
                machine_id,
                if taken {
                    REST_AFTER_A_SWAP
                } else {
                    REST_AFTER_ONE_TOO_MANY
                },
            );
            return taken;
        }
        if is_stop_state(state.wire_status_state()) {
            ladder.rest_beside(machine_id, REST_WITHOUT_THE_USER);
        }
        // One that failed says nothing about the link it was opened beside.
        !self.remote_gxserver_connections.contains_key(machine_id)
    }

    /// Ends a silent link, if it is still there, for the one that was opened beside it, and lets
    /// everything that used it know, as any reconnect does.
    fn give_way_to_link_beside(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        // What still waits for the old link learns from this that it is another one now.
        self.next_gpui_remote_gxserver_connect_generation(machine_id);
        if self.remote_gxserver_connections.contains_key(machine_id) {
            self.note_gpui_remote_link_ended(machine_id, GpuiRemoteLinkEnd::Replaced);
            self.stop_gpui_remote_gxserver_connection(machine_id);
            self.dispatch_gpui_remote_machine_status(machine_id, "connecting", cx);
        }
    }

    /// Signs in to a computer whose tunnel works but has no gxserver behind it, which starts it.
    /// The tunnel goes on by itself once it answers (websocket_presentation.rs).
    pub(crate) fn start_remote_gxserver_beside(&mut self, machine_id: &str) {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let Some(config) = gpui_remote_machine_config_from_settings(settings.object(), machine_id)
            .filter(|config| !config.disabled)
        else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("ghostex-remote-sign-in".into())
            .spawn(move || gpui_sign_in_beside_remote_link(config));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::helpers::remote::tunnel_liveness::gpui_remote_tunnel_note_answer;

    // The OS may reuse a port whose last reply would count in a backdated attempt.
    fn fresh_listener() -> std::net::TcpListener {
        (0..16)
            .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .find(|door| {
                let port = door.local_addr().unwrap().port();
                !matches!(port, 41_999 | 42_000) && gpui_remote_tunnel_last_answer(port).is_none()
            })
            .expect("unused tunnel port")
    }

    /// A link that stopped asking, with its last answer `ago`, whose computer takes `thinks` for
    /// the next one.
    fn link(ago: Option<Duration>, thinks: Option<Duration>) -> OldLink {
        let door = fresh_listener();
        let local_port = door.local_addr().unwrap().port();
        if let Some(thinks) = thinks {
            std::thread::spawn(move || {
                use std::io::{Read as _, Write as _};
                let (mut asked, _) = door.accept().unwrap();
                let _ = asked.read(&mut [0; 1024]);
                std::thread::sleep(thinks);
                let _ = asked.write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"product\":\"gxserver\"}",
                );
            });
        }
        let before = |ago| Instant::now().checked_sub(ago).unwrap();
        OldLink {
            local_port,
            started: before(Duration::from_secs(20)),
            last_answer: Arc::new(Mutex::new(ago.map(before))),
            asked_enough: Arc::new(AtomicBool::new(true)),
        }
    }

    #[test]
    fn a_link_that_stalled_is_asked_once_more() {
        let stalled = OLD_LINK_ANSWERED_WITHIN + Duration::from_secs(1);
        // Slower than the questions before it allow.
        let slow = ANSWERS_WITHIN + Duration::from_millis(500);
        assert!(link(Some(stalled), Some(slow)).answered());
        assert!(!link(Some(stalled), None).answered());
    }

    #[test]
    fn another_reply_during_the_final_failed_check_keeps_the_link() {
        let door = fresh_listener();
        let mut old = link(Some(OLD_LINK_ANSWERED_WITHIN), None);
        let port = door.local_addr().unwrap().port();
        old.local_port = port;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Read as _;
            let (mut probe, _) = door.accept().unwrap();
            probe.read_exact(&mut [0]).unwrap();
            gpui_remote_tunnel_note_answer(port);
            tx.send(()).unwrap();
            // Drop the probe without answering it.
        });
        assert!(old.answered());
        rx.try_recv().expect("the final check reached the old link");
    }

    #[test]
    fn a_link_that_never_answered_is_given_up_at_once() {
        let asked = Instant::now();
        assert!(!link(None, Some(Duration::ZERO)).answered());
        assert!(link(Some(Duration::ZERO), None).answered());
        assert!(asked.elapsed() < OLD_LINK_ANSWERED_WITHIN);
    }

    #[test]
    fn a_link_that_brought_something_else_meanwhile_is_kept() {
        let too_slow_for_the_questions = link(None, None);
        gpui_remote_tunnel_note_answer(too_slow_for_the_questions.local_port);
        assert!(too_slow_for_the_questions.answered());
        // Before this attempt doesn't count.
        let mut dead = link(None, None);
        gpui_remote_tunnel_note_answer(dead.local_port);
        std::thread::sleep(Duration::from_millis(10));
        dead.started = Instant::now();
        assert!(!dead.answered());
    }
}
