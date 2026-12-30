//! The card "Pick your main computer" (window/main_computer_modal.rs): when it opens, which
//! computers are on it and what its button does. It opens by itself when a computer connected here
//! isn't in with the others, once for each computer, and never brings one in without its click
//! (CDXC:RemotePairing 2026-12-25 DECISION in mesh.rs).
use super::mesh::{
    Behind, Came, Candidate, Change, Operation, Shown, access_off, approve_there_shown, call,
    group_of, has_others, look, too_old_there,
};
use super::mesh_answer::No;
use super::mesh_card::names;
use super::mesh_easy::off_there;
use super::mesh_join::ConnectEasy;
use super::mesh_join::Joined;
use super::mesh_saved::{DIFFERENT, Others, Saved, TOOK_OUT, each_once, remember};
use super::*;
use crate::app::model::GpuiAppModalKind;
use crate::app::owner_security::OwnAsk;
use crate::app::owner_security::mesh_sign::{Wanted, change_mesh_note};
use crate::app::owner_security::re_added;
use crate::app::window::{
    EasyPick, GpuiMainComputerModalWindow, MAIN_COMPUTER_MODAL_INITIAL_HEIGHT,
    MAIN_COMPUTER_MODAL_WIDTH, MainComputerCommand, MainComputerRow, MainComputerState,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Computers connect one after the other when Ghostex starts: the card waits for the last one.
const SETTLES_IN: Duration = Duration::from_secs(12);
/// A computer that was connected just now is still being brought in.
pub(super) const BRINGS_IN_WITHIN: Duration = Duration::from_secs(90);
/// How often the card looks again whether a computer that was just connected is in.
const WAITS: Duration = Duration::from_secs(15);
/// How often it looks again while another dialog is up, another app is in front or somebody types.
const WAITS_FOR_QUIET: Duration = Duration::from_secs(3);
/// How long nobody pressed a key before the card opens by itself: it takes the keyboard.
const QUIET_FOR: Duration = Duration::from_secs(30);
/// How often the open card looks whether another computer's Approve was pressed.
const LOOKS_FOR_APPROVE: Duration = Duration::from_secs(2);

const VIEWED: &str =
    "Someone is using this computer’s screen from another device. Stop sharing it, then connect.";
const NOT_IN: &str = "Not connected. Try again.";
const EASY_WAS_OFF: &str = "Easy Connect was off there";
const PHONES_COME: &str = "Phones that use all your computers can use the new ones, too.";
const ALL_YOURS: &str = "Connect only if all of these are yours.";

/// The card's state for this run of the app.
#[derive(Default)]
pub(crate) struct MainCard {
    /// The look that counts: a newer connection starts the wait again.
    round: u64,
    /// The saved computers this run connected, by machine id.
    connecting: HashMap<String, Instant>,
    /// Connected computers the last look had nothing to ask about, so a renewal reads nothing.
    looked: Vec<String>,
    /// Something the user started has to be asked, so the card opens whatever it showed before.
    due: bool,
    /// "Fall back to Easy Connect" in Connect a computer (mesh_join.rs).
    pub(super) easy: ConnectEasy,
    /// Every click on every card has a number of its own.
    clicks: u32,
    /// What the open card shows, and its computers to bring in. After its click it stays until all
    /// are in, also when another dialog took the card's place.
    open: Option<Found>,
}

impl MainCard {
    /// `machine` was just connected by its code, its SSH details or its own ask.
    pub(super) fn connecting(&mut self, machine: &str) {
        self.connecting.insert(machine.to_owned(), Instant::now());
        self.looked.clear();
    }

    /// How long ago this run connected `machine`, if it did.
    pub(super) fn connected_for(&self, machine: &str) -> Option<Duration> {
        self.connecting.get(machine).map(Instant::elapsed)
    }

    pub(crate) fn is_new(&self, machine: &str) -> bool {
        self.connected_for(machine)
            .is_some_and(|since| since < Duration::from_secs(10 * 60))
    }
}

/// A computer on the card that isn't in yet.
#[derive(Clone)]
struct Join {
    new: Candidate,
    /// Its row says that it comes over from a group of its own.
    moves: bool,
    /// The computers it can leave behind, or is with: they were on the card too.
    saw: Vec<String>,
    /// Whether its Agent access starts on.
    on: bool,
}

#[derive(Clone)]
struct Found {
    state: MainComputerState,
    joins: Vec<Join>,
    /// Computers the user already said yes to, by server id. The card doesn't ask about them, so
    /// closing it is no answer to them.
    settled: Vec<String>,
    /// The ones ticked at the last click, by server id.
    ticked: Vec<String>,
    /// The group as the card shows it, until a click signed something.
    version: Option<Option<[u8; 32]>>,
    /// Some of them were never on the card, and this computer is the one to bring them in.
    news: bool,
    /// One was connected a moment ago, so it may be on its way in.
    fresh: bool,
    /// The user has to say the computers listed are theirs, which the button does.
    unconfirmed: Option<String>,
    /// Computers whose Approve the card waits for, by server id.
    waiting: Vec<String>,
    /// Computers whose ask ended without an answer since the last click: only the next one asks again.
    unanswered: Vec<String>,
    /// The number of its last click, so only that one's wait goes on. 0 before the first.
    clicks: u32,
    /// Whether that click still has something to do or to wait for.
    at_work: bool,
    /// The names of those whose Agent access went off with what the clicks brought in.
    off: Vec<String>,
}

impl Found {
    /// Those the last click brings in.
    fn coming(&self) -> impl Iterator<Item = &Join> {
        let ticked = |join: &&Join| self.ticked.contains(&join.new.server);
        self.joins.iter().filter(ticked)
    }
}

fn version(shown: &Shown) -> Option<[u8; 32]> {
    shown.mesh.as_ref().map(|mesh| mesh.version())
}

/// What a row says of a computer with others of its own, whom it leaves behind.
fn comes_over(left: &[Behind]) -> String {
    let left: Vec<String> = left.iter().map(|one| one.name.clone()).collect();
    if left.is_empty() {
        "Comes over from its own group".to_owned()
    } else {
        ghostex_i18n::tr_args("Comes over without {names}", &[("names", &names(&left))])
    }
}

pub(super) fn is_laptop(machine: &str) -> Option<bool> {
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
    let can = || {
        let rows = rows.iter();
        rows.filter(|(row, _)| row.can_be_main && row.tick != Some(false))
    };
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
    by_itself: bool,
) -> Option<Found> {
    let shown = look(executor, true).await.ok()?;
    if !shown.could_change() {
        return None;
    }
    let (saved, uninvited, firsts) = executor
        .spawn(async move {
            let saved = each_once(saved);
            let firsts = saved
                .iter()
                .map(|one| re_added::first_server_id(&one.machine));
            let firsts: Vec<Option<String>> = firsts.collect();
            (saved, remember(), firsts)
        })
        .await;
    let asks = saved.iter().map(async |one| {
        let target = one.target.clone()?;
        let params = json!({"action":"status","background":true});
        Some(call(Some(target), &one.name, params).await)
    });
    let answers = futures::future::join_all(asks).await;
    let answered = saved.iter().zip(&answers);
    let others = Others::new(answered.filter_map(|(one, answer)| match answer {
        Some(Ok(status)) => Some((one.server.as_str(), status)),
        _ => None,
    }));
    // One that was taken out doesn't collect the others by itself.
    if by_itself && (shown.status["wasRemoved"] == true || others.took_out(shown.server())) {
        return None;
    }
    let mesh = shown.mesh.clone();
    let unconfirmed = shown.unconfirmed();
    let place = |server: &str| {
        let mut members = mesh.iter().flat_map(|mesh| mesh.members());
        members.find(|m| m.member.end.server_id == server)
    };
    let row = |server: &str, name: &str, line: String, can_be_main: bool| MainComputerRow {
        server: server.to_owned(),
        name: name.to_owned(),
        line,
        code: None,
        can_be_main,
        tick: None,
        failed: false,
    };
    let mine = row(shown.server(), &me.0, "This computer".into(), true);
    let mut rows = vec![(mine, me.1)];
    let (mut joins, mut news, mut fresh) = (vec![], false, false);
    let mut settled = vec![];
    let mut easy = shown.easy_pick();
    let listed = |server: &str| saved.iter().any(|one| one.server == server);
    for ((one, answer), first) in saved.iter().zip(&answers).zip(&firsts) {
        let (mut comes, mut moves) = (true, false);
        let mut saw: Vec<String> = saved.iter().map(|one| one.server.clone()).collect();
        // The records say who is in the group; the name saved here is only this app's.
        let name = match place(&one.server) {
            Some(listed) if unconfirmed => &listed.member.end.name,
            _ => &one.name,
        };
        let line = match answer {
            // It may be on the list although its connecting broke off, so its own word counts.
            Some(Ok(status)) => match (group_of(status), &mesh) {
                (Some(theirs), Some(ours)) if theirs.id() == ours.id() => {
                    comes = false;
                    "Connected".to_owned()
                }
                (Some(theirs), _) => {
                    let left: Vec<Behind> = theirs
                        .members()
                        .iter()
                        .map(|m| &m.member.end)
                        .filter(|end| {
                            end.server_id != one.server && end.server_id != shown.server()
                        })
                        .filter(|end| !listed(&end.server_id) && place(&end.server_id).is_none())
                        .map(|end| Behind {
                            server: end.server_id.clone(),
                            name: end.name.clone(),
                        })
                        .collect();
                    saw.extend(left.iter().map(|one| one.server.clone()));
                    moves = true;
                    comes_over(&left)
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
            Some(Err(_)) if let Some(listed) = place(&one.server) => {
                comes = false;
                let heard = shown.about(&listed.id)["online"] == true;
                if heard { "Connected" } else { "No answer yet" }.to_owned()
            }
            // Nobody knows yet whether these two have a group, so their rows say both.
            Some(Err(_)) => {
                moves = true;
                "It may ask for a PIN once, then comes over, even from a group of its own"
                    .to_owned()
            }
            None if place(&one.server).is_some() => {
                comes = false;
                "Off".to_owned()
            }
            None => {
                moves = true;
                "Off. It comes over when it’s back, even from a group of its own".to_owned()
            }
        };
        // The computer this entry was made for counts too, whatever it calls itself now.
        let first = first.as_ref().unwrap_or(&one.server);
        let out = |server: &str| shown.took_out(server) || others.took_out(server);
        let stays = if !comes {
            None
        } else if out(&one.server) || out(first) {
            Some(TOOK_OUT)
        } else {
            (*first != one.server).then_some(DIFFERENT)
        };
        if let Some(line) = stays {
            rows.push((row(&one.server, name, line.into(), false), one.laptop));
            continue;
        }
        // It was answered before, and only waits for that computer or for its Approve.
        if comes && !unconfirmed && shown.waits_for(&one.server, &one.machine) {
            let line = match &one.target {
                None => Some((
                    ghostex_i18n::tr_args("{name} comes in when it’s back.", &[("name", name)]),
                    None,
                )),
                Some(target) => crate::app::owner_security::own_ask_words(target)
                    .map(|code| (approve_there_shown(name), Some(code))),
            };
            if let Some((line, code)) = line {
                let row = MainComputerRow {
                    code,
                    ..row(&one.server, name, line, false)
                };
                rows.push((row, one.laptop));
                settled.push(one.server.clone());
                continue;
            }
        }
        let asked_itself = comes && uninvited.contains(&one.machine);
        let on = !comes || others.starts_on(&shown, &one.server);
        let with_access = |line: String| match on {
            true => line,
            false => ghostex_i18n::tr_args(
                "{line}. Agent access stays off",
                &[("line", ghostex_i18n::tr(&line))],
            ),
        };
        let line = match asked_itself {
            true if moves => ghostex_i18n::tr_args(
                "It asked to connect to this computer. {line}.",
                &[("line", ghostex_i18n::tr(&with_access(line)))],
            ),
            true => with_access("It asked to connect to this computer".to_owned()),
            false => with_access(line),
        };
        let mut row = row(&one.server, name, line, true);
        row.tick = comes.then_some(!asked_itself);
        rows.push((row, one.laptop));
        if !comes {
            continue;
        }
        joins.push(Join {
            new: Candidate {
                server: one.server.clone(),
                machine: one.machine.clone(),
                name: one.name.clone(),
                target: one.target.clone(),
            },
            moves,
            saw,
            on,
        });
        // With others there and none here, its own app shows the card for this computer.
        let theirs = matches!(answer, Some(Ok(status)) if has_others(status));
        // One that comes over from where it was off starts the switch off.
        if let Some(Ok(status)) = answer
            && let Some(off) = off_there(status)
        {
            easy = easy.starts_off(off);
        }
        fresh |= one.fresh;
        news |= one.target.is_some()
            && !shown.asked_about(&one.server)
            && (one.here || has_others(&shown.status) || !theirs);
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
    // Two of the same name are told apart by where they are.
    let called: Vec<String> = rows
        .iter()
        .map(|(row, _)| row.name.to_lowercase())
        .collect();
    for (row, _) in &mut rows {
        let name = row.name.to_lowercase();
        let twice = called.iter().filter(|other| **other == name).count() > 1;
        if let Some(one) = saved.iter().find(|one| twice && one.server == row.server) {
            row.line = format!("{} · {}", one.address, ghostex_i18n::tr(&row.line));
        }
    }
    let picked = shown.picked_main();
    let asks_main = mesh.as_ref().is_none_or(|mesh| !mesh.hub_chosen())
        && !settled.iter().any(|server| picked == Some(server));
    let suggested = asks_main.then(|| suggest(&shown, &rows)).flatten();
    let all: Vec<String> = joins.iter().map(|join| join.new.name.clone()).collect();
    let title = if asks_main {
        "Pick your main computer".to_owned()
    } else {
        ghostex_i18n::tr_args("Connect {name} to your others?", &[("name", &names(&all))])
    };
    Some(Found {
        state: MainComputerState {
            title,
            rows: rows.into_iter().map(|(row, _)| row).collect(),
            suggested,
            note: unconfirmed
                .then_some(ALL_YOURS)
                .or_else(|| (!shown.live_phones().is_empty()).then_some(PHONES_COME)),
            again: false,
            easy,
        },
        joins,
        settled,
        ticked: vec![],
        version: Some(version(&shown)),
        news,
        fresh,
        unconfirmed: unconfirmed
            .then(|| shown.mesh.as_ref().map(|mesh| mesh.id().to_owned()))
            .flatten(),
        waiting: vec![],
        unanswered: vec![],
        clicks: 0,
        at_work: false,
        off: vec![],
    })
}

impl GhostexGpuiApp {
    fn this_for_card() -> (String, Option<bool>) {
        (
            crate::host_name::local_computer_name(),
            is_laptop(ghostex_gx_core::LOCAL_MACHINE_ID),
        )
    }

    pub(super) fn main_card_is_open(&self) -> bool {
        self.main_card.open.is_some()
    }

    /// Whether the open card has a row that brings `server` in.
    pub(super) fn main_card_brings(&self, server: &str) -> bool {
        let open = self.main_card.open.as_ref();
        self.main_card_has_window()
            && open.is_some_and(|open| open.joins.iter().any(|join| join.new.server == server))
    }

    /// Whether every computer `found` would bring in is still saved and not on its way out: one
    /// removed since it was looked up must not be offered again.
    fn main_card_still_true(&self, found: &Found) -> bool {
        let saved = self.saved_for_card();
        let mut joins = found.joins.iter().map(|join| &join.new.machine);
        joins.all(|machine| saved.iter().any(|one| one.machine == *machine))
    }

    /// A computer is being removed: the open card asks again without it.
    pub(super) fn main_card_without_removed(&mut self, cx: &mut Context<Self>) {
        let open = self.main_card.open.as_ref();
        if open.is_some_and(|open| !self.main_card_still_true(open)) {
            self.redraw_main_card(cx);
        }
    }

    /// Whether the card may open by itself now: it takes the keyboard, and its button must not be
    /// in reach of whoever looks at this screen from another device.
    fn main_card_may_open(&self, cx: &mut Context<Self>) -> bool {
        let checks = &self.native_sidebar.checks;
        self.native_app_modal_kind().is_none()
            && !self.has_open_app_modal()
            // Nor over the question about removing one.
            && !(checks.open && checks.removal.is_some())
            // An Approve waiting for an answer comes first: the card would cover it.
            && self.app_notices.window.is_none()
            && crate::app::window_activation::may_take_keyboard(cx)
            && !crate::app::gx_store::client_presence::typed_within(QUIET_FOR)
            && !crate::app::remote_screen_state::this_screen_is_viewed()
    }

    /// Something the user started has to be asked on the card.
    pub(crate) fn main_card_due(&mut self, cx: &mut Context<Self>) {
        self.main_card.due = true;
        self.schedule_main_card(cx);
    }

    /// A computer connected: looks whether the card is due, once they all had time to.
    pub(super) fn schedule_main_card(&mut self, cx: &mut Context<Self>) {
        self.main_card.round += 1;
        let round = self.main_card.round;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let due = this.update(cx, |app, _| app.main_card.due);
            let mut wait = match due {
                Ok(true) => Duration::ZERO,
                _ => SETTLES_IN,
            };
            loop {
                executor.timer(wait).await;
                wait = WAITS_FOR_QUIET;
                let ready = this.update(cx, |app, cx| {
                    if app.main_card.round != round {
                        return None;
                    }
                    let due = app.main_card.due;
                    let free = app.main_card_may_open(cx);
                    Some(free.then(|| (app.saved_for_card(), due)))
                });
                let (saved, due) = match ready {
                    Ok(Some(Some(ready))) => ready,
                    Ok(Some(None)) => continue,
                    _ => return,
                };
                let here = saved.iter().filter(|one| one.target.is_some());
                let mut here: Vec<String> = here.map(|one| one.server.clone()).collect();
                here.sort();
                let same = this.update(cx, |app, _| app.main_card.looked == here);
                if !due && (here.is_empty() || !matches!(same, Ok(false))) {
                    return;
                }
                let found = match find(&executor, Self::this_for_card(), saved, !due).await {
                    Some(found) if due => found,
                    Some(found) if found.fresh => {
                        wait = WAITS;
                        continue;
                    }
                    Some(found) if found.news => found,
                    _ => {
                        let _ = this.update(cx, |app, _| {
                            app.main_card.looked = here;
                            app.main_card.due = false;
                        });
                        return;
                    }
                };
                let opened = this.update(cx, |app, cx| {
                    if app.main_card.round != round {
                        return true;
                    }
                    // Somebody may have started to type, or removed one, while the others were asked.
                    let free = app.main_card_may_open(cx) && app.main_card_still_true(&found);
                    if free {
                        app.main_card.due = false;
                        app.show_main_card(found, cx);
                    }
                    free
                });
                if !matches!(opened, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The group isn't the one on the card any more: draws it as it is now, and asks again.
    fn redraw_main_card(&mut self, cx: &mut Context<Self>) {
        let saved = self.saved_for_card();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let found = find(&executor, Self::this_for_card(), saved, false).await;
            let _ = this.update(cx, |app, cx| {
                if app.main_card.open.is_none() {
                    return;
                }
                let Some(found) = found.filter(|_| app.main_card_has_window()) else {
                    app.main_card.open = None;
                    if app.main_card_has_window() {
                        app.close_native_app_modal_from_bridge(cx);
                    } else {
                        app.main_card_due(cx);
                    }
                    return;
                };
                if !app.main_card_still_true(&found) {
                    return app.redraw_main_card(cx);
                }
                let state = found.state.clone();
                let clicks = app.next_click();
                app.main_card.open = Some(Found { clicks, ..found });
                app.draw_main_card(state, false, cx);
            });
        })
        .detach();
    }

    fn next_click(&mut self) -> u32 {
        self.main_card.clicks += 1;
        self.main_card.clicks
    }

    fn main_card_has_window(&self) -> bool {
        self.native_app_modal_kind() == Some(GpuiAppModalKind::MainComputer)
    }

    fn draw_main_card(&mut self, state: MainComputerState, busy: bool, cx: &mut Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::MainComputer,
            cx,
            |modal: &mut GpuiMainComputerModalWindow, _, cx| modal.set_state(state, busy, cx),
        );
    }

    /// The user closed the card: "Not now", Escape, the corner or the window manager's close. That
    /// is a no to every computer it asked about.
    pub(crate) fn main_card_closed(&mut self, cx: &mut Context<Self>) {
        if let Some(found) = self.main_card.open.take() {
            let rows = found.state.rows.iter().map(|row| row.server.as_str());
            let asked = rows.filter(|server| !found.settled.iter().any(|one| one == server));
            No::to_all(asked, found.state.suggested.is_some()).say(cx);
        }
    }

    /// Another dialog took the card's place, or Ghostex went on to something else. That answers
    /// nothing: a click goes on without its window, and a card without one was only looked at.
    pub(crate) fn main_card_covered(&mut self) {
        self.main_card.open.take_if(|found| !found.at_work);
    }

    fn show_main_card(&mut self, found: Found, cx: &mut Context<Self>) {
        // Each computer opens it once, whatever the answer.
        let shown: Vec<String> = found
            .joins
            .iter()
            .map(|join| join.new.server.clone())
            .collect();
        cx.background_executor()
            .spawn(async move {
                let noted = change_mesh_note(|note| {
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
            MainComputerCommand::Connect { main, ticked, easy } => {
                app.connect_from_main_card(main, ticked, easy, cx)
            }
            MainComputerCommand::NotNow => {
                app.release_native_app_modal_window(GpuiAppModalKind::MainComputer, cx)
            }
        });
        let state = found.state.clone();
        self.open_native_app_modal(
            GpuiAppModalKind::MainComputer,
            MAIN_COMPUTER_MODAL_WIDTH,
            MAIN_COMPUTER_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiMainComputerModalWindow::new(palette, host, state, window, cx))
            },
            cx,
        );
        self.main_card.open = Some(found);
    }

    /// The card's one click: these computers are the user's, the ticked ones come in, and this one
    /// is the main one.
    fn connect_from_main_card(
        &mut self,
        main: Option<String>,
        ticked: Vec<String>,
        easy: EasyPick,
        cx: &mut Context<Self>,
    ) {
        let open = self.main_card.open.as_ref();
        if open.is_some_and(|open| !self.main_card_still_true(open)) {
            return self.redraw_main_card(cx);
        }
        let click = self.next_click();
        let Some(found) = self.main_card.open.as_mut() else {
            return;
        };
        (found.clicks, found.at_work) = (click, true);
        found.waiting.clear();
        found.unanswered.clear();
        found.ticked = ticked;
        found.state.easy = easy;
        let asked = Instant::now();
        let found = found.clone();
        if crate::app::remote_screen_state::this_screen_is_viewed() {
            return self.main_card_joined(&[], Some(VIEWED.into()), false, cx);
        }
        let offered = found.joins.iter().map(|join| join.new.server.as_str());
        No::to_unticked(offered, &found.ticked).say(cx);
        self.watch_approvals(found.clicks, cx);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // Closed meanwhile, this click counts for nothing any more.
            let counts = |app: &Self| {
                let open = app.main_card.open.as_ref();
                open.is_some_and(|open| open.clicks == found.clicks)
            };
            let wished: Result<bool, String> = async {
                let mut shown = look(&executor, false).await?;
                if found.version.is_some_and(|seen| seen != version(&shown)) {
                    return Ok(false);
                }
                if let Some(id) = found.unconfirmed.clone() {
                    let change = Change::new(shown, &executor, false).await?;
                    if !this.update(cx, |app, _| counts(app)).unwrap_or(false) {
                        return Ok(false);
                    }
                    change.run(Operation::UseThisMesh(id)).await?;
                    shown = look(&executor, false).await?;
                }
                let change = Change::new(shown, &executor, false).await?;
                if !this.update(cx, |app, _| counts(app)).unwrap_or(false) {
                    return Ok(false);
                }
                let change = change.with_easy(easy).await?;
                for join in found.coming() {
                    let like = Wanted {
                        on: join.on,
                        moves: join.moves,
                        saw: join.saw.clone(),
                        saw_easy: easy.chosen_on(),
                        saw_off: easy.seen,
                        ..Default::default()
                    };
                    change.want(&join.new, like, asked).await?;
                }
                change.want_main(main, asked).await?;
                Ok(true)
            }
            .await;
            let _ = this.update(cx, |app, cx| match wished {
                _ if !counts(app) => {}
                Ok(true) => {
                    if let Some(open) = &mut app.main_card.open {
                        // What changes from here on is this click.
                        (open.version, open.unconfirmed) = (None, None);
                        open.state.note = None;
                    }
                    Self::finish_joins(app.collect_pair_remote_targets(), false, vec![], cx)
                }
                Ok(false) => app.redraw_main_card(cx),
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
                    let joins = open.coming().map(|join| &join.new);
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
                    let line = approve_there_shown(&new.name);
                    let code = Some(pin);
                    let mut rows = found.state.rows.iter_mut();
                    if let Some(row) = rows.find(|row| row.server == new.server)
                        && (row.line != line || row.code != code || row.failed)
                    {
                        (row.line, row.code, row.failed, changed) = (line, code, false, true);
                    }
                    if !found.waiting.contains(&new.server) {
                        found.waiting.push(new.server);
                    }
                }
                _ if found.waiting.contains(&new.server) => {
                    found.waiting.retain(|server| *server != new.server);
                    answered = true;
                    if matches!(ask, Some(OwnAsk::Unanswered)) {
                        found.unanswered.push(new.server);
                    }
                }
                _ => {}
            }
        }
        let unanswered = found.unanswered.clone();
        if changed {
            let state = found.state.clone();
            self.draw_main_card(state, true, cx);
        }
        if answered {
            Self::finish_joins(self.collect_pair_remote_targets(), false, unanswered, cx);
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
        let (mut failed, mut asks) = (false, false);
        for row in &mut found.state.rows {
            let Some(one) = joined.iter().find(|one| one.server == row.server) else {
                continue;
            };
            let at = (found.joins.iter()).position(|join| join.new.server == row.server);
            // Before the card's click only what came in changes a row.
            if found.clicks == 0 && !matches!(one.done, Ok(Came::In(_))) {
                continue;
            }
            row.failed = false;
            row.code = None;
            match (&one.done, at) {
                (Ok(Came::In(off)), at) => {
                    if let Some(at) = at {
                        found.joins.remove(at);
                    }
                    row.tick = None;
                    row.line = match off.as_slice() {
                        [] => "Connected".into(),
                        off => ghostex_i18n::tr_args(
                            "Connected. Agent access is off for {names}",
                            &[("names", &names(off))],
                        ),
                    };
                    found.off.extend(off.iter().cloned());
                }
                // It has others after all, so its row says so before it comes over.
                (Ok(Came::Asks(left, easy_off)), Some(at)) => {
                    // The switch goes off for it, as in a card that knew.
                    if let Some(off) = easy_off {
                        found.state.easy = found.state.easy.starts_off(*off);
                    }
                    found.joins[at].moves = true;
                    let left_servers = left.iter().map(|one| one.server.clone());
                    found.joins[at].saw.extend(left_servers);
                    row.line = match left.is_empty() {
                        true => EASY_WAS_OFF.into(),
                        false => comes_over(left),
                    };
                    asks = true;
                }
                (Ok(_), None) => {}
                (Ok(_), Some(_)) => {
                    row.line = NOT_IN.into();
                    row.failed = true;
                }
                (Err(error), Some(at)) => {
                    let new = &found.joins[at].new;
                    let target = new.target.as_ref();
                    if let Some(pin) = target.and_then(crate::app::owner_security::own_ask_words) {
                        row.line = approve_there_shown(&new.name);
                        row.code = Some(pin);
                        if !found.waiting.contains(&new.server) {
                            found.waiting.push(new.server.clone());
                        }
                        continue;
                    }
                    row.line = error.clone();
                    row.failed = true;
                }
                (Err(error), None) => {
                    row.line = error.clone();
                    row.failed = true;
                }
            }
            failed |= row.failed;
        }
        if let Some(error) = error.filter(|_| !failed) {
            failed = true;
            if let Some(row) = found.state.rows.first_mut() {
                row.failed = true;
                row.line = error;
            }
        }
        // What other rounds brought in is only shown; the card's own click ends it.
        let more = if found.clicks > 0 {
            found.coming().next().is_some()
        } else {
            !found.joins.is_empty()
        };
        let waits = !found.waiting.is_empty() || background && more;
        if failed || asks || waits {
            let busy = !failed && !asks && found.clicks > 0;
            found.state.again = failed;
            found.at_work = busy || found.clicks > 0 && !found.waiting.is_empty();
            let (state, at_work) = (found.state.clone(), found.at_work);
            if self.main_card_has_window() {
                return self.draw_main_card(state, busy, cx);
            }
            // Nobody sees the card any more, so what went wrong is said beside the other dialog.
            let said = |one: &Joined| one.done.is_err() && self.main_card.is_new(&one.machine);
            let row = state.rows.iter().find(|row| row.failed);
            if let Some(row) = row.filter(|_| !joined.iter().any(said)) {
                self.dispatch_gpui_workspace_action_toast(
                    "warning",
                    "Not connected to the others yet",
                    &row.line,
                    cx,
                );
            }
            if !at_work {
                self.main_card.open = None;
            }
            return;
        }
        let away: Vec<String> = found.coming().map(|join| join.new.name.clone()).collect();
        let off = access_off(&found.off);
        self.main_card.open = None;
        // Whoever a computer left behind for this may come in next.
        self.main_card.looked.clear();
        self.schedule_main_card(cx);
        if self.main_card_has_window() {
            self.close_native_app_modal_from_bridge(cx);
        }
        let mut line = match away.as_slice() {
            [] if off.is_some() => String::new(),
            [] => "They can all use each other now.".to_owned(),
            [one] => ghostex_i18n::tr_args("{name} comes in when it’s back.", &[("name", one)]),
            more => ghostex_i18n::tr_args(
                "{names} come in when they’re back.",
                &[("names", &names(more))],
            ),
        };
        if let Some(off) = off {
            line = format!("{line} {off}").trim().to_owned();
        }
        self.dispatch_gpui_workspace_action_toast(
            "success",
            "Your computers are connected",
            &line,
            cx,
        );
    }
}
