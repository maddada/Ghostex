//! `ghostex visual build <spec.json>`: writes a Live page from a short spec instead of hand-written
//! HTML. The agent says what the page holds (its title, a summary, and per section the options with
//! each one's picture, trade-off and numbers, which one it recommends, and the question), and the
//! builder writes the markup the guide teaches: one `.gx-options` row of tied cards with Pick
//! buttons, a Recommended ribbon, the `<gx-question>` right under its cards with a matching
//! `<gx-choice>` per card, all in the page's column. Report sections (text, cards, a picture) need
//! no question; a page with no question at all is a `<gx-page>`.
//!
//! CDXC:SessionChat 2026-12-06 DECISION:
//! User picked "Built-in builder + stricter checker" (Q641) after a page asked A/B choices as a bare radio list under one stacked picture: agents give a small structured spec and Ghostex builds the page, used by default for option comparisons and reports and taught in `ghostex visual guide pages`; hand-written pages still pass the stricter Pick check (visual_page_check.rs `pick_findings`).
//! SEE-ALSO: server/src/ghostex_cli/visual_guide.md ("Build the page from a spec", the markup this writes), server/src/visual_pages/kit.rs (what makes the Pick buttons and the ribbon).

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::ghostex_cli::rpc::{CliError, CliResult};
use crate::visual_pages::{inline_markdown, render_status_page, StatusPage};

const BUILD_HELP: &str = "Usage: ghostex visual build <spec.json> [--out page.html]
       ghostex visual build --example [status]

Writes a Live page from a short JSON spec: option cards with Pick buttons, a
Recommended ribbon, each question right under its cards, report text and cards.
Then check it and publish it:

  ghostex visual check page.html
  ghostex show page.html

--out      Where to write the page (default: the spec's path with .html).
--example  Prints an example spec to start from (`--example status` for a status
           page: title, summary, chips, bullets, left and details, no sections).

Pictures are paths to image files (relative to the spec's folder, or absolute),
or `html` with a small mockup of your own. Run `ghostex visual guide pages` for
the spec's fields.";

const EXAMPLE_SPEC: &str = r#"{
  "title": "Sidebar: where the pin button goes",
  "area": "Sidebar",
  "summary": "Two places for the pin button, then what is already done.",
  "facts": ["2 decisions", "Old phones keep working"],
  "submit": "Send decisions",
  "sections": [
    {
      "heading": "1. Where the pin goes",
      "text": "Today the pin hides under the row's menu.",
      "question": "Where should the pin button go?",
      "options": [
        {
          "title": "On the row",
          "value": "row",
          "picture": "shots/pin-row.png",
          "summary": "A pin icon at the end of every row, shown on hover.",
          "pros": "One click, right where the reader looks.",
          "cons": "One more icon on busy rows.",
          "stats": [["Work", "S"], ["Phones", "Same"]],
          "recommended": true
        },
        {
          "title": "In the header",
          "value": "header",
          "html": "<div style=\"padding:12px;border:1px solid var(--gx-line);border-radius:10px\">Header mockup</div>",
          "summary": "One pin button for the selected row.",
          "pros": "Rows stay quiet.",
          "cons": "Two clicks: select, then pin.",
          "stats": [["Work", "M"], ["Phones", "Same"]]
        }
      ]
    },
    {
      "heading": "Already done",
      "cards": [
        { "label": "Shipped", "title": "Pinned rows stay on top", "text": "Pinned rows now keep their place after a restart." }
      ]
    }
  ]
}
"#;

const STATUS_EXAMPLE_SPEC: &str = r#"{
  "title": "Work items fixes are on main",
  "area": "Work items",
  "summary": "All four fixes are merged.",
  "chips": ["Merged", "4 PRs", "Nothing needs you"],
  "bullets": [
    "A crashed thread frees its work item right away ([#1315](https://github.com/maddada/Ghostex/pull/1315))",
    "Coordinators get a \"what can move now\" list ([#1317](https://github.com/maddada/Ghostex/pull/1317))",
    "Leftover test sessions are listed ([#1314](https://github.com/maddada/Ghostex/pull/1314))"
  ],
  "left": "A run on macOS and Windows. Only Linux has built it so far.",
  "details": "The full report, in Markdown. It stays folded under Details."
}
"#;

