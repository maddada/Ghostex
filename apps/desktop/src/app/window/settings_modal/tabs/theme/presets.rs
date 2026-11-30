//! The small theme tile (`theme_tile`) the Artwork strip and Your themes draw: a caption lane,
//! the preview framed and ringed when picked, a hover button and a one-word label.
//!
//! The themes row these tiles started in is the themes library's grid since 2026-11-29
//! (CDXC:Theming 2026-11-29 in library.rs).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{settings_icon, tooltip_text};
use super::super::super::palette::SettingsPalette;
use super::ThemeTab;
use super::controls::{ICON_DARK, ICON_LIGHT};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, point, px,
};
use gpui_component::{h_flex, v_flex};

/// A tile's width and its preview's height, the caption lane and the gap above the preview.
const CARD_WIDTH: f32 = 80.0;
const PREVIEW_HEIGHT: f32 = 48.0;
const CAPTION_HEIGHT: f32 = 13.0;
const CARD_TOP: f32 = 3.0;
/// How much of itself a tile keeps while an edge of its strip cuts it.
const CUT_CARD_OPACITY: f32 = 0.4;

/// What every tile of the row shows besides its preview: its id, full name (the tooltip and the
/// screen reader's label), one-word label with a moon or sun, the family caption when it names one,
/// whether it is the picked one, and whether an edge of the row cuts it (it dims).
pub(super) struct TileSpec {
    pub(super) id: SharedString,
    pub(super) name: SharedString,
    pub(super) label: SharedString,
    pub(super) dark: bool,
    pub(super) caption: Option<String>,
    pub(super) selected: bool,
    pub(super) cut: bool,
}

/// One tile of the themes row, presets and agent-made looks alike: the caption lane, the preview
/// framed and ringed when picked, `corner` over the preview's top-right corner while the tile is
/// hovered, and the label. Pressing it (or Enter or Space) runs `press`.
pub(super) fn theme_tile(
    p: &SettingsPalette,
    spec: TileSpec,
    preview: Vec<AnyElement>,
    corner: Option<AnyElement>,
    press: impl Fn(&mut ThemeTab, &mut gpui::Window, &mut Context<ThemeTab>) + 'static,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    let TileSpec {
        id: element_id,
        name,
        label,
        dark,
        caption,
        selected,
        cut,
    } = spec;
    let ring = p.foreground_alpha(0.85);
    let rim = p.foreground_alpha(0.1);
    let hover = p.foreground_alpha(0.45);
    let focus_ring = p.ring;
    let group = SharedString::from(format!("{element_id}-tile"));
    v_flex()
        .id(element_id.clone())
        .group(group.clone())
        .role(gpui::Role::Button)
        .accessibility_id(element_id)
        .aria_label(name.clone())
        .aria_selected(selected)
        .focusable()
        .tab_stop(true)
        .flex_shrink_0()
        .w(px(CARD_WIDTH))
        .rounded(px(8.0))
        .when(cut, |this| this.opacity(CUT_CARD_OPACITY))
        .focus_visible(move |this| {
            this.shadow(vec![
                gpui::BoxShadow {
                    color: hsla(focus_ring),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(1.0),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: hsla(rgba_of(focus_ring, 0.2)),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(4.0),
                    inset: false,
                },
            ])
        })
        .cursor_pointer()
        .tooltip(tooltip_text(name))
        .on_press(cx, press)
        .on_key_down(|event: &KeyDownEvent, _window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space")
                && !event.keystroke.modifiers.modified()
            {
                // GPUI clicks on key release; keep Space out of Settings' type-to-search.
                cx.stop_propagation();
            }
        })
        .child(
            // The caption lane: every card keeps it so the previews line up.
            div()
                .h(px(CAPTION_HEIGHT))
                .whitespace_nowrap()
                .text_size(px(10.0))
                .line_height(px(CAPTION_HEIGHT))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(hsla(css_fade(p.muted, 0.8)))
                .children(caption),
        )
        .child(
            div()
                .relative()
                .mt(px(CARD_TOP))
                .child(
                    h_flex()
                        .h(px(PREVIEW_HEIGHT))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(hsla(rim))
                        .hover(move |this| this.border_color(hsla(hover)))
                        .children(preview),
                )
                .when(selected, |this| {
                    this.child(
                        div()
                            .absolute()
                            .left(px(-3.5))
                            .top(px(-3.5))
                            .right(px(-3.5))
                            .bottom(px(-3.5))
                            .rounded(px(10.5))
                            .border(px(1.5))
                            .border_color(hsla(ring)),
                    )
                })
                .when_some(corner, |this, corner| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .opacity(0.0)
                            .group_hover(group, |this| this.opacity(1.0))
                            .child(corner),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .mt(px(6.0))
                .gap(px(3.0))
                .items_center()
                .child(
                    settings_icon(if dark { ICON_DARK } else { ICON_LIGHT }, 11.0, p.muted)
                        .flex_shrink_0(),
                )
                .child(
                    // A saved theme's name (user_themes.rs) can be longer than the card.
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(11.0))
                        .line_height(px(13.0))
                        .text_color(hsla(if selected { p.foreground } else { p.muted }))
                        .when(selected, |this| this.font_weight(gpui::FontWeight::MEDIUM))
                        .child(label),
                ),
        )
        .into_any_element()
}
