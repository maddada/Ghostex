//! How the host names what went wrong in its counters: a refused request, and a call it could not
//! route. Every name printed is a code constant chosen here, never a value that came off the wire.

use ghostex_gx_chat_core::ChatRpcMethod;
use serde_json::Value;

use super::diagnostics::HostCounters;

/// How many distinct refusal names the summary keeps, which is what it prints anyway.
const MAX_REFUSAL_NAMES: usize = 24;

/// Counts one refused request as `<method>.<code>`.
///
/// CDXC:Diagnostics 2026-09-23 WHY:
/// Supersedes the 2026-09-22 count by code alone, which could not say WHICH request failed: the
/// first live run read `{unknown: 18}` and nothing more. Both halves are code constants. The method
/// is the `/api/<method>` the view names in the answer's `endpoint`, mapped onto the core's own
/// method list (anything else is `other`). The code is gxserver's when it sent one, which is always
/// a short camelCase identifier (`invalidParams`); a refusal WITHOUT one never came from gxserver at
/// all, because gxserver spells `error` on every refusal, so it is the desktop's own transport
/// failing, and it is classed from the fixed sentences `native_chat/rpc.rs` and the typed-operation
/// helpers write (`unreachable`, `transport`, `cutOff`, `invalidResponse`, `httpStatus`, `authToken`). The
/// MESSAGE is never counted, and the map stops admitting new names at 24.
pub(super) fn note_rpc_refusal(counters: &mut HostCounters, arguments: &[Value]) {
    let Some(error) = arguments.get(2).filter(|value| !value.is_null()) else {
        return;
    };
    let method = error
        .get("endpoint")
        .and_then(Value::as_str)
        .and_then(|endpoint| endpoint.strip_prefix("/api/"))
        .map_or("unknownMethod", rpc_method_name);
    let class = match error.get("code").and_then(Value::as_str) {
        Some(code) if named(code) => code,
        Some(_) => "other",
        None => transport_class(error.get("message").and_then(Value::as_str)),
    };
    // `.`, never `/`: `support_logs` redacts any string holding a slash, key or value, as a path,
    // which is how the second live run read `{"[redacted]": 2}`.
    let name = format!("{method}.{class}");
    let admitted = counters.rpc_refusals.len() < MAX_REFUSAL_NAMES
        || counters.rpc_refusals.contains_key(&name);
    let name = if admitted { name } else { "other".to_string() };
    *counters.rpc_refusals.entry(name).or_insert(0) += 1;
}

/// Counts one renderer call the host could not turn into an event, by its method.
///
/// `method` is already a constant: it is the `&'static str` the view passed to `call`.
pub(super) fn note_unrouted(counters: &mut HostCounters, method: &'static str) {
    *counters.actions_unrouted.entry(method).or_insert(0) += 1;
}

/// A gxserver code is a short identifier; anything else is not printed.
fn named(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 40
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
}

/// Which of the desktop transport's own failures a code-less refusal is.
fn transport_class(message: Option<&str>) -> &'static str {
    let Some(message) = message.map(str::to_ascii_lowercase) else {
        return "unknown";
    };
    if message.contains("not reachable") {
        "unreachable"
    } else if message.contains("auth token") {
        "authToken"
    } else if message.contains("was cut off") || message.contains("didn't arrive") {
        // ide_open.rs `remote_cut_off_message`, typed_operations.rs `gxserver_cut_off_message`.
        "cutOff"
    } else if message.contains("couldn't be read")
        || message.contains("invalid json")
        || message.contains("invalid http")
        || message.contains("invalid chunked")
    {
        "invalidResponse"
    } else if message.contains("failed with http") {
        "httpStatus"
    } else if message.starts_with("could not ") {
        "transport"
    } else {
        "unknown"
    }
}

