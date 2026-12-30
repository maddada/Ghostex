//! Ready-made parts of a Live page. An agent writes what a page holds as a short list of parts
//! (`{"parts": [{"steps": […]}, {"gallery": {…}}]}`) and `ghostex visual build` draws it, so the look, the
//! phone layout and the scrolling are Ghostex's and nobody has to check them page by page.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3742, Q3767, Q3768): agents build pages from a library of ready-made parts instead of checking each page, "they give live pages that don't look broken and they do it quick"; an agent takes in only the parts it needs; a repaired part also repairs the pages made with it before, from the first page made of parts on. A free drawing goes into a canvas it can't leave.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! A page keeps its list of parts (page.rs), and gxserver draws it anew with today's parts each time it is opened. So a part may change its markup and its look freely, but never the name, the values or the number of a question: a reader's answers are kept under them. Whatever an older list of parts can say must stay readable here.
//! SEE-ALSO: page.rs (the list inside a page, publishing and drawing anew), media.rs (pictures and recordings beside a page), guide.rs (`ghostex visual parts`), look/ (the styles and scripts, taken in only for the parts a page uses), server/src/ghostex_cli/visual_page_build.rs (`ghostex visual build`).

mod choices;
mod drawings;
mod facts;
pub(crate) mod guide;
pub(super) mod media;
pub(crate) mod page;
mod pictures;
#[cfg(test)]
mod tests;
mod triage;
mod words;

use std::collections::HashSet;

use serde_json::Value;

use self::media::Media;

/// What a part draws, or what is wrong with what was written for it, naming the field to fix.
type Drawn = Result<String, String>;

/// One part: how an agent writes it (its name is the key in the list) and how it is drawn.
pub(crate) struct Part {
    pub(crate) name: &'static str,
    pub(crate) group: &'static str,
    /// One line for the list of parts.
    pub(crate) what: &'static str,
    /// Its fields, for the agent that uses it.
    pub(crate) fields: &'static str,
    /// The value after the part's name: valid JSON, drawn by the tests.
    pub(crate) example: &'static str,
    css: &'static [&'static str],
    js: &'static [&'static str],
    draw: fn(&mut Draw, &Value) -> Drawn,
}

/// Every part, in the order `ghostex visual parts` lists them.
pub(crate) fn all() -> impl Iterator<Item = &'static Part> {
    words::PARTS
        .iter()
        .chain(facts::PARTS)
        .chain(pictures::PARTS)
        .chain(drawings::PARTS)
        .chain(choices::PARTS)
        .chain(triage::PARTS)
}

pub(crate) fn find(name: &str) -> Option<&'static Part> {
    all().find(|part| part.name == name)
}

/// A page being drawn: what its parts need, and the names its questions took.
pub(super) struct Draw<'a> {
    css: Vec<&'static str>,
    js: Vec<&'static str>,
    /// Scripts an agent wrote for its working examples.
    scripts: String,
    questions: HashSet<String>,
    media: &'a mut dyn Media,
    /// Inside a drawing that only shows a page (Try it): its questions can't be answered.
    shown: bool,
    depth: usize,
}

/// The scroll bar of what scrolls sideways.
const THUMB_CSS: &str = include_str!("look/thumb.css");
const THUMB_JS: &str = include_str!("look/thumb.js");

/// Parts can hold parts (details, tabs, an item card), but not without end.
const MAX_DEPTH: usize = 6;

impl<'a> Draw<'a> {
    fn new(media: &'a mut dyn Media) -> Self {
        Self {
            css: Vec::new(),
            js: Vec::new(),
            scripts: String::new(),
            questions: HashSet::new(),
            media,
            shown: false,
            depth: 0,
        }
    }

    /// Takes in what `part` needs, once.
    fn take(&mut self, part: &Part) {
        for css in part.css {
            if !self.css.contains(css) {
                self.css.push(css);
            }
        }
        for js in part.js {
            if !self.js.contains(js) {
                self.js.push(js);
            }
        }
    }

    /// A picture in the form its place needs.
    fn picture(&mut self, written: &str) -> Result<media::Picture, String> {
        self.media.picture(written, self.shown)
    }

    /// Draws one part by its name, also from inside another one.
    fn part(&mut self, name: &str, value: &Value) -> Drawn {
        let part = find(name).ok_or_else(|| unknown(name))?;
        // The kit doesn't run inside a drawing, so what needs it would only look right. A recording
        // there is out of reach of the steps that take recordings in and send them along.
        let needs_page = part.js.iter().any(|js| *js != THUMB_JS);
        if self.shown && (needs_page || matches!(name, "tabs" | "example" | "video")) {
            return Err(format!("\"{name}\" can't be inside a \"try\"."));
        }
        self.take(part);
        (part.draw)(self, value).map_err(|problem| {
            if problem.starts_with('"') {
                format!("{name}: {problem}")
            } else {
                problem
            }
        })
    }

