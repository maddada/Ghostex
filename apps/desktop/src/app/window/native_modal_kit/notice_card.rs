//! The one card every notice in the desktop app uses when it tells the user that something is off,
//! empty, missing or failed: an icon beside a short title, one or two plain lines under it, and the
//! button that fixes it.
//!
//! CDXC:DesignSystem 2026-12-04 DECISION:
//! User (notices page, "please fix this. it looks ugly. i don't want any notices looking this basic"; picked look A, "icon beside the title"): a notice is never a bare grey line. It is this card: the panel fill and hairline of the surface it sits on, a 16px icon in the muted colour beside a 2-to-6-word title, at most two sentences under it, and one main filled button (a second, neutral one only when it helps), no coloured border or tint. The same look is the phone's (apps/mobile/app/src/screens/settings/SettingsControls.tsx `NoticeCard`). Settings > Updates keeps its one plain line per computer (CDXC:Updates 2026-11-07 in apps/desktop/src/app/updates/remote.rs), by the user's choice on the same page.
//! SEE-ALSO: ai/ui-rules.md "Card and notice wording" (titles and sentences), [`neutral_button_fills`] (filled buttons only).

use super::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The colours of a notice card, taken from the surface it sits on, so the card reads as a panel of
/// that surface in dark, light, glass and over an artwork alike.
#[derive(Clone, Copy)]
pub(crate) struct NoticeColors {
    pub(crate) fill: Rgba,
    pub(crate) border: Rgba,
    pub(crate) title: Rgba,
    pub(crate) text: Rgba,
    pub(crate) icon: Rgba,
    pub(crate) light: bool,
    /// The surface's own zoom (the sidebar's), applied to every size in the card.
    pub(crate) scale: f32,
}

impl NoticeColors {
    /// A card inside an app modal or a Settings page: the modal's section panel and hairline.
    pub(crate) fn modal(p: &ModalPalette) -> Self {
        Self {
            fill: p.panel,
            border: p.hairline,
            title: p.foreground,
            text: p.muted,
            icon: p.muted,
            light: p.light,
            scale: 1.0,
        }
    }

    /// A card on a surface with its own palette (the sidebar, the work area, a view's window).
    pub(crate) fn new(light: bool, fill: Rgba, border: Rgba, title: Rgba, text: Rgba) -> Self {
        Self {
            fill,
            border,
            title,
            text,
            icon: text,
            light,
            scale: 1.0,
        }
    }

    /// Draws the card at the surface's zoom, for a surface that has one of its own (the sidebar).
    pub(crate) fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}

/// One button of a notice card. The first primary button is the main action.
pub(crate) struct NoticeAction {
    label: SharedString,
    primary: bool,
    busy: bool,
    on_press: BoundPress,
}

impl NoticeAction {
    /// The main action: the stronger filled button.
    pub(crate) fn primary(label: impl Into<SharedString>, on_press: BoundPress) -> Self {
        Self {
            label: label.into(),
            primary: true,
            busy: false,
            on_press,
        }
    }

    /// A second action: the neutral filled button.
    pub(crate) fn secondary(label: impl Into<SharedString>, on_press: BoundPress) -> Self {
        Self {
            label: label.into(),
            primary: false,
            busy: false,
            on_press,
        }
    }

    /// Shows a spinner and ignores presses while the action runs.
    pub(crate) fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
}

/// A notice card: icon, title, up to two sentences, and its buttons. Build it with
/// [`NoticeCard::new`], then [`NoticeCard::render`] with the surface's [`NoticeColors`].
pub(crate) struct NoticeCard {
    id: SharedString,
    icon: &'static str,
    title: SharedString,
    body: Option<SharedString>,
    detail: Option<SharedString>,
    actions: Vec<NoticeAction>,
}

