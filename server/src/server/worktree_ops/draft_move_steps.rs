//! The steps of a new chat's move into a worktree, as its setup card lists them: create (or open)
//! the worktree, the project's setup command when it has one, start the agent. Each step's state
//! and time, and the setup command's last lines (`worktree_setup_progress.rs`), ride on the
//! move's `light` reads as `move.steps`.
//!
//! CDXC:Worktrees 2026-12-03 DECISION: the user's Q5409 pick is quoted at the top of
//! server/src/worktree_setup_progress.rs. The steps follow the Cloud Box start card's shape
//! (`label`, `state`, `seconds`, `detail`), so every client draws them with the card it has.
//! SEE-ALSO: packages/gx-chat-core/src/menus/draft_worktree.rs (the card),
//! apps/desktop/src/app/native_chat/box_picker.rs (its renderer).

use super::*;

use std::sync::OnceLock;

/// The step ids, which the moves name as they reach each one.
pub(crate) const STEP_WORKTREE: &str = "worktree";
pub(crate) const STEP_SETUP: &str = "setup";
pub(crate) const STEP_AGENT: &str = "agent";

/// A setup command longer than this is cut in its step's label.
const SETUP_LABEL_CHARS: usize = 48;
/// How long a finished move's steps stay readable, as long as the move itself.
const KEEP: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepState {
    Waiting,
    Running,
    Done,
    Failed,
}

impl StepState {
    fn as_wire(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug)]
struct Step {
    id: &'static str,
    label: String,
    state: StepState,
    started: Option<Instant>,
    finished: Option<Instant>,
    detail: Option<String>,
    /// The folder whose setup command output this step shows.
    tail_folder: Option<String>,
}

struct Plan {
    steps: Vec<Step>,
    /// The branch a new worktree is made from, once known; `None` when opening one.
    base: Option<String>,
    /// The move opens an existing worktree rather than making one.
    opens_existing: bool,
    started: Instant,
    updated: Instant,
}

fn plans() -> &'static Mutex<HashMap<String, Plan>> {
    static PLANS: OnceLock<Mutex<HashMap<String, Plan>>> = OnceLock::new();
    PLANS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

fn with_plan(project_id: &str, session_id: &str, change: impl FnOnce(&mut Vec<Step>)) {
    if let Ok(mut plans) = plans().lock() {
        if let Some(plan) = plans.get_mut(&key(project_id, session_id)) {
            change(&mut plan.steps);
            plan.updated = Instant::now();
        }
    }
}

/// A new worktree's base branch, once the move has read it (the draft may not have named one):
/// its step and its ready line say where it came from.
pub(crate) fn name_base(project_id: &str, session_id: &str, base: &str) {
    if let Ok(mut plans) = plans().lock() {
        if let Some(plan) = plans.get_mut(&key(project_id, session_id)) {
            plan.base = Some(base.to_string());
            if let Some(step) = plan.steps.iter_mut().find(|step| step.id == STEP_WORKTREE) {
                step.label = format!("Create worktree from {base}");
            }
        }
    }
}

/// What `run_project_setup_command` would run in the new worktree (the project's own command, a
/// trusted project file's commands, or the Global Default's), one command a line; `None` when there
/// is none.
fn setup_command(projects: &[Value], setup_project_id: &str) -> Option<String> {
    let project = projects
        .iter()
        .find(|project| project.get("projectId").and_then(Value::as_str) == Some(setup_project_id));
    let text = match crate::project_file::resolve_worktree_setup(project, None)? {
        crate::project_file::WorktreeSetup::Command(text) => text,
        crate::project_file::WorktreeSetup::File { file, .. } => file.setup.join("\n"),
    };
    Some(text.trim().to_string()).filter(|text| !text.is_empty())
}

/// "Setup: <the command's first line>", cut to fit one line of the card.
fn setup_label(command: &str) -> String {
    let first = command.lines().next().unwrap_or_default().trim();
    let more = command.lines().count() > 1;
    let mut label: String = first.chars().take(SETUP_LABEL_CHARS).collect();
    if more || first.chars().count() > SETUP_LABEL_CHARS {
        label.push('…');
    }
    format!("Setup: {label}")
}

