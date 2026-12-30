//! Reports and pull requests to go through: a person, an item card, a reply and the closing list.

use serde_json::Value;

use super::{attr, choices, esc, field, line, need, rows_of, words, Draw, Drawn, Part, REPLY_JS};

const PERSON_CSS: &str = include_str!("look/person.css");

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "person",
        group: "Triage",
        what: "Who wrote it: their picture, their name and one line about them.",
        fields: "\"name\", \"login\", \"face\" (their picture's file) and \"is\" (one line).",
        example: r#"{"name": "Lena Hart", "login": "lenawrites", "is": "First-time reporter, 1 issue here"}"#,
        css: &[PERSON_CSS],
        js: &[],
        draw: person,
    },
    Part {
        name: "item",
        group: "Triage",
        what: "One report, pull request or finding as a card, with its question. One card for each.",
        fields: "\"title\", \"what\" (what happens, a text or a list), \"from\" (as in \"person\"), \"when\" (a small line: number, date, version; Markdown), \"points\" (bullets), \"recommend\" (your recommendation), \"parts\" (more parts, such as a reply), \"details\" (folded: what only some readers want) and \"question\" (as in \"question\").\nInside a \"try\" it can also have \"buttons\" ([{\"name\", \"go\": \"page=asked\", \"when\": \"page=\", \"main\": true}]), \"says\" ([{\"text\", \"when\": \"page=asked\", \"is\": \"sent\", \"working\" or \"finished\", \"after\": \"5 page=ready\"}]) and \"fold\" ({\"when\": \"sent=yes\", \"says\": \"Sent\", \"name\": \"Change\", \"go\": \"sent=\"}: the card becomes one line then).",
        example: r#"{"from": {"name": "Lena Hart", "login": "lenawrites", "is": "First-time reporter"}, "when": "Opened yesterday, 21:40", "title": "A note is gone after you turn the phone", "what": "The page came back empty.", "recommend": "Post the reply and repair it.", "question": {"ask": "Post the reply and repair it?", "choices": [{"title": "Post it and repair it", "recommended": true}, {"title": "Leave it for now"}]}}"#,
        css: &[PERSON_CSS, include_str!("look/item.css")],
        js: &[],
        draw: item,
    },
    Part {
        name: "reply",
        group: "Triage",
        what: "The words you would send, set apart from your own.",
        fields: "One text, or {\"text\", \"name\"} (the name is \"The reply\" when you leave it out). Above a question it gets a \"Change it\" button by itself, which puts the words into that question's note.",
        example: r#""Thank you, Lena. We found the cause: the page was drawn again without its text.""#,
        css: &[include_str!("look/reply.css")],
        js: &[REPLY_JS],
        draw: reply,
    },
    Part {
        name: "closing",
        group: "Triage",
        what: "What needs no answer: a line each, with where it stands.",
        fields: "A list of [title, where it stands] (Markdown).",
        example: r#"[["Dark mode on tablets", "Closed, it shipped in 3.2"], ["Typo on the welcome screen", "Merged today"]]"#,
        css: &[include_str!("look/closing.css")],
        js: &[],
        draw: |_, value| {
            let rows = rows_of::<2>(value, "closing")?;
            Ok(format!(
                "<div class=\"gx-p-list\">{}</div>",
                rows.iter()
                    .map(|[title, state]| format!(
                        "<div><b>{}</b><span>{}</span></div>",
                        line(title),
                        line(state)
                    ))
                    .collect::<String>()
            ))
        },
    },
];

fn person(draw: &mut Draw, value: &Value) -> Drawn {
    let name = need(value, "name", "their name")?;
    let face = match field(value, "face") {
        Some(face) => {
            // Forty pixels wide: the small preview is all it needs, and it is inside the page.
            let mut picture = draw.media.picture(&face, false)?;
            match picture.small.take() {
                Some(small) => picture.src = small,
                None => picture = draw.picture(&face)?,
            }
            picture.size = None;
            picture.img("")
        }
        None => String::new(),
    };
    let login = field(value, "login")
        .map(|login| format!(" @{}", esc(login.trim_start_matches('@'))))
        .unwrap_or_default();
    let is = field(value, "is")
        .map(|is| format!("<small>{}</small>", esc(&is)))
        .unwrap_or_default();
    Ok(format!(
        "<div class=\"gx-p-person\" data-gx-no-pick>{face}<div><b>{}</b>{login}{is}</div></div>",
        esc(&name)
    ))
}

