//! Facts: tables, numbers, comparisons, graphs, checklists, time lines, code changes and links.

use serde_json::{json, Value};

use super::{
    attr, esc, field, field_lines, line, list, need, rows_of, script_json, tag, word, Draw, Drawn,
    Part, TAG_CSS, THUMB_CSS, THUMB_JS,
};

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "table",
        group: "Facts",
        what: "Rows and columns to look things up in.",
        fields: "\"columns\" (a list of texts) and \"rows\" (a list of lists, as long as the columns; Markdown). A cell can be {\"text\", \"tone\"}: a word in a frame, coloured by its tone \"good\", \"warn\" or \"bad\".",
        example: r#"{"columns": ["Phone", "Before", "Now"], "rows": [["Pixel 11", {"text": "Lost the text", "tone": "bad"}, "Keeps it"], ["iPhone 18", "Kept it", "Keeps it"]]}"#,
        css: &[include_str!("look/table.css"), TAG_CSS],
        js: &[],
        draw: table,
    },
    Part {
        name: "numbers",
        group: "Facts",
        what: "Two to six figures side by side.",
        fields: "A list of [label, value], or of {\"label\", \"value\", \"note\" (a small line below)}. Keep a value to one to three words.",
        example: r#"[["Notes checked", "1,240"], ["Lost before", "38"], ["Lost now", "0"]]"#,
        css: &[include_str!("look/numbers.css")],
        js: &[],
        draw: numbers,
    },
    Part {
        name: "comparison",
        group: "Facts",
        what: "Two to four things compared row by row. On a phone each one gets its own block.",
        fields: "\"columns\" (the things), \"rows\" (a list of [what is compared, [one text for each column]], a cell as in \"table\") and \"best\" (the name of the column you recommend).",
        example: r#"{"columns": ["This computer", "Online", "Both"], "best": "Both", "rows": [["Price a month", ["Nothing", "3 €", "3 €"]], ["If the computer breaks", ["Lost", "Safe", "Safe"]]]}"#,
        css: &[include_str!("look/comparison.css"), TAG_CSS],
        js: &[],
        draw: comparison,
    },
    Part {
        name: "graph",
        group: "Facts",
        what: "Bars or lines from your numbers. More points than fit scroll sideways on a phone.",
        fields: "\"kind\" (\"bars\" or \"line\"), \"title\", \"x\" (the names along the bottom), \"series\" (one to three {\"name\", \"values\"}, a number for each x, none below zero), \"unit\" and \"along\" (what x is, such as \"Day\").\nEverything on one scale: two graphs for two units. Any other kind of graph is a drawing of your own: put it in a \"canvas\", where it scrolls too.",
        example: r#"{"kind": "bars", "title": "Notes a day", "along": "Day", "x": ["Mon", "Tue", "Wed"], "series": [{"name": "Phone", "values": [12, 30, 22]}, {"name": "Computer", "values": [4, 21, 14]}]}"#,
        css: &[include_str!("look/graph.css"), THUMB_CSS],
        js: &[THUMB_JS, include_str!("look/graph.js")],
        draw: graph,
    },
    Part {
        name: "checklist",
        group: "Facts",
        what: "What is done, what runs now and what is left, with a bar on top.",
        fields: "A list of {\"text\", \"is\" (\"done\", \"now\" or nothing), \"note\" (a time or a few words)}.",
        example: r#"[{"text": "Find the cause", "is": "done", "note": "08:10"}, {"text": "Try it on two phones", "is": "now"}, {"text": "Merge it"}]"#,
        css: &[include_str!("look/checklist.css")],
        js: &[],
        draw: checklist,
    },
    Part {
        name: "timeline",
        group: "Facts",
        what: "What happened when, from top to bottom.",
        fields: "A list of [time, text]. Keep a time short: \"08:10\", \"3 May\".",
        example: r#"[["02:54", "**Lena writes** that a note is gone"], ["08:40", "**The repair is ready** to try"]]"#,
        css: &[include_str!("look/timeline.css")],
        js: &[],
        draw: timeline,
    },
    Part {
        name: "code_change",
        group: "Facts",
        what: "Lines that go and lines that come, for a reader who knows code.",
        fields: "\"file\" and \"lines\" (a list of texts, or one text with line breaks: \"-\" in front of a line that goes, \"+\" in front of one that comes, a space before the others).",
        example: r#"{"file": "notes/editor.ts", "lines": [" function onTurn() {", "-  draw();", "+  keepText(note.text);", "+  draw();", " }"]}"#,
        css: &[include_str!("look/code_change.css"), THUMB_CSS],
        js: &[THUMB_JS],
        draw: code_change,
    },
    Part {
        name: "links",
        group: "Facts",
        what: "Pages, pull requests and files to open, with a line on each.",
        fields: "A list of {\"text\", \"to\" (https address), \"note\"}.",
        example: r#"[{"text": "Keep the text when the phone turns", "to": "https://github.com/maddada/Ghostex/pulls", "note": "Pull request, tests passed"}]"#,
        css: &[include_str!("look/links.css")],
        js: &[],
        draw: links,
    },
    Part {
        name: "pull_request",
        group: "Facts",
        what: "One pull request and where it stands.",
        fields: "\"title\", \"to\" (its address) and \"state\" (a list of a few words).",
        example: r#"{"title": "Keep the text when the phone turns", "to": "https://github.com/maddada/Ghostex/pulls", "state": ["Tests passed", "4 files", "Ready to merge"]}"#,
        css: &[include_str!("look/pull_request.css")],
        js: &[],
        draw: pull_request,
    },
];

