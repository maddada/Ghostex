//! Words: headings, text, bullets, steps, notes, folded details, tabs and text to copy.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3791): "we need headings to be a component and sub headings so they come with the numbering", and details "inside question element for example and things like that so agent doesn't put everything in the ui directly". So both headings are parts, and `details` is also a field of a card, a question, a choice and an item.

use serde_json::Value;

use super::{
    attr, esc, field, flag, line, lines, list, need, word, Draw, Drawn, Part, DETAILS_CSS,
};

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "heading",
        group: "Words",
        what: "Starts a section. Ghostex numbers it (1, 2), so write no number.",
        fields: "The words, as one text. Or {\"text\", \"what\" (a line below it), \"number\": false (no number)}.",
        example: r#""What changes for you""#,
        css: &[],
        js: &[],
        draw: |_, value| heading("h2", value),
    },
    Part {
        name: "subheading",
        group: "Words",
        what: "Starts a part of a section. Ghostex numbers it (1.1, 1.2).",
        fields: "As in \"heading\": the words, or {\"text\", \"what\", \"number\": false}.",
        example: r#"{"text": "On the phone", "what": "The same button, one row lower."}"#,
        css: &[],
        js: &[],
        draw: |_, value| heading("h3", value),
    },
    Part {
        name: "text",
        group: "Words",
        what: "A paragraph, or a list of paragraphs. Markdown for bold, links and code.",
        fields: "One text, or a list of texts, one for each paragraph. Or {\"text\", \"size\": \"large\" or \"small\"}.",
        example: r#"["The page came back empty after you turned the phone.", "It happens **only on Android**."]"#,
        css: &[],
        js: &[],
        draw: text,
    },
    Part {
        name: "bullets",
        group: "Words",
        what: "Points that have no order.",
        fields: "A list of texts (Markdown), or of {\"text\", \"is\"} with \"is\" \"good\" (a tick) or \"bad\" (a cross).",
        example: r#"["**The cause:** the page was drawn again without its text.", "**The repair:** the text is kept first."]"#,
        css: &[],
        js: &[],
        draw: bullets,
    },
    Part {
        name: "steps",
        group: "Words",
        what: "Numbered steps in order, each with a title and a line.",
        fields: "A list of [title, text], or of {\"title\", \"text\", \"parts\" (such as a picture of the step), \"details\" (folded)}.",
        example: r#"[["You turn the phone", "The page is drawn again in the new width."], ["The text is kept", "It is saved before the page goes away."]]"#,
        css: &[include_str!("look/steps.css")],
        js: &[],
        draw: steps,
    },
    Part {
        name: "note",
        group: "Words",
        what: "One thing that stands out: your recommendation, a warning.",
        fields: "One text, or {\"title\" (a few words in front), \"text\" (a text or a list of them), \"tone\"} with the tone \"warn\", \"good\" or \"bad\".",
        example: r#"{"text": "**I recommend both:** fast every day, and safe when the computer breaks.", "tone": "good"}"#,
        css: &[],
        js: &[],
        draw: note,
    },
    Part {
        name: "details",
        group: "Words",
        what: "Folded: what only some readers want to know.",
        fields: "\"name\" (the line that opens it, \"Details\" by default), \"parts\" (a list of parts) or \"text\" (a text or a list of them), and \"open\": true. Cards, questions, choices and items have \"details\" of their own.",
        example: r#"{"name": "How I found it", "parts": [{"text": "I turned a phone twenty times."}]}"#,
        css: &[DETAILS_CSS],
        js: &[],
        draw: details,
    },
    Part {
        name: "tabs",
        group: "Words",
        what: "Two or more views of the same thing, one at a time.",
        fields: "A list of {\"name\", \"parts\"}, one for each tab.",
        example: r#"[{"name": "Phone", "parts": [{"text": "The list fills the screen."}]}, {"name": "Computer", "parts": [{"text": "The note opens beside the list."}]}]"#,
        css: &[],
        js: &[],
        draw: tabs,
    },
    Part {
        name: "copy",
        group: "Words",
        what: "Words to take along (a prompt, a message), with a Copy button.",
        fields: "One text, or {\"text\", \"name\" (what it is)}.",
        example: r#"{"name": "What the agent is told", "text": "Look at the notes page on a phone and turn it twice."}"#,
        css: &[include_str!("look/copy.css")],
        js: &[include_str!("look/copy.js")],
        draw: copy,
    },
];

fn heading(tag: &str, value: &Value) -> Drawn {
    let words = word(value).map_or_else(|| need(value, "text", "the words of the heading"), Ok)?;
    let number = match value.get("number") {
        Some(Value::Bool(false)) => " data-gx-no-number",
        _ => "",
    };
    let what = field(value, "what")
        .map(|what| format!("\n<p>{}</p>", line(&what)))
        .unwrap_or_default();
    Ok(format!("<{tag}{number}>{}</{tag}>{what}", esc(&words)))
}

