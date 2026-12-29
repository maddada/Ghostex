//! Boosts on gxserver: the prompts the user edited, the user's own Boosts, whether Boosts are on,
//! `/api/boosts`, and the block each Boost's prompt adds under a message on
//! its way to the agent.
//!
//! Ghostex's Boosts (names, icons, the prompts Ghostex ships) are gx-chat-core's (`extras::boosts`),
//! so every client and this server read one list. Everything the user changes is kept here, for
//! every chat and every client of this computer (the desktop, the web build and the phone all reach
//! it through `/api/boosts`), in `<state>/boosts.json`: an edited prompt per Boost until Reset to
//! default (Settings > Boosts, or `ghostex visual boosts reset <id>`), the user's own Boosts in
//! their order, the on/off switch, and Triage source choices and last-read times.
//!
//! CDXC:Boosts 2026-11-20 WHY:
//! The prompt is added here, after the draft check, as review comments are: gxserver sends only the exact text of the saved draft revision (the pills), and every send and queued prompt passes here on its way to the agent. It goes in the `<ghostex-system>` block every chat already hides, so phones whose chat core predates Boosts still show only what the user wrote.
//! SEE-ALSO: packages/gx-chat-core/src/extras/boosts.rs (the user's decisions, the list, the block),
//! server/src/session_chat_queue_runtime/send.rs (where it is added),
//! server/src/ghostex_cli/visual_guide.rs (the help each prompt points to),
//! apps/desktop/src/app/window/settings_modal/tabs/boosts.rs (Settings > Boosts).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use ghostex_gx_chat_core::extras::boosts::{
    self as core, Boost, CustomBoost, BOOSTS, CUSTOM_ICONS,
};
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// `/api/boosts`. Boost operations return the catalog: `{on, hintSeen, boosts: [{id, label,
/// category, description, prompt, edited, default, hidden}], custom: [{id, label, icon, prompt}], icons}`.
/// `op`: `list` (the default), `set` (`id`, `prompt`: a Boost's prompt, Ghostex's or the user's),
/// `reset` (`id`), `hintSeen`, `setOn` (`on`), `addCustom` (`label`, `icon`, `prompt`; answers the
/// new one's id as `added`), `updateCustom` (`id`, any of `label`, `icon`, `prompt`),
/// `deleteCustom` (`id`) and `moveCustom` (`id`, `to`: its new index).
/// `getTriageSources`, `setTriageSources` (`sources`), and `markTriageRead` (`source`,
/// `timestamp` in Unix seconds) return `{sources, lastRead}` for the requested `workspace`.
///
/// CDXC:Boosts 2026-12-25 WHY:
/// The one-time Boosts hint was removed (the user's words are in gx-chat-core `extras/boosts.rs`), but an app or phone from before then still draws it unless the answer says it was seen, and still sends `hintSeen` when it is closed. So every answer says `hintSeen: true` and that `op` changes nothing. The value saved in boosts.json is not read, only written back as it was.
pub const BOOSTS_ENDPOINT: &str = "/api/boosts";

const LEGACY_TRIAGE: &str = "triage-messages";
static SAVED_LOCK: Mutex<()> = Mutex::new(());

/// What is saved.
#[derive(Default)]
struct Saved {
    prompts: Map<String, Value>,
    custom: Vec<CustomBoost>,
    off: bool,
    /// The removed hint's saved value, carried through writes untouched.
    old_hint_seen: Option<Value>,
    triage_sources: Vec<String>,
    triage_last_read: BTreeMap<String, BTreeMap<String, u64>>,
    /// The number the next user's Boost's id ended with before ids were random; kept in the file
    /// for an older gxserver that reads it.
    next: u64,
    /// A user's Boost's numbered id (`custom-4`) → the id it got when Boosts started syncing, so a
    /// pill saved under the old id still sends its prompt.
    aliases: BTreeMap<String, String>,
}

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("boosts.json")
}

