//! What the boxes chats run on count toward the daily limit when an agent starts one, by making or
//! by waking it. The limit is `limits.rs`, the card past it `raise.rs`.
//!
//! CDXC:CloudBoxes 2026-12-25 DECISION:
//! User: "Do it", to the suggestion that starting one of the older cloud chat boxes asks them first
//! too. A box an agent starts counts toward the same daily limit until it stops. Past the limit, or
//! when Ghostex knows no price for the box, the user gets the limit's card, with the same rules
//! after a no. One they start by hand in the app or on their phone just starts and doesn't count.
//! None of this ever stops a box that runs.
//! A terminal and a web page can't be told from an agent, so they count as one here too.

use ghostex_gx_cloud::prices;
use ghostex_gx_protocol::cloud_box::{
    BoxParams, CloudBox, CloudBoxState, CloudBoxesAction, CloudProviderId, CreateParams,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::super::{create, params::typed, registry, time::parse_millis};
use super::limits;
use super::raise::{self, one_line};
use super::store::{self, now_ms, Answer};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::security::Principal;
use crate::server::AppState;

/// [`Started`] rows, as JSON.
const STARTED: &str = "chatBoxesStarted";
/// The boxes without a known price that agents may start: by box, the day it is for, or empty for
/// every day.
const ALLOWED: &str = "chatBoxesAllowed";
/// Ended rows are kept this long; only today's cost anything.
const KEEP_MS: i64 = 2 * 24 * 3600 * 1000;
/// A row this young isn't ended yet: the box's own row may not say that it starts.
const YOUNG_MS: i64 = 60_000;

/// Who starts a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Starter {
    /// The user's own click in the app or on their phone.
    User,
    /// An agent, or a caller that may be one.
    Agent,
}

impl Starter {
    /// By who made the call. Ask before the request's thread is left: only there is it known
    /// whether a call with the token file came from a Ghostex pane.
    pub(crate) fn of(state: &AppState, caller: &Principal) -> Self {
        if state.security.makes_owner_clicks(caller) {
            Self::User
        } else {
            Self::Agent
        }
    }
}

/// The request that a start inside gxserver comes from. Take it on the request's own thread
/// ([`Asked::by`]) and do the work in [`Asked::run`], on any other.
#[derive(Clone)]
pub(crate) struct Asked {
    starter: Starter,
    caller: Principal,
    /// Names the Ghostex pane a call with the token file came from.
    call: Option<(crate::audit::Caller, Option<crate::audit::ApprovalRef>)>,
}

tokio::task_local! {
    static ASKED: Asked;
}

impl Asked {
    pub(crate) fn by(state: &AppState, caller: &Principal) -> Self {
        Self {
            starter: Starter::of(state, caller),
            caller: caller.clone(),
            call: crate::audit::current_caller(),
        }
    }

    pub(crate) fn run<T>(self, work: impl FnOnce() -> T) -> T {
        ASKED.sync_scope(self, work)
    }

    /// An agent's when nobody said.
    fn now() -> Self {
        ASKED.try_with(Clone::clone).unwrap_or(Self {
            starter: Starter::Agent,
            caller: Principal::LocalAgent,
            call: None,
        })
    }
}

/// Whose request this thread works on.
pub(crate) fn starter() -> Starter {
    Asked::now().starter
}

/// A box about to start.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Start {
    /// `None`: it is still to be made.
    pub box_id: Option<String>,
    pub provider: CloudProviderId,
    /// For the card: `box-k3f of the project "shop"`.
    pub what: String,
    pub usd_per_hour: Option<f64>,
}

impl Start {
    /// Waking the box of `row`.
    pub(in crate::cloud_boxes) fn waking(row: &CloudBox) -> Self {
        let project = row.project_key.rsplit('/').next().unwrap_or_default();
        Self {
            box_id: Some(row.box_id.clone()),
            provider: row.provider.clone(),
            what: named(&row.name, project),
            usd_per_hour: known_price(&row.provider, row.size.as_deref()),
        }
    }

    /// Making one of `size` for the project `project`.
    pub(in crate::cloud_boxes) fn making(
        provider: &CloudProviderId,
        size: &str,
        project: &str,
    ) -> Self {
        Self {
            box_id: None,
            provider: provider.clone(),
            what: named(&format!("a new {} box", provider.label()), project),
            usd_per_hour: known_price(provider, Some(size)),
        }
    }

    /// What a yes for a box without a known price is kept under.
    pub(super) fn key(&self) -> &str {
        self.box_id
            .as_deref()
            .unwrap_or_else(|| self.provider.as_str())
    }
}

/// A project's name is anyone's words, so on the card it is short, plain and in quotes.
fn named(name: &str, project: &str) -> String {
    match one_line(project, 40) {
        Some(project) => format!("{name} of the project \"{project}\""),
        None => name.to_string(),
    }
}