fn text(draw: &mut Draw, value: &Value) -> Drawn {
    let paragraphs = lines(value.get("text").unwrap_or(value));
    if paragraphs.is_empty() {
        return Err("\"text\" needs a text, or a list of texts.".to_string());
    }
    let size = match field(value, "size").as_deref() {
        None => String::new(),
        Some(size @ ("large" | "small")) => {
            draw.style(include_str!("look/text.css"));
            format!(" class=\"gx-p-{size}\"")
        }
        Some(_) => return Err("\"size\" is \"large\" or \"small\".".to_string()),
    };
    Ok(paragraphs
        .iter()
        .map(|paragraph| format!("<p{size}>{}</p>", line(paragraph)))
        .collect::<Vec<_>>()
        .join("\n"))
}

pub(super) fn bullets(draw: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    let mut marked = false;
    for bullet in list(value, "bullets")? {
        let text =
            word(bullet).map_or_else(|| need(bullet, "text", "the words of the point"), Ok)?;
        let is = match field(bullet, "is").as_deref() {
            None => String::new(),
            Some(is @ ("good" | "bad")) => {
                marked = true;
                format!(" data-is=\"{is}\"")
            }
            Some(_) => return Err("\"is\" is \"good\" or \"bad\".".to_string()),
        };
        html.push_str(&format!("<li{is}>{}</li>", line(&text)));
    }
    if marked {
        draw.style(include_str!("look/bullets.css"));
    }
    let class = if marked { " class=\"gx-p-marked\"" } else { "" };
    Ok(format!("<ul{class}>{html}</ul>"))
}

fn steps(draw: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    for step in list(value, "steps")? {
        let (title, text) = match step.as_array() {
            Some(pair) => {
                if !(1..=2).contains(&pair.len()) {
                    return Err("\"steps\": each one is [title, text].".to_string());
                }
                (pair[0].clone(), pair.get(1).cloned())
            }
            None => (
                step.get("title").cloned().unwrap_or_default(),
                step.get("text").cloned(),
            ),
        };
        let title = word(&title).ok_or("\"steps\": each one needs a title.")?;
        html.push_str(&format!("<li><b>{}</b>", line(&title)));
        if let Some(text) = text.as_ref().and_then(word) {
            html.push_str(&format!("<p>{}</p>", line(&text)));
        }
        html.push_str(&draw.more(step)?);
        html.push_str("</li>");
    }
    Ok(format!("<ol class=\"gx-p-steps\">{html}</ol>"))
}

fn note(_: &mut Draw, value: &Value) -> Drawn {
    let mut texts = lines(value.get("text").unwrap_or(value));
    if texts.is_empty() {
        return Err("\"text\" is missing: what the note says.".to_string());
    }
    if let Some(title) = field(value, "title") {
        let title = title.trim_end_matches([':', '.']);
        texts[0] = format!("**{title}:** {}", texts[0]);
    }
    let tone = match field(value, "tone").as_deref() {
        None => String::new(),
        Some(tone @ ("warn" | "good" | "bad")) => format!(" data-tone=\"{tone}\""),
        Some(_) => return Err("\"tone\" is \"warn\", \"good\" or \"bad\".".to_string()),
    };
    Ok(format!(
        "<div class=\"gx-callout\"{tone}>{}</div>",
        texts
            .iter()
            .enumerate()
            .map(|(at, text)| format!(
                "<p style=\"margin:{}\">{}</p>",
                if at == 0 { "0" } else { "8px 0 0" },
                line(text)
            ))
            .collect::<String>()
    ))
}

fn details(draw: &mut Draw, value: &Value) -> Drawn {
    let name = field(value, "name").unwrap_or_else(|| "Details".to_string());
    let inside = value
        .get("parts")
        .or_else(|| value.get("text"))
        .ok_or("\"parts\" is missing: what is folded.")?;
    draw.folded(&name, inside, flag(value, "open"))
}

fn copy(_: &mut Draw, value: &Value) -> Drawn {
    let text = word(value).map_or_else(|| need(value, "text", "the words to copy"), Ok)?;
    let name = field(value, "name").unwrap_or_default();
    Ok(format!(
        "<div class=\"gx-copy\" data-gx-no-pick><div><b>{}</b><button type=\"button\" class=\"gx-button\">Copy</button></div><div class=\"gx-copy-text\">{}</div></div>",
        esc(&name),
        esc(&text)
    ))
}

fn tabs(draw: &mut Draw, value: &Value) -> Drawn {
    let tabs = list(value, "tabs")?;
    if tabs.len() < 2 {
        return Err("\"tabs\" needs at least two.".to_string());
    }
    let mut html = String::from("<gx-tabs>");
    for tab in tabs {
        let name = need(tab, "name", "the words on the tab")?;
        let parts = tab
            .get("parts")
            .ok_or("\"parts\" is missing: what the tab shows.")?;
        html.push_str(&format!(
            "<section data-tab=\"{}\">{}</section>",
            attr(&name),
            draw.parts(parts)?
        ));
    }
    html.push_str("</gx-tabs>");
    Ok(html)
}
