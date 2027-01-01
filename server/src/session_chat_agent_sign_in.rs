//! The chat's sign-in card for an agent on the computer's own login: Sign in runs the agent's own
//! browser sign-in on the computer (agent_sign_in.rs), the card waits for it, and once the agent
//! says it is signed in the chat restarts and the held message goes out.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! User: "how tf do i login here now? please for native chat we need to be able to login from ghostex!" (a Native Antigravity chat ended on "Native session open failed: Authentication required"). A chat whose agent (Claude Code, Codex, Cursor, Antigravity) isn't signed in on the computer's own login says so and offers Sign in, which runs the agent's own sign-in (`claude auth login`, `codex login`, `cursor-agent login`, `agy acp --login`) on the computer. The card then waits ("Finish signing in", with Cancel); once the agent's status read says signed in, the chat restarts by itself and the held message goes out; Cancel, a failed sign-in or 15 minutes end it on "Sign-in didn't finish" with Try again. Q212 ("Build the sign-in card as shown, on the computer and the phone?"): "Build it", on the desktop and the phone. Q213 ("After you sign in, send the failed Claude or Codex message again by itself?"): "Yes, once": a Native Claude or Codex message that failed because the agent was signed out goes out again once after the sign-in. Chats on a saved account keep Reconnect (session_chat_account_sign_in.rs), and hub chats keep their card.
//!
//! CDXC:AgentProviders 2026-12-08 DECISION:
//! User (Q916): "we must have this card for logining in to all the agent chats we offer thro acp ... please do test showing this card when not logged in". Every Native agent that isn't signed in shows the card. Grok Build signs in from it too (`grok login`, read with `grok models`: "You are not authenticated."). Agents with no sign-in Ghostex can follow by itself (Pi Agent, OMP, OpenCode, Hermes Agent, Kiro CLI, fx and Muse Code) get the card with a Sign in that runs the agent's own sign-in command in a new terminal of the project (`ACTION_OPEN_TERMINAL`), and Try again restarts the chat (`ACTION_RETRY`). Until 2026-12-27 that card only said what to type in a terminal, a dead end for people who never open one. A Terminal-based Claude Code on its login method screen on the computer's own login gets the card with Sign in too, its text style picker is answered with the default (Q920), and a message sent meanwhile waits (session_chat_queue_runtime/send.rs).
//! WHY: ACP's own `authenticate` was not used: one sign-in path for every agent, whose status read is also the "signed in now, restart" signal, with a page link, Cancel and a time limit gxserver controls.
//! SEE-ALSO: agent_sign_in.rs (`chat_start`, `chat_progress`), session_chat_account_sign_in.rs (`enrich_notice` calls `decorate`), session_chat_agent_restart.rs (the `agentSignIn` / `agentSignInCancel` answers, the held restart), acp/driver_codex/errors.rs (`codex_signed_out`), packages/gx-chat-core/src/questions/sign_in.rs (the card per device), apps/desktop/src/app/native_chat/notice.rs, apps/mobile/app/src/chat/native/cards/NoticeCard.tsx.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};

use crate::agent_sign_in::{ChatSignIn, CodeFailure};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
};
use crate::storage::open_gxserver_database;

/// Sign in (and Try again) on the card: a `restartAgent` answer, which every chat client, the
/// 11.2.1 phones included, sends with the action's id.
pub(crate) const ACTION_SIGN_IN: &str = "agentSignIn";
/// Cancel on the waiting card.
pub(crate) const ACTION_CANCEL: &str = "agentSignInCancel";
/// Try again on the card of an agent Ghostex can't sign in itself: restarts the chat once the
/// user signed in on the computer. A `restartAgent` answer, which every chat client sends with
/// the action's id.
pub(crate) const ACTION_RETRY: &str = "agentSignInRetry";
/// Sign in on that same card: the agent's own sign-in command in a new terminal of the chat's
/// project. A client on a chat core from 2026-12-27 opens the terminal itself, as Run in terminal
/// on a code block does (packages/gx-chat-core/src/questions/sign_in.rs `terminal_command`); an
/// older one sends this `restartAgent` answer and [`open_terminal`] makes it.
pub(crate) const ACTION_OPEN_TERMINAL: &str = "agentSignInOpenTerminal";
/// "Sign in another way" on a waiting Codex code sign-in: its usual sign-in instead, finished by
/// pasting the last page's address (agent_sign_in_address.rs, Q1438). A `restartAgent` answer.
pub(crate) const ACTION_OTHER_WAY: &str = "agentSignInOtherWay";

/// How often a chat waiting on a sign-in asks where it stands. agy's own read is reused for 30 s
/// at most while its sign-in runs (agent_sign_in.rs `reading`).
const WATCH_EVERY: Duration = Duration::from_secs(3);
/// How long after it went out a message that failed on a signed-out agent is still sent again.
const RESEND_WITHIN: Duration = Duration::from_secs(60 * 60);
/// How long "Sign-in didn't finish" stays the card's state; after that a new sign-in card starts
/// as signed out again.
const ENDED_SHOWN_FOR: Duration = Duration::from_secs(30 * 60);

/// Why a chat's sign-in didn't finish.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ended {
    Cancelled,
    TimeLimit,
    Failed,
    /// The login ended after its code, still signed out: why, as one of Ghostex's fixed reasons.
    CodeFailed(CodeFailure),
    /// The sign-in could not start: why, in Ghostex's words (not installed, too old).
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    /// The login runs: which one, the page it printed, whether it takes that page's code, and
    /// whether its code went in and is being checked.
    Waiting {
        sign_in_id: Option<String>,
        url: Option<String>,
        takes_code: bool,
        checking: bool,
        /// What the person does on the page (agent_sign_in.rs `Kind::as_str`), and Codex's
        /// one-time code.
        kind: Option<String>,
        user_code: Option<String>,
    },
    DidntFinish(Ended),
}

/// A chat's sign-in, by `(projectId, sessionId)`.
#[derive(Clone, Debug)]
struct Wait {
    agent: &'static str,
    phase: Phase,
    /// The Native message that failed because the agent was signed out, sent once more after
    /// the sign-in (Q213). Kept across Cancel and Try again.
    resend: Option<Sent>,
    /// When `phase` last changed.
    since: Instant,
}

