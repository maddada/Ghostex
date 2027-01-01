//! A coordinator's threads' approval cards, relayed to its own chat (`coordinatorThreads.approvals`,
//! server/src/coordinators/relay.rs): drawn under the thread's "waiting for an answer" report, in
//! the Needs you pill's menu and on the board's Needs you row, with the thread's own buttons. A
//! click sends the answer the thread's card would send, for the thread's session, naming the card
//! (`relayedFrom`), so gxserver applies it only while that card is still the thread's.
//!
//! CDXC:Coordinators 2026-11-05 DECISION:
//! User: "can we also please bring up those blocks on the sub threads so i answer them here in the coordinator and u pick whatever i picked here instead of having to switch there??". They picked all three places (Q1291 "let's do A B C pls", Q1297 the board row's buttons), Connectors cards, Claude Code and Codex permissions and folder trust (Q1294), Always allow from here with its scope in the tooltip (Q1295), and a live card that says when it was answered in the thread, expired or moved on (Q1293). The card is built from the same prompt or screen notice the thread's chat draws, with the same answer functions (questions/terminal_prompts.rs), so the buttons and what they send match the thread's own card. Only a click here sends one: there is no CLI verb, and gxserver's CLI refuses `relayedFrom`.
//! SEE-ALSO: apps/desktop/src/app/native_chat/relayed_approval.rs (desktop and web), server/src/session_chat_send/answer_http.rs (the relayed lane).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

/// What this client knows of the relayed cards beyond the frames: answers in flight and sent,
/// and the last refusal per card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelayedApprovalsState {
    /// Answers in flight: RPC id to the card's key and the picked label.
    pub calls: BTreeMap<u64, (String, String)>,
    /// Those of [`RelayedApprovalsState::calls`] pressed with "In all chats".
    pub every_chat_calls: std::collections::BTreeSet<u64>,
    /// Answers gxserver applied, by card key, until a frame says the card ended.
    pub sent: BTreeMap<String, String>,
    /// The last refusal of each card, by key.
    pub errors: BTreeMap<String, String>,
    /// Open cards gxserver said are over ("Already allowed by Autopilot."), by key, with when each
    /// was asked: they show nowhere while a frame still lists them.
    pub over: BTreeMap<String, String>,
    /// A thread's chat: the newest "Approved from <coordinator>" answer seen, by its time and
    /// words, and until when its settled dock row shows (`extras::dock_approvals`).
    pub line_key: Option<String>,
    pub line_until: Option<f64>,
    /// Cards whose Autopilot line the user took back here ("Leave it"), by key, so the line
    /// goes before the next frame says so.
    pub autopilot_left: std::collections::BTreeSet<String>,
    /// Those "Leave it" calls in flight: RPC id to the card's key.
    pub autopilot_leave_calls: BTreeMap<u64, String>,
    /// Cards dismissed here (`true`) or brought back (`false`), by key (a secret request's is
    /// `secret:<id>`), until a frame says the same.
    pub dismissed: BTreeMap<String, bool>,
    /// Those calls in flight: RPC id to the card's key.
    pub dismiss_calls: BTreeMap<u64, String>,
}

/// The button of a card whose approval is answered only in the thread's terminal.
const OPEN_TERMINAL: &str = "Open terminal";

/// The line under every open card.
const ONLY_YOU: &str = "Only you can answer this";
/// The report text a waiting thread's report starts with (server/src/coordinators/brief.rs).
const WAITING_REPORT: &str = "Ghostex thread report: waiting for an answer.";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// One button of a relayed card: what it says, how it looks, its tooltip, and the answer it sends
/// (the thread's own).
pub(crate) struct Choice {
    pub(crate) label: String,
    tone: &'static str,
    tooltip: String,
    pub(crate) answer: Value,
}

pub(crate) fn tone_of(label: &str, first: bool) -> &'static str {
    let trimmed = label.trim_start();
    if trimmed.starts_with("No") || trimmed.starts_with("Deny") || trimmed.starts_with("Don't") {
        "deny"
    } else if first {
        "primary"
    } else {
        "secondary"
    }
}

/// The tooltip that names what a lasting choice changes (Q1295).
fn scope_tooltip(kind: &str, label: &str) -> String {
    let lower = label.to_lowercase();
    if kind == "connector" && label == "Always allow" {
        return "Allows this tool in this thread's workspace from now on, so its agents run it without asking. Change it in Settings > Connectors.".to_string();
    }
    if kind == "connector" && label == "Always allow everything in this app" {
        return "Allows this tool's whole app in this thread's workspace from now on. It still asks before it deletes, shares, sends, posts or spends money. Change it in Settings > Connectors.".to_string();
    }
    // A Ghostex command's card (server/src/ghostex_tools/card.rs); its text says what it covers.
    if kind == "connector" && label == "Always allow in this project" {
        return "Allows what the card says from every chat in this thread's project, from now on. `ghostex tools allowed` lists what you allowed, and `ghostex tools forget` takes it back.".to_string();
    }
    if lower.contains("don't ask again") || lower.contains("always") {
        return format!("{label}: applies to that thread's agent from now on, not just this once.");
    }
    if lower.contains("remember") {
        return "Trusts this project for every later session.".to_string();
    }
    String::new()
}

/// What a relayed account card is read with: the clock its reset times count from and whether
/// account emails are masked. The default (no clock) leaves the notice's own words.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CardView<'a> {
    /// The name of the coordinator's own computer, when this chat is open on another device. `None`
    /// at that computer, and in the full Inbox's list (headless.rs), which every device reads.
    pub(crate) away_from: Option<&'a str>,
    pub(crate) hide_account_emails: bool,
    pub(crate) now_ms: f64,
    pub(crate) utc_offset_minutes: i32,
    pub(crate) clock_format: crate::ClockFormat,
}

impl<'a> CardView<'a> {
    pub(crate) fn of(state: &'a ChatState, context: &crate::state::ChatContext) -> Self {
        Self {
            away_from: crate::session::computer::remote(state).map(|computer| computer.name.trim()),
            hide_account_emails: state.core.hide_account_emails,
            now_ms: context.now_ms,
            utc_offset_minutes: context.utc_offset_minutes,
            clock_format: context.clock_format,
        }
    }
}

/// An account or sign-in card's notice as the thread's own chat decorates it (its wait words, its
/// Wait, Turn on, Use and Stop), when the view has a clock.
fn decorated_notice(card: &Value, view: CardView) -> Value {
    let mut notice = card.get("notice").cloned().unwrap_or(Value::Null);
    if view.now_ms > 0.0 {
        if let Some(object) = notice.as_object_mut() {
            crate::questions::account_wait::decorate(
                object,
                view.hide_account_emails,
                view.now_ms,
                view.utc_offset_minutes,
                view.clock_format,
            );
        }
    }
    notice
}

/// What a usage limit's card is called ("Claude is out of room"), whatever the time.
pub(crate) fn account_title(card: &Value) -> String {
    let view = CardView {
        now_ms: 1.0,
        ..CardView::default()
    };
    body_in(card, view).1
}

/// The answers gxserver applies on a thread from its coordinator's chat (server/src/coordinators/
/// relay.rs `RELAYED_KINDS`); a menu item of any other kind is the thread's own chat's to draw.
fn relayed_answer(answer: &Value) -> bool {
    matches!(
        answer.get("kind").and_then(Value::as_str),
        Some(
            "continueWithModel"
                | "acknowledgeLimitWait"
                | "stopRecovery"
                | "resumeRecovery"
                | "accountUse"
                | "accountTurnOn"
                | "restartAgent"
                | "approval"
        )
    )
}

/// An answer that leaves its card open: a key pressed on a screen (the next one goes to the same
/// screen) or an account turned on (the card then offers it). gxserver's `NON_FINAL_KINDS`.
fn non_final(answer: &Value) -> bool {
    matches!(
        answer.get("kind").and_then(Value::as_str),
        Some("terminalKey" | "accountTurnOn")
    )
}

