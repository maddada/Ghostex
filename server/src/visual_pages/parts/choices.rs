//! Choices: a question, option cards to look at, and rows to pick from.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3767, with a picture of eight option cards, three in a row, each with a Pick button): "i also like this kind of choice screen". So up to twelve cards, three in a row from five on. Up to four stay two in a row, as they asked for before (kit.rs `.gx-options`).

use serde_json::Value;

use super::{
    across, attr, drawings, esc, field, field_lines, flag, lettered, line, list, need, rows_of,
    tag, word, Draw, Drawn, Part, DETAILS_CSS, INSIDE_CSS, TAG_CSS,
};

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "question",
        group: "Choices",
        what: "A question with choices in words. Put it right below what it is about.",
        fields: "\"ask\" (the question), \"choices\" (a list of texts, or of {\"title\", \"what\" (one line), \"details\" (folded), \"recommended\", \"value\"}), \"multiple\" (true: several picks), \"note\" (a line under the question), \"details\" (folded under it: a text, a list of texts, or a list of parts), \"parts\" (any parts, shown under it) and \"name\" (made from the question when you leave it out). Leave \"choices\" out for a text box.\nSay only what decides it in the open and fold the rest into \"details\". Ghostex adds the Q number, the letters, a note field and the sending bar.",
        example: r#"{"ask": "Post the reply and repair it?", "choices": [{"title": "Post it and repair it", "what": "It goes into the next version.", "recommended": true}, {"title": "Only post it"}, {"title": "Leave it for now"}], "details": "The repair is small and was tried on two phones."}"#,
        css: &[include_str!("look/question.css")],
        js: &[],
        draw: question,
    },
    Part {
        name: "options",
        group: "Choices",
        what: "Two to twelve things to choose between that need to be seen: a card each, with a picture, a video or a drawing and a Pick button.",
        fields: "\"ask\", \"multiple\", \"note\", \"details\" and \"name\" as in \"question\", \"across\" (1 to 4 cards in a row), \"switches\" (as in \"try\": the reader's switches above the cards, which change every drawing in them), and \"choices\": a list of {\"title\", \"what\" (one line), \"picture\" or \"video\" or \"html\" (your own drawing, as in \"canvas\") or \"parts\", \"alt\", \"pros\", \"cons\", \"numbers\" ([[label, value]]), \"details\" (folded on the card), \"recommended\", \"value\"}.\nGhostex adds the letters. Show every choice the same way.",
        example: r#"{"ask": "How should an archived chat look?", "choices": [{"title": "Faded in place", "what": "The row stays where it was.", "html": "<div style=\"padding:10px;opacity:.5\">Fix the login bug</div>", "pros": ["Easy to find again"], "cons": ["The list stays long"], "recommended": true}, {"title": "Under Archived", "what": "The row moves into a folded group.", "html": "<div style=\"padding:10px\">Archived, 1</div>", "pros": ["A short list"], "cons": ["One more press"]}]}"#,
        css: &[include_str!("look/options.css"), INSIDE_CSS],
        js: &[],
        draw: options,
    },
    Part {
        name: "rows",
        group: "Choices",
        what: "A longer list to pick from, one line each.",
        fields: "\"ask\", \"multiple\", \"note\", \"details\" and \"name\" as in \"question\", and \"choices\": a list of {\"title\", \"what\", \"tag\" and \"tone\" (as in \"cards\"), \"group\" (a heading above the first of its rows, such as \"Serious\"), \"parts\", \"details\", \"recommended\", \"value\"}.",
        example: r#"{"ask": "Which one?", "choices": [{"title": "Small", "what": "2 € a month, 10 GB"}, {"title": "Medium", "what": "4 € a month, 50 GB", "recommended": true}, {"title": "Large", "what": "9 € a month, 200 GB"}]}"#,
        css: &[include_str!("look/rows.css"), INSIDE_CSS, TAG_CSS],
        js: &[],
        draw: rows,
    },
];