/// Plans the steps of the move a draft just started; the first starts running.
pub(crate) fn plan(
    context: &ProjectWorktreeOperationContext,
    request: &DraftMoveRequest,
    draft: &Value,
) {
    let mut labels: Vec<(&'static str, String)> = Vec::new();
    match request.mode {
        DraftWorktreeMode::ExistingWorktree => {
            labels.push((STEP_WORKTREE, "Open the worktree".to_string()));
        }
        _ => {
            labels.push((
                STEP_WORKTREE,
                match request.base_branch.as_deref() {
                    Some(base) => format!("Create worktree from {base}"),
                    None => "Create the worktree".to_string(),
                },
            ));
            if let Some(command) = setup_command(&context.projects, &context.source_project_id) {
                labels.push((STEP_SETUP, setup_label(&command)));
            }
        }
    }
    let agent = crate::memory_guard::agent_name(draft.get("agentId").and_then(Value::as_str));
    labels.push((
        STEP_AGENT,
        if agent == "The agent" {
            "Start the agent".to_string()
        } else {
            format!("Start {agent}")
        },
    ));
    let now = Instant::now();
    let steps = labels
        .into_iter()
        .enumerate()
        .map(|(index, (id, label))| Step {
            id,
            label,
            state: if index == 0 {
                StepState::Running
            } else {
                StepState::Waiting
            },
            started: (index == 0).then_some(now),
            finished: None,
            detail: None,
            tail_folder: None,
        })
        .collect();
    if let Ok(mut plans) = plans().lock() {
        plans.retain(|_, plan| plan.updated.elapsed() < KEEP);
        plans.insert(
            key(&request.project_id, &request.session_id),
            Plan {
                steps,
                base: request.base_branch.clone(),
                opens_existing: request.mode == DraftWorktreeMode::ExistingWorktree,
                started: now,
                updated: now,
            },
        );
    }
}

/// The move reached step `id`: every step before it is done, and `id` runs (showing the output of
/// the setup command in `tail_folder`). An id the plan lacks only closes the running step.
pub(crate) fn advance(project_id: &str, session_id: &str, id: &str, tail_folder: Option<String>) {
    with_plan(project_id, session_id, |steps| {
        let now = Instant::now();
        let Some(target) = steps.iter().position(|step| step.id == id) else {
            for step in steps
                .iter_mut()
                .filter(|step| step.state == StepState::Running)
            {
                step.state = StepState::Done;
                step.finished = Some(now);
            }
            return;
        };
        for step in steps.iter_mut().take(target) {
            if step.state != StepState::Done {
                step.state = StepState::Done;
                step.started.get_or_insert(now);
                step.finished = Some(now);
            }
        }
        let step = &mut steps[target];
        if step.state != StepState::Running {
            step.state = StepState::Running;
            step.started = Some(now);
        }
        if tail_folder.is_some() {
            step.tail_folder = tail_folder;
        }
    });
}

/// The move finished: every step is done.
pub(crate) fn finish(project_id: &str, session_id: &str) {
    with_plan(project_id, session_id, |steps| {
        let now = Instant::now();
        for step in steps
            .iter_mut()
            .filter(|step| step.state != StepState::Done)
        {
            step.state = StepState::Done;
            step.started.get_or_insert(now);
            step.finished = Some(now);
        }
    });
}

/// The move failed on the step that was running, which keeps its output.
pub(crate) fn fail(project_id: &str, session_id: &str, message: &str) {
    with_plan(project_id, session_id, |steps| {
        if let Some(step) = steps
            .iter_mut()
            .find(|step| step.state == StepState::Running)
        {
            step.state = StepState::Failed;
            step.finished = Some(Instant::now());
            step.detail = Some(message.to_string());
        }
    });
}

/*
CDXC:Worktrees 2026-12-03 DECISION:
User (Q5904, "One line stays"): once setup works, one line stays in the new chat (under
the first message since 2026-12-26, Q3001),
"Worktree ready from main in 27 s", as a record of how long setup took, and clicking it shows the
steps again. The finished move writes this record into the new session's
`runtimeSettings.worktreeSetup`, which `/api/sessionForkBranches` hands the chat with its
"Forked from" line (presentation/fork_branches.rs, gx-chat-core transcript/worktree_ready.rs).
Only labels and times are kept, never the setup command's output.
*/
/// The ready line's record of a finished move: `{label, readyAtMs, steps: [{label, seconds}]}`.
pub(crate) fn ready_record(project_id: &str, session_id: &str) -> Option<Value> {
    let plans = plans().lock().ok()?;
    let plan = plans.get(&key(project_id, session_id))?;
    let seconds = plan.started.elapsed().as_secs_f64();
    let took = if seconds < 10.0 {
        format!("{seconds:.1} s")
    } else {
        format!("{seconds:.0} s")
    };
    let label = match (&plan.base, plan.opens_existing) {
        (_, true) => format!("Worktree opened in {took}"),
        (Some(base), false) => format!("Worktree ready from {base} in {took}"),
        (None, false) => format!("Worktree ready in {took}"),
    };
    let ready_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0);
    let steps: Vec<Value> = plan
        .steps
        .iter()
        .map(|step| {
            let seconds = match (step.started, step.finished) {
                (Some(started), Some(finished)) => {
                    Some(finished.saturating_duration_since(started).as_secs_f64())
                }
                _ => None,
            };
            json!({ "label": step.label, "state": step.state.as_wire(), "seconds": seconds })
        })
        .collect();
    Some(json!({ "label": label, "readyAtMs": ready_at_ms, "steps": steps }))
}

/// The steps as `move.steps`, or nothing for a move without a plan (a Cloud Box start).
pub(crate) fn steps_value(project_id: &str, session_id: &str) -> Option<Value> {
    let plans = plans().lock().ok()?;
    let plan = plans.get(&key(project_id, session_id))?;
    Some(Value::Array(
        plan.steps
            .iter()
            .map(|step| {
                let seconds = step.started.map(|started| {
                    let end = step.finished.unwrap_or_else(Instant::now);
                    end.saturating_duration_since(started).as_secs_f64()
                });
                let tail = match (&step.tail_folder, step.state) {
                    (Some(folder), StepState::Running | StepState::Failed) => {
                        crate::worktree_setup_progress::tail(folder)
                    }
                    _ => Vec::new(),
                };
                json!({
                    "step": step.id,
                    "label": step.label,
                    "state": step.state.as_wire(),
                    "seconds": seconds,
                    "detail": step.detail,
                    "tail": tail,
                })
            })
            .collect(),
    ))
}