#[derive(Default)]
struct Book {
    waits: HashMap<(String, String), Wait>,
    /// The agents with a watcher running.
    watching: HashSet<&'static str>,
}

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Default::default);

/// The last message a Native Claude or Codex chat sent, by `(projectId, sessionId)`.
#[derive(Clone, Debug)]
struct Sent {
    text: String,
    images: bool,
    at: Instant,
}

static SENT: LazyLock<Mutex<HashMap<(String, String), Sent>>> = LazyLock::new(Default::default);

fn key(project_id: &str, session_id: &str) -> (String, String) {
    (project_id.to_string(), session_id.to_string())
}

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

fn invalid(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

/// Keeps the text of a message a Native Claude or Codex chat (or one of an agent Ghostex can't sign
/// in itself, whose card's Try again sends it) just sent, so a sign-in can send it again if that
/// message's own turn fails because the agent is signed out. Answers to the agent's
/// questions are not kept.
pub(crate) fn remember_sent(
    session: &Value,
    project_id: &str,
    session_id: &str,
    text: &str,
    images: bool,
) {
    let family = crate::acp::resolve_native_family_for_session(session);
    if !matches!(family.as_deref(), Some("claude" | "codex"))
        && !family
            .as_deref()
            .is_some_and(|family| manual_sign_in(family).is_some())
    {
        return;
    }
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    if sent.len() >= 512 {
        sent.retain(|_, sent| sent.at.elapsed() < RESEND_WITHIN);
    }
    sent.insert(
        key(project_id, session_id),
        Sent {
            text: text.to_string(),
            images,
            at: Instant::now(),
        },
    );
}

/// A new message went to the chat's agent (a question's answer included), or the chat restarted:
/// the kept message is no longer one a sign-in sends again, and a sign-in that didn't finish is
/// over. A sign-in still waiting on the browser keeps waiting, without a message to send again.
pub(crate) fn forget_sent(project_id: &str, session_id: &str) {
    let chat = key(project_id, session_id);
    SENT.lock().unwrap_or_else(|e| e.into_inner()).remove(&chat);
    let mut book = book();
    let ended = match book.waits.get_mut(&chat) {
        Some(wait) => {
            wait.resend = None;
            matches!(wait.phase, Phase::DidntFinish(_))
        }
        None => false,
    };
    if ended {
        book.waits.remove(&chat);
    }
}

/// The agent whose own sign-in this chat's card can run, by its sign-in id (agent_sign_in.rs), or
/// `None`: a chat bound to a saved account (or removed saved account) or a hub signs in from
/// Settings > Accounts, and other agents have no sign-in command.
fn sign_in_agent_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    project: &Value,
    session: &Value,
) -> Option<&'static str> {
    let family = crate::agents::session_agent_family_id(project, session)?;
    let provider = match family.as_str() {
        // A Native chat in Antigravity's private profile signs in on its own Settings row.
        "antigravity" if private_profile(session) => return None,
        "antigravity" => return Some("antigravity"),
        // Signed in from its own card unless the chat runs on an account of Settings > Accounts.
        "grok" => crate::accounts::model::Provider::Grok,
        "claude" => crate::accounts::model::Provider::Claude,
        "codex" => crate::accounts::model::Provider::Codex,
        _ => return None,
    };
    let has_account_id = session["runtimeSettings"]["accountId"]
        .as_str()
        .is_some_and(|id| !id.is_empty());
    if has_account_id
        || crate::session_chat_account_sign_in::session_account_in(
            repository.db,
            provider,
            session,
            home,
        )
        .is_some()
    {
        return None;
    }
    Some(match provider {
        crate::accounts::model::Provider::Claude => "claude",
        crate::accounts::model::Provider::Codex => "codex",
        crate::accounts::model::Provider::Grok => "grok",
    })
}

/// Whether this Native Antigravity chat runs in the private profile.
fn private_profile(session: &Value) -> bool {
    crate::acp::session_is_acp(session)
        && crate::acp::antigravity_profile::used_for(
            &crate::resume_lookup::home_dir(),
            session
                .pointer("/runtimeSettings/agentSessionId")
                .and_then(Value::as_str),
        )
}

/// How a Native agent Ghostex can't follow through a sign-in is signed in.
struct ManualSignIn {
    /// What the card's Sign in runs in a terminal.
    command: &'static str,
    /// What the person does there, after "Sign in opens a terminal: ".
    then: &'static str,
}

/// [`ManualSignIn`] of a Native agent Ghostex can't sign in itself, by its family.
fn manual_sign_in(family: &str) -> Option<ManualSignIn> {
    let (command, then) = match family {
        // Its own message: "No API key found for the selected model. Use /login to log into a
        // provider via OAuth or API key" (pi 1.8.0). `pi auth login` needs a provider named.
        "pi" => ("pi", "type /login there"),
        // Asks which provider (omp 19.4.4).
        "omp" => ("omp login", "finish there"),
        // "connect an integration" (opencode 2.4.5).
        "opencode" => ("opencode auth login", "finish there"),
        // From each agent's own docs, not run here. Hermes Agent signs in while picking a model.
        "hermes" => ("hermes model", "pick a provider and sign in there"),
        "kiro" => ("kiro-cli login", "finish there"),
        "fx" => ("fx login", "finish there"),
        "muse" => ("muse login", "finish there"),
        _ => return None,
    };
    Some(ManualSignIn { command, then })
}

/// The Native family of a chat whose card [`manual_sign_in`] words.
fn manual_family(session: &Value) -> Option<String> {
    crate::acp::resolve_native_family_for_session(session)
        .filter(|family| manual_sign_in(family).is_some())
}

fn agent_label(agent: &str) -> &'static str {
    crate::acp::startup_error::agent_label(agent)
}

