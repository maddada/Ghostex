//! The branch picker on a started chat's branch chip (the right half of the where pill): the rows
//! it lists, the switch it asks gxserver for, and the card above the chat box when the switch has
//! to wait or did not go through.
//!
//! CDXC:Git 2026-11-30 DECISION:
//! User (issue #876, from a customer: "Clicking the branch chip in a running chat opens a branch
//! picker (like Option+B before the first message), and switching runs `git switch` for that
//! folder"; the design the user chose: "Clicking the branch chip in the chat opens the same branch
//! picker as Option+B. Checkout is guarded, like the Branch changed card with Switch back"): the
//! chip's rows are the new chat's branch menu (`menus/folder_branch.rs`: Recent, Local, Remote and
//! the search's Create row), read from gxserver each time the chip is pressed
//! (`/api/sessionBranch`, server/src/server/worktree_ops/session_branch.rs). A pick asks gxserver
//! to check the branch out in the chat's own folder. gxserver refuses while this chat's agent or
//! another chat is working there and asks first when the folder has uncommitted changes; each
//! answer is a card above the chat box in the shape of the Branch changed card
//! (`composerCards`, extras/composer_cards.rs), so the desktop, the web build and the phone draw
//! it with the code they have. The chip is only a button while gxserver says the folder can
//! switch (`branchSwitch` in the where read), so an older gxserver keeps a chip that only shows.
//! SEE-ALSO: extras/where_pill.rs (`branchMenu` in the `wherePill` document),
//! apps/desktop/src/app/native_chat/where_pill.rs (the chip and the list it opens).

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The card's id in `composerCards`.
pub const BRANCH_SWITCH_CARD: &str = "branchSwitch";

/// What the picker remembers in one chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BranchPickerState {
    /// gxserver's last list of the folder's branches (`/api/sessionBranch`).
    pub answer: Option<Value>,
    /// The list read in flight.
    pub read: Option<u64>,
    /// How many list reads were answered: a renderer that asked for the list opens it when this
    /// moves on.
    pub revision: u64,
    /// The switch in flight, or the last one that waits or failed: `{state, branch, request, ..}`
    /// with gxserver's `folderSwitch` facts.
    pub switch: Option<Value>,
    pub switch_request: Option<u64>,
    /// The branch a switch just landed on and the folder's branch gxserver's frames said then: the
    /// chip shows the new branch until the frames move on to it.
    pub landed: Option<(String, Option<Value>)>,
}

fn picker(state: &ChatState) -> &BranchPickerState {
    &state.extras.where_pill.branches
}

fn picker_mut(state: &mut ChatState) -> &mut BranchPickerState {
    &mut state.extras.where_pill.branches
}

/// gxserver said this chat's folder can switch branches from the chip.
pub fn offered(state: &ChatState) -> bool {
    state
        .extras
        .where_pill
        .data
        .as_ref()
        .is_some_and(|data| data["branchSwitch"] == true)
}

/// The folder's branch as gxserver's chat frames say it (`branchChange.folderBranch`): `None`
/// from a gxserver that does not send it, `Some(None)` off a branch.
pub fn frame_branch(state: &ChatState) -> Option<Option<String>> {
    let said = state.session.branch_change.as_ref()?.get("folderBranch")?;
    Some(
        said.as_str()
            .map(str::trim)
            .filter(|branch| !branch.is_empty())
            .map(str::to_string),
    )
}

fn frame_said(state: &ChatState) -> Option<Value> {
    state
        .session
        .branch_change
        .as_ref()
        .and_then(|change| change.get("folderBranch").cloned())
}

/// The branch the chip shows: the one a switch just landed on until the frames catch up, else the
/// frames' own; `None` when neither says (the where read's branch stands).
pub fn shown_branch(state: &ChatState) -> Option<Option<String>> {
    match &picker(state).landed {
        Some((branch, at)) if *at == frame_said(state) => Some(Some(branch.clone())),
        _ => frame_branch(state),
    }
}

fn rpc(request_id: u64, params: Value) -> Effect {
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SessionBranch,
        params: Box::new(params),
    }
}

/// `{type: "wherePill", do: "branches"}`: the chip was pressed, so the list is read again.
pub fn read(state: &mut ChatState, request_id: u64) -> Vec<Effect> {
    if !offered(state) || picker(state).read.is_some() {
        return Vec::new();
    }
    picker_mut(state).read = Some(request_id);
    state.core.request_publish();
    vec![rpc(request_id, json!({}))]
}

fn switch(state: &mut ChatState, request: Value, request_id: u64) -> Vec<Effect> {
    let branch = request["name"].as_str().unwrap_or_default().to_string();
    let picker = picker_mut(state);
    picker.switch = Some(json!({ "state": "switching", "branch": branch, "request": request }));
    picker.switch_request = Some(request_id);
    state.core.request_publish();
    vec![rpc(request_id, json!({ "switch": request }))]
}