fn item(draw: &mut Draw, value: &Value) -> Drawn {
    let title = need(value, "title", "the card's title")?;
    let mut html = String::new();
    if let Some(from) = value.get("from") {
        html.push_str(&person(draw, from)?);
    }
    if let Some(when) = field(value, "when") {
        html.push_str(&format!("<p class=\"gx-p-meta\">{}</p>", line(&when)));
    }
    html.push_str(&format!("<h3>{}</h3>", esc(&title)));
    for text in super::field_lines(value, "what") {
        html.push_str(&format!("<p>{}</p>", line(&text)));
    }
    if let Some(points) = value.get("points") {
        html.push_str(&words::bullets(draw, points)?);
    }
    if let Some(recommend) = field(value, "recommend") {
        html.push_str(&format!(
            "<p><b>Recommendation</b> · {}</p>",
            line(&recommend)
        ));
    }
    if let Some(details) = value.get("details") {
        html.push_str(&draw.folded("Details", details, false)?);
    }
    if let Some(parts) = value.get("parts") {
        html.push_str(&draw.parts(parts)?);
    }
    if !draw.shown {
        if ["buttons", "says", "fold"]
            .iter()
            .any(|key| value.get(key).is_some())
        {
            return Err("\"buttons\", \"says\" and \"fold\" only work inside a \"try\". On a real card Ghostex adds the buttons itself.".to_string());
        }
        if let Some(question) = value.get("question") {
            html.push_str(&choices::question(draw, question)?);
        }
        return Ok(format!("<div class=\"gx-card gx-p-item\">{html}</div>"));
    }
    let foot = foot(value)?;
    html.push_str(&match value.get("question") {
        Some(question) => choices::shown_question(draw, question, foot)?,
        None => foot,
    });
    let Some(fold) = value.get("fold") else {
        return Ok(format!("<div class=\"gx-card gx-p-item\">{html}</div>"));
    };
    let when = need(fold, "when", "when the card folds, such as \"sent=yes\"")?;
    let go = attr(&field(fold, "go").unwrap_or_else(|| {
        let name = when.split('=').next().unwrap_or_default();
        format!("{name}=")
    }));
    let when = attr(&when);
    Ok(format!(
        "<div class=\"gx-card gx-p-item\" data-hide=\"{when}\">{html}</div><div class=\"gx-card gx-p-item gx-one-sent gx-one-folded\" data-show=\"{when}\"><div class=\"gx-one-line\"><button type=\"button\" class=\"gx-one-what\" data-go=\"{go}\"><b>{}</b></button><div class=\"gx-one-side\"><span class=\"gx-one-state gx-one-sent\"><span>{}</span></span><button type=\"button\" class=\"gx-one-b gx-one-act\" data-go=\"{go}\">{}</button></div></div></div>",
        esc(&title),
        esc(&field(fold, "says").unwrap_or_else(|| "Sent".to_string())),
        esc(&field(fold, "name").unwrap_or_else(|| "Change".to_string())),
    ))
}

/// The bottom of a card in a drawing, looking like the one the kit gives a real card (kit/one.css).
fn foot(value: &Value) -> Drawn {
    let entries = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let when = |entry: &Value| {
        field(entry, "when")
            .map(|when| format!(" data-show=\"{}\"", attr(&when)))
            .unwrap_or_default()
    };
    let (mut said, mut buttons) = (String::new(), String::new());
    for one in entries("says") {
        let is = match field(&one, "is").as_deref() {
            None | Some("sent") => "sent",
            Some("working") => "working",
            Some("finished") => "finished",
            Some(_) => return Err("\"is\" is \"sent\", \"working\" or \"finished\".".to_string()),
        };
        let after = field(&one, "after")
            .map(|after| format!(" data-after=\"{}\"", attr(&after)))
            .unwrap_or_default();
        said.push_str(&format!(
            "<span class=\"gx-one-state gx-one-{is}\"{}{after}><span>{}</span></span>",
            when(&one),
            esc(&need(&one, "text", "what the card says")?)
        ));
    }
    for one in entries("buttons") {
        buttons.push_str(&format!(
            "<button type=\"button\" class=\"gx-one-b{}\"{} data-go=\"{}\">{}</button>",
            if super::flag(&one, "main") {
                " gx-one-go"
            } else {
                ""
            },
            when(&one),
            attr(&need(
                &one,
                "go",
                "what the press sets, such as \"page=asked\""
            )?),
            esc(&need(&one, "name", "the words on the button")?)
        ));
    }
    if said.is_empty() && buttons.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "<div class=\"gx-one-foot\"><span class=\"gx-one-said\">{said}</span><div class=\"gx-p-acts\">{buttons}</div></div>"
    ))
}

fn reply(draw: &mut Draw, value: &Value) -> Drawn {
    let text =
        super::word(value).map_or_else(|| need(value, "text", "the words of the reply"), Ok)?;
    let name = field(value, "name").unwrap_or_else(|| "The reply".to_string());
    // Shown once there is a question's note to put the words into (look/reply.js).
    let change = if draw.shown {
        ""
    } else {
        "<button type=\"button\" class=\"gx-button gx-p-change\" hidden>Change it</button>"
    };
    Ok(format!(
        "<div class=\"gx-p-reply\"><div><b>{}</b>{change}</div><div class=\"gx-p-said\">{}</div></div>",
        esc(&name),
        super::super::block_markdown(&text)
    ))
}
