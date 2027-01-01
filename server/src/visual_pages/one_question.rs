//! A page that asks exactly one question the buttons card can hold is not put in front of the user:
//! `ghostex show` files the question as the card `ghostex needs-you add` makes, and the page is kept
//! without its question, one press away from that card when it says or shows more than the card does.
//!
//! CDXC:LivePages 2027-01-01 DECISION:
//! User: "if i see just 1 question in the live page then please let's not show the live page and send this one buttons like we do now". Done here, where a page is published, so every agent gets it without knowing.
//! - The page keeps no question ([`without_question`]), so nothing on it can go stale and the card is the only place that asks. This is why it doesn't go against the 2026-12-15 DECISION in coordinators/ask_guard.rs (`live_page_pointer_refusal`): an agent's own card that points at a page is still refused.
//! - It stays a page when buttons can't hold the question faithfully ([`card_of`]), or when the card would land in another chat than the page or lose what the reader already picked ([`publish`]). `ghostex show` tells the agent which.
//!
//! SEE-ALSO: ghostex_cli/show.rs (`oneQuestionCard`), packages/gx-chat-core/src/extras/work_cards/waiting.rs (`live_page_link`, the card's button).

use std::{ops::Range, path::Path, sync::Arc};

use serde_json::{json, Value};

use super::{
    markup::{elements, rendered_markup, tokens, Token},
    prepare::decode_entities,
    questions::{attribute, parse_questions},
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{clip_chars, edit_record, page_source_path, read_record_shared},
};
use crate::{
    coordinators::{answers_refusal, SessionKey},
    security::Principal,
    server::AppState,
    session_needs_you::NewItem,
};

/// Where a page kept for a card names that card: `{projectId, sessionId, tag}`.
const CARD_KEY: &str = "questionCard";
/// The most an answer's "i" holds (session_needs_you/answer_details.rs).
const ANSWER_DETAIL_CHARS: usize = 200;
/// What only a picture, a drawing or a film can say.
const SEEN: &[&str] = &[
    "img",
    "picture",
    "video",
    "svg",
    "canvas",
    "iframe",
    "gx-gallery",
    "gx-compare",
];
/// Tags whose words read the same as plain text.
const PLAIN: &[&str] = &[
    "p", "br", "b", "strong", "em", "i", "span", "code", "small", "div",
];

/// The one question of a page as a buttons card.
struct Card {
    title: String,
    /// The card's text, the fullest first: the first one its checks let through is used.
    details: Vec<String>,
    answers: Vec<String>,
    recommended: String,
    answer_details: Vec<String>,
    /// The page shows pictures or drawings.
    pictures: bool,
    /// The page says something the card does not.
    more: bool,
}

/// What `ghostex show` is told of a question that went out as a card.
pub(super) struct Published {
    pub(super) id: String,
    pub(super) tag: String,
    pub(super) answers: Vec<String>,
    pub(super) coordinator: bool,
    pub(super) linked: bool,
}