/// The saved file's JSON: `Ok(None)` when it is missing or damaged, an error when the system
/// refused the read.
fn read_file(paths: &GxserverPaths) -> std::io::Result<Option<Value>> {
    match std::fs::read(file(paths)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok().filter(Value::is_object)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether the system lets the saved file be read (a missing one included).
pub(crate) fn saved_file_readable(paths: &GxserverPaths) -> bool {
    read_file(paths).is_ok()
}

/// The saved file is missing or damaged.
pub(crate) fn saved_file_lost(paths: &GxserverPaths) -> bool {
    matches!(read_file(paths), Ok(None))
}

fn read(paths: &GxserverPaths) -> Saved {
    read_to_change(paths).unwrap_or_default()
}

/// What is saved, for a change that is written back: a refused read is an error, or the write
/// would replace every Boost.
fn read_to_change(paths: &GxserverPaths) -> std::io::Result<Saved> {
    Ok(read_file(paths)?.map(saved_from).unwrap_or_default())
}

fn saved_from(value: Value) -> Saved {
    let custom: Vec<CustomBoost> = value
        .get("custom")
        .cloned()
        .and_then(|custom| serde_json::from_value(custom).ok())
        .unwrap_or_default();
    Saved {
        prompts: value
            .get("prompts")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        next: value
            .get("next")
            .and_then(Value::as_u64)
            .unwrap_or(custom.len() as u64 + 1),
        custom,
        off: value.get("on") == Some(&Value::Bool(false)),
        old_hint_seen: value.get("hintSeen").cloned(),
        triage_sources: value
            .get("triageSources")
            .and_then(|sources| serde_json::from_value(sources.clone()).ok())
            .unwrap_or_default(),
        triage_last_read: value
            .get("triageLastRead")
            .and_then(|last_read| serde_json::from_value(last_read.clone()).ok())
            .unwrap_or_default(),
        aliases: value
            .get("aliases")
            .and_then(|aliases| serde_json::from_value(aliases.clone()).ok())
            .unwrap_or_default(),
    }
}

fn write(paths: &GxserverPaths, saved: &Saved) -> std::io::Result<()> {
    let mut contents = json!({
        "prompts": saved.prompts,
        "custom": saved.custom,
        "on": !saved.off,
        "next": saved.next,
        "triageSources": saved.triage_sources,
        "triageLastRead": saved.triage_last_read,
        "aliases": saved.aliases,
    });
    if let Some(seen) = &saved.old_hint_seen {
        contents["hintSeen"] = seen.clone();
    }
    let text = serde_json::to_string_pretty(&contents).unwrap_or_default();
    let path = file(paths);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() && read_file(paths)?.is_none() {
        // What is left of a damaged file is kept beside the new one.
        let _ = std::fs::copy(&path, path.with_extension("json.damaged"));
    }
    ghostex_paths::durable_file::write_durably(&path, text.as_bytes())
}

/// The edited prompt of Ghostex's `boost`, if the user edited it.
fn saved_prompt<'a>(saved: &'a Saved, id: &str) -> Option<&'a str> {
    saved
        .prompts
        .get(id)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
}

fn edited(saved: &Saved, boost: &Boost) -> Option<String> {
    let current = saved_prompt(saved, boost.id);
    if boost.id == "triage" {
        if let Some(messages) = saved_prompt(saved, LEGACY_TRIAGE) {
            let requests = current.unwrap_or(boost.prompt);
            return Some(format!("{requests}\n\n{messages}"));
        }
    }
    current.map(str::to_string)
}

/// The prompt Boost `id` sends now: Ghostex's (or its edit), or the user's own; `None` for a
/// Boost that is gone.
fn prompt_of(saved: &Saved, id: &str) -> Option<String> {
    if let Some(boost) = core::boost(id) {
        return Some(edited(saved, boost).unwrap_or_else(|| boost.prompt.to_string()));
    }
    let id = saved.aliases.get(id).map_or(id, String::as_str);
    saved
        .custom
        .iter()
        .find(|custom| custom.id == id)
        .map(|custom| custom.prompt.clone())
}

/// A new id for one of the user's Boosts: `custom-` and a random token, so Boosts made on two
/// computers never share an id once Settings Sync carries them between the two.
fn new_custom_id() -> String {
    let token = uuid::Uuid::new_v4().simple().to_string();
    format!("custom-{}", &token[..12])
}

