//! `ghostex visual build <spec.json>`: writes a Live page from a short spec instead of hand-written
//! HTML. The agent says what the page holds (its title, a summary, and per section the options with
//! each one's picture, trade-off and numbers, which one it recommends, and the question), and the
//! builder writes the markup the guide teaches: one `.gx-options` row of tied cards with Pick
//! buttons, a Recommended ribbon, the `<gx-question>` right under its cards with a matching
//! `<gx-choice>` per card, all in the page's column. Report sections (text, cards, a picture) need
//! no question; a page with no question at all is a `<gx-page>`.
//!
//! CDXC:SessionChat 2026-12-06 DECISION:
//! User picked "Built-in builder + stricter checker" (Q641) after a page asked A/B choices as a bare radio list under one stacked picture: agents give a small structured spec and Ghostex builds the page, used by default for option comparisons and reports and taught in `ghostex visual guide pages`; hand-written pages still pass the stricter Pick check (visual_page_check/pick_findings.rs `pick_findings`).
//! SEE-ALSO: server/src/ghostex_cli/visual_guide.md ("Build the page from a spec", the markup this writes), server/src/visual_pages/kit.rs (what makes the Pick buttons and the ribbon).

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::ghostex_cli::rpc::{CliError, CliResult};
use crate::visual_pages::{inline_markdown, render_status_page, StatusPage};

/// What every page written here has in its head.
const GENERATOR: &str = "content=\"ghostex visual build\"";

const BUILD_HELP: &str = "Usage: ghostex visual build <spec.json> [--out page.html]
       ghostex visual build --example [status]

Writes a Live page from a short JSON spec. `ghostex visual parts` lists the
ready-made parts a page can be made of (`parts`), and `ghostex show spec.json`
builds and publishes such a page in one step. The older spec has `sections`: a working example the reader tries
(`example`: its html, named screens and script), option cards with Pick buttons,
a Recommended ribbon, each question right under its cards, report text and cards.
Then publish it (`ghostex show` checks it first and says what to fix):

  ghostex show page.html

--out      Where to write the page (default: the spec's path with .html).
--example  Prints an example spec to start from (`--example status` for a status
           page: title, summary, chips, bullets and left, no sections).

Pictures are paths to image files (relative to the spec's folder, or absolute),
or `html` with a small mockup of your own. Run `ghostex visual guide pages html` for
the spec's fields.";

const EXAMPLE_SPEC: &str = r#"{
  "title": "Sidebar: what Archive does to a working chat",
  "area": "Sidebar",
  "summary": "Archive the chat that is still working, then pick how Archive should behave.",
  "facts": ["2 decisions", "Old phones keep working"],
  "sections": [
    {
      "heading": "Try Archive",
      "text": "Press Archive on the working chat. Your pick below decides what happens, and Restart puts the chat back.",
      "example": {
        "html": "<div id=\"archive-demo\"></div>",
        "screens": ["Working", "Asked first", "Archived"],
        "script": [
          "var S = { archived: false, asking: false };",
          "var box = document.getElementById('archive-demo');",
          "function button(label, act) { var b = document.createElement('button'); b.type = 'button'; b.className = 'gx-button'; b.textContent = label; b.onclick = act; return b; }",
          "function draw() {",
          "  var row = document.createElement('p');",
          "  if (S.archived) {",
          "    row.append('Fix the login bug was archived. ');",
          "    if (ghostex.picks.get('archive') === 'undo') row.append(button('Undo', function () { S.archived = false; draw(); }));",
          "  } else if (S.asking) {",
          "    row.append('Fix the login bug is still working. Archive anyway? ', button('Archive', function () { S.asking = false; S.archived = true; draw(); }), ' ', button('Cancel', function () { S.asking = false; draw(); }));",
          "  } else {",
          "    row.append('Fix the login bug \u00b7 Working ', button('Archive', function () { if (ghostex.picks.get('archive') === 'ask') S.asking = true; else S.archived = true; draw(); }));",
          "  }",
          "  box.replaceChildren(row);",
          "  ghostex.example.at(S.archived ? 'Archived' : S.asking ? 'Asked first' : 'Working');",
          "}",
          "ghostex.picks.on('archive', function () { S.asking = false; draw(); });",
          "ghostex.example.onScreen(function (name) { S.archived = name === 'Archived'; S.asking = name === 'Asked first'; draw(); });",
          "ghostex.example.onRestart(function () { S.archived = false; S.asking = false; draw(); });",
          "draw();"
        ]
      },
      "question": "What should Archive do to a chat that is still working?",
      "name": "archive",
      "options": [
        {
          "title": "Archive at once, with Undo",
          "value": "undo",
          "summary": "The chat leaves the list right away and Undo brings it back.",
          "pros": "One click.",
          "cons": "A slip needs Undo.",
          "stats": [["Work", "S"], ["Phones", "Same"]],
          "recommended": true
        },
        {
          "title": "Ask first",
          "value": "ask",
          "summary": "Archive asks before it stops a chat that is working.",
          "pros": "No surprises.",
          "cons": "Two clicks every time.",
          "stats": [["Work", "S"], ["Phones", "Same"]]
        }
      ]
    },
    {
      "heading": "How an archived chat looks",
      "text": "Side-by-side cards are for how something looks.",
      "question": "How should an archived chat look?",
      "options": [
        {
          "title": "Faded in place",
          "value": "faded",
          "html": "<div style=\"padding:10px 12px;border:1px solid var(--gx-line);border-radius:10px;opacity:.55\">Fix the login bug</div>",
          "summary": "The row stays where it was, dimmed.",
          "recommended": true
        },
        {
          "title": "Under Archived",
          "value": "folder",
          "html": "<div style=\"padding:10px 12px;border:1px solid var(--gx-line);border-radius:10px\">Archived · 1</div>",
          "summary": "The row moves into a folded Archived group."
        }
      ]
    }
  ]
}
"#;

const STATUS_EXAMPLE_SPEC: &str = r#"{
  "title": "Work items fixes are on main",
  "area": "Work items",
  "summary": "All four fixes are merged.",
  "chips": ["Merged", "4 PRs", "Ready to check"],
  "bullets": [
    "A crashed thread frees its work item right away ([#1315](https://github.com/maddada/Ghostex/pull/1315))",
    "Coordinators get a \"what can move now\" list ([#1317](https://github.com/maddada/Ghostex/pull/1317))",
    "Leftover test sessions are listed ([#1314](https://github.com/maddada/Ghostex/pull/1314))"
  ],
  "left": "A run on macOS and Windows. Only Linux has built it so far."
}
"#;

