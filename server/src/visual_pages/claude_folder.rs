//! A Live page as the small folder Claude puts on claude.ai: `index.html` with what the page's
//! author wrote, `ghostex.js` with Ghostex's own look and question kit, and `media/` with its
//! pictures and videos.
//!
//! CDXC:LivePages 2027-01-01 WHY:
//! Claude reads a page before it publishes it, and refuses one it can't read. An exported page is one file of 440 KB and more, nearly all of it Ghostex's kit and base64 pictures, so the page's own words could not be read whole. Apart, `index.html` is as short as the page itself. The kit goes into one script that adds its styles by their ids, in their order, because the Try it drawings copy the text of those styles (parts/look/tryit.js) and a linked stylesheet has none.

use std::{collections::HashMap, fs, path::Path};

use base64::{prelude::BASE64_STANDARD, Engine as _};
use serde_json::{json, Map, Value};

use crate::{domain::DomainStateError, server::AppState};

use super::{
    builtin::{BUILTIN_END, BUILTIN_START},
    exported::export_asked,
};

/// Claude takes 64 MB in one go and 32 MB a file; an older Claude Code took 16 MiB in all.
const FILM_BYTES: u64 = 12 * 1024 * 1024;
const MOST_BYTES: usize = 23 * 1024 * 1024;
/// Claude takes 255 files in one go. What is over stays inside the page.
const MOST_MEDIA: usize = 200;
/// A smaller picture stays in the page, where it is no longer than the words around it.
const SMALLEST_MEDIA: usize = 2 * 1024;

pub(crate) const INDEX: &str = "index.html";
pub(crate) const KIT: &str = "ghostex.js";

pub(crate) struct ClaudeFolder {
    pub(crate) page_id: String,
    pub(crate) title: String,
    /// Every file beside `index.html`, by its path in the folder.
    pub(crate) files: Vec<String>,
}

/// Writes the page `params` ask for (`export_asked`) into `folder`. BLOCKING.
pub(crate) fn write_claude_folder(
    state: &AppState,
    params: &Map<String, Value>,
    folder: &Path,
) -> Result<ClaudeFolder, DomainStateError> {
    let page = export_asked(state, params, FILM_BYTES)?;
    if page.html.len() > MOST_BYTES {
        return Err(DomainStateError::bad_request(
            "This page is too big for claude.ai. Use This computer, or save it as a web page.",
        ));
    }
    let parts = split(page.html);
    let unwritten = |error: std::io::Error| DomainStateError {
        code: "internalError",
        message: format!("The page could not be saved for Claude: {error}"),
    };
    let mut files = Vec::new();
    fs::create_dir_all(folder.join("media")).map_err(unwritten)?;
    fs::write(folder.join(INDEX), parts.index).map_err(unwritten)?;
    if let Some(kit) = parts.kit {
        fs::write(folder.join(KIT), kit).map_err(unwritten)?;
        files.push(KIT.to_string());
    }
    for (name, bytes) in parts.media {
        fs::write(folder.join(&name), bytes).map_err(unwritten)?;
        files.push(name);
    }
    Ok(ClaudeFolder {
        page_id: page.id,
        title: one_line(&page.title),
        files,
    })
}

fn one_line(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    title.chars().take(120).collect()
}

struct Parts {
    index: String,
    kit: Option<String>,
    media: Vec<(String, Vec<u8>)>,
}

fn split(mut html: String) -> Parts {
    let kit = html.find(BUILTIN_START).and_then(|start| {
        let end = start + html[start..].find(BUILTIN_END)? + BUILTIN_END.len();
        let (rest, kit) = kit_script(&html[start..end]);
        html.replace_range(start..end, &rest);
        Some(kit)
    });
    let (index, media) = media_apart(&html);
    Parts { index, kit, media }
}

