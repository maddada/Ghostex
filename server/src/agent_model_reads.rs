//! When an agent's model list is read from its CLI besides the background pass: a model picker
//! opened, or Ghostex saw a new version of the CLI. The read itself, and serving what it found, is
//! `agent_model_catalog::read_and_adopt_lineup`.
//!
//! CDXC:AgentProviders 2026-12-22 DECISION:
//! User (Q2234): "we should auto fetch on opening the model picker or when new Claude Code version is installed (same for other agents)". A picker opens at once with the list Ghostex has and the changed list reaches it when the read ends. Antigravity keeps its own earlier decision (Q5210, 2026-11-27: `agy models` once per agy version or on Fetch latest models, because each read asks Google on the user's account), so opening its tab reads nothing.
//! SEE-ALSO: packages/gx-chat-core/src/menus/picker/refresh.rs (`opened`, which chats send), apps/desktop/src/app/window/settings_modal/fields/model_picker.rs (Settings' pickers), apps/mobile/app/src/screens/settings/modelPickerOpened.ts (the phone's).

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use serde_json::{json, Value};

use crate::{
    agent_model_catalog::{lineup_read_running, read_and_adopt_lineup, LineupAsk},
    agent_model_lineups::TIMED_AGENTS,
    agent_model_pickers::PickerFailure,
    logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger, LogLevel},
};

/// An opened picker does not ask a CLI again this soon after it was last asked. Claude Code's read
/// starts a hidden Claude for 5 to 13 seconds, so opening the picker a few times in a row, or going
/// back and forth between its tabs, starts it once.
pub(crate) const PICKER_OPEN_GAP: Duration = Duration::from_secs(2 * 60);

/// Which file an agent's CLI was when its list was last read: an update replaces the file, or
/// points the link at another one.
#[derive(Clone, Debug, PartialEq)]
struct ProgramStamp {
    file: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
}

#[derive(Default)]
struct AgentReads {
    asked: Option<Instant>,
    program: Option<(PathBuf, ProgramStamp)>,
    /// The version Settings' agent list last showed.
    version: Option<String>,
    /// That version changed since the last read.
    new_version: bool,
    logged: Option<(Option<String>, PickerFailure)>,
}

fn reads() -> MutexGuard<'static, BTreeMap<String, AgentReads>> {
    static READS: Mutex<BTreeMap<String, AgentReads>> = Mutex::new(BTreeMap::new());
    READS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

static LOGGER: OnceLock<Arc<GxserverLogger>> = OnceLock::new();

pub(crate) fn set_logger(logger: Arc<GxserverLogger>) {
    let _ = LOGGER.set(logger);
}

/// The CLI was just asked for its list.
pub(crate) fn note_asked(agent: &str) {
    reads().entry(agent.to_string()).or_default().asked = Some(Instant::now());
}

/// Whether the CLI was asked within [`PICKER_OPEN_GAP`] and has not been replaced since.
pub(crate) fn asked_recently(agent: &str) -> bool {
    let recent = reads()
        .get(agent)
        .and_then(|reads| reads.asked)
        .is_some_and(|asked| asked.elapsed() < PICKER_OPEN_GAP);
    recent && !cli_changed(agent)
}

fn stamp(program: &std::path::Path) -> Option<ProgramStamp> {
    let file = std::fs::canonicalize(program).ok()?;
    let meta = std::fs::metadata(&file).ok()?;
    Some(ProgramStamp {
        modified: meta.modified().ok(),
        size: meta.len(),
        file,
    })
}

/// Remembers which program file `agent`'s list is about to be read from.
pub(crate) fn remember_program(agent: &str) {
    let home = crate::resume_lookup::home_dir();
    let program = if agent == "opencode" {
        crate::agent_cli::opencode::opencode2_program(&home).map(PathBuf::from)
    } else {
        crate::agent_hooks::probing::resolve_probe_command(agent, &home).map(PathBuf::from)
    };
    let program = program.and_then(|path| stamp(&path).map(|stamp| (path, stamp)));
    let mut reads = reads();
    let reads = reads.entry(agent.to_string()).or_default();
    reads.program = program;
    reads.new_version = false;
}

