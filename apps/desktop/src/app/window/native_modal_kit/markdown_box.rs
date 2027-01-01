//! Markdown shown for reading in the native dialogs, Settings and the boards: headings, bold, lists,
//! code, tables and links, in the chat's Markdown metrics, optionally in a box of limited height
//! that scrolls by itself.
//!
//! CDXC:DesignSystem 2026-12-24 DECISION:
//! User: "everywhere in the app that we show markdown like this ... we need to render markdown and show it in a scrollable area (not scroll the whole page basically)". Text that is Markdown and is there to be read goes through [`MarkdownBox`], never into a plain text child; long text takes [`MarkdownBox::scrolls_within`], so the page around it stays put. Fields the user types in, and before/after comparisons, stay plain text.
use super::{
    APP_SCROLLBAR_STRIP, ModalPalette, app_vertical_scrollbar, hsla, modal_rgba, nested_wheel,
};
use crate::app::screenshot_mode;
use ghostex_gx_chat_core::transcript::{line_breaks::user_line_breaks, raw_html::escape_raw_html};
use gpui::{
    App, AppContext as _, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, Window, div, prelude::FluentBuilder as _, px, relative, rems,
};
use gpui_component::text::{InlineCodeStyle, TextView, TextViewState, TextViewStyle};
use std::sync::LazyLock;

/// The colours the text and its box draw with, from any dialog's palette.
#[derive(Clone, Copy)]
pub(crate) struct MarkdownColors {
    pub(crate) light: bool,
    pub(crate) foreground: Hsla,
    pub(crate) muted: Hsla,
    /// The framed box's fill.
    pub(crate) panel: Hsla,
    pub(crate) hairline: Hsla,
}

impl From<&ModalPalette> for MarkdownColors {
    fn from(p: &ModalPalette) -> Self {
        Self {
            light: p.light,
            foreground: hsla(p.foreground),
            muted: hsla(p.muted),
            panel: hsla(p.panel),
            hairline: hsla(p.hairline),
        }
    }
}

/// See the module text. `MarkdownBox::new(id, text, &palette)`, then what applies of
/// [`Self::typed`], [`Self::web_page`], [`Self::framed`], [`Self::scrolls_within`] or
/// [`Self::fills_page`], [`Self::text_size`] and [`Self::on_computer`].
#[derive(IntoElement)]
pub(crate) struct MarkdownBox {
    id: SharedString,
    markdown: SharedString,
    colors: MarkdownColors,
    typed: bool,
    web_page: bool,
    framed: bool,
    max_height: Option<f32>,
    page: Option<PageRoom>,
    text_size: f32,
    computer: Option<String>,
}

/// The room around a text that is a page of its own ([`MarkdownBox::fills_page`]).
#[derive(Clone, Copy)]
struct PageRoom {
    max_width: f32,
    side: f32,
}

/// The box's scroll offset and the text it draws, kept between frames so a long guide is prepared
/// once and not on every scrolled frame.
struct MarkdownBoxState {
    scroll: ScrollHandle,
    key: (SharedString, bool, bool, bool),
    shown: SharedString,
    real: Option<SharedString>,
    /// The text's view when it is long enough to be drawn block by block ([`overflows`]).
    long: Option<Entity<TextViewState>>,
}

