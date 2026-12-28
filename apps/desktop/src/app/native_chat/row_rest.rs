//! An Inbox row and an Inbox header while nothing points at them (gx-chat-core `extras::row_asks`).
//! The all-projects Inbox (native_inbox/) uses the same words.

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use ghostex_gx_chat_core::extras::row_asks::{Asks, asks};
use ghostex_i18n::tr;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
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

/// The space between a row's mark and its time, and at each side of the mark's words.
pub(crate) const MARK_GAP: f32 = 8.0;

/// A row's time takes at least this much ("59m"), so the marks before it stand under each other.
pub(crate) const AGE_WIDTH: f32 = 28.0;

/// [`rest_mark`]'s words as a small pill, no taller than the row's own line.
pub(crate) fn mark_pill(
    words: String,
    scale: f32,
    fill: gpui::Hsla,
    ink: gpui::Hsla,
) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(MARK_GAP * scale))
        .rounded_full()
        .bg(fill)
        .text_size(px(12.0 * scale))
        .line_height(px(19.0 * scale))
        .text_color(ink)
        .child(words)
        .into_any_element()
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