/// An id numbered per computer (`custom-4`), as gxserver made them before ids were random.
fn numbered_custom_id(id: &str) -> bool {
    id.strip_prefix("custom-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Exact sentence in the built-in `cloud-box` Boost prompt asking coordinators to remind the user
/// to run them on an always-on computer (`packages/gx-chat-core/src/extras/boosts.rs`).
const CLOUD_BOX_STAY_ON_SENTENCE: &str = " If you are a coordinator, remind me once in my Inbox to run you on a computer of my own that stays on.";

/// Metadata key prefix recording that a coordinator has already received the cloud-box stay-on
/// hint, so it is emitted at most once per coordinator (CDXC:Boosts 2026-12-27 SAF-5).
const CLOUD_BOX_STAY_ON_NOTED_PREFIX: &str = "coordinatorCloudBoxStayOnNoted:";

/// True when this computer is an always-on desktop/server rather than a battery-powered laptop
/// (SAF-5). Cached once per process; returns `false` when uncertain so laptops keep the hint.
pub(crate) fn host_is_always_on_desktop() -> bool {
    static ALWAYS_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALWAYS_ON.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
                    if !kind.trim().eq_ignore_ascii_case("Battery") {
                        continue;
                    }
                    // Ignore peripheral/HID batteries (wireless mice/keyboards set scope=Device).
                    let scope = std::fs::read_to_string(path.join("scope")).unwrap_or_default();
                    if scope.trim().eq_ignore_ascii_case("Device") {
                        continue;
                    }
                    return false;
                }
                // Check DMI chassis type if readable so laptops with missing/unloaded battery
                // drivers are not misclassified as desktops.
                if let Ok(raw) = std::fs::read_to_string("/sys/class/dmi/id/chassis_type") {
                    if let Ok(code) = raw.trim().parse::<u16>() {
                        // SMBIOS portable/laptop/notebook/handheld/tablet/convertible codes.
                        if matches!(code, 8 | 9 | 10 | 11 | 14 | 30 | 31 | 32) {
                            return false;
                        }
                    }
                }
                return true;
            }
            false
        }
        #[cfg(target_os = "macos")]
        {
            let Ok(output) = std::process::Command::new("pmset")
                .args(["-g", "batt"])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
            else {
                return false;
            };
            output.status.success()
                && !String::from_utf8_lossy(&output.stdout).contains("InternalBattery")
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            false
        }
    })
}

/// Session-aware variant of [`expand_and_built_in`]: suppresses the `cloud-box` Boost's
/// always-on-computer reminder only while constructing the `cloud-box` Boost prompt (never
/// altering user-authored or quoted text), when this host is already an always-on desktop, when
/// the target session is not a coordinator, or after the coordinator has already received it once
/// (SAF-5).
pub(crate) fn expand_and_built_in_for_session(
    paths: &GxserverPaths,
    db: Option<&rusqlite::Connection>,
    session_key: Option<(&str, &str)>,
    raw_text: &str,
    expanded_text: &str,
) -> (Vec<&'static str>, String) {
    let raw_has = raw_text.contains("](boost:") && !raw_text.trim_start().starts_with(['/', '!']);
    let expanded_has =
        expanded_text.contains("](boost:") && !expanded_text.trim_start().starts_with(['/', '!']);
    if !raw_has && !expanded_has {
        return (Vec::new(), expanded_text.to_string());
    }
    let saved = read(paths);
    let mut built_in = Vec::new();
    if raw_has {
        for (id, _) in core::boosts_in(raw_text) {
            let Some(boost) = core::boost(&id) else {
                continue;
            };
            if prompt_of(&saved, boost.id).is_some_and(|prompt| !prompt.trim().is_empty()) {
                built_in.push(boost.id);
            }
        }
    }
    let keep_cloud_box_stay_on_hint = |prompt: &str| -> String {
        if !prompt.contains(CLOUD_BOX_STAY_ON_SENTENCE) {
            return prompt.to_string();
        }
        let keep_hint = if host_is_always_on_desktop() {
            false
        } else if let (Some(db), Some((project_id, session_id))) = (db, session_key) {
            let is_coord = crate::coordinators::read_coordinator(db, project_id, session_id)
                .ok()
                .flatten()
                .is_some();
            if !is_coord {
                false
            } else {
                let meta_key = format!("{CLOUD_BOX_STAY_ON_NOTED_PREFIX}{project_id}:{session_id}");
                let already_noted = crate::coordinators::read_metadata(db, &meta_key)
                    .ok()
                    .is_some_and(|v| v.get("notedAt").and_then(Value::as_str).is_some());
                if already_noted {
                    false
                } else {
                    let _ = crate::coordinators::write_metadata(
                        db,
                        &meta_key,
                        &json!({ "notedAt": crate::coordinators::now_iso() }),
                    );
                    true
                }
            }
        } else {
            true
        };
        if keep_hint {
            prompt.to_string()
        } else {
            prompt.replace(CLOUD_BOX_STAY_ON_SENTENCE, "")
        }
    };
    let with_prompts = if expanded_has {
        core::with_boosts(expanded_text, |id| {
            prompt_of(&saved, id).map(|prompt| {
                if id == "cloud-box" {
                    keep_cloud_box_stay_on_hint(&prompt)
                } else {
                    prompt
                }
            })
        })
    } else {
        expanded_text.to_string()
    };
    (built_in, with_prompts)
}

