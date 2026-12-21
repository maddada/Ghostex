//! CDXC:GhostexDocs 2026-12-21 DECISION: Draw downloaded Markdown natively.
//! Keep all articles in the Docs window so changing pages needs no network round trip.
//!
//! CDXC:GhostexDocs 2026-12-21 DECISION: The user picked look B, "Same as ghostex.dev" (Q2218 on
//! the Docs looks page, after "i don't like how the markdown is formatted here"): DM Sans text at
//! 16/26 in a column at most 640px wide, Manrope titles, the page's summary under its title,
//! semibold UI names, underlined links, inline code as chips, numbered steps joined by a line
//! with accent circles, tip and warning boxes, and an "On this page" list at the right that
//! follows the scroll. While that list shows, the left list leaves out the page's headings, so
//! each heading shows once.
//! SEE-ALSO: server/src/docs_site/blocks.rs (the steps and boxes gxserver hands over).

use super::super::native_modal_kit::hsla;
use super::super::settings_modal::fields::settings_icon;
use super::model::{DOCS_SITE, DocsBlock, DocsPage, DocsPart, page_url, route_of_path};
use super::view::{DocsWindowCommand, GpuiDocsWindow};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, Rgba, SharedString, StyleRefinement, div, prelude::*,
    px, rems, rgb,
};
use gpui_component::text::{InlineCodeStyle, TextView, TextViewStyle};
use gpui_component::{h_flex, v_flex};

/// The website's body and title faces (ghostex-docs' theme: `dm-sans` and `manrope`).
const BODY_FONT: &str = "DM Sans";
const TITLE_FONT: &str = "Manrope";
/// The widest the text column grows, as on the website.
const COLUMN: f32 = 640.;
/// "On this page": its width, and the narrowest article card that still has room for it.
const TOC_WIDTH: f32 = 166.;
const TOC_MIN_CARD: f32 = 758.;
/// How far under the card's top a heading counts as the one being read.
const READING_LINE: f32 = 96.;

static FONTS: std::sync::Once = std::sync::Once::new();

/// DM Sans comes with the chat's faces; Manrope Bold draws only the Docs titles.
pub(super) fn register_fonts(cx: &gpui::App) {
    crate::app::native_chat::fonts::register(cx);
    FONTS.call_once(|| {
        let face: &'static [u8] =
            include_bytes!("../../../../../../.dependencies/app-fonts/manrope/Manrope-Bold.ttf");
        if let Err(error) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(face)])
        {
            eprintln!("Could not register the Docs title font: {error}");
        }
    });
}

/// The colours the article draws with, from the Settings palette.
struct Ink {
    title: Hsla,
    body: Hsla,
    muted: Hsla,
    hairline: Hsla,
    accent: Rgba,
    on_accent: Hsla,
    code: Hsla,
    light: bool,
}

impl Ink {
    fn of(window: &GpuiDocsWindow) -> Self {
        let p = &window.palette;
        let title = hsla(p.foreground);
        Self {
            title,
            body: title.opacity(0.9),
            muted: hsla(p.muted),
            hairline: hsla(p.hairline),
            accent: p.settings_accent,
            on_accent: if p.light {
                gpui::white()
            } else {
                rgb(0x06141c).into()
            },
            code: title.opacity(if p.light { 0.055 } else { 0.075 }),
            light: p.light,
        }
    }

    /// A box's colour and icon: the accent for tips and notes, amber for warnings.
    fn tone(&self, tone: &str) -> (Rgba, &'static str) {
        match tone {
            "warning" | "caution" => (
                rgb(if self.light { 0xb45309 } else { 0xfbbf24 }),
                "titlebar/alert-triangle.svg",
            ),
            "danger" => (
                rgb(if self.light { 0xc0262d } else { 0xf87171 }),
                "titlebar/alert-triangle.svg",
            ),
            "note" | "info" => (self.accent, "titlebar/info-circle.svg"),
            _ => (self.accent, "titlebar/bulb.svg"),
        }
    }

