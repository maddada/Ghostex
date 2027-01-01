//! The where pill at the left end of the chat box's pill strip: the computer's icon, the project and
//! the branch of a running session (the computer's name only in its card since 2026-11-18, the
//! decision in apps/desktop/src/app/native_chat/where_pill.rs), a hover card with everything else about where it runs, and a click
//! that opens the same details, where a click on a value copies it and the Folder row opens it.
//!
//! gxserver on the session's machine reads the facts (`/api/readSessionWhere`,
//! server/src/session_where.rs); the computer's name is the one the host gave it
//! ([`crate::Event::ComputerChanged`], the name its computer tab shows), else the one that machine
//! answers with (`location.computer`, its host name). This
//! module reads once when the chat starts, again every [`POLL_MS`] while the chat is on screen,
//! and words the pill, the card (the project and computer as its header, then a row per other
//! fact) and its copy and folder buttons into the `wherePill` document key. A draft has none: its worktree tray
//! above the box says where it will run.
//!
//! CDXC:SessionChat 2026-11-17 DECISION:
//! User, from the where pill mockups: Q3781 H, the two-part pill ("I love the popup you show on hover in A", so hovering it shows A's card); Q3782 the pill always shows the project, the machine and the branch; Q3783 the card and the details show the project, machine, Cloud Box, branch, worktree, pull request, counts, folder, agent and terminal; Q3784 a click opens the details with actions (Copy branch and Open folder, no Move to another computer, superseded 2026-12-23: extras/chat_move.rs); Q3785 it sits at the left end of the pill strip. The phone is not part of this yet.
//! CDXC:SessionChat 2026-11-18 DECISION:
//! User, of the details' Copy branch and Open folder buttons: "remove the buttons at the bottom,
//! instead make clicking on different values there copy them also make folder have 2 buttons next to
//! it for copy path and open folder". No bottom actions: a click on a row copies its `copy` (the
//! branch, the changes, the whole folder path, the account as shown, the terminal), and the Folder
//! row carries `buttons`, Copy path and Open folder.
//! SEE-ALSO: server/src/session_where.rs (the read), apps/desktop/src/app/native_chat/where_pill.rs (the drawing).

use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The poll timer, held while the chat is hidden (`session/timers.rs`).
pub const WHERE_PILL_POLL: &str = "extras.wherePill";
/// How often a chat on screen reads again: the branch, the counts and the pull request move.
pub const POLL_MS: f64 = 30_000.0;
/// How soon a read that failed is tried again.
const RETRY_MS: f64 = 60_000.0;
/// How soon the facts are read once more after a branch move: gxserver answers the first read with
/// the branch at once and the lines changed it still had.
const CATCH_UP_MS: f64 = 4_000.0;
/// How often a look is asked again while its lines are still old. In a big repository an agent writes
/// in, each read takes long and the next one finds the folder changed again, so without an end the
/// app would start git for as long as the chat is on screen (GitHub #3524).
const LOOK_REPEATS: u8 = 3;

/// What the pill remembers between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WherePillState {
    /// The last answer of `/api/readSessionWhere`.
    pub data: Option<Value>,
    /// The read in flight; an answer to any other id is dropped.
    pub request: Option<u64>,
    /// The first read went out.
    pub started: bool,
    /// The session's gxserver is older than the read, so there is no pill and no more reads.
    pub unsupported: bool,
    /// The branch chip's picker (`extras/branch_picker.rs`).
    pub branches: crate::extras::branch_picker::BranchPickerState,
    /// The branch gxserver's frames said that the facts were read again for, so one move reads
    /// once.
    pub reread_for: Option<Option<String>>,
    /// The read in flight follows a branch move: the next one comes [`CATCH_UP_MS`] later, for the
    /// counts gxserver was still reading.
    pub catch_up: bool,
    /// Somebody looks at the card while a read without its counts is in flight.
    pub look: bool,
    /// The read in flight is for somebody who looks at the card.
    pub looked: bool,
    /// How often this look was asked again already ([`LOOK_REPEATS`]).
    pub look_repeats: u8,
}