/// Turns a sign-in card of a chat on the computer's own login into the card this module runs:
/// signed out (Sign in), waiting for the browser (Cancel) or didn't finish (Try again). `false`
/// leaves the card to `enrich_notice` (saved accounts, hubs, other cards).
///
/// It takes a Native chat's sign-in card (the host's failed start, or a turn that failed on the
/// login) and a terminal Codex chat's "signed out" banner while Codex's input box isn't live below
/// it. Terminal Claude keeps `/login`, Codex's sign-in menu keeps Terminal view, and Antigravity's
/// is answered with Enter (session_chat_notice/terminal_sign_in.rs).
pub(crate) fn decorate(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) -> bool {
    let home = crate::resume_lookup::home_dir();
    decorate_in(repository, &home, project_id, session_id, notice)
}

pub(crate) fn decorate_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) -> bool {
    if claude_first_run(repository, home, project_id, session_id, notice) {
        return true;
    }
    if notice.kind != SESSION_CHAT_NOTICE_LOGIN_EXPIRED
        || notice.account_disabled()
        || notice.missing_login()
        || notice.dialog.is_some()
        || !notice.choices.is_empty()
        || notice.actions.iter().any(|action| {
            matches!(
                action.kind,
                SessionChatTerminalNoticeActionKind::SendKeys
                    | SessionChatTerminalNoticeActionKind::OpenLink
            ) || action.id == crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN_TERMINAL
        })
        // Antigravity's private profile signs in on its own Settings row.
        || notice.detail.as_deref() == Some(crate::acp::antigravity_profile::SIGN_IN_DETAIL)
    {
        return false;
    }
    let (Ok(Some(project)), Ok(Some(session))) = (
        repository.get_project(project_id),
        repository.get_session(project_id, session_id),
    ) else {
        return false;
    };
    let native = crate::acp::session_is_acp(&session);
    let startup = crate::acp::startup_error::get(project_id, session_id);
    if startup.as_ref().is_some_and(|failed| {
        !failed.is_auth
            || failed
                .message
                .starts_with(crate::acp::antigravity_profile::SIGN_IN_DETAIL)
    }) {
        return false;
    }
    let Some(agent) = sign_in_agent_in(repository, home, &project, &session) else {
        if native {
            if let Some(family) = manual_family(&session) {
                word_manual_card(notice, &family, startup.is_some());
                return true;
            }
        }
        return false;
    };
    let codex_banner = agent == "codex"
        && notice.sign_in_error()
        && notice.screen_tail.as_deref().is_some_and(|screen| {
            !crate::session_chat_notice::codex_input_box_below_signed_out_banner(screen)
        });
    if !native && !codex_banner {
        return false;
    }
    let held = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        repository.db,
        project_id,
        session_id,
    )
    .deliverable_head()
    .is_some();
    let wait = current_wait(project_id, session_id);
    word_card(
        notice,
        agent,
        startup.is_some(),
        held,
        wait.map(|wait| wait.phase),
    );
    true
}

/// The chat's sign-in as its card shows it now: one that didn't finish long ago is forgotten.
fn current_wait(project_id: &str, session_id: &str) -> Option<Wait> {
    let mut book = book();
    let chat = key(project_id, session_id);
    if book.waits.get(&chat).is_some_and(|wait| {
        matches!(wait.phase, Phase::DidntFinish(_)) && wait.since.elapsed() > ENDED_SHOWN_FOR
    }) {
        book.waits.remove(&chat);
    }
    book.waits.get(&chat).cloned()
}

/// Turns a Terminal-based Claude Code's login method chooser into the sign-in card, for a chat on
/// the computer's own login. The text style picker before it never shows: Ghostex answers it with
/// its default row (session_chat_claude_text_style.rs).
fn claude_first_run(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) -> bool {
    use crate::session_chat_claude_dialog::{claude_first_run_screen, ClaudeFirstRun};
    if notice.kind != crate::session_chat_notice::SESSION_CHAT_NOTICE_CLAUDE_INPUT_BLOCKED
        || notice.dialog.is_none()
    {
        return false;
    }
    let Some(_) = notice
        .screen_tail
        .as_deref()
        .and_then(claude_first_run_screen)
        .filter(|step| *step == ClaudeFirstRun::LoginMethod)
    else {
        return false;
    };
    let (Ok(Some(project)), Ok(Some(session))) = (
        repository.get_project(project_id),
        repository.get_session(project_id, session_id),
    ) else {
        return false;
    };
    if crate::acp::session_is_acp(&session)
        || sign_in_agent_in(repository, home, &project, &session) != Some("claude")
    {
        return false;
    }
    let wait = current_wait(project_id, session_id);
    notice.kind = SESSION_CHAT_NOTICE_LOGIN_EXPIRED.to_string();
    notice.dialog = None;
    notice.choices.clear();
    let held = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        repository.db,
        project_id,
        session_id,
    )
    .deliverable_head()
    .is_some();
    word_card(notice, "claude", true, held, wait.map(|wait| wait.phase));
    true
}

/// The card of a Native agent Ghostex can't sign in itself ([`manual_sign_in`]): Sign in runs the
/// agent's sign-in in a terminal, and Try again restarts the chat once that's done
/// (`never_started`: the agent didn't start).
fn word_manual_card(notice: &mut SessionChatTerminalNotice, family: &str, never_started: bool) {
    let Some(ManualSignIn { command, then }) = manual_sign_in(family) else {
        return;
    };
    let label = agent_label(family);
    let computer = crate::connected_computers::this_computer_name();
    if never_started {
        notice.severity = SessionChatTerminalNoticeSeverity::Info;
        notice.title = format!("Sign in to {label}");
    } else {
        notice.severity = SessionChatTerminalNoticeSeverity::Error;
        notice.title = format!("{label} isn't signed in");
    }
    notice.detail = Some(format!(
        "{label} isn't signed in on {computer}. Sign in opens a terminal: {then}, then press Try again here."
    ));
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    notice.actions = vec![
        action(ACTION_OPEN_TERMINAL, "Sign in"),
        action(ACTION_RETRY, "Try again"),
    ];
    // `state` "manual": Ghostex can't tell when this sign-in ends, so the card waits for Try
    // again. Newer than the 11.2.1 phones, which read none of it.
    notice.sign_in = Some(json!({
        "agent": label,
        "agentId": family,
        "state": "manual",
        "computerName": computer,
        "command": command,
        "url": null,
        "signInId": null,
        "takesCode": false,
        "held": false,
    }));
}

