//! The user's computers as one group (the mesh; the word isn't shown anywhere): what this app read
//! and checked itself, and the owner's changes.
//!
//! CDXC:RemotePairing 2026-12-25 DECISION:
//! User (W928, page "One main computer, and all the others reach each other", "Build it"): "i want
//! mesh to be the default. i pick main machine. and all my machines being connected to that main
//! machine can connect and access each other please." The page: "You pick your main computer once.
//! Every computer you connect can then use all the others." A computer connected to any of them
//! comes in too ("Yes"), one in a group of its own comes over, and "Only computers you connected
//! yourself come in. Connecting is now the click. This replaces your rule from 22 December,
//! “Nothing joins until it is clicked.”" One that was removed or switched off stays that way. What
//! stays from that day (W769, W731): one approval on one computer, and it reaches every other one.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! The app opens the records gxserver holds and checks them itself, shows only that, and writes
//! and signs the one record a click means. gxserver only adds how each computer is doing. The
//! first version had gxserver write the change and keep the waiting computers; its review showed
//! that a program that took over gxserver could then get its own computer approved. Which mesh is
//! the user's is theirs to say too, with its computers in view: the next version took the first
//! one gxserver showed when a computer was paired, and added that computer to it.
use super::mesh_answer::{No, note_main, note_wish, said_no_since};
use super::mesh_easy::{EasyParts, off_differs, off_there, say_off};
use super::mesh_saved::{DIFFERENT, shut_there};
use super::*;
use crate::app::window::{EasyPick, OffThere};
use crate::app::{
    gx_store::gx_rpc_with_timeout,
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::mesh_sign::{MeshNote, MeshSigner, Wanted, change_mesh_note, mesh_note},
};
use futures::future::{Either, select};
use ghostex_gx_protocol::approval::APPROVAL_ID_PARAM;
use ghostex_pair_route::{
    mesh::{Access, Bundle, Listed, Member, MemberId, Mesh, NEW_MEMBER_ACCESS_ON, Record},
    phones::Phones,
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) type Target = Option<GpuiRemoteGxserverRequestTarget>;

/// Held from the last look at whether a computer is still wanted until it is in, and while one is
/// taken off that list or out of the mesh: "Don’t add" and a removal either come first, or say
/// that they came too late.
static ADDING: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);

/// How long a removal waits for a computer that is just being brought in, and for the key store.
const ENDS_WITHIN: Duration = Duration::from_secs(45);
const KEYS_WITHIN: Duration = Duration::from_secs(8);

/// One turn at a time for each computer that is being brought in: a click and the round that runs
/// when it connects may both start, and a computer keeps only the newest place it was asked for.
static BRINGING: LazyLock<std::sync::Mutex<HashMap<String, Arc<futures::lock::Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn turn_of(server: &str) -> Arc<futures::lock::Mutex<()>> {
    let mut turns = BRINGING.lock().unwrap_or_else(|e| e.into_inner());
    turns.entry(server.to_owned()).or_default().clone()
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) busy: bool,
    /// Which open Devices page is reading the mesh. A page opened again gets a number of its own.
    polling: Option<u64>,
    pub(super) shown: Option<Shown>,
    /// Counts what replaced `shown` or may have, so a read that began earlier doesn't bring back
    /// what was there before.
    turn: u64,
    pub(super) notice: String,
    /// The notices said since the last press: a round that fails the same way again is quiet.
    pub(super) told: Vec<String>,
    /// `shown` is from the last time Devices was open: only for drawing, a press asks again and no
    /// question is asked from it.
    pub(super) old: bool,
    /// The question on the screen (mesh_dialog.rs).
    pub(super) ask: Option<Ask>,
    pub(super) focus: Option<gpui::FocusHandle>,
}

impl Panel {
    /// The mesh as it is `now`. A question about connecting a computer goes once that one is in.
    pub(super) fn show(&mut self, now: Shown) {
        let came = matches!(&self.ask, Some(Ask::Add(new, ..)) if now.has(&new.server));
        if self.ask.take_if(|_| came && !self.busy).is_some() {
            self.notice.clear();
        }
        self.old &= now.stale;
        self.keep(now);
    }

    /// The notice is no longer true. An open question keeps its line until the next press: without
    /// it the buttons jump, and nothing says why it didn't work.
    pub(super) fn notice_is_over(&mut self) {
        if self.ask.is_none() {
            self.notice.clear();
        }
    }

    pub(super) fn keep(&mut self, now: Shown) {
        self.turn += 1;
        self.shown = Some(now);
    }

    /// A read ahead of the page begins: an earlier one doesn't count any more.
    fn begin_ahead(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    /// What the read of `turn` found, unless something newer is known.
    fn end_ahead(&mut self, turn: u64, now: Shown) {
        if self.turn == turn && self.shown.is_some() {
            self.keep(now);
        }
    }

    /// What a page opened again starts with.
    pub(super) fn known(self) -> Self {
        Self {
            shown: self.shown.map(Shown::to_keep),
            turn: self.turn + 1,
            old: true,
            ..Default::default()
        }
    }

    /// The notice, when it wasn't said yet.
    pub(super) fn take_new_notice(&mut self) -> Option<String> {
        let new = !self.notice.is_empty() && !self.told.contains(&self.notice);
        new.then(|| {
            self.told.push(self.notice.clone());
            self.notice.clone()
        })
    }
}

/// What the page's dialog asks before anything is signed.
#[derive(Clone)]
pub(super) enum Ask {
    /// Add it to the mesh, with its Agent access switch, whom it leaves behind when it has
    /// others of its own (known once that computer answered), and "Fall back to Easy Connect".
    Add(Candidate, bool, Option<Vec<Behind>>, EasyPick),
    /// Which computer is the main one, with the one picked in the dialog.
    Main(MemberId),
    Remove(MemberId),
    StartAgain,
}

/// A saved computer that isn't in the mesh.
#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) server: String,
    /// Its entry in Settings › Devices.
    pub(super) machine: String,
    pub(super) name: String,
    pub(super) target: Target,
}

#[derive(Clone)]
pub(super) enum Operation {
    /// With its Agent access switch, the others the user read that it leaves behind, and "Fall
    /// back to Easy Connect" where that was on the screen.
    Add(Candidate, bool, Option<Vec<Behind>>, Option<EasyPick>),
    /// A computer that was to join when it connects doesn't have to any more.
    Forget(String),
    Remove(MemberId),
    Access(MemberId, bool),
    Hub(MemberId),
    /// "Fall back to Easy Connect", for all of them.
    Easy(bool),
    /// This app didn't start the mesh shown: the user says it is theirs.
    UseThisMesh(String),
    /// A step only this computer's gxserver takes: nothing is signed.
    Local(Value),
}

/// A computer that stays in its group when another one leaves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Behind {
    pub(super) server: String,
    pub(super) name: String,
}

