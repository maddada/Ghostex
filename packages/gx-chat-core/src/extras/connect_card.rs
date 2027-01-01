//! The card that asks the user to connect something: what gets connected and why, the account to
//! use, and the steps, each with a button for its page. It is drawn in place of the command strip
//! of a Needs you row (extras/needs_you.rs) or a coordinator ask (extras/work_cards/dock.rs).
//!
//! The row stays an ordinary to-do with a title, a detail and a command, so an app from before the
//! card shows the same steps as text. The command says which connection it is; gxserver looks
//! whether it works (`needsYou.connections` on the chat frame) and settles the row by itself.
//!
//! CDXC:Connectors 2027-01-01 DECISION:
//! User, of a plain to-do that asked them to connect GitHub to a Claude account: "this kind of request needs to be a card that's specific for connecting somehow. like i know that i need to open claude.ai on my [account] toconnect github there there but a regular user wouldn't know this at all". On the page with the card (Q3, Q4) they picked "All steps in view" over one step at a time, and "In your own browser" over Ghostex's own browser with that account's profile, so the card names the account to be signed in as.
//!
//! CDXC:Connectors 2027-01-01 WHY:
//! An agent only names the connection. Were the words or the address its own, it could send the user to any page and call it a sign-in, so they are written here and a row whose words differ is drawn as a plain to-do.
//! SEE-ALSO: server/src/session_needs_you/connect.rs (adds the row, looks, settles), server/src/connectors/agent/sign_in_row.rs, apps/desktop/src/app/native_chat/work_cards/connect_card.rs, apps/mobile/app/src/chat/native/cards/ConnectCard.tsx.

use serde_json::{json, Value};

use super::needs_you_command::{self, split_safe_words};
use crate::action::UserAction;
use crate::effect::Effect;
use crate::menus::native_accounts::account_text;
use crate::session::computer;
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

/// The words every GitHub-to-Claude row's command starts with, which is how one is found.
pub const GITHUB_CLAUDE_COMMAND: &str = "ghostex needs-you connect github-claude";
/// The account of a connection on the login Claude Code itself uses on the computer.
pub const CURRENT_LOGIN: &str = "current";
/// The answer that leaves something unconnected.
pub const NOT_NOW: &str = "Not now";

const CLAUDE_CODE_PAGE: &str = "https://claude.ai/code";
const CLAUDE_GITHUB_APP_PAGE: &str = "https://github.com/apps/claude/installations/new";

/// GitHub, connected to a Claude account so its cloud can read `repo`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GithubToClaude {
    /// The saved account's id, or [`CURRENT_LOGIN`].
    pub account: String,
    /// `owner/name`.
    pub repo: String,
}

impl GithubToClaude {
    pub const TITLE: &'static str = "Connect GitHub to Claude";

    /// `None` for an account or repository that could not be told apart from other words.
    pub fn new(account: &str, repo: &str) -> Option<Self> {
        let plain = |text: &str, more: &[char]| {
            !text.is_empty()
                && !text.starts_with('-')
                && text
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || more.contains(&letter))
        };
        let (owner, name) = repo.split_once('/')?;
        (plain(account, &['-', '_', '.', ':', '@', '+'])
            && plain(owner, &['-', '_'])
            && plain(name, &['-', '_', '.']))
        .then(|| Self {
            account: account.to_string(),
            repo: repo.to_string(),
        })
    }

    pub fn command(&self) -> String {
        format!(
            "{GITHUB_CLAUDE_COMMAND} --account {} --repo {}",
            self.account, self.repo
        )
    }

    /// The connection of a row's command, which has to be [`Self::command`] word for word.
    pub fn parse(command: &str) -> Option<Self> {
        let words = split_safe_words(command.trim())?;
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let ["ghostex", "needs-you", "connect", "github-claude", "--account", account, "--repo", repo] =
            words.as_slice()
        else {
            return None;
        };
        Self::new(account, repo)
    }

    fn name(&self) -> &str {
        self.repo.split_once('/').map_or("", |(_, name)| name)
    }

    fn why(&self) -> String {
        format!("Its cloud needs GitHub to work on {}.", self.repo)
    }

    fn step_words(&self, step: Step) -> String {
        match step {
            Step::Github => {
                "Connect GitHub when claude.ai asks for it, and approve it on GitHub.".to_string()
            }
            Step::Repository => format!(
                "On GitHub, give Claude's app access to {} and confirm.",
                self.name()
            ),
        }
    }

    /// The row's detail, for an app from before the card and for notifications.
    pub fn detail(&self, account_label: &str) -> String {
        let account = match account_label.trim() {
            "" => String::new(),
            label => format!(" Use the Claude account {label}."),
        };
        format!(
            "Claude's cloud needs GitHub to work on {}.{account}\n\n1. Open [claude.ai/code]({CLAUDE_CODE_PAGE}). {}\n2. Open [Claude's GitHub app]({CLAUDE_GITHUB_APP_PAGE}). {}\n\nGhostex notices by itself when it works.",
            self.repo,
            self.step_words(Step::Github),
            self.step_words(Step::Repository),
        )
    }
}

