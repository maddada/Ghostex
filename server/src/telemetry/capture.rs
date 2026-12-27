/*
CDXC:Telemetry 2026-08-26:
The emitter surface every instrumentation site calls. One function per event, so
a call site never assembles a property map by hand and therefore never has the
opportunity to put a string of its own into one.

Each of these is fire-and-forget and cheap: a gate check, a validation, and a
push onto an in-memory queue. None of them touch the network, the disk, or
SQLite, so they are safe to call from inside a request handler or a DB write.
*/

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{
    extensions::ExtensionRef,
    queue::{capture, capture_throttled},
    taxonomy::{self, PropertyValue},
};

/// Resolve what a session row may report about its agent: a known catalog id,
/// or `"custom"`. Custom binary basenames are inspected locally only to map
/// known catalog binaries and never leave the machine.
pub fn session_agent_id(session: &Value) -> &'static str {
    let agent_id = session.get("agentId").and_then(Value::as_str);
    let command = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentCommand"))
        .and_then(Value::as_str);
    taxonomy::resolve_agent(agent_id, command)
}

fn agent_properties(agent: &'static str) -> Vec<(&'static str, PropertyValue)> {
    vec![("agent", PropertyValue::Enum(agent))]
}

/// Record client or agent-session activity for Q20's activity-gated daily
/// heartbeat and Q29's activity-gated weekly active count. Kept strictly in
/// memory until flushed (and never written to SQLite while `analyticsEnabled`
/// is false). No-op when telemetry is uninitialized or hard opted out.
fn note_active_usage() {
    let Some(telemetry) = super::queue::handle() else {
        return;
    };
    if super::gate::is_hard_opted_out(telemetry.paths()) {
        return;
    }
    super::state::record_activity();
}

/// Emit the disclosed minimal weekly active install count (`install.weekly_count`),
/// carrying strictly `analytics_enabled` and `$process_person_profile: false` (Q29).
pub fn install_weekly_count(analytics_enabled: bool) {
    super::queue::capture_weekly_count(analytics_enabled);
}

/// Both client-attach and surface-open events are noisy by nature — a browser
/// reconnects on every network blip, a user flips between mode tabs constantly —
/// and the question they answer ("does this person use the web app / the Kanban
/// board?") is answered just as well once an hour.
pub const CLIENT_CONNECTED_THROTTLE: Duration = Duration::from_secs(60 * 60);
pub const SURFACE_OPENED_THROTTLE: Duration = Duration::from_secs(60 * 60);
pub const RELIABILITY_ERROR_THROTTLE: Duration = Duration::from_secs(5 * 60);

/// How long an observed mobile `client-hello` suppresses the legacy keep-awake
/// `client_os = null` fallback. 11.2.1+ phones always send `ghostex client-hello`
/// with their real OS (`android`/`ios`), while keep-awake renews every 60s and
/// can otherwise race ahead of the hourly hello after a restart or window expiry.
const MOBILE_HELLO_SUPPRESS_DAYS: i64 = 30;
/// Grace window on a fresh install before emitting the legacy `client_os = null`
/// fallback, so an initial keep-awake renewal that arrives a second before
/// `client-hello` cannot double-fire. Pre-2026-09-03 phones renew every 60s and
/// still emit on their second renewal.
const LEGACY_MOBILE_GRACE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct MobileHelloState {
    loaded_from_db: bool,
    last_hello_utc: Option<chrono::DateTime<chrono::Utc>>,
    first_legacy_seen: Option<Instant>,
}

fn mobile_hello_state() -> &'static Mutex<MobileHelloState> {
    static STATE: OnceLock<Mutex<MobileHelloState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(MobileHelloState::default()))
}

fn load_mobile_hello_if_needed(state: &mut MobileHelloState) {
    if state.loaded_from_db {
        return;
    }
    state.loaded_from_db = true;
    let Some(telemetry) = super::queue::handle() else {
        return;
    };
    if let Ok(db) = crate::storage::open_gxserver_database(telemetry.paths()) {
        state.last_hello_utc = super::state::read_last_mobile_hello_at(&db);
    }
}

fn note_mobile_hello_seen() {
    let now = chrono::Utc::now();
    let should_persist = {
        let mut state = mobile_hello_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        load_mobile_hello_if_needed(&mut state);
        let stale = state
            .last_hello_utc
            .is_none_or(|previous| now.signed_duration_since(previous).num_minutes() >= 55);
        state.last_hello_utc = Some(now);
        state.loaded_from_db = true;
        stale
    };
    if !should_persist {
        return;
    }
    let Some(telemetry) = super::queue::handle() else {
        return;
    };
    if !telemetry.is_enabled() {
        return;
    }
    if let Ok(db) = crate::storage::open_gxserver_database(telemetry.paths()) {
        super::state::write_last_mobile_hello_at(
            &db,
            &now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        );
    }
}

