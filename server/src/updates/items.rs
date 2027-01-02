//! The list Settings > Updates draws: one item per thing this computer uses that Ghostex can
//! update, read from the sources their own Settings rows read.
//!
//! An item is `{ id, kind, group, name, icon, detail, installed, latest, summary, state, progress,
//! note, error, canUpdate, canAuto, auto, topBar, counts, inUse, major }`. `state` is one of
//! `available`, `updating`, `failed`, `needsYou`, `checking`, `unknown` (Ghostex can't tell, such as
//! Cursor's dated builds) and `upToDate`. `topBar` says the item lights the chat's top bar badge
//! (Q1362); `counts` is `topBar` with something to do now, or a failure. A failure the user
//! dismissed reads as the state the item would have without it (`settledState`, internal).
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use ghostex_settings_catalog::update_checks::{update_check_interval_in, UpdateCheckKind};

use super::store;
use crate::agent_cli::catalog::{Definition, CATALOG};
use crate::agent_cli::latest::version_in;
use crate::domain::DomainRepository;
use crate::presentation::presentation_activity;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// How long the extension catalog is reused (it is a download).
const CATALOG_TTL: Duration = Duration::from_secs(60 * 60);
/// An agent used this recently counts as in use (Q1362).
const RECENT_USE: chrono::Duration = chrono::Duration::days(7);

/// The kinds gxserver checks, each on its own schedule (Settings > Updates > Checking for updates).
/// Ghostex's own releases are the desktop's check; its row here only reads what the app knows.
const CHECKED_KINDS: [UpdateCheckKind; 3] = [
    UpdateCheckKind::Agents,
    UpdateCheckKind::Tools,
    UpdateCheckKind::Extensions,
];

/// One kind's items as its last check read them.
struct GroupCheck {
    at: Instant,
    /// When, in milliseconds since 1970 ("Checked 4 min ago").
    at_ms: i64,
    items: Vec<Value>,
    /// Read again at the next list when the kind is on a schedule: an item of it changed since
    /// (`changed`), or a row was mid-update when it was read.
    stale: bool,
}

static GROUPS: std::sync::LazyLock<std::sync::Mutex<HashMap<UpdateCheckKind, GroupCheck>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
static COLLECTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Bumped by `changed`, so a check that ran while an update finished is read again.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static EXTENSION_CATALOG: std::sync::Mutex<Option<(Instant, HashMap<String, String>)>> =
    std::sync::Mutex::new(None);

/// Agents whose install or update job ended since the last list (`agent_job_ended`).
static ENDED_AGENT_JOBS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The kind an item id belongs to (`None` for the rows every list reads anyway: Ghostex and the
/// extension components).
fn kind_of(id: &str) -> Option<UpdateCheckKind> {
    if id.starts_with("agent:") {
        Some(UpdateCheckKind::Agents)
    } else if id.starts_with("helper:") || id.starts_with("tool:") || id == EASY_CONNECT_ITEM {
        Some(UpdateCheckKind::Tools)
    } else if id.starts_with("extension:") {
        Some(UpdateCheckKind::Extensions)
    } else {
        None
    }
}

/// Item `id` changed (an update or install of it ended): its kind is read again at the next list
/// when the kind is on a schedule; a kind set to Only on Check now keeps its last check. After an
/// update that worked, the row reads as up to date at once either way. An agent's row is read
/// again by itself when its job ends (`agent_job_ended`).
///
/// CDXC:Updates 2026-11-19 FIX: review of adce25cd5. WHY: marking every checked kind to be read
/// again after any install, or after the Ghostex card's switch, re-checked (and then auto-updated)
/// kinds set to Only on Check now.
pub(crate) fn changed(id: &str, updated: bool) {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(agent) = id.strip_prefix("agent:") {
        agent_job_ended(agent);
    }
    let Some(kind) = kind_of(id) else {
        return;
    };
    let mut groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(group) = groups.get_mut(&kind) else {
        return;
    };
    group.stale = true;
    if updated && kind != UpdateCheckKind::Agents {
        if let Some(item) = group.items.iter_mut().find(|item| item["id"] == id) {
            if item["latest"].is_string() {
                item["installed"] = item["latest"].clone();
            }
            // Whatever the check stored (an update, an Install in Not installed, a failure, a
            // row caught mid-update), it is in place now.
            if matches!(
                item["state"].as_str(),
                Some("available" | "notInstalled" | "failed" | "updating")
            ) {
                item["state"] = json!("upToDate");
                item["canInstall"] = json!(false);
                item["error"] = Value::Null;
                item["progress"] = Value::Null;
            }
        }
    }
}

/// An agent's install or update job ended (Settings > Agents, or an Update here): the next list
/// reads that one agent again and puts its row in the Agents check, whatever the setting, since
/// only that agent runs.
pub(crate) fn agent_job_ended(agent: &str) {
    let mut ended = ENDED_AGENT_JOBS.lock().unwrap_or_else(|e| e.into_inner());
    if !ended.iter().any(|known| known == agent) {
        ended.push(agent.to_string());
    }
}

/// Whether an agent's job ended after the last list took the agents to read again: a list that was
/// reading one agent when another's job ended answers with the other's row from before its update.
pub(super) fn rows_pending() -> bool {
    !ENDED_AGENT_JOBS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty()
}

/// Reads again the agents whose job ended, into the Agents check (never an agent turned off, whose
/// row goes instead).
async fn reread_ended_agents(state: &AppState, usage: &Usage) {
    let ended = std::mem::take(&mut *ENDED_AGENT_JOBS.lock().unwrap_or_else(|e| e.into_inner()));
    if ended.is_empty()
        || !usage.read_ok
        || !GROUPS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&UpdateCheckKind::Agents)
    {
        return;
    }
    let home = state.paths.agent_config_home_dir().to_path_buf();
    for agent in ended {
        let row = if usage.enabled.contains(&agent) {
            match crate::agent_cli::endpoint::read_agent(&home, &agent).await {
                Ok(answer) => agent_item(&answer, usage)
                    .or_else(|| super::missing::missing_agent_item(&answer)),
                Err(_) => continue,
            }
        } else {
            None
        };
        let id = format!("agent:{agent}");
        let mut groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(group) = groups.get_mut(&UpdateCheckKind::Agents) else {
            return;
        };
        let at = group
            .items
            .iter()
            .position(|item| item["id"] == id.as_str());
        match (at, row) {
            (Some(at), Some(row)) => group.items[at] = row,
            (Some(at), None) => {
                group.items.remove(at);
            }
            (None, Some(row)) => group.items.push(row),
            (None, None) => {}
        }
    }
}

/// Of `ids`, the agents whose listed row updates through the system's package manager
/// (system_packages.rs), which Update runs together with one password prompt. The row may be
/// older than the package manager's answer, which the run reads again.
pub(super) fn system_package_agents(ids: &[String]) -> Vec<String> {
    let groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
    ids.iter()
        .filter(|id| {
            groups.values().any(|group| {
                group
                    .items
                    .iter()
                    .any(|item| item["id"] == id.as_str() && item["systemPackage"].is_object())
            })
        })
        .cloned()
        .collect()
}