/// What the service lists for exactly this size. The registry's own number falls back to the usual
/// size's price, which is no price for another one.
fn known_price(provider: &CloudProviderId, size: Option<&str>) -> Option<f64> {
    let sizes = prices::sizes(provider);
    match size {
        Some(id) => sizes.iter().find(|size| size.id == id)?.usd_per_hour,
        None if sizes.len() == 1 => sizes[0].usd_per_hour,
        None => None,
    }
}

/// A box an agent started, from then until it stopped.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    box_id: String,
    provider: CloudProviderId,
    usd_per_hour: f64,
    from_ms: i64,
    until_ms: Option<i64>,
}

static CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn change() -> std::sync::MutexGuard<'static, ()> {
    CHANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read(paths: &GxserverPaths) -> Answer<Vec<Started>> {
    match store::setting(paths, STARTED)? {
        Some(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        None => Ok(Vec::new()),
    }
}

fn save(paths: &GxserverPaths, mut rows: Vec<Started>) -> Answer<()> {
    let old = now_ms() - KEEP_MS;
    rows.retain(|row| row.until_ms.is_none_or(|until| until > old));
    let text = serde_json::to_string(&rows).map_err(|error| error.to_string())?;
    store::save_setting(paths, STARTED, &text)
}

/// Until when the box of `row` ran; `None` while it does.
fn stopped(boxes: &[CloudBox], row: &Started, now: i64) -> Option<i64> {
    if row.until_ms.is_some() {
        return row.until_ms;
    }
    let Some(cloud_box) = boxes.iter().find(|one| one.box_id == row.box_id) else {
        return Some(row.from_ms);
    };
    if registry::is_starting(&row.box_id) {
        return None;
    }
    // The service never made its machine.
    if cloud_box.provider_box_id.is_none() {
        return Some(row.from_ms);
    }
    match cloud_box.state {
        CloudBoxState::Paused | CloudBoxState::Stopped | CloudBoxState::Deleted => Some(
            cloud_box
                .stopped_at
                .as_deref()
                .and_then(parse_millis)
                .filter(|at| (row.from_ms..=now).contains(at))
                .unwrap_or(now),
        ),
        _ => None,
    }
}

/// As last heard from the services: a start that failed says nothing about the machine.
fn boxes(paths: &GxserverPaths) -> Answer<Vec<CloudBox>> {
    let stored = super::super::store::list_boxes(paths).map_err(|error| error.message)?;
    Ok(stored.into_iter().map(|stored| stored.row).collect())
}

/// Notes the boxes that stopped, once the registry has heard of it.
pub(in crate::cloud_boxes) fn note_stopped(paths: &GxserverPaths) -> Answer<()> {
    let _one = change();
    let mut rows = read(paths)?;
    if rows.iter().all(|row| row.until_ms.is_some()) {
        return Ok(());
    }
    let (boxes, now) = (boxes(paths)?, now_ms());
    for row in rows.iter_mut().filter(|row| row.from_ms < now - YOUNG_MS) {
        row.until_ms = stopped(&boxes, row, now);
    }
    save(paths, rows)
}

/// The service was disconnected: nobody hears any more when its boxes stop.
pub(super) fn forget_provider(paths: &GxserverPaths, provider: &CloudProviderId) -> Answer<()> {
    let _one = change();
    // What can't be read is no reason to stay connected.
    let Ok(mut rows) = read(paths) else {
        return Ok(());
    };
    let now = now_ms();
    for row in rows.iter_mut().filter(|row| row.provider == *provider) {
        row.until_ms.get_or_insert(now);
    }
    save(paths, rows)
}

/// What the boxes agents started cost since `since`.
pub(super) fn cost(paths: &GxserverPaths, since: i64, now: i64) -> Answer<f64> {
    let rows = read(paths)?;
    if rows.is_empty() {
        return Ok(0.0);
    }
    let boxes = boxes(paths)?;
    Ok(rows
        .iter()
        .map(|row| {
            let until = stopped(&boxes, row, now).unwrap_or(now);
            let ms = (until - row.from_ms.max(since)).max(0);
            ms as f64 / 3_600_000.0 * row.usd_per_hour
        })
        .fold(0.0, |total, usd| total + usd))
}

/// Why an agent can't start this box as things are.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Needs {
    /// The day's limit is used up.
    MoreMoney,
    /// Ghostex knows no price for it.
    APrice,
}

pub(super) fn needs(paths: &GxserverPaths, start: &Start) -> Answer<Option<Needs>> {
    Ok(match start.usd_per_hour {
        Some(usd) if usd <= 0.0 => None,
        Some(_) => (!limits::has_room(paths, true)?).then_some(Needs::MoreMoney),
        // It can't count toward the limit, so the owner's yes to the box is all it needs.
        None => (!is_allowed(paths, start.key())?).then_some(Needs::APrice),
    })
}

