//! A phone that uses all of the user's computers, on this app's side: what Approve on its pairing
//! card also lets it use, and the signature that does it (CDXC:RemotePairing 2026-12-26 DECISION
//! in packages/pair-route/src/phones.rs).
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! "One approval for all": the pairing card names the other computers, and once its Approve was
//! pressed the phone asks for them by itself (server/src/connected_computers/mesh/requests.rs).
//! That ask is signed without a second card only for the very phone key on that card, only if the
//! line was on the screen, and only for the computers it named. Anything else gets a card of its
//! own with a PIN: a phone paired before, one let in from another phone or the terminal, or
//! computers that came in meanwhile.
use super::mesh::{Change, Shown, look, now_ms};
use super::mesh_card::names;
use super::*;
use ghostex_gx_protocol::{
    approval::{ApprovalRequest, MeshChange},
    plain_ask::pairing_phone,
};
use ghostex_pair_route::{
    mesh::{Access, Mesh, Signed},
    phones::{Card, LetIn, Phone, Phones},
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// How long after its Approve a phone's own ask still belongs to it.
const ASKS_WITHIN: Duration = Duration::from_secs(10 * 60);
/// The longest a pairing card waits to know the others.
const READS_FOR: Duration = Duration::from_secs(3);
const NOT_THAT_PHONE: &str =
    "The phone’s details changed after it asked. Ask again from the phone.";

/// What a phone's pairing card says about the other computers.
struct Line {
    text: String,
    phone: String,
    /// The id of the key the phone pairs with.
    key: String,
    servers: Vec<String>,
    drawn: bool,
    approved: Option<Instant>,
}

/// By approval request. Without a line: it is being read, or there is nothing to say.
static LINES: LazyLock<Mutex<HashMap<String, Option<Line>>>> = LazyLock::new(Default::default);

fn lines() -> MutexGuard<'static, HashMap<String, Option<Line>>> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether what `request`'s card says about the others still has to be read.
pub(crate) fn has_to_read(request: &ApprovalRequest) -> bool {
    pairing_phone(request).is_some()
        && request.asking_key.is_some()
        && !lines().contains_key(&request.id)
}

/// Reads it. Returns whether the request still waits.
pub(crate) async fn read(executor: &gpui::BackgroundExecutor, request: &ApprovalRequest) -> bool {
    lines().insert(request.id.clone(), None);
    let looked = {
        let looks = std::pin::pin!(look(executor, true));
        let timer = std::pin::pin!(executor.timer(READS_FOR));
        match futures::future::select(looks, timer).await {
            futures::future::Either::Left((shown, _)) => shown.ok(),
            futures::future::Either::Right(_) => None,
        }
    };
    let line = looked.and_then(|shown| line(&shown, request));
    match lines().get_mut(&request.id) {
        Some(read) => {
            *read = line;
            true
        }
        None => false,
    }
}

/// `request` ended without an Approve.
pub(crate) fn forget(id: &str) {
    lines().remove(id);
}

fn line(shown: &Shown, request: &ApprovalRequest) -> Option<Line> {
    if !shown.may_change() || shown.status["phones"]["takes"] != true {
        return None;
    }
    let mesh = shown.mesh.as_ref()?;
    let others = mesh.members().iter().filter(|m| {
        m.member.end.server_id != shown.server() && m.access == Access::On && !m.doubled
    });
    let (servers, called): (Vec<String>, Vec<String>) = others
        .map(|m| (m.member.end.server_id.clone(), m.member.end.name.clone()))
        .unzip();
    (!servers.is_empty()).then_some(())?;
    Some(Line {
        text: ghostex_i18n::tr_args(
            "It can also use {names}, and computers you add later.",
            &[("names", &names(&called))],
        ),
        phone: pairing_phone(request)?,
        key: request.asking_key.clone()?,
        servers,
        drawn: false,
        approved: None,
    })
}

/// The line for the card of the request `id`, as it is drawn.
pub(crate) fn drawn(id: &str) -> Option<String> {
    let mut lines = lines();
    let line = lines.get_mut(id)?.as_mut()?;
    line.drawn = true;
    Some(line.text.clone())
}

/// The user pressed Approve on `request`'s card in this app.
pub(super) fn note_approved(request: &ApprovalRequest) {
    let mut lines = lines();
    lines.retain(|_, line| {
        let at = line.as_ref().and_then(|line| line.approved);
        at.is_none_or(|at| at.elapsed() < ASKS_WITHIN)
    });
    if let Some(Some(line)) = lines.get_mut(&request.id).filter(|line| {
        line.as_ref()
            .is_some_and(|line| line.drawn && request.asking_key.as_ref() == Some(&line.key))
    }) {
        line.approved = Some(Instant::now());
    }
}

/// The computers a pairing card named for the phone that makes `request` now, if its Approve was
/// pressed here just before. It counts once.
pub(crate) fn already_approved(request: &ApprovalRequest) -> Option<Vec<String>> {
    let asked = request.mesh_change.as_ref()?;
    asked.phone_key.as_ref()?;
    let mut lines = lines();
    let found = lines.iter().find_map(|(id, line)| {
        let line = line.as_ref()?;
        let same = request.asking_key.as_ref() == Some(&line.key)
            && line.phone == ghostex_gx_protocol::plain_ask::one_line(&asked.phone)
            && line.approved?.elapsed() < ASKS_WITHIN;
        same.then(|| id.clone())
    })?;
    lines.remove(&found)?.map(|line| line.servers)
}

/// Whether every computer in `mesh` that phones may use is `server` or one of `named`.
pub(super) fn only_named(mesh: &Mesh, server: &str, named: &[String]) -> bool {
    mesh.members().iter().all(|m| {
        let id = &m.member.end.server_id;
        id == server || m.access != Access::On || named.contains(id)
    })
}

/// The card `asked` is about in `status`, the answer of this computer, for a phone whose pairing
/// card was approved here just before: its key was on that one.
fn card(status: &Value, asked: &MeshChange, request: &ApprovalRequest) -> Option<Signed> {
    let key = asked.phone_key.as_deref()?;
    let signed: Signed = serde_json::from_value(status["phones"]["cards"][key].clone()).ok()?;
    is_from(&signed, asked, request).then_some(signed)
}

/// Whether `signed` is the card of the phone that asks, with the name on the screen.
pub(super) fn is_from(signed: &Signed, asked: &MeshChange, request: &ApprovalRequest) -> bool {
    let Ok(card) = Card::open(signed) else {
        return false;
    };
    let id = base64_key(&card.device_key).map(|key| hex::encode(&Sha256::digest(key)[..16]));
    asked.phone_key.as_ref() == Some(&card.device_key)
        && card.name == asked.phone
        && id.is_some()
        && request.asking_key == id
}

fn base64_key(key: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(key).ok()
}

impl Shown {
    fn phones(&self) -> Phones {
        let all = serde_json::from_value::<Phones>(self.status["phones"]["all"].clone());
        match (&self.mesh, all) {
            (Some(mesh), Ok(all)) => all.checked(mesh),
            _ => Phones::default(),
        }
    }

    /// The names of the phones that are in on the word of the computer `id`.
    pub(super) fn phones_let_in_by(&self, id: &str) -> Vec<String> {
        let phones = self.phones();
        let its = |phone: &Phone| phone.let_in().is_some_and(|let_in| let_in.by == id);
        let live = phones.live().filter(|(phone, _)| its(phone));
        live.map(|(_, card)| card.name).collect()
    }

    /// The names of the phones that may use all of the computers.
    pub(super) fn live_phones(&self) -> Vec<String> {
        self.phones().live().map(|(_, card)| card.name).collect()
    }

    /// The phones that wait for a click here, each with its approval.
    pub(super) fn phones_that_wait(&self) -> Vec<(String, String)> {
        let waiting = self.status["phones"]["waiting"].as_array();
        let waits = |id: &String| waiting.is_some_and(|all| all.iter().any(|one| one == id));
        let phones = self.phones();
        let live = phones.live().map(|(phone, card)| (card.name, phone.id()));
        live.filter(|(_, id)| waits(id)).collect()
    }

    /// The names of the phones that are out while this computer still has their key.
    pub(super) fn phones_that_left(&self) -> Vec<String> {
        let left = self.status["phones"]["lines"].as_object();
        let names = left.into_iter().flat_map(|left| left.values());
        names
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    }
}

impl Change {
    /// Signs that the phone `asked` is about may use all of the computers. `just_paired`: its
    /// pairing card stands for this, too. Otherwise its own card showed a PIN.
    pub(super) async fn let_phone_in(
        &self,
        asked: &MeshChange,
        request: &ApprovalRequest,
        just_paired: bool,
    ) -> Result<(), String> {
        let (mesh, me) = self.mine().await?;
        let there = match self.card.as_ref().and_then(|card| card.target.clone()) {
            None => self.shown.status.clone(),
            target => super::mesh::call(target, &asked.name, json!({"action":"status"})).await?,
        };
        let card = if just_paired {
            card(&there, asked, request)
        } else {
            let machine = self.card.as_ref().and_then(|card| card.target.as_ref());
            super::phone_check::checked(machine.map(|target| target.machine_id.as_str()), request)
        };
        let card = card.ok_or(NOT_THAT_PHONE)?;
        let mut known = Phones::default();
        for status in [&there, &self.shown.status] {
            if let Ok(phones) = serde_json::from_value(status["phones"]["all"].clone()) {
                known.merge(&phones, &mesh);
            }
        }
        let let_in = LetIn::new(&mesh, &me, &card, &known, now_ms()).map_err(|e| e.to_string())?;
        let let_in = self.signer.sign_let_in(&let_in)?;
        let phones = Phones::one(Phone::new(card, let_in));
        self.send_phones(&mesh, phones).await
    }
}