/// The two things to do, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Github,
    Repository,
}

impl Step {
    pub const ALL: [Self; 2] = [Self::Github, Self::Repository];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Repository => "repository",
        }
    }

    pub fn of(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.as_str() == text)
    }

    fn title(self) -> &'static str {
        match self {
            Self::Github => "Connect GitHub",
            Self::Repository => "Add the repository",
        }
    }

    fn site(self) -> &'static str {
        match self {
            Self::Github => "claude.ai",
            Self::Repository => "GitHub",
        }
    }

    fn page(self) -> &'static str {
        match self {
            Self::Github => CLAUDE_CODE_PAGE,
            Self::Repository => CLAUDE_GITHUB_APP_PAGE,
        }
    }
}

/// The detail of Ghostex's own "Sign in to …" row (server/src/connectors/agent/sign_in_row.rs).
pub fn sign_in_detail(name: &str) -> String {
    format!("{}{}", sign_in_why(name), sign_in_rest(name))
}

fn sign_in_why(name: &str) -> String {
    format!("The agent needs {name}, and its sign-in has ended or was never finished.")
}

fn sign_in_rest(name: &str) -> String {
    format!(" Sign in opens {name}'s own page in the browser on this computer; the chat goes on by itself afterwards.")
}

/// A Needs you row or coordinator ask, as the card reads it.
pub struct ConnectRow<'a> {
    /// The row's key, and how its buttons name it to gxserver.
    pub key: &'a str,
    pub item: &'a str,
    pub ask: &'a str,
    pub title: &'a str,
    pub detail: &'a str,
    pub command: &'a str,
}