fn allowed(paths: &GxserverPaths) -> Answer<Map<String, Value>> {
    match store::setting(paths, ALLOWED)? {
        Some(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        None => Ok(Map::new()),
    }
}

pub(super) fn is_allowed(paths: &GxserverPaths, key: &str) -> Answer<bool> {
    let day = allowed(paths)?
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(day.is_some_and(|day| day.is_empty() || day == limits::today()))
}

/// The owner said yes to agents starting the box `key`, whose price isn't known.
pub(super) fn allow(paths: &GxserverPaths, key: &str, keep: bool) -> Answer<()> {
    let _one = change();
    let (mut all, today) = (allowed(paths)?, limits::today());
    all.retain(|_, day| day == "" || *day == today);
    // One kept already stays so.
    if keep || all.get(key).is_none() {
        let day = if keep { String::new() } else { today };
        all.insert(key.to_string(), Value::String(day));
    }
    store::save_setting(paths, ALLOWED, &Value::Object(all).to_string())
}

/// Lets a box start and counts it from now on, or says why not. The last check before the service
/// hears of it, whatever way the call came.
pub(in crate::cloud_boxes) fn begin(
    paths: &GxserverPaths,
    starter: Starter,
    box_id: &str,
    start: &Start,
) -> Result<(), DomainStateError> {
    let told = |message: String| DomainStateError::bad_request(message);
    let _one = change();
    let mut rows = match read(paths) {
        Ok(rows) => rows,
        // The user's own start needs none of it.
        Err(_) if starter == Starter::User => return Ok(()),
        Err(error) => return Err(told(error)),
    };
    let (boxes, now) = (boxes(paths).map_err(told)?, now_ms());
    if starter == Starter::Agent {
        match needs(paths, start).map_err(told)? {
            None => {}
            Some(Needs::MoreMoney) => limits::check(paths, true).map_err(told)?,
            Some(Needs::APrice) => {
                return Err(told(format!(
                    "Ghostex knows no price for {}, so the user has to allow it first.",
                    start.what
                )))
            }
        }
    }
    // An earlier start of this box ends here: what comes now is its own.
    for row in rows.iter_mut().filter(|row| row.box_id == box_id) {
        row.until_ms = Some(stopped(&boxes, row, now).unwrap_or(now));
    }
    if starter == Starter::Agent {
        rows.push(Started {
            box_id: box_id.to_string(),
            provider: start.provider.clone(),
            usd_per_hour: start.usd_per_hour.unwrap_or(0.0),
            from_ms: now,
            until_ms: None,
        });
    }
    save(paths, rows).map_err(told)
}

/// The box a call would start, when it starts one. One that is refused anyway starts none.
pub(super) fn start_of(state: &AppState, params: &Map<String, Value>) -> Option<Start> {
    let action = params.get("action").and_then(Value::as_str)?;
    match CloudBoxesAction::from_wire(action) {
        CloudBoxesAction::Create => {
            let request: CreateParams = typed(params).ok()?;
            match &request.reuse_box_id {
                Some(box_id) => start_of_box(state, box_id),
                None => create::planned(state, &request).ok().flatten(),
            }
        }
        CloudBoxesAction::Resume => {
            let request: BoxParams = typed(params).ok()?;
            start_of_box(state, &request.box_id)
        }
        _ => None,
    }
}

fn wakes(row: &CloudBox) -> bool {
    row.state.wakes_on_send() || row.state == CloudBoxState::Failed
}

fn start_of_box(state: &AppState, box_id: &str) -> Option<Start> {
    let row = registry::row(&state.paths, box_id).ok()?;
    (wakes(&row) && !registry::is_starting(box_id) && row.provider_box_id.is_some())
        .then(|| Start::waking(&row))
}

/// [`begin`]'s check for a start inside gxserver, on the thread of the request that led to it: past
/// the limit the user gets the card, from whoever made that request, and the start is refused.
pub(in crate::cloud_boxes) fn check_inside(
    state: &AppState,
    box_id: &str,
) -> Result<(), DomainStateError> {
    let Asked {
        starter,
        caller,
        call,
    } = Asked::now();
    if starter == Starter::User {
        return Ok(());
    }
    if let Some(start) = start_of_box(state, box_id) {
        return crate::audit::within_caller_sync(call, || raise::ask_inside(state, &caller, start));
    }
    // Another start of it is under way, which `begin` would refuse to join past the limit.
    let Ok(row) = registry::row(&state.paths, box_id) else {
        return Ok(());
    };
    if !(wakes(&row) && registry::is_starting(box_id)) {
        return Ok(());
    }
    match needs(&state.paths, &Start::waking(&row)) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(DomainStateError::bad_request(format!(
            "{} is still starting. Try again in a minute.",
            row.name
        ))),
        Err(error) => Err(DomainStateError::bad_request(error)),
    }
}
