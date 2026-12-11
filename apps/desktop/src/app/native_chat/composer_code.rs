//! Fenced code blocks in the chat box: a rounded shaded panel in the code font behind each block,
//! its ``` lines faint, and its code in the transcript's code colours.
//!
//! CDXC:SessionChat 2026-12-03 SEE-ALSO:
//! The user's pick ("panel, fences shown") and the fence rules live in gx-chat-core
//! `composer/code_blocks.rs`; the panel itself is the text field's `set_code_panels`
//! (`.dependencies/gpui-component/crates/base/src/input/base/code_panels.rs`). The colours are the
//! transcript's own (`markdown_style::highlight_theme`, `fenced_code_fill`), so a block looks the
//! same before and after it is sent.

use super::{appearance::ChatAppearance, state::NativeChatView};
use ghostex_gx_chat_core::composer::code_blocks::{FencedCodeBlock, fenced_code_blocks};
use gpui::{Context, EntityId, HighlightStyle, Hsla, px};
use gpui_component::input::{CodePanelStyle, TextDecoration, TextDecorationCollection};
use std::{collections::HashMap, ops::Range};

/// The most highlighted blocks kept between paints.
const HIGHLIGHT_CACHE_LIMIT: usize = 32;

/// What the chat box's code panels were last worked out for.
#[derive(Default)]
pub(super) struct ComposerCode {
    /// The draft, the theme's lightness and the faint colour the decorations were made for.
    key: Option<(String, bool, Hsla)>,
    panels: Vec<Range<usize>>,
    /// The text field's colour layer, with the field it belongs to.
    decorations: Option<(EntityId, TextDecorationCollection)>,
    /// Each block's syntax colours by language, lightness and code, so typing outside a block
    /// never parses it again.
    highlights: HashMap<(String, bool, String), Vec<(Range<usize>, HighlightStyle)>>,
}

impl NativeChatView {
    /// Keep the chat box's code panels and code colours in step with the draft it is about to
    /// paint, as `sync_composer_references` does for the pills.
    pub(super) fn sync_composer_code(&mut self, p: &ChatAppearance, cx: &mut Context<Self>) {
        let Some(input) = self.input.clone() else {
            return;
        };
        let faint = p.muted.opacity(0.7);
        let key = (self.draft.clone(), p.light, faint);
        let input_id = input.entity_id();
        let stale_layer = self
            .composer_code
            .decorations
            .as_ref()
            .is_none_or(|(owner, _)| *owner != input_id);
        if self.composer_code.key.as_ref() != Some(&key) || stale_layer {
            let blocks = fenced_code_blocks(&self.draft);
            self.composer_code.panels = blocks.iter().map(|block| block.range.clone()).collect();
            let decorations = decorations(
                &self.draft,
                &blocks,
                p.light,
                faint,
                &mut self.composer_code.highlights,
            );
            match &self.composer_code.decorations {
                Some((owner, layer)) if *owner == input_id => layer.set(decorations, cx),
                _ => {
                    let layer = input.update(cx, |input, cx| {
                        input.create_decorations_collection(decorations, cx)
                    });
                    self.composer_code.decorations = Some((input_id, layer));
                }
            }
            self.composer_code.key = Some(key);
        }
        let panels = self.composer_code.panels.clone();
        let style = (!panels.is_empty()).then(|| CodePanelStyle {
            font: gpui::font(super::fonts::CHAT_MONO),
            background: super::markdown_style::fenced_code_fill(p),
            border: Some(p.border),
            corner_radius: px(8.0 * p.scale),
            inset_x: composer_code_inset(p.scale),
        });
        input.update(cx, |input, cx| input.set_code_panels(panels, style, cx));
    }

    /// How far the text field reaches past its text on each side while the draft has a code
    /// panel: the field clips what it paints to its own box, which otherwise sits exactly on the
    /// text and cut off the panel's margin and rounded corners. `composer.rs` pads the field by
    /// this and takes it back with an equal negative margin, so the text does not move.
    pub(super) fn composer_code_outset(&self, scale: f32) -> gpui::Pixels {
        if self.composer_code.panels.is_empty() {
            px(0.0)
        } else {
            composer_code_inset(scale)
        }
    }
}

/// How far a code panel reaches past the text on the left and right.
fn composer_code_inset(scale: f32) -> gpui::Pixels {
    px(6.0 * scale)
}

/// The fence lines in the faint colour and each block's code in its language's colours.
fn decorations(
    draft: &str,
    blocks: &[FencedCodeBlock],
    light: bool,
    faint: Hsla,
    cache: &mut HashMap<(String, bool, String), Vec<(Range<usize>, HighlightStyle)>>,
) -> Vec<TextDecoration> {
    let fence = HighlightStyle {
        color: Some(faint),
        ..Default::default()
    };
    let mut out = Vec::new();
    for block in blocks {
        out.push(TextDecoration::new(block.open_fence.clone(), fence));
        if let Some(close) = &block.close_fence {
            out.push(TextDecoration::new(close.clone(), fence));
        }
        let code = &draft[block.code.clone()];
        let Some(language) = block.language.as_deref().map(grammar_name) else {
            continue;
        };
        if code.is_empty() {
            continue;
        }
        let cache_key = (language.to_string(), light, code.to_string());
        let styles = match cache.get(&cache_key) {
            Some(styles) => styles.clone(),
            None => {
                let styles = syntax_styles(language, code, light);
                if cache.len() >= HIGHLIGHT_CACHE_LIMIT {
                    cache.clear();
                }
                cache.insert(cache_key, styles.clone());
                styles
            }
        };
        out.extend(
            styles
                .into_iter()
                .filter(|(range, _)| !range.is_empty())
                .map(|(range, style)| {
                    TextDecoration::new(
                        block.code.start + range.start..block.code.start + range.end,
                        style,
                    )
                }),
        );
    }
    out
}

/// `code`'s syntax colours in the transcript's code theme. A language with no grammar stays
/// plain, rather than asking the highlighter for one (it logs a warning every time it falls back).
#[cfg(not(ghostex_web))]
fn syntax_styles(language: &str, code: &str, light: bool) -> Vec<(Range<usize>, HighlightStyle)> {
    if gpui_component::highlighter::LanguageRegistry::singleton()
        .language(language)
        .is_none()
    {
        return Vec::new();
    }
    let mut highlighter = gpui_component::highlighter::SyntaxHighlighter::new(language);
    highlighter.update(None, &gpui_component::Rope::from(code), None);
    let theme = super::markdown_style::highlight_theme(light);
    highlighter.styles(&(0..code.len()), &*theme)
}

/// The web build has no tree-sitter grammars, so its code panels keep the code's own colour.
#[cfg(ghostex_web)]
fn syntax_styles(
    _language: &str,
    _code: &str,
    _light: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    Vec::new()
}

/// The grammar for a fence's language word, for the short names people type.
fn grammar_name(language: &str) -> &str {
    match language {
        "ts" => "typescript",
        "js" => "javascript",
        "sh" | "shell" | "zsh" | "console" => "bash",
        "py" => "python",
        "rs" => "rust",
        "yml" => "yaml",
        "md" => "markdown",
        other => other,
    }
}