/// Writes the card for `phase` (`None`: signed out, nothing started yet) into `notice`. The words
/// name the computer, so a client without the newer chat core (an 11.2.1 phone) still reads them
/// right; the newer core words them for the device it runs on (`signIn`).
fn word_card(
    notice: &mut SessionChatTerminalNotice,
    agent: &str,
    never_started: bool,
    held: bool,
    phase: Option<Phase>,
) {
    let label = agent_label(agent);
    let computer = crate::connected_computers::this_computer_name();
    let goes_out = if held {
        "your message goes out"
    } else {
        "the chat continues"
    };
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let terminal_view = SessionChatTerminalNoticeAction::switch_to_terminal("Terminal view");
    // What the running sign-in takes; before one runs, what the agent's chat sign-in would.
    let takes_code = match &phase {
        Some(Phase::Waiting { takes_code, .. }) => *takes_code,
        _ => crate::agent_sign_in::takes_code(agent),
    };
    let mut sign_in_id = None;
    let (mut kind, mut user_code) = (None, None);
    let (state, url) = match phase {
        None => {
            if never_started {
                notice.severity = SessionChatTerminalNoticeSeverity::Info;
                notice.title = format!("Sign in to {label}");
            } else {
                notice.severity = SessionChatTerminalNoticeSeverity::Error;
                notice.title = format!("{label} is signed out");
            }
            notice.detail = Some(format!(
                "{label} isn't signed in on {computer}. Sign in with your browser, and {goes_out} as soon as you're done."
            ));
            notice.actions = vec![action(ACTION_SIGN_IN, "Sign in"), terminal_view];
            ("signedOut", None)
        }
        Some(Phase::Waiting { checking: true, .. }) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            notice.title = "Checking the code".to_string();
            notice.detail = Some(format!(
                "{label} is checking the code. {} as soon as it's done.",
                capitalized(goes_out)
            ));
            notice.actions = vec![action(ACTION_CANCEL, "Cancel")];
            ("checking", None)
        }
        Some(Phase::Waiting {
            url,
            sign_in_id: id,
            kind: running_kind,
            user_code: running_code,
            ..
        }) if running_kind.as_deref() == Some("deviceCode") => {
            sign_in_id = id;
            kind = running_kind;
            user_code = running_code.clone();
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            notice.title = "Finish signing in".to_string();
            notice.detail = Some(match running_code {
                Some(code) => format!(
                    "Open the {label} sign-in page and enter the code {code}. If ChatGPT says code sign-in is turned off, choose Sign in another way. {} as soon as you're done.",
                    capitalized(goes_out)
                ),
                None => format!("{label} is getting a sign-in code."),
            });
            notice.actions = vec![
                action(ACTION_CANCEL, "Cancel"),
                action(ACTION_OTHER_WAY, "Sign in another way"),
            ];
            ("waiting", url)
        }
        Some(Phase::Waiting {
            url,
            sign_in_id: id,
            kind: running_kind,
            ..
        }) if running_kind.as_deref() == Some("address") => {
            sign_in_id = id;
            kind = running_kind;
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            notice.title = "Finish signing in".to_string();
            notice.detail = Some(format!(
                "Sign in on the {label} sign-in page. Its last page won't load: copy that page's address from the address bar and paste it into Ghostex, and {goes_out}."
            ));
            notice.actions = vec![action(ACTION_CANCEL, "Cancel")];
            ("waiting", url)
        }
        Some(Phase::Waiting {
            url,
            sign_in_id: id,
            kind: running_kind,
            ..
        }) => {
            sign_in_id = id;
            kind = running_kind;
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            notice.title = "Finish signing in".to_string();
            // Clients older than the code box (11.2.1 phones) show these words with no box, so
            // they say where the code goes; the newer chat core words the card for its device.
            notice.detail = Some(if takes_code {
                format!(
                    "Sign in to {label} in the browser on {computer}. If its last page shows a code, paste it into Ghostex on {computer}, and {goes_out}."
                )
            } else {
                format!("Sign in to {label} in the browser on {computer}, and {goes_out} as soon as you're done.")
            });
            notice.actions = vec![action(ACTION_CANCEL, "Cancel")];
            ("waiting", url)
        }
        Some(Phase::DidntFinish(Ended::CodeFailed(CodeFailure::Refused))) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Error;
            notice.title = "That code didn't work".to_string();
            notice.detail = Some(format!(
                "{label} is still signed out because the code wasn't accepted. Try again, and paste the code from the new page."
            ));
            notice.actions = vec![action(ACTION_SIGN_IN, "Try again"), terminal_view];
            ("wrongCode", None)
        }
        Some(Phase::DidntFinish(Ended::CodeFailed(CodeFailure::Offline))) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Error;
            notice.title = "Sign-in couldn't connect".to_string();
            notice.detail = Some(format!(
                "{label} couldn't reach its sign-in server to check the code. Check the internet connection on {computer}, then try again."
            ));
            notice.actions = vec![action(ACTION_SIGN_IN, "Try again"), terminal_view];
            ("didntFinish", None)
        }
        Some(Phase::DidntFinish(ended)) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Error;
            notice.title = "Sign-in didn't finish".to_string();
            notice.detail = Some(match ended {
                Ended::Refused(why) => why,
                Ended::Cancelled => format!("{label} is still signed out because the sign-in was cancelled. Try again when you're ready."),
                Ended::TimeLimit => format!("{label} is still signed out because the browser sign-in was open for 15 minutes. Try again when you're ready."),
                Ended::Failed | Ended::CodeFailed(_) => format!("{label} is still signed out because its sign-in stopped with an error. Try again when you're ready."),
            });
            notice.actions = vec![action(ACTION_SIGN_IN, "Try again"), terminal_view];
            ("didntFinish", None)
        }
    };
    // CDXC:AgentProviders 2027-01-01 DECISION: every sign-in says which account it is for (session_chat_sign_in_words.rs). This one is the computer's own login, which has no saved account to name and keeps whichever account the browser picks, so the card says that.
    if matches!(state, "signedOut" | "waiting") {
        if let Some(detail) = notice.detail.as_mut() {
            detail.push_str(&format!(
                " The account you pick is the one {label} uses on {computer}."
            ));
        }
    }
    // `agentId`, `takesCode` and `signInId` are newer than the 11.2.1 phones, which read none of
    // them: the code box shows only where the chat core knows them (gx-chat-core
    // questions/sign_in.rs), and only for the sign-in `signInId` names.
    notice.sign_in = Some(json!({
        "agent": label,
        "agentId": agent,
        "state": state,
        "computerName": computer,
        "url": url,
        "signInId": sign_in_id,
        "takesCode": takes_code,
        "held": held,
        // Newer than the chat cores before 2026-12-12, which read none of them: what the person
        // does on the page (agent_sign_in.rs `Kind`), Codex's one-time code, and whether a
        // device other than the computer can finish the sign-in.
        "kind": kind,
        "userCode": user_code,
        "anywhere": kind.as_deref().map_or(takes_code || agent == "codex", |kind| kind != "browser"),
    }));
}

