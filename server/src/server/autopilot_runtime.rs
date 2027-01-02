//! Autopilot's watcher: while the switch is on, it looks at every session Autopilot covers on each
//! sweep (2 minutes by default) and as soon as an agent hook says a turn ended, and acts on the
//! cases a rule can settle, logging every decision:
//!
//! - A session that ended its turn while something waits for it: "carry on". Queued task results
//!   and a turn that stopped mid-task go 45 seconds after the turn ended; "I wait on a background
//!   job" with no job in sight after the coordinator's idle round (10 minutes); a turn cut off
//!   (asleep, restarted) once its transcript has been quiet a whole stall round (8 minutes).
//! - Codex's own update prompt holding a session: Escape, which picks Skip.
//! - A working session with no output long enough to count as stuck (8 minutes; a coordinator's
//!   thread after its coordinator's nudge, 16): interrupt and "carry on"; a quiet round later,
//!   reload it on its own conversation; a round after that, leave it for the user.
//! - A session at a usage limit its own account policy waits out: move it to the ready account
//!   with the most room.
//! - A session whose terminal ended and that Ghostex's self-heal gave up on: reload it once more.
//!
//! Each kind of action has an hourly cap per session, so nothing loops: past it the session is
//! left for the user with a note in the log.
//!
//! CDXC:Autopilot 2026-11-07 DECISION:
//! User, on the design page: Ghostex watches events and sweeps cheaply, and an agent wakes only for judgment calls; this file is the watch, and it acts on the rule-based cases ("carry on a parked thread whose job finished, interrupt and carry on a hung one, reload a frozen one, switch account on a limit, restart a dead session") and logs every decision. It supersedes, for sessions Autopilot covers while its switch is on, the 2026-11-05 decision that Ghostex itself never interrupts or reloads (coordinators/stall.rs): the user turned Autopilot on to have it heal. Answering questions and approval cards, the judgment agent and its notes come with phase 2.
//! SEE-ALSO: server/src/autopilot/ (choices and log), server/src/coordinators/stall.rs and idle_wait.rs (the clocks it reads), server/src/accounts/autopilot.rs (the switch).

use super::*;

use std::sync::OnceLock;

use crate::autopilot::{self, AutopilotConfig, LogEntry, Outcome};
use crate::coordinators::{self, IdleWaitReason, SessionKey};
use crate::presentation::{effective_lifecycle_state, presentation_activity};
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

const TICK: Duration = Duration::from_secs(10);
/// A session that ended its turn is left this long before Autopilot carries it on: task
/// notifications and the agent's own next turn often follow within seconds.
const SETTLE_MS: i64 = 45_000;
/// A sleeping session is looked at only when it was active this recently.
const SLEEPING_RECENT_MS: i64 = 6 * 60 * 60 * 1000;
/// Messages read back for a session's newest turn and words.
const TURN_TAIL_MESSAGES: usize = 24;
const HOUR_MS: i64 = 60 * 60 * 1000;
const MAX_CARRY_ONS_PER_HOUR: usize = 6;
const MAX_RELOADS_PER_HOUR: usize = 3;
const MAX_SWITCHES_PER_HOUR: usize = 2;
/// Questions answered and approvals given per session per hour.
const MAX_ANSWERS_PER_HOUR: usize = 30;
/// Times one session is handed to the supervisor by a check-up per hour.
const MAX_CHECKUPS_PER_HOUR: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    CarryOn,
    Interrupt,
    Reload,
    Switch,
    Answer,
    /// Handed to the supervisor by a check-up (autopilot_checkup.rs).
    Checkup,
}

impl Kind {
    fn cap(self) -> usize {
        match self {
            Self::CarryOn | Self::Interrupt => MAX_CARRY_ONS_PER_HOUR,
            Self::Reload => MAX_RELOADS_PER_HOUR,
            Self::Switch => MAX_SWITCHES_PER_HOUR,
            Self::Answer => MAX_ANSWERS_PER_HOUR,
            Self::Checkup => MAX_CHECKUPS_PER_HOUR,
        }
    }

    /// The rule's words in a check-up's reason.
    fn words(self) -> &'static str {
        match self {
            Self::CarryOn => "carrying it on",
            Self::Interrupt => "interrupting it",
            Self::Reload => "reloading it",
            Self::Switch => "switching its account",
            Self::Answer => "answering its prompts",
            Self::Checkup => "check-ups",
        }
    }
}

/// What Autopilot remembers about one session.
#[derive(Default)]
struct Pilot {
    /// The alert about the step whose card it holds for the user.
    alert: autopilot::held::Alert,
    gate: SessionChatTranscriptGate,
    idle_path: coordinators::ThreadTranscriptPath,
    /// Every action taken, for the hourly caps.
    acted: Vec<(Kind, i64)>,
    /// The idle stretch (its last turn's end) already carried on.
    carried_on: Option<i64>,
    /// When a "carry on" last reached it, for the check-up.
    carried_on_at: Option<i64>,
    /// When a "carry on" last failed to reach it, and whether an open card refused it: that stretch
    /// isn't tried again, so the check-up takes over.
    carry_on_failed: Option<(i64, bool)>,
    /// When the background job it waits on was last seen running, in this idle stretch or before.
    job_ran_at: Option<i64>,
    /// The quiet stretch acted on, what was done and when.
    quiet: Option<(i64, Kind, i64)>,
    /// The quiet stretch already left for the user.
    quiet_parked: Option<i64>,
    /// When it was left, for the check-up.
    quiet_parked_at: Option<i64>,
    /// The self-heal give-up already acted on.
    gave_up_seen: Option<i64>,
    /// When the session was last seen at a usage limit Autopilot could not switch away from.
    limit_parked: bool,
    /// Caps already logged, so a capped session is parked once.
    capped: Option<Kind>,
    /// When a cap last held an action back, for the check-up.
    capped_at: Option<i64>,
    /// An action is running for this session.
    busy: bool,
    /// It waits on a background job and is carried on once its idle round is over: no automatic
    /// sleep takes it before that (`autopilot::nudge_due`).
    nudge_due: bool,
    /// Its turn ended too recently to judge: look again after the settle.
    recheck: bool,
    /// Its questions and approval prompts.
    prompts: super::autopilot_answers::PromptMemory,
    /// The prompt the action running now decides.
    deciding: Option<String>,
}

impl Pilot {
    fn count(&mut self, kind: Kind, now: i64) -> usize {
        self.acted.retain(|(_, at)| now - at < HOUR_MS);
        self.acted.iter().filter(|(done, _)| *done == kind).count()
    }
}

#[derive(Default)]
struct Memory {
    pilots: HashMap<SessionKey, Pilot>,
    last_sweep_ms: i64,
    /// The last supervisor check-up (autopilot_checkup.rs).
    last_checkup_ms: i64,
    /// The outage Autopilot is waiting through (since when this computer is offline).
    offline_since: Option<i64>,
}

/// What the network lets Autopilot do on one tick.
#[derive(Debug, PartialEq, Eq)]
enum NetworkGate {
    /// Online as before: act as usual.
    Go,
    /// Offline: send nothing, wake no supervisor. `started` on the tick that noticed it.
    Hold { started: Option<i64> },
    /// The network came back: carry on with a full sweep now, not at the next one.
    Back { offline_since: i64 },
}

/// CDXC:OfflineHold 2026-11-07 WHY:
/// A carry-on, a reload or a supervisor call made while the computer is offline cannot reach the agent's API and only burns the hourly caps, so Autopilot holds everything while `network_status` says offline and sweeps at once when it is back (a sweep is 2 minutes apart by default, too slow for "resume within a few seconds").
fn network_gate(memory: &mut Memory, offline_since: Option<i64>) -> NetworkGate {
    match (memory.offline_since, offline_since) {
        (None, Some(since)) => {
            memory.offline_since = Some(since);
            NetworkGate::Hold {
                started: Some(since),
            }
        }
        (Some(_), Some(_)) => NetworkGate::Hold { started: None },
        (Some(since), None) => {
            memory.offline_since = None;
            memory.last_sweep_ms = 0;
            NetworkGate::Back {
                offline_since: since,
            }
        }
        (None, None) => NetworkGate::Go,
    }
}

/// One line in the log for the computer going offline or coming back.
fn log_network(state: &AppState, gate: &NetworkGate, now: i64) {
    let (saw, did) = match gate {
        NetworkGate::Hold {
            started: Some(since),
        } => (
            format!(
                "{} went offline at {}.",
                crate::connected_computers::this_computer_name(),
                crate::network_status::local_clock(*since)
            ),
            "Waiting for the network: no carry-ons, reloads or supervisor calls until it's back."
                .to_string(),
        ),
        NetworkGate::Back { offline_since } => (
            format!(
                "The network is back after {} (offline since {}).",
                crate::network_status::outage_length(now - offline_since),
                crate::network_status::local_clock(*offline_since)
            ),
            "Carrying on: every covered session is looked at now.".to_string(),
        ),
        _ => return,
    };
    autopilot::append_log(
        &state.paths,
        &LogEntry {
            at: coordinators::iso_from_ms(now).unwrap_or_default(),
            project_id: String::new(),
            session_id: String::new(),
            title: "Network".to_string(),
            project: crate::connected_computers::this_computer_name(),
            saw,
            did,
            rule: "offline".to_string(),
            why: String::new(),
            outcome: Outcome::Waited,
        },
    );
}

