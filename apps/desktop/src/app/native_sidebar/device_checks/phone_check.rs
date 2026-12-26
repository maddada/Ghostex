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

/// So many asks of one computer get a value of this app within [`WITHIN`]: each is one guess for a
/// computer that lies.
const MOST: usize = 5;
/// How long an ask waits, by this computer's own clock.
const WITHIN: Duration = Duration::from_secs(10 * 60);
/// How long this app knows an ask, so that one that ended never starts anew.
const KNOWN: Duration = Duration::from_secs(60 * 60);
const AGAIN: Duration = Duration::from_secs(1);
/// The head start of an app that is in front: the user is at that computer.
const NOT_IN_FRONT: Duration = Duration::from_secs(5);
/// Between two such cards. The app shows one at a time: the PIN the user just compared never gives
/// way to another one in the same place.
const GAP: Duration = Duration::from_secs(3);

/// How far an ask is. It only moves on, and never back to `Waits`.
#[derive(Clone)]
enum Stage {
    Waits,
    /// The card to sign, and the ask as its own card shows it.
    Checked(Box<(Signed, ApprovalRequest)>),
    Said(String),
    Ended,
}

struct Ask {
    since: Instant,
    stage: Stage,
}

#[derive(Default)]
struct Checks {
    /// By the ask's id: one computer can be in Devices twice.
    asks: HashMap<String, Ask>,
    /// By the computer the ask came through (none: this one).
    given: Vec<(Option<String>, Instant)>,
    /// When a card was last taken down.
    card_ended: Option<Instant>,
}

impl Checks {
    fn may_draw(&self) -> bool {
        let shown = |ask: &Ask| matches!(ask.stage, Stage::Checked(_));
        !self.asks.values().any(shown) && self.card_ended.is_none_or(|at| at.elapsed() >= GAP)
    }
}

static CHECKS: LazyLock<Mutex<Checks>> = LazyLock::new(Default::default);

fn checks() -> MutexGuard<'static, Checks> {
    let mut checks = CHECKS.lock().unwrap_or_else(|e| e.into_inner());
    checks.asks.retain(|_, ask| ask.since.elapsed() < KNOWN);
    checks.given.retain(|(_, at)| at.elapsed() < WITHIN);
    checks
}

fn phone_ask(request: &ApprovalRequest) -> Option<&MeshChange> {
    let asked = request.mesh_change.as_ref()?;
    (asked.change == MeshChangeKind::Phone).then_some(asked)
}

/// Whether `request` has to go through [`with_pin`] before its card may show.
pub(crate) fn needs_pin(request: &ApprovalRequest) -> bool {
    phone_ask(request).is_some() && checked(request).is_none()
}

/// Whether the phone still has to answer `request`, so that there is no card to show yet.
pub(crate) fn waits(request: &ApprovalRequest) -> bool {
    phone_ask(request).is_some() && still_waits(&request.id)
}

/// The card to sign for `request`, if that is exactly what its card showed.
pub(super) fn checked(request: &ApprovalRequest) -> Option<Signed> {
    let checks = checks();
    let ask = checks.asks.get(&request.id)?;
    if ask.since.elapsed() >= WITHIN {
        return None;
    }
    let Stage::Checked(known) = &ask.stage else {
        return None;
    };
    let (card, shown) = known.as_ref();
    (shown == request && is_from(card, phone_ask(shown)?, shown)).then(|| card.clone())
}

/// The ask `id` ended. It never gets a card again, whatever that computer says. False when it is no
/// phone's ask that this app knows.
pub(crate) fn end(id: &str) -> bool {
    let mut checks = checks();
    let Some(ask) = checks.asks.get_mut(id) else {
        return false;
    };
    let was = std::mem::replace(&mut ask.stage, Stage::Ended);
    if matches!(was, Stage::Checked(_)) {
        checks.card_ended = Some(Instant::now());
    }
    true
}