/// The pill applies to this chat: a started chat over a running session, not a draft.
///
/// A coordinator before Start also gets the agent list a draft gets (`availableAgents`, so it
/// switches agent in place: CDXC:Drafts 2026-11-21 in server/src/agents/no_conversation.rs), but it
/// has no worktree tray to say where it runs, so it keeps its pill.
fn started(state: &ChatState) -> bool {
    state.core.controller_started
        && (state.session.available_agents.is_none()
            || crate::extras::coordinator_threads::is_coordinator(
                state.session.coordinator_threads.as_deref(),
            ))
}

fn linked_computer(state: &ChatState) -> Option<&crate::session::computer::SessionComputer> {
    state
        .session
        .computer
        .computer
        .as_ref()
        .filter(|pc| pc.session_only)
}

fn applies(state: &ChatState) -> bool {
    started(state) && linked_computer(state).is_none() && !state.extras.where_pill.unsupported
}

/// CDXC:Git 2026-12-30 DECISION:
/// User (Q4025, "i think we can reduce git checks a lot", their pick "Only what shows, keep the
/// numbers"): the line shows the project and the branch, which need no git. The changed files and
/// lines are only in its card, so a host that says when somebody looks at the card
/// (`counts_on_look`, the desktop) gets them read then. The phone doesn't say so yet and reads them
/// every time, as before.
fn read(state: &mut ChatState, request_id: u64) -> Effect {
    let looked = std::mem::take(&mut state.extras.where_pill.look);
    state.extras.where_pill.looked = looked;
    let params = if looked {
        json!({ "look": true })
    } else if !state.core.counts_on_look {
        json!({})
    } else {
        json!({ "counts": false })
    };
    state.extras.where_pill.request = Some(request_id);
    state.extras.where_pill.started = true;
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionWhere,
        params: Box::new(params),
    }
}

/// The first read, once the chat has started over a session, and a read as soon as gxserver's
/// frames say the folder is on another branch than the facts name (a switch from the chip, or a
/// `git switch` in a terminal: CDXC:Git 2026-11-30 in extras/branch_picker.rs).
pub fn read_if_due(state: &mut ChatState, next_request_id: impl FnOnce() -> u64) -> Option<Effect> {
    let pill = &state.extras.where_pill;
    if pill.request.is_some() || !applies(state) {
        return None;
    }
    if !pill.started {
        return Some(read(state, next_request_id()));
    }
    let data = pill.data.as_ref()?;
    let said = crate::extras::branch_picker::frame_branch(state)?;
    if said == text(data, "/git/branch") {
        state.extras.where_pill.reread_for = None;
        return None;
    }
    if pill.reread_for.as_ref() == Some(&said) {
        return None;
    }
    state.extras.where_pill.reread_for = Some(said);
    // Without the counts there is nothing to catch up on.
    state.extras.where_pill.catch_up = !state.core.counts_on_look;
    Some(read(state, next_request_id()))
}

/// The poll timer fired: read again.
pub fn settle_tick(state: &mut ChatState, next_request_id: impl FnOnce() -> u64) -> Vec<Effect> {
    if !state.core.timer_fired(WHERE_PILL_POLL)
        || state.extras.where_pill.request.is_some()
        || !applies(state)
    {
        return Vec::new();
    }
    vec![read(state, next_request_id())]
}

/// `answer`, with the last counts of its branch when it came without them: the card shows those until
/// somebody looks at it and new ones are read.
fn with_known_counts(answer: &Value, known: Option<&Value>) -> Value {
    let mut answer = answer.clone();
    if answer["git"]["countsLeftOut"] != true {
        return answer;
    }
    let known = known
        .filter(|known| known["folder"] == answer["folder"])
        .and_then(|known| known.get("git"))
        .filter(|git| git.is_object() && git["branch"] == answer["git"]["branch"]);
    if let Some(known) = known {
        answer["git"] = known.clone();
    }
    answer
}

/// Whether the lines in the answer to a look are still the old ones, so it is asked once more: the
/// read took gxserver too long (`fresh: false`), or it is one from before `look`, which hands out its
/// kept lines while it reads new ones and doesn't say so (that one is asked again once).
fn lines_still_old(answer: &Value, repeats: u8) -> bool {
    match answer["git"]["fresh"].as_bool() {
        Some(fresh) => !fresh && repeats < LOOK_REPEATS,
        None => answer["git"].is_object() && repeats == 0,
    }
}