pub fn build_command(args: &[String]) -> CliResult<()> {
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
    let spec = read_spec(&text, &spec_path)?;
    let html = build_page(&spec, &spec_folder(&spec_path)).map_err(CliError::Other)?;
    let out = out.unwrap_or_else(|| spec_path.with_extension("html"));
    write_page(&out, &html)?;
    println!("Wrote {}", out.display());
    if let Some(note) = context_picture_note(&spec) {
        println!("{note}");
    }
    println!(
        "Next: ghostex show {0} (it checks the page before it publishes it)",
        shell_word(&out.display().to_string())
    );
    Ok(())
}

/// Writes a page beside its spec, over the one written there before, never over a file of the agent's
/// own: a drawing called like the spec (`plan.json` and `plan.html`) would be lost, and go into the
/// next page as a page inside itself.
fn write_page(out: &Path, html: &str) -> CliResult<()> {
    let own = out.is_file()
        && fs::read(out).is_ok_and(|bytes| {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
            !bytes.is_empty() && !head.contains(GENERATOR)
        });
    if own {
        return Err(CliError::Other(format!(
            "{} is a file of your own, and the page would be written over it. Give the spec another name than your drawing, such as page.json.",
            out.display()
        )));
    }
    fs::write(out, html)
        .map_err(|error| CliError::Other(format!("Could not write {}: {error}", out.display())))
}

fn read_spec(text: &str, path: &Path) -> CliResult<Value> {
    serde_json::from_str(text).map_err(|error| {
        CliError::Other(format!(
            "{} is not valid JSON: {error}. Run `ghostex visual parts` or `ghostex visual build --example` for the shape.",
            path.display()
        ))
    })
}

