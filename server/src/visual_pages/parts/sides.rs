//! Side by side: cards, columns, and amounts and shares as bars.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! User (Q3791): "make sure the complex pages i generated in the last 3 days can all be done with these new elements". These are what those 74 pages drew by hand again and again and no part had: cards beside each other, two lists beside each other, bars of sizes or costs, and one bar for how a whole splits up.

use serde_json::Value;

use super::{
    across, esc, field, field_lines, flag, line, list, need, tag, word, words, Draw, Drawn, Part,
    INSIDE_CSS, TAG_CSS,
};

const BARS_CSS: &str = include_str!("look/bars.css");

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "cards",
        group: "Side by side",
        what: "Two to twelve cards beside each other: findings, reasons, plans.",
        fields: "A list of {\"title\", \"what\" (a text or a list), \"tag\" (a word or two), \"tone\" (of the tag: \"good\", \"warn\", \"bad\"), \"points\" (as in \"bullets\"), \"parts\" (such as a picture), \"details\" (folded: a text, a list of texts or of parts)}. Or {\"cards\": that list, \"across\": 1 to 4 in a row}.",
        example: r#"[{"title": "You type a note", "what": "It is kept at every pause.", "tag": "New", "tone": "good"}, {"title": "You turn the phone", "points": ["The text stays", "So does your place"], "details": "The page used to be drawn again without its text."}]"#,
        css: &[include_str!("look/cards.css"), TAG_CSS, INSIDE_CSS],
        js: &[],
        draw: cards,
    },
    Part {
        name: "columns",
        group: "Side by side",
        what: "Two to four columns of any parts, without a card round them.",
        fields: "A list of {\"name\" (a line above it), \"parts\"}, or {\"columns\": that list, \"across\": 2 to 4}.",
        example: r#"[{"name": "Today", "parts": [{"bullets": [{"text": "The text is gone", "is": "bad"}]}]}, {"name": "With the repair", "parts": [{"bullets": [{"text": "The text stays", "is": "good"}]}]}]"#,
        css: &[include_str!("look/cards.css"), INSIDE_CSS],
        js: &[],
        draw: columns,
    },
    Part {
        name: "amounts",
        group: "Side by side",
        what: "Sizes, costs or times as bars, one below the other.",
        fields: "A list of [name, number]. Or {\"rows\": [[name, number, …]], \"series\" (one name for each number of a row, up to four), \"stacked\": true (the numbers of a row add up), \"unit\", \"title\"}.",
        example: r#"{"title": "Memory each chat keeps", "unit": "MB", "series": ["Today", "With the repair"], "rows": [["Ten chats", 980, 210], ["One chat", 98, 21]]}"#,
        css: &[BARS_CSS],
        js: &[],
        draw: amounts,
    },
    Part {
        name: "share",
        group: "Side by side",
        what: "How a whole splits up, as one bar with its numbers below.",
        fields: "A list of [name, number], two to six. Or {\"rows\": that list, \"unit\", \"title\"}.",
        example: r#"[["Asked you something", 6], ["Finished", 23], ["Nothing new", 41]]"#,
        css: &[BARS_CSS],
        js: &[],
        draw: share,
    },
];

/// The smallest width a card may have, so that `count` stand in a row on a computer.
fn least(count: Option<u64>, otherwise: u64) -> String {
    match count {
        Some(1) => "100%".to_string(),
        Some(2) => "300px".to_string(),
        Some(3) => "200px".to_string(),
        Some(_) => "150px".to_string(),
        None => format!("{otherwise}px"),
    }
}

fn cards(draw: &mut Draw, value: &Value) -> Drawn {
    let cards = list(value.get("cards").unwrap_or(value), "cards")?;
    if !(1..=12).contains(&cards.len()) {
        return Err("\"cards\" are one to twelve.".to_string());
    }
    let mut html = String::new();
    for card in cards {
        html.push_str("<div class=\"gx-card\">");
        // The title first, so that the titles of a row stand in one line with or without a tag.
        html.push_str(&format!(
            "<h3>{}</h3>",
            esc(&need(card, "title", "the card's title")?)
        ));
        if let Some(word) = field(card, "tag") {
            html.push_str(&tag(&word, field(card, "tone").as_deref())?);
        }
        for text in field_lines(card, "what") {
            html.push_str(&format!("<p>{}</p>", line(&text)));
        }
        if let Some(points) = card.get("points") {
            html.push_str(&words::bullets(draw, points)?);
        }
        html.push_str(&draw.more(card)?);
        html.push_str("</div>");
    }
    let least = least(across(value)?, if cards.len() == 2 { 280 } else { 210 });
    Ok(format!(
        "<div class=\"gx-grid gx-p-cards\" data-gx-no-pick style=\"--gx-grid-min:{least}\">{html}</div>"
    ))
}

fn columns(draw: &mut Draw, value: &Value) -> Drawn {
    let columns = list(value.get("columns").unwrap_or(value), "columns")?;
    if !(2..=4).contains(&columns.len()) {
        return Err("\"columns\" are two to four; use \"cards\" for more.".to_string());
    }
    let mut html = String::new();
    for column in columns {
        html.push_str("<div>");
        if let Some(name) = field(column, "name") {
            html.push_str(&format!("<b>{}</b>", esc(&name)));
        }
        html.push_str(
            &draw.parts(
                column
                    .get("parts")
                    .ok_or("\"parts\" is missing: what stands in the column.")?,
            )?,
        );
        html.push_str("</div>");
    }
    let least = least(across(value)?, if columns.len() == 2 { 260 } else { 190 });
    Ok(format!(
        "<div class=\"gx-grid gx-p-columns\" data-gx-no-pick style=\"--gx-grid-min:{least}\">{html}</div>"
    ))
}

