//! `events/subscribe` and `events/unsubscribe`: events sent to an address the app names, signed as
//! in Standard Webhooks.
//!
//! This is the one place where an app decides where gxserver connects to. So only public addresses
//! are reached, on the very connection that was checked; nothing but a question goes there before
//! the address has answered it; and an app hears "it worked" or "it didn't", never why. A
//! subscription lives in memory for an hour at most and ends with the app's sign-in.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use ring::hmac;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use super::*;

const PER_APP: usize = 8;
const IN_ALL: usize = 32;
const LIVES_MS: i64 = 60 * 60 * 1000;
const LIVES_AT_LEAST_MS: i64 = 60 * 1000;
#[cfg(test)]
const PAUSES: [Duration; 3] = [Duration::from_millis(20); 3];
/// How long the pauses are before an event is sent again.
#[cfg(not(test))]
const PAUSES: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
];
/// Events given up in a row before the subscription rests until the app renews it.
const GIVEN_UP_MAX: u32 = 3;
/// Questions to new addresses in ten minutes: from one app, and to one host.
const QUESTIONS: (usize, usize) = (10, 5);
const QUESTIONS_WITHIN_MS: i64 = 10 * 60 * 1000;
/// How long the secret before the last one still signs too.
const OLD_SECRET_MS: i64 = 10 * 60 * 1000;
const POST_WITHIN: Duration = Duration::from_secs(10);
const ANSWER_MAX: u64 = 4 * 1024;
const URL_MAX: usize = 2_048;

struct Hook {
    /// Which task sends its events: one that finds another here ends.
    run: String,
    app_id: String,
    url: String,
    wanted: Wanted,
    key: hmac::Key,
    old_key: Option<(hmac::Key, i64)>,
    until_ms: i64,
    /// Everything up to here was taken or given up.
    cursor: i64,
    active: bool,
    given_up: u32,
    taken_ms: Option<i64>,
    failing_since_ms: Option<i64>,
}

/// A hook as its task needs it for one look.
struct Now {
    url: String,
    wanted: Wanted,
    keys: Vec<hmac::Key>,
    cursor: i64,
    active: bool,
}

#[derive(Default)]
pub(super) struct Hooks {
    all: Mutex<HashMap<String, Hook>>,
    /// The questions asked lately: app, host and when.
    asked: Mutex<Vec<(String, String, i64)>>,
    /// Which addresses answered which app's question, and until when that counts.
    proved: Mutex<HashMap<(String, String), i64>>,
    #[cfg(test)]
    stand_in: OnceLock<Box<dyn Fn(&Letter) -> Got + Send + Sync>>,
}

impl Hooks {
    /// What the hook's own task may go on with; `None` once it is over.
    fn now(&self, id: &str, run: &str) -> Option<Now> {
        let mut all = locked(&self.all);
        let now = now_ms();
        if all.get(id)?.run != run {
            return None;
        }
        if all.get(id)?.until_ms <= now {
            all.remove(id);
            return None;
        }
        let hook = all.get(id)?;
        let old = hook.old_key.iter().filter(|(_, until)| *until > now);
        let keys = std::iter::once(&hook.key).chain(old.map(|(key, _)| key));
        Some(Now {
            url: hook.url.clone(),
            wanted: hook.wanted.clone(),
            keys: keys.cloned().collect(),
            cursor: hook.cursor,
            active: hook.active,
        })
    }

    fn change(&self, id: &str, run: &str, change: impl FnOnce(&mut Hook)) {
        let mut all = locked(&self.all);
        if let Some(hook) = all.get_mut(id).filter(|hook| hook.run == run) {
            change(hook);
        }
    }

    fn end(&self, id: &str, run: &str) {
        let mut all = locked(&self.all);
        if all.get(id).is_some_and(|hook| hook.run == run) {
            all.remove(id);
        }
    }

    /// The limit a new one for this app would pass.
    fn full(all: &HashMap<String, Hook>, app_id: &str) -> Option<usize> {
        let now = now_ms();
        let live = || all.values().filter(|hook| hook.until_ms > now);
        if live().filter(|hook| hook.app_id == app_id).count() >= PER_APP {
            return Some(PER_APP);
        }
        (live().count() >= IN_ALL).then_some(IN_ALL)
    }

    fn may_ask(&self, app_id: &str, host: &str) -> bool {
        let (mut asked, now) = (locked(&self.asked), now_ms());
        asked.retain(|(.., at)| now < at + QUESTIONS_WITHIN_MS);
        let (of_app, to_host) = QUESTIONS;
        if asked.iter().filter(|(app, ..)| app == app_id).count() >= of_app
            || asked.iter().filter(|(_, to, _)| to == host).count() >= to_host
        {
            return false;
        }
        asked.push((app_id.to_string(), host.to_string(), now));
        true
    }