pub(crate) fn build_command(args: &[String]) -> CliResult<()> {
    let mut spec_path: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" | "help" => {
                println!("{BUILD_HELP}");
                return Ok(());
            }
            "--example" => {
                if args.get(index + 1).map(String::as_str) == Some("status") {
                    print!("{STATUS_EXAMPLE_SPEC}");
                } else {
                    print!("{EXAMPLE_SPEC}");
                }
                return Ok(());
            }
            "--out" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| CliError::Other("--out needs a file.".to_string()))?;
                out = Some(PathBuf::from(value));
                index += 1;
            }
            flag if flag.starts_with("--") => {
                return Err(CliError::Other(format!(
                    "Unknown option {flag}.\n\n{BUILD_HELP}"
                )));
            }
            path => {
                if spec_path.replace(PathBuf::from(path)).is_some() {
                    return Err(CliError::Other(
                        "visual build takes one spec file.".to_string(),
                    ));
                }
            }
        }
        index += 1;
    }
    let Some(spec_path) = spec_path else {
        println!("{BUILD_HELP}");
        return Ok(());
    };
    let text = fs::read_to_string(&spec_path).map_err(|error| {
        CliError::Other(format!("Could not read {}: {error}", spec_path.display()))
    })?;
    let spec: Value = serde_json::from_str(&text).map_err(|error| {
        CliError::Other(format!(
            "{} is not valid JSON: {error}. Run `ghostex visual build --example` for the shape.",
            spec_path.display()
        ))
    })?;
    let folder = spec_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let folder = fs::canonicalize(if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        &folder
    })
    .unwrap_or(folder);
    let html = build_page(&spec, &folder).map_err(CliError::Other)?;
    let out = out.unwrap_or_else(|| spec_path.with_extension("html"));
    fs::write(&out, html)
        .map_err(|error| CliError::Other(format!("Could not write {}: {error}", out.display())))?;
    println!("Wrote {}", out.display());
    println!(
        "Next: ghostex visual check {0}, then ghostex show {0}",
        shell_word(&out.display().to_string())
    );
    Ok(())
}

fn shell_word(text: &str) -> String {
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// The page for `spec`; `folder` resolves relative picture paths. An error names the field to fix.
pub(crate) fn build_page(spec: &Value, folder: &Path) -> Result<String, String> {
    let title = text(spec, "title").ok_or_else(|| {
        "The spec needs a \"title\": what the page asks or shows, such as \"Sidebar: where the pin button goes\".".to_string()
    })?;
    let sections = spec
        .get("sections")
        .and_then(Value::as_array)
        .filter(|sections| !sections.is_empty());
    let Some(sections) = sections else {
        return build_status_page(spec, title);
    };
    let mut body = String::new();
    let mut asks = false;
    let mut names: Vec<String> = Vec::new();
    for (at, section) in sections.iter().enumerate() {
        let (html, asked) = build_section(section, at + 1, folder, &mut names)?;
        asks |= asked;
        body.push_str(&html);
    }
    let container = if asks {
        let submit = text(spec, "submit").unwrap_or("Send answers");
        format!("<gx-questions submit=\"{}\">", attr(submit))
    } else {
        "<gx-page>".to_string()
    };
    let mut header = String::from("  <header>\n");
    if let Some(area) = text(spec, "area") {
        header.push_str(&format!(
            "    <span class=\"gx-eyebrow\">{}</span>\n",
            esc(area)
        ));
    }
    header.push_str(&format!("    <h1>{}</h1>\n", esc(title)));
    if let Some(summary) = text(spec, "summary") {
        header.push_str(&format!("    <p class=\"gx-lede\">{}</p>\n", esc(summary)));
    }
    let mut facts = strings(spec, "facts");
    facts.extend(strings(spec, "chips"));
    if !facts.is_empty() {
        header.push_str("    <div class=\"gx-chips\">");
        for fact in facts {
            header.push_str(&format!("<span class=\"gx-chip\">{}</span>", esc(&fact)));
        }
        header.push_str("</div>\n");
    }
    header.push_str("  </header>\n");
    Ok(format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
<meta name=\"generator\" content=\"ghostex visual build\">
<title>{title}</title>
<style>
  /* Built by `ghostex visual build`: an option's numbers sit at the bottom of its card. */
  .gx-options > section {{ display: flex; flex-direction: column; gap: 10px; }}
  .gx-options > section > .gx-stats {{ margin-top: auto; }}
  .gx-options > section > ul {{ margin: 0; padding-left: 18px; font-size: 13.5px; }}
</style>
</head>
<body>
{container}
{header}{body}{close}
</body>
</html>
",
        title = esc(title),
        close = if asks {
            "</gx-questions>"
        } else {
            "</gx-page>"
        },
    ))
}