/// Whether a kind is checked now: never checked, read again on purpose (`stale`), or its time has
/// come; Only on Check now (`None`) is never due by itself.
fn due(check: Option<&GroupCheck>, interval: Option<Duration>) -> bool {
    let Some(interval) = interval else {
        return false;
    };
    check.is_none_or(|check| check.stale || check.at.elapsed() >= interval)
}

/// When the last check ran (milliseconds since 1970), and the groups never checked yet (a kind
/// set to Only on Check now since Ghostex started).
pub(super) fn checks() -> (Option<i64>, Vec<&'static str>) {
    let groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
    let checked_at = groups.values().map(|group| group.at_ms).max();
    let unchecked = CHECKED_KINDS
        .into_iter()
        .filter(|kind| !groups.contains_key(kind))
        .map(UpdateCheckKind::group)
        .collect();
    (checked_at, unchecked)
}

/// The list with what is running, how the last updates ended and the switches laid over it.
/// `fresh` (Check now) checks every kind; otherwise only the kinds whose time has come are read
/// again, and the rest come from their last check.
///
/// CDXC:Updates 2026-11-19 WHY: one cache for the whole list read every source every ten minutes
/// whenever anything asked, so the user's per-kind times (update_checks.rs in the settings
/// catalog) could not hold; each kind keeps its own check now. A check that ran across an
/// update's end (`changed`), or that read a row mid-update, is read again at the next list when its
/// kind is on a schedule (the 2026-11-07 "Waiting…" fix: those rows change within seconds).
#[crate::one_copy]
pub(super) async fn list(state: &AppState, fresh: bool) -> Vec<Value> {
    let asked_at = Instant::now();
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let usage_state = state.clone();
    let usage = tokio::task::spawn_blocking(move || Usage::read(&usage_state))
        .await
        .unwrap_or_default();
    let due_kinds = |after: Option<Instant>| -> Vec<UpdateCheckKind> {
        let groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
        CHECKED_KINDS
            .into_iter()
            .filter(|kind| {
                let check = groups.get(kind);
                match after {
                    // Check now: everything, unless another check read it since the click.
                    Some(after) => check.is_none_or(|check| check.stale || check.at < after),
                    None => due(check, update_check_interval_in(settings.as_ref(), *kind)),
                }
            })
            .collect()
    };
    let after = fresh.then_some(asked_at);
    if !due_kinds(after).is_empty() {
        let _collecting = COLLECTING.lock().await;
        // Another list may have checked them while this one waited.
        let mut kinds = due_kinds(after);
        // Which agents are on wasn't read: checking now would drop every agent's row.
        if !usage.read_ok {
            kinds.retain(|kind| *kind != UpdateCheckKind::Agents);
        }
        if !kinds.is_empty() {
            let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
            let checked = collect(state, &usage, &kinds, fresh).await;
            let unchanged = GENERATION.load(std::sync::atomic::Ordering::SeqCst) == generation;
            let auto = store::auto_ids(&state.paths);
            let at_ms = chrono::Utc::now().timestamp_millis();
            let mut found_auto_update = false;
            {
                let mut groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
                for (kind, items) in checked {
                    // An update this kind's last check didn't have yet, for an item whose switch
                    // is on (one the last check already had was the pass's to act on then).
                    let known = |id: &str, latest: &Value| {
                        groups.get(&kind).is_some_and(|previous| {
                            previous.items.iter().any(|item| {
                                item["id"] == id
                                    && super::auto::auto_due(item)
                                    && super::auto::auto_version(item) == latest
                            })
                        })
                    };
                    found_auto_update |= items.iter().any(|item| {
                        super::auto::auto_due(item)
                            && item["id"].as_str().is_some_and(|id| {
                                auto.iter().any(|on| on == id)
                                    && !known(id, super::auto::auto_version(item))
                            })
                    });
                    let stale = !unchanged || items.iter().any(|item| item["state"] == "updating");
                    groups.insert(
                        kind,
                        GroupCheck {
                            at: Instant::now(),
                            at_ms,
                            items,
                            stale,
                        },
                    );
                }
            }
            // An item's "Update automatically" acts after whichever check found its update.
            //
            // CDXC:Updates 2026-11-19 FIX: review of adce25cd5. WHY: waking the pass for every
            // update a check listed made checks run back to back while an agent updated (each
            // check woke the pass, whose list checked again); only a new update wakes it now.
            if found_auto_update {
                super::auto::wake_auto_updates();
            }
        }
    }
    reread_ended_agents(state, &usage).await;
    let checked: Vec<Value> = {
        let groups = GROUPS.lock().unwrap_or_else(|e| e.into_inner());
        CHECKED_KINDS
            .iter()
            .filter_map(|kind| groups.get(kind))
            .flat_map(|group| group.items.iter().cloned())
            .collect()
    };
    // Ghostex's row and the extension components read only what is on this computer, every time.
    let mut items = vec![app_item(state).await];
    items.extend(checked);
    items.extend(component_items());
    items
        .into_iter()
        .map(|item| overlay(state, &usage, item))
        .collect()
}

/// Whether an item is in use now, as its collector decides it (`None` for kinds that never are):
/// an agent while one of its sessions works, an account switcher while its agent's do, a tool while
/// any agent works.
fn live_in_use(item: &Value, usage: &Usage) -> Option<bool> {
    if item["state"] == "notInstalled" {
        return None;
    }
    let id = item["id"].as_str()?;
    match item["kind"].as_str()? {
        "agent" => id.strip_prefix("agent:").map(|agent| usage.working(agent)),
        "helper" => id
            .strip_prefix("helper:")
            .map(|provider| usage.working(provider)),
        "tool" => Some(usage.any_working()),
        _ => None,
    }
}