/// What came of bringing a computer in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Came {
    /// With the names of those whose Agent access is off now, although nobody chose that here.
    In(Vec<String>),
    /// It has others and this computer has none: its own app brings this one in.
    TheyDo,
    /// The user has to be told first: that it leaves these behind, or that it had Easy Connect
    /// off.
    Asks(Vec<Behind>, Option<OffThere>),
    /// The wish doesn't count any more.
    No,
}

/// This app's own side: its key and what it remembers.
#[derive(Clone)]
pub(super) struct Own {
    key: String,
    pub(super) note: MeshNote,
}

/// What the card draws.
#[derive(Clone)]
pub(super) struct Shown {
    pub(super) status: Value,
    /// Every record in it was checked here.
    pub(super) mesh: Option<Arc<Mesh>>,
    /// gxserver has a mesh whose records don't check out.
    pub(super) unreadable: bool,
    /// gxserver didn't answer the last look, so how each computer is doing is old.
    pub(super) stale: bool,
    pub(super) own: Result<Own, String>,
}

impl Shown {
    fn new(status: Value, own: Result<Own, String>) -> Self {
        let records = &status["mesh"]["records"];
        let mesh = (!records.is_null()).then(|| {
            let bundle: Bundle = serde_json::from_value(records.clone()).ok()?;
            Mesh::open(&bundle).ok().map(Arc::new)
        });
        Self {
            unreadable: matches!(mesh, Some(None)),
            mesh: mesh.flatten(),
            stale: false,
            status,
            own,
        }
    }

    /// What a page may remember to draw: no Easy Connect addresses, and no phone that waits, which
    /// may be let in by then.
    fn to_keep(mut self) -> Self {
        for (part, field) in [("easy", "doors"), ("phones", "waiting")] {
            if let Some(part) = self.status.get_mut(part).and_then(Value::as_object_mut) {
                part.remove(field);
            }
        }
        self
    }

    pub(super) fn server(&self) -> &str {
        text(&self.status, "serverId")
    }

    /// This computer in the mesh.
    pub(super) fn me(&self) -> Option<&Listed> {
        let me = self
            .mesh
            .as_ref()?
            .member(self.status["mesh"]["me"].as_str()?)?;
        (me.member.end.server_id == self.server()).then_some(me)
    }

    /// The computer `server` is in the mesh.
    pub(super) fn has(&self, server: &str) -> bool {
        let mut members = self.mesh.iter().flat_map(|mesh| mesh.members());
        members.any(|m| m.member.end.server_id == server)
    }

    /// The mesh isn't one this app started or the user called theirs here.
    pub(super) fn unconfirmed(&self) -> bool {
        self.mesh
            .as_ref()
            .zip(self.own.as_ref().ok())
            .is_some_and(|(mesh, own)| own.note.mesh.as_deref() != Some(mesh.id()))
    }

    /// The user called another mesh theirs before.
    pub(super) fn knows_another(&self) -> bool {
        self.unconfirmed() && self.own.as_ref().is_ok_and(|own| own.note.mesh.is_some())
    }

    /// The place this app signs for, when it may change the mesh.
    fn signer(&self) -> Option<&str> {
        let own = self.own.as_ref().ok()?;
        let mesh = self.mesh.as_ref().filter(|_| !self.unconfirmed())?;
        mesh.signer(self.server(), &own.key)
    }

    /// Whether this app may change it, or could once the user says it is theirs.
    pub(super) fn could_change(&self) -> bool {
        let Ok(own) = &self.own else {
            return false;
        };
        !self.unreadable
            && self.status["broken"] != true
            && self
                .mesh
                .as_ref()
                .is_none_or(|mesh| mesh.signer(self.server(), &own.key).is_some())
    }

    /// The card that opens by itself has shown it (main_card.rs).
    pub(super) fn asked_about(&self, server: &str) -> bool {
        self.own
            .as_ref()
            .is_ok_and(|own| own.note.asked.iter().any(|asked| asked == server))
    }

    /// The user took it out, here or from here.
    pub(super) fn took_out(&self, server: &str) -> bool {
        times_removed(self.mesh.as_deref(), server) > 0
            || self.block(server).is_some_and(|b| b["why"] == "removed")
    }

    fn block(&self, server: &str) -> Option<&Value> {
        self.status["blocked"]
            .as_array()?
            .iter()
            .find(|block| block["serverId"] == server)
    }

    /// Whether Agent access starts on for `server`: one that was removed or switched off comes
    /// back with it off.
    pub(super) fn starts_on(&self, server: &str) -> bool {
        NEW_MEMBER_ACCESS_ON && !self.took_out(server) && self.block(server).is_none()
    }

    pub(super) fn may_change(&self) -> bool {
        !self.unreadable
            && match self.mesh {
                Some(_) => self.signer().is_some(),
                None => self.own.is_ok(),
            }
    }

    pub(super) fn key_problem(&self) -> Option<&str> {
        self.own.as_ref().err().map(String::as_str)
    }

    pub(super) fn wanted(&self) -> Vec<&Wanted> {
        let now = self.mesh.as_ref().map(|mesh| mesh.id());
        self.own
            .iter()
            .flat_map(|own| &own.note.wanted)
            .filter(|want| want.is_for(now))
            .collect()
    }

    /// Whether the user already said yes to the computer saved as `machine`, so it comes in without
    /// another click.
    pub(super) fn waits_for(&self, server: &str, machine: &str) -> bool {
        self.wanted().into_iter().any(|want| {
            want.server == server
                && want.machine.as_deref().is_none_or(|saved| saved == machine)
                && times_removed(self.mesh.as_deref(), server) <= want.removed
        })
    }

    /// The main computer the user picked before that one was in.
    pub(super) fn picked_main(&self) -> Option<&String> {
        let note = &self.own.as_ref().ok()?.note;
        let now = self.mesh.as_ref().map(|mesh| mesh.id());
        let here = note.main_in.as_deref().is_none_or(|mesh| now == Some(mesh));
        note.main.as_ref().filter(|_| here)
    }

    /// What gxserver knows about how a computer is doing.
    pub(super) fn about(&self, id: &str) -> &Value {
        &self.status["mesh"]["members"][id]
    }
}

/// What a gxserver without Tailscale answers (server/src/connected_computers/pairs.rs), and what
/// the ones up to 14.1.0 answer whatever the number of computers.
const NO_TAILSCALE: [&str; 2] = [
    "Connect your computers to Tailscale first.",
    "Connect all three computers to Tailscale first.",
];

/// `error` for a mesh that would have `computers`: only this app knows how many that is.
fn with_count(error: String, computers: usize) -> String {
    if !NO_TAILSCALE.contains(&error.as_str()) {
        error
    } else if computers <= 2 {
        ghostex_i18n::tr("Connect both computers to Tailscale first.").to_owned()
    } else {
        ghostex_i18n::tr_args(
            "Connect all {count} computers to Tailscale first.",
            &[("count", &computers.to_string())],
        )
    }
}

