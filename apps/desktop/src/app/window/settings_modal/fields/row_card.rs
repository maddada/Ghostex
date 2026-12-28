//! A setting's own warning or error, drawn as a card inside the setting's row: under its title and
//! control, with the row's normal spacing above it, so the group's hairline falls above the row and
//! under the card, never between the two. A warning the reader dismisses folds into the row's
//! yellow i (fields/row.rs `row_issue_icon`), and a click on the i brings the card back.
//!
//! CDXC:Settings 2026-12-09 DECISION: User, on the warnings page (Q976 "card-then-i"): "pls show the
//! warning below in a card below the setting not as a section with separator line above it!! do
//! this for all similar warnings/errors we show, needs to be a card not a new section in settings",
//! and "the card is fine but please make sure the spacing from the top is not as ugly as this one".
//! One card for every warning or error about one setting: the shared notice card (title, at most
//! two sentences, neutral buttons) on a fill one step off the row's card, a yellow triangle for a
//! warning and a grey alert circle for an error. A warning's Dismiss folds it into the row's yellow
//! i; an error stays until the next try works. The phone draws the same card inside the setting's
//! row card (apps/mobile/app/src/screens/settings/SettingsControls.tsx `RowCard`).

use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::super::store::SettingsStore;
use super::icon;
use super::row::ROW_PADDING_X;
use gpui::{
    AnyElement, App, Context, Entity, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use gpui_component::v_flex;
use std::rc::Rc;

/// The space between a row's own padding and its card, on top of the row's bottom padding, so the
/// card sits as far under the title as the next row's hairline would.
const ROW_CARD_GAP: f32 = 2.0;
/// The space under the card, the same as a notice in its own row (`card_inset`).
const ROW_CARD_BOTTOM: f32 = 14.0;
/// The grey alert circle of an error card.
const ALERT_CIRCLE: &str = "titlebar/alert-circle.svg";

/// Whether the card is about something to fix (a warning) or something that failed (an error).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowCardTone {
    Warning,
    Error,
}

/// A setting's warning or error card. Build it with [`row_card`], then attach it to its row with
/// [`with_row_card`].
pub(crate) struct RowCard {
    tone: RowCardTone,
    card: NoticeCard,
}

/// A card titled `title` (2 to 6 words, ai/ui-rules.md "Card and notice wording").
pub(crate) fn row_card(
    id: impl Into<SharedString>,
    tone: RowCardTone,
    title: impl Into<SharedString>,
) -> RowCard {
    let icon = match tone {
        RowCardTone::Warning => icon::ALERT_TRIANGLE,
        RowCardTone::Error => ALERT_CIRCLE,
    };
    RowCard {
        tone,
        card: NoticeCard::new(id, icon, title),
    }
}

impl RowCard {
    /// One or two plain sentences: what happened, what to do.
    pub(crate) fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.card = self.card.body(body);
        self
    }

    /// The raw reason an error carries, small under the body.
    pub(crate) fn detail(mut self, detail: Option<impl Into<SharedString>>) -> Self {
        self.card = self.card.detail(detail);
        self
    }

    pub(crate) fn action(mut self, action: NoticeAction) -> Self {
        self.card = self.card.action(action);
        self
    }

    /// The raw error behind a Details button (ai/ui-rules.md "Card and notice wording": raw output
    /// only behind Details); call it after the card's own actions so Details comes last.
    pub(crate) fn folded_detail<V: 'static>(
        mut self,
        store: &Entity<SettingsStore>,
        key: impl Into<SharedString>,
        detail: Option<String>,
        cx: &Context<V>,
    ) -> Self {
        let Some(detail) = detail.filter(|detail| !detail.trim().is_empty()) else {
            return self;
        };
        let key: SharedString = key.into();
        let open = store.read(cx).row_card_details_open(&key);
        if open {
            self.card = self.card.detail(Some(detail));
        }
        let store = store.clone();
        self.card = self.card.action(NoticeAction::secondary(
            if open { "Hide details" } else { "Details" },
            bind_press(cx, move |_: &mut V, _window, cx| {
                store.update(cx, |store, cx| store.toggle_row_card_details(&key, cx));
            }),
        ));
        self
    }

    pub(crate) fn render(self, p: &SettingsPalette) -> AnyElement {
        let mut colors = NoticeColors::new(
            p.light,
            p.row_card_fill(),
            p.hairline,
            p.foreground,
            p.muted,
        );
        if self.tone == RowCardTone::Warning {
            colors.icon = p.agent_flag_warning_yellow();
        }
        self.card.render(&colors)
    }
}

/// The row with its card under it, as one child of its group. `None` is the row alone.
pub(crate) fn with_row_card(row: AnyElement, card: Option<AnyElement>) -> AnyElement {
    let Some(card) = card else {
        return row;
    };
    v_flex()
        .w_full()
        .child(row)
        .child(
            div()
                .w_full()
                .px(px(ROW_PADDING_X))
                .pt(px(ROW_CARD_GAP))
                .pb(px(ROW_CARD_BOTTOM))
                .child(card),
        )
        .into_any_element()
}

/// Whether the warning card `key` shows folded into its row's yellow i (dismissed, and not
/// reopened from the i during this visit).
pub(crate) fn row_card_folded(store: &Entity<SettingsStore>, key: &str, cx: &App) -> bool {
    store.read(cx).row_card_folded(key)
}

/// The card's Dismiss: folds it into the row's yellow i and remembers that across visits.
pub(crate) fn row_card_dismiss<V: 'static>(
    store: &Entity<SettingsStore>,
    key: impl Into<SharedString>,
    cx: &Context<V>,
) -> NoticeAction {
    let store = store.clone();
    let key: SharedString = key.into();
    NoticeAction::secondary(
        "Dismiss",
        bind_press(cx, move |_: &mut V, _window, cx| {
            store.update(cx, |store, cx| store.dismiss_row_card(&key, cx));
        }),
    )
}

/// The yellow i's click: shows the dismissed card `key` again.
pub(crate) fn row_card_reopen(
    store: &Entity<SettingsStore>,
    key: impl Into<SharedString>,
) -> BoundPress {
    let store = store.clone();
    let key: SharedString = key.into();
    Rc::new(move |_window: &mut gpui::Window, cx: &mut App| {
        store.update(cx, |store, cx| store.reopen_row_card(&key, cx));
    })
}