/// The core's own spelling of a method, as a constant.
///
/// Exhaustive on purpose: a method the core adds fails this build until it is named here, rather
/// than being counted as `other` for ever.
fn rpc_method_name(wire: &str) -> &'static str {
    match ChatRpcMethod::from_wire(wire) {
        ChatRpcMethod::ReadSessionChat => "readSessionChat",
        ChatRpcMethod::ReadSessionChatSkills => "readSessionChatSkills",
        ChatRpcMethod::ReadSessionChatFiles => "readSessionChatFiles",
        ChatRpcMethod::ReadSessionChatPullRequests => "readSessionChatPullRequests",
        ChatRpcMethod::ReadSessionChatImage => "readSessionChatImage",
        ChatRpcMethod::ReadSessionChatToolOutput => "readSessionChatToolOutput",
        ChatRpcMethod::ReadSentAgentMessages => "readSentAgentMessages",
        ChatRpcMethod::ReadSessionChatResource => "readSessionChatResource",
        ChatRpcMethod::ReadVisualPageThumbnail => "readVisualPageThumbnail",
        ChatRpcMethod::ReadVisualPageSource => "readVisualPageSource",
        ChatRpcMethod::ImportVisualPageAnswers => "importVisualPageAnswers",
        ChatRpcMethod::ExportVisualPage => "exportVisualPage",
        ChatRpcMethod::WithdrawVisualPage => "withdrawVisualPage",
        ChatRpcMethod::UndoWithdrawVisualPage => "undoWithdrawVisualPage",
        ChatRpcMethod::TakeBackVisualPageAnswers => "takeBackVisualPageAnswers",
        ChatRpcMethod::RequestVisualPageChanges => "requestVisualPageChanges",
        ChatRpcMethod::SendSessionChatMessage => "sendSessionChatMessage",
        ChatRpcMethod::InterruptSessionChat => "interruptSessionChat",
        ChatRpcMethod::AnswerSessionChatPrompt => "answerSessionChatPrompt",
        ChatRpcMethod::HoldSessionChatAnswer => "holdSessionChatAnswer",
        ChatRpcMethod::RewindSessionChat => "rewindSessionChat",
        ChatRpcMethod::SelectSessionChatModel => "selectSessionChatModel",
        ChatRpcMethod::QueueSessionChatPrompt => "queueSessionChatPrompt",
        ChatRpcMethod::UpdateSessionChatQueuedPrompt => "updateSessionChatQueuedPrompt",
        ChatRpcMethod::RemoveSessionChatQueuedPrompt => "removeSessionChatQueuedPrompt",
        ChatRpcMethod::ReorderSessionChatQueue => "reorderSessionChatQueue",
        ChatRpcMethod::SendSessionChatQueuedPrompt => "sendSessionChatQueuedPrompt",
        ChatRpcMethod::SetSessionChatDraft => "setSessionChatDraft",
        ChatRpcMethod::SetSessionChatView => "setSessionChatView",
        ChatRpcMethod::AcknowledgeSessionChatDraftHandoff => "acknowledgeSessionChatDraftHandoff",
        ChatRpcMethod::ReadSessionTerminalTail => "readSessionTerminalTail",
        ChatRpcMethod::ReadSessionChatReport => "readSessionChatReport",
        ChatRpcMethod::SessionForkBranches => "sessionForkBranches",
        ChatRpcMethod::BringBackFork => "bringBackFork",
        ChatRpcMethod::SwitchDraftAgent => "switchDraftAgent",
        ChatRpcMethod::SwitchChatAgent => "switchChatAgent",
        ChatRpcMethod::DraftRunLocation => "draftRunLocation",
        ChatRpcMethod::DraftWorktree => "draftWorktree",
        ChatRpcMethod::AgentAccounts => "agentAccounts",
        ChatRpcMethod::ReadSessionAgentNote => "readSessionAgentNote",
        ChatRpcMethod::SaveSessionAgentNote => "saveSessionAgentNote",
        ChatRpcMethod::ListStashedPrompts => "listStashedPrompts",
        ChatRpcMethod::SaveStashedPrompt => "saveStashedPrompt",
        ChatRpcMethod::ImportNativeAttachments => "importNativeAttachments",
        ChatRpcMethod::ReadNativeComposer => "readNativeComposer",
        ChatRpcMethod::RunProjectDocsAction => "runProjectDocsAction",
        ChatRpcMethod::ReadCoordinatorThreads => "readCoordinatorThreads",
        ChatRpcMethod::OpenCoordinatorThread => "openCoordinatorThread",
        ChatRpcMethod::CoordinatorBoard => "coordinatorBoard",
        ChatRpcMethod::Autopilot => "autopilot",
        ChatRpcMethod::Boosts => "boosts",
        ChatRpcMethod::ChatExtensionAction => "chatExtensionAction",
        ChatRpcMethod::Collab => "collab",
        ChatRpcMethod::CollabTyping => "collabTyping",
        ChatRpcMethod::StartSideChat => "startSideChat",
        ChatRpcMethod::BringBackSideChat => "bringBackSideChat",
        ChatRpcMethod::DeleteSideChat => "deleteSideChat",
        ChatRpcMethod::AnswerSecretRequest => "answerSecretRequest",
        ChatRpcMethod::TakeBackSessionChatQueuedMessage => "takeBackSessionChatQueuedMessage",
        ChatRpcMethod::StartSessionChatFirstMessage => "startSessionChatFirstMessage",
        ChatRpcMethod::EditSessionChatFirstMessage => "editSessionChatFirstMessage",
        ChatRpcMethod::CatchUpSession => "catchUpSession",
        ChatRpcMethod::ReadSessionFilesLinks => "readSessionFilesLinks",
        ChatRpcMethod::ReadSessionChatSent => "readSessionChatSent",
        ChatRpcMethod::ReadSessionDetails => "readSessionDetails",
        ChatRpcMethod::ReadSessionWhere => "readSessionWhere",
        ChatRpcMethod::SessionBranch => "sessionBranch",
        ChatRpcMethod::StopSessionBackgroundTask => "stopSessionBackgroundTask",
        ChatRpcMethod::ReloadSessionConnectors => "reloadSessionConnectors",
        ChatRpcMethod::RestartSessionInMode => "restartSessionInMode",
        ChatRpcMethod::StopAskingInChat => "stopAskingInChat",
        ChatRpcMethod::SetSessionClaudeChrome => "setSessionClaudeChrome",
        ChatRpcMethod::SetAutomaticCompaction => "setAutomaticCompaction",
        ChatRpcMethod::HoldSessionChatSend => "holdSessionChatSend",
        ChatRpcMethod::ListHeldSessionChatSends => "listHeldSessionChatSends",
        ChatRpcMethod::CancelHeldSessionChatSend => "cancelHeldSessionChatSend",
        ChatRpcMethod::RefreshAgentModelLineup => "refreshAgentModelLineup",
        ChatRpcMethod::AgentModelPickerOpened => "agentModelPickerOpened",
        ChatRpcMethod::AgentSignInCode => "agentSignInCode",
        ChatRpcMethod::Other(_) => "other",
    }
}