/// `{type: "wherePill", do: "switchBranch", folderBranch, remote?, create?}`: a row of the list.
pub fn pick(state: &mut ChatState, action: &UserAction, request_id: u64) -> Vec<Effect> {
    let Some(branch) = action
        .param("folderBranch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
    else {
        return Vec::new();
    };
    if !offered(state) || picker(state).switch_request.is_some() {
        return Vec::new();
    }
    let flag = |key: &str| action.param(key).and_then(Value::as_bool) == Some(true);
    // The branch the folder is on already: nothing to switch.
    let current = picker(state)
        .answer
        .as_ref()
        .and_then(|answer| answer["currentBranch"].as_str());
    if current == Some(branch) && !flag("create") && !flag("remote") {
        return Vec::new();
    }
    let mut request = json!({ "name": branch });
    for key in ["remote", "create"] {
        if flag(key) {
            request[key] = json!(true);
        }
    }
    switch(state, request, request_id)
}

/// The card's buttons: `force` switches and takes the uncommitted changes along, `close` drops the
/// card.
pub fn card_action(state: &mut ChatState, step: &str, request_id: u64) -> Option<Effect> {
    match step {
        "force" => {
            let mut request = picker(state).switch.as_ref()?["request"].clone();
            if !request.is_object() || picker(state).switch_request.is_some() {
                return None;
            }
            request["force"] = json!(true);
            // The card stays up, busy, with the count it asked about.
            let changes = picker(state).switch.as_ref()?["changes"].clone();
            let effect = switch(state, request, request_id).into_iter().next();
            if let Some(switch) = picker_mut(state).switch.as_mut() {
                switch["changes"] = changes;
            }
            effect
        }
        "close" => {
            picker_mut(state).switch = None;
            state.core.request_publish();
            None
        }
        _ => None,
    }
}

fn failed(message: &str) -> Value {
    json!({ "state": "failed", "message": message })
}

/// An answer to the picker's read or switch, or `None` when it was neither.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let is_read = picker(state).read == Some(request_id);
    let is_switch = picker(state).switch_request == Some(request_id);
    if !is_read && !is_switch {
        return None;
    }
    state.core.claim_refusal();
    state.core.request_publish();
    let said = frame_said(state);
    let picker = picker_mut(state);
    let mut effects = Vec::new();
    if is_read {
        picker.read = None;
        picker.revision += 1;
        match outcome {
            RpcOutcome::Ok { result } => picker.answer = Some(result.clone()),
            RpcOutcome::Err { message, .. } => {
                picker.answer = None;
                effects.push(Effect::Toast {
                    level: "error".to_string(),
                    message: crate::session::error_card::failure_toast_message(
                        "Branches didn't load",
                        if message.chars().any(char::is_alphabetic) {
                            message.as_str()
                        } else {
                            ""
                        },
                    ),
                });
            }
        }
        return Some(effects);
    }
    picker.switch_request = None;
    let request = picker
        .switch
        .as_ref()
        .map(|switch| switch["request"].clone())
        .unwrap_or(Value::Null);
    let mut switch = match outcome {
        RpcOutcome::Ok { result } => {
            if result.get("available").is_some() {
                let mut answer = result.clone();
                if let Some(object) = answer.as_object_mut() {
                    object.remove("folderSwitch");
                }
                picker.answer = Some(answer);
            }
            result
                .get("folderSwitch")
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| failed(""))
        }
        // The call itself failed (the computer went away, an older gxserver): git never ran.
        RpcOutcome::Err { message, .. } => {
            let mut switch = failed(message);
            switch["unreached"] = json!(true);
            switch
        }
    };
    if switch["state"] == "done" {
        picker.switch = None;
        if let Some(branch) = switch["branch"].as_str() {
            picker.landed = Some((branch.to_string(), said));
        }
    } else {
        if switch["branch"].as_str().is_none_or(str::is_empty) {
            switch["branch"] = request["name"].clone();
        }
        switch["request"] = request;
        picker.switch = Some(switch);
    }
    Some(effects)
}

/// After every settle: a card about a branch the folder is on by now is dropped, and so is the
/// landed branch once the frames moved on.
pub fn settle(state: &mut ChatState) {
    let said = frame_said(state);
    let branch = frame_branch(state).flatten();
    let picker = picker_mut(state);
    if picker.landed.as_ref().is_some_and(|(_, at)| *at != said) {
        picker.landed = None;
    }
    let on_target = picker.switch_request.is_none()
        && picker.switch.as_ref().is_some_and(|switch| {
            let wanted = switch["branch"].as_str().unwrap_or_default();
            let local = if switch["request"]["remote"] == true {
                wanted.split_once('/').map_or(wanted, |(_, rest)| rest)
            } else {
                wanted
            };
            branch.as_deref() == Some(local)
        });
    if on_target {
        picker.switch = None;
    }
}

