//! CDXC:SessionStatus 2026-11-28 WHY:
//! Antigravity (agy 1.5.18) starts a sub-agent with its `invoke_subagent` tool and runs it as a conversation of its own. The ACP stream shows only the parent's tool call (plus the child's calls that need an approval, under the parent's session with a `<childId>:` prefix on the call id), so the chat had no roster and nothing to open. agy records the link in plain files beside the parent's step log, which is what this reads (shapes from one recorded run, `server/tests/fixtures/antigravity_subagents/`):
//!
//! ```text
//! ~/.gemini/antigravity-cli/brain/<parent>/.system_generated/subagents/<child>.json
//!     {"conversationId": "<child>", "subagentDescriptor": {"typeName": "research",
//!      "role": "File Researcher"}, "state": "SUBAGENT_STATE_ALIVE", "spawnStepIndex": 4, …}
//! ~/.gemini/antigravity-cli/brain/<child>/.system_generated/logs/transcript_full.jsonl
//! ```
//!
//! The child's log is the same step log the lead's chat mirrors, so the viewer reads it through the same mirror. `state` stays `ALIVE` after the child's last reply (it can still be messaged) and turns `KILLED` when it is stopped, so whether it is still working comes from its log's last step: a reply with no tool calls is a finished child, anything else is work in flight. A child with no step for ten minutes is a leftover, not work. The roster lists working children and the ones started since the lead's latest prompt, so a finished child stays openable from the menu for the rest of that turn, also after a resume.
//! SEE-ALSO: server/src/session_chat_fleet_status.rs (read_fleet), server/src/session_chat_subagent.rs (opening a child), server/src/session_chat_antigravity_mirror.rs (the step log and the `agentId:` line on the spawn row), server/src/session_chat_antigravity_swarm.rs (a swarm's workers: their names, tasks and whether they were parked or stopped).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::Value;

use crate::lru_map::LruMap;
use crate::read_on::ReadOn;
use crate::session_chat_agent_fleet::{SessionChatAgentFleet, SessionChatSubAgent};
use crate::session_chat_antigravity_mirror::{
    antigravity_app_data_dir_for, find_antigravity_transcript, is_safe_antigravity_session_id,
};

const STALE_CHILD_SECONDS: u64 = 600;
const MAX_DESCRIPTOR_BYTES: u64 = 64 * 1024;
const MAX_CHILDREN: usize = 64;
const MAX_DEPTH: usize = 4;
/// Enough of a log's end to hold its last step (a step is one line).
const TAIL_BYTES: u64 = 256 * 1024;
/// Leads whose newest prompt is remembered with the place their log was read to.
const KEPT_LOGS: usize = 64;

/// One `subagents/<child>.json` record.
pub(crate) struct AntigravityChild {
    pub id: String,
    pub type_name: Option<String>,
    pub role: Option<String>,
    killed: bool,
    spawn_step_index: Option<u64>,
    descriptor_modified: Option<SystemTime>,
    /// The worker's name in the lead's swarm, for a child that is one.
    swarm_name: Option<String>,
    /// A swarm worker waiting to be woken: it is not working, and may still be asked for more.
    parked: bool,
}

/// `brain/<conversation>/.system_generated`, where agy keeps a conversation's own records.
fn records_dir(conversation_id: &str) -> PathBuf {
    antigravity_app_data_dir_for(conversation_id)
        .join("brain")
        .join(conversation_id)
        .join(".system_generated")
}

fn subagents_dir(conversation_id: &str) -> PathBuf {
    records_dir(conversation_id).join("subagents")
}