    fn text_style(&self) -> TextViewStyle {
        let mut style = TextViewStyle::default()
            .paragraph_gap(rems(1.))
            .strong_weight(FontWeight::SEMIBOLD)
            .strong_color(Some(self.title))
            .heading_font_size(|level, base| match level {
                1 => px(34.),
                2 => px(24.),
                3 => px(19.),
                _ => base,
            });
        style.heading_base_font_size = px(16.);
        style.heading = StyleRefinement::default()
            .font_weight(FontWeight::BOLD)
            .text_color(self.title)
            .pt(px(12.))
            .pb(px(4.));
        style.list = StyleRefinement::default().gap(px(8.));
        style.list_marker = StyleRefinement::default()
            .min_w(px(22.))
            .text_color(self.muted);
        style.code_block = StyleRefinement::default()
            .bg(self.code)
            .border_1()
            .border_color(self.hairline)
            .rounded(px(10.));
        style.inline_code_style = Some(InlineCodeStyle {
            font_family: crate::app::native_chat::fonts::CHAT_MONO.into(),
            font_scale: 0.85,
            padding_x: px(5.),
            padding_y: px(1.),
            border_width: px(1.),
            radius: px(6.),
            background: self.code,
            border_color: self.hairline,
            swatches: false,
            swatch: None,
            swatch_border_width: px(0.),
            swatch_border_color: gpui::transparent_black(),
            prose: false,
        });
        style.link = Some(self.title);
        style.link_underline = true;
        style.is_dark = !self.light;
        style
    }
}

