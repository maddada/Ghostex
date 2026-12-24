//! The user's own words quoted outside the transcript (Catch up's "You asked for this", a work
//! item card's "You asked" and its checklist) with each picture as the chat box's pill: its icon
//! and "Image #1" in the picture colour. Hovering a pill shows the picture, a click opens it.
//!
//! CDXC:Coordinators 2026-12-24 SEE-ALSO: the user's decision is on `reference_pieces` in
//! packages/gx-chat-core/src/transcript/reference_words.rs, which splits the words; the phone's
//! twin is apps/mobile/app/src/chat/native/cards/RequestWords.tsx.

use super::{
    appearance::ChatAppearance, images::ChatImageSource, markdown_links, state::NativeChatView,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::screenshot_mode::masked_string;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px, svg,
};
use serde_json::{Value, json};

/// The largest the hovered picture draws.
const PREVIEW_WIDTH: f32 = 340.0;
const PREVIEW_HEIGHT: f32 = 240.0;
/// The card's narrowest inside, so the picture's name and path stay readable under a small one.
const PREVIEW_MIN_WIDTH: f32 = 220.0;
const PREVIEW_PADDING: f32 = 10.0;
/// From a pill's top to the card under it.
const PREVIEW_DROP: f32 = 27.0;
/// What the card needs under a pill besides the picture: the drop, its padding and its last line.
const PREVIEW_CHROME: f32 = 90.0;
/// How long the pointer rests on a pill before its picture shows.
const PREVIEW_DELAY: std::time::Duration = std::time::Duration::from_millis(250);
/// On one line, words before a picture longer than this end the line: the tooltip has the rest.
const LINE_LEAD_CHARS: usize = 60;

impl NativeChatView {
    /// `pieces` (`[{text, path?}]`) wrapping as text does. `size` is the words' font size, which
    /// the caller sets on the box around them.
    pub(super) fn request_words(
        &self,
        id: &str,
        pieces: &Value,
        size: f32,
        struck: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let space = px(size * 0.27 * p.scale);
        let mut words = div().w_full().min_w_0().flex().flex_wrap().items_center();
        let mut picture = 0;
        for piece in pieces.as_array().into_iter().flatten() {
            let shown = masked_string(piece["text"].as_str().unwrap_or_default().to_string());
            if piece["path"].is_string() {
                words = words.child(self.picture_pill(id, pieces, picture, shown, size, p, cx));
                picture += 1;
                continue;
            }
            for (index, line) in shown.split('\n').enumerate() {
                if index > 0 {
                    words = words.child(div().w_full().h(px(0.0)));
                }
                for word in line.split_inclusive(char::is_whitespace) {
                    let text = word.trim_end();
                    words = words.child(
                        div()
                            .max_w_full()
                            .when(text.len() < word.len(), |el| el.mr(space))
                            .when(struck, |el| el.line_through())
                            .child(text.to_string()),
                    );
                }
            }
        }
        words.into_any_element()
    }

    /// `pieces` on one line that ends in an ellipsis; its plain words' tooltip is all of them.
    pub(super) fn request_line(
        &self,
        id: &str,
        pieces: &Value,
        whole: &str,
        size: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = pieces.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut line = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .whitespace_nowrap();
        let mut picture = 0;
        for (index, piece) in list.iter().enumerate() {
            let shown = masked_string(piece["text"].as_str().unwrap_or_default().to_string());
            if piece["path"].is_string() {
                line = line.child(self.picture_pill(id, pieces, picture, shown, size, p, cx));
                picture += 1;
                continue;
            }
            let space = px(size * 0.27 * p.scale);
            let ends = index + 1 == list.len() || shown.chars().count() > LINE_LEAD_CHARS;
            line = line.child(
                div()
                    .id(gpui::ElementId::Name(format!("{id}-words-{index}").into()))
                    .when(shown.starts_with(' '), |el| el.ml(space))
                    .when(shown.ends_with(' '), |el| el.mr(space))
                    .map(|el| {
                        if ends {
                            el.flex_1().min_w_0().truncate()
                        } else {
                            el.flex_shrink_0()
                        }
                    })
                    .tooltip({
                        let whole = whole.to_string();
                        move |window, cx| {
                            crate::app::screenshot_mode::tooltip(whole.clone()).build(window, cx)
                        }
                    })
                    .child(shown.trim().to_string()),
            );
            if ends {
                break;
            }
        }
        line.into_any_element()
    }

