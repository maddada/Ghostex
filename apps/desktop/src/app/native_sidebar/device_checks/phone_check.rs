//! The PIN on the card of a phone that asks to use all of the user's computers, on this app's side.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! The ask, the phone's card and everything the phone says come through a computer that may be the
//! one that lies (`phone_ask_commit_input` in packages/gx-protocol/src/pairing.rs). So this app
//! gives its own value only for a hash it has already, once per ask and [`MOST`] times in a while,
//! works the PIN out itself, and later signs the very card that PIN was made from. What gxserver
//! says about an ask it already began changes nothing: the card on the screen stays the first one,
//! with this app's PIN, and only a click on that card signs (never an Inbox row, whose words
//! gxserver wrote).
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
    plain_ask::{one_line, plain_ask},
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
/// How long an ask waits, by this computer's own clock.
const WITHIN: Duration = Duration::from_secs(10 * 60);
const AGAIN: Duration = Duration::from_secs(1);
/// The head start of an app that is in front: the user is at that computer.
const NOT_IN_FRONT: Duration = Duration::from_secs(5);

/// The computer the ask came from (none: this one), and the ask's id.
type Key = (Option<String>, String);

struct Ask {
    since: Instant,
    /// The card to sign and the ask as its own card shows it, once the phone said its value.
    checked: Option<(Signed, ApprovalRequest)>,
}

#[derive(Default)]
struct Checks {
    asks: HashMap<Key, Ask>,
    given: Vec<Instant>,
}

static CHECKS: LazyLock<Mutex<Checks>> = LazyLock::new(Default::default);

fn checks() -> MutexGuard<'static, Checks> {
    let mut checks = CHECKS.lock().unwrap_or_else(|e| e.into_inner());
    checks.asks.retain(|_, ask| ask.since.elapsed() < WITHIN);
    checks.given.retain(|at| at.elapsed() < WITHIN);
    checks
}

fn key(machine: Option<&str>, request: &ApprovalRequest) -> Key {
    (machine.map(str::to_owned), request.id.clone())
}

fn phone_ask(request: &ApprovalRequest) -> Option<&MeshChange> {
    let asked = request.mesh_change.as_ref()?;
    (asked.change == MeshChangeKind::Phone).then_some(asked)
}

/// Whether `request` is a phone's ask to use all computers: only its own card may say yes.
pub(crate) fn is_phone_ask(request: &ApprovalRequest) -> bool {
    phone_ask(request).is_some()
}

/// Whether `request` has to go through [`with_pin`] before its card may show.
pub(crate) fn needs_pin(machine: Option<&str>, request: &ApprovalRequest) -> bool {
    is_phone_ask(request) && checked(machine, request).is_none()
}

/// The card to sign for `request`, if that is exactly what its card showed.
pub(super) fn checked(machine: Option<&str>, request: &ApprovalRequest) -> Option<Signed> {
    let checks = checks();
    let (card, shown) = checks.asks.get(&key(machine, request))?.checked.as_ref()?;
    (shown == request && is_from(card, phone_ask(shown)?, shown)).then(|| card.clone())
}

/// The ask `request` ended.
pub(crate) fn forget(machine: Option<&str>, request: &ApprovalRequest) {
    checks().asks.remove(&key(machine, request));
}

/// What the app shows for such an ask.
pub(crate) enum Shows {
    Card(ApprovalRequest),
    /// Why there is no card here.
    Notice(String),
    /// It ended, or an earlier call still waits.
    Nothing,
}

/// `request` as its card shows it, with the PIN the phone shows, once both sides gave their values.
pub(crate) async fn with_pin(
    executor: &gpui::BackgroundExecutor,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    machine: Option<&str>,
    in_front: bool,
    request: &ApprovalRequest,
) -> Shows {
    let shows = exchange(executor, target, machine, in_front, request).await;
    if let Shows::Notice(_) = shows {
        // The user may try again from the Inbox. That takes another value.
        forget(machine, request);
    }
    shows
}

