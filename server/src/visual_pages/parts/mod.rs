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
mod sides;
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
    /// Its fields, for the agent that uses it. Every field is named here in quotes: a field that isn't
    /// is refused when a page is written ([`unnamed`]).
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
        .chain(sides::PARTS)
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
    /// Inside a question: another one there could never be answered.
    asking: bool,
    /// An agent is writing the page now, so a field no part knows is a mistake to name. Drawing an
    /// older or newer page again never fails for one.
    strict: bool,
    depth: usize,
}

/// The scroll bar of what scrolls sideways.
const THUMB_CSS: &str = include_str!("look/thumb.css");
const THUMB_JS: &str = include_str!("look/thumb.js");
/// Parts inside a card or a question.
const INSIDE_CSS: &str = include_str!("look/inside.css");
const DETAILS_CSS: &str = include_str!("look/details.css");
/// A word in a coloured frame.
const TAG_CSS: &str = include_str!("look/tag.css");
const REPLY_JS: &str = include_str!("look/reply.js");
/// What may stand beside any part in a list.
const BESIDE: [&str; 3] = ["when", "wide", "caption"];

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
            asking: false,
            strict: false,
            depth: 0,
        }
    }

    fn style(&mut self, css: &'static str) {
        if !self.css.contains(&css) {
            self.css.push(css);
        }
    }

    fn script(&mut self, js: &'static str) {
        if !self.js.contains(&js) {
            self.js.push(js);
        }
    }

    /// Draws what belongs to a question, where no other question can stand.
    fn in_question(&mut self, draw: impl FnOnce(&mut Self) -> Drawn) -> Drawn {
        let before = std::mem::replace(&mut self.asking, true);
        let drawn = draw(self);
        self.asking = before;
        drawn
    }

    /// Takes in what `part` needs, once.
    fn take(&mut self, part: &Part) {
        for css in part.css {
            self.style(css);
        }
        for js in part.js {
            self.script(js);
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
        let needs_page = part
            .js
            .iter()
            .any(|js| ![THUMB_JS, REPLY_JS, pictures::TALL_JS].contains(js));
        if self.shown && (needs_page || matches!(name, "tabs" | "example" | "video")) {
            return Err(format!("\"{name}\" can't be inside a \"try\"."));
        }
        if let Some(field) = Some(value)
            .filter(|_| self.strict)
            .and_then(|value| unnamed(part, value))
        {
            return Err(format!(
                "{name}: it has no field \"{field}\". `ghostex visual parts {name}` shows what it has."
            ));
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
            let mut parts = entry
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(name, _)| !BESIDE.contains(&name.as_str()));
            let (Some((name, value)), None) = (parts.next(), parts.next()) else {
                return Err(format!(
                    "Part {} of the list is not one part: write each as {{\"name\": what it holds}}, such as {{\"text\": \"…\"}}. Only \"wide\", \"caption\" and (in a \"try\") \"when\" can stand beside it.",
                    at + 1
                ));
            };
            let drawn = self
                .part(name, value)
                .and_then(|drawn| self.beside(name, entry, drawn))
                .map_err(|problem| format!("Part {}: {problem}", at + 1))?;
            // In a drawing a part can be there only in some states.
            let when = field(entry, "when").filter(|_| self.shown);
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

    /// `drawn` with what stands beside the part: a line below it, and the wide band.
    fn beside(&mut self, name: &str, entry: &Value, drawn: String) -> Drawn {
        if self.strict && !self.shown && entry.get("when").is_some() {
            return Err("\"when\" only works inside a \"try\".".to_string());
        }
        let caption = field(entry, "caption");
        // Only what stands on the page itself can be wider than its text.
        let wide = flag(entry, "wide") && self.depth == 1 && !self.shown;
        let plain = matches!(
            name,
            "heading" | "subheading" | "question" | "options" | "rows" | "item"
        );
        if plain && (caption.is_some() || wide) {
            return Err(format!(
                "\"wide\" and \"caption\" can't stand beside \"{name}\"."
            ));
        }
        let below = match caption {
            Some(caption) => {
                self.style(include_str!("look/below.css"));
                format!("<p class=\"gx-p-below\">{}</p>", line(&caption))
            }
            None if !wide => return Ok(drawn),
            None => String::new(),
        };
        // A part can already stand in the band by itself, and only the band's own children are wide.
        if let Some(inner) = drawn
            .trim_end()
            .strip_suffix("</gx-wide>")
            .filter(|inner| inner.starts_with("<gx-wide"))
        {
            return Ok(format!("{inner}{below}</gx-wide>"));
        }
        Ok(if wide {
            format!("<gx-wide>{drawn}{below}</gx-wide>")
        } else {
            format!("<div class=\"gx-p-under\">{drawn}{below}</div>")
        })
    }

    /// What is folded behind `name`: a text, a list of texts or a list of parts.
    fn folded(&mut self, name: &str, inside: &Value, open: bool) -> Drawn {
        self.style(DETAILS_CSS);
        let html = self.words_or_parts(inside, "details")?;
        Ok(format!(
            "<details class=\"gx-p-details\"{}><summary>{}</summary>{html}</details>",
            if open { " open" } else { "" },
            esc(name)
        ))
    }

    fn words_or_parts(&mut self, inside: &Value, field: &str) -> Drawn {
        if inside
            .as_array()
            .is_some_and(|list| list.iter().any(Value::is_object))
        {
            return self.parts(inside);
        }
        let texts = lines(inside);
        if texts.is_empty() {
            return Err(format!(
                "\"{field}\" is a text, a list of texts, or a list of parts."
            ));
        }
        Ok(texts
            .iter()
            .map(|text| format!("<p>{}</p>", line(text)))
            .collect())
    }

    /// The `parts` and the `details` of a card or a question.
    fn more(&mut self, value: &Value) -> Drawn {
        let mut html = String::new();
        if let Some(parts) = value.get("parts") {
            self.style(INSIDE_CSS);
            html.push_str(&format!(
                "<div class=\"gx-p-inside\">{}</div>",
                self.parts(parts)?
            ));
        }
        if let Some(details) = value.get("details") {
            html.push_str(&self.folded("Details", details, false)?);
        }
        Ok(html)
    }
}

/// The first field in `value` that the part's description doesn't name. What a list of parts holds is
/// looked at when each of them is drawn.
fn unnamed(part: &Part, value: &Value) -> Option<String> {
    fn look(texts: &[&str], value: &Value) -> Option<String> {
        match value {
            Value::Array(list) => list.iter().find_map(|value| look(texts, value)),
            Value::Object(fields) => fields.iter().find_map(|(key, value)| {
                let quoted = format!("\"{key}\"");
                if !texts.iter().any(|text| text.contains(&quoted)) {
                    return Some(key.clone());
                }
                if matches!(key.as_str(), "parts" | "details") {
                    return None;
                }
                look(texts, value)
            }),
            _ => None,
        }
    }
    let mut texts = vec![part.fields];
    texts.extend(
        all()
            .filter(|other| part.fields.contains(&format!("as in \"{}\"", other.name)))
            .map(|other| other.fields),
    );
    look(&texts, value)
}

/// A number of cards or pictures in a row, when one is asked for.
fn across(value: &Value) -> Result<Option<u64>, String> {
    match value.get("across") {
        None => Ok(None),
        Some(count) => match count.as_u64() {
            Some(count @ 1..=4) => Ok(Some(count)),
            _ => Err("\"across\" is how many stand in a row: 1 to 4.".to_string()),
        },
    }
}

/// A width in pixels as a style, never wider than its place.
fn width(value: &Value) -> Result<Option<u64>, String> {
    match value.get("width") {
        None => Ok(None),
        Some(width) => match width.as_u64() {
            Some(width @ 40..=4000) => Ok(Some(width)),
            _ => Err("\"width\" is a number of pixels, such as 360.".to_string()),
        },
    }
}

/// A word in a coloured frame: `"tone"` is `good`, `warn`, `bad` or nothing.
fn tag(text: &str, tone: Option<&str>) -> Drawn {
    let tone = match tone {
        None => String::new(),
        Some(tone @ ("good" | "warn" | "bad")) => format!(" data-tone=\"{tone}\""),
        Some(_) => return Err("\"tone\" is \"good\", \"warn\" or \"bad\".".to_string()),
    };
    Ok(format!(
        "<span class=\"gx-p-tag\"{tone}>{}</span>",
        esc(text)
    ))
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
