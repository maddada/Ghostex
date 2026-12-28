//! Maths formulas in answers: `$…$` inside a sentence and `$$…$$` on its own line, typeset by
//! RaTeX (`math_render.rs`) and drawn inside the answer's text view as Markdown plugins.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User picked "Build now" for "Maths formulas" (Q5381; the 28 Nov proposal: "Render each formula to a picture and cache it, the way diagrams already are"; the 3 Dec card: "Docs already typesets maths (native_docs/blocks.rs), which the chat can reuse"). The user's picks on the options page (3 Dec): formulas on their own line and inside sentences are both typeset (Q5873, "both"), one on its own line sits in a card like code blocks, a Formula header with Copy (Q5874, "card"; the page recommended centred with no frame), and there is no setting, since a formula that cannot be typeset shows as written (Q5875, "always on"). Copying the answer still copies the LaTeX, because each formula keeps its source as its Markdown.
//!
//! A `$` pair only counts as a formula the way Pandoc reads it: the opening `$` has a character
//! right after it, the closing one a character right before it and no digit after it, so prices
//! such as "$5 and $10" stay text. A pair this module turns down goes back to plain prose (the text
//! view re-reads unclaimed maths as text).

use super::appearance::ChatAppearance;
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::native_modal_kit::sideways_room::sideways_scroller;
use gpui::{
    App, ClipboardItem, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, img, px, svg,
};
use gpui_component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, markdown_ast,
};
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, LazyLock, Mutex};

use super::math_render::{Formula, Typeset, render};

const BLOCK: &str = "gx-math-block";
const INLINE: &str = "gx-math-inline";

/// The parser shape of the maths plugins: unchanged frame to frame, so a text view keeps its
/// parsed document while its plugins' colours are rebuilt (`MarkdownExtensions::parser_revision`).
const PARSER_REVISION: u64 = 0x6d61_7468_0001;

/// How much larger maths is set than the text around it, as KaTeX does (1.21em).
const MATH_SCALE: f32 = 1.21;

/// The most formulas remembered before the memory starts over.
const REMEMBERED: usize = 1024;

/// What a formula node carries: its LaTeX without the dollar signs, and the real LaTeX Copy LaTeX
/// takes while Broadcast mode masked it.
struct MathSource(String, Option<String>);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    latex: String,
    display: bool,
    size: u32,
    dpr: u32,
    rgb: u32,
}

/// Every formula typeset so far, by what it was typeset as; `None` for one RaTeX could not read.
static FORMULAS: LazyLock<Mutex<HashMap<Key, Option<Arc<Formula>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `latex` typeset once and remembered. It runs while the answer is laid out, so the row's first
/// height is its real one (a formula takes a few milliseconds), the way chat text parses on the UI
/// thread (`rich_markdown::text_view`).
fn formula(latex: &str, display: bool, size: f32, dpr: f32, rgb: [u8; 3]) -> Option<Arc<Formula>> {
    let key = Key {
        latex: latex.to_owned(),
        display,
        size: size.to_bits(),
        dpr: dpr.to_bits(),
        rgb: u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]),
    };
    if let Some(found) = FORMULAS.lock().ok()?.get(&key) {
        return found.clone();
    }
    let typeset = match render(latex, display, size, dpr, rgb) {
        Typeset::Done(formula) => Some(Arc::new(formula)),
        Typeset::Unreadable => None,
        // Not remembered: it is asked again once it can be drawn (`sync_drawings`).
        Typeset::Later => return None,
    };
    let mut formulas = FORMULAS.lock().ok()?;
    if formulas.len() >= REMEMBERED {
        formulas.clear();
    }
    formulas.insert(key, typeset.clone());
    typeset
}

fn rgb(color: Hsla) -> [u8; 3] {
    let color: Rgba = color.into();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [channel(color.r), channel(color.g), channel(color.b)]
}