async fn exchange(
    executor: &gpui::BackgroundExecutor,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    machine: Option<&str>,
    in_front: bool,
    request: &ApprovalRequest,
) -> Shows {
    let Some(check) = phone_ask(request).and_then(|asked| asked.check.as_ref()) else {
        return Shows::Nothing;
    };
    let key = key(machine, request);
    {
        let mut checks = checks();
        if let Some(known) = checks.asks.get(&key) {
            return match &known.checked {
                Some((_, shown)) => Shows::Card(shown.clone()),
                None => Shows::Nothing,
            };
        }
        let ask = Ask {
            since: Instant::now(),
            checked: None,
        };
        checks.asks.insert(key.clone(), ask);
    }
    if !in_front {
        executor.timer(NOT_IN_FRONT).await;
    }
    let Some(random) = value() else {
        return Shows::Notice(tr(
            "Phones asked too often. Wait 10 minutes, then ask again from the phone.",
        ));
    };
    let me = crate::app::owner_security::this_computer_name();
    let since = Instant::now();
    while since.elapsed() < WITHIN && checks().asks.contains_key(&key) {
        let params = json!({"action":"phoneCheck","id":request.id,"random":random,"app":me});
        match call(target.clone(), "that computer", params).await {
            Ok(answer) if answer["state"] == "elsewhere" => {
                let there = one_line(answer["app"].as_str().unwrap_or_default());
                return Shows::Notice(if there.is_empty() || there == me {
                    tr("Cancel it on the phone, then ask again from there.")
                } else {
                    ghostex_i18n::tr_args(
                        "Approve it in Ghostex on {name}. To do it here, cancel it on the phone and ask again.",
                        &[("name", &there)],
                    )
                });
            }
            Ok(answer) if answer["state"] != "waits" => return Shows::Nothing,
            Ok(answer) if answer["random"].is_string() => {
                let Some((card, shown)) = check_answer(request, &check.commit, &random, &answer)
                else {
                    log::warn!("a phone's ask did not match what it began with");
                    return Shows::Notice(tr(
                        "The phone’s details didn’t match. Cancel it on the phone, then ask again from there.",
                    ));
                };
                let mut checks = checks();
                let Some(ask) = checks.asks.get_mut(&key) else {
                    return Shows::Nothing;
                };
                ask.checked = Some((card, shown.clone()));
                return Shows::Card(shown);
            }
            // The phone hasn't answered yet, or that computer is away for a moment.
            _ => executor.timer(AGAIN).await,
        }
    }
    Shows::Nothing
}

fn tr(text: &str) -> String {
    ghostex_i18n::tr(text).to_string()
}

/// This app's value for one ask.
fn value() -> Option<String> {
    let mut checks = checks();
    if checks.given.len() >= MOST {
        return None;
    }
    checks.given.push(Instant::now());
    let mut bytes = [0_u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).ok()?;
    Some(hex::encode(bytes))
}

/// The phone's card in `answer` and the ask as it shows then, if that is what the phone's hash
/// promised before this app's value was out.
fn check_answer(
    request: &ApprovalRequest,
    commit: &str,
    random: &str,
    answer: &Value,
) -> Option<(Signed, ApprovalRequest)> {
    let theirs = answer["random"]
        .as_str()
        .filter(|value| is_phone_ask_value(value))?;
    let card: Signed = serde_json::from_value(answer["card"].clone()).ok()?;
    let promised = hex::encode(Sha256::digest(phone_ask_commit_input(&card.body, theirs)));
    if promised != commit || !is_from(&card, phone_ask(request)?, request) {
        return None;
    }
    let pin = pairing_match_pin(&Sha256::digest(phone_ask_pin_input(
        &card.body, theirs, random,
    )));
    let mut shown = request.clone();
    shown.pin = Some(short_pairing_pin(&pin).to_owned());
    shown.full_pin = Some(pin.clone());
    // A card that couldn't show the PIN must not be there to click.
    let draws = plain_ask(&shown, "this computer")?.pin? == pin;
    draws.then_some((card, shown))
}
