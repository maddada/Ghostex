//! Every way of connecting a computer brings it in with the others, and what broke off is finished
//! when it connects again (CDXC:RemotePairing 2026-12-25 DECISION in mesh.rs).
//!
//! CDXC:Security 2026-12-25 WHY:
//! A computer comes in only through something the user did in this app: a code they pasted, the
//! SSH details they typed, an Approve they pressed here for the computer that then connects back,
//! or the card that names it (main_card.rs). gxserver also adds saved computers on its own word
//! (`addRemoteMachine`), and a program that took it over could add its own that way, so those alone
//! never count: they are on the card, or wait in Settings › Devices.
use super::mesh::{Candidate, Change, NOT_OWNER, Target, UNCONFIRMED, look};
use super::*;
use crate::app::{
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::mesh_sign::{Wanted, mesh_note},
};
use std::{
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// How long a computer has to connect back after its Approve here, and to sign in after its code.
const CONNECTS_WITHIN: Duration = Duration::from_secs(10 * 60);

/// Computers the user let in with an Approve in this app, by the name on that card.
static APPROVED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// The user approved `request` on this computer, in this app.
pub(crate) fn note_approved(request: &ghostex_gx_protocol::approval::ApprovalRequest) {
    let Some(name) = ghostex_gx_protocol::plain_ask::connecting_computer(request) else {
        return;
    };
    let mut approved = APPROVED.lock().unwrap_or_else(|e| e.into_inner());
    approved.retain(|(_, at)| at.elapsed() < CONNECTS_WITHIN);
    approved.push((name.to_lowercase(), Instant::now()));
}

/// Whether the user approved a computer called `name` here just now. Each Approve counts once.
fn take_approved(name: &str) -> bool {
    let mut approved = APPROVED.lock().unwrap_or_else(|e| e.into_inner());
    approved.retain(|(_, at)| at.elapsed() < CONNECTS_WITHIN);
    let name = name.trim().to_lowercase();
    let Some(found) = approved.iter().position(|(known, _)| *known == name) else {
        return false;
    };
    approved.remove(found);
    true
}

/// What came of bringing one computer in.
#[derive(Clone)]
pub(super) struct Joined {
    pub(super) server: String,
    /// Whether it is in. `false` when its own app brings this computer in instead.
    pub(super) done: Result<bool, String>,
}

impl GhostexGpuiApp {
    /// Finishes what the user chose while computers were away, now that some connected.
    pub(super) fn finish_wanted_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        cx: &mut Context<Self>,
    ) {
        Self::finish_joins(targets, true, cx);
    }

    /// `target`'s computer just let this app in: what waited for that is finished now, not at the
    /// next connection.
    pub(crate) fn finish_joins_once_let_in(
        &mut self,
        target: GpuiRemoteGxserverRequestTarget,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            for _ in 0..20 {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if crate::app::owner_security::signed_in(&target) {
                    break;
                }
            }
            let _ = this.update(cx, |app, cx| {
                Self::finish_wanted_joins(app.collect_pair_remote_targets(), cx);
            });
        })
        .detach();
    }

    /// Brings in the wanted computers that are connected. Only a click's own round
    /// (`background` off) may put an ask on that computer.
    pub(super) fn finish_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        background: bool,
        cx: &mut Context<Self>,
    ) {
        static ONE_AT_A_TIME: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _one = ONE_AT_A_TIME.lock().await;
            let note = executor.spawn(async { mesh_note() }).await;
            let note = note.unwrap_or_default();
            let mut joined: Vec<Joined> = vec![];
            for want in note.wanted {
                let Some((server, target)) =
                    targets.iter().find(|(id, _)| *id == want.server).cloned()
                else {
                    continue;
                };
                let new = Candidate {
                    server: server.clone(),
                    name: want.name.clone(),
                    target: Some(target),
                };
                let done = async {
                    let shown = look(&executor, background).await?;
                    let change = Change::new(shown, &executor, background).await?;
                    if !change.is_wanted(&want).await? {
                        return Ok(false);
                    }
                    change.add(&new, &want).await
                }
                .await;
                if let Err(error) = &done {
                    log::warn!("could not finish bringing a computer in: {error}");
                }
                joined.push(Joined { server, done });
            }
            if background && joined.is_empty() && note.main.is_none() {
                return;
            }
            let main = async {
                let shown = look(&executor, background).await?;
                let change = Change::new(shown, &executor, background).await?;
                change.settle_main().await
            }
            .await;
            if let Err(error) = &main {
                log::warn!("could not set the main computer: {error}");
            }
            let answer = look(&executor, background).await;
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                if let Ok(answer) = answer {
                    panel.shown = Some(answer);
                }
                // It stays wanted when it fails, and the page says why.
                let quiet = crate::app::owner_security::NOT_OWNER_IN_BACKGROUND;
                let mut errors = joined.iter().filter_map(|j| j.done.as_ref().err());
                match errors.next() {
                    // Not signed in yet, here or there: the next round, or a click, does it.
                    Some(error)
                        if background && (error == quiet || error.starts_with(NOT_OWNER)) => {}
                    Some(error) => panel.notice = error.clone(),
                    None if !joined.is_empty() => panel.notice.clear(),
                    None => {}
                }
                app.connect_window_joined(&joined, cx);
                // The card's own round says what went wrong; this one only adds what worked.
                if background {
                    joined.retain(|one| one.done.is_ok());
                }
                if !background || !joined.is_empty() {
                    let error = main.err().filter(|_| !background);
                    app.main_card_joined(&joined, error, background, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The user connected `machine_id` with its code or its SSH details here.
    pub(crate) fn join_after_connecting(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        self.join_once_registered(machine_id, false, cx);
    }

    /// gxserver saved `machine_id`, a computer called `name` that this one was asked to connect
    /// back to.
    pub(crate) fn join_after_connecting_back(
        &mut self,
        machine_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        self.main_card.connecting(machine_id);
        if take_approved(name) {
            self.join_once_registered(machine_id, true, cx);
        }
    }

    fn join_once_registered(&mut self, machine_id: &str, approved: bool, cx: &mut Context<Self>) {
        self.main_card.connecting(machine_id);
        let machine_id = machine_id.to_owned();
        let name = crate::app::connect_computer_lifecycle::saved_machine_name(&machine_id);
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            // Its server id comes with its first registration, moments after it connects.
            let (server, target) = loop {
                let found = this.update(cx, |app, _| {
                    let mut all = app.collect_pair_remote_targets().into_iter();
                    all.find(|(server, target)| {
                        target.machine_id == machine_id && !server.is_empty()
                    })
                });
                match found {
                    Ok(Some(found)) => break found,
                    Ok(None) if started.elapsed() < CONNECTS_WITHIN => {}
                    _ => return,
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            };
            let executor = cx.background_executor().clone();
            let new = Candidate {
                server: server.clone(),
                name,
                target: None as Target,
            };
            let wanted = async {
                let shown = look(&executor, false).await?;
                // Nobody was shown its switch here, so one that was removed or shut off comes
                // back with it off. A computer that is still in keeps its switch.
                let like = Wanted {
                    on: shown.starts_on(&server),
                    approved,
                    ..Default::default()
                };
                let change = Change::new(shown, &executor, false).await?;
                change.want(&new, like).await
            }
            .await;
            let _ = this.update(cx, |app, cx| match wanted {
                Ok(_) => Self::finish_joins(vec![(server, target)], false, cx),
                // The card lists the computers, so its button answers that question too.
                Err(error) if error == UNCONFIRMED => app.open_main_card(cx),
                Err(error) => app.connect_window_joined(
                    &[Joined {
                        server,
                        done: Err(error),
                    }],
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Tells the pairing window how it went, or shows it when that window is closed by now.
    fn connect_window_joined(&mut self, joined: &[Joined], cx: &mut Context<Self>) {
        for one in joined {
            let machine = self
                .collect_pair_remote_targets()
                .into_iter()
                .find(|(server, _)| *server == one.server)
                .map(|(_, target)| target.machine_id);
            if let Some(machine) = machine {
                self.connect_window_joined_others(&machine, one.done.clone(), cx);
            }
        }
    }
}