/// An answer to the pill's read, or `None` when it was not the pill's.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    if state.extras.where_pill.request != Some(request_id) {
        return None;
    }
    state.core.claim_refusal();
    let pill = &mut state.extras.where_pill;
    pill.request = None;
    let delay = match outcome {
        RpcOutcome::Ok { result } => {
            let still_old =
                std::mem::take(&mut pill.looked) && lines_still_old(result, pill.look_repeats);
            let mut result = with_known_counts(result, pill.data.as_ref());
            if let Some(git) = result.get_mut("git").and_then(Value::as_object_mut) {
                git.remove("fresh");
            }
            if pill.data.as_ref() != Some(&result) {
                pill.data = Some(result);
                state.core.request_publish();
            }
            let catch_up = std::mem::take(&mut pill.catch_up);
            if pill.look {
                0.0
            } else if still_old {
                pill.look = true;
                pill.look_repeats += 1;
                CATCH_UP_MS
            } else if catch_up {
                CATCH_UP_MS
            } else {
                POLL_MS
            }
        }
        // An older gxserver has no `readSessionWhere` and refuses it without a sentence.
        RpcOutcome::Err { message, .. } if !message.chars().any(char::is_alphabetic) => {
            pill.unsupported = true;
            pill.data = None;
            state.core.request_publish();
            return Some(Vec::new());
        }
        // A read that failed keeps the facts it had and tries again later.
        RpcOutcome::Err { .. } => {
            if std::mem::take(&mut pill.looked) && pill.look_repeats < LOOK_REPEATS {
                pill.look = true;
                pill.look_repeats += 1;
            }
            RETRY_MS
        }
    };
    state
        .core
        .timers
        .arm(WHERE_PILL_POLL, context.now_ms, delay);
    Some(Vec::new())
}

