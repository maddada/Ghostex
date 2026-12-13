//! Whether an agent CLI on this computer is signed in, and its own browser sign-in, for first-run
//! setup's Agents panel (`/api/agentSignIn`).
//!
//! CDXC:Onboarding 2026-11-11 DECISION:
//! User, on the first-run page (step 15, the agent is missing or signed out), picked "Check install and sign-in during setup": the Agents panel checks that the chosen agent is installed and signed in, says so, and offers the sign-in when it is not, so the first message does not end on a "Sign in to Claude" card. This reads the CLI's own status command (`claude auth status --json`, `codex login status`, `agy models`) and runs its own login command (`claude auth login`, `codex login`, `agy acp --login`), whose sign-in page the panel opens; Ghostex never keeps the credential, and a code the page shows goes straight into the login (`send_code`). Agents without a status command answer `signedIn: null` (unknown) and the panel says nothing about them.
//! WHY: the status read is its own call, not a field of `/api/readAgentHookStatus`: that read runs before every agent launch and takes milliseconds, while a CLI status command can take seconds.
//! SEE-ALSO: apps/desktop/src/app/window/onboarding/sign_in.rs (the panel), accounts/default_login.rs (the same `claude auth status` read for cswap's default login), accounts/setup.rs (Settings > Accounts' sign-in of a saved account, which this does not touch).

use std::{
    collections::HashMap,
    io::{Read, Write},
    path::Path,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, PtySize};
use serde_json::{json, Map, Value};

use crate::accounts::setup_terminal::{LoginTerminal, COLS, ROWS};
use crate::domain::DomainStateError;
use crate::server::AppState;

/// How long a status command may take before the answer is "unknown".
const STATUS_LIMIT: Duration = Duration::from_secs(12);
/// How long a sign-in waits for the browser before it is stopped.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(15 * 60);
/// How long a finished sign-in's result stays readable, so the panel and every chat waiting on it
/// all see how it ended.
const FINISHED_REPORTED_FOR: Duration = Duration::from_secs(2 * 60);
/// How long a status read that asks the agent's server (`agy models`) is reused before the panel
/// may run it again, and the longest wait between two of the sign-in watcher's checks.
const ACCOUNT_CHECK_FRESH_FOR: Duration = Duration::from_secs(30);
/// The sign-in watcher's waits before each check while an agy sign-in runs, in seconds; every one
/// after these waits [`ACCOUNT_CHECK_FRESH_FOR`].
const WATCH_BACKOFF: [u64; 3] = [5, 10, 20];

/// The longest code a login takes, in bytes: Google's codes are about 80 characters and Claude's
/// about 100. A terminal line ends at 1024 bytes in canonical mode (macOS), so the line written
/// stays under it.
const CODE_LIMIT: usize = 1000;

/// Where a sign-in was started, so each place can say whose sign-in it shows: there is one per
/// agent, and a start from anywhere reuses the one that runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A chat's sign-in card.
    Chat,
    /// First-run setup, or Settings > Agents' private-profile row (`/api/agentSignIn`).
    Setup,
    /// Settings > Accounts' Antigravity entry, on the computer or the paired phone.
    Settings,
}

impl Origin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Setup => "setup",
            Self::Settings => "settings",
        }
    }
}

/// Runs once, when the login exits signed in.
type AfterSignIn = Box<dyn FnOnce() + Send>;

/// How a sign-in starts: from where, whether it is Switch Google account, and what to do once it
/// signed in.
pub(crate) struct Start {
    pub(crate) origin: Origin,
    /// Switch Google account: agy is still signed in to the old account while this login runs.
    pub(crate) switching: bool,
    /// What a start that would begin a new login does when the agent reads signed in
    /// ([`IfSignedIn`]).
    pub(crate) if_signed_in: IfSignedIn,
    pub(crate) after_sign_in: Option<AfterSignIn>,
    /// The person pressed Sign in on another device than this computer (a paired phone, or the
    /// owner's other desktop): its browser does the signing in ([`Kind`]).
    pub(crate) from_another_device: bool,
    /// From another device, Codex's usual sign-in instead of its code sign-in ("Sign in another
    /// way"): the device pastes the address its last page tried to load.
    pub(crate) codex_browser: bool,
}

/// What the person does on the sign-in page, and what the card takes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The page finishes by itself on this computer (a localhost return), or polls.
    Browser,
    /// The page ends on a code to paste back (Antigravity, Claude Code's printed link).
    Code,
    /// Codex's code sign-in: the card shows a one-time code to enter on the page.
    DeviceCode,
    /// Codex's usual sign-in finished from another device: the card takes the address of the page
    /// it ended on (agent_sign_in_address.rs).
    Address,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Code => "code",
            Self::DeviceCode => "deviceCode",
            Self::Address => "address",
        }
    }
}

impl Start {
    fn from(origin: Origin) -> Self {
        Self {
            origin,
            switching: false,
            if_signed_in: IfSignedIn::Start,
            after_sign_in: None,
            from_another_device: false,
            codex_browser: false,
        }
    }
}

/// What a start that would begin a new login does with an agent that may already be signed in:
/// read it fresh first ([`signed_out_now`]) unless it is [`IfSignedIn::Start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IfSignedIn {
    /// Start the login without asking (setup, the profile, Switch Google account, the chat card of
    /// an agent whose status is local).
    Start,
    /// Start nothing and answer signed in: Settings > Accounts' Sign in and an Antigravity chat
    /// card's.
    Finish,
}

/// What a paired phone's Sign in says when agy reads signed in: changing the account is Switch
/// Google account, on the computer only. The computer shows the entry signed in instead.
pub(crate) const ALREADY_SIGNED_IN: &str =
    "Antigravity is already signed in. To use another Google account, use Switch Google account on the computer.";

/// What Sign in says when the agent's sign-in state can't be read.
const SIGN_IN_STATE_UNKNOWN: &str =
    "Ghostex couldn't check whether Antigravity is signed in. Try again in a moment.";

/// What a paired phone is told when it tries to start, cancel or finish while Switch Google
/// account runs: the switch belongs to the computer ([`hide_switch_from_phone`]).
pub(crate) const SWITCH_ON_COMPUTER: &str =
    "Switch Google account is running on the computer. Finish or cancel it there.";

/// What a start says while the other Antigravity sign-in (the user's own or the private
/// profile's) is open.
const OTHER_ANTIGRAVITY_SIGN_IN_OPEN: &str =
    "Another Antigravity sign-in is open. Finish or cancel it first.";

/// What Switch Google account says when agy ended its login at once, still signed in, without a
/// sign-in page.
const SWITCH_KEPT_ACCOUNT: &str = "Antigravity kept the same account and showed no sign-in page. To use another account, sign out in Antigravity first.";

/// The agents whose CLI can say whether it is signed in, with the executable, its status
/// arguments and its login arguments.
struct SignInCommands {
    executable: &'static str,
    status: &'static [&'static str],
    login: &'static [&'static str],
    /// The sign-in page can end on a code that the login waits for, pasted into its terminal
    /// (`send_code`): Antigravity always, Claude Code when its printed link was used.
    takes_code: bool,
    /// The status command asks the agent's own server on the user's account (`agy models`), so
    /// it runs as little as it can: see [`reading`].
    status_asks_account: bool,
}

