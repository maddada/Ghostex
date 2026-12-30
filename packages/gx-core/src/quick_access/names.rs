//! The names the search looks through that the sidebar's store does not hold: closed chats, Live
//! pages, automations, GBots, work items and answered questions, one set per computer. They are kept between opens; gxserver sends
//! a list again only when it changed (`known`).
//!
//! SEE-ALSO: server/src/search_names.rs (writes the rows read here by position).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

use super::session_titles::is_default_session_search_title;
use super::text::parse_timestamp;
use crate::keys::SessionKey;
use crate::sidebar_actions::session_history_id;
use crate::text_search::fold_into;

/// A name with its folded form, so a key press compares it without folding it again.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Name {
    pub(crate) text: String,
    pub(crate) folded: String,
}

impl Name {
    pub(crate) fn new(text: &str) -> Self {
        let mut folded = String::new();
        fold_into(text, &mut folded);
        Self {
            text: text.to_string(),
            folded,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChatName {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: Name,
    pub(crate) closed_at: i64,
    pub(crate) agent_icon: String,
    pub(crate) project: Name,
    pub(crate) outside: bool,
    /// Its folder or transcript is gone.
    pub(crate) cannot_open: bool,
    pub(crate) tag: String,
    /// Found by its messages only: it has no name of its own yet, or a newer chat of the same
    /// project and name stands for it in the list.
    pub(crate) unlisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageName {
    pub(crate) id: String,
    pub(crate) title: Name,
    pub(crate) created_at: i64,
    pub(crate) session_ref: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AutomationName {
    pub(crate) project_id: String,
    pub(crate) automation_id: String,
    pub(crate) name: Name,
    pub(crate) enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BotName {
    pub(crate) bot_id: String,
    pub(crate) name: Name,
    pub(crate) title: Name,
    pub(crate) color: String,
}

/// A coordinator's work item. gxserver names the chat that opens: the last one that worked on it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkName {
    pub(crate) coordinator: (String, String),
    pub(crate) number: i64,
    /// Its number and title: `W12 Fix the login`.
    pub(crate) title: Name,
    pub(crate) status: String,
    pub(crate) at: i64,
    pub(crate) project: Name,
    pub(crate) opens: (String, String),
}

/// A question the user answered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AnsweredName {
    pub(crate) opens: (String, String),
    pub(crate) tag: String,
    pub(crate) question: Name,
    pub(crate) answer: Name,
    pub(crate) at: i64,
    pub(crate) project: String,
}

/// One computer's names.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ComputerNames {
    revisions: BTreeMap<&'static str, String>,
    pub(crate) chats: Vec<ChatName>,
    by_session: HashMap<(String, String), usize>,
    pub(crate) pages: Vec<PageName>,
    pub(crate) automations: Vec<AutomationName>,
    pub(crate) bots: Vec<BotName>,
    pub(crate) work: Vec<WorkName>,
    pub(crate) answered: Vec<AnsweredName>,
    /// Where this computer serves its Live pages (`http://127.0.0.1:<port>/visual/`).
    pub(crate) visual_base: String,
}

const LISTS: [&str; 6] = ["chats", "pages", "automations", "bots", "work", "answered"];

impl ComputerNames {
    /// The revisions held, for the next request.
    pub(crate) fn known(&self) -> Value {
        json!(self.revisions)
    }

    pub(crate) fn chat(&self, project_id: &str, session_id: &str) -> Option<&ChatName> {
        // Two owned keys per lookup: only the fifty message hits and the selected row ask.
        self.by_session
            .get(&(project_id.to_string(), session_id.to_string()))
            .map(|index| &self.chats[*index])
    }

    /// Takes an answer of `/api/readSearchNames`; a list without rows is the one held.
    pub(crate) fn receive(&mut self, answer: &Value) {
        if let Some(base) = answer["visualBase"].as_str() {
            self.visual_base = base.to_string();
        }
        for list in LISTS {
            let Some(rows) = answer[list]["rows"].as_array() else {
                continue;
            };
            self.revisions.insert(
                list,
                answer[list]["revision"].as_str().unwrap_or("").to_string(),
            );
            match list {
                "chats" => self.set_chats(rows),
                "pages" => self.pages = rows.iter().map(page).collect(),
                "automations" => self.automations = rows.iter().map(automation).collect(),
                "work" => self.work = rows.iter().map(work).collect(),
                "answered" => self.answered = rows.iter().map(answered).collect(),
                _ => self.bots = rows.iter().map(bot).collect(),
            }
        }
    }

    fn set_chats(&mut self, rows: &[Value]) {
        let mut seen: HashSet<(String, String)> = HashSet::with_capacity(rows.len());
        self.chats = rows
            .iter()
            .map(|row| {
                let mut chat = chat(row);
                chat.unlisted = is_default_session_search_title(&chat.title.text)
                    || (!chat.outside
                        && !seen.insert((chat.project_id.clone(), chat.title.folded.clone())));
                chat
            })
            .collect();
        self.by_session = self
            .chats
            .iter()
            .enumerate()
            .map(|(index, chat)| ((chat.project_id.clone(), chat.session_id.clone()), index))
            .collect();
    }

    pub(crate) fn chat(&self, key: &SessionKey) -> Option<&ChatName> {
        let id = (key.project_id.clone(), key.session_id.clone());
        self.chats.get(*self.by_session.get(&id)?)
    }

    /// A chat deleted here leaves at once, and is back at once with Undo.
    pub(crate) fn set_unlisted(&mut self, key: &SessionKey, unlisted: bool) {
        let id = (key.project_id.clone(), key.session_id.clone());
        if let Some(index) = self.by_session.get(&id) {
            self.chats[*index].unlisted = unlisted;
        }
        // Asked for again in full: the list held is no longer the one gxserver named.
        self.revisions.remove("chats");
    }
}

/// The machine half of the maps here: `""` for this computer.
pub(crate) fn machine_of(key: &SessionKey) -> String {
    key.machine.remote_id().unwrap_or_default().to_string()
}

/// A chat's key on the computer `machine`.
pub(crate) fn session_key(machine: &str, project_id: &str, session_id: &str) -> SessionKey {
    if machine.is_empty() {
        SessionKey::local(project_id, session_id)
    } else {
        SessionKey::remote(machine, project_id, session_id)
    }
}

/// The chat behind a history id (`session_history_id`).
pub(crate) fn parse_history_id(history_id: &str) -> Option<SessionKey> {
    let (machine, rest) = match history_id.strip_prefix("remote-gxserver:") {
        Some(rest) => rest.split_once(':')?,
        None => ("", history_id.strip_prefix("gxserver:")?),
    };
    let (project_id, session_id) = rest.rsplit_once(':')?;
    Some(session_key(machine, project_id, session_id))
        .filter(|key| session_history_id(key) == history_id)
}

fn text(row: &Value, at: usize) -> &str {
    row[at].as_str().unwrap_or("")
}

fn chat(row: &Value) -> ChatName {
    let outside = row[6].as_i64().unwrap_or(0);
    ChatName {
        project_id: text(row, 0).to_string(),
        session_id: text(row, 1).to_string(),
        title: Name::new(text(row, 2).trim()),
        closed_at: parse_timestamp(row[3].as_str()).unwrap_or(0),
        agent_icon: text(row, 4).to_string(),
        project: Name::new(text(row, 5)),
        outside: outside > 0,
        cannot_open: outside > 1,
        tag: text(row, 7).to_string(),
        unlisted: false,
    }
}

fn page(row: &Value) -> PageName {
    PageName {
        id: text(row, 0).to_string(),
        title: Name::new(text(row, 1).trim()),
        created_at: row[2]
            .as_i64()
            .or_else(|| parse_timestamp(row[2].as_str()))
            .unwrap_or(0),
        session_ref: text(row, 3).to_string(),
    }
}

fn automation(row: &Value) -> AutomationName {
    AutomationName {
        project_id: text(row, 0).to_string(),
        automation_id: text(row, 1).to_string(),
        name: Name::new(text(row, 2).trim()),
        enabled: row[3].as_i64() == Some(1),
    }
}

fn bot(row: &Value) -> BotName {
    BotName {
        bot_id: text(row, 0).to_string(),
        name: Name::new(text(row, 1).trim()),
        title: Name::new(text(row, 2).trim()),
        color: text(row, 4).to_string(),
    }
}

fn pair(row: &Value, at: usize) -> (String, String) {
    (text(row, at).to_string(), text(row, at + 1).to_string())
}

fn work(row: &Value) -> WorkName {
    let number = row[2].as_i64().unwrap_or(0);
    WorkName {
        coordinator: pair(row, 0),
        number,
        title: Name::new(&format!("W{number} {}", text(row, 3))),
        status: text(row, 4).to_string(),
        at: parse_timestamp(row[5].as_str()).unwrap_or(0),
        project: Name::new(text(row, 6)),
        opens: pair(row, 7),
    }
}

fn answered(row: &Value) -> AnsweredName {
    AnsweredName {
        opens: pair(row, 0),
        tag: text(row, 2).to_string(),
        question: Name::new(text(row, 3)),
        answer: Name::new(text(row, 4)),
        at: parse_timestamp(row[5].as_str()).unwrap_or(0),
        project: text(row, 6).to_string(),
    }
}