fn cells(row: &Value, columns: usize, part: &str) -> Result<Vec<String>, String> {
    let row = row
        .as_array()
        .filter(|row| row.len() == columns)
        .ok_or_else(|| {
            format!("\"rows\" of the {part}: each row needs {columns} texts, one for each column.")
        })?;
    row.iter()
        .map(|cell| match cell {
            Value::Object(_) => tag(
                &need(cell, "text", "the words in the cell")?,
                field(cell, "tone").as_deref(),
            ),
            _ => Ok(word(cell).map(|text| line(&text)).unwrap_or_default()),
        })
        .collect()
}

fn table(_: &mut Draw, value: &Value) -> Drawn {
    let columns = field_lines(value, "columns");
    if columns.is_empty() {
        return Err("\"columns\" is missing: the names of the columns.".to_string());
    }
    let mut html = String::from("<table class=\"gx-p-table\"><thead><tr>");
    for column in &columns {
        html.push_str(&format!("<th>{}</th>", line(column)));
    }
    html.push_str("</tr></thead><tbody>");
    for row in list(value.get("rows").unwrap_or(&Value::Null), "rows")? {
        html.push_str("<tr>");
        for cell in cells(row, columns.len(), "table")? {
            html.push_str(&format!("<td>{cell}</td>"));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    Ok(html)
}

fn numbers(_: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    for one in list(value, "numbers")? {
        let (label, number, note) = match one.as_array() {
            Some(pair) if pair.len() == 2 => (word(&pair[0]), word(&pair[1]), None),
            Some(_) => return Err("\"numbers\": each entry is [label, value].".to_string()),
            None => (field(one, "label"), field(one, "value"), field(one, "note")),
        };
        let (Some(label), Some(number)) = (label, number) else {
            return Err("\"numbers\": each entry needs a label and a value.".to_string());
        };
        html.push_str(&format!(
            "<div class=\"gx-stat\"><small>{}</small><b>{}</b>{}</div>",
            esc(&label),
            esc(&number),
            note.map(|note| format!("<span class=\"gx-p-aside\">{}</span>", esc(&note)))
                .unwrap_or_default()
        ));
    }
    Ok(format!(
        "<div class=\"gx-stats\" style=\"--gx-stat-min:130px\">{html}</div>"
    ))
}

/// Each cell carries the order a phone shows it in: there the columns stand one under the other,
/// each with its own row names.
fn comparison(_: &mut Draw, value: &Value) -> Drawn {
    let columns = field_lines(value, "columns");
    if !(2..=4).contains(&columns.len()) {
        return Err("\"columns\" needs two to four things to compare.".to_string());
    }
    let best = match field(value, "best") {
        Some(best) => Some(
            columns
                .iter()
                .position(|column| *column == best)
                .ok_or("\"best\" is the name of one of the columns.")?,
        ),
        None => None,
    };
    let rows = list(value.get("rows").unwrap_or(&Value::Null), "rows")?;
    let span = rows.len() + 1;
    let marked = |at: usize| if best == Some(at) { " best" } else { "" };
    let mut html = String::from("<div class=\"h e\"></div>");
    for (at, column) in columns.iter().enumerate() {
        html.push_str(&format!(
            "<div class=\"c h{}\" style=\"--o:{}\">{}{}</div>",
            marked(at),
            at * span,
            esc(column),
            if best == Some(at) {
                "<small>Recommended</small>"
            } else {
                ""
            }
        ));
    }
    for (number, row) in rows.iter().enumerate() {
        let (Some(name), Some(texts)) = (row.get(0).and_then(word), row.get(1)) else {
            return Err(
                "\"rows\" is a list of [what is compared, [one text for each column]].".to_string(),
            );
        };
        html.push_str(&format!("<div class=\"l r\">{}</div>", esc(&name)));
        for (at, cell) in cells(texts, columns.len(), "comparison")?
            .iter()
            .enumerate()
        {
            html.push_str(&format!(
                "<div class=\"c r{}{}\" style=\"--o:{}\"><i>{}</i><span>{cell}</span></div>",
                marked(at),
                if number + 2 == span { " z" } else { "" },
                at * span + number + 1,
                esc(&name),
            ));
        }
    }
    Ok(format!(
        "<div class=\"gx-p-box\"><div class=\"gx-p-compare\" style=\"--n:{}\">{html}</div></div>",
        columns.len()
    ))
}

fn graph(_: &mut Draw, value: &Value) -> Drawn {
    let kind = field(value, "kind").unwrap_or_else(|| "bars".to_string());
    if !matches!(kind.as_str(), "bars" | "line") {
        return Err(
            "\"kind\" is \"bars\" or \"line\"; draw any other graph in a \"canvas\".".to_string(),
        );
    }
    let x = field_lines(value, "x");
    if x.is_empty() {
        return Err(
            "\"x\" is missing: the names along the bottom, one for each value.".to_string(),
        );
    }
    let series = list(value.get("series").unwrap_or(&Value::Null), "series")?;
    if series.len() > 3 {
        return Err("\"series\" holds three at most, or nobody can tell the colours apart. Make a second graph.".to_string());
    }
    let mut drawn = Vec::new();
    for one in series {
        let name = field(one, "name").unwrap_or_default();
        if name.is_empty() && series.len() > 1 {
            return Err("\"series\": each one needs a \"name\".".to_string());
        }
        let values = one
            .get("values")
            .and_then(Value::as_array)
            .and_then(|values| values.iter().map(Value::as_f64).collect::<Option<Vec<_>>>())
            .filter(|values| values.len() == x.len())
            .ok_or_else(|| {
                format!(
                    "\"values\" of \"{name}\": {} numbers, one for each x.",
                    x.len()
                )
            })?;
        if values.iter().any(|value| *value < 0.0) {
            return Err(
                "\"values\" can't be below zero here; draw such a graph in a \"canvas\"."
                    .to_string(),
            );
        }
        drawn.push(json!({ "name": name, "values": one["values"] }));
    }
    let data = json!({
        "kind": kind,
        "dense": x.len() > 40,
        "title": field(value, "title").unwrap_or_default(),
        "along": field(value, "along").unwrap_or_default(),
        "unit": field(value, "unit").unwrap_or_default(),
        "x": x,
        "series": drawn,
    });
    Ok(format!(
        "<div class=\"gx-graph\" data-gx-no-pick><script type=\"application/json\">{}</script></div>",
        script_json(&data)
    ))
}

fn checklist(_: &mut Draw, value: &Value) -> Drawn {
    let steps = list(value, "checklist")?;
    let mut done = 0;
    let mut html = String::new();
    for step in steps {
        let text = word(step).map_or_else(|| need(step, "text", "what there is to do"), Ok)?;
        let is = match field(step, "is").as_deref() {
            None => "",
            Some("done") => {
                done += 1;
                " data-is=\"done\""
            }
            Some("now") => " data-is=\"now\"",
            Some(_) => {
                return Err(
                    "\"is\" is \"done\" or \"now\"; leave it out for what is left.".to_string(),
                )
            }
        };
        let note = field(step, "note")
            .map(|note| format!("<small>{}</small>", esc(&note)))
            .unwrap_or_default();
        html.push_str(&format!("<li{is}><span>{}</span>{note}</li>", line(&text)));
    }
    Ok(format!(
        "<div class=\"gx-checklist\"><div class=\"gx-progress\" style=\"--p:{}%\" role=\"img\" aria-label=\"{done} of {} done\"><i></i></div><ul class=\"gx-todo\">{html}</ul></div>",
        done * 100 / steps.len(),
        steps.len()
    ))
}

fn timeline(_: &mut Draw, value: &Value) -> Drawn {
    let rows = rows_of::<2>(value, "timeline")?;
    Ok(format!(
        "<ol class=\"gx-timeline\">{}</ol>",
        rows.iter()
            .map(|[time, text]| format!(
                "<li><time>{}</time><span>{}</span></li>",
                esc(time),
                line(text)
            ))
            .collect::<String>()
    ))
}

fn code_change(_: &mut Draw, value: &Value) -> Drawn {
    let written = match value.get("lines") {
        Some(Value::String(text)) => text.lines().map(str::to_string).collect(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|line| line.as_str().map(str::to_string))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    if written.is_empty() {
        return Err("\"lines\" is missing: the lines of the change.".to_string());
    }
    let file = field(value, "file")
        .map(|file| format!("<b>{}</b>", esc(&file)))
        .unwrap_or_default();
    let mut html = String::new();
    for text in &written {
        let (class, rest) = match text.chars().next() {
            Some('+') => (" class=\"add\"", &text[1..]),
            Some('-') => (" class=\"out\"", &text[1..]),
            Some(' ') => ("", &text[1..]),
            _ => ("", text.as_str()),
        };
        html.push_str(&format!("<code{class}>{}</code>", esc(rest)));
    }
    Ok(format!(
        "<div class=\"gx-diff\">{file}<div data-gx-hair>{html}</div></div>"
    ))
}

/// An address a reader may open: never a script, a local file or a page's own route.
fn web_address(value: &Value) -> Result<Option<String>, String> {
    match field(value, "to") {
        None => Ok(None),
        Some(to) if to.starts_with("https://") => Ok(Some(to)),
        Some(_) => Err("\"to\" is an https:// address.".to_string()),
    }
}

fn links(_: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    for link in list(value, "links")? {
        let to = web_address(link)?.ok_or("\"to\" is missing: the https:// address it opens.")?;
        let note = field(link, "note")
            .map(|note| format!("<small>{}</small>", esc(&note)))
            .unwrap_or_default();
        html.push_str(&format!(
            "<a href=\"{}\"><span>{}</span>{note}</a>",
            attr(&to),
            esc(&need(link, "text", "what the link opens")?)
        ));
    }
    Ok(format!("<div class=\"gx-links\">{html}</div>"))
}

fn pull_request(_: &mut Draw, value: &Value) -> Drawn {
    let title = esc(&need(value, "title", "the pull request's title")?);
    let title = match web_address(value)? {
        Some(to) => format!("<a href=\"{}\">{title}</a>", attr(&to)),
        None => title,
    };
    Ok(format!(
        "<div class=\"gx-p-pr\"><b>{title}</b><div class=\"gx-chips\">{}</div></div>",
        field_lines(value, "state")
            .iter()
            .map(|chip| format!("<span class=\"gx-chip\">{}</span>", esc(chip)))
            .collect::<String>()
    ))
}