/// The page's question as a card; `Err` is why it stays a page, empty for one that doesn't ask
/// exactly one question.
fn card_of(page_title: &str, html: &str) -> Result<Card, &'static str> {
    let markup = rendered_markup(html);
    let questions = parse_questions(html);
    let [question] = questions.as_slice() else {
        return Err("");
    };
    // Ghostex's own script, which every prepared page starts with, sends answers too.
    let own = super::builtin::published_block(html).map_or(html, |block| &html[block.end..]);
    if own.contains("ghostex.submit(") {
        return Err("the page sends answers of its own");
    }
    if question.text {
        return Err("it is answered in words or with menus, not with a choice");
    }
    if question.multiple {
        return Err("it takes several picks");
    }
    if question.choices.len() < 2 || answers_refusal(&labels(question)).is_some() {
        return Err("buttons hold two to four choices of at most 40 characters");
    }
    let answers = labels(question);
    if (answers.iter().enumerate()).any(|(at, label)| {
        label.is_empty()
            || label.ends_with('*')
            || answers[..at]
                .iter()
                .any(|other| other.eq_ignore_ascii_case(label))
    }) {
        return Err("two of its choices have the same words, or one has none");
    }
    let picked_on_page = tokens(&markup).any(|token| match token {
        Token::Start(tag) => {
            matches!(tag.name.as_str(), "gx-pick" | "gx-example")
                || ["data-pick", "data-choice", "data-question"]
                    .iter()
                    .any(|name| tag.head.contains(name))
        }
        _ => false,
    });
    if picked_on_page {
        return Err("its choices are shown and picked on the page itself");
    }
    let Some(body) = elements(&markup, "gx-question").into_iter().next() else {
        return Err("");
    };
    let mut answer_details = Vec::new();
    let mut more = false;
    for (choice, label) in elements(body.inner, "gx-choice").iter().zip(&answers) {
        if holds(choice.inner, SEEN) {
            return Err("its choices are pictures");
        }
        let small: Vec<String> = elements(choice.inner, "small")
            .iter()
            .map(|small| words(small.inner).replace('\n', " "))
            .collect();
        let small = small.join(" ");
        if small.is_empty() {
            continue;
        }
        if small.chars().count() > ANSWER_DETAIL_CHARS {
            more = true;
            let clipped = clip_chars(&small, ANSWER_DETAIL_CHARS - 1);
            answer_details.push(format!("{label}={clipped}\u{2026}"));
        } else {
            answer_details.push(format!("{label}={small}"));
        }
    }
    let lede = elements(&markup, "p")
        .iter()
        .find(|p| attribute(p.head, "class").is_some_and(|class| class.contains("gx-lede")))
        .map(|p| words(p.inner))
        .unwrap_or_default();
    let about = without(body.inner, &["gx-choice"]);
    let rest = without(&markup, &["gx-question", "header", "h1", "title"]);
    let pictures = holds(&markup, SEEN);
    more |= pictures || !words(&rest).is_empty() || !only_plain(&about);
    let about = words(&about);
    let both = [lede.as_str(), about.as_str()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(Card {
        title: card_title(page_title, &question.title),
        details: vec![both, about, lede, String::new()],
        recommended: question
            .choices
            .iter()
            .find(|choice| choice.recommended)
            .map(|choice| choice.label.clone())
            .unwrap_or_default(),
        answers,
        answer_details,
        pictures,
        more,
    })
}

fn labels(question: &super::questions::PageQuestion) -> Vec<String> {
    question
        .choices
        .iter()
        .map(|choice| decode_entities(&choice.label).trim().to_string())
        .collect()
}

/// A card is read with nothing else on screen, so a question that leans on its page ("Merge it?")
/// starts with the page's title.
fn card_title(page: &str, question: &str) -> String {
    let (page, question) = (page.trim(), decode_entities(question).trim().to_string());
    let leans = question.split_whitespace().count() < 4
        || question.split(|c: char| !c.is_alphanumeric()).any(|word| {
            ["it", "this", "that", "these", "those", "them"]
                .iter()
                .any(|lean| word.eq_ignore_ascii_case(lean))
        });
    if !leans || page.is_empty() || question.to_lowercase().contains(&page.to_lowercase()) {
        return question;
    }
    if page.ends_with(['?', '.', '!']) {
        format!("{page} {question}")
    } else if page.contains(": ") {
        format!("{page}. {question}")
    } else {
        format!("{page}: {question}")
    }
}

fn holds(markup: &str, names: &[&str]) -> bool {
    tokens(markup).any(
        |token| matches!(token, Token::Start(tag) if names.contains(&tag.name.as_str()) || tag.head.contains("gx-canvas")),
    )
}

fn only_plain(markup: &str) -> bool {
    !tokens(markup)
        .any(|token| matches!(token, Token::Start(tag) if !PLAIN.contains(&tag.name.as_str())))
}

/// `markup` without its elements of these names.
fn without(markup: &str, names: &[&str]) -> String {
    let mut out = String::new();
    let mut from = 0;
    let mut inside: Option<(String, usize)> = None;
    for token in tokens(markup) {
        match (token, &mut inside) {
            (Token::Start(tag), None) if names.contains(&tag.name.as_str()) => {
                out.push_str(&markup[from..tag.start]);
                from = markup.len();
                inside = Some((tag.name, 1));
            }
            (Token::Start(tag), Some((name, depth))) if tag.name == *name => *depth += 1,
            (Token::End(tag), Some((name, depth))) if tag.name == *name => {
                *depth -= 1;
                if *depth == 0 {
                    from = tag.end;
                    inside = None;
                }
            }
            _ => {}
        }
    }
    out.push_str(&markup[from..]);
    out
}