/// `words` with its first letter in capitals, to start a sentence.
fn capitalized(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Takes the sign-in page's address, and the id its code box answers, off a chat read for callers
/// the server doesn't count as the user's own (`Principal::is_users_own_caller`; Q216 in
/// gx-chat-core questions/sign_in.rs): whoever finishes the page picks the account the computer's
/// agent signs in with.
pub(crate) fn drop_link(result: &mut Map<String, Value>) {
    if let Some(sign_in) = result
        .get_mut("terminalNotice")
        .and_then(|notice| notice.get_mut("signIn"))
        .and_then(Value::as_object_mut)
    {
        sign_in.remove("url");
        sign_in.remove("signInId");
    }
}

/// [`drop_link`] for a chat frame on an event socket without the sign-in link.
pub(crate) fn frame_without_link(
    event: crate::events::EventPayload,
) -> crate::events::EventPayload {
    let has_link = event
        .get("terminalNotice")
        .and_then(|notice| notice.get("signIn"))
        .is_some_and(|sign_in| {
            ["url", "signInId"]
                .iter()
                .any(|field| sign_in.get(field).is_some_and(|value| !value.is_null()))
        });
    if !has_link {
        return event;
    }
    let mut value = (*event).clone();
    if let Some(frame) = value.as_object_mut() {
        drop_link(frame);
    }
    value.into()
}

/// Takes the owner's account and computer off a sign-in card, for a Collab guest: only the owner
/// can sign in, and the card's words, its raw lines and `signIn` name both.
pub(crate) fn hide_account_from_guest(result: &mut Map<String, Value>) {
    let Some(notice) = result
        .get_mut("terminalNotice")
        .and_then(Value::as_object_mut)
        .filter(|notice| notice.get("kind") == Some(&json!(SESSION_CHAT_NOTICE_LOGIN_EXPIRED)))
    else {
        return;
    };
    notice.insert("title".to_string(), json!("The agent is signed out"));
    notice.insert(
        "detail".to_string(),
        json!("The owner of this chat has to sign in again."),
    );
    for field in ["details", "errorLines", "screenTail", "signIn"] {
        notice.remove(field);
    }
    // Which saved account a button signs in: no guest can press it.
    for action in notice
        .get_mut("actions")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        action.remove("accountId");
    }
}

/// [`hide_account_from_guest`] for a chat frame on a guest's event socket.
pub(crate) fn frame_for_guest(event: crate::events::EventPayload) -> crate::events::EventPayload {
    if event["terminalNotice"]["kind"] != SESSION_CHAT_NOTICE_LOGIN_EXPIRED {
        return event;
    }
    let mut value = (*event).clone();
    if let Some(frame) = value.as_object_mut() {
        hide_account_from_guest(frame);
    }
    value.into()
}

/// The project and session rows of a card's chat, and its sign-in agent.
fn read_chat(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<&'static str, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| invalid("This chat no longer exists."))?;
    let project = repository
        .get_project(project_id)?
        .ok_or_else(|| invalid("This chat's project no longer exists."))?;
    sign_in_agent_in(&repository, &state.paths.home_dir, &project, &session)
        .ok_or_else(|| invalid("This chat signs in from Settings > Accounts, not from here."))
}

/// Whether the chat is a Native chat of an agent Ghostex can't sign in itself.
fn manual_chat(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    repository
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .is_some_and(|session| {
            crate::acp::session_is_acp(&session) && manual_family(&session).is_some()
        })
}

/// Whether the chat shows its sign-in card right now: a sign-in it waits on or that didn't finish,
/// or a signed-out card this module words.
fn shows_card(state: &AppState, project_id: &str, session_id: &str) -> bool {
    crate::session_chat_options::cached_session_chat_terminal_notice(state, project_id, session_id)
        .is_some_and(|notice| notice.sign_in.is_some())
}