const CHANGED: &str = "Your computers just changed. Try again.";
pub(super) const UNCONFIRMED: &str =
    "Answer “Are these all your computers?” in Settings › Devices first.";
/// How gxserver's refusal starts (server/src/connected_computers/mesh/manage.rs).
pub(super) const NOT_OWNER: &str = "Only a signed-in owner";
/// `owner_security::owner_refusal`, whose next sentence speaks of pairing codes.
const ASK_EXPIRED: &str = "The approval request expired.";
/// It again, while the ask waits there and this app knows no other device that could approve it.
const ASK_WAITS: &str = "Only approve on another device that already manages ";
/// Two more of it that are an answer: that computer is there, and takes no ask from here now
/// (`OWNER_KEY_REQUESTS_PER_WINDOW` in server/src/security/policy.rs), or somebody said no there.
const TOO_MANY_ASKS: &str = "Too many apps asked to ";
const ASK_DENIED: &str = "The request to manage devices was denied.";
const NOT_FROM_HERE: &str =
    "This can’t be changed on this computer. Use Settings › Devices on another one.";
/// How often a computer gets a place it never takes, before a click has to ask again.
const MAX_TRIES: u8 = 4;

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The records for one click on what the user saw, and nothing else.
fn records_for(mesh: &Mesh, me: &str, op: &Operation) -> Result<Vec<Record>, String> {
    let now = now_ms();
    match op {
        Operation::Remove(who) => mesh.remove(me, who, now),
        Operation::Access(who, on) => mesh.switch(me, who, *on, now).map(|r| vec![r]),
        Operation::Hub(who) => mesh.use_hub(me, who, now).map(|r| vec![r]),
        _ => return Err(CHANGED.into()),
    }
    .map_err(|error| error.to_string())
}

/// What else a removal does: the computers `gone` added that stay, and those that go with it.
pub(super) fn removal_effects(mesh: &Mesh, me: &str, gone: &str) -> (Vec<String>, Vec<String>) {
    let mut after = mesh.clone();
    let Ok(()) = mesh
        .remove(me, gone, now_ms())
        .and_then(|records| after.preview(&records))
    else {
        return Default::default();
    };
    let name = |m: &Listed| m.member.end.name.clone();
    let others = || mesh.members().iter().filter(|m| m.id != gone);
    (
        others()
            .filter(|m| m.added_by.contains(gone) && after.member(&m.id).is_some())
            .map(name)
            .collect(),
        others()
            .filter(|m| after.member(&m.id).is_none())
            .map(name)
            .collect(),
    )
}

/// How often `server` was removed, as far as this copy knows.
fn times_removed(mesh: Option<&Mesh>, server: &str) -> usize {
    mesh.into_iter()
        .flat_map(Mesh::removed)
        .filter(|(_, member)| member.end.server_id == server)
        .count()
}

/// Whether an answer means that computer's gxserver is from before the mesh.
fn too_old(code: Option<&str>, message: &str) -> bool {
    code == Some("notFound") || crate::app::link_computers::is_unknown_route(message)
}

/// What `name` is asked to do first when its gxserver is from before the mesh.
pub(super) fn too_old_there(name: &str) -> String {
    ghostex_i18n::tr_args("Update Ghostex on {name} first.", &[("name", name)])
}

/// Whether a computer's answer to "status" says it really has others in its group: one whose
/// connecting broke off lists computers it never heard from.
pub(super) fn has_others(status: &Value) -> bool {
    status["mesh"]["members"].as_object().is_some_and(|all| {
        all.values()
            .any(|about| about["online"] == true || about["lastHeardMs"].is_i64())
    })
}

/// The group a computer's answer to "status" lists, if its records check out.
pub(super) fn group_of(status: &Value) -> Option<Mesh> {
    let records = status["mesh"].get("records")?.clone();
    Mesh::open(&serde_json::from_value(records).ok()?).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Here,
    There,
    Asks,
}

/// Whether `wish` brings a computer in here now, or that computer's own app brings this one in.
/// Both apps decide it the same way, so they never pull at once: whoever has others stays, and
/// with none on either side it is the one the connecting was started on. Between two that have
/// others nobody moves before the user was told what is left behind; that one asks too.
fn way(ours: &Value, theirs: &Value, wish: &Wanted) -> Way {
    match (has_others(ours), has_others(theirs)) {
        _ if wish.moves => Way::Here,
        (true, true) if wish.approved => Way::There,
        (true, true) => Way::Asks,
        (true, false) => Way::Here,
        (false, true) => Way::There,
        (false, false) if wish.approved => Way::There,
        (false, false) => Way::Here,
    }
}

/// The computers in the group of `status`'s computer that stay behind when only that one comes
/// into the group of `ours`.
pub(super) fn left_behind(status: &Value, ours: &Shown) -> Vec<Behind> {
    let here = |server: &str| {
        let mut members = ours.mesh.iter().flat_map(|mesh| mesh.members());
        members.any(|m| m.member.end.server_id == server)
    };
    let group = group_of(status);
    let ends = group.iter().flat_map(|mesh| mesh.members());
    let ends = ends.map(|m| &m.member.end);
    ends.filter(|end| {
        end.server_id != text(status, "serverId")
            && end.server_id != ours.server()
            && !here(&end.server_id)
    })
    .map(|end| Behind {
        server: end.server_id.clone(),
        name: end.name.clone(),
    })
    .collect()
}

/// Whether one of `left` came into that group after the user said it can be left.
fn unseen(left: &[Behind], wish: &Wanted) -> bool {
    left.iter().any(|one| !wish.saw.contains(&one.server))
}

/// What to say of computers whose Agent access went off, if there are any.
pub(super) fn access_off(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| {
        ghostex_i18n::tr_args(
            "Agent access is off for {names}. You can turn it on in Settings › Devices.",
            &[("names", &super::mesh_card::names(names))],
        )
    })
}

/// The records that keep the computers `status`'s computer took out or switched off that way in
/// `mesh`, which drops what it knew when it joins.
fn keep_shut(mesh: &Mesh, me: &str, status: &Value) -> Result<Vec<Record>, String> {
    let on = mesh.members().iter().filter(|m| m.access == Access::On);
    on.filter(|m| shut_there(status, &m.member.end.server_id))
        .map(|m| mesh.switch(me, &m.id, false, now_ms()))
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())
}

pub(super) fn no_answer(name: &str) -> String {
    ghostex_i18n::tr_args("No answer on {name}. Try again.", &[("name", name)])
}

/// What a wished computer that gave no answer does next.
pub(super) fn comes_back(name: &str) -> String {
    ghostex_i18n::tr_args(
        "{name} didn’t answer. It comes in by itself when it’s back.",
        &[("name", name)],
    )
}

pub(super) fn nobody_approved(name: &str) -> String {
    ghostex_i18n::tr_args(
        "Nobody pressed Approve on {name}. Try again.",
        &[("name", name)],
    )
}