/// Where a spec's files are looked for: beside it.
fn spec_folder(path: &Path) -> PathBuf {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// `ghostex show page.json`: the page of a spec made of parts, written beside it. `None` for any
/// other file.
pub(crate) fn page_of_spec(file: &str) -> CliResult<Option<PathBuf>> {
    let path = crate::ghostex_cli::show::absolute_path(file);
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    let spec = read_spec(&text, &path)?;
    let html = build_page(&spec, &spec_folder(&path)).map_err(CliError::Other)?;
    let out = path.with_extension("html");
    write_page(&out, &html)?;
    Ok(Some(out))
}

/// [`page_of_spec`] for a list of parts only: any other JSON is a ```visual block or a form.
pub fn page_of_parts(file: &str) -> CliResult<Option<PathBuf>> {
    let is_list = file.to_ascii_lowercase().ends_with(".json")
        && fs::read_to_string(crate::ghostex_cli::show::absolute_path(file))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .is_some_and(|spec: Value| crate::visual_pages::parts::page::is_spec(&spec));
    if is_list {
        page_of_spec(file)
    } else {
        Ok(None)
    }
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
    if crate::visual_pages::parts::page::is_spec(spec) {
        if spec.get("sections").is_some() {
            return Err(
                "The spec has \"parts\" and \"sections\": put everything into \"parts\"."
                    .to_string(),
            );
        }
        return crate::visual_pages::parts::page::build(spec, folder);
    }
    let sections = spec
        .get("sections")
        .and_then(Value::as_array)
        .filter(|sections| !sections.is_empty());
    let Some(sections) = sections else {
        return build_status_page(spec, title);
    };
    check_picks(sections)?;
    let mut body = String::new();
    let mut asks = false;
    let mut names: Vec<String> = Vec::new();
    let mut scripts = String::new();
    for (at, section) in sections.iter().enumerate() {
        let (html, asked) = build_section(section, at + 1, folder, &mut names, &mut scripts)?;
        asks |= asked;
        body.push_str(&html);
    }
    let container = if asks {
        "<gx-questions>".to_string()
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
    let option_style = if body.contains("gx-options") {
        r#"<style>
  /* Built by `ghostex visual build`: an option's numbers sit at the bottom of its card. */
  .gx-options > section { display: flex; flex-direction: column; gap: 10px; }
  .gx-options > section > .gx-stats { margin-top: auto; }
  .gx-options > section > ul:not(.gx-pc) { margin: 0; padding-left: 18px; font-size: 13.5px; }
</style>"#
    } else {
        ""
    };
    Ok(format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
<meta name=\"generator\" content=\"ghostex visual build\">
<title>{title}</title>
{option_style}
</head>
<body>
{container}
{header}{body}{close}
{scripts}</body>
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
/// the optional `details` (Markdown under a closed Details fold; the example leaves it out, since
/// the full report stays in the chat).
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
    scripts: &mut String,
) -> Result<(String, bool), String> {
    let mut html = String::new();
    if let Some(heading) = text(section, "heading") {
        html.push_str(&format!("\n  <h2>{}</h2>\n", esc(heading)));
    }
    for paragraph in paragraphs(section, "text") {
        html.push_str(&format!("  <p>{}</p>\n", esc(&paragraph)));
    }
    let is_report_section = text(section, "question").is_none() && section_pick(section).is_none();
    if let Some(picture) = picture(section, folder) {
        // CDXC:LivePages 2026-12-29 DECISION:
        // User ("Repair both cases", Q3565, #3208): a report section's own pictures (such as before-and-after pairs above a question) carry `data-gx-no-pick` so `autoTie` does not treat them as designs to pick from; question sections and `pick` sections stay unmarked.
        html.push_str(if is_report_section {
            "  <figure class=\"gx-figure\" data-gx-no-pick>"
        } else {
            "  <figure class=\"gx-figure\">"
        });
        html.push_str(&picture);
        if let Some(caption) = text(section, "caption") {
            html.push_str(&format!("<figcaption>{}</figcaption>", esc(caption)));
        }
        html.push_str("</figure>\n");
    }
    if let Some(example) = section.get("example") {
        html.push_str(&build_example(example, number, folder, scripts)?);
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
    if let Some((question, choice)) = section_pick(section) {
        html = format!(
            "\n  <section data-question=\"{}\" data-choice=\"{}\">{html}  </section>\n",
            attr(question),
            attr(choice)
        );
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
    if cards && section_is_verdict(section) {
        return Err(format!(
            "Section {number} asks a yes/change question (\"{question}\"): use \"choices\", not \"options\", and put any pictures in plain sections above it."
        ));
    }
    let mut values: Vec<String> = Vec::new();
    let mut choices = String::new();
    let mut row = String::new();
    // CDXC:LivePages 2026-12-29 DECISION:
    // User ("Repair both cases", Q3565, #3208): plain `choices` lettered only by the builder get `data-plain` on `<gx-question>` so `autoTie`'s one-picture `combined` rule leaves them alone; any title that already carries its own letter ("A. Tabs", "Option A: …") keeps the check on.
    let mut all_auto_lettered = !cards;
    for (at, item) in items.iter().enumerate() {
        let letter = (b'A' + (at as u8).min(25)) as char;
        let title = text(item, "title")
            .ok_or_else(|| format!("Option {} of section {number} needs a \"title\".", at + 1))?;
        let (shown, added_letter) = lettered(letter, title);
        all_auto_lettered &= added_letter;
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
            row.push_str("        <ul class=\"gx-pc\">");
            for pro in pros {
                row.push_str(&format!("<li class=\"gx-pro\">{}</li>", esc(&pro)));
            }
            for con in cons {
                row.push_str(&format!("<li class=\"gx-con\">{}</li>", esc(&con)));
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
    if all_auto_lettered {
        question_tag.push_str(" data-plain");
    }
    html.push_str(&format!(
        "{question_tag}>{note}{choices}\n  </gx-question>\n"
    ));
    Ok((html, true))
}

/// The question and choice a section stands for when two or more sections each show a competing
/// choice of a question asked further down: `"pick": {"question": "layout", "choice": "tabs"}`
/// puts that choice's Pick button on the section. Never use `"pick"` on just one section for a
/// single Merge / Yes-No question.
fn section_pick(section: &Value) -> Option<(&str, &str)> {
    let pick = section.get("pick")?;
    Some((text(pick, "question")?, text(pick, "choice")?))
}

/// Every section `pick` names a question of the page and one of its choices, and at least two
/// distinct choices of that question have a `pick` section: tying only one picture to a single
/// choice (such as "Merge it") is refused, because Pick buttons are only for competing choices.
fn check_picks(sections: &[Value]) -> Result<(), String> {
    let mut picks_per_question: Vec<(&str, Vec<&str>)> = Vec::new();
    for (at, section) in sections.iter().enumerate() {
        if section.get("pick").is_none() {
            continue;
        }
        let number = at + 1;
        let Some((question, choice)) = section_pick(section) else {
            return Err(format!(
                "The \"pick\" of section {number} needs a \"question\" (its name) and a \"choice\" (its value)."
            ));
        };
        if section.get("question").is_some() {
            return Err(format!(
                "Section {number} has both \"pick\" and \"question\": put \"pick\" on the section that shows the choice, and ask the question in a section of its own."
            ));
        }
        let asked = sections.iter().find(|other| {
            text(other, "name").or_else(|| text(other, "question")) == Some(question)
        });
        let Some(asked) = asked else {
            return Err(format!(
                "The \"pick\" of section {number} names the question \"{question}\", which no section asks: use that question's \"name\"."
            ));
        };
        let known = ["options", "choices"]
            .iter()
            .filter_map(|key| asked.get(*key).and_then(Value::as_array))
            .flatten()
            .filter_map(|item| {
                text(item, "value")
                    .map(str::to_string)
                    .or_else(|| text(item, "title").map(slug))
            })
            .any(|value| value == choice);
        if !known {
            return Err(format!(
                "The \"pick\" of section {number} names the choice \"{choice}\", which the question \"{question}\" does not list: use that choice's \"value\"."
            ));
        }
        if section_is_verdict(asked) {
            return Err(format!(
                "The \"pick\" of section {number} targets \"{question}\", which is a yes/change question rather than designs to choose between: remove \"pick\" and leave it as a plain section."
            ));
        }
        if let Some((_, choices)) = picks_per_question
            .iter_mut()
            .find(|(asked_name, _)| *asked_name == question)
        {
            if !choices.contains(&choice) {
                choices.push(choice);
            }
        } else {
            picks_per_question.push((question, vec![choice]));
        }
    }
    for (question, choices) in picks_per_question {
        if choices.len() < 2 {
            return Err(format!(
                "Only one choice of \"{question}\" has a \"pick\" section: Pick buttons are for comparing two or more choices. A page of pictures above one question (such as \"Merge it?\" or \"Repair it?\") needs no \"pick\"."
            ));
        }
    }
    Ok(())
}

/// Whether `section`'s question is a yes/change verdict or single-choice acknowledgement
/// (mirroring `isVerdictLabels` in `server/src/visual_pages/kit.rs`).
fn section_is_verdict(section: &Value) -> bool {
    if section.get("multiple").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let labels: Vec<String> = ["options", "choices"]
        .iter()
        .filter_map(|key| section.get(*key).and_then(Value::as_array))
        .flatten()
        .filter_map(|item| text(item, "title").or_else(|| text(item, "value")))
        .map(str::to_string)
        .collect();
    if labels.is_empty() || labels.len() > 4 {
        return false;
    }
    if labels.len() == 1 {
        return true;
    }
    let mut yes = 0usize;
    let mut no = 0usize;
    for label in &labels {
        let plain = strip_choice_letter(label);
        if plain.is_empty() {
            return false;
        }
        let is_no = is_verdict_no(&plain);
        let is_yes = is_verdict_yes(&plain);
        if !is_no && !is_yes {
            return false;
        }
        if is_no {
            no += 1;
        } else {
            yes += 1;
        }
    }
    yes == 1 && no >= 1
}

fn strip_choice_letter(label: &str) -> String {
    let trimmed = label.trim();
    let rest = match trimmed.split_once(char::is_whitespace) {
        Some((word, tail))
            if matches!(
                word.to_ascii_lowercase().as_str(),
                "option" | "variant" | "choice" | "design" | "idea" | "proposal"
            ) =>
        {
            tail.trim_start()
        }
        _ => trimmed,
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if first.is_ascii_alphabetic() {
        let after = chars.as_str();
        if let Some(tail) = after
            .strip_prefix('.')
            .or_else(|| after.strip_prefix(')'))
            .or_else(|| after.strip_prefix(':'))
        {
            let tail = tail.trim();
            if !tail.is_empty() {
                return tail.to_string();
            }
        } else if after.starts_with(char::is_whitespace) {
            let after_ws = after.trim_start();
            if let Some(tail) = after_ws
                .strip_prefix('-')
                .or_else(|| after_ws.strip_prefix('\u{2013}'))
                .or_else(|| after_ws.strip_prefix('\u{2014}'))
            {
                if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                    let tail = tail.trim();
                    if !tail.is_empty() {
                        return tail.to_string();
                    }
                }
            }
        }
    }
    trimmed.to_string()
}

fn starts_with_word(lower: &str, prefix: &str) -> bool {
    lower.strip_prefix(prefix).is_some_and(|rest| {
        rest.is_empty() || !rest.chars().next().is_some_and(char::is_alphanumeric)
    })
}

fn is_verdict_yes(plain: &str) -> bool {
    let lower = plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "yes",
        "yep",
        "yeah",
        "sure",
        "ok",
        "okay",
        "lgtm",
        "ready",
        "seen",
        "got it",
        "understood",
        "noted",
        "done",
        "looks good",
        "look good",
        "looks right",
        "look right",
        "good to go",
        "approve",
        "accept",
        "merge",
        "ship",
        "land",
        "build",
        "repair",
        "fix",
        "apply",
        "go ahead",
        "proceed",
        "continue",
        "do it",
        "start it",
        "make it",
        "add it",
        "create it",
        "push it",
        "commit it",
        "open it",
        "send",
        "publish",
        "post",
        "deploy",
        "release",
        "enable",
        "turn on",
        "install",
        "update",
        "upgrade",
        "run it",
        "delete it",
        "remove it",
        "close it",
        "reopen",
    ];
    if WORDS.iter().any(|w| starts_with_word(&lower, w)) {
        return true;
    }
    if lower.starts_with("approve") || lower.starts_with("accept") {
        return true;
    }
    matches!(
        lower.as_str(),
        "keep"
            | "keep it"
            | "keep this"
            | "keep them"
            | "keep the fix"
            | "keep the change"
            | "keep the changes"
    ) || starts_with_word(&lower, "keep the new")
}

fn is_verdict_no(plain: &str) -> bool {
    let lower = plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
        .replace('\u{2019}', "'");
    const WORDS: &[&str] = &[
        "no",
        "nope",
        "not yet",
        "not now",
        "not quite",
        "not ready",
        "not right",
        "not good",
        "wait",
        "hold",
        "pause",
        "defer",
        "later",
        "skip",
        "leave",
        "keep as is",
        "keep it as is",
        "keep this as is",
        "keep current",
        "keep the current",
        "keep existing",
        "keep the existing",
        "keep today",
        "keep the today",
        "keep old",
        "keep the old",
        "keep previous",
        "keep the previous",
        "keep original",
        "keep the original",
        "do nothing",
        "do not",
        "don't",
        "dont",
        "cancel",
        "stop",
        "abort",
        "decline",
        "reject",
        "revert",
        "undo",
        "roll back",
        "rollback",
        "back out",
        "back it out",
        "changes",
        "need change",
        "need changes",
        "needs change",
        "needs changes",
        "need work",
        "needs work",
        "need fix",
        "need fixes",
        "needs fix",
        "needs fixes",
        "ask for change",
        "ask for changes",
        "request change",
        "request changes",
        "something's off",
        "somethings off",
        "discuss",
        "check first",
        "test first",
        "try first",
    ];
    if WORDS.iter().any(|w| starts_with_word(&lower, w)) {
        return true;
    }
    const CHANGE_VERBS: &[&str] = &["change", "edit", "revise", "tweak", "adjust", "redo"];
    for verb in CHANGE_VERBS {
        if let Some(rest) = lower.strip_prefix(verb) {
            let rest = rest.trim();
            if matches!(
                rest,
                "" | "it"
                    | "this"
                    | "something"
                    | "anything"
                    | "a bit"
                    | "a few things"
                    | "first"
                    | "it first"
                    | "this first"
                    | "something first"
                    | "anything first"
                    | "a bit first"
                    | "a few things first"
            ) {
                return true;
            }
        }
    }
    false
}

/// One-line CLI note when `visual build` marked report-section pictures with `data-gx-no-pick`
/// on a page that also asks a non-verdict question, reminding the author to add `"pick"` if the
/// reader is choosing between those sections.
fn context_picture_note(spec: &Value) -> Option<String> {
    let sections = spec.get("sections").and_then(Value::as_array)?;
    let has_non_verdict_question = sections
        .iter()
        .any(|section| text(section, "question").is_some() && !section_is_verdict(section));
    if !has_non_verdict_question {
        return None;
    }
    let marked: Vec<String> = sections
        .iter()
        .enumerate()
        .filter(|(_, section)| {
            text(section, "question").is_none()
                && section_pick(section).is_none()
                && (text(section, "picture").is_some() || text(section, "html").is_some())
        })
        .map(|(at, _)| (at + 1).to_string())
        .collect();
    if marked.is_empty() {
        return None;
    }
    let which = if marked.len() == 1 {
        format!("Section {} counts", marked[0])
    } else {
        format!("Sections {} count", marked.join(", "))
    };
    Some(format!(
        "Note: {which} as context pictures; if the reader chooses between them, give each a \"pick\" or use \"options\"."
    ))
}

/// A section's working example: `html` (the example's markup) in a `<gx-example>` with its named
/// `screens`, and `script` (JavaScript as a string, a list of lines, or a `.js` file relative to the
/// spec) added at the end of the page, where it can use `ghostex.picks` and `ghostex.example`.
fn build_example(
    example: &Value,
    number: usize,
    folder: &Path,
    scripts: &mut String,
) -> Result<String, String> {
    let markup = text(example, "html").ok_or_else(|| {
        format!("The \"example\" of section {number} needs \"html\": the markup of the working example.")
    })?;
    let screens = strings(example, "screens");
    if let Some(bad) = screens.iter().find(|name| name.contains(',')) {
        return Err(format!(
            "Screen \"{bad}\" in section {number} has a comma; screen names are listed with commas between them."
        ));
    }
    let code = match example.get("script") {
        Some(Value::String(code)) if code.trim_end().ends_with(".js") && !code.contains('\n') => {
            let path = folder.join(code.trim());
            fs::read_to_string(&path).map_err(|error| {
                format!(
                    "Could not read the example script {}: {error}",
                    path.display()
                )
            })?
        }
        Some(Value::String(code)) => code.clone(),
        Some(Value::Array(lines)) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if !code.trim().is_empty() {
        scripts.push_str(&format!(
            "<script>\n{}\n</script>\n",
            code.replace("</script", "<\\/script")
        ));
    }
    let screens = if screens.is_empty() {
        String::new()
    } else {
        format!(" screens=\"{}\"", attr(&screens.join(", ")))
    };
    Ok(format!(
        "  <gx-example{screens}>\n    <div>{markup}</div>\n  </gx-example>\n"
    ))
}

/// Whether `title` already starts with its choice letter (`"A. Tabs"`, `"Option A: Tabs"`,
/// `"A - Tabs"`), matching `LETTERED` in `server/src/visual_pages/kit.rs`.
fn has_own_letter(letter: char, title: &str) -> bool {
    let trimmed = title.trim_start();
    let rest = match trimmed.split_once(char::is_whitespace) {
        Some((word, tail))
            if matches!(
                word.to_ascii_lowercase().as_str(),
                "option" | "variant" | "choice" | "design" | "idea" | "proposal"
            ) =>
        {
            tail.trim_start()
        }
        _ => trimmed,
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.eq_ignore_ascii_case(&letter) {
        return false;
    }
    let after = chars.as_str();
    let Some(next) = after.chars().next() else {
        return false;
    };
    if matches!(next, '.' | ')' | ':') {
        return true;
    }
    if next.is_whitespace() {
        let mut after_ws = after.trim_start().chars();
        return matches!(after_ws.next(), Some('-' | '\u{2013}' | '\u{2014}'))
            && after_ws.next().is_none_or(char::is_whitespace);
    }
    false
}

/// `title` with its choice letter in front, unless it already starts with one ("A. Tabs").
/// Also reports whether the builder added the letter itself.
fn lettered(letter: char, title: &str) -> (String, bool) {
    if has_own_letter(letter, title) {
        (title.to_string(), false)
    } else {
        (format!("{letter}. {title}"), true)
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

/// A Windows path without its verbatim prefix, as `dunce` does: `\\?\C:\…` becomes `C:\…` and
/// `\\?\UNC\host\share\…` becomes `\\host\share\…`. Other paths come back unchanged.
///
/// CDXC:SessionChat 2026-12-16 WHY:
/// `fs::canonicalize` on Windows returns verbatim paths, and a page whose pictures were written as `\\?\C:\…` could not have them included by `ghostex visual check` or `ghostex show`. Only the paths written into the page drop it: reads keep the verbatim folder, which keeps a folder name ending in a dot or space.
fn without_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 3
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':'
                && rest.as_bytes()[2] == b'\\' =>
        {
            rest.to_string()
        }
        _ => path.to_string(),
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
            without_verbatim_prefix(&if file.is_absolute() {
                path.to_string()
            } else {
                folder.join(file).display().to_string()
            })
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_is_never_written_over_a_drawing_with_the_same_name() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::write(at("plan.html"), "<p>my drawing</p>").unwrap();
        let list = json!({ "title": "A plan to look at", "parts": [{ "canvas": { "html": "plan.html" } }] });
        fs::write(at("plan.json"), list.to_string()).unwrap();
        let refused = page_of_spec(at("plan.json").to_str().unwrap()).unwrap_err();
        assert!(
            refused.to_string().contains("a file of your own"),
            "{refused}"
        );
        assert_eq!(
            fs::read_to_string(at("plan.html")).unwrap(),
            "<p>my drawing</p>"
        );
        // Under another name it is written, and written again after a change.
        fs::write(at("page.json"), list.to_string()).unwrap();
        for _ in 0..2 {
            let page = page_of_spec(at("page.json").to_str().unwrap())
                .unwrap()
                .unwrap();
            assert!(fs::read_to_string(page).unwrap().contains("my drawing"));
        }
    }

    fn spec(pick_a: Value, pick_b: Option<Value>) -> Value {
        let mut second = json!({ "heading": "One long page", "text": "All in one list." });
        if let Some(pick) = pick_b {
            second["pick"] = pick;
        }
        json!({
            "title": "Settings layout",
            "sections": [
                { "heading": "Tabs", "text": "One page per area.", "pick": pick_a },
                second,
                { "question": "Which layout?", "name": "layout",
                  "choices": [{ "title": "Tabs" }, { "title": "One long page", "value": "long" }] }
            ]
        })
    }

    #[test]
    fn a_section_carries_the_pick_of_a_question_asked_below() {
        let page = build_page(
            &spec(
                json!({ "question": "layout", "choice": "tabs" }),
                Some(json!({ "question": "layout", "choice": "long" })),
            ),
            Path::new("/"),
        )
        .unwrap();
        assert!(page.contains("<section data-question=\"layout\" data-choice=\"tabs\">\n  <h2>Tabs</h2>\n  <p>One page per area.</p>\n  </section>"), "{page}");
        assert!(page.contains("<section data-question=\"layout\" data-choice=\"long\">\n  <h2>One long page</h2>\n  <p>All in one list.</p>\n  </section>"), "{page}");
        assert_eq!(page.matches("data-question").count(), 2);
        // Tying only one choice of a question (such as one screenshot to "Merge it") is refused.
        let single_error = build_page(
            &spec(json!({ "question": "layout", "choice": "tabs" }), None),
            Path::new("/"),
        )
        .unwrap_err();
        assert!(single_error.contains("Only one choice"), "{single_error}");
        for (pick, says) in [
            (json!("layout"), "needs a \"question\""),
            (
                json!({ "question": "ship", "choice": "long" }),
                "no section asks",
            ),
            (
                json!({ "question": "layout", "choice": "never" }),
                "does not list",
            ),
        ] {
            let error = build_page(&spec(pick, None), Path::new("/")).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn plain_choices_mark_data_plain_only_when_the_builder_added_every_letter() {
        let timer = json!({
            "title": "Timer",
            "sections": [{
                "picture": "dot.png",
                "question": "How long?",
                "choices": [{ "title": "5 min" }, { "title": "10 min" }, { "title": "15 min" }]
            }]
        });
        let page = build_page(&timer, Path::new("/tmp")).unwrap();
        assert!(
            page.contains("<gx-question name=\"How long?\" title=\"How long?\" data-plain>"),
            "{page}"
        );
        assert!(page.contains(">A. 5 min</gx-choice>"), "{page}");
        // Question sections keep their picture unmarked so author-lettered options under one
        // picture still fail the check.
        assert!(page.contains("<figure class=\"gx-figure\"><img "), "{page}");
        assert!(!page.contains("data-gx-no-pick"), "{page}");

        // Plain prose starting with the word "A " is not a lettered option.
        let prose = json!({
            "title": "Delay",
            "sections": [{
                "picture": "dot.png",
                "question": "When?",
                "choices": [{ "title": "A few minutes" }, { "title": "Later today" }]
            }]
        });
        let prose_page = build_page(&prose, Path::new("/tmp")).unwrap();
        assert!(prose_page.contains(" data-plain>"), "{prose_page}");
        assert!(
            prose_page.contains(">A. A few minutes</gx-choice>"),
            "{prose_page}"
        );

        // Author-lettered titles get no `data-plain`.
        for titles in [
            ["A. Tabs", "B. One long page"],
            ["Option A: Tabs", "Option B: One long page"],
            ["A - Tabs", "B - One long page"],
        ] {
            let lettered_spec = json!({
                "title": "Settings layout",
                "sections": [{
                    "picture": "combined.png",
                    "question": "Which layout?",
                    "choices": [{ "title": titles[0] }, { "title": titles[1] }]
                }]
            });
            let html = build_page(&lettered_spec, Path::new("/tmp")).unwrap();
            assert!(!html.contains("data-plain"), "{titles:?}: {html}");
        }
    }

    #[test]
    fn report_section_pictures_carry_no_pick_while_pick_sections_do_not() {
        let report_spec = json!({
            "title": "Icon margin",
            "sections": [
                { "heading": "Before", "picture": "before.png" },
                { "heading": "After", "picture": "after.png" },
                {
                    "heading": "Compact",
                    "picture": "compact.png",
                    "pick": { "question": "style", "choice": "compact" }
                },
                {
                    "heading": "Roomy",
                    "picture": "roomy.png",
                    "pick": { "question": "style", "choice": "roomy" }
                },
                {
                    "question": "Which style?",
                    "name": "style",
                    "choices": [{ "title": "Compact" }, { "title": "Roomy" }]
                }
            ]
        });
        let html = build_page(&report_spec, Path::new("/tmp")).unwrap();
        assert_eq!(
            html.matches("<figure class=\"gx-figure\" data-gx-no-pick>")
                .count(),
            2,
            "{html}"
        );
        assert_eq!(
            html.matches("<figure class=\"gx-figure\"><img ").count(),
            2,
            "{html}"
        );
        let note = context_picture_note(&report_spec).expect("context picture note");
        assert!(note.contains("Sections 1, 2"), "{note}");

        // Refuses `"pick"` even on both choices of a yes/change verdict question.
        let verdict_pick_spec = json!({
            "title": "Background notice",
            "sections": [
                {
                    "heading": "Before",
                    "picture": "before.png",
                    "pick": { "question": "merge", "choice": "merge" }
                },
                {
                    "heading": "After",
                    "picture": "after.png",
                    "pick": { "question": "merge", "choice": "change" }
                },
                {
                    "question": "Merge it?",
                    "name": "merge",
                    "choices": [
                        { "title": "Merge it", "value": "merge" },
                        { "title": "Change something", "value": "change" }
                    ]
                }
            ]
        });
        let err = build_page(&verdict_pick_spec, Path::new("/tmp")).unwrap_err();
        assert!(err.contains("yes/change question"), "{err}");

        // Refuses `"options"` on a yes/change verdict question so the builder never writes
        // option cards that `visual check` would then refuse.
        let verdict_options_spec = json!({
            "title": "Merge approval",
            "sections": [{
                "question": "Merge it?",
                "name": "merge",
                "options": [
                    { "title": "Merge it", "value": "merge", "picture": "after.png", "recommended": true },
                    { "title": "Change something", "value": "change", "picture": "before.png" }
                ]
            }]
        });
        let err = build_page(&verdict_options_spec, Path::new("/tmp")).unwrap_err();
        assert!(err.contains("use \"choices\", not \"options\""), "{err}");
    }
}
