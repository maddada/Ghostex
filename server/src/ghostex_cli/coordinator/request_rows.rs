//! The user's own requests on a coordinator's Live pages ("What you asked"): the words without the
//! Markdown of the pictures pasted into them, each picture as a small thumbnail at the start of
//! the row that opens full size, and long words cut at a whole word behind "Show all".
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User, on the finished-items page printing `[x] [Image #1](/home/…/1796567440936.jpg) words...`: "please lets not show image like this". They picked "A. Small thumbnail" (Q695): a picture becomes a small rounded thumbnail at the start of its request that opens full size when clicked, its link text and path never show, and a picture whose file is gone is left out. Already decided on that page: no `[x]`/`[ ]` marks (an open request gets a quiet "Not done" at the end), and the words are cut at a whole word with a "Show all" that opens the rest in place.
//! CDXC:Coordinators 2026-12-06 WHY:
//! A page's content policy loads pictures only from `data:` and `https:`, and `ghostex show` would embed a local screenshot at its full size, so each picture is embedded here as one scaled-down JPEG (`VIEW_MAX_SIDE`, smaller once a page's pictures pass `PAGE_PICTURE_BUDGET`) and drawn 64x44. It is a plain `<img>`, not a link, because the page window's and the phone's picture viewers open a clicked plain picture full size (apps/desktop/src/app/window/visual_page_modal/page_script.js, apps/mobile/app/src/chat/native/cards/pageSheetScript.ts) and skip pictures inside links; the page's own small viewer opens it only when no viewer took the click (a plain browser).

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
};

use base64::Engine as _;
use serde_json::Value;

use super::item_page::esc;
use crate::ghostex_cli::agents;

/// Characters of the words shown before "Show all".
const WORDS_SHOWN: usize = 160;
/// Longest side of an embedded picture while the page is within its budget.
const VIEW_MAX_SIDE: u32 = 1280;
/// Longest side of an embedded picture once the page's pictures pass the budget.
const SMALL_MAX_SIDE: u32 = 320;
/// Bytes of embedded request pictures (as base64) a page holds before the rest are embedded small.
const PAGE_PICTURE_BUDGET: usize = 2 * 1024 * 1024;
const JPEG_QUALITY: u8 = 78;
/// Files larger than this are not read.
const PICTURE_FILE_MAX_BYTES: u64 = 32 * 1024 * 1024;
const PICTURE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];

/// One request's words with its pictures taken out.
pub(super) struct CleanRequest {
    pub(super) words: String,
    pub(super) pictures: Vec<PathBuf>,
}

/// Ghostex's pictures folder (`<app data>/i`), where pasted pictures are saved.
pub(super) fn pictures_folder() -> Option<PathBuf> {
    let folder = crate::paths::get_gxserver_paths(None)
        .app_data_dir
        .join("i");
    std::fs::canonicalize(folder).ok()
}

/// Takes every picture reference out of `text`: `[Image #N](path)` (with or without a leading
/// `!`), and any other Markdown image or link whose target is a picture file in
/// `pictures_folder`. Pictures that exist come back in order; a missing one is dropped quietly.
/// A picture link cut off by the stored text's length limit is dropped too.
pub(super) fn clean_request(text: &str, pictures_folder: Option<&Path>) -> CleanRequest {
    let mut words = String::with_capacity(text.len());
    let mut pictures = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (before, from_bracket) = rest.split_at(open);
        let Some((label, target, after)) = markdown_link(from_bracket) else {
            if is_cut_picture_link(from_bracket) {
                words.push_str(before.strip_suffix('!').unwrap_or(before));
                rest = "";
                break;
            }
            words.push_str(before);
            words.push('[');
            rest = &from_bracket[1..];
            continue;
        };
        let image_label = is_image_label(label);
        let picture_file = has_picture_extension(target);
        if !image_label && !(picture_file && inside(target, pictures_folder)) {
            words.push_str(before);
            words.push_str(&from_bracket[..from_bracket.len() - after.len()]);
            rest = after;
            continue;
        }
        words.push_str(before.strip_suffix('!').unwrap_or(before));
        words.push(' ');
        if let Some(path) = existing_picture(target) {
            if !pictures.contains(&path) {
                pictures.push(path);
            }
        }
        rest = after;
    }
    words.push_str(rest);
    // Every other link (a Live page, a thread, a file) reads as its label.
    let words = ghostex_gx_chat_core::transcript::reference_words::reference_words(&words)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    CleanRequest { words, pictures }
}

