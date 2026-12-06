//! Safe mechanical repairs `ghostex show` applies to an HTML page before checking and publishing
//! (Q640, "Auto-fix safe slips, block broken pages").
//!
//! Only deterministic, structure-preserving slips are repaired here: anything that affects visual
//! design, overflows, overlaps, or missing options stays for the publish gate to block.

use std::collections::HashSet;

use super::markup::{tokens, Token};

/// Repaired HTML source and one short note per kind of mechanical slip fixed.
pub(crate) struct AutoFixResult {
    pub(crate) html: String,
    pub(crate) repairs: Vec<String>,
}

/// Applies safe mechanical repairs to raw page HTML before `prepare_page` and layout checks.
pub(crate) fn autofix_page(source: &str) -> AutoFixResult {
    let mut html = source.to_string();
    let mut repairs = Vec::new();

    html = fix_missing_questions_wrapper(&html, &mut repairs);
    html = fix_trimmed_question_attributes(&html, &mut repairs);
    html = fix_missing_card_choices(&html, &mut repairs);
    html = fix_viewport_widths(&html, &mut repairs);
    html = fix_media_controls(&html, &mut repairs);

    AutoFixResult { html, repairs }
}

const HIDDEN_CONTAINERS: &[&str] = &["template"];

/// A page with `<gx-question>` elements but no `<gx-questions>` wrapper cannot submit answers:
/// swap `<gx-page>` for `<gx-questions>` when present, otherwise wrap `<body>`'s children.
fn fix_missing_questions_wrapper(html: &str, repairs: &mut Vec<String>) -> String {
    if !super::markup::has_element(html, "gx-question")
        || super::markup::has_element(html, "gx-questions")
    {
        return html.to_string();
    }

    if super::markup::has_element(html, "gx-page") {
        let mut replacements: Vec<(usize, usize, &'static str)> = Vec::new();
        let mut template_depth = 0usize;
        for token in tokens(html) {
            match token {
                Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                    template_depth += 1;
                }
                Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                    template_depth = template_depth.saturating_sub(1);
                }
                Token::Start(tag) if template_depth == 0 && tag.name == "gx-page" => {
                    // Replace `<gx-page` prefix only, preserving attributes and `>`.
                    replacements.push((tag.start, tag.start + "<gx-page".len(), "<gx-questions"));
                }
                Token::End(tag) if template_depth == 0 && tag.name == "gx-page" => {
                    replacements.push((tag.start, tag.end, "</gx-questions>"));
                }
                _ => {}
            }
        }
        if !replacements.is_empty() {
            repairs.push(
                "Replaced <gx-page> with <gx-questions> so the page's questions can be answered."
                    .to_string(),
            );
            return apply_replacements(html, &replacements);
        }
    }

    // No `<gx-page>`: wrap `<body>` inner content when a `<body>` tag exists.
    let mut body_inner_start = None;
    let mut body_close_start = None;
    let mut template_depth = 0usize;
    for token in tokens(html) {
        match token {
            Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth += 1;
            }
            Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth = template_depth.saturating_sub(1);
            }
            Token::Start(tag)
                if template_depth == 0 && tag.name == "body" && body_inner_start.is_none() =>
            {
                body_inner_start = Some(tag.end);
            }
            Token::End(tag) if template_depth == 0 && tag.name == "body" => {
                body_close_start = Some(tag.start);
            }
            _ => {}
        }
    }
    if let Some(start) = body_inner_start {
        let end = body_close_start.unwrap_or(html.len());
        if end >= start {
            let mut out = String::with_capacity(html.len() + 32);
            out.push_str(&html[..start]);
            out.push_str("\n<gx-questions>");
            out.push_str(&html[start..end]);
            out.push_str("</gx-questions>\n");
            out.push_str(&html[end..]);
            repairs.push(
                "Wrapped the page in <gx-questions> so its questions can be answered.".to_string(),
            );
            return out;
        }
    }
    html.to_string()
}