/// An account (usage limit) or sign-in card's buttons: what the thread's card answers itself
/// (its wait card's menu, else its actions), then "Use <account>" for the other saved accounts
/// gxserver listed (`switchTo`), the coordinator's Switch account; ending the wait comes last.
///
/// CDXC:Coordinators 2026-12-05 DECISION:
/// User (Q478): "switch account/wait needs to be on main coordinator also, same for the others, show them as pings on main coordinator and they apply on the workers, user shouldn't ever need to jump to worker". The thread's Switch account opens its own chat's account panel, which the coordinator's chat cannot aim at another session, so the relayed card offers each other saved account as its own button, answered as the account panel's switch (`accountUse`) on the thread.
fn account_choices(card: &Value, view: CardView) -> Vec<Choice> {
    let raw = decorated_notice(card, view);
    let notice = TerminalNotice::parse(Some(&raw)).unwrap_or_default();
    let mut out: Vec<Choice> = Vec::new();
    let push = |out: &mut Vec<Choice>, label: &str, answer: Value| {
        let label = label.trim();
        if label.is_empty() || out.iter().any(|choice| choice.label == label) {
            return;
        }
        out.push(Choice {
            tone: tone_of(label, out.is_empty()),
            tooltip: String::new(),
            label: label.to_string(),
            answer,
        });
    };
    // The rows the screen itself offers (Claude's "Stop and wait for limit to reset" / "Switch to
    // extra usage", a sign-in picker's methods), answered as the thread's card answers them.
    for choice in notice.visible_choices() {
        let label = crate::questions::notice_choices::without_key_hint(&choice.label).to_string();
        let answer = crate::questions::terminal_prompts::terminal_notice_choice_answer(
            Some(&notice),
            choice.index,
        );
        push(&mut out, &label, answer);
    }
    let menu = raw["actionMenu"]["items"].as_array().cloned();
    let decorated: Vec<Value> =
        menu.unwrap_or_else(|| raw["actions"].as_array().cloned().unwrap_or_default());
    for item in &decorated {
        let answer = item.get("answer").cloned().unwrap_or(Value::Null);
        if relayed_answer(&answer) {
            push(&mut out, text(item, "label"), answer);
            continue;
        }
        // The notice's own restarts (I reset it, continue; Sign in again; Try again) and keys
        // (Continue), as the thread's card sends them.
        if answer.is_null() {
            if let Some(action) = notice
                .actions
                .iter()
                .flatten()
                .find(|action| action.id == text(item, "id") && !action.id.is_empty())
            {
                if let Some(answer) =
                    crate::questions::terminal_prompts::terminal_notice_action_answer(
                        &notice, action,
                    )
                    .filter(relayed_answer)
                {
                    push(&mut out, &action.label, answer);
                }
            }
        }
    }
    for entry in card["switchTo"].as_array().into_iter().flatten() {
        let id = text(entry, "accountId");
        if id.is_empty()
            || out.iter().any(|choice| {
                choice.answer["kind"] == "accountUse" && choice.answer["accountId"] == id
            })
        {
            continue;
        }
        let name = text(entry, "name").trim();
        let name = if view.hide_account_emails {
            crate::menus::accounts_data::mask_account_text(name)
        } else {
            name.to_string()
        };
        push(
            &mut out,
            &format!("Use {name}"),
            json!({ "kind": "accountUse", "accountId": id }),
        );
    }
    // Stop and Cancel wait end the wait: last, after every way to keep going.
    let (ends, mut keep): (Vec<Choice>, Vec<Choice>) = out.into_iter().partition(|choice| {
        choice.answer["kind"] == "stopRecovery" || choice.answer["actionId"] == "dismissUsageLimit"
    });
    // Switch to the other agent (gxserver relay.rs `switch_agent_offer`): after a same-agent
    // model with room (Fable to Opus), ahead of the other accounts.
    if let Some(offer) = card["switchAgent"].as_object() {
        let label = offer
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let agent = offer
            .get("agentId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !label.trim().is_empty() && !agent.is_empty() {
            let at = keep
                .iter()
                .take_while(|choice| choice.answer["kind"] == "continueWithModel")
                .count();
            keep.insert(
                at,
                Choice {
                    label: format!("Switch to {}", label.trim()),
                    tone: "secondary",
                    tooltip: String::new(),
                    answer: json!({ "kind": "switchAgent", "agentId": agent }),
                },
            );
        }
    }
    keep.extend(ends);
    for choice in &mut keep {
        open_on_its_computer(card, view, choice);
    }
    for (index, choice) in keep.iter_mut().enumerate() {
        choice.tone = if choice.answer["kind"] == "stopRecovery" {
            "secondary"
        } else {
            tone_of(&choice.label, index == 0)
        };
    }
    keep
}

/// The answers a computer takes only from the user's own app, terminal or phone there, by the
/// notice action they come from (`persons_own` in server/src/session_chat_send/answer_http.rs).
fn persons_own(answer: &Value) -> bool {
    answer["kind"] == "restartAgent"
        && matches!(
            answer["actionId"].as_str(),
            Some(
                RECONNECT_ACCOUNT
                    | "signInAccount"
                    | "signInTerminal"
                    | "agentSignIn"
                    | "agentSignInCancel"
                    | "agentSignInOtherWay"
                    | "agentSignInRetry"
                    | "agentSignInOpenTerminal"
                    | "continueAfterVerification"
                    | "dismissAgentNote"
                    | "moveChatToItsProject"
                    | "leaveChatHere"
            )
        )
}

/// Sign in again (or Try again) on the card of a chat that runs on a saved account.
const RECONNECT_ACCOUNT: &str = "reconnectAccount";

/// Turns a button only the user may press on the thread's computer into one that opens the place
/// there where they press it: Settings > Accounts on the account that is signed out
/// (`openAccounts`), else the thread itself (`openThread`). Neither is sent to the thread
/// ([`answer`]). On the coordinator's own computer that is only Sign in again, seen from another
/// device: the sign-in would open in that computer's browser, where nobody sees it.
///
/// CDXC:Security 2026-12-27 WHY: a thread's computer refuses these presses from every other computer, because it cannot tell the user's click there from an agent's. So Sign in again on the card of a thread on another computer always answered "Only you can press this, on one of your own devices.", to the user too. Never loosen that check to make the button work: the user signs in from their own app, which that computer already knows.
/// SEE-ALSO: `persons_own` in server/src/session_chat_send/answer_http.rs.
fn open_on_its_computer(card: &Value, view: CardView, choice: &mut Choice) {
    if !persons_own(&choice.answer) {
        return;
    }
    let elsewhere = !text(card, "serverId").is_empty();
    if choice.answer["actionId"] != RECONNECT_ACCOUNT {
        if elsewhere {
            let computer = computer_of(card);
            choice.tooltip = format!("Opens the thread on {computer}, where you can press this.");
            choice.answer = json!({ "kind": OPEN_THREAD });
        }
        return;
    }
    let computer = match view.away_from {
        _ if elsewhere => computer_of(card),
        Some(own) if !reconnect_account(card).is_empty() => match own {
            "" => "its computer",
            name => name,
        },
        _ => return,
    };
    // True on every client: the browser version only says where to sign in.
    choice.tooltip = format!("You sign in to this account on {computer}.");
    choice.answer = json!({ "kind": OPEN_ACCOUNTS });
}