pub(super) fn denied_there(name: &str) -> String {
    ghostex_i18n::tr_args(
        "Your request was denied on {name}. Restart Ghostex to ask again.",
        &[("name", name)],
    )
}

pub(super) fn approve_there(name: &str, pin: &str) -> String {
    ghostex_i18n::tr_args(
        "Press Approve on {name}. PIN: {pin}",
        &[("pin", pin), ("name", name)],
    )
}

/// [`approve_there`] beside the code in its boxes.
pub(super) fn approve_there_shown(name: &str) -> String {
    ghostex_i18n::tr_args(
        "Press Approve on {name} if it shows this PIN.",
        &[("name", name)],
    )
}

/// What to do while this app's ask waits on `target`'s computer, with the PIN its card shows.
pub(super) fn waiting(
    target: Option<&GpuiRemoteGxserverRequestTarget>,
    name: &str,
) -> Option<String> {
    let pin = crate::app::owner_security::own_ask_words(target?)?;
    Some(approve_there(name, &pin))
}

pub(super) async fn call(target: Target, name: &str, mut params: Value) -> Result<Value, String> {
    params["version"] = json!(1);
    let there = target.clone();
    let elsewhere = target.is_some();
    gx_rpc_with_timeout(target, "/api/computerMesh", params, Duration::from_secs(20))
        .await
        .map_err(|e| {
            if too_old(e.code.as_deref(), &e.message) {
                too_old_there(name)
            } else if e.message == crate::app::owner_security::NOT_OWNER_IN_BACKGROUND {
                // Nobody was asked, so this says nothing about that computer (mesh_join.rs).
                e.message
            } else if let Some(approve) = crate::app::link_computers::approval_first(&e.message) {
                waiting(there.as_ref(), name).unwrap_or(approve)
            } else if elsewhere && e.message.starts_with(ASK_WAITS) {
                waiting(there.as_ref(), name).unwrap_or(e.message)
            } else if elsewhere && e.message.starts_with(TOO_MANY_ASKS) {
                ghostex_i18n::tr_args(
                    "{name} takes no more requests for now. Try again in 15 minutes.",
                    &[("name", name)],
                )
            } else if elsewhere && e.message.starts_with(ASK_DENIED) {
                denied_there(name)
            } else if elsewhere && e.message.starts_with(ASK_EXPIRED) {
                nobody_approved(name)
            } else if e.message.starts_with(ASK_EXPIRED) || elsewhere && e.unanswered {
                no_answer(name)
            } else if elsewhere && e.message.starts_with(NOT_OWNER) {
                // Nobody owns that computer yet, or this app's ask is only now on its way there.
                waiting(there.as_ref(), name).unwrap_or_else(|| {
                    ghostex_i18n::tr_args(
                        "Open Ghostex on {name} and allow this computer.",
                        &[("name", name)],
                    )
                })
            } else {
                e.message
            }
        })
}

async fn status(background: bool) -> Result<Value, String> {
    call(
        None,
        "this computer",
        json!({"action":"status","background":background}),
    )
    .await
}

fn read_own() -> Result<Own, String> {
    Ok(Own {
        key: MeshSigner::load()?.public(),
        note: mesh_note()?,
    })
}

/// Reads and checks the mesh. The key store may ask the OS, so off the main thread.
pub(super) async fn look(
    executor: &gpui::BackgroundExecutor,
    background: bool,
) -> Result<Shown, String> {
    let mut now = status(background).await?;
    if say_off(&now, executor, background).await {
        now = status(background).await?;
    }
    Ok(executor
        .spawn(async move { Shown::new(now, read_own()) })
        .await)
}

/// The approval card a change comes from (mesh_asked.rs): the computer the phone asked takes it.
pub(super) struct Card {
    pub(super) target: Target,
    pub(super) name: String,
    pub(super) server: String,
    pub(super) id: String,
}

/// One change, from what the user saw to every computer it concerns.
pub(super) struct Change {
    pub(super) shown: Shown,
    pub(super) signer: MeshSigner,
    pub(super) executor: gpui::BackgroundExecutor,
    pub(super) background: bool,
    pub(super) card: Option<Card>,
    /// What the approved card says "Fall back to Easy Connect" becomes.
    pub(super) card_easy: Option<bool>,
    /// When the user asked for it: a removal after that counts more.
    pub(super) began: Instant,
}

/// Before a computer is removed: ends the wishes up to `before` that `no` is for, and waits for one that
/// is just being signed in, so a look after this shows it in the group.
pub(super) async fn end_bringing_in(
    executor: &gpui::BackgroundExecutor,
    no: No,
    before: u64,
) -> Result<(), String> {
    let gone = move |w: &Wanted| no.ends(w, before);
    let limit = executor.timer(ENDS_WITHIN);
    let adding = match select(Box::pin(ADDING.lock()), Box::pin(limit)).await {
        Either::Left((adding, _)) => adding,
        Either::Right(_) => return Err("it took too long. Try again.".to_owned()),
    };
    let ended = executor.spawn(async move {
        let Err(error) = change_mesh_note(|note| note.wanted.retain(|w| !gone(w))) else {
            return Ok(());
        };
        match mesh_note() {
            Ok(note) if note.wanted.iter().any(&gone) => Err(error),
            Ok(_) => Ok(()),
            // Without the key store nothing can be brought in either, and a removal has to go on.
            Err(_) => {
                log::warn!("could not end bringing in a computer that is removed: {error}");
                Ok(())
            }
        }
    });
    let limit = executor.timer(KEYS_WITHIN);
    let ended = match select(ended, limit).await {
        Either::Left((ended, _)) => ended,
        // The same goes for one that doesn't answer. The wish ends once it does.
        Either::Right((_, ended)) => {
            ended.detach();
            Ok(())
        }
    };
    drop(adding);
    ended
}

impl Change {
    pub(super) async fn new(
        shown: Shown,
        executor: &gpui::BackgroundExecutor,
        background: bool,
    ) -> Result<Self, String> {
        if shown.unreadable {
            return Err(NOT_FROM_HERE.into());
        }
        let signer = executor.spawn(async { MeshSigner::load() }).await?;
        Ok(Self {
            shown,
            signer,
            executor: executor.clone(),
            background,
            card: None,
            card_easy: None,
            began: Instant::now(),
        })
    }

    pub(super) async fn note(
        &self,
        change: impl FnOnce(&mut MeshNote) + Send + 'static,
    ) -> Result<MeshNote, String> {
        self.executor
            .spawn(async move { change_mesh_note(change) })
            .await
    }

    pub(super) async fn local(&self, mut params: Value) -> Result<Value, String> {
        params["expected"] = json!(self.shown.server());
        params["background"] = json!(self.background);
        call(None, "this computer", params).await
    }