fn text_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// The children `conversation_id` started, in spawn order. No folder is no children.
pub(crate) fn antigravity_children(conversation_id: &str) -> anyhow::Result<Vec<AntigravityChild>> {
    if !is_safe_antigravity_session_id(conversation_id) {
        return Ok(Vec::new());
    }
    let entries = match fs::read_dir(subagents_dir(conversation_id)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut children = Vec::new();
    for entry in entries.flatten() {
        if children.len() >= MAX_CHILDREN {
            break;
        }
        let file_name = entry.file_name();
        let Some(id) = file_name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|id| is_safe_antigravity_session_id(id) && *id != conversation_id)
        else {
            continue;
        };
        let mut bytes = Vec::new();
        let Ok(file) = File::open(entry.path()) else {
            continue;
        };
        let modified = file.metadata().ok().and_then(|meta| meta.modified().ok());
        if file
            .take(MAX_DESCRIPTOR_BYTES)
            .read_to_end(&mut bytes)
            .is_err()
        {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        // The file is named for the child; a record naming another conversation is not trusted.
        if text_field(record.get("conversationId")).is_some_and(|named| named != id) {
            continue;
        }
        let descriptor = record.get("subagentDescriptor");
        children.push(AntigravityChild {
            id: id.to_string(),
            type_name: text_field(descriptor.and_then(|d| d.get("typeName"))),
            role: text_field(descriptor.and_then(|d| d.get("role"))),
            killed: record.get("state").and_then(Value::as_str) == Some("SUBAGENT_STATE_KILLED"),
            spawn_step_index: record.get("spawnStepIndex").and_then(Value::as_u64),
            descriptor_modified: modified,
            swarm_name: None,
            parked: false,
        });
    }
    // The lead's swarm roster names its workers and says which were parked or stopped; a worker
    // it lists that has no sub-agent record of its own is a child all the same.
    let mut members =
        crate::session_chat_antigravity_swarm::swarm_members(&records_dir(conversation_id));
    for child in &mut children {
        if let Some(member) = members.remove(&child.id) {
            child.killed |= member.killed;
            child.parked = member.parked;
            child.swarm_name = Some(member.name);
        }
    }
    let mut unrecorded: Vec<_> = members
        .into_iter()
        .filter(|(id, _)| id != conversation_id && records_dir(id).is_dir())
        .collect();
    unrecorded.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (id, member) in unrecorded {
        if children.len() >= MAX_CHILDREN {
            break;
        }
        children.push(AntigravityChild {
            id,
            type_name: None,
            role: None,
            killed: member.killed,
            spawn_step_index: None,
            descriptor_modified: None,
            swarm_name: Some(member.name),
            parked: member.parked,
        });
    }
    children.sort_by(|a, b| {
        a.spawn_step_index
            .cmp(&b.spawn_step_index)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(children)
}

/// The step logs of every conversation `root_id` started, however far down. One that is named and
/// has no log is an error.
pub(crate) fn antigravity_helpers(root_id: &str) -> anyhow::Result<Vec<PathBuf>> {
    let mut found = vec![root_id.to_string()];
    let mut logs = Vec::new();
    let mut at = 0;
    while let Some(parent) = found.get(at).cloned() {
        at += 1;
        let mut ids: Vec<String> = match fs::read_dir(subagents_dir(&parent)) {
            Ok(entries) => entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<std::io::Result<Vec<_>>>()?
                .iter()
                .filter_map(|name| name.to_str()?.strip_suffix(".json").map(str::to_string))
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let members = crate::session_chat_antigravity_swarm::swarm_members(&records_dir(&parent));
        ids.extend(members.into_keys().filter(|id| records_dir(id).is_dir()));
        for id in ids {
            if !found.contains(&id) {
                let log = find_antigravity_transcript(&id);
                logs.push(log.ok_or_else(|| anyhow::anyhow!("a helper agent has no log"))?);
                found.push(id);
            }
        }
    }
    Ok(logs)
}

/// `selector` when it is `root_id`'s child or a child's child (the viewer's Back stack opens
/// nested ones from inside their parent), refusing any other conversation.
pub(crate) fn antigravity_descendant(
    root_id: &str,
    selector: &str,
) -> anyhow::Result<AntigravityChild> {
    anyhow::ensure!(
        is_safe_antigravity_session_id(selector),
        "Not an Antigravity subagent id."
    );
    let mut level = vec![root_id.to_string()];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for parent in &level {
            for child in antigravity_children(parent)? {
                if child.id == selector {
                    return Ok(child);
                }
                next.push(child.id);
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    anyhow::bail!("This subagent does not belong to this session.")
}

/// The last complete step of a step log.
fn last_step(path: &Path) -> Option<Value> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .find_map(|line| {
            serde_json::from_str::<Value>(line)
                .ok()
                .filter(Value::is_object)
        })
}

/// Whether the step log's tail holds a step of the model's own (a parked swarm worker that has
/// one has done work; one without is still waiting to start).
fn has_worked(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(length) = file.metadata().map(|meta| meta.len()) else {
        return false;
    };
    if file
        .seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .is_err()
    {
        return false;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return false;
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|line| line.contains("\"PLANNER_RESPONSE\""))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|step| step.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE"))
}

fn first_step(path: &Path) -> Option<Value> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(TAIL_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    text.lines().find_map(|line| {
        serde_json::from_str::<Value>(line)
            .ok()
            .filter(Value::is_object)
    })
}

/// The model of the newest step that names one, split into agy's model and level
/// (`gemini-3.8-flash-low` is `gemini-3.8-flash` at `low`).
fn latest_model(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(mut file) = File::open(path) else {
        return (None, None);
    };
    let length = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    if file
        .seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .and_then(|_| file.read_to_end(&mut bytes))
        .is_err()
    {
        return (None, None);
    }
    let raw = String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .filter(|line| line.contains("\"model\""))
        .find_map(|line| text_field(serde_json::from_str::<Value>(line).ok()?.get("model")));
    match raw {
        Some(raw) => match crate::agent_model_catalog::split_antigravity_model_id(&raw) {
            Some((model, effort)) => (Some(model), Some(effort)),
            None => (Some(raw), None),
        },
        None => (None, None),
    }
}

/// The model and level a child last ran on, for the viewer's header.
pub(crate) fn antigravity_child_model(child_id: &str) -> (Option<String>, Option<String>) {
    find_antigravity_transcript(child_id)
        .map(|path| latest_model(&path))
        .unwrap_or((None, None))
}

fn step_time_ms(step: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(step.get("created_at")?.as_str()?)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn is_final_reply(step: &Value) -> bool {
    step.get("source").and_then(Value::as_str) == Some("MODEL")
        && step.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE")
        && step.get("status").and_then(Value::as_str) != Some("RUNNING")
        && step
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
}

/// The step index of the lead's latest prompt, so children it started before that are history.
fn latest_prompt_step(root_id: &str) -> Option<u64> {
    /// Each lead's log as far as it was read, with the newest prompt in it.
    static LOGS: LazyLock<Mutex<LruMap<PathBuf, (ReadOn, Option<u64>)>>> =
        LazyLock::new(|| Mutex::new(LruMap::new(KEPT_LOGS)));
    let path = find_antigravity_transcript(root_id)?;
    let mut logs = LOGS.lock().unwrap_or_else(PoisonError::into_inner);
    if logs.get(&path).is_none() {
        logs.insert(path.clone(), Default::default());
    }
    let (log, newest) = logs.get_mut(&path)?;
    let steps = log.lines(&path).ok()?;
    let prompt = String::from_utf8_lossy(&steps.bytes)
        .lines()
        .rev()
        .filter(|line| line.contains("\"USER_EXPLICIT\""))
        .find_map(|line| {
            let step = serde_json::from_str::<Value>(line).ok()?;
            (step.get("source").and_then(Value::as_str) == Some("USER_EXPLICIT"))
                .then(|| step.get("step_index").and_then(Value::as_u64))
                .flatten()
        });
    if prompt.is_some() || steps.from_start {
        *newest = prompt;
    }
    *newest
}

/// Where a child stands, read from its step log.
struct ChildProgress {
    /// No step for ten minutes: a leftover, not work.
    quiet: bool,
    /// Stopped, its last step is a reply with no tool calls, or it is a swarm worker that has
    /// worked and is parked again (it posted its answer and waits to be woken).
    finished: bool,
    working: bool,
    started_at: i64,
    /// Now while it works, else its last step's time.
    ended_at: i64,
    model: Option<String>,
    effort: Option<String>,
}

fn child_progress(child: &AntigravityChild, now_ms: i64) -> ChildProgress {
    let log = find_antigravity_transcript(&child.id);
    let log_modified = log
        .as_deref()
        .and_then(|path| fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok());
    let last = log.as_deref().and_then(last_step);
    let first = log.as_deref().and_then(first_step);
    let quiet = age_seconds(log_modified.or(child.descriptor_modified))
        .is_none_or(|age| age > STALE_CHILD_SECONDS);
    let finished = child.killed
        || last.as_ref().is_some_and(is_final_reply)
        || (child.parked && log.as_deref().is_some_and(has_worked));
    let working = !finished && !quiet && !child.parked;
    let descriptor_ms = child
        .descriptor_modified
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|at| at.as_millis() as i64);
    let started_at = first
        .as_ref()
        .and_then(step_time_ms)
        .or(descriptor_ms)
        .unwrap_or(now_ms);
    let ended_at = if working {
        now_ms
    } else {
        last.as_ref().and_then(step_time_ms).unwrap_or(started_at)
    };
    let (model, effort) = log.as_deref().map(latest_model).unwrap_or((None, None));
    ChildProgress {
        quiet,
        finished,
        working,
        started_at,
        ended_at,
        model,
        effort,
    }
}

/// What a child was asked to do. A swarm worker's role is only "Swarm Worker (name)", so its task
/// is the message the lead started it with; any other child's is its role.
fn child_task(child: &AntigravityChild, root_id: &str) -> Option<String> {
    child
        .swarm_name
        .as_ref()
        .and_then(|_| {
            crate::session_chat_antigravity_swarm::launch_task(&records_dir(&child.id), root_id)
        })
        .or_else(|| child.role.clone())
}

fn age_seconds(modified: Option<SystemTime>) -> Option<u64> {
    SystemTime::now()
        .duration_since(modified?)
        .ok()
        .map(|age| age.as_secs())
}

/// `Err` is unreadable evidence, so callers show the last roster as unavailable.
pub(crate) fn read_antigravity_fleet(
    session: &Value,
) -> anyhow::Result<Option<SessionChatAgentFleet>> {
    if session.get("lifecycleState").and_then(Value::as_str) != Some("running") {
        return Ok(None);
    }
    let Some(root_id) = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .filter(|id| is_safe_antigravity_session_id(id))
    else {
        return Ok(None);
    };
    let children = antigravity_children(root_id)?;
    if children.is_empty() {
        return Ok(None);
    }
    let turn_start = latest_prompt_step(root_id);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut agents = Vec::new();
    for child in children {
        let progress = child_progress(&child, now_ms);
        let this_turn = match (turn_start, child.spawn_step_index) {
            (Some(prompt), Some(spawn)) => spawn > prompt,
            _ => !progress.quiet,
        };
        if !progress.working && !this_turn {
            continue;
        }
        let nested = antigravity_children(&child.id)
            .map(|nested| nested.len() as u32)
            .unwrap_or(0);
        agents.push(SessionChatSubAgent {
            id: Some(child.id.clone()),
            started_at: progress.started_at,
            working: progress.working,
            done: progress.finished,
            name: match &child.swarm_name {
                Some(name) => format!("@{name}"),
                None => child
                    .type_name
                    .clone()
                    .unwrap_or_else(|| "subagent".to_string()),
            },
            model: progress.model,
            effort: progress.effort,
            task: child_task(&child, root_id),
            elapsed_seconds: Some(((progress.ended_at - progress.started_at).max(0) / 1000) as u64),
            tokens: None,
            nested: (nested > 0).then_some(nested),
        });
    }
    Ok((!agents.is_empty()).then(|| SessionChatAgentFleet::new(agents)))
}

/// Whether a tool call starts a helper: `invoke_subagent`, or a `swarm` call that adds a worker
/// (`action: "add"`; a call without an action counts, a `kill` or a `list` does not).
pub(crate) fn starts_helper(name: &str, args: &Value) -> bool {
    match name {
        "invoke_subagent" => true,
        "swarm" => matches!(
            args.get("action").and_then(Value::as_str),
            None | Some("add")
        ),
        _ => false,
    }
}

/// The lead's steps that started helpers: each `PLANNER_RESPONSE` step with an `invoke_subagent`
/// call or a `swarm` call that adds a worker, and whether it was a swarm's.
///
/// Kept per step log until the log changes (its size and time): detection asks about once a second
/// while a chat is open, and the whole log is read to find these steps (the delta review of
/// PR #885).
fn spawn_steps(root_id: &str) -> Vec<(u64, bool)> {
    type Stamp = (u64, Option<SystemTime>);
    static KEPT: std::sync::Mutex<Option<HashMap<PathBuf, (Stamp, Vec<(u64, bool)>)>>> =
        std::sync::Mutex::new(None);
    const MAX_KEPT: usize = 128;
    let Some(path) = find_antigravity_transcript(root_id) else {
        return Vec::new();
    };
    let stamp = fs::metadata(&path)
        .ok()
        .map(|meta| (meta.len(), meta.modified().ok()));
    if let (Some(stamp), Ok(kept)) = (stamp, KEPT.lock()) {
        if let Some((seen, steps)) = kept.as_ref().and_then(|kept| kept.get(&path)) {
            if *seen == stamp {
                return steps.clone();
            }
        }
    }
    let steps = read_spawn_steps(&path);
    if let (Some(stamp), Ok(mut kept)) = (stamp, KEPT.lock()) {
        let kept = kept.get_or_insert_with(HashMap::new);
        if kept.len() >= MAX_KEPT {
            kept.clear();
        }
        kept.insert(path, (stamp, steps.clone()));
    }
    steps
}

fn read_spawn_steps(path: &Path) -> Vec<(u64, bool)> {
    let mut bytes = Vec::new();
    if File::open(path)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .is_err()
    {
        return Vec::new();
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|line| line.contains("\"invoke_subagent\"") || line.contains("\"swarm\""))
        .filter_map(|line| {
            let step = serde_json::from_str::<Value>(line).ok()?;
            if step.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") {
                return None;
            }
            let calls = step.get("tool_calls")?.as_array()?;
            let spawn = |name: &str| {
                calls.iter().any(|call| {
                    call.get("name").and_then(Value::as_str) == Some(name)
                        && starts_helper(name, call.get("args").unwrap_or(&Value::Null))
                })
            };
            let swarm = spawn("swarm");
            if !swarm && !spawn("invoke_subagent") {
                return None;
            }
            Some((step.get("step_index")?.as_u64()?, swarm))
        })
        .collect()
}

/// A label's sort key with its trailing number read as a number.
fn natural_key(label: &Value) -> (String, u64) {
    let label = label.as_str().unwrap_or_default();
    let stem = label.trim_end_matches(|c: char| c.is_ascii_digit());
    (stem.to_string(), label[stem.len()..].parse().unwrap_or(0))
}

/// The id a helpers card is keyed by: the lead's step that started them. The chat's transcript
/// gives that step's first spawn call the same id (session_chat_decode_antigravity.rs).
pub(crate) fn helpers_card_id(step_index: u64) -> String {
    format!("{HELPERS_CARD_PREFIX}{step_index}")
}

pub(crate) const HELPERS_CARD_PREFIX: &str = "antigravity-helpers-";

/// CDXC:SessionStatus 2026-11-29 DECISION:
/// User, on the mockup page for the agent GUI picks (Q5521, option B): Antigravity's helpers (a sub-agent it starts, or a named swarm of several) show as "the swarm card in the chat (not the Subagents pill)": a card where the lead started them, one row per helper that opens its work, which stays after the turn ends. One place only, so the same helpers never show twice.
/// WHY: the card is the chat's existing workflow card (Claude's Workflow runs), so it rides the same `workflows` side state as one run per lead step that started helpers (`kind: "helpers"`), keyed by `helpers_card_id`. A helper belongs to the last such step before the step that recorded its start (`spawnStepIndex`); a swarm worker with no record of its own goes with the last `swarm` call. Every helper is listed, not only this turn's, because the card stays. The roster above still feeds the Subagents pill of clients from before the card; a client that draws the card leaves these helpers out of the pill.
/// SEE-ALSO: packages/gx-chat-core/src/transcript/workflow_card.rs (the card and its words), packages/gx-chat-core/src/extras/agent_fleet.rs (the pill leaves them out).
pub(crate) fn read_antigravity_helper_cards(
    session: &Value,
) -> Option<crate::session_chat_claude_workflow_cards::SessionChatWorkflows> {
    let root_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .filter(|id| is_safe_antigravity_session_id(id))?;
    let children = antigravity_children(root_id).ok()?;
    if children.is_empty() {
        return None;
    }
    let steps = spawn_steps(root_id);
    let last_swarm = steps.iter().rev().find(|(_, swarm)| *swarm);
    // The swarm's own name, when it was given one; a worker's name is never the swarm's.
    let swarm_title = crate::session_chat_antigravity_swarm::swarm_title(&records_dir(root_id));
    let now_ms = chrono::Utc::now().timestamp_millis();
    // Lead step -> its helpers' rows, in spawn order.
    let mut cards: std::collections::BTreeMap<u64, Vec<(bool, i64, Value)>> = Default::default();
    for child in &children {
        let step = match child.spawn_step_index {
            Some(recorded) => steps.iter().rev().find(|(step, _)| *step < recorded),
            None => last_swarm,
        };
        let Some((step, _)) = step else {
            continue;
        };
        let progress = child_progress(child, now_ms);
        let status = if progress.working {
            "running"
        } else if child.killed {
            "stopped"
        } else if progress.finished {
            "done"
        } else if child.parked {
            "queued"
        } else {
            "stopped"
        };
        let label = child
            .swarm_name
            .clone()
            .or_else(|| child.type_name.clone())
            .unwrap_or_else(|| "helper".to_string());
        let mut agent = serde_json::json!({
            "id": child.id,
            "label": label,
            "preview": child_task(child, root_id).unwrap_or_default(),
            "status": status,
            "startedAt": progress.started_at,
            "model": progress.model.unwrap_or_default(),
        });
        if !progress.working {
            agent["finishedAt"] = progress.ended_at.into();
        }
        cards.entry(*step).or_default().push((
            child.swarm_name.is_some(),
            progress.started_at,
            agent,
        ));
    }
    let runs: Vec<Value> = cards
        .into_iter()
        .map(|(step, mut helpers)| {
            // A swarm's workers in the order of their names ("reviewer-2" before "reviewer-10"),
            // not of their conversation ids.
            helpers.sort_by(|a, b| natural_key(&a.2["label"]).cmp(&natural_key(&b.2["label"])));
            let swarm = helpers.iter().any(|(swarm, _, _)| *swarm);
            let name = swarm_title.clone().unwrap_or_default();
            let running = helpers
                .iter()
                .any(|(_, _, agent)| agent["status"] == "running");
            let started = helpers.iter().map(|(_, at, _)| *at).min();
            // A lone helper's card is named for what it is: its role, else its type.
            let lone_role = (!swarm && helpers.len() == 1)
                .then(|| {
                    children
                        .iter()
                        .find(|child| helpers[0].2["id"] == child.id.as_str())
                        .and_then(|child| child.role.clone().or_else(|| child.type_name.clone()))
                })
                .flatten();
            let mut run = serde_json::json!({
                "kind": "helpers",
                "swarm": swarm,
                "callId": helpers_card_id(step),
                "status": if running { "running" } else { "completed" },
                "name": if swarm { name } else { lone_role.unwrap_or_default() },
                "agents": helpers.into_iter().map(|(_, _, agent)| agent).collect::<Vec<_>>(),
            });
            if let Some(started) = started {
                run["startedAt"] = started.into();
            }
            run
        })
        .collect();
    (!runs.is_empty())
        .then_some(crate::session_chat_claude_workflow_cards::SessionChatWorkflows { runs })
}