/// Clear in-memory mobile-hello memory when analytics are disabled.
pub(super) fn reset_mobile_hello_cache() {
    if let Ok(mut state) = mobile_hello_state().lock() {
        *state = MobileHelloState::default();
    }
}

/// A new agent session was created. Terminal sessions are deliberately not
/// counted here: they carry no agent, and reporting every one of them as
/// `custom` would drown the agent-CLI distribution this event exists to measure.
pub fn session_started(session: &Value) {
    note_active_usage();
    capture(
        taxonomy::EVENT_SESSION_STARTED,
        &agent_properties(session_agent_id(session)),
    );
    onboarding_milestone("first_session");
}

/// A prompt was dispatched to an agent. `source` must already be one of the
/// taxonomy's members; callers resolve it through [`super::taxonomy::match_enum`]
/// or one of the mapping helpers below, so an unrecognised route emits nothing
/// rather than inventing a bucket.
pub fn prompt_sent(session: &Value, source: &'static str) {
    note_active_usage();
    let mut properties = agent_properties(session_agent_id(session));
    properties.push(("source", PropertyValue::Enum(source)));
    capture(taxonomy::EVENT_PROMPT_SENT, &properties);
    onboarding_milestone("first_prompt");
}

/// What a connecting web or mobile client said about itself. Every field is
/// optional because the two legacy signals (a keep-awake lease from an older
/// phone app, a browser with an unrecognised User-Agent) carry none of it.
#[derive(Clone, Debug, Default)]
pub struct ClientPlatform {
    /// A `taxonomy::CLIENT_PLATFORMS` member.
    pub os: Option<&'static str>,
    /// Already clamped by `taxonomy::normalize_version_string`.
    pub os_version: Option<String>,
    pub app_version: Option<String>,
}

/// A web or mobile client attached. Throttled per `(client, client_os)` so a
/// legacy `client_os = None` keep-awake ping can never suppress an explicit
/// `client-hello` carrying `android`/`ios`, and an iPhone plus Android phone
/// using the same machine both report cleanly.
pub fn client_connected(client: &'static str, platform: ClientPlatform) {
    note_active_usage();
    if client == "mobile" && platform.os.is_some() {
        note_mobile_hello_seen();
    }
    let mut properties = vec![("client", PropertyValue::Enum(client))];
    if let Some(os) = platform.os {
        properties.push(("client_os", PropertyValue::Enum(os)));
    }
    if let Some(os_version) = platform.os_version {
        properties.push(("client_os_version", PropertyValue::Version(os_version)));
    }
    if let Some(app_version) = platform.app_version {
        properties.push(("client_app_version", PropertyValue::Version(app_version)));
    }
    let throttle_key = format!("{client}:{}", platform.os.unwrap_or("unknown"));
    capture_throttled(
        taxonomy::EVENT_CLIENT_CONNECTED,
        &throttle_key,
        CLIENT_CONNECTED_THROTTLE,
        &properties,
    );
}

/// Legacy mobile attach signal inferred from a `mobile-*` keep-awake lease.
/// Suppressed whenever this install has seen an explicit `ghostex client-hello`
/// (all 11.2.1+ phones) within 30 days, and delayed briefly on first sight so a
/// keep-awake lease racing ahead of `client-hello` on connect never emits a
/// duplicate `client_os = null` event. Pre-2026-09-03 phones without
/// `client-hello` still report on their next 60s renewal.
pub fn mobile_keep_awake_connected() {
    note_active_usage();
    let should_emit = {
        let mut state = mobile_hello_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        load_mobile_hello_if_needed(&mut state);
        let recent_hello = state.last_hello_utc.is_some_and(|seen| {
            chrono::Utc::now().signed_duration_since(seen).num_days() < MOBILE_HELLO_SUPPRESS_DAYS
        });
        if recent_hello {
            false
        } else {
            let now = Instant::now();
            match state.first_legacy_seen {
                None => {
                    state.first_legacy_seen = Some(now);
                    false
                }
                Some(first) => now.duration_since(first) >= LEGACY_MOBILE_GRACE,
            }
        }
    };
    if should_emit {
        client_connected("mobile", ClientPlatform::default());
    }
}