    /// Draws a list of parts: `[{"text": "…"}, {"steps": […]}]`.
    fn parts(&mut self, list: &Value) -> Drawn {
        let list = list
            .as_array()
            .ok_or("\"parts\" is a list: [{\"text\": \"…\"}, {\"steps\": […]}].")?;
        if self.depth == MAX_DEPTH {
            return Err("\"parts\" are nested too deep.".to_string());
        }
        self.depth += 1;
        let mut html = String::new();
        for (at, entry) in list.iter().enumerate() {
            // In a drawing a part can be there only in some states.
            let when = field(entry, "when").filter(|_| self.shown);
            let fields = 1 + usize::from(when.is_some());
            let entry = entry.as_object().filter(|entry| entry.len() == fields);
            let Some((name, value)) =
                entry.and_then(|entry| entry.iter().find(|(name, _)| *name != "when"))
            else {
                return Err(format!(
                    "Part {} of the list is not one part: write each as {{\"name\": what it holds}}, such as {{\"text\": \"…\"}}.",
                    at + 1
                ));
            };
            let drawn = self
                .part(name, value)
                .map_err(|problem| format!("Part {}: {problem}", at + 1))?;
            match when {
                Some(when) => html.push_str(&format!(
                    "<div data-show=\"{}\">{drawn}</div>\n",
                    attr(&when)
                )),
                None => {
                    html.push_str(&drawn);
                    html.push('\n');
                }
            }
        }
        self.depth -= 1;
        Ok(html)
    }
}

fn unknown(name: &str) -> String {
    let near = all()
        .map(|part| part.name)
        .filter(|known| known.contains(name) || name.contains(known))
        .collect::<Vec<_>>();
    let hint = if near.is_empty() {
        String::new()
    } else {
        format!(" Did you mean {}?", near.join(" or "))
    };
    format!("There is no part called \"{name}\".{hint} `ghostex visual parts` lists them all.")
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn attr(text: &str) -> String {
    esc(text).replace('"', "&quot;").replace('\n', "&#10;")
}

/// One line of Markdown: links, bold, code.
fn line(text: &str) -> String {
    super::inline_markdown(text)
}

/// JSON inside a `<script>`: nothing in it can end the element or look like a tag to a scan of the page.
fn script_json(value: &Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// A field that is text (or a number written as one), when it isn't empty.
fn field(value: &Value, key: &str) -> Option<String> {
    word(value.get(key)?)
}

fn word(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn need(value: &Value, key: &str, what: &str) -> Drawn {
    field(value, key).ok_or_else(|| format!("\"{key}\" is missing: {what}."))
}

/// What a part is about, written as the whole part or as its field: `{"picture": "a.png"}` or
/// `{"picture": {"picture": "a.png", "caption": "…"}}`.
fn named(value: &Value, key: &str, what: &str) -> Drawn {
    word(value).map_or_else(|| need(value, key, what), Ok)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

/// One text or a list of them.
fn lines(value: &Value) -> Vec<String> {
    match value {
        Value::Array(list) => list.iter().filter_map(word).collect(),
        other => word(other).into_iter().collect(),
    }
}

fn field_lines(value: &Value, key: &str) -> Vec<String> {
    value.get(key).map(lines).unwrap_or_default()
}

fn list<'v>(value: &'v Value, what: &str) -> Result<&'v Vec<Value>, String> {
    value
        .as_array()
        .filter(|list| !list.is_empty())
        .ok_or_else(|| format!("\"{what}\" needs a list with at least one entry."))
}

/// `[["Work", "S"], ["Old phones", "Safe"]]`: rows of exactly `N` texts (a last one may be left out as `""`).
fn rows_of<const N: usize>(value: &Value, what: &str) -> Result<Vec<[String; N]>, String> {
    list(value, what)?
        .iter()
        .map(|row| {
            let row = row
                .as_array()
                .filter(|row| row.len() == N)
                .ok_or_else(|| format!("\"{what}\": each entry is a list of {N} texts."))?;
            let mut out: [String; N] = std::array::from_fn(|_| String::new());
            for (cell, text) in out.iter_mut().zip(row) {
                *cell = word(text).unwrap_or_default();
            }
            Ok(out)
        })
        .collect()
}

/// `A.`, `B.` in front of a choice's title, unless it already has its letter.
fn lettered(at: usize, title: &str) -> String {
    let letter = (b'A' + (at as u8).min(25)) as char;
    if title.starts_with(&format!("{letter}. ")) {
        title.to_string()
    } else {
        format!("{letter}. {title}")
    }
}