impl GpuiDocsWindow {
    pub(super) fn article(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self
            .groups
            .iter()
            .flat_map(|g| &g.pages)
            .find(|p| p.route == self.route)
        else {
            let message = if self.groups.is_empty() {
                "Downloading the guide…"
            } else {
                "This article is unavailable. Choose another page."
            };
            return div().p_5().child(message).into_any_element();
        };
        let viewport = self.article_scroll.bounds().size;
        if viewport.height == px(0.) {
            // The first frame has no viewport yet: the jump and the contents list need it.
            cx.notify();
        } else if self.jump && self.section.is_some() {
            self.jump = false;
            if let Some(index) = page
                .parts
                .iter()
                .position(|part| !part.id.is_empty() && Some(&part.id) == self.section.as_ref())
            {
                self.article_scroll.scroll_to_top_of_item(index + 1);
                // The scroll lands in this frame's prepaint; draw again so "On this page" follows.
                cx.notify();
            }
        }
        // The card's width is the scroll area's plus the list's while the list shows, so showing
        // it does not change the answer on the next frame.
        let card = viewport.width
            + if self.toc_shown {
                px(TOC_WIDTH)
            } else {
                px(0.)
            };
        let toc = !page.sections.is_empty() && card >= px(TOC_MIN_CARD);
        if toc != self.toc_shown {
            self.toc_shown = toc;
            cx.notify();
        }
        let ink = Ink::of(self);
        let style = ink.text_style();
        let route = page.route.clone();

        let mut header = v_flex().w_full().max_w(px(COLUMN)).pt(px(2.)).child(
            div()
                .font_family(TITLE_FONT)
                .font_weight(FontWeight::BOLD)
                .text_size(px(34.))
                .line_height(px(42.))
                .text_color(ink.title)
                .child(page.title.clone()),
        );
        if !page.description.is_empty() {
            header = header.child(
                div()
                    .pt(px(8.))
                    .text_size(px(17.))
                    .line_height(px(27.))
                    .text_color(ink.muted)
                    .child(page.description.clone()),
            );
        }
        let mut body = div()
            .id("docs-article")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.article_scroll)
            // "On this page" marks the heading being read, so each scroll draws the list again.
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .px(px(26.))
            .pt(px(20.))
            .pb(px(40.))
            .font_family(BODY_FONT)
            .text_color(ink.body)
            .child(header.pb(px(18.)));
        for (index, part) in page.parts.iter().enumerate() {
            body = body.child(self.render_part(&route, index, part, &ink, &style, cx));
        }
        let toc = toc.then(|| self.render_toc(page, &ink, cx));
        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_start()
            .rounded(px(10.))
            .border_1()
            .border_color(ink.hairline)
            .child(body)
            .children(toc)
            .into_any_element()
    }

    fn render_part(
        &self,
        route: &str,
        index: usize,
        part: &DocsPart,
        ink: &Ink,
        style: &TextViewStyle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = v_flex().w_full().max_w(px(COLUMN)).gap(px(16.));
        if !part.heading.is_empty() {
            let (font, weight, size, line, above) = if part.level <= 2 {
                (TITLE_FONT, FontWeight::BOLD, 24., 32., 40.)
            } else {
                (BODY_FONT, FontWeight::SEMIBOLD, 19., 28., 28.)
            };
            column = column.child(
                div()
                    .pt(px(if index == 0 { 14. } else { above }))
                    .font_family(font)
                    .font_weight(weight)
                    .text_size(px(size))
                    .line_height(px(line))
                    .text_color(ink.title)
                    .child(part.heading.clone()),
            );
        }
        for (block_index, block) in part.blocks.iter().enumerate() {
            let id = format!("article-{route}-{index}-{block_index}");
            let drawn = match block {
                DocsBlock::Markdown(markdown) => self.markdown(&id, markdown, style, ink, cx),
                DocsBlock::Steps(steps) => self.render_steps(&id, steps, style, ink, cx),
                DocsBlock::Callout { tone, title, text } => {
                    let (color, glyph) = ink.tone(tone);
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(10.))
                        .my(px(8.))
                        .px(px(16.))
                        .py(px(14.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(hsla(color).opacity(0.38))
                        .bg(hsla(color).opacity(0.08))
                        .child(
                            div()
                                .flex_none()
                                .pt(px(3.))
                                .child(settings_icon(glyph, 18., color)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .when(!title.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(16.))
                                            .line_height(px(26.))
                                            .text_color(ink.title)
                                            .child(title.clone()),
                                    )
                                })
                                .child(self.markdown(&id, text, style, ink, cx)),
                        )
                        .into_any_element()
                }
            };
            column = column.child(drawn);
        }
        column.into_any_element()
    }

    fn render_steps(
        &self,
        id: &str,
        steps: &[(u64, String, SharedString)],
        style: &TextViewStyle,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let last = steps.len().saturating_sub(1);
        v_flex()
            .w_full()
            .pt(px(4.))
            .children(
                steps
                    .iter()
                    .enumerate()
                    .map(|(index, (number, title, text))| {
                        h_flex()
                            .relative()
                            .w_full()
                            .items_start()
                            .gap(px(18.))
                            .when(index < last, |row| {
                                // The line from this step's circle down to the next one.
                                row.pb(px(24.)).child(
                                    div()
                                        .absolute()
                                        .left(px(10.5))
                                        .top(px(28.))
                                        .bottom(px(4.))
                                        .w(px(1.))
                                        .bg(ink.hairline),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(2.))
                                    .size(px(22.))
                                    .rounded_full()
                                    .bg(hsla(ink.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .line_height(px(22.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(ink.on_accent)
                                    .child(number.to_string()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(17.))
                                            .line_height(px(26.))
                                            .text_color(ink.title)
                                            .child(title.clone()),
                                    )
                                    .when(!text.is_empty(), |this| {
                                        this.child(self.markdown(
                                            &format!("{id}-{index}"),
                                            text,
                                            style,
                                            ink,
                                            cx,
                                        ))
                                    }),
                            )
                    }),
            )
            .into_any_element()
    }

    /// The right-hand "On this page" list: the page's `##` headings, the one being read in the
    /// bright ink.
    fn render_toc(&self, page: &DocsPage, ink: &Ink, cx: &mut Context<Self>) -> AnyElement {
        let reading = self.reading(page);
        v_flex()
            .id("docs-toc")
            .flex_none()
            .w(px(TOC_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .pt(px(28.))
            .pr(px(20.))
            .pb(px(20.))
            .gap(px(11.))
            .font_family(BODY_FONT)
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.title)
                    .pb(px(1.))
                    .child("On this page"),
            )
            .children(page.sections.iter().map(|(anchor, heading)| {
                let here = reading.as_deref() == Some(anchor.as_str());
                let anchor = anchor.clone();
                let title = ink.title;
                div()
                    .id(SharedString::from(format!("docs-toc-{anchor}")))
                    .role(gpui::Role::Button)
                    .aria_label(heading.clone())
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .line_height(px(19.))
                    .text_color(if here { ink.title } else { ink.muted })
                    .hover(move |this| this.text_color(title))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = Some(anchor.clone());
                        this.jump = true;
                        cx.notify();
                    }))
                    .child(heading.clone())
            }))
            .into_any_element()
    }

    /// The `##` heading the reader is at: the last one above the reading line, the last one when
    /// the page is scrolled to its end, the first one before any.
    fn reading(&self, page: &DocsPage) -> Option<String> {
        let scroll = &self.article_scroll;
        let max = scroll.max_offset().y;
        let offset = scroll.offset().y;
        if max > px(0.) && -offset >= max - px(2.) {
            return page.sections.last().map(|(id, _)| id.clone());
        }
        let line = scroll.bounds().top() - offset + px(READING_LINE);
        let mut reading = None;
        for (index, part) in page.parts.iter().enumerate() {
            let Some(bounds) = scroll.bounds_for_item(index + 1) else {
                break;
            };
            if bounds.top() > line {
                break;
            }
            if part.level <= 2 && page.sections.iter().any(|(id, _)| *id == part.id) {
                reading = Some(part.id.clone());
            }
        }
        reading.or_else(|| page.sections.first().map(|(id, _)| id.clone()))
    }

    fn markdown(
        &self,
        id: &str,
        markdown: &SharedString,
        style: &TextViewStyle,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.weak_entity();
        let images = ghostex_paths::GhostexPaths::resolve()
            .config_dir
            .join("docs/images");
        TextView::markdown(SharedString::from(id.to_string()), markdown.clone())
            .style(style.clone())
            .parse_synchronously(true)
            .scrollable(false)
            .selectable(true)
            .image_source(move |uri| {
                let raw = uri.to_string();
                let name = raw
                    .strip_prefix("images/")
                    .filter(|n| {
                        !n.starts_with('.')
                            && n.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                    })
                    .unwrap_or("missing");
                images.join(name).into()
            })
            .on_link_click(move |href, _, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    let link = href.as_ref();
                    let (path, hash) = link.split_once('#').unwrap_or((link, ""));
                    let section = (!hash.is_empty()).then(|| hash.to_string());
                    let route = if path.is_empty() {
                        this.route.clone()
                    } else if let Some(route) = path
                        .strip_prefix(DOCS_SITE)
                        .filter(|s| s.is_empty() || s.starts_with('/'))
                    {
                        route.trim_matches('/').to_string()
                    } else if let Some(route) = route_of_path(path) {
                        route
                    } else if path.starts_with("https://") || path.starts_with("http://") {
                        (this.host)(DocsWindowCommand::OpenExternal(link.to_string()), cx);
                        return;
                    } else if path.contains(':') || path.starts_with("//") {
                        return;
                    } else {
                        path.trim_matches('/').to_string()
                    };
                    if this
                        .groups
                        .iter()
                        .flat_map(|g| &g.pages)
                        .any(|p| p.route == route)
                    {
                        this.go_to(route, section, window, cx);
                    } else {
                        (this.host)(
                            DocsWindowCommand::OpenExternal(page_url(&route, section.as_deref())),
                            cx,
                        );
                    }
                });
            })
            .w_full()
            .min_w_0()
            .font_family(BODY_FONT)
            .text_size(px(16.))
            .line_height(px(26.))
            .text_color(ink.body)
            .into_any_element()
    }
}