/// Zero-PII onboarding funnel milestone (`taxonomy::ONBOARDING_STEPS`). The four
/// once-per-install milestones (`super::onboarding::FUNNEL_MILESTONES`) go through
/// [`onboarding_milestone`], wherever they come from. `screen` is the setup screen that was
/// showing when setup ended (`completed`, `skipped`); any other step carries none.
pub fn onboarding_step(step: &'static str, screen: Option<&'static str>) {
    if super::onboarding::FUNNEL_MILESTONES.contains(&step) {
        onboarding_milestone(step);
        return;
    }
    note_active_usage();
    if step == "started" {
        super::onboarding::note_started();
    }
    let ended = matches!(step, "completed" | "skipped");
    let mut properties = vec![("step", PropertyValue::Enum(step))];
    if let Some(screen) = screen.filter(|_| ended) {
        properties.push(("screen", PropertyValue::Enum(screen)));
    }
    capture(taxonomy::EVENT_ONBOARDING_STEP, &properties);
    if ended {
        super::gate::mark_onboarding_released();
        super::task::notify_activity();
    }
}

/// A once-per-install onboarding milestone (`first_session`, `first_prompt`,
/// `project_added`, `project_opened`): sent only while the first-run funnel this
/// install started is open, and only the first time (`super::onboarding`).
pub fn onboarding_milestone(step: &'static str) {
    if !super::onboarding::claim(step) {
        return;
    }
    capture(
        taxonomy::EVENT_ONBOARDING_STEP,
        &[("step", PropertyValue::Enum(step))],
    );
}

/// The user added a project from a client (`/api/addProjectPath`, `/api/createProject`); a
/// hidden or system project (a Remote Attach carrier) is not one.
pub fn project_added(project: &Value) {
    let visible = project.get("visibility").and_then(Value::as_str) != Some("hidden")
        && project
            .get("systemKind")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty);
    if visible {
        onboarding_milestone("project_added");
    }
}

/// How often the frequent `feature.used` actions (a Find search, a Live page
/// loaded in a browser) are counted per feature, action and client.
pub const FEATURE_USED_THROTTLE: Duration = Duration::from_secs(60 * 60);

/// One of Ghostex's own features was used (`taxonomy::FEATURES`, CDXC:Telemetry
/// 2026-12-06 in taxonomy.rs). `client` is set when gxserver knows who asked.
/// `searched` and a Live page `opened` are throttled to one per hour; the rest
/// count every time.
pub fn feature_used(feature: &'static str, action: &'static str, client: Option<&'static str>) {
    note_active_usage();
    let mut properties = vec![
        ("feature", PropertyValue::Enum(feature)),
        ("action", PropertyValue::Enum(action)),
    ];
    if let Some(client) = client {
        properties.push(("client", PropertyValue::Enum(client)));
    }
    if matches!((feature, action), (_, "searched") | ("live_page", "opened")) {
        let throttle_key = format!("{feature}:{action}:{}", client.unwrap_or("none"));
        capture_throttled(
            taxonomy::EVENT_FEATURE_USED,
            &throttle_key,
            FEATURE_USED_THROTTLE,
            &properties,
        );
    } else {
        capture(taxonomy::EVENT_FEATURE_USED, &properties);
    }
}

/// `achievement.earned`: which one, and how many are earned now (server/src/achievements/).
pub fn achievement_earned(achievement: &'static str, earned_count: usize) {
    note_active_usage();
    capture(
        taxonomy::EVENT_ACHIEVEMENT_EARNED,
        &[
            ("achievement", PropertyValue::Enum(achievement)),
            ("earned_count", PropertyValue::Number(earned_count as f64)),
        ],
    );
}

/// `getting_started.action`: what was done with the sidebar's Getting started card; `step` names
/// the step that was pressed.
pub fn getting_started(action: &'static str, step: Option<&'static str>, earned_count: usize) {
    note_active_usage();
    let mut properties = vec![
        ("action", PropertyValue::Enum(action)),
        ("earned_count", PropertyValue::Number(earned_count as f64)),
    ];
    if let Some(step) = step {
        properties.push(("step", PropertyValue::Enum(step)));
    }
    capture(taxonomy::EVENT_GETTING_STARTED, &properties);
}

/// `coordinator.started`: a coordinator was created or promoted on `version` (coordinators/versions.rs).
pub fn coordinator_started(version: String, agent: &'static str, model: &'static str) {
    note_active_usage();
    capture(
        taxonomy::EVENT_COORDINATOR_STARTED,
        &[
            ("version", PropertyValue::Version(version)),
            ("agent", PropertyValue::Enum(agent)),
            ("model", PropertyValue::Enum(model)),
        ],
    );
}

/// `coordinator.upgraded`: a coordinator moved from one version to another, `kind` `minor` (the
/// "What changed" note) or `major` (Upgrade to v2).
pub fn coordinator_upgraded(
    from: String,
    to: String,
    kind: &'static str,
    agent: &'static str,
    model: &'static str,
) {
    capture(
        taxonomy::EVENT_COORDINATOR_UPGRADED,
        &[
            ("from_version", PropertyValue::Version(from)),
            ("to_version", PropertyValue::Version(to)),
            ("kind", PropertyValue::Enum(kind)),
            ("agent", PropertyValue::Enum(agent)),
            ("model", PropertyValue::Enum(model)),
        ],
    );
}