struct Choice<'v> {
    title: String,
    /// What the reader's answer is kept under. CDXC:LivePages 2026-12-30 WHY: never made any other way, or a page drawn anew forgets its answers.
    value: String,
    what: Option<String>,
    recommended: bool,
    written: &'v Value,
}

struct Question<'v> {
    ask: String,
    name: String,
    choices: Vec<Choice<'v>>,
}

fn read<'v>(draw: &mut Draw, value: &'v Value) -> Result<Question<'v>, String> {
    if draw.asking {
        return Err("a question can't stand inside another one.".to_string());
    }
    let ask = need(value, "ask", "the question")?;
    let name = field(value, "name").unwrap_or_else(|| ask.clone());
    if !draw.shown && !draw.questions.insert(name.clone()) {
        return Err(format!(
            "\"{name}\" is asked twice: give each question its own words, or a \"name\"."
        ));
    }
    let mut choices: Vec<Choice> = Vec::new();
    for written in value
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let title =
            word(written).map_or_else(|| need(written, "title", "the choice's words"), Ok)?;
        let choice = Choice {
            value: field(written, "value").unwrap_or_else(|| title.clone()),
            title,
            what: field(written, "what"),
            recommended: flag(written, "recommended"),
            written,
        };
        if choices.iter().any(|other| other.value == choice.value) {
            return Err(format!("\"choices\" has \"{}\" twice.", choice.value));
        }
        choices.push(choice);
    }
    if choices.len() == 1 {
        return Err("\"choices\" needs at least two.".to_string());
    }
    if !flag(value, "multiple") && choices.iter().filter(|choice| choice.recommended).count() > 1 {
        return Err(
            "\"recommended\" can be only one choice, unless \"multiple\" is true.".to_string(),
        );
    }
    Ok(Question { ask, name, choices })
}

/// The question itself, which the kit turns into the card with the Q number (`tag="auto"`).
fn asked(draw: &mut Draw, value: &Value, question: &Question, letters: bool, words: bool) -> Drawn {
    let mut html = format!(
        "<gx-question tag=\"auto\" name=\"{}\" title=\"{}\"{}{}>",
        attr(&question.name),
        attr(&question.ask),
        if flag(value, "multiple") {
            " multiple"
        } else {
            ""
        },
        if question.choices.is_empty() {
            " type=\"text\""
        } else {
            ""
        },
    );
    html.push_str(&about(draw, value)?);
    if words {
        html.push_str(&choices_in_detail(draw, question)?);
    }
    for (at, choice) in question.choices.iter().enumerate() {
        let title = if letters {
            lettered(at, &choice.title)
        } else {
            choice.title.clone()
        };
        let what = choice
            .what
            .as_ref()
            .filter(|_| words)
            .map(|what| format!("<small>{}</small>", line(what)))
            .unwrap_or_default();
        html.push_str(&format!(
            "<gx-choice value=\"{}\"{}>{}{what}</gx-choice>",
            attr(&choice.value),
            if choice.recommended {
                " recommended"
            } else {
                ""
            },
            esc(&title)
        ));
    }
    html.push_str("</gx-question>");
    Ok(html)
}

/// What stands under a question: its note, its parts and its details.
fn about(draw: &mut Draw, value: &Value) -> Drawn {
    let note = field(value, "note")
        .map(|note| format!("<p>{}</p>", line(&note)))
        .unwrap_or_default();
    Ok(note + &draw.in_question(|draw| draw.more(value))?)
}

/// What a question's choices in words say in more detail, in one fold: a choice itself is a button.
fn choices_in_detail(draw: &mut Draw, question: &Question) -> Drawn {
    let mut html = String::new();
    for choice in &question.choices {
        if let Some(details) = choice.written.get("details") {
            let inside = draw.in_question(|draw| draw.words_or_parts(details, "details"))?;
            html.push_str(&format!("<p><b>{}</b></p>{inside}", esc(&choice.title)));
        }
    }
    if html.is_empty() {
        return Ok(html);
    }
    draw.style(DETAILS_CSS);
    Ok(format!(
        "<details class=\"gx-p-details\"><summary>The choices in detail</summary>{html}</details>"
    ))
}