fn overlay(state: &AppState, usage: &Usage, mut item: Value) -> Value {
    let id = item["id"].as_str().unwrap_or_default().to_string();
    // A kind is read again only on its schedule, so whether its agent works now is read now: the
    // "Update automatically" pass must never restart an agent mid-turn on a check's old answer.
    if let Some(in_use) = live_in_use(&item, usage) {
        item["inUse"] = json!(in_use);
    }
    if item["kind"] == "agent" && item["state"] != "notInstalled" {
        if let Some(agent) = id.strip_prefix("agent:") {
            item["topBar"] = json!(usage.in_use(agent));
        }
    }
    if let Some(phase) = store::running_phase(&id) {
        item["state"] = json!("updating");
        item["progress"] = json!(phase);
    } else if item["state"] == "failed"
        && store::dismissed(&id, item["error"].as_str().unwrap_or_default())
    {
        // Dismissed in the top bar's Updates list or on the page: the item reads as it would
        // without the failure until the next update of it runs.
        item["state"] = item["settledState"].clone();
        if !item["state"].is_string() {
            item["state"] = json!("upToDate");
        }
        item["error"] = Value::Null;
    } else if let Some(outcome) = store::outcome(&id) {
        // A failure that was fixed elsewhere (another page, a terminal) no longer shows.
        if matches!(
            item["state"].as_str(),
            Some("available" | "unknown" | "checking")
        ) {
            item["state"] = json!(outcome.state);
            item["error"] = json!(outcome.message);
        } else if item["state"] == "notInstalled" {
            // A failed Install stays in Not installed, saying why, so it never counts as an update.
            item["error"] = json!(outcome.message);
        }
    }
    if let Some(object) = item.as_object_mut() {
        object.remove("settledState");
    }
    if id != "app" {
        item["auto"] = json!(store::auto_enabled(&state.paths, &id));
    }
    let actionable = matches!(
        item["state"].as_str(),
        Some("available" | "failed" | "needsYou")
    );
    // Q1362: what the item's `topBar` names, and any failure.
    item["counts"] = json!(item["state"] == "failed" || (item["topBar"] == true && actionable));
    item
}

/// Reads the sources of `kinds` at once, each kind's items in the list's order.
async fn collect(
    state: &AppState,
    usage: &Usage,
    kinds: &[UpdateCheckKind],
    fresh: bool,
) -> Vec<(UpdateCheckKind, Vec<Value>)> {
    let wanted = |kind: UpdateCheckKind| kinds.contains(&kind);
    let agents = async {
        if wanted(UpdateCheckKind::Agents) {
            Some(agent_items(state, usage).await)
        } else {
            None
        }
    };
    let tools = async {
        if !wanted(UpdateCheckKind::Tools) {
            return None;
        }
        let (helpers, tools) = tokio::join!(
            helper_items(state, usage, fresh),
            tool_items(state, usage, fresh)
        );
        let easy_connect_state = state.clone();
        let easy_connect =
            tokio::task::spawn_blocking(move || easy_connect_item(&easy_connect_state))
                .await
                .ok();
        let mut items = helpers;
        items.extend(tools);
        items.extend(easy_connect);
        Some(items)
    };
    let extensions = async {
        if wanted(UpdateCheckKind::Extensions) {
            Some(extension_items(state).await)
        } else {
            None
        }
    };
    let (agents, tools, extensions) = tokio::join!(agents, tools, extensions);
    [
        (UpdateCheckKind::Agents, agents),
        (UpdateCheckKind::Tools, tools),
        (UpdateCheckKind::Extensions, extensions),
    ]
    .into_iter()
    .filter_map(|(kind, items)| items.map(|items| (kind, items)))
    .collect()
}

/// The id of the Easy Connect helper's row.
pub(crate) const EASY_CONNECT_ITEM: &str = "easyConnect";

/// `v0.6.0` as numbers; `None` for an answer that isn't a version.
fn tailcat_version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().trim_start_matches('v');
    let core = core.split(['-', '+', ' ']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    Some((
        parts.next()??,
        parts.next().flatten().unwrap_or(0),
        parts.next().flatten().unwrap_or(0),
    ))
}

/*
CDXC:Updates 2026-11-11 DECISION:
User (GitHub #559): "i dont want to bundle tailcat tho since it'll increase size of app. also please add tailcat in updates system so we can click to update it when update comes". The Easy Connect helper is a card like the others: its installed version, the newest one (the version this gxserver installs, `TAILCAT_VERSION`, so a Ghostex release that raises it brings the update), and Update when Ghostex installed the helper Easy Connect hosts with and it is older. A helper Ghostex didn't install (Go, Homebrew, the copy a Linux package ships) is shown and left alone. Not installed puts it in the quiet Not installed part with Install. No "Update automatically": an update restarts the helper, which every connected phone notices for a moment, so it runs only on a click.
SEE-ALSO: server/src/tailcat/install.rs (`start_update`, which keeps the address and the allow-list), server/src/updates/install.rs (`update_easy_connect`).
*/
fn easy_connect_item(state: &AppState) -> Value {
    use crate::tailcat;
    let installation = tailcat::install::installation_status();
    let host = tailcat::resolve_host_tailcat_binary(&state.paths);
    let name = "Easy Connect helper".to_string();
    let detail = "Lets your phones reach this computer from anywhere".to_string();
    let Some(host) = host else {
        let mut item = json!({
            "id": EASY_CONNECT_ITEM,
            "kind": "component",
            "group": "tools",
            "name": name,
            "icon": "easyConnect",
            "detail": detail,
            "installed": null,
            "latest": tailcat::install::TAILCAT_VERSION,
            "major": false,
            "state": "notInstalled",
            "canInstall": true,
            "canUpdate": false,
            "canAuto": false,
            "auto": false,
            "topBar": false,
            "inUse": false,
        });
        if installation.running {
            item["state"] = json!("updating");
            item["progress"] = json!(installation.progress);
        } else if let Some(error) = installation.error {
            item["error"] = json!(error);
        }
        return item;
    };
    let managed = tailcat::binary::managed_tailcat_binary();
    let managed_host = host == managed;
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| ghostex_paths::tailcat::bundled_tailcat_binary(&exe))
        .is_some_and(|bundled| bundled == host);
    let installed = state.tailcat_runtime.binary_version(&host);
    let latest = tailcat::install::TAILCAT_VERSION;
    let older = match (
        installed.as_deref().and_then(tailcat_version_parts),
        tailcat_version_parts(latest),
    ) {
        (Some(installed), Some(latest)) => installed < latest,
        _ => false,
    };
    let mut item = item(
        EASY_CONNECT_ITEM.to_string(),
        "component",
        "tools",
        name,
        "easyConnect",
        detail,
        installed,
        Some(latest.to_string()),
    );
    let can_update = managed_host && older;
    let settled = if can_update { "available" } else { "upToDate" };
    let updating = installation.running && installation.updating;
    let state_word = if updating { "updating" } else { settled };
    if updating {
        item.insert("progress".into(), json!(installation.progress));
    }
    let note = if bundled {
        Some("It comes with Ghostex here and updates with it.".to_string())
    } else if !managed_host {
        Some(format!(
            "Easy Connect uses the helper at {}. Ghostex didn't install it, so it leaves it as it is.",
            host.display()
        ))
    } else if can_update {
        Some("Update restarts the helper once. Paired phones and computers stay paired and reconnect within seconds.".to_string())
    } else {
        None
    };
    item.insert("note".into(), json!(note));
    item.insert("state".into(), json!(state_word));
    item.insert("settledState".into(), json!(settled));
    item.insert("canUpdate".into(), json!(can_update && !updating));
    item.insert("canAuto".into(), json!(false));
    item.insert("topBar".into(), json!(true));
    item.insert("inUse".into(), json!(false));
    Value::Object(item)
}