/// One open coordinator as the daily `coordinator.daily` reports it.
#[derive(Clone, Debug)]
pub struct CoordinatorDaily {
    pub version: String,
    pub agent: &'static str,
    pub model: &'static str,
    pub thread_count: usize,
    pub open_thread_count: usize,
}

/// `coordinator.daily`: one event per open coordinator, sent in the daily heartbeat pass.
pub fn coordinator_daily(coordinator: &CoordinatorDaily) {
    capture(
        taxonomy::EVENT_COORDINATOR_DAILY,
        &coordinator_daily_properties(coordinator),
    );
}

/// The properties of one `coordinator.daily` (also shown by `/api/telemetryPreview`).
pub fn coordinator_daily_properties(
    coordinator: &CoordinatorDaily,
) -> Vec<(&'static str, PropertyValue)> {
    vec![
        (
            "version",
            PropertyValue::Version(coordinator.version.clone()),
        ),
        ("agent", PropertyValue::Enum(coordinator.agent)),
        ("model", PropertyValue::Enum(coordinator.model)),
        (
            "thread_count",
            PropertyValue::Number(coordinator.thread_count as f64),
        ),
        (
            "open_thread_count",
            PropertyValue::Number(coordinator.open_thread_count as f64),
        ),
    ]
}

/// The `feature.used` client a request came from: the desktop (owner), a paired
/// phone (device), or the `ghostex` CLI and agents (session token).
pub fn feature_client_for(caller: &crate::security::Principal) -> Option<&'static str> {
    use crate::security::Principal;
    match caller {
        Principal::Owner { .. } => Some("desktop"),
        Principal::Device { .. } => Some("mobile"),
        Principal::Session { .. } | Principal::LocalAgent => Some("cli"),
        _ => None,
    }
}

/// Zero-PII reliability failure counter (`taxonomy::RELIABILITY_ERROR_CATEGORIES`).
/// Throttled per `(category, agent_id)` so a retry loop never floods the queue.
pub fn reliability_error(category: &'static str, agent_id: Option<&str>) {
    reliability_error_properties(category, agent_id, None, None);
}

/// [`reliability_error`] with the closed `reason` a phone gives for `mobile_connect_failed`
/// (`taxonomy::MOBILE_CONNECT_FAILURE_REASONS`), throttled per reason too.
pub fn reliability_error_with_reason(
    category: &'static str,
    agent_id: Option<&str>,
    reason: Option<&'static str>,
) {
    reliability_error_properties(category, agent_id, None, reason);
}

/// [`reliability_error`] naming where an agent launch failed
/// (`taxonomy::RELIABILITY_ERROR_STAGES`).
pub fn reliability_error_at(
    category: &'static str,
    agent_id: Option<&str>,
    stage: Option<&'static str>,
) {
    reliability_error_properties(category, agent_id, stage, None);
}

fn reliability_error_properties(
    category: &'static str,
    agent_id: Option<&str>,
    stage: Option<&'static str>,
    reason: Option<&'static str>,
) {
    let normalized_agent = agent_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| taxonomy::normalize_agent_id(Some(value)));
    let mut properties = vec![("category", PropertyValue::Enum(category))];
    if let Some(agent) = normalized_agent {
        properties.push(("agent_id", PropertyValue::Enum(agent)));
    }
    if let Some(stage) = stage {
        properties.push(("stage", PropertyValue::Enum(stage)));
    }
    if let Some(reason) = reason {
        properties.push(("reason", PropertyValue::Enum(reason)));
    }
    let throttle_key = format!(
        "{category}:{}:{}:{}",
        normalized_agent.unwrap_or("none"),
        stage.unwrap_or("none"),
        reason.unwrap_or("none")
    );
    capture_throttled(
        taxonomy::EVENT_RELIABILITY_ERROR,
        &throttle_key,
        RELIABILITY_ERROR_THROTTLE,
        &properties,
    );
}

/// [`reliability_error`] resolving the agent id from a session row, omitting
/// `agent_id` for plain terminal sessions.
pub fn reliability_error_for_session(category: &'static str, session: &Value) {
    reliability_error_for_session_at(category, session, None);
}

/// [`reliability_error_for_session`] naming where an agent launch failed.
pub fn reliability_error_for_session_at(
    category: &'static str,
    session: &Value,
    stage: Option<&'static str>,
) {
    let has_agent = session
        .get("agentId")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
        || session
            .pointer("/runtimeSettings/agentCommand")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
    let agent = has_agent.then(|| session_agent_id(session));
    reliability_error_at(category, agent, stage);
}