pub(super) fn question(draw: &mut Draw, value: &Value) -> Drawn {
    let read = read(draw, value)?;
    if draw.strict
        && read
            .choices
            .iter()
            .any(|choice| choice.written.get("parts").is_some())
    {
        return Err(
            "\"choices\" of a question are words; show \"parts\" on them with \"options\" or \"rows\"."
                .to_string(),
        );
    }
    if draw.shown {
        return Ok(shown(&read, &about(draw, value)?, String::new()));
    }
    asked(draw, value, &read, false, true)
}

/// A question inside a Try it: as the kit draws one (kit/setup.js), but a press only changes the drawing.
/// `foot` holds the card's own buttons.
pub(super) fn shown_question(draw: &mut Draw, value: &Value, foot: String) -> Drawn {
    let read = read(draw, value)?;
    Ok(shown(&read, &about(draw, value)?, foot))
}

fn shown(question: &Question, about: &str, foot: String) -> String {
    let first = question
        .choices
        .iter()
        .position(|choice| choice.recommended);
    let mut html = format!(
        "<gx-question class=\"gx-has-answer\"><div class=\"gx-q-head\"><div class=\"gx-q-heading\"><div class=\"gx-q-title\">{}</div></div></div>{}<div class=\"gx-choices\" role=\"radiogroup\">",
        esc(&question.ask),
        if about.is_empty() {
            String::new()
        } else {
            format!("<div class=\"gx-q-desc\">{about}</div>")
        }
    );
    for (at, choice) in question.choices.iter().enumerate() {
        let star = if choice.recommended {
            "<span class=\"gx-star\" role=\"img\" aria-label=\"Recommended\"><svg viewBox=\"0 0 12 12\" aria-hidden=\"true\"><path fill=\"currentColor\" d=\"M6 .6l1.62 3.42 3.75.46-2.77 2.57.72 3.71L6 8.94l-3.32 1.82.72-3.71L.63 4.48l3.75-.46z\"></path></svg></span>"
        } else {
            ""
        };
        html.push_str(&format!(
            "<button class=\"gx-choice\" type=\"button\" role=\"radio\" aria-checked=\"{}\" data-go=\"pick={at}\" data-on=\"pick={}{at}\"><span class=\"gx-mark\"></span><span class=\"gx-choice-body\">{}{}</span>{star}<span class=\"gx-letter\">{}</span></button>",
            first == Some(at),
            if first == Some(at) { "|" } else { "" },
            esc(&choice.title),
            choice
                .what
                .as_ref()
                .map(|what| format!("<small>{}</small>", line(what)))
                .unwrap_or_default(),
            (b'a' + (at as u8).min(25)) as char,
        ));
    }
    html.push_str("</div><div class=\"gx-field\"><div class=\"gx-note gx-box gx-empty\" role=\"textbox\" contenteditable=\"plaintext-only\" data-write=\"note\" data-placeholder=\"Add a note (optional)\"></div></div>");
    html.push_str(&foot);
    html.push_str("</gx-question>");
    html
}