/// Whether `agent`'s CLI was updated since its list was last read. Only looks at the program file,
/// so the background pass can ask every few seconds without starting anything.
pub(crate) fn cli_changed(agent: &str) -> bool {
    let (program, new_version) = match reads().get(agent) {
        Some(reads) => (reads.program.clone(), reads.new_version),
        None => return false,
    };
    // A file that is gone for a moment is an update under way: wait for the new one.
    new_version || program.is_some_and(|(path, known)| stamp(&path).is_some_and(|now| now != known))
}

/// Another part of gxserver read `agent`'s version (Settings' agent row): a new one is read at the
/// background pass's next tick. Covers a CLI behind a version manager's shim, whose file stays.
pub(crate) fn note_cli_version(agent: &str, version_text: &str) {
    if !TIMED_AGENTS.contains(&agent) {
        return;
    }
    let Some(version) = crate::agent_cli::latest::version_in(version_text) else {
        return;
    };
    let mut reads = reads();
    let reads = reads.entry(agent.to_string()).or_default();
    if reads
        .version
        .as_ref()
        .is_some_and(|known| *known != version)
    {
        reads.new_version = true;
    }
    reads.version = Some(version);
}

/// Logs why a picker read failed, once per version and reason: the background pass tries again
/// every few minutes. The log keeps failures whatever its switches say, so a report has it.
pub(crate) fn log_failure(
    agent: &str,
    version: Option<&str>,
    failure: PickerFailure,
    took: Duration,
) {
    if failure == PickerFailure::NotInstalled {
        return;
    }
    let this = Some((version.map(str::to_string), failure));
    {
        let mut reads = reads();
        let reads = reads.entry(agent.to_string()).or_default();
        if reads.logged == this {
            return;
        }
        reads.logged = this;
    }
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let _ = logger.log_routine(
        DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: LogLevel::Warn,
            event: "agentModelPickerReadFailed".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: Some(took.as_millis()),
            error: None,
            details: Some(json!({
                "agent": agent,
                "cliVersion": version,
                "reason": failure.reason(),
            })),
        },
    );
}

/// `/api/agentModelPickerOpened {agent, wait?}`: a model picker shows `agent`'s list. Answers at
/// once and reads in the background (`agentModelCatalogChanged` carries a changed list); with
/// `wait` it answers once the read ended, for a picker that asks for its rows again itself.
///
/// WHY: an endpoint of its own rather than a flag on `refreshAgentModelLineup`, whose older
/// versions would ignore the flag and start the CLI every time a picker opens, Antigravity's too.
pub(crate) async fn handle_picker_opened_http(
    state: &crate::server::AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> crate::server::RoutedResponse {
    let agent = body
        .pointer("/params/agent")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let wait = body.pointer("/params/wait").and_then(Value::as_bool) == Some(true);
    // An unwaited open during a read has nothing to add: that read tells every client.
    let reading = TIMED_AGENTS.contains(&agent.as_str())
        && if lineup_read_running(&agent) {
            wait
        } else {
            !asked_recently(&agent)
        };
    let mut changed = false;
    if reading {
        let (agent, paths, event_hub, server_id) = (
            agent.clone(),
            state.paths.clone(),
            state.event_hub.clone(),
            state.metadata.server_id.clone(),
        );
        let read = tokio::task::spawn_blocking(move || {
            read_and_adopt_lineup(
                &agent,
                LineupAsk::PickerOpened,
                &paths,
                &event_hub,
                &server_id,
            )
        });
        if wait {
            changed = read.await.is_ok_and(|outcome| outcome.changed);
        }
    }
    crate::server::routed_json(
        Some(endpoint_path),
        axum::http::StatusCode::OK,
        crate::protocol::rpc_success(
            request_id,
            json!({ "agent": agent, "reading": reading, "changed": changed }),
        ),
    )
}