/// How long the card of the ask `id` may stay.
pub(crate) fn left(id: &str) -> Duration {
    let checks = checks();
    let ask = checks.asks.get(id);
    ask.map_or(Duration::ZERO, |ask| {
        WITHIN.saturating_sub(ask.since.elapsed())
    })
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
/// Each ask goes through this once.
pub(crate) async fn with_pin(
    executor: &gpui::BackgroundExecutor,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    machine: Option<&str>,
    in_front: bool,
    request: &ApprovalRequest,
) -> Shows {
    {
        let mut checks = checks();
        if let Some(known) = checks.asks.get(&request.id) {
            return match &known.stage {
                Stage::Checked(known) => Shows::Card(known.1.clone()),
                Stage::Said(why) => Shows::Notice(why.clone()),
                Stage::Waits | Stage::Ended => Shows::Nothing,
            };
        }
        let ask = Ask {
            since: Instant::now(),
            stage: Stage::Waits,
        };
        checks.asks.insert(request.id.clone(), ask);
    }
    let stage = exchange(executor, target, machine, in_front, request).await;
    loop {
        {
            let mut checks = checks();
            let waits = matches!(stage, Stage::Checked(_)) && !checks.may_draw();
            let Some(ask) = checks.asks.get_mut(&request.id) else {
                return Shows::Nothing;
            };
            if !matches!(ask.stage, Stage::Waits) {
                return Shows::Nothing;
            }
            if !waits {
                ask.stage = stage;
                return match &ask.stage {
                    Stage::Checked(known) => Shows::Card(known.1.clone()),
                    Stage::Said(why) => Shows::Notice(why.clone()),
                    Stage::Waits | Stage::Ended => Shows::Nothing,
                };
            }
            if ask.since.elapsed() >= WITHIN {
                ask.stage = Stage::Ended;
                return Shows::Nothing;
            }
        }
        executor.timer(AGAIN).await;
    }
}

async fn exchange(
    executor: &gpui::BackgroundExecutor,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    machine: Option<&str>,
    in_front: bool,
    request: &ApprovalRequest,
) -> Stage {
    let Some(check) = phone_ask(request).and_then(|asked| asked.check.as_ref()) else {
        return Stage::Ended;
    };
    if !in_front {
        executor.timer(NOT_IN_FRONT).await;
    }
    let since = Instant::now();
    let Some(random) = value(machine) else {
        return Stage::Said(tr(
            "Phones asked too often. Wait 10 minutes, then ask again from the phone.",
        ));
    };
    let me = crate::app::owner_security::this_computer_name();
    while since.elapsed() < WITHIN && still_waits(&request.id) {
        let params = json!({"action":"phoneCheck","id":request.id,"random":random,"app":me});
        match call(target.clone(), "that computer", params).await {
            Ok(answer) if answer["state"] == "elsewhere" => {
                let there = one_line(answer["app"].as_str().unwrap_or_default());
                return Stage::Said(if there.is_empty() || there == me {
                    tr("Cancel it on the phone, then ask again from there.")
                } else {
                    ghostex_i18n::tr_args(
                        "Approve it in Ghostex on {name}. To do it here, cancel it on the phone and ask again.",
                        &[("name", &there)],
                    )
                });
            }
            Ok(answer) if answer["state"] != "waits" => return Stage::Ended,
            Ok(answer) if answer["random"].is_string() => {
                return match check_answer(request, &check.commit, &random, &answer) {
                    Some(checked) => Stage::Checked(Box::new(checked)),
                    None => {
                        log::warn!("a phone's ask did not match what it began with");
                        Stage::Said(tr(
                            "The phone’s details didn’t match. Cancel it on the phone, then ask again from there.",
                        ))
                    }
                };
            }
            // The phone hasn't answered yet, or that computer is away for a moment.
            _ => executor.timer(AGAIN).await,
        }
    }
    Stage::Ended
}

fn still_waits(id: &str) -> bool {
    let checks = checks();
    let ask = checks.asks.get(id);
    ask.is_some_and(|ask| matches!(ask.stage, Stage::Waits))
}

fn tr(text: &str) -> String {
    ghostex_i18n::tr(text).to_string()
}

/// This app's value for one ask of `machine`.
fn value(machine: Option<&str>) -> Option<String> {
    let mut checks = checks();
    if checks
        .given
        .iter()
        .filter(|(at, _)| at.as_deref() == machine)
        .count()
        >= MOST
    {
        return None;
    }
    checks
        .given
        .push((machine.map(str::to_owned), Instant::now()));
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