/// Sign in and Try again on the card.
#[crate::one_copy]
pub(crate) async fn start(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, ACTION_SIGN_IN)?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    // Only a chat that shows its sign-in card right now signs in from here.
    if !shows_card(state, &project_id, &session_id) {
        return Err(invalid("This chat isn't asking you to sign in."));
    }
    let native = crate::acp::session_is_acp(&target.session);
    let owned = state.clone();
    let (pid, sid) = (project_id.clone(), session_id.clone());
    let (agent, turn_signed_out) = tokio::task::spawn_blocking(move || {
        let agent = read_chat(&owned, &pid, &sid)?;
        // The chat's last Native turn ended because the agent is signed out.
        let turn_signed_out = native
            && matches!(agent, "claude" | "codex")
            && crate::acp::startup_error::get(&pid, &sid).is_none()
            && crate::acp::channel::channel_state(&pid, &sid).is_some_and(|state| {
                state
                    .get("authError")
                    .and_then(Value::as_str)
                    .is_some_and(|error| !error.trim().is_empty())
            });
        Ok::<_, DomainStateError>((agent, turn_signed_out))
    })
    .await
    .map_err(|error| invalid(error.to_string()))??;
    // A Native Claude or Codex turn that failed on the login: its message goes out once more after
    // the sign-in. A failed start never sent its message, which is still held in the queue.
    let resend = turn_signed_out
        .then(|| {
            SENT.lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key(&project_id, &session_id))
                .cloned()
        })
        .flatten()
        .filter(|sent| !sent.images && sent.at.elapsed() < RESEND_WITHIN);
    let resend = {
        let book = book();
        let earlier = book.waits.get(&key(&project_id, &session_id));
        // A second click while the browser is open changes nothing.
        if earlier.is_some_and(|wait| matches!(wait.phase, Phase::Waiting { .. })) {
            return Ok(());
        }
        // Try again after Cancel keeps the message the first Sign in held, while nothing newer
        // went out and the chat's last turn still ended signed out (`forget_sent`).
        resend.or_else(|| {
            earlier
                .filter(|_| turn_signed_out)
                .and_then(|wait| wait.resend.clone())
        })
    };
    let home = state.paths.home_dir.clone();
    // The card's Sign in on a paired phone or the owner's other desktop says so (gx-chat-core
    // questions/sign_in.rs); older clients don't, and keep the computer's own sign-in.
    let from_another_device =
        params.get("fromAnotherDevice").and_then(Value::as_bool) == Some(true);
    // Signed in meanwhile (in a terminal, in Settings): nothing to open, only the restart
    // (`chat_start` answers true). The chat waits on a sign-in only once one runs for it, so its
    // Cancel can only ever stop that one.
    let started = tokio::task::spawn_blocking(move || {
        crate::agent_sign_in::chat_start(&home, agent, from_another_device, false)
    })
    .await
    .map_err(|error| invalid(error.to_string()))?;
    let waiting = |phase: Phase, resend: Option<_>| Wait {
        agent,
        phase,
        since: Instant::now(),
        resend,
    };
    match started {
        Ok(true) => {
            book().waits.remove(&key(&project_id, &session_id));
            let state = state.clone();
            let (pid, sid) = (project_id.clone(), session_id.clone());
            tokio::spawn(async move { finish(&state, &pid, &sid, agent, resend, false).await });
        }
        Ok(false) => {
            book().waits.insert(
                key(&project_id, &session_id),
                waiting(
                    Phase::Waiting {
                        sign_in_id: None,
                        url: None,
                        takes_code: crate::agent_sign_in::takes_code(agent),
                        checking: false,
                        kind: None,
                        user_code: None,
                    },
                    resend,
                ),
            );
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatAgentSignInStarted",
                &project_id,
                &session_id,
                &format!(
                    "Started {}'s own sign-in from the chat's card.",
                    agent_label(agent)
                ),
                &[],
            );
            watch(state, agent);
        }
        Err(why) => {
            book().waits.insert(
                key(&project_id, &session_id),
                waiting(Phase::DidntFinish(Ended::Refused(why.clone())), resend),
            );
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatAgentSignInRefused",
                &project_id,
                &session_id,
                &format!("{}'s sign-in did not start: {why}", agent_label(agent)),
                &[],
            );
        }
    }
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
    Ok(())
}

/// "Sign in another way" on a waiting Codex code sign-in: Codex's usual sign-in replaces it, and
/// the card takes the address its last page tried to load. The chat keeps waiting throughout.
pub(crate) async fn other_way(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = crate::session_chat_send::resolve_session_chat_send_target(
        state,
        params,
        ACTION_OTHER_WAY,
    )?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    let agent = {
        let book = book();
        let wait = book
            .waits
            .get(&key(&project_id, &session_id))
            .filter(|wait| matches!(wait.phase, Phase::Waiting { .. }) && wait.agent == "codex")
            .ok_or_else(|| invalid("This chat isn't waiting on a Codex sign-in."))?;
        wait.agent
    };
    let home = state.paths.home_dir.clone();
    let started = tokio::task::spawn_blocking(move || {
        crate::agent_sign_in::chat_start(&home, agent, true, true)
    })
    .await
    .map_err(|error| invalid(error.to_string()))?;
    match started {
        // Signed in meanwhile: the watcher restarts the chat on its next look.
        Ok(_) => {
            if let Some(wait) = book().waits.get_mut(&key(&project_id, &session_id)) {
                if let Phase::Waiting {
                    url,
                    sign_in_id,
                    kind,
                    user_code,
                    takes_code,
                    ..
                } = &mut wait.phase
                {
                    // Until the new login prints its page, the card shows no old page or code.
                    *url = None;
                    *sign_in_id = None;
                    *user_code = None;
                    *kind = Some("address".to_string());
                    *takes_code = true;
                }
            }
            watch(state, agent);
        }
        Err(why) => {
            if let Some(wait) = book().waits.get_mut(&key(&project_id, &session_id)) {
                wait.phase = Phase::DidntFinish(Ended::Refused(why));
                wait.since = Instant::now();
            }
        }
    }
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
    Ok(())
}

/// Cancel on the waiting card: this chat stops waiting, and the agent's sign-in stops once no
/// other chat waits on it.
pub(crate) async fn cancel(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, ACTION_CANCEL)?;
    let stop = {
        let mut book = book();
        let Some(wait) = book
            .waits
            .get_mut(&key(&target.project_id, &target.session_id))
        else {
            return Ok(());
        };
        // Only a chat that was waiting stops anything: one whose sign-in already ended has nothing
        // of its own left to stop.
        let was_waiting = matches!(wait.phase, Phase::Waiting { .. });
        wait.phase = Phase::DidntFinish(Ended::Cancelled);
        wait.since = Instant::now();
        let agent = wait.agent;
        (was_waiting
            && !book
                .waits
                .values()
                .any(|wait| wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. })))
        .then_some(agent)
    };
    // A chat never waits on Switch Google account (`chat_start`), and `chat_stop` leaves one
    // running if it finds it: that switch is the computer's to finish or cancel.
    if let Some(agent) = stop {
        let _ = crate::agent_sign_in::chat_stop(agent);
    }
    crate::session_chat_options::forget_session_chat_options(
        state,
        &target.project_id,
        &target.session_id,
    );
    Ok(())
}