    /// The mesh as shown and this computer's place in it. Only "Use this mesh" and starting one
    /// here say which mesh is the user's.
    pub(super) async fn mine(&self) -> Result<(Arc<Mesh>, MemberId), String> {
        if self.shown.unconfirmed() {
            return Err(UNCONFIRMED.into());
        }
        let mesh = self.shown.mesh.clone().ok_or(NOT_FROM_HERE)?;
        let me = self.shown.signer().ok_or(NOT_FROM_HERE)?.to_owned();
        if self.note(|_| {}).await?.mesh.as_deref() != Some(mesh.id()) {
            return Err(CHANGED.into());
        }
        Ok((mesh, me))
    }

    /// Signs `records` and has gxserver take them, with `easy`. Returns the mesh with them in it.
    pub(super) async fn apply(
        &self,
        mesh: &Mesh,
        records: &[Record],
        easy: EasyParts,
    ) -> Result<Mesh, String> {
        self.send(mesh, records, easy, Phones::default()).await
    }

    /// Has gxserver take that the phone in `phones` may use all of them.
    pub(super) async fn send_phones(&self, mesh: &Mesh, phones: Phones) -> Result<(), String> {
        let easy = EasyParts::default();
        self.send(mesh, &[], easy, phones).await.map(drop)
    }

    async fn send(
        &self,
        mesh: &Mesh,
        records: &[Record],
        easy: EasyParts,
        phones: Phones,
    ) -> Result<Mesh, String> {
        let bundle = self.signer.sign(records)?;
        let mut after = mesh.clone();
        after.merge(&bundle);
        if !bundle.records.iter().all(|record| after.holds(record)) {
            return Err(CHANGED.into());
        }
        let mut params = json!({"action":"apply","bundle":bundle,"easy":easy});
        if phones.keys().next().is_some() {
            params["phones"] = json!(phones);
        }
        match &self.card {
            None => self.local(params).await?,
            Some(card) => {
                params["expected"] = json!(card.server);
                params[APPROVAL_ID_PARAM] = json!(card.id);
                let took = call(card.target.clone(), &card.name, params).await?;
                // It counts here at once, too, not only with the next round between the computers:
                // whoever looks after this, like a removal, has to see it.
                if card.target.is_some() && !records.is_empty() {
                    let own = EasyParts::default();
                    let own = json!({"action":"apply","bundle":bundle,"easy":own});
                    if let Err(error) = self.local(own).await {
                        log::warn!("a change for another computer isn't here yet: {error}");
                    }
                }
                took
            }
        };
        Ok(after)
    }

    /// A new mesh with this computer in it.
    async fn start(&self, on: bool) -> Result<(Arc<Mesh>, MemberId), String> {
        let key = self.signer.public();
        let ready = self
            .local(json!({"action":"prepare","ownerKey":key}))
            .await?;
        let member = member_from(&ready, self.shown.server())?;
        if member.owner_key != Some(key) {
            return Err(CHANGED.into());
        }
        let me = member.id();
        let access = if on { Access::On } else { Access::Unset };
        let bundle = self.signer.sign(&[Mesh::start(member, access)])?;
        let mesh = Mesh::open(&bundle).map_err(|error| error.to_string())?;
        let (id, background) = (mesh.id().to_owned(), self.background);
        // The app knows the mesh as its own before anyone else hears of it.
        let note = self
            .note(move |note| {
                if !background || note.mesh.is_none() {
                    note.mesh = Some(id);
                }
            })
            .await?;
        if note.mesh.as_deref() != Some(mesh.id()) {
            return Err(CHANGED.into());
        }
        let easy = match note.easy.unwrap_or_else(|| self.shown.easy_on()) {
            true => EasyParts::default(),
            false => self.easy_rule(&mesh, &me, false)?,
        };
        self.local(json!({"action":"join","bundle":bundle,"nonce":ready["nonce"],"easy":easy}))
            .await?;
        self.note(|note| note.say_easy(None)).await?;
        Ok((Arc::new(mesh), me))
    }

    /// Whether an earlier click still counts for the mesh as it is now: the user chose nothing else
    /// since, and nobody took that computer out.
    pub(super) async fn is_wanted(&self, wish: &Wanted) -> Result<bool, String> {
        if !wish.is_for(self.shown.mesh.as_ref().map(|mesh| mesh.id())) {
            return Ok(false);
        }
        let note = self.note(|_| {}).await?;
        let Some(kept) = note.wanted.iter().find(|w| w.same(wish)) else {
            return Ok(false);
        };
        // Removed since: the later click counts.
        if times_removed(self.shown.mesh.as_deref(), &wish.server) > kept.removed {
            self.keep(wish, |_| false).await?;
            return Ok(false);
        }
        Ok(true)
    }

    /// Forgets `wish`: something else has to be asked first.
    pub(super) async fn forget(&self, wish: &Wanted) -> Result<(), String> {
        self.keep(wish, |_| false).await
    }

    /// Changes what is remembered of `wish`, or drops it.
    async fn keep(
        &self,
        wish: &Wanted,
        change: impl Fn(&mut Wanted) -> bool + Send + 'static,
    ) -> Result<(), String> {
        let wish = wish.clone();
        self.note(move |note| {
            note.wanted
                .retain_mut(|w| if w.same(&wish) { change(w) } else { true })
        })
        .await
        .map(drop)
    }

    /// Brings `new` in, as `wish` says. It is remembered, so what breaks off here is finished the
    /// next time that computer connects. A computer with others of its own may be the one that
    /// brings this one in instead ([`way`]).
    pub(super) async fn add(&self, new: &Candidate, wish: &Wanted) -> Result<Came, String> {
        let turn = turn_of(&new.server);
        if let Some(_turn) = turn.try_lock() {
            return self.bring(new, wish).await;
        }
        let _turn = turn.lock().await;
        // An approved card counts only for what it showed.
        if self.card.is_some() {
            return self.bring(new, wish).await;
        }
        let now = self.look_again().await?;
        if !now.is_wanted(wish).await? {
            return Ok(now.came_meanwhile(new).await);
        }
        now.bring(new, wish).await
    }