/// The words of `markup`, a line for each block.
fn words(markup: &str) -> String {
    let mut text = String::new();
    let mut from = 0;
    for token in tokens(markup) {
        let (range, name): (Range<usize>, &str) = match &token {
            Token::Start(tag) | Token::End(tag) => (tag.start..tag.end, tag.name.as_str()),
            Token::Comment(range) => (range.clone(), ""),
            Token::RawText => continue,
        };
        text.push_str(&markup[from..range.start].replace(['\n', '\r'], " "));
        from = range.end;
        match name {
            "" | "b" | "strong" | "em" | "i" | "span" | "code" | "small" | "a" => {}
            "li" if matches!(token, Token::Start(_)) => text.push_str("\n- "),
            _ => text.push('\n'),
        }
    }
    text.push_str(&markup[from..].replace(['\n', '\r'], " "));
    decode_entities(&text)
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty() && line != "-")
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The page with its question as words to read: what it asks, what stands with it and its choices,
/// with nothing to press.
fn without_question(html: &str) -> String {
    let html = super::parts::page::as_drawn(html);
    let mut out = String::with_capacity(html.len());
    let mut from = 0;
    for token in tokens(&html) {
        let (tag, starts) = match &token {
            Token::Start(tag) => (tag, true),
            Token::End(tag) => (tag, false),
            _ => continue,
        };
        let instead = match (tag.name.as_str(), starts) {
            ("gx-questions", true) => format!("<gx-page{}>", tag.head),
            ("gx-questions", false) => "</gx-page>".to_string(),
            ("gx-question", true) => format!(
                "<section class=\"gx-card\"><h3>{}</h3>",
                attribute(tag.head, "title")
                    .unwrap_or_default()
                    .replace('<', "&lt;")
            ),
            ("gx-question", false) => {
                "<p class=\"gx-muted\">You answer this on its card.</p></section>".to_string()
            }
            ("gx-choice", true) => "<p>\u{2022} ".to_string(),
            ("gx-choice", false) => "</p>".to_string(),
            // A choice's explanation starts right after its words.
            ("small", true) => format!(" <small{}>", tag.head),
            _ => continue,
        };
        out.push_str(&html[from..tag.start]);
        out.push_str(&instead);
        from = tag.end;
    }
    out.push_str(&html[from..]);
    out
}

/// `html` as page `record` shows it when its file is read again (source.rs).
pub(super) fn as_kept(record: &Value, html: String) -> String {
    if record.get(CARD_KEY).is_some() {
        without_question(&html)
    } else {
        html
    }
}

