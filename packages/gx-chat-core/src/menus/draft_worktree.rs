//! The worktree tray on top of a new chat's message box: where the chat runs, This folder, a New
//! worktree from a base branch, or an Existing worktree, picked before the first message.
//!
//! gxserver owns the facts and the move (`/api/draftWorktree`: whether the tray applies, the
//! branches, the worktrees, the remembered choice, and the move itself). This module decides what
//! the tray shows and which choice is on, remembers a pick, and turns the first message into the
//! move when the tray says a worktree: the message leaves the box, the tray shows progress, and the
//! chat opens the new session when it is ready, or puts the message back with the reason when it is
//! not. Both renderers draw the `worktreeTray` document key as it is.
//!
//! CDXC:Worktrees 2026-10-31 DECISION:
//! User (Q828 to Q832, from Brewed Bytes on Discord): a bar on top of the new chat's message box
//! picks This folder, New worktree (from a base branch you pick) or an existing worktree; the
//! branch name is automatic and never shown; the worktree is made on send, and a failure keeps the
//! message in the box with the reason and Try again; the choice is remembered per project.
//! SEE-ALSO: server/src/server/worktree_ops/draft_worktree.rs (the endpoint and the move),
//! apps/desktop/src/app/native_chat/worktree_tray.rs, apps/mobile/app/src/chat/native/composer/WorktreeTray.tsx.

use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::event::Event;
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

pub const MODE_FOLDER: &str = "folder";
pub const MODE_NEW: &str = "newWorktree";
pub const MODE_EXISTING: &str = "existingWorktree";
pub use crate::menus::cloud_box::MODE_CLOUD_BOX;
/// How often the tray reads a running move's progress.
pub const POLL_MS: f64 = 1_000.0;
/// How long the call that closes a moved draft keeps its chat.
const FINISH_MS: i64 = 60_000;
const POLL_TIMER: &str = "menus.draftWorktreePoll";
/// Reads the choices again after gxserver did not answer.
const READ_TIMER: &str = "menus.draftWorktreeRead";
const READ_AGAIN_MS: f64 = 2_000.0;

/// Where a move stands, as the tray draws it.
#[derive(Clone, Debug, PartialEq)]
pub enum MoveStatus {
    Creating {
        label: String,
    },
    Failed {
        message: String,
    },
    /// The new session is open; the draft is being closed.
    Opened,
}

/// What the tray remembers between events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftWorktreeState {
    /// The last full `/api/draftWorktree` answer.
    pub answer: Option<Value>,
    /// The full read in flight, or done for this draft.
    pub read_request: Option<u64>,
    pub read_done: bool,
    /// What this chat picked since it opened; `None` takes the project's remembered choice.
    pub mode: Option<String>,
    pub base_branch: Option<String>,
    pub worktree_key: Option<String>,
    /// The first message brought this draft here from another project (`draft_worktree_ask.rs`).
    pub moved_here: bool,
    /// This gxserver has no worktree choices to read.
    pub unsupported: bool,
    /// How many reads in a row failed while the message waits for a place that was picked.
    pub failed_reads: u32,
    /// The move's own calls in flight: its start, then its progress reads.
    pub start_request: Option<u64>,
    pub poll_request: Option<u64>,
    /// The call after a finished move that closes this draft, and when it was made.
    pub finish_request: Option<(u64, i64)>,
    /// gxserver takes along what is sent while the move runs (`move.takesMessages`,
    /// `menus/draft_worktree_along.rs`).
    pub takes_messages: bool,
    /// The first message's row in this draft's queue while the move runs (`move.firstPromptId`).
    pub first_row: Option<String>,
    /// How often an ended move was read again for what is still on its way.
    pub waited_reads: u32,
    /// The move this draft was found in when it opened is followed, or there was none.
    pub picked_up: bool,
    /// The message the move carries, put back in the box if it fails.
    pub message: Option<String>,
    /// That message as this chat draws it while it moves ([`draw`]).
    pub drawn: Option<crate::composer::send::AgentSend>,
    pub status: Option<MoveStatus>,
    /// This chat sent its first message (any way: Enter, Tab to queue, Compact, a form or question
    /// answer, Send now), so the tray is gone for good ([`note_first_message`]).
    pub sent: bool,
    /// The Cloud Box picker's picks of this chat (`menus/cloud_box.rs`).
    pub cloud: crate::menus::cloud_box::CloudPicks,
    /// The steps the running worktree move last reported (`move.steps`, its setup card).
    pub move_steps: Option<Value>,
    /// The running move starts a cloud box, and the box row it last reported (its boot card).
    pub cloud_start: bool,
    pub cloud_box: Option<Value>,
    /// This folder's branch switch in flight, and how the last one went (`menus/folder_branch.rs`).
    pub folder_request: Option<u64>,
    pub folder_switch: Option<Value>,
    /// A project with several repos: the `rel` of each repo this chat put in the new worktree;
    /// `None` keeps gxserver's default pick.
    pub repos: Option<Vec<String>>,
}

impl DraftWorktreeState {
    /// The bubble of the message the move carries, in `state.pending.sends`.
    pub fn moving_echo(&self) -> Option<&str> {
        self.drawn.as_ref()?.pending_id.as_deref()
    }
}

pub(super) fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(super) fn is_draft(state: &ChatState) -> bool {
    state.session.available_agents.is_some()
}

/// A box picked on the Run on row runs nowhere near this folder: no tray then, unless the tray
/// offers Cloud Box, whose picker lists that box place under More providers (D3).
pub(super) fn box_picked(state: &ChatState) -> bool {
    let offered = state
        .menus
        .draft_worktree
        .answer
        .as_ref()
        .is_some_and(crate::menus::cloud_box::offered);
    !offered && crate::menus::cloud_box::agentbox_picked(state).is_some()
}

/*
CDXC:Worktrees 2026-11-02 DECISION:
User: "please as soon as i send the first message in a thread, then stop showing this bar". The tray
used to follow the draft marker, which gxserver removes only once the prompt reaches the agent, so it
stayed above the box while a first message was queued or still on its way. It now goes the moment a
first message leaves this chat and never comes back for that session: this chat latches it on the
send itself (and on every call that carries a message), and the session's own transcript or queue
holding a message says the same to a chat opened later or on another device. Only a move into a
worktree keeps it, to show that move's progress or give the message back. A chat that has sent
nothing keeps it. The phone runs this core, so its tray follows the same rule.
*/
/// Whether this session has sent a message already, by this chat or any other.
pub(super) fn has_sent(state: &ChatState) -> bool {
    state.menus.draft_worktree.sent
        || state
            .messages
            .list
            .iter()
            .any(|message| message.role == ghostex_gx_protocol::ChatRole::User)
        || state
            .session
            .queue_prompts
            .as_ref()
            .is_some_and(|prompts| !prompts.is_empty())
}

/// Its first message waits out its Unsend: the tray is gone, and back if the message is. Not while
/// one leaves, which asks the tray where it goes.
fn waits_to_leave(state: &ChatState) -> bool {
    state.composer.unsend.leaving.is_none() && !state.composer.unsend.waiting.is_empty()
}

/// The gxserver calls that carry a message to the agent.
fn carries_a_message(method: &ChatRpcMethod) -> bool {
    matches!(
        method,
        ChatRpcMethod::SendSessionChatMessage
            | ChatRpcMethod::QueueSessionChatPrompt
            | ChatRpcMethod::SendSessionChatQueuedPrompt
            | ChatRpcMethod::AnswerSessionChatPrompt
    )
}

/// Latches the first message: from a send this chat started (`submitted`), or from any effect of
/// this turn that hands the agent a message. Runs on every turn, before the document is built.
pub fn note_first_message(state: &mut ChatState, submitted: bool, effects: &[Effect]) {
    // One that goes along with the move leaves the tray for a move that fails.
    if state.menus.draft_worktree.sent || crate::menus::draft_worktree_along::goes_along(state) {
        return;
    }
    let carried = effects.iter().any(
        |effect| matches!(effect, Effect::SendRpc { method, .. } if carries_a_message(method)),
    );
    if submitted || carried {
        state.menus.draft_worktree.sent = true;
        state.core.request_render();
    }
}

pub(super) fn moving(state: &ChatState) -> bool {
    let tray = &state.menus.draft_worktree;
    tray.start_request.is_some()
        || matches!(
            tray.status,
            Some(MoveStatus::Creating { .. }) | Some(MoveStatus::Opened)
        )
}

/// Whether a message has not left yet: it waits out its Unsend, or the worktree it starts is being
/// made. The chat needs its view until then, since gxserver keeps no copy of a worktree's message.
/// [`MoveStatus::Opened`] never ends, so what counts after the move is its last call, for
/// [`FINISH_MS`]: the draft's view may go before it hears the answer.
pub fn message_is_leaving(state: &ChatState, now_ms: i64) -> bool {
    let tray = &state.menus.draft_worktree;
    !state.composer.unsend.waiting.is_empty()
        || tray.start_request.is_some()
        || tray
            .finish_request
            .is_some_and(|(_, asked_ms)| now_ms - asked_ms < FINISH_MS)
        || matches!(tray.status, Some(MoveStatus::Creating { .. }))
}

/// Reads the tray once per draft. Runs on every event.
fn observe(state: &mut ChatState) -> Vec<Effect> {
    if !is_draft(state) {
        // A promoted session has no tray; a move that opened its new session is over too.
        if state.menus.draft_worktree.answer.is_some() && !moving(state) {
            state.menus.draft_worktree = DraftWorktreeState::default();
            state.core.request_render();
        }
        return Vec::new();
    }
    let tray = &state.menus.draft_worktree;
    if !state.core.controller_started
        || tray.read_request.is_some()
        || tray.read_done
        || state.core.timers.is_armed(READ_TIMER)
    {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.menus.draft_worktree.read_request = Some(request_id);
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::DraftWorktree,
        params: Box::new(json!({})),
    }]
}