/// One of the two plugins: formulas on their own line (`display`) or inside a sentence.
struct MathPlugin {
    display: bool,
    color: Hsla,
    muted: Hsla,
    border: Hsla,
    /// A fenced code block's fill, which a formula's card takes too.
    fill: Hsla,
    /// The answer's text size in logical pixels, which a formula on its own line is set from.
    text_size: f32,
    scale: f32,
    /// The text view's real twin while Broadcast mode masked it (`extensions`).
    real: Option<gpui::SharedString>,
}

impl MarkdownPlugin for MathPlugin {
    fn is_block(&self) -> bool {
        self.display
    }

    fn name(&self) -> &str {
        if self.display { BLOCK } else { INLINE }
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let source = cx.node_source(node)?;
        let latex = match (self.display, node) {
            (true, markdown_ast::Node::Math(math)) => math.value.trim(),
            (false, markdown_ast::Node::InlineMath(math)) => {
                let value = math.value.as_str();
                let position = node.position()?;
                let after = cx.source().get(position.end.offset..)?.chars().next();
                if value.starts_with(char::is_whitespace)
                    || value.ends_with(char::is_whitespace)
                    || after.is_some_and(|next| next.is_ascii_digit())
                {
                    return None;
                }
                value
            }
            _ => return None,
        };
        if latex.is_empty() {
            return None;
        }
        // The same characters of the twin, by position (gx-chat-core `transcript::real_selection`).
        let copy = self.real.as_ref().and_then(|real| {
            let start = node.position()?.start.offset + source.find(latex)?;
            ghostex_gx_chat_core::transcript::real_selection::real_range(
                cx.source(),
                real,
                start..start + latex.len(),
            )
        });
        Some(
            MarkdownNode::new(self.name().to_owned(), MathSource(latex.to_owned(), copy))
                .text(source.to_owned())
                .markdown(source.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let s = self.scale;
        let latex = node
            .data::<MathSource>()
            .map(|source| source.0.clone())
            .unwrap_or_default();
        let real = node
            .data::<MathSource>()
            .and_then(|source| source.1.clone());
        let typeset = formula(
            &latex,
            true,
            self.text_size * MATH_SCALE,
            window.scale_factor(),
            rgb(self.color),
        );
        let Some(typeset) = typeset else {
            // A formula RaTeX cannot read shows as it was written.
            return div()
                .w_full()
                .text_color(self.color)
                .child(node.as_text().to_owned())
                .into_any_element();
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        latex.hash(&mut hash);
        let id = hash.finish();
        let copied = real.unwrap_or_else(|| latex.clone());
        let hover = self.border;
        let scroll = window
            .use_keyed_state(("chat-math-scroll", id), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        // The card a fenced code block sits in (`markdown_style::text_style`): the code fill, the
        // chat's border, 12px corners, and a header row with its label and Copy
        // (`code_block::header`).
        div()
            .id(("chat-math", id))
            .w_full()
            .flex()
            .flex_col()
            .bg(self.fill)
            .border_1()
            .border_color(self.border)
            .rounded(px(12.0 * s))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0 * s))
                    .w_full()
                    .pl(px(12.0 * s))
                    .pr(px(6.0 * s))
                    .py(px(2.0 * s))
                    .border_b(px(1.0))
                    .border_color(self.border)
                    .child(
                        div()
                            .text_size(px(11.0 * s))
                            .text_color(self.muted)
                            .child("Formula"),
                    )
                    .child(
                        div()
                            .id(("chat-math-copy", id))
                            .role(gpui::Role::Button)
                            .aria_label("Copy LaTeX")
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(px(22.0 * s))
                            .rounded(px(6.0 * s))
                            .chat_cursor_pointer()
                            .hover(move |style| style.bg(hover.opacity(0.7)))
                            .tooltip(|window, cx| {
                                crate::app::screenshot_mode::tooltip("Copy LaTeX").build(window, cx)
                            })
                            .child(
                                svg()
                                    .path("titlebar/copy.svg")
                                    .size(px(14.0 * s))
                                    .text_color(self.muted),
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                crate::app::helpers::gpui_copy_to_clipboard(
                                    ClipboardItem::new_string(copied.clone()),
                                    cx,
                                );
                            }),
                    ),
            )
            .child(
                // A formula wider than the card scrolls sideways inside it.
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id(("chat-math-body", id))
                            .w_full()
                            .overflow_x_scroll()
                            .track_scroll(&scroll)
                            .px(px(12.0 * s))
                            .py(px(10.0 * s))
                            .flex()
                            .child(
                                // Centred by its margins, which go when it is too wide:
                                // `justify_center` would put its start out of reach.
                                img(typeset.image.clone())
                                    .flex_none()
                                    .mx_auto()
                                    .w(px(typeset.width))
                                    .h(px(typeset.height)),
                            ),
                    )
                    .child(sideways_scroller(&scroll)),
            )
            .into_any_element()
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        _cx: &mut App,
    ) -> Option<InlineElement> {
        let latex = &node.data::<MathSource>()?.0;
        let size = f32::from(context.font_size()) * MATH_SCALE;
        let typeset = formula(latex, false, size, window.scale_factor(), rgb(self.color))?;
        Some(
            InlineElement::new(
                img(typeset.image.clone())
                    .flex_none()
                    .w(px(typeset.width))
                    .h(px(typeset.height)),
            )
            .with_baseline(px(typeset.baseline)),
        )
    }
}