/// A status page (a report that asks nothing, layout B): the title, `area`, `summary` (the lede),
/// `chips` (or `facts`), two to four `bullets`, `left` (what is left, only when something is) and
/// `details` (the full report in Markdown, under a closed Details fold).
fn build_status_page(spec: &Value, title: &str) -> Result<String, String> {
    let bullets = strings(spec, "bullets");
    let summary = text(spec, "summary");
    if bullets.is_empty() && summary.is_none() {
        return Err("The spec needs \"sections\" (a page that compares or asks), or for a status page a \"summary\" and two to four \"bullets\". Run `ghostex visual build --example status` for the shape.".to_string());
    }
    let mut chips = strings(spec, "chips");
    chips.extend(strings(spec, "facts"));
    Ok(render_status_page(&StatusPage {
        eyebrow: text(spec, "area").map(str::to_string),
        title: title.to_string(),
        lede: summary.map(str::to_string),
        chips,
        bullets,
        left: strings(spec, "left"),
        details: strings(spec, "details")
            .into_iter()
            .reduce(|all, part| format!("{all}\n\n{part}")),
        generator: Some("ghostex visual build".to_string()),
    }))
}

/// One section: its heading and text, a picture, cards, bullets, then the options and their
/// question (or a question with plain choices, or a text box). Returns whether it asks.
fn build_section(
    section: &Value,
    number: usize,
    folder: &Path,
    names: &mut Vec<String>,
) -> Result<(String, bool), String> {
    let mut html = String::new();
    if let Some(heading) = text(section, "heading") {
        html.push_str(&format!("\n  <h2>{}</h2>\n", esc(heading)));
    }
    for paragraph in paragraphs(section, "text") {
        html.push_str(&format!("  <p>{}</p>\n", esc(&paragraph)));
    }
    if let Some(picture) = picture(section, folder) {
        html.push_str("  <figure class=\"gx-figure\">");
        html.push_str(&picture);
        if let Some(caption) = text(section, "caption") {
            html.push_str(&format!("<figcaption>{}</figcaption>", esc(caption)));
        }
        html.push_str("</figure>\n");
    }
    let bullets = strings(section, "bullets");
    if !bullets.is_empty() {
        html.push_str("  <ul>");
        for bullet in bullets {
            html.push_str(&format!("<li>{}</li>", inline_markdown(&bullet)));
        }
        html.push_str("</ul>\n");
    }
    if let Some(cards) = section.get("cards").and_then(Value::as_array) {
        html.push_str("  <div class=\"gx-grid\">\n");
        for card in cards {
            html.push_str("    <div class=\"gx-card\">");
            if let Some(label) = text(card, "label") {
                html.push_str(&format!("<small>{}</small>", esc(label)));
            }
            if let Some(title) = text(card, "title") {
                html.push_str(&format!("<h3>{}</h3>", esc(title)));
            }
            for paragraph in paragraphs(card, "text") {
                html.push_str(&format!("<p>{}</p>", esc(&paragraph)));
            }
            html.push_str("</div>\n");
        }
        html.push_str("  </div>\n");
    }
    let Some(question) = text(section, "question") else {
        if section.get("options").is_some() || section.get("choices").is_some() {
            return Err(format!(
                "Section {number} has options but no \"question\": add the question the reader answers under them."
            ));
        }
        return Ok((html, false));
    };
    let name = text(section, "name").unwrap_or(question).to_string();
    if names.contains(&name) {
        return Err(format!(
            "Section {number} asks \"{name}\" again: give each question its own text, or a \"name\"."
        ));
    }
    names.push(name.clone());
    let mut question_tag = format!(
        "  <gx-question name=\"{}\" title=\"{}\"",
        attr(&name),
        attr(question)
    );
    if let Some(tag) = text(section, "tag") {
        question_tag.push_str(&format!(" tag=\"{}\"", attr(tag)));
    }
    if section.get("multiple").and_then(Value::as_bool) == Some(true) {
        question_tag.push_str(" multiple");
    }
    let note = text(section, "note")
        .map(|note| format!("\n    <p>{}</p>", esc(note)))
        .unwrap_or_default();
    if section.get("type").and_then(Value::as_str) == Some("text") {
        html.push_str(&format!(
            "{question_tag} type=\"text\">{note}\n  </gx-question>\n"
        ));
        return Ok((html, true));
    }
    let (items, cards) = match (
        section.get("options").and_then(Value::as_array),
        section.get("choices").and_then(Value::as_array),
    ) {
        (Some(options), None) => (options, true),
        (None, Some(choices)) => (choices, false),
        (Some(_), Some(_)) => {
            return Err(format!(
                "Section {number} has both \"options\" and \"choices\": use \"options\" for choices with pictures, \"choices\" for plain ones."
            ));
        }
        (None, None) => {
            return Err(format!(
                "Section {number} asks \"{question}\" but has no \"options\" or \"choices\" (or \"type\": \"text\" for a text box)."
            ));
        }
    };
    if items.len() < 2 {
        return Err(format!(
            "Section {number} needs at least two options or choices to pick from."
        ));
    }
    let mut values: Vec<String> = Vec::new();
    let mut choices = String::new();
    let mut row = String::new();
    for (at, item) in items.iter().enumerate() {
        let letter = (b'A' + (at as u8).min(25)) as char;
        let title = text(item, "title")
            .ok_or_else(|| format!("Option {} of section {number} needs a \"title\".", at + 1))?;
        let shown = lettered(letter, title);
        let value = text(item, "value")
            .map(str::to_string)
            .unwrap_or_else(|| slug(title));
        if values.contains(&value) {
            return Err(format!(
                "Section {number} has two options with the value \"{value}\": give each its own \"value\"."
            ));
        }
        values.push(value.clone());
        let recommended = item.get("recommended").and_then(Value::as_bool) == Some(true);
        let small = text(item, "choice")
            .or_else(|| text(item, "summary"))
            .map(|small| format!("<small>{}</small>", esc(small)))
            .unwrap_or_default();
        choices.push_str(&format!(
            "\n    <gx-choice value=\"{}\"{}>{}{small}</gx-choice>",
            attr(&value),
            if recommended { " recommended" } else { "" },
            esc(&shown),
        ));
        if !cards {
            continue;
        }
        row.push_str(&format!(
            "      <section data-question=\"{}\" data-choice=\"{}\">\n",
            attr(&name),
            attr(&value)
        ));
        if recommended {
            row.push_str("        <span class=\"gx-ribbon\">Recommended</span>\n");
        }
        row.push_str(&format!("        <h3>{}</h3>\n", esc(&shown)));
        if let Some(summary) = text(item, "summary") {
            row.push_str(&format!("        <p>{}</p>\n", esc(summary)));
        }
        if let Some(picture) = picture(item, folder) {
            row.push_str(&format!(
                "        <figure class=\"gx-figure\">{picture}</figure>\n"
            ));
        }
        let pros = strings(item, "pros");
        let cons = strings(item, "cons");
        if !pros.is_empty() || !cons.is_empty() {
            row.push_str("        <ul>");
            for pro in pros {
                row.push_str(&format!("<li><b>Good:</b> {}</li>", esc(&pro)));
            }
            for con in cons {
                row.push_str(&format!("<li><b>Costs:</b> {}</li>", esc(&con)));
            }
            row.push_str("</ul>\n");
        }
        let stats = stats(item);
        if !stats.is_empty() {
            row.push_str("        <div class=\"gx-stats\">");
            for (label, value) in stats {
                row.push_str(&format!(
                    "<div class=\"gx-stat\"><small>{}</small><b>{}</b></div>",
                    esc(&label),
                    esc(&value)
                ));
            }
            row.push_str("</div>\n");
        }
        row.push_str("      </section>\n");
    }
    if cards {
        html.push_str("  <gx-wide><div class=\"gx-options\">\n");
        html.push_str(&row);
        html.push_str("  </div></gx-wide>\n");
    }
    html.push_str(&format!(
        "{question_tag}>{note}{choices}\n  </gx-question>\n"
    ));
    Ok((html, true))
}