/// `[label](target)` at the start of `text`: the label, the target and the text after it.
fn markdown_link(text: &str) -> Option<(&str, &str, &str)> {
    let close = text.find(']')?;
    let label = &text[1..close];
    if label.contains('[') || label.contains('\n') {
        return None;
    }
    let tail = text[close + 1..].strip_prefix('(')?;
    let end = tail.find(')')?;
    let target = tail[..end].trim();
    let target = target
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(target);
    Some((label, target, &tail[end + 1..]))
}

/// Whether `text` is a picture link the stored text's length limit cut off (`[Image #2](/ho…` to
/// the end).
fn is_cut_picture_link(text: &str) -> bool {
    let Some(close) = text.find(']') else {
        return false;
    };
    text[close + 1..]
        .strip_prefix('(')
        .is_some_and(|tail| is_image_label(&text[1..close]) && !tail.contains(')'))
}

fn is_image_label(label: &str) -> bool {
    label
        .trim()
        .strip_prefix("Image #")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn has_picture_extension(target: &str) -> bool {
    Path::new(target)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PICTURE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn inside(target: &str, folder: Option<&Path>) -> bool {
    let Some(folder) = folder else {
        return false;
    };
    std::fs::canonicalize(target).is_ok_and(|file| file.starts_with(folder))
}

fn existing_picture(target: &str) -> Option<PathBuf> {
    let path = Path::new(target);
    if !path.is_absolute() {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= PICTURE_FILE_MAX_BYTES).then(|| path.to_path_buf())
}

/// The pictures embedded so far on one page, so each is encoded once and the page stays small.
#[derive(Default)]
pub(super) struct PagePictures {
    encoded: HashMap<PathBuf, Option<String>>,
    used: usize,
}

impl PagePictures {
    /// `path` as a JPEG `data:` URI, or `None` when it is not a picture that decodes.
    fn data_uri(&mut self, path: &Path) -> Option<String> {
        if let Some(known) = self.encoded.get(path) {
            return known.clone();
        }
        let side = if self.used < PAGE_PICTURE_BUDGET {
            VIEW_MAX_SIDE
        } else {
            SMALL_MAX_SIDE
        };
        let uri = encode_picture(path, side);
        if let Some(uri) = &uri {
            self.used += uri.len();
        }
        self.encoded.insert(path.to_path_buf(), uri.clone());
        uri
    }
}

fn encode_picture(path: &Path, max_side: u32) -> Option<String> {
    let picture = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let picture = if picture.width() > max_side || picture.height() > max_side {
        picture.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    // JPEG has no transparency: see-through pixels are laid on a neutral gray, as the page kit
    // does for a pasted picture's preview.
    let rgba = picture.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, pixel) in rgba.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        let mix = |c: u8| ((u32::from(c) * u32::from(a) + 128 * u32::from(255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([mix(r), mix(g), mix(b)]));
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut bytes), JPEG_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// One `<li>` of "What you asked" for a `requests.rows` entry, or `None` when it has neither
/// words nor a picture left to show.
pub(super) fn request_row_html(
    request: &Value,
    folder: Option<&Path>,
    pictures: &mut PagePictures,
) -> Option<String> {
    let clean = clean_request(agents::text(request, "text"), folder);
    let thumbs: Vec<String> = clean
        .pictures
        .iter()
        .filter_map(|path| pictures.data_uri(path))
        .map(|uri| format!("<img class=\"gx-ask-pic\" src=\"{uri}\" alt=\"Picture you sent\">"))
        .collect();
    if clean.words.is_empty() && thumbs.is_empty() {
        return None;
    }
    let mut html = String::from("        <li class=\"gx-ask\">");
    if !thumbs.is_empty() {
        html.push_str("<span class=\"gx-ask-pics\">");
        html.push_str(&thumbs.concat());
        html.push_str("</span>");
    }
    html.push_str("<span class=\"gx-ask-words\">");
    let (head, tail) = split_words(&clean.words, WORDS_SHOWN);
    html.push_str(&esc(head));
    if !tail.is_empty() {
        html.push_str(&format!(
            "<span class=\"gx-ask-cut\">…</span><span class=\"gx-ask-rest\" hidden>{}</span> <button type=\"button\" class=\"gx-ask-all\">Show all</button>",
            esc(tail)
        ));
    }
    if request["done"] != true {
        html.push_str(" <span class=\"gx-ask-open\">Not done</span>");
    }
    html.push_str("</span></li>\n");
    Some(html)
}

/// `words` cut at the last whole word within `max_chars`; the tail keeps its leading space.
fn split_words(words: &str, max_chars: usize) -> (&str, &str) {
    let Some((limit, _)) = words.char_indices().nth(max_chars) else {
        return (words, "");
    };
    let cut = words[..limit]
        .rfind(' ')
        .filter(|at| *at > 0)
        .unwrap_or(limit);
    words.split_at(cut)
}

/// Styles and the small script the request rows need, added once to a page that has them.
pub(super) const REQUEST_ROWS_STYLE: &str = ".gx-item-asks ul.gx-ask-list{list-style:none;padding-left:0;margin:4px 0 8px}\n.gx-ask{display:flex;gap:12px;align-items:flex-start;margin:0 0 8px;min-width:0}\n.gx-ask-pics{display:flex;flex-wrap:wrap;gap:6px;flex:none;max-width:50%}\n.gx-ask-pic{display:block;width:64px;height:44px;object-fit:cover;border-radius:6px;border:1px solid var(--gx-line);box-sizing:border-box;cursor:zoom-in}\n.gx-ask-words{min-width:0;overflow-wrap:anywhere}\n.gx-ask-all{padding:0;border:0;background:none;color:var(--gx-muted);font:inherit;cursor:pointer;white-space:nowrap}\n.gx-ask-all:hover{color:var(--gx-fg)}\n.gx-ask-open{color:var(--gx-muted);white-space:nowrap}\n.gx-ask-view{position:fixed;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;padding:24px;box-sizing:border-box;background:color-mix(in srgb,var(--gx-bg) 92%,transparent);cursor:zoom-out}\n.gx-ask-view img{max-width:100%;max-height:100%;border-radius:8px;border:1px solid var(--gx-line)}\n";

pub(super) const REQUEST_ROWS_SCRIPT: &str = "<script>\ndocument.addEventListener(\"click\",function(e){var t=e.target;if(!t||!t.closest)return;var all=t.closest(\".gx-ask-all\");if(all){var row=all.parentNode,cut=row.querySelector(\".gx-ask-cut\"),rest=row.querySelector(\".gx-ask-rest\");if(cut)cut.remove();if(rest)rest.hidden=false;all.remove();return;}\nif(!(t instanceof HTMLImageElement)||!t.classList.contains(\"gx-ask-pic\")||e.button!==0)return;\n/* The page window's and the phone's picture viewers take this click and cancel it; only a plain browser gets this small viewer. */\nsetTimeout(function(){if(e.defaultPrevented)return;var v=document.createElement(\"div\");v.className=\"gx-ask-view\";v.setAttribute(\"data-gx-no-viewer\",\"\");var i=document.createElement(\"img\");i.src=t.src;i.alt=t.alt;v.append(i);function close(){v.remove();document.removeEventListener(\"keydown\",key);}function key(k){if(k.key===\"Escape\")close();}v.addEventListener(\"click\",close);document.addEventListener(\"keydown\",key);document.body.append(v);},0);});\n</script>\n";

#[cfg(test)]
mod tests {
    use super::clean_request;

    #[test]
    fn links_read_as_their_labels_and_pictures_leave_the_words() {
        let words = |text: &str| clean_request(text, None).words;
        assert_eq!(words("[Image #1](/gone/1.png) fix it"), "fix it");
        assert_eq!(
            words("like [Pricing](page:0123456789abcdef0123456789abcdef) in [Orders](S1u:P2alb:G6vgz), see [notes](</home/m/My notes.md>)"),
            "like Pricing in Orders, see notes"
        );
    }
}
