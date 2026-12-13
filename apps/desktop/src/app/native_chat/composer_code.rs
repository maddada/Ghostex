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
#[cfg(not(ghostex_web))]
const HIGHLIGHT_CACHE_LIMIT: usize = 32;

/// What the chat box's code panels were last worked out for.
#[derive(Default)]
pub(super) struct ComposerCode {
    /// The draft, the theme's lightness and the faint colour the decorations were made for.
    key: Option<(String, bool, Hsla)>,
    panels: Vec<Range<usize>>,
    /// The last `(input_id, panels, style)` pushed to `InputState::set_code_panels`, so unchanged
    /// paints skip `input.update(...)`.
    applied_panels: Option<(EntityId, Vec<Range<usize>>, Option<CodePanelStyle>)>,
    /// The text field's colour layer, with the field it belongs to.
    decorations: Option<(EntityId, TextDecorationCollection)>,
    /// Whether the decoration layer is currently empty (lets plain drafts skip updates).
    decorations_empty: bool,
    /// Each block's syntax colours by language, lightness and code, so typing outside a block
    /// never parses it again.
    highlights: HashMap<(String, bool, String), Vec<(Range<usize>, HighlightStyle)>>,
    /// The most recent highlights applied to each block index, reused (clamped) while a background
    /// tree-sitter parse runs for an edited block so typing never flashes uncoloured text.
    last_block_highlights: Vec<(String, bool, Vec<(Range<usize>, HighlightStyle)>)>,
    /// Generation counter for latest-wins background highlighting.
    #[cfg(not(ghostex_web))]
    highlight_generation: u64,
    /// In-flight background syntax highlight task; dropped (cancelled) on newer edits.
    #[cfg(not(ghostex_web))]
    highlight_task: Option<gpui::Task<()>>,
}

/// Fast pre-check: CommonMark fenced code blocks always start with ` ``` ` or `~~~`.
#[inline]
fn has_fence_marker(draft: &str) -> bool {
    draft.contains("```") || draft.contains("~~~")
}