/// `title` with its choice letter in front, unless it already starts with one ("A. Tabs").
fn lettered(letter: char, title: &str) -> String {
    let mut chars = title.chars();
    let starts = chars
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case(&letter))
        && matches!(chars.next(), Some('.' | ')' | ':'));
    if starts {
        title.to_string()
    } else {
        format!("{letter}. {title}")
    }
}

/// A choice value from its title: lower case words joined by dashes.
fn slug(title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        title.trim().to_string()
    } else {
        words.join("-")
    }
}

/// The picture of a section or an option: an image file (`picture`, with `alt`) or a mockup of the
/// author's own (`html`, drawn in a `.gx-frame`).
fn picture(item: &Value, folder: &Path) -> Option<String> {
    if let Some(path) = text(item, "picture") {
        let src = if path.starts_with("https://") || path.starts_with("data:") {
            path.to_string()
        } else {
            let file = Path::new(path);
            if file.is_absolute() {
                path.to_string()
            } else {
                folder.join(file).display().to_string()
            }
        };
        let alt = text(item, "alt")
            .or_else(|| text(item, "title"))
            .unwrap_or_default();
        return Some(format!(
            "<img src=\"{}\" alt=\"{}\">",
            attr(&src),
            attr(alt)
        ));
    }
    text(item, "html").map(|html| format!("<div class=\"gx-frame\">{html}</div>"))
}

