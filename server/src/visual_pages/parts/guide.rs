//! `ghostex visual parts`: the list of parts an agent reads, and how to write the ones it needs.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! An agent that had to read about every part before each page would spend more on the reading than on the page. The list is one line a part; the fields and an example come only for the parts it asks for.
//! SEE-ALSO: mod.rs `Part` (the texts), server/src/ghostex_cli/visual.rs (the command), server/src/ghostex_cli/visual_guide.md "Build the page from ready-made parts".

use super::{all, find, unknown};

const START: &str = r#"Ready-made parts for a Live page. Write a list of parts, Ghostex draws them:
right on phones and computers, in dark and light, with nothing to check.

  {"title": "Sidebar: where the pin goes", "area": "Sidebar",
   "summary": "One sentence.", "chips": ["1 question"],
   "parts": [{"text": "…"}, {"gallery": ["a.png", "b.png"]},
             {"question": {"ask": "…", "choices": ["…", "…"]}}]}

  ghostex visual parts gallery question   How to write these parts
  ghostex show page.json                  Builds the page and publishes it

Texts are Markdown on one line. Files are paths beside the JSON file, or full
paths. Pictures and videos stay outside the page, so use as many as you need."#;

const END: &str =
    "\nFor anything the list doesn't have, draw it yourself in a canvas. Look at the page
(`ghostex visual build page.json`, then `ghostex visual check page.html`) only
when your own drawing in it is hard to get right.";

/// The answer to `ghostex visual parts [name…]`.
pub(crate) fn answer(names: &[String]) -> Result<String, String> {
    if names.is_empty() {
        return Ok(list());
    }
    let mut out = String::new();
    for name in names {
        let part = find(name).ok_or_else(|| unknown(name))?;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}: {}\n\n{}\n\n  {{\"{}\": {}}}\n",
            part.name, part.what, part.fields, part.name, part.example
        ));
    }
    Ok(out)
}

fn list() -> String {
    let mut out = String::from(START);
    let mut group = "";
    for part in all() {
        if part.group != group {
            group = part.group;
            out.push_str(&format!("\n\n{group}"));
        }
        out.push_str(&format!("\n  {:<13} {}", part.name, part.what));
    }
    out.push('\n');
    out.push_str(END);
    out
}