/// The saved account the card's Sign in again signs in to; empty from a gxserver that names none.
fn reconnect_account(card: &Value) -> &str {
    card["notice"]["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|action| action["id"] == RECONNECT_ACCOUNT)
        .map_or("", |action| text(action, "accountId"))
}

/// What the card's Sign in again opens, for the app that opens it: the account and the thread whose
/// computer keeps it, `serverId` empty for the coordinator's own. A chat asks its app for it
/// ([`answer`]). In the full Inbox the app takes the press itself, because its list is made without
/// knowing the device: it opens this for every computer but its own, and sends the rest as before.
/// SEE-ALSO: apps/desktop/src/app/gx_store/inbox/sign_in.rs, apps/mobile/app/src/accounts/relayedSignIn.ts.
fn sign_in_of(card: &Value, choice: &Choice) -> Option<Value> {
    let answer = &choice.answer;
    let own = answer["kind"] == "restartAgent"
        && answer["actionId"] == RECONNECT_ACCOUNT
        && !reconnect_account(card).is_empty();
    (own || answer["kind"] == OPEN_ACCOUNTS).then(|| {
        json!({
            "serverId": text(card, "serverId"),
            "projectId": text(card, "projectId"),
            "sessionId": text(card, "sessionId"),
            "computer": text(card, "computer"),
            "accountId": reconnect_account(card),
        })
    })
}

/// What an app says (title, words) when it is not connected to the computer whose Accounts Sign in
/// again opens.
pub fn sign_in_there(computer: &str) -> (String, String) {
    let computer = match computer.trim() {
        "" => "that computer",
        name => name,
    };
    (
        format!("Sign in on {computer}"),
        format!("This worker runs on {computer}, which isn't connected here. Connect to it, or sign in from Ghostex there."),
    )
}

/// The same in one line, on an item of the full Inbox.
pub fn sign_in_there_line(computer: &str) -> String {
    format!("{}, in Settings > Accounts.", sign_in_there(computer).0)
}

/// The answers that only open a place in this app: nothing is sent, and the card stays open.
const OPEN_TERMINAL_ANSWER: &str = "openTerminal";
const OPEN_ACCOUNTS: &str = "openAccounts";
const OPEN_THREAD: &str = "openThread";

fn only_opens(answer: &Value) -> bool {
    matches!(
        answer["kind"].as_str(),
        Some(OPEN_TERMINAL_ANSWER | OPEN_ACCOUNTS | OPEN_THREAD)
    )
}

/// The name of the other computer the card's thread runs on.
fn computer_of(card: &Value) -> &str {
    match text(card, "computer").trim() {
        "" => "its computer",
        name => name,
    }
}

/// A screen Ghostex cannot read as a question (`screen`): the keys its own card sends.
fn screen_choices() -> Vec<Choice> {
    crate::questions::terminal_picker::PASSTHROUGH_KEYS
        .iter()
        .map(|key| {
            let label = match *key {
                "enter" => "Enter",
                "escape" => "Esc",
                "up" => "\u{2191}",
                "down" => "\u{2193}",
                "left" => "\u{2190}",
                _ => "\u{2192}",
            };
            Choice {
                label: label.to_string(),
                tone: "secondary",
                tooltip: format!("Presses {label} in that thread's terminal."),
                answer: json!({ "kind": "terminalKey", "key": key }),
            }
        })
        .collect()
}

/// The card's buttons, in the thread card's order.
pub(crate) fn choices(card: &Value) -> Vec<Choice> {
    choices_in(card, CardView::default())
}

/// [`choices`], with an account card's wait words read at `view`'s clock.
pub(crate) fn choices_in(card: &Value, view: CardView) -> Vec<Choice> {
    let kind = text(card, "kind");
    if matches!(kind, "account" | "signIn") {
        return account_choices(card, view);
    }
    if kind == "screen" {
        return screen_choices();
    }
    let prompt = InteractivePrompt::parse(card.get("prompt"));
    let notice = TerminalNotice::parse(card.get("notice"));
    if kind == "connector" {
        let tool_use_id = prompt
            .as_ref()
            .and_then(InteractivePrompt::tool_use_id)
            .unwrap_or_default()
            .to_string();
        let options: Vec<(String, String)> = prompt
            .as_ref()
            .and_then(|prompt| prompt.questions().first())
            .map(|question| {
                question
                    .options
                    .iter()
                    .map(|option| {
                        (
                            option.label.clone(),
                            option.description.clone().unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        return options
            .into_iter()
            .enumerate()
            .map(|(index, (label, description))| Choice {
                tone: tone_of(&label, index == 0),
                // What the thread's own card says under the answer, else what it changes.
                tooltip: Some(description.trim())
                    .filter(|words| !words.is_empty())
                    .map_or_else(|| scope_tooltip(kind, &label), str::to_string),
                answer: json!({
                    "kind": "question",
                    "toolUseId": tool_use_id,
                    "selections": [{ "indices": [index] }],
                }),
                label,
            })
            .collect();
    }
    if let Some(notice) = notice.as_ref().filter(|notice| {
        !notice.visible_choices().is_empty()
            || notice.actions.as_ref().is_some_and(|a| !a.is_empty())
    }) {
        let mut out: Vec<Choice> = notice
            .visible_choices()
            .into_iter()
            .enumerate()
            .map(|(position, choice)| {
                let label =
                    crate::questions::notice_choices::without_key_hint(&choice.label).to_string();
                Choice {
                    tone: tone_of(&label, position == 0),
                    tooltip: scope_tooltip(kind, &label),
                    answer: crate::questions::terminal_prompts::terminal_notice_choice_answer(
                        Some(notice),
                        choice.index,
                    ),
                    label,
                }
            })
            .collect();
        for action in notice.actions.iter().flatten() {
            if !matches!(action.kind.as_str(), "sendKeys" | "trustAndRemember") {
                continue;
            }
            if let Some(answer) =
                crate::questions::terminal_prompts::terminal_notice_action_answer(notice, action)
            {
                out.push(Choice {
                    tone: tone_of(&action.label, false),
                    tooltip: scope_tooltip(kind, &action.label),
                    label: action.label.clone(),
                    answer,
                });
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    // A hook approval with no screen reading: the thread card's Allow and Deny. OMP's screen card
    // that leaves its approval to the terminal (a dialog that does not show what it asks) offers
    // none: gxserver refuses them there (CDXC:SessionChat 2026-11-25 in
    // server/src/session_chat_send/answer_http.rs). It offers Open terminal instead.
    //
    // CDXC:Coordinators 2026-12-05 DECISION:
    // User (Q503 on the step 2 page): "Card in the coordinator with Open terminal". The card shows what the thread's screen says and opens that thread's terminal in one click (`openTerminal`, answered by [`answer`] as a host action, never sent to the thread); the approval is still typed in the terminal, and no card sends keys for it (the 25 Nov rule stands).
    if notice
        .as_ref()
        .is_some_and(|notice| notice.passthrough && notice.kind == "ompInputBlocked")
    {
        return vec![Choice {
            label: OPEN_TERMINAL.to_string(),
            tone: "primary",
            tooltip: "Opens that thread's terminal, where you answer it.".to_string(),
            answer: json!({ "kind": OPEN_TERMINAL_ANSWER }),
        }];
    }
    if let Some(InteractivePrompt::Approval {
        tool,
        summary,
        tool_use_id,
        ..
    }) = prompt
    {
        // Allow and Deny both name the card they answer (its tool, summary and call), so gxserver
        // types neither into a newer request the thread shows by then (CDXC:SessionChat 2026-11-29
        // in server/src/session_chat_send/answer_http.rs).
        let mut shown = json!({ "kind": "approval", "promptTool": tool });
        if let Some(summary) = summary {
            shown["promptSummary"] = json!(summary);
        }
        if let Some(id) = tool_use_id {
            shown["toolUseId"] = json!(id);
        }
        let mut allow = shown.clone();
        allow["approvalSend"] = json!("1");
        let mut deny = shown;
        deny["approvalSend"] = json!("");
        return vec![
            Choice {
                label: "Allow".to_string(),
                tone: "primary",
                tooltip: String::new(),
                answer: allow,
            },
            Choice {
                label: "Deny".to_string(),
                tone: "deny",
                tooltip: String::new(),
                answer: deny,
            },
        ];
    }
    Vec::new()
}

/// The file path a permission prompt names (`permissionRequest.subject` when it is a path), empty
/// for commands or non-file approvals.
pub(crate) fn approval_path(card: &Value) -> String {
    card.get("notice")
        .and_then(|notice| notice.get("permissionRequest"))
        .and_then(|request| crate::questions::permission_card::presentation(request, ""))
        .and_then(|details| {
            details
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// What gxserver left out of a permission prompt's command ("12 more lines in the terminal") or
/// of a hook approval's summary, empty when it carried all of it.
pub(crate) fn approval_code_cut(card: &Value) -> String {
    card.get("notice")
        .and_then(|notice| notice.get("permissionRequest"))
        .and_then(|request| crate::questions::permission_card::presentation(request, ""))
        .and_then(|details| {
            details
                .get("codeCut")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| crate::questions::approval_text::server_cut_note(&approval_server_cut(card)))
        .unwrap_or_default()
}

/// Where gxserver cut or wrote into the code [`body`] gives (a permission panel's command, a
/// picker panel's `approvalCommand` or a hook approval's summary), so its lines are drawn as gaps.
/// Taken from the same choice [`body`] makes of the code, so a card never pairs one text with
/// another text's cut positions.
pub(crate) fn approval_server_cut(card: &Value) -> Vec<crate::questions::approval_text::ServerCut> {
    body_and_cut(card).1
}

/// The cuts of a picker card's `approvalCommand`, in the command as [`body`] trims it.
fn approval_command_cut(raw_notice: &Value) -> Vec<crate::questions::approval_text::ServerCut> {
    use crate::questions::approval_text::ServerCut;
    let command = text(raw_notice, "approvalCommand");
    let leading = command.chars().count() - command.trim_start().chars().count();
    ServerCut::shifted(&ServerCut::of_approval_command(raw_notice), leading)
}

/// The few words of a thread's permission card ("Doop: create components"), empty without any.
pub(crate) fn short_title(card: &Value) -> String {
    InteractivePrompt::parse(card.get("prompt"))
        .filter(InteractivePrompt::is_permission_card)
        .and_then(|prompt| {
            let title = prompt.questions().first()?.permission_title()?;
            Some(crate::questions::approval_text::plain_visible(title))
        })
        .unwrap_or_default()
}

/// What the card shows above its buttons: `(header, title, source, code, code label, reason)`.
pub(crate) fn body(card: &Value) -> (String, String, String, String, String, Value) {
    body_in(card, CardView::default())
}

/// [`body`], with an account card's wait words read at `view`'s clock. The screen waits relayed
/// since 2026-12-05 say what they are in their header: a usage limit, a sign-in, a question on
/// the thread's screen, or a screen Ghostex cannot read (drawn with its last lines).
pub(crate) fn body_in(card: &Value, view: CardView) -> CardBody {
    let kind = text(card, "kind");
    let header = match kind {
        "account" => "Usage limit",
        "signIn" => "Sign in",
        "dialog" => "Question on screen",
        "screen" => "Waiting on screen",
        _ => return body_and_cut(card).0,
    };
    let raw = if kind == "account" {
        decorated_notice(card, view)
    } else {
        card.get("notice").cloned().unwrap_or(Value::Null)
    };
    let notice = TerminalNotice::parse(Some(&raw)).unwrap_or_default();
    match kind {
        "dialog" => {
            let mut shown = body_and_cut(card).0;
            shown.0 = header.to_string();
            shown
        }
        "screen" => (
            header.to_string(),
            Some(notice.title.trim())
                .filter(|title| !title.is_empty())
                .unwrap_or("The thread's screen is waiting for a key")
                .to_string(),
            notice.detail.clone().unwrap_or_default(),
            crate::questions::terminal_picker::passthrough_screen(
                notice.screen_tail.as_deref().unwrap_or_default(),
            ),
            "Screen".to_string(),
            Value::Null,
        ),
        _ => (
            // Signed in on the thread's own computer, so the card names it.
            match text(card, "serverId") {
                "" => header.to_string(),
                _ if kind == "signIn" => format!("{header} on {}", computer_of(card)),
                _ => header.to_string(),
            },
            notice.title.clone(),
            notice.detail.clone().unwrap_or_default(),
            String::new(),
            String::new(),
            Value::Null,
        ),
    }
}

type CardBody = (String, String, String, String, String, Value);

/// [`body`] and where gxserver cut or wrote into its code ([`approval_server_cut`]).
fn body_and_cut(card: &Value) -> (CardBody, Vec<crate::questions::approval_text::ServerCut>) {
    use crate::questions::approval_text::ServerCut;
    let kind = text(card, "kind");
    let prompt = InteractivePrompt::parse(card.get("prompt"));
    let raw_notice = card.get("notice").cloned().unwrap_or(Value::Null);
    let notice = TerminalNotice::parse(card.get("notice"));
    match kind {
        "connector" => {
            let asked = prompt
                .as_ref()
                .and_then(|prompt| prompt.questions().first());
            // A safety check's card says it in its own words, with nothing to show as code.
            if let Some(asked) = asked.filter(|_| {
                crate::questions::model_switch::is_model_switch(
                    prompt.as_ref().and_then(InteractivePrompt::tool_use_id),
                )
            }) {
                return (
                    (
                        "Safety check".to_string(),
                        asked.header.clone().unwrap_or_default(),
                        asked.question.clone(),
                        String::new(),
                        String::new(),
                        Value::Null,
                    ),
                    Vec::new(),
                );
            }
            let question = asked
                .map(|question| question.question.clone())
                .unwrap_or_default();
            let (title, arguments) = match question.split_once("\n\n") {
                Some((title, rest)) => (title.trim().to_string(), rest.trim().to_string()),
                None => (question.trim().to_string(), String::new()),
            };
            // A Ghostex command's card has its own tool name (server/src/ghostex_tools/card.rs).
            let (source, code) = if asked.and_then(|question| question.tool_name.as_deref())
                == Some("ghostex_command_approval")
            {
                ("Ghostex's tools", "Command")
            } else {
                ("Connectors", "Arguments")
            };
            (
                (
                    "Needs your approval".to_string(),
                    title,
                    format!("{source} · Ghostex's card in that thread"),
                    arguments,
                    code.to_string(),
                    Value::Null,
                ),
                Vec::new(),
            )
        }
        "trust" => {
            let notice = notice.unwrap_or_default();
            (
                (
                    "Folder trust".to_string(),
                    notice.title.clone(),
                    notice.detail.clone().unwrap_or_default(),
                    String::new(),
                    String::new(),
                    Value::Null,
                ),
                Vec::new(),
            )
        }
        _ => {
            let request = raw_notice.get("permissionRequest");
            if let Some(details) = request.and_then(|request| {
                crate::questions::permission_card::presentation(
                    request,
                    notice
                        .as_ref()
                        .map(|n| n.title.as_str())
                        .unwrap_or_default(),
                )
            }) {
                let cut = request
                    .and_then(ServerCut::of_permission_content)
                    .into_iter()
                    .collect();
                return (
                    (
                        "Permission".to_string(),
                        text(&details, "title").to_string(),
                        text(&details, "source").to_string(),
                        text(&details, "code").to_string(),
                        "Command".to_string(),
                        details.get("reason").cloned().unwrap_or(Value::Null),
                    ),
                    cut,
                );
            }
            // A Codex dialog names its command from its `$ ` line to the next blank line (or is its
            // body, for an edit or a permission); a picker card in `approvalCommand`.
            let dialog_body = raw_notice["dialog"]["body"].as_str().unwrap_or_default();
            let (command, command_cut) = if dialog_body.trim().is_empty() {
                (
                    text(&raw_notice, "approvalCommand").trim().to_string(),
                    approval_command_cut(&raw_notice),
                )
            } else {
                (
                    crate::extras::dock_approvals::dialog_command(dialog_body),
                    Vec::new(),
                )
            };
            match (&notice, &prompt) {
                (Some(notice), _) if !notice.title.is_empty() => (
                    (
                        "Permission".to_string(),
                        notice.title.clone(),
                        notice.detail.clone().unwrap_or_default(),
                        command,
                        "Command".to_string(),
                        Value::Null,
                    ),
                    command_cut,
                ),
                (
                    _,
                    Some(InteractivePrompt::Approval {
                        tool,
                        summary,
                        reason,
                        ..
                    }),
                ) => (
                    (
                        "Permission".to_string(),
                        crate::questions::notice_tone::approval_title(
                            // An Any ACP agent's saved name (`agentName`, newer gxservers), else
                            // its id title-cased.
                            Some(text(card, "agentName").to_string())
                                .filter(|name| !name.is_empty())
                                .or_else(|| {
                                    crate::extras::welcome::welcome_agent_name(
                                        Some(text(card, "agent")).filter(|agent| !agent.is_empty()),
                                    )
                                })
                                .as_deref(),
                            tool,
                        ),
                        tool.clone(),
                        summary.clone().unwrap_or_default(),
                        "Command".to_string(),
                        reason
                            .as_deref()
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                            .map(|text| json!({ "tone": "warning", "text": text }))
                            .unwrap_or(Value::Null),
                    ),
                    card.get("prompt")
                        .and_then(ServerCut::of_summary)
                        .into_iter()
                        .collect(),
                ),
                _ => (
                    (
                        "Permission".to_string(),
                        "The thread is asking for permission".to_string(),
                        String::new(),
                        command,
                        "Command".to_string(),
                        Value::Null,
                    ),
                    command_cut,
                ),
            }
        }
    }
}

/// How the thread's "waiting for an answer" report row draws with this card: `full` (the report,
/// the card under it) while it waits, `line` (the card's one line in place of both) once the user
/// answered it here, `hidden` once it ended anywhere else.
///
/// CDXC:Coordinators 2026-11-08 DECISION:
/// User (Q1708 "Yes, remove them"): a relayed approval card disappears from the coordinator's chat (and the Needs you pill, its menu and the board) once it is answered or blocked anywhere other than here, and leaves no "Message from <thread>" row behind; one the user answered here collapses to one small line saying what they chose. The report row only carried the approval, so it goes with the card.
fn report_look(status: &str) -> &'static str {
    match status {
        "open" => "full",
        "answeredHere" | "dismissed" => "line",
        _ => "hidden",
    }
}

/// How an ended card reads: `(tone, bold lead, rest)`.
fn settled_words(card: &Value) -> (&'static str, String, String) {
    let answer = text(card, "answer");
    let denied = tone_of(answer, false) == "deny";
    match text(card, "status") {
        "answeredHere" => (
            if denied { "bad" } else { "good" },
            format!(
                "{} here.",
                if answer.is_empty() {
                    "Answered"
                } else {
                    answer
                }
            ),
            {
                // The words the thread's own line says (`audit_lines`): a pick is already quoted.
                let verb = audit_verb(answer);
                let line = format!(
                    "{verb} from {}",
                    match text(card, "answeredFrom") {
                        "" => "this chat",
                        from => from,
                    }
                );
                if verb.starts_with('\u{201c}') {
                    format!("The thread shows {line}.")
                } else {
                    format!("The thread shows \"{line}\".")
                }
            },
        ),
        "answeredInThread" => (
            if denied { "bad" } else { "good" },
            "Answered in the thread".to_string(),
            if answer.is_empty() {
                "Nothing left to do here.".to_string()
            } else {
                format!("{answer}. Nothing left to do here.")
            },
        ),
        "dismissed" => (
            "muted",
            "Discarded".to_string(),
            "Nothing was answered: the thread still waits, and its own chat still asks."
                .to_string(),
        ),
        "expired" => (
            "warn",
            "Expired.".to_string(),
            "Nobody answered within 30 minutes, so it didn't run.".to_string(),
        ),
        _ => (
            "muted",
            "The thread moved on.".to_string(),
            "It no longer asks this.".to_string(),
        ),
    }
}

/// The newest "waiting for an answer" report each thread sent this chat, by thread session id, so
/// its card is drawn under it.
fn report_anchors(state: &ChatState) -> BTreeMap<String, String> {
    let mut anchors = BTreeMap::new();
    for message in &state.messages.composed {
        if message.role != ghostex_gx_protocol::ChatRole::User {
            continue;
        }
        let words = crate::transcript::prose::prose_markdown(&message.blocks);
        if !words.contains(WAITING_REPORT) {
            continue;
        }
        let Some(inter) = crate::transcript::agent_message::parse_inter_agent_message(&words)
        else {
            continue;
        };
        if !inter.body.trim_start().starts_with(WAITING_REPORT) {
            continue;
        }
        // Its `Session ID`, else the last part of `Reply to: S90:P3lv0:G9a3b`.
        let session = Some(inter.session_id.trim())
            .filter(|session| !session.is_empty())
            .or_else(|| inter.reply_to.rsplit(':').next())
            .unwrap_or_default()
            .to_string();
        anchors.insert(session, message.id.clone());
    }
    anchors
}

/// Every relayed card gxserver lists: the approvals (`approvals`) and, since 2026-12-05, the other
/// screens a thread waits on (`relayedWaits`, kept apart so a core from before them never draws
/// them, CDXC:Coordinators 2026-12-05 in server/src/coordinators/panel.rs). Open ones first, oldest
/// asked first, then the ended ones, newest first, as gxserver orders each list.
pub(crate) fn relayed_cards(state: &ChatState) -> Vec<Value> {
    let over = &state.extras.relayed_approvals.over;
    let mut cards = listed_cards(state);
    cards.retain(|card| {
        text(card, "status") != "open"
            || over.get(text(card, "key")).map(String::as_str) != Some(text(card, "askedAt"))
    });
    cards
}

/// The thread a card came from, as Recent names it (`recent_menu`).
pub(super) fn thread_of(card: &Value) -> Value {
    json!({
        "serverId": text(card, "serverId"),
        "projectId": text(card, "projectId"),
        "sessionId": text(card, "sessionId"),
        "title": text(card, "title"),
    })
}

/// [`relayed_cards`] as gxserver lists them, with the ones it since said are over.
fn listed_cards(state: &ChatState) -> Vec<Value> {
    let Some(threads) = state.session.coordinator_threads.as_deref() else {
        return Vec::new();
    };
    let mut cards: Vec<Value> = ["approvals", "relayedWaits"]
        .into_iter()
        .filter_map(|field| threads.get(field).and_then(Value::as_array))
        .flatten()
        .cloned()
        .collect();
    // From here on a dismissed card is no open one: every count, row and button leaves it out.
    for card in &mut cards {
        if text(card, "status") == "open" && is_dismissed(state, card) {
            card["status"] = json!("dismissed");
            card["settledAt"] = card["dismissedAt"].clone();
        }
    }
    cards.sort_by(|left, right| {
        let open = |card: &Value| text(card, "status") == "open";
        open(right).cmp(&open(left)).then_with(|| {
            if open(left) {
                text(left, "askedAt").cmp(text(right, "askedAt"))
            } else {
                text(right, "settledAt").cmp(text(left, "settledAt"))
            }
        })
    });
    cards
}

/// Whether the user dismissed `card` (an open one, as gxserver sent it).
fn is_dismissed(state: &ChatState, card: &Value) -> bool {
    dismissed_here(state, text(card, "key")).unwrap_or_else(|| card["dismissedAt"].is_string())
}

/// What was last pressed here for the card `key`, until gxserver's frame says it too.
pub(crate) fn dismissed_here(state: &ChatState, key: &str) -> Option<bool> {
    let dismissed = &state.extras.relayed_approvals.dismissed;
    dismissed.get(key).copied()
}

/// The Dismiss of the card `key`, or what brings it back.
///
/// CDXC:Coordinators 2026-12-27 DECISION:
/// User, of a thread's usage limit card in this chat: "i need to have option to get rid of this
/// question in my transcript pls" and "pls allow me to dismiss etc". Every card a thread's wait puts
/// here (a usage limit, an approval, a plan, a sign-in, a question on its screen, a secret) has a
/// Dismiss: the × on the card and Dismiss in its row's menu. It answers nothing. The card leaves the
/// transcript, the Needs you pill, Pings and the counts on every client, and stays away until the
/// thread asks for something else. One quiet line under the thread's message, and its row in Recent,
/// bring it back. The thread's own chat keeps the card.
/// SEE-ALSO: server/src/coordinators/dismissed_cards.rs (what is kept, and until when).
pub(crate) fn dismiss_command(key: &str, dismissed: bool) -> Value {
    json!({ "type": "dismissThreadCard", "key": key, "dismissed": dismissed })
}

/// Whether the thread waits only on what was dismissed here: a card or a secret of it is away, and
/// nothing else of it is open.
pub(crate) fn thread_is_dismissed(state: &ChatState, project_id: &str, session_id: &str) -> bool {
    let Some(threads) = state.session.coordinator_threads.as_deref() else {
        return false;
    };
    let cards = ["approvals", "relayedWaits"]
        .into_iter()
        .filter_map(|field| threads.get(field).and_then(Value::as_array))
        .flatten()
        .filter(|card| {
            text(card, "status") == "open"
                && text(card, "sessionId") == session_id
                && text(card, "projectId") == project_id
        })
        .map(|card| is_dismissed(state, card));
    let secrets = crate::extras::secret_requests::thread_waits(state, project_id, session_id);
    let mut waits = cards.chain(secrets).peekable();
    waits.peek().is_some() && waits.all(|dismissed| dismissed)
}

/// `dismissThreadCard {key, dismissed}`: puts the card away in this chat for every client, or brings
/// it back. Nothing is sent to its thread.
pub fn dismiss(state: &mut ChatState, action: &UserAction, request_id: u64) -> Option<Effect> {
    let key = action.param("key").and_then(Value::as_str)?.to_string();
    let dismiss = action.param("dismissed") != Some(&Value::Bool(false));
    let now = match key.strip_prefix(crate::extras::secret_requests::ROW_KEY) {
        Some(id) => crate::extras::secret_requests::dismissed(state, id)?,
        None => {
            let card = relayed_cards(state).into_iter().find(|card| {
                text(card, "key") == key
                    && matches!(text(card, "status"), "open" | "dismissed")
                    && card["canDismiss"] == true
            })?;
            text(&card, "status") == "dismissed"
        }
    };
    let local = &mut state.extras.relayed_approvals;
    let answering =
        local.calls.values().any(|(pending, _)| *pending == key) || local.sent.contains_key(&key);
    if now == dismiss || answering {
        return None;
    }
    local.dismissed.insert(key.clone(), dismiss);
    local.dismiss_calls.insert(request_id, key.clone());
    state.core.request_publish();
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(json!({
            "kind": "dismissCard",
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "key": key,
            "dismissed": dismiss,
        })),
    })
}

/// Takes the answer to [`dismiss`]: refused, the card is as it was and a notice says why. `None`
/// when `request_id` is not one.
fn settle_dismiss(
    state: &mut ChatState,
    request_id: u64,
    refused: Option<String>,
) -> Option<Vec<Effect>> {
    let local = &mut state.extras.relayed_approvals;
    let key = local.dismiss_calls.remove(&request_id)?;
    let Some(message) = refused else {
        return Some(Vec::new());
    };
    local.dismissed.remove(&key);
    state.core.request_publish();
    let message = match message.trim() {
        "" => "Could not discard it. Try again.".to_string(),
        message => message.to_string(),
    };
    Some(vec![Effect::Toast {
        level: "error".to_string(),
        message,
    }])
}

/// Forgets the presses of [`dismiss`] that gxserver's frames now say too, and those of cards that
/// are gone. A frame from before a press never brings its card back for a moment.
pub(crate) fn forget_dismissals(state: &mut ChatState) {
    if state.extras.relayed_approvals.dismissed.is_empty() {
        return;
    }
    let mut sent: BTreeMap<String, bool> = BTreeMap::new();
    if let Some(threads) = state.session.coordinator_threads.as_deref() {
        for card in ["approvals", "relayedWaits"]
            .into_iter()
            .filter_map(|field| threads.get(field).and_then(Value::as_array))
            .flatten()
            .filter(|card| text(card, "status") == "open")
        {
            sent.insert(
                text(card, "key").to_string(),
                card["dismissedAt"].is_string(),
            );
        }
    }
    sent.extend(crate::extras::secret_requests::sent_dismissals(state));
    let local = &mut state.extras.relayed_approvals;
    let in_flight: std::collections::BTreeSet<String> =
        local.dismiss_calls.values().cloned().collect();
    local.dismissed.retain(|key, dismissed| {
        in_flight.contains(key) || sent.get(key).is_some_and(|sent| sent != dismissed)
    });
}

/// The cards, open ones first: `[{ key, projectId, sessionId, threadTitle, kind, status, header,
/// title, source, code, codePreview, codeMore, codeLabel, reason, choices: [{ label, tone,
/// tooltip, hint, signIn? }], answerRows, keyed, note, busy, error, settledTone, settledLead, settledText, settledDetail, settledTime, anchorId }]`.
pub fn project(state: &ChatState, context: &crate::state::ChatContext) -> Value {
    let view = CardView::of(state, context);
    let cards = relayed_cards(state);
    if cards.is_empty() {
        return json!([]);
    }
    let local = &state.extras.relayed_approvals;
    let anchors = report_anchors(state);
    // The number keys answer one card, the one that waited longest (`relayed_cards`' order).
    let keyed = cards
        .iter()
        .find(|card| {
            text(card, "status") == "open"
                && !local.sent.contains_key(text(card, "key"))
                && answer_rows(card)
        })
        .map(|card| text(card, "key").to_string())
        .unwrap_or_default();
    let cards: Vec<Value> = cards
        .iter()
        .filter(|card| !text(card, "key").is_empty())
        .map(|card| {
            let key = text(card, "key");
            let mut status = text(card, "status").to_string();
            let mut answer = text(card, "answer").to_string();
            // An answer gxserver applied reads as answered here until the frame catches up.
            if status == "open" {
                if let Some(label) = local.sent.get(key) {
                    status = "answeredHere".to_string();
                    answer = label.clone();
                }
            }
            let mut shown = card.clone();
            shown["status"] = json!(status);
            shown["answer"] = json!(answer);
            let (header, title, source, code, code_label, reason) = body_in(card, view);
            let path = approval_path(card);
            // A connector's arguments are never shortened: each field is part of what is asked,
            // and gxserver already shortens long values field by field
            // (server/src/connectors/agent/calls.rs `card_input`).
            let code_display = (!code.is_empty()).then(|| {
                crate::questions::approval_text::inspect_cut(
                    &code,
                    text(card, "kind") != "connector",
                    &approval_server_cut(card),
                )
            });
            let code_cut = approval_code_cut(card);
            let path_display =
                (!path.is_empty()).then(|| crate::questions::approval_text::inspect(&path, false));
            let plain = crate::questions::plain_step::of_card(card);
            let title = plain
                .as_ref()
                .and_then(crate::questions::plain_step::title)
                .unwrap_or(title);
            let title_display = crate::questions::approval_text::inspect_prose(&title);
            let reason_text = text(&reason, "text");
            let reason_display = (!reason_text.is_empty())
                .then(|| crate::questions::approval_text::inspect_prose(reason_text));
            let code_preview = code_display.as_ref().and_then(|display| {
                if display.short.is_some() {
                    Some(display.preview_text.clone())
                } else if display.has_hidden {
                    Some(display.full_text.clone())
                } else {
                    None
                }
            });
            let code_more = code_display
                .as_ref()
                .filter(|display| display.omitted_chars > 0)
                .map(|display| {
                    format!(
                        "{} hidden",
                        ghostex_gx_protocol::plural(
                            display.omitted_chars as u64,
                            "character",
                            "characters",
                        )
                    )
                });
            let code_more_rows = code_display
                .as_ref()
                .map_or(0, |display| display.omitted_chars);
            let busy = local.calls.values().any(|(pending, _)| pending == key);
            // Autopilot's line on the thread's card (extras/autopilot_card.rs), while it is open.
            // "Only you can answer this" goes while it shows: Autopilot may answer it too.
            let autopilot = (status == "open" && !local.autopilot_left.contains(key))
                .then(|| {
                    crate::extras::autopilot_card::relayed_line(
                        card,
                        context,
                        text(card, "projectId"),
                        text(card, "sessionId"),
                        key,
                    )
                })
                .flatten();
            let choices = choices_in(card, view);
            let (settled_tone, settled_lead, settled_text) = if status == "open" {
                ("", String::new(), String::new())
            } else {
                settled_words(&shown)
            };
            // CDXC:SessionChat 2026-12-20 DECISION: Show what was allowed and for which
            // thread on the answered row, with the same local clock as its neighbours.
            let thread = crate::questions::approval_text::plain_visible_prose(text(card, "title"));
            let settled_detail = if status == "open" {
                String::new()
            } else {
                [thread.trim(), title_display.preview_text.trim()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .replace(['\n', '\r'], " ")
            };
            let settled_time = crate::jstime::parse_iso_millis_utc(text(card, "settledAt"))
                .map(|at| crate::transcript::message_time::clock_label(at as i64, context))
                .unwrap_or_default();
            let mut shown = json!({
                "key": key,
                "projectId": text(card, "projectId"),
                "sessionId": text(card, "sessionId"),
                // Drawn as plain strings (the card's detail line, a tooltip), so their markers
                // are written into them.
                "threadTitle": thread,
                "globalRef": text(card, "globalRef"),
                "kind": text(card, "kind"),
                "status": status,
                "open": status == "open",
                "header": header,
                "title": title,
                "titleDisplay": title_display.has_hidden.then_some(title_display),
                "source": crate::questions::approval_text::plain_visible(&source),
                "path": (!path.is_empty()).then_some(path),
                "pathDisplay": path_display,
                "code": code,
                "codeDisplay": code_display,
                "codePreview": code_preview,
                "codeMore": code_more,
                "codeMoreRows": code_more_rows,
                // gxserver's own cut of the command, said under it whatever the card shortened.
                "codeCut": (!code_cut.is_empty()).then_some(code_cut),
                "report": report_look(&status),
                "codeLabel": code_label,
                "reason": reason,
                "reasonDisplay": reason_display.filter(|d| d.has_hidden),
                // When Claude Code blocks it by itself (server/src/session_chat_claude_permission.rs).
                "autoBlockAt": card["notice"]["autoBlockAt"].clone(),
                "choices": choices
                    .iter()
                    .map(|choice| {
                        let mut shown = json!({
                            "label": crate::questions::approval_text::plain_visible(&choice.label),
                            "tone": choice.tone,
                            "tooltip": crate::questions::approval_text::plain_visible(&choice.tooltip),
                            "hint": choice_hint(card, choice),
                        });
                        if let Some(sign_in) = sign_in_of(card, choice) {
                            shown["signIn"] = sign_in;
                        }
                        // The wait goes on after it (a screen that takes two keys), so a card of
                        // its own stays open for the next one.
                        if non_final(&choice.answer) {
                            shown["staysOpen"] = json!(true);
                        }
                        shown
                    })
                    .collect::<Vec<_>>(),
                // A usage limit's ways out are drawn as one pick list with Continue
                // (`pick_list`); older renderers ignore it and draw the buttons.
                "pickList": pick_list(card, &choices),
                "answerRows": answer_rows(card) && !choices.is_empty(),
                "keyed": status == "open" && key == keyed,
                "note": if autopilot.is_some() { "" } else { ONLY_YOU },
                "autopilot": autopilot,
                "busy": busy,
                "error": local.errors.get(key).cloned().unwrap_or_default(),
                "settledDetail": settled_detail,
                "settledTime": settled_time,
                "settledTone": settled_tone,
                "settledLead": crate::questions::approval_text::plain_visible(&settled_lead),
                "settledText": crate::questions::approval_text::plain_visible(&settled_text),
                "settledAt": text(card, "settledAt"),
                "askedAt": text(card, "askedAt"),
                "anchorId": anchors.get(text(card, "sessionId")).cloned().unwrap_or_default(),
            });
            // The command folded under its plain words; `code` stays for apps from before.
            if let Some(plain) = plain.as_ref() {
                let code = text(&shown, "code").to_string();
                let cuts = approval_server_cut(card);
                shown["step"] =
                    crate::questions::plain_step::block(plain, &code, &cuts, &approval_code_cut(card));
            }
            // Which level asked, and "Stop asking in that chat" (questions/approval_why.rs).
            if status == "open" && !busy {
                if let Some(why) = crate::questions::approval_why::relayed(state, card) {
                    shown["approvalWhy"] = why;
                }
            }
            // The ×, and the way back on the quiet line it leaves ([`dismiss_command`]).
            if status == "open" && card["canDismiss"] == true && !busy {
                shown["dismiss"] = dismiss_command(key, true);
            } else if status == "dismissed" {
                shown["restore"] =
                    json!({ "label": "Show again", "command": dismiss_command(key, false) });
            }
            shown
        })
        .collect();
    Value::Array(cards)
}

/// Whether a card's choices are drawn as one pick list with a Continue button: a usage limit
/// with more than one way out.
///
/// CDXC:Coordinators 2026-12-09 DECISION: User, picking D ("Pick, then Continue", Q1073) on the
/// "Usage limit card: 4 options" page: a usage limit's ways out (switch to the other agent, another
/// account, wait, stop) are rows with a short line each, the first one picked, and one Continue
/// button acts; "change the width to be wider so that it's better looking on mobile screens".
/// SEE-ALSO: apps/desktop/src/app/native_chat/relayed_approval.rs, apps/mobile/app/src/chat/native/cards/RelayedApprovalCard.tsx, server/src/coordinators/relay.rs (`switch_agent_offer`).
fn pick_list(card: &Value, choices: &[Choice]) -> bool {
    text(card, "kind") == "account" && choices.len() > 1
}

/// Whether a card's answers are rows, each with its number and what it covers under it, as the
/// thread's own card has them. A usage limit has its pick list, a sign-in its buttons and a screen
/// Ghostex cannot read its keys.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User, of a worker's approval in the Inbox: "i'm not seeing these approval cards like the one you're showing me on my pings/blockers ... i just see approval red one ... coordinator somehow just shows me simplified thingy please fix this". The card that opens from the Inbox, Catch up, the Needs you menu, the thread's report and the phone all show the whole card: what is asked, its command or arguments, and every answer with what it covers. The Inbox's row only says what is asked (CDXC:Inbox 2026-12-26 in `notice_rows`).
/// SEE-ALSO: apps/desktop/src/app/native_chat/relayed_answers.rs, apps/mobile/app/src/chat/native/cards/ApprovalAnswers.tsx.
fn answer_rows(card: &Value) -> bool {
    !matches!(text(card, "kind"), "account" | "signIn" | "screen")
}

/// The short line under a pick-list row or an answer row: what the choice does.
fn choice_hint(card: &Value, choice: &Choice) -> String {
    if answer_rows(card) {
        return choice.tooltip.clone();
    }
    if text(card, "kind") != "account" {
        return String::new();
    }
    let agent = match card["notice"]["accountWait"]["provider"].as_str() {
        Some("claude") => "Claude",
        Some("codex") => "Codex",
        _ => "",
    };
    let label = choice.label.to_lowercase();
    match choice.answer["kind"].as_str().unwrap_or_default() {
        // A thread on another computer goes on in a new one there.
        "switchAgent"
            if card["switchAgent"]["inPlace"] == true && text(card, "serverId").is_empty() =>
        {
            "Same thread, with everything said so far".to_string()
        }
        "switchAgent" => format!(
            "A new {} thread picks up the work done so far",
            card["switchAgent"]["label"].as_str().unwrap_or("agent")
        ),
        "continueWithModel" => "Same thread, on a model that has room".to_string(),
        "accountUse" if agent.is_empty() => "Moves this thread to that account".to_string(),
        "accountUse" => format!("Moves this thread to another {agent} account"),
        "accountTurnOn" if agent.is_empty() => "Turns that account back on here".to_string(),
        "accountTurnOn" => format!("Turns that {agent} account back on here"),
        "acknowledgeLimitWait" => "Continues by itself when the limit resets".to_string(),
        "stopRecovery" if label.contains("myself") => String::new(),
        "stopRecovery" => "You continue it yourself".to_string(),
        "resumeRecovery" => "Tries again now".to_string(),
        _ => String::new(),
    }
}

/// How many cards wait on the user, which the Needs you pill counts: open, and not snoozed.
fn open_count(state: &ChatState, projected: &Value, now_ms: i64) -> usize {
    let snoozed = |card: &Value| {
        let (project, session) = (text(card, "projectId"), text(card, "sessionId"));
        crate::extras::row_snooze::thread_is_snoozed(state, project, session, now_ms)
    };
    (projected.as_array().into_iter().flatten())
        .filter(|card| card["open"] == true && !snoozed(card))
        .count()
}

/// The Needs you pill: shown while a relayed card waits, red like the sidebar's approval dot.
///
/// CDXC:Coordinators 2026-12-05 DECISION:
/// User (Q505 on the step 2 page): rename the red "Approvals" pill above the chat box to "Needs you", since it also counts usage limits, sign-ins and questions on a thread's screen. Its id stays `approvals` (`APPROVALS_PILL`), which the hosts and the phone key on.
pub fn pill(
    state: &ChatState,
    projected: &Value,
    now_ms: i64,
) -> Option<crate::document::ChatPill> {
    let open = open_count(state, projected, now_ms);
    (open > 0).then(|| crate::document::ChatPill {
        supervisor_row: None,
        collapsed: None,
        hint: String::new(),
        switch: None,
        menu: Vec::new(),
        id: APPROVALS_PILL.to_string(),
        label: "Needs you".to_string(),
        count: open.to_string(),
        waiting: "approval".to_string(),
        running: false,
        aria_label: format!(
            "Needs you, {open} {} waiting for you",
            if open == 1 { "thread" } else { "threads" }
        ),
        meta: format!("{open} waiting"),
        dots: crate::extras::chat_pills::pill_dots(0, open as u64, 0),
    })
}

/// The Needs you pill's id; its menu lists the open cards.
pub const APPROVALS_PILL: &str = "approvals";

/// A click on one of a card's buttons (`{ key, choice }`): the thread's own answer, for the
/// thread's session, naming the card and this coordinator. Nothing while that card is not open or
/// already answering.
pub fn answer(
    state: &mut ChatState,
    action: &UserAction,
    context: &crate::state::ChatContext,
    request_id: u64,
) -> Option<Effect> {
    let key = action.param("key").and_then(Value::as_str)?.to_string();
    let choice = action.param("choice").and_then(Value::as_u64)? as usize;
    let card = relayed_cards(state)
        .into_iter()
        .find(|card| text(card, "key") == key && text(card, "status") == "open")?;
    let local = &state.extras.relayed_approvals;
    if local.sent.contains_key(&key) || local.calls.values().any(|(pending, _)| *pending == key) {
        return None;
    }
    let picked = choices_in(&card, CardView::of(state, context))
        .into_iter()
        .nth(choice)?;
    // Open terminal opens the thread on its terminal here, and a button only the user may press on
    // the thread's own computer opens that place there; nothing is sent to the thread.
    if only_opens(&picked.answer) {
        let (server_id, project_id, session_id) = (
            text(&card, "serverId"),
            text(&card, "projectId"),
            text(&card, "sessionId"),
        );
        return match picked.answer["kind"].as_str() {
            Some(OPEN_ACCOUNTS) => sign_in_of(&card, &picked).map(|mut sign_in| {
                if let (true, Some(own)) =
                    (server_id.is_empty(), CardView::of(state, context).away_from)
                {
                    sign_in["computer"] = json!(own);
                }
                Effect::HostAction {
                    action: "openAccountsSettings".to_string(),
                    params: Box::new(sign_in),
                }
            }),
            Some(OPEN_THREAD) => crate::extras::coordinator_threads::open_thread(
                &mut state.extras.panels,
                server_id,
                project_id,
                session_id,
                request_id,
            ),
            _ => crate::extras::coordinator_threads::open_thread_terminal(
                &mut state.extras.panels,
                project_id,
                session_id,
                request_id,
            ),
        };
    }
    let local = &mut state.extras.relayed_approvals;
    // A key or an account turned on leaves the card open for the next press (gxserver relay.rs
    // `NON_FINAL_KINDS`): its label is not kept as the card's answer once applied.
    let label = if non_final(&picked.answer) {
        String::new()
    } else {
        picked.label.clone()
    };
    let mut params = picked.answer;
    params["projectId"] = json!(text(&card, "projectId"));
    params["sessionId"] = json!(text(&card, "sessionId"));
    // The host stamps this chat's own session on every call (desktop `native_chat/state.rs`
    // `rpc`, the phone's `host.ts` `sendRpc`), so the thread rides in `relayedFrom.thread` too.
    params["relayedFrom"] = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "thread": { "projectId": text(&card, "projectId"), "sessionId": text(&card, "sessionId") },
        "key": key,
        "label": picked.label,
    });
    local.errors.remove(&key);
    if !label.is_empty() {
        // Optimistic immediate transition: leaves open Inbox rows and drops counts on the click;
        // rolled back with an error if gxserver refuses.
        local.sent.insert(key.clone(), label.clone());
    }
    local.calls.insert(request_id, (key, label));
    state.core.request_publish();
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(params),
    })
}

/// What to say instead of a card's button that only opens a place in the app, where there is no chat
/// to open it from: the full Inbox runs its answers without a window (headless.rs). Sign in again
/// gets here only from an app older than [`sign_in_of`]; newer ones open the accounts themselves.
pub(crate) fn only_in_the_chat(
    state: &ChatState,
    action: &UserAction,
    context: &crate::state::ChatContext,
) -> Option<String> {
    if action.kind != crate::action::ActionKind::AnswerRelayedApproval {
        return None;
    }
    let key = action.param("key").and_then(Value::as_str)?;
    let choice = action.param("choice").and_then(Value::as_u64)? as usize;
    let card = relayed_cards(state)
        .into_iter()
        .find(|card| text(card, "key") == key && text(card, "status") == "open")?;
    let picked = choices_in(&card, CardView::of(state, context))
        .into_iter()
        .nth(choice)
        .filter(|picked| only_opens(&picked.answer))?;
    let place = match text(&card, "serverId") {
        "" => String::new(),
        _ => format!("This is on {}. ", computer_of(&card)),
    };
    Some(format!(
        "{place}Open the chat and press {} there.",
        picked.label
    ))
}

/// Whether `answerRelayedApproval` ends its card (Catch up holds only those behind an Undo): a key
/// for a thread's screen or an account turned on leaves it open, and some buttons only open a place.
pub(crate) fn is_final(
    state: &ChatState,
    action: &UserAction,
    context: &crate::state::ChatContext,
) -> bool {
    let view = CardView::of(state, context);
    let key = action.param("key").and_then(Value::as_str);
    let choice = action.param("choice").and_then(Value::as_u64);
    relayed_cards(state)
        .into_iter()
        .find(|card| Some(text(card, "key")) == key && text(card, "status") == "open")
        .and_then(|card| choices_in(&card, view).into_iter().nth(choice? as usize))
        .is_some_and(|picked| !non_final(&picked.answer) && !only_opens(&picked.answer))
}

/// The cards that wait on the user in this chat, oldest asked first.
pub(crate) fn waiting_cards(state: &ChatState) -> Vec<Value> {
    let sent = &state.extras.relayed_approvals.sent;
    relayed_cards(state)
        .into_iter()
        .filter(|card| {
            text(card, "status") == "open"
                && !text(card, "key").is_empty()
                && !sent.contains_key(text(card, "key"))
        })
        .collect()
}

/// The open card of thread `session_id` in this chat, by key; empty when it has none.
pub(crate) fn open_card_of(state: &ChatState, session_id: &str) -> String {
    let sent = &state.extras.relayed_approvals.sent;
    relayed_cards(state)
        .iter()
        .find(|card| {
            !session_id.is_empty()
                && text(card, "sessionId") == session_id
                && text(card, "status") == "open"
                && !sent.contains_key(text(card, "key"))
        })
        .map(|card| text(card, "key").to_string())
        .unwrap_or_default()
}

/// "Stop asking in that chat" on a worker's card, once its notice was confirmed
/// (questions/approval_why.rs): allows that request and stops the asking in the worker's chat,
/// never in this one. The worker rides in `thread`, because hosts stamp this chat's own session on
/// every call.
pub(crate) fn send_stop_asking(
    state: &mut ChatState,
    card: &Value,
    every_chat: bool,
) -> Vec<Effect> {
    let key = text(card, "key").to_string();
    let local = &mut state.extras.relayed_approvals;
    if local.sent.contains_key(&key) || local.calls.values().any(|(pending, _)| *pending == key) {
        return Vec::new();
    }
    let label = "Allow".to_string();
    local.errors.remove(&key);
    local.sent.insert(key.clone(), label.clone());
    let request_id = state.core.allocate_request_id();
    state
        .extras
        .relayed_approvals
        .calls
        .insert(request_id, (key, label));
    if every_chat {
        let local = &mut state.extras.relayed_approvals;
        local.every_chat_calls.insert(request_id);
    }
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::StopAskingInChat,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "thread": { "projectId": text(card, "projectId"), "sessionId": text(card, "sessionId") },
            "toolUseId": text(&card["prompt"], "toolUseId"),
            "confirmed": true,
            "everyChat": every_chat,
        })),
    }]
}

/// Takes the answer to [`answer`]: applied, keeps "answered here" until gxserver's frame says the
/// card ended; refused, rolls back the optimistic answer so the card returns open with its error,
/// or takes the card away when its approval is over. `None` when `request_id` is not one.
///
/// CDXC:Coordinators 2026-12-24 WHY: the Inbox row and the pill have no room for a card's error, so a refused Allow there looked like a press that did nothing and was pressed four times. Every refusal is also said in a notice.
pub fn settle(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<Effect>> {
    if state
        .extras
        .relayed_approvals
        .dismiss_calls
        .contains_key(&request_id)
    {
        return settle_dismiss(state, request_id, answer.err());
    }
    let (key, label) = state.extras.relayed_approvals.calls.remove(&request_id)?;
    let every_chat = (state.extras.relayed_approvals.every_chat_calls).remove(&request_id);
    let asked_at = listed_cards(state)
        .iter()
        .find(|card| text(card, "key") == key && text(card, "status") == "open")
        .map(|card| text(card, "askedAt").to_string());
    let local = &mut state.extras.relayed_approvals;
    let mut effects = Vec::new();
    match answer {
        // A non-final answer (an empty label, [`answer`]) keeps the card open.
        Ok(_) if label.is_empty() => {}
        Ok(result) => {
            local.sent.insert(key, label);
            effects.extend(crate::questions::approval_why::still_asks(result));
        }
        Err(message) => {
            local.sent.remove(&key);
            let message = if message.trim().is_empty() {
                "Could not answer the thread's card. Try again.".to_string()
            } else {
                message
            };
            let message = match every_chat {
                true => crate::questions::approval_why::failed_everywhere(&message),
                false => message,
            };
            let over = ghostex_gx_protocol::over_approval::is_over(&message);
            effects.push(Effect::Toast {
                level: if over { "info" } else { "error" }.to_string(),
                message: message.clone(),
            });
            if !over {
                local.errors.insert(key, message);
            } else if let Some(asked_at) = asked_at {
                local.over.insert(key, asked_at);
            }
            state.core.request_publish();
        }
    }
    Some(effects)
}

/// Forgets what this client sent for cards gxserver no longer lists open, while preserving any
/// in-flight call and protecting against older servers that omit `inboxVersion`.
pub fn receive(state: &mut ChatState) {
    forget_dismissals(state);
    let open: Vec<String> = listed_cards(state)
        .iter()
        .filter(|card| text(card, "status") == "open")
        .map(|card| text(card, "key").to_string())
        .collect();
    let has_inbox_version = state.session.server_inbox_version.is_some();
    let local = &mut state.extras.relayed_approvals;
    let in_flight: std::collections::BTreeSet<String> =
        local.calls.values().map(|(key, _)| key.clone()).collect();
    if has_inbox_version {
        local
            .sent
            .retain(|key, _| open.contains(key) || in_flight.contains(key));
    } else {
        // Without a server inboxVersion guard, keep settled keys bounded so an out-of-order frame
        // cannot resurrect an already-answered approval card.
        const MAX_KEPT: usize = 128;
        if local.sent.len() > MAX_KEPT {
            local
                .sent
                .retain(|key, _| open.contains(key) || in_flight.contains(key));
        }
    }
    local.errors.retain(|key, _| open.contains(key));
    local.over.retain(|key, _| open.contains(key));
    local.autopilot_left.retain(|key| open.contains(key));
}

/// What a thread's line says was picked from its coordinator: "Approved" / "Denied" only for the
/// exact words, otherwise the pick in quotes (“Wait”).
fn audit_verb(label: &str) -> String {
    match crate::questions::pending_approval::settled_words(label) {
        words if words == "Approved" || words == "Denied" => words,
        words => format!("\u{201c}{words}\u{201d}"),
    }
}

/// A thread's chat: the answers its coordinator's chat sent for it (`relayedAnswers`), as the
/// lines drawn where its card was: `[{ text, at }]`, oldest first.
pub fn audit_lines(state: &ChatState) -> Value {
    let lines = state
        .session
        .relayed_answers
        .as_ref()
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    Value::Array(
        lines
            .iter()
            .map(|line| {
                let label = text(line, "label");
                let verb = audit_verb(label);
                let denied = tone_of(label, false) == "deny";
                let from = match text(line, "from") {
                    "" => "the coordinator",
                    from => from,
                };
                let question = text(line, "question");
                let visible = crate::questions::approval_text::plain_visible;
                json!({
                    "text": visible(&format!("{verb} from {from}")),
                    "detail": visible(&if question.is_empty() {
                        format!("Picked \"{label}\"")
                    } else {
                        format!("Picked \"{label}\" for: {question}")
                    }),
                    "tone": if denied { "bad" } else { "good" },
                    "at": text(line, "at"),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionKind;

    fn state_with(approvals: Value) -> ChatState {
        let mut state = ChatState::default();
        state.identity.project_id = "P1".to_string();
        state.identity.session_id = "G-coordinator".to_string();
        *state.session.coordinator_threads = Some(json!({ "approvals": approvals }).into());
        state
    }

    fn connector_card() -> Value {
        json!({
            "key": "k1",
            "kind": "connector",
            "status": "open",
            "projectId": "P1",
            "sessionId": "G-thread",
            "title": "Outdated deps audit",
            "prompt": {
                "kind": "question",
                "toolUseId": "connectorcard:abc",
                "questions": [{
                    "question": "Allow this agent to run COMPOSIO_REMOTE_BASH_TOOL through Composio?\n\n{\n  \"command\": \"gh pr list\"\n}",
                    "options": [{"label": "Approve"}, {"label": "Always allow"}, {"label": "Deny"}],
                }],
            },
        })
    }

    fn click(key: &str, choice: u64) -> UserAction {
        UserAction {
            kind: ActionKind::AnswerRelayedApproval,
            params: json!({ "key": key, "choice": choice })
                .as_object()
                .cloned()
                .unwrap(),
        }
    }

    #[test]
    fn a_connector_card_shows_the_threads_buttons_and_arguments() {
        let state = state_with(json!([connector_card()]));
        let cards = project(&state, &crate::state::ChatContext::default());
        let card = &cards[0];
        assert_eq!(
            card["title"],
            "Allow this agent to run COMPOSIO_REMOTE_BASH_TOOL through Composio?"
        );
        assert!(card["code"].as_str().unwrap().contains("gh pr list"));
        let labels: Vec<_> = card["choices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["label"].clone())
            .collect();
        assert_eq!(
            labels,
            vec![json!("Approve"), json!("Always allow"), json!("Deny")]
        );
        assert!(card["choices"][1]["tooltip"]
            .as_str()
            .unwrap()
            .contains("workspace"));
        assert_eq!(card["choices"][2]["tone"], "deny");
        assert_eq!(pill(&state, &cards, 0).unwrap().count, "1");
    }

    #[test]
    fn a_click_sends_the_threads_own_answer_for_the_thread_naming_the_card() {
        let mut state = state_with(json!([connector_card()]));
        let Some(Effect::SendRpc { params, method, .. }) = answer(
            &mut state,
            &click("k1", 1),
            &crate::state::ChatContext::default(),
            9,
        ) else {
            panic!("a click on an open card sends");
        };
        assert_eq!(method, ChatRpcMethod::AnswerSessionChatPrompt);
        assert_eq!(params["sessionId"], "G-thread");
        assert_eq!(params["kind"], "question");
        assert_eq!(params["toolUseId"], "connectorcard:abc");
        assert_eq!(params["selections"][0]["indices"][0], 1);
        assert_eq!(params["relayedFrom"]["sessionId"], "G-coordinator");
        assert_eq!(params["relayedFrom"]["thread"]["sessionId"], "G-thread");
        assert_eq!(params["relayedFrom"]["key"], "k1");
        assert_eq!(params["relayedFrom"]["label"], "Always allow");
        // A second click while the first is in flight sends nothing.
        assert!(answer(
            &mut state,
            &click("k1", 0),
            &crate::state::ChatContext::default(),
            10
        )
        .is_none());
        assert!(settle(&mut state, 9, Ok(&json!({}))).is_some());
        assert_eq!(
            project(&state, &crate::state::ChatContext::default())[0]["status"],
            "answeredHere"
        );
    }

    #[test]
    fn a_hook_approval_without_a_screen_reading_offers_allow_and_deny() {
        let card = json!({
            "key": "k2", "kind": "permission", "status": "open",
            "projectId": "P1", "sessionId": "G-thread",
            "prompt": {"kind": "approval", "tool": "Bash", "summary": "rm -rf tmp", "toolUseId": "toolu_9"},
        });
        let mut state = state_with(json!([card]));
        let Some(Effect::SendRpc { params, .. }) = answer(
            &mut state,
            &click("k2", 0),
            &crate::state::ChatContext::default(),
            3,
        ) else {
            panic!("Allow sends");
        };
        assert_eq!(params["approvalSend"], "1");
        assert_eq!(params["promptTool"], "Bash");
        assert_eq!(params["promptSummary"], "rm -rf tmp");
        assert_eq!(
            project(&state, &crate::state::ChatContext::default())[0]["code"],
            "rm -rf tmp"
        );
    }

    #[test]
    fn a_permission_prompt_on_screen_sends_its_rows_with_the_notice_it_was_picked_on() {
        let card = json!({
            "key": "k3", "kind": "permission", "status": "open",
            "projectId": "P1", "sessionId": "G-thread",
            "notice": {
                "kind": "permissionPrompt", "title": "Claude Code is asking for permission",
                "detectedAt": "2026-11-05T10:00:00.000Z",
                "choices": [
                    {"index": 0, "label": "Yes"},
                    {"index": 1, "label": "Yes, and don't ask again for rm commands"},
                    {"index": 2, "label": "No"},
                ],
            },
        });
        let mut state = state_with(json!([card]));
        let cards = project(&state, &crate::state::ChatContext::default());
        assert_eq!(cards[0]["choices"][2]["tone"], "deny");
        assert!(!cards[0]["choices"][1]["tooltip"]
            .as_str()
            .unwrap()
            .is_empty());
        let Some(Effect::SendRpc { params, .. }) = answer(
            &mut state,
            &click("k3", 2),
            &crate::state::ChatContext::default(),
            4,
        ) else {
            panic!("No sends");
        };
        assert_eq!(params["kind"], "terminalChoice");
        assert_eq!(params["choiceIndex"], 2);
        assert_eq!(params["noticeDetectedAt"], "2026-11-05T10:00:00.000Z");
    }

    #[test]
    fn settled_rows_use_the_chat_clock_and_keep_arguments_out_of_the_preview() {
        let mut context = crate::state::ChatContext::default();
        context.utc_offset_minutes = 240;
        context.clock_format.hour24 = true;
        for (status, answer, tone) in [
            ("answeredHere", "Allow", "good"),
            ("answeredHere", "Deny", "bad"),
            ("expired", "", "warn"),
        ] {
            let mut raw = connector_card();
            raw["status"] = json!(status);
            raw["answer"] = json!(answer);
            raw["settledAt"] = json!("2026-12-20T16:49:00Z");
            let state = state_with(json!([raw]));
            let card = &project(&state, &context)[0];
            assert_eq!(card["settledTime"], "20:49");
            assert_eq!(card["settledTone"], tone);
            assert_eq!(card["settledDetail"], "Outdated deps audit · Allow this agent to run COMPOSIO_REMOTE_BASH_TOOL through Composio?");
        }
        let waiting = state_with(json!([connector_card()]));
        let card = &project(&waiting, &context)[0];
        assert_eq!(card["open"], true);
        assert_eq!(card["settledDetail"], "");
    }

    #[test]
    fn an_ended_card_says_how_and_a_refusal_shows_on_the_open_one() {
        let mut ended = connector_card();
        ended["status"] = json!("answeredInThread");
        ended["answer"] = json!("Always allow");
        let state = state_with(json!([ended]));
        let card = &project(&state, &crate::state::ChatContext::default())[0];
        assert_eq!(card["settledLead"], "Answered in the thread");
        assert!(card["settledText"]
            .as_str()
            .unwrap()
            .starts_with("Always allow"));
        assert!(pill(
            &state,
            &project(&state, &crate::state::ChatContext::default()),
            0
        )
        .is_none());

        let mut state = state_with(json!([connector_card()]));
        answer(
            &mut state,
            &click("k1", 0),
            &crate::state::ChatContext::default(),
            5,
        );
        settle(
            &mut state,
            5,
            Err("That approval changed before your answer arrived.".into()),
        );
        let card = &project(&state, &crate::state::ChatContext::default())[0];
        assert_eq!(card["status"], "open");
        assert!(card["error"].as_str().unwrap().contains("changed"));
    }
}