    fn send(&self, letter: &Letter) -> Got {
        #[cfg(test)]
        if let Some(stand_in) = self.stand_in.get() {
            return stand_in(letter);
        }
        post(letter)
    }
}

/// One POST. Never printed or logged: its address may hold a secret of the receiver.
struct Letter {
    url: String,
    headers: [(&'static str, String); 4],
    body: String,
}

impl Letter {
    /// `message` stays the same when it is sent again; the time and the signature don't.
    fn new(url: &str, subscription: &str, message: &str, keys: &[hmac::Key], body: String) -> Self {
        let at = now_ms() / 1000;
        let signed = format!("{message}.{at}.{body}");
        let sign = |key| STANDARD.encode(hmac::sign(key, signed.as_bytes()).as_ref());
        let signatures: Vec<String> = keys.iter().map(|key| format!("v1,{}", sign(key))).collect();
        Self {
            url: url.to_string(),
            headers: [
                ("webhook-id", message.to_string()),
                ("webhook-timestamp", at.to_string()),
                ("webhook-signature", signatures.join(" ")),
                ("x-mcp-subscription-id", subscription.to_string()),
            ],
            body,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Got {
    /// Taken, with the start of what it answered.
    Taken(String),
    /// Refused for good.
    Refused,
    /// Nobody wants any there any more.
    Gone,
    /// Anything else. Why isn't kept: it would tell an app what stands at the address.
    Nothing,
}

/// Whether an address is one of the internet's own: none of IANA's special ones, and no IPv6
/// address that holds an IPv4 one (mapped, NAT64, 6to4, Teredo).
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let own = u32::from(address);
            let within =
                |(net, bits): &(Ipv4Addr, u32)| (own ^ u32::from(*net)) >> (32 - bits) == 0;
            let special = [
                (Ipv4Addr::new(0, 0, 0, 0), 8),
                (Ipv4Addr::new(10, 0, 0, 0), 8),
                (Ipv4Addr::new(100, 64, 0, 0), 10),
                (Ipv4Addr::new(127, 0, 0, 0), 8),
                (Ipv4Addr::new(169, 254, 0, 0), 16),
                (Ipv4Addr::new(172, 16, 0, 0), 12),
                (Ipv4Addr::new(192, 0, 0, 0), 24),
                (Ipv4Addr::new(192, 0, 2, 0), 24),
                (Ipv4Addr::new(192, 88, 99, 0), 24),
                (Ipv4Addr::new(192, 168, 0, 0), 16),
                (Ipv4Addr::new(198, 18, 0, 0), 15),
                (Ipv4Addr::new(198, 51, 100, 0), 24),
                (Ipv4Addr::new(203, 0, 113, 0), 24),
                (Ipv4Addr::new(224, 0, 0, 0), 4),
                (Ipv4Addr::new(240, 0, 0, 0), 4),
            ];
            !special.iter().any(within)
        }
        IpAddr::V6(address) => {
            let own = u128::from(address);
            let within = |net: Ipv6Addr, bits: u32| (own ^ u128::from(net)) >> (128 - bits) == 0;
            let net = |first, second| Ipv6Addr::new(first, second, 0, 0, 0, 0, 0, 0);
            // Global unicast, without the ranges set aside in it.
            within(net(0x2000, 0), 3)
                && !within(net(0x2001, 0), 23)
                && !within(net(0x2001, 0xdb8), 32)
                && !within(net(0x2002, 0), 16)
                && !within(net(0x3fff, 0), 20)
        }
    }
}

/// Finds a host's addresses and refuses it when one of them isn't public. The connection then goes
/// to what was found here, so a name that answers differently the next time gains nothing.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        if found.iter().all(|address| is_public(address.ip())) {
            Ok(found)
        } else {
            Err(ureq::Error::HostNotFound)
        }
    }
}