/// The on-demand extension components gxserver installs itself, while one is installed here:
/// Collab. An app update seals a newer component than the one on disk; Update installs
/// it. (The desktop lists its own: the VS Code view's code-server and CEF, app/updates/items.rs.)
///
/// CDXC:Updates 2026-11-08 DECISION:
/// User (#495, Q1733): every installed extension component with an update shows in the titlebar Updates dropdown and in Settings > Updates, with Update; GBots and Collab were missing. Uninstalled components don't show.
pub(crate) fn component_items() -> Vec<Value> {
    collab_item().into_iter().chain(storage_item()).collect()
}

/// One component's row, from what is on disk and what this release sealed.
#[allow(clippy::too_many_arguments)]
fn component_item(
    name: &str,
    title: &str,
    installed: Option<String>,
    latest: Option<String>,
    phase: &Value,
    available: bool,
    in_use: bool,
) -> Value {
    let mut item = item(
        format!("{COMPONENT_ITEM_PREFIX}{name}"),
        "component",
        "extensions",
        title.to_string(),
        name,
        "Extension".to_string(),
        installed,
        latest,
    );
    let (state, progress, error) = match phase["phase"].as_str() {
        Some("downloading") => {
            let done = phase["doneBytes"].as_f64().unwrap_or(0.0);
            let total = phase["totalBytes"].as_f64().unwrap_or(0.0);
            let progress = if total > 0.0 {
                format!("Downloading\u{2026} {}%", ((done / total) * 100.0).floor())
            } else {
                "Downloading\u{2026}".to_string()
            };
            ("updating", Some(progress), None)
        }
        Some("installing") => ("updating", Some("Installing\u{2026}".to_string()), None),
        Some("failed") if available => (
            "failed",
            None,
            Some(
                phase["error"]
                    .as_str()
                    .unwrap_or("The update failed.")
                    .to_string(),
            ),
        ),
        _ if available => ("available", None, None),
        _ => ("upToDate", None, None),
    };
    item.insert("state".into(), json!(state));
    item.insert(
        "settledState".into(),
        json!(if available { "available" } else { "upToDate" }),
    );
    if let Some(progress) = progress {
        item.insert("progress".into(), json!(progress));
    }
    if let Some(error) = error {
        item.insert("error".into(), json!(error));
    }
    if available && state == "available" {
        item.insert(
            "note".into(),
            json!("This Ghostex brought a newer version. Update installs it."),
        );
    }
    item.insert("canUpdate".into(), json!(true));
    item.insert("topBar".into(), json!(true));
    item.insert("inUse".into(), json!(in_use));
    Value::Object(item)
}

/// The id prefix of [`component_items`]' rows (`component:` is the desktop's own).
pub(super) const COMPONENT_ITEM_PREFIX: &str = "extensionComponent:";

fn collab_item() -> Option<Value> {
    use crate::collab_shim::install;
    let installed = install::installed()?;
    let component = install::item();
    let update = install::update_available();
    Some(component_item(
        "collab",
        install::TITLE,
        Some(installed.version),
        update
            .clone()
            .or_else(|| component["availableVersion"].as_str().map(str::to_string)),
        &component,
        update.is_some(),
        component["running"] == true,
    ))
}

fn storage_item() -> Option<Value> {
    use crate::storage_extension::install;
    let installed = install::installed()?;
    let component = install::item();
    let update = install::update_available();
    Some(component_item(
        "storage",
        install::TITLE,
        Some(installed.version),
        update
            .clone()
            .or_else(|| component["availableVersion"].as_str().map(str::to_string)),
        &component,
        update.is_some(),
        component["running"] == true,
    ))
}

/// Which agents this computer uses: switched on in Settings > Agents, used in the last week, or
/// running now; and which of their sessions are working.
#[derive(Default)]
pub(super) struct Usage {
    enabled: HashSet<String>,
    recent: HashSet<String>,
    /// Catalog agent id to its running sessions.
    running: HashMap<String, Vec<RunningSession>>,
    /// The live terminal daemons, from one `zmx list --short`; `None` when the list failed.
    listed: Option<HashSet<String>>,
    working: HashSet<String>,
    any_working: bool,
    /// Which agents are on was read: a failed read leaves `enabled` empty, which must not read as
    /// "every agent turned off".
    read_ok: bool,
}

impl Usage {
    pub(super) fn read(state: &AppState) -> Self {
        let mut usage = Usage::default();
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return usage;
        };
        let repository = DomainRepository::new(&db, &state.metadata.server_id);
        let now = chrono::Utc::now();
        if let (Ok(projects), Ok(last_used)) = (
            repository.list_projects_without_session_history(),
            repository.agent_launcher_last_used(),
        ) {
            usage.read_ok = true;
            let roster = crate::sidebar_hud::read_sidebar_agent_roster(&projects, &last_used);
            for entry in roster.as_array().into_iter().flatten() {
                let agent = entry["agentId"]
                    .as_str()
                    .and_then(catalog_id)
                    .or_else(|| entry["icon"].as_str().and_then(catalog_id));
                let Some(agent) = agent else {
                    continue;
                };
                if entry["enabled"] == true {
                    usage.enabled.insert(agent.to_string());
                }
                let recent = entry["lastUsedAt"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .is_some_and(|at| now.signed_duration_since(at) < RECENT_USE);
                if recent {
                    usage.recent.insert(agent.to_string());
                }
            }
        }
        if let Ok(sessions) = repository.list_sessions_with_lifecycle_state("running") {
            usage.listed = crate::zmx::read_cached_zmx_existing_session_names().ok();
            let now = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            for session in &sessions {
                let working = presentation_activity(session, &now) == "working";
                usage.any_working |= working;
                let Some(agent) = session_agent(session) else {
                    continue;
                };
                if working {
                    usage.working.insert(agent.to_string());
                }
                if let (Some(project), Some(id)) =
                    (session["projectId"].as_str(), session["sessionId"].as_str())
                {
                    usage
                        .running
                        .entry(agent.to_string())
                        .or_default()
                        .push(RunningSession {
                            project_id: project.to_string(),
                            session_id: id.to_string(),
                            row: session.clone(),
                        });
                }
            }
        }
        usage
    }

    pub(super) fn working(&self, agent: &str) -> bool {
        self.working.contains(agent)
    }

    /// Used in the last week or running now: its card lights the top bar (Q1362).
    pub(super) fn in_use(&self, agent: &str) -> bool {
        self.recent.contains(agent) || self.running.contains_key(agent)
    }

    pub(super) fn any_working(&self) -> bool {
        self.any_working
    }

    /// The sessions of `agent` an update restarts: those whose agent runs now (its terminal daemon,
    /// or a Native chat's host). Blocking (`session_agent_is_live`).
    ///
    /// CDXC:Updates 2026-12-18 WHY (GitHub #1837):
    /// A row's lifecycle stays `running` after its terminal ended without Ghostex (a reboot, a crash,
    /// a Windows sign-out), and restarting it is a sleep and a wake that starts it: a Claude update
    /// woke about 300 month-old chats at once and locked gxserver's database. Only a session whose
    /// terminal is live runs the old version; any other starts the new one when it next starts.
    pub(super) fn live_sessions(&self, state: &AppState, agent: &str) -> Vec<RunningSession> {
        self.running
            .get(agent)
            .into_iter()
            .flatten()
            .filter(|session| {
                crate::session_chat_agent_restart::session_agent_is_live(
                    state,
                    &session.row,
                    self.listed.as_ref(),
                )
            })
            .cloned()
            .collect()
    }

