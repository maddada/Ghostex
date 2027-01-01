//! A page made of parts: the file `ghostex visual build` writes, what publishing takes out of it, and
//! drawing it again with today's parts when it is opened.
//!
//! The page's body is one stretch between two comments: its list of parts as JSON, then the markup
//! drawn from it. Everything that reads stored pages (questions, search, thumbnails, numbers) reads
//! that markup; only the reader's copy is drawn anew.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! - Drawing anew must never make a page worse than it is: a list this version can't read (a page from a newer Ghostex, a part that is gone) leaves the markup the page was published with.
//! - The numbers a page got when it was published (Q numbers, section numbers) live in its markup only, so they are carried over from there.
//! - Readers get no list: it is of no use to them, and it would double a page's words for whoever searches it.
//! SEE-ALSO: mod.rs (what may change in a part), server/src/visual_pages/serve.rs `render` (every way a page is shown goes through it), prepare.rs `prepare_document`.

use std::{ops::Range, path::Path};

use serde_json::{json, Map, Value};

use super::{
    esc, field, field_lines, line,
    media::{renamed, Kept, Media, Taking, KEPT_ATTRIBUTE},
    script_json, Draw, Drawn,
};
use crate::visual_pages::{
    markup, prepare::parse_start_tag, question_numbers, section_numbers,
    videos::scan::media_elements,
};

const OPEN: &str = "<!--gx-parts-->";
const CLOSE: &str = "<!--/gx-parts-->";
const LIST: &str = "<script type=\"application/json\" id=\"gx-parts\">";
/// What this version writes. A higher number is a list it can't read.
const VERSION: u64 = 1;

/// Whether a spec for `ghostex visual build` is made of parts.
pub(crate) fn is_spec(spec: &Value) -> bool {
    spec.get("parts").is_some_and(Value::is_array)
}

/// The stretch of `html` that holds the parts, and its list.
fn find(html: &str) -> Option<(Range<usize>, Value)> {
    let start = html.find(OPEN)?;
    let list = start + OPEN.len() + LIST.len();
    let end = html.rfind(CLOSE)? + CLOSE.len();
    if !html[start + OPEN.len()..].starts_with(LIST) {
        return None;
    }
    let close = list + html.get(list..end)?.find("</script>")?;
    let list: Value = serde_json::from_str(&html[list..close]).ok()?;
    Some((start..end, list))
}

/// `html` with its parts as they are drawn now, for good: without the list they could be drawn anew from.
pub(crate) fn as_drawn(html: &str) -> String {
    let Some((stretch, _)) = find(html) else {
        return html.to_string();
    };
    let list = stretch.start + OPEN.len();
    let drawn = html[list..]
        .find("</script>")
        .map_or(list, |end| list + end + "</script>".len());
    let close = stretch.end - CLOSE.len();
    [
        &html[..stretch.start],
        &html[drawn..close],
        &html[stretch.end..],
    ]
    .concat()
}

/// What a page can have beside its parts.
const FIELDS: [&str; 5] = ["title", "area", "summary", "chips", "parts"];

/// The parts of `spec` drawn: styles, the page's head and body, and scripts. `strict` while an agent
/// writes it: a field nobody knows is refused then, instead of leaving out what it says.
fn draw(spec: &Value, media: &mut dyn Media, strict: bool) -> Drawn {
    if let Some(other) = spec
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, _)| name)
        .find(|name| strict && !FIELDS.contains(&name.as_str()))
    {
        return Err(format!(
            "A page has no field \"{other}\": it has {}.",
            FIELDS.join(", ")
        ));
    }
    let title = field(spec, "title").ok_or(
        "The spec needs a \"title\": what the page asks or shows, such as \"Sidebar: where the pin button goes\".",
    )?;
    let mut page = Draw::new(media);
    page.strict = strict;
    let body = page.parts(spec.get("parts").unwrap_or(&Value::Null))?;
    let mut head = String::new();
    if let Some(area) = field(spec, "area") {
        head.push_str(&format!("<span class=\"gx-eyebrow\">{}</span>", esc(&area)));
    }
    head.push_str(&format!("<h1>{}</h1>", esc(&title)));
    if let Some(summary) = field(spec, "summary") {
        head.push_str(&format!("<p class=\"gx-lede\">{}</p>", line(&summary)));
    }
    let chips = field_lines(spec, "chips");
    if !chips.is_empty() {
        head.push_str(&format!(
            "<div class=\"gx-chips\">{}</div>",
            chips
                .iter()
                .map(|chip| format!("<span class=\"gx-chip\">{}</span>", esc(chip)))
                .collect::<String>()
        ));
    }
    let frame = if page.questions.is_empty() {
        "gx-page"
    } else {
        "gx-questions"
    };
    let css = if page.css.is_empty() {
        String::new()
    } else {
        format!("<style>\n{}</style>\n", page.css.concat())
    };
    let js = page
        .js
        .iter()
        .map(|js| format!("<script>\n{js}</script>\n"))
        .collect::<String>();
    Ok(format!(
        "{css}<{frame}>\n<header>{head}</header>\n{body}</{frame}>\n{js}{}",
        page.scripts
    ))
}

