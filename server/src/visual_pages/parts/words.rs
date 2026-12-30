//! Words: headings, text, bullets, steps, notes, folded details and tabs.

use serde_json::Value;

use super::{attr, esc, field, line, lines, list, need, rows_of, word, Draw, Drawn, Part};

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "heading",
        group: "Words",
        what: "Starts a section. Ghostex numbers it, so write no number.",
        fields: "The words of the heading, as one text.",
        example: r#""What changes for you""#,
        css: &[],
        js: &[],
        draw: |_, value| Ok(format!("<h2>{}</h2>", esc(&text_of(value, "heading")?))),
    },
    Part {
        name: "text",
        group: "Words",
        what: "A paragraph, or a list of paragraphs. Markdown for bold, links and code.",
        fields: "One text, or a list of texts, one for each paragraph.",
        example: r#"["The page came back empty after you turned the phone.", "It happens **only on Android**."]"#,
        css: &[],
        js: &[],
        draw: text,
    },
    Part {
        name: "bullets",
        group: "Words",
        what: "Points that have no order.",
        fields: "A list of texts (Markdown).",
        example: r#"["**The cause:** the page was drawn again without its text.", "**The repair:** the text is kept first."]"#,
        css: &[],
        js: &[],
        draw: |_, value| bullets(value),
    },
    Part {
        name: "steps",
        group: "Words",
        what: "Numbered steps in order, each with a title and a line.",
        fields: "A list of [title, text].",
        example: r#"[["You turn the phone", "The page is drawn again in the new width."], ["The text is kept", "It is saved before the page goes away."]]"#,
        css: &[include_str!("look/steps.css")],
        js: &[],
        draw: steps,
    },
    Part {
        name: "note",
        group: "Words",
        what: "One thing that stands out: your recommendation, a warning.",
        fields: "One text, or {\"text\", \"tone\"} with the tone \"warn\", \"good\" or \"bad\".",
        example: r#"{"text": "**I recommend both:** fast every day, and safe when the computer breaks.", "tone": "good"}"#,
        css: &[],
        js: &[],
        draw: note,
    },
    Part {
        name: "details",
        group: "Words",
        what: "Folded: what only some readers want to know.",
        fields: "\"name\" (the line that opens it, \"Details\" by default) and \"parts\" (a list of parts).",
        example: r#"{"name": "How I found it", "parts": [{"text": "I turned a phone twenty times."}]}"#,
        css: &[include_str!("look/details.css")],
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
];

/// The value of a part that is only a text.
fn text_of(value: &Value, part: &str) -> Drawn {
    word(value).ok_or_else(|| format!("\"{part}\" needs a text."))
}

fn text(_: &mut Draw, value: &Value) -> Drawn {
    let paragraphs = lines(value);
    if paragraphs.is_empty() {
        return Err("\"text\" needs a text, or a list of texts.".to_string());
    }
    Ok(paragraphs
        .iter()
        .map(|paragraph| format!("<p>{}</p>", line(paragraph)))
        .collect::<Vec<_>>()
        .join("\n"))
}

pub(super) fn bullets(value: &Value) -> Drawn {
    let bullets = lines(value);
    if bullets.is_empty() {
        return Err("\"bullets\" needs a list of texts.".to_string());
    }
    Ok(format!(
        "<ul>{}</ul>",
        bullets
            .iter()
            .map(|bullet| format!("<li>{}</li>", line(bullet)))
            .collect::<String>()
    ))
}

fn steps(_: &mut Draw, value: &Value) -> Drawn {
    let steps = rows_of::<2>(value, "steps")?;
    Ok(format!(
        "<ol class=\"gx-p-steps\">{}</ol>",
        steps
            .iter()
            .map(|[title, text]| format!("<li><b>{}</b><p>{}</p></li>", line(title), line(text)))
            .collect::<String>()
    ))
}

fn note(_: &mut Draw, value: &Value) -> Drawn {
    let text = word(value).map_or_else(|| need(value, "text", "what the note says"), Ok)?;
    let tone = match field(value, "tone").as_deref() {
        None => String::new(),
        Some(tone @ ("warn" | "good" | "bad")) => format!(" data-tone=\"{tone}\""),
        Some(_) => return Err("\"tone\" is \"warn\", \"good\" or \"bad\".".to_string()),
    };
    Ok(format!(
        "<div class=\"gx-callout\"{tone}><p style=\"margin:0\">{}</p></div>",
        line(&text)
    ))
}

fn details(draw: &mut Draw, value: &Value) -> Drawn {
    let name = field(value, "name").unwrap_or_else(|| "Details".to_string());
    let parts = value
        .get("parts")
        .ok_or("\"parts\" is missing: what is folded.")?;
    Ok(format!(
        "<details class=\"gx-p-details\"><summary>{}</summary>{}</details>",
        esc(&name),
        draw.parts(parts)?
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
