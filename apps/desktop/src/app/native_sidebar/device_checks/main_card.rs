//! The card "Pick your main computer" (window/main_computer_modal.rs): when it opens, which
//! computers are on it and what its button does. It opens by itself when a computer connected here
//! isn't in with the others, once for each computer, and never brings one in without its click
//! (CDXC:RemotePairing 2026-12-25 DECISION in mesh.rs).
use super::mesh::{
    Candidate, Change, Operation, Shown, Target, approve_there, call, group_of, has_others, look,
    too_old_there,
};
use super::mesh_card::names;
use super::mesh_join::Joined;
use super::*;
use crate::app::model::GpuiAppModalKind;
use crate::app::owner_security::OwnAsk;
use crate::app::owner_security::mesh_sign::Wanted;
use crate::app::window::{
    GpuiMainComputerModalWindow, MAIN_COMPUTER_MODAL_INITIAL_HEIGHT, MAIN_COMPUTER_MODAL_WIDTH,
    MainComputerCommand, MainComputerRow, MainComputerState,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Computers connect one after the other when Ghostex starts: the card waits for the last one.
const SETTLES_IN: Duration = Duration::from_secs(12);
/// A computer that was connected just now is still being brought in.
const BRINGS_IN_WITHIN: Duration = Duration::from_secs(90);
/// How often the card looks again while another dialog is up or another app is in front.
const WAITS: Duration = Duration::from_secs(15);
/// How often the open card looks whether another computer's Approve was pressed.
const LOOKS_FOR_APPROVE: Duration = Duration::from_secs(2);

/// The card's state for this run of the app.
#[derive(Default)]
pub(crate) struct MainCard {
    /// The look that counts: a newer connection starts the wait again.
    round: u64,
    /// Saved computers this run connected, by machine id.
    connecting: HashMap<String, Instant>,
    /// Connected computers the last look had nothing to ask about, so a renewal reads nothing.
    looked: Vec<String>,
    /// What the open card shows, and its computers to bring in.
    open: Option<Found>,
}

impl MainCard {
    /// `machine` was just connected by its code, its SSH details or its own ask.
    pub(super) fn connecting(&mut self, machine: &str) {
        self.connecting.insert(machine.to_owned(), Instant::now());
        self.looked.clear();
    }

    pub(crate) fn is_new(&self, machine: &str) -> bool {
        self.connecting
            .get(machine)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10 * 60))
    }
}

/// A computer saved in this app.
#[derive(Clone)]
struct Saved {
    server: String,
    name: String,
    laptop: Option<bool>,
    target: Target,
    fresh: bool,
}

#[derive(Clone)]
struct Found {
    state: MainComputerState,
    /// Those the button brings in.
    joins: Vec<Candidate>,
    /// Some of them were never on the card, and this computer is the one to bring them in.
    news: bool,
    /// One was connected a moment ago, so it may be on its way in.
    fresh: bool,
    /// The user has to say the computers listed are theirs, which the button does.
    unconfirmed: Option<String>,
    /// Computers whose Approve the card waits for, by server id.
    waiting: Vec<String>,
    /// Counts the clicks, so only the last one's wait goes on.
    clicks: u32,
}

fn is_laptop(machine: &str) -> Option<bool> {
    let facts = crate::app::gx_store::computer_icon_facts(machine)?;
    facts.kind.map(|kind| kind == "laptop")
}

/// The main one to suggest: what was chosen before, then a computer that stays on, this one first.
fn suggest(shown: &Shown, rows: &[(MainComputerRow, Option<bool>)]) -> Option<String> {
    let hub = shown.mesh.as_ref().and_then(|mesh| {
        let hub = mesh.member(mesh.hub())?;
        Some((hub.member.end.server_id.clone(), mesh.hub_chosen()))
    });
    if let Some((server, true)) = &hub {
        return Some(server.clone());
    }
    let can = || rows.iter().filter(|(row, _)| row.can_be_main);
    let first = can().next()?;
    can()
        .find(|(_, laptop)| *laptop == Some(false))
        .or_else(|| can().find(|(row, _)| hub.as_ref().is_some_and(|(hub, _)| row.server == *hub)))
        .or(Some(first))
        .map(|(row, _)| row.server.clone())
}

