//! The mesh on the Devices page: what this app read and checked itself, and the owner's changes.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (W769, W731): a computer is added to the mesh, not connected to each other computer: one
//! approval on one computer, and it reaches every other one. Nothing joins until it is clicked.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! The app opens the records gxserver holds and checks them itself, shows only that, and writes
//! and signs the one record a click means. gxserver only adds how each computer is doing. The
//! first version had gxserver write the change and keep the waiting computers; its review showed
//! that a program that took over gxserver could then get its own computer approved. Which mesh is
//! the user's is theirs to say too, with its computers in view: the next version took the first
//! one gxserver showed when a computer was paired, and added that computer to it.
use super::*;
use crate::app::{
    gx_store::gx_rpc_with_timeout,
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::mesh_sign::{MeshNote, MeshSigner, Wanted, change_mesh_note, mesh_note},
};
use ghostex_gx_protocol::approval::APPROVAL_ID_PARAM;
use ghostex_pair_route::mesh::{
    Access, Bundle, Listed, Member, MemberId, Mesh, NEW_MEMBER_ACCESS_ON, Record,
};
use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) type Target = Option<GpuiRemoteGxserverRequestTarget>;

/// Held from the last look at whether a computer is still wanted until it is in, and while one is
/// taken off that list or out of the mesh: "Don’t add" and a removal either come first, or say
/// that they came too late.
static ADDING: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);

#[derive(Default)]
pub(super) struct Panel {
    pub(super) busy: bool,
    /// Which open Devices page is reading the mesh. A page opened again gets a number of its own.
    polling: Option<u64>,
    pub(super) shown: Option<Shown>,
    pub(super) notice: String,
    /// The question on the screen (mesh_dialog.rs).
    pub(super) ask: Option<Ask>,
    pub(super) focus: Option<gpui::FocusHandle>,
}

/// What the page's dialog asks before anything is signed.
#[derive(Clone)]
pub(super) enum Ask {
    /// Add it to the mesh, with its Agent access switch.
    Add(Candidate, bool),
    Remove(MemberId),
    StartAgain,
}

/// A saved computer that isn't in the mesh.
#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) server: String,
    pub(super) name: String,
    pub(super) target: Target,
}

#[derive(Clone)]
pub(super) enum Operation {
    Add(Candidate, bool),
    /// A computer that was to join when it connects doesn't have to any more.
    Forget(String),
    Remove(MemberId),
    Access(MemberId, bool),
    Hub(MemberId),
    /// This app didn't start the mesh shown: the user says it is theirs.
    UseThisMesh(String),
    /// A step only this computer's gxserver takes: nothing is signed.
    Local(Value),
}