/// Blocking.
fn post(letter: &Letter) -> Got {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        let config = crate::http_agent::config()
            .https_only(true)
            .max_redirects(0)
            // Each letter looks its address up anew.
            .max_idle_connections(0)
            .timeout_connect(Some(POST_WITHIN / 2))
            .timeout_global(Some(POST_WITHIN))
            .http_status_as_error(false)
            .user_agent("Ghostex")
            .build();
        let connector = crate::http_agent::connector();
        ureq::Agent::with_parts(config, connector, PublicOnly::default())
    });
    let mut request = agent
        .post(&letter.url)
        .header("content-type", "application/json");
    for (name, value) in &letter.headers {
        request = request.header(*name, value);
    }
    let Ok(mut answer) = request.send(letter.body.as_str()) else {
        return Got::Nothing;
    };
    match answer.status().as_u16() {
        200..=299 => {
            let body = answer.body_mut().with_config().limit(ANSWER_MAX);
            Got::Taken(body.read_to_string().unwrap_or_default())
        }
        410 => Got::Gone,
        413 => Got::Refused,
        _ => Got::Nothing,
    }
}

async fn send(runtime: &Arc<Runtime>, letter: Letter) -> Got {
    let runtime = runtime.clone();
    let sent = tokio::task::spawn_blocking(move || runtime.events.hooks.send(&letter)).await;
    sent.unwrap_or(Got::Nothing)
}

fn new_message(kind: &str) -> String {
    format!("msg_{kind}{}", uuid::Uuid::new_v4().simple())
}

/// The address and its host. What isn't one of the internet's fails later, like one that is down.
fn address(params: &Value) -> Result<(String, String), Wrong> {
    let not = || invalid("delivery.url has to be an https address on port 443.");
    let given = params["delivery"]["url"].as_str().ok_or_else(not)?;
    let url = url::Url::parse(given).map_err(|_| not())?;
    let host = url.host_str().unwrap_or_default().to_string();
    let plain = url.username().is_empty() && url.password().is_none() && url.fragment().is_none();
    if given.len() > URL_MAX
        || url.scheme() != "https"
        || host.is_empty()
        || url.port_or_known_default() != Some(443)
        || !plain
    {
        return Err(not());
    }
    Ok((url.to_string(), host))
}

fn secret(params: &Value) -> Result<hmac::Key, Wrong> {
    let coded = params["delivery"]["secret"].as_str();
    let coded = coded.and_then(|secret| secret.strip_prefix("whsec_"));
    let bytes = coded.and_then(|coded| STANDARD.decode(coded).ok());
    let bytes = bytes.filter(|bytes| (24..=64).contains(&bytes.len()));
    let bytes = bytes.ok_or_else(|| {
        invalid("delivery.secret has to be whsec_ and the base64 of 24 to 64 random bytes.")
    })?;
    Ok(hmac::Key::new(hmac::HMAC_SHA256, &bytes))
}

/// The same for the same app, address and wish, also after a restart.
fn id_of(app_id: &str, url: &str, wanted: &Wanted) -> String {
    let own = json!([
        app_id,
        url,
        name_of(wanted.what),
        wanted.projects,
        wanted.chats
    ]);
    let hash = hex::encode(Sha256::digest(own.to_string().as_bytes()));
    format!("sub_{}", &hash[..32])
}

