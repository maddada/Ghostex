//! The header's pinnable controls and how they look: the 16px icon rule, the icon-only button and
//! the ⋯ menu's row with its pin. Its own file so the native-modal-demo can draw the app's real
//! rows and buttons; what pins them and what they do is render/workarea_header/header_pins.rs.
use crate::app::helpers::menu_letters::{
    MENU_KEY_TEXT, menu_key_cell, menu_key_under_pin, menu_row_key,
};
use crate::app::native_sidebar::commit_lines::{commit_lines, compact_count};
use gpui::{
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::h_flex;

use super::*;
use crate::*;

/// The logos the header's bot buttons draw (claude_web/place.rs `WebPlace::icon`).
pub(crate) const HEADER_CLAUDE_ICON: &str = "agent-icons/claude.svg";
pub(crate) const HEADER_GROK_ICON: &str = "agent-icons/grok-build.svg";

/// One control of the header's trailing half that can be pinned or kept in the ⋯ menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeaderSlot {
    Work,
    SessionDetails,
    Share,
    Popout,
    Start,
    Open,
    Commit,
    Voice,
    BottomPanel,
    SidePanel,
    /// Only in the bar of a pane in Ghostex Flow (islands/new_pane_menu.rs).
    NewPane,
}

/// The ⋯ menu's groups, in order (this chat, the project, agents, panels), with the rows each
/// holds in order. The menu draws a divider between groups and no group titles (CDXC:Titlebar
/// 2026-12-05 in render/workarea_header/header_pins.rs).
pub(crate) const HEADER_MORE_GROUPS: [&[HeaderSlot]; 4] = [
    &[
        HeaderSlot::Work,
        HeaderSlot::SessionDetails,
        HeaderSlot::Share,
        HeaderSlot::Popout,
    ],
    &[HeaderSlot::Start, HeaderSlot::Open, HeaderSlot::Commit],
    &[HeaderSlot::Voice],
    &[
        HeaderSlot::BottomPanel,
        HeaderSlot::SidePanel,
        HeaderSlot::NewPane,
    ],
];

impl HeaderSlot {
    pub(crate) const ALL: [Self; 11] = [
        Self::Work,
        Self::SessionDetails,
        Self::Share,
        Self::Popout,
        Self::Start,
        Self::Open,
        Self::Commit,
        Self::Voice,
        Self::BottomPanel,
        Self::SidePanel,
        Self::NewPane,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::SessionDetails => "sessionDetails",
            Self::Share => "share",
            Self::Popout => "popout",
            Self::Start => "start",
            Self::Open => "open",
            Self::Commit => "commit",
            Self::Voice => "voice",
            Self::BottomPanel => "bottomPanel",
            Self::SidePanel => "sidePanel",
            Self::NewPane => "newPane",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|slot| slot.key() == key)
    }

    /// The chat's and project's own controls start in the header; the rest start in ⋯.
    pub(crate) fn pinned_by_default(self) -> bool {
        ghostex_settings_catalog::header_pins::pinned_by_default(self.key())
    }

    /// Work is always in ⋯ (CDXC:Titlebar 2026-12-26 in render/workarea_header/header_pins.rs).
    pub(crate) fn can_pin(self) -> bool {
        self != Self::Work
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Work => "Work",
            Self::SessionDetails => "Session Details",
            Self::Share => "Share",
            Self::Popout => "Popout",
            Self::Start => "Start",
            Self::Open => "Open",
            Self::Commit => "Commit",
            Self::Voice => "Voice Call",
            Self::BottomPanel => "Bottom panel",
            Self::SidePanel => "Side panel",
            Self::NewPane => "New pane",
        }
    }

    /// The row's icon and its size inside the 16px box (`header_icon_size`).
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Work => "titlebar/layout-board-split.svg",
            Self::SessionDetails => "titlebar/circle-half.svg",
            Self::Share => ghostex_gx_core::protocol::collab_icon::COLLAB_ICON_PATH,
            Self::Popout => "titlebar/external-link.svg",
            Self::Start => TITLEBAR_ICON_PLAYER_PLAY,
            Self::Open => TITLEBAR_ICON_FOLDER_OPEN,
            Self::Commit => TITLEBAR_ICON_GIT_COMMIT,
            Self::Voice => "titlebar/headset.svg",
            Self::BottomPanel => TITLEBAR_ICON_PANEL_BOTTOM,
            Self::SidePanel => TITLEBAR_ICON_PANEL_RIGHT,
            Self::NewPane => "titlebar/layout-grid.svg",
        }
    }
}

