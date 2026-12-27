//! Asking for a higher daily limit, with the agent's one command or by starting a chat's box past it
//! (`chat_boxes.rs`): the card, and what its answer does. The rules are the DECISION in `limits.rs`.
//!
//! gxserver raises the limit itself at the owner's click, with what it kept of the request. The
//! asker gets nothing to spend, so a yes for today can't be repeated as one for good.

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
use serde_json::{json, Map, Value};

use super::chat_boxes::{self, Needs, Start, Starter};
use super::limits::{self, Limit};
use super::store::{self, now_ms, Answer};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::security::{ActionRequest, PresenceOutcome, Principal, SecurityState};
use crate::server::AppState;

/// Held from an ask's check until its card is there, and from a no until it is noted, so no card
/// appears right after one.
static ASKING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn hold() -> std::sync::MutexGuard<'static, ()> {
    ASKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The choice beside "For today".
const KEEP: &str = "keep";
/// What gxserver keeps with the request.
const RESUME: &str = "cloudLimit";
/// Until when nobody may ask again, in ms.
const REFUSED_UNTIL: &str = "raiseRefusedUntilMs";
const AFTER_A_NO_MS: i64 = 60 * 60 * 1000;
const LONGEST_REASON: usize = 140;

/// `$20`, or `$20.50`.
fn money(usd: f64) -> String {
    if usd.fract() == 0.0 {
        format!("${usd:.0}")
    } else {
        format!("${usd:.2}")
    }
}

/// What a call asks the user for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ask {
    /// A higher limit, and the box that waits for it when the call starts one.
    More { usd: f64, start: Option<Start> },
    /// A box Ghostex knows no price for.
    Unpriced(Start),
}

/// Whether a call can be one that asks, so [`asked`] is worth its look at the boxes. It runs under
/// [`hold`].
pub(crate) fn may_ask(params: &Map<String, Value>) -> bool {
    match params.get("action").and_then(Value::as_str) {
        Some("runLimit") => params.get("raise") == Some(&json!(true)),
        Some("create" | "resume") => true,
        _ => false,
    }
}

