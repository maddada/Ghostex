//! Asking for a higher daily limit: the agent's one command, the card, and what its answer does.
//! The rules are the DECISION in `limits.rs`.
//!
//! gxserver raises the limit itself at the owner's click, with what it kept of the request. The
//! asker gets nothing to spend, so a yes for today can't be repeated as one for good.

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
use serde_json::{json, Map, Value};

use super::limits::{self, Limit};
use super::store::{self, now_ms, Answer};
use crate::paths::GxserverPaths;
use crate::security::{ActionRequest, Principal, SecurityState};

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

/// The amount a call means to raise the limit to.
fn asked(params: &Map<String, Value>) -> Option<f64> {
    (params.get("action").and_then(Value::as_str) == Some("runLimit")
        && params.get("raise") == Some(&json!(true)))
    .then(|| params.get("usd").and_then(Value::as_f64))
    .flatten()
}

/// The asker's reason as one short line that can't pass for the card's own words.
fn reason(params: &Map<String, Value>) -> Option<String> {
    let plain: String = params
        .get("why")
        .and_then(Value::as_str)?
        .chars()
        .map(|c| match c {
            '"' | '‘' | '’' | '‚' | '‛' | '′' | '´' | 'ʼ' | '“' | '”' | '„' | '‟' | '«' | '»'
            | '″' | '`' | '＂' | '❝' | '❞' | '〝' | '〞' | '〟' | 'ʺ' | 'ˮ' | '״' | '＇' => {
                '\''
            }
            c if c.is_control() || !is_plain(c) => ' ',
            c => c,
        })
        .collect();
    let mut words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    while words.contains("''") {
        words = words.replace("''", "'");
    }
    let mut short: String = words.chars().take(LONGEST_REASON).collect();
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
    params: &Map<String, Value>,
) -> Option<String> {
    let usd = asked(params)?;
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
    if !limits::is_amount(usd) {
        return Some(format!(
            "Give the daily limit in dollars, up to {:.0}.",
            limits::MOST_USD
        ));
    }
    let limit = Limit::read(paths);
    if usd <= limit.today() {
        return Some(format!(
            "The daily limit is already {}.",
            money(limit.today())
        ));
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
            "The user said no to a higher limit. It can be asked again in {} min; until then the limit is {}.",
            (wait + 59_999) / 60_000,
            money(limit.today())
        ));
    }
    if !caller.is_users_own_caller() && reason(params).is_none() {
        return Some(format!(
            "Say why, for the user's card: `ghostex cloud limit {usd} --why \"<reason>\"`."
        ));
    }
    let waiting = waiting_usd(security)?;
    (waiting != usd).then(|| {
        format!(
            "A card asking for {} already waits for the user. It has to be answered first.",
            money(waiting)
        )
    })
}

/// The amount of the card that waits now.
fn waiting_usd(security: &SecurityState) -> Option<f64> {
    security
        .approvals
        .resumable(RESUME, crate::security::now_ms())
        .into_iter()
        .find_map(|(_, kept)| kept["usd"].as_f64())
}

/// The owner's own raise in Settings, for the security log.
pub(crate) fn own_raise(params: &Map<String, Value>) -> Option<ActionRequest> {
    let usd = asked(params)?;
    Some(ActionRequest::new(
        SensitiveAction::RaiseCloudLimit,
        format!("Set the daily cloud box limit to {}", money(usd)),
    ))
}

/// The card for a call that raises the limit. It ends with the day it is about.
pub(super) fn request(paths: &GxserverPaths, params: &Map<String, Value>) -> Option<ActionRequest> {
    let usd = asked(params)?;
    let limit = Limit::read(paths);
    let spent = limits::spent_today(paths).unwrap_or(0.0);
    let mut detail = format!(
        "It is {} now, and ${spent:.2} of it is used.",
        money(limit.today())
    );
    if let Some(reason) = reason(params) {
        detail.push_str(&format!(" The reason given: \"{reason}\""));
    }
    let until_midnight = limits::midnight_ms(1) - now_ms();
    let request = ActionRequest::new(
        SensitiveAction::RaiseCloudLimit,
        format!("Raise today's cloud box limit to {}", money(usd)),
    )
    .detail(detail)
    .target("limit")
    .params(json!({ "usd": usd }))
    .shared()
    .pending_ttl(until_midnight.max(1) as u64)
    .resume(RESUME, json!({ "usd": usd }));
    // Up to the user's own number only today's was lowered, so there is nothing more to keep.
    Some(if usd > limit.kept {
        request.choice("For today", KEEP, "Keep from now on")
    } else {
        request
    })
}

/// The owner said yes to `request`: raises the limit and spends the request.
pub(crate) fn approved(
    paths: &GxserverPaths,
    security: &SecurityState,
    request: &ApprovalRequest,
) -> Answer<()> {
    let usd = security
        .approvals
        .resume_of(&request.id, RESUME)
        .and_then(|kept| kept["usd"].as_f64())
        .ok_or("This request no longer says which limit it asked for.")?;
    // Spent first: whatever saving does, this yes counts once.
    security.approvals.spend_approved(&request.id);
    limits::raise(paths, usd, request.decided_choice.as_deref() == Some(KEEP))
}

/// The owner said no: nobody asks again for an hour.
pub(crate) fn denied(paths: &GxserverPaths) {
    let until = now_ms() + AFTER_A_NO_MS;
    if let Err(error) = store::save_setting(paths, REFUSED_UNTIL, &until.to_string()) {
        eprintln!("[cloud boxes] the no to a higher limit wasn't saved: {error}");
    }
}