    /// The `picture`th picture among `pieces` as a pill.
    fn picture_pill(
        &self,
        id: &str,
        pieces: &Value,
        picture: usize,
        label: String,
        size: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let images: Vec<Value> = pieces
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|piece| {
                let path = piece["path"].as_str()?;
                Some(json!({ "transport": "read", "path": path, "label": path, "alt": piece["text"] }))
            })
            .collect();
        let image = images.get(picture).cloned().unwrap_or_default();
        let key = format!(
            "{id}-picture-{picture}:{}",
            image["path"].as_str().unwrap_or_default()
        );
        let color = markdown_links::composer_color("image", p).unwrap_or(p.foreground);
        let preview = self
            .board
            .picture_preview
            .as_ref()
            .filter(|(shown, _)| *shown == key)
            .map(|(_, above)| self.picture_preview(&image, &label, *above, p, cx));
        div()
            .id(gpui::ElementId::Name(key.clone().into()))
            .role(gpui::Role::Button)
            .aria_label(format!("Open {label}"))
            .chat_cursor_pointer()
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(3.0 * s))
            .px(px(4.0 * s))
            .rounded(px(4.0 * s))
            .bg(color.opacity(0.12))
            .hover(move |style| style.bg(color.opacity(0.22)))
            .text_color(color)
            .child(
                svg()
                    .path("chat-references/image.svg")
                    .size(px(size * markdown_links::VISUAL.icon_em * s))
                    .flex_shrink_0()
                    .text_color(color),
            )
            .child(label)
            .children(preview)
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                if !*over {
                    // Only its own: the next pill may have heard of the pointer first.
                    let waits = this.board.picture_preview_task.as_ref();
                    if waits.is_some_and(|(waiting, _)| *waiting == key) {
                        this.board.picture_preview_task = None;
                    }
                    let shown = this.board.picture_preview.as_ref();
                    if shown.is_some_and(|(shown, _)| *shown == key) {
                        this.close_picture_preview(cx);
                    }
                    return;
                }
                this.close_picture_preview(cx);
                // Read as the pointer arrives, so the picture is there when the card opens.
                this.chat_image(&image, cx);
                let key = key.clone();
                let below = window.viewport_size().height - window.mouse_position().y;
                let above = below < px((PREVIEW_HEIGHT + PREVIEW_CHROME) * s);
                let waiting = key.clone();
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PREVIEW_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        this.board.picture_preview = Some((key, above));
                        cx.notify();
                    });
                });
                this.board.picture_preview_task = Some((waiting, task));
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.board.picture_preview_task = None;
                this.close_picture_preview(cx);
                this.open_image_viewer(images.clone(), picture, cx);
            }))
            .into_any_element()
    }

    fn close_picture_preview(&mut self, cx: &mut Context<Self>) {
        if self.board.picture_preview.take().is_some() {
            cx.notify();
        }
    }

    /// The card under a hovered pill (above it near the window's bottom): the picture, its label
    /// and its path.
    ///
    /// CDXC:Coordinators 2026-12-24 WHY:
    /// Not a tooltip: a tooltip is pushed off any web page beside it, and Catch up's line sits right over its Live page, so a card this tall had nowhere to go. This one stays by its pill and covers the page (`page_cover`), as the menus do.
    fn picture_preview(
        &self,
        image: &Value,
        label: &str,
        above: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::app::helpers::{
            floating_glass_backdrop, titlebar_popup_menu_background,
            titlebar_popup_menu_border_color, titlebar_popup_menu_foreground,
        };
        let s = p.scale;
        let foreground = titlebar_popup_menu_foreground();
        let secondary = foreground.opacity(0.62);
        let note = |words: &'static str| {
            div()
                .text_size(px(12.0 * s))
                .text_color(secondary)
                .child(words)
                .into_any_element()
        };
        let mut width = PREVIEW_MIN_WIDTH;
        let body = match self.chat_image(image, cx) {
            ChatImageSource::Bytes(picture) => {
                let (picture_width, height) = fitted(&picture);
                width = width.max(picture_width);
                img(picture)
                    .w(px(picture_width * s))
                    .h(px(height * s))
                    .rounded(px(6.0 * s))
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element()
            }
            ChatImageSource::Loading => note("Loading picture\u{2026}"),
            _ => note("This picture can't be shown."),
        };
        let backdrop = floating_glass_backdrop(
            gpui::Corners::all(px(10.0 * s)),
            titlebar_popup_menu_background(),
            p.light,
        );
        let card = div()
            .relative()
            .w(px((width + 2.0 * PREVIEW_PADDING) * s + 2.0))
            .p(px(PREVIEW_PADDING * s))
            .flex()
            .flex_col()
            .gap(px(7.0 * s))
            .rounded(px(10.0 * s))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .shadow_lg()
            .when(backdrop.is_none(), |card| {
                card.bg(titlebar_popup_menu_background())
            })
            .children(backdrop)
            // In a frame of its own: placed by the card's padding, the mark missed its left edge.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(crate::app::element::page_cover()),
            )
            .child(body)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .text_size(px(12.0 * s))
                    .line_height(px(17.0 * s))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(foreground)
                            .child(label.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_color(secondary)
                            .child(masked_string(
                                image["path"].as_str().unwrap_or_default().to_string(),
                            )),
                    ),
            );
        let chat = cx.weak_entity();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // A pill that moved from under a still pointer gets no hover change of its own.
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        if !bounds.contains(&window.mouse_position()) {
                            let chat = chat.clone();
                            cx.defer(move |cx| {
                                let _ = chat.update(cx, |chat, cx| chat.close_picture_preview(cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(if above {
                            gpui::Anchor::BottomLeft
                        } else {
                            gpui::Anchor::TopLeft
                        })
                        // Slides along its pill at the window's side, never off to one side of it.
                        .snap_to_window_with_margin(px(8.0 * s))
                        .child(
                            // The clear room keeps the card off the pill.
                            div()
                                .when(above, |card| card.pb(px(4.0 * s)))
                                .when(!above, |card| card.pt(px(PREVIEW_DROP * s)))
                                .font_weight(gpui::FontWeight::NORMAL)
                                .child(card),
                        ),
                )
                .with_priority(2),
            )
            .into_any_element()
    }
}

/// The size `picture` draws at in the hover card, never larger than itself.
fn fitted(picture: &gpui::Image) -> (f32, f32) {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(picture.bytes.as_slice()))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .map_or((PREVIEW_WIDTH, PREVIEW_HEIGHT), |(w, h)| {
            (w.max(1) as f32, h.max(1) as f32)
        });
    let scale = (PREVIEW_WIDTH / width)
        .min(PREVIEW_HEIGHT / height)
        .min(1.0);
    (width * scale, height * scale)
}