/// Try again on the card of an agent Ghostex can't sign in itself: the chat restarts (its failed
/// start forgotten), so the agent reads the sign-in the user made on the computer.
pub(crate) async fn retry(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, ACTION_RETRY)?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    if !shows_card(state, &project_id, &session_id) {
        return Err(invalid("This chat isn't asking you to sign in."));
    }
    let family = crate::acp::resolve_native_family_for_session(&target.session).unwrap_or_default();
    // A turn that failed signed out: its message goes out once more after the restart (as Sign
    // in does for Claude Code and Codex, Q213). A failed start never sent its message, which is
    // still held in the queue.
    let resend = crate::acp::startup_error::get(&project_id, &session_id)
        .is_none()
        .then(|| {
            SENT.lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key(&project_id, &session_id))
                .cloned()
        })
        .flatten()
        .filter(|sent| !sent.images && sent.at.elapsed() < RESEND_WITHIN);
    finish(state, &project_id, &session_id, &family, resend, true).await;
    Ok(())
}

/// Sign in on the card of an agent Ghostex can't sign in itself, from a client that doesn't open
/// the terminal itself ([`ACTION_OPEN_TERMINAL`]).
pub(crate) async fn open_terminal(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = crate::session_chat_send::resolve_session_chat_send_target(
        state,
        params,
        ACTION_OPEN_TERMINAL,
    )?;
    let sign_in = manual_family(&target.session)
        .and_then(|family| Some((manual_sign_in(&family)?, agent_label(&family))));
    let Some((sign_in, label)) =
        sign_in.filter(|_| shows_card(state, &target.project_id, &target.session_id))
    else {
        return Err(invalid("This chat isn't asking you to sign in."));
    };
    crate::shown_commands::run_in_project_terminal(
        state,
        &target.project_id,
        &format!("Sign in to {label}"),
        sign_in.command,
    )
    .await
}

/// Sign in on a terminal chat's sign-in card (Antigravity's menu): Enter on the agent's own
/// sign-in menu, whose first row opens the browser sign-in on the computer. The menu is read now
/// and again at the front of the send queue, right before the Enter is written.
pub(crate) async fn sign_in_in_terminal(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = crate::session_chat_send::resolve_session_chat_send_target(
        state,
        params,
        crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN_TERMINAL,
    )?;
    let agent_id = crate::session_chat_follower::session_chat_agent_for_session(&target.session);
    let agent = crate::session_chat_options::session_chat_option_agent(agent_id.as_deref())
        .filter(|_| !crate::acp::session_is_acp(&target.session));
    let gone = || invalid("The sign-in menu isn't showing any more. Look at the chat again.");
    let (Some(agent), Some(agent_id)) = (agent, agent_id) else {
        return Err(gone());
    };
    let screen = crate::session_chat_send::capture_session_terminal_text(&target.zmx_name).await;
    if !screen.as_deref().is_some_and(|screen| {
        crate::session_chat_notice::terminal_sign_in_menu_showing(agent, screen)
    }) {
        return Err(gone());
    }
    crate::session_chat_send::enqueue_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-terminal-sign-in",
        vec![
            crate::session_chat_send::SessionChatSendStep::GuardTerminalSignIn { agent: agent_id },
        ],
    );
    crate::session_chat_options::forget_session_chat_options(
        state,
        &target.project_id,
        &target.session_id,
    );
    Ok(())
}

/// Whether the chat waits on its sign-in card: its agent must not be restarted meanwhile, since a
/// restart would only fail the same way (session_chat_agent_restart.rs `heal_failed_start`).
pub(crate) fn waiting(project_id: &str, session_id: &str) -> bool {
    book()
        .waits
        .get(&key(project_id, session_id))
        .is_some_and(|wait| matches!(wait.phase, Phase::Waiting { .. }))
}

/// Whether restarting this chat's agent, whose start failed because it isn't signed in, would only
/// fail again: it is on the computer's own login, no sign-in has landed, and the agent still says
/// it is signed out (or can't tell). A chat on a saved account or a hub keeps today's retries.
pub(crate) fn restart_would_fail(state: &AppState, project_id: &str, session_id: &str) -> bool {
    if waiting(project_id, session_id) {
        return true;
    }
    // An agent Ghostex can't sign in itself has no status to read: it starts again from the
    // card's Try again, once the user signed it in.
    if manual_chat(state, project_id, session_id) {
        return true;
    }
    let Ok(agent) = read_chat(state, project_id, session_id) else {
        return false;
    };
    crate::agent_sign_in::chat_signed_in(&state.paths.home_dir, agent) != Some(true)
}

/// Starts the agent's watcher unless one runs: it asks where the sign-in stands every few seconds
/// and moves every chat waiting on that agent along.
fn watch(state: &AppState, agent: &'static str) {
    if !book().watching.insert(agent) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            {
                let mut book = book();
                let waiting = book
                    .waits
                    .values()
                    .any(|wait| wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. }));
                if !waiting {
                    book.watching.remove(agent);
                    return;
                }
            }
            let home = state.paths.home_dir.clone();
            let Ok(progress) = tokio::task::spawn_blocking(move || {
                crate::agent_sign_in::chat_progress(&home, agent)
            })
            .await
            else {
                continue;
            };
            let outcome = match progress {
                ChatSignIn::Running {
                    sign_in_id,
                    url,
                    takes_code,
                    checking,
                    kind,
                    user_code,
                } => {
                    let now = Phase::Waiting {
                        sign_in_id,
                        url,
                        takes_code,
                        checking,
                        kind,
                        user_code,
                    };
                    let changed = {
                        let mut book = book();
                        let mut changed = Vec::new();
                        for ((pid, sid), wait) in book.waits.iter_mut() {
                            if wait.agent != agent
                                || !matches!(wait.phase, Phase::Waiting { .. })
                                || wait.phase == now
                            {
                                continue;
                            }
                            wait.phase = now.clone();
                            changed.push((pid.clone(), sid.clone()));
                        }
                        changed
                    };
                    for (pid, sid) in changed {
                        crate::session_chat_options::forget_session_chat_options(
                            &state, &pid, &sid,
                        );
                    }
                    continue;
                }
                ChatSignIn::SignedIn => None,
                ChatSignIn::Ended {
                    timed_out: true, ..
                } => Some(Ended::TimeLimit),
                ChatSignIn::Ended {
                    code_failure: Some(failure),
                    ..
                } => Some(Ended::CodeFailed(failure)),
                ChatSignIn::Ended { .. } => Some(Ended::Failed),
                // No sign-in runs any more and none landed: stopped elsewhere (setup's Cancel).
                ChatSignIn::Idle => Some(Ended::Cancelled),
            };
            let chats = {
                let mut book = book();
                book.watching.remove(agent);
                let chats: Vec<((String, String), Wait)> = book
                    .waits
                    .iter()
                    .filter(|(_, wait)| {
                        wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. })
                    })
                    .map(|(key, wait)| (key.clone(), wait.clone()))
                    .collect();
                for (chat, _) in &chats {
                    match &outcome {
                        None => {
                            book.waits.remove(chat);
                        }
                        Some(ended) => {
                            if let Some(wait) = book.waits.get_mut(chat) {
                                wait.phase = Phase::DidntFinish(ended.clone());
                                wait.since = Instant::now();
                            }
                        }
                    }
                }
                chats
            };
            for ((pid, sid), wait) in chats {
                match &outcome {
                    None => finish(&state, &pid, &sid, agent, wait.resend, false).await,
                    Some(ended) => {
                        crate::session_chat_options::forget_session_chat_options(
                            &state, &pid, &sid,
                        );
                        crate::session_chat_send_diagnostics::record_send_recovery(
                            &state,
                            "sessionChatAgentSignInEnded",
                            &pid,
                            &sid,
                            &format!(
                                "{}'s sign-in did not finish: {}",
                                agent_label(agent),
                                format!("{ended:?}")
                            ),
                            &[],
                        );
                    }
                }
            }
            return;
        }
    });
}

