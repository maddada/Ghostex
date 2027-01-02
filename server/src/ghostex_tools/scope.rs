//! Which account, project and computer a `coordinator start-thread` starts its thread on, so its
//! Always allow covers later threads there and nowhere else, and whose question `question show`
//! prints.
//!
//! CDXC:AgentSandbox 2026-12-29 DECISION:
//! User (issue #2856, picked on the triage page): "Always allow also works for threads started with an account, project or computer; commands that only read stop asking; `question show` works without asking only for the chat's own questions." So each combination of account, project and computer asks once, and one never covers another. The rule without any of them stays as it was: it also covers a thread the Control panel sends to another computer, and its card says so.
//! CDXC:AgentSandbox 2026-12-29 WHY:
//! The rule holds what gxserver finds (the saved account's id, the project's id, the computer's server id), not the words the agent wrote: a number names one account for Claude and another for Codex, and a name can move to something else. Only another computer's account and project stay as written, with the agent and that computer's id: this computer can't look them up, so a number there can later be another account. What can't be told apart for certain gets no scope, so its Always allow covers exactly that command, as before. The computer is worked out without `--computer` too: the Control panel can send a thread elsewhere, where the same number is another account.
//! SEE-ALSO: server/src/coordinators/control.rs `start_thread_computer`, server/src/accounts/cli.rs `account_named` (what the command itself uses to find them).

use ghostex_gx_chat_core::menus::native_accounts::account_text;
use serde_json::{json, Map, Value};

use crate::accounts::{account_named, Provider};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// How much of a name a card shows.
const NAME_SHOWN: usize = 80;

/// The flags of `start-thread` that say where a thread runs and on whose account.
pub(super) const START_THREAD_FLAGS: &[(&str, bool)] = &[
    ("account", true),
    ("user-named", false),
    ("project-id", true),
    ("computer", true),
];

/// A thing a scope is tied to: its id, and its name on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) id: String,
    pub(super) name: String,
}

/// What a decision looks up about the calling chat.
pub(super) trait Lookup {
    /// Whether the questions a tag names (`Q12`, `Q12.Q13`) were all asked by this chat.
    fn own_questions(&self, tags: &str) -> bool;
    /// The computer a thread starts on; `Some(None)` for this one, `None` when it isn't settled.
    fn computer(&self, case: &str, work: &str, wanted: &str) -> Option<Option<Named>>;
    /// A project of this computer; `Some(None)` for the chat's own.
    fn project(&self, id: &str) -> Option<Option<Named>>;
    /// The one saved account of this computer that `wanted` names; its name reads after "with".
    fn account(&self, wanted: &str, agent: &str) -> Option<Named>;
}

/// What an Always allow of a thread covers, and the rule that says so.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Scope {
    /// Goes after `command:coordinator start-thread`: empty for a thread in this project, on this
    /// computer, on no account in particular.
    pub(super) rule: String,
    /// "every thread started <words>"
    pub(super) words: String,
}

/// `text` on one line and cut to what a card shows, so a name can't pass for the card's own text.
fn on_card(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_SHOWN)
        .collect()
}

