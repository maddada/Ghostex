//! Whether the free call for the full set is still on.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "get a free short consultation to boost his agentic engineering skills (i'll send him
//! calendly so he picks time), limited time offer, wont say when ends but when i get bored i'll
//! stop it basically". So it is one word in a file on this repository's main branch
//! (achievements-offer.json, `"open"`), read by a Ghostex that is close to the full set: setting it
//! to false ends the offer everywhere without a release. No answer means no offer.

use std::io::Read as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

const OFFER_URL: &str =
    "https://raw.githubusercontent.com/maddada/Ghostex/main/achievements-offer.json";
/// `on` or `off` instead of asking, to test both cards.
const OFFER_ENV: &str = "GHOSTEX_ACHIEVEMENTS_OFFER";
const ASK_AGAIN: Duration = Duration::from_secs(60 * 60);

struct Known {
    open: bool,
    asked: Option<Instant>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    open: false,
    asked: None,
});

/// What is known now; asks again in the background when that is old.
pub(super) fn is_open() -> bool {
    match std::env::var(OFFER_ENV).as_deref() {
        Ok("on") => return true,
        Ok("off") => return false,
        _ => {}
    }
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if known.asked.is_none_or(|asked| asked.elapsed() > ASK_AGAIN) {
        known.asked = Some(Instant::now());
        std::thread::spawn(|| {
            let open = ask().unwrap_or(false);
            KNOWN
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .open = open;
        });
    }
    known.open
}

fn ask() -> Option<bool> {
    let response = crate::http_agent::agent()
        .get(OFFER_URL)
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .ok()?;
    let mut body = String::new();
    response
        .into_body()
        .into_reader()
        .take(4096)
        .read_to_string(&mut body)
        .ok()?;
    serde_json::from_str::<Value>(&body).ok()?["open"].as_bool()
}
