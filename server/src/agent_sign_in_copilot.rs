//! The GitHub Copilot CLI's own sign-in, for Settings › Accounts' Add account: whether `copilot` on
//! this computer is signed in, and the code its device sign-in (`copilot login --device-code`)
//! prints for the person to enter on GitHub.
//!
//! CDXC:AgentProviders 2026-12-14 WHY: the Copilot CLI (1.0.121) has no status command, and its
//! token sits in the system credential store (or, without one, a file Ghostex must not read). Who
//! is signed in is kept apart from the token, in the CLI's own state file `config.json` under
//! `COPILOT_HOME` (default `~/.copilot`): `lastLoggedInUser` and `loggedInUsers`, each a `{host,
//! login}` (its schema, `GlobalStateLoadResult`, says stored credentials are absent from that
//! shape; older CLIs wrote the same fields in snake case). Only those fields are read. A token in
//! `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`, which the CLI prefers over its own
//! sign-in, also counts as signed in; only whether the variable is set is looked at.
//! SEE-ALSO: agent_sign_in.rs (the `copilot` entry of `commands`), accounts/usage_only/cli_login.rs.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One account the CLI has signed in to.
#[derive(Deserialize)]
struct LoggedInUser {
    #[serde(default)]
    login: String,
}

/// The two fields of the CLI's `config.json` that say who is signed in; every other field (trusted
/// folders, plugins, a plain-text token on a computer without a credential store) is skipped.
#[derive(Deserialize, Default)]
struct SignedInState {
    #[serde(default, rename = "lastLoggedInUser", alias = "last_logged_in_user")]
    last: Option<LoggedInUser>,
    #[serde(default, rename = "loggedInUsers", alias = "logged_in_users")]
    all: Vec<LoggedInUser>,
}

/// The CLI's folder: `COPILOT_HOME`, else `~/.copilot`.
fn copilot_home(home: &Path) -> PathBuf {
    std::env::var_os("COPILOT_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".copilot"))
}

/// What the CLI's state file says, without its comment lines (the CLI accepts `//` comments in its
/// JSON files). `None` when there is no file or it can't be read.
fn state(home: &Path) -> Option<SignedInState> {
    let text = std::fs::read_to_string(copilot_home(home).join("config.json")).ok()?;
    let json: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&json).ok()
}

/// A token variable the CLI would sign in with is set (its value is never read).
fn token_variable_set() -> bool {
    ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Whether the CLI is signed in; a missing or unreadable state file is signed out.
pub(crate) fn signed_in(home: &Path) -> bool {
    who(home).is_some()
        || state(home).is_some_and(|state| !state.all.is_empty())
        || token_variable_set()
}

/// The GitHub login the CLI last signed in with, when its state file names one.
pub(crate) fn who(home: &Path) -> Option<String> {
    let state = state(home)?;
    state
        .last
        .into_iter()
        .chain(state.all)
        .map(|user| user.login.trim().to_string())
        .find(|login| !login.is_empty())
}

/// The code the device sign-in prints: "To authenticate, visit https://github.com/login/device and
/// enter code ABCD-1234" (GitHub's codes are two groups of four letters or digits).
pub(crate) fn user_code(screen: &str) -> Option<String> {
    let lower = screen.to_ascii_lowercase();
    let after = &screen[lower.find("enter code")? + "enter code".len()..];
    after
        .split_whitespace()
        .take(4)
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
        .find(|word| {
            let mut halves = word.split('-');
            matches!(
                (halves.next(), halves.next(), halves.next()),
                (Some(first), Some(second), None)
                    if first.len() == 4
                        && second.len() == 4
                        && word
                            .chars()
                            .all(|c| c == '-' || c.is_ascii_uppercase() || c.is_ascii_digit())
            )
        })
        .map(str::to_string)
}