/// An option's numbers, in order: `[["Work", "S"], …]`, `[{"label": "Work", "value": "S"}, …]` or
/// an object (whose keys come out sorted).
fn stats(item: &Value) -> Vec<(String, String)> {
    let shown = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(if *flag { "Yes" } else { "No" }.to_string()),
        _ => None,
    };
    match item.get("stats") {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| match row {
                Value::Array(pair) if pair.len() == 2 => Some((shown(&pair[0])?, shown(&pair[1])?)),
                Value::Object(_) => Some((shown(row.get("label")?)?, shown(row.get("value")?)?)),
                _ => None,
            })
            .collect(),
        Some(Value::Object(map)) => map
            .iter()
            .filter_map(|(label, value)| Some((label.clone(), shown(value)?)))
            .collect(),
        _ => Vec::new(),
    }
}

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// A string or a list of strings.
fn strings(item: &Value, key: &str) -> Vec<String> {
    match item.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => vec![text.trim().to_string()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Paragraphs: a list of strings, or one string split at blank lines.
fn paragraphs(item: &Value, key: &str) -> Vec<String> {
    strings(item, key)
        .into_iter()
        .flat_map(|text| {
            text.split("\n\n")
                .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn attr(text: &str) -> String {
    esc(text).replace('"', "&quot;")
}