    async fn bring(&self, new: &Candidate, wish: &Wanted) -> Result<Came, String> {
        // The new one with those already in the mesh, or with this one in a new mesh.
        let others = self.shown.mesh.iter().flat_map(|mesh| mesh.members());
        let others = others.filter(|m| m.member.end.server_id != new.server);
        let computers = others.count().max(1) + 1;
        let there = async |mut params: Value| {
            params["expected"] = json!(new.server);
            params["background"] = json!(self.background);
            call(new.target.clone(), &new.name, params)
                .await
                .map_err(|error| {
                    if error == no_answer(&new.name) {
                        comes_back(&new.name)
                    } else {
                        with_count(error, computers)
                    }
                })
        };
        // A saved connection that leads somewhere else now isn't the computer that was chosen.
        let (target, server) = (new.target.clone(), new.server.clone());
        let same = self.executor.spawn(async move {
            target.is_none_or(|t| crate::app::owner_security::is_same_computer(&t, &server))
        });
        if !same.await {
            return Err(DIFFERENT.into());
        }
        // Ask the new computer first: nothing here changes when it can't join.
        let prepare = async |wait: bool| {
            // Off, that computer doesn't have to set one up.
            let door = if wait { "wait" } else { "ready" };
            let door = self.easy_on().then_some(door);
            there(json!({"action":"prepare","door":door})).await
        };
        let mut ready = prepare(false).await?;
        member_from(&ready, &new.server)?;
        let known: Vec<&Listed> = self
            .shown
            .mesh
            .iter()
            .flat_map(|mesh| mesh.members())
            .filter(|m| m.member.end.server_id == new.server)
            .collect();
        // It says so itself; believing it signs nothing.
        let theirs = ready["mesh"].as_str().map(str::to_owned);
        let here =
            theirs.is_some() && self.shown.mesh.as_ref().map(|m| m.id()) == theirs.as_deref();
        if here && !known.is_empty() {
            self.keep(wish, |_| false).await?;
            return Ok(Came::In(vec![]));
        }
        let old = there(json!({"action":"status"})).await?;
        let leaves = theirs.is_some() && !here;
        if !here {
            match way(&self.shown.status, &old, wish) {
                Way::Here => {
                    let left = left_behind(&old, &self.shown);
                    if wish.moves && unseen(&left, wish) {
                        return Ok(Came::Asks(left, None));
                    }
                }
                Way::There => return Ok(Came::TheyDo),
                Way::Asks => return Ok(Came::Asks(left_behind(&old, &self.shown), None)),
            }
        }
        // It had Easy Connect off where it was, and nobody turned that on here.
        let off = off_there(&old).filter(|_| !here);
        let unseen_off =
            |off: &OffThere| !wish.saw_easy || off.said.is_some() && off.said != wish.saw_off;
        if self.easy_on() && off.as_ref().is_some_and(unseen_off) {
            return Ok(Came::Asks(left_behind(&old, &self.shown), off));
        }
        let doors = self.doors_for(new, &mut ready, &prepare).await?;
        // One that lost its place (a reset, a connecting that broke off) gets a new one and keeps
        // its switch, and one that was switched off in its own group stays off.
        let off_there = leaves
            && group_of(&old).is_some_and(|mesh| {
                let mut places = mesh.members().iter();
                places.any(|m| m.member.end.server_id == new.server && m.access == Access::Off)
            });
        let on = match known.as_slice() {
            [] => wish.on && !off_there,
            places => places.iter().all(|m| m.access == Access::On) && !off_there,
        };
        let adding = ADDING.lock().await;
        // Cancelled, chosen anew, or taken out on another computer, while this one was being asked.
        let wanted = match &self.card {
            None => self.look_again().await?.is_wanted(wish).await?,
            Some(_) => !said_no_since(&new.server, &new.machine, self.began),
        };
        if !wanted {
            return Ok(Came::No);
        }
        // Each place it never took stays in the records, and they have an end.
        if wish.tries >= MAX_TRIES {
            self.keep(wish, |_| false).await?;
            return Err(ghostex_i18n::tr_args(
                "{name} didn’t answer {count} times. Connect it again in Settings › Devices.",
                &[("count", &MAX_TRIES.to_string()), ("name", &new.name)],
            ));
        }
        let (mesh, me) = match self.shown.mesh {
            Some(_) => self.mine().await?,
            None => self
                .start(on)
                .await
                .map_err(|error| with_count(error, computers))?,
        };
        let place_for = |ready: &Value| {
            let member = member_from(ready, &new.server)?;
            let place = member.id();
            let mut records = mesh
                .add(&me, member, on, now_ms())
                .map_err(|error| error.to_string())?;
            let mut after = Mesh::clone(&mesh);
            after.preview(&records).map_err(|error| error.to_string())?;
            let shut = keep_shut(&after, &me, &old)?;
            let went_off = shut.iter().filter_map(|record| match record {
                Record::Switch { who, .. } => Some(after.member(who)?.member.end.name.clone()),
                _ => None,
            });
            let went_off: Vec<String> = went_off.collect();
            records.extend(shut);
            Ok::<_, String>((place, records, went_off))
        };
        // There is room for it here before it leaves the others.
        let (mut place, mut records, mut off) = place_for(&ready)?;
        // An approved ask does what its card said and no more.
        if !off.is_empty() && self.card.is_some() {
            return Ok(Came::Asks(left_behind(&old, &self.shown), None));
        }
        if leaves {
            // Only its own app can sign for the group it is in, so it leaves like a computer that
            // was reset; whoever stays there sees it as offline. Its switch is noted first: that
            // group is gone from it once this worked.
            self.keep(wish, move |w| {
                w.on = on;
                true
            })
            .await?;
            there(json!({"action":"forget"})).await?;
            ready = prepare(doors).await?;
            if ready["mesh"].is_string() {
                return Err(CHANGED.into());
            }
            (place, records, off) = place_for(&ready)?;
        }
        // The dialog with its switch said that already.
        if !on && !(wish.picked && !wish.on) {
            off.insert(0, new.name.clone());
        }
        let easy = self.easy_for(&mesh, &me, &place, &ready)?;
        let after = self.apply(&mesh, &records, easy).await?;
        if self.card.is_some() {
            // Approved and signed now, so it is finished like any other that breaks off.
            let wish = Wanted {
                mesh: Some(after.id().to_owned()),
                ..wish.clone()
            };
            self.note(move |note| {
                note.wanted.retain(|w| w.server != wish.server);
                note.wanted.push(wish);
            })
            .await?;
        }
        // A new place takes the one from an earlier try out, which is no removal by the user.
        let removed = times_removed(Some(&after), &new.server);
        self.keep(wish, move |w| {
            (w.tries, w.removed) = (w.tries + 1, w.removed.max(removed));
            true
        })
        .await?;
        drop(adding);
        let easy = self.easy_now(doors).await?;
        let join = json!({
            "action":"join", "bundle":after.bundle(), "nonce":ready["nonce"], "easy":easy,
            "answersOff":wish.saw_off,
        });
        for pause in [0, 2, 5] {
            self.executor.timer(Duration::from_secs(pause)).await;
            let answer = there(join.clone()).await;
            // It may be in although its answer got lost, and then takes this place only once.
            if answer.is_ok()
                || there(json!({"action":"status"}))
                    .await
                    .is_ok_and(|now| now["mesh"]["me"] == place)
            {
                self.keep(wish, |_| false).await?;
                return Ok(Came::In(off));
            }
            if let Err(error) = answer {
                log::warn!("a computer that was added didn't join: {error}");
            }
        }
        Err(comes_back(&new.name))
    }

    /// The same with the computers as they are now.
    async fn look_again(&self) -> Result<Self, String> {
        let shown = look(&self.executor, self.background).await?;
        Self::new(shown, &self.executor, self.background).await
    }