/// Expands Boost prompts onto `expanded_text` (both Ghostex's built-in Boosts and the user's own)
/// and returns ONLY the active built-in Ghostex Boost IDs from `raw_text` for telemetry.
/// User-created Boosts still expand into the agent prompt as normal, but are never returned for
/// PostHog tracking. Slash and shell commands are skipped to match `core::with_boosts`.
pub(crate) fn expand_and_built_in(
    paths: &GxserverPaths,
    raw_text: &str,
    expanded_text: &str,
) -> (Vec<&'static str>, String) {
    let raw_has = raw_text.contains("](boost:") && !raw_text.trim_start().starts_with(['/', '!']);
    let expanded_has =
        expanded_text.contains("](boost:") && !expanded_text.trim_start().starts_with(['/', '!']);
    if !raw_has && !expanded_has {
        return (Vec::new(), expanded_text.to_string());
    }
    let saved = read(paths);
    let mut built_in = Vec::new();
    if raw_has {
        for (id, _) in core::boosts_in(raw_text) {
            let Some(boost) = core::boost(&id) else {
                continue;
            };
            if prompt_of(&saved, boost.id).is_some_and(|prompt| !prompt.trim().is_empty()) {
                built_in.push(boost.id);
            }
        }
    }
    let with_prompts = if expanded_has {
        core::with_boosts(expanded_text, |id| prompt_of(&saved, id))
    } else {
        expanded_text.to_string()
    };
    (built_in, with_prompts)
}

/// Boosts on this computer for the anonymous daily snapshot: whether they are on, how many of the
/// user's own Boosts there are and how many of Ghostex's prompts the user edited. Counts only:
/// never a label or a prompt (CDXC:Telemetry 2026-11-20 in telemetry/settings_snapshot.rs).
pub(crate) fn telemetry_summary(
    paths: &GxserverPaths,
) -> crate::telemetry::settings_snapshot::BoostsReport {
    let saved = read(paths);
    crate::telemetry::settings_snapshot::BoostsReport {
        on: !saved.off,
        custom: saved.custom.len(),
        edited: BOOSTS
            .iter()
            .filter(|boost| edited(&saved, boost).is_some())
            .count(),
    }
}

/// The built-in Boosts named in `text` (and count of non-built-in boost links). Slash and shell
/// commands are skipped to match `core::with_boosts`.
pub(crate) fn used_in(text: &str) -> (Vec<&'static str>, usize) {
    if !text.contains("](boost:") || text.trim_start().starts_with(['/', '!']) {
        return (Vec::new(), 0);
    }
    let mut built_in = Vec::new();
    let mut other = 0;
    for (id, _) in core::boosts_in(text) {
        match core::boost(&id) {
            Some(boost) => built_in.push(boost.id),
            None => other += 1,
        }
    }
    (built_in, other)
}