/*
CDXC:Telemetry 2026-11-20:
User: "add PostHog tracking for Boosts used in a message and for extensions (I
want to know usage of those two)". Installs and uninstalls now say WHICH
extension: an official Store id (with the version installed) or `custom` for a
local or unlisted one, resolved through `extensions::resolve_extension`, so a
user's own extension name stops here. The id comes from the registry's answer,
not from the request, so it is the extension that was really installed.
*/
pub fn extension_installed(source: &'static str, id: Option<&str>, version: Option<&str>) {
    note_active_usage();
    let mut properties = vec![("source", PropertyValue::Enum(source))];
    if let Some(id) = id {
        let extension = super::extensions::resolve_store_extension(id);
        if let (ExtensionRef::Store(_), Some(version)) = (&extension, version) {
            if let Some(version) = taxonomy::normalize_version_string(version) {
                properties.push(("extension_version", PropertyValue::Version(version)));
            }
        }
        properties.push(("extension", PropertyValue::Extension(extension)));
    }
    capture(taxonomy::EVENT_EXTENSION_INSTALLED, &properties);
}

pub fn extension_uninstalled(id: Option<&str>) {
    note_active_usage();
    let mut properties = Vec::new();
    if let Some(id) = id {
        properties.push((
            "extension",
            PropertyValue::Extension(super::extensions::resolve_store_extension(id)),
        ));
    }
    capture(taxonomy::EVENT_EXTENSION_UNINSTALLED, &properties);
}

/// An extension was switched on or off: an installed one through Settings > Extensions (`kind`
/// `installed`), or a built-in one, noticed by the daily snapshot (`kind` `built_in`).
pub fn extension_toggled(extension: ExtensionRef, kind: &'static str, enabled: bool) {
    if kind != "built_in" {
        note_active_usage();
    }
    capture(
        if enabled {
            taxonomy::EVENT_EXTENSION_ENABLED
        } else {
            taxonomy::EVENT_EXTENSION_DISABLED
        },
        &[
            ("extension", PropertyValue::Extension(extension)),
            ("kind", PropertyValue::Enum(kind)),
        ],
    );
}

/*
CDXC:Telemetry 2026-11-20:
A message went to an agent with Boosts on it. Ghostex's own Boosts are named by
their id (gx-chat-core `extras::boosts::BOOSTS`, re-checked by the taxonomy).
Sent beside `prompt.sent`, on the same success path, with the same agent and
source.

CDXC:Telemetry 2026-12-19:
User: "lets please add stats to post hog about boost usage so we can tell which
are being used. i wanna remove ones that aren't needed later." and before merge:
"dont log custom boost usage pls at all only ours".
Only Ghostex's built-in Boosts emit usage events: a user-created Boost sends no
PostHog event at all (not even `"custom"` or a count). Alongside `boosts.used`
(per-message list of built-in Boosts, kept for backward compatibility), emit one
`boost.used` event per distinct built-in Boost so PostHog Trends can rank every
built-in Boost directly by `boost` or `category` without HogQL array joins.
*/
pub(super) fn boost_category(id: &str) -> Option<&'static str> {
    match ghostex_gx_chat_core::extras::boosts::boost(id).map(|boost| boost.category) {
        Some("show") => Some("show"),
        Some("do") => Some("actions"),
        Some("work") => Some("work"),
        _ => None,
    }
}

/// Deferred Boost usage payload handed to async/spawned delivery paths so events fire only when
/// prompt dispatch actually succeeds (never on launch acceptance alone). Built-in Boosts only.
#[derive(Clone, Debug)]
pub struct BoostUsage {
    pub session: Value,
    pub source: &'static str,
    pub built_in: Vec<&'static str>,
}

impl BoostUsage {
    pub fn record(self) {
        boosts_used(&self.session, self.source, self.built_in);
    }
}

pub(super) fn boost_usage_events(
    session: &Value,
    source: &'static str,
    built_in: &[&'static str],
) -> Vec<(&'static str, Vec<(&'static str, PropertyValue)>)> {
    let resolved: Vec<(&'static str, &'static str)> = built_in
        .iter()
        .filter_map(|id| {
            let boost = ghostex_gx_chat_core::extras::boosts::boost(id)?;
            let category = boost_category(boost.id)?;
            Some((boost.id, category))
        })
        .collect();
    if resolved.is_empty() {
        return Vec::new();
    }
    let agent = session_agent_id(session);
    let mut events = Vec::with_capacity(resolved.len() + 1);
    for (id, category) in &resolved {
        let mut per_boost = agent_properties(agent);
        per_boost.push(("source", PropertyValue::Enum(source)));
        per_boost.push(("boost", PropertyValue::Enum(id)));
        per_boost.push(("category", PropertyValue::Enum(category)));
        events.push((taxonomy::EVENT_BOOST_USED, per_boost));
    }
    let mut summary = agent_properties(agent);
    summary.push(("source", PropertyValue::Enum(source)));
    summary.push((
        "boosts",
        PropertyValue::EnumList(resolved.into_iter().map(|(id, _)| id).collect()),
    ));
    events.push((taxonomy::EVENT_BOOSTS_USED, summary));
    events
}