    /// How many sessions of `agent` look live, for the row's note: in the daemon list, or a Native
    /// chat whose host is connected. No process-table read per session, so a busy daemon that
    /// missed this one list is not counted.
    fn listed_live_count(&self, agent: &str) -> usize {
        self.running.get(agent).map_or(0, |sessions| {
            sessions
                .iter()
                .filter(|session| {
                    let Some(listed) = &self.listed else {
                        return true;
                    };
                    session.row["zmxName"]
                        .as_str()
                        .is_none_or(|zmx_name| listed.contains(zmx_name))
                        || crate::acp::channel::live(
                            &session.project_id,
                            &session.session_id,
                            "send",
                        )
                        .is_some()
                })
                .count()
        })
    }
}

/// A session of an agent whose stored lifecycle is `running`, which says nothing about its agent
/// (`Usage::live_sessions`).
#[derive(Clone)]
pub(super) struct RunningSession {
    pub(super) project_id: String,
    pub(super) session_id: String,
    /// Its stored row, for the liveness checks.
    row: Value,
}

/// The catalog agent a session runs: its agent id, else (a custom agent) its icon.
fn session_agent(session: &Value) -> Option<&'static str> {
    session["agentId"]
        .as_str()
        .and_then(catalog_id)
        .or_else(|| {
            session
                .pointer("/launchSettings/icon")
                .and_then(Value::as_str)
                .and_then(catalog_id)
        })
        .or_else(|| {
            session
                .pointer("/runtimeSettings/agentName")
                .and_then(Value::as_str)
                .and_then(catalog_id)
        })
}

/// The agent icons whose names differ from their catalog id (`agent-icons/`).
const ICON_ALIASES: [(&str, &str); 4] = [
    ("factory-droid", "droid"),
    ("grok-build", "grok"),
    ("amp-cli", "amp"),
    ("antigravity-cli", "antigravity"),
];

/// The catalog agent an agent id or icon names.
pub(super) fn catalog_id(text: &str) -> Option<&'static str> {
    let text = ICON_ALIASES
        .iter()
        .find(|(icon, _)| *icon == text)
        .map_or(text, |(_, id)| id);
    CATALOG
        .iter()
        .find(|definition| definition.agent_id == text)
        .map(|definition| definition.agent_id.as_str())
}

pub(super) fn definition(agent: &str) -> Option<&'static Definition> {
    CATALOG
        .iter()
        .find(|definition| definition.agent_id == agent)
}

/// The icon the desktop draws for a catalog agent (`agent-icons/`).
pub(super) fn agent_icon(agent: &str) -> &str {
    ICON_ALIASES
        .iter()
        .find(|(_, id)| *id == agent)
        .map_or(agent, |(icon, _)| icon)
}

pub(super) fn method_label(method: &str) -> &str {
    match method {
        "native" => "installer",
        "self" => "its own updater",
        "brew" => "Homebrew",
        other => other,
    }
}

/// A failed agent update's reason: the job's error, then mise's real error line (skipping its
/// trailing `Version:` and `Run with --verbose` footer) or the last line the CLI printed, which
/// says why ("Error: Could not detect the Codex installation method…").
///
/// CDXC:Updates 2026-12-03 FIX:
/// User, of a failed Codex row of a connected computer: "i dont see the error when i hover on the i icon". Its tooltip said only "Command exited with exit status: 1.", the job's error, while the reason was in the job's output. The last line the CLI printed now follows the error, the way `agent_cli::endpoint::run_and_wait` reports a failed job.
fn agent_job_error(job: &Value) -> String {
    let error = job["error"].as_str().unwrap_or("The update failed.");
    // A system-package update's line already says why (agent_cli/system_jobs.rs).
    if job["plainError"] == true {
        return error.to_string();
    }
    let output = job["output"].as_str().unwrap_or_default();
    let detail = crate::agent_cli::mise::error_summary(output).or_else(|| {
        output
            .lines()
            .map(|line| line.rsplit('\r').next().unwrap_or(line).trim())
            .rfind(|line| !line.is_empty())
            .map(str::to_string)
    });
    match detail {
        Some(detail) if detail != error => format!("{error}\n{detail}"),
        _ => error.to_string(),
    }
}

fn major(version: &str) -> Option<u64> {
    version.split(['.', '-']).next()?.parse().ok()
}