/// One thing to do.
struct Plan {
    key: SessionKey,
    title: String,
    project: String,
    rule: &'static str,
    saw: String,
    act: Act,
    /// The quiet stretch it acts on, for a stuck session.
    quiet_since: Option<i64>,
    /// Why it did it, in the user's words, for the chat's "Autopilot did" rows.
    why: String,
    /// When it decided (ms). Its log line carries this time, not the time the answer went out, so
    /// the chat's "Autopilot did" card sits before what the agent did with the answer.
    decided_ms: i64,
    /// The waiting card it decides about (its fingerprint), so "Leave it" pressed after the
    /// decision still stops it (`execute`).
    card: Option<String>,
}

enum Act {
    Send {
        text: String,
        interrupt: bool,
    },
    /// Keys typed straight into the terminal (Escape on a CLI's own prompt).
    Keys {
        text: String,
        did: String,
    },
    /// Answer its prompt (`/api/answerSessionChatPrompt` params without the session's ids).
    Answer {
        params: Value,
        did: String,
    },
    /// Decline its prompt, then tell the agent to carry on without it. `did` is logged instead of
    /// "left for you" when nothing is left for the user (a read-only thread's step).
    Decline {
        params: Value,
        message: String,
        note: String,
        did: Option<String>,
        /// The step, when it waits in the user's Inbox from now on.
        held: Option<super::autopilot_answers::HeldStep>,
    },
    /// Leave its prompt for the user with a note.
    Leave {
        note: String,
    },
    /// Answer its open Ghostex forms and/or Live pages with their recommended choices.
    Forms {
        forms: bool,
        live_pages: bool,
        more_after_ms: Option<i64>,
    },
    /// Hand it to the supervisor.
    Judge {
        why: String,
        detail: String,
    },
    /// Ask the supervisor to check a removal Claude flagged as dangerous; only its answer
    /// approves the card.
    Check {
        why: String,
        detail: String,
        check: super::autopilot_judge::FlaggedCheck,
    },
    Reload,
    Switch,
    Park,
}

#[derive(Default, Clone, Copy)]
struct Watching {
    last_sweep_ms: i64,
    next_sweep_ms: i64,
    covered: usize,
}

fn watching() -> &'static std::sync::Mutex<Watching> {
    static WATCHING: OnceLock<std::sync::Mutex<Watching>> = OnceLock::new();
    WATCHING.get_or_init(Default::default)
}

/// When the watcher last swept and will sweep next, and how many sessions it covers, for
/// Settings > Autopilot.
pub(crate) fn autopilot_runtime_watching() -> Value {
    let watching = *watching()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    json!({
        "lastSweepAt": (watching.last_sweep_ms > 0)
            .then(|| coordinators::iso_from_ms(watching.last_sweep_ms))
            .flatten(),
        "nextSweepAt": (watching.next_sweep_ms > 0)
            .then(|| coordinators::iso_from_ms(watching.next_sweep_ms))
            .flatten(),
        "covered": watching.covered,
    })
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn start_autopilot_runtime(state: Arc<AppState>) {
    let _ = autopilot::read_config(&state.paths);
    super::autopilot_judge::restore_title_at_start(&state);
    super::autopilot_judge::quiet_own_chat_at_start(&state);
    let memory = Arc::new(Mutex::new(Memory::default()));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
                _ = autopilot::signalled() => {}
            }
            let (ticking, ticking_memory) = (state.clone(), memory.clone());
            let plans = tokio::task::spawn_blocking(move || tick(&ticking, &ticking_memory))
                .await
                .unwrap_or_default();
            for plan in plans {
                tokio::spawn(execute(state.clone(), memory.clone(), plan));
            }
            tokio::spawn(super::autopilot_judge::maybe_wake(state.clone()));
            tokio::spawn(super::autopilot_judge::maybe_compact(state.clone()));
        }
    });
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// BLOCKING (SQLite, transcript tails of the sessions it looks at).
fn tick(state: &AppState, memory: &Mutex<Memory>) -> Vec<Plan> {
    let config = autopilot::read_config(&state.paths);
    let Ok(mut memory) = memory.lock() else {
        return Vec::new();
    };
    let signalled = autopilot::take_signalled();
    if !config.enabled {
        memory.pilots.clear();
        publish_nudges_due(&memory);
        *watching().lock().unwrap_or_else(|e| e.into_inner()) = Watching::default();
        return Vec::new();
    }
    let now = now_ms();
    // Before the returns below: a chat the user took back, or out of Autopilot, may sleep again now,
    // also while this computer is offline.
    drop_ended_nudges(&mut memory);
    let gate = network_gate(&mut memory, crate::network_status::offline_since());
    log_network(state, &gate, now);
    if matches!(gate, NetworkGate::Hold { .. }) {
        return Vec::new();
    }
    let sweep_every = coordinators::test_scaled(config.sweep_seconds as i64 * 1000);
    let sweep = now - memory.last_sweep_ms >= sweep_every;
    // Between sweeps only sessions whose turn just ended are looked at, and only once they settled:
    // the signal comes back with the next tick after the settle.
    if !sweep && signalled.is_empty() {
        return Vec::new();
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(sessions) = repository.list_sessions_excluding_stopped(None) else {
        return Vec::new();
    };
    let now_iso = crate::presentation::now_iso();
    let gave_up = crate::session_self_heal::gave_up_sessions();
    let supervisor = super::autopilot_judge::supervisor_key(&state.paths);
    let Ok((plans, covered)) = repository.with_project_metadata(|all_projects| {
            let projects: HashMap<&str, &Value> = all_projects
                .iter()
                .filter_map(|project| {
                    autopilot::remember_project(project);
                    Some((project["projectId"].as_str()?, project))
                })
                .collect();
            let mut plans = Vec::new();
            let mut covered = HashSet::new();
            for session in &sessions {
                let key = (
                    text_field(session, "projectId"),
                    text_field(session, "sessionId"),
                );
                let Some(&project) = projects.get(key.0.as_str()) else {
                    continue;
                };
        // The supervisor gets only the update-prompt rule: a Codex supervisor reloaded or started
        // anew shows it, and nothing else would get it past it.
        if supervisor.as_ref() == Some(&key) {
            let pilot = memory.pilots.entry(key.clone()).or_default();
            covered.insert(key.clone());
            let running = effective_lifecycle_state(session) == "running";
            if let Some(waits) = (sweep && running)
                .then(|| super::autopilot_answers::waits_on_own_card(state, session, &key))
                .flatten()
            {
                super::autopilot_judge::note_own_card(&key, waits, now);
            }
            if sweep && !pilot.busy && running && shows_update_prompt(session)
            {
                pilot.busy = true;
                plans.push(Plan {
                    key: key.clone(),
                    title: text_field(session, "title"),
                    project: text_field(project, "name"),
                    rule: "update-prompt",
                    saw: "Codex showed its \"Update available\" prompt, which holds it before it takes input.".to_string(),
                    act: Act::Keys {
                        text: "\u{1b}".to_string(),
                        did: "Picked Skip; the update waits for you.".to_string(),
                    },
                    quiet_since: None,
                    why: String::new(),
                    decided_ms: now,
                    card: None,
                });
            }
            continue;
        }
        if !candidate(session, &config, project, &key, supervisor.as_ref(), now) {
            continue;
        }
        covered.insert(key.clone());
        if !sweep && !signalled.contains(&key) {
            continue;
        }
        let pilot = memory.pilots.entry(key.clone()).or_default();
        if pilot.busy {
            // A card stored while Autopilot still answers the one before (the agent asks again
            // right after a decline): look again once that answer is done, not at the next sweep.
            if signalled.contains(&key) {
                requeue_after(key.clone(), 2_000);
            }
            continue;
        }
        if autopilot::user_has_it(&key.0, &key.1, now) {
            continue;
        }
        // Its agent's API stopped answering although the computer is online: nothing sent to it
        // could get through.
        if crate::network_status::session_offline(session) {
            continue;
        }
        let plan = decide(
            state,
            session,
            &key,
            pilot,
            gave_up.get(&key).copied(),
            &config,
            project.get("path").and_then(Value::as_str),
            now,
            &now_iso,
        );
        let Some(mut plan) = plan else {
            continue;
        };
        plan.title = text_field(session, "title");
        plan.project = text_field(project, "name");
        if let Some(kind) = plan_kind(&plan.act) {
            if pilot.count(kind, now) >= kind.cap() {
                let again = pilot.capped == Some(kind);
                let last_done = pilot
                    .acted
                    .iter()
                    .filter(|(done, _)| *done == kind)
                    .map(|(_, at)| *at)
                    .max();
                if !again || pilot.capped_at < last_done {
                    pilot.capped_at = Some(now);
                }
                if again {
                    continue;
                }
                pilot.capped = Some(kind);
                plan.saw = format!(
                    "{} Autopilot already did this {} times in the last hour.",
                    plan.saw,
                    kind.cap()
                );
                plan.act = Act::Park;
            }
        }
        pilot.busy = true;
        plans.push(plan);
    }
    memory.pilots.retain(|key, _| covered.contains(key));
    if sweep {
        memory.last_sweep_ms = now;
    }
    // The supervisor check-up, on a sweep once its period has passed.
    let checkup_ms = coordinators::test_scaled(config.checkup_minutes as i64 * 60_000);
    if sweep && config.checkup_minutes > 0 && now - memory.last_checkup_ms >= checkup_ms {
        memory.last_checkup_ms = now;
        checkup(
            state,
            &mut memory,
            &sessions,
            &projects,
            supervisor.as_ref(),
            checkup_ms,
            now,
            &now_iso,
        );
    }
    (plans, covered)
    }) else {
        return Vec::new();
    };
    publish_nudges_due(&memory);
    // A session whose turn ended too recently to judge is looked at again after its settle.
    for (key, pilot) in memory.pilots.iter_mut() {
        if std::mem::take(&mut pilot.recheck) {
            requeue_after_settle(key.clone());
        }
    }
    *watching().lock().unwrap_or_else(|e| e.into_inner()) = Watching {
        last_sweep_ms: memory.last_sweep_ms,
        next_sweep_ms: memory.last_sweep_ms + sweep_every,
        covered: covered.len(),
    };
    plans
}

/// Lets go of the sessions Autopilot no longer looks after, whatever it last saw in them.
fn drop_ended_nudges(memory: &mut Memory) {
    let mut dropped = false;
    for (key, pilot) in memory.pilots.iter_mut() {
        if pilot.nudge_due && !autopilot::looks_after(&key.0, &key.1) {
            pilot.nudge_due = false;
            dropped = true;
        }
    }
    if dropped {
        publish_nudges_due(memory);
    }
}

/// Tells the automatic sleeps which sessions Autopilot is about to carry on.
fn publish_nudges_due(memory: &Memory) {
    autopilot::set_nudges_due(
        memory
            .pilots
            .iter()
            .filter(|(_, pilot)| pilot.nudge_due)
            .map(|(key, _)| key.clone())
            .collect(),
    );
}

/// BLOCKING. The supervisor check-up: hands the covered sessions that look stuck in ways the rules
/// don't settle to the supervisor, each at most twice an hour; none found wakes nothing.
#[allow(clippy::too_many_arguments)]
fn checkup(
    state: &AppState,
    memory: &mut Memory,
    sessions: &[Value],
    projects: &HashMap<&str, &Value>,
    supervisor: Option<&SessionKey>,
    period_ms: i64,
    now: i64,
    now_iso: &str,
) {
    let history = super::autopilot_checkup::recent_history(state, now);
    let waiting = super::autopilot_judge::waiting_sessions();
    let handed = super::autopilot_judge::handed_sessions(now);
    for session in sessions {
        let key = (
            text_field(session, "projectId"),
            text_field(session, "sessionId"),
        );
        if supervisor == Some(&key) || autopilot::user_has_it(&key.0, &key.1, now) {
            continue;
        }
        let Some(pilot) = memory.pilots.get_mut(&key) else {
            continue;
        };
        if pilot.busy
            || waiting.contains(&key)
            || pilot.count(Kind::Checkup, now) >= Kind::Checkup.cap()
            || crate::accounts::reset_used::waits_at_usage_limit(state, session)
        {
            continue;
        }
        let mut seen = history.get(&key).copied().unwrap_or_default();
        // A wake that ended without a decision on it was a look too.
        seen.judged_at = seen.judged_at.max(handed.get(&key).copied());
        let capped = pilot
            .capped
            .zip(pilot.capped_at)
            .map(|(kind, at)| (kind.words(), at, pilot.count(kind, now) >= kind.cap()));
        let found = super::autopilot_checkup::look(
            super::autopilot_checkup::Look {
                session,
                gate: &mut pilot.gate,
                idle_path: &mut pilot.idle_path,
                parked_at: pilot.quiet_parked_at,
                capped,
                carried_on_at: pilot.carried_on_at,
                carry_on_failed: pilot.carry_on_failed,
                job_ran_at: pilot.job_ran_at,
            },
            seen,
            period_ms,
            now,
            now_iso,
        );
        let Some((why, detail)) = found else {
            continue;
        };
        // Finished work and a question handed over that still waits need no second look.
        let waiting = crate::session_needs_you::open_tags(session);
        if work_is_closed(state, &key)
            || autopilot::asked_about(&state.paths, &key.0, &key.1)
                .iter()
                .any(|asked| waiting.contains(&asked.tag))
        {
            continue;
        }
        pilot.acted.push((Kind::Checkup, now));
        super::autopilot_judge::queue_judgment(super::autopilot_judge::JudgmentItem {
            title: text_field(session, "title"),
            project: projects
                .get(key.0.as_str())
                .map(|project| text_field(project, "name"))
                .unwrap_or_default(),
            key,
            why,
            detail,
        });
    }
}

/// Signals a session again once its turn's settle has passed, so a turn end is acted on within
/// a minute instead of at the next sweep.
fn requeue_after_settle(key: SessionKey) {
    requeue_after(key, coordinators::test_scaled(SETTLE_MS) + 2_000);
}

/// Signals a session again after `after_ms`. A wake already due as soon or sooner covers it; a
/// sooner one (the 2 second retry while Autopilot is busy) is not held back by a later one (a
/// question's wait), which still fires when it is due.
fn requeue_after(key: SessionKey, after_ms: i64) {
    static WAITING: OnceLock<std::sync::Mutex<HashMap<SessionKey, i64>>> = OnceLock::new();
    let waiting = WAITING.get_or_init(Default::default);
    let after_ms = after_ms.max(0);
    let due = now_ms() + after_ms;
    {
        let mut waiting = waiting.lock().unwrap_or_else(|e| e.into_inner());
        if waiting.get(&key).is_some_and(|pending| *pending <= due) {
            return;
        }
        waiting.insert(key.clone(), due);
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(after_ms as u64)).await;
        {
            let mut waiting = waiting.lock().unwrap_or_else(|e| e.into_inner());
            if waiting.get(&key) == Some(&due) {
                waiting.remove(&key);
            }
        }
        autopilot::signal_turn_ended(&key.0, &key.1);
    });
}