/// Trims accidental leading/trailing ASCII whitespace on `data-question`, `data-choice`, `tag`,
/// and `value` attributes so cards and questions match cleanly.
fn fix_trimmed_question_attributes(html: &str, repairs: &mut Vec<String>) -> String {
    const TARGET_ATTRS: &[&str] = &["data-question", "data-choice", "tag", "value"];
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut template_depth = 0usize;
    for token in tokens(html) {
        match token {
            Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth += 1;
            }
            Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth = template_depth.saturating_sub(1);
            }
            Token::Start(tag) if template_depth == 0 => {
                let is_question_tag =
                    matches!(tag.name.as_str(), "gx-question" | "gx-choice" | "gx-pick");
                let head_offset = tag.start + 1 + tag.name.len();
                for attr in parse_attributes(tag.head) {
                    if !TARGET_ATTRS.contains(&attr.name.as_str()) {
                        continue;
                    }
                    if attr.name == "value" && !is_question_tag {
                        continue;
                    }
                    let trimmed = attr.value.trim();
                    if trimmed != attr.value && !trimmed.is_empty() {
                        edits.push((
                            head_offset + attr.value_start,
                            head_offset + attr.value_end,
                            trimmed.to_string(),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return html.to_string();
    }
    repairs.push("Trimmed accidental whitespace in question/choice attributes.".to_string());
    apply_owned_replacements(html, &edits)
}

struct ParsedQuestion {
    tag: String,
    name: String,
    title: String,
    has_choices: bool,
    is_non_choice: bool,
    close_start: usize,
}

struct TiedCard {
    question: String,
    choice: String,
    label: String,
    recommended: bool,
}

/// Inserts missing `<gx-choice>` elements inside `<gx-question>` when tied option cards
/// (`data-question` + `data-choice`) already exist above/beside it and no `<gx-pick>`/`data-pick`
/// rows target that question. Fixes unpickable cards on older Ghostex versions and phones too.
fn fix_missing_card_choices(html: &str, repairs: &mut Vec<String>) -> String {
    let mut questions: Vec<ParsedQuestion> = Vec::new();
    let mut pick_questions: HashSet<String> = HashSet::new();
    let mut cards: Vec<TiedCard> = Vec::new();

    // Stacks tracking open elements to extract card headings, ribbons, and nested pick rows.
    let mut template_depth = 0usize;
    let mut open_question: Option<usize> = None;
    let mut question_depth = 0usize;

    struct OpenCard {
        tag_name: String,
        depth: usize,
        question: String,
        choice: String,
        recommended: bool,
        heading_start: Option<(String, usize)>,
        heading_text: Option<String>,
    }
    struct QuestionScope {
        tag_name: String,
        depth: usize,
        question: String,
    }
    let mut open_card: Option<OpenCard> = None;
    let mut data_question_scopes: Vec<QuestionScope> = Vec::new();

    for token in tokens(html) {
        match token {
            Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth += 1;
            }
            Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth = template_depth.saturating_sub(1);
            }
            Token::Start(tag) if template_depth == 0 => {
                let attrs = parse_attributes(tag.head);
                let attr = |name: &str| {
                    attrs
                        .iter()
                        .find(|a| a.name == name)
                        .map(|a| a.value.trim())
                        .filter(|v| !v.is_empty())
                };
                let has_attr = |name: &str| attrs.iter().any(|a| a.name == name);

                if let Some(dq) = attr("data-question") {
                    data_question_scopes.push(QuestionScope {
                        tag_name: tag.name.clone(),
                        depth: 1,
                        question: dq.to_ascii_lowercase(),
                    });
                } else if let Some(scope) = data_question_scopes.last_mut() {
                    if !is_void_tag(&tag.name) && scope.tag_name == tag.name {
                        scope.depth += 1;
                    }
                }

                // Track `<gx-pick>` or `data-pick` rows so we never add `<gx-choice>` to row lists.
                if tag.name == "gx-pick" || has_attr("data-pick") {
                    if let Some(dq) = attr("data-question")
                        .map(str::to_ascii_lowercase)
                        .or_else(|| data_question_scopes.last().map(|s| s.question.clone()))
                    {
                        pick_questions.insert(dq);
                    }
                }

                // Track `<gx-question>` and its `<gx-choice>` children.
                if tag.name == "gx-question" {
                    let qtype = attr("type").unwrap_or_default().to_ascii_lowercase();
                    let is_non_choice = matches!(qtype.as_str(), "text" | "menus");
                    let idx = questions.len();
                    questions.push(ParsedQuestion {
                        tag: attr("tag").unwrap_or_default().to_string(),
                        name: attr("name").unwrap_or_default().to_string(),
                        title: attr("title").unwrap_or_default().to_string(),
                        has_choices: false,
                        is_non_choice,
                        close_start: tag.end,
                    });
                    open_question = Some(idx);
                    question_depth = 1;
                } else if let Some(idx) = open_question {
                    if tag.name == "gx-choice" {
                        questions[idx].has_choices = true;
                    }
                    if !is_void_tag(&tag.name) {
                        question_depth += 1;
                    }
                }

                // Track tied option cards (`data-question` + `data-choice`).
                if open_card.is_none() {
                    if let (Some(dq), Some(dc)) = (attr("data-question"), attr("data-choice")) {
                        let recommended = has_attr("recommended") || has_attr("data-recommended");
                        open_card = Some(OpenCard {
                            tag_name: tag.name.clone(),
                            depth: 1,
                            question: dq.to_string(),
                            choice: dc.to_string(),
                            recommended,
                            heading_start: None,
                            heading_text: None,
                        });
                    }
                } else if let Some(card) = open_card.as_mut() {
                    if tag.name == card.tag_name {
                        card.depth += 1;
                    }
                    if let Some(class) = attr("class") {
                        if class.split_whitespace().any(|c| c == "gx-ribbon") {
                            card.recommended = true;
                        }
                    }
                    if card.heading_text.is_none()
                        && card.heading_start.is_none()
                        && matches!(tag.name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                    {
                        card.heading_start = Some((tag.name.clone(), tag.end));
                    }
                }
            }
            Token::End(tag) if template_depth == 0 => {
                if let Some(scope) = data_question_scopes.last_mut() {
                    if scope.tag_name == tag.name {
                        scope.depth = scope.depth.saturating_sub(1);
                        if scope.depth == 0 {
                            data_question_scopes.pop();
                        }
                    }
                }

                if let Some(idx) = open_question {
                    if tag.name == "gx-question" {
                        questions[idx].close_start = tag.start;
                        open_question = None;
                        question_depth = 0;
                    } else {
                        question_depth = question_depth.saturating_sub(1);
                    }
                }

                if let Some(card) = open_card.as_mut() {
                    if let Some((ref heading_tag, start)) = card.heading_start {
                        if *heading_tag == tag.name {
                            let label = strip_html_tags(&html[start..tag.start]);
                            if !label.is_empty() {
                                card.heading_text = Some(label);
                            }
                            card.heading_start = None;
                        }
                    }
                    if tag.name == card.tag_name {
                        card.depth = card.depth.saturating_sub(1);
                        if card.depth == 0 {
                            let done = open_card.take().expect("card");
                            let label = done
                                .heading_text
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| done.choice.clone());
                            cards.push(TiedCard {
                                question: done.question,
                                choice: done.choice,
                                label,
                                recommended: done.recommended,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut insertions: Vec<(usize, usize, String)> = Vec::new();
    for question in &questions {
        if question.has_choices || question.is_non_choice {
            continue;
        }
        let matches_question = |target: &str| -> bool {
            let t = target.trim();
            !t.is_empty()
                && ((!question.tag.is_empty() && t.eq_ignore_ascii_case(&question.tag))
                    || (!question.name.is_empty() && t.eq_ignore_ascii_case(&question.name))
                    || (!question.title.is_empty() && t.eq_ignore_ascii_case(&question.title)))
        };
        if pick_questions.iter().any(|pq| matches_question(pq)) {
            continue;
        }
        let mut seen_choices: HashSet<String> = HashSet::new();
        let matching_cards: Vec<&TiedCard> = cards
            .iter()
            .filter(|card| {
                matches_question(&card.question)
                    && seen_choices.insert(card.choice.to_ascii_lowercase())
            })
            .collect();
        if matching_cards.is_empty() {
            continue;
        }
        let mut snippet = String::new();
        for card in &matching_cards {
            let rec = if card.recommended { " recommended" } else { "" };
            snippet.push_str(&format!(
                "\n    <gx-choice value=\"{}\"{rec}>{}</gx-choice>",
                escape_attr(&card.choice),
                escape_html(&card.label),
            ));
        }
        snippet.push('\n');
        let label = if !question.tag.is_empty() {
            question.tag.as_str()
        } else if !question.title.is_empty() {
            question.title.as_str()
        } else {
            "a question"
        };
        repairs.push(format!(
            "Added {} missing <gx-choice> entries from tied option cards for {label}.",
            matching_cards.len()
        ));
        insertions.push((question.close_start, question.close_start, snippet));
    }

    if insertions.is_empty() {
        return html.to_string();
    }
    apply_owned_replacements(html, &insertions)
}

/// Replaces `100vw` with `100%` inside `<style>` blocks and inline `style=""` attributes so
/// scrollbar widths never push a page past the viewport edge.
fn fix_viewport_widths(html: &str, repairs: &mut Vec<String>) -> String {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut template_depth = 0usize;
    let mut in_style_start: Option<usize> = None;

    for token in tokens(html) {
        match token {
            Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth += 1;
            }
            Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth = template_depth.saturating_sub(1);
            }
            Token::Start(tag) if template_depth == 0 => {
                if tag.name == "style" {
                    in_style_start = Some(tag.end);
                } else {
                    let head_offset = tag.start + 1 + tag.name.len();
                    for attr in parse_attributes(tag.head) {
                        if attr.name == "style" {
                            collect_100vw_edits(
                                &html[head_offset + attr.value_start..head_offset + attr.value_end],
                                head_offset + attr.value_start,
                                &mut edits,
                            );
                        }
                    }
                }
            }
            Token::End(tag) if template_depth == 0 && tag.name == "style" => {
                if let Some(start) = in_style_start.take() {
                    if tag.start > start {
                        collect_100vw_edits(&html[start..tag.start], start, &mut edits);
                    }
                }
            }
            _ => {}
        }
    }

    if edits.is_empty() {
        return html.to_string();
    }
    repairs.push("Replaced 100vw with 100% in styles to prevent horizontal overflow.".to_string());
    apply_owned_replacements(html, &edits)
}

fn collect_100vw_edits(css: &str, base: usize, edits: &mut Vec<(usize, usize, String)>) {
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut in_comment = false;
    while i < bytes.len() {
        if in_comment {
            if bytes[i..].starts_with(b"*/") {
                in_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            in_comment = true;
            i += 2;
            continue;
        }
        if bytes[i..].len() >= 5 && bytes[i..i + 5].eq_ignore_ascii_case(b"100vw") {
            let before_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || matches!(bytes[i - 1], b'.' | b'_' | b'-'));
            let after_ok = i + 5 >= bytes.len()
                || !(bytes[i + 5].is_ascii_alphanumeric() || matches!(bytes[i + 5], b'_' | b'-'));
            if before_ok && after_ok {
                edits.push((base + i, base + i + 5, "100%".to_string()));
                i += 5;
                continue;
            }
        }
        i += 1;
    }
}

/// Strips `autoplay` and adds `controls` when missing on `<video>` and `<audio>` start tags.
fn fix_media_controls(html: &str, repairs: &mut Vec<String>) -> String {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut template_depth = 0usize;
    let mut added_controls = false;
    let mut stripped_autoplay = false;

    for token in tokens(html) {
        match token {
            Token::Start(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth += 1;
            }
            Token::End(tag) if HIDDEN_CONTAINERS.contains(&tag.name.as_str()) => {
                template_depth = template_depth.saturating_sub(1);
            }
            Token::Start(tag)
                if template_depth == 0 && matches!(tag.name.as_str(), "video" | "audio") =>
            {
                let attrs = parse_attributes(tag.head);
                let has_controls = attrs.iter().any(|a| a.name == "controls");
                let has_autoplay = attrs.iter().any(|a| a.name == "autoplay");
                if has_controls && !has_autoplay {
                    continue;
                }
                let mut head = tag.head.to_string();
                if has_autoplay {
                    let mut remove: Vec<(usize, usize)> = attrs
                        .iter()
                        .filter(|a| a.name == "autoplay")
                        .map(|a| (a.full_start, a.full_end))
                        .collect();
                    remove.sort_by_key(|(s, _)| *s);
                    let mut cleaned = String::with_capacity(head.len());
                    let mut cursor = 0;
                    for (start, end) in remove {
                        if start >= cursor && end <= head.len() {
                            cleaned.push_str(&head[cursor..start]);
                            cursor = end;
                        }
                    }
                    cleaned.push_str(&head[cursor..]);
                    head = cleaned;
                    stripped_autoplay = true;
                }
                if !has_controls {
                    let trimmed_end = head.trim_end();
                    if let Some(before_slash) = trimmed_end.strip_suffix('/') {
                        head = format!("{before_slash} controls /");
                    } else {
                        head.push_str(" controls");
                    }
                    added_controls = true;
                }
                let head_start = tag.start + 1 + tag.name.len();
                let head_end = head_start + tag.head.len();
                edits.push((head_start, head_end, head));
            }
            _ => {}
        }
    }

    if edits.is_empty() {
        return html.to_string();
    }
    match (added_controls, stripped_autoplay) {
        (true, true) => {
            repairs.push("Added controls and removed autoplay on video/audio elements.".to_string())
        }
        (true, false) => {
            repairs.push("Added missing controls on video/audio elements.".to_string())
        }
        (false, true) => repairs.push("Removed autoplay on video/audio elements.".to_string()),
        (false, false) => {}
    }
    apply_owned_replacements(html, &edits)
}

// ---------------------------------------------------------------------------------------------
// Small HTML attribute and editing helpers
// ---------------------------------------------------------------------------------------------

pub(super) struct ParsedAttr<'a> {
    pub(super) name: String,
    pub(super) value: &'a str,
    pub(super) value_start: usize,
    pub(super) value_end: usize,
    pub(super) full_start: usize,
    pub(super) full_end: usize,
}

pub(super) fn parse_attributes(head: &str) -> Vec<ParsedAttr<'_>> {
    let bytes = head.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let ws_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'/' | b'>')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = head[name_start..i].to_ascii_lowercase();
        let mut value_start = i;
        let mut value_end = i;
        let mut scan = i;
        while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
            scan += 1;
        }
        if bytes.get(scan) == Some(&b'=') {
            scan += 1;
            while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                scan += 1;
            }
            match bytes.get(scan) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let start = scan + 1;
                    let end = start
                        + bytes[start..]
                            .iter()
                            .position(|b| *b == quote)
                            .unwrap_or(bytes.len() - start);
                    value_start = start;
                    value_end = end;
                    i = (end + 1).min(bytes.len());
                }
                Some(_) => {
                    let start = scan;
                    while scan < bytes.len()
                        && !bytes[scan].is_ascii_whitespace()
                        && bytes[scan] != b'>'
                    {
                        scan += 1;
                    }
                    value_start = start;
                    value_end = scan;
                    i = scan;
                }
                None => {
                    i = scan;
                }
            }
        }
        out.push(ParsedAttr {
            name,
            value: &head[value_start..value_end],
            value_start,
            value_end,
            full_start: ws_start,
            full_end: i,
        });
    }
    out
}

fn is_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn strip_html_tags(snippet: &str) -> String {
    let mut text = String::with_capacity(snippet.len());
    let mut in_tag = false;
    for ch in snippet.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(text: &str) -> String {
    escape_html(text).replace('"', "&quot;")
}

fn apply_replacements(source: &str, edits: &[(usize, usize, &str)]) -> String {
    let mut sorted: Vec<(usize, usize, &str)> = edits.to_vec();
    sorted.sort_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for (start, end, replacement) in sorted {
        if start < cursor || end > source.len() {
            continue;
        }
        out.push_str(&source[cursor..start]);
        out.push_str(replacement);
        cursor = end;
    }
    out.push_str(&source[cursor..]);
    out
}

fn apply_owned_replacements(source: &str, edits: &[(usize, usize, String)]) -> String {
    let mut sorted: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|(s, e, text)| (*s, *e, text.as_str()))
        .collect();
    sorted.sort_by_key(|(start, _, _)| *start);
    apply_replacements(source, &sorted)
}
