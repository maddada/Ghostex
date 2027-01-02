use super::*;

/// CDXC:Security 2026-11-21 DECISION (updated 2026-12-05):
/// Originally (2026-11-21), `redeemReset` was restricted to the user's own devices after Fable's
/// security review.
///
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User (2026-12-05): "Add the command to do this then use it :) I'm not on my pc. I want this
/// command in the app for agents to be able to reset for claude and Codex when user asks for it".
/// Local agent sessions (`Principal::Session`) and the user's own devices on this computer (or a
/// paired phone) may call `redeemReset` (for agents, only when the user asks, via `ghostex
/// accounts use-reset`). Other callers (peers, extensions, Collab guests, anonymous) remain
/// refused with 403, and every `redeemReset` call is recorded in the security log. Autopilot's own
/// claims run inside gxserver and never come through here.
const REDEEM_LOCAL_ONLY: &str =
    "Only the user or a local agent session on this computer can use a limit reset.";

const HUB_ONLY_YOU: &str = "Only the user can manage CLIProxyAPI hubs and their accounts: in Settings > Accounts, on their phone, or from a terminal outside Ghostex (agent sessions and Ghostex terminal panes can't run hub add, update, or remove).";

const ACCOUNTS_ONLY_YOU: &str = "Only the user can change accounts, sign in, or manage account helpers: in Settings > Accounts, on their phone, or from a terminal outside Ghostex.";

const PRICES_ONLY_YOU: &str =
    "Only the user can set a model's price: in Usage on their computer or on their phone.";

const SWITCH_ONLY_HERE: &str = "Only the user can switch the Google account the Antigravity CLI uses, in Settings > Accounts on the computer it runs on.";

const ANTIGRAVITY_SIGN_IN_ONLY_YOU: &str = "Only the user can sign the Antigravity CLI in: in Settings > Accounts on the computer it runs on, or on their paired phone.";

/// The operations that start or stop this computer's Antigravity CLI sign-in: Switch Google
/// account, the signed-out card's Sign in, and Cancel. Each one let through goes to the security
/// log with how it ended.
const ANTIGRAVITY_SIGN_IN_OPS: [&str; 3] = [
    "switchAntigravityAccount",
    "signInAntigravity",
    "cancelAntigravitySignIn",
];

/// The Antigravity sign-in's state (its page and the id its code answers) and its Cancel, for
/// Settings > Accounts on the computer and the paired phone.
const ANTIGRAVITY_SIGN_IN_READS: [&str; 2] = ["antigravitySignInStatus", "cancelAntigravitySignIn"];

const CLI_SIGN_IN_ONLY_HERE: &str =
    "Only the user can sign an agent CLI in, in Settings > Accounts on the computer it runs on.";

/// Add account's start and Cancel of an agent CLI's own login (accounts/usage_only/cli_login.rs):
/// the user on this computer only, and each one let through goes to the security log.
const CLI_SIGN_IN_OPS: [&str; 2] = ["cliLoginStart", "cliLoginCancel"];

/// The security log's title for an agent CLI sign-in operation.
fn sign_in_summary(operation: &str) -> &'static str {
    match operation {
        "switchAntigravityAccount" => "Switch the Antigravity CLI's Google account",
        "antigravitySignInStatus" => "Read the Antigravity CLI's sign-in",
        "cancelAntigravitySignIn" => "Cancel the Antigravity CLI's sign-in",
        "cliLoginStatus" => "Read an agent CLI's sign-in",
        "cliLoginStart" => "Sign in an agent CLI",
        "cliLoginCancel" => "Cancel an agent CLI's sign-in",
        _ => "Sign in the Antigravity CLI",
    }
}

/// Operations on `/api/agentAccounts` restricted to the user's own devices (owner session,
/// paired phone, or the token file from a terminal outside a Ghostex session).
fn user_only_gate(operation: &str) -> Option<(&'static str, &'static str)> {
    if operation == "switchAntigravityAccount" {
        return Some((sign_in_summary(operation), SWITCH_ONLY_HERE));
    }
    if operation == "signInAntigravity" || ANTIGRAVITY_SIGN_IN_READS.contains(&operation) {
        return Some((sign_in_summary(operation), ANTIGRAVITY_SIGN_IN_ONLY_YOU));
    }
    if operation.starts_with("cliLogin") {
        return Some((sign_in_summary(operation), CLI_SIGN_IN_ONLY_HERE));
    }
    if operation == "usageSetPrice" {
        return Some(("Set a model's price", PRICES_ONLY_YOU));
    }
    if operation.starts_with("hub") {
        return Some(("Manage a CLIProxyAPI hub", HUB_ONLY_YOU));
    }
    if operation.starts_with("setup")
        || operation.starts_with("usageSignIn")
        || operation.starts_with(crate::accounts::long_token::OPERATION_PREFIX)
        || matches!(
            operation,
            "helperAction"
                | "register"
                | "update"
                | "remove"
                | "setEnabled"
                | "setTitlebar"
                | "setSignInIgnored"
                | "setLimitsOrder"
                | "swapSlots"
                | "setWorkspace"
                | "setKeepApart"
                | "defaultAccount"
                | "defaults"
        )
    {
        return Some(("Manage Ghostex accounts", ACCOUNTS_ONLY_YOU));
    }
    None
}