/// The maths plugins for an answer's text view, drawing formulas in `color` at `text_size`
/// (unscaled) logical pixels. Cached per appearance key so scrolling past messages containing
/// multiple `$` characters reuses the `Arc`-backed plugin list instead of reallocating per frame.
///
/// `real` is the text view's real twin while Broadcast mode masked it; such a view gets plugins of
/// its own (not cached), whose Copy LaTeX copies the real formula.
pub(super) fn extensions(
    color: Hsla,
    text_size: f32,
    p: &ChatAppearance,
    real: Option<gpui::SharedString>,
) -> MarkdownExtensions {
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct ExtKey {
        color: [u32; 4],
        muted: [u32; 4],
        border: [u32; 4],
        fill: [u32; 4],
        text_size: u32,
        scale: u32,
    }
    fn bits(c: Hsla) -> [u32; 4] {
        [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
    }
    let fill = super::markdown_style::fenced_code_fill(p);
    let key = ExtKey {
        color: bits(color),
        muted: bits(p.muted),
        border: bits(p.border),
        fill: bits(fill),
        text_size: text_size.to_bits(),
        scale: p.scale.to_bits(),
    };
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<(ExtKey, MarkdownExtensions)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    let fill_for = fill;
    if let Some(real) = real {
        let plugin = |display| MathPlugin {
            display,
            color,
            muted: p.muted,
            border: p.border,
            fill: fill_for,
            text_size: text_size * p.scale,
            scale: p.scale,
            real: Some(real.clone()),
        };
        return MarkdownExtensions::default()
            .parser_revision(PARSER_REVISION)
            .plugin(plugin(true))
            .plugin(plugin(false));
    }
    if let Some(hit) = CACHE.with_borrow(|cache| {
        cache
            .iter()
            .find(|(cached, _)| *cached == key)
            .map(|(_, ext)| ext.clone())
    }) {
        return hit;
    }
    let plugin = |display| MathPlugin {
        display,
        color,
        muted: p.muted,
        border: p.border,
        fill,
        text_size: text_size * p.scale,
        scale: p.scale,
        real: None,
    };
    let built = MarkdownExtensions::default()
        .parser_revision(PARSER_REVISION)
        .plugin(plugin(true))
        .plugin(plugin(false));
    CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 16 {
            cache.remove(0);
        }
        cache.push((key, built.clone()));
    });
    built
}