/// Whether the session's screen shows Codex's update prompt ("Update available", with "Skip until
/// next version"), whose footer says Escape skips it. Read only for Codex sessions.
///
/// CDXC:Autopilot 2026-11-07 WHY:
/// The brief's real stops include Codex's update prompt, which a bot had to get past by hand; a reloaded Codex shows it again on start (seen live on the test server), so the carry-on Autopilot sent sat behind it.
fn shows_update_prompt(session: &Value) -> bool {
    if crate::acp::session_is_acp(session) {
        return false;
    }
    if crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
        != Some("codex")
    {
        return false;
    }
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return false;
    };
    crate::zmx::read_zmx_session_grid_capture(&zmx_name).is_ok_and(|capture| {
        capture.text.contains("Update available")
            && capture.text.contains("Skip until next version")
    })
}

/// Whether a quiet `working` session can hold a hung command: a turn is running
/// (`runs_a_turn`) and its transcript does not say the turn already ended. No transcript lifecycle
/// (an agent that writes none, or no transcript yet) leaves the stall clock to decide.
///
/// CDXC:Autopilot 2026-12-16 WHY:
/// GitHub #1718: a Claude coordinator sitting idle at its prompt, waiting on its threads or the user's answers, was interrupted and told "carry on" every 8-12 minutes as "a command looks hung", which woke it and grew its context. `working` alone also reads background work left after the turn, an idle compaction or a stale status as work, and the quiet clock it read may come from the coordinator's idle-wait watch; only a turn still open in the transcript can hold a hung command.
fn runs_a_command(
    runs_a_turn: bool,
    turn: Option<crate::session_chat::SessionChatTurnLifecycleState>,
) -> bool {
    use crate::session_chat::SessionChatTurnLifecycleState as Turn;
    runs_a_turn && !matches!(turn, Some(Turn::Completed | Turn::Interrupted))
}

/// "1 minute", "9 minutes".
fn minutes_text(minutes: i64) -> String {
    match minutes.max(1) {
        1 => "1 minute".to_string(),
        minutes => format!("{minutes} minutes"),
    }
}

/// The words of a failed call's answer: its `message` when it is gxserver's JSON error.
/// What the log says when an answer arrived after its card had gone (`Outcome::Stale`).
const STALE_DID: &str = "Skipped: the card was already answered, closed or replaced when Autopilot's answer arrived, so nothing was sent.";