/// CDXC:Titlebar 2026-11-19 DECISION:
/// User: "some of the icons visually look bigger than others (especially the claude one looks bigger than all the others)". Every header icon sits in one 16px box. Outline icons (Tabler, 2-unit stroke) are drawn at 16px, which leaves about 12px of shape; Claude's logo fills its square edge to edge and Grok's nearly so, and solid shapes look heavier, so the solid ones are drawn to about 11px of shape: Claude at 11px, Grok at 12px, Work's board (which leaves a sixth empty each side) at 15px.
pub(crate) fn header_icon_size(path: &str) -> f32 {
    if path == HEADER_CLAUDE_ICON {
        11.0
    } else if path == HEADER_GROK_ICON {
        12.0
    } else if path == "titlebar/layout-board-split.svg" {
        15.0
    } else {
        HEADER_ICON_BOX
    }
}

/// The square every header icon is centred in.
pub(crate) const HEADER_ICON_BOX: f32 = 16.0;

/// `path` drawn by the sizing rule, centred in the 16px box.
pub(crate) fn header_icon(path: &'static str, color: gpui::Hsla) -> impl IntoElement {
    header_icon_at(path, color, 1.0)
}

/// The same `scale` times as big, for a pane's bar in Ghostex Flow.
pub(crate) fn header_icon_at(
    path: &'static str,
    color: gpui::Hsla,
    scale: f32,
) -> impl IntoElement {
    div()
        .flex()
        .flex_shrink_0()
        .size(px(HEADER_ICON_BOX * scale))
        .items_center()
        .justify_center()
        .child(titlebar_svg_icon(
            path,
            header_icon_size(path) * scale,
            color,
        ))
}

/// The shared header look for an icon-only control: 27px tall, at least as wide, one hover fill
/// and one fill while on or open.
pub(crate) fn header_icon_button(
    id: impl Into<gpui::ElementId>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .h(px(TITLEBAR_CONTROL_HEIGHT))
        .min_w(px(TITLEBAR_CONTROL_HEIGHT))
        .px(px(5.5))
        .rounded(px(TITLEBAR_BUTTON_RADIUS))
        .cursor_default()
        .when(cfg!(target_os = "windows"), |this| this.occlude())
        .when(on, |this| this.bg(titlebar_active_segment_color()))
        .hover(move |this| {
            if on {
                this.bg(titlebar_active_segment_color())
            } else {
                this.bg(titlebar_button_hover_color())
            }
        })
}

/// Pins (`pinned: true`) or unpins a header control. From a ⋯ row's pin and the Unpin row of a
/// control's right-click menu.
#[derive(Clone, Debug, Eq, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct PinWorkareaHeaderSlot {
    pub(crate) slot: String,
    pub(crate) pinned: bool,
}

/// A ⋯ row: does what the control's button does.
#[derive(Clone, Debug, Eq, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunWorkareaHeaderSlot {
    pub(crate) slot: String,
}

/// The ⋯ menu's last row: opens Settings > Extensions where the header's buttons are turned on
/// and off (CDXC:Titlebar 2026-12-05 in render/workarea_header/header_pins.rs).
#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CustomizeWorkareaHeaderButtons;

/// The Customize row's icon and label.
pub(crate) const HEADER_MORE_CUSTOMIZE_ICON: &str = "titlebar/adjustments-horizontal.svg";
pub(crate) const HEADER_MORE_CUSTOMIZE_LABEL: &str = "Customize";

/// The Customize row, laid out as `header_more_row` lays out a control's row.
pub(crate) fn header_more_customize_row() -> impl IntoElement {
    let foreground = titlebar_popup_menu_foreground();
    h_flex()
        .min_w_0()
        .max_w_full()
        .flex_1()
        .min_h(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT))
        .items_center()
        .gap(px(8.0))
        .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
        .text_color(foreground)
        .child(header_icon(HEADER_MORE_CUSTOMIZE_ICON, foreground))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(ghostex_i18n::tr(HEADER_MORE_CUSTOMIZE_LABEL)),
        )
}

