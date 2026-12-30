//! Every way of connecting a computer brings it in with the others, and what broke off is finished
//! when it connects again (CDXC:RemotePairing 2026-12-25 DECISION in mesh.rs).
//!
//! CDXC:Security 2026-12-25 WHY:
//! A computer comes in only through something the user did in this app: a code they pasted, the
//! SSH details they typed, an Approve they pressed here for the computer that then connects back,
//! or the card that names it (main_card.rs). gxserver also adds saved computers on its own word
//! (`addRemoteMachine`), and a program that took it over could add its own that way, so those alone
//! never count: they are on the card, or wait in Settings › Devices.
use super::mesh::{
    Ask, Came, Candidate, Change, NOT_OWNER, Target, UNCONFIRMED, access_off, comes_back,
    denied_there, look, nobody_approved,
};
use super::mesh_easy::is_setting_up;
use super::mesh_saved::{
    DIFFERENT, Others, TOOK_OUT, came_by_itself, connected_at, known_here, last_clicked,
};
use super::*;
use crate::app::{
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::{
        HeldBack, held_back,
        mesh_sign::{MeshNote, Wanted, change_mesh_note, mesh_note},
        own_ask_words, re_added, read_own_ask,
    },
    window::EasyPick,
};
use ghostex_gx_protocol::approval::ApprovalRequest;
use std::{
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// How long a computer has to connect back after its Approve here, and to sign in after its code.
const CONNECTS_WITHIN: Duration = Duration::from_secs(10 * 60);
/// How soon a computer whose Easy Connect wasn't ready yet is tried again.
const SET_UP_WITHIN: Duration = Duration::from_secs(20);
const TRY_AGAIN: &str = "Your computers just changed. Try again.";
const HAS_OTHERS: &str = "It has others of its own. Ghostex asks about them next.";

/// Computers the user let in with an Approve in this app, by the pairing key each asked with.
static APPROVED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// The user approved `request` on this computer, in this app, with a click at `pressed`.
pub(crate) fn note_approved(request: &ApprovalRequest, pressed: Instant) {
    // A phone never comes in as a computer.
    if ghostex_gx_protocol::plain_ask::pairs_a_phone(request) {
        return super::mesh_phones::note_approved(request);
    }
    let Some(key) = request.asking_key.clone() else {
        return;
    };
    let mut approved = APPROVED.lock().unwrap_or_else(|e| e.into_inner());
    approved.retain(|(_, at)| at.elapsed() < CONNECTS_WITHIN);
    approved.push((key, pressed));
}

/// When the user approved the computer with pairing key `key` here, if that was just now. Each
/// Approve counts once.
fn take_approved(key: &str) -> Option<Instant> {
    let mut approved = APPROVED.lock().unwrap_or_else(|e| e.into_inner());
    approved.retain(|(_, at)| at.elapsed() < CONNECTS_WITHIN);
    let found = approved.iter().position(|(known, _)| known == key)?;
    Some(approved.remove(found).1)
}

/// The pairings with these keys end, and so does an Approve they didn't use yet.
pub(super) fn forget_approved<'a>(keys: impl Iterator<Item = &'a str>) {
    let mut approved = APPROVED.lock().unwrap_or_else(|e| e.into_inner());
    for key in keys {
        approved.retain(|(known, _)| known != key);
    }
}

/// Held while a click on that switch is noted.
static NOTING: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);

/// "Fall back to Easy Connect" in Connect a computer.
#[derive(Default)]
pub(super) struct ConnectEasy {
    pick: EasyPick,
    open: bool,
    /// It was turned off there, so its off is noted while it shows off.
    off: bool,
    /// When a computer was last being connected from there.
    used: Option<Instant>,
}

impl ConnectEasy {
    /// The switch for a computer that connects now: as the open window shows it. Of a closed one
    /// only an on is left, for the computer it was closed with; an off is noted by then.
    fn now(&self) -> Option<EasyPick> {
        let connects = || self.used.is_some_and(|at| at.elapsed() < CONNECTS_WITHIN);
        (self.open || self.pick.on && connects()).then_some(self.pick)
    }

    /// The user said it elsewhere since.
    pub(super) fn said_elsewhere(&mut self) {
        if !self.open {
            *self = Self::default();
        }
    }
}