/// git's own reason as a sentence or two: its lines joined, without the `error:` and `fatal:`
/// marks, the closing "Aborting" and its `hint:` lines, which tell a terminal user which option or
/// setting to try.
fn git_reason(message: &str) -> String {
    message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != "Aborting" && !line.starts_with("hint:"))
        .map(|line| {
            ["error: ", "fatal: "]
                .iter()
                .find_map(|mark| line.strip_prefix(mark))
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn command(step: &str) -> Value {
    json!({ "type": "composerCard", "card": BRANCH_SWITCH_CARD, "do": step })
}

fn close() -> Value {
    json!({ "label": "Close", "command": command("close") })
}

/// The card above the chat box about a switch that waits or failed, in the `composerCards` shape.
pub fn card(state: &ChatState) -> Option<Value> {
    let picker = picker(state);
    let switch = picker.switch.as_ref()?;
    let branch = switch["branch"].as_str().unwrap_or_default();
    let busy = picker.switch_request.is_some();
    let mut card = match switch["state"].as_str() {
        // A first pick shows nothing while gxserver answers; a second go from the card keeps it up.
        Some("switching") if switch["request"]["force"] != true => return None,
        Some("switching") | Some("confirm") => {
            let changes = switch["changes"].as_u64().unwrap_or(0);
            let files = match changes {
                0 => "Files here have".to_string(),
                1 => "1 file here has".to_string(),
                n => format!("{n} files here have"),
            };
            json!({
                "title": "Uncommitted changes",
                "body": format!(
                    "{files} changes that are not committed. Switching to {branch} takes them along."
                ),
                "actions": [
                    { "id": "cancel", "label": "Cancel", "command": command("close") },
                    { "id": "force", "label": "Switch and take them", "primary": true, "command": command("force") },
                ],
            })
        }
        Some("blocked") if switch["own"] == true => json!({
            "title": "Agent is working",
            "body": format!(
                "The branch can't change while this chat's agent works. Switch to {branch} once it finishes."
            ),
            "close": close(),
            "actions": [],
        }),
        Some("blocked") => {
            let other = switch["session"].as_str().unwrap_or("Another chat");
            json!({
                "title": "Folder is in use",
                "body": format!(
                    "{other} is working in this folder. Switch to {branch} once it finishes."
                ),
                "close": close(),
                "actions": [],
            })
        }
        _ => {
            let reason = git_reason(switch["message"].as_str().unwrap_or_default());
            let current = picker
                .answer
                .as_ref()
                .and_then(|answer| answer["currentBranch"].as_str())
                .filter(|current| !current.is_empty());
            json!({
                "title": "Branch did not switch",
                "body": match current {
                    _ if switch["unreached"] == true => {
                        format!("The switch to {branch} did not go through.")
                    }
                    Some(current) => format!(
                        "Git refused the switch to {branch}. This folder is still on {current}."
                    ),
                    None => format!("Git refused the switch to {branch}."),
                },
                "error": if reason.is_empty() {
                    "Try again in a moment.".to_string()
                } else {
                    reason
                },
                "close": close(),
                "actions": [],
            })
        }
    };
    card["id"] = json!(BRANCH_SWITCH_CARD);
    card["tone"] = json!("info");
    card["icon"] = json!("git-branch");
    card["busy"] = json!(busy);
    if card.get("error").is_none() {
        card["error"] = json!("");
    }
    Some(card)
}

/// `wherePill.branchMenu`, or `null` while the chip only shows: `{loading, revision, busy, rows,
/// create}`. `rows` are the new chat's branch menu rows (`{label, detail, checked, section,
/// command}`), each `command` a `wherePill` action the renderer hands back as it is; `create` is
/// `{from, command}` for the search's "Create <name> from <from>", the typed name going into the
/// command's `folderBranch`.
pub fn menu(state: &ChatState) -> Value {
    if !offered(state) {
        return Value::Null;
    }
    let picker = picker(state);
    let retype = |mut command: Value| {
        command["type"] = json!("wherePill");
        command["do"] = json!("switchBranch");
        command
    };
    let (rows, create) = match picker.answer.as_ref() {
        Some(answer) => {
            let rows = crate::menus::folder_branch::menu(answer)
                .into_iter()
                .map(|mut row| {
                    row["command"] = retype(row["command"].take());
                    row
                })
                .collect::<Vec<_>>();
            let mut create = crate::menus::folder_branch::create(answer);
            if create.is_object() {
                create["command"] = retype(create["command"].take());
            }
            (rows, create)
        }
        None => (Vec::new(), Value::Null),
    };
    json!({
        "loading": picker.read.is_some(),
        "revision": picker.revision,
        "busy": picker.switch_request.is_some(),
        "rows": rows,
        "create": create,
    })
}