fn time(at_ms: i64) -> String {
    let at = chrono::DateTime::from_timestamp_millis(at_ms).unwrap_or_default();
    at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// One answer for every reason, so that nobody can look around with it.
fn no_answer() -> Wrong {
    let mut wrong = wrong(StatusCode::OK, -32027, "CallbackEndpointError");
    wrong.data = Some(json!({ "reason": "challenge_failed" }));
    wrong
}

/// Asks a new address whether it wants to hear from this app.
async fn prove(
    runtime: &Arc<Runtime>,
    app_id: &str,
    (url, host): (&str, &str),
    id: &str,
    key: &hmac::Key,
) -> Result<(), Wrong> {
    let hooks = &runtime.events.hooks;
    let own = (app_id.to_string(), url.to_string());
    let known = locked(&hooks.proved).get(&own).copied();
    if known.is_some_and(|until| until > now_ms()) {
        return Ok(());
    }
    if !hooks.may_ask(app_id, host) {
        return Err(too_many(QUESTIONS.0));
    }
    let challenge = uuid::Uuid::new_v4().simple().to_string();
    let body = json!({ "type": "verification", "challenge": challenge }).to_string();
    let message = new_message("verification_");
    let letter = Letter::new(url, id, &message, std::slice::from_ref(key), body);
    let Got::Taken(answer) = send(runtime, letter).await else {
        return Err(no_answer());
    };
    let answer: Value = serde_json::from_str(&answer).unwrap_or_default();
    let echo = answer["challenge"].as_str().unwrap_or_default();
    if !bool::from(echo.as_bytes().ct_eq(challenge.as_bytes())) {
        return Err(no_answer());
    }
    let mut proved = locked(&hooks.proved);
    proved.retain(|_, until| *until > now_ms());
    proved.insert(own, now_ms() + LIVES_MS);
    Ok(())
}

/// `events/subscribe`: begins one, or renews the one there is.
pub(in super::super) async fn subscribe(
    runtime: &Arc<Runtime>,
    app: &OutsideApp,
    params: &Value,
) -> Result<Value, Wrong> {
    let app = still(runtime, &app.id)?;
    let state = working_in(runtime)?;
    if params["delivery"]["mode"] != "webhook" {
        return Err(invalid("delivery.mode has to be webhook."));
    }
    let (url, host) = address(params)?;
    let key = secret(params)?;
    let from = cursor(params)?;
    let wanted = wanted(&state, &app, params).await?;
    let id = id_of(&app.id, &url, &wanted);
    // Without an end is never granted: nothing here outlives a restart.
    let asked = params["ttlMs"].as_u64().map_or(LIVES_MS, |ttl| ttl as i64);
    let lives = asked.clamp(LIVES_AT_LEAST_MS, LIVES_MS);

    let hooks = &runtime.events.hooks;
    if let Some(renewed) = renew(hooks, &id, &key, lives) {
        runtime.events.wake();
        return Ok(renewed);
    }
    if let Some(max) = Hooks::full(&locked(&hooks.all), &app.id) {
        return Err(too_many(max));
    }
    let place = runtime.events.place(&app.id, "questions");
    let _place = place.ok_or_else(|| too_many(AT_ONCE))?;
    prove(runtime, &app.id, (&url, &host), &id, &key).await?;

    // The user may have closed the door on this app while the address was asked.
    let app = still(runtime, &app.id)?;
    let (app_id, app_name) = (app.id.clone(), app.name.clone());
    let first = page(runtime, &state, app, &wanted, from, 1)
        .await
        .map_err(|message| wrong(StatusCode::OK, -32603, message))?;
    let floor = wanted.max_age_ms.map_or(i64::MIN, |age| now_ms() - age);
    let start = from.map_or(first.cursor, |from| from.max(floor));
    let run = uuid::Uuid::new_v4().to_string();
    let until_ms = now_ms() + lives;
    {
        let mut all = locked(&hooks.all);
        all.retain(|_, hook| hook.until_ms > now_ms());
        if let Some(max) = Hooks::full(&all, &app_id) {
            return Err(too_many(max));
        }
        let hook = Hook {
            run: run.clone(),
            app_id,
            url,
            wanted: Wanted {
                // It bounds where it begins, not what comes later.
                max_age_ms: None,
                ..wanted
            },
            key,
            old_key: None,
            until_ms,
            cursor: start,
            active: true,
            given_up: 0,
            taken_ms: None,
            failing_since_ms: None,
        };
        // Asked for twice at once: the task of the first finds this one and ends.
        all.insert(id.clone(), hook);
    }
    let summary = format!("The app \"{app_name}\" is told about chats at {host}");
    note_begun(summary, &id);
    let begun = deliver(runtime.clone(), id.clone(), run, first.truncated);
    tokio::spawn(begun);
    Ok(json!({
        "id": id,
        "refreshBefore": time(until_ms),
        "cursor": start.to_string(),
        "truncated": first.truncated,
    }))
}

/// For the user's own record: the host only, as the rest of an address may be a secret.
fn note_begun(summary: String, id: &str) {
    use crate::audit::{record, Action, Actor, Outcome};
    let action = Action::new("outsideApps.webhook", summary).target(id);
    record(action, Actor::Ghostex, Outcome::Done, None);
}

fn renew(hooks: &Hooks, id: &str, key: &hmac::Key, lives: i64) -> Option<Value> {
    let mut all = locked(&hooks.all);
    let now = now_ms();
    let hook = all.get_mut(id).filter(|hook| hook.until_ms > now)?;
    let old = std::mem::replace(&mut hook.key, key.clone());
    hook.old_key = Some((old, now + OLD_SECRET_MS));
    hook.until_ms = now + lives;
    let mut status = json!({
        "active": hook.active,
        "lastDeliveryAt": hook.taken_ms.map(time),
        // The same word for every reason (`no_answer`).
        "lastError": hook.failing_since_ms.map(|_| "timeout"),
    });
    if let Some(since) = hook.failing_since_ms {
        status["failedSince"] = json!(time(since));
    }
    hook.active = true;
    hook.given_up = 0;
    Some(json!({
        "id": id,
        "refreshBefore": time(hook.until_ms),
        "cursor": hook.cursor.to_string(),
        "truncated": false,
        "deliveryStatus": status,
    }))
}

/// `events/unsubscribe`. Also when there is none: it is over either way.
pub(in super::super) async fn unsubscribe(
    runtime: &Arc<Runtime>,
    app: &OutsideApp,
    params: &Value,
) -> Result<Value, Wrong> {
    let app = still(runtime, &app.id)?;
    let (url, _) = address(params)?;
    let what = KINDS.iter().find(|kind| params["name"] == kind.1);
    let arguments = &params["arguments"];
    let wanted = Wanted {
        what: what.ok_or_else(|| invalid("Unknown event."))?.0,
        projects: names(arguments, "projects")?,
        chats: names(arguments, "chats")?,
        max_age_ms: None,
    };
    let id = id_of(&app.id, &url, &wanted);
    locked(&runtime.events.hooks.all).remove(&id);
    runtime.events.wake();
    Ok(json!({}))
}

/// What goes out next: its key among the tries, the position after it, and its body.
fn next(page: &Page, told_gap: bool) -> Option<(String, i64, Value)> {
    let first = page.events.first();
    if page.truncated && !told_gap {
        // Right before the event that follows, which hasn't gone out yet.
        let cursor = first.map_or(page.cursor, |(at, _)| at - 1);
        let gap = json!({ "type": "gap", "cursor": cursor.to_string() });
        return Some(("gap".into(), cursor, gap));
    }
    let (at, event) = first?;
    let mut event = event.clone();
    event["cursor"] = json!(at.to_string());
    let key = event["eventId"].as_str().unwrap_or_default().to_string();
    Some((key, *at, event))
}

/// Sends one subscription's events, one after the other, until it is over. Every try looks anew at
/// what the app reaches, so what the user took away since isn't sent.
async fn deliver(runtime: Arc<Runtime>, id: String, run: String, mut told_gap: bool) {
    let hooks = &runtime.events.hooks;
    let mut news = runtime.events.news.subscribe();
    // The event being tried, its message and how often it failed.
    let mut trying: Option<(String, String, usize)> = None;
    let mut again = Instant::now();
    loop {
        news.borrow_and_update();
        let Some(now) = hooks.now(&id, &run) else {
            return;
        };
        let app = locked(&hooks.all).get(&id).map(|hook| hook.app_id.clone());
        let app = app.map(|app_id| still(&runtime, &app_id));
        let (Some(Ok(app)), Ok(state)) = (app, working_in(&runtime)) else {
            return hooks.end(&id, &run);
        };
        let mut until = Instant::now() + LOOK_AGAIN;
        if again > Instant::now() {
            until = until.min(again);
        } else if now.active {
            let read = page(&runtime, &state, app, &now.wanted, Some(now.cursor), 1).await;
            if let Ok(page) = read {
                told_gap &= page.truncated;
                let Some((key, at, body)) = next(&page, told_gap) else {
                    hooks.change(&id, &run, |hook| hook.cursor = page.cursor);
                    wait(&mut news, until).await;
                    continue;
                };
                let (message, failed) = match trying.take().filter(|tried| tried.0 == key) {
                    Some((_, message, failed)) => (message, failed),
                    None => (new_message(if key == "gap" { "gap_" } else { "" }), 0),
                };
                let letter = Letter::new(&now.url, &id, &message, &now.keys, body.to_string());
                let got = send(&runtime, letter).await;
                if got == Got::Gone {
                    return hooks.end(&id, &run);
                }
                let pause = PAUSES.get(failed).filter(|_| got == Got::Nothing);
                if let Some(pause) = pause {
                    again = Instant::now() + *pause;
                    trying = Some((key, message, failed + 1));
                    hooks.change(&id, &run, |hook| {
                        hook.failing_since_ms.get_or_insert(now_ms());
                    });
                    continue;
                }
                told_gap |= key == "gap";
                hooks.change(&id, &run, |hook| {
                    hook.cursor = at;
                    if got == Got::Nothing {
                        hook.given_up += 1;
                        hook.active = hook.given_up < GIVEN_UP_MAX;
                    } else {
                        (hook.given_up, hook.failing_since_ms) = (0, None);
                        hook.taken_ms = Some(now_ms());
                    }
                });
                continue;
            }
        }
        wait(&mut news, until).await;
    }
}

async fn wait(news: &mut watch::Receiver<()>, until: Instant) {
    tokio::select! {
        _ = news.changed() => {}
        _ = tokio::time::sleep_until(until) => {}
    }
}

#[cfg(test)]
#[path = "webhooks_tests.rs"]
mod tests;
