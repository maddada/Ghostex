//! The PIN on the card of a phone that asks to use all of the user's computers, on this app's side.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! The ask, the phone's card and everything the phone says come through a computer that may be the
//! one that lies (`phone_ask_commit_input` in packages/gx-protocol/src/pairing.rs). So this app
//! gives its own value only for a hash it has already, once per ask and [`MOST`] times in a while,
//! works the PIN out itself, and later signs the very card that PIN was made from. A PIN gxserver
//! puts on the ask is never shown.
//! SEE-ALSO: server/src/connected_computers/mesh/requests.rs, the phone's src/machines/phoneAsk.ts.
use super::mesh::{call, now_ms};
use super::mesh_phones::is_from;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use ghostex_gx_protocol::{
    approval::{ApprovalRequest, MeshChange, MeshChangeKind},
    pairing::{
        is_phone_ask_value, pairing_match_pin, phone_ask_commit_input, phone_ask_pin_input,
        short_pairing_pin,
    },
};
use ghostex_pair_route::mesh::Signed;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// So many asks get a value of this app within [`WITHIN`]: each is one guess for a computer that
/// lies.
const MOST: usize = 5;
const WITHIN: Duration = Duration::from_secs(10 * 60);
const AGAIN: Duration = Duration::from_secs(1);
/// The head start of an app that is in front: the user is at that computer.
const NOT_IN_FRONT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Checks {
    /// By approval request. The card and its PIN once the phone said its value.
    asks: HashMap<String, Option<(Signed, String)>>,
    given: Vec<Instant>,
}

static CHECKS: LazyLock<Mutex<Checks>> = LazyLock::new(Default::default);

fn checks() -> MutexGuard<'static, Checks> {
    CHECKS.lock().unwrap_or_else(|e| e.into_inner())
}

fn phone_ask(request: &ApprovalRequest) -> Option<&MeshChange> {
    let asked = request.mesh_change.as_ref()?;
    (asked.change == MeshChangeKind::Phone).then_some(asked)
}

/// Whether `request` needs a PIN from [`with_pin`] before its card may show.
pub(crate) fn needs_pin(request: &ApprovalRequest) -> bool {
    phone_ask(request).is_some() && checked(request).is_none()
}

/// The card to sign for `request`: the one whose PIN is on the screen.
pub(super) fn checked(request: &ApprovalRequest) -> Option<Signed> {
    match checks().asks.get(&request.id) {
        Some(Some((card, pin))) if request.shown_pin() == Some(pin.as_str()) => Some(card.clone()),
        _ => None,
    }
}

/// `request` with the PIN the phone shows, once both sides gave their values. `None` when another
/// app does it, when it ended first, or while an earlier call still waits.
pub(crate) async fn with_pin(
    executor: &gpui::BackgroundExecutor,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    in_front: bool,
    request: ApprovalRequest,
) -> Option<ApprovalRequest> {
    let commit = phone_ask(&request)?.check.as_ref()?.commit.clone();
    {
        let mut checks = checks();
        if let Some(known) = checks.asks.get(&request.id) {
            let (_, pin) = known.as_ref()?;
            return Some(shows(request.clone(), pin));
        }
        checks.asks.insert(request.id.clone(), None);
    }
    if !in_front {
        executor.timer(NOT_IN_FRONT).await;
    }
    let random = value()?;
    let app = crate::app::owner_security::this_computer_name();
    while now_ms() < request.expires_at_ms {
        let params = json!({"action":"phoneCheck","id":request.id,"random":random,"app":app});
        match call(target.clone(), "that computer", params).await {
            Ok(answer) if answer["state"] != "waits" => return None,
            Ok(answer) if answer["random"].is_string() => {
                let Some((card, pin)) = check(&request, &commit, &random, &answer) else {
                    log::warn!("a phone's ask did not match what it began with");
                    return None;
                };
                let shown = shows(request.clone(), &pin);
                checks().asks.insert(request.id.clone(), Some((card, pin)));
                return Some(shown);
            }
            // The phone hasn't answered yet, or that computer is away for a moment.
            _ => executor.timer(AGAIN).await,
        }
    }
    None
}

/// This app's value for one ask.
fn value() -> Option<String> {
    let mut checks = checks();
    checks.given.retain(|at| at.elapsed() < WITHIN);
    if checks.given.len() >= MOST {
        log::warn!("too many phones asked to use all computers in a short time");
        return None;
    }
    checks.given.push(Instant::now());
    let mut bytes = [0_u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).ok()?;
    Some(hex::encode(bytes))
}

/// The card and the PIN of `answer`, if it is what the phone's hash promised before this app's
/// value was out.
fn check(
    request: &ApprovalRequest,
    commit: &str,
    random: &str,
    answer: &Value,
) -> Option<(Signed, String)> {
    let theirs = answer["random"]
        .as_str()
        .filter(|v| is_phone_ask_value(v))?;
    let card: Signed = serde_json::from_value(answer["card"].clone()).ok()?;
    let promised = hex::encode(Sha256::digest(phone_ask_commit_input(&card.body, theirs)));
    if promised != commit || !is_from(&card, phone_ask(request)?, request) {
        return None;
    }
    let pin = pairing_match_pin(&Sha256::digest(phone_ask_pin_input(
        &card.body, theirs, random,
    )));
    Some((card, pin))
}

fn shows(mut request: ApprovalRequest, pin: &str) -> ApprovalRequest {
    request.pin = Some(short_pairing_pin(pin).to_owned());
    request.full_pin = Some(pin.to_owned());
    request
}