/// Puts the page's one question in front of the user as a buttons card. `Err` is why it is to be
/// published as a page, empty when there is nothing to say about it.
pub(super) fn publish(
    state: &Arc<AppState>,
    caller: &Principal,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&Path>,
    replaces: &[String],
) -> Result<Published, String> {
    let card = card_of(title, html)?;
    let quiet = |_| String::new();
    let Some((Some(project_id), Some(session_id))) =
        session_ref.map(crate::agent_hooks::probing::parse_global_session_ref)
    else {
        return Err(String::new());
    };
    let key: SessionKey = (project_id, session_id);
    crate::session_needs_you::require_writer(caller, &key.0, &key.1).map_err(|_| String::new())?;
    if crate::autopilot::is_supervisor_project_id(&key.0) {
        return Err(String::new());
    }
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|_| String::new())?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let thread = crate::session_needs_you::coordinator_of(&db, &key);
    // A lead's worker's page goes to its lead's chat and an automation's to the one it reports to,
    // and their answers come back to them; a card of theirs does not do both.
    if thread.is_none()
        && (crate::agents::lead_links::read_lead_link(&db, &key.0, &key.1)
            .ok()
            .flatten()
            .is_some()
            || repository
                .get_session(&key.0, &key.1)
                .ok()
                .flatten()
                .and_then(|session| crate::automations::automation_reports_to_of(&session))
                .is_some())
    {
        return Err("its question belongs in the chat you report to".to_string());
    }
    let owner = thread
        .as_ref()
        .map_or_else(|| key.clone(), |thread| thread.coordinator_key());
    let root = &state.paths.root_dir;
    let earlier = earlier_pages(&db, root, &owner, source, replaces);
    if (earlier.iter()).any(|id| super::draft_carry::has_unsent_edits(root, id)) {
        return Err(
            "the user already picked or wrote something on the page it replaces".to_string(),
        );
    }

    let checked = |detail: &String| {
        NewItem {
            title: card.title.clone(),
            detail: detail.clone(),
            answers: card.answers.clone(),
            recommended: card.recommended.clone(),
            answer_details: card.answer_details.clone(),
            ..NewItem::default()
        }
        .checked()
    };
    let mut refusal = None;
    let mut found = None;
    for (at, detail) in card.details.iter().enumerate() {
        match checked(detail) {
            Ok(new) => {
                found = Some((new, *detail != card.details[0]));
                break;
            }
            Err(error) if at == 0 => refusal = Some(error.message),
            Err(_) => {}
        }
    }
    let Some((mut new, shortened)) = found else {
        return Err(refusal.unwrap_or_default());
    };

    let owner_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &owner.0,
        &owner.1,
    );
    let kept = super::section_numbers::number_sections(&without_question(html), None);
    let id = super::store::write_page_marked(
        root,
        title,
        &kept,
        Some(&owner_ref),
        source,
        &[(CARD_KEY, json!({ "projectId": key.0, "sessionId": key.1 }))],
    )
    .map_err(|error| quiet(error.to_string()))?;
    super::videos::prepare_copies(&kept);
    if thread.is_some() {
        let from = json!({
            "projectId": key.0,
            "sessionId": key.1,
            "globalRef": session_ref,
            "title": repository
                .get_session(&key.0, &key.1)
                .ok()
                .flatten()
                .and_then(|session| session["title"].as_str().map(str::to_string)),
        });
        let _ = super::store::note_thread_origin(root, &id, from, None);
    }
    let linked = card.more || shortened;
    if linked {
        let label = if card.pictures {
            "See the pictures"
        } else {
            "See the page"
        };
        let url = format!(
            "http://127.0.0.1:{}{VISUAL_PAGE_ROUTE_PREFIX}{id}",
            state.metadata.port
        );
        new.detail = format!("{}\n\n[{label}]({url})", new.detail)
            .trim()
            .to_string();
    }
    let coordinator = thread.is_some();
    let added = crate::session_needs_you::add_checked(state, &db, &repository, &key, thread, new);
    let tag = match added {
        Ok(added) => added["tag"].as_str().unwrap_or_default().to_string(),
        Err(error) => {
            super::store::discard_page(root, &id);
            return Err(error.message);
        }
    };
    edit_record(root, &id, |record| {
        record[CARD_KEY]["tag"] = json!(tag);
        true
    });
    let titles: Vec<String> = earlier
        .iter()
        .filter_map(|old| super::questions::page_title(root, old))
        .collect();
    crate::coordinators::note_page_shown_with_replaced(&db, &key, title, source, &id, &titles);
    if !earlier.is_empty() {
        super::retire::retire_for_caller(state, caller, &earlier, Some((&id, title)), false);
    }
    if let Some(source) = source {
        super::retire::retire_earlier_from_same_file(state, &id, &source.to_string_lossy());
    }
    Ok(Published {
        id,
        tag,
        answers: card.answers,
        coordinator,
        linked,
    })
}

/// The pages this one takes the place of: those named with `--replaces`, and those `owner` shows
/// from the same file.
fn earlier_pages(
    db: &rusqlite::Connection,
    root: &Path,
    owner: &SessionKey,
    source: Option<&Path>,
    replaces: &[String],
) -> Vec<String> {
    let mut earlier: Vec<String> = replaces
        .iter()
        .filter_map(|text| super::retire::page_id_of(text))
        .collect();
    let files: Vec<std::path::PathBuf> = source
        .map(Path::to_path_buf)
        .into_iter()
        .chain(
            replaces
                .iter()
                .filter(|text| super::retire::page_id_of(text).is_none())
                .map(|text| crate::coordinators::normalize_source_path(text)),
        )
        .collect();
    for id in crate::session_chat_open_questions::read_published_page_ids(db, &owner.0, &owner.1) {
        let from = page_source_path(root, &id);
        let same = files
            .iter()
            .any(|file| super::publish::same_source_file(Some(file), from.as_deref()));
        let waits =
            read_record_shared(root, &id).is_some_and(|record| record.get("retiredAt").is_none());
        if same && waits && !earlier.contains(&id) {
            earlier.push(id);
        }
    }
    earlier
}

/// Takes back the card page `record` was kept for, as its agent's `needs-you drop` does: the page is
/// retired, or a newer version of it asks now. One the user answered already stays answered.
pub(super) fn take_back_card(state: &AppState, db: &rusqlite::Connection, record: &Value) {
    let Some(card) = record.get(CARD_KEY).filter(|card| card["tag"].is_string()) else {
        return;
    };
    let mut params = card.as_object().cloned().unwrap_or_default();
    params.insert("op".to_string(), json!("drop"));
    let repository = crate::domain::DomainRepository::new(db, state.metadata.server_id.as_str());
    let _ = crate::session_needs_you::handle_needs_you_request_with_window(
        state,
        &Principal::LocalAgent,
        db,
        &repository,
        &params,
        None,
    );
}