fn is_major(installed: Option<&str>, latest: Option<&str>) -> bool {
    match (installed.and_then(major), latest.and_then(major)) {
        (Some(installed), Some(latest)) => latest > installed,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn item(
    id: String,
    kind: &str,
    group: &str,
    name: String,
    icon: &str,
    detail: String,
    installed: Option<String>,
    latest: Option<String>,
) -> Map<String, Value> {
    let major = is_major(installed.as_deref(), latest.as_deref());
    let mut item = Map::new();
    item.insert("id".into(), json!(id));
    item.insert("kind".into(), json!(kind));
    item.insert("group".into(), json!(group));
    item.insert("name".into(), json!(name));
    item.insert("icon".into(), json!(icon));
    item.insert("detail".into(), json!(detail));
    item.insert("installed".into(), json!(installed));
    item.insert("latest".into(), json!(latest));
    item.insert("major".into(), json!(major));
    item.insert("canAuto".into(), json!(true));
    item.insert("auto".into(), json!(false));
    item
}

pub(super) fn job_active(job: &Value) -> bool {
    matches!(job["status"].as_str(), Some("queued" | "running"))
}

/// The agents turned on in Settings > Agents, and only those: an agent turned off is never run, not
/// even for its version, nor asked of mise, npm or its own update check.
///
/// CDXC:Updates 2026-11-19 DECISION: User (issue #673): "we always skip agents that are turned off
/// fam". Supersedes listing an agent that was off but used in the last week or running (Q1362);
/// Not installed lists only the agents turned on too.
async fn agent_items(state: &AppState, usage: &Usage) -> Vec<Value> {
    if usage.enabled.is_empty() {
        return Vec::new();
    }
    let mut params = Map::new();
    params.insert("action".into(), json!("list"));
    params.insert(
        "agentIds".into(),
        json!(usage.enabled.iter().collect::<Vec<_>>()),
    );
    let Ok(answer) = crate::agent_cli::endpoint::dispatch(&state.paths, &params).await else {
        return Vec::new();
    };
    answer["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|agent| {
            agent_item(agent, usage).or_else(|| super::missing::missing_agent_item(agent))
        })
        .collect()
}

fn agent_item(agent: &Value, usage: &Usage) -> Option<Value> {
    let id = agent["agentId"].as_str()?;
    agent["executablePath"].as_str()?;
    if !usage.enabled.contains(id) {
        return None;
    }
    let in_use = usage.in_use(id);
    let definition = definition(id)?;
    let name = agent["name"]
        .as_str()
        .unwrap_or(&definition.binary)
        .to_string();
    if let Some(package) = agent["systemPackage"].as_object() {
        return Some(super::system_packages::agent_item(
            agent, package, id, name, usage,
        ));
    }
    let version_line = agent["version"].as_str();
    let installed = version_line.map(|line| version_in(line).unwrap_or_else(|| line.to_string()));
    let latest = agent["updateInstallable"]
        .as_str()
        .or(agent["latestVersion"].as_str())
        .map(str::to_string);
    let method = agent["detectedMethodId"].as_str();
    let job = &agent["job"];
    let held_back = agent["updateHeldBack"].as_str();
    let detected_method = method.and_then(|method_id| {
        agent["methods"]
            .as_array()?
            .iter()
            .find(|candidate| candidate["id"].as_str() == Some(method_id))
    });
    let method_command = detected_method
        .and_then(|candidate| candidate["command"].as_str())
        .map(str::trim)
        .filter(|command| !command.is_empty());
    let method_reason = detected_method
        .and_then(|candidate| candidate["unavailableReason"].as_str())
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    // A method with no command (or a CLI that updates itself without mise) has nothing for Ghostex
    // to run, so it must never count as an available update in Update all or the top bar badge.
    let updates_itself = definition.updates_itself() && method != Some("mise");
    let no_command = updates_itself || (detected_method.is_some() && method_command.is_none());
    let available = agent["updateAvailable"] == true && held_back.is_none() && !no_command;
    let can_tell = definition.latest_version.is_some()
        || definition.npm_package.is_some()
        || definition.update_check.is_some();
    let can_run = !no_command
        && method_reason.is_none()
        && method != Some("manual")
        && (method_command.is_some() || (method.is_none() && definition.self_updater().is_some()));
    let detail = match method {
        Some(method) => format!("Agent · {}", method_label(method)),
        None => "Agent".to_string(),
    };
    let mut item = item(
        format!("agent:{id}"),
        "agent",
        "agents",
        name.clone(),
        agent_icon(id),
        detail,
        installed,
        latest,
    );
    let failed = job["status"] == "failed" && job["operation"] == "update";
    let settled = if available {
        "available"
    } else if agent["updateChecking"] == true {
        "checking"
    } else if !can_tell
        || version_line.is_none()
        || (no_command && agent["updateAvailable"] == true)
    {
        // A CLI that didn't say its version, or whose method has no command, isn't called up to
        // date without showing why and never counts as an actionable update.
        "unknown"
    } else {
        "upToDate"
    };
    let state = if job_active(job) {
        "updating"
    } else if failed {
        "failed"
    } else {
        settled
    };
    if job_active(job) {
        item.insert(
            "progress".into(),
            json!(if job["status"] == "queued" {
                "Waiting…"
            } else {
                "Updating…"
            }),
        );
    }
    if failed {
        item.insert("error".into(), json!(agent_job_error(job)));
        item.insert("settledState".into(), json!(settled));
    }
    if let Some(summary) = agent["updateSummary"].as_str() {
        item.insert("summary".into(), json!(summary));
    }
    let sessions = usage.listed_live_count(id);
    let note = if let Some(held_back) = held_back {
        Some(held_back.to_string())
    } else if let Some(reason) = method_reason {
        Some(reason.to_string())
    } else if updates_itself {
        Some(
            "Updates itself while it runs; start a new session to use the newest version."
                .to_string(),
        )
    } else if no_command {
        Some("Ghostex has no update command for this installation method.".to_string())
    } else if available && definition.update_stops_sessions {
        Some(format!(
            "Its updater stops running {name} sessions, so it waits until they're idle."
        ))
    } else if let Some(note) = agent["updateNote"].as_str() {
        Some(note.to_string())
    } else if available && !can_run {
        Some(format!(
            "Ghostex can't tell how {name} was installed. Choose its install method in Settings > Agents and update it there."
        ))
    } else if available && sessions > 0 {
        Some(if sessions == 1 {
            "1 session restarts on it when idle".to_string()
        } else {
            format!("{sessions} sessions restart on it when idle")
        })
    } else {
        None
    };
    item.insert("note".into(), json!(note));
    item.insert("state".into(), json!(state));
    item.insert("canUpdate".into(), json!(can_run && state != "updating"));
    item.insert("canAuto".into(), json!(can_run && can_tell));
    item.insert("topBar".into(), json!(in_use));
    item.insert("inUse".into(), json!(usage.working(id)));
    Some(Value::Object(item))
}

async fn helper_items(state: &AppState, usage: &Usage, fresh: bool) -> Vec<Value> {
    let state = state.clone();
    let answer = tokio::task::spawn_blocking(move || {
        let mut params = Map::new();
        params.insert("operation".into(), json!("helperStatus"));
        params.insert("fresh".into(), json!(fresh));
        crate::accounts::endpoint::dispatch(&state, &params)
    })
    .await;
    let Ok(Ok(answer)) = answer else {
        return Vec::new();
    };
    answer["helperTools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            helper_item(tool, usage).or_else(|| super::missing::missing_helper_item(tool))
        })
        .collect()
}

fn helper_item(tool: &Value, usage: &Usage) -> Option<Value> {
    if tool["installed"] != true {
        return None;
    }
    let provider = tool["provider"].as_str()?;
    let (name, icon) = match provider {
        "claude" => ("Claude Swap", "claude-swap"),
        "codex" => ("Codex Swap", "codex-swap"),
        _ => return None,
    };
    let detail = match tool["installMethod"].as_str() {
        None | Some("unknown") => "Account switcher".to_string(),
        Some(method) => format!("Account switcher · {}", method_label(method)),
    };
    let mut item = item(
        format!("helper:{provider}"),
        "helper",
        "tools",
        name.to_string(),
        icon,
        detail,
        tool["version"].as_str().map(str::to_string),
        tool["latestVersion"].as_str().map(str::to_string),
    );
    let job = &tool["job"];
    let can_update = tool["actions"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "update"));
    let failed = job["status"] == "failed" && job["action"] == "update";
    let settled = if tool["pendingSwitch"].is_object() {
        "checking"
    } else if tool["updateAvailable"] == true {
        "available"
    } else if tool["checkError"].is_string() {
        "unknown"
    } else {
        "upToDate"
    };
    let state = if job["status"] == "running" {
        "updating"
    } else if failed {
        "failed"
    } else {
        settled
    };
    if failed {
        item.insert(
            "error".into(),
            json!(job["error"].as_str().unwrap_or("The update failed.")),
        );
        item.insert("settledState".into(), json!(settled));
    }
    let note = tool
        .pointer("/pendingSwitch/message")
        .and_then(Value::as_str)
        .or(tool["checkError"].as_str())
        .or(tool["updateBlocker"]
            .as_str()
            .filter(|_| settled == "available"));
    item.insert("note".into(), json!(note));
    item.insert("state".into(), json!(state));
    item.insert("canUpdate".into(), json!(can_update && state != "updating"));
    item.insert("canAuto".into(), json!(can_update));
    item.insert("topBar".into(), json!(true));
    item.insert("inUse".into(), json!(usage.working(provider)));
    Some(Value::Object(item))
}