/// The list as it stands in the page. A path at the start of a text is written so that the step that
/// looks for local pictures in the whole page (prepare.rs) doesn't take it for one.
fn stretch(spec: &Value, media: &Map<String, Value>, drawn: &str) -> String {
    let list = script_json(&json!({ "v": VERSION, "page": spec, "media": media }));
    let mut quiet = String::with_capacity(list.len());
    let mut rest = list.as_str();
    while let Some(quote) = rest.find('"') {
        let (before, after) = rest.split_at(quote + 1);
        quiet.push_str(before);
        rest = after;
        let bytes = after.as_bytes();
        let local = (bytes.first() == Some(&b'/') && !after.starts_with("/visual/"))
            || (bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':'));
        if local {
            quiet.push_str(&format!("\\u{:04x}", bytes[0]));
            rest = &after[1..];
        }
    }
    quiet.push_str(rest);
    format!("{OPEN}{LIST}{quiet}</script>\n{drawn}{CLOSE}")
}

/// The HTML file for `spec`; `folder` is where its files are looked for.
pub(crate) fn build(spec: &Value, folder: &Path) -> Drawn {
    let mut media = Taking::new(folder, false, Map::new());
    let drawn = draw(spec, &mut media, true)?;
    let mut spec = spec.clone();
    renamed(&mut spec, &media.instead);
    Ok(format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
<meta name=\"generator\" content=\"ghostex visual build\">
<title>{}</title>
</head>
<body>
{}
</body>
</html>
",
        esc(&field(&spec, "title").unwrap_or_default()),
        stretch(&spec, &Map::new(), &drawn),
    ))
}

/// A page file on its way to being published: its pictures move beside the page, and it is drawn
/// with today's parts. `None` when it isn't made of parts, or by a newer Ghostex.
pub(in crate::visual_pages) fn take_in(
    source: &str,
    folder: &Path,
) -> Result<Option<String>, String> {
    let Some((range, list)) = find(source).filter(|(_, list)| list["v"] == json!(VERSION)) else {
        return Ok(None);
    };
    let kept = list["media"].as_object().cloned().unwrap_or_default();
    let mut media = Taking::new(folder, true, kept);
    let drawn = draw(&list["page"], &mut media, false)?;
    let mut spec = list["page"].clone();
    renamed(&mut spec, &media.instead);
    let drawn = numbered(&source[range.clone()], drawn);
    Ok(Some(format!(
        "{}{}{}",
        &source[..range.start],
        stretch(&spec, &media.kept, &drawn),
        &source[range.end..]
    )))
}

/// Keeps the player each recording got from the media step (videos/), so that it is there when the
/// page is drawn again.
pub(in crate::visual_pages) fn settle(html: String) -> String {
    if !html.contains(KEPT_ATTRIBUTE) {
        return html;
    }
    let Some((range, mut list)) = find(&html) else {
        return html;
    };
    let mut players = Vec::new();
    for element in media_elements(&html[range.clone()]) {
        if let Some(number) = element.attribute(KEPT_ATTRIBUTE) {
            players.push((
                number.to_string(),
                html[range.clone()][element.range.clone()].to_string(),
            ));
        }
    }
    // A recording Ghostex can't play in the page became a tile that opens it.
    for token in markup::tokens(&html[range.clone()]) {
        let markup::Token::Start(link) = token else {
            continue;
        };
        let stretch = &html[range.clone()];
        let tag = parse_start_tag(stretch, link.start).filter(|_| link.name == "a");
        let number = tag
            .as_ref()
            .filter(|tag| tag.attribute("data-gx-video-tile").is_some())
            .and_then(|tag| tag.attribute(KEPT_ATTRIBUTE));
        if let (Some(number), Some(end)) = (number, stretch[link.start..].find("</a>")) {
            let tile = &stretch[link.start..link.start + end + "</a>".len()];
            players.push((number.to_string(), tile.to_string()));
        }
    }
    let Some(media) = list["media"].as_object_mut() else {
        return html;
    };
    for (number, player) in players {
        media.insert(number, json!({ "video": player }));
    }
    let media = std::mem::take(media);
    let Some(drawn) = html[range.clone()].find("</script>\n") else {
        return html;
    };
    let drawn = &html[range.start + drawn + "</script>\n".len()..range.end - CLOSE.len()];
    format!(
        "{}{}{}",
        &html[..range.start],
        stretch(&list["page"], &media, drawn),
        &html[range.end..]
    )
}

/// `html`, a stored page, as a reader gets it: drawn with today's parts, without its list.
/// `None` when it isn't made of parts.
pub(crate) fn today(html: &str) -> Option<String> {
    let (range, list) = find(html)?;
    let stored = &html[range.clone()];
    let published = stored.find("</script>\n").map_or("", |at| {
        &stored[at + "</script>\n".len()..stored.len() - CLOSE.len()]
    });
    let drawn = (list["v"] == json!(VERSION))
        .then(|| {
            let media = list["media"].as_object().cloned().unwrap_or_default();
            draw(&list["page"], &mut Kept(&media), false).ok()
        })
        .flatten()
        .map(|drawn| numbered(published, drawn));
    Some(format!(
        "{}{}{}",
        &html[..range.start],
        drawn.as_deref().unwrap_or(published),
        &html[range.end..]
    ))
}

/// `drawn` with the numbers `before` has.
fn numbered(before: &str, drawn: String) -> String {
    let drawn = question_numbers::keep_question_numbers(before, &drawn);
    if section_numbers::section_numbers(before).is_empty() {
        drawn
    } else {
        section_numbers::number_sections(&drawn, Some(before))
    }
}
