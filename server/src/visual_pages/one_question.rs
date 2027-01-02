//! Only a bare question goes out as the buttons card made by `ghostex needs-you add`.
//!
//! CDXC:LivePages 2027-01-01 DECISION:
//! User: "if i see just 1 question in the live page then please let's not show the live page and send this one buttons like we do now". Done here, where a page is published, so every agent gets it without knowing.
//!
//! CDXC:LivePages 2027-01-02 DECISION:
//! User (Q4305), narrowing the January 1 decision for everyone: "Pictures, explained choices or more text keep it a page. A bare question stays buttons."
//! Keep the question with its context. Never shorten the text or put part of it behind a link to fit a card.

use std::{ops::Range, path::Path, sync::Arc};

use serde_json::{json, Value};

use super::{
    markup::{elements, rendered_markup, tokens, Token},
    prepare::{decode_entities, parse_start_tag},
    questions::{attribute, parse_questions},
    store::{edit_record, page_source_path, read_record_shared},
};
use crate::{
    coordinators::{answers_refusal, SessionKey},
    security::Principal,
    server::AppState,
    session_needs_you::NewItem,
};

/// How a replacement record identifies the card to withdraw: `{projectId, sessionId, tag}`.
pub(super) const CARD_KEY: &str = "questionCard";
/// A short line under the title, with the same limit as the title.
const LEDE_CHARS: usize = super::store::VISUAL_PAGE_TITLE_MAX_CHARS;
/// A choice must still mean the same thing when reduced to a line of text.
const INLINE: &[&str] = &["b", "strong", "em", "i", "span", "code"];

/// What `ghostex show` is told of a question that went out as a card.
pub(super) struct Published {
    pub(super) id: String,
    pub(super) tag: String,
    pub(super) answers: Vec<String>,
    pub(super) coordinator: bool,
}