async fn tool_items(state: &AppState, usage: &Usage, fresh: bool) -> Vec<Value> {
    let mut params = Map::new();
    params.insert("action".into(), json!("list"));
    params.insert("fresh".into(), json!(fresh));
    params.insert(
        "includeDesktopControl".into(),
        json!(cfg!(target_os = "macos")),
    );
    let Ok(answer) = crate::managed_tools::endpoint::dispatch(&state.paths, &params).await else {
        return Vec::new();
    };
    let hex_wanted = crate::voice_agent::dictate_uses_hex(&state.paths);
    answer["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            tool_item(tool, usage, hex_wanted).or_else(|| {
                let dictate_hex = hex_wanted && tool["id"] == "hex";
                super::missing::missing_tool_item(tool, dictate_hex)
            })
        })
        .collect()
}

/// An installed tool's update. `hex_wanted`: Dictate transcribes with Hex here, so an installed
/// Hex's update lights the top bar. A missing Hex is never an update: it is in the Not installed
/// part (`missing.rs`), installed only by its own Install.
///
/// CDXC:Dictate 2026-11-17 DECISION: GitHub #644: "I updated Ghostex to 11.8.2 ... I didn't open Settings → Dictation or click \"Install Hex\". Right after the update, a new app I didn't recognise was running: Hex", expected "Install only when I confirm ... Users who don't dictate should be left alone." A computer whose engine was our retired local model is set to Hex (`speech/settings.rs`), and a missing Hex was listed here as an available update with `canUpdate`, so the top bar's Update all (which updates the Ghostex app last) installed Hex and opened it (`managed_tools/hex.rs` opens a newly installed Hex). A missing Hex is now a Not installed item like every other missing tool: never `canUpdate` (Update all skips it), never `topBar`. Supersedes the 2026-11-07 listing of a missing Hex "with Install as its update" that lit the top bar.
pub(super) fn tool_item(tool: &Value, usage: &Usage, hex_wanted: bool) -> Option<Value> {
    let id = tool["id"].as_str()?;
    let hex = id == "hex";
    if hex && tool["supported"] != true {
        return None;
    }
    if tool["installed"] != true {
        return None;
    }
    let can_update = tool["actions"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "update"));
    let desktop_control = matches!(id, "trycua" | "spaceo");
    // Only what Ghostex installed is Ghostex's to update; cua-driver, SpaceO and Hex always are.
    if !desktop_control && !hex && !(can_update && tool["source"] == "ghostex") {
        return None;
    }
    let detail = match id {
        "trycua" => "Tool · cua-driver".to_string(),
        "hex" => "Dictation app".to_string(),
        _ => "Tool".to_string(),
    };
    let mut item = item(
        format!("tool:{id}"),
        "tool",
        "tools",
        tool["label"].as_str().unwrap_or(id).to_string(),
        id,
        detail,
        tool["version"].as_str().map(str::to_string),
        tool["latestVersion"].as_str().map(str::to_string),
    );
    // A patch the tool does not list (the Gemini API CLI, managed_tools/tools.rs `update_listed`)
    // shows as up to date, at the installed version, and is installed only by Update automatically.
    let patch = tool["patchAvailable"] == true && tool["updateAvailable"] != true && can_update;
    if patch {
        item.insert("latest".into(), tool["version"].clone());
        item.insert("major".into(), json!(false));
        item.insert("patchAvailable".into(), json!(true));
        item.insert("patchLatest".into(), tool["latestVersion"].clone());
    }
    let job = &tool["job"];
    let failed = job["status"] == "failed" && job["operation"] == "update";
    let settled = if tool["updateAvailable"] == true {
        "available"
    } else if tool["checkError"].is_string() || tool["notAnswering"].is_string() {
        "unknown"
    } else {
        "upToDate"
    };
    let state = if job_active(job) {
        "updating"
    } else if failed {
        "failed"
    } else {
        settled
    };
    if failed {
        item.insert(
            "error".into(),
            json!(job["error"].as_str().unwrap_or("The update failed.")),
        );
        item.insert("settledState".into(), json!(settled));
    }
    let note = if hex && state == "available" {
        tool["detail"].as_str()
    } else if tool["needsPassword"] == true && state == "available" {
        Some("Asks for your password.")
    } else if state == "available" {
        tool["permissionNote"].as_str()
    } else {
        tool["notAnswering"].as_str()
    };
    item.insert("note".into(), json!(note));
    item.insert("state".into(), json!(state));
    item.insert("canUpdate".into(), json!(can_update && state != "updating"));
    // Hex installs and updates only when the user clicks (CDXC:Dictate 2026-11-07 in managed_tools/hex.rs).
    item.insert(
        "canAuto".into(),
        json!(can_update && !hex && tool["needsPassword"] != true),
    );
    item.insert(
        "topBar".into(),
        json!(desktop_control || (hex && hex_wanted)),
    );
    item.insert("inUse".into(), json!(usage.any_working()));
    Some(Value::Object(item))
}

/// The newest catalog version of each extension, reused for an hour.
fn extension_catalog_versions(state: &AppState) -> HashMap<String, String> {
    if let Some((at, versions)) = EXTENSION_CATALOG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if at.elapsed() < CATALOG_TTL {
            return versions.clone();
        }
    }
    let Ok(snapshot) = state.extension_registry.catalog() else {
        return HashMap::new();
    };
    let versions: HashMap<String, String> = snapshot
        .catalog
        .extensions
        .into_iter()
        .map(|entry| (entry.manifest.name, entry.manifest.version))
        .collect();
    *EXTENSION_CATALOG.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((Instant::now(), versions.clone()));
    versions
}