/// What came of bringing one computer in.
#[derive(Clone)]
pub(super) struct Joined {
    pub(super) server: String,
    /// Its entry in Settings › Devices.
    pub(super) machine: String,
    pub(super) done: Result<Came, String>,
}

impl GhostexGpuiApp {
    /// Finishes what the user chose while computers were away, now that some connected.
    pub(super) fn finish_wanted_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        cx: &mut Context<Self>,
    ) {
        Self::finish_joins(targets, true, vec![], cx);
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
    /// (`background` off) may put an ask on that computer, and not on the servers in `unanswered`:
    /// their ask ended without an answer since that click.
    pub(super) fn finish_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        background: bool,
        unanswered: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        static ONE_AT_A_TIME: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _one = ONE_AT_A_TIME.lock().await;
            let note = executor.spawn(async {
                let saved = re_added::configured_machine_ids();
                change_mesh_note(|note| note.drop_old(super::mesh::now_ms(), saved.as_ref()))
            });
            let note = note.await.unwrap_or_default();
            let mut joined: Vec<Joined> = vec![];
            // What the page said of one that gave no answer, and that is there now.
            let mut outdated: Vec<String> = vec![];
            // What went wrong without a click and stands in the computer's own row.
            let mut in_its_row: Vec<String> = vec![];
            let mut others: Option<Others> = None;
            // Over which connections, once one of `targets` was replaced.
            let mut reached: Option<Vec<(String, GpuiRemoteGxserverRequestTarget)>> = None;
            let mut soon = false;
            // While Connect a computer is open its switch can still be turned back.
            let may_turn = this.update(cx, |app, _| !background || !app.main_card.easy.open);
            let may_turn = may_turn.unwrap_or(false);
            let here = |want: &Wanted| targets.iter().any(|(server, _)| *server == want.server);
            let joins = note.wanted.iter().any(here);
            // Before the first one comes in.
            let easy = async {
                if note.easy.is_none() || !(may_turn || joins) {
                    return Ok(());
                }
                let shown = look(&executor, background).await?;
                let change = Change::new(shown, &executor, background).await?;
                change.settle_easy().await
            }
            .await;
            for mut want in note.wanted {
                // Only the connection it was chosen for counts, not whoever says to be it.
                let its_own =
                    |(id, target): &&(String, GpuiRemoteGxserverRequestTarget)| match &want.machine
                    {
                        Some(machine) => target.machine_id == *machine,
                        None => *id == want.server,
                    };
                let Some((server, target)) = targets.iter().find(its_own).cloned() else {
                    continue;
                };
                if unanswered.contains(&want.server) {
                    joined.push(Joined {
                        done: Err(nobody_approved(&want.name)),
                        server: want.server,
                        machine: target.machine_id,
                    });
                    continue;
                }
                let port = target.local_port;
                let mut new = Candidate {
                    server: want.server.clone(),
                    machine: target.machine_id.clone(),
                    name: want.name.clone(),
                    target: Some(target),
                };
                let mut again = !background;
                let done = loop {
                    let done = async {
                        if server != want.server {
                            return Err(DIFFERENT.to_owned());
                        }
                        let shown = look(&executor, background).await?;
                        let change = Change::new(shown.clone(), &executor, background).await?;
                        if !change.is_wanted(&want).await? {
                            return Ok(Came::No);
                        }
                        if want.on && !want.picked {
                            if others.is_none() {
                                let over = reached.as_ref().unwrap_or(&targets);
                                others = Some(Others::ask(&executor, over).await);
                            }
                            let others = others.as_ref().expect("asked above");
                            // Taken out elsewhere, or since the click.
                            if others.took_out(&server) {
                                change.forget(&want).await?;
                                return Err(TOOK_OUT.to_owned());
                            }
                            want.on = others.starts_on(&shown, &server);
                        }
                        let came = change.add(&new, &want).await?;
                        if matches!(came, Came::Asks(..)) {
                            change.forget(&want).await?;
                        }
                        Ok(came)
                    }
                    .await;
                    // One that was just added can connect twice in a row, and the click's question
                    // then went to the connection that is gone. It is still that click: an ask that
                    // is there by now is read, not made again.
                    if !again || !matches!(&done, Err(error) if *error == comes_back(&new.name)) {
                        break done;
                    }
                    again = false;
                    let now = this.update(cx, |app, _| app.collect_pair_remote_targets());
                    let now = now.unwrap_or_default();
                    let moved = now.iter().find(|(id, target)| {
                        *id == server
                            && target.machine_id == new.machine
                            && target.local_port != port
                    });
                    let Some((_, target)) = moved else {
                        break done;
                    };
                    new.target = Some(target.clone());
                    // The new one may be the only one that knows it was taken out, and it had no
                    // answer over the connection that is gone.
                    (others, reached) = (None, Some(now));
                    // As the try that broke off left it.
                    let note = executor.spawn(async { mesh_note() }).await;
                    let mut kept = note.into_iter().flat_map(|note| note.wanted);
                    if let Some(kept) = kept.find(|kept| kept.same(&want)) {
                        want = kept;
                    }
                };
                let there = |target: &GpuiRemoteGxserverRequestTarget| {
                    held_back(target) == Some(HeldBack::NotAsked)
                };
                if background && new.target.as_ref().is_some_and(there) {
                    outdated.push(comes_back(&new.name));
                }
                // The group it is taken into has to hear of the off right after.
                soon |= matches!(done, Ok(Came::TheyDo)) && note.easy == Some(false);
                if let Err(error) = &done {
                    let waits = |target| held_back(target).is_some();
                    let away = *error == comes_back(&new.name);
                    if background && (away || new.target.as_ref().is_some_and(waits)) {
                        in_its_row.push(error.clone());
                    }
                    log::warn!("could not finish bringing a computer in: {error}");
                    soon |= is_setting_up(error, &new.name);
                }
                joined.push(Joined {
                    server: new.server,
                    machine: new.machine,
                    done,
                });
            }
            let settled = note.main.is_none() && note.easy.is_none();
            if background && joined.is_empty() && settled {
                return;
            }
            let main = async {
                let shown = look(&executor, background).await?;
                let change = Change::new(shown, &executor, background).await?;
                let main = change.settle_main().await;
                if may_turn {
                    change.settle_easy().await?;
                }
                main.and(easy)
            }
            .await;
            if let Err(error) = &main {
                log::warn!("could not set the main computer or Easy Connect: {error}");
            }
            let answer = look(&executor, background).await;
            if soon {
                Self::finish_joins_later(this.clone(), cx);
            }
            let _ = this.update(cx, |app, cx| {
                let mut off: Vec<String> = vec![];
                for one in &joined {
                    if let Ok(Came::In(went_off)) = &one.done {
                        known_here(&one.machine, cx);
                        off.extend(went_off.iter().cloned());
                    }
                }
                if joined.iter().any(|j| matches!(j.done, Ok(Came::In(_)))) {
                    // "Removed …" may be about the one that is back now.
                    app.native_sidebar.checks.notice = None;
                    app.recheck_remote_after_pairing(cx);
                }
                if let Ok(answer) = &answer {
                    app.connect_window_easy(answer.easy_pick(), cx);
                }
                let panel = &mut app.native_sidebar.checks.mesh;
                if let Ok(answer) = answer {
                    panel.show(answer);
                }
                // It stays wanted when it fails, and the page says why.
                let quiet = crate::app::owner_security::NOT_OWNER_IN_BACKGROUND;
                let mut errors = joined.iter().filter_map(|j| j.done.as_ref().err());
                match errors.next() {
                    // Not signed in yet, here or there: the next round, or a click, does it.
                    Some(error)
                        if background && (error == quiet || error.starts_with(NOT_OWNER)) =>
                    {
                        if outdated.contains(&panel.notice) {
                            panel.notice_is_over();
                        }
                    }
                    Some(error) if in_its_row.contains(error) => {}
                    Some(error) => panel.notice = error.clone(),
                    None if !joined.is_empty() => panel.notice_is_over(),
                    None => {}
                }
                app.connect_window_joined(&joined, cx);
                // The open card says so itself.
                if let Some(line) = access_off(&off).filter(|_| !app.main_card_is_open()) {
                    app.dispatch_gpui_workspace_action_toast(
                        "info",
                        "Your computers are connected",
                        &line,
                        cx,
                    );
                }
                let mut asks = joined
                    .iter()
                    .filter(|j| matches!(j.done, Ok(Came::Asks(..))));
                if asks.any(|one| !app.main_card_brings(&one.server)) {
                    app.main_card_due(cx);
                }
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

    /// Reads the asks that wait on other computers, so a row says when one got a no.
    pub(super) async fn read_waiting_asks(this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp) {
        let waits =
            |target: &GpuiRemoteGxserverRequestTarget| held_back(target) == Some(HeldBack::Waiting);
        let targets = this.update(cx, |app, _| app.collect_pair_remote_targets());
        let targets = targets.unwrap_or_default().into_iter();
        for (_, target) in targets.filter(|(_, target)| waits(target)) {
            let asked = target.clone();
            let read = cx
                .background_executor()
                .spawn(async move { read_own_ask(&asked) });
            if !read.await {
                continue;
            }
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                // It still asks for that Approve.
                if own_ask_words(&target).is_some_and(|pin| panel.notice.ends_with(&pin)) {
                    let asked = match &panel.ask {
                        Some(Ask::Add(new, ..)) if new.machine == target.machine_id => {
                            Some(new.name.clone())
                        }
                        _ => None,
                    };
                    match (asked, held_back(&target)) {
                        // The line is about another computer than the open question, if one is open.
                        (None, _) => panel.notice.clear(),
                        (Some(name), Some(HeldBack::Denied)) => panel.notice = denied_there(&name),
                        (Some(name), Some(HeldBack::Lapsed)) => {
                            panel.notice = nobody_approved(&name)
                        }
                        // Approved: the window closes by itself once the computer is in.
                        (Some(_), _) => {}
                    }
                }
                cx.notify();
            });
        }
    }

    /// Easy Connect is being set up on one of them, which takes a moment.
    fn finish_joins_later(this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp) {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SET_UP_WITHIN).await;
            let _ = this.update(cx, |app, cx| {
                Self::finish_wanted_joins(app.collect_pair_remote_targets(), cx);
            });
        })
        .detach();
    }

    /// The user connected `machine_id` here, with a click at `clicked`.
    pub(crate) fn join_after_connecting(
        &mut self,
        machine_id: &str,
        clicked: Instant,
        cx: &mut Context<Self>,
    ) {
        connected_at(machine_id, clicked, cx);
        self.join_once_registered(machine_id, clicked, false, cx);
    }

    /// `machine_id`, saved with its code, signed in now. The user's click was when it was saved.
    pub(crate) fn join_after_signing_in(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        let clicked = last_clicked(machine_id).unwrap_or_else(Instant::now);
        self.join_after_connecting(machine_id, clicked, cx);
    }

    /// Connect a computer opened: its "Fall back to Easy Connect" starts as it is now.
    pub(crate) fn read_easy_for_connecting(&mut self, cx: &mut Context<Self>) {
        self.main_card.easy = ConnectEasy {
            open: true,
            ..Default::default()
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let Ok(shown) = look(&executor, true).await else {
                return;
            };
            let _ = this.update(cx, |app, cx| app.connect_window_easy(shown.easy_pick(), cx));
        })
        .detach();
    }

    /// The switch is on or off for the user's computers now, as `now` says.
    fn connect_window_easy(&mut self, now: EasyPick, cx: &mut Context<Self>) {
        self.main_card.easy.pick.read_again(now);
        self.show_connect_window_easy(now, cx);
    }

    /// The user turned that switch. It goes for every computer connected from there, by its code,
    /// its SSH details or with this one's code on it. An off is noted at once, so it holds
    /// whatever comes next; an on only counts with a computer that is connected.
    pub(crate) fn easy_picked_connecting(&mut self, easy: EasyPick, cx: &mut Context<Self>) {
        let known = &mut self.main_card.easy;
        known.pick = easy;
        known.off |= easy.changes() && !easy.on;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _one = NOTING.lock().await;
            // The last click counts, whichever comes to run first.
            let last = this.update(cx, |app, _| {
                let known = &app.main_card.easy;
                known.off.then_some(known.pick.on)
            });
            let Ok(Some(on)) = last else {
                return;
            };
            let note = move |note: &mut MeshNote| match on {
                false => note.say_easy(Some(false)),
                // Turned back on before anything came of it.
                true if note.easy == Some(false) => note.say_easy(None),
                true => {}
            };
            if let Err(error) = executor.spawn(async move { change_mesh_note(note) }).await {
                log::warn!("could not remember Fall back to Easy Connect: {error}");
            }
            // Tells gxserver too, for an app that brings this computer in.
            let _ = look(&executor, true).await;
        })
        .detach();
    }

    /// A code was copied in Connect a computer, or a computer is being connected from there.
    pub(crate) fn connecting_from_window(&mut self) {
        self.main_card.easy.used = Some(Instant::now());
    }

    /// Connect a computer closed. An off in it is carried out now.
    pub(crate) fn connect_window_gone(&mut self, cx: &mut Context<Self>) {
        self.main_card.easy.open = false;
        if self.main_card.easy.off && !self.main_card.easy.pick.on {
            cx.spawn(async move |this, cx| {
                drop(NOTING.lock().await);
                let _ = this.update(cx, |app, cx| {
                    Self::finish_wanted_joins(app.collect_pair_remote_targets(), cx);
                });
            })
            .detach();
        }
    }

    /// gxserver saved `machine_id`, a computer that this one was asked to connect back to, with
    /// pairing key `asking_key`.
    pub(crate) fn join_after_connecting_back(
        &mut self,
        machine_id: &str,
        asking_key: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.main_card.connecting(machine_id);
        if let Some(pressed) = asking_key.and_then(take_approved) {
            connected_at(machine_id, pressed, cx);
            self.join_once_registered(machine_id, pressed, true, cx);
        } else {
            came_by_itself(machine_id, cx);
        }
    }

    /// The user asked for it at `asked`: a removal since then counts more, however long the computer
    /// took to come. `approved`: with an Approve here.
    fn join_once_registered(
        &mut self,
        machine_id: &str,
        asked: Instant,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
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
            let easy = this.update(cx, |app, _| app.main_card.easy.now());
            let easy = easy.ok().flatten();
            let executor = cx.background_executor().clone();
            let new = Candidate {
                server: server.clone(),
                machine: target.machine_id.clone(),
                name,
                target: None as Target,
            };
            let all = this.update(cx, |app, _| app.collect_pair_remote_targets());
            let wanted = async {
                let shown = look(&executor, false).await?;
                let others = Others::ask(&executor, &all.unwrap_or_default()).await;
                // Nobody was shown its switch here, so one that was removed or shut off comes
                // back with it off. A computer that is still in keeps its switch.
                let like = Wanted {
                    on: others.starts_on(&shown, &server),
                    approved,
                    saw_easy: easy.is_some_and(|easy| easy.chosen_on()),
                    saw_off: easy.and_then(|easy| easy.seen),
                    ..Default::default()
                };
                let mut change = Change::new(shown, &executor, false).await?;
                change = change.with_easy(easy.unwrap_or_default()).await?;
                let now = change.shown.easy_pick();
                let _ = this.update(cx, |app, cx| app.connect_window_easy(now, cx));
                change.want(&new, like, asked).await
            }
            .await;
            let _ = this.update(cx, |app, cx| match wanted {
                Ok(_) => Self::finish_joins(vec![(server, target)], false, vec![], cx),
                // The card lists the computers, so its button answers that question too.
                Err(error) if error == UNCONFIRMED => app.main_card_due(cx),
                Err(error) => app.connect_window_joined(
                    &[Joined {
                        server,
                        machine: target.machine_id,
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
        let quiet_retry = crate::app::owner_security::NOT_OWNER_IN_BACKGROUND;
        for one in joined {
            // A retry by itself asked nobody. What the click said, and the row, still hold.
            if matches!(&one.done, Err(error) if error == quiet_retry) {
                continue;
            }
            let done = match &one.done {
                Ok(Came::In(_)) => Ok(true),
                Ok(Came::TheyDo) => Ok(false),
                Ok(Came::Asks(..)) => Err(HAS_OTHERS.to_owned()),
                Ok(Came::No) => Err(TRY_AGAIN.to_owned()),
                Err(error) => Err(error.clone()),
            };
            // The card that comes next says it better than a notice would.
            let quiet = matches!(one.done, Ok(Came::Asks(..) | Came::No));
            self.connect_window_joined_others(&one.machine, done, quiet, cx);
        }
    }
}
