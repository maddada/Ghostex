//! The rows of the page's groups: an icon, a name, a quiet line under it that starts with a status
//! dot and wraps, and at the right a price and the buttons.
use super::super::super::fields::{
    LIST_ITEM_DOT, ListItemStatus, Off, RoomSide, description_info_button, locked_cover, room_for,
    settings_icon, settings_list_item_wrapped_with_icon, skeleton, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::agents::logos::agent_logo;
use super::CloudBoxesTab;
use crate::app::window::native_modal_kit::ui_focus_ring_inset;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, ElementId, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The quiet line of a row.
pub(super) struct Line {
    pub(super) dot: ListItemStatus,
    /// Facts, drawn with a dot between them.
    pub(super) facts: Vec<String>,
    /// The last fact, in the text's full colour: what it cost.
    pub(super) strong: Option<String>,
    /// It isn't known yet: a skeleton of this, what will most likely stand here.
    pub(super) to_come: Option<String>,
}

impl Line {
    pub(super) fn new(dot: ListItemStatus, text: impl Into<String>) -> Self {
        Self {
            dot,
            facts: vec![text.into()],
            strong: None,
            to_come: None,
        }
    }

    /// A line that isn't known yet and will most likely be `likely`.
    pub(super) fn to_come(likely: String) -> Self {
        Self {
            dot: ListItemStatus::Neutral,
            facts: Vec::new(),
            strong: None,
            to_come: Some(likely),
        }
    }

    fn render(self, p: &SettingsPalette) -> AnyElement {
        let dot = if self.to_come.is_some() {
            Hsla::from(p.foreground_alpha(0.07))
        } else {
            Hsla::from(self.dot.dot_color(p))
        };
        let mut text = (self.facts.into_iter())
            .filter(|fact| !fact.is_empty())
            .map(|fact| ghostex_i18n::tr(&fact).to_string())
            .collect::<Vec<_>>()
            .join(" · ");
        let highlight = self.strong.map(|strong| {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            let start = text.len();
            text.push_str(&strong);
            let style = HighlightStyle {
                color: Some(Hsla::from(p.foreground)),
                ..HighlightStyle::default()
            };
            (start..text.len(), style)
        });
        let text = match self.to_come {
            Some(likely) => words_to_come(p, likely),
            None => (StyledText::new(text).with_highlights(highlight)).into_any_element(),
        };
        h_flex()
            .w_full()
            .items_start()
            .gap(px(7.0))
            .child(
                div()
                    .flex_shrink_0()
                    // The middle of the first line of text.
                    .mt(px(6.0))
                    .size(px(LIST_ITEM_DOT))
                    .rounded_full()
                    .bg(dot),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element()
    }
}

/// What stands before a row's name.
pub(super) enum RowIcon<'a> {
    Plain(&'static str),
    /// The logo of an agent, or a chat bubble for one without a logo.
    Agent(Option<&'a str>),
}

pub(super) struct Row<'a> {
    pub(super) id: &'a str,
    pub(super) icon: RowIcon<'a>,
    pub(super) title: AnyElement,
    pub(super) info: Option<AnyElement>,
    pub(super) line: Line,
    pub(super) controls: Vec<AnyElement>,
}

impl Row<'_> {
    pub(super) fn render(self, p: &SettingsPalette) -> AnyElement {
        let plain = |path| settings_icon(path, 17.0, p.muted).into_any_element();
        let icon = match self.icon {
            RowIcon::Plain(path) => plain(path),
            RowIcon::Agent(agent) => (agent.and_then(|agent| agent_logo(agent, 17.0, p)))
                .unwrap_or_else(|| plain("modals/settings/message-circle.svg")),
        };
        let title = h_flex()
            .min_w_0()
            .items_center()
            .gap(px(4.0))
            .child(self.title)
            .children(self.info);
        let controls = (!self.controls.is_empty()).then(|| {
            h_flex()
                .max_w_full()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .children(self.controls)
                .into_any_element()
        });
        let group = row_group(self.id);
        div()
            .id(ElementId::Name(group.clone()))
            .group(group)
            .w_full()
            .child(settings_list_item_wrapped_with_icon(
                p,
                icon,
                title,
                self.line.render(p),
                controls,
            ))
            .into_any_element()
    }
}

/// `text` with the room of `other`, when there is one, also where that takes more lines.
pub(super) fn in_room_of(text: impl IntoElement, other: Option<String>) -> AnyElement {
    let line = |text: AnyElement| {
        div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .child(text)
            .into_any_element()
    };
    let text = line(text.into_any_element());
    match other {
        Some(other) => {
            let other = line(other.into_any_element());
            room_for(RoomSide::Start, Some(text), vec![other]).into_any_element()
        }
        None => text,
    }
}

/// Words that are still to come: a quiet block as wide and as high as `likely` is in their place.
pub(super) fn words_to_come(p: &SettingsPalette, likely: impl Into<SharedString>) -> AnyElement {
    let words = div().min_w_0().child(likely.into());
    h_flex()
        .w_full()
        .child(skeleton(p, words))
        .into_any_element()
}

/// Beside a heading whose rows are from before, because they couldn't be read again.
pub(super) fn stale_note(p: &SettingsPalette, id: &'static str, why: String) -> AnyElement {
    div()
        .id(id)
        .text_size(px(13.0))
        .line_height(px(18.85))
        .text_color(Hsla::from(p.muted))
        .child(ghostex_i18n::tr("Last check failed"))
        .tooltip(tooltip_text(why))
        .into_any_element()
}

/// Reads everything again after a failed check: words, no higher than the heading they stand in, so
/// nothing under it moves when they come.
pub(super) fn try_again_words(
    p: &SettingsPalette,
    id: &'static str,
    cx: &mut Context<CloudBoxesTab>,
) -> AnyElement {
    let words = ghostex_i18n::tr("Try Again");
    let ring = ui_focus_ring_inset(p.ring);
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(words)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.rounded(px(4.0)).shadow(ring))
        .text_size(px(13.0))
        .line_height(px(18.85))
        .text_color(Hsla::from(p.foreground))
        .underline()
        .cursor_pointer()
        .child(words)
        .on_click(cx.listener(|page, _, _, cx| page.refresh_all(cx)))
        .into_any_element()
}