impl MarkdownBox {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        markdown: impl Into<SharedString>,
        colors: impl Into<MarkdownColors>,
    ) -> Self {
        Self {
            id: id.into(),
            markdown: markdown.into(),
            colors: colors.into(),
            typed: false,
            web_page: false,
            framed: false,
            max_height: None,
            page: None,
            text_size: 13.0,
            computer: None,
        }
    }

    /// The user (or an agent, line by line) typed it: every newline stays a line break.
    pub(crate) fn typed(mut self) -> Self {
        self.typed = true;
        self
    }

    /// A README or changelog written for a web page: its HTML and its pictures are drawn. Anywhere
    /// else HTML shows as the text somebody wrote and a picture as a link, so words an agent or
    /// another person wrote never load something from the web by being looked at.
    pub(crate) fn web_page(mut self) -> Self {
        self.web_page = true;
        self
    }

    /// A bordered panel around the text.
    pub(crate) fn framed(mut self) -> Self {
        self.framed = true;
        self
    }

    /// No taller than `max_height`; longer text scrolls inside.
    pub(crate) fn scrolls_within(mut self, max_height: f32) -> Self {
        self.max_height = Some(max_height);
        self
    }

    /// The text is the page: it takes the height its parent gives and scrolls there, in a centred
    /// column no wider than `max_width` with `side` free on both sides. The wheel and the scrollbar
    /// work across the whole width.
    pub(crate) fn fills_page(mut self, max_width: f32, side: f32) -> Self {
        self.page = Some(PageRoom { max_width, side });
        self
    }

    pub(crate) fn text_size(mut self, text_size: f32) -> Self {
        self.text_size = text_size;
        self
    }

    /// The other computer (its machine id) the text was written on, whose own localhost its links
    /// may name; `None` for this one.
    pub(crate) fn on_computer(mut self, computer: Option<String>) -> Self {
        self.computer = computer;
        self
    }
}

impl RenderOnce for MarkdownBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Without words there is nothing to frame.
        if self.markdown.trim().is_empty() {
            return div();
        }
        let c = self.colors;
        let key = (
            self.markdown.clone(),
            self.typed,
            self.web_page,
            screenshot_mode::screenshot_mode_on(),
        );
        let state = window.use_keyed_state(
            SharedString::from(format!("{}/markdown-box", self.id)),
            cx,
            |_, _| MarkdownBoxState {
                scroll: ScrollHandle::new(),
                key: Default::default(),
                shown: Default::default(),
                real: None,
                long: None,
            },
        );
        let max_height = self.max_height;
        let page = self.page;
        let text_size = self.text_size;
        let (scroll, shown, real, long) = state.update(cx, |state, cx| {
            if state.key != key {
                let source = if self.typed {
                    user_line_breaks(&self.markdown)
                } else {
                    self.markdown.to_string()
                };
                let source = if self.web_page {
                    source
                } else {
                    // `<chapter>` in a guide is words, not a tag the renderer should swallow.
                    pictures_as_links(&escape_raw_html(&source))
                };
                let (shown, real) = screenshot_mode::masked_markdown(&source);
                state.shown = shown.into();
                state.real = real.map(Into::into);
                state.key = key;
                state.long = None;
            }
            // Decided again when a resized window changes the box's height.
            let long = page.is_some()
                || max_height.is_some_and(|height| overflows(&state.shown, height, text_size));
            if !long {
                state.long = None;
            } else if state.long.is_none() {
                let shown = state.shown.clone();
                state.long = Some(cx.new(|cx| TextViewState::markdown(&shown, cx)));
            }
            (
                state.scroll.clone(),
                state.shown.clone(),
                state.real.clone(),
                state.long.clone(),
            )
        });
        // Broadcast mode draws the text masked; a link still opens and copies its real address.
        let href = {
            let shown = shown.clone();
            move |href: &str| screenshot_mode::real_href(&shown, real.as_deref(), href)
        };
        let menu_href = href.clone();
        let computer = self.computer.clone();
        let menu = crate::app::link_menu::text_view_link_menu(computer.clone());
        let text = match &long {
            Some(long) => TextView::new(long).scrollable(true).h_full(),
            // Parsed before the first paint, so the box opens at its real height.
            None => TextView::markdown(self.id.clone(), shown).parse_synchronously(true),
        };
        let text = text
            .selectable(true)
            .on_link_click(move |link, event, _, cx| {
                let link = href(link);
                // The text may be an agent's, so only web and mail links open.
                let opens = ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|scheme| link.starts_with(scheme));
                if event.standard_click() && opens {
                    crate::app::link_menu::open_link(&link, computer.clone(), cx);
                }
            })
            .on_link_secondary_click(move |link, modifiers, window, cx| {
                menu(&menu_href(link), modifiers, window, cx)
            })
            .w_full()
            .min_w_0()
            .style(markdown_style(&c, self.text_size, cx))
            .text_size(px(self.text_size))
            .line_height(px((self.text_size * LINE_HEIGHT).round()))
            .text_color(c.foreground);
        let padded = div()
            .w_full()
            .min_w_0()
            .when(self.framed, |body| body.px(px(16.0)).py(px(12.0)))
            .when(long.is_some(), |body| body.h_full())
            .child(text);
        if let (Some(page), Some(long)) = (page, long.as_ref()) {
            let list = long.read(cx).list_state().clone();
            return div()
                .relative()
                .size_full()
                .min_w_0()
                .child(
                    div()
                        .size_full()
                        .max_w(px(page.max_width))
                        .mx_auto()
                        .px(px(page.side))
                        .child(padded),
                )
                .child(nested_wheel(list.clone()))
                .child(app_vertical_scrollbar(&list));
        }
        div()
            .relative()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .when(self.framed, |frame| {
                frame
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(c.hairline)
                    .bg(c.panel)
            })
            .map(|frame| match (max_height, long) {
                (None, _) => frame.child(padded),
                (Some(max_height), Some(long)) => {
                    let list = long.read(cx).list_state().clone();
                    frame
                        .h(px(max_height))
                        .child(
                            div()
                                .size_full()
                                .when(!self.framed, |body| body.pr(px(APP_SCROLLBAR_STRIP)))
                                .child(padded),
                        )
                        .child(nested_wheel(list.clone()))
                        .child(app_vertical_scrollbar(&list))
                }
                (Some(max_height), None) => frame
                    .child(
                        div()
                            .id(SharedString::from(format!("{}/scroll", self.id)))
                            .w_full()
                            .max_h(px(max_height))
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            // Room for the scrollbar where no frame's padding leaves it.
                            .when(!self.framed, |body| body.pr(px(APP_SCROLLBAR_STRIP)))
                            .child(padded),
                    )
                    .child(nested_wheel(scroll.clone()))
                    .child(app_vertical_scrollbar(&scroll)),
            })
    }
}