/// Reads every computer this app is connected to. `None` when there is nothing to bring in, or
/// it can't be done from here.
async fn find(
    executor: &gpui::BackgroundExecutor,
    me: (String, Option<bool>),
    saved: Vec<Saved>,
) -> Option<Found> {
    let shown = look(executor, true).await.ok()?;
    if !shown.could_change() {
        return None;
    }
    let asks = saved.iter().map(async |one| {
        let target = one.target.clone()?;
        let params = json!({"action":"status","background":true});
        Some(call(Some(target), &one.name, params).await)
    });
    let answers = futures::future::join_all(asks).await;
    let mesh = shown.mesh.clone();
    let place = |server: &str| {
        let mut members = mesh.iter().flat_map(|mesh| mesh.members());
        members.find(|m| m.member.end.server_id == server)
    };
    let row = |server: &str, name: &str, line: String, can_be_main: bool| MainComputerRow {
        server: server.to_owned(),
        name: name.to_owned(),
        line,
        can_be_main,
        failed: false,
    };
    let mine = row(shown.server(), &me.0, "This computer".into(), true);
    let mut rows = vec![(mine, me.1)];
    let (mut joins, mut news, mut fresh) = (vec![], false, false);
    let listed = |server: &str| saved.iter().any(|one| one.server == server);
    for (one, answer) in saved.iter().zip(&answers) {
        let mut comes = true;
        let line = match answer {
            // It may be on the list although its connecting broke off, so its own word counts.
            Some(Ok(status)) => match (group_of(status), &mesh) {
                (Some(theirs), Some(ours)) if theirs.id() == ours.id() => {
                    comes = false;
                    "Connected".to_owned()
                }
                (Some(theirs), _) => {
                    let left: Vec<String> = theirs
                        .members()
                        .iter()
                        .map(|m| &m.member.end)
                        .filter(|end| {
                            end.server_id != one.server && end.server_id != shown.server()
                        })
                        .filter(|end| !listed(&end.server_id) && place(&end.server_id).is_none())
                        .map(|end| end.name.clone())
                        .collect();
                    if left.is_empty() {
                        "Comes over from its own group".to_owned()
                    } else {
                        ghostex_i18n::tr_args(
                            "Comes over without {names}",
                            &[("names", &names(&left))],
                        )
                    }
                }
                (None, _) => "Not connected to the others yet".to_owned(),
            },
            Some(Err(error)) if *error == too_old_there(&one.name) => {
                rows.push((
                    row(&one.server, &one.name, error.clone(), false),
                    one.laptop,
                ));
                continue;
            }
            // The app that brings it in remembers one that broke off (mesh_join.rs), so a place on the
            // list is enough here, and nobody is asked for a PIN for it.
            Some(Err(_)) if place(&one.server).is_some() => {
                comes = false;
                "Connected".to_owned()
            }
            Some(Err(_)) => "It may ask for a PIN once".to_owned(),
            None if place(&one.server).is_some() => {
                comes = false;
                "Off".to_owned()
            }
            None => "Off. It comes in when it’s back".to_owned(),
        };
        if comes && shown.took_out(&one.server) {
            let line = "You took it out. Add it back in Settings › Devices.";
            rows.push((row(&one.server, &one.name, line.into(), false), one.laptop));
            continue;
        }
        rows.push((row(&one.server, &one.name, line, true), one.laptop));
        if !comes {
            continue;
        }
        joins.push(Candidate {
            server: one.server.clone(),
            name: one.name.clone(),
            target: one.target.clone(),
        });
        // With others there and none here, its own app shows the card for this computer.
        let theirs = matches!(answer, Some(Ok(status)) if has_others(status));
        fresh |= one.fresh;
        news |= one.target.is_some()
            && !shown.asked_about(&one.server)
            && (has_others(&shown.status) || !theirs);
    }
    // Computers of the group that aren't saved here.
    for member in mesh.iter().flat_map(|mesh| mesh.members()) {
        let end = &member.member.end;
        if rows.iter().all(|(row, _)| row.server != end.server_id) {
            let on = shown.about(&member.id)["online"] == true;
            let line = if on { "Connected" } else { "Off" };
            rows.push((row(&end.server_id, &end.name, line.into(), true), None));
        }
    }
    if joins.is_empty() {
        return None;
    }
    let asks_main = mesh.as_ref().is_none_or(|mesh| !mesh.hub_chosen());
    let suggested = asks_main.then(|| suggest(&shown, &rows)).flatten();
    let all: Vec<String> = joins.iter().map(|new| new.name.clone()).collect();
    let (title, go) = if asks_main {
        let count = rows.iter().filter(|(row, _)| row.can_be_main).count();
        (
            "Pick your main computer".to_owned(),
            match count {
                2 => "Connect both".to_owned(),
                count => {
                    ghostex_i18n::tr_args("Connect all {count}", &[("count", &count.to_string())])
                }
            },
        )
    } else {
        (
            ghostex_i18n::tr_args("Connect {name} to your others?", &[("name", &names(&all))]),
            "Connect".to_owned(),
        )
    };
    Some(Found {
        state: MainComputerState {
            title,
            rows: rows.into_iter().map(|(row, _)| row).collect(),
            suggested,
            go,
        },
        joins,
        news,
        fresh,
        unconfirmed: shown
            .unconfirmed()
            .then(|| shown.mesh.as_ref().map(|mesh| mesh.id().to_owned()))
            .flatten(),
        waiting: vec![],
        clicks: 0,
    })
}