pub fn boosts_used(session: &Value, source: &'static str, built_in: Vec<&'static str>) {
    let events = boost_usage_events(session, source, &built_in);
    if events.is_empty() {
        return;
    }
    note_active_usage();
    for (event, properties) in events {
        capture(event, &properties);
    }
}

/// The sidebar's layout changed (Settings), forwarded from
/// `/api/recordClientEvent`.
pub fn sidebar_layout_changed(layout: &'static str, source: &'static str) {
    note_active_usage();
    capture(
        taxonomy::EVENT_SIDEBAR_LAYOUT_CHANGED,
        &[
            ("layout", PropertyValue::Enum(layout)),
            ("source", PropertyValue::Enum(source)),
        ],
    );
}

/// Per-install effective session mode setting for every Native-capable agent family, plus
/// preferred view. Values are strictly closed enum members (`"native"` / `"terminal"`, `"chat"` /
/// `"terminal"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstallSessionModes {
    pub preferred_view: &'static str,
    pub antigravity: &'static str,
    pub claude: &'static str,
    pub codex: &'static str,
}

impl InstallSessionModes {
    pub fn native_agent_count(&self) -> usize {
        [self.antigravity, self.claude, self.codex]
            .into_iter()
            .filter(|mode| *mode == "native")
            .count()
    }
}

pub fn resolve_install_session_modes(settings: Option<&Value>) -> InstallSessionModes {
    let map = settings.and_then(Value::as_object);
    let preferred_view = map
        .and_then(|map| map.get("preferredAgentInterface"))
        .and_then(Value::as_str)
        .and_then(|value| taxonomy::match_enum(taxonomy::INTERFACE_KINDS, value))
        .unwrap_or("chat");
    let mode_for = |family: &str| {
        if map.is_some_and(|map| crate::acp::agent_acp_enabled(map, family)) {
            "native"
        } else {
            "terminal"
        }
    };
    InstallSessionModes {
        preferred_view,
        antigravity: mode_for("antigravity"),
        claude: mode_for("claude"),
        codex: mode_for("codex"),
    }
}

/// Per-install session mode state, emitted on app start and whenever `agentSessionMode` or
/// `preferredAgentInterface` changes. Also refreshes the person profile (`$set`).
pub fn session_mode_state(trigger: &'static str, client: &'static str, modes: InstallSessionModes) {
    let person = PropertyValue::PersonSet(vec![
        ("interface", PropertyValue::Enum(modes.preferred_view)),
        ("antigravity_mode", PropertyValue::Enum(modes.antigravity)),
        ("claude_mode", PropertyValue::Enum(modes.claude)),
        ("codex_mode", PropertyValue::Enum(modes.codex)),
    ]);
    capture(
        taxonomy::EVENT_SESSION_MODE_STATE,
        &[
            ("trigger", PropertyValue::Enum(trigger)),
            ("client", PropertyValue::Enum(client)),
            ("preferred_view", PropertyValue::Enum(modes.preferred_view)),
            ("antigravity_mode", PropertyValue::Enum(modes.antigravity)),
            ("claude_mode", PropertyValue::Enum(modes.claude)),
            ("codex_mode", PropertyValue::Enum(modes.codex)),
            (
                "native_agent_count",
                PropertyValue::Number(modes.native_agent_count() as f64),
            ),
            (taxonomy::PERSON_SET_KEY, person),
        ],
    );
}

/// Throttled `session_mode.state` for mobile connect (`client.connected` shares the same 1h window).
pub fn session_mode_state_throttled(
    trigger: &'static str,
    client: &'static str,
    modes: InstallSessionModes,
) {
    let person = PropertyValue::PersonSet(vec![
        ("interface", PropertyValue::Enum(modes.preferred_view)),
        ("antigravity_mode", PropertyValue::Enum(modes.antigravity)),
        ("claude_mode", PropertyValue::Enum(modes.claude)),
        ("codex_mode", PropertyValue::Enum(modes.codex)),
    ]);
    capture_throttled(
        taxonomy::EVENT_SESSION_MODE_STATE,
        &format!("{client}:{trigger}"),
        CLIENT_CONNECTED_THROTTLE,
        &[
            ("trigger", PropertyValue::Enum(trigger)),
            ("client", PropertyValue::Enum(client)),
            ("preferred_view", PropertyValue::Enum(modes.preferred_view)),
            ("antigravity_mode", PropertyValue::Enum(modes.antigravity)),
            ("claude_mode", PropertyValue::Enum(modes.claude)),
            ("codex_mode", PropertyValue::Enum(modes.codex)),
            (
                "native_agent_count",
                PropertyValue::Number(modes.native_agent_count() as f64),
            ),
            (taxonomy::PERSON_SET_KEY, person),
        ],
    );
}