/// Whether the text is certain to be taller than its box, even in a wide window: at least
/// `text.len() / 150` lines of it, with room to spare for the signs and addresses that are not
/// drawn. Such a text is drawn block by block, only what shows: the coordinator's guide, laid out
/// whole on every scrolled frame, scrolled four times slower than the plain text it replaced.
fn overflows(shown: &str, max_height: f32, text_size: f32) -> bool {
    (shown.chars().count() as f32 / 150.0) * text_size * LINE_HEIGHT > max_height * 1.3
}

/// `![alt](address)` as `[alt](address)`; a picture without words takes its address.
fn pictures_as_links(source: &str) -> String {
    use markdown::mdast::Node;
    fn collect(node: &Node, inside_link: bool, out: &mut Vec<(usize, usize, String)>) {
        if let (Node::Image(image), Some(at)) = (node, node.position()) {
            let words = if image.alt.trim().is_empty() {
                &image.url
            } else {
                &image.alt
            };
            let words = words.replace(['[', ']'], "").replace('\n', " ");
            let text = if inside_link {
                words
            } else {
                format!("[{words}](<{}>)", image.url.replace(['<', '>', '\n'], ""))
            };
            out.push((at.start.offset, at.end.offset, text));
        }
        let inside_link = inside_link || matches!(node, Node::Link(_) | Node::LinkReference(_));
        for child in node.children().into_iter().flatten() {
            collect(child, inside_link, out);
        }
    }
    if !source.contains("![") {
        return source.to_string();
    }
    let Ok(tree) = markdown::to_mdast(source, &markdown::ParseOptions::gfm()) else {
        return source.to_string();
    };
    let mut pictures = Vec::new();
    collect(&tree, false, &mut pictures);
    let mut shown = source.to_string();
    for (start, end, text) in pictures.into_iter().rev() {
        shown.replace_range(start..end, &text);
    }
    shown
}