fn commands(agent_id: &str) -> Option<SignInCommands> {
    Some(match agent_id {
        // CDXC:AgentProviders 2026-12-01 DECISION: Q217 ("Claude Code gets the same box?"): "Yes". The link `claude auth login` prints ("Browser didn't open? Use the URL below") ends on a page with a code to paste back ("Paste code here if prompted"); the browser it opens itself finishes on localhost without one.
        "claude" => SignInCommands {
            executable: "claude",
            status: &["auth", "status", "--json"],
            login: &["auth", "login"],
            takes_code: true,
            status_asks_account: false,
        },
        // `codex login` finishes on a localhost page on this computer and takes no pasted code.
        "codex" => SignInCommands {
            executable: "codex",
            status: &["login", "status"],
            login: &["login"],
            takes_code: false,
            status_asks_account: false,
        },
        // CDXC:AgentProviders 2026-12-08 DECISION: Q916 (every Native agent gets the sign-in card). `grok login` (grok 1.0.100: "Sign in to Grok") prints its auth.x.ai page and finishes on a loopback page on this computer, like `codex login`, so it takes no pasted code here (its "Paste the URL here" fallback is for a browser elsewhere). `grok` has no status command: `grok models` prints "You are not authenticated." when signed out, and exits 0 either way.
        "grok" => SignInCommands {
            executable: "grok",
            status: &["models"],
            login: &["login"],
            takes_code: false,
            status_asks_account: false,
        },
        // CDXC:AgentProviders 2026-12-14 DECISION: Q1508 ("Yes, like Claude and Codex", one account per computer for every agent but Claude and Codex: "i just want to manage logging in using their cli basically if user isn't logged in already"). Settings › Accounts' Add account signs the Copilot CLI in with its own device sign-in, `copilot login --device-code` (Copilot CLI 1.0.121): it prints "To authenticate, visit https://github.com/login/device and enter code XXXX-XXXX", waits, and exits once the code is entered on GitHub; the step shows that code. It has no status command: whether it is signed in is read from its own state file (agent_sign_in_copilot.rs), so `status` is never run.
        "copilot" => SignInCommands {
            executable: "copilot",
            status: &[],
            login: &["login", "--device-code"],
            takes_code: false,
            status_asks_account: false,
        },
        // CDXC:Onboarding 2026-11-21 DECISION: User: Antigravity is "one of the fully supported options in the onboarding". `agy` has no status command: `agy models` lists the models only when signed in ("Please sign in to view available models" otherwise, exit 1; agy 1.5.13).
        // CDXC:AgentProviders 2026-12-01 DECISION: Q215 ("Build it"), after the user's real try: "not work. needs me enter code for antigravity but no input box there". Google's sign-in for agy ends on `antigravity.google/oauth-callback`, a page that shows a code to paste back into agy; nothing returns to this computer by itself. So the sign-in runs `agy acp --login` (agy's own "Log in with Google interactively, then exit (ACP terminal auth)", agy 1.5.20): it prints the link on one line, opens no browser, reads one line (the code, or the whole address of the last page) and exits, failing with "couldn't log in: …" on a refused code. It replaces a plain `agy`, whose menu needed an Enter, whose screen broke the link into indented rows Ghostex could not read, and which never exited after a refused code. `--cli_dir_name ghostex-acp` puts its log beside the Native chat's; the sign-in itself is the one every agy on this computer shares (the system keyring).
        "antigravity" => SignInCommands {
            executable: "agy",
            status: &["models"],
            login: &["acp", "--login", "--cli_dir_name", "ghostex-acp"],
            takes_code: true,
            status_asks_account: true,
        },
        // The private profile's sign-in row (acp/antigravity_profile.rs): the same `agy acp
        // --login`, run with the profile's config folder (`profile_environment`) and given
        // `--gemini-dir` with it (`start`), so its page ends on the same code. No
        // `--cli_dir_name`: inside the profile it would only rename a folder.
        // CDXC:AgentProviders 2026-12-01 DECISION: Q231 ("Yes, on the computer only"): Settings > Agents' Private profile Sign in gets the same code box as Settings > Accounts, on this computer only (the route refuses the profile to phones).
        crate::acp::antigravity_profile::SIGN_IN_AGENT => SignInCommands {
            executable: "agy",
            status: &["models"],
            login: &["acp", "--login"],
            takes_code: true,
            status_asks_account: true,
        },
        _ => return None,
    })
}

/// Whether the agent's sign-in can end on a code to paste back ([`send_code`]).
pub(crate) fn takes_code(agent_id: &str) -> bool {
    commands(agent_id).is_some_and(|commands| commands.takes_code)
}

/// The login a start runs: its kind, its arguments, and whether the browser it would open on this
/// computer is turned off (the person signs in on the device that asked).
///
/// CDXC:AgentProviders 2026-12-12 DECISION: User picked "That, plus a code sign-in for Codex" (Q1436) after Sign in on their MacBook for a chat on their Arch PC dead-ended: a sign-in pressed on another device than the computer is finished in that device's browser. Antigravity and Claude Code end on a code the device pastes back (Claude's own browser opener is turned off with `BROWSER=true`, as Settings › Accounts does); Codex, whose usual page returns to this computer's localhost, runs its code sign-in (`codex login --device-auth`), whose one-time code the card shows, and "Sign in another way" runs the usual one with the last page's address pasted back (agent_sign_in_address.rs, Q1438).
fn login_for(
    agent_id: &str,
    commands: &SignInCommands,
    how: &Start,
) -> (Kind, Vec<&'static str>, bool) {
    let mut arguments = commands.login.to_vec();
    match agent_id {
        "codex" if how.from_another_device && how.codex_browser => (Kind::Address, arguments, true),
        "codex" if how.from_another_device => {
            arguments.push("--device-auth");
            (Kind::DeviceCode, arguments, false)
        }
        // The code goes on GitHub's page, which Settings opens itself.
        "copilot" => (Kind::DeviceCode, arguments, true),
        _ if commands.takes_code => (Kind::Code, arguments, how.from_another_device),
        _ => (Kind::Browser, arguments, false),
    }
}

/// The code a device sign-in printed for the person to enter on the agent's page.
fn device_code(agent_id: &str, screen: &str) -> Option<String> {
    if agent_id == "copilot" {
        crate::agent_sign_in_copilot::user_code(screen)
    } else {
        one_time_code(screen)
    }
}

/// The one-time code a Codex code sign-in prints after "Enter this one-time code" (`ABCD-12345`).
fn one_time_code(screen: &str) -> Option<String> {
    let after = &screen[screen.find("one-time code")? + "one-time code".len()..];
    after
        .split_whitespace()
        .take(12)
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
        .find(|word| {
            (7..=20).contains(&word.len())
                && word.contains('-')
                && word
                    .chars()
                    .all(|c| c == '-' || c.is_ascii_uppercase() || c.is_ascii_digit())
        })
        .map(str::to_string)
}

/// The login terminal's input, shared by the thread that answers the terminal's queries and
/// [`send_code`].
type LoginInput = Arc<Mutex<Box<dyn std::io::Write + Send>>>;

/// A sign-in started from setup, by agent id.
struct SignIn {
    /// This sign-in's own number: the threads of a cancelled one see a new sign-in for the same
    /// agent as not theirs.
    id: u64,
    /// The id its page and code box carry ([`new_public_sign_in_id`]).
    public_id: String,
    started: Instant,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    /// The sign-in page the CLI printed, for when the browser did not open.
    url: Option<String>,
    /// Set once the login command exited: whether it said it succeeded.
    finished: Option<bool>,
    /// When it finished: its result is reported to every status read for
    /// [`FINISHED_REPORTED_FOR`], then forgotten.
    finished_at: Option<Instant>,
    /// The login was stopped because the browser sign-in stayed open past [`SIGN_IN_LIMIT`].
    timed_out: bool,
    /// The login terminal's input, while the login runs.
    input: Option<LoginInput>,
    /// This sign-in's login takes the page's code (`takes_code` of its agent's commands), or the
    /// address of its last page ([`Kind::Address`]).
    takes_code: bool,
    kind: Kind,
    /// Codex's code sign-in: the one-time code to enter on its page.
    user_code: Option<String>,
    /// The code went to the login: one per sign-in, since the link that made it is spent.
    code_sent: bool,
    /// What the login's screen said after the code, as one of Ghostex's fixed reasons.
    failure: Option<CodeFailure>,
    /// Where it was started ([`Origin`]).
    origin: Origin,
    /// Switch Google account: the old account stays signed in until this login exits signed in.
    switching: bool,
    /// Switch Google account's login ended at once, still signed in, without a page
    /// ([`SWITCH_KEPT_ACCOUNT`]).
    kept_account: bool,
    /// Runs once, when the login exits signed in.
    after_sign_in: Option<AfterSignIn>,
}

/// Why a login that was given a code ended still signed out, from phrases agy and Claude Code
/// print. Only the reason is kept, never the login's own words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeFailure {
    /// The code was wrong, spent or from an older page.
    Refused,
    /// The login could not reach its sign-in server.
    Offline,
    /// Anything else.
    Other,
}