/// Ghostex's block without its styles and scripts, which are one script now: a style, or a script
/// that only holds data, as what adds it, and a script as it is. The block never holds `</style>` or
/// `</script>` inside one (builtin.rs).
fn kit_script(block: &str) -> (String, String) {
    let mut rest = String::new();
    let mut kit = String::from(
        "/* Ghostex's own look and question kit, the same in every Live page. Nothing of the page's content is in here. */\n",
    );
    let mut placed = false;
    let mut at = 0;
    while let Some((start, name)) = next_tag(&block[at..]) {
        let start = at + start;
        let close = format!("</{name}>");
        let Some(open_end) = block[start..].find('>').map(|end| start + end + 1) else {
            break;
        };
        let Some(text_end) = block[open_end..].find(&close).map(|end| open_end + end) else {
            break;
        };
        rest.push_str(&block[at..start]);
        if !placed {
            rest.push_str(&format!("<script src=\"{KIT}\"></script>"));
            placed = true;
        }
        let attributes = &block[start + 1 + name.len()..open_end - 1];
        let text = &block[open_end..text_end];
        if name == "script" && attributes.trim().is_empty() {
            kit.push_str(text);
            kit.push_str("\n;\n");
        } else {
            let attribute = |name: &str| {
                let value = attributes.split_once(&format!("{name}=\""))?.1;
                Some(value.split_once('"')?.0)
            };
            kit.push_str(&format!(
                "(function(){{var e=document.createElement(\"{name}\"),a={};for(var k in a)if(a[k])e.setAttribute(k,a[k]);e.textContent={};document.head.appendChild(e)}})();\n",
                json!({ "id": attribute("id"), "type": attribute("type") }),
                json!(text),
            ));
        }
        at = text_end + close.len();
    }
    rest.push_str(&block[at..]);
    (rest, kit)
}

fn next_tag(text: &str) -> Option<(usize, &'static str)> {
    let style = text.find("<style").map(|at| (at, "style"));
    let script = text.find("<script").map(|at| (at, "script"));
    [style, script].into_iter().flatten().min()
}

/// The page with each picture, video, sound and font it holds as base64 in a file of its own.
fn media_apart(html: &str) -> (String, Vec<(String, Vec<u8>)>) {
    const MARK: &str = ";base64,";
    let mut out = String::with_capacity(html.len().min(1024 * 1024));
    let mut media: Vec<(String, Vec<u8>)> = Vec::new();
    let mut named: HashMap<&str, String> = HashMap::new();
    let mut at = 0;
    while let Some(mark) = html[at..].find(MARK).map(|found| at + found) {
        let data = mark + MARK.len();
        let end = html[data..]
            .find(|char: char| !(char.is_ascii_alphanumeric() || "+/=".contains(char)))
            .map_or(html.len(), |length| data + length);
        let source = html[at..mark]
            .rfind("data:")
            .map(|found| at + found)
            .and_then(|start| Some((start, extension(&html[start + "data:".len()..mark])?)))
            .filter(|_| end - data >= SMALLEST_MEDIA);
        let name = source.and_then(|(start, extension)| {
            if let Some(name) = named.get(&html[data..end]) {
                return Some((start, name.clone()));
            }
            if media.len() >= MOST_MEDIA {
                return None;
            }
            let bytes = BASE64_STANDARD.decode(&html[data..end]).ok()?;
            let name = format!("media/{}.{extension}", media.len() + 1);
            media.push((name.clone(), bytes));
            named.insert(&html[data..end], name.clone());
            Some((start, name))
        });
        match name {
            Some((start, name)) => {
                out.push_str(&html[at..start]);
                out.push_str(&name);
            }
            None => out.push_str(&html[at..end]),
        }
        at = end;
    }
    out.push_str(&html[at..]);
    (out, media)
}

fn extension(kind: &str) -> Option<&'static str> {
    Some(match kind.split(';').next()? {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/avif" => "avif",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/ogg" => "ogv",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "font/woff2" => "woff2",
        "font/woff" => "woff",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_keeps_its_words_and_the_rest_goes_beside_it() {
        let picture = BASE64_STANDARD.encode(vec![7u8; 3000]);
        let html = format!(
            "<head>{BUILTIN_START}<meta a><style id=\"k\">b{{}}</style><script>one()</script><script type=\"application/json\" id=\"d\">{{\"a\":1}}</script>{BUILTIN_END}</head><p>Hi</p><img src=\"data:image/png;base64,{picture}\"><img src='data:image/png;base64,{picture}'><img src=\"data:image/png;base64,AAAA\">"
        );
        let parts = split(html);
        assert_eq!(
            parts.index,
            format!("<head>{BUILTIN_START}<meta a><script src=\"ghostex.js\"></script>{BUILTIN_END}</head><p>Hi</p><img src=\"media/1.png\"><img src='media/1.png'><img src=\"data:image/png;base64,AAAA\">")
        );
        assert_eq!(
            parts.media,
            vec![("media/1.png".to_string(), vec![7u8; 3000])]
        );
        let kit = parts.kit.unwrap();
        let (style, script, data) = (
            kit.find("\"b{}\"").unwrap(),
            kit.find("one()").unwrap(),
            kit.find("application/json").unwrap(),
        );
        assert!(style < script && script < data, "{kit}");
    }
}