async fn extension_items(state: &AppState) -> Vec<Value> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let Ok(installed) = state.extension_registry.list() else {
            return Vec::new();
        };
        let versions = extension_catalog_versions(&state);
        installed
            .into_iter()
            .filter(|extension| extension.state.enabled)
            .filter_map(|extension| {
                let latest = versions.get(&extension.id)?.clone();
                let current = extension.manifest.version.clone();
                let available = crate::managed_tools::tools::newer(&latest, &current);
                let mut item = item(
                    format!("extension:{}", extension.id),
                    "extension",
                    "extensions",
                    extension.manifest.title.clone(),
                    "extension",
                    "Extension".to_string(),
                    Some(current),
                    Some(latest),
                );
                item.insert(
                    "state".into(),
                    json!(if available { "available" } else { "upToDate" }),
                );
                item.insert("canUpdate".into(), json!(true));
                item.insert("topBar".into(), json!(false));
                item.insert("inUse".into(), json!(false));
                Some(Value::Object(item))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

async fn app_item(state: &AppState) -> Value {
    let status = crate::app_update::current_app_update_status(state).await;
    let text = |key: &str| {
        status[key]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let mut item = item(
        "app".to_string(),
        "app",
        "ghostex",
        "Ghostex".to_string(),
        "ghostex",
        crate::connected_computers::this_computer_name(),
        text("appVersion").or_else(|| text("version")),
        text("availableVersion"),
    );
    let supported = status["supported"] == true;
    let phase = status["phase"].as_str().unwrap_or("idle");
    let available = status["updateAvailable"] == true;
    let progress = status["progress"].as_f64();
    let settled = match phase {
        _ if available => "available",
        "appNotRunning" => "unknown",
        _ => "upToDate",
    };
    let state = match phase {
        "downloading" | "installing" | "restarting" => "updating",
        "failed" => "failed",
        _ => settled,
    };
    if state == "updating" {
        item.insert(
            "progress".into(),
            json!(match (phase, progress) {
                ("downloading", Some(progress)) =>
                    format!("Downloading {}%", (progress * 100.0).round() as i64),
                ("downloading", None) => "Downloading…".to_string(),
                ("installing", _) => "Installing…".to_string(),
                _ => "Restarting Ghostex…".to_string(),
            }),
        );
    }
    if state == "failed" {
        item.insert(
            "error".into(),
            json!(text("message").unwrap_or_else(|| "The update failed.".to_string())),
        );
        item.insert("settledState".into(), json!(settled));
    }
    let auto_update = status["autoUpdate"] == true;
    let ends_sessions = !crate::app_update::app_update_keeps_sessions();
    let note = if available && !supported {
        text("unsupportedReason")
    } else if phase == "ready" && auto_update {
        Some(
            if ends_sessions {
                "Downloaded; waits until you're away. Idle agents end."
            } else {
                "Downloaded; waits until you're away. Agents keep running."
            }
            .to_string(),
        )
    } else if available && auto_update {
        Some(
            if ends_sessions {
                "Auto-update waits until you're away; idle agents end."
            } else {
                "Auto-update waits until you're away; agents keep running."
            }
            .to_string(),
        )
    } else if available {
        // Short enough for two lines of Settings > Updates' card (the remote tile audit, finding 9:
        // the longer note ended "your agents keep runni…").
        // Some installs in native Windows end them
        // (apps/desktop/src/app/updates/ends_sessions.rs).
        let note = if ends_sessions {
            "Restarts Ghostex once; running terminals and agents end."
        } else {
            "Restarts Ghostex once; agents keep running."
        };
        Some(note.to_string())
    } else {
        None
    };
    item.insert("note".into(), json!(note));
    item.insert("endsSessions".into(), json!(ends_sessions));
    // Linux: how this computer updates Ghostex (app_update/linux_install.rs); the desktop card
    // shows its command with Copy command, and its release page link.
    if status["linuxUpdate"].is_object() {
        item.insert("linuxUpdate".into(), status["linuxUpdate"].clone());
    }
    item.insert("state".into(), json!(state));
    item.insert(
        "canUpdate".into(),
        json!(supported && available && state != "updating"),
    );
    item.insert("canAuto".into(), json!(supported));
    item.insert("auto".into(), json!(status["autoUpdate"] == true));
    item.insert("topBar".into(), json!(true));
    item.insert("inUse".into(), json!(false));
    Value::Object(item)
}

#[cfg(test)]
mod hex_tests {
    use super::{tool_item, Usage};
    use serde_json::json;

    fn hex(installed: bool, actions: &[&str], extra: serde_json::Value) -> serde_json::Value {
        let mut tool = json!({
            "id": "hex", "label": "Hex", "supported": true, "installed": installed,
            "actions": actions, "source": "system", "latestVersion": "3.3.0",
        });
        for (key, value) in extra.as_object().unwrap() {
            tool[key] = value.clone();
        }
        tool
    }

    #[test]
    fn a_missing_hex_is_never_an_update_even_when_dictate_uses_it() {
        let usage = Usage::default();
        assert!(tool_item(&hex(false, &["install"], json!({})), &usage, false).is_none());
        assert!(
            tool_item(&hex(false, &["install"], json!({})), &usage, true).is_none(),
            "GitHub #644: Update all must never install Hex"
        );
    }

    #[test]
    fn a_gemini_api_patch_is_up_to_date_but_due_for_auto_update() {
        let usage = Usage::default();
        let tool = serde_json::json!({
            "id": "geminiApi", "label": "Gemini API CLI", "supported": true, "installed": true,
            "source": "ghostex", "version": "0.5.0", "latestVersion": "0.5.1",
            "actions": ["update", "reinstall", "uninstall"],
            "updateAvailable": false, "patchAvailable": true,
        });
        let item = tool_item(&tool, &usage, false).expect("listed");
        assert_eq!(item["state"], "upToDate");
        assert_eq!(item["latest"], "0.5.0", "shown at the installed version");
        assert_eq!(item["patchLatest"], "0.5.1");
        assert!(super::super::auto::auto_due(&item));
        assert_eq!(super::super::auto::auto_version(&item), "0.5.1");
        let minor = serde_json::json!({
            "id": "geminiApi", "label": "Gemini API CLI", "supported": true, "installed": true,
            "source": "ghostex", "version": "0.5.1", "latestVersion": "0.6.0",
            "actions": ["update", "reinstall", "uninstall"], "updateAvailable": true,
        });
        let item = tool_item(&minor, &usage, false).expect("listed");
        assert_eq!(item["state"], "available");
        assert_eq!(item["latest"], "0.6.0");
        assert_eq!(super::super::auto::auto_version(&item), "0.6.0");
    }

    #[test]
    fn an_installed_hex_shows_its_version_and_a_newer_release() {
        let usage = Usage::default();
        let tool = hex(
            true,
            &["update"],
            json!({"version": "3.2.0", "updateAvailable": true}),
        );
        let item = tool_item(&tool, &usage, false).expect("listed");
        assert_eq!(item["installed"], "3.2.0");
        assert_eq!(item["latest"], "3.3.0");
        assert_eq!(item["state"], "available");
        assert_eq!(item["canUpdate"], true);
        assert_eq!(item["canAuto"], false);
        assert_eq!(
            item["topBar"], false,
            "only lights the top bar when Dictate uses Hex"
        );
        let current = hex(
            true,
            &["update"],
            json!({"version": "3.3.0", "updateAvailable": false}),
        );
        assert_eq!(
            tool_item(&current, &usage, true).unwrap()["state"],
            "upToDate"
        );
    }

    #[test]
    fn hex_where_hex_3_does_not_ship_is_not_listed() {
        let mut tool = hex(false, &[], json!({}));
        tool["supported"] = json!(false);
        assert!(tool_item(&tool, &Usage::default(), true).is_none());
    }
}