impl GhostexGpuiApp {
    /// The computers saved here that have said who they are, each once.
    fn saved_for_card(&self) -> Vec<Saved> {
        let targets = self.collect_pair_remote_targets();
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let saved = settings.object().get("remoteMachines");
        let mut out: Vec<Saved> = vec![];
        for machine in saved.and_then(Value::as_array).into_iter().flatten() {
            let id = machine["id"].as_str().unwrap_or_default();
            if id.is_empty() || machine["disabled"] == true || self.is_this_computer(id) {
                continue;
            }
            let server =
                crate::app::remote_conn::connected_computers::gpui_remote_machine_server_id(id)
                    .or_else(|| crate::app::owner_security::re_added::first_server_id(id));
            let Some(server) = server
                .filter(|server| !server.is_empty() && out.iter().all(|one| one.server != *server))
            else {
                continue;
            };
            let target = targets.iter().find(|(known, _)| *known == server);
            let fresh = self.main_card.connecting.get(id);
            out.push(Saved {
                name: device_name(machine).to_owned(),
                laptop: is_laptop(id),
                target: target.map(|(_, target)| target.clone()),
                fresh: fresh.is_some_and(|at| at.elapsed() < BRINGS_IN_WITHIN),
                server,
            });
        }
        out
    }

    fn this_for_card() -> (String, Option<bool>) {
        (
            crate::host_name::local_computer_name(),
            is_laptop(ghostex_gx_core::LOCAL_MACHINE_ID),
        )
    }