impl CodeFailure {
    /// The sentence a card or setup shows for it.
    pub(crate) fn sentence(self) -> &'static str {
        match self {
            Self::Refused => {
                "That code wasn't accepted. Try again, and paste the code from the new page."
            }
            Self::Offline => {
                "The sign-in couldn't reach its server to check the code. Check the internet connection, then try again."
            }
            Self::Other => "The sign-in stopped after the code went in. Try again.",
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Refused => "refused",
            Self::Offline => "offline",
            Self::Other => "other",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "refused" => Some(Self::Refused),
            "offline" => Some(Self::Offline),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// The fixed reason a login's screen gives after its code, if it gives one.
fn classify(screen: &str) -> Option<CodeFailure> {
    let lower = screen.to_ascii_lowercase();
    const OFFLINE: &[&str] = &[
        "no such host",
        "dial tcp",
        "connection refused",
        "network is unreachable",
        "i/o timeout",
        "enotfound",
        "econnrefused",
        "econnreset",
        "etimedout",
        "getaddrinfo",
    ];
    const REFUSED: &[&str] = &[
        "invalid_grant",
        "invalid code",
        "invalid authorization code",
        "status code 400",
        "token exchange failed",
    ];
    if OFFLINE.iter().any(|phrase| lower.contains(phrase)) {
        Some(CodeFailure::Offline)
    } else if REFUSED.iter().any(|phrase| lower.contains(phrase)) {
        Some(CodeFailure::Refused)
    } else if lower.contains("couldn't log in") || lower.contains("login failed") {
        Some(CodeFailure::Other)
    } else {
        None
    }
}

static SIGN_INS: LazyLock<Mutex<HashMap<String, SignIn>>> = LazyLock::new(Default::default);

/// The sign-in that last ended signed in, by agent: its public id and when. Status reads forget a
/// finished sign-in as soon as the agent reads signed in, so this is what lets the place that
/// showed it say Connected ([`antigravity_settings_state`]).
static SIGNED_IN: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
    LazyLock::new(Default::default);

fn remember_signed_in(agent_id: &str, public_id: String) {
    SIGNED_IN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(agent_id.to_string(), (public_id, Instant::now()));
}

static NEXT_SIGN_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A new sign-in's public id (`signInId`), the one its page and code box carry: 16 random bytes in
/// hex, so no id says anything about another.
fn new_public_sign_in_id() -> String {
    use rand::Rng;
    let mut random = [0_u8; 16];
    rand::rng().fill_bytes(&mut random);
    hex::encode(random)
}

/// Held while an agent's status is read from its CLI, so two status calls at once for that
/// agent (or one and its sign-in watcher) run it once: the second reuses the reading the first made.
static STATUS_READ_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn status_read_lock(agent_id: &str) -> Arc<Mutex<()>> {
    STATUS_READ_LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(agent_id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Sign-in starts, by agent id, run one at a time: two starts at once (a chat card and Settings,
/// or two chat cards) see each other's sign-in and reuse or replace it, so one login runs.
static START_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(Default::default);

/// CDXC:Security 2026-12-01 WHY: the user's own agy and the private profile keep their Google sign-in in the one keyring entry every agy on this computer shares, so their sign-ins share one start lock and only one of them runs at a time ([`OTHER_ANTIGRAVITY_SIGN_IN_OPEN`]).
fn start_lock(agent_id: &str) -> Arc<Mutex<()>> {
    let key = if is_antigravity(agent_id) {
        "antigravity"
    } else {
        agent_id
    };
    START_LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// The last status read of an agent whose status command asks its server, by agent id.
#[derive(Clone, Default)]
struct Reading {
    at: Option<Instant>,
    signed_in: Option<bool>,
    needs_update: Option<String>,
}

static READINGS: LazyLock<Mutex<HashMap<String, Reading>>> = LazyLock::new(Default::default);

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// `/api/agentSignIn` with `operation` `status`, `check` (the panel's Check again: read now),
/// `start` or `cancel` and an `agentId`.
pub(crate) fn dispatch(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let agent_id = params
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 64)
        .ok_or_else(|| bad("agentId is required"))?
        .to_string();
    let home = state.paths.home_dir.clone();
    let operation = params.get("operation").and_then(Value::as_str);
    // Copilot's sign-in shows a code to enter on GitHub, which only Settings › Accounts' Add
    // account draws (accounts/usage_only/cli_login.rs): setup's panel keeps answering "can't tell"
    // for it, as before Copilot had a sign-in here.
    if agent_id == "copilot" {
        return match operation {
            Some("status" | "check" | "cancel") => Ok(json!({
                "agentId": agent_id,
                "signedIn": null,
                "signingIn": false,
                "signInUrl": null,
                "signInFailed": false,
                "needsUpdate": null,
            })),
            _ => Err(bad(
                "Sign Copilot in from Settings > Accounts > Add account.",
            )),
        };
    }
    // The private profile answers for itself first: off, or on a computer that cannot run it,
    // nothing is started or made (`profile_answer`).
    if agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT {
        if let Some(answer) = profile_answer(operation) {
            return answer;
        }
    }
    match operation {
        Some("status") => Ok(status(state, &home, &agent_id, false)),
        Some("check") => Ok(status(state, &home, &agent_id, true)),
        Some("start") => {
            // An agy older than 1.5.1 is not signed in to: the answer says to update it instead.
            if reading(&home, &agent_id, false).needs_update.is_none() {
                start(&home, &agent_id, Start::from(Origin::Setup))?;
            }
            Ok(status(state, &home, &agent_id, false))
        }
        Some("cancel") => {
            stop(&agent_id);
            Ok(status(state, &home, &agent_id, false))
        }
        // Sign out, for the private profile only: every other agent signs out in its own app.
        // It deletes the profile's own account file and never runs agy's sign-out
        // (antigravity_profile.rs `sign_out`); the status read after it asks agy whether it is
        // signed in, as every check does.
        Some("signOut") if agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT => {
            stop(&agent_id);
            crate::acp::antigravity_profile::sign_out(&home).map_err(bad)?;
            READINGS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&agent_id);
            Ok(status(state, &home, &agent_id, true))
        }
        _ => Err(bad("Unknown agent sign-in operation.")),
    }
}

/// What Switch Google account says while another Antigravity sign-in is open.
pub(crate) const SIGN_IN_OPEN: &str = "A sign-in is open. Finish or cancel it first.";

/// Settings > Accounts' Sign in and Switch Google account on the Antigravity entry
/// (accounts/usage_only/antigravity.rs): `agy acp --login`, the sign-in a chat's card and setup
/// run, so its page ends on the code box wherever it shows. Sign in reuses a sign-in that already
/// runs (a chat's or setup's); Switch Google account is refused while one runs ([`SIGN_IN_OPEN`]).
///
/// CDXC:AgentProviders 2026-12-01 DECISION:
/// Q228 ("Build it as drawn"): Settings > Accounts' Antigravity Sign in and Switch Google account get the chat card's code box, so they run the same `agy acp --login` as the card (one sign-in per computer, so a code pasted in either place finishes it). Q229 ("Keep the old account until the new code works"): Switch Google account never signs agy out; the old account stays until the new login exits signed in, and Cancel, a refused code, the time limit, or agy ending the login at once without a page (it won't sign in while signed in) leave it signed in, the last with [`SWITCH_KEPT_ACCOUNT`]. Supersedes the plain `agy` these ran until the user decided on a box (Q219).
///
/// CDXC:Security 2026-12-01 WHY: Sign in only signs in a signed-out agy; changing the account is Switch Google account, which only the computer may start (accounts_http.rs). So a Sign in that would start a new login first reads agy fresh, under the start lock, and starts one only if it reads signed out ([`signed_out_now`]): signed in, the computer shows the entry signed in and a phone is told to use Switch Google account on the computer (accounts/usage_only/antigravity.rs `switch_account`). One that finds another Sign in running follows it instead.
/// `Ok(true)` when Sign in found agy signed in and started nothing.
pub(crate) fn start_antigravity_from_settings(home: &Path, how: Start) -> Result<bool, String> {
    antigravity_ready_to_sign_in(home)?;
    start(home, "antigravity", how).map_err(|error| error.message)
}

/// Settings › Accounts' Add account (accounts/usage_only/cli_login.rs): the agent's sign-in on the
/// computer's own login, as `/api/agentSignIn` answers it.
pub(crate) fn accounts_status(home: &Path, agent_id: &str, now: bool) -> Value {
    status_reading(home, agent_id, now, false)
}

/// Settings › Accounts' Add account: runs the agent CLI's own login when the CLI reads signed out,
/// or follows the one that already runs. `Ok(true)` when it reads signed in and nothing started.
pub(crate) fn start_from_accounts(home: &Path, agent_id: &str) -> Result<bool, String> {
    let mut how = Start::from(Origin::Settings);
    if is_antigravity(agent_id) {
        how.if_signed_in = IfSignedIn::Finish;
        return start_antigravity_from_settings(home, how);
    }
    if reading(home, agent_id, true).signed_in == Some(true) {
        return Ok(true);
    }
    start(home, agent_id, how).map_err(|error| error.message)
}

/// A running Switch Google account's page and the id its code answers, taken out of a status
/// answer for a paired phone: the switch stays on the computer from start to finish (Q326 in
/// accounts_http.rs `refuse_non_user_account_op`). The phone's Cancel, Sign in and code are
/// refused meanwhile with [`SWITCH_ON_COMPUTER`] ([`cancel_antigravity`], [`send_code`],
/// `reuse_running`).
pub(crate) fn hide_switch_from_phone(status: &mut Value) {
    if status["switching"] != true && status["switchEnded"] != true {
        return;
    }
    for field in [
        "url",
        "signInUrl",
        "signInId",
        "endedSignInId",
        "keptAccount",
    ] {
        if let Some(value) = status.get_mut(field) {
            *value = Value::Null;
        }
    }
}

/// Settings > Accounts' Cancel of the Antigravity sign-in: a paired phone can't cancel Switch
/// Google account ([`hide_switch_from_phone`]).
pub(crate) fn cancel_antigravity(on_phone: bool) -> Result<(), String> {
    let removed = {
        let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
        if on_phone
            && sign_ins
                .get("antigravity")
                .is_some_and(|sign_in| sign_in.switching)
        {
            // A switch that just ended is the computer's too: its error is still to be read there.
            return Err(SWITCH_ON_COMPUTER.to_string());
        }
        sign_ins.remove("antigravity")
    };
    if let Some(mut killer) = removed.and_then(|mut sign_in| sign_in.killer.take()) {
        let _ = killer.kill();
    }
    Ok(())
}

/// The other Antigravity sign-in than `agent_id`'s (the user's own agy and the private profile),
/// `None` for any other agent.
fn other_antigravity(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "antigravity" => Some(crate::acp::antigravity_profile::SIGN_IN_AGENT),
        crate::acp::antigravity_profile::SIGN_IN_AGENT => Some("antigravity"),
        _ => None,
    }
}

/// Whether the agent reads signed out now (`Ok(true)`) or signed in (`Ok(false)`), from a fresh
/// read of its CLI: `now` skips the kept reading, which a running sign-in or the last 30 s would
/// otherwise hand back unread. Unreadable is an error with the sentence to show.
fn signed_out_now(home: &Path, agent_id: &str) -> Result<bool, DomainStateError> {
    match reading(home, agent_id, true).signed_in {
        Some(false) => Ok(true),
        Some(true) => Ok(false),
        None => Err(bad(SIGN_IN_STATE_UNKNOWN)),
    }
}

/// The Antigravity sign-in as Settings > Accounts draws it, on the computer and the paired phone:
/// `state` is `waiting` (its page is out, or about to be), `checking` (the code went in),
/// `failed` (with one of Ghostex's fixed sentences in `error`), `signedIn` or `idle`; `url` is
/// the page (https only), `signInId` the sign-in a pasted code is for, `switching` says it is
/// Switch Google account, and `startedFrom` where it was started (`chat`, `setup`, `settings`).
/// The caller is one of the user's own (accounts_http.rs), so the page and the id may go to it.
pub(crate) fn antigravity_settings_state(home: &Path) -> Value {
    let status = status_reading(home, "antigravity", false, false);
    let text = |key: &str| status[key].as_str().map(str::to_string);
    let state = if status["signingIn"] == true {
        if status["codeSent"] == true {
            "checking"
        } else {
            "waiting"
        }
    } else if status["signInFailed"] == true {
        "failed"
    } else {
        "idle"
    };
    // The sign-in that ended signed in a moment ago: the place that showed it says Connected. A
    // plain "signed in" would not do, since Switch Google account starts signed in.
    let signed_in_id = SIGNED_IN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get("antigravity")
        .filter(|(_, at)| at.elapsed() < FINISHED_REPORTED_FOR)
        .map(|(id, _)| id.clone());
    let error = (state == "failed").then(|| {
        text("signInError").unwrap_or_else(|| {
            if status["signInTimedOut"] == true {
                "The sign-in ran out of time. Try again.".to_string()
            } else {
                "The sign-in stopped before it finished. Try again.".to_string()
            }
        })
    });
    json!({
        "state": state,
        "url": text("signInUrl").filter(|url| url.starts_with("https://")),
        "signInId": text("signInId").or_else(|| text("endedSignInId")),
        "signedInId": signed_in_id,
        "takesCode": status["takesCode"] == true,
        "switching": status["switching"] == true,
        "switchEnded": status["switchEnded"] == true,
        "keptAccount": status["keptAccount"] == true,
        "startedFrom": text("startedFrom"),
        "error": error,
        // `refused`, `offline` or `other` when it ended after its code ([`CodeFailure`]).
        "codeFailure": text("codeFailure"),
        "needsUpdate": text("needsUpdate"),
    })
}

/// Whether this computer's agy can take a sign-in: the update instruction when it is too old.
/// Switch Google account asks before agy's sign-out, so an agy that is refused here is never
/// signed out first (the security review of PR #953, item 6). Only `agy --version`: asking
/// whether agy is signed in here would keep a "signed in" from just before the sign-out.
pub(crate) fn antigravity_ready_to_sign_in(home: &Path) -> Result<(), String> {
    match update_needed(home, "antigravity") {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

/// What the agent's CLI needs before Ghostex can use it: for an installed Antigravity older than
/// 1.5.1, or whose version `agy --version` doesn't tell within 5 s (Q5211, "Refuse": see
/// acp/startup_error.rs), the update instruction a Native chat also shows; `None` otherwise.
///
/// CDXC:AgentProviders 2026-11-27 DECISION:
/// User: after `initialize`, an agy older than 1.5.1 fails cleanly with "update Antigravity to
/// 1.5.1 or newer and try again", and setup's sign-in shows the same message instead of a
/// generic sign-in failure. The version comes from `agy --version` on this computer; setup offers
/// no Sign in for that agy, since a sign-in would only end on the refusal.
fn update_needed(home: &Path, agent_id: &str) -> Option<String> {
    if !is_antigravity(agent_id) {
        return None;
    }
    crate::accounts::helpers::probe_executable(home, "agy")?;
    let text = crate::agent_model_lineups::agy_version(home);
    // The same reader as the Native chat's gate: the first `major.minor[.patch]` in the text.
    crate::acp::startup_error::antigravity_update_needed(text.as_deref())
}

/// The user's own agy, or the private profile's.
fn is_antigravity(agent_id: &str) -> bool {
    agent_id == "antigravity" || agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT
}

/// What `/api/agentSignIn` answers for the private profile without doing any work: `off` while
/// the switch is off (Settings asks again when its own switch says on: the saved setting may not
/// have reached gxserver yet), or `unavailable` with why this computer cannot run the profile.
fn profile_idle(off: bool, unavailable: Option<&str>) -> Value {
    json!({
        "agentId": crate::acp::antigravity_profile::SIGN_IN_AGENT,
        "signedIn": null,
        "signingIn": false,
        "signInUrl": null,
        "signInFailed": false,
        "needsUpdate": null,
        "off": off,
        "unavailable": unavailable,
    })
}

/// CDXC:Security 2026-11-30 WHY:
/// The security review of PR #888 found that the profile's `status` and `check` made the profile's folders, linked every entry of the user's config folder into it and started agy, for any local caller and with the switch off. Now every operation on the profile is the user's on this computer (route_http/agents.rs), and here: while the switch is off, or on a computer that cannot run the profile (not Linux, or no keyring for agy to keep the sign-in in: antigravity_profile.rs `keyring_problem`), `status` and `check` answer "cannot tell" with the reason and `start` is refused, and no folder is made and no agy runs. Sign out and Cancel are let through: they only stop a sign-in started here and delete the profile's own account file. `None` hands the operation on.
fn profile_answer(operation: Option<&str>) -> Option<Result<Value, DomainStateError>> {
    use crate::acp::antigravity_profile as profile;
    if !matches!(operation, Some("status" | "check" | "start")) {
        return None;
    }
    let starting = operation == Some("start");
    let unavailable = if !profile::supported_here() {
        Some("Antigravity's private profile works only on Linux.")
    } else if !profile::turned_on() {
        if starting {
            return Some(Err(bad(
                "Turn on Private profile in Settings > Agents > Antigravity first.",
            )));
        }
        return Some(Ok(profile_idle(true, None)));
    } else {
        profile::keyring_problem()
    };
    unavailable.map(|reason| {
        if starting {
            Err(bad(reason))
        } else {
            Ok(profile_idle(false, Some(reason)))
        }
    })
}

/// CDXC:Security 2026-11-30 WHY:
/// What the private profile's sign-in and sign-in check change about the agy they run: agy gets the profile's config folder (where it keeps which Google account is its own) and none of the inherited Google or agy variables (acp/antigravity_profile.rs `environment`). The sign-in is `agy acp --login` given the profile's `--gemini-dir` too (`start`); the check is `agy models`, which takes no `--gemini-dir`, so for those seconds agy reads the user's own `.gemini` (its MCP servers start, as at every agy start), and no turn runs. The token itself is the one keyring entry every agy on this computer shares (the 2026-11-30 note in acp/antigravity_profile.rs), so a sign-in here signs the user's own agy in too; that is why the profile is refused where agy would use a token file instead, and why its sign-out is not agy's. Only a sign-in makes the profile's folders (`prepare`); the check never does, and asks the user's own agy while the profile's agy has no config folder yet. `None` for every other agent; `Some(Err)` when the folders cannot be made, and then nothing is run.
fn profile_environment(
    home: &Path,
    agent_id: &str,
    prepare: bool,
) -> Option<Result<(Vec<std::ffi::OsString>, (&'static str, std::path::PathBuf)), String>> {
    if agent_id != crate::acp::antigravity_profile::SIGN_IN_AGENT {
        return None;
    }
    if prepare {
        if let Err(error) = crate::acp::antigravity_profile::prepare(home) {
            return Some(Err(error.to_string()));
        }
    }
    Some(Ok(crate::acp::antigravity_profile::environment(home)))
}

/// Whether a sign-in started here is still running for the agent.
fn sign_in_running(agent_id: &str) -> bool {
    SIGN_INS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(agent_id)
        .is_some_and(|sign_in| sign_in.finished.is_none())
}

/// Whether sign-in `id` is the agent's sign-in and still running (not cancelled, not replaced by
/// a newer one, not finished).
fn sign_in_current(agent_id: &str, id: u64) -> bool {
    SIGN_INS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(agent_id)
        .is_some_and(|sign_in| sign_in.id == id && sign_in.finished.is_none())
}

/// The agent's sign-in and update state, read now or reused.
///
/// CDXC:AgentProviders 2026-11-27 DECISION:
/// The Fable review of the Antigravity work found setup's sign-in ran `agy models` (a call to
/// Google on the user's account) every 2 s from the panel and every 5 s from the sign-in watcher,
/// for up to 15 minutes. Now the panel's read runs agy once when the panel opens (or the chosen
/// agent changes), once when the login exits, and once per Check again; any other read within
/// [`ACCOUNT_CHECK_FRESH_FOR`], and every read while the sign-in runs, reuses the last one. While
/// it runs only the watcher checks, after 5, 10 and 20 s and then every 30 s. The re-review found
/// a cancelled sign-in's watcher kept running beside the next one's (each sign-in now has an id
/// its threads compare), two status calls at once both ran agy (a lock now holds the read, and a
/// call that waited reuses the reading made meanwhile), and nothing made the read at login exit
/// (the exit now drops the kept reading unless it already says signed in).
/// Claude Code and Codex read a local status and are read every time, as before.
fn reading(home: &Path, agent_id: &str, now: bool) -> Reading {
    let asks_account = commands(agent_id).is_some_and(|commands| commands.status_asks_account);
    if !asks_account {
        return Reading {
            at: Some(Instant::now()),
            signed_in: read_signed_in(home, agent_id),
            needs_update: update_needed(home, agent_id),
        };
    }
    let asked = Instant::now();
    let read_lock = status_read_lock(agent_id);
    let _read = read_lock.lock().unwrap_or_else(|e| e.into_inner());
    let kept = READINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(agent_id)
        .cloned();
    if let Some(kept) = kept.filter(|kept| {
        kept.at.is_some_and(|at| {
            at >= asked
                || (!now && (sign_in_running(agent_id) || at.elapsed() < ACCOUNT_CHECK_FRESH_FOR))
        })
    }) {
        return kept;
    }
    let needs_update = update_needed(home, agent_id);
    // An agy too old for Ghostex is not asked whether it is signed in.
    let signed_in = if needs_update.is_some() {
        None
    } else {
        read_signed_in(home, agent_id)
    };
    let fresh = Reading {
        at: Some(Instant::now()),
        signed_in,
        needs_update,
    };
    READINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(agent_id.to_string(), fresh.clone());
    fresh
}

/// The agent's sign-in state: `signedIn` true, false or null (cannot tell), while a sign-in
/// started here is running, `signingIn` with the page it opened, and `needsUpdate` with the update
/// instruction when the CLI is too old for Ghostex (`update_needed`). `now` reads the CLI even
/// when the last read is recent (Check again).
///
/// This is setup's answer: with a Claude or Codex account saved in Settings > Accounts it says
/// signed in without reading the CLI (`has_saved_account`). A chat on the computer's own login
/// asks [`chat_progress`], which always reads the CLI.
fn status(state: &AppState, home: &Path, agent_id: &str, now: bool) -> Value {
    status_reading(home, agent_id, now, has_saved_account(state, agent_id))
}

/// [`status`], with `saved_account` saying whether to answer signed in without reading the CLI.
fn status_reading(home: &Path, agent_id: &str, now: bool, saved_account: bool) -> Value {
    let Reading {
        signed_in,
        needs_update,
        ..
    } = if saved_account {
        Reading {
            signed_in: Some(true),
            ..Reading::default()
        }
    } else {
        reading(home, agent_id, now)
    };
    if needs_update.is_some() {
        stop(agent_id);
    }
    let (running, takes_code) = {
        let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sign_in) = sign_ins.get_mut(agent_id) {
            if sign_in.finished.is_none() && sign_in.started.elapsed() > SIGN_IN_LIMIT {
                if let Some(mut killer) = sign_in.killer.take() {
                    let _ = killer.kill();
                }
                sign_in.input = None;
                sign_in.finished = Some(false);
                sign_in.finished_at = Some(Instant::now());
                sign_in.timed_out = true;
            }
        }
        // A sign-in started here says whether it takes a code; with none, what the agent's own
        // login would.
        let takes_code = sign_ins
            .get(agent_id)
            .map_or_else(|| takes_code(agent_id), |sign_in| sign_in.takes_code);
        let running = sign_ins
            .get(agent_id)
            .filter(|sign_in| sign_in.finished.is_none())
            .map(|sign_in| Running {
                url: sign_in.url.clone(),
                kind: sign_in.kind,
                user_code: sign_in.user_code.clone(),
                code_sent: sign_in.code_sent,
                public_id: sign_in.public_id.clone(),
                origin: sign_in.origin,
                switching: sign_in.switching,
            });
        (running, takes_code)
    };
    // Switch Google account runs while agy is still signed in to the old account, so "signed in"
    // says nothing about it: it runs, ends or fails by its login alone.
    let switching = running.as_ref().is_some_and(|running| running.switching);
    // agy signed in some other way (a terminal) while this login waits for its code: the login is
    // done with.
    if signed_in == Some(true)
        && !switching
        && commands(agent_id).is_some_and(|commands| commands.status_asks_account)
    {
        if let Some(running) = &running {
            stop(agent_id);
            remember_signed_in(agent_id, running.public_id.clone());
            return json!({
                "agentId": agent_id,
                "signedIn": true,
                "signingIn": false,
                "signInUrl": null,
                "signInFailed": false,
                "needsUpdate": needs_update,
                "takesCode": takes_code,
            });
        }
    }
    let (failed, timed_out, code_failure, ended_id, kept_account, ended_switch) = {
        let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
        // A finished sign-in is reported to every read for a while, then forgotten. One that
        // ended is forgotten as soon as a read says signed in, so a sign-out right after it reads
        // as signed out, not as a failed sign-in. A failed Switch Google account is kept: agy is
        // still signed in to the old account then, and the read reports the failed switch.
        if sign_ins.get(agent_id).is_some_and(|sign_in| {
            sign_in
                .finished_at
                .is_some_and(|at| at.elapsed() > FINISHED_REPORTED_FOR)
                || (sign_in.finished.is_some()
                    && signed_in == Some(true)
                    && !(sign_in.switching && sign_in.finished == Some(false)))
        }) {
            sign_ins.remove(agent_id);
        }
        match sign_ins
            .get(agent_id)
            .filter(|sign_in| sign_in.finished == Some(false))
        {
            Some(sign_in) => {
                // A switch that failed leaves the old account signed in, and failed all the same.
                let failed = sign_in.switching || signed_in != Some(true);
                // A login that exited after its code, and not at the time limit: why, as one of
                // Ghostex's fixed reasons.
                let code_failure = (failed && sign_in.code_sent && !sign_in.timed_out)
                    .then(|| sign_in.failure.unwrap_or(CodeFailure::Other));
                (
                    failed,
                    sign_in.timed_out,
                    code_failure,
                    Some(sign_in.public_id.clone()),
                    sign_in.kept_account,
                    sign_in.switching,
                )
            }
            None => (false, false, None, None, false, false),
        }
    };
    let signing_in = running.is_some() && (switching || signed_in != Some(true));
    let (url, code_sent, sign_in_id, origin, kind, user_code) = match running {
        Some(running) => (
            running.url,
            running.code_sent,
            Some(running.public_id),
            Some(running.origin.as_str()),
            Some(running.kind),
            running.user_code,
        ),
        None => (None, false, None, None, None, None),
    };
    // Every field after `needsUpdate` is newer than the 11.2.1 phones, which read none of them.
    // `signInError` is one of Ghostex's fixed sentences ([`CodeFailure`], [`SWITCH_KEPT_ACCOUNT`]),
    // never the login's own words.
    json!({
        "agentId": agent_id,
        "signedIn": signed_in,
        "signingIn": signing_in,
        "signInUrl": url,
        "signInFailed": failed,
        "signInTimedOut": failed && timed_out,
        "needsUpdate": needs_update,
        "takesCode": takes_code,
        "signInId": signing_in.then_some(sign_in_id).flatten(),
        "codeSent": signing_in && code_sent,
        "codeRefused": code_failure == Some(CodeFailure::Refused),
        "codeFailure": code_failure.map(CodeFailure::as_str),
        // Switch Google account ended at once without a page: trying it again ends the same way.
        "keptAccount": failed && kept_account,
        "signInError": if failed && kept_account {
            Some(SWITCH_KEPT_ACCOUNT)
        } else {
            code_failure.map(CodeFailure::sentence)
        },
        "switching": signing_in && switching,
        "startedFrom": signing_in.then_some(origin).flatten(),
        "endedSignInId": failed.then_some(ended_id).flatten(),
        // The sign-in that ended failed was Switch Google account ([`hide_switch_from_phone`]).
        "switchEnded": failed && ended_switch,
        // What the person does on the page ([`Kind`]) and Codex's one-time code for it.
        "signInKind": signing_in.then(|| kind.map(Kind::as_str)).flatten(),
        "userCode": signing_in.then_some(user_code).flatten(),
    })
}

/// A running sign-in as a status read sees it.
struct Running {
    url: Option<String>,
    kind: Kind,
    user_code: Option<String>,
    code_sent: bool,
    public_id: String,
    origin: Origin,
    switching: bool,
}

/// Where the agent's own sign-in stands, for a chat's sign-in card (session_chat_agent_sign_in.rs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChatSignIn {
    /// The CLI says it is signed in.
    SignedIn,
    /// The login runs: which one (`sign_in_id`), the page it printed when it printed one, whether
    /// it takes the page's code, and whether its code went in and is being checked.
    Running {
        sign_in_id: Option<String>,
        url: Option<String>,
        takes_code: bool,
        checking: bool,
        /// [`Kind::as_str`] of the running login, and Codex's one-time code.
        kind: Option<String>,
        user_code: Option<String>,
    },
    /// The login ended still signed out: stopped at the time limit, or it failed or was closed.
    /// `code_failure`: it ended after its code, and why.
    Ended {
        timed_out: bool,
        code_failure: Option<CodeFailure>,
    },
    /// No login runs and the CLI is not signed in (or can't tell).
    Idle,
}

/// Starts the agent's own browser sign-in for a chat: `Ok(true)` when the agent reads signed in and
/// nothing was started, `Ok(false)` once a login runs (a new one, or the one already running). An
/// agy too old for Ghostex is not signed in to: the error is the update instruction.
///
/// CDXC:Security 2026-12-01 WHY: a chat card's Sign in only signs in a signed-out agent and never joins Switch Google account. Antigravity's is read fresh under the start lock before a new login starts (the kept reading can be minutes old while a sign-in runs): signed in ends the card signed in, unreadable is refused. Claude Code and Codex read a local status, every time.
pub(crate) fn chat_start(
    home: &Path,
    agent_id: &str,
    from_another_device: bool,
    codex_browser: bool,
) -> Result<bool, String> {
    // Only `agy --version` here: whether agy is signed in is read once, under the start lock.
    if agent_id == "antigravity" {
        antigravity_ready_to_sign_in(home)?;
    } else if let Some(message) = reading(home, agent_id, false).needs_update {
        return Err(message);
    }
    let mut how = Start::from(Origin::Chat);
    how.from_another_device = from_another_device;
    how.codex_browser = codex_browser;
    if agent_id == "antigravity" {
        how.if_signed_in = IfSignedIn::Finish;
    } else if chat_signed_in(home, agent_id) == Some(true) {
        return Ok(true);
    }
    start(home, agent_id, how).map_err(|error| error.message)
}

/// Stops the agent's sign-in started here, if one runs: a chat card's Cancel. Switch Google
/// account is the computer Settings' to stop, so it is left running.
pub(crate) fn chat_stop(agent_id: &str) -> Result<(), String> {
    let removed = {
        let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
        // A Switch that just ended stays too: its error is still to be read on the computer.
        if sign_ins
            .get(agent_id)
            .is_some_and(|sign_in| sign_in.switching)
        {
            return Err(SWITCH_ON_COMPUTER.to_string());
        }
        sign_ins.remove(agent_id)
    };
    if let Some(mut killer) = removed.and_then(|mut sign_in| sign_in.killer.take()) {
        let _ = killer.kill();
    }
    Ok(())
}

/// The agent's sign-in state on the computer's own login, as `/api/agentSignIn` answers it: what
/// `/api/agentSignInCode` answers once the code went in.
pub(crate) fn status_after_code(state: &AppState, agent_id: &str) -> Value {
    status_reading(&state.paths.home_dir, agent_id, false, false)
}

/// `/api/agentSignInCode`: types `code` (what the agent's sign-in page showed) into the agent's
/// running login `sign_in_id` and presses Enter, once per sign-in. One line of plain text only:
/// anything with a control character (a second line, Escape) would be keys the login reads as more
/// than its code. A pasted page address gives its `code` parameter.
///
/// CDXC:Security 2026-12-01 WHY: the code goes from the request straight into the login's terminal
/// and is not kept. It is never written to a log, the security log, a chat frame, Details, a draft
/// or saved storage: the route records only that a code was sent, the clients keep it in the box
/// until it is sent, and a refusal is told with a fixed sentence ([`CodeFailure`]). It goes only to
/// the sign-in it was shown for, while its page is out and within the time limit.
pub(crate) fn send_code(
    agent_id: &str,
    sign_in_id: &str,
    code: &str,
    on_phone: bool,
) -> Result<(), DomainStateError> {
    // The private profile takes a code only where it could start (`profile_answer`).
    if agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT {
        if let Some(Err(error)) = profile_answer(Some("start")) {
            return Err(error);
        }
    }
    let pasted = code;
    let code = code_from_paste(agent_id, code);
    if code.is_empty() {
        return Err(bad("Paste the code from the sign-in page."));
    }
    if code.chars().any(char::is_control) {
        return Err(bad("Paste only the code from the sign-in page."));
    }
    if code.len() > CODE_LIMIT {
        return Err(bad(
            "That's longer than a sign-in code. Paste only the code from the sign-in page.",
        ));
    }
    let input = {
        let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
        let sign_in = sign_ins
            .get_mut(agent_id)
            .filter(|sign_in| sign_in.finished.is_none())
            .ok_or_else(|| bad("This sign-in has stopped. Start it again."))?;
        // Switch Google account is finished on the computer only ([`hide_switch_from_phone`]).
        if on_phone && sign_in.switching {
            return Err(bad(SWITCH_ON_COMPUTER));
        }
        if sign_in.public_id != sign_in_id.trim() {
            return Err(bad(
                "This code is for an earlier sign-in. Paste the code from the newest sign-in page.",
            ));
        }
        if !sign_in.takes_code {
            return Err(bad("This sign-in doesn't take a code."));
        }
        if sign_in.timed_out || sign_in.started.elapsed() > SIGN_IN_LIMIT {
            return Err(bad("This sign-in ran out of time. Start it again."));
        }
        if sign_in.url.is_none() {
            return Err(bad(
                "The sign-in page isn't ready yet. Open it, then paste its code.",
            ));
        }
        if sign_in.code_sent {
            return Err(bad(
                "This sign-in already has its code. Start again for a new one.",
            ));
        }
        let input = sign_in
            .input
            .clone()
            .ok_or_else(|| bad("This sign-in has stopped. Start it again."))?;
        // Codex's usual page finished elsewhere: its last page's address goes to the login's own
        // listener, never into its terminal (agent_sign_in_address.rs).
        if sign_in.kind == Kind::Address {
            let page = sign_in.url.clone().unwrap_or_default();
            let address =
                crate::agent_sign_in_address::address_to_deliver(pasted, &page).map_err(bad)?;
            sign_in.code_sent = true;
            let (id, number) = (agent_id.to_string(), sign_in.id);
            std::thread::spawn(move || {
                if crate::agent_sign_in_address::deliver(&address).is_err() {
                    let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(sign_in) =
                        sign_ins.get_mut(&id).filter(|sign_in| sign_in.id == number)
                    {
                        sign_in.failure = Some(CodeFailure::Refused);
                        if let Some(mut killer) = sign_in.killer.take() {
                            let _ = killer.kill();
                        }
                    }
                }
            });
            return Ok(());
        }
        sign_in.code_sent = true;
        input
    };
    // The code, then Enter on its own a moment later: a full-screen login (Claude Code) takes a
    // burst with Enter in it as a paste and would not submit it.
    std::thread::spawn(move || {
        let write = |bytes: &[u8]| {
            let mut input = input.lock().unwrap_or_else(|e| e.into_inner());
            let _ = input.write_all(bytes);
            let _ = input.flush();
        };
        write(code.as_bytes());
        std::thread::sleep(Duration::from_millis(150));
        write(b"\r");
    });
    Ok(())
}

/// The code in what was pasted: the text itself, or what a pasted page address (the page the
/// sign-in ended on) holds: its `code` parameter, and for Claude Code `code#state`, the form its
/// login reads when both are there.
fn code_from_paste(agent_id: &str, pasted: &str) -> String {
    let pasted = pasted.trim();
    let lower = pasted.get(..8).unwrap_or(pasted).to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        if let Ok(url) = url::Url::parse(pasted) {
            let parameter = |name: &str| {
                url.query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            };
            if let Some(code) = parameter("code") {
                return match parameter("state") {
                    Some(state) if agent_id == "claude" => format!("{code}#{state}"),
                    _ => code,
                };
            }
        }
    }
    pasted.to_string()
}

/// The agent's sign-in as a chat waits on it. Reads the CLI on the computer's own login, never the
/// saved-account shortcut setup uses; agy's read is reused as [`reading`] says.
pub(crate) fn chat_progress(home: &Path, agent_id: &str) -> ChatSignIn {
    let status = status_reading(home, agent_id, false, false);
    if status["signedIn"] == true {
        ChatSignIn::SignedIn
    } else if status["signingIn"] == true {
        // A chat's card reaches the paired phone too, and Switch Google account stays on the
        // computer (`hide_switch_from_phone`): its page and code go only through Settings there.
        let switching = status["switching"] == true;
        ChatSignIn::Running {
            sign_in_id: (!switching)
                .then(|| status["signInId"].as_str().map(str::to_string))
                .flatten(),
            url: (!switching)
                .then(|| status["signInUrl"].as_str().map(str::to_string))
                .flatten(),
            takes_code: status["takesCode"] == true,
            checking: status["codeSent"] == true,
            kind: (!switching)
                .then(|| status["signInKind"].as_str().map(str::to_string))
                .flatten(),
            user_code: (!switching)
                .then(|| status["userCode"].as_str().map(str::to_string))
                .flatten(),
        }
    } else if status["signInFailed"] == true {
        ChatSignIn::Ended {
            timed_out: status["signInTimedOut"] == true,
            code_failure: status["codeFailure"]
                .as_str()
                .and_then(CodeFailure::from_str),
        }
    } else {
        ChatSignIn::Idle
    }
}

/// Whether the agent's CLI says it is signed in now, without starting anything; `None` when it
/// can't tell. agy's read is reused as [`reading`] says.
pub(crate) fn chat_signed_in(home: &Path, agent_id: &str) -> Option<bool> {
    reading(home, agent_id, false).signed_in
}

/// WHY: a computer with a Claude or Codex account saved in Settings > Accounts starts sessions on
/// those, so its plain CLI login being signed out says nothing about the first message (the
/// default login of the computer setup was built on is exactly that).
fn has_saved_account(state: &AppState, agent_id: &str) -> bool {
    use crate::accounts::model::Provider;
    let provider = match agent_id {
        "claude" => Provider::Claude,
        "codex" => Provider::Codex,
        _ => return false,
    };
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| crate::accounts::store::read(&db).ok())
        .is_some_and(|registry| {
            registry
                .accounts
                .iter()
                .any(|account| account.provider == provider)
        })
}

/// What the CLI's own status command says, `None` when it cannot say (not installed, no status
/// command, too slow, or output it cannot read).
pub(crate) fn read_signed_in(home: &Path, agent_id: &str) -> Option<bool> {
    // The private profile before anything made its config folder: the check makes no folder, and
    // the profile uses this computer's Antigravity sign-in, so the answer is the user's own agy's
    // (the 2026-11-30 note in acp/antigravity_profile.rs).
    if agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT
        && !crate::acp::antigravity_profile::has_config_folder(home)
    {
        return read_signed_in(home, "antigravity");
    }
    let commands = commands(agent_id)?;
    let executable = crate::accounts::helpers::probe_executable(home, commands.executable)?;
    // No status command: the CLI's own state file says who is signed in.
    if agent_id == "copilot" {
        return Some(crate::agent_sign_in_copilot::signed_in(home));
    }
    let mut command = crate::platform::process::background_command(executable);
    command
        .args(commands.status)
        .current_dir(home)
        // The default login, the one a plain `claude` or `codex` in a new session uses.
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(profile) = profile_environment(home, agent_id, false) {
        let (dropped, (key, value)) = profile.ok()?;
        for name in dropped {
            command.env_remove(name);
        }
        command.env(key, value);
    }
    let (success, text) = output_within(command, STATUS_LIMIT)?;
    parse_status(agent_id, success, &text)
}

fn parse_status(agent_id: &str, success: bool, text: &str) -> Option<bool> {
    match agent_id {
        "claude" => {
            let start = text.find('{')?;
            let status: Value = serde_json::from_str(text[start..].trim()).ok()?;
            status.get("loggedIn").and_then(Value::as_bool)
        }
        "antigravity" | crate::acp::antigravity_profile::SIGN_IN_AGENT => {
            if text.to_ascii_lowercase().contains("sign in") {
                Some(false)
            } else {
                success.then_some(true)
            }
        }
        "grok" => {
            if text.to_ascii_lowercase().contains("not authenticated") {
                Some(false)
            } else {
                success.then_some(true)
            }
        }
        // `codex login status` prints "Logged in using …" and exits 0, or "Not logged in" and 1.
        "codex" => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("not logged in") || lower.contains("not authenticated") {
                Some(false)
            } else if lower.contains("logged in") {
                Some(true)
            } else if agent_id == "codex" && !success {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whether `command` exited successfully and what it printed, if it finished within `limit`.
fn output_within(mut command: std::process::Command, limit: Duration) -> Option<(bool, String)> {
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut text);
    }
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut text);
    }
    Some((status.success(), text))
}

/// Whether a sign-in already runs for the agent, so a start reuses it: one sign-in per agent, so a
/// code pasted where any of them shows finishes it. A start that brings what to do once signed in
/// hands it to the running one when that has none. Switch Google account is refused while one runs
/// ([`SIGN_IN_OPEN`]); no other start joins a running Switch, which stays the computer Settings'
/// ([`SWITCH_ON_COMPUTER`]); and any start is refused while the other Antigravity sign-in runs.
fn reuse_running(agent_id: &str, how: &mut Start, kind: Kind) -> Result<bool, DomainStateError> {
    let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
    if other_antigravity(agent_id).is_some_and(|other| {
        sign_ins
            .get(other)
            .is_some_and(|sign_in| sign_in.finished.is_none())
    }) {
        return Err(bad(OTHER_ANTIGRAVITY_SIGN_IN_OPEN));
    }
    let Some(running) = sign_ins
        .get_mut(agent_id)
        .filter(|sign_in| sign_in.finished.is_none())
    else {
        return Ok(false);
    };
    // A Switch is refused beside any running sign-in, and nothing else follows a running Switch.
    if how.switching {
        return Err(bad(SIGN_IN_OPEN));
    }
    if running.switching {
        return Err(bad(SWITCH_ON_COMPUTER));
    }
    // A device that can't finish the running login (a Codex page returning to this computer, or
    // the code sign-in after "Sign in another way") starts its own, which replaces it.
    if running.kind != kind && (running.kind == Kind::Browser || kind == Kind::Address) {
        return Ok(false);
    }
    if running.after_sign_in.is_none() {
        running.after_sign_in = how.after_sign_in.take();
    }
    Ok(true)
}

/// Runs the CLI's own login command in a terminal of its own; its printed sign-in page is kept
/// for the client that asked, which opens it. One per agent at a time: a start while one runs
/// reuses it ([`reuse_running`]). `Ok(true)` when `how` finishes on an agent that reads signed in
/// and nothing was started.
fn start(home: &Path, agent_id: &str, mut how: Start) -> Result<bool, DomainStateError> {
    let commands =
        commands(agent_id).ok_or_else(|| bad("Ghostex can't sign in to this agent from here."))?;
    let executable = crate::accounts::helpers::probe_executable(home, commands.executable)
        .ok_or_else(|| bad(format!("{} isn't installed yet.", commands.executable)))?;
    let (kind, arguments, browser_off) = login_for(agent_id, &commands, &how);
    let takes_code = matches!(kind, Kind::Code | Kind::Address);
    // Held until this sign-in is the agent's, so a start at the same moment reuses it.
    let lock = start_lock(agent_id);
    let starting = lock.lock().unwrap_or_else(|e| e.into_inner());
    if reuse_running(agent_id, &mut how, kind)? {
        return Ok(false);
    }
    if how.if_signed_in == IfSignedIn::Finish && !signed_out_now(home, agent_id)? {
        return Ok(true);
    }
    let how_switching = how.switching;
    let mut command = CommandBuilder::new(executable);
    command.args(arguments);
    // The profile's login keeps its account choice in the profile's own config folder.
    if agent_id == crate::acp::antigravity_profile::SIGN_IN_AGENT {
        command.arg("--gemini-dir");
        command.arg(crate::acp::antigravity_profile::gemini_dir(home));
    }
    command.cwd(home);
    command.env("TERM", "xterm-256color");
    if browser_off {
        command.env("BROWSER", "true");
    }
    command.env_remove("CLAUDE_CONFIG_DIR");
    command.env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
    command.env_remove("CODEX_HOME");
    // agy as the usage reader runs it (accounts/usage_only/antigravity.rs `read_status`): no
    // background self-update, and on a Mac the PATH the user's tools are found on.
    if is_antigravity(agent_id) {
        let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
        command.env(key, value);
        if cfg!(target_os = "macos") {
            command.env(
                "PATH",
                crate::agent_hooks::probing::normalize_gxserver_process_path(
                    std::env::var("PATH").ok().as_deref(),
                    home,
                ),
            );
        }
    }
    if let Some(profile) = profile_environment(home, agent_id, true) {
        let (dropped, (key, value)) = profile.map_err(bad)?;
        for name in dropped {
            command.env_remove(name);
        }
        command.env(key, value);
    }
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| bad(error.to_string()))?;
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| bad(error.to_string()))?;
    let input: LoginInput = Arc::new(Mutex::new(
        pair.master
            .take_writer()
            .map_err(|error| bad(error.to_string()))?,
    ));
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| bad(error.to_string()))?;
    drop(pair.slave);
    let sign_in_id = NEXT_SIGN_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let replaced = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        agent_id.to_string(),
        SignIn {
            id: sign_in_id,
            public_id: new_public_sign_in_id(),
            started: Instant::now(),
            killer: Some(child.clone_killer()),
            url: None,
            finished: None,
            finished_at: None,
            timed_out: false,
            input: Some(input.clone()),
            takes_code,
            kind,
            user_code: None,
            code_sent: false,
            failure: None,
            origin: how.origin,
            switching: how.switching,
            kept_account: false,
            after_sign_in: how.after_sign_in,
        },
    );
    drop(starting);
    // A login this one took the place of stops with it.
    if let Some(mut killer) = replaced.and_then(|mut sign_in| sign_in.killer.take()) {
        let _ = killer.kill();
    }
    let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let id = agent_id.to_string();
    let reader_id = id.clone();
    std::thread::spawn(move || {
        let mut terminal = LoginTerminal::new();
        let mut bytes = [0; 4096];
        // The screen as it was before the latest output, and its lines once the code went in:
        // only lines that appear after the code are read for why it failed.
        let mut last_screen = String::new();
        let mut lines_before_code: Option<std::collections::HashSet<String>> = None;
        while let Ok(n) = reader.read(&mut bytes) {
            if n == 0 {
                break;
            }
            // The terminal's answers to the CLI's own queries (cursor position and the like).
            let replies = terminal.process(&bytes[..n]);
            if !replies.is_empty() {
                let mut input = input.lock().unwrap_or_else(|e| e.into_inner());
                let _ = input.write_all(&replies);
            }
            let screen = terminal.text();
            let url = sign_in_url(&reader_id, &screen, kind);
            let user_code = (kind == Kind::DeviceCode)
                .then(|| device_code(&reader_id, &screen))
                .flatten();
            let screen_before = std::mem::replace(&mut last_screen, screen.clone());
            let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
            let Some(sign_in) = sign_ins
                .get_mut(&reader_id)
                .filter(|sign_in| sign_in.id == sign_in_id)
            else {
                continue;
            };
            if let Some(url) = url {
                // A long link (Google's) can reach the screen over several reads: a longer
                // one with the same start is the same link, more of it.
                let longer = sign_in
                    .url
                    .as_ref()
                    .is_none_or(|kept| url.len() > kept.len() && url.starts_with(kept.as_str()));
                if longer {
                    sign_in.url = Some(url);
                }
            }
            if user_code.is_some() && sign_in.user_code.is_none() {
                sign_in.user_code = user_code;
            }
            // After the code, only which of Ghostex's fixed reasons the new lines give is kept.
            if sign_in.code_sent {
                let before = lines_before_code
                    .get_or_insert_with(|| screen_before.lines().map(str::to_string).collect());
                let after_code: Vec<&str> = screen
                    .lines()
                    .filter(|line| !before.contains(*line))
                    .collect();
                if let Some(failure) = classify(&after_code.join("\n")) {
                    sign_in.failure = Some(failure);
                }
            }
        }
    });
    // Every login is held to the time limit here, not only when the panel next asks: closing
    // setup mid-sign-in must not leave it running. agy's login is also stopped once agy says it is
    // signed in some other way (a terminal) while the login waits for its code. Those checks back
    // off (`reading`'s decision): after 5, 10 and 20 s, then every 30 s, each kept as the panel's
    // reading. Switch Google account starts signed in, so its login is never stopped for that.
    let checks_account = commands.status_asks_account && !how_switching;
    let watched_id = id.clone();
    let mut watched_killer = child.clone_killer();
    let watch_home = home.to_path_buf();
    let watched_exited = exited.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut waits = WATCH_BACKOFF
            .into_iter()
            .map(Duration::from_secs)
            .chain(std::iter::repeat(ACCOUNT_CHECK_FRESH_FOR));
        let mut next_check = started + waits.next().unwrap_or(ACCOUNT_CHECK_FRESH_FOR);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // Cancelled, replaced or finished: a login still running then is stopped with it.
            if !sign_in_current(&watched_id, sign_in_id) {
                if !watched_exited.load(std::sync::atomic::Ordering::Acquire) {
                    let _ = watched_killer.kill();
                }
                return;
            }
            if started.elapsed() > SIGN_IN_LIMIT {
                if let Some(sign_in) = SIGN_INS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&watched_id)
                    .filter(|sign_in| sign_in.id == sign_in_id)
                {
                    sign_in.timed_out = true;
                    sign_in.input = None;
                }
                let _ = watched_killer.kill();
                return;
            }
            if !checks_account || Instant::now() < next_check {
                continue;
            }
            let signed_in = {
                let read_lock = status_read_lock(&watched_id);
                let _read = read_lock.lock().unwrap_or_else(|e| e.into_inner());
                read_signed_in(&watch_home, &watched_id)
            };
            if let Some(kept) = READINGS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&watched_id)
            {
                kept.at = Some(Instant::now());
                kept.signed_in = signed_in;
            }
            if signed_in == Some(true) {
                let _ = watched_killer.kill();
                return;
            }
            next_check = Instant::now() + waits.next().unwrap_or(ACCOUNT_CHECK_FRESH_FOR);
        }
    });
    std::thread::spawn(move || {
        let succeeded = child.wait().is_ok_and(|exit| exit.success());
        exited.store(true, std::sync::atomic::Ordering::Release);
        drop(pair.master);
        let ended = {
            let mut sign_ins = SIGN_INS.lock().unwrap_or_else(|e| e.into_inner());
            match sign_ins
                .get_mut(&id)
                .filter(|sign_in| sign_in.id == sign_in_id)
            {
                Some(sign_in) => {
                    // A switch whose login ended at once without a page: agy won't sign in again
                    // while signed in. The switch ends failed and the old account stays
                    // ([`SWITCH_KEPT_ACCOUNT`]); nothing signs it out.
                    let kept_account = sign_in.switching
                        && succeeded
                        && sign_in.url.is_none()
                        && !sign_in.code_sent;
                    let succeeded = succeeded && !kept_account;
                    sign_in.kept_account = kept_account;
                    sign_in.killer = None;
                    sign_in.input = None;
                    sign_in.finished = Some(succeeded);
                    sign_in.finished_at = Some(Instant::now());
                    let after = succeeded.then(|| sign_in.after_sign_in.take()).flatten();
                    Ended::Mine {
                        public_id: sign_in.public_id.clone(),
                        succeeded,
                        switching: sign_in.switching,
                        after,
                    }
                }
                None => Ended::NotMine,
            }
        };
        let switched = match ended {
            // Cancelled or replaced: nothing to report.
            Ended::NotMine => return,
            Ended::Mine {
                public_id,
                succeeded,
                switching,
                after,
            } => {
                if succeeded {
                    remember_signed_in(&id, public_id);
                }
                if let Some(after) = after {
                    after();
                }
                switching
            }
        };
        // The panel's next status read asks the CLI once now that the login exited, unless the
        // watcher has just seen it signed in. After a switch, "signed in" was the old account's.
        if let Some(kept) = READINGS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&id)
            .filter(|kept| switched || kept.signed_in != Some(true))
        {
            kept.at = None;
        }
    });
    Ok(false)
}

