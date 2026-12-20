//! The Files view while Broadcast mode is on: a file whose name says it holds secrets is covered
//! until the user shows it, a text file whose text the screen detector finds values in is shown
//! masked and read-only, and a file shown in the embed page (HTML, drawings, media) is covered
//! like any web page. The table, JSON and search views mask their values where they draw them
//! (data_table.rs, json_view.rs, project_search_view.rs).
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the Files editor is an editable text box (gpui-component's `Editor`, zorite's live Markdown editor) that can only draw its own buffer, so a mask can't be laid over its text without changing the file. While Broadcast mode is on, a file with values in it is drawn by this view instead, read-only, with one bullet per character so its lines keep their shape; editing comes back when Broadcast mode turns off (OrcDev: no hover or click reveal). A file the detector finds nothing in keeps its editor.
//! SEE-ALSO: app/broadcast_cover.rs (the covers and `secret_file_name`), packages/gx-chat-core/src/screen_mask/ (the detector).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _,
    div, px, uniform_list,
};

use super::palette::DocsPalette;
use super::state::DocsFileKind;
use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::{CoverKey, broadcast_covers, secret_file_name};

/// A text's masked lines, kept while the text and the known values stay the same.
struct MaskedText {
    text_hash: u64,
    known_generation: u64,
    /// `None` when the detector found nothing: the editor stays.
    lines: Option<Rc<Vec<SharedString>>>,
}

thread_local! {
    static MASKED: RefCell<HashMap<String, MaskedText>> = RefCell::new(HashMap::new());
}

fn text_hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// `text`'s lines masked one bullet per character, or `None` when nothing in it is masked.
fn masked_lines(path: &str, text: &str) -> Option<Rc<Vec<SharedString>>> {
    let text_hash = text_hash(text);
    let known_generation = ghostex_gx_chat_core::screen_mask::known_values_generation();
    MASKED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(entry) = cache.get(path)
            && entry.text_hash == text_hash
            && entry.known_generation == known_generation
        {
            return entry.lines.clone();
        }
        let lines = match ghostex_gx_chat_core::screen_mask::mask_text_cells(text) {
            std::borrow::Cow::Borrowed(_) => None,
            std::borrow::Cow::Owned(masked) => Some(Rc::new(
                masked
                    .lines()
                    .map(|line| SharedString::from(line.to_string()))
                    .collect(),
            )),
        };
        cache.insert(
            path.to_string(),
            MaskedText {
                text_hash,
                known_generation,
                lines: lines.clone(),
            },
        );
        lines
    })
}

impl GhostexGpuiApp {
    /// What the Files view draws in place of the open file while Broadcast mode is on, or `None`
    /// when the file is drawn as always.
    pub(super) fn render_native_docs_broadcast_body(
        &mut self,
        p: &DocsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !crate::app::screenshot_mode::screenshot_mode_on() {
            MASKED.with(|cache| cache.borrow_mut().clear());
            return None;
        }
        let document = self.native_docs.active_document()?;
        let path = document.path.to_string();
        let key = CoverKey::File(path.clone());
        if secret_file_name(&path) && broadcast_covers(&key) {
            let app = cx.entity().downgrade();
            return Some(crate::app::broadcast_cover::broadcast_file_cover_card(
                format!("native-docs-broadcast-cover-{path}"),
                move |_, cx| {
                    crate::app::broadcast_cover::allow_broadcast_cover_key(key.clone());
                    let _ = app.update(cx, |app, cx| app.native_docs_notify(cx));
                },
            ));
        }
        let text = match document.kind {
            DocsFileKind::Text => document
                .editor
                .as_ref()
                .map(|editor| editor.read(cx).value().to_string())?,
            DocsFileKind::Markdown => document
                .live
                .as_ref()
                .map(|live| live.read(cx).text().to_string())?,
            _ => return None,
        };
        let lines = masked_lines(&path, &text)?;
        Some(render_masked_text(&path, lines, p))
    }

    /// Whether the embed page's file (HTML, a drawing, media) is covered: the page is hidden and
    /// the Files view draws the cover in its place.
    pub(crate) fn native_docs_embed_cover_key(&self) -> Option<CoverKey> {
        let document = self.native_docs.active_document()?;
        let embedded = matches!(
            document.kind,
            DocsFileKind::Html
                | DocsFileKind::Excalidraw
                | DocsFileKind::Video
                | DocsFileKind::Audio
                | DocsFileKind::Pdf
                | DocsFileKind::BrowserImage
                | DocsFileKind::Font
                | DocsFileKind::Page
        );
        embedded.then(|| CoverKey::File(document.path.to_string()))
    }

    /// The embed page's cover, when Broadcast mode covers it.
    pub(super) fn render_native_docs_embed_cover(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self
            .native_docs_embed_cover_key()
            .filter(broadcast_covers)?;
        let app = cx.entity().downgrade();
        Some(crate::app::broadcast_cover::broadcast_embed_cover_card(
            format!("native-docs-embed-cover-{key:?}"),
            move |_, cx| {
                let key = key.clone();
                let _ = app.update(cx, |app, cx| app.allow_broadcast_covered_page(key, cx));
            },
        ))
    }
}

/// The masked file: a line saying why it can't be edited now, then its lines in the Files mono
/// font.
fn render_masked_text(path: &str, lines: Rc<Vec<SharedString>>, p: &DocsPalette) -> AnyElement {
    let count = lines.len();
    let text = p.text;
    let line_height = 20.0 * crate::ui_fonts::files_zoom_scale();
    let list = uniform_list(
        SharedString::from(format!("native-docs-broadcast-masked-{path}")),
        count,
        move |range, _, _| {
            range
                .map(|ix| {
                    div()
                        .h(px(line_height))
                        .px(px(12.0))
                        .whitespace_nowrap()
                        .text_color(text)
                        .child(lines[ix].clone())
                        .into_any_element()
                })
                .collect()
        },
    )
    .size_full();
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(p.border)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(ghostex_i18n::tr(
                    "Values are masked while broadcasting. Turn Broadcast mode off to edit this file.",
                )),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .font_family(p.mono_font.clone())
                .text_size(px(crate::ui_fonts::files_text_size()))
                .child(list),
        )
        .into_any_element()
}
