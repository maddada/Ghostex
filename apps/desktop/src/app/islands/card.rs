//! What an island of the overview says while there is nothing to see of its chat or terminal yet.
//! A page that has not run since the start is not run for the overview: its card says which it is.
//! Where pictures have no small size (Linux, Windows) that is all an island of the overview shows.

use ghostex_islands_core::Tile;
use gpui::{
    App, Div, FontWeight, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::bar::{dot, face_icon, sound, tab_icon, text_width};
use super::body::Body;
use super::stage::{Face, IslandsStage};
use super::tabs::readable;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar_svg_icon;

const TEXT: f32 = 12.0;
const ICON: f32 = 22.0;
const PAD: f32 = 8.0;

pub(super) struct StandIn {
    pub(super) card: Div,
    /// It is drawn in the place of the picture and not over it.
    pub(super) instead: bool,
}

/// `drawn` is whether there is a picture of what it shows, `width` the card's.
pub(super) fn stand_in(
    face: &Face,
    drawn: bool,
    width: f32,
    scale: f32,
    window: &Window,
    cx: &App,
) -> Option<StandIn> {
    let card = || {
        div()
            .absolute()
            .inset_0()
            .px(px(PAD))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
    };
    let says = |text: SharedString| {
        let whole = text_width(&text, TEXT * scale, window);
        readable(whole, width - 2.0 * PAD).then(|| {
            div()
                .max_w_full()
                .truncate()
                .text_size(px(TEXT * scale))
                .text_color(titlebar_text_color().opacity(0.6))
                .child(text)
        })
    };
    let over = |card| {
        Some(StandIn {
            card,
            instead: false,
        })
    };
    let word = |word| says(ghostex_i18n::tr(word).to_string().into());
    match &face.body {
        Some(Body::Page(pane)) => {
            if !pane.read(cx).waits() {
                return None;
            }
            let site = face.page.as_ref().map(|page| page.site.clone());
            let icon = face_icon(face, ICON * scale);
            over(card().children(icon).children(site.and_then(says)))
        }
        // The card it has at its full size is too small to read here.
        Some(Body::Terminal(pane)) if pane.read(cx).sleeps() => Some(StandIn {
            card: card().children(word("Sleeping")),
            instead: true,
        }),
        Some(body) if drawn && !body.waits(cx) => None,
        _ => over(card().children(word("Loading…"))),
    }
}

/// Of a card without a picture: the least height a line of its title and its state take.
const LINE: f32 = 18.0;
const BIG_TEXT: f32 = 13.0;
const BIG_ICON: f32 = 26.0;
/// The least room a title is worth showing in, and one in which its words can break into lines.
const WORDS: (f32, f32) = (32.0, 80.0);

impl IslandsStage {
    /// The whole of an island of the overview where there are no pictures: which chat, terminal or
    /// page it is, how that is doing, and what is behind it. Nothing in its bar says it again.
    pub(super) fn whole_card(
        &self,
        tile: &Tile,
        (width, height): (f32, f32),
        cx: &App,
    ) -> Option<Div> {
        let scale = self.scale;
        // What fits is worked out in the lengths it has at 100% zoom, like a bar's.
        let (width, height) = (width / scale, height / scale);
        let active = tile.content().id;
        let face = self.face(active)?;
        let sleeps = matches!(&face.body, Some(Body::Terminal(pane)) if pane.read(cx).sleeps());
        let doing = face.doing.or_else(|| sleeps.then_some("Sleeping"));
        let behind = tile.tabs.iter().filter(|tab| tab.content.id != active);
        let mut dots = Vec::new();
        for color in behind.filter_map(|tab| self.face(tab.content.id)?.dot) {
            if !dots.contains(&color) {
                dots.push(color);
            }
        }
        let more = tile.tabs.len() - 1;
        let says = |text: SharedString| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(TEXT * scale))
                .text_color(titlebar_text_color().opacity(0.7))
                .child(text)
        };
        let row = || {
            div()
                .flex_none()
                .max_w_full()
                .h(px(LINE * scale))
                .flex()
                .items_center()
                .gap(px(6.0 * scale))
        };
        // The state stays when the island is low; the icon goes first, then the title's later lines.
        let below = (doing.is_some() as u8 + (more > 0) as u8) as f32 * (LINE + 6.0);
        let room = height - 2.0 * PAD - below;
        let icon = room >= BIG_ICON + 8.0 + LINE;
        let lines = (room - if icon { BIG_ICON + 8.0 } else { 0.0 }) / LINE;
        let wide = width - 2.0 * PAD;
        let lines = if wide < WORDS.1 { 1 } else { lines as usize }.clamp(1, 3);
        let title = (wide >= WORDS.0).then(|| {
            div()
                .w_full()
                .text_center()
                .text_size(px(BIG_TEXT * scale))
                .line_height(px(LINE * scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(titlebar_text_color())
                .map(|title| match lines {
                    1 => title.truncate(),
                    lines => title.line_clamp(lines),
                })
                .child(face.title.clone())
        });
        let speaker = sound(face)
            .map(|sound| titlebar_svg_icon(sound.icon(), 14.0 * scale, titlebar_icon_color()));
        Some(
            div()
                .absolute()
                .inset_0()
                .p(px(PAD * scale))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0 * scale))
                .overflow_hidden()
                .children(icon.then(|| tab_icon(face, BIG_ICON * scale)))
                .children(title)
                .children(doing.map(|doing| {
                    let doing = ghostex_i18n::tr(doing).to_string().into();
                    row()
                        .children(face.dot.map(|color| dot(color, scale)))
                        .child(says(doing))
                }))
                .children((more > 0 || speaker.is_some()).then(|| {
                    row()
                        .children(speaker)
                        .children((more > 0).then(|| says(format!("+{more}").into())))
                        .children(dots.into_iter().map(|color| dot(color, scale)))
                })),
        )
    }
}