/// Whether the answer path refused an answer because the card it names is no longer the one
/// waiting (answered by a rule or the user, closed, or replaced by a newer one): it sent nothing,
/// so this is no failure (log.rs `Outcome::Stale`).
fn card_gone(error: &str) -> bool {
    let text = error_text(error);
    text == crate::session_chat_send::prompt_changed().message
        || ghostex_gx_protocol::over_approval::is_over(&text)
        || [
            "changed before your answer",
            "changed before the answer could be sent",
            "is no longer on screen",
            "has no pending question prompt",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
}

fn error_text(error: &str) -> String {
    serde_json::from_str::<Value>(error)
        .ok()
        .and_then(|value| value["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| error.to_string())
        .chars()
        .take(240)
        .collect()
}

fn plan_kind(act: &Act) -> Option<Kind> {
    match act {
        Act::Send {
            interrupt: false, ..
        } => Some(Kind::CarryOn),
        Act::Send {
            interrupt: true, ..
        } => Some(Kind::Interrupt),
        Act::Reload => Some(Kind::Reload),
        Act::Keys { .. } => Some(Kind::CarryOn),
        Act::Answer { .. } | Act::Forms { .. } => Some(Kind::Answer),
        Act::Decline { .. } | Act::Leave { .. } | Act::Judge { .. } | Act::Check { .. } => None,
        Act::Switch => Some(Kind::Switch),
        Act::Park => None,
    }
}

/// An agent session of this computer that Autopilot covers and can act on: running, or asleep
/// after recent work; never a draft, a box session, or a session on another computer.
fn candidate(
    session: &Value,
    config: &AutopilotConfig,
    project: &Value,
    key: &SessionKey,
    supervisor: Option<&SessionKey>,
    now: i64,
) -> bool {
    if session.get("kind").and_then(Value::as_str) != Some("agent")
        || crate::agents::session_is_draft(session)
        || crate::agentbox::is_agentbox_session(session)
        // A bot's conversation (Hermes) is a chat, not a task: its greeting's "I'll follow
        // up in a moment." is no turn cut off mid-task (CDXC:Bots 2026-11-08, bot_projects.rs).
        || crate::bot_projects::is_bot_project(project)
    {
        return false;
    }
    let lifecycle = effective_lifecycle_state(session);
    let recent = || {
        session
            .get("lastActiveAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| now - at.timestamp_millis() < SLEEPING_RECENT_MS)
    };
    if lifecycle != "running" && !(lifecycle == "sleeping" && recent()) {
        return false;
    }
    // The supervisor is Autopilot's own: its wakes, not the rules, keep it going. One that was
    // replaced stays as it is: told to carry on, it would work on beside the one in charge.
    if supervisor == Some(key)
        || autopilot::is_supervisor_session_in_project(
            autopilot::is_supervisor_project_id(&key.0),
            session,
        )
    {
        return false;
    }
    config.covers(
        &key.0,
        autopilot::main_project_of(project).as_deref(),
        &key.1,
    )
}

/// BLOCKING. What one session needs, if anything.
fn decide(
    state: &AppState,
    session: &Value,
    key: &SessionKey,
    pilot: &mut Pilot,
    gave_up_at: Option<i64>,
    config: &AutopilotConfig,
    project_path: Option<&str>,
    now: i64,
    now_iso: &str,
) -> Option<Plan> {
    pilot.nudge_due = false;
    let plan = |rule: &'static str, saw: String, act: Act| {
        Some(Plan {
            key: key.clone(),
            title: String::new(),
            project: String::new(),
            rule,
            saw,
            act,
            quiet_since: None,
            why: String::new(),
            decided_ms: now,
            card: None,
        })
    };
    // A question, a form or an approval waits on the user: what the user's choices allow, else
    // nothing (it is theirs).
    if let Some(prompt) = super::autopilot_answers::decide_prompt(
        state,
        session,
        key,
        &mut pilot.prompts,
        config,
        project_path,
        now,
    ) {
        use super::autopilot_answers::PromptAct;
        use crate::autopilot::card::{self, Line};
        let fingerprint = super::autopilot_answers::current_fingerprint(&pilot.prompts);
        let mut changed = card::seen(&key.0, &key.1, fingerprint.as_deref());
        let line = match &prompt.act {
            PromptAct::Wait | PromptAct::Forms { .. } => None,
            PromptAct::Hold { after_ms } => Some(Line::AnswersAt(now + after_ms)),
            PromptAct::Answer { .. } | PromptAct::Decline { .. } => Some(Line::Looking),
            PromptAct::Leave { note } => Some(Line::WontRun(card::wont_run_reason(note))),
            PromptAct::HoldStep { after_ms, note, .. } => {
                Some(Line::Held(card::wont_run_reason(note), now + after_ms))
            }
            PromptAct::Judge { .. } | PromptAct::Check { .. } => Some(Line::Supervisor),
        };
        if let (Some(line), Some(fingerprint)) = (line, fingerprint.as_deref()) {
            changed |= card::set_line(&key.0, &key.1, fingerprint, line);
        }
        if changed {
            crate::server::republish_session_chat(state, &key.0, &key.1);
            crate::coordinators::republish_relaying_coordinators(state, &key.0, &key.1);
        }
        let alert = match (&prompt.act, fingerprint.as_deref()) {
            (PromptAct::HoldStep { step, .. }, Some(card)) => Some((card, step)),
            _ => None,
        };
        // Its own agent sends it again: the card is the one line about it from now on.
        if let Some((card, step)) = alert.filter(|(card, _)| !pilot.alert.is_about(card)) {
            autopilot::held::asked_again(state, key, step);
            pilot.alert.ended(state);
            pilot.alert.card_waits(state, key, card, step);
        } else if alert.is_none() && !matches!(prompt.act, PromptAct::Decline { .. }) {
            pilot.alert.ended(state);
        }
        let why = pilot.prompts.why.take().unwrap_or_default();
        let act = match prompt.act {
            PromptAct::HoldStep { after_ms, .. } => {
                requeue_after(key.clone(), after_ms + 1_000);
                return None;
            }
            PromptAct::Wait => return None,
            PromptAct::Hold { after_ms } => {
                requeue_after(key.clone(), after_ms + 1_000);
                return None;
            }
            PromptAct::Answer { params, did } => Act::Answer { params, did },
            PromptAct::Decline {
                params,
                message,
                note,
                did,
                held,
            } => Act::Decline {
                params,
                message,
                note,
                did,
                held,
            },
            PromptAct::Leave { note } => Act::Leave { note },
            PromptAct::Forms {
                forms,
                live_pages,
                more_after_ms,
            } => Act::Forms {
                forms,
                live_pages,
                more_after_ms,
            },
            PromptAct::Judge { why, detail } => Act::Judge { why, detail },
            PromptAct::Check { why, detail, check } => Act::Check { why, detail, check },
        };
        let mut decided = plan(prompt.rule, prompt.saw, act);
        if let Some(decided) = decided.as_mut() {
            decided.why = why;
            decided.card = fingerprint.clone();
        }
        pilot.deciding = fingerprint;
        return decided;
    }
    // Nothing waits on the user: no line to show.
    pilot.alert.ended(state);
    if crate::autopilot::card::seen(&key.0, &key.1, None) {
        crate::server::republish_session_chat(state, &key.0, &key.1);
        crate::coordinators::republish_relaying_coordinators(state, &key.0, &key.1);
    }
    let lifecycle = effective_lifecycle_state(session);
    // The terminal ended under the agent and Ghostex's own restarts gave up.
    if let Some(gave_up_at) = gave_up_at {
        if pilot.gave_up_seen == Some(gave_up_at) {
            return None;
        }
        pilot.gave_up_seen = Some(gave_up_at);
        return plan(
            "ended",
            "Its agent stopped and Ghostex's restarts didn't keep it running.".to_string(),
            Act::Reload,
        );
    }
    let running = lifecycle == "running";
    // CDXC:Autopilot 2026-11-22 FIX (Q4470/Q4471, Q4460/Q4461):
    // When a session is waiting at a usage or quota limit (on screen, persisted in accountRecovery
    // or quota_wait, or blocked while its provider's auto-switchable pool is empty), park
    // immediately instead of falling through into update-prompt, frozen, hung, or carry-on rules.
    // Persisted recovery/quota state keeps it parked across gxserver restarts too.
    let at_limit = crate::accounts::reset_used::waits_at_usage_limit(state, session);
    if !at_limit {
        pilot.limit_parked = false;
    } else {
        let persisted_wait = crate::accounts::quota_wait::is_quota_paused(session)
            || session
                .pointer("/runtimeSettings/accountRecovery")
                .is_some_and(|recovery| {
                    recovery["trigger"]
                        == crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT
                        && matches!(
                            recovery["status"].as_str(),
                            Some("waiting" | "paused" | "needsAttention")
                        )
                });
        if pilot.limit_parked || persisted_wait || !running {
            pilot.limit_parked = true;
            return None;
        }
        let mut switch = plan(
            "limit",
            "It reached its account's usage limit.".to_string(),
            Act::Switch,
        );
        if let Some(switch) = switch.as_mut() {
            switch.why =
                "Its account reached its usage limit, and another signed-in account had room."
                    .to_string();
        }
        return switch;
    }
    // If this session's bound account is at 100% and zero eligible auto-switchable accounts have
    // room for its provider, park quietly until an account resets rather than sending blind
    // carry-on or interrupt prompts into a 100% wall.
    if crate::accounts::reset_used::session_pool_exhausted(state, session) {
        return None;
    }
    // A CLI's own update prompt holds the agent before it can take anything: pick Skip.
    if running && shows_update_prompt(session) {
        return plan(
            "update-prompt",
            "Codex showed its \"Update available\" prompt, which holds it before it takes input."
                .to_string(),
            Act::Keys {
                text: "\u{1b}".to_string(),
                did: "Picked Skip; the update waits for you.".to_string(),
            },
        );
    }
    let round = coordinators::quiet_round_ms();
    // A stuck stretch Autopilot already acted on: a round later, whatever the hooks say now (an
    // interrupt the agent never took leaves it looking idle), it is judged by whether the agent
    // wrote anything since. Nothing: reload it; nothing after the reload either: leave it.
    if let Some((since, kind, at)) = pilot.quiet {
        if now - at < round {
            return None;
        }
        let wrote_since = pilot
            .gate
            .tail(session, TURN_TAIL_MESSAGES)
            .is_some_and(|tail| {
                tail.messages.iter().any(|message| {
                    message.role == crate::session_chat::SessionChatRole::Assistant
                        && message.timestamp.is_some_and(|written| written > at)
                })
            });
        pilot.quiet = None;
        if !wrote_since {
            let minutes = minutes_text(coordinators::quiet_minutes(since, now));
            return match kind {
                Kind::Interrupt => plan(
                    "frozen",
                    format!("Nothing from it for {minutes}, even after Autopilot interrupted it."),
                    Act::Reload,
                )
                .map(|mut frozen| {
                    frozen.quiet_since = Some(since);
                    frozen
                }),
                _ => {
                    pilot.quiet_parked = Some(since);
                    pilot.quiet_parked_at = Some(now);
                    plan(
                        "frozen",
                        format!(
                            "Nothing from it for {minutes}, even after an interrupt and a reload."
                        ),
                        Act::Park,
                    )
                }
            };
        }
    }
    let working = running && presentation_activity(session, now_iso) == "working";
    if working {
        if !runs_a_command(
            super::session_stall_runtime::runs_a_turn(session, now_iso),
            pilot
                .gate
                .tail(session, TURN_TAIL_MESSAGES)
                .and_then(|tail| tail.lifecycle.as_ref())
                .map(|lifecycle| lifecycle.state),
        ) {
            return None;
        }
        let quiet = coordinators::session_quiet(&key.0, &key.1)?;
        if !quiet.stuck || pilot.quiet_parked == Some(quiet.quiet_since) {
            return None;
        }
        let minutes = minutes_text(coordinators::quiet_minutes(quiet.quiet_since, now));
        return plan(
            "hung",
            format!("No output for {minutes}: a command looks hung."),
            Act::Send {
                text: format!(
                    "Ghostex: [Autopilot] you showed no output for {minutes}, so I stopped what looked like a hung command. Don't run it the same way again (no watch modes, nothing that waits for input or never exits); carry on with your task."
                ),
                interrupt: true,
            },
        )
        .map(|mut hung| {
            hung.quiet_since = Some(quiet.quiet_since);
            hung
        });
    }
    // Out of work: does anything wait for it?
    let tail = pilot.gate.tail(session, TURN_TAIL_MESSAGES)?.clone();
    let turn_open = tail.lifecycle.as_ref().is_some_and(|lifecycle| {
        lifecycle.state == crate::session_chat::SessionChatTurnLifecycleState::Working
    });
    let last = tail.messages.iter().rev().find(|message| {
        message.role == crate::session_chat::SessionChatRole::Assistant && !message.queued
    });
    let ended_at = tail
        .lifecycle
        .as_ref()
        .and_then(|lifecycle| lifecycle.timestamp)
        .or_else(|| last.and_then(|message| message.timestamp))?;
    if pilot.carried_on == Some(ended_at) {
        return None;
    }
    if now - ended_at < coordinators::test_scaled(SETTLE_MS) {
        pilot.recheck = true;
        return None;
    }
    let last_words = last.map(|message| {
        message
            .blocks
            .iter()
            .filter_map(|block| match block {
                crate::session_chat::SessionChatBlock::Text { text } => Some(text.trim()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    });
    // A sleeping session is carried on only when its turn was cut off.
    let reason = coordinators::session_idle_reason(
        session,
        last_words.as_deref(),
        turn_open,
        &mut pilot.idle_path,
    )?;
    if !running && reason != IdleWaitReason::TurnCutOff {
        return None;
    }
    // CDXC:Autopilot 2026-12-29 WHY:
    // A running job must leave this idle stretch open. It used to be marked as carried on although nothing was sent, so the check-up woke the supervisor for a session that waited as it should (92 of 94 such wakes on one computer had no message behind them), and the reminder never came when the job later died.
    if reason == IdleWaitReason::JobRunning {
        pilot.job_ran_at = Some(now);
        return None;
    }
    // Its agent takes a finished job's result by itself: the waits below count from the job's end.
    let waits_since = ended_at.max(pilot.job_ran_at.unwrap_or(ended_at));
    if matches!(reason, IdleWaitReason::Queued(_))
        && now - waits_since < coordinators::test_scaled(SETTLE_MS)
    {
        pilot.recheck = true;
        return None;
    }
    let about_a_job = matches!(
        reason,
        IdleWaitReason::SaidWaiting | IdleWaitReason::Queued(_)
    );
    if (reason == IdleWaitReason::SaidWaiting && answered_job_reminder(&tail.messages))
        || (about_a_job && work_is_closed(state, key))
    {
        return None;
    }
    // "I wait on a background job" with no running job in sight: the job may be one Ghostex can't
    // see (started detached), so it gets the coordinator's idle round before it counts as done.
    // Queued results prove it ended and go at once.
    if reason == IdleWaitReason::SaidWaiting && now - waits_since < coordinators::idle_round_ms() {
        pilot.nudge_due = true;
        return None;
    }
    // A turn still open in the transcript is cut off only once nothing was written for a whole
    // quiet round: an agent whose hooks are late or missing (hookless agents, a server it can't
    // reach) looks idle while it still works.
    if reason == IdleWaitReason::TurnCutOff {
        let newest = tail
            .messages
            .iter()
            .filter_map(|message| message.timestamp)
            .max()
            .unwrap_or(ended_at)
            .max(ended_at);
        if now - newest < round {
            return None;
        }
    }
    pilot.carried_on = Some(ended_at);
    let (rule, saw, text) = match reason {
        IdleWaitReason::Queued(count) => (
            "parked-job-finished",
            format!("It stopped with {count} finished background job result{} waiting.", if count == 1 { "" } else { "s" }),
            "Ghostex: [Autopilot] your background job finished: read its result and carry on with your task.",
        ),
        IdleWaitReason::SaidWaiting => (
            "parked-job-finished",
            "It stopped saying it waits on a background job that is no longer running.".to_string(),
            JOB_REMINDER,
        ),
        IdleWaitReason::SaidCarryingOn => (
            "stopped-mid-task",
            "It stopped mid-task, right after saying what it does next.".to_string(),
            "Ghostex: [Autopilot] your last turn stopped before your task was done: carry on where you left off, or say you're finished.",
        ),
        IdleWaitReason::TurnCutOff => (
            "cut-off",
            "Its turn was cut off before it ended (asleep, restarted or stopped mid-turn).".to_string(),
            "Ghostex: [Autopilot] your last turn was cut off before it ended: carry on where you left off, or say you're finished.",
        ),
        IdleWaitReason::JobRunning => return None,
    };
    plan(
        rule,
        saw,
        Act::Send {
            text: text.to_string(),
            interrupt: false,
        },
    )
}

/// What Autopilot tells a session that says it waits on a background job which no longer runs.
const JOB_REMINDER: &str = "Ghostex: [Autopilot] your background job looks finished: read its result and carry on with your task.";

/// The newest turn is the answer to `JOB_REMINDER`, given in words alone: the session looked at
/// its jobs and had nothing to do.
///
/// CDXC:Autopilot 2026-12-24 DECISION:
/// User (Q2658), asked whether Autopilot may stay quiet while a job still runs, once the chat said its job finished, and once the chat's work is closed: "fix this please from the root cause" (G6w60 got the reminder three times for jobs that had ended long before, on a thread whose work item was closed; each answer was a new turn end, so the once-per-turn-end rule never held). An answer that ran something and still waits is reminded again after its round, so a job that is really stuck is still noticed.
fn answered_job_reminder(messages: &[crate::session_chat::SessionChatMessage]) -> bool {
    use crate::session_chat::{SessionChatBlock, SessionChatRole};
    for message in messages.iter().rev().filter(|message| !message.queued) {
        for block in message.blocks.iter().rev() {
            match block {
                SessionChatBlock::ToolCall { .. } | SessionChatBlock::ToolResult { .. } => {
                    return false
                }
                SessionChatBlock::Text { text } if message.role == SessionChatRole::User => {
                    return text.contains(JOB_REMINDER)
                }
                _ => {}
            }
        }
    }
    false
}

/// A coordinator's thread with no work left.
fn work_is_closed(state: &AppState, key: &SessionKey) -> bool {
    open_gxserver_database(&state.paths)
        .is_ok_and(|db| coordinators::thread_work_is_closed(&db, &key.0, &key.1))
}

/// Runs one plan, logs it, and frees the session for the next look.
async fn execute(state: Arc<AppState>, memory: Arc<Mutex<Memory>>, plan: Plan) {
    let key = plan.key.clone();
    let now = now_ms();
    let kind = plan_kind(&plan.act);
    // "Leave it" pressed between the decision and now: the card is the user's, so nothing is
    // answered, declined or handed to the supervisor, and nothing is logged.
    if plan
        .card
        .as_deref()
        .is_some_and(|card| crate::autopilot::card::taken_back(&key.0, &key.1, card))
    {
        mark_prompt_done(&memory, &key);
        finish(&memory, &key, None, now, |_| {});
        return;
    }
    let result: std::result::Result<String, String> = match &plan.act {
        Act::Send { text, interrupt } => send(&state, &key, text, *interrupt).await.map(|()| {
            if *interrupt {
                "Interrupted it and sent \"carry on\".".to_string()
            } else {
                "Sent \"carry on\".".to_string()
            }
        }),
        Act::Reload => reload(&state, &key).await,
        Act::Keys { text, did } => type_keys(&state, &key, text).await.map(|()| did.clone()),
        Act::Switch => {
            let switching = state.clone();
            let (project_id, session_id) = key.clone();
            match tokio::task::spawn_blocking(move || {
                crate::accounts::autopilot::switch_at_limit(&switching, &project_id, &session_id)
            })
            .await
            {
                Ok(Ok(crate::accounts::autopilot::AutopilotSwitch::Moved(account))) => Ok(format!(
                    "Moved it to {account} and sent \".\" so it carries on."
                )),
                Ok(Ok(crate::accounts::autopilot::AutopilotSwitch::PolicySwitches)) => {
                    // Its own account policy switches or schedules its reset carry-on; wake
                    // recovery so a session covered by Autopilot schedules immediately.
                    state.accounts.recovery.wake(&key.0, &key.1);
                    finish(&memory, &key, None, now, |pilot| pilot.limit_parked = true);
                    return;
                }
                Ok(Ok(crate::accounts::autopilot::AutopilotSwitch::NoRoom)) => {
                    // "Use a limit reset when an account hits its limit": this is the moment a
                    // reset is worth spending (accounts/autopilot_reset.rs `check_session`).
                    let (checking, (project_id, session_id)) = (state.clone(), key.clone());
                    let used = tokio::task::spawn_blocking(move || {
                        crate::accounts::autopilot_reset::check_session(
                            &checking,
                            &project_id,
                            &session_id,
                        )
                    })
                    .await
                    .unwrap_or(false);
                    if used {
                        log(&state, &plan, "Used one of its account's limit resets: no other account had room. It carries on by itself.", Outcome::Done);
                        finish(&memory, &key, None, now, |pilot| pilot.limit_parked = true);
                        return;
                    }
                    state.accounts.recovery.wake(&key.0, &key.1);
                    log(&state, &plan, "Left it for you: no other account is signed in with room. It continues when its limit resets.", Outcome::Parked);
                    finish(&memory, &key, None, now, |pilot| pilot.limit_parked = true);
                    return;
                }
                Ok(Ok(crate::accounts::autopilot::AutopilotSwitch::NotSwitchable)) => {
                    state.accounts.recovery.wake(&key.0, &key.1);
                    log(&state, &plan, "Left it for you: it runs on its own login, so it waits for its limit to reset.", Outcome::Parked);
                    finish(&memory, &key, None, now, |pilot| pilot.limit_parked = true);
                    return;
                }
                Ok(Err(error)) => Err(error.message),
                Err(error) => Err(error.to_string()),
            }
        }
        Act::Park => {
            log(&state, &plan, "Left it for you.", Outcome::Parked);
            // CDXC:Notifications 2026-11-08: its red dot is the user's now, so it alerts
            // (server/src/server/session_stall_runtime.rs).
            let (alerting, (project_id, session_id)) = (state.clone(), key.clone());
            let _ = tokio::task::spawn_blocking(move || {
                super::session_stall_runtime::announce_left_for_user(
                    &alerting,
                    &project_id,
                    &session_id,
                );
            })
            .await;
            // What no rule could move gets a look from the supervisor: it may know what to tell it.
            if !work_is_closed(&state, &key) {
                super::autopilot_judge::queue_judgment(super::autopilot_judge::JudgmentItem {
                    key: key.clone(),
                    title: plan.title.clone(),
                    project: plan.project.clone(),
                    why: "Ghostex's rules couldn't keep it moving and left it for the user."
                        .to_string(),
                    detail: format!("What Ghostex saw: {}", plan.saw),
                });
            }
            finish(&memory, &key, None, now, |_| {});
            return;
        }
        Act::Answer { params, did } => answer_with_outcome(&state, &key, params)
            .await
            .map(|restored_skip| {
                if restored_skip {
                    super::autopilot_answers::PLAN_SKIP_DID.to_string()
                } else {
                    did.clone()
                }
            })
            .inspect(|_| mark_prompt_done(&memory, &key)),
        Act::Decline {
            params,
            message,
            note,
            did,
            held,
        } => {
            let mut params = params.clone();
            // Its call or its tool tells the agent who held it (connectors/agent/cards.rs, acp/driver_claude/run.rs).
            if held.is_some() {
                params["declinedBy"] = json!("autopilot");
            }
            let declined = match answer(&state, &key, &params).await {
                Ok(()) => {
                    if let Some(held) = held {
                        keep_held_step(&state, &memory, &plan, held, note).await;
                    }
                    send_after_prompt_closes(&state, &key, message).await
                }
                Err(error) => Err(error),
            };
            match declined {
                Ok(()) => {
                    match did {
                        Some(did) => log(&state, &plan, did, Outcome::Done),
                        None if held.is_some() => log(
                            &state,
                            &plan,
                            &format!("Held it and told the agent to carry on without it. It waits in your Inbox. Left for you: {note}"),
                            Outcome::Parked,
                        ),
                        None => log(
                            &state,
                            &plan,
                            &format!("Declined it and told the agent to carry on without it. Left for you: {note}"),
                            Outcome::Parked,
                        ),
                    }
                    mark_prompt_done(&memory, &key);
                }
                Err(error) if card_gone(&error) => {
                    log(&state, &plan, STALE_DID, Outcome::Stale);
                    mark_prompt_done(&memory, &key);
                }
                Err(error) => log(
                    &state,
                    &plan,
                    &format!("Tried to decline it, but it failed: {error}"),
                    Outcome::Failed,
                ),
            }
            finish(&memory, &key, None, now, |_| {});
            return;
        }
        Act::Leave { note } => {
            log(
                &state,
                &plan,
                &format!("Left it for you: {note}"),
                Outcome::Parked,
            );
            mark_prompt_done(&memory, &key);
            finish(&memory, &key, None, now, |_| {});
            return;
        }
        Act::Judge { why, detail } => {
            super::autopilot_judge::queue_judgment(super::autopilot_judge::JudgmentItem {
                key: key.clone(),
                title: plan.title.clone(),
                project: plan.project.clone(),
                why: why.clone(),
                detail: detail.clone(),
            });
            mark_prompt_done(&memory, &key);
            finish(&memory, &key, None, now, |_| {});
            return;
        }
        Act::Check { why, detail, check } => {
            super::autopilot_judge::queue_flagged_check(
                super::autopilot_judge::JudgmentItem {
                    key: key.clone(),
                    title: plan.title.clone(),
                    project: plan.project.clone(),
                    why: why.clone(),
                    detail: detail.clone(),
                },
                check.clone(),
                now,
            );
            log(
                &state,
                &plan,
                &format!(
                    "Asked the supervisor to check it before anything approves it: {}. Until it answers, the card waits.",
                    check.kind.saw()
                ),
                Outcome::Waited,
            );
            mark_prompt_done(&memory, &key);
            finish(&memory, &key, None, now, |_| {});
            return;
        }
        Act::Forms {
            forms,
            live_pages,
            more_after_ms,
        } => {
            use crate::voice_agent::question_forms::{
                autopilot_answer_recommended, AutopilotForms,
            };
            match autopilot_answer_recommended(&state, &key.0, &key.1, *forms, *live_pages).await {
                Ok(AutopilotForms::Answered(picked)) => {
                    if let Some(after_ms) = *more_after_ms {
                        requeue_after(key.clone(), after_ms + 1_000);
                    } else {
                        mark_prompt_done(&memory, &key);
                    }
                    Ok(format!(
                        "Answered with the recommended choices: {}.",
                        picked.join("; ")
                    ))
                }
                Ok(AutopilotForms::NeedsJudgment(questions)) => {
                    // The forms' card says the supervisor is asked, with "Leave it".
                    if let Some(card) = plan.card.as_deref() {
                        if crate::autopilot::card::set_line(
                            &key.0,
                            &key.1,
                            card,
                            crate::autopilot::card::Line::Supervisor,
                        ) {
                            crate::server::republish_session_chat(&state, &key.0, &key.1);
                            crate::coordinators::republish_relaying_coordinators(
                                &state, &key.0, &key.1,
                            );
                        }
                    }
                    super::autopilot_judge::queue_judgment(super::autopilot_judge::JudgmentItem {
                        key: key.clone(),
                        title: plan.title.clone(),
                        project: plan.project.clone(),
                        why: "Its chat asks questions without a recommended choice, and the user didn't answer in time.".to_string(),
                        detail: format!("Its open questions (answer them in this order with --answer):\n- {}", questions.join("\n- ")),
                    });
                    if let Some(after_ms) = *more_after_ms {
                        requeue_after(key.clone(), after_ms + 1_000);
                    } else {
                        mark_prompt_done(&memory, &key);
                    }
                    finish(&memory, &key, None, now, |_| {});
                    return;
                }
                Ok(AutopilotForms::None) => {
                    if let Some(after_ms) = *more_after_ms {
                        requeue_after(key.clone(), after_ms + 1_000);
                    } else {
                        mark_prompt_done(&memory, &key);
                    }
                    finish(&memory, &key, None, now, |_| {});
                    return;
                }
                // Logged once: the same forms are not tried again until the session moves on
                // (232 identical failures in a night, every sweep, before this).
                Err(error) => {
                    mark_prompt_done(&memory, &key);
                    Err(error)
                }
            }
        }
    };
    let carries_on = matches!(
        plan.act,
        Act::Send {
            interrupt: false,
            ..
        }
    );
    match result {
        Ok(did) => {
            log(&state, &plan, &did, Outcome::Done);
            let quiet = plan.quiet_since;
            finish(&memory, &key, kind, now, |pilot| {
                if carries_on {
                    pilot.carried_on_at = Some(now);
                    pilot.carry_on_failed = None;
                }
                if let (Some(since), Some(kind @ (Kind::Interrupt | Kind::Reload))) = (quiet, kind)
                {
                    pilot.quiet = Some((since, kind, now));
                }
            });
        }
        Err(error) => {
            let text = error_text(&error);
            // An agent that refuses a message while its own approval or question card is open is
            // not a failure: the card waits for the user, so the log says that.
            let waiting = text.starts_with("Answer the pending ");
            let stale = matches!(plan.act, Act::Answer { .. }) && card_gone(&text);
            if stale {
                mark_prompt_done(&memory, &key);
            }
            let (did, outcome) = if waiting {
                (
                    "Waiting for you: an approval or question is open, and the agent takes no new message until it is answered.".to_string(),
                    Outcome::Parked,
                )
            } else if stale {
                (STALE_DID.to_string(), Outcome::Stale)
            } else {
                (format!("Tried, but it failed: {text}"), Outcome::Failed)
            };
            log(&state, &plan, &did, outcome);
            // An interrupt or a reload that failed still counts for the stretch: a round later the
            // next step is judged by whether the agent wrote anything.
            let quiet = plan.quiet_since;
            finish(&memory, &key, kind, now, |pilot| {
                if carries_on {
                    pilot.carry_on_failed = Some((now, waiting));
                }
                if let (Some(since), Some(kind @ (Kind::Interrupt | Kind::Reload))) = (quiet, kind)
                {
                    pilot.quiet = Some((since, kind, now));
                }
            });
        }
    }
}

/// Marks the prompt the running action decided as done, so it gets one decision.
fn mark_prompt_done(memory: &Mutex<Memory>, key: &SessionKey) {
    if let Ok(mut memory) = memory.lock() {
        if let Some(pilot) = memory.pilots.get_mut(key) {
            if let Some(fingerprint) = pilot.deciding.take() {
                pilot.prompts.mark_done(&fingerprint);
            }
        }
    }
}

/// The supervisor's picks for the session's open question: the stored prompt's questions (an
/// option's label, its number, or text where the question takes text), else its open Ghostex
/// forms. Returns what was answered.
pub(super) async fn answer_with_picks(
    state: &Arc<AppState>,
    key: &SessionKey,
    picks: &[String],
) -> std::result::Result<String, String> {
    let stored = {
        let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        repository
            .get_session(&key.0, &key.1)
            .ok()
            .flatten()
            .and_then(|session| crate::agents::session_chat_prompt_setting(&session))
            .and_then(|stored| {
                crate::session_chat_interactive::parse_stored_session_chat_prompt(&stored)
            })
            .filter(|prompt| {
                !crate::model_switch_question::is_model_switch_question(prompt)
                    && !crate::media::is_media_card(prompt)
            })
    };
    if let Some(crate::session_chat_interactive::SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id,
    }) = stored
    {
        let normalized = |text: &str| {
            text.to_ascii_lowercase()
                .replace("(recommended)", "")
                .trim()
                .to_string()
        };
        let mut selections = Vec::new();
        for (question, pick) in questions
            .iter()
            .zip(picks.iter().chain(std::iter::repeat(&String::new())))
        {
            let wanted = normalized(pick);
            let index = question
                .options
                .iter()
                .position(|option| normalized(&option.label) == wanted)
                .or_else(|| {
                    wanted
                        .parse::<usize>()
                        .ok()
                        .and_then(|number| number.checked_sub(1))
                        .filter(|index| *index < question.options.len())
                });
            selections.push(match index {
                Some(index) => json!({ "indices": [index], "other": null }),
                None if !pick.trim().is_empty() => json!({ "indices": [], "other": pick }),
                None => {
                    return Err(format!(
                        "No pick for the question \"{}\".",
                        question.question
                    ))
                }
            });
        }
        answer(
            state,
            key,
            &json!({ "kind": "question", "toolUseId": tool_use_id, "selections": selections }),
        )
        .await?;
        return Ok(format!("Answered: {}.", picks.join("; ")));
    }
    if crate::voice_agent::question_forms::autopilot_answer_with(state, &key.0, &key.1, picks)
        .await?
    {
        return Ok(format!("Answered its questions: {}.", picks.join("; ")));
    }
    Err("Nothing in that session waits for an answer any more.".to_string())
}

/// Answers the session's prompt through the chat's own answer path.
#[crate::one_copy]
pub(super) async fn answer(
    state: &AppState,
    key: &SessionKey,
    params: &Value,
) -> std::result::Result<(), String> {
    answer_with_outcome(state, key, params).await.map(|_| ())
}

/// Whether this answer actually restored Skip permissions in Claude.
async fn answer_with_outcome(
    state: &AppState,
    key: &SessionKey,
    params: &Value,
) -> std::result::Result<bool, String> {
    let mut params = params.clone();
    params["projectId"] = json!(key.0);
    params["sessionId"] = json!(key.1);
    let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
        state,
        None,
        "/api/answerSessionChatPrompt".to_string(),
        Uuid::new_v4().to_string(),
        &json!({ "params": params }),
    )
    .await;
    let result = if routed.response.status().is_success() {
        let restored = if params["promptTool"] == "ExitPlanMode" {
            let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
                .await
                .unwrap_or_default();
            serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(|response| response["result"]["restoredSkipAfterPlan"] == true)
        } else {
            false
        };
        Ok(restored)
    } else {
        let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
            .await
            .unwrap_or_default();
        Err(error_text(&String::from_utf8_lossy(&bytes)))
    };
    if result.is_ok() {
        if let Some(answered) = params.as_object() {
            crate::session_chat_send::over_approvals::note_autopilot_answered(
                &key.0, &key.1, answered,
            );
        }
        let mut details = serde_json::Map::new();
        details.insert("projectId".to_string(), json!(key.0));
        details.insert("sessionId".to_string(), json!(key.1));
        if let Some(prompt_kind) = params.get("kind").and_then(Value::as_str) {
            details.insert("promptKind".to_string(), json!(prompt_kind));
        }
        crate::answer_sender_log::log_answer_submitted(
            state,
            &crate::answer_sender_log::AnswerOrigin::autopilot("autopilot_prompt"),
            "chat_prompt",
            details,
        );
    }
    // A question's answer is the agent's own choice; anything else (an approval, a permission or
    // trust prompt in the terminal) is Autopilot letting the agent do something.
    if params.get("kind").and_then(Value::as_str) != Some("question") {
        crate::audit::record(
            crate::audit::Action::new(
                "autopilot.answer",
                "Autopilot answered an approval for an agent",
            )
            .target(format!("{}:{}", key.0, key.1)),
            crate::audit::Actor::Autopilot,
            crate::audit::Outcome::of(&result),
            None,
        );
    }
    result
}

/// The agent goes on without a step Autopilot held: the step waits in the user's Inbox.
async fn keep_held_step(
    state: &Arc<AppState>,
    memory: &Mutex<Memory>,
    plan: &Plan,
    held: &super::autopilot_answers::HeldStep,
    note: &str,
) {
    let alerted = memory.lock().ok().is_some_and(|mut memory| {
        let pilot = memory.pilots.get_mut(&plan.key);
        pilot.is_some_and(|pilot| std::mem::take(&mut pilot.alert).went_on())
    });
    let (state, key, title) = (state.clone(), plan.key.clone(), plan.title.clone());
    let (step, waited, note) = (held.step.clone(), held.waited, note.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        autopilot::held::keep(&state, &key, &title, &step, &note, waited, alerted);
    })
    .await;
}

fn finish(
    memory: &Mutex<Memory>,
    key: &SessionKey,
    kind: Option<Kind>,
    now: i64,
    change: impl FnOnce(&mut Pilot),
) {
    let Ok(mut memory) = memory.lock() else {
        return;
    };
    if let Some(pilot) = memory.pilots.get_mut(key) {
        pilot.busy = false;
        if let Some(kind) = kind {
            pilot.acted.push((kind, now));
        }
        change(pilot);
    }
}

fn log(state: &AppState, plan: &Plan, did: &str, outcome: Outcome) {
    autopilot::append_log(
        &state.paths,
        &LogEntry {
            at: chrono::DateTime::from_timestamp_millis(plan.decided_ms)
                .unwrap_or_else(chrono::Utc::now)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            project_id: plan.key.0.clone(),
            session_id: plan.key.1.clone(),
            title: plan.title.clone(),
            project: plan.project.clone(),
            saw: plan.saw.clone(),
            did: did.to_string(),
            rule: plan.rule.to_string(),
            why: if outcome == Outcome::Done {
                plan.why.clone()
            } else {
                String::new()
            },
            outcome,
        },
    );
    // The chat's "Autopilot did" rows (autopilot/card.rs).
    crate::server::republish_session_chat(state, &plan.key.0, &plan.key.1);
    let _ = state.logger.log_routine(
        crate::logging::DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: LogLevel::Info,
            event: "autopilotDecision".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({
                "projectId": plan.key.0,
                "sessionId": plan.key.1,
                "rule": plan.rule,
                "outcome": outcome,
            })),
        },
    );
}

/// Sends a session a message the way `ghostex agents send` does.
pub(super) async fn send_text(
    state: &AppState,
    key: &SessionKey,
    text: &str,
) -> std::result::Result<(), String> {
    send(state, key, text, false)
        .await
        .map_err(|error| error_text(&error))
}

/// The send `ghostex agents send` makes (typed now, taken by a busy agent at its next input
/// boundary, a sleeping one woken for it); `interrupt` stops the running turn first.
#[crate::one_copy]
async fn send(
    state: &AppState,
    key: &SessionKey,
    text: &str,
    interrupt: bool,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": key.0,
            "sessionId": key.1,
            "text": text,
            "sendRequestId": Uuid::new_v4().to_string(),
            "interrupt": interrupt,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

/// Sends the note that follows a decline. The agent redraws a moment after the Escape or the row
/// that declined, and a send that still sees the prompt on screen is refused ("Ready to code?.
/// Answer it in chat before sending."), so it is tried again for a few seconds while the screen
/// catches up.
pub(super) async fn send_after_prompt_closes(
    state: &AppState,
    key: &SessionKey,
    text: &str,
) -> std::result::Result<(), String> {
    let mut tries = 0;
    loop {
        match send(state, key, text, false)
            .await
            .map_err(|error| error_text(&error))
        {
            Err(error) if tries < 8 && error.ends_with("Answer it in chat before sending.") => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(750)).await;
            }
            result => return result,
        }
    }
}