fn custom_description(prompt: &str) -> String {
    const MAX: usize = 110;
    let flat = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX {
        return flat;
    }
    let cut: String = flat.chars().take(MAX).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}\u{2026}", cut.trim_end_matches([',', '.', ';', ':']))
}

/// Enabled Boosts formatted for Live page `*` mention menus: Ghostex's built-in Boosts followed
/// by the user's custom Boosts, empty when Boosts are turned off in Settings. Returns only the
/// fields the picker renders and inserts.
pub(crate) fn mention_choices(paths: &GxserverPaths) -> Vec<Value> {
    let saved = read(paths);
    if saved.off {
        return Vec::new();
    }
    let boxes = crate::cloud_boxes::can_run(paths);
    BOOSTS
        .iter()
        .filter(|boost| !hidden(boost, boxes))
        .map(|boost| {
            json!({
                "label": boost.label,
                "description": boost.description,
                "section": core::tab_label_of(boost.id),
                "token": core::boost_link(boost.id, boost.label),
            })
        })
        .chain(saved.custom.iter().map(|boost| {
            json!({
                "label": boost.label,
                "description": custom_description(&boost.prompt),
                "section": "Custom",
                "token": core::boost_link(&boost.id, &boost.label),
            })
        }))
        .collect()
}

/// The Boosts that need a cloud box service (gx-chat-core's `boosts.rs`).
const CLOUD_BOX_BOOSTS: [&str; 1] = ["cloud-box"];

/// Whether a Boost can't do anything here now, so no menu shows it.
fn hidden(boost: &Boost, boxes: bool) -> bool {
    !boxes && CLOUD_BOX_BOOSTS.contains(&boost.id)
}

fn listing(paths: &GxserverPaths, saved: &Saved) -> Value {
    let boxes = crate::cloud_boxes::can_run(paths);
    json!({
        "on": !saved.off,
        "hintSeen": true,
        "boosts": BOOSTS.iter().map(|boost| {
            let prompt = edited(saved, boost);
            json!({
                "id": boost.id,
                "label": boost.label,
                "category": boost.category,
                "iconPath": boost.icon,
                "description": boost.description,
                "prompt": prompt.as_deref().unwrap_or(boost.prompt),
                "edited": prompt.is_some(),
                "default": boost.prompt,
                "hidden": hidden(boost, boxes),
            })
        }).collect::<Vec<_>>(),
        "custom": saved.custom,
        "icons": CUSTOM_ICONS,
    })
}

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "badRequest",
        message: message.into(),
    }
}

/// The most of a prompt kept: a Boost's prompt is a short instruction, not a document.
const PROMPT_MAX_CHARS: usize = 4_000;
/// The most of a user's Boost's name kept.
const LABEL_MAX_CHARS: usize = 40;

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str).map(str::trim)
}

fn checked_prompt(prompt: &str, max_chars: usize) -> Result<String, DomainStateError> {
    if prompt.is_empty() {
        return Err(bad("Say what the agent is told."));
    }
    if prompt.chars().count() > max_chars {
        return Err(bad(format!(
            "A Boost's prompt can be at most {max_chars} characters."
        )));
    }
    Ok(prompt.to_string())
}

fn checked_label(label: &str) -> Result<String, DomainStateError> {
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if label.is_empty() {
        return Err(bad("Give the Boost a name."));
    }
    Ok(label.chars().take(LABEL_MAX_CHARS).collect())
}

fn checked_icon(icon: Option<&str>) -> String {
    icon.filter(|icon| CUSTOM_ICONS.contains(icon))
        .unwrap_or(CUSTOM_ICONS[0])
        .to_string()
}

fn custom_index(saved: &Saved, params: &Map<String, Value>) -> Result<usize, DomainStateError> {
    let id = text(params, "id").unwrap_or_default();
    saved
        .custom
        .iter()
        .position(|custom| custom.id == id)
        .ok_or_else(|| bad(format!("You have no Boost called \"{id}\".")))
}