impl NoticeCard {
    /// `id` names the card for accessibility and its buttons; `icon` is an app asset path such as
    /// `titlebar/info-circle.svg`.
    pub(crate) fn new(
        id: impl Into<SharedString>,
        icon: &'static str,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            title: title.into(),
            body: None,
            detail: None,
            actions: Vec::new(),
        }
    }

    /// One or two plain sentences: what happened, what to do.
    pub(crate) fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The raw reason an error carries (a server's message), drawn small under the body, so the
    /// title and body can stay plain.
    pub(crate) fn detail(mut self, detail: Option<impl Into<SharedString>>) -> Self {
        self.detail = detail
            .map(Into::into)
            .filter(|text: &SharedString| !text.trim().is_empty());
        self
    }

    pub(crate) fn action(mut self, action: NoticeAction) -> Self {
        self.actions.push(action);
        self
    }

    pub(crate) fn render(self, colors: &NoticeColors) -> AnyElement {
        render_notice_card(self, *colors)
    }
}

/// Where the text and the buttons start: past the 16px icon and its 8px gap.
const NOTICE_TEXT_INDENT: f32 = 24.0;

#[inline(never)]
fn render_notice_card(card: NoticeCard, c: NoticeColors) -> AnyElement {
    let NoticeCard {
        id,
        icon,
        title,
        body,
        detail,
        actions,
    } = card;
    let z = c.scale;
    let title = tr_text(title);
    let buttons: Vec<AnyElement> = actions
        .into_iter()
        .enumerate()
        .map(|(index, action)| notice_button(&id, index, action, c))
        .collect();
    v_flex()
        .id(ElementId::Name(id.clone()))
        .role(gpui::Role::Group)
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .px(px(16.0 * z))
        .py(px(14.0 * z))
        .rounded(px(MODAL_RADIUS_SECTION * z))
        .border_1()
        .border_color(hsla(c.border))
        .bg(hsla(c.fill))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(px(8.0 * z))
                .items_center()
                .child(modal_icon(icon, 16.0 * z, c.icon).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(13.0 * z))
                        .line_height(px(18.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.title))
                        .child(crate::app::screenshot_mode::masked_string(
                            title.to_string(),
                        )),
                ),
        )
        .when_some(body, |this, body| {
            this.child(
                div()
                    .mt(px(4.0 * z))
                    .pl(px(NOTICE_TEXT_INDENT * z))
                    .text_size(px(12.0 * z))
                    .line_height(px(17.4 * z))
                    .text_color(hsla(c.text))
                    .child(crate::app::screenshot_mode::masked_string(
                        tr_text(body).to_string(),
                    )),
            )
        })
        .when_some(detail, |this, detail| {
            this.child(
                div()
                    .mt(px(6.0 * z))
                    .pl(px(NOTICE_TEXT_INDENT * z))
                    .text_size(px(11.0 * z))
                    .line_height(px(15.0 * z))
                    .text_color(hsla(rgba_of(c.text, 0.85)))
                    // A server's raw reason can name a path, a host or a key: every card's detail
                    // is masked here while Broadcast mode is on.
                    .child(crate::app::screenshot_mode::masked_string(
                        detail.to_string(),
                    )),
            )
        })
        .when(!buttons.is_empty(), |this| {
            this.child(
                h_flex()
                    .mt(px(12.0 * z))
                    .pl(px(NOTICE_TEXT_INDENT * z))
                    .flex_wrap()
                    .gap(px(8.0 * z))
                    .children(buttons),
            )
        })
        .into_any_element()
}

fn notice_button(
    card: &SharedString,
    index: usize,
    action: NoticeAction,
    c: NoticeColors,
) -> AnyElement {
    let NoticeAction {
        label,
        primary,
        busy,
        on_press,
    } = action;
    let z = c.scale;
    let fills = if primary {
        primary_button_fills_for(c.light)
    } else {
        neutral_button_fills(c.light)
    };
    let label = tr_text(label);
    h_flex()
        .id(ElementId::Name(format!("{card}-action-{index}").into()))
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .h(px(28.0 * z))
        .px(px(12.0 * z))
        .gap(px(6.0 * z))
        .items_center()
        .justify_center()
        .rounded(px(7.0 * z))
        .bg(hsla(fills.rest))
        .text_size(px(12.0 * z))
        .line_height(px(16.0 * z))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(c.title))
        .whitespace_nowrap()
        .when(busy, |this| {
            this.opacity(0.6)
                .cursor_default()
                .child(modal_spinner(c.title))
        })
        .when(!busy, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .active(move |this| this.bg(hsla(fills.pressed)))
                .on_bound_press(stopping_press(on_press))
        })
        .child(label)
        .into_any_element()
}
