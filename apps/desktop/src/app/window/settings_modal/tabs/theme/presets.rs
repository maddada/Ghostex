//! The Themes page's themes row: Default, the art themes and the agent-made looks
//! (prompt_gallery.rs) as one sideways row of tiles (`theme_tile`, also drawn by the Artwork strip
//! and Your themes). A press applies a theme through `/api/theme`.
//!
//! CDXC:Theming 2026-11-28 DECISION: User: "Remove all the 'Presets' themes, no need for those they aren't best." The twenty named presets that followed the looks in this row are gone (packages/settings-catalog/src/data/themes.rs); the row keeps its tiles, scrolling and fades.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{settings_icon, tooltip_text};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::ThemeTab;
use super::controls::{CARD_INSET_X, CARD_INSET_Y};
use super::controls::{ICON_DARK, ICON_LIGHT};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, canvas, div, point,
    px,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;

impl ThemeTab {
    /// The themes row: every theme in one row that scrolls sideways.
    ///
    /// CDXC:Theming 2026-11-08 DECISION:
    /// User, of the preset panel: "Please make these a scrollable sideways (1 line) list and make each one 1 word max. it's ugly now please make it nicer area. also takes too much space". The presets sit in one row under the heading, about a card and its label tall. (2026-11-08, User: "presets works well but please put them in a card like the ones below have": the row sits in the same section card as Colours and Transparency and scrolls inside it, its cards passing under the card's edges, where the fades sit in the card's fill.) Labels are one word (the family's own word plus the moon or sun where a family is only Dark and Light). A thin hairline separates families, and a small quiet caption names a family above its first card only where no card says it (Catppuccin, Tokyo Night, Kanagawa): a caption over "Solarized" would say it twice. The row scrolls with a sideways swipe, Shift and the wheel, or a finger; a vertical swipe or wheel turn still scrolls the page. Like the chat box's pills (pills_strip.rs), an edge that hides more fades into the card and dims the cards it cuts, so nothing paints a dark band on glass. On open the row brings the picked card into view.
    /// The themes' sideways row, drawn inside the Themes group (CDXC:Settings 2026-11-18 in
    /// model.rs): Default, the art themes and the agent-made looks, as tiles of one kind.
    pub(super) fn presets_strip(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = &self.presets_row;
        let scroll = row.scroll.clone();
        let cut = row.cut.get();
        let (fade_left, fade_right) = row.fades.get();
        // The scroller's children, one per theme. `slots[i]` is tile i's child index, for
        // measuring and scrolling to it.
        let looks = self.look_tiles(p, values, cut, cx);
        let mut items: Vec<AnyElement> = Vec::with_capacity(looks.len());
        let mut slots: Vec<usize> = Vec::with_capacity(looks.len());
        let mut selected_slot = None;
        for (selected, tile) in looks {
            let slot = items.len();
            if selected && selected_slot.is_none() {
                selected_slot = Some(slot);
            }
            slots.push(slot);
            items.push(tile);
        }
        // The settings arrive after the first render, so this waits for a picked card.
        if !self.presets_row.revealed
            && let Some(slot) = selected_slot
        {
            self.presets_row.revealed = true;
            self.presets_row.reveal.set(Some(slot));
        }
        let page = cx.entity_id();
        let fades = self.presets_row.fades.clone();
        let reveal = self.presets_row.reveal.clone();
        let cut_cell = self.presets_row.cut.clone();
        let measure = scroll.clone();
        let wheel = scroll.clone();
        let wheel_lock = self.presets_row.wheel_lock.clone();
        let edge = hsla(p.raised);
        let body = div()
            .relative()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id("theme-presets-row")
                    .w_full()
                    .flex()
                    .items_start()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&scroll)
                    // The section card's inner padding, inside the scroll so the cards pass under
                    // the card's edges; it also leaves room for the picked and focus rings.
                    .px(px(CARD_INSET_X))
                    .pt(px(CARD_INSET_Y - 2.0))
                    .pb(px(CARD_INSET_Y))
                    .gap(px(CARD_GAP))
                    .children(items),
            )
            .when(fade_left && !p.glass, |area| {
                area.child(edge_fade(true, edge))
            })
            .when(fade_right && !p.glass, |area| {
                area.child(edge_fade(false, edge))
            })
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |_, hitbox, window, cx| {
                        // The picked card waits for its first layout, then centres in the row.
                        if let Some(slot) = reveal.get()
                            && let Some(card) = measure.bounds_for_item(slot)
                        {
                            reveal.set(None);
                            let view = measure.bounds();
                            let centre = card.left() - view.left() + card.size.width / 2.0;
                            let target = (view.size.width / 2.0 - centre)
                                .clamp(-measure.max_offset().x, px(0.0));
                            measure.set_offset(point(target, measure.offset().y));
                            cx.notify(page);
                        }
                        // The fades and dimmed cards follow what this layout measured.
                        let offset = -f32::from(measure.offset().x);
                        let max = f32::from(measure.max_offset().x);
                        let next_fades = (offset > 0.5, max - offset > 0.5);
                        let view = measure.bounds();
                        let next_cut = slots.iter().enumerate().fold(0u64, |cut, (index, slot)| {
                            let Some(card) = measure.bounds_for_item(*slot) else {
                                return cut;
                            };
                            let left = card.left() + measure.offset().x;
                            let right = left + card.size.width;
                            let hidden = (next_fades.0 && left < view.left() + px(EDGE_FADE / 2.0))
                                || (next_fades.1 && right > view.right() - px(EDGE_FADE / 2.0));
                            if hidden { cut | (1 << index) } else { cut }
                        });
                        let fades_changed = fades.replace(next_fades) != next_fades;
                        if cut_cell.replace(next_cut) != next_cut || fades_changed {
                            cx.notify(page);
                        }
                        // A sideways swipe moves only the row, a vertical one only the page.
                        strip_wheel(window, &hitbox, &wheel, &wheel_lock);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element();
        Some(body)
    }
}