/// The page's question as a card; `Err` is why it stays a page, empty for one that doesn't ask
/// exactly one question.
fn card_of(page_title: &str, html: &str) -> Result<NewItem, &'static str> {
    let questions = parse_questions(html);
    let [question] = questions.as_slice() else {
        return Err("");
    };
    check_markup(html)?;
    let markup = rendered_markup(html);
    if question.text {
        return Err("it is answered in words or with menus, not with a choice");
    }
    if question.multiple {
        return Err("it takes several picks");
    }
    let answers = labels(question);
    if answers.len() < 2 || answers_refusal(&answers).is_some() {
        return Err("buttons hold two to four choices of at most 40 characters");
    }
    if (answers.iter().enumerate()).any(|(at, label)| {
        label.is_empty()
            || label.ends_with('*')
            || answers[..at]
                .iter()
                .any(|other| other.eq_ignore_ascii_case(label))
    }) {
        return Err("two of its choices have the same words, or one has none");
    }
    let Some(body) = elements(&markup, "gx-question").into_iter().next() else {
        return Err("");
    };
    for choice in elements(body.inner, "gx-choice") {
        if !only_inline(choice.inner) {
            return Err("a choice has an explanation");
        }
    }
    let headings = elements(&markup, "h1");
    if headings.len() > 1
        || headings.first().is_some_and(|heading| {
            !only_inline(heading.inner) || words(heading.inner) != page_title.trim()
        })
    {
        return Err("its heading says more than the page title");
    }
    let about = without(body.inner, &["gx-choice"]);
    let rest = without(&markup, &["gx-question", "h1"]);
    let lede = elements(&rest, "p").into_iter().find(|p| {
        attribute(p.head, "class")
            .is_some_and(|class| class.split_whitespace().any(|name| name == "gx-lede"))
    });
    let detail = lede.as_ref().map(|p| words(p.inner)).unwrap_or_default();
    if !words(&about).is_empty()
        || words(&rest) != detail
        || lede.is_some_and(|p| !only_inline(p.inner))
        || detail.contains('\n')
        || detail.chars().count() > LEDE_CHARS
    {
        return Err("there is more to read than the question and a short introduction");
    }
    let title = card_title(page_title, &question.title);
    let page = page_title.trim();
    let detail = if title.to_lowercase().contains(&page.to_lowercase()) || detail == page {
        detail
    } else if detail.is_empty() {
        page.to_string()
    } else {
        format!("{page}\n\n{detail}")
    };
    Ok(NewItem {
        title,
        detail,
        recommended: question
            .choices
            .iter()
            .position(|choice| choice.recommended)
            .map(|at| answers[at].clone())
            .unwrap_or_default(),
        answers,
        ..NewItem::default()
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

/// Check the original tags before rendered_markup hides styles, scripts and frames.
/// The parts builder includes its question stylesheet even on a bare question.
fn check_markup(html: &str) -> Result<(), &'static str> {
    let builtin = super::builtin::published_block(html).unwrap_or_default();
    if html[builtin.end..].contains("ghostex.submit(") {
        return Err("the page sends answers of its own");
    }
    for token in tokens(html) {
        let Token::Start(tag) = token else { continue };
        if builtin.contains(&tag.start) {
            continue;
        }
        let Some(start) = parse_start_tag(html, tag.start) else {
            return Err("some of its content needs the page");
        };
        if start.attribute("style").is_some() || tag.head.contains("gx-canvas") {
            return Err("it has a picture, drawing or video");
        }
        if start
            .attribute("class")
            .is_some_and(|class| class.trim() != "gx-lede")
            || start
                .attributes
                .iter()
                .any(|(name, _)| name.starts_with("on"))
        {
            return Err("it has custom content that buttons cannot show");
        }
        if ["data-pick", "data-choice", "data-question"]
            .iter()
            .any(|name| start.attribute(name).is_some())
        {
            return Err("its choices are shown and picked on the page itself");
        }
        match tag.name.as_str() {
            "html" | "head" | "meta" | "title" | "body" | "header" | "h1" | "p" | "br" | "div"
            | "gx-questions" | "gx-question" | "gx-choice" | "small" => {}
            name if INLINE.contains(&name) => {}
            "script" if start.attribute("type") == Some("application/json") => {}
            "style"
                if html[tag.end..]
                    .trim_start()
                    .strip_prefix(include_str!("parts/look/question.css").trim())
                    .is_some_and(|tail| tail.trim_start().starts_with("</style>")) => {}
            "img" | "picture" | "video" | "svg" | "canvas" | "iframe" | "gx-gallery"
            | "gx-compare" => {
                return Err("it has a picture, drawing or video");
            }
            "style" => return Err("it uses custom styles that buttons cannot show"),
            "script" => return Err("it runs its own script"),
            "a" => return Err("it includes a link"),
            _ => return Err("some of its content needs the page"),
        }
    }
    Ok(())
}

fn only_inline(markup: &str) -> bool {
    !tokens(markup)
        .any(|token| matches!(token, Token::Start(tag) if !INLINE.contains(&tag.name.as_str())))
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
#[allow(clippy::too_many_arguments)]
pub(super) fn publish(
    state: &Arc<AppState>,
    caller: &Principal,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&Path>,
    replaces: &[String],
    legacy: bool,
) -> Result<Published, String> {
    let new = card_of(title, html)?
        .checked()
        .map_err(|error| error.message)?;
    let answers = new.answers.clone();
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

    let owner_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &owner.0,
        &owner.1,
    );
    // An older CLI requires a working page address even for buttons. New callers only
    // need the source and tag record so republishing the file withdraws the previous card.
    let kept = legacy.then(|| without_question(html));
    let id = super::store::write_publication(
        root,
        title,
        kept.as_deref(),
        Some(&owner_ref),
        source,
        &[(CARD_KEY, json!({ "projectId": key.0, "sessionId": key.1 }))],
    )
    .map_err(|_| String::new())?;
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
        super::retire::retire_for_caller(state, caller, &earlier, None, false);
    }
    if let Some(source) = source {
        super::retire::retire_earlier_from_same_file(state, &id, &source.to_string_lossy());
    }
    Ok(Published {
        id,
        tag,
        answers,
        coordinator,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_pages::{parts, prepare, store};

    const ASK: &str = r#"<gx-question tag="auto" title="Which color should we use?"><gx-choice recommended>Blue</gx-choice><gx-choice>Green</gx-choice></gx-question>"#;

    fn page(body: &str) -> String {
        format!("<gx-questions>{body}</gx-questions>")
    }

    #[test]
    fn bare_question_keeps_choices_recommendation_and_short_summary() {
        let bare = card_of("Colors", &page(ASK)).unwrap();
        assert_eq!(bare.detail, "Colors");
        assert_eq!(bare.answers, ["Blue", "Green"]);
        assert_eq!(bare.recommended, "Blue");
        let dir = tempfile::tempdir().unwrap();
        let spec = json!({
            "title": "Colors", "summary": "For the new toolbar.",
            "parts": [{"question": {"ask": "Which color should we use?", "choices": ["Blue", "Green"]}}]
        });
        let source = parts::page::build(&spec, dir.path()).unwrap();
        let prepared = prepare::prepare_page(&source, dir.path()).unwrap();
        let card = card_of("Colors", &prepared.html).unwrap();
        assert_eq!(card.detail, "Colors\n\nFor the new toolbar.");
        assert!(card.checked().is_ok());
    }

    #[test]
    fn pictures_and_drawings_anywhere_keep_the_page() {
        for media in [
            "<img src='drawing.png'>",
            "<svg></svg>",
            "<canvas></canvas>",
            "<video></video>",
            "<iframe></iframe>",
            "<div class='gx-canvas'></div>",
        ] {
            for body in [
                format!("{media}{ASK}"),
                ASK.replace("Blue", &format!("Blue{media}")),
            ] {
                assert_eq!(
                    card_of("Colors", &page(&body)).err(),
                    Some("it has a picture, drawing or video")
                );
            }
        }
        assert!(card_of(
            "Colors",
            &page(&format!(
                "<script type='application/json'>\"'<img>'\"</script><!-- <svg> -->{ASK}"
            ))
        )
        .is_ok());
    }

    #[test]
    fn a_swatch_a_link_or_an_extra_line_in_a_choice_needs_the_page() {
        for choice in [
            r#"<span class="dot" style="background:#e11d48"></span>Red"#,
            "<span STYLE = 'background:blue'></span>Blue",
            "<a href='https://example.org'>Blue</a>",
            "Blue<p>Free</p>",
            "Blue<div>Free</div>",
        ] {
            assert!(
                card_of("Colors", &page(&ASK.replace("Blue", choice))).is_err(),
                "{choice}"
            );
        }
    }

    #[test]
    fn custom_styles_and_unknown_content_are_never_discarded() {
        for content in [
            "<style>.mock{background:red}</style><div class='mock'></div>",
            "<style>div{background:red}</style><div></div>",
            "<audio></audio>",
            "<object></object>",
            "<embed>",
            "<color-sample></color-sample>",
        ] {
            assert!(
                card_of("Colors", &page(&format!("{content}{ASK}"))).is_err(),
                "{content}"
            );
            assert!(card_of(
                "Colors",
                &page(&ASK.replace(
                    "<gx-choice recommended>",
                    &format!("{content}<gx-choice recommended>")
                ))
            )
            .is_err());
        }
    }

    #[test]
    fn the_title_stays_with_the_question_and_a_different_heading_keeps_the_page() {
        let title = "Sidebar: where the pin button goes";
        let ask = ASK.replace("Which color should we use?", "Which side should we use?");
        let card = card_of(title, &page(&format!("<h1>{title}</h1>{ask}"))).unwrap();
        assert_eq!(card.detail, title);
        assert!(card_of(title, &page(&format!("<h1>Toolbar</h1>{ask}"))).is_err());
        let card = card_of("Which side should we use?", &page(&ask)).unwrap();
        assert!(card.detail.is_empty());
    }

    #[test]
    fn even_a_short_choice_explanation_keeps_the_page() {
        for why in ["Free".to_string(), "x".repeat(200), "x".repeat(201)] {
            let ask = ASK.replace("Blue", &format!("Blue<small>{why}</small>"));
            assert_eq!(
                card_of("Colors", &page(&ask)).err(),
                Some("a choice has an explanation")
            );
        }
    }

    #[test]
    fn extra_text_inside_or_outside_the_question_keeps_the_page() {
        for body in [
            format!("<p>Context</p>{ASK}"),
            format!("<header><h1>Colors</h1><p>Context</p></header>{ASK}"),
            format!("<p class='gx-lede'>{}</p>{ASK}", "x".repeat(LEDE_CHARS + 1)),
            format!("<p class='gx-lede'>One<br>Two</p>{ASK}"),
            ASK.replace(
                "<gx-choice recommended>",
                "<p>Context</p><gx-choice recommended>",
            ),
        ] {
            assert_eq!(
                card_of("Colors", &page(&body)).err(),
                Some("there is more to read than the question and a short introduction")
            );
        }
    }

    #[test]
    fn multiple_questions_or_picks_stay_on_the_page() {
        assert!(card_of("Colors", &page(&ASK.repeat(2))).is_err());
        assert!(card_of("Colors", &page(&ASK.replace("tag=", "multiple tag="))).is_err());
    }

    #[test]
    fn only_a_card_that_asks_nothing_may_show_a_page() {
        let link = "From real use.\n\n[Open Live page](http://127.0.0.1:58900/visual/0123456789abcdef0123456789abcdef)";
        let card = || NewItem {
            title: "Agent 37 is cheaper than Instabox".into(),
            detail: link.into(),
            ..NewItem::default()
        };
        assert!(card().checked().is_ok());
        let answers = vec!["Keep it".into(), "Drop it".into()];
        assert!(NewItem { answers, ..card() }.checked().is_err());
        assert!(NewItem {
            free_text: true,
            ..card()
        }
        .checked()
        .is_err());
    }

    #[test]
    fn a_separate_card_cannot_send_the_reader_to_a_page_for_pictures() {
        let url = "http://127.0.0.1:58900/visual/0123456789abcdef0123456789abcdef";
        let ask = || NewItem {
            title: "Which color should we use?".into(),
            answers: vec!["Red".into(), "Blue".into()],
            ..NewItem::default()
        };
        for detail in [
            format!("[See the pictures]({url})"),
            format!("See the buttons here:\n```\n{url}\n```"),
            "Look at the pictures in a Live page first.".to_string(),
            "See Live page for screenshots.".to_string(),
            "Before choosing: please look at a Live page for screenshots.".to_string(),
            "Which color? See screenshots from a Live page first.".to_string(),
            "Screenshots are in a Live page.".to_string(),
            "Pictures: /visual/0123456789abcdef.".to_string(),
            format!("{url}/asset/image.png"),
            format!("{url}?focus=colors"),
        ] {
            let refusal = crate::coordinators::ask_refusal(&ask().title, &detail, &[]).unwrap();
            assert!(refusal.contains("one Live page"));
            let item = NewItem { detail, ..ask() };
            assert!(item
                .checked()
                .err()
                .unwrap()
                .message
                .contains("one Live page"));
        }
        for item in [
            NewItem {
                answer_details: vec![format!("Red=[Preview]({url})")],
                ..ask()
            },
            NewItem {
                command: format!("open {url}"),
                ..ask()
            },
            NewItem {
                answers: vec!["See the Live page".into(), "Blue".into()],
                ..ask()
            },
        ] {
            assert!(item
                .checked()
                .err()
                .unwrap()
                .message
                .contains("one Live page"));
        }
        for example in [
            "Should we allow pictures in a Live page?",
            "Should we let users look at a Live page offline?",
            "Can users see screenshots from a Live page offline?",
            "Can users see Live page previews offline?",
        ] {
            let item = NewItem {
                title: example.into(),
                answers: vec!["Yes".into(), "No".into()],
                ..NewItem::default()
            };
            assert!(item.checked().is_ok(), "{example}");
            let detail = "Offline viewing would save a local copy for later. Choose Yes to keep a copy on this device or No to load it only while connected.";
            assert!(
                crate::coordinators::ask_refusal(example, detail, &[]).is_none(),
                "{example}"
            );
        }
        let standalone = NewItem {
            detail: "The toolbar is at https://example.org/toolbar.".into(),
            command: "compare /tmp/visual/0123456789abcdef.png".into(),
            answer_details: vec!["Red=Easier to spot.".into()],
            ..ask()
        };
        assert!(standalone.checked().is_ok());
    }

    #[test]
    fn a_card_has_a_replacement_record_but_no_page_and_old_pages_still_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("colors.html");
        let record = json!({"questionCard": {"tag":"Q1"}});
        let id = store::write_publication(
            root,
            "Colors",
            None,
            None,
            Some(&source),
            &[(CARD_KEY, record[CARD_KEY].clone())],
        )
        .unwrap();
        assert!(!store::visual_pages_dir(root)
            .join(format!("{id}.html"))
            .exists());
        store::each_page_record(root, |_, _| panic!("card appeared in the Library"));
        let original = page(&format!("<img src='old.png'>{ASK}"));
        let kept = as_kept(&record, original.clone());
        assert!(kept.contains("old.png"));
        assert!(parse_questions(&kept).is_empty());
        assert_eq!(as_kept(&json!({}), original.clone()), original);
        assert_eq!(
            store::earlier_pages_from(root, &source.to_string_lossy(), ""),
            [id]
        );
    }
}