fn options(draw: &mut Draw, value: &Value) -> Drawn {
    if draw.shown {
        return Err("\"options\" can't be inside a \"try\"; use a \"question\" there.".to_string());
    }
    let question = read(draw, value)?;
    if !(2..=12).contains(&question.choices.len()) {
        return Err("\"choices\" of \"options\" are two to twelve cards.".to_string());
    }
    let mut cards = String::new();
    for (at, choice) in question.choices.iter().enumerate() {
        let written = choice.written;
        let mut card = format!(
            "<section class=\"gx-card\" data-question=\"{}\" data-choice=\"{}\"><h3>{}</h3>",
            attr(&question.name),
            attr(&choice.value),
            esc(&lettered(at, &choice.title))
        );
        if let Some(what) = &choice.what {
            card.push_str(&format!("<p>{}</p>", line(what)));
        }
        if let Some(picture) = field(written, "picture") {
            let alt = field(written, "alt").unwrap_or_else(|| choice.title.clone());
            card.push_str(&format!(
                "<figure>{}</figure>",
                draw.picture(&picture)?.img(&alt)
            ));
        }
        if let Some(film) = field(written, "video") {
            card.push_str(&format!(
                "<figure data-gx-no-pick>{}</figure>",
                draw.media.video(&film)?
            ));
        }
        if written.get("html").is_some() {
            if let Some(part) = super::find("canvas") {
                draw.take(part);
            }
            card.push_str(&drawings::canvas(draw, written)?);
        }
        if let Some(parts) = written.get("parts") {
            card.push_str(&format!(
                "<div class=\"gx-p-inside\" data-gx-no-pick>{}</div>",
                draw.in_question(|draw| draw.parts(parts))?
            ));
        }
        let (pros, cons) = (field_lines(written, "pros"), field_lines(written, "cons"));
        if !pros.is_empty() || !cons.is_empty() {
            card.push_str("<ul class=\"gx-pc\">");
            for (class, texts) in [("gx-pro", pros), ("gx-con", cons)] {
                for text in texts {
                    card.push_str(&format!(
                        "<li class=\"{class}\"><span>{}</span></li>",
                        line(&text)
                    ));
                }
            }
            card.push_str("</ul>");
        }
        if let Some(numbers) = written.get("numbers") {
            card.push_str("<div class=\"gx-stats\">");
            for [label, number] in rows_of::<2>(numbers, "numbers")? {
                card.push_str(&format!(
                    "<div class=\"gx-stat\"><small>{}</small><b>{}</b></div>",
                    esc(&label),
                    esc(&number)
                ));
            }
            card.push_str("</div>");
        }
        if let Some(details) = written.get("details") {
            card.push_str(&draw.in_question(|draw| draw.folded("Details", details, false))?);
        }
        card.push_str("</section>");
        cards.push_str(&card);
    }
    let row = match across(value)? {
        None if question.choices.len() > 4 => " gx-p-three\"",
        None | Some(2) => "\"",
        Some(1) => " gx-p-one\"",
        Some(3) => " gx-p-three\"",
        Some(_) => " gx-p-four\"",
    };
    let switches = drawings::switched(draw, value)?;
    if draw.strict && !switches.is_empty() && !cards.contains("class=\"gx-canvas\"") {
        return Err(
            "\"switches\" change the drawings on the cards, and none has one: give the choices \"html\"."
                .to_string(),
        );
    }
    let question = asked(draw, value, &question, true, false)?;
    Ok(format!(
        "<gx-wide{switches} data-gx-no-number><div class=\"gx-options gx-p-options{row}>{cards}</div></gx-wide>\n{question}"
    ))
}

fn rows(draw: &mut Draw, value: &Value) -> Drawn {
    if draw.shown {
        return Err("\"rows\" can't be inside a \"try\"; use a \"question\" there.".to_string());
    }
    let question = read(draw, value)?;
    list(value.get("choices").unwrap_or(&Value::Null), "choices")?;
    let mut html = String::new();
    let mut last = None;
    for choice in &question.choices {
        let group = field(choice.written, "group");
        if group != last {
            if let Some(group) = &group {
                html.push_str(&format!("<h3 class=\"gx-p-group\">{}</h3>", esc(group)));
            }
            last = group;
        }
        let word = match field(choice.written, "tag") {
            Some(word) => tag(&word, field(choice.written, "tone").as_deref())?,
            None => String::new(),
        };
        let more = draw.in_question(|draw| draw.more(choice.written))?;
        html.push_str(&format!(
            "<section class=\"gx-card\" data-question=\"{}\" data-choice=\"{}\"><h3>{}</h3>{}{word}{more}</section>",
            attr(&question.name),
            attr(&choice.value),
            esc(&choice.title),
            choice
                .what
                .as_ref()
                .map(|what| format!("<p>{}</p>", line(what)))
                .unwrap_or_default()
        ));
    }
    Ok(format!(
        "<div class=\"gx-p-rows\" data-gx-no-number>{html}</div>\n{}",
        asked(draw, value, &question, false, false)?
    ))
}