/// Controls filled from what an earlier visit knew: to look at until this visit has read it.
pub(super) fn only_shown(controls: Div, off: Off) -> Div {
    controls
        .when(off.dimmed(), |controls| controls.opacity(0.5))
        .when(off.locked(), |controls| {
            controls.relative().child(locked_cover())
        })
}

fn row_group(id: &str) -> SharedString {
    format!("cloud-boxes-row-{id}").into()
}

/// The (i) of [`Row`] `id`, which shows while the pointer is on the row.
pub(super) fn row_info(
    p: &SettingsPalette,
    id: &str,
    tooltip: impl Into<SharedString>,
) -> AnyElement {
    let group = row_group(id);
    description_info_button(
        p,
        ElementId::Name(format!("{group}-info").into()),
        group,
        tooltip,
    )
}

/// A name that isn't a link; a long one ends in an ellipsis.
pub(super) fn plain_title(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .truncate()
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

/// What a service asks for an hour, and for which box.
pub(super) fn price_block(p: &SettingsPalette, price: &str, of: &str) -> Option<AnyElement> {
    (!price.is_empty()).then(|| {
        v_flex()
            .flex_shrink_0()
            .items_end()
            .mr(px(4.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(Hsla::from(p.foreground))
                    .whitespace_nowrap()
                    .child(ghostex_i18n::tr_sent(price)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(Hsla::from(p.muted))
                    .whitespace_nowrap()
                    .child(ghostex_i18n::tr_sent(of)),
            )
            .into_any_element()
    })
}