    /// The other turn is over and nothing is left to do: whether `new` is in.
    async fn came_meanwhile(&self, new: &Candidate) -> Came {
        let ours = self.shown.mesh.as_ref();
        let is_in = |mesh: &&Arc<Mesh>| {
            let mut members = mesh.members().iter();
            members.any(|m| m.member.end.server_id == new.server)
        };
        let mut params = json!({"action":"status","expected":new.server});
        params["background"] = json!(self.background);
        let there = call(new.target.clone(), &new.name, params).await;
        let theirs = there.ok().and_then(|status| group_of(&status));
        match (ours.filter(is_in), theirs) {
            (Some(ours), Some(theirs)) if ours.id() == theirs.id() => Came::In(vec![]),
            _ => Came::No,
        }
    }

    fn wish(&self, new: &Candidate, like: Wanted) -> Wanted {
        Wanted {
            server: new.server.clone(),
            machine: Some(new.machine.clone()),
            name: new.name.chars().take(80).collect(),
            removed: times_removed(self.shown.mesh.as_deref(), &new.server),
            mesh: self.shown.mesh.as_ref().map(|mesh| mesh.id().to_owned()),
            at: now_ms(),
            tries: 0,
            ..like
        }
    }

    /// Remembers that the user wants `new` in: [`Self::add`] does it now, or when it connects and
    /// once the user says the mesh is theirs. `like` carries how it was chosen, and a no said
    /// after `asked` wins.
    pub(super) async fn want(
        &self,
        new: &Candidate,
        like: Wanted,
        asked: Instant,
    ) -> Result<Wanted, String> {
        let unconfirmed = self.shown.unconfirmed();
        if self.shown.mesh.is_some() && !unconfirmed {
            self.mine().await?;
        }
        let want = self.wish(new, like);
        let wish = want.clone();
        self.note(move |note| note_wish(note, want, asked)).await?;
        if unconfirmed {
            return Err(UNCONFIRMED.into());
        }
        Ok(wish)
    }

    /// Remembers the main computer the user picked at `asked`.
    pub(super) async fn want_main(
        &self,
        server: Option<String>,
        asked: Instant,
    ) -> Result<(), String> {
        let mesh = self.shown.mesh.as_ref().map(|mesh| mesh.id().to_owned());
        match server {
            Some(server) => self
                .note(move |note| note_main(note, server, mesh, asked))
                .await
                .map(drop),
            None => Ok(()),
        }
    }

    /// Makes the computer the user picked the main one, once it is in.
    pub(super) async fn settle_main(&self) -> Result<(), String> {
        let note = self.note(|_| {}).await?;
        let (Some(main), Some(mesh)) = (note.main, &self.shown.mesh) else {
            return Ok(());
        };
        if note
            .main_in
            .is_some_and(|picked_for| picked_for != mesh.id())
        {
            return self.note(|note| note.set_main(None, None)).await.map(drop);
        }
        let mut members = mesh.members().iter();
        let Some(who) = members.find(|m| m.member.end.server_id == main) else {
            return Ok(());
        };
        if !mesh.hub_chosen() || mesh.hub() != who.id {
            let (mesh, me) = self.mine().await?;
            let op = Operation::Hub(who.id.clone());
            self.apply(&mesh, &records_for(&mesh, &me, &op)?, EasyParts::default())
                .await?;
        }
        self.note(move |note| {
            if note.main.as_ref() == Some(&main) {
                note.set_main(None, None);
            }
        })
        .await
        .map(drop)
    }

    pub(super) async fn run(&self, op: Operation) -> Result<Done, String> {
        match &op {
            Operation::Local(_) => return Err(CHANGED.into()),
            Operation::Add(new, on, leaves, easy) => {
                let saw = leaves.iter().flatten().map(|one| one.server.clone());
                let like = Wanted {
                    on: *on,
                    moves: leaves.is_some(),
                    saw: saw.collect(),
                    picked: true,
                    saw_easy: easy.is_some_and(|easy| easy.chosen_on()),
                    saw_off: easy.and_then(|easy| easy.seen),
                    ..Default::default()
                };
                // An approved ask that fails here changed nothing, so nothing is left to finish.
                let wish = match &self.card {
                    Some(_) => self.wish(new, like),
                    None => self.want(new, like, self.began).await?,
                };
                if new.target.is_some() {
                    match self.add(new, &wish).await? {
                        Came::In(off) => {
                            return Ok(Done::Said(access_off(&off).unwrap_or_default()));
                        }
                        Came::No => return Err(CHANGED.into()),
                        // Nobody may be connecting this one there, so the click decides it.
                        Came::TheyDo => {
                            self.forget(&wish).await?;
                            return Ok(Done::Asks(vec![], None));
                        }
                        Came::Asks(left, easy_off) => {
                            self.forget(&wish).await?;
                            return Ok(Done::Asks(left, easy_off));
                        }
                    }
                }
            }
            Operation::Forget(server) => {
                let _adding = ADDING.lock().await;
                let gone = server.clone();
                self.note(move |note| note.wanted.retain(|w| w.server != gone))
                    .await?;
                let now = look(&self.executor, self.background).await.map_err(
                    |_| "Couldn’t check whether it was already added. Look for it in the list.",
                )?;
                let mut members = now.mesh.iter().flat_map(|mesh| mesh.members());
                if let Some(m) = members.find(|m| m.member.end.server_id == *server) {
                    return Ok(Done::Said(format!(
                        "{} is already connected. To take it out, choose Remove… in its ⋯ menu.",
                        m.member.end.name
                    )));
                }
            }
            // The one whose computers were on the screen, whatever gxserver shows since.
            Operation::UseThisMesh(id) => {
                let id = id.clone();
                self.note(move |note| {
                    // What was wished for another mesh isn't wished for this one.
                    note.wanted
                        .retain(|w| w.mesh.as_ref().is_none_or(|mesh| *mesh == id));
                    if note.main_in.as_ref() != Some(&id) {
                        note.set_main(None, None);
                    }
                    note.mesh = Some(id);
                })
                .await?;
            }
            Operation::Remove(who) => {
                let _adding = ADDING.lock().await;
                // Let in anew meanwhile, it has another place, and this would take out the old one.
                let now = look(&self.executor, self.background).await?;
                if now.mesh.is_none_or(|mesh| mesh.member(who).is_none()) {
                    return Err(CHANGED.into());
                }
                let (mesh, me) = self.mine().await?;
                let server = mesh
                    .member(who)
                    .map(|m| m.member.end.server_id.clone())
                    .ok_or(CHANGED)?;
                let records = records_for(&mesh, &me, &op)?;
                let easy = self.easy_stays(&mesh, &me, &records)?;
                self.apply(&mesh, &records, easy).await?;
                let left = who == &me;
                self.note(move |note| {
                    if left {
                        *note = MeshNote::default();
                    } else {
                        note.wanted.retain(|w| w.server != server);
                        if note.main.as_ref() == Some(&server) {
                            note.set_main(None, None);
                        }
                    }
                })
                .await?;
            }
            Operation::Access(..) | Operation::Hub(_) => {
                let (mesh, me) = self.mine().await?;
                let records = records_for(&mesh, &me, &op)?;
                self.apply(&mesh, &records, EasyParts::default()).await?;
                if matches!(op, Operation::Hub(_)) {
                    self.note(|note| note.set_main(None, None)).await?;
                }
            }
            Operation::Easy(on) => self.set_easy(*on).await?,
        }
        Ok(Done::Said(String::new()))
    }
}