/// One ⋯ row, as the menu and its height read it.
#[derive(Clone, Debug)]
pub(crate) struct HeaderMoreRow {
    pub(crate) slot: HeaderSlot,
    pub(crate) status: Option<String>,
    pub(crate) live: bool,
    pub(crate) lines: Option<(u64, u64)>,
}

/// A row's pin and the button around it.
const PIN_ICON: f32 = 14.0;
const PIN_BUTTON: f32 = 24.0;

/// What a ⋯ row's parts take side by side, 8px apart (`header_more_row`); `text` measures a text
/// at a size.
pub(crate) fn header_more_row_width(
    row: &HeaderMoreRow,
    letter: Option<ghostex_gx_core::menu_letters::MenuLetter>,
    text: impl Fn(&str, f32) -> f32,
) -> f32 {
    let mut width =
        HEADER_ICON_BOX + 8.0 + text(row.slot.label(), TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE);
    // The space between the name and what follows it is a part too, however narrow.
    width += 8.0;
    if let Some(status) = &row.status {
        width += 8.0 + text(status, 11.5) + if row.live { 11.0 } else { 0.0 };
    }
    if let Some((added, removed)) = row.lines.filter(|(added, removed)| added + removed > 0) {
        // "+1.3k −184", 6px apart (`commit_lines`); medium weight runs wider.
        let count = |lines| text(&format!("+{}", compact_count(lines)), 12.0) * 1.04;
        width += 8.0 + count(added) + 6.0 + count(removed);
    }
    let key = menu_row_key(letter, None).map_or(0.0, |key| 8.0 + text(&key, MENU_KEY_TEXT));
    width + 8.0 + key.max(PIN_ICON)
}

/// The same for the menu's last row, Customize.
pub(crate) fn header_more_customize_width(text: impl Fn(&str, f32) -> f32) -> f32 {
    let label = ghostex_i18n::tr(HEADER_MORE_CUSTOMIZE_LABEL);
    HEADER_ICON_BOX + 8.0 + text(label, TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE)
}

/// One ⋯ row: the control's icon and name, what it is doing now, and its letter, whose place the
/// pin takes while the row is `selected` (under the pointer or the keyboard).
pub(crate) fn header_more_row(
    row: HeaderMoreRow,
    letter: Option<ghostex_gx_core::menu_letters::MenuLetter>,
    selected: bool,
) -> impl IntoElement {
    let slot = row.slot;
    let foreground = titlebar_popup_menu_foreground();
    let muted = titlebar_inactive_text_color();
    let pin = PinWorkareaHeaderSlot {
        slot: slot.key().to_string(),
        pinned: true,
    };
    h_flex()
        .min_w_0()
        .max_w_full()
        .flex_1()
        .min_h(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT))
        .items_center()
        .gap(px(8.0))
        .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
        .text_color(foreground)
        .child(header_icon(slot.icon(), foreground))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(slot.label()),
        )
        .child(div().min_w_0().flex_1())
        .when_some(row.status, |this, status| {
            this.child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .text_color(muted)
                    .when(row.live, |this| {
                        this.child(div().size(px(6.0)).rounded_full().bg(gpui::rgb(0x4ade80)))
                    })
                    .child(status),
            )
        })
        .children(
            row.lines
                .and_then(|(added, removed)| commit_lines(added, removed, 12.0, compact_count)),
        )
        .child(
            menu_key_under_pin(
                menu_row_key(letter, None).map(|key| menu_key_cell(key, foreground.into(), 1.0)),
                PIN_ICON,
                selected && slot.can_pin(),
                None,
            )
            .when(slot.can_pin(), |this| {
                this.child(
                    h_flex()
                        .id(gpui::SharedString::from(format!(
                            "ghostex-gpui-header-pin-{}",
                            slot.key()
                        )))
                        .absolute()
                        // The button is larger than its icon, which ends where the letter does.
                        .right(px((PIN_ICON - PIN_BUTTON) / 2.0))
                        .size(px(PIN_BUTTON))
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .when(!selected, |this| this.opacity(0.0))
                        .hover(|this| this.bg(titlebar_button_hover_color()))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            window.dispatch_action(Box::new(pin.clone()), cx);
                        })
                        .child(titlebar_svg_icon(
                            "titlebar/pin-outline.svg",
                            PIN_ICON,
                            muted,
                        ))
                        .tooltip(|window, cx| {
                            titlebar_tooltip(ghostex_i18n::tr("Pin to header"), window, cx)
                        }),
                )
            }),
        )
}
