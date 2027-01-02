//! Which shared Live pages got answers the user has not seen, as the notice at the sidebar's bottom
//! says it. gxserver keeps them (server/src/visual_pages/answer_notices.rs) and sends them beside
//! the notification feed's rows (`pageAnswers`), so they come from every connected computer the way
//! its rows do.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/page_answers_notice.rs,
//! apps/mobile/app/src/notifications/pageAnswers.ts.

use serde_json::{json, Value};

use crate::MachineId;

/// One shared page with new answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageAnswerNotice {
    pub machine: MachineId,
    pub page_id: String,
    pub title: String,
    /// Its address on its own computer.
    pub url: String,
    /// "Sam", "Sam and Kim" or "Sam and 2 others".
    pub who: String,
    /// When the latest answer came, in milliseconds.
    pub at: i64,
    /// Its × was pressed: only the Inbox still lists it.
    pub closed: bool,
    pub project_id: String,
    pub session_id: String,
}

impl PageAnswerNotice {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        let page_id = text("pageId").filter(|id| {
            id.len() == 32
                && id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })?;
        Some(Self {
            machine: match value["machineId"].as_str() {
                Some(machine_id) => MachineId::Remote(machine_id.to_string()),
                None => MachineId::Local,
            },
            page_id,
            title: text("title").unwrap_or_default(),
            url: text("url").unwrap_or_default(),
            who: text("who").filter(|who| !who.is_empty())?,
            at: value["at"].as_i64()?,
            closed: value["closed"] == true,
            project_id: text("projectId").unwrap_or_default(),
            session_id: text("sessionId").unwrap_or_default(),
        })
    }

    /// "Sam answered: Pick a logo".
    pub fn line(&self) -> String {
        match self.title.is_empty() {
            true => format!("{} answered your page", self.who),
            false => format!("{} answered: {}", self.who, self.title),
        }
    }
}

/// The notices of one computer's feed that can be read, for its state message.
pub(crate) fn of_feed(result: &Value) -> Option<Value> {
    let rows = result["pageAnswers"].as_array()?;
    let known: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            let notice = PageAnswerNotice::read(row)?;
            Some(json!({
                "pageId": notice.page_id,
                "title": notice.title,
                "url": notice.url,
                "who": notice.who,
                "at": notice.at,
                "closed": notice.closed,
                "projectId": notice.project_id,
                "sessionId": notice.session_id,
            }))
        })
        .collect();
    (!known.is_empty()).then_some(Value::Array(known))
}

/// Every notice in a state message, the latest first.
pub fn page_answer_notices(message: &Value) -> Vec<PageAnswerNotice> {
    let rows = message["pageAnswers"].as_array().into_iter().flatten();
    let mut notices: Vec<_> = rows.filter_map(PageAnswerNotice::read).collect();
    notices.sort_by_key(|notice| std::cmp::Reverse(notice.at));
    notices
}