fn triage_source(value: &Value) -> Result<String, DomainStateError> {
    let invalid = || bad("Use a connector slug such as github, gmail, slack, or discordbot.");
    let slug = value.as_str().ok_or_else(invalid)?.trim();
    if slug.is_empty()
        || slug.len() > 80
        || !slug
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || !slug.as_bytes()[0].is_ascii_alphanumeric()
    {
        return Err(invalid());
    }
    Ok(slug.to_ascii_lowercase())
}

fn triage_state(saved: &Saved, workspace: &str) -> Value {
    json!({
        "sources": saved.triage_sources,
        "lastRead": saved.triage_last_read.get(workspace).cloned().unwrap_or_default(),
    })
}

/// One `/api/boosts` call.
pub(crate) fn handle(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = text(params, "op").unwrap_or("list");
    let workspace = text(params, "workspace")
        .filter(|key| !key.is_empty())
        .unwrap_or(crate::workspaces::DEFAULT_WORKSPACE_ID);
    // Source updates can arrive from another chat while Settings is editing a prompt.
    let _lock = SAVED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut saved = read_to_change(paths).map_err(|error| {
        let path = file(paths);
        eprintln!("Could not read {}: {error}", path.display());
        DomainStateError {
            code: "internalError",
            message: format!(
                "Couldn't read your saved Boosts. Check that you can open {}, then try again.",
                path.display()
            ),
        }
    })?;
    let mut added = None;
    match op {
        "list" => return Ok(listing(paths, &saved)),
        "getTriageSources" => return Ok(triage_state(&saved, workspace)),
        "setTriageSources" => {
            let sources = params
                .get("sources")
                .and_then(Value::as_array)
                .filter(|sources| !sources.is_empty())
                .ok_or_else(|| bad("Name at least one Triage source."))?;
            let mut picks = Vec::new();
            for source in sources {
                let source = triage_source(source)?;
                if !picks.contains(&source) {
                    picks.push(source);
                }
            }
            saved.triage_sources = picks;
        }
        "markTriageRead" => {
            let source = triage_source(params.get("source").unwrap_or(&Value::Null))?;
            let now = chrono::Utc::now().timestamp() as u64;
            let timestamp = params
                .get("timestamp")
                .and_then(Value::as_u64)
                .filter(|&timestamp| timestamp > 0 && timestamp <= now)
                .ok_or_else(|| bad("Use a last-read time in Unix seconds, no later than now."))?;
            let previous = saved
                .triage_last_read
                .entry(workspace.to_string())
                .or_default()
                .entry(source)
                .or_default();
            *previous = (*previous).max(timestamp);
        }
        "set" => {
            let id = core::canonical_id(text(params, "id").unwrap_or_default());
            // Triage can contain two prompts saved before the catalog merged them.
            let max_chars = if id == "triage" {
                2 * PROMPT_MAX_CHARS + 2
            } else {
                PROMPT_MAX_CHARS
            };
            let prompt = checked_prompt(text(params, "prompt").unwrap_or_default(), max_chars)?;
            if let Some(boost) = core::boost(id) {
                if id == "triage" {
                    saved.prompts.remove(LEGACY_TRIAGE);
                }
                if prompt == boost.prompt {
                    saved.prompts.remove(boost.id);
                } else {
                    saved
                        .prompts
                        .insert(boost.id.to_string(), Value::String(prompt));
                }
            } else {
                let index = custom_index(&saved, params)?;
                saved.custom[index].prompt = prompt;
            }
        }
        "reset" => {
            let id = text(params, "id").unwrap_or_default();
            let boost = core::boost(id).ok_or_else(|| {
                bad(format!(
                    "\"{id}\" is not one of Ghostex's Boosts, so it has nothing to reset to."
                ))
            })?;
            saved.prompts.remove(boost.id);
            if boost.id == "triage" {
                saved.prompts.remove(LEGACY_TRIAGE);
            }
        }
        "hintSeen" => {}
        "setOn" => {
            saved.off = params.get("on") != Some(&Value::Bool(true));
        }
        "addCustom" => {
            let boost = CustomBoost {
                id: new_custom_id(),
                label: checked_label(text(params, "label").unwrap_or_default())?,
                icon: checked_icon(text(params, "icon")),
                prompt: checked_prompt(
                    text(params, "prompt").unwrap_or_default(),
                    PROMPT_MAX_CHARS,
                )?,
            };
            saved.next = saved.next.max(1) + 1;
            added = Some(boost.id.clone());
            saved.custom.push(boost);
        }
        "updateCustom" => {
            let index = custom_index(&saved, params)?;
            if let Some(label) = text(params, "label") {
                saved.custom[index].label = checked_label(label)?;
            }
            if params.contains_key("icon") {
                saved.custom[index].icon = checked_icon(text(params, "icon"));
            }
            if let Some(prompt) = text(params, "prompt") {
                saved.custom[index].prompt = checked_prompt(prompt, PROMPT_MAX_CHARS)?;
            }
        }
        "deleteCustom" => {
            let index = custom_index(&saved, params)?;
            saved.custom.remove(index);
        }
        "moveCustom" => {
            let index = custom_index(&saved, params)?;
            let to = params
                .get("to")
                .and_then(Value::as_u64)
                .map_or(index, |to| (to as usize).min(saved.custom.len() - 1));
            let boost = saved.custom.remove(index);
            saved.custom.insert(to, boost);
        }
        other => return Err(bad(format!("Unknown Boosts op: {other}"))),
    }
    write(paths, &saved).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Ghostex could not save the Boosts: {error}"),
    })?;
    if matches!(op, "setTriageSources" | "markTriageRead") {
        return Ok(triage_state(&saved, workspace));
    }
    let mut answer = listing(paths, &saved);
    if let Some(id) = added {
        answer["added"] = json!(id);
    }
    Ok(answer)
}