pub(super) fn move_status(answer: &Value) -> Option<(String, Value)> {
    let status = answer.get("move").filter(|value| value.is_object())?;
    Some((text(status, "status")?, status.clone()))
}

/*
CDXC:Worktrees 2026-12-26 DECISION:
User ("Do it", on "Your message disappears for about 8 seconds after you start a chat in a new
worktree"): the message stays visible from Enter until the agent's own copy replaces it, in the same
place, without a jump or a second copy. So its bubble stays in this chat while the worktree is made,
the new chat draws it on its first frame (`unsend::hand_over`) and from its queue (gxserver's
`queue_first_message`, server/src/server/worktree_ops/draft_worktree.rs), and a move that fails takes the bubble away as
the words come back to the chat box. A Cloud Box start draws no bubble: its card shows the message.
*/
/// Draws the message the move carries.
fn draw(state: &mut ChatState, context: &ChatContext, text: &str, image_paths: &[String]) {
    let drawn = crate::composer::send::draw_moving_message(state, context, text, image_paths);
    state.menus.draft_worktree.drawn = Some(drawn);
}

/// The message goes back to the box and the tray says why.
fn give_back(state: &mut ChatState, message: String) -> Vec<Effect> {
    if let Some(drawn) = state.menus.draft_worktree.drawn.take() {
        crate::composer::send::undo_agent_send(state, &drawn);
    }
    let tray = &mut state.menus.draft_worktree;
    tray.start_request = None;
    tray.poll_request = None;
    tray.takes_messages = false;
    tray.status = Some(MoveStatus::Failed { message });
    state.core.request_render();
    let (texts, mut effects) = crate::menus::draft_worktree_along::take_back(state);
    if !texts.is_empty() {
        effects.push(Effect::HostAction {
            action: "submissionFailed".to_string(),
            params: Box::new(json!({ "method": "send", "text": texts.join("\n") })),
        });
    }
    effects
}

/// Keeps the setup steps a worktree move reported (gxserver's
/// server/worktree_ops/draft_move_steps.rs), for its setup card.
fn note_steps(state: &mut ChatState, value: &Value) {
    if let Some(steps) = value.get("steps").filter(|steps| steps.is_array()) {
        if state.menus.draft_worktree.move_steps.as_ref() != Some(steps) {
            state.menus.draft_worktree.move_steps = Some(steps.clone());
            state.core.request_render();
        }
    }
}

/*
CDXC:Worktrees 2026-12-03 DECISION:
User (Q5409, Build now): a new chat's move into a worktree lists each setup step with its time and
the setup command's last lines (gxserver's words are on server/src/worktree_setup_progress.rs).
Q5903, "Steps with output", with the note "A but make it look like B by default until i click on
chevron to expand the current step": the card starts as steps only, and the running step's
chevron opens its last 3 lines of output. So a running step's `tail` comes with `tailFolded`, and
the host shows it only once opened; a failed step's output always shows, under that step.
The card is the Cloud Box start card's shape (`{title, message, steps: [{label, state, seconds,
detail}]}`) plus each step's `tail`, so a client that draws the boot card draws this one, and one
that does not know `tail` still shows the steps. A failed move keeps its card under the reason, so
the failed step's output stays readable next to Try again. The card goes when the chat opens; the
"Worktree ready" line that stays is the new chat's (Q5904, transcript/worktree_ready.rs).
*/
/// The setup card of a worktree move, or `Null` while gxserver has reported no steps.
fn setup_card(label: &str, steps: Option<&Value>) -> Value {
    let Some(steps) = steps
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty())
    else {
        return Value::Null;
    };
    let steps: Vec<Value> = steps
        .iter()
        .map(|step| {
            let state = text(step, "state").unwrap_or_else(|| "waiting".to_string());
            let tail: Vec<Value> = step
                .get("tail")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|line| line.is_string())
                .cloned()
                .collect();
            let folded = state == "running" && !tail.is_empty();
            json!({
                "label": text(step, "label").unwrap_or_default(),
                "state": state,
                "seconds": step.get("seconds").and_then(Value::as_f64),
                "detail": text(step, "detail"),
                "tail": tail,
                "tailFolded": folded,
            })
        })
        .collect();
    json!({ "title": label, "message": Value::Null, "steps": steps })
}

/// Folds what a running move reported: keep reading, give the message back, or open the new chat.
pub(super) fn follow(state: &mut ChatState, context: &ChatContext, answer: &Value) -> Vec<Effect> {
    if let Some((_, value)) = move_status(answer) {
        let tray = &mut state.menus.draft_worktree;
        tray.takes_messages = value.get("takesMessages").and_then(Value::as_bool) == Some(true);
        if let Some(row) = text(&value, "firstPromptId") {
            tray.first_row = Some(row);
        }
    }
    let status = move_status(answer).map(|(status, _)| status);
    let gives_back = status.as_deref() != Some("done");
    if let Some(effects) = (status.as_deref() != Some("creating"))
        .then(|| crate::menus::draft_worktree_along::still_leaving(state, context, gives_back))
        .flatten()
    {
        state.core.timers.arm(POLL_TIMER, context.now_ms, POLL_MS);
        return effects;
    }
    match move_status(answer) {
        Some((status, value)) if status == "creating" => {
            if let Some(row) = value.get("cloudBox").filter(|row| row.is_object()) {
                state.menus.draft_worktree.cloud_box = Some(row.clone());
                state.core.request_render();
            }
            note_steps(state, &value);
            state.core.timers.arm(POLL_TIMER, context.now_ms, POLL_MS);
            Vec::new()
        }
        Some((status, value)) if status == "failed" => {
            note_steps(state, &value);
            give_back(
                state,
                text(&value, "message")
                    .unwrap_or_else(|| "Could not create the worktree.".to_string()),
            )
        }
        Some((status, value)) if status == "done" => {
            let (Some(project_id), Some(session_id)) =
                (text(&value, "projectId"), text(&value, "sessionId"))
            else {
                return give_back(state, "Could not open the new chat.".to_string());
            };
            let tray = &mut state.menus.draft_worktree;
            tray.poll_request = None;
            tray.status = Some(MoveStatus::Opened);
            if let Some(row) = value.get("cloudBox").filter(|row| row.is_object()) {
                tray.cloud_box = Some(row.clone());
            }
            let sent = tray.message.take().unwrap_or_default();
            // A cloud box session opens on the box's own machine (`cloudbox:<boxId>`). `inPlace`:
            // it goes on where this draft is, which closes.
            let mut open =
                json!({ "projectId": project_id, "sessionId": session_id, "inPlace": true });
            if let Some(machine_id) = text(&value, "machineId") {
                open["machineId"] = json!(machine_id);
            }
            state.core.request_render();
            let mut effects = Vec::new();
            let mut finish = json!({ "finish": true });
            // A chat on a cloud box's own machine keeps its record there.
            if open["machineId"].is_null() {
                effects.extend(crate::menus::draft_worktree_along::hand_over(
                    state,
                    context,
                    (&project_id, &session_id),
                    text(&value, "firstPromptId"),
                    &mut finish,
                ));
            }
            let request_id = state.core.allocate_request_id();
            state.menus.draft_worktree.finish_request = Some((request_id, context.now_millis()));
            effects.extend([
                Effect::HostAction {
                    action: "draftSubmitted".to_string(),
                    params: Box::new(json!({ "method": "send", "text": sent })),
                },
                Effect::HostAction {
                    action: "openAgentSession".to_string(),
                    params: Box::new(open),
                },
                // The draft this chat was is empty now: gxserver closes it.
                Effect::SendRpc {
                    request_id,
                    method: ChatRpcMethod::DraftWorktree,
                    params: Box::new(finish),
                },
            ]);
            effects
        }
        // gxserver no longer knows the move: it restarted while the worktree was being made.
        _ => give_back(
            state,
            "Ghostex restarted before the worktree was ready. Try again.".to_string(),
        ),
    }
}

/// Family e's settle hook for the tray.
pub fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Event::RpcSettled {
        request_id,
        outcome,
    } = event
    {
        let folder_switch =
            crate::menus::folder_branch::settle(state, *request_id, outcome.as_ref());
        let tray = &state.menus.draft_worktree;
        let id = Some(*request_id);
        if folder_switch {
        } else if tray.read_request == id {
            let tray = &mut state.menus.draft_worktree;
            tray.read_request = None;
            tray.read_done = true;
            // An older gxserver without the endpoint leaves no answer, so no tray.
            match outcome.as_ref() {
                RpcOutcome::Ok { result } => {
                    tray.answer = Some(result.clone());
                    tray.failed_reads = 0;
                }
                RpcOutcome::Err { code, .. }
                    if crate::session::reads::is_unreachable(code.as_deref())
                        && crate::menus::draft_worktree_ask::reads_again(tray) =>
                {
                    tray.read_done = false;
                    state
                        .core
                        .timers
                        .arm(READ_TIMER, context.now_ms, READ_AGAIN_MS);
                }
                RpcOutcome::Err { code, .. } => {
                    tray.unsupported = matches!(
                        code.as_deref(),
                        Some(
                            "notFound"
                                | "unknownEndpoint"
                                | "unsupportedOperation"
                                | "unsupportedClient"
                        )
                    );
                }
            }
            state.core.request_render();
        } else if tray.finish_request.map(|(id, _)| id) == id {
            state.menus.draft_worktree.finish_request = None;
            if matches!(outcome.as_ref(), RpcOutcome::Ok { result } if result["ownChat"] == true) {
                crate::menus::draft_worktree_along::let_go(state);
            }
        } else if tray.start_request == id {
            state.menus.draft_worktree.start_request = None;
            effects.extend(match outcome.as_ref() {
                RpcOutcome::Ok { result } => follow(state, context, result),
                RpcOutcome::Err { message, .. } => give_back(state, message.clone()),
            });
        } else if tray.poll_request == id {
            state.menus.draft_worktree.poll_request = None;
            effects.extend(match outcome.as_ref() {
                RpcOutcome::Ok { result } => follow(state, context, result),
                // A read that did not get through is tried again; the move runs on regardless.
                RpcOutcome::Err { .. } => {
                    state.core.timers.arm(POLL_TIMER, context.now_ms, POLL_MS);
                    Vec::new()
                }
            });
        }
    }
    if state.core.timer_fired(POLL_TIMER) && state.menus.draft_worktree.poll_request.is_none() {
        let request_id = state.core.allocate_request_id();
        state.menus.draft_worktree.poll_request = Some(request_id);
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::DraftWorktree,
            params: Box::new(json!({ "light": true })),
        });
    }
    crate::menus::draft_worktree_ask::settle(state);
    effects.extend(observe(state));
    effects.extend(crate::menus::draft_worktree_along::pick_up(state, context));
    effects
}