/// This app's own side: its key and what it remembers.
#[derive(Clone)]
struct Own {
    key: String,
    note: MeshNote,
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
    own: Result<Own, String>,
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

const CHANGED: &str = "Your mesh just changed. Try again.";
const UNCONFIRMED: &str = "Answer “Are these all your computers?” in Settings › Devices first.";
/// How gxserver's refusal starts (server/src/connected_computers/mesh/manage.rs).
const NOT_OWNER: &str = "Only a signed-in owner";
/// `owner_security::owner_refusal`, whose next sentence speaks of pairing codes.
const ASK_EXPIRED: &str = "The approval request expired.";
const NOT_FROM_HERE: &str =
    "This computer can’t change the mesh. Use Settings › Devices on another computer in it.";

fn now_ms() -> u64 {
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

async fn call(target: Target, name: &str, mut params: Value) -> Result<Value, String> {
    params["version"] = json!(1);
    let elsewhere = target.is_some();
    gx_rpc_with_timeout(target, "/api/computerMesh", params, Duration::from_secs(20))
        .await
        .map_err(|e| {
            if too_old(e.code.as_deref(), &e.message) {
                format!("Update Ghostex on {name} to add it to your mesh.")
            } else if let Some(approve) = crate::app::link_computers::approval_first(&e.message) {
                approve
            } else if e.message.starts_with(ASK_EXPIRED) {
                format!("No answer on {name}. Try again.")
            } else if elsewhere && e.message.starts_with(NOT_OWNER) {
                // Nobody owns that computer yet, or this app's ask is only now on its way there.
                format!("Open Ghostex on {name} and allow this computer.")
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
    let status = status(background).await?;
    Ok(executor
        .spawn(async move { Shown::new(status, read_own()) })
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
    shown: Shown,
    signer: MeshSigner,
    executor: gpui::BackgroundExecutor,
    background: bool,
    pub(super) card: Option<Card>,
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
        })
    }

    async fn note(
        &self,
        change: impl FnOnce(&mut MeshNote) + Send + 'static,
    ) -> Result<MeshNote, String> {
        self.executor
            .spawn(async move { change_mesh_note(change) })
            .await
    }

    async fn local(&self, mut params: Value) -> Result<Value, String> {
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

    /// Signs `records` and has gxserver take them. Returns the mesh with them in it.
    async fn apply(&self, mesh: &Mesh, records: &[Record]) -> Result<Mesh, String> {
        let bundle = self.signer.sign(records)?;
        let mut after = mesh.clone();
        after.merge(&bundle);
        if !bundle.records.iter().all(|record| after.holds(record)) {
            return Err(CHANGED.into());
        }
        let mut params = json!({"action":"apply","bundle":bundle});
        match &self.card {
            None => self.local(params).await?,
            Some(card) => {
                params["expected"] = json!(card.server);
                params[APPROVAL_ID_PARAM] = json!(card.id);
                call(card.target.clone(), &card.name, params).await?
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
        self.local(json!({"action":"join","bundle":bundle,"nonce":ready["nonce"]}))
            .await?;
        Ok((Arc::new(mesh), me))
    }

    /// `wish` is the earlier click this finishes, when it isn't a click now.
    async fn add(
        &self,
        new: &Candidate,
        on: bool,
        wish: Option<&Wanted>,
    ) -> Result<String, String> {
        // The new one with those already in the mesh, or with this one in a new mesh.
        let others = self.shown.mesh.iter().flat_map(|mesh| mesh.members());
        let others = others.filter(|m| m.member.end.server_id != new.server);
        let computers = others.count().max(1) + 1;
        let there = async |mut params: Value| {
            params["expected"] = json!(new.server);
            params["background"] = json!(self.background);
            call(new.target.clone(), &new.name, params)
                .await
                .map_err(|error| with_count(error, computers))
        };
        let (server, done) = (new.server.clone(), wish.cloned());
        let settled = async || {
            self.note(move |note| {
                note.wanted.retain(|w| match &done {
                    Some(done) => w != done,
                    None => w.server != server,
                });
            })
            .await
            .map(drop)
        };
        // Ask the new computer first: nothing here changes when it can't join.
        let ready = there(json!({"action":"prepare"})).await?;
        let member = member_from(&ready, &new.server)?;
        let known: Vec<&Listed> = self
            .shown
            .mesh
            .iter()
            .flat_map(|mesh| mesh.members())
            .filter(|m| m.member.end.server_id == new.server)
            .collect();
        // It says so itself; believing it signs nothing.
        if let Some(theirs) = ready["mesh"].as_str() {
            if self.shown.mesh.as_ref().is_none_or(|m| m.id() != theirs) {
                return Err(format!(
                    "{} is already in a mesh. Open Settings › Devices on it and add this computer there, or remove it from that mesh first.",
                    new.name
                ));
            }
            if !known.is_empty() {
                settled().await?;
                return Ok(String::new());
            }
        }
        // One that lost its place (a reset) gets a new one and keeps its switch.
        let on = if known.is_empty() {
            on
        } else {
            known.iter().all(|m| m.access == Access::On)
        };
        let adding = ADDING.lock().await;
        // Cancelled, or chosen anew, while the other computer was being asked.
        if let Some(wish) = wish
            && !self.note(|_| {}).await?.wanted.contains(wish)
        {
            return Ok(String::new());
        }
        let (mesh, me) = match self.shown.mesh {
            Some(_) => self.mine().await?,
            None => self
                .start(on)
                .await
                .map_err(|error| with_count(error, computers))?,
        };
        let records = mesh
            .add(&me, member, on, now_ms())
            .map_err(|error| error.to_string())?;
        let after = self.apply(&mesh, &records).await?;
        drop(adding);
        there(json!({"action":"join","bundle":after.bundle(),"nonce":ready["nonce"]}))
            .await
            .map_err(|error| {
                log::warn!("a computer added to the mesh didn't join: {error}");
                format!("{} didn’t join. Remove it, then add it again.", new.name)
            })?;
        settled().await?;
        Ok(String::new())
    }

    /// Remembers to add `new` when it connects, and once the user says the mesh is theirs.
    async fn want(&self, new: &Candidate, on: bool) -> Result<String, String> {
        let unconfirmed = self.shown.unconfirmed();
        if self.shown.mesh.is_some() && !unconfirmed {
            self.mine().await?;
        }
        let want = Wanted {
            server: new.server.clone(),
            name: new.name.chars().take(80).collect(),
            on,
            removed: times_removed(self.shown.mesh.as_deref(), &new.server),
            mesh: self.shown.mesh.as_ref().map(|mesh| mesh.id().to_owned()),
        };
        self.note(move |note| {
            note.wanted.retain(|w| w.server != want.server);
            note.wanted.push(want);
        })
        .await?;
        if unconfirmed {
            return Err(UNCONFIRMED.into());
        }
        Ok(String::new())
    }

    pub(super) async fn run(&self, op: Operation) -> Result<String, String> {
        match &op {
            Operation::Local(_) => return Err(CHANGED.into()),
            Operation::Add(new, on) if new.target.is_none() => return self.want(new, *on).await,
            Operation::Add(new, on) => return self.add(new, *on, None).await,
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
                    return Ok(format!(
                        "{} was already added. To take it out, choose Remove from mesh… in its ⋯ menu.",
                        m.member.end.name
                    ));
                }
            }
            // The one whose computers were on the screen, whatever gxserver shows since.
            Operation::UseThisMesh(id) => {
                let id = id.clone();
                self.note(move |note| {
                    // What was wished for another mesh isn't wished for this one.
                    note.wanted
                        .retain(|w| w.mesh.as_ref().is_none_or(|mesh| *mesh == id));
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
                self.apply(&mesh, &records_for(&mesh, &me, &op)?).await?;
                let left = who == &me;
                self.note(move |note| {
                    if left {
                        *note = MeshNote::default();
                    } else {
                        note.wanted.retain(|w| w.server != server);
                    }
                })
                .await?;
            }
            Operation::Access(..) | Operation::Hub(_) => {
                let (mesh, me) = self.mine().await?;
                self.apply(&mesh, &records_for(&mesh, &me, &op)?).await?;
            }
        }
        Ok(String::new())
    }
}

/// A computer's answer to "prepare", as the member it becomes.
fn member_from(ready: &Value, server: &str) -> Result<Member, String> {
    let member = Member {
        end: serde_json::from_value(ready["end"].clone()).map_err(|_| CHANGED.to_owned())?,
        owner_key: ready["ownerKey"].as_str().map(str::to_owned),
    };
    if member.end.server_id != server {
        return Err("That computer answered as a different one. Check it in Devices.".into());
    }
    Ok(member)
}

impl GhostexGpuiApp {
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
                let answer = status(true).await;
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
                let fresh = match answer {
                    Ok(answer)
                        if readable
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
                        checks.mesh.shown = Some(fresh);
                        cx.notify();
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
        let confirmed = matches!(op, Operation::UseThisMesh(_));
        let shown = panel.shown.clone();
        let executor = cx.background_executor().clone();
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
                        .map(|_| String::new());
                }
                Change::new(shown, &executor, false).await?.run(op).await
            }
            .await;
            let answer = look(&executor, false).await;
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                panel.busy = false;
                match result {
                    Ok(done) => {
                        panel.notice = done;
                        panel.ask = None;
                    }
                    Err(error) => panel.notice = error,
                }
                if let Ok(answer) = answer {
                    panel.shown = Some(answer);
                }
                if confirmed {
                    let targets = app.collect_pair_remote_targets();
                    Self::finish_wanted_joins(targets, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds the computers the owner chose while they were away, now that some connected.
    pub(super) fn finish_wanted_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        cx: &mut Context<Self>,
    ) {
        static ONE_AT_A_TIME: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _one = ONE_AT_A_TIME.lock().await;
            let note = executor.spawn(async { mesh_note() }).await;
            let mut touched = false;
            for want in note.map(|note| note.wanted).unwrap_or_default() {
                let Some((server, target)) =
                    targets.iter().find(|(id, _)| *id == want.server).cloned()
                else {
                    continue;
                };
                let new = Candidate {
                    server,
                    name: want.name.clone(),
                    target: Some(target),
                };
                touched = true;
                let done: Result<(), String> = async {
                    let shown = look(&executor, true).await?;
                    let change = Change::new(shown, &executor, true).await?;
                    if !want.is_for(change.shown.mesh.as_ref().map(|mesh| mesh.id())) {
                        return Ok(());
                    }
                    // Removed since: the later click counts.
                    if times_removed(change.shown.mesh.as_deref(), &want.server) > want.removed {
                        return change
                            .note(move |note| note.wanted.retain(|w| w != &want))
                            .await
                            .map(drop);
                    }
                    change.add(&new, want.on, Some(&want)).await.map(drop)
                }
                .await;
                // It stays wanted when it fails, and the page says why.
                if let Err(error) = done {
                    log::warn!("could not finish adding a computer to the mesh: {error}");
                    let _ = this.update(cx, |app, _| {
                        app.native_sidebar.checks.mesh.notice = error;
                    });
                }
            }
            if !touched {
                return;
            }
            let answer = look(&executor, true).await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(answer) = answer {
                    app.native_sidebar.checks.mesh.shown = Some(answer);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The computer `machine_id` was just paired with "Add it to your mesh" on.
    pub(crate) fn join_mesh_after_pairing(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        let machine_id = machine_id.to_owned();
        let name = crate::app::connect_computer_lifecycle::saved_machine_name(&machine_id);
        cx.spawn(async move |this, cx| {
            // Its server id comes with its first registration, moments after it connects.
            for _ in 0..60 {
                let found = this
                    .update(cx, |app, _| {
                        app.collect_pair_remote_targets()
                            .into_iter()
                            .find(|(server, target)| {
                                target.machine_id == machine_id && !server.is_empty()
                            })
                    })
                    .ok()
                    .flatten();
                if let Some((server, target)) = found {
                    let executor = cx.background_executor().clone();
                    let new = Candidate {
                        server: server.clone(),
                        name,
                        target: None,
                    };
                    let wanted: Result<String, String> = async {
                        let shown = look(&executor, false).await?;
                        // Nobody was shown its switch here, so one that was removed or shut off
                        // comes back with it off. A computer that is still in keeps its switch.
                        let shut = times_removed(shown.mesh.as_deref(), &server) > 0
                            || shown.status["blocked"]
                                .as_array()
                                .is_some_and(|all| all.iter().any(|b| b["serverId"] == *server));
                        let change = Change::new(shown, &executor, false).await?;
                        change.want(&new, NEW_MEMBER_ACCESS_ON && !shut).await
                    }
                    .await;
                    let _ = this.update(cx, |app, cx| match wanted {
                        Ok(_) => Self::finish_wanted_joins(vec![(server, target)], cx),
                        // The pairing window is closed by now.
                        Err(error) => {
                            app.dispatch_gpui_workspace_action_toast(
                                "warning",
                                "Not in your mesh yet",
                                &error,
                                cx,
                            );
                            app.native_sidebar.checks.mesh.notice = error;
                        }
                    });
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
