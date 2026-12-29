//! An Inbox row and an Inbox header while nothing points at them (gx-chat-core `extras::row_asks`).
//! The all-projects Inbox (native_inbox/) uses the same words.

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use super::tool_card::mix;
use ghostex_gx_chat_core::extras::row_asks::{Asks, asks};
use ghostex_gx_protocol::suggestion_ratings::{self, SuggestionRating};
use ghostex_i18n::tr;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use serde_json::Value;

/// The mark of a row that waits for a yes, which stands before its time; `None` for every other row.
pub(crate) fn rest_mark(row: &Value) -> Option<String> {
    Some(match asks(row)? {
        Asks::Allow => tr("Allow?").to_string(),
        Asks::Secret => tr("Secret").to_string(),
        Asks::Merge => tr("Merge?").to_string(),
    })
}

/// A row's time takes at least this much ("59m"), so the marks before it stand under each other.
pub(crate) const AGE_WIDTH: f32 = 28.0;

/// [`rest_mark`]'s words, plain like the time after them and in the title's colour.
pub(crate) fn mark_text(words: String, size: gpui::Pixels, ink: gpui::Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(size)
        .text_color(ink)
        .child(words)
        .into_any_element()
}

/// A rating mark's width beside text of `size`, the same for all four, so they make one column.
pub(crate) fn rating_width(size: gpui::Pixels) -> gpui::Pixels {
    size * 2.0
}

/// A suggestion's rating between its icon and its title, in its own light colour; pointing at it
/// says how high it is. `ink` and `muted` are the text colours of what it stands on, `id` names it.
///
/// CDXC:Inbox 2026-12-29 DECISION:
/// User: "can we please have light colors on the p1 p2 p3 p4? very light colors and when i hover we say how high priority each one is". Each of the four has a faint fill of its own, warm for P0 and P1, cool for P2 and gray for P3, and the letters always stay, so no rating is told by colour alone.
///
/// CDXC:Inbox 2026-12-29 WHY:
/// It stands in front of the title because a row's buttons take the place of its time under the pointer: there it would be gone before anyone could rest on it. The letters are the theme's own text colour with some of the hue in it, which keeps them readable in every theme.
/// SEE-ALSO: apps/mobile/app/src/inbox/RatingMark.tsx (the same colours).
pub(crate) fn rating_mark(
    id: impl Into<SharedString>,
    row: &Value,
    size: gpui::Pixels,
    ink: Hsla,
    muted: Hsla,
    light: bool,
) -> Option<AnyElement> {
    let rating = rating_of(row)?;
    let hue = |dark: u32, on_light: u32| Hsla::from(rgb(if light { on_light } else { dark }));
    let tinted = |hue: Hsla| {
        let fill = hue.opacity(if light { 0.12 } else { 0.16 });
        (fill, mix(ink, hue, 0.55))
    };
    let (fill, words) = match rating.id {
        "p0" => tinted(hue(0xf28b82, 0xc5403a)),
        "p1" => tinted(hue(0xe8b56a, 0xa86400)),
        "p2" => tinted(hue(0x86b4dc, 0x3a72a8)),
        _ => (ink.opacity(0.06), muted),
    };
    Some(
        div()
            .id(id.into())
            .flex_shrink_0()
            .w(rating_width(size))
            .text_center()
            .whitespace_nowrap()
            .rounded(size * 0.35)
            .bg(fill)
            .text_size(size * 0.88)
            .line_height(size * 1.36)
            .text_color(words)
            .child(rating.word)
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(rating.label).build(window, cx)
            })
            .into_any_element(),
    )
}

/// A suggestion's rating; `None` for one without.
pub(crate) fn rating_of(row: &Value) -> Option<&'static SuggestionRating> {
    suggestion_ratings::parse(row["priority"].as_str()?)
}

/// Catch up's line about `row` ("P1 \u{b7} Bug suggestion from Cakes") without the rating, which has
/// its mark beside it.
pub(crate) fn without_rating<'a>(row: &Value, line: &'a str) -> &'a str {
    match rating_of(row) {
        Some(_) => suggestion_ratings::split_front(line).1,
        None => line,
    }
}

/// Whether this screen has a pointer that can rest on something. A touch screen's browser has none:
/// a tap opens the row's card, and the headers keep their buttons.
pub(crate) fn pointer_can_hover() -> bool {
    #[cfg(ghostex_web)]
    return !web_sys::window()
        .and_then(|window| window.match_media("(hover: none)").ok().flatten())
        .is_some_and(|query| query.matches());
    #[cfg(not(ghostex_web))]
    true
}

/// A header's `buttons`, seen while the pointer is on the header (`group`) or one of their menus is
/// open (`pinned`). Their room stays, so its name never moves.
pub(super) fn header_buttons(
    buttons: Vec<AnyElement>,
    group: SharedString,
    pinned: bool,
    p: &ChatAppearance,
) -> Vec<AnyElement> {
    if pinned || buttons.is_empty() || !pointer_can_hover() {
        return buttons;
    }
    vec![
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(super::work_cards::HEAD_GAP * p.scale))
            .opacity(0.0)
            .group_hover(group, |buttons| buttons.opacity(1.0))
            .children(buttons)
            .into_any_element(),
    ]
}

/// Leads a row's key in `dock_menu_row` while its Choices menu is the one open, not its ⋯.
pub(super) const CHOICES_OF: &str = "choices:";

impl NativeChatView {
    /// Whether a menu of the row `key` is open, its ⋯ or its Choices.
    pub(super) fn row_menu_open(&self, key: &str) -> bool {
        self.dock_row_menu_open(key) || self.dock_row_menu_open(&format!("{CHOICES_OF}{key}"))
    }

    /// Whether the row named `name` shows its buttons: the pointer is on it.
    pub(super) fn row_pointed_at(&self, name: &str) -> bool {
        self.board.done_hovered.as_deref() == Some(name)
    }

    /// Whether a menu of the header `element` is open: its buttons' ids start with its own.
    pub(super) fn header_menu_open(&self, element: &str) -> bool {
        (self.board.dock_menu_row.as_ref())
            .is_some_and(|(name, _)| name.starts_with(element) && self.dock_row_menu_open(name))
    }

    /// An `on_hover` for the row named `name`, which [`Self::row_pointed_at`] answers by.
    pub(super) fn point_at_row(
        name: String,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static {
        cx.listener(move |this, on: &bool, _, cx| {
            let own = this.board.done_hovered.as_ref() == Some(&name);
            if *on != own {
                this.board.done_hovered = on.then(|| name.clone());
                this.notify_composer(cx);
            }
        })
    }
}