/// The remembered choice the answer carries.
fn remembered(answer: &Value, key: &str) -> Option<String> {
    answer
        .get("remembered")
        .and_then(|memory| text(memory, key))
}

fn branches(answer: &Value) -> Vec<Value> {
    answer
        .get("branches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn worktrees(answer: &Value) -> Vec<Value> {
    answer
        .get("worktrees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/*
CDXC:MultiRepo 2026-11-27 DECISION:
User (Q5268, from the "Projects that span several repos" page): a new worktree of a project with
several repos is one session folder with a worktree of each picked repo, on one branch. The tray
gains a repos part after the base branch ("2 of 3 repos") whose menu, "Repos in the new worktree",
ticks the repos to include; the project folder's own repo is always in it. The pick goes with the
start as `repos`.
SEE-ALSO: server/src/server/worktree_ops/multi_repo.rs (the tray's `multiRepo` and `repos`).
*/
/// The repos the answer offers (`[{name, rel, kind, picked, locked}]`), empty for a single repo.
fn offered_repos(answer: &Value) -> Vec<Value> {
    if answer.get("multiRepo").and_then(Value::as_bool) != Some(true) {
        return Vec::new();
    }
    answer
        .get("repos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The `rel` of each repo in the new worktree: the chat's picks, else gxserver's default.
fn picked_repos(picks: Option<&Vec<String>>, answer: &Value) -> Vec<String> {
    offered_repos(answer)
        .iter()
        .filter(|repo| {
            let rel = repo.get("rel").and_then(Value::as_str).unwrap_or_default();
            repo.get("locked").and_then(Value::as_bool) == Some(true)
                || match picks {
                    Some(picks) => picks.iter().any(|pick| pick == rel),
                    None => repo.get("picked").and_then(Value::as_bool) == Some(true),
                }
        })
        .filter_map(|repo| repo.get("rel").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// The repos part for a new worktree of a project with several repos, else `null`:
/// `{label, glyph, tooltip, menuTitle, menu, picked}`.
pub fn repos_part(answer: &Value, picks: Option<&Vec<String>>, base: Option<&str>) -> Value {
    let offered = offered_repos(answer);
    if offered.is_empty() {
        return Value::Null;
    }
    let picked = picked_repos(picks, answer);
    let names: Vec<String> = offered
        .iter()
        .filter(|repo| {
            picked
                .iter()
                .any(|rel| repo.get("rel").and_then(Value::as_str) == Some(rel.as_str()))
        })
        .filter_map(|repo| text(repo, "name"))
        .collect();
    let mut menu = vec![json!({
        "heading": true,
        "label": "Repos in the new worktree",
        "description": match base {
            Some(base) => format!("Each one from {base}, or its own default branch"),
            None => "Each one from its default branch".to_string(),
        },
    })];
    for repo in &offered {
        let rel = repo.get("rel").and_then(Value::as_str).unwrap_or_default();
        let locked = repo.get("locked").and_then(Value::as_bool) == Some(true);
        let detail = match repo.get("kind").and_then(Value::as_str) {
            _ if locked => "Always",
            Some("submodule") => "Submodule",
            Some("workspace") => "Workspace folder",
            _ => "",
        };
        menu.push(json!({
            "label": repo.get("name").cloned().unwrap_or(Value::Null),
            "description": detail,
            "checked": picked.iter().any(|pick| pick == rel),
            "disabled": locked,
            "command": { "type": "setDraftWorktree", "toggleRepo": rel },
        }));
    }
    json!({
        "label": format!("{} of {} repos", picked.len(), offered.len()),
        "glyph": "folders",
        "tooltip": format!("Repos in the new worktree: {}", names.join(", ")),
        "menuTitle": "Repos in the new worktree",
        "menu": menu,
        "picked": picked,
    })
}

/// The choice on: this chat's own pick, else the project's remembered one, else This folder.
fn selected_mode(state: &ChatState, answer: &Value) -> String {
    let cloud_offered = crate::menus::cloud_box::offered(answer);
    let mode = state
        .menus
        .draft_worktree
        .mode
        .clone()
        .or_else(|| {
            (cloud_offered
                && (crate::menus::cloud_box::remembered(answer)
                    || crate::menus::cloud_box::agentbox_picked(state).is_some()))
            .then(|| MODE_CLOUD_BOX.to_string())
        })
        .or_else(|| remembered(answer, "mode"))
        .unwrap_or_else(|| MODE_FOLDER.to_string());
    match mode.as_str() {
        MODE_CLOUD_BOX if cloud_offered => mode,
        MODE_NEW => mode,
        MODE_EXISTING if !worktrees(answer).is_empty() => mode,
        _ => MODE_FOLDER.to_string(),
    }
}

/// The base branch on: the pick, else the remembered one while it still exists, else the
/// folder's current branch, else the first listed.
fn selected_base(state: &ChatState, answer: &Value) -> Option<String> {
    let listed = branches(answer);
    let exists = |name: &str| {
        listed
            .iter()
            .any(|branch| branch.get("name").and_then(Value::as_str) == Some(name))
    };
    state
        .menus
        .draft_worktree
        .base_branch
        .clone()
        .or_else(|| remembered(answer, "baseBranch").filter(|name| exists(name)))
        .or_else(|| text(answer, "currentBranch"))
        .or_else(|| listed.first().and_then(|branch| text(branch, "name")))
}

/// Builds a read-only preview of `worktreeTray` (with its `where` and `detail` breadcrumb parts)
/// from a prewarmed `/api/draftWorktree` answer for a pending target project, without moving the
/// live draft or touching its `ChatState`.
pub fn preview_tray(
    answer: &Value,
    mode_override: Option<&str>,
    base_branch_override: Option<&str>,
    worktree_key_override: Option<&str>,
) -> Option<Value> {
    let available = answer.get("available").and_then(Value::as_bool) == Some(true);
    let movable = available || answer.get("movable").and_then(Value::as_bool) == Some(true);
    if !movable {
        return None;
    }
    let worktree_list = worktrees(answer);
    let cloud_offered = crate::menus::cloud_box::offered(answer);
    let mode = if available {
        let raw = mode_override
            .map(str::to_string)
            .or_else(|| {
                (cloud_offered && crate::menus::cloud_box::remembered(answer))
                    .then(|| MODE_CLOUD_BOX.to_string())
            })
            .or_else(|| remembered(answer, "mode"))
            .unwrap_or_else(|| MODE_FOLDER.to_string());
        match raw.as_str() {
            MODE_CLOUD_BOX if cloud_offered => raw,
            MODE_NEW => raw,
            MODE_EXISTING if !worktree_list.is_empty() => raw,
            _ => MODE_FOLDER.to_string(),
        }
    } else {
        MODE_FOLDER.to_string()
    };
    let listed_branches = branches(answer);
    let branch_exists = |name: &str| {
        listed_branches
            .iter()
            .any(|branch| branch.get("name").and_then(Value::as_str) == Some(name))
    };
    let base_branch = base_branch_override
        .map(str::to_string)
        .or_else(|| remembered(answer, "baseBranch").filter(|name| branch_exists(name)))
        .or_else(|| text(answer, "currentBranch"))
        .or_else(|| {
            listed_branches
                .first()
                .and_then(|branch| text(branch, "name"))
        });
    let mut segments = Vec::new();
    if available {
        segments.push(json!({ "mode": MODE_FOLDER, "label": "This folder" }));
        segments.push(json!({ "mode": MODE_NEW, "label": "New worktree" }));
    }
    if !worktree_list.is_empty() {
        segments.push(json!({ "mode": MODE_EXISTING, "label": "Existing" }));
    }
    if cloud_offered {
        segments.push(json!({
            "mode": MODE_CLOUD_BOX,
            "label": crate::menus::cloud_box::SEGMENT_LABEL,
            "icon": crate::menus::cloud_box::ICON,
        }));
    }
    let worktree_key = worktree_key_override.map(str::to_string).filter(|key| {
        worktree_list
            .iter()
            .any(|worktree| worktree.get("worktreeKey").and_then(Value::as_str) == Some(key))
    });
    let worktree_label = worktree_key.as_ref().and_then(|key| {
        worktree_list
            .iter()
            .find(|worktree| worktree.get("worktreeKey").and_then(Value::as_str) == Some(key))
            .and_then(|worktree| text(worktree, "name"))
    });
    let mut value = Map::new();
    value.insert("mode".to_string(), json!(mode));
    value.insert("segments".to_string(), Value::Array(segments));
    value.insert(
        "projectName".to_string(),
        answer.get("projectName").cloned().unwrap_or(Value::Null),
    );
    // A worktree project's own name (gxserver's `worktreeName`): the where part names it.
    value.insert(
        "worktreeName".to_string(),
        answer.get("worktreeName").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "currentBranch".to_string(),
        answer.get("currentBranch").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "defaultBranch".to_string(),
        answer.get("defaultBranch").cloned().unwrap_or(Value::Null),
    );
    value.insert("baseBranch".to_string(), json!(base_branch));
    value.insert("branches".to_string(), Value::Array(listed_branches));
    value.insert(
        "recentBranches".to_string(),
        answer.get("recentBranches").cloned().unwrap_or(Value::Null),
    );
    // This folder's branches by git's own naming rules (`menus/folder_branch.rs` `menu`).
    value.insert(
        "folderBranches".to_string(),
        answer.get("folderBranches").cloned().unwrap_or(Value::Null),
    );
    value.insert("folderPrompt".to_string(), Value::Null);
    value.insert("worktrees".to_string(), Value::Array(worktree_list));
    value.insert("worktreeKey".to_string(), json!(worktree_key));
    value.insert("worktreeLabel".to_string(), json!(worktree_label));
    value.insert("busy".to_string(), json!(false));
    value.insert("status".to_string(), Value::Null);
    value.insert(
        "repos".to_string(),
        if mode == MODE_NEW {
            repos_part(answer, None, base_branch.as_deref())
        } else {
            Value::Null
        },
    );
    let mut value = Value::Object(value);
    value["where"] = where_part(&value);
    value["detail"] = detail_part(&value);
    Some(value)
}

/// The tray as the renderers draw it, or `None` when it is hidden.
///
/// `{mode, segments: [{mode, label}], currentBranch, baseBranch, branches, worktrees, worktreeKey,
/// worktreeLabel, busy, status: null | {state: "creating" | "failed" | "opened", label | message},
/// where, detail}`. `where` and `detail` are the breadcrumb's last two parts ([`where_part`],
/// [`detail_part`]); the renderers put the project and the computer before them.
pub fn tray(state: &ChatState) -> Option<Value> {
    let tray = &state.menus.draft_worktree;
    let answer = tray.answer.as_ref()?;
    let moving = moving(state);
    if !moving
        && (!is_draft(state) || box_picked(state) || has_sent(state) || waits_to_leave(state))
    {
        return None;
    }
    let available = answer.get("available").and_then(Value::as_bool) == Some(true);
    let movable = available || answer.get("movable").and_then(Value::as_bool) == Some(true);
    if !movable {
        return None;
    }
    // CDXC:Worktrees 2026-10-31 DECISION:
    // User (Q847): "we need to add picking the project and machine in the bar that we added today". The renderers put a project chip first in the tray whenever `movable`; picking from it moves the draft to that project and machine, and the chip is all the tray shows in a folder that is not a git checkout, which has nothing else to pick. A chat being moved into a worktree keeps it, disabled through `busy`.
    // SEE-ALSO: packages/gx-core/src/unified_sidebar/choices.rs (the choices), apps/desktop/src/app/native_chat/draft_project_picker.rs.
    let mode = if available {
        selected_mode(state, answer)
    } else {
        MODE_FOLDER.to_string()
    };
    let worktree_list = worktrees(answer);
    let mut segments = Vec::new();
    if available {
        segments.push(json!({ "mode": MODE_FOLDER, "label": "This folder" }));
        segments.push(json!({ "mode": MODE_NEW, "label": "New worktree" }));
    }
    if !worktree_list.is_empty() {
        segments.push(json!({ "mode": MODE_EXISTING, "label": "Existing" }));
    }
    if crate::menus::cloud_box::offered(answer) {
        segments.push(json!({
            "mode": MODE_CLOUD_BOX,
            "label": crate::menus::cloud_box::SEGMENT_LABEL,
            "icon": crate::menus::cloud_box::ICON,
        }));
    }
    let worktree_key = tray.worktree_key.clone().filter(|key| {
        worktree_list
            .iter()
            .any(|worktree| worktree.get("worktreeKey").and_then(Value::as_str) == Some(key))
    });
    let worktree_label = worktree_key.as_ref().and_then(|key| {
        worktree_list
            .iter()
            .find(|worktree| worktree.get("worktreeKey").and_then(Value::as_str) == Some(key))
            .and_then(|worktree| text(worktree, "name"))
    });
    let card = |label: &str, opening: bool| {
        if !tray.cloud_start {
            return setup_card(label, tray.move_steps.as_ref());
        }
        tray.cloud_box
            .as_ref()
            .map(|row| crate::menus::cloud_box::card(label, tray.message.as_deref(), row, opening))
            .unwrap_or(Value::Null)
    };
    let status = match &tray.status {
        Some(MoveStatus::Creating { label }) => {
            json!({ "state": "creating", "label": label, "card": card(label, false) })
        }
        Some(MoveStatus::Failed { message }) => json!({
            "state": "failed",
            "message": message,
            "card": if tray.cloud_start { Value::Null } else { card(message, false) },
        }),
        Some(MoveStatus::Opened) => json!({
            "state": "opened",
            "label": if tray.cloud_start { "Opening the chat on the box…" } else { "Opening the new chat…" },
            "card": if tray.cloud_start { card("Opening the chat on the box…", true) } else { Value::Null },
        }),
        None => Value::Null,
    };
    let mut value = Map::new();
    value.insert("mode".to_string(), json!(mode));
    value.insert("segments".to_string(), Value::Array(segments));
    value.insert(
        "projectName".to_string(),
        answer.get("projectName").cloned().unwrap_or(Value::Null),
    );
    // A worktree project's own name (gxserver's `worktreeName`): the where part names it.
    value.insert(
        "worktreeName".to_string(),
        answer.get("worktreeName").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "currentBranch".to_string(),
        answer.get("currentBranch").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "defaultBranch".to_string(),
        answer.get("defaultBranch").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "baseBranch".to_string(),
        json!(selected_base(state, answer)),
    );
    value.insert("branches".to_string(), Value::Array(branches(answer)));
    value.insert(
        "recentBranches".to_string(),
        answer.get("recentBranches").cloned().unwrap_or(Value::Null),
    );
    // This folder's branches by git's own naming rules (`menus/folder_branch.rs` `menu`).
    value.insert(
        "folderBranches".to_string(),
        answer.get("folderBranches").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "folderPrompt".to_string(),
        if mode == MODE_FOLDER && available {
            crate::menus::folder_branch::prompt(state)
        } else {
            Value::Null
        },
    );
    value.insert("worktrees".to_string(), Value::Array(worktree_list));
    value.insert("worktreeKey".to_string(), json!(worktree_key));
    value.insert("worktreeLabel".to_string(), json!(worktree_label));
    // The mode is this chat's own pick, not the project's remembered one: New worktree stays on when
    // the user aims the chat at another project (`draft_worktree_ask.rs`).
    value.insert("picked".to_string(), json!(tray.mode.is_some()));
    value.insert("busy".to_string(), json!(moving));
    value.insert(
        "repos".to_string(),
        if mode == MODE_NEW && !moving && tray.status.is_none() {
            repos_part(
                answer,
                tray.repos.as_ref(),
                selected_base(state, answer).as_deref(),
            )
        } else {
            Value::Null
        },
    );
    value.insert("status".to_string(), status);
    value.insert(
        "cloudBoxLine".to_string(),
        json!(crate::menus::cloud_box::choice_line(answer)),
    );
    if mode == MODE_CLOUD_BOX {
        if let Some(facts) = crate::menus::cloud_box::facts(answer) {
            let picked = crate::menus::cloud_box::resolved(state, facts);
            value.insert(
                "cloudBox".to_string(),
                json!({
                    "chip": crate::menus::cloud_box::chip(state, facts, &picked),
                    "menu": crate::menus::cloud_box::menu(state, facts, &picked),
                }),
            );
        }
    }
    let mut value = Value::Object(value);
    value["where"] = where_part(&value);
    value["detail"] = detail_part(&value);
    Some(value)
}

/*
CDXC:Worktrees 2026-11-04 DECISION:
User (Q1227 "D", note: "dont have a border around the breadcrumb ... make hovering over one of those items show the full text if it's truncated ... on narrow screen ... show the bread crumbs on 2 levels but they must be aligned well please like a grid"; Q1228 "Set 1"): the tray is one borderless breadcrumb, project › computer › where › detail, instead of chips and a 4-way switch that was 448px wide and ran off a narrow pane. Each part opens its own menu. The where menu lists the offered choices with the number keys 1 to 4 (Option+W opens it), and the detail is what the choice needs next: the folder's branch (only shown), a new worktree's base branch, the existing worktree, or the Cloud Box pick (Option+B opens it). The core builds both parts so the computer and the phone draw the same words, icons and menus.
SEE-ALSO: apps/desktop/src/app/native_chat/worktree_tray.rs and tray_layout.rs (the one-row or two-row grid), apps/mobile/app/src/chat/native/composer/WorktreeTray.tsx and trayLayout.ts.
*/

/// What a choice is called in the breadcrumb, in its menu, its glyph (the renderers'
/// `titlebar/<glyph>.svg` and the phone's `Glyph`) and its menu line.
fn choice_words(mode: &str, tray: &Value) -> (&'static str, &'static str, &'static str, String) {
    match mode {
        MODE_NEW => (
            "New worktree",
            "New worktree",
            "git-fork",
            format!(
                "Made when you send, from {}",
                text(tray, "baseBranch").unwrap_or_else(|| "main".to_string())
            ),
        ),
        MODE_EXISTING => {
            let count = tray
                .get("worktrees")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            (
                "Existing",
                "Existing worktree",
                "stack",
                format!(
                    "{count} worktree{} in this project",
                    if count == 1 { "" } else { "s" }
                ),
            )
        }
        MODE_CLOUD_BOX => (
            crate::menus::cloud_box::SEGMENT_LABEL,
            crate::menus::cloud_box::SEGMENT_LABEL,
            crate::menus::cloud_box::ICON,
            text(tray, "cloudBoxLine").unwrap_or_default(),
        ),
        _ => match text(tray, "worktreeName") {
            // The chat's project is a worktree: This folder is that worktree.
            Some(name) => (
                "This folder",
                "This worktree",
                "stack",
                match text(tray, "currentBranch") {
                    Some(branch) => format!("{name}, on {branch}"),
                    None => name,
                },
            ),
            None => (
                "This folder",
                "This folder",
                "folder-open",
                match text(tray, "currentBranch") {
                    Some(branch) => format!("The project's own checkout, on {branch}"),
                    None => "The project's own checkout".to_string(),
                },
            ),
        },
    }
}

/*
CDXC:Worktrees 2026-12-08 DECISION:
User (decision page "Worktrees: hard to find", picked "List worktrees under each project in the
picker", mockup "shortpoint › shortpoint-2 › releases/features/lm-connect"): a chat in a worktree
reads project › worktree › branch. The project part keeps the project's name (gxserver answers a
worktree project with its parent's name), the where part names the worktree in place of "This
folder" or "Existing", and the detail part shows that worktree's branch. Before, the project part
said the worktree's folder name, which the project picker did not list.
SEE-ALSO: server/src/server/worktree_ops/draft_worktree.rs (`worktreeName`),
packages/gx-core/src/unified_sidebar/choices.rs (`project_picker_rows`, the picker's worktree rows).
*/
/// What the where part says in the breadcrumb: the worktree the chat runs in, when it runs in one.
fn where_label(mode: &str, tray: &Value) -> Option<String> {
    match mode {
        MODE_EXISTING => text(tray, "worktreeLabel"),
        MODE_NEW | MODE_CLOUD_BOX => None,
        _ => text(tray, "worktreeName"),
    }
}

/// The breadcrumb's where part: `null` when there is nothing to choose (a folder that is not a
/// git checkout), else `{label, glyph, menu}`, the menu one row per offered choice with its number
/// key (`key`, shown as `detail`).
pub fn where_part(tray: &Value) -> Value {
    let Some(segments) = tray
        .get("segments")
        .and_then(Value::as_array)
        .filter(|segments| !segments.is_empty())
    else {
        return Value::Null;
    };
    let mode = text(tray, "mode").unwrap_or_else(|| MODE_FOLDER.to_string());
    let menu: Vec<Value> = segments
        .iter()
        .filter_map(|segment| text(segment, "mode"))
        .enumerate()
        .map(|(index, choice)| {
            let (_, label, glyph, description) = choice_words(&choice, tray);
            let key = (index + 1).to_string();
            json!({
                "label": label,
                "description": description,
                "glyph": glyph,
                "detail": key,
                "key": key,
                "checked": choice == mode,
                "command": { "type": "setDraftWorktree", "mode": choice },
            })
        })
        .collect();
    let (label, _, glyph, _) = choice_words(&mode, tray);
    let label = where_label(&mode, tray).unwrap_or_else(|| label.to_string());
    json!({ "label": label, "glyph": glyph, "menu": menu })
}

/// The breadcrumb's last part, what the choice on needs next, or `null`:
/// `{kind, label, glyph, prefix?, tooltip?, star?, placeholder?, menuTitle?, menuWidth?, menu}`.
/// `kind` is `folderBranch` (This folder's branch, with `create` for the search), `baseBranch`,
/// `worktree` or `cloudBox`. While a move runs or failed there is none: the status line says it.
/// The base branch list's order: the picked base first, then the default branch (its local
/// name, else its `origin/` one), then the rest in gxserver's order.
///
/// CDXC:Worktrees 2026-11-10 DECISION:
/// User: "wtf is this please fix!! make it have search also. should have logical limit on size and make placement of it better" about the base branch list. The coordinator's brief set its order: the current base first and marked, then the default branch, then the rest as before. Both renderers draw this order (the desktop's search card in draft_project_picker.rs, the phone's tray menu).
fn base_branch_order<'a>(
    branches: &'a [Value],
    base: &str,
    default: Option<&str>,
) -> Vec<&'a Value> {
    let name = |branch: &Value| {
        branch
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let default = default.and_then(|default| {
        [default.to_string(), format!("origin/{default}")]
            .into_iter()
            .find(|wanted| branches.iter().any(|branch| &name(branch) == wanted))
    });
    let rank = |branch: &Value| {
        let name = name(branch);
        if name == base {
            0
        } else if default.as_deref() == Some(name.as_str()) {
            1
        } else {
            2
        }
    };
    let mut ordered: Vec<&Value> = branches.iter().collect();
    // Stable, so the rest keep gxserver's order.
    ordered.sort_by_key(|branch| rank(branch));
    ordered
}

pub fn detail_part(tray: &Value) -> Value {
    if !tray.get("status").is_some_and(Value::is_null)
        || tray
            .get("segments")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        return Value::Null;
    }
    let list = |key: &str| {
        tray.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    match text(tray, "mode").as_deref() {
        Some(MODE_NEW) => {
            let base = text(tray, "baseBranch").unwrap_or_else(|| "main".to_string());
            let default = text(tray, "defaultBranch");
            let menu: Vec<Value> = base_branch_order(&list("branches"), &base, default.as_deref())
                .into_iter()
                .filter_map(|branch| {
                    let name = text(branch, "name")?;
                    let detail = if branch.get("current").and_then(Value::as_bool) == Some(true) {
                        "Current"
                    } else if default.as_deref() == Some(name.as_str()) {
                        "Default"
                    } else {
                        ""
                    };
                    Some(json!({
                        "label": name,
                        "detail": detail,
                        "checked": name == base,
                        "command": { "type": "setDraftWorktree", "baseBranch": name },
                    }))
                })
                .collect();
            json!({
                "kind": "baseBranch",
                "prefix": "from",
                "label": base,
                "glyph": "git-branch",
                "tooltip": format!("Base branch: {base}"),
                "menuTitle": "Start the worktree from",
                "menu": menu,
            })
        }
        Some(MODE_EXISTING) => {
            let key = text(tray, "worktreeKey");
            let worktrees = list("worktrees");
            let picked = worktrees
                .iter()
                .find(|worktree| text(worktree, "worktreeKey") == key && key.is_some());
            let menu: Vec<Value> = worktrees
                .iter()
                .filter_map(|worktree| {
                    let worktree_key = text(worktree, "worktreeKey")?;
                    Some(json!({
                        "label": worktree.get("name").cloned().unwrap_or(Value::Null),
                        "detail": worktree.get("branch").cloned().unwrap_or(Value::Null),
                        "checked": Some(&worktree_key) == key.as_ref(),
                        "command": { "type": "setDraftWorktree", "worktreeKey": worktree_key },
                    }))
                })
                .collect();
            let name = text(tray, "worktreeLabel").unwrap_or_else(|| "Pick a worktree".to_string());
            let branch = picked.and_then(|worktree| text(worktree, "branch"));
            let tooltip = match &branch {
                Some(branch) => format!("Worktree: {name}, on {branch}"),
                None => format!("Worktree: {name}"),
            };
            // The where part names the picked worktree, so this part shows its branch.
            let label = branch.unwrap_or(name);
            json!({
                "kind": "worktree",
                "label": label,
                "glyph": "git-branch",
                "tooltip": tooltip,
                "placeholder": picked.is_none(),
                "menuTitle": "Existing worktrees",
                "menu": menu,
            })
        }
        Some(MODE_CLOUD_BOX) => {
            let Some(cloud) = tray.get("cloudBox").filter(|cloud| cloud.is_object()) else {
                return Value::Null;
            };
            let label = cloud["chip"]
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or(crate::menus::cloud_box::SEGMENT_LABEL)
                .to_string();
            let star = cloud["chip"].get("star").and_then(Value::as_bool) == Some(true);
            json!({
                "kind": "cloudBox",
                "label": label,
                "glyph": if star { "star-filled" } else { crate::menus::cloud_box::ICON },
                "star": star,
                "tooltip": format!("Cloud Box: {label}"),
                "menuTitle": crate::menus::cloud_box::SEGMENT_LABEL,
                "menuWidth": 320,
                "menu": cloud.get("menu").cloned().unwrap_or(Value::Null),
            })
        }
        // This folder's branch: a menu that switches the folder (`menus/folder_branch.rs`).
        _ => {
            let menu = crate::menus::folder_branch::menu(tray);
            let current = text(tray, "currentBranch");
            if current.is_none() && menu.is_empty() {
                return Value::Null;
            }
            let label = current
                .clone()
                .unwrap_or_else(|| "Pick a branch".to_string());
            json!({
                "kind": "folderBranch",
                "label": label,
                "glyph": "git-branch",
                "tooltip": match &current {
                    Some(branch) => format!("This folder is on {branch}. Pick a branch to switch it"),
                    None => "Pick a branch for this folder".to_string(),
                },
                "placeholder": current.is_none(),
                "menuTitle": "Switch this folder to",
                "menu": menu,
                "create": crate::menus::folder_branch::create(tray),
            })
        }
    }
}

/// `{"type": "setDraftWorktree", "mode"?, "baseBranch"?, "worktreeKey"?}`: a pick on the tray,
/// remembered for the project (the mode, and a new worktree's base branch).
pub fn pick(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let Some(current) = tray(state) else {
        return Vec::new();
    };
    if current.get("busy").and_then(Value::as_bool) == Some(true) {
        return Vec::new();
    }
    if let Some(effects) = crate::menus::folder_branch::pick(state, action) {
        return effects;
    }
    // Any other pick on the bar settles a switch prompt (New worktree from that branch among them).
    state.menus.draft_worktree.folder_switch = None;
    let param = |key: &str| {
        action
            .param(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let tray_state = &mut state.menus.draft_worktree;
    let mut mode = text(&current, "mode").unwrap_or_else(|| MODE_FOLDER.to_string());
    if let Some(picked) = param("mode").filter(|picked| {
        current
            .get("segments")
            .and_then(Value::as_array)
            .is_some_and(|segments| {
                segments
                    .iter()
                    .any(|segment| segment.get("mode").and_then(Value::as_str) == Some(picked))
            })
    }) {
        mode = picked;
        tray_state.mode = Some(mode.clone());
    }
    if let Some(branch) = param("baseBranch") {
        tray_state.base_branch = Some(branch);
        mode = MODE_NEW.to_string();
        tray_state.mode = Some(mode.clone());
    }
    if let Some(key) = param("worktreeKey") {
        tray_state.worktree_key = Some(key);
        mode = MODE_EXISTING.to_string();
        tray_state.mode = Some(mode.clone());
    }
    if let Some(rel) = action.param("toggleRepo").and_then(Value::as_str) {
        let answer = tray_state.answer.clone().unwrap_or(Value::Null);
        let mut picked = picked_repos(tray_state.repos.as_ref(), &answer);
        match picked.iter().position(|pick| pick == rel) {
            Some(index) => {
                picked.remove(index);
            }
            None => picked.push(rel.to_string()),
        }
        tray_state.repos = Some(picked);
        mode = MODE_NEW.to_string();
        tray_state.mode = Some(mode.clone());
    }
    // A new pick clears the last failure's reason.
    tray_state.status = None;
    state.core.request_render();
    let mut effects = Vec::new();
    // Leaving Cloud Box while an agentbox place is picked moves the draft back to this computer.
    if mode != MODE_CLOUD_BOX && crate::menus::cloud_box::agentbox_picked(state).is_some() {
        effects.extend(crate::menus::run_location::switch_to(
            state,
            crate::menus::run_location::LOCAL_RUN_LOCATION,
        ));
    }
    effects.push(remember_effect(state, &mode));
    effects
}

/// The call that remembers the tray's choice: the mode for the project, a new worktree's base
/// branch, and the Cloud Box picks for the draft.
fn remember_effect(state: &mut ChatState, mode: &str) -> Effect {
    let mut remember = json!({ "mode": mode });
    if mode == MODE_NEW {
        if let Some(base) = tray(state).and_then(|tray| text(&tray, "baseBranch")) {
            remember["baseBranch"] = json!(base);
        }
    }
    if mode == MODE_CLOUD_BOX {
        if let Some(facts) = state
            .menus
            .draft_worktree
            .answer
            .as_ref()
            .and_then(crate::menus::cloud_box::facts)
        {
            let picked = crate::menus::cloud_box::resolved(state, facts);
            remember["cloudBox"] = crate::menus::cloud_box::start_picks(&picked);
        }
    }
    // Remembering is fire and forget: the answer re-reads the tray, which the pick already drew.
    let request_id = state.core.allocate_request_id();
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::DraftWorktree,
        params: Box::new(json!({ "remember": remember })),
    }
}

/// `{"type": "setDraftCloudBox", "provider"?, "snapshotId"?, "size"?, "reuseBoxId"?, "blank"?}`: a
/// pick in the Cloud Box picker. A `null` clears that pick (a new box instead of a reused one).
pub fn pick_cloud(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let Some(current) = tray(state) else {
        return Vec::new();
    };
    if current.get("busy").and_then(Value::as_bool) == Some(true) {
        return Vec::new();
    }
    let has = |key: &str| action.params.contains_key(key);
    let value = |key: &str| {
        action
            .param(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let picks = &mut state.menus.draft_worktree.cloud;
    if has("provider") {
        picks.provider = value("provider");
    }
    if has("snapshotId") {
        picks.snapshot_id = value("snapshotId");
    }
    if has("size") {
        picks.size = value("size");
    }
    if has("reuseBoxId") {
        picks.reuse_box_id = Some(value("reuseBoxId"));
    }
    if let Some(blank) = action.param("blank").and_then(Value::as_bool) {
        picks.blank = Some(blank);
    }
    let tray_state = &mut state.menus.draft_worktree;
    tray_state.mode = Some(MODE_CLOUD_BOX.to_string());
    tray_state.status = None;
    state.core.request_render();
    let mut effects = Vec::new();
    if crate::menus::cloud_box::agentbox_picked(state).is_some() {
        effects.extend(crate::menus::run_location::switch_to(
            state,
            crate::menus::run_location::LOCAL_RUN_LOCATION,
        ));
    }
    effects.push(remember_effect(state, MODE_CLOUD_BOX));
    effects
}

/// Whether the first message of this chat would move it into a worktree.
pub fn moves_on_send(state: &ChatState) -> bool {
    tray(state)
        .and_then(|current| text(&current, "mode"))
        .is_some_and(|mode| mode == MODE_NEW || mode == MODE_EXISTING)
}

/// The first message of a chat whose tray says a worktree: the move instead of an ordinary send.
/// `None` when the tray is hidden or says This folder, so the ordinary send goes ahead.
pub fn intercept_send(
    state: &mut ChatState,
    context: &ChatContext,
    text_to_send: &str,
    image_paths: &[String],
) -> Option<Vec<Effect>> {
    if let Some(reason) = crate::menus::draft_worktree_ask::refusal(state) {
        // What was sent after it comes back with it: alone it would start the chat, in a place the
        // user has not seen yet.
        let (later, mut effects) = crate::composer::unsend::take_all_back(state);
        let texts: Vec<String> = std::iter::once(text_to_send.to_string())
            .chain(later)
            .collect();
        state.menus.draft_worktree.message = Some(texts.join("\n"));
        effects.extend(give_back(state, reason.clone()));
        // No tray to say it on.
        if tray(state).is_none() {
            state.core.fail(reason, None);
        }
        return Some(effects);
    }
    let current = tray(state)?;
    let mode = text(&current, "mode")?;
    if mode == MODE_FOLDER {
        return None;
    }
    if mode == MODE_CLOUD_BOX {
        return intercept_cloud_send(state, &current, text_to_send, image_paths);
    }
    if current.get("busy").and_then(Value::as_bool) == Some(true) {
        // It goes the usual way, and gxserver puts it behind the first one.
        if state.menus.draft_worktree.takes_messages {
            return None;
        }
        // An older gxserver has one move at a time: the message goes straight back.
        return Some(vec![Effect::HostAction {
            action: "submissionFailed".to_string(),
            params: Box::new(json!({ "method": "send", "text": text_to_send })),
        }]);
    }
    state.menus.draft_worktree.message = Some(text_to_send.to_string());
    state.menus.draft_worktree.cloud_start = false;
    let worktree_key = text(&current, "worktreeKey");
    if mode == MODE_EXISTING && worktree_key.is_none() {
        return Some(give_back(
            state,
            "Pick an existing worktree first.".to_string(),
        ));
    }
    draw(state, context, text_to_send, image_paths);
    let base = text(&current, "baseBranch");
    let label = match (mode.as_str(), base.as_deref()) {
        (MODE_EXISTING, _) => format!(
            "Opening {}…",
            text(&current, "worktreeLabel").unwrap_or_else(|| "the worktree".to_string())
        ),
        (_, Some(base)) => format!("Creating a worktree from {base}…"),
        _ => "Creating a worktree…".to_string(),
    };
    let tray_state = &mut state.menus.draft_worktree;
    tray_state.status = Some(MoveStatus::Creating { label });
    tray_state.takes_messages = false;
    tray_state.first_row = None;
    tray_state.waited_reads = 0;
    tray_state.picked_up = true;
    tray_state.move_steps = None;
    let request_id = state.core.allocate_request_id();
    tray_state.start_request = Some(request_id);
    state.core.request_render();
    let mut start = json!({
        "mode": mode,
        "text": text_to_send,
        "imagePaths": image_paths,
        "holdsFirst": true,
    });
    if mode == MODE_NEW {
        start["baseBranch"] = json!(base);
        if let Some(picked) = current["repos"]
            .get("picked")
            .filter(|picked| picked.is_array())
        {
            start["repos"] = picked.clone();
        }
    } else {
        start["worktreeKey"] = json!(worktree_key);
    }
    Some(vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::DraftWorktree,
        params: Box::new(json!({ "start": start })),
    }])
}

/// The first message of a Cloud Box draft: gxserver keeps it, starts the box and the tray follows
/// its boot card. An agentbox place picked under More providers sends as always (its first send
/// starts that box, `server/src/session_chat_queue_runtime/box_first_send.rs`).
fn intercept_cloud_send(
    state: &mut ChatState,
    current: &Value,
    text_to_send: &str,
    image_paths: &[String],
) -> Option<Vec<Effect>> {
    if crate::menus::cloud_box::agentbox_picked(state).is_some() {
        return None;
    }
    if current.get("busy").and_then(Value::as_bool) == Some(true) {
        return Some(vec![Effect::HostAction {
            action: "submissionFailed".to_string(),
            params: Box::new(json!({ "method": "send", "text": text_to_send })),
        }]);
    }
    let facts = state
        .menus
        .draft_worktree
        .answer
        .as_ref()
        .and_then(crate::menus::cloud_box::facts)?
        .clone();
    let picked = crate::menus::cloud_box::resolved(state, &facts);
    state.menus.draft_worktree.message = Some(text_to_send.to_string());
    if let Some(reason) = crate::menus::cloud_box::refusal(&facts, &picked) {
        return Some(give_back(state, reason));
    }
    let label = crate::menus::cloud_box::start_label(&facts, &picked);
    let tray_state = &mut state.menus.draft_worktree;
    tray_state.status = Some(MoveStatus::Creating { label });
    tray_state.takes_messages = false;
    tray_state.first_row = None;
    tray_state.waited_reads = 0;
    tray_state.picked_up = true;
    tray_state.cloud_start = true;
    tray_state.cloud_box = None;
    let request_id = state.core.allocate_request_id();
    tray_state.start_request = Some(request_id);
    state.core.request_render();
    Some(vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::DraftWorktree,
        params: Box::new(json!({ "start": {
            "mode": MODE_CLOUD_BOX,
            "text": text_to_send,
            "imagePaths": image_paths,
            "cloudBox": crate::menus::cloud_box::start_picks(&picked),
        }})),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionKind;

    fn draft_state() -> ChatState {
        let mut state = ChatState::default();
        state.session.available_agents = Some(json!([]));
        state.core.controller_started = true;
        state
    }

    fn answered(state: &mut ChatState, remembered: Value) {
        state.menus.draft_worktree.read_done = true;
        state.menus.draft_worktree.answer = Some(json!({
            "available": true,
            "currentBranch": "main",
            "branches": [{"name": "main", "current": true}, {"name": "develop"}],
            "worktrees": [{"name": "Ghostex-old", "branch": "old", "worktreeKey": "k-old"}],
            "remembered": remembered,
            "move": null,
        }));
    }

    fn action(params: Value) -> UserAction {
        let mut action = UserAction::new(ActionKind::SetDraftWorktree);
        action.params = params.as_object().cloned().unwrap_or_default();
        action
    }

    fn sent_rpc(effects: &[Effect]) -> Option<(u64, Value)> {
        effects.iter().find_map(|effect| match effect {
            Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::DraftWorktree,
                params,
            } => Some((*request_id, (**params).clone())),
            _ => None,
        })
    }

    #[test]
    fn the_projects_remembered_choice_is_on_until_this_chat_picks() {
        let mut state = draft_state();
        answered(
            &mut state,
            json!({ "mode": "newWorktree", "baseBranch": "develop" }),
        );
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["mode"], MODE_NEW);
        assert_eq!(shown["baseBranch"], "develop");
        assert_eq!(shown["segments"].as_array().map(Vec::len), Some(3));

        let effects = pick(&mut state, &action(json!({ "mode": "folder" })));
        assert_eq!(tray(&state).expect("tray")["mode"], MODE_FOLDER);
        let (_, params) = sent_rpc(&effects).expect("remember call");
        assert_eq!(params, json!({ "remember": { "mode": "folder" } }));

        let effects = pick(&mut state, &action(json!({ "baseBranch": "main" })));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["mode"], MODE_NEW);
        assert_eq!(shown["baseBranch"], "main");
        let (_, params) = sent_rpc(&effects).expect("remember call");
        assert_eq!(
            params,
            json!({ "remember": { "mode": "newWorktree", "baseBranch": "main" } })
        );
    }

    #[test]
    fn the_breadcrumb_names_the_choice_and_numbers_its_menu() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "folder" }));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["where"]["label"], "This folder");
        let menu = shown["where"]["menu"].as_array().expect("where menu");
        let keys: Vec<_> = menu.iter().map(|row| row["key"].clone()).collect();
        assert_eq!(keys, vec![json!("1"), json!("2"), json!("3")]);
        assert_eq!(menu[0]["checked"], true);
        assert_eq!(
            menu[0]["description"],
            "The project's own checkout, on main"
        );
        assert_eq!(
            menu[1]["command"],
            json!({"type": "setDraftWorktree", "mode": "newWorktree"})
        );
        assert_eq!(menu[2]["label"], "Existing worktree");
        assert_eq!(menu[2]["description"], "1 worktree in this project");
        // This folder's branch opens the menu that switches the folder (Q3520).
        assert_eq!(shown["detail"]["kind"], "folderBranch");
        assert_eq!(shown["detail"]["label"], "main");
        assert!(shown["detail"]["menu"].is_array());

        let _ = pick(&mut state, &action(json!({ "mode": "newWorktree" })));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["where"]["label"], "New worktree");
        assert_eq!(shown["detail"]["kind"], "baseBranch");
        assert_eq!(shown["detail"]["prefix"], "from");
        assert_eq!(shown["detail"]["label"], "main");
        let branches = shown["detail"]["menu"].as_array().expect("branches");
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0]["detail"], "Current");
        assert_eq!(branches[0]["checked"], true);

        let _ = pick(&mut state, &action(json!({ "mode": "existingWorktree" })));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["where"]["label"], "Existing");
        assert_eq!(shown["detail"]["label"], "Pick a worktree");
        assert_eq!(shown["detail"]["placeholder"], true);
        let _ = pick(&mut state, &action(json!({ "worktreeKey": "k-old" })));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["where"]["label"], "Ghostex-old");
        assert_eq!(shown["detail"]["label"], "old");
        assert_eq!(shown["detail"]["placeholder"], false);
        assert_eq!(shown["detail"]["tooltip"], "Worktree: Ghostex-old, on old");
    }

    #[test]
    fn a_running_move_shows_no_detail_and_a_plain_folder_no_where() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "newWorktree" }));
        let _ = intercept_send(&mut state, &ChatContext::default(), "go", &[]).expect("the move");
        let shown = tray(&state).expect("tray");
        assert!(shown["where"].is_object());
        assert!(shown["detail"].is_null());

        let mut plain = draft_state();
        plain.menus.draft_worktree.read_done = true;
        plain.menus.draft_worktree.answer =
            Some(json!({ "available": false, "movable": true, "projectName": "notes" }));
        let shown = tray(&plain).expect("tray");
        assert!(shown["where"].is_null());
        assert!(shown["detail"].is_null());
    }

    #[test]
    fn a_remembered_base_branch_that_is_gone_falls_back_to_the_current_one() {
        let mut state = draft_state();
        answered(
            &mut state,
            json!({ "mode": "newWorktree", "baseBranch": "deleted" }),
        );
        assert_eq!(tray(&state).expect("tray")["baseBranch"], "main");
    }

    #[test]
    fn this_folder_sends_as_always_and_a_worktree_send_starts_the_move() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "folder" }));
        assert!(intercept_send(&mut state, &ChatContext::default(), "hello", &[]).is_none());

        let _ = pick(&mut state, &action(json!({ "mode": "newWorktree" })));
        let effects = intercept_send(
            &mut state,
            &ChatContext::default(),
            "SPX-1 fix it",
            &["/a.png".to_string()],
        )
        .expect("the move");
        let (_, params) = sent_rpc(&effects).expect("start call");
        assert_eq!(
            params,
            json!({ "start": {
                "mode": "newWorktree",
                "text": "SPX-1 fix it",
                "imagePaths": ["/a.png"],
                    "holdsFirst": true,
                "baseBranch": "main",
            }})
        );
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["busy"], true);
        assert_eq!(shown["status"]["state"], "creating");
        assert_eq!(shown["status"]["label"], "Creating a worktree from main…");
    }

    #[test]
    fn a_failure_gives_the_message_back_with_the_reason() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "newWorktree" }));
        let context = ChatContext::default();
        let effects =
            intercept_send(&mut state, &ChatContext::default(), "fix it", &[]).expect("the move");
        let (request_id, _) = sent_rpc(&effects).expect("start call");
        let effects = settle(
            &mut state,
            &Event::RpcSettled {
                request_id,
                outcome: Box::new(RpcOutcome::Ok {
                    result: json!({ "move": { "status": "creating", "label": "…" } }),
                }),
            },
            &context,
        );
        assert!(effects.is_empty());
        assert!(state.core.timers.is_armed(POLL_TIMER));
        state.menus.draft_worktree.poll_request = Some(99);
        let effects = settle(
            &mut state,
            &Event::RpcSettled {
                request_id: 99,
                outcome: Box::new(RpcOutcome::Ok {
                    result: json!({ "move": { "status": "failed", "message": "Worktree setup command failed." } }),
                }),
            },
            &context,
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::HostAction { action, params }
                if action == "submissionFailed" && params["text"] == "fix it"
        )));
        let shown = tray(&state).expect("tray");
        assert_eq!(shown["busy"], false);
        assert_eq!(shown["status"]["message"], "Worktree setup command failed.");
    }

    fn told(state: &mut ChatState, request_id: u64, status: Value) -> Vec<Effect> {
        settle(
            state,
            &Event::RpcSettled {
                request_id,
                outcome: Box::new(RpcOutcome::Ok {
                    result: json!({ "move": status }),
                }),
            },
            &ChatContext::default(),
        )
    }

    /// A chat whose first message makes its worktree, on a gxserver that takes later ones along.
    fn moving_state() -> ChatState {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "newWorktree" }));
        let effects =
            intercept_send(&mut state, &ChatContext::default(), "first", &[]).expect("the move");
        let (request_id, _) = sent_rpc(&effects).expect("start call");
        let creating = json!({ "status": "creating", "label": "…", "takesMessages": true });
        assert!(told(&mut state, request_id, creating).is_empty());
        state
    }

    #[test]
    fn a_message_sent_while_the_worktree_is_made_goes_out_and_says_so() {
        let mut state = moving_state();
        assert!(intercept_send(&mut state, &ChatContext::default(), "second", &[]).is_none());
        let mut call = json!({ "text": "second" });
        crate::menus::draft_worktree_along::mark(&state, &mut call);
        assert_eq!(call["withMove"], true);
        note_first_message(&mut state, true, &[]);
        assert!(!has_sent(&state), "a failed move still offers a worktree");

        // An older gxserver would give it to this draft's own agent.
        state.menus.draft_worktree.takes_messages = false;
        assert!(intercept_send(&mut state, &ChatContext::default(), "second", &[]).is_some());
    }

    #[test]
    fn a_failure_gives_later_messages_back_behind_the_first_one() {
        let mut state = moving_state();
        let rows = vec![
            json!({ "id": "q2", "text": "second", "startupSend": true, "paused": true }),
            json!({ "id": "q3", "text": "third", "startupSend": true, "paused": true }),
        ];
        *state.session.queue_prompts = Some(rows.clone());
        state.menus.draft_worktree.poll_request = Some(99);
        let failed = json!({ "status": "failed", "message": "No.", "takesMessages": true });
        let effects = told(&mut state, 99, failed);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::HostAction { action, params }
                if action == "submissionFailed" && params["text"] == "first\nsecond\nthird"
        )));
        let removed = effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::SendRpc {
                        method: ChatRpcMethod::RemoveSessionChatQueuedPrompt,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(removed, 2);
        // A queue gxserver sent before it removed them does not draw them again.
        crate::session::apply::apply_server_queue_versioned(&mut state, &rows, Some(7), true);
        assert_eq!(*state.session.queue_prompts, Some(Vec::new()));
        assert_eq!(tray(&state).expect("tray")["mode"], MODE_NEW);
    }

    /// A draft opened with `status` as its move and `rows` waiting in its queue.
    fn opened(status: Value, rows: Vec<Value>) -> (ChatState, Vec<Effect>) {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "newWorktree" }));
        state.menus.draft_worktree.answer.as_mut().expect("answer")["move"] = status;
        *state.session.queue_prompts = Some(rows);
        let effects =
            crate::menus::draft_worktree_along::pick_up(&mut state, &ChatContext::default());
        (state, effects)
    }

    #[test]
    fn a_draft_opened_later_follows_its_move_or_gives_the_messages_back() {
        let held = |id: &str, text: &str| json!({ "id": id, "text": text, "startupSend": true, "paused": true });
        let rows = vec![held("q1", "first"), held("q2", "second")];

        let creating = json!({ "status": "creating", "label": "…", "takesMessages": true });
        let (state, effects) = opened(creating, rows.clone());
        assert!(effects.is_empty());
        assert!(state.core.timers.is_armed(POLL_TIMER));
        assert_eq!(tray(&state).expect("tray")["busy"], true);

        let done = json!({
            "status": "done", "projectId": "P2", "sessionId": "S2", "takesMessages": true,
        });
        let (_, effects) = opened(done, Vec::new());
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::HostAction { action, params }
                if action == "openAgentSession" && params["sessionId"] == "S2"
        )));

        // A failed move, and one that ended with a restart of gxserver.
        let failed = json!({ "status": "failed", "message": "No.", "takesMessages": true });
        for ended in [failed.clone(), Value::Null] {
            let (mut state, effects) = opened(ended, rows.clone());
            assert!(effects.iter().any(|effect| matches!(
                effect,
                Effect::HostAction { action, params }
                    if action == "submissionFailed" && params["text"] == "first\nsecond"
            )));
            let again =
                crate::menus::draft_worktree_along::pick_up(&mut state, &ChatContext::default());
            assert!(again.is_empty());
        }
        let (_, effects) = opened(failed, Vec::new());
        assert!(effects.is_empty(), "it was given back before");
    }

    #[test]
    fn a_finished_move_waits_for_a_picture_and_then_takes_the_typed_text_along() {
        let mut state = moving_state();
        state.composer.text = "half a thought".to_string();
        state.composer.version = Some(crate::composer::queue::DraftVersion {
            draft_id: "d1".to_string(),
            revision: 4,
        });
        state.composer.pending_attachments = 1;
        state.menus.draft_worktree.poll_request = Some(98);
        let done = json!({
            "status": "done", "projectId": "P2", "sessionId": "S2", "takesMessages": true,
        });
        assert!(told(&mut state, 98, done.clone()).is_empty());
        assert!(state.core.timers.is_armed(POLL_TIMER));

        state.composer.pending_attachments = 0;
        state.menus.draft_worktree.poll_request = Some(99);
        let effects = told(&mut state, 99, done);
        let (_, finish) = sent_rpc(&effects).expect("finish call");
        assert_eq!(finish["finish"], true);
        assert_eq!(finish["typed"]["content"], "half a thought");
        assert_eq!(finish["typed"]["draftVersion"]["revision"], 4);
    }

    #[test]
    fn a_finished_move_opens_the_new_chat_and_closes_the_draft() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "existingWorktree" }));
        let _ = pick(&mut state, &action(json!({ "worktreeKey": "k-old" })));
        let effects =
            intercept_send(&mut state, &ChatContext::default(), "carry on", &[]).expect("the move");
        let (request_id, params) = sent_rpc(&effects).expect("start call");
        assert_eq!(params["start"]["worktreeKey"], "k-old");
        let effects = settle(
            &mut state,
            &Event::RpcSettled {
                request_id,
                outcome: Box::new(RpcOutcome::Ok {
                    result: json!({ "move": { "status": "done", "projectId": "P2", "sessionId": "S2" } }),
                }),
            },
            &ChatContext::default(),
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::HostAction { action, params }
                if action == "openAgentSession" && params["sessionId"] == "S2"
        )));
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::SendRpc { params, .. } if params["finish"] == true
        )));
    }

    #[test]
    fn a_draft_that_became_a_chat_of_its_own_keeps_what_is_sent_to_it_later() {
        let mut state = moving_state();
        state.menus.draft_worktree.poll_request = Some(99);
        let done = json!({
            "status": "done", "projectId": "P2", "sessionId": "S2", "takesMessages": true,
        });
        let effects = told(&mut state, 99, done);
        let (request_id, _) = sent_rpc(&effects).expect("finish call");
        assert!(moving(&state) && !state.pending.sends.is_empty());

        let finished = Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok {
                result: json!({ "closed": false, "ownChat": true }),
            }),
        };
        settle(&mut state, &finished, &ChatContext::default());

        assert!(!moving(&state) && state.pending.sends.is_empty() && tray(&state).is_none());
        let mut call = json!({ "text": "for this one" });
        crate::menus::draft_worktree_along::mark(&state, &mut call);
        assert_eq!(call.get("withMove"), None);
        assert!(intercept_send(&mut state, &ChatContext::default(), "x", &[]).is_none());
    }

    #[test]
    fn an_existing_worktree_must_be_picked_before_sending() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "existingWorktree" }));
        let effects =
            intercept_send(&mut state, &ChatContext::default(), "go", &[]).expect("refused");
        assert!(sent_rpc(&effects).is_none());
        assert_eq!(
            tray(&state).expect("tray")["status"]["message"],
            "Pick an existing worktree first."
        );
    }

    #[test]
    fn the_tray_goes_with_the_first_message_however_it_is_sent_and_never_comes_back() {
        // A draft that has sent nothing keeps it.
        let mut state = draft_state();
        answered(&mut state, json!({}));
        note_first_message(&mut state, false, &[]);
        assert!(tray(&state).is_some());

        // Enter, Tab to queue or Compact: the send itself, before any call answers.
        note_first_message(&mut state, true, &[]);
        assert!(tray(&state).is_none());
        // Still a draft (gxserver has not promoted it yet), and still gone.
        assert!(is_draft(&state));
        note_first_message(&mut state, false, &[]);
        assert!(tray(&state).is_none());

        // A form or question answer, or Send now: the call that carries it.
        for method in [
            ChatRpcMethod::AnswerSessionChatPrompt,
            ChatRpcMethod::SendSessionChatQueuedPrompt,
            ChatRpcMethod::QueueSessionChatPrompt,
            ChatRpcMethod::SendSessionChatMessage,
        ] {
            let mut state = draft_state();
            answered(&mut state, json!({}));
            note_first_message(
                &mut state,
                false,
                &[Effect::SendRpc {
                    request_id: 1,
                    method,
                    params: Box::new(json!({})),
                }],
            );
            assert!(tray(&state).is_none());
        }

        // A chat opened later, or on the phone, sees the session's queued or recorded message.
        let mut state = draft_state();
        answered(&mut state, json!({}));
        *state.session.queue_prompts = Some(vec![json!({ "id": "q1", "text": "hi" })]);
        assert!(tray(&state).is_none());
        let mut state = draft_state();
        answered(&mut state, json!({}));
        state.messages.list.push(
            serde_json::from_value(json!({
                "id": "m1",
                "role": "user",
                "blocks": [],
                "timestamp": null,
                "source": "transcript",
            }))
            .expect("a user row"),
        );
        assert!(tray(&state).is_none());
    }

    #[test]
    fn a_move_into_a_worktree_keeps_the_tray_for_its_progress_and_its_failure() {
        let mut state = draft_state();
        answered(&mut state, json!({ "mode": "newWorktree" }));
        let effects =
            intercept_send(&mut state, &ChatContext::default(), "fix it", &[]).expect("the move");
        note_first_message(&mut state, false, &effects);
        assert_eq!(
            tray(&state).expect("progress")["status"]["state"],
            "creating"
        );
        let _ = give_back(&mut state, "Worktree setup command failed.".to_string());
        assert_eq!(
            tray(&state).expect("the reason")["status"]["state"],
            "failed"
        );
    }

    #[test]
    fn no_tray_for_a_started_chat_or_a_folder_that_is_not_git() {
        let mut state = draft_state();
        answered(&mut state, json!({}));
        state.session.available_agents = None;
        assert!(tray(&state).is_none());
        let mut state = draft_state();
        state.menus.draft_worktree.answer = Some(json!({ "available": false }));
        assert!(tray(&state).is_none());
    }

    #[test]
    fn a_folder_that_is_not_git_keeps_the_tray_for_its_project_chip_and_sends_as_always() {
        let mut state = draft_state();
        state.menus.draft_worktree.answer = Some(json!({
            "available": false,
            "movable": true,
            "projectName": "notes",
            // Remembered from when the folder was a checkout: it can't apply now.
            "remembered": { "mode": MODE_NEW },
        }));
        let current = tray(&state).expect("the chip's tray");
        assert_eq!(current["projectName"], "notes");
        assert_eq!(current["mode"], MODE_FOLDER);
        assert_eq!(current["segments"], json!([]));
        assert!(intercept_send(&mut state, &ChatContext::default(), "hello", &[]).is_none());
    }

    #[test]
    fn a_git_folder_names_its_project_beside_the_choices() {
        let mut state = draft_state();
        answered(&mut state, json!({}));
        state
            .menus
            .draft_worktree
            .answer
            .as_mut()
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("projectName".to_string(), json!("acme"));
        let current = tray(&state).expect("the tray");
        assert_eq!(current["projectName"], "acme");
        assert!(current["segments"].as_array().unwrap().len() >= 2);
    }
}