// --- Settings Sync ------------------------------------------------------------------------------

/// A user's Boost synced under `boosts/custom/<id>` (`{label, icon, prompt}`).
pub(crate) const SYNC_CUSTOM_PREFIX: &str = "boosts/custom/";
/// The order of the user's Boosts (their ids).
pub(crate) const SYNC_ORDER_KEY: &str = "boosts/customOrder";
/// An edited prompt of one of Ghostex's Boosts, synced under `boosts/prompt/<id>`.
pub(crate) const SYNC_PROMPT_PREFIX: &str = "boosts/prompt/";

/// What Settings Sync carries of the Boosts, by synced key: each of the user's own Boosts, their
/// order and each edited prompt. The on/off switch and Triage's picks stay this computer's.
///
/// CDXC:Boosts 2026-12-12 WHY:
/// Boosts were kept per computer, and a chat's `*` list reads the Boosts of the computer its agent runs on, so Boosts made on one computer were missing in every chat on another (user: "when i try to use these boosts that i made with * it doesn't work"). They follow the user through Settings Sync's Boosts switch. Ids were numbered per computer (`custom-4`), so two computers' Boosts would have shared keys and one replaced the other: new ids are random, and a numbered id is renamed once before its first sync ([`give_custom_ids_unique`]), the old id kept as an alias so a pill already in a draft still sends its prompt.
/// SEE-ALSO: server/src/settings_sync/boosts_bridge.rs, packages/gx-core/src/settings_sync/mod.rs (the Boosts switch).
/// Whether the user wrote a Boost of their own.
pub(crate) fn has_own(paths: &GxserverPaths) -> bool {
    let _lock = SAVED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    !read(paths).custom.is_empty()
}