/// Whether the chat is still running (not put to sleep or closed while it waited).
fn chat_running(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    crate::session_chat_send::resolve_session_chat_send_target(state, &params, ACTION_SIGN_IN)
        .is_ok_and(|target| target.session["lifecycleState"].as_str() == Some("running"))
}

/// The agent says it is signed in, or Try again was pressed on the card of an agent Ghostex can't
/// sign in (`retried`): the chat restarts (its failed start forgotten), and a Native message that
/// failed on the login goes out once more, after anything already held. A chat put
/// to sleep or closed while it waited stays that way, and a message older than an hour stays
/// unsent.
#[crate::one_copy]
async fn finish(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: &str,
    resend: Option<Sent>,
    retried: bool,
) {
    let why = if retried {
        "was tried again"
    } else {
        "is signed in"
    };
    crate::acp::startup_error::clear(project_id, session_id);
    if !chat_running(state, project_id, session_id) {
        crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
        crate::session_chat_send_diagnostics::record_send_recovery(
            state,
            "sessionChatAgentSignInLeftAsleep",
            project_id,
            session_id,
            &format!(
                "{} {why}; the chat was put to sleep or closed, so it was left that way.",
                agent_label(agent)
            ),
            &[],
        );
        return;
    }
    let restarted = crate::session_chat_queue_runtime::cycle_session(state, project_id, session_id)
        .await
        .is_ok();
    if restarted && !retried {
        let owned = state.clone();
        let (p, s) = (project_id.to_string(), session_id.to_string());
        let cleared = tokio::task::spawn_blocking(move || {
            crate::accounts::login_expired::clear_hold(&owned, &p, &s)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        if cleared {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
        }
    }
    let resend = resend.filter(|sent| {
        restarted
            && sent.at.elapsed() < RESEND_WITHIN
            && chat_running(state, project_id, session_id)
    });
    if let Some(sent) = resend {
        // Sent once: the kept copy goes, unless a newer message replaced it meanwhile.
        {
            let mut kept = SENT.lock().unwrap_or_else(|e| e.into_inner());
            if kept
                .get(&key(project_id, session_id))
                .is_some_and(|kept| kept.at == sent.at)
            {
                kept.remove(&key(project_id, session_id));
            }
        }
        let text = sent.text;
        let owned = state.clone();
        let (pid, sid) = (project_id.to_string(), session_id.to_string());
        let queued = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&owned.paths).ok()?;
            crate::session_chat_queue::enqueue_session_chat_prompt(&db, &pid, &sid, &text, true)
                .ok()
        })
        .await
        .ok()
        .flatten()
        .is_some();
        if queued {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state, project_id, session_id,
            );
        }
    }
    crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        if restarted {
            "sessionChatAgentSignInRestarted"
        } else {
            "sessionChatAgentSignInRestartFailed"
        },
        project_id,
        session_id,
        &format!(
            "{} {why}; {} the chat.",
            agent_label(agent),
            if restarted {
                "restarted"
            } else {
                "could not restart"
            }
        ),
        &[],
    );
}

#[cfg(test)]
mod guest_tests {
    use super::*;

    fn frame(kind: &str) -> Value {
        json!({
            "projectId": "P1",
            "terminalNotice": {
                "kind": kind,
                "title": "Work is signed out",
                "detail": "Claude Code's login for account 3 (work@example.com) on studio expired.",
                "details": "work@example.com: login expired",
                "errorLines": "work@example.com",
                "screenTail": "work@example.com",
                "signIn": { "agent": "Claude Code", "computerName": "studio" },
                "actions": [{ "id": "reconnect", "accountId": "claude:hash-of-work" }],
                "detectedAt": "2027-01-01T00:00:00.000Z",
            },
        })
    }

    #[test]
    fn a_guest_reads_no_account_and_no_computer_on_a_sign_in_card() {
        let event = frame(SESSION_CHAT_NOTICE_LOGIN_EXPIRED);
        let mut read = event.as_object().cloned().unwrap();
        hide_account_from_guest(&mut read);
        let sent = frame_for_guest(event.into());
        for seen in [&Value::Object(read), &*sent] {
            let text = seen.to_string();
            for secret in ["Work", "@", "account 3", "studio", "hash-of-work"] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
            assert_eq!(seen["terminalNotice"]["title"], "The agent is signed out");
            assert_eq!(
                seen["terminalNotice"]["detail"],
                "The owner of this chat has to sign in again."
            );
            assert_eq!(seen["projectId"], "P1");
        }
    }

    #[test]
    fn other_cards_reach_a_guest_unchanged() {
        let event = frame("usageLimit");
        assert_eq!(*frame_for_guest(event.clone().into()), event);
    }
}