/// The themes row's scroll and what its last paint measured.
#[derive(Default)]
pub(super) struct PresetsRow {
    scroll: ScrollHandle,
    /// The axis the row's current swipe is locked to.
    wheel_lock: StripWheelLock,
    /// An edge hides more cards: (left, right).
    fades: Rc<Cell<(bool, bool)>>,
    /// Which tiles (bit per tile, looks then presets) an edge cuts.
    cut: Rc<Cell<u64>>,
    /// The picked card was brought into view (once, the first time one is picked).
    revealed: bool,
    /// The child to centre once it is laid out.
    reveal: Rc<Cell<Option<usize>>>,
}

/// A preview's size, the gap between cards and around a family's hairline, and the caption lane.
const CARD_WIDTH: f32 = 80.0;
const PREVIEW_HEIGHT: f32 = 48.0;
const CARD_GAP: f32 = 8.0;
const FAMILY_GAP: f32 = 12.0;
const CAPTION_HEIGHT: f32 = 13.0;
const CARD_TOP: f32 = 3.0;
/// The width of an edge's fade.
const EDGE_FADE: f32 = 28.0;
/// How much of itself a card keeps while an edge cuts it.
const CUT_CARD_OPACITY: f32 = 0.4;

/// The ramp over an edge of the row that hides more: the page's colour at the edge, clear inward.
fn edge_fade(toward_left: bool, edge: gpui::Hsla) -> gpui::Div {
    let ramp = div().absolute().top_0().bottom_0().w(px(EDGE_FADE));
    let ramp = if toward_left {
        ramp.left_0()
    } else {
        ramp.right_0()
    };
    ramp.bg(gpui::linear_gradient(
        90.0,
        gpui::linear_color_stop(if toward_left { edge } else { edge.opacity(0.0) }, 0.0),
        gpui::linear_color_stop(if toward_left { edge.opacity(0.0) } else { edge }, 1.0),
    ))
}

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