impl NativeChatView {
    /// Keep the chat box's code panels and code colours in step with the draft it is about to
    /// paint, as `sync_composer_references` does for the pills.
    pub(super) fn sync_composer_code(&mut self, p: &ChatAppearance, cx: &mut Context<Self>) {
        let Some(input) = self.input.clone() else {
            return;
        };
        let input_id = input.entity_id();
        let stale_layer = self
            .composer_code
            .decorations
            .as_ref()
            .is_none_or(|(owner, _)| *owner != input_id);

        if !has_fence_marker(&self.draft) {
            if !self.composer_code.panels.is_empty()
                || !self.composer_code.decorations_empty
                || self.composer_code.key.is_some()
            {
                self.composer_code.panels.clear();
                self.composer_code.key = None;
                self.composer_code.last_block_highlights.clear();
                #[cfg(not(ghostex_web))]
                {
                    self.composer_code.highlight_generation =
                        self.composer_code.highlight_generation.wrapping_add(1);
                    self.composer_code.highlight_task = None;
                }
                if let Some((owner, layer)) = &self.composer_code.decorations
                    && *owner == input_id
                {
                    layer.set(Vec::new(), cx);
                }
                self.composer_code.decorations_empty = true;
            }
            let needs_panel_clear =
                self.composer_code
                    .applied_panels
                    .as_ref()
                    .is_none_or(|(owner, panels, style)| {
                        *owner != input_id || !panels.is_empty() || style.is_some()
                    });
            if needs_panel_clear {
                input.update(cx, |input, cx| input.set_code_panels(Vec::new(), None, cx));
                self.composer_code.applied_panels = Some((input_id, Vec::new(), None));
            }
            return;
        }

        let faint = p.muted.opacity(0.7);
        let key_matches = self
            .composer_code
            .key
            .as_ref()
            .is_some_and(|(d, light, f)| d == &self.draft && *light == p.light && *f == faint);

        if !key_matches || stale_layer {
            let blocks = fenced_code_blocks(&self.draft);
            self.composer_code.panels = blocks.iter().map(|block| block.range.clone()).collect();
            let (decorations, misses) = build_decorations(
                &self.draft,
                &blocks,
                p.light,
                faint,
                &self.composer_code.highlights,
                &mut self.composer_code.last_block_highlights,
            );
            self.composer_code.decorations_empty = decorations.is_empty();
            match &self.composer_code.decorations {
                Some((owner, layer)) if *owner == input_id => layer.set(decorations, cx),
                _ => {
                    let layer = input.update(cx, |input, cx| {
                        input.create_decorations_collection(decorations, cx)
                    });
                    self.composer_code.decorations = Some((input_id, layer));
                }
            }
            self.composer_code.key = Some((self.draft.clone(), p.light, faint));

            #[cfg(not(ghostex_web))]
            if !misses.is_empty() {
                self.composer_code.highlight_generation =
                    self.composer_code.highlight_generation.wrapping_add(1);
                let generation = self.composer_code.highlight_generation;
                let expected_draft = self.draft.clone();
                let expected_light = p.light;
                self.composer_code.highlight_task = Some(cx.spawn(async move |this, cx| {
                    let computed = cx
                        .background_executor()
                        .spawn(async move {
                            misses
                                .into_iter()
                                .map(|(language, light, code)| {
                                    let styles = syntax_styles(&language, &code, light);
                                    ((language, light, code), styles)
                                })
                                .collect::<Vec<_>>()
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if this.composer_code.highlight_generation != generation {
                            return;
                        }
                        this.composer_code.highlight_task = None;
                        for (cache_key, styles) in computed {
                            if this.composer_code.highlights.len() >= HIGHLIGHT_CACHE_LIMIT {
                                this.composer_code.highlights.clear();
                            }
                            this.composer_code.highlights.insert(cache_key, styles);
                        }
                        if this.draft != expected_draft {
                            return;
                        }
                        let Some(input) = this.input.clone() else {
                            return;
                        };
                        let input_id = input.entity_id();
                        let blocks = fenced_code_blocks(&this.draft);
                        let (decorations, _) = build_decorations(
                            &this.draft,
                            &blocks,
                            expected_light,
                            faint,
                            &this.composer_code.highlights,
                            &mut this.composer_code.last_block_highlights,
                        );
                        this.composer_code.decorations_empty = decorations.is_empty();
                        if let Some((owner, layer)) = &this.composer_code.decorations
                            && *owner == input_id
                        {
                            layer.set(decorations, cx);
                        }
                        this.notify_composer(cx);
                    });
                }));
            } else {
                self.composer_code.highlight_task = None;
            }
            #[cfg(ghostex_web)]
            let _ = misses;
        }

        let style = (!self.composer_code.panels.is_empty()).then(|| CodePanelStyle {
            font: gpui::font(super::fonts::CHAT_MONO),
            background: super::markdown_style::fenced_code_fill(p),
            border: Some(p.border),
            corner_radius: px(8.0 * p.scale),
            inset_x: composer_code_inset(p.scale),
        });
        let needs_panel_update =
            self.composer_code
                .applied_panels
                .as_ref()
                .is_none_or(|(owner, panels, prev_style)| {
                    *owner != input_id
                        || *panels != self.composer_code.panels
                        || *prev_style != style
                });
        if needs_panel_update {
            let panels = self.composer_code.panels.clone();
            self.composer_code.applied_panels = Some((input_id, panels.clone(), style.clone()));
            input.update(cx, |input, cx| input.set_code_panels(panels, style, cx));
        }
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

/// The fence lines in the faint colour and each block's cached code colours, returning any
/// uncached `(language, light, code)` blocks to highlight off the UI thread.
fn build_decorations(
    draft: &str,
    blocks: &[FencedCodeBlock],
    light: bool,
    faint: Hsla,
    cache: &HashMap<(String, bool, String), Vec<(Range<usize>, HighlightStyle)>>,
    last_block_highlights: &mut Vec<(String, bool, Vec<(Range<usize>, HighlightStyle)>)>,
) -> (Vec<TextDecoration>, Vec<(String, bool, String)>) {
    let fence = HighlightStyle {
        color: Some(faint),
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut misses = Vec::new();
    let mut next_last = Vec::with_capacity(blocks.len());
    for (block_idx, block) in blocks.iter().enumerate() {
        out.push(TextDecoration::new(block.open_fence.clone(), fence));
        if let Some(close) = &block.close_fence {
            out.push(TextDecoration::new(close.clone(), fence));
        }
        let code = &draft[block.code.clone()];
        let Some(language) = block.language.as_deref().map(grammar_name) else {
            next_last.push((String::new(), light, Vec::new()));
            continue;
        };
        if code.is_empty() {
            next_last.push((language.to_string(), light, Vec::new()));
            continue;
        }
        let cache_key = (language.to_string(), light, code.to_string());
        if let Some(styles) = cache.get(&cache_key) {
            next_last.push((language.to_string(), light, styles.clone()));
            for (range, style) in styles {
                if !range.is_empty() {
                    out.push(TextDecoration::new(
                        block.code.start + range.start..block.code.start + range.end,
                        *style,
                    ));
                }
            }
        } else {
            misses.push(cache_key);
            // Reuse the previous highlights for this block (clamped to the current code length and
            // valid UTF-8 char boundaries) while the background parse finishes so typing never
            // flashes uncoloured text.
            if let Some((prev_lang, prev_light, prev_styles)) = last_block_highlights.get(block_idx)
                && prev_lang == language
                && *prev_light == light
            {
                let code_len = code.len();
                let mut kept = Vec::new();
                for (range, style) in prev_styles {
                    let mut start = range.start.min(code_len);
                    let mut end = range.end.min(code_len);
                    while start > 0 && !code.is_char_boundary(start) {
                        start -= 1;
                    }
                    while end > start && !code.is_char_boundary(end) {
                        end -= 1;
                    }
                    if start < end {
                        kept.push((start..end, *style));
                        out.push(TextDecoration::new(
                            block.code.start + start..block.code.start + end,
                            *style,
                        ));
                    }
                }
                next_last.push((language.to_string(), light, kept));
            } else {
                next_last.push((language.to_string(), light, Vec::new()));
            }
        }
    }
    *last_block_highlights = next_last;
    (out, misses)
}

/// `code`'s syntax colours in the transcript's code theme. A language with no grammar stays
/// plain, rather than asking the highlighter for one (it logs a warning every time it falls back).
#[cfg(not(ghostex_web))]
fn syntax_styles(language: &str, code: &str, light: bool) -> Vec<(Range<usize>, HighlightStyle)> {
    crate::app::native_docs::grammars::register();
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
