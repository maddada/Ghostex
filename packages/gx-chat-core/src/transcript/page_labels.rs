//! The questions an answered Live page asked, read from its gxserver once per page, so the page's
//! answers receipt shows the page's own questions and choice labels instead of the keys and values
//! the agent reads (`readVisualPageSource` with `questions: true`,
//! server/src/visual_pages/source.rs `page_questions_json`).
//!
//! CDXC:SessionChat 2026-12-21 WHY:
//! A page's answers message carries only what the agent reads (`change-box: open-new-version-button`), so the receipt showed keys as questions and values as answers. Only gxserver has the page's HTML, so the chat asks it once per answered page; an older gxserver leaves `questions` out and the receipt keeps today's words.

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::ChatState;
use crate::transcript::presentation::ProjectionScope;
use crate::transcript::question_forms::{FormChoice, FormQuestion, QuestionForm};

/// At most this many page reads out at once; the rest are asked as these answer.
const IN_FLIGHT: usize = 6;
/// A page whose read was refused this many times is not asked again by this chat.
const REFUSALS: u8 = 3;

/// Asks gxserver for the questions of each answered page the chat has not asked about yet (not an
/// in-chat questions form, which the transcript already holds).
pub fn ask_missing(state: &mut ChatState) -> Vec<Effect> {
    let panels = &state.extras.panels;
    if panels.page_form_requests.len() >= IN_FLIGHT || state.transcript_view.page_answers.is_empty()
    {
        return Vec::new();
    }
    let in_chat = &state.transcript_view.question_forms;
    let mut wanted: Vec<String> = Vec::new();
    for answers in state.transcript_view.page_answers.iter() {
        let id = answers.page_id.to_ascii_lowercase();
        if id.is_empty()
            || panels.page_forms_asked.contains(&id)
            || wanted.contains(&id)
            || in_chat.iter().any(|form| form.id.eq_ignore_ascii_case(&id))
        {
            continue;
        }
        wanted.push(id);
        if panels.page_form_requests.len() + wanted.len() >= IN_FLIGHT {
            break;
        }
    }
    let mut effects = Vec::new();
    for id in wanted {
        let request_id = state.core.allocate_request_id();
        let panels = &mut state.extras.panels;
        panels.page_forms_asked.insert(id.clone());
        panels.page_form_requests.insert(request_id, id.clone());
        effects.push(Effect::SendRpc {
            request_id,
            method: crate::wire::ChatRpcMethod::ReadVisualPageSource,
            params: Box::new(json!({ "pageId": id, "questions": true })),
        });
    }
    effects
}

/// Takes the answer to [`ask_missing`]: the page's questions, kept by page. A page that is gone or
/// an older gxserver keeps nothing, and the page is not asked again; a refused read is asked again
/// up to [`REFUSALS`] times.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<Effect>> {
    let page_id = state.extras.panels.page_form_requests.remove(&request_id)?;
    state.core.claim_refusal();
    let result = match answer {
        Ok(result) => result,
        Err(_) => {
            // gxserver unreachable or restarting: asked again on a later event, a few times.
            let panels = &mut state.extras.panels;
            let refusals = panels
                .page_form_refusals
                .entry(page_id.clone())
                .or_default();
            *refusals += 1;
            if *refusals < REFUSALS {
                panels.page_forms_asked.remove(&page_id);
            }
            return Some(Vec::new());
        }
    };
    let Some(questions) = result["questions"].as_array() else {
        return Some(Vec::new());
    };
    let form = form_from(&page_id, questions);
    let panels = &mut state.extras.panels;
    panels.page_forms.insert(page_id, std::sync::Arc::new(form));
    panels.page_forms_revision += 1;
    state.core.request_render();
    Some(Vec::new())
}

/// The page's questions as a form the receipt reads (`project_page_answers`). The notes box is not
/// a question: it stays the receipt's "Your note".
fn form_from(page_id: &str, questions: &[Value]) -> QuestionForm {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    QuestionForm {
        id: page_id.to_string(),
        questions: questions
            .iter()
            .filter(|question| {
                !text(question, "key").starts_with(ghostex_gx_visual::questions::NOTES_KEY)
            })
            .map(|question| FormQuestion {
                key: text(question, "key"),
                tag: text(question, "tag"),
                title: text(question, "title"),
                multiple: question["multiple"].as_bool().unwrap_or(false),
                text: question["text"].as_bool().unwrap_or(false),
                choices: question["choices"]
                    .as_array()
                    .map(|choices| {
                        choices
                            .iter()
                            .map(|choice| FormChoice {
                                label: text(choice, "label"),
                                value: text(choice, "value"),
                                ..Default::default()
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

/// What one page's receipt in a projected row was drawn from: whether the page's questions were
/// known, and whether it had a page to open. The row is projected again once either changes.
#[derive(Clone, Debug, PartialEq)]
pub struct PageFact {
    id: String,
    labeled: bool,
    linked: bool,
}

impl PageFact {
    /// Still what the scope would draw: no questions arrived since, and a missing link is still
    /// missing.
    pub fn holds(&self, scope: &ProjectionScope<'_>) -> bool {
        self.labeled == page_form(scope, &self.id).is_some()
            && (self.linked || index_link(scope, &self.id).is_none())
    }
}

/// The facts of every page receipt in a projected row (`pageAnswers`, `extraPageAnswers`).
pub fn facts_of(scope: &ProjectionScope<'_>, model: &Value) -> Vec<PageFact> {
    let first = model.get("pageAnswers").filter(|card| card.is_object());
    let extra = model
        .get("extraPageAnswers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    first
        .into_iter()
        .chain(extra)
        .filter_map(|card| {
            let id = card["pageId"].as_str()?.to_ascii_lowercase();
            Some(PageFact {
                labeled: page_form(scope, &id).is_some(),
                linked: card["page"].is_object(),
                id,
            })
        })
        .collect()
}

/// The page's questions as gxserver said, by id in any case.
pub fn page_form<'s>(scope: &ProjectionScope<'s>, id: &str) -> Option<&'s QuestionForm> {
    let forms = scope.page_forms?;
    let form = forms
        .get(id)
        .or_else(|| forms.get(&id.to_ascii_lowercase()))?;
    Some(form.as_ref())
}

/// The page's address from the chat's Resources index, for a page whose block is not in this
/// transcript (a worker published it straight to its coordinator's Inbox).
pub fn index_link(scope: &ProjectionScope<'_>, id: &str) -> Option<Value> {
    let entry = scope.resource_index?.page_by_id_ignore_ascii_case(id)?;
    let url = entry.url.as_deref().filter(|url| !url.is_empty())?;
    Some(json!({"url": url, "title": entry.title}))
}
