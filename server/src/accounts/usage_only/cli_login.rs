//! Settings › Accounts' Add account for the agents that keep one account per computer: whether the
//! agent's own CLI on this computer is signed in (and as whom, when it says), and its own login,
//! run here when it is not (`cliLoginStatus`, `cliLoginStart`, `cliLoginCancel`). Grok Build runs
//! `grok login`, Copilot `copilot login --device-code` and Antigravity `agy acp --login`, through
//! agent_sign_in.rs, the same sign-in a chat's card and setup run; the CLI keeps its login.
//!
//! CDXC:AgentProviders 2026-12-14 DECISION:
//! User (Q1508, on whether Cursor, Copilot and Grok Build become accounts like Claude and Codex): "Yes, like Claude and Codex", then "for now to simplify just do 1 account for others except for claude and codex can have multiple accounts ok? for others i just want to manage logging in using their cli basically if user isn't logged in already". Claude and Codex keep several saved accounts (Claude Swap, Codex Swap). Grok Build, Copilot, Cursor and Antigravity have one account per computer: whoever their own CLI is signed in as. Add account checks the CLI, signs it in through its own login when it is signed out (so the agent's sessions run on that login), says who is signed in when it already is, then adds the usage entry, which reads that sign-in. A second Cursor or Copilot entry is refused (`usageSignInStart` in mod.rs); Grok Build and Antigravity have one entry per computer by design.
//!
//! CDXC:AgentProviders 2026-12-14 WHY:
//! Cursor and Copilot keep the usage sign-in Ghostex already had (a token it saves for the meter), instead of reading the CLI's. Cursor's terminal agent is retired in Ghostex (its sessions run through Grok Build, agents/retired.rs), so there is no Cursor CLI login for sessions to use, and Ghostex's Cursor sign-in already is the Cursor CLI's own page and client. The Copilot CLI keeps its token in the system credential store and has no usage command: reading it would mean Keychain prompts and copying a token Ghostex must not hold. So Copilot's step first signs the Copilot CLI in with its own code when it is signed out (what its sessions use), then asks for the usage code as before; only a computer whose Copilot CLI was signed out sees two codes.
//! SEE-ALSO: agent_sign_in.rs (`start_from_accounts`, `accounts_status`), agent_sign_in_copilot.rs, apps/desktop/src/app/window/settings_modal/tabs/accounts/add_wizard.rs (the wizard).

use std::path::Path;

use serde_json::{json, Map, Value};

use super::{store, UsageProvider};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// The agent whose own CLI login is `provider`'s account on this computer, and the executable that
/// CLI runs as. Cursor has none (see the WHY above).
fn cli(provider: UsageProvider) -> Option<(&'static str, &'static str)> {
    match provider {
        UsageProvider::Grok => Some(("grok", "grok")),
        UsageProvider::Copilot => Some(("copilot", "copilot")),
        UsageProvider::Antigravity => Some(("antigravity", "agy")),
        UsageProvider::Cursor | UsageProvider::Gemini => None,
    }
}

/// The saved entry of `provider` on this computer, if there is one: its id, name and email.
pub(super) fn saved_entry(
    paths: &GxserverPaths,
    provider: UsageProvider,
) -> Option<store::UsageAccount> {
    let _lock = store::lock();
    store::read(paths)
        .unwrap_or_default()
        .into_iter()
        .find(|account| account.provider == provider)
}

/// Who the CLI says is signed in, when it says.
fn who(
    home: &Path,
    provider: UsageProvider,
    saved: Option<&store::UsageAccount>,
) -> Option<String> {
    match provider {
        UsageProvider::Grok => super::grok::who(),
        UsageProvider::Copilot => crate::agent_sign_in_copilot::who(home),
        // agy names its account only on its status line, which the entry's reads keep.
        UsageProvider::Antigravity => saved
            .map(|account| account.email.trim().to_string())
            .filter(|email| !email.is_empty()),
        UsageProvider::Cursor | UsageProvider::Gemini => None,
    }
}

