//! Maths formulas in answers: `$…$` inside a sentence and `$$…$$` on its own line, typeset by
//! RaTeX (`math_render.rs`) and drawn inside the answer's text view as Markdown plugins.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User picked "Build now" for "Maths formulas" (Q5381; the 28 Nov proposal: "Render each formula to a picture and cache it, the way diagrams already are"; the 3 Dec card: "Docs already typesets maths (native_docs/blocks.rs), which the chat can reuse"). Built with the options page's recommended looks while it waits for the user's picks: formulas on their own line and inside sentences are both typeset (Q5873), one on its own line sits centred with no frame and shows a copy button for its LaTeX on hover (Q5874), and there is no setting, since a formula that cannot be typeset shows as written (Q5875). Copying the answer still copies the LaTeX, because each formula keeps its source as its Markdown.
//!
//! A `$` pair only counts as a formula the way Pandoc reads it: the opening `$` has a character
//! right after it, the closing one a character right before it and no digit after it, so prices
//! such as "$5 and $10" stay text. A pair this module turns down goes back to plain prose (the text
//! view re-reads unclaimed maths as text).

use super::appearance::ChatAppearance;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::{
    App, ClipboardItem, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px, svg,
};
use gpui_component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, markdown_ast,
};
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, LazyLock, Mutex};

use super::math_render::{Formula, render};

const BLOCK: &str = "gx-math-block";
const INLINE: &str = "gx-math-inline";

/// The parser shape of the maths plugins: unchanged frame to frame, so a text view keeps its
/// parsed document while its plugins' colours are rebuilt (`MarkdownExtensions::parser_revision`).
const PARSER_REVISION: u64 = 0x6d61_7468_0001;

/// How much larger maths is set than the text around it, as KaTeX does (1.21em).
const MATH_SCALE: f32 = 1.21;

/// The most formulas remembered before the memory starts over.
const REMEMBERED: usize = 1024;

/// What a formula node carries: its LaTeX without the dollar signs.
struct MathSource(String);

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
    let typeset = render(latex, display, size, dpr, rgb).map(Arc::new);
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
    /// The answer's text size in logical pixels, which a formula on its own line is set from.
    text_size: f32,
    scale: f32,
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
        Some(
            MarkdownNode::new(self.name().to_owned(), MathSource(latex.to_owned()))
                .text(source.to_owned())
                .markdown(source.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let s = self.scale;
        let latex = node
            .data::<MathSource>()
            .map(|source| source.0.clone())
            .unwrap_or_default();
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
        let copied = latex.clone();
        let hover = self.border;
        div()
            .id(("chat-math", id))
            .group("chat-math-block")
            .relative()
            .w_full()
            .py(px(4.0 * s))
            .overflow_x_scroll()
            .flex()
            .justify_center()
            .child(
                img(typeset.image.clone())
                    .flex_none()
                    .w(px(typeset.width))
                    .h(px(typeset.height)),
            )
            .child(
                div()
                    .id(("chat-math-copy", id))
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .opacity(0.0)
                    .group_hover("chat-math-block", |style| style.opacity(1.0))
                    .child(
                        div()
                            .id(("chat-math-copy-button", id))
                            .role(gpui::Role::Button)
                            .aria_label("Copy LaTeX")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.0 * s))
                            .rounded(px(6.0 * s))
                            .chat_cursor_pointer()
                            .hover(move |style| style.bg(hover.opacity(0.7)))
                            .tooltip(|window, cx| {
                                gpui_component::tooltip::Tooltip::new("Copy LaTeX")
                                    .build(window, cx)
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
/// (unscaled) logical pixels.
pub(super) fn extensions(color: Hsla, text_size: f32, p: &ChatAppearance) -> MarkdownExtensions {
    let plugin = |display| MathPlugin {
        display,
        color,
        muted: p.muted,
        border: p.border,
        text_size: text_size * p.scale,
        scale: p.scale,
    };
    MarkdownExtensions::default()
        .parser_revision(PARSER_REVISION)
        .plugin(plugin(true))
        .plugin(plugin(false))
}