/// Something only another computer can look up, which the rule keeps as the agent wrote it: short
/// and plain, so the card shows all of it.
fn plain(text: &str) -> Option<&str> {
    (!text.is_empty()
        && text.len() <= NAME_SHOWN
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@+".contains(c)))
    .then_some(text)
}

/// The scope of a `start-thread` with these flags; `None` when it can't be told for certain.
pub(super) fn of_thread(flags: &[(&str, Option<&str>)], look: &dyn Lookup) -> Option<Scope> {
    // The value of a flag given once; `Err` for one given twice or without a value.
    let once = |name: &str| -> Result<&str, ()> {
        let mut given = flags.iter().filter(|(flag, _)| *flag == name);
        match (given.next(), given.next()) {
            (None, _) => Ok(""),
            (Some((_, Some(value))), None) if !value.trim().is_empty() => Ok(value.trim()),
            _ => Err(()),
        }
    };
    let account = once("account").ok()?;
    let project = once("project-id").ok()?;
    let agent = once("agent").ok()?;
    let user_named = flags.iter().any(|(flag, _)| *flag == "user-named");
    // It says something about the account only.
    if user_named && account.is_empty() {
        return None;
    }
    let rule = once("rule").ok()?;
    let computer = look.computer(
        rule,
        crate::coordinators::control::launch_work(rule, once("work").ok()?, agent),
        once("computer").ok()?,
    )?;
    let project = match (project, &computer) {
        ("", _) => None,
        (id, None) => look.project(id)?,
        // Another computer's project, which only that computer can name.
        (id, Some(_)) => Some(Named {
            id: plain(id)?.to_string(),
            name: id.to_string(),
        }),
    };
    let account = match (account, &computer) {
        ("", _) => None,
        (wanted, None) => Some(look.account(wanted, agent)?),
        // Its accounts are saved there, so the agent has to be named: a number is one account of
        // Claude's and another of Codex's.
        (wanted, Some(_)) => {
            let (agent, wanted) = (plain(agent)?, plain(wanted)?);
            let label = match agent {
                "claude" => "Claude",
                "codex" => "Codex",
                other => other,
            };
            Some(Named {
                id: format!("{agent} {wanted}"),
                name: format!("the {label} account \u{201c}{wanted}\u{201d} there"),
            })
        }
    };

    let mut rule = Map::new();
    let mut words = match &project {
        Some(project) => {
            rule.insert("project".into(), json!(project.id));
            format!("in the project \u{201c}{}\u{201d}", on_card(&project.name))
        }
        None => "in this project".to_string(),
    };
    if let Some(computer) = &computer {
        rule.insert("computer".into(), json!(computer.id));
        words.push_str(&format!(
            " on the computer \u{201c}{}\u{201d}",
            on_card(&computer.name)
        ));
    }
    if let Some(account) = &account {
        rule.insert("account".into(), json!(account.id));
        words.push_str(&format!(" with {}", account.name));
        if user_named {
            rule.insert("userNamed".into(), json!(true));
            words.push_str(", also while that account is set to Manual");
        }
    }
    Some(Scope {
        rule: if rule.is_empty() {
            String::new()
        } else {
            format!(" {}", Value::Object(rule))
        },
        words,
    })
}

/// [`Lookup`] in gxserver's own state. Blocking.
pub(super) struct Here<'a> {
    pub(super) state: &'a AppState,
    pub(super) project_id: &'a str,
    pub(super) session_id: &'a str,
}

impl Lookup for Here<'_> {
    fn own_questions(&self, tags: &str) -> bool {
        open_gxserver_database(&self.state.paths).is_ok_and(|db| {
            crate::chat_item_quotes::asked_by_this_chat(
                self.state,
                &db,
                self.project_id,
                self.session_id,
                tags,
            )
        })
    }

    fn computer(&self, case: &str, work: &str, wanted: &str) -> Option<Option<Named>> {
        let db = open_gxserver_database(&self.state.paths).ok()?;
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let mut params = Map::new();
        params.insert("rule".into(), json!(case));
        params.insert("work".into(), json!(work));
        params.insert("computer".into(), json!(wanted));
        let (computer, here) = crate::coordinators::control::start_thread_computer(
            self.state,
            &repository,
            &(self.project_id.to_string(), self.session_id.to_string()),
            &params,
        )
        .ok()??;
        Some((!here).then_some(Named {
            id: computer["id"].as_str()?.to_string(),
            name: computer["name"].as_str()?.to_string(),
        }))
    }

    fn project(&self, id: &str) -> Option<Option<Named>> {
        if id == self.project_id {
            return Some(None);
        }
        let db = open_gxserver_database(&self.state.paths).ok()?;
        let project = DomainRepository::new(&db, self.state.metadata.server_id.as_str())
            .get_project(id)
            .ok()??;
        Some(Some(Named {
            id: id.to_string(),
            name: project
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(id)
                .to_string(),
        }))
    }

    fn account(&self, wanted: &str, agent: &str) -> Option<Named> {
        let db = open_gxserver_database(&self.state.paths).ok()?;
        let registry = crate::accounts::store::read(&db).ok()?;
        let snapshot = crate::accounts::runtime::current_snapshot();
        let hide_emails = crate::shared_settings_file::read_shared_settings_arc(&self.state.paths)
            .is_some_and(|settings| settings["hideAccountEmails"] == true);
        let providers = [
            (Provider::Claude, "Claude"),
            (Provider::Codex, "Codex"),
            (Provider::Grok, "Grok Build"),
        ];
        let mut found = providers
            .into_iter()
            .filter(|(provider, _)| match agent {
                "claude" | "codex" | "grok" => agent == provider.id(),
                // The setup's own agent, or one of the user's under its own id: either could be meant.
                _ => true,
            })
            .filter_map(|(provider, label)| {
                let account = account_named(&registry, &snapshot, provider, wanted)?;
                Some(Named {
                    id: account.id.clone(),
                    name: format!(
                        "the {label} account \u{201c}{}\u{201d}",
                        on_card(&account_text(hide_emails, &account.display_name()))
                    ),
                })
            });
        let account = found.next()?;
        found.next().is_none().then_some(account)
    }
}