/// One Terminal <-> Native switch (live session switch or Settings mode toggle). Also accumulates
/// into the daily rollup counter when analytics are enabled. `chat_state` (one of
/// `taxonomy::SESSION_MODE_CHAT_STATES`) is what the Native chat was doing when it was switched
/// away from; `None` leaves the property out.
pub fn session_mode_switched(
    agent: &'static str,
    direction: &'static str,
    source: &'static str,
    client: &'static str,
    chat_state: Option<&'static str>,
) {
    let Some(telemetry) = super::queue::handle() else {
        return;
    };
    if !telemetry.is_enabled() {
        return;
    }
    note_active_usage();
    super::state::record_pending_switch(direction, source);
    let mut properties = vec![
        ("agent", PropertyValue::Enum(agent)),
        ("direction", PropertyValue::Enum(direction)),
        ("source", PropertyValue::Enum(source)),
        ("client", PropertyValue::Enum(client)),
    ];
    if let Some(chat_state) = chat_state {
        properties.push(("chat_state", PropertyValue::Enum(chat_state)));
    }
    capture(taxonomy::EVENT_SESSION_MODE_SWITCHED, &properties);
}

/// Live (running) sessions across Native-capable families, split by Native vs Terminal mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveSessionModeCounts {
    pub antigravity_native: usize,
    pub antigravity_terminal: usize,
    pub claude_native: usize,
    pub claude_terminal: usize,
    pub codex_native: usize,
    pub codex_terminal: usize,
}

impl LiveSessionModeCounts {
    pub fn record(&mut self, family: &str, is_native: bool) {
        match (family, is_native) {
            ("antigravity", true) => self.antigravity_native += 1,
            ("antigravity", false) => self.antigravity_terminal += 1,
            ("claude", true) => self.claude_native += 1,
            ("claude", false) => self.claude_terminal += 1,
            ("codex", true) => self.codex_native += 1,
            ("codex", false) => self.codex_terminal += 1,
            _ => {}
        }
    }

    pub fn native_total(&self) -> usize {
        self.antigravity_native + self.claude_native + self.codex_native
    }

    pub fn terminal_total(&self) -> usize {
        self.antigravity_terminal + self.claude_terminal + self.codex_terminal
    }
}

/// Daily rollup of live sessions by agent family x mode and switches by direction x entry point.
pub fn session_mode_daily_rollup(
    modes: InstallSessionModes,
    live: LiveSessionModeCounts,
    switches: super::state::SessionModeSwitchCounts,
) {
    capture(
        taxonomy::EVENT_SESSION_MODE_DAILY_ROLLUP,
        &[
            ("preferred_view", PropertyValue::Enum(modes.preferred_view)),
            ("antigravity_mode", PropertyValue::Enum(modes.antigravity)),
            ("claude_mode", PropertyValue::Enum(modes.claude)),
            ("codex_mode", PropertyValue::Enum(modes.codex)),
            (
                "live_antigravity_native",
                PropertyValue::Number(live.antigravity_native as f64),
            ),
            (
                "live_antigravity_terminal",
                PropertyValue::Number(live.antigravity_terminal as f64),
            ),
            (
                "live_claude_native",
                PropertyValue::Number(live.claude_native as f64),
            ),
            (
                "live_claude_terminal",
                PropertyValue::Number(live.claude_terminal as f64),
            ),
            (
                "live_codex_native",
                PropertyValue::Number(live.codex_native as f64),
            ),
            (
                "live_codex_terminal",
                PropertyValue::Number(live.codex_terminal as f64),
            ),
            (
                "live_native_total",
                PropertyValue::Number(live.native_total() as f64),
            ),
            (
                "live_terminal_total",
                PropertyValue::Number(live.terminal_total() as f64),
            ),
            (
                "switches_to_native_pill",
                PropertyValue::Number(switches.to_native_pill as f64),
            ),
            (
                "switches_to_native_more_menu",
                PropertyValue::Number(switches.to_native_more_menu as f64),
            ),
            (
                "switches_to_native_bulk_modal",
                PropertyValue::Number(switches.to_native_bulk_modal as f64),
            ),
            (
                "switches_to_native_settings",
                PropertyValue::Number(switches.to_native_settings as f64),
            ),
            (
                "switches_to_native_other",
                PropertyValue::Number(switches.to_native_other as f64),
            ),
            (
                "switches_to_native_total",
                PropertyValue::Number(switches.to_native_total() as f64),
            ),
            (
                "switches_to_terminal_more_menu",
                PropertyValue::Number(switches.to_terminal_more_menu as f64),
            ),
            (
                "switches_to_terminal_settings",
                PropertyValue::Number(switches.to_terminal_settings as f64),
            ),
            (
                "switches_to_terminal_other",
                PropertyValue::Number(switches.to_terminal_other as f64),
            ),
            (
                "switches_to_terminal_total",
                PropertyValue::Number(switches.to_terminal_total() as f64),
            ),
        ],
    );
}