/// The pill's clicks: `{type: "wherePill", do: "copy", row}` (a row's value), `{do: "copyPath"}`
/// and `{do: "openFolder", groupId}` (the Folder row's two buttons). Open folder
/// is the sidebar's own Open Folder on the session's project, whose sidebar group the renderer
/// names (`groupId`), because only the host knows the session's machine.
/// It is offered, and answered, only for a session on this computer: a folder on another
/// computer cannot be revealed in the local file manager.
/// The branch half's clicks are the picker's (`extras/branch_picker.rs`): `{do: "branches"}` reads
/// the list the chip opens, `{do: "switchBranch", folderBranch, remote?, create?}` is a row.
/// `{do: "move", ...}` is a row of the details' project or computer list (`extras/chat_move.rs`).
pub fn handle(
    state: &mut ChatState,
    action: &UserAction,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<Effect> {
    match action.param("do").and_then(Value::as_str) {
        Some("look") => {
            state.extras.where_pill.look = true;
            state.extras.where_pill.look_repeats = 0;
            // One in flight is followed by one with the counts (`settle_rpc`).
            if state.extras.where_pill.request.is_some() || !applies(state) {
                return Vec::new();
            }
            return vec![read(state, next_request_id())];
        }
        Some("branches") => {
            return crate::extras::branch_picker::read(state, next_request_id());
        }
        Some("switchBranch") => {
            return crate::extras::branch_picker::pick(state, action, next_request_id());
        }
        Some("move" | "moved" | "moveStopped") => {
            return crate::extras::chat_move::handle(state, action)
        }
        _ => {}
    }
    let Some(data) = state.extras.where_pill.data.as_ref() else {
        return Vec::new();
    };
    match action.param("do").and_then(Value::as_str) {
        // A row's value; the renderer says "Copied" beside it, so no toast.
        Some("copy") => {
            let id = action
                .param("row")
                .and_then(Value::as_str)
                .unwrap_or_default();
            document(state)["card"]["rows"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == id))
                .and_then(|row| row["copy"].as_str())
                .map(|copy| {
                    vec![Effect::Copy {
                        text: copy.to_string(),
                    }]
                })
                .unwrap_or_default()
        }
        Some("copyPath") => match text(data, "/folder") {
            Some(folder) => vec![Effect::Copy { text: folder }],
            None => Vec::new(),
        },
        // Only a session on this computer has the button, and a late click from a card that was
        // drawn before the session's computer changed does nothing either.
        Some("openFolder") if machine(state, data)["kind"] != "this" => Vec::new(),
        Some("openFolder") => {
            let group = action
                .param("groupId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|group| !group.is_empty());
            match group {
                Some(group) => vec![Effect::HostAction {
                    action: "openProjectFolder".to_string(),
                    params: Box::new(json!({ "groupId": group })),
                }],
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

fn text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn number(value: &Value, pointer: &str) -> Option<u64> {
    value.pointer(pointer).and_then(Value::as_u64)
}

/// `n thing` or `n things`.
fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One row of the card: an icon name, its label, its value and an optional muted detail.
///
/// A click on a row copies its `copy`, the value unless the caller sets another.
fn row(id: &str, icon: &str, label: &str, value: String, detail: Option<String>) -> Value {
    let mut row = Map::new();
    row.insert("copy".into(), json!(value));
    row.insert("id".into(), json!(id));
    row.insert("icon".into(), json!(icon));
    row.insert("label".into(), json!(label));
    row.insert("value".into(), json!(value));
    if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
        row.insert("detail".into(), json!(detail));
    }
    Value::Object(row)
}

/// A row whose value is not worth copying ("Not a git repository").
fn no_copy(mut row: Value) -> Value {
    if let Some(row) = row.as_object_mut() {
        row.remove("copy");
    }
    row
}

/// The computer the session runs on: `{kind, name, serverId}`. `kind` is `this`, `remote`,
/// `cloudBox` or `box`.
fn machine(state: &ChatState, data: &Value) -> Value {
    let computer = state.session.computer.computer.as_ref();
    let remote = computer.filter(|computer| computer.remote);
    let remote_name = remote
        .map(|computer| computer.name.trim().to_string())
        .filter(|name| !name.is_empty());
    let label = text(data, "/location/label");
    // The machine's own name for itself, and the one this app gave it.
    let answered = text(data, "/location/computer");
    let named = computer
        .map(|computer| computer.name.trim().to_string())
        .filter(|name| !name.is_empty());
    let (kind, name) = match data.pointer("/location/kind").and_then(Value::as_str) {
        Some("cloudBox") => ("cloudBox", "Cloud Box".to_string()),
        Some("box") => (
            "box",
            label
                .clone()
                .map_or_else(|| "A box".to_string(), |label| format!("{label} box")),
        ),
        _ if remote.is_some() => (
            "remote",
            remote_name
                .or(answered)
                .unwrap_or_else(|| "Another computer".to_string()),
        ),
        // CDXC:RemoteMachines 2026-11-19 DECISION:
        // User: "Do not say 'this computer' ever ... We need to say the name of the machine
        // always." The computer the app runs on is named like every other: its name (the host
        // name its computer tab shows) beside its icon, never "This computer".
        _ => (
            "this",
            answered.or(named).unwrap_or_else(|| "Local".to_string()),
        ),
    };
    json!({
        "kind": kind,
        "name": name,
        "provider": label,
        "serverId": remote.and_then(|computer| computer.server_id.clone()),
        "offline": remote.is_some_and(|computer| computer.offline),
    })
}

/// The `wherePill` value, or `null` while there is none (a draft, no answer yet, an older
/// gxserver).
pub fn document(state: &ChatState) -> Value {
    // CDXC:RemoteMachines 2026-12-21 DECISION: Linked chats keep the computer and screen
    // controls. The relay doesn't grant readSessionWhere, so use the session list and leave
    // unknown Git details out rather than claiming that the folder isn't a repository.
    // Neither is known on a chat's first moments: whether this is a draft, which has no pill, and
    // which computer it runs on, which the pill names (CDXC:SessionChat 2026-12-24 in
    // extras/saved_copy.rs). A chat with rows is no draft, whatever the read is still to say.
    let known = state.session.computer.computer.is_some()
        && (state.session.agent_fields_known || !state.messages.list.is_empty());
    if !known || !started(state) {
        return Value::Null;
    }
    let linked = linked_computer(state);
    let (data, project) = if let Some(computer) = linked {
        let project = computer.server_id.as_ref().and_then(|server| {
            let key = format!(
                "{server}:{}:{}",
                state.identity.project_id, state.identity.session_id
            );
            state
                .transcript_view
                .session_directory
                .iter()
                .find(|entry| entry.global_ref == key)
                .map(|entry| entry.project_name.as_str())
                .filter(|name| !name.is_empty())
        });
        (&Value::Null, project.unwrap_or(&computer.name).to_owned())
    } else {
        let Some(data) = state.extras.where_pill.data.as_ref() else {
            return Value::Null;
        };
        (
            data,
            text(data, "/project").unwrap_or_else(|| "This project".to_string()),
        )
    };
    let machine = machine(state, data);
    let machine_name = machine["name"].as_str().unwrap_or_default().to_string();
    let git = data.get("git").filter(|git| git.is_object());
    let read_branch = git.and_then(|git| text(git, "/branch"));
    // gxserver's frames follow the folder's branch within a second or two; the read is every
    // half minute.
    let branch = match crate::extras::branch_picker::shown_branch(state) {
        Some(shown) if git.is_some() => shown,
        _ => read_branch.clone(),
    };
    let worktree = data.get("worktree").filter(|worktree| worktree.is_object());
    // CDXC:Chief 2026-11-19 DECISION:
    // User, of an Ask Ghostex chat's pill and card reading "ghostex", "Not a git repository",
    // "~/.config/ghostex": a Main Hub session shows as Main Hub with its icon (gxserver names it,
    // server/src/session_details/environment.rs), with no Branch row when its folder is not a git
    // repository; the folder keeps its row for Copy path.
    let main_hub = data["mainHub"] == Value::Bool(true);

    // The card's header names the project and the computer, so no row repeats them.
    let mut rows = Vec::new();
    if machine["kind"] == "cloudBox" {
        rows.push(no_copy(row(
            "cloud",
            "cloud",
            "Runs in",
            "Cloud Box".to_string(),
            text(&machine, "/provider"),
        )));
    }
    if let Some(worktree) = worktree {
        rows.push(row(
            "worktree",
            "git-fork",
            "Worktree",
            text(worktree, "/name").unwrap_or_else(|| "A worktree".to_string()),
            text(worktree, "/parentProject").map(|parent| format!("of {parent}")),
        ));
    }
    match git {
        Some(git) => {
            let lines = match (number(git, "/additions"), number(git, "/deletions")) {
                // The lines were counted on the branch the read names.
                (Some(added), Some(removed)) if added + removed > 0 && branch == read_branch => {
                    Some(format!("+{added} \u{2212}{removed}"))
                }
                _ => None,
            };
            let line = row(
                "branch",
                "git-branch",
                "Branch",
                branch.clone().unwrap_or_else(|| "No branch".to_string()),
                lines,
            );
            rows.push(if branch.is_some() {
                line
            } else {
                no_copy(line)
            });
            let mut changes = Vec::new();
            if let Some(files) = number(git, "/changedFiles").filter(|files| *files > 0) {
                changes.push(format!("{} not committed", count(files, "file", "files")));
            }
            match (number(git, "/ahead"), number(git, "/behind")) {
                (Some(0), Some(0)) => changes.push("up to date".to_string()),
                (Some(ahead), Some(behind)) => {
                    if ahead > 0 {
                        changes.push(format!("{ahead} ahead"));
                    }
                    if behind > 0 {
                        changes.push(format!("{behind} behind"));
                    }
                }
                // Nothing is known of what was not read.
                _ if git["countsLeftOut"] == true => {}
                _ if branch.is_some() => changes.push("not pushed".to_string()),
                _ => {}
            }
            if !changes.is_empty() {
                let mut changes = changes.join(", ");
                if let Some(first) = changes.get(..1) {
                    changes = first.to_uppercase() + &changes[1..];
                }
                rows.push(row("counts", "git-commit", "Changes", changes, None));
            }
            if let Some(pull_request) = git.get("pullRequest").filter(|pr| pr.is_object()) {
                if let Some(number) = number(pull_request, "/number") {
                    let provider = text(pull_request, "/provider")
                        .as_deref()
                        .and_then(
                            ghostex_gx_protocol::git_provider::GitHostProvider::from_wire_name,
                        )
                        .or_else(|| {
                            text(pull_request, "/url").as_deref().and_then(
                                ghostex_gx_protocol::git_provider::detect_provider_from_pr_url,
                            )
                        })
                        .unwrap_or_default();
                    let terms = provider.terms();
                    let state_word = match text(pull_request, "/state").as_deref() {
                        Some("open") => "Open",
                        Some("draft") => "Draft",
                        Some("merged") => "Merged",
                        Some("closed") => "Closed",
                        _ => "",
                    };
                    rows.push(row(
                        "pullRequest",
                        "git-pull-request",
                        terms.singular_title,
                        format!("{}{number}", terms.number_prefix),
                        Some(state_word.to_string()),
                    ));
                }
            }
        }
        None if main_hub || linked.is_some() => {}
        None => rows.push(no_copy(row(
            "branch",
            "git-branch",
            "Branch",
            "Not a git repository".to_string(),
            None,
        ))),
    }
    let path = text(data, "/folder");
    if let Some(folder) = text(data, "/folderLabel").or_else(|| path.clone()) {
        let mut line = row("folder", "folder-open", "Folder", folder, None);
        // The whole path, not the `~/` label, is what a paste needs.
        if let Some(path) = &path {
            line["copy"] = json!(path);
            let mut buttons = vec![json!({
                "id": "copyPath",
                "icon": "copy",
                "label": "Copy path",
                "action": {"type": "wherePill", "do": "copyPath"},
            })];
            // CDXC:SessionChat 2026-11-18 DECISION:
            // User: Open folder should open the folder in the system's file manager, and a folder
            // on another computer cannot be revealed in this computer's Finder (the sidebar's
            // Open Folder sends a remote project to the Files panel instead). Chosen: the button
            // is only there for a session on this computer; Copy path stays everywhere.
            if machine["kind"] == "this" {
                buttons.push(json!({
                    "id": "openFolder",
                    "icon": "folder-open",
                    "label": "Open folder",
                    "action": {"type": "wherePill", "do": "openFolder"},
                }));
            }
            line["buttons"] = Value::Array(buttons);
        }
        rows.push(line);
    }
    let agent = crate::extras::welcome::chat_agent_name(
        state,
        text(data, "/agent")
            .or_else(|| state.session.agent.clone())
            .as_deref(),
    );
    if let Some(agent) = agent {
        // Hide account emails masks it here too, for a session on a computer whose own gxserver
        // does not hide them (server/src/session_where.rs masks there).
        let account = text(data, "/accountEmail")
            .or_else(|| text(data, "/account"))
            .map(|account| {
                crate::menus::native_accounts::account_text(
                    state.core.hide_account_emails,
                    &account,
                )
            });
        let mut line = row("agent", "user", "Agent", agent, account.clone());
        // The account, as shown, is what a click copies; the agent's name without one.
        if let Some(account) = account {
            line["copy"] = json!(account);
        }
        rows.push(line);
    }
    if let Some(terminal) = text(data, "/terminal") {
        rows.push(row("terminal", "terminal-2", "Terminal", terminal, None));
    }

    // The branch half opens the branch picker while gxserver offers it.
    let branch_menu = if git.is_some() {
        crate::extras::branch_picker::menu(state)
    } else {
        Value::Null
    };
    // Off a branch (a detached HEAD) the half stays while it can pick one, reading "No branch",
    // so the list can bring the folder back onto a branch (review of PR #934).
    let detached = branch.is_none() && branch_menu.is_object();
    let aria = match &branch {
        Some(branch) => format!("{project} on {machine_name}, branch {branch}"),
        None if detached => format!("{project} on {machine_name}, on no branch"),
        None => format!("{project} on {machine_name}"),
    };
    json!({
        "project": project,
        "mainHub": main_hub,
        "machine": machine,
        "branch": if detached { json!("No branch") } else { json!(branch) },
        "detached": detached,
        // The details' project and computer are lists that move the chat.
        "movable": crate::extras::chat_move::offered(state),
        "branchMenu": if branch.is_some() || detached { branch_menu } else { Value::Null },
        "worktree": worktree.is_some(),
        "ariaLabel": aria,
        "card": {
            // Main Hub's flower, else a folder.
            "icon": if main_hub { "mainHub" } else { "folder" },
            "title": project,
            "subtitle": if machine["offline"] == Value::Bool(true) {
                format!("{machine_name} \u{b7} offline")
            } else {
                machine_name.clone()
            },
            "rows": rows,
        },
    })
}