/// What the call asks for: to raise the limit, or to start a chat's box that may not start by itself.
pub(crate) fn asked(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Option<Ask> {
    if !may_ask(params) {
        return None;
    }
    if params.get("action") == Some(&json!("runLimit")) {
        let usd = params.get("usd").and_then(Value::as_f64)?;
        let today = limits::daily_limit(&state.paths);
        // Another asker's card is the one question about the limit; this one waits for it too,
        // whatever amount it had in mind.
        let joins = !state.security.makes_owner_clicks(caller) && limits::is_amount(usd);
        let waiting = waiting_usd(&state.security).filter(|_| joins && usd > today);
        return Some(Ask::More {
            usd: waiting.filter(|usd| *usd > today).unwrap_or(usd),
            start: None,
        });
    }
    if Starter::of(state, caller) == Starter::User {
        return None;
    }
    // What can't be read is refused where the box would start.
    for_start(state, chat_boxes::start_of(state, params)?).ok()?
}

fn for_start(state: &AppState, start: Start) -> Answer<Option<Ask>> {
    let paths = &state.paths;
    Ok(match chat_boxes::needs(paths, &start)? {
        None => None,
        Some(Needs::APrice) => Some(Ask::Unpriced(start)),
        Some(Needs::MoreMoney) => {
            let next = limits::next_step(limits::daily_limit(paths), limits::spent_today(paths)?);
            // One card for everyone who waits for more.
            let waiting = waiting_usd(&state.security);
            let today = limits::daily_limit(paths);
            Some(Ask::More {
                usd: waiting.filter(|usd| *usd > today).unwrap_or(next),
                start: Some(start),
            })
        }
    })
}

/// The asker's reason as one short line that can't pass for the card's own words.
fn reason(params: &Map<String, Value>) -> Option<String> {
    one_line(params.get("why").and_then(Value::as_str)?, LONGEST_REASON)
}

/// Someone else's words, short, on one line and without quotes that could end the card's own.
pub(crate) fn one_line(text: &str, longest: usize) -> Option<String> {
    let plain: String =
        text.chars()
            .map(|c| match c {
                '"' | '‘' | '’' | '‚' | '‛' | '′' | '´' | 'ʼ' | '“' | '”' | '„' | '‟' | '«'
                | '»' | '″' | '`' | '＂' | '❝' | '❞' | '〝' | '〞' | '〟' | 'ʺ' | 'ˮ' | '״'
                | '＇' => '\'',
                c if c.is_control() || !is_plain(c) => ' ',
                c => c,
            })
            .collect();
    let mut words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    while words.contains("''") {
        words = words.replace("''", "'");
    }
    let mut short: String = words.chars().take(longest).collect();
    if short.len() < words.len() {
        short.push('…');
    }
    (!short.is_empty()).then_some(short)
}

/// Not a character that hides or turns text around.
fn is_plain(c: char) -> bool {
    !matches!(
        c as u32,
        0x00AD | 0x061C | 0x115F..=0x1160 | 0x180B..=0x180F | 0x200B..=0x200F | 0x2028..=0x202E
            | 0x2060..=0x206F | 0x2800 | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB
            | 0xE0000..=0xE0FFF
    )
}

/// Why this ask makes no card. The owner's own click asks nothing and is never refused here.
pub(crate) fn refusal(
    paths: &GxserverPaths,
    security: &SecurityState,
    caller: &Principal,
    ask: &Ask,
    params: &Map<String, Value>,
) -> Option<String> {
    if security.makes_owner_clicks(caller) {
        return None;
    }
    if !crate::agentbox::cloud_boxes_enabled() {
        return Some(
            ghostex_settings_catalog::built_in_extensions::turned_off_message(
                ghostex_settings_catalog::built_in_extensions::CLOUD_BOXES,
            ),
        );
    }
    let limit = Limit::read(paths);
    if let Ask::More { usd, .. } = ask {
        if !limits::is_amount(*usd) {
            return Some(format!(
                "Give the daily limit in dollars, up to {:.0}.",
                limits::MOST_USD
            ));
        }
        if *usd <= limit.today() {
            return Some(format!(
                "The daily limit is already {}.",
                money(limit.today())
            ));
        }
    }
    let refused_until = store::setting(paths, REFUSED_UNTIL)
        .ok()
        .flatten()
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or(0);
    let wait = refused_until - now_ms();
    // One further off than an hour was noted before the clock was set back.
    if (1..=AFTER_A_NO_MS).contains(&wait) {
        return Some(format!(
            "The user said no to more for cloud boxes. It can be asked again in {} min; until then the limit is {}.",
            (wait + 59_999) / 60_000,
            money(limit.today())
        ));
    }
    if let Ask::More { usd, start: None } = ask {
        if !caller.is_users_own_caller() && reason(params).is_none() {
            return Some(format!(
                "Say why, for the user's card: `ghostex cloud limit {usd} --why \"<reason>\"`."
            ));
        }
    }
    let Ask::Unpriced(start) = ask else {
        return None;
    };
    let other =
        waiting(security).any(|kept| kept["box"].as_str().is_some_and(|key| key != start.key()));
    other.then(|| {
        "A question about another box already waits for the user. It has to be answered first."
            .to_string()
    })
}

/// What gxserver keeps of the ask with its card, and does at the yes.
fn kept(ask: &Ask) -> Value {
    match ask {
        Ask::More { usd, .. } => json!({ "usd": usd }),
        Ask::Unpriced(start) => json!({ "box": start.key() }),
    }
}

/// What was kept with the cards that wait now: at most one for the limit, and one for a box.
fn waiting(security: &SecurityState) -> impl Iterator<Item = Value> {
    security
        .approvals
        .resumable(RESUME, crate::security::now_ms())
        .into_iter()
        .map(|(_, kept)| kept)
}

/// The limit the card that waits asks for.
fn waiting_usd(security: &SecurityState) -> Option<f64> {
    waiting(security).find_map(|kept| kept["usd"].as_f64())
}

/// Whether the owner allowed what `request` asks for in another way meanwhile.
pub(super) fn is_moot(state: &AppState, request: &ApprovalRequest) -> bool {
    let Some(kept) = state.security.approvals.resume_of(&request.id, RESUME) else {
        return false;
    };
    match (kept["usd"].as_f64(), kept["box"].as_str()) {
        (Some(usd), _) => limits::daily_limit(&state.paths) >= usd,
        (None, Some(key)) => chat_boxes::is_allowed(&state.paths, key).unwrap_or(false),
        (None, None) => false,
    }
}

/// Today's limit and what is used of it, as a sentence for an agent.
pub(super) fn limit_today(paths: &GxserverPaths) -> String {
    format!(
        "The daily limit is {}, and ${:.2} of it is used today.",
        money(limits::daily_limit(paths)),
        limits::spent_today(paths).unwrap_or(0.0)
    )
}

/// The owner's own raise in Settings, for the security log.
pub(crate) fn own_raise(ask: &Ask) -> Option<ActionRequest> {
    let Ask::More { usd, start: None } = ask else {
        return None;
    };
    Some(ActionRequest::new(
        SensitiveAction::RaiseCloudLimit,
        format!("Set the daily cloud box limit to {}", money(*usd)),
    ))
}

/// The card for an ask. It ends with the day it is about.
pub(crate) fn request(
    paths: &GxserverPaths,
    ask: &Ask,
    params: &Map<String, Value>,
) -> ActionRequest {
    let limit = Limit::read(paths);
    let (summary, mut detail, target) = match ask {
        Ask::More { usd, start } => {
            let spent = limits::spent_today(paths).unwrap_or(0.0);
            let mut detail = format!(
                "It is {} now, and ${spent:.2} of it is used.",
                money(limit.today())
            );
            if let Some(start) = start {
                detail.push_str(&format!(" Asked to start {}", start.what));
                if let Some(usd) = start.usd_per_hour {
                    detail.push_str(&format!(", ${usd:.3} an hour"));
                }
                detail.push('.');
            }
            let summary = format!("Raise today's cloud box limit to {}", money(*usd));
            (summary, detail, "limit")
        }
        Ask::Unpriced(start) => (
            format!("Let agents start {}", start.what),
            format!(
                "Ghostex knows no price for it, so it can't count toward the {} a day.",
                money(limit.today())
            ),
            // The app's title for the card goes by this one.
            ghostex_gx_protocol::approval::CLOUD_BOX_WITHOUT_PRICE,
        ),
    };
    if let Some(reason) = reason(params) {
        detail.push_str(&format!(" The reason given: \"{reason}\""));
    }
    let until_midnight = limits::midnight_ms(1) - now_ms();
    let request = ActionRequest::new(SensitiveAction::RaiseCloudLimit, summary)
        .detail(detail)
        .target(target)
        .params(kept(ask))
        .shared()
        .pending_ttl(until_midnight.max(1) as u64)
        .resume(RESUME, kept(ask));
    match ask {
        // Up to the user's own number only today's was lowered, so there is nothing more to keep.
        Ask::More { usd, .. } if *usd <= limit.kept => request,
        _ => request.choice("For today", KEEP, "Keep from now on"),
    }
}

/// The card for a box that is to start without a request that could wait for it; `Ok` when it may
/// start as things are.
pub(super) fn ask_inside(
    state: &AppState,
    caller: &Principal,
    start: Start,
) -> Result<(), DomainStateError> {
    let told = |message: String| Err(DomainStateError::bad_request(message));
    let _one_ask = hold();
    let ask = match for_start(state, start) {
        Ok(None) => return Ok(()),
        Ok(Some(ask)) => ask,
        Err(error) => return told(error),
    };
    let none = Map::new();
    if let Some(message) = refusal(&state.paths, &state.security, caller, &ask, &none) {
        return told(message);
    }
    let card = request(&state.paths, &ask, &none);
    let summary = card.summary.clone();
    match crate::server::presence_outcome(state, caller, card, &Value::Null) {
        PresenceOutcome::Refused { message } => told(message),
        _ => told(format!(
            "The user has to allow it first: {summary}. The card is in their Inbox. Start it again once they did."
        )),
    }
}

/// The owner said yes to `request`: does what it asked for and spends it.
pub(super) fn approved(
    paths: &GxserverPaths,
    security: &SecurityState,
    request: &ApprovalRequest,
) -> Answer<()> {
    let kept = security
        .approvals
        .resume_of(&request.id, RESUME)
        .ok_or("This request no longer says what it asked for.")?;
    let keep = request.decided_choice.as_deref() == Some(KEEP);
    let saved = match (kept["usd"].as_f64(), kept["box"].as_str()) {
        (Some(usd), _) => limits::raise(paths, usd, keep),
        (None, Some(key)) => chat_boxes::allow(paths, key, keep),
        (None, None) => Err("This request no longer says what it asked for.".to_string()),
    };
    // Whatever saving did, this yes counts once. Last, as the command that waits goes on when it
    // is spent.
    security.approvals.spend_approved(&request.id);
    saved
}

/// The owner said no: nobody asks again for an hour.
pub(super) fn denied(paths: &GxserverPaths) {
    let until = now_ms() + AFTER_A_NO_MS;
    if let Err(error) = store::save_setting(paths, REFUSED_UNTIL, &until.to_string()) {
        eprintln!("[cloud boxes] the no to a higher limit wasn't saved: {error}");
    }
}
