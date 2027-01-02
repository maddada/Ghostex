//! The (i) that holds an explanation: right after the title of a page, a section, a row, a list
//! item or a dialog, with the text in Settings' tooltip.
//!
//! CDXC:Settings 2027-01-02 DECISION:
//! User, of an account's settings: "please let's make these not show the explanation right there and instead show the explanation inside a i icon that i hover next to the title (like we do elsewhere in settings) let's do this everywhere in settings honestly i want settings to look nicer and these long descriptions ruin this". So no explanation stands under or beside a title in Settings, its sections, lists and dialogs: [`InfoIcon`] has it, and the shared pieces (`RowSpec::description`, `settings_section`'s explanation, `explained`, `OpenRow::about`) put it there. What stays in view says how something stands or what happened (on which computer, errors, progress, counts), and what an action that can't be undone takes away. Supersedes the line under every page's title of 2026-11-08 (Q1712); the 2026-09-09 rule for rows now holds for all of them.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::icon;
use super::row::{TOOLTIP_DELAY, settings_icon, settings_tooltip_bubble};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

/// The hover group of every row that isn't a `setting_row`, so an icon in its title shows with it.
pub(crate) const ITEM_GROUP: &str = "settings-list-item";

/// How wide an explanation gets (`SettingDescriptionTooltip`).
const WIDTH: f32 = 350.0;

/// The icon with its explanation. It shows its text while the pointer is on it, and while Tab has
/// brought the focus to it; its press does nothing (`placed_tooltip`'s decision in row.rs).
#[derive(IntoElement)]
pub(crate) struct InfoIcon {
    id: ElementId,
    label: SharedString,
    /// Paragraphs, translated.
    text: SharedString,
    group: Option<SharedString>,
    placement: ManagedTooltipPlacement,
    width: f32,
    size: f32,
    muted: gpui::Rgba,
    ring: gpui::Rgba,
}

impl InfoIcon {
    pub(crate) fn new(
        p: &SettingsPalette,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
    ) -> Self {
        let text = tr_text(text);
        Self {
            id: id.into(),
            label: tr_text("More information"),
            text: crate::hotkey_label::text_with_key_icons(&text).into(),
            group: None,
            placement: ManagedTooltipPlacement::Right,
            width: WIDTH,
            size: 15.0,
            muted: p.muted,
            ring: p.ring,
        }
    }

    /// Shows only while the pointer is on `group`, or Tab on the icon. Its room is always there.
    pub(crate) fn in_group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// What a screen reader calls it: the title it stands beside.
    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Its text opens under it instead of beside it, where a narrow window would push it over the
    /// name it explains.
    pub(crate) fn below(mut self, width: f32) -> Self {
        self.placement = ManagedTooltipPlacement::Below;
        self.width = width;
        self
    }
}

impl RenderOnce for InfoIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let by_keyboard = focus.is_focused(window) && window.last_input_was_keyboard();
        let ring = ui_focus_ring_inset(self.ring);
        let (placement, width, text) = (self.placement, self.width, self.text.clone());
        let offset = match placement {
            ManagedTooltipPlacement::Right => 8.0,
            _ => 6.0,
        };
        let bubble = move |window: &mut Window, cx: &mut App| {
            settings_tooltip_bubble(
                text.clone(),
                Some((placement, offset)),
                Some(width),
                false,
                window,
                cx,
            )
        };
        let tip = by_keyboard.then(|| bubble(window, cx));
        let button = div()
            .id(self.id)
            .track_focus(&focus)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .aria_description(self.text)
            .flex_shrink_0()
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .map(|button| match self.group {
                Some(group) => button
                    .opacity(if by_keyboard { 1.0 } else { 0.0 })
                    .group_hover(group, |this| this.opacity(1.0)),
                None => button.opacity(0.75).hover(|this| this.opacity(1.0)),
            })
            .focus_visible(move |this| this.opacity(1.0).shadow(ring))
            // A press reads; it never works the row the icon stands in.
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(|event: &gpui::KeyDownEvent, _, cx| {
                // Out of Settings' type-to-search.
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                }
            })
            .child(settings_icon(icon::INFO_CIRCLE, self.size, self.muted))
            .managed_tooltip_staying_on_press(placement, Some(TOOLTIP_DELAY), None, bubble);
        div()
            .flex_shrink_0()
            .flex()
            .child(button)
            .children(tip.map(|tip| {
                gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopCenter)
                        .offset(gpui::point(px(-9.0), px(18.0)))
                        .snap_to_window_with_margin(px(8.0))
                        .child(tip),
                )
                // Over a dialog too.
                .with_priority(3)
            }))
    }
}

/// `title` with its explanation behind the (i) right after it, as the title of a list item, an
/// extension's card or a form's field. The row around it is an [`ITEM_GROUP`]. Like a list item's
/// title, one written in the code is translated here and a name stays as it is.
pub(crate) fn explained(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    title: impl IntoElement + 'static,
    about: impl Into<SharedString>,
) -> AnyElement {
    let about = about.into();
    let title = super::row::list_item_title(title);
    if about.is_empty() {
        return title;
    }
    h_flex()
        .min_w_0()
        .max_w_full()
        .items_center()
        .gap(px(4.0))
        .child(div().min_w_0().child(title))
        .child(
            InfoIcon::new(
                p,
                ElementId::Name(format!("{}-about", id.into()).into()),
                about,
            )
            .in_group(ITEM_GROUP),
        )
        .into_any_element()
}