/// One of the user's own devices: the desktop app, a paired phone, or the token file from a
/// terminal outside a Ghostex session. The token file from a Ghostex session pane is an agent that
/// dropped its session token (`env -u GHOSTEX_SESSION_TOKEN …`, Fable's re-check), as
/// autopilot_http.rs `is_user` reads it.
fn caller_is_user(caller: &crate::security::Principal) -> bool {
    caller.is_users_own_caller()
}

/// A paired phone: what Switch Google account keeps on the computer (Q326 in
/// `refuse_non_user_account_op`).
pub(crate) fn caller_is_phone(caller: &crate::security::Principal) -> bool {
    matches!(caller, crate::security::Principal::Device { .. })
}

/// Safe, non-secret target identifier for security-log entries (never includes keys or inputs).
fn audit_target(params: &Map<String, Value>) -> String {
    for key in ["hubId", "accountId", "id", "provider", "action"] {
        if let Some(value) = params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return value.chars().take(120).collect();
        }
    }
    String::new()
}

/// One of the user's own devices or a local agent session on this computer, allowed to run
/// `redeemReset` (for agents, only when the user asks, via `ghostex accounts use-reset`).
fn caller_may_redeem_reset(caller: &crate::security::Principal) -> bool {
    caller.is_owner_device() || matches!(caller, crate::security::Principal::Session { .. })
}

/// Refuses a user-only account operation when `caller` is not one of the user's own devices
/// (or is a token-file caller running inside a Ghostex session pane), recording a security-log
/// entry with a non-secret target.
pub(crate) fn refuse_non_user_account_op(
    caller: &crate::security::Principal,
    operation: &str,
    params: &Map<String, Value>,
) -> Option<DomainStateError> {
    if operation == "redeemReset" {
        if caller_may_redeem_reset(caller) {
            return None;
        }
        return refused(
            "accounts.redeemReset",
            "Use a limit reset",
            REDEEM_LOCAL_ONLY,
            audit_target(params),
        );
    }
    let (summary, message) = user_only_gate(operation)?;
    // CDXC:AgentProviders 2026-12-01 DECISION: Q230 ("Allow it, Switch Google account stays on the computer"): the owner's paired phone may start, read and cancel Antigravity's Sign in from its Accounts screen, with the code box, as its chat card already can (Q216). Switch Google account stays on this computer: it changes the account every Antigravity on it uses. Replaces the 2026-11-29 rule that only this computer could start the Sign in (`refuse_unless_user_here`). Q326 ("Computer only"): Switch Google account stays on the computer from start to finish: while one runs, a paired phone gets no sign-in page or code id for it, and its Cancel, Sign in and code are refused (`ON_PHONE`, agent_sign_in.rs `hide_switch_from_phone`); the phone only says the switch is happening on the computer.
    // CDXC:AgentProviders 2026-12-14 WHY: an agent CLI's own login (cli_login.rs) decides which account that agent's sessions on this computer use, like Switch Google account, so only the user starts or cancels one, never a paired phone; reading where it stands is open to the phone too. Since 2026-12-29 (GitHub #2960, in the desktop's `offered_usage_providers`) the owner's other desktop runs Antigravity's here through Settings › Accounts, over its SSH tunnel with this computer's owner session; a Switch Google account stays this computer's then too (cli_login.rs).
    if operation == "switchAntigravityAccount" || CLI_SIGN_IN_OPS.contains(&operation) {
        return refuse_unless_user_here(
            caller,
            &format!("accounts.{operation}"),
            summary,
            message,
            audit_target(params),
        );
    }
    if caller_is_user(caller) {
        return None;
    }
    refused(
        &format!("accounts.{operation}"),
        summary,
        message,
        audit_target(params),
    )
}