/// Types `text` into the session's terminal as it is (`/api/sendSessionText`).
async fn type_keys(
    state: &AppState,
    key: &SessionKey,
    text: &str,
) -> std::result::Result<(), String> {
    let queued = {
        let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(key.0));
        params.insert("sessionId".to_string(), json!(key.1));
        params.insert("text".to_string(), json!(text));
        crate::zmx::read_zmx_queued_session_write(&repository, "/api/sendSessionText", &params)
            .map_err(|error| format!("{error:?}"))?
    };
    queued
        .execute()
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

/// `ghostex agents reload`, then "carry on" once the agent is back.
pub(super) async fn reload(
    state: &AppState,
    key: &SessionKey,
) -> std::result::Result<String, String> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(key.0));
    params.insert("sessionId".to_string(), json!(key.1));
    crate::session_chat_agent_restart::reload(state, &params)
        .await
        .map_err(|error| error.message)?;
    send(
        state,
        key,
        "Ghostex: [Autopilot] your session was reloaded because it stopped responding. Carry on with your task where you left off.",
        false,
    )
    .await?;
    Ok("Reloaded it on its own conversation and sent \"carry on\".".to_string())
}

#[cfg(test)]
mod hung_command_tests {
    use super::runs_a_command;
    use crate::session_chat::SessionChatTurnLifecycleState as Turn;