/// The desktop startup ping, forwarded from `/api/recordClientEvent`.
pub fn app_launched(
    app_version: String,
    linux_desktop: Option<&'static str>,
    linux_session: Option<&'static str>,
) {
    note_active_usage();
    let mut properties = vec![
        ("client", PropertyValue::Enum("desktop")),
        ("app_version", PropertyValue::Version(app_version)),
    ];
    if let Some(desktop) = linux_desktop {
        properties.push(("linux_desktop", PropertyValue::Enum(desktop)));
    }
    if let Some(session) = linux_session {
        properties.push(("linux_session", PropertyValue::Enum(session)));
    }
    capture(taxonomy::EVENT_APP_LAUNCHED, &properties);
}

/// The properties of one `surface.opened`, built in one place so the loopback
/// handler and the tests agree on its shape.
pub fn surface_opened_properties(
    surface: &'static str,
    extension: Option<&ExtensionRef>,
    client: Option<&'static str>,
) -> Vec<(&'static str, PropertyValue)> {
    let mut properties = vec![("surface", PropertyValue::Enum(surface))];
    if let Some(extension) = extension {
        properties.push(("extension", PropertyValue::Extension(extension.clone())));
    }
    if let Some(client) = client {
        properties.push(("client", PropertyValue::Enum(client)));
    }
    properties
}

/// The throttle window a `surface.opened` claims: one per client, surface and
/// (for an extension view) reported extension id.
pub fn surface_opened_throttle_key(
    surface: &'static str,
    extension: Option<&ExtensionRef>,
    client: Option<&'static str>,
) -> String {
    let client = client.unwrap_or("desktop");
    match extension {
        Some(extension) => format!("{client}:{surface}:{}", extension.throttle_key()),
        None => format!("{client}:{surface}"),
    }
}

/*
CDXC:Telemetry 2026-10-27:
A view opened on the desktop or the phone, forwarded from
`/api/recordClientEvent`. Still one event per view per hour rather than one per
open: the question is "which views get used most", and a raw open count is
dominated by someone flipping between two tabs fifty times in a minute. One
event per view per hour counts the hours a view was in use (and, by distinct
id, how many people use it), which ranks views honestly without flooding
PostHog. Extension views get their own window per reported id, so ten different
extensions opened in one hour are ten data points, not one.
*/
pub fn surface_opened(
    surface: &'static str,
    extension: Option<ExtensionRef>,
    client: Option<&'static str>,
) {
    note_active_usage();
    capture_throttled(
        taxonomy::EVENT_SURFACE_OPENED,
        &surface_opened_throttle_key(surface, extension.as_ref(), client),
        SURFACE_OPENED_THROTTLE,
        &surface_opened_properties(surface, extension.as_ref(), client),
    );
}

/*
The `diagnosticInputSource` tag that already rides every `/api/sendSessionMessage`
job, mapped onto the prompt-source enum.

This is an explicit ALLOW table, not a prefix sniff, and that matters: the same
endpoint carries gxserver's own non-prompt writes (auto-title generation, the
fork rename, the remote rename). Those tags are simply absent from the table, so
they resolve to `None` and emit nothing — a rename is not a prompt, and counting
it as one would inflate every per-user prompt metric.

`external-api` is the default tag for an untagged caller, and the only untagged
caller that actually sends a user's prompt is `gx sendMessage`, so it maps to
`cli`.
*/
pub fn prompt_source_for_diagnostic_input_source(source: &str) -> Option<&'static str> {
    match source.trim() {
        "automation" => Some("automation"),
        "board" => Some("board"),
        "cli" | "external-api" => Some("cli"),
        "quick_action" => Some("quick_action"),
        "terminal" => Some("terminal"),
        "session-chat-message" => Some("chat"),
        "worktree-first-prompt" => Some("chat"),
        _ => None,
    }
}