/// One row of a graph: its name and its numbers, none below zero.
fn row(row: &Value, count: usize) -> Result<(String, Vec<f64>), String> {
    let wrong = || {
        format!(
            "\"rows\": each one is [name, {}], and no number is below zero.",
            vec!["number"; count].join(", ")
        )
    };
    let cells = row
        .as_array()
        .filter(|cells| cells.len() == count + 1)
        .ok_or_else(wrong)?;
    let name = word(&cells[0]).ok_or_else(wrong)?;
    let numbers = cells[1..]
        .iter()
        .map(|cell| cell.as_f64().filter(|number| *number >= 0.0))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(wrong)?;
    Ok((name, numbers))
}

/// `1234.5` as `1,234.5`, with its unit as the agent wrote it: it still needs `esc` or `attr`.
fn number(value: f64, unit: &str) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let text = rounded.to_string();
    let (whole, rest) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if !rest.is_empty() {
        out.push('.');
        out.push_str(rest);
    }
    if !unit.is_empty() {
        out.push(' ');
        out.push_str(unit);
    }
    out
}

fn percent(part: f64, whole: f64) -> String {
    format!(
        "{:.2}",
        if whole > 0.0 {
            part * 100.0 / whole
        } else {
            0.0
        }
    )
}

fn title(value: &Value) -> String {
    field(value, "title")
        .map(|title| format!("<b class=\"gx-bars-title\">{}</b>", esc(&title)))
        .unwrap_or_default()
}

fn amounts(_: &mut Draw, value: &Value) -> Drawn {
    let rows = list(value.get("rows").unwrap_or(value), "rows")?;
    let series = field_lines(value, "series");
    if series.len() > 4 {
        return Err(
            "\"series\" holds four at most, or nobody can tell the colours apart.".to_string(),
        );
    }
    let unit = field(value, "unit").unwrap_or_default();
    let stacked = flag(value, "stacked");
    let rows = rows
        .iter()
        .map(|one| row(one, series.len().max(1)))
        .collect::<Result<Vec<_>, _>>()?;
    let most = rows
        .iter()
        .map(|(_, numbers)| {
            if stacked {
                numbers.iter().sum::<f64>()
            } else {
                numbers.iter().copied().fold(0.0, f64::max)
            }
        })
        .fold(0.0, f64::max);
    let mut html = String::new();
    for (name, numbers) in &rows {
        let sum = esc(&number(numbers.iter().sum(), &unit));
        let one = numbers.len() == 1;
        html.push_str(&format!(
            "<div class=\"gx-bars-row\"><span>{}</span>",
            esc(name)
        ));
        if one || stacked {
            html.push_str(&format!("<b>{sum}</b><i class=\"gx-bars-line\">"));
            for (at, amount) in numbers.iter().enumerate() {
                html.push_str(&format!(
                    "<i data-c=\"{}\" style=\"width:{}%\" title=\"{}\"></i>",
                    at + 1,
                    percent(*amount, most),
                    attr_of(&series, at, *amount, &unit)
                ));
            }
            html.push_str("</i>");
        } else {
            for (at, amount) in numbers.iter().enumerate() {
                html.push_str(&format!(
                    "<i class=\"gx-bars-line\"><i data-c=\"{}\" style=\"width:{}%\"></i></i><small>{}</small>",
                    at + 1,
                    percent(*amount, most),
                    esc(&number(*amount, &unit))
                ));
            }
        }
        html.push_str("</div>");
    }
    let key = series
        .iter()
        .enumerate()
        .map(|(at, name)| format!("<span data-c=\"{}\">{}</span>", at + 1, esc(name)))
        .collect::<String>();
    let key = if key.is_empty() {
        key
    } else {
        format!("<div class=\"gx-bars-key\">{key}</div>")
    };
    Ok(format!(
        "<div class=\"gx-bars\" data-gx-no-pick>{}{key}{html}</div>",
        title(value)
    ))
}

fn attr_of(series: &[String], at: usize, amount: f64, unit: &str) -> String {
    let name = series.get(at).map(String::as_str).unwrap_or_default();
    super::attr(format!("{name} {}", number(amount, unit)).trim())
}

fn share(_: &mut Draw, value: &Value) -> Drawn {
    let rows = list(value.get("rows").unwrap_or(value), "rows")?;
    if !(2..=6).contains(&rows.len()) {
        return Err("\"share\" splits a whole into two to six.".to_string());
    }
    let unit = field(value, "unit").unwrap_or_default();
    let rows = rows
        .iter()
        .map(|one| row(one, 1))
        .collect::<Result<Vec<_>, _>>()?;
    let whole: f64 = rows.iter().map(|(_, numbers)| numbers[0]).sum();
    let (mut line, mut key) = (String::new(), String::new());
    for (at, (name, numbers)) in rows.iter().enumerate() {
        line.push_str(&format!(
            "<i data-c=\"{}\" style=\"width:{}%\"></i>",
            at + 1,
            percent(numbers[0], whole)
        ));
        key.push_str(&format!(
            "<span data-c=\"{}\"><b>{}</b> {}</span>",
            at + 1,
            esc(&number(numbers[0], &unit)),
            esc(name)
        ));
    }
    Ok(format!(
        "<div class=\"gx-bars\" data-gx-no-pick>{}<i class=\"gx-bars-line gx-bars-whole\">{line}</i><div class=\"gx-bars-key\">{key}</div></div>",
        title(value)
    ))
}