    #[test]
    fn an_idle_session_at_its_prompt_never_holds_a_hung_command() {
        // GitHub #1718: the coordinator's turn ended and it waits on threads or the user.
        assert!(!runs_a_command(true, Some(Turn::Completed)));
        assert!(!runs_a_command(true, Some(Turn::Interrupted)));
        // Background work, a wait on the user or an idle compaction: no turn runs.
        assert!(!runs_a_command(false, Some(Turn::Working)));
        assert!(!runs_a_command(false, None));
    }

    #[test]
    fn a_turn_still_open_can_hold_a_hung_command() {
        assert!(runs_a_command(true, Some(Turn::Working)));
        assert!(runs_a_command(true, None));
    }
}

#[cfg(test)]
mod network_gate_tests {
    use super::*;

    #[test]
    fn autopilot_holds_while_offline_and_sweeps_at_once_when_back() {
        let mut memory = Memory {
            last_sweep_ms: 1_000,
            ..Memory::default()
        };
        assert_eq!(network_gate(&mut memory, None), NetworkGate::Go);
        // The first offline tick says so once; the next ones only hold.
        assert_eq!(
            network_gate(&mut memory, Some(5_000)),
            NetworkGate::Hold {
                started: Some(5_000)
            }
        );
        assert_eq!(
            network_gate(&mut memory, Some(5_000)),
            NetworkGate::Hold { started: None }
        );
        // Back: one line, and the next sweep is due now.
        assert_eq!(
            network_gate(&mut memory, None),
            NetworkGate::Back {
                offline_since: 5_000
            }
        );
        assert_eq!(memory.last_sweep_ms, 0);
        assert_eq!(network_gate(&mut memory, None), NetworkGate::Go);
    }
}