/// Puts the card into `value`, a dock row's fields, when `row` asks to connect something. The card
/// says what the row's detail does, so the detail is not shown beside it.
///
/// `connect` is `{why, account?, steps: [{title, state, text, waiting, failed, button?}], notNow?,
/// answer?}`, or `{done: {title, text}}` at the end. A step's `state` is `done`, `now` or `later`. A
/// `button` is `{label, main, action}` with a `url` for the browser of whoever presses it, or
/// `onComputer` for one that runs on the chat's computer.
pub fn place(state: &ChatState, row: &ConnectRow, value: &mut Value) {
    let answer = |label: &str| {
        value["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|button| button["label"] == label)
            .map(|button| button["command"].clone())
    };
    // A chat no answer can be sent to has no such answer: its row is only put away.
    let not_now = answer(NOT_NOW).unwrap_or_else(|| value["dismiss"].clone());
    let done = answer("Done").unwrap_or(Value::Null);
    let github = (row.title == GithubToClaude::TITLE)
        .then(|| GithubToClaude::parse(row.command))
        .flatten();
    let card = match &github {
        Some(connection) => Some(github_card(state, row, connection, not_now, done)),
        None => sign_in_card(state, row),
    };
    let Some(card) = card else { return };
    if github.is_some() {
        // Its answers are on the card.
        value["buttons"] = json!([]);
    }
    value["connect"] = card;
    for (field, none) in [
        ("body", json!("")),
        ("preview", json!("")),
        ("details", json!(false)),
        ("hasDetail", json!(false)),
    ] {
        value[field] = none;
    }
}

fn github_card(
    state: &ChatState,
    row: &ConnectRow,
    connection: &GithubToClaude,
    not_now: Value,
    done: Value,
) -> Value {
    let live = live(state, &connection.command());
    let repo = &connection.repo;
    if live["step"] == "done" {
        return json!({
            "done": {
                "title": "GitHub is connected",
                "text": format!("Claude can read {repo} now. The agent goes on by itself."),
            },
        });
    }
    let now = Step::of(live["step"].as_str().unwrap_or_default()).unwrap_or(Step::Github);
    // A press shows at once, before gxserver's word about it is back.
    let pressed = state
        .extras
        .panels
        .connect_presses
        .values()
        .any(|press| press.key == row.key && press.step == now.as_str());
    let phase = match live["phase"].as_str().unwrap_or_default() {
        _ if pressed => "waiting",
        phase => phase,
    };
    let steps: Vec<Value> = Step::ALL
        .into_iter()
        .map(|step| {
            if step != now {
                let done = step == Step::Github;
                return json!({
                    "title": step.title(),
                    "state": if done { "done" } else { "later" },
                    "text": if done { String::new() } else { connection.step_words(step) },
                });
            }
            let text = match (phase, step) {
                ("waiting", _) => format!("Finish on {}. This moves on by itself.", step.site()),
                ("missing", Step::Github) => "GitHub isn't connected to this account yet. Check that claude.ai is signed in as the account above.".to_string(),
                ("missing", Step::Repository) => format!("Claude still can't see {repo}. Give its app access to it on GitHub. In an organization, an owner may have to approve it."),
                ("unknown", _) => format!("{} Ghostex can't check this right now, so press Done when it's connected.", connection.step_words(step)),
                _ => connection.step_words(step),
            };
            let again = matches!(phase, "waiting" | "missing");
            json!({
                "title": step.title(),
                "state": "now",
                "text": text,
                "waiting": phase == "waiting",
                "button": {
                    "label": if again { "Open it again".to_string() } else { format!("Open {}", step.site()) },
                    "main": !again,
                    "url": step.page(),
                    "action": {
                        "type": "openConnectStep",
                        "key": row.key,
                        "item": row.item,
                        "ask": row.ask,
                        "step": step.as_str(),
                    },
                },
            })
        })
        .collect();
    json!({
        "why": connection.why(),
        "account": account_text(
            state.core.hide_account_emails,
            live["account"].as_str().unwrap_or_default(),
        ),
        "steps": steps,
        "notNow": not_now,
        "answer": if phase == "unknown" { done } else { Value::Null },
    })
}

fn live<'a>(state: &'a ChatState, command: &str) -> &'a Value {
    static NONE: Value = Value::Null;
    state
        .session
        .needs_you
        .as_ref()
        .map_or(&NONE, |needs_you| &needs_you["connections"][command])
}