/// How a change from Settings › Devices went.
pub(super) enum Done {
    /// It is done, with what to say about it.
    Said(String),
    /// The user has to be told first, as in [`Came::Asks`].
    Asks(Vec<Behind>, Option<OffThere>),
}

/// A computer's answer to "prepare", as the member it becomes.
fn member_from(ready: &Value, server: &str) -> Result<Member, String> {
    let member = Member {
        end: serde_json::from_value(ready["end"].clone()).map_err(|_| CHANGED.to_owned())?,
        owner_key: ready["ownerKey"].as_str().map(str::to_owned),
    };
    if member.end.server_id != server {
        return Err(DIFFERENT.into());
    }
    Ok(member)
}

impl GhostexGpuiApp {
    /// Settings opened: what Devices keeps of the group is read again before the user is there, so a
    /// computer that joined since the last visit stands in its row from the first frame. The page
    /// reads it once more itself.
    pub(crate) fn read_group_ahead(&mut self, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        let Some(kept) = checks.mesh.shown.as_ref().filter(|_| !checks.open) else {
            return;
        };
        let own = kept.own.clone();
        let turn = checks.mesh.begin_ahead();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let Ok(answer) = status(true).await else {
                return;
            };
            let now = executor.spawn(async move { Shown::new(answer, own).to_keep() });
            let now = now.await;
            let _ = this.update(cx, |app, _| {
                let checks = &mut app.native_sidebar.checks;
                if !checks.open {
                    checks.mesh.end_ahead(turn, now);
                }
            });
        })
        .detach();
    }

    /// Reads the mesh now and every few seconds while Devices is open.
    pub(super) fn poll_mesh(&mut self, cx: &mut Context<Self>) {
        static PAGES: AtomicU64 = AtomicU64::new(0);
        if self.native_sidebar.checks.mesh.polling.is_some() {
            return;
        }
        let page = Some(PAGES.fetch_add(1, Ordering::Relaxed));
        self.native_sidebar.checks.mesh.polling = page;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // The app's own side changes only with its actions, which read it again themselves.
            let mut own = executor.spawn(async { read_own() }).await;
            let mut opened = true;
            loop {
                let mut answer = status(true).await;
                let known = this.update(cx, |app, _| app.native_sidebar.checks.mesh.shown.clone());
                let known = known.ok().flatten();
                // A key that couldn't be read is tried again each time the page opens, not on
                // every look: the key store may ask the user.
                let readable = std::mem::take(&mut opened)
                    && own.is_ok()
                    && known.as_ref().is_some_and(|known| known.own.is_err());
                if let Some(known) = known.as_ref().filter(|_| !readable) {
                    own = known.own.clone();
                }
                let mut told = false;
                if let (Ok(now), Ok(mine)) = (&answer, &own)
                    && off_differs(now, &mine.note)
                {
                    say_off(now, &executor, true).await;
                    told = true;
                    own = executor.spawn(async { read_own() }).await;
                    answer = status(true).await;
                }
                let answered = answer.is_ok();
                let fresh = match answer {
                    Ok(answer)
                        if readable
                            || told
                            || known
                                .as_ref()
                                .is_none_or(|known| known.stale || known.status != answer) =>
                    {
                        let own = own.clone();
                        Some(executor.spawn(async move { Shown::new(answer, own) }).await)
                    }
                    Err(_) => known.map(|known| Shown {
                        stale: true,
                        ..known
                    }),
                    _ => None,
                };
                let open = this.update(cx, |app, cx| {
                    let checks = &mut app.native_sidebar.checks;
                    if checks.mesh.polling != page {
                        return false;
                    }
                    if !checks.mesh.busy
                        && let Some(fresh) = fresh
                    {
                        checks.mesh.show(fresh);
                        cx.notify();
                    } else if answered {
                        checks.mesh.old = false;
                    }
                    if !checks.open {
                        checks.mesh.polling = None;
                    }
                    checks.open
                });
                if !matches!(open, Ok(true)) {
                    return;
                }
                executor.timer(Duration::from_secs(5)).await;
            }
        })
        .detach();
    }

    pub(super) fn mesh_action(&mut self, op: Operation, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.mesh;
        if std::mem::replace(&mut panel.busy, true) {
            return;
        }
        panel.notice.clear();
        panel.told.clear();
        let confirmed = matches!(op, Operation::UseThisMesh(_));
        let removing = matches!(op, Operation::Remove(_));
        let adding = matches!(op, Operation::Add(..));
        if matches!(op, Operation::Easy(_)) {
            self.main_card.easy.said_elsewhere();
        }
        let shown = panel.shown.clone().filter(|_| !panel.old);
        let executor = cx.background_executor().clone();
        let pressed = Instant::now();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = async {
                let shown = match shown {
                    Some(shown) => shown,
                    None => look(&executor, false).await?,
                };
                if let Operation::Local(mut params) = op {
                    // Needs no key, so it also works when the key store doesn't.
                    params["expected"] = json!(shown.server());
                    return call(None, "this computer", params)
                        .await
                        .map(|_| Done::Said(String::new()));
                }
                let mut change = Change::new(shown, &executor, false).await?;
                change.began = pressed;
                if let Operation::Add(_, _, _, Some(easy)) = &op {
                    change = change.with_easy(*easy).await?;
                }
                change.run(op).await
            }
            .await;
            let answer = look(&executor, false).await;
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                panel.busy = false;
                let went = result.as_ref().map(|_| ()).map_err(String::clone);
                let came = adding && matches!(result, Ok(Done::Said(_)));
                // Before the notice, which can be about one that is in.
                if let Ok(answer) = answer {
                    panel.show(answer);
                }
                match result {
                    Ok(Done::Said(done)) => {
                        panel.notice = done;
                        panel.ask = None;
                    }
                    // The dialog says so now, and its button does it.
                    Ok(Done::Asks(left, easy_off)) => {
                        if let Some(Ask::Add(_, _, leaves, easy)) = &mut panel.ask {
                            *leaves = Some(left);
                            if let Some(off) = easy_off {
                                *easy = easy.starts_off(off);
                            }
                        }
                    }
                    Err(error) => panel.notice = error,
                }
                if removing {
                    app.left_the_group(went, cx);
                }
                if came {
                    // The map shows its connection as checked too.
                    app.recheck_remote_after_pairing(cx);
                }
                if confirmed {
                    let targets = app.collect_pair_remote_targets();
                    Self::finish_joins(targets, false, vec![], cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