#[cfg(test)]
mod nudge_due_tests {
    use super::*;
    use crate::server::tests::helpers::test_app_state;

    /// The list of chats Autopilot is about to carry on belongs to the process, and each look
    /// replaces it, so the tests that look take turns. Hold the guard for the whole test.
    async fn list_turn() -> tokio::sync::MutexGuard<'static, ()> {
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        TURN.lock().await
    }

    /// A running Terminal-based Claude chat whose last turn ended `minutes` ago with `words`.
    fn idle_chat(state: &AppState, folder: &std::path::Path, words: &str, minutes: i64) -> Value {
        idle_chat_after(state, folder, "Build it", words, minutes)
    }

    /// [`idle_chat`] whose last turn answered `prompt`.
    fn idle_chat_after(
        state: &AppState,
        folder: &std::path::Path,
        prompt: &str,
        words: &str,
        minutes: i64,
    ) -> Value {
        let ended = coordinators::iso_from_ms(now_ms() - minutes * 60_000).expect("time");
        let transcript = folder.join(format!("{minutes}-{}-{}.jsonl", prompt.len(), words.len()));
        let lines = [
            json!({ "type": "user", "uuid": "u1", "timestamp": ended, "message": { "role": "user", "content": prompt } }),
            json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u1", "timestamp": ended, "message": { "id": "m1", "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": words }] } }),
        ];
        std::fs::write(&transcript, format!("{}\n{}\n", lines[0], lines[1])).expect("transcript");
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "Nudges", "path": folder })
                    .as_object()
                    .expect("params"),
            )
            .expect("project");
        repository
            .create_session(
                json!({
                    "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                    "title": "Build", "lifecycleState": "running", "lastActiveAt": ended,
                    "runtimeSettings": {
                        "agentName": "claude",
                        "agentSessionPath": transcript,
                        "agentActivity": { "activity": "idle", "lastChangedAt": ended },
                    },
                })
                .as_object()
                .expect("params"),
                false,
            )
            .expect("session")
    }

    /// One look at the chat, published as `tick` publishes it; whether Autopilot acts now.
    fn look(state: &AppState, session: &Value) -> (bool, Memory) {
        let key = (
            text_field(session, "projectId"),
            text_field(session, "sessionId"),
        );
        // Left over from an earlier turn: every look decides it anew.
        let mut pilot = Pilot {
            nudge_due: true,
            ..Pilot::default()
        };
        let plan = decide(
            state,
            session,
            &key,
            &mut pilot,
            None,
            &AutopilotConfig::default(),
            None,
            now_ms(),
            &crate::presentation::now_iso(),
        );
        let mut memory = Memory::default();
        memory.pilots.insert(key, pilot);
        publish_nudges_due(&memory);
        (plan.is_some(), memory)
    }

    fn is_due(session: &Value) -> bool {
        autopilot::nudge_due(
            &text_field(session, "projectId"),
            &text_field(session, "sessionId"),
        )
    }

    #[test]
    fn a_replaced_supervisor_is_not_told_to_carry_on() {
        let key = ("P1".to_string(), "G1".to_string());
        let config = AutopilotConfig {
            enabled: true,
            ..AutopilotConfig::default()
        };
        let covered = |mark: Value| {
            let session = json!({
                "projectId": key.0, "sessionId": key.1, "kind": "agent", "agentId": "claude",
                "lifecycleState": "running", "lastActiveAt": crate::presentation::now_iso(),
                "runtimeSettings": { autopilot::SUPERVISOR_LAUNCH_KEY: mark },
            });
            let project = json!({ "projectId": key.0, "path": "/nowhere" });
            candidate(&session, &config, &project, &key, None, now_ms())
        };
        assert!(covered(json!(false)));
        assert!(!covered(json!(true)));
    }

    #[tokio::test]
    async fn a_chat_waiting_on_a_background_job_is_not_slept_before_autopilot_carries_it_on() {
        let _turn = list_turn().await;
        const WAITS: &str = "The build is still running in the background.";
        let temp = tempfile::tempdir().expect("temp dir");
        let state = test_app_state(crate::paths::get_gxserver_paths(Some(
            temp.path().to_path_buf(),
        )));
        let waiting = idle_chat(&state, temp.path(), WAITS, 6);
        let (acts, mut memory) = look(&state, &waiting);
        assert!(!acts);
        assert!(is_due(&waiting));
        for trigger in [
            "automatic",
            crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER,
        ] {
            let params = json!({
                "projectId": waiting["projectId"], "sessionId": waiting["sessionId"],
                "sleepTrigger": trigger,
            });
            let answer = dispatch_zmx_lifecycle_http_blocking(
                &state,
                "/api/sleepSession".to_string(),
                "test".to_string(),
                params.as_object().expect("params").clone(),
            );
            let body = axum::body::to_bytes(answer.response.into_body(), usize::MAX)
                .await
                .expect("body");
            let body = String::from_utf8_lossy(&body);
            assert!(body.contains("\"autopilotNudgeDue\""), "{trigger}: {body}");
        }
        // Autopilot no longer covers the chat (it is off in tests): the hold ends without a new look.
        drop_ended_nudges(&mut memory);
        assert!(!is_due(&waiting));
        // Its round is over: Autopilot acts, and nothing holds the chat any more.
        let due = idle_chat(&state, temp.path(), WAITS, 11);
        assert!(look(&state, &due).0);
        assert!(!is_due(&due));
        // It answered the reminder in words alone: not reminded again.
        let answered = idle_chat_after(&state, temp.path(), JOB_REMINDER, WAITS, 11);
        assert!(!look(&state, &answered).0);
        // A chat that waits for nothing sleeps as before.
        let finished = idle_chat(&state, temp.path(), "The build passed.", 6);
        assert!(!look(&state, &finished).0);
        assert!(!is_due(&finished));
    }

    #[tokio::test]
    async fn a_thread_whose_work_is_closed_is_not_reminded_of_a_job() {
        let _turn = list_turn().await;
        const WAITS: &str = "The build is still running in the background.";
        let temp = tempfile::tempdir().expect("temp dir");
        let state = test_app_state(crate::paths::get_gxserver_paths(Some(
            temp.path().to_path_buf(),
        )));
        let coordinator = idle_chat(&state, temp.path(), "Ready.", 60);
        let thread = idle_chat(&state, temp.path(), WAITS, 11);
        let db = open_gxserver_database(&state.paths).expect("db");
        let id = |session: &Value, key: &str| text_field(session, key);
        coordinators::insert_coordinator(
            &db,
            &id(&coordinator, "projectId"),
            &id(&coordinator, "sessionId"),
            "",
            "",
        )
        .expect("coordinator");
        coordinators::link_thread(
            &db,
            &id(&thread, "projectId"),
            &id(&thread, "sessionId"),
            &id(&coordinator, "projectId"),
            &id(&coordinator, "sessionId"),
            "Build it",
        )
        .expect("thread");
        // A thread with work left is reminded.
        assert!(look(&state, &thread).0);
        coordinators::set_thread_resolved(
            &db,
            &id(&thread, "projectId"),
            &id(&thread, "sessionId"),
            true,
        )
        .expect("resolve");
        assert!(!look(&state, &thread).0);
    }
}