/// CDXC:AgentProviders 2026-11-29 WHY:
/// Fable's security review of the Antigravity usage reader (must-fix 1 and its re-check): an agent CLI's own sign-in (Switch Google account on the Antigravity entry, first-run setup's `/api/agentSignIn` start and cancel) decides which account the CLI uses, so only the user on this computer may start or stop one: the desktop app's owner session, or the token file from a terminal outside a Ghostex session. An agent's session token, the token file from a Ghostex session pane, a paired phone (`Device`), another computer, an extension or a Collab guest is refused with 403, and the refusal goes to the security log. Since 2026-12-01 (Q230, in `refuse_non_user_account_op`) the entry's Sign in also takes the owner's paired phone.
pub(crate) fn refuse_unless_user_here(
    caller: &crate::security::Principal,
    action: &str,
    summary: &'static str,
    message: &'static str,
    target: String,
) -> Option<DomainStateError> {
    let here = !matches!(caller, crate::security::Principal::Device { .. });
    if caller_is_user(caller) && here {
        return None;
    }
    refused(action, summary, message, target)
}

/// Refuses `action` unless `caller` is one of the user's own devices: the desktop app, a paired
/// phone, or the token file from a terminal outside a Ghostex session (`caller_is_user`).
pub(crate) fn refuse_unless_user(
    caller: &crate::security::Principal,
    action: &str,
    summary: &'static str,
    message: &'static str,
    target: String,
) -> Option<DomainStateError> {
    if caller_is_user(caller) {
        return None;
    }
    refused(action, summary, message, target)
}

/// Records a refused user-only operation in the security log and returns its 403 error.
fn refused(
    action: &str,
    summary: &'static str,
    message: &'static str,
    target: String,
) -> Option<DomainStateError> {
    crate::audit::record(
        crate::audit::Action::new(action.to_string(), summary).target(target),
        crate::audit::Actor::current(),
        crate::audit::Outcome::Refused(message.to_string()),
        None,
    );
    Some(DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    })
}

/// Every limit reset claim goes to the security log with who ran it and how it ended.
pub(crate) fn record_reset_claim(
    target: String,
    answer: &Result<Result<Value, DomainStateError>, tokio::task::JoinError>,
) {
    let outcome = match answer {
        Ok(Ok(value)) if value["outcome"].as_str() == Some("success") => {
            crate::audit::Outcome::Done
        }
        Ok(Ok(value)) => crate::audit::Outcome::Failed(
            value["message"]
                .as_str()
                .filter(|m| !m.is_empty())
                .unwrap_or("Limit reset was not used.")
                .to_string(),
        ),
        Ok(Err(error)) => crate::audit::Outcome::Failed(error.message.clone()),
        Err(error) => crate::audit::Outcome::Failed(error.to_string()),
    };
    crate::audit::record(
        crate::audit::Action::new("accounts.redeemReset", "Use a limit reset").target(target),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

pub(crate) async fn handle_accounts_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let mut params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(e) => return domain_error_response(endpoint_path, request_id, e),
    };
    // Whether the user asked (their Refresh reads Antigravity at once) or an agent did (its normal
    // freshness): set here for every request, over anything the client sent under the same key.
    params.insert(
        crate::accounts::usage_only::USER_ASKED.to_string(),
        Value::Bool(caller_is_user(caller)),
    );
    params.insert(
        crate::accounts::usage_only::ON_PHONE.to_string(),
        Value::Bool(caller_is_phone(caller)),
    );
    let operation = params
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or("");
    if let Some(error) = refuse_non_user_account_op(caller, operation, &params) {
        return domain_error_response(endpoint_path, request_id, error);
    }
    let switch = (ANTIGRAVITY_SIGN_IN_OPS.contains(&operation)
        || CLI_SIGN_IN_OPS.contains(&operation))
    .then(|| (operation.to_string(), audit_target(&params)));
    let redeem_target = (operation == "redeemReset").then(|| audit_target(&params));
    let owned = state.clone();
    let answer =
        tokio::task::spawn_blocking(move || crate::accounts::endpoint::dispatch(&owned, &params))
            .await;
    // Every agent CLI sign-in the gate let through goes to the security log with how it ended.
    if let Some((operation, target)) = switch {
        let outcome = match &answer {
            Ok(Ok(_)) => crate::audit::Outcome::Done,
            Ok(Err(error)) => crate::audit::Outcome::Failed(error.message.clone()),
            Err(error) => crate::audit::Outcome::Failed(error.to_string()),
        };
        crate::audit::record(
            crate::audit::Action::new(format!("accounts.{operation}"), sign_in_summary(&operation))
                .target(target),
            crate::audit::Actor::current(),
            outcome,
            None,
        );
    }
    if let Some(target) = redeem_target {
        record_reset_claim(target, &answer);
    }
    match answer {
        Ok(Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            crate::accounts::store::error(error),
        ),
    }
}