/// The answer every `cliLogin*` operation gives: where the provider's CLI sign-in stands.
fn answer(paths: &GxserverPaths, provider: UsageProvider, now: bool) -> Value {
    let home = paths.home_dir.clone();
    let saved = saved_entry(paths, provider);
    let mut view = json!({
        "provider": provider.id(),
        "cli": null,
        "installed": false,
        "signedIn": null,
        "accountId": saved.as_ref().map(|account| account.id.clone()),
    });
    let Some((agent, executable)) = cli(provider) else {
        return view;
    };
    view["cli"] = json!(executable);
    if provider == UsageProvider::Antigravity && !super::antigravity::supported_here() {
        return view;
    }
    if crate::accounts::helpers::probe_executable(&home, executable).is_none() {
        return view;
    }
    let status = crate::agent_sign_in::accounts_status(&home, agent, now);
    let signed_in = status["signedIn"].as_bool();
    let text = |key: &str| status[key].as_str().map(str::to_string);
    let fields = [
        ("installed", json!(true)),
        ("signedIn", json!(signed_in)),
        (
            "who",
            json!((signed_in == Some(true))
                .then(|| who(&home, provider, saved.as_ref()))
                .flatten()),
        ),
        ("signingIn", json!(status["signingIn"] == true)),
        (
            "url",
            json!(text("signInUrl").filter(|url| url.starts_with("https://"))),
        ),
        ("userCode", json!(text("userCode"))),
        ("kind", json!(text("signInKind"))),
        ("takesCode", json!(status["takesCode"] == true)),
        ("signInId", json!(text("signInId"))),
        ("codeSent", json!(status["codeSent"] == true)),
        ("startedFrom", json!(text("startedFrom"))),
        ("switching", json!(status["switching"] == true)),
        ("failed", json!(status["signInFailed"] == true)),
        ("timedOut", json!(status["signInTimedOut"] == true)),
        ("error", json!(text("signInError"))),
        ("needsUpdate", json!(text("needsUpdate"))),
    ];
    for (key, value) in fields {
        view[key] = value;
    }
    view
}

/// `cliLoginStatus` (`now` reads the CLI even when the last read is recent), `cliLoginStart` and
/// `cliLoginCancel`, each with a `provider`; `None` for any other operation.
pub(super) fn handle(
    paths: &GxserverPaths,
    operation: &str,
    params: &Map<String, Value>,
) -> Option<Result<Value, DomainStateError>> {
    if !operation.starts_with("cliLogin") {
        return None;
    }
    Some(operate(paths, operation, params).map(|view| json!({ "cliLogin": view })))
}

fn operate(
    paths: &GxserverPaths,
    operation: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let provider = params
        .get("provider")
        .and_then(Value::as_str)
        .and_then(UsageProvider::parse)
        .ok_or_else(|| bad("Unknown provider."))?;
    let home = paths.home_dir.clone();
    // CDXC:AgentProviders 2026-12-29 WHY: Settings › Accounts on another of the user's computers signs Antigravity in here (GitHub #2960). It reaches this gxserver as the owner's app, so it says so itself (`fromAnotherDevice`), and a Switch Google account running here stays this computer's (Q230, Q326): as for a paired phone, its page and code id are left out and Cancel is refused.
    let elsewhere = params.get("fromAnotherDevice").and_then(Value::as_bool) == Some(true)
        || params.get(super::ON_PHONE).and_then(Value::as_bool) != Some(false);
    let answer = |now: bool| {
        let mut view = answer(paths, provider, now);
        if elsewhere {
            crate::agent_sign_in::hide_switch_from_phone(&mut view);
        }
        view
    };
    match operation {
        "cliLoginStatus" => {
            let now = params.get("now").and_then(Value::as_bool) == Some(true);
            Ok(answer(now))
        }
        "cliLoginStart" => {
            let (agent, _) = cli(provider)
                .ok_or_else(|| bad("This account has no sign-in of its own on this computer."))?;
            if provider == UsageProvider::Antigravity && !super::antigravity::supported_here() {
                return Err(bad(
                    "Antigravity works only on Linux, macOS and Windows computers.",
                ));
            }
            crate::agent_sign_in::start_from_accounts(&home, agent, elsewhere).map_err(bad)?;
            Ok(answer(false))
        }
        "cliLoginCancel" => {
            if let Some((agent, _)) = cli(provider) {
                if agent == "antigravity" {
                    crate::agent_sign_in::cancel_antigravity(elsewhere).map_err(bad)?;
                } else {
                    crate::agent_sign_in::chat_stop(agent).map_err(bad)?;
                }
            }
            Ok(answer(false))
        }
        _ => Err(bad("Unknown sign-in operation.")),
    }
}