/// How a login's exit leaves its sign-in.
enum Ended {
    /// Cancelled or replaced meanwhile.
    NotMine,
    /// It ended, signed in or not (`succeeded`).
    Mine {
        public_id: String,
        succeeded: bool,
        switching: bool,
        after: Option<AfterSignIn>,
    },
}

fn stop(agent_id: &str) {
    if let Some(mut sign_in) = SIGN_INS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(agent_id)
    {
        if let Some(mut killer) = sign_in.killer.take() {
            let _ = killer.kill();
        }
    }
}

/// The first sign-in page the login printed, on a host that belongs to the agent's maker.
fn sign_in_url(agent_id: &str, output: &str, kind: Kind) -> Option<String> {
    // Each agent's own sign-in page only: an agent may print other makers' links first (agy
    // starts the MCP servers of the user's own config).
    let google = is_antigravity(agent_id);
    let hosts: &[&str] = match agent_id {
        "claude" => &["claude.com", "claude.ai", "anthropic.com"],
        "codex" => &["openai.com", "chatgpt.com"],
        "grok" => &["x.ai"],
        "copilot" => &["github.com"],
        _ => &[],
    };
    output.split_whitespace().find_map(|word| {
        let start = word.find("https://")?;
        let candidate = word[start..].trim_end_matches(['\'', '"', '>', ')', '.']);
        let url = url::Url::parse(candidate).ok()?;
        let host = url.host_str()?;
        // Google's sign-in page (Antigravity) is long enough to wrap in the terminal: only a
        // whole one, which ends with its `state`, is offered.
        if google {
            return (host == "accounts.google.com"
                && url.query_pairs().any(|(key, _)| key == "state"))
            .then(|| candidate.to_string());
        }
        // Codex's usual page, finished from another device: only a whole one, which names where
        // it returns to and its `state` (agent_sign_in_address.rs).
        if kind == Kind::Address
            && !(crate::agent_sign_in_address::takes_address(candidate)
                && url.query_pairs().any(|(key, _)| key == "state"))
        {
            return None;
        }
        hosts
            .iter()
            .any(|maker| host == *maker || host.ends_with(&format!(".{maker}")))
            .then(|| candidate.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CDXC:AgentProviders 2026-11-27: the sign-in watcher's checks of `agy models` back off to
    /// one every 30 s at most (Fable review, finding 5).
    #[test]
    fn the_agy_sign_in_checks_back_off_to_every_30_seconds() {
        assert_eq!(ACCOUNT_CHECK_FRESH_FOR, Duration::from_secs(30));
        assert!(WATCH_BACKOFF.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(WATCH_BACKOFF
            .iter()
            .all(|wait| Duration::from_secs(*wait) <= ACCOUNT_CHECK_FRESH_FOR));
        assert!(commands("antigravity").is_some_and(|commands| commands.status_asks_account));
        for agent in ["claude", "codex"] {
            assert!(commands(agent).is_some_and(|commands| !commands.status_asks_account));
        }
    }
}