pub(crate) fn synced_values(paths: &GxserverPaths) -> BTreeMap<String, Value> {
    let saved = {
        let _lock = SAVED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        read(paths)
    };
    let mut values = BTreeMap::new();
    for boost in &saved.custom {
        values.insert(
            format!("{SYNC_CUSTOM_PREFIX}{}", boost.id),
            json!({ "label": boost.label, "icon": boost.icon, "prompt": boost.prompt }),
        );
    }
    if !saved.custom.is_empty() {
        let order: Vec<&str> = saved.custom.iter().map(|boost| boost.id.as_str()).collect();
        values.insert(SYNC_ORDER_KEY.to_string(), json!(order));
    }
    for (id, prompt) in &saved.prompts {
        if prompt
            .as_str()
            .is_some_and(|prompt| !prompt.trim().is_empty())
        {
            values.insert(format!("{SYNC_PROMPT_PREFIX}{id}"), prompt.clone());
        }
    }
    values
}

/// Before the Boosts first sync from this computer: each of the user's Boosts with a numbered id
/// gets a random one, the old id kept as its alias (CDXC:Boosts 2026-12-12 in
/// [`synced_values`]).
pub(crate) fn give_custom_ids_unique(paths: &GxserverPaths) -> std::io::Result<()> {
    let _lock = SAVED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut saved = read_to_change(paths)?;
    let mut changed = false;
    for index in 0..saved.custom.len() {
        if numbered_custom_id(&saved.custom[index].id) {
            let id = new_custom_id();
            let old = std::mem::replace(&mut saved.custom[index].id, id.clone());
            saved.aliases.insert(old, id);
            changed = true;
        }
    }
    if changed {
        write(paths, &saved)?;
    }
    Ok(())
}

/// One synced user's Boost as this computer keeps it, `None` when it is not a valid one.
fn synced_custom(id: &str, value: &Value) -> Option<CustomBoost> {
    if !id.starts_with("custom-")
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    let field = |key: &str| value.get(key).and_then(Value::as_str).map(str::trim);
    Some(CustomBoost {
        id: id.to_string(),
        label: checked_label(field("label")?).ok()?,
        icon: checked_icon(field("icon")),
        prompt: checked_prompt(field("prompt")?, PROMPT_MAX_CHARS).ok()?,
    })
}

/// Makes this computer's Boosts say what Settings Sync's `wanted` entries say (key, value or
/// `None` for a deletion, and the computer that wrote it). Keys it doesn't know are left alone.
pub(crate) fn write_synced(
    paths: &GxserverPaths,
    wanted: &[(String, Option<Value>, String)],
) -> std::io::Result<()> {
    let _lock = SAVED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut saved = read_to_change(paths)?;
    let mut order: Option<Vec<String>> = None;
    for (key, value, _) in wanted {
        if key == SYNC_ORDER_KEY {
            if let Some(ids) = value.as_ref().and_then(Value::as_array) {
                order = Some(
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                );
            }
        } else if let Some(id) = key.strip_prefix(SYNC_CUSTOM_PREFIX) {
            let at = saved.custom.iter().position(|boost| boost.id == id);
            match (
                value.as_ref().and_then(|value| synced_custom(id, value)),
                at,
            ) {
                (Some(boost), Some(at)) => saved.custom[at] = boost,
                (Some(boost), None) => saved.custom.push(boost),
                (None, Some(at)) if value.is_none() => {
                    saved.custom.remove(at);
                }
                _ => {}
            }
        } else if let Some(id) = key.strip_prefix(SYNC_PROMPT_PREFIX) {
            let known = core::boost(id).is_some() || id == LEGACY_TRIAGE;
            match value.as_ref().and_then(Value::as_str).map(str::trim) {
                Some(prompt)
                    if known
                        && !prompt.is_empty()
                        && prompt.chars().count() <= 2 * PROMPT_MAX_CHARS + 2 =>
                {
                    saved.prompts.insert(id.to_string(), json!(prompt));
                }
                None if value.is_none() => {
                    saved.prompts.remove(id);
                }
                _ => {}
            }
        }
    }
    // The synced order, then any Boost it doesn't name yet (one made here a moment ago).
    if let Some(order) = order {
        let mut ordered: Vec<CustomBoost> = order
            .iter()
            .filter_map(|id| {
                let at = saved.custom.iter().position(|boost| &boost.id == id)?;
                Some(saved.custom.remove(at))
            })
            .collect();
        ordered.append(&mut saved.custom);
        saved.custom = ordered;
    }
    write(paths, &saved)
}