    /// A computer connected: looks whether the card is due, once they all had time to.
    pub(super) fn schedule_main_card(&mut self, cx: &mut Context<Self>) {
        self.main_card.round += 1;
        let round = self.main_card.round;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut wait = SETTLES_IN;
            loop {
                executor.timer(wait).await;
                wait = WAITS;
                let ready = this.update(cx, |app, cx| {
                    if app.main_card.round != round {
                        return None;
                    }
                    let free = app.native_app_modal_kind().is_none()
                        && !app.has_open_app_modal()
                        && crate::app::window_activation::may_take_keyboard(cx);
                    Some(free.then(|| app.saved_for_card()))
                });
                let saved = match ready {
                    Ok(Some(Some(saved))) => saved,
                    Ok(Some(None)) => continue,
                    _ => return,
                };
                let here = saved.iter().filter(|one| one.target.is_some());
                let mut here: Vec<String> = here.map(|one| one.server.clone()).collect();
                here.sort();
                let same = this.update(cx, |app, _| app.main_card.looked == here);
                if here.is_empty() || !matches!(same, Ok(false)) {
                    return;
                }
                let found = match find(&executor, Self::this_for_card(), saved).await {
                    Some(found) if found.fresh => continue,
                    Some(found) if found.news => found,
                    _ => {
                        let _ = this.update(cx, |app, _| app.main_card.looked = here);
                        return;
                    }
                };
                let _ = this.update(cx, |app, cx| {
                    if app.main_card.round == round
                        && app.native_app_modal_kind().is_none()
                        && !app.has_open_app_modal()
                    {
                        app.show_main_card(found, cx);
                    }
                });
                return;
            }
        })
        .detach();
    }

    /// The card, asked for: a computer connected here waits for it.
    pub(super) fn open_main_card(&mut self, cx: &mut Context<Self>) {
        let saved = self.saved_for_card();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            if let Some(found) = find(&executor, Self::this_for_card(), saved).await {
                let _ = this.update(cx, |app, cx| app.show_main_card(found, cx));
            }
        })
        .detach();
    }

    fn show_main_card(&mut self, found: Found, cx: &mut Context<Self>) {
        // Each computer opens it once, whatever the answer.
        let shown: Vec<String> = found.joins.iter().map(|new| new.server.clone()).collect();
        cx.background_executor()
            .spawn(async move {
                let noted = crate::app::owner_security::mesh_sign::change_mesh_note(|note| {
                    note.asked.retain(|server| !shown.contains(server));
                    note.asked.extend(shown);
                    let extra = note.asked.len().saturating_sub(32);
                    note.asked.drain(..extra);
                });
                if let Err(error) = noted {
                    log::warn!("could not remember the card was shown: {error}");
                }
            })
            .detach();
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            MainComputerCommand::Connect { main } => app.connect_from_main_card(main, cx),
            MainComputerCommand::NotNow => {
                app.main_card.open = None;
                app.release_native_app_modal_window(GpuiAppModalKind::MainComputer, cx);
            }
        });
        let state = found.state.clone();
        self.main_card.open = Some(found);
        self.open_native_app_modal(
            GpuiAppModalKind::MainComputer,
            MAIN_COMPUTER_MODAL_WIDTH,
            MAIN_COMPUTER_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiMainComputerModalWindow::new(palette, host, state, window, cx))
            },
            cx,
        );
    }

    /// The card's one click: these computers are the user's, all of them come in, and this one is
    /// the main one.
    fn connect_from_main_card(&mut self, main: Option<String>, cx: &mut Context<Self>) {
        let Some(found) = self.main_card.open.as_mut() else {
            return;
        };
        found.clicks += 1;
        found.waiting.clear();
        let found = found.clone();
        self.watch_approvals(found.clicks, cx);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let wished: Result<(), String> = async {
                let mut shown = look(&executor, false).await?;
                if let Some(id) = found.unconfirmed {
                    let change = Change::new(shown, &executor, false).await?;
                    change.run(Operation::UseThisMesh(id)).await?;
                    shown = look(&executor, false).await?;
                }
                let change = Change::new(shown.clone(), &executor, false).await?;
                for new in &found.joins {
                    let like = Wanted {
                        on: shown.starts_on(&new.server),
                        moves: true,
                        ..Default::default()
                    };
                    change.want(new, like).await?;
                }
                change.want_main(main).await
            }
            .await;
            let _ = this.update(cx, |app, cx| match wished {
                Ok(()) => Self::finish_joins(app.collect_pair_remote_targets(), false, cx),
                Err(error) => app.main_card_joined(&[], Some(error), false, cx),
            });
        })
        .detach();
    }

    /// A computer that never let this app in asks there first. The card shows the PIN to compare
    /// and goes on by itself once that was approved.
    fn watch_approvals(&mut self, click: u32, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOKS_FOR_APPROVE).await;
                let joins = this.update(cx, |app, _| {
                    let open = app.main_card.open.as_ref();
                    let open = open.filter(|found| found.clicks == click)?;
                    let joins = open.joins.iter();
                    let joins = joins.filter_map(|new| Some((new.clone(), new.target.clone()?)));
                    Some(joins.collect::<Vec<_>>())
                });
                let Ok(Some(joins)) = joins else {
                    return;
                };
                let asks = joins.into_iter().map(|(new, target)| {
                    cx.background_executor().spawn(async move {
                        let ask = crate::app::owner_security::own_ask(&target);
                        (new, ask)
                    })
                });
                let asks = futures::future::join_all(asks).await;
                let on = this.update(cx, |app, cx| app.show_approvals(click, asks, cx));
                if !matches!(on, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Puts the PINs on the card. `false` once its wait is over.
    fn show_approvals(
        &mut self,
        click: u32,
        asks: Vec<(Candidate, Option<OwnAsk>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = self.main_card.open.as_mut();
        let Some(found) = open.filter(|found| found.clicks == click) else {
            return false;
        };
        let (mut changed, mut answered) = (false, false);
        for (new, ask) in asks {
            match ask {
                Some(OwnAsk::Waiting(pin)) => {
                    let line = approve_there(&new.name, &pin);
                    let mut rows = found.state.rows.iter_mut();
                    if let Some(row) = rows.find(|row| row.server == new.server)
                        && (row.line != line || row.failed)
                    {
                        (row.line, row.failed, changed) = (line, false, true);
                    }
                    if !found.waiting.contains(&new.server) {
                        found.waiting.push(new.server);
                    }
                }
                _ if found.waiting.contains(&new.server) => {
                    found.waiting.retain(|server| *server != new.server);
                    answered = true;
                }
                _ => {}
            }
        }
        if changed {
            let state = found.state.clone();
            self.update_native_app_modal(
                GpuiAppModalKind::MainComputer,
                cx,
                |modal: &mut GpuiMainComputerModalWindow, _, cx| modal.set_state(state, true, cx),
            );
        }
        if answered {
            Self::finish_joins(self.collect_pair_remote_targets(), false, cx);
        }
        true
    }

    /// How the card's click went: it closes when everything that is on is in, and says why on the
    /// computers that aren't. It stays at work while one waits for its Approve.
    pub(super) fn main_card_joined(
        &mut self,
        joined: &[Joined],
        error: Option<String>,
        background: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.main_card.open.as_mut() else {
            return;
        };
        let mut failed = false;
        for row in &mut found.state.rows {
            let Some(one) = joined.iter().find(|one| one.server == row.server) else {
                continue;
            };
            let new = found.joins.iter().position(|new| new.server == row.server);
            match (&one.done, new) {
                (Ok(_), Some(at)) => {
                    found.joins.remove(at);
                }
                (Err(_), Some(at)) => {
                    let new = &found.joins[at];
                    let target = new.target.as_ref();
                    if let Some(pin) = target.and_then(crate::app::owner_security::own_ask_words) {
                        row.line = approve_there(&new.name, &pin);
                        row.failed = false;
                        if !found.waiting.contains(&new.server) {
                            found.waiting.push(new.server.clone());
                        }
                        continue;
                    }
                }
                _ => {}
            }
            row.failed = one.done.is_err();
            failed |= row.failed;
            row.line = match &one.done {
                Ok(_) => "Connected".into(),
                Err(error) => error.clone(),
            };
        }
        if let Some(error) = error.filter(|_| !failed) {
            failed = true;
            if let Some(row) = found.state.rows.first_mut() {
                row.failed = true;
                row.line = error;
            }
        }
        // What other rounds brought in is only shown; the card's own click ends it.
        let waits = !found.waiting.is_empty() || background && !found.joins.is_empty();
        if waits && !failed {
            let (state, busy) = (found.state.clone(), found.clicks > 0);
            self.update_native_app_modal(
                GpuiAppModalKind::MainComputer,
                cx,
                |modal: &mut GpuiMainComputerModalWindow, _, cx| modal.set_state(state, busy, cx),
            );
            return;
        }
        if failed {
            found.state.go = "Try again".into();
            let state = found.state.clone();
            self.update_native_app_modal(
                GpuiAppModalKind::MainComputer,
                cx,
                |modal: &mut GpuiMainComputerModalWindow, _, cx| modal.set_state(state, false, cx),
            );
            return;
        }
        let away: Vec<String> = found.joins.iter().map(|new| new.name.clone()).collect();
        self.main_card.open = None;
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::MainComputer) {
            self.close_native_app_modal_from_bridge(cx);
        }
        let line = match away.as_slice() {
            [] => "They can all use each other now.".to_owned(),
            [one] => ghostex_i18n::tr_args("{name} comes in when it’s back.", &[("name", one)]),
            more => ghostex_i18n::tr_args(
                "{names} come in when they’re back.",
                &[("names", &names(more))],
            ),
        };
        self.dispatch_gpui_workspace_action_toast(
            "success",
            "Your computers are connected",
            &line,
            cx,
        );
    }
}