/// The chat's line height over its text size (22.75 / 14).
const LINE_HEIGHT: f32 = 1.625;

/// The chat Markdown metrics (packages/gx-chat-core/visual/markdown-visual.json, designed at 14px)
/// at `text_size`: headings 22/19/17px on a 1.3 line with 20px above, 10.4px between blocks, the
/// 20px list gutter with 4px between items, inline code as a small bordered chip, tables as rules.
/// Bold and headings are bold, as in the chat (CDXC:SessionChat 2026-11-15 in native_chat/markdown_style.rs).
pub(crate) fn markdown_style(c: &MarkdownColors, text_size: f32, cx: &App) -> TextViewStyle {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Visual {
        paragraph_gap: f32,
        heading_gap_before: f32,
        heading_line_height: f32,
        heading_font_sizes: [f32; 6],
    }
    static VISUAL: LazyLock<Visual> = LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../../../packages/gx-chat-core/visual/markdown-visual.json"
        ))
        .expect("markdown-visual.json is part of the build")
    });
    let scale = text_size / 14.0;
    let ink = |alpha| hsla(modal_rgba(if c.light { 0x000000 } else { 0xffffff }, alpha));
    let gap = VISUAL.paragraph_gap;
    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(gap * scale / 16.0))
        .heading_font_size(|level, base| {
            base * VISUAL.heading_font_sizes[(level.clamp(1, 6) - 1) as usize] / 14.0
        })
        .strong_weight(FontWeight::BOLD);
    style.is_dark = !c.light;
    style.highlight_theme = if c.light {
        gpui_component::highlighter::HighlightTheme::default_light()
    } else {
        gpui_component::highlighter::HighlightTheme::default_dark()
    };
    style.heading_base_font_size = px(text_size);
    style.heading = StyleRefinement::default()
        .font_weight(FontWeight::BOLD)
        .text_color(c.foreground)
        .line_height(relative(VISUAL.heading_line_height))
        .pt(px((VISUAL.heading_gap_before - gap).max(0.0) * scale))
        .pb(px(8.0 * scale));
    style.list = StyleRefinement::default().gap(px(4.0 * scale));
    style.list_marker = StyleRefinement::default()
        .min_w(px(20.0 * scale))
        .text_color(c.muted);
    style.code_block = StyleRefinement::default()
        .text_color(c.foreground)
        .bg(ink(0.05))
        .border_1()
        .border_color(c.hairline)
        .rounded(px(8.0));
    // A table wider than the box scrolls sideways on its own, as in the chat.
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(gpui::Overflow::Scroll);
    style.table = table;
    style.table_track = StyleRefinement::default()
        .border(px(0.0))
        .rounded(px(0.0))
        .bg(gpui::transparent_black());
    style.table_cell = StyleRefinement::default()
        .border_r(px(0.0))
        .px(px(10.0 * scale))
        .py(px(6.0 * scale));
    style.table_row = StyleRefinement::default()
        .border_b(px(1.0))
        .border_color(c.hairline);
    style.table_head_row = StyleRefinement::default()
        .bg(gpui::transparent_black())
        .border_b(px(1.0))
        .border_color(c.hairline);
    style.table_head_cell = StyleRefinement::default()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.foreground);
    style.inline_code_style = Some(InlineCodeStyle {
        // The code blocks' font: Linux finds no font under the kit's "monospace" name here.
        font_family: gpui_component::Theme::global(cx).mono_font_family.clone(),
        font_scale: 0.9,
        padding_x: px(5.6 * scale),
        padding_y: px(1.6 * scale),
        border_width: px(1.0),
        radius: px(6.0 * scale),
        background: ink(if c.light { 0.05 } else { 0.10 }),
        border_color: ink(if c.light { 0.16 } else { 0.18 }),
        swatches: false,
        swatch: None,
        swatch_border_width: px(1.0),
        swatch_border_color: gpui::transparent_black(),
        prose: false,
    });
    style
}