/// Ghostex's own "Sign in to …" row as a card with one step. Its button runs the row's command on
/// the chat's computer, because the service's page answers to that computer.
fn sign_in_card(state: &ChatState, row: &ConnectRow) -> Option<Value> {
    if needs_you_command::run_label(row.command).is_empty() {
        return None;
    }
    let name = row.title.strip_prefix("Sign in to ")?;
    // An automation's run says which one it is before the rest.
    let why = row.detail.strip_suffix(sign_in_rest(name).as_str())?;
    if !why.ends_with(&sign_in_why(name)) {
        return None;
    }
    let run = needs_you_command::current_run(state, row.key);
    let run_state = run["state"].as_str().unwrap_or_default();
    if run_state == "succeeded" {
        return Some(json!({
            "done": {
                "title": format!("{name} is connected"),
                "text": "The agent goes on by itself.",
            },
        }));
    }
    let start = |label: &str, main: bool| {
        json!({
            "label": label,
            "main": main,
            "onComputer": true,
            "action": needs_you_command::run_action(row.key, row.item, row.ask),
        })
    };
    // The sign-in runs where the chat does, which may not be the computer in front of the user.
    let computer = match computer::remote(state).map(|computer| computer.name.trim()) {
        None => "this computer",
        Some("") => "the chat's computer",
        Some(name) => name,
    };
    let error = run["error"].as_str().unwrap_or_default().trim();
    let waiting = matches!(run_state, "running" | "waiting");
    let (text, button) = match run_state {
        "" => (
            format!("On {name}'s own page, in the browser on {computer}."),
            start("Sign in", true),
        ),
        "running" | "waiting" => (
            format!("Finish on {name}'s page on {computer}. This moves on by itself."),
            json!({
                "label": "Stop",
                "main": false,
                "action": needs_you_command::stop_action(row.key, row.item, row.ask),
            }),
        ),
        _ if error.is_empty() => (
            "It ended before you were signed in.".to_string(),
            start("Try again", true),
        ),
        _ => (error.to_string(), start("Try again", true)),
    };
    Some(json!({
        "why": why,
        "steps": [{
            "title": "Sign in",
            "state": "now",
            "text": text,
            "waiting": waiting,
            "failed": !run_state.is_empty() && !waiting,
            "button": button,
        }],
    }))
}

/// A step's page the user just opened, until gxserver has answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    key: String,
    step: String,
}

/// `openConnectStep`: the app opened the step's page in its own browser, so gxserver looks often
/// from now on.
pub fn handle_open(state: &mut ChatState, action: &UserAction, request_id: u64) -> Vec<Effect> {
    let text = |name: &str| {
        action
            .param(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let (key, item, ask, step) = (text("key"), text("item"), text("ask"), text("step"));
    if key.is_empty() || item.is_empty() || Step::of(&step).is_none() {
        return Vec::new();
    }
    let mut params = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "op": "connectOpened",
        "key": key,
        "item": item,
        "step": step,
    });
    if !ask.is_empty() {
        params["ask"] = json!(ask);
    }
    state
        .extras
        .panels
        .connect_presses
        .insert(request_id, Press { key, step });
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::CoordinatorBoard,
        params: Box::new(params),
    }]
}

/// Settles `connectOpened`. A failure says nothing: the page is open, and gxserver keeps looking.
pub fn settle_rpc(state: &mut ChatState, request_id: u64) -> Option<Vec<Effect>> {
    state.extras.panels.connect_presses.remove(&request_id)?;
    state.core.request_publish();
    Some(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ghostexs_own_command_is_a_connection() {
        let own = GithubToClaude::new("claude-3", "maddada/Ghostex").unwrap();
        assert_eq!(GithubToClaude::parse(&own.command()), Some(own.clone()));
        let command = own.command();
        for other in [
            format!("{command} --url https://example.com"),
            format!("{command}; rm -rf ~"),
            command.replace("github-claude", "github"),
            command.replace("maddada/Ghostex", "maddada"),
            command.replace("maddada/Ghostex", "a/b/c"),
            command.replace("claude-3", "--repo"),
        ] {
            assert_eq!(GithubToClaude::parse(&other), None, "{other}");
        }
    }

    #[test]
    fn hide_emails_masks_the_account() {
        let connection = GithubToClaude::new("claude-3", "maddada/Ghostex").unwrap();
        let command = connection.command();
        let row = ConnectRow {
            key: "needs-you:Q1",
            item: "Q1",
            ask: "",
            title: GithubToClaude::TITLE,
            detail: "",
            command: &command,
        };
        let mut state = ChatState::default();
        state.session.needs_you = Some(json!({ "connections": {
            command.as_str(): { "account": "sam@example.com", "step": "github", "phase": "ask" },
        } }));
        let account = |state: &ChatState| {
            github_card(state, &row, &connection, Value::Null, Value::Null)["account"].clone()
        };
        assert_eq!(account(&state), "sam@example.com");
        state.core.hide_account_emails = true;
        let masked = account(&state);
        let masked = masked.as_str().unwrap();
        assert!(!masked.is_empty() && !masked.contains("sam@"), "{masked}");
    }
}
