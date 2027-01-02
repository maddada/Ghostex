//! Where the toast stacks sit in the window.
//!
//! CDXC:AppModal 2026-12-30 DECISION:
//! User: "i want that when we have a toast that has to do with the sidebar then we show it above the stuff that's already in the bottom of the sidebar basically", and on the Live page (Q3861 A, Q3862 A, Q3863 all 4, Q3865 A) plus review feedback (Q3951: "they have bit too much hegiht", "for top one we should hide the description until i click on the toast to expand it", "for 2nd one i don't like undo there at the bottom let's move it to be just icon button below the green dot there") picked: sidebar toasts (including chat-row Undo for Park, Pin, Snooze, Close and Move, plus computer status/reconnects, Spaces/settings sync, clone/new-chat start errors, and account/agent-install/server notices) float as compact inset cards 8px above the bottom items of the sidebar without shifting the list (`native_sidebar/toasts.rs`), hide their description until clicked to expand, and render Undo as a compact icon button directly below the status dot (superseding the earlier bottom-row Undo pick Q3864 B); while the sidebar is hidden (and not revealed as a floating panel), they float 12px right of the bottom of the rail (`BesideSidebar`, matching shared Live page notices) with standard inline Undo and move back inside the sidebar when revealed. Supersedes the 2026-12-22 / 2026-12-24 placement that anchored sidebar chat-row Undo outside the sidebar at its row's height.
//!
//! CDXC:AppModal 2026-12-22 DECISION:
//! User: "i don't like the toasts appearing top side of the window now.. let's please make them appear somewhere better", and on the toast options page they picked "Next to the cause" (Q2221). Toasts draw inside the main window on every platform. Every non-sidebar toast (the Inbox's Undo, a long paste's Keep inline, finished and failed work, progress) sits just above the controls of the chat it came from or the focused chat (its Inbox bar or chat box), centred on them; with no chat on screen the stack sits at the bottom centre, 47px up. Supersedes the 2026-12-08 decision that drew toasts in a window of their own on macOS and Windows (the Linux in-window stack is now everyone's) and the 2026-12-21 Undo stack under the header (#1974).
//!
//! CDXC:AppModal 2026-12-22 WHY:
//! The stacks are placed while the window prepaints, after the sidebar and the chats laid out this frame, so a chat box that grows or a sidebar that scrolls moves its toast in the same frame. The chats and the sidebar are cached views whose measuring canvases only run when they draw again; a reused frame keeps its bounds, so their last measurement is still where they are. A chat drawn this frame marks itself (`drawn_marker`), so a chat hidden behind another view never anchors a toast.
//!
//! CDXC:AppModal 2026-12-24 DECISION:
//! User, of a toast above the Inbox: "I see it flicker between this position and this position at the bottom center of the app. We need it to stay above the inbox and not flicker between two positions." A mark belongs to the view that drew it and lasts until that view draws again: Ghostex Flow's strip is a cached view, so in a frame that reuses it no chat marks itself, and marks cleared by every frame of the window sent the toast to the bottom centre for that frame. A stack also stays above the chat it first sat above while that chat is drawn, when the focus goes elsewhere too; only a toast that came from another chat moves it.
//!
//! CDXC:AppModal 2026-12-28 WHY:
//! S696 (Q3224): when Windowless web views is off, any toast that overlaps a windowed web page
//! (Live page in Catch up/Inbox, Browser tab, Files preview) triggers `page_cover()` and swaps the
//! entire page for a frozen still picture for up to 10 seconds, hiding reloads and blocking clicks.
//! Because `ToastPlacement` prepaints at deferred priority 24 (after all views and Catch up at
//! priority 2 have recorded `window.occlude_native_region`), we dodge `window.native_occlusions()`
//! into clear space before calling `prepaint_at`, keeping the page live and clickable. When no
//! clear spot fits in the window (a full-bleed page), clicking or scrolling on the covered page
//! outside the toast immediately dismisses the overlapping toast so the page uncovers at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AvailableSpace, EntityId};

use super::*;
use crate::app::native_chat::state::NativeChatView;
use crate::app::window::settings_modal::{
    GpuiSettingsModalWindow, model::NoticeUndo, shell::SettingsNotices,
};

/// How far a collapsed-sidebar toast sits from the rail's outer edge. On macOS its × hangs over
/// the card's left corner by `GPUI_APP_TOAST_CLOSE_OUTSET`, which this has to hold.
const ANCHOR_GAP: f32 = 12.0;
/// How far a collapsed-sidebar toast sits above the bottom of the window beside the rail
/// (matching `native_sidebar/page_answers_notice.rs`).
const RAIL_BOTTOM_MARGIN: f32 = 12.0;
/// The least room a stack keeps from the window's edges.
const EDGE_MARGIN: f32 = 8.0;
/// How wide a notice beside the sidebar is, until a title needs more.
///
/// CDXC:AppModal 2026-12-30 DECISION:
/// User, of the toast beside the collapsed sidebar, which was as wide as every other (356px): "make this less width please by default by 25% width it's too wide". A longer title still widens it, up to `BesideSidebar::widest`.
const BESIDE_WIDTH: f32 = 267.0;
/// The narrowest a notice beside the sidebar gets: its dot, a few letters and a whole Undo.
const BESIDE_MIN_WIDTH: f32 = 160.0;
/// The narrowest a main toast gets when dodging into a side column beside a windowed web page.
const MAIN_MIN_WIDTH: f32 = 240.0;
/// Preferred breathing room when nudging a toast clear of a windowed web page.
const OCCLUSION_GAP: f32 = 4.0;
/// Minimum clearance from a windowed web page so floating-point rounding never leaves a 1px
/// intersection that triggers `page_cover::covered`.
const OCCLUSION_CLEARANCE: f32 = 1.0;

thread_local! {
    /// What each view drew when it last drew (`begin_toast_frame`).
    static DRAWN: RefCell<HashMap<EntityId, Vec<(EntityId, Shown)>>> = RefCell::new(HashMap::new());
}

/// Where a chat, or a view that draws chats itself, was drawn.
#[derive(Clone, Copy)]
struct Shown {
    /// How far from its own place.
    moved: gpui::Point<Pixels>,
    /// The part of the window it can be seen in.
    clip: Bounds<Pixels>,
}

/// Sidebar toasts floated beside the bottom of the rail while the sidebar is hidden
/// (CDXC:AppModal 2026-12-30 DECISION, Q3865 A).
pub(crate) struct BesideSidebar {
    pub(crate) view: gpui::Entity<GpuiAppToastWindow>,
    /// The rail's outer edge, from the window content's left.
    pub(crate) edge: f32,
    /// How wide the cards may get for a long title.
    pub(crate) widest: f32,
}

/// A notice card's width beside the rail's `edge`: `wanted`, or what the window leaves.
fn beside_width(area: Bounds<Pixels>, edge: Pixels, wanted: Pixels) -> Pixels {
    let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
    let room = area.right() - edge - px(ANCHOR_GAP) - px(EDGE_MARGIN) - outset;
    wanted.min(room).max(px(BESIDE_MIN_WIDTH))
}

/// Where a stack of `size` goes beside the bottom of the rail at `edge`. `card_shift` is how far
/// its cards start in from the stack's left.
fn beside_origin(
    area: Bounds<Pixels>,
    edge: Pixels,
    size: gpui::Size<Pixels>,
    card_shift: Pixels,
) -> gpui::Point<Pixels> {
    let margin = px(EDGE_MARGIN);
    let y = (area.bottom() - px(RAIL_BOTTOM_MARGIN) - size.height).max(area.top() + margin);
    gpui::point(edge + px(ANCHOR_GAP) - card_shift, y)
}

/// `view`, the window's root or a view that draws chats itself, starts drawing: it has drawn no
/// chat yet.
pub(crate) fn begin_toast_frame(view: EntityId) {
    DRAWN.with_borrow_mut(|drawn| drawn.entry(view).or_default().clear());
}

/// An invisible mark beside `what`, a hosted chat or a view that draws chats itself, that says the
/// view around it drew it, `moved` from its own place.
pub(crate) fn drawn_marker(what: EntityId, moved: gpui::Point<Pixels>) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            let by = window.current_view();
            let clip = window.content_mask().bounds;
            DRAWN.with_borrow_mut(|drawn| {
                let drawn = drawn.entry(by).or_default();
                drawn.retain(|(known, _)| *known != what);
                drawn.push((what, Shown { moved, clip }));
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// Where `chat` is shown in the frame of the window whose root is `root`, or `None` when it isn't in
/// it.
fn chat_drawn(root: EntityId, chat: EntityId) -> Option<Shown> {
    DRAWN.with_borrow(|drawn| {
        let shown_by = |view: EntityId| {
            let shown = drawn.get(&view)?.iter().find(|(what, _)| *what == chat);
            shown.map(|(_, shown)| *shown)
        };
        shown_by(root).or_else(|| {
            drawn
                .get(&root)?
                .iter()
                .find_map(|(view, _)| shown_by(*view))
        })
    })
}

/// How wide a toast above a chat whose controls are `controls` wide is, at most.
fn width_above(controls: Pixels) -> Pixels {
    (controls - px(32.0)).min(px(GPUI_APP_TOAST_WIDTH))
}

/// Whether a toast above `controls` stays in `clip`, the part of the chat that is in view.
///
/// CDXC:AppModal 2026-12-30 WHY:
/// Ghostex Flow leaves a slice of the panes beside the ones in view. A chat that opened a view and
/// went out of view that way still had its toast, which then lay over the sidebar.
fn room_above(controls: Bounds<Pixels>, clip: Bounds<Pixels>) -> bool {
    let half = width_above(controls.size.width) / 2.0;
    let middle = controls.center().x;
    middle - half >= clip.left() && middle + half <= clip.right()
}

/// The toast stacks of one window and what they sit next to.
pub(crate) struct ToastPlacement {
    /// The stack above a chat's controls.
    pub(crate) main: Option<gpui::Entity<GpuiAppToastWindow>>,
    /// The stack beside the sidebar.
    pub(crate) beside: Option<BesideSidebar>,
    /// The chats whose controls the main stack may sit above, best first after the ones its toasts
    /// came from and the one it already sits above. Only a chat in this frame counts
    /// (`drawn_marker`), with room for a toast in the part of it that is in view (`room_above`).
    pub(crate) chats: Vec<gpui::Entity<NativeChatView>>,
}

struct PaintedToastStack {
    element: AnyElement,
    mask: Option<Bounds<Pixels>>,
    bounds: Bounds<Pixels>,
}

/// A toast stack that could not fit clear of a windowed web page: clicking or scrolling on the
/// covered page outside the toast dismisses these toasts so the page uncovers immediately.
struct ToastCoveringPage {
    app: gpui::WeakEntity<GhostexGpuiApp>,
    toast_ids: Vec<String>,
    overlapped_regions: Vec<Bounds<Pixels>>,
}

struct PrepaintedToasts {
    stacks: Vec<PaintedToastStack>,
    covering: Vec<ToastCoveringPage>,
}

fn inset_viewport(area: Bounds<Pixels>, margin: Pixels) -> Bounds<Pixels> {
    let left = area.left() + margin;
    let top = area.top() + margin;
    let right = (area.right() - margin).max(left);
    let bottom = (area.bottom() - margin).max(top);
    Bounds::from_corners(gpui::point(left, top), gpui::point(right, bottom))
}

fn strictly_intersects(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let overlap = a.intersect(&b);
    overlap.size.width > Pixels::ZERO && overlap.size.height > Pixels::ZERO
}

fn overlaps_any(bounds: Bounds<Pixels>, regions: &[Bounds<Pixels>]) -> bool {
    regions
        .iter()
        .any(|region| strictly_intersects(bounds, *region))
}

fn fits_inside(bounds: Bounds<Pixels>, viewport: Bounds<Pixels>) -> bool {
    bounds.left() >= viewport.left()
        && bounds.top() >= viewport.top()
        && bounds.right() <= viewport.right()
        && bounds.bottom() <= viewport.bottom()
}

fn dist_sq(a: gpui::Point<Pixels>, b: gpui::Point<Pixels>) -> f32 {
    let dx = (a.x - b.x).as_f32();
    let dy = (a.y - b.y).as_f32();
    dx * dx + dy * dy
}

fn clamp_origin(
    origin: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    viewport: Bounds<Pixels>,
) -> gpui::Point<Pixels> {
    let max_x = (viewport.right() - size.width).max(viewport.left());
    let max_y = (viewport.bottom() - size.height).max(viewport.top());
    gpui::point(
        origin.x.clamp(viewport.left(), max_x),
        origin.y.clamp(viewport.top(), max_y),
    )
}

/// Every occluded region plus, when several are on screen (e.g. a page and docked DevTools), their
/// combined perimeter so edge shifts clear the whole group in one step.
fn edge_regions(occlusions: &[Bounds<Pixels>]) -> Vec<Bounds<Pixels>> {
    let mut regions = occlusions.to_vec();
    if let Some((first, rest)) = occlusions.split_first()
        && !rest.is_empty()
    {
        let union = rest.iter().fold(*first, |acc, r| acc.union(r));
        regions.push(union);
    }
    regions
}

/// Moves `preferred` (size `size`) clear of `occlusions` without jumping to the top of the window
/// (below, left, or right first), returning `None` when none of those fit at this size.
fn dodge_main_non_top(
    preferred: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    viewport: Bounds<Pixels>,
    occlusions: &[Bounds<Pixels>],
) -> Option<gpui::Point<Pixels>> {
    let clamped = clamp_origin(preferred, size, viewport);
    let edges = edge_regions(occlusions);
    for gap in [px(OCCLUSION_GAP), px(OCCLUSION_CLEARANCE)] {
        let mut best: Option<(f32, gpui::Point<Pixels>)> = None;
        for region in &edges {
            let candidates = [
                gpui::point(clamped.x, region.bottom() + gap),
                gpui::point(region.left() - gap - size.width, clamped.y),
                gpui::point(region.right() + gap, clamped.y),
            ];
            for candidate in candidates {
                let bounds = Bounds::new(candidate, size);
                if fits_inside(bounds, viewport) && !overlaps_any(bounds, occlusions) {
                    let score = dist_sq(candidate, preferred);
                    if best.is_none_or(|(best_score, _)| score < best_score) {
                        best = Some((score, candidate));
                    }
                }
            }
        }
        if let Some((_, origin)) = best {
            return Some(origin);
        }
    }
    None
}

/// Moves `preferred` above `occlusions` when bottom, left, and right are all blocked (e.g. a
/// collapsed sidebar beside a full-width Browser tab).
fn dodge_main_above(
    preferred: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    viewport: Bounds<Pixels>,
    occlusions: &[Bounds<Pixels>],
) -> Option<gpui::Point<Pixels>> {
    let clamped = clamp_origin(preferred, size, viewport);
    let edges = edge_regions(occlusions);
    for gap in [px(OCCLUSION_GAP), px(OCCLUSION_CLEARANCE)] {
        let mut best: Option<(f32, gpui::Point<Pixels>)> = None;
        for region in &edges {
            let candidate = gpui::point(clamped.x, region.top() - gap - size.height);
            let bounds = Bounds::new(candidate, size);
            if fits_inside(bounds, viewport) && !overlaps_any(bounds, occlusions) {
                let score = dist_sq(candidate, preferred);
                if best.is_none_or(|(best_score, _)| score < best_score) {
                    best = Some((score, candidate));
                }
            }
        }
        if let Some((_, origin)) = best {
            return Some(origin);
        }
    }
    None
}

/// Side strip beside `occlusions` that can hold a narrowed toast stack (`width >= min_stack_width`)
/// on the left or right of the window. Returns `(is_left, clear_width, anchor_edge, gap)`.
fn narrow_side_strip(
    preferred: gpui::Point<Pixels>,
    preferred_height: Pixels,
    min_stack_width: Pixels,
    viewport: Bounds<Pixels>,
    occlusions: &[Bounds<Pixels>],
) -> Option<(bool, Pixels, Pixels, Pixels)> {
    let band = Bounds::from_corners(
        gpui::point(
            viewport.left(),
            (preferred.y).clamp(viewport.top(), viewport.bottom()),
        ),
        gpui::point(
            viewport.right(),
            (preferred.y + preferred_height).clamp(viewport.top(), viewport.bottom()),
        ),
    );
    let mut min_left: Option<Pixels> = None;
    let mut max_right: Option<Pixels> = None;
    for region in occlusions {
        if strictly_intersects(*region, band) {
            min_left = Some(min_left.map_or(region.left(), |cur| cur.min(region.left())));
            max_right = Some(max_right.map_or(region.right(), |cur| cur.max(region.right())));
        }
    }
    for gap in [px(OCCLUSION_GAP), px(OCCLUSION_CLEARANCE)] {
        let left_opt = min_left
            .map(|left| (left - gap - viewport.left(), left))
            .filter(|(room, _)| *room >= min_stack_width);
        let right_opt = max_right
            .map(|right| (viewport.right() - (right + gap), right))
            .filter(|(room, _)| *room >= min_stack_width);
        match (left_opt, right_opt) {
            (Some((l_room, l_edge)), Some((r_room, r_edge))) => {
                // Prefer the closer side, breaking ties by wider room.
                let l_dist = (preferred.x - (l_edge - gap - l_room)).abs();
                let r_dist = ((r_edge + gap) - preferred.x).abs();
                if l_dist <= r_dist {
                    return Some((true, l_room, l_edge, gap));
                }
                return Some((false, r_room, r_edge, gap));
            }
            (Some((room, edge)), None) => return Some((true, room, edge, gap)),
            (None, Some((room, edge))) => return Some((false, room, edge, gap)),
            (None, None) => {}
        }
    }
    None
}

/// Shifts a `beside` toast vertically clear of `occlusions` and `avoid_main` while keeping its
/// horizontal anchor outside the sidebar (`x = preferred.x`).
fn dodge_beside_vertical(
    preferred: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    viewport: Bounds<Pixels>,
    occlusions: &[Bounds<Pixels>],
    avoid_main: Option<Bounds<Pixels>>,
) -> Option<gpui::Point<Pixels>> {
    let edges = edge_regions(occlusions);
    for gap in [px(OCCLUSION_GAP), px(OCCLUSION_CLEARANCE)] {
        let mut best: Option<(f32, gpui::Point<Pixels>)> = None;
        for region in &edges {
            let candidates = [
                gpui::point(preferred.x, region.bottom() + gap),
                gpui::point(preferred.x, region.top() - gap - size.height),
            ];
            for candidate in candidates {
                let bounds = Bounds::new(candidate, size);
                let hits_main = avoid_main.is_some_and(|main| strictly_intersects(bounds, main));
                if fits_inside(bounds, viewport) && !overlaps_any(bounds, occlusions) && !hits_main
                {
                    let score = dist_sq(candidate, preferred);
                    if best.is_none_or(|(best_score, _)| score < best_score) {
                        best = Some((score, candidate));
                    }
                }
            }
        }
        if let Some((_, origin)) = best {
            return Some(origin);
        }
    }
    None
}

fn dismiss_toasts_at_page_point(
    position: gpui::Point<Pixels>,
    covering: &[ToastCoveringPage],
    stack_bounds: &[Bounds<Pixels>],
    cx: &mut App,
) {
    if stack_bounds.iter().any(|bounds| bounds.contains(&position)) {
        return;
    }
    for entry in covering {
        if entry
            .overlapped_regions
            .iter()
            .any(|region| region.contains(&position))
        {
            let app = entry.app.clone();
            let toast_ids = entry.toast_ids.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    for id in &toast_ids {
                        app.remove_gpui_app_toast(id, cx);
                    }
                });
            });
        }
    }
}

impl ToastPlacement {
    pub(crate) fn into_overlay(self) -> Option<AnyElement> {
        if self.main.is_none() && self.beside.is_none() {
            return None;
        }
        Some(
            gpui::deferred(
                canvas(
                    move |area, window, cx| self.prepaint(area, window, cx),
                    |_, prepainted, window, cx| {
                        let mut all_stack_bounds = Vec::with_capacity(prepainted.stacks.len());
                        for stack in prepainted.stacks {
                            all_stack_bounds.push(stack.bounds);
                            // Without a mask of its own a stack keeps the window's.
                            let mask = stack.mask.map(|bounds| gpui::ContentMask { bounds });
                            let mut element = stack.element;
                            window.with_content_mask(mask, |window| element.paint(window, cx));
                        }
                        if !prepainted.covering.is_empty() {
                            let covering = Rc::new(prepainted.covering);
                            let stack_bounds = Rc::new(all_stack_bounds);
                            let covering_click = covering.clone();
                            let bounds_click = stack_bounds.clone();
                            window.on_mouse_event(
                                move |event: &gpui::MouseDownEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        dismiss_toasts_at_page_point(
                                            event.position,
                                            &covering_click,
                                            &bounds_click,
                                            cx,
                                        );
                                    }
                                },
                            );
                            window.on_mouse_event(
                                move |event: &gpui::ScrollEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        dismiss_toasts_at_page_point(
                                            event.position,
                                            &covering,
                                            &stack_bounds,
                                            cx,
                                        );
                                    }
                                },
                            );
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            // A header menu or a chat box menu opens over the toasts and must stay clickable
            // (in_window_popup.rs, 25).
            .with_priority(24)
            .into_any_element(),
        )
    }

    /// The stacks to paint, each with the part of the window it may paint in when not all of it,
    /// plus any stack that still overlaps a windowed web page (dismissed on click/scroll there).
    fn prepaint(self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> PrepaintedToasts {
        let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
        // The × hangs over the card's left corner on macOS, so a stack's cards start one outset in.
        let card_shift = if super::super::round_close_button::close_buttons_on_left() {
            outset
        } else {
            px(0.0)
        };
        let margin = px(EDGE_MARGIN);
        let viewport = inset_viewport(area, margin);
        let occlusions = window.native_occlusions().to_vec();
        let controls = self.main.as_ref().and_then(|main| {
            let stack = main.read(cx);
            let above = stack.above.get();
            let stays = self
                .chats
                .iter()
                .find(|chat| Some(chat.entity_id()) == above);
            let came_from: Vec<_> = stack.source_chats().collect();
            let mut chats = came_from.iter().chain(stays).chain(&self.chats);
            let root = window.current_view();
            let (chat, controls) = chats.find_map(|chat| {
                let shown = chat_drawn(root, chat.entity_id())?;
                let controls = chat.read(cx).toast_anchor_bounds()? + shown.moved;
                room_above(controls, shown.clip).then_some((chat.entity_id(), controls))
            })?;
            stack.above.set(Some(chat));
            Some(controls)
        });
        // The cards' centre line, the stack's bottom edge and the cards' width.
        let (centre_x, bottom, card_width) = match controls {
            Some(controls) => (
                controls.center().x,
                controls.top() - px(2.0),
                width_above(controls.size.width),
            ),
            None => (
                area.center().x,
                area.bottom() - px(GPUI_APP_TOAST_BOTTOM_MARGIN),
                area.size.width - margin * 2.0,
            ),
        };
        // As wide as the chat box allows, up to the usual width, never narrower than 240px.
        let card_width = card_width
            .min(px(GPUI_APP_TOAST_WIDTH))
            .max(px(MAIN_MIN_WIDTH))
            .min(area.size.width - margin * 2.0 - outset);
        let centred_x = |stack_width: Pixels| {
            (centre_x - (stack_width - outset) / 2.0 - card_shift)
                .max(area.left() + margin)
                .min(area.right() - margin - stack_width)
        };
        let mut stacks = Vec::new();
        let mut covering = Vec::new();
        let mut main_bounds = None;
        if let Some(main) = self.main {
            let (mut stack, mut size) = Self::laid_out(main.clone(), card_width, window, cx);
            let closed = Self::closed_height(&main, size, card_width, window, cx);
            let y = grown_down(bottom - closed, size.height, viewport);
            let preferred = gpui::point(centred_x(size.width), y);
            let mut origin = preferred;
            if !occlusions.is_empty() && overlaps_any(Bounds { origin, size }, &occlusions) {
                if let Some(dodged) = dodge_main_non_top(preferred, size, viewport, &occlusions) {
                    origin = dodged;
                } else {
                    let mut placed = false;
                    let min_stack_width = px(MAIN_MIN_WIDTH) + outset;
                    if let Some((is_left, room, edge_x, gap)) = narrow_side_strip(
                        preferred,
                        size.height,
                        min_stack_width,
                        viewport,
                        &occlusions,
                    ) {
                        let narrow_card = (room - outset).min(card_width).max(px(MAIN_MIN_WIDTH));
                        let (narrow_stack, narrow_size) =
                            Self::laid_out(main.clone(), narrow_card, window, cx);
                        let narrow_x = if is_left {
                            edge_x - gap - narrow_size.width
                        } else {
                            edge_x + gap
                        };
                        let narrow_y = clamp_origin(
                            gpui::point(narrow_x, bottom - narrow_size.height),
                            narrow_size,
                            viewport,
                        )
                        .y;
                        let candidate = gpui::point(narrow_x, narrow_y);
                        let bounds = Bounds::new(candidate, narrow_size);
                        if fits_inside(bounds, viewport) && !overlaps_any(bounds, &occlusions) {
                            stack = narrow_stack;
                            size = narrow_size;
                            origin = candidate;
                            placed = true;
                        }
                    }
                    if !placed
                        && let Some(dodged) =
                            dodge_main_above(preferred, size, viewport, &occlusions)
                    {
                        origin = dodged;
                    }
                }
            }
            stack.prepaint_at(origin, window, cx);
            let bounds = Bounds { origin, size };
            Self::note_covering(&main, bounds, &occlusions, &mut covering, cx);
            main_bounds = Some(bounds);
            stacks.push(PaintedToastStack {
                element: stack,
                mask: None,
                bounds,
            });
        }
        if let Some(beside) = self.beside {
            let edge = area.left() + px(beside.edge);
            let wanted = title_width(&beside.view, window, cx)
                .clamp(px(BESIDE_WIDTH), px(beside.widest.max(BESIDE_WIDTH)));
            let width = beside_width(area, edge, wanted);
            let view = beside.view;
            // Beside the collapsed rail the card has room for the word Undo.
            view.read(cx).set_compact_sidebar(false);
            let (mut stack, mut size) = Self::laid_out(view.clone(), width, window, cx);
            let closed = Self::closed_height(&view, size, width, window, cx);
            let mut origin = beside_origin(area, edge, gpui::size(size.width, closed), card_shift);
            origin.y = grown_down(origin.y, size.height, viewport);
            // Never over the chat's own toasts.
            if let Some(main) = main_bounds
                && main.intersects(&Bounds { origin, size })
            {
                origin.y = (main.top() - size.height).max(area.top() + margin);
            }
            // The card's shadow ends where the sidebar does, unless a full-height web page forced
            // the notice into the sidebar itself.
            let outside = Bounds::from_corners(gpui::point(edge, area.top()), area.bottom_right());
            let mut mask = Some(outside);
            if !occlusions.is_empty() && overlaps_any(Bounds { origin, size }, &occlusions) {
                if let Some(dodged) =
                    dodge_beside_vertical(origin, size, viewport, &occlusions, main_bounds)
                {
                    origin = dodged;
                } else {
                    let min_stack_width = px(BESIDE_MIN_WIDTH) + outset;
                    if let Some((is_left, room, edge_x, gap)) = narrow_side_strip(
                        origin,
                        size.height,
                        min_stack_width,
                        viewport,
                        &occlusions,
                    ) {
                        let narrow_card = (room - outset).min(width).max(px(BESIDE_MIN_WIDTH));
                        let (narrow_stack, narrow_size) =
                            Self::laid_out(view.clone(), narrow_card, window, cx);
                        let narrow_x = if is_left {
                            edge_x - gap - narrow_size.width
                        } else {
                            edge_x + gap
                        };
                        let mut narrow_y =
                            clamp_origin(gpui::point(narrow_x, origin.y), narrow_size, viewport).y;
                        let mut candidate = gpui::point(narrow_x, narrow_y);
                        if let Some(main) = main_bounds
                            && strictly_intersects(Bounds::new(candidate, narrow_size), main)
                        {
                            narrow_y = (main.top() - narrow_size.height).max(viewport.top());
                            candidate = gpui::point(narrow_x, narrow_y);
                        }
                        let bounds = Bounds::new(candidate, narrow_size);
                        let hits_main =
                            main_bounds.is_some_and(|main| strictly_intersects(bounds, main));
                        if fits_inside(bounds, viewport)
                            && !overlaps_any(bounds, &occlusions)
                            && !hits_main
                        {
                            stack = narrow_stack;
                            size = narrow_size;
                            origin = candidate;
                            if is_left {
                                mask = None;
                            }
                        }
                    }
                }
            }
            stack.prepaint_at(origin, window, cx);
            let bounds = Bounds { origin, size };
            Self::note_covering(&view, bounds, &occlusions, &mut covering, cx);
            stacks.push(PaintedToastStack {
                element: stack,
                mask,
                bounds,
            });
        }
        PrepaintedToasts { stacks, covering }
    }

    /// Records a stack that still overlaps at least one windowed web page so clicking or scrolling
    /// on the covered page dismisses it immediately instead of leaving the page frozen.
    fn note_covering(
        view: &gpui::Entity<GpuiAppToastWindow>,
        bounds: Bounds<Pixels>,
        occlusions: &[Bounds<Pixels>],
        covering: &mut Vec<ToastCoveringPage>,
        cx: &App,
    ) {
        let overlapped_regions: Vec<Bounds<Pixels>> = occlusions
            .iter()
            .copied()
            .filter(|region| strictly_intersects(bounds, *region))
            .collect();
        if overlapped_regions.is_empty() {
            return;
        }
        let state = view.read(cx);
        let toast_ids: Vec<String> = state.toasts.iter().map(|toast| toast.id.clone()).collect();
        if toast_ids.is_empty() {
            return;
        }
        covering.push(ToastCoveringPage {
            app: state.app.clone(),
            toast_ids,
            overlapped_regions,
        });
    }

    /// How tall the stack, `size` now, is with every toast closed: an opened one grows downwards
    /// from there, so its first line and its buttons stay under the pointer.
    fn closed_height(
        view: &gpui::Entity<GpuiAppToastWindow>,
        size: gpui::Size<Pixels>,
        card_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        if view.read(cx).open.is_empty() {
            return size.height;
        }
        view.read(cx).measured_closed.set(true);
        let (_, closed) = Self::laid_out(view.clone(), card_width, window, cx);
        view.read(cx).measured_closed.set(false);
        closed.height
    }

    /// `view`'s stack with cards `card_width` wide, laid out at its natural height.
    fn laid_out(
        view: gpui::Entity<GpuiAppToastWindow>,
        card_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, gpui::Size<Pixels>) {
        let width = card_width + px(GPUI_APP_TOAST_CLOSE_OUTSET);
        let mut stack = div().w(width).child(view).into_any_element();
        let size = stack.layout_as_root(
            gpui::Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::MinContent,
            },
            window,
            cx,
        );
        (stack, size)
    }
}

/// Where a stack whose top belongs at `top` starts, moved up as far as it would leave the window.
fn grown_down(top: Pixels, height: Pixels, viewport: Bounds<Pixels>) -> Pixels {
    top.min(viewport.bottom() - height).max(viewport.top())
}

/// How wide the cards of `view` have to be to show their titles whole beside an Undo button.
fn title_width(view: &gpui::Entity<GpuiAppToastWindow>, window: &Window, cx: &App) -> Pixels {
    let text = |text: &str, size: f32| {
        let run = gpui::TextRun {
            len: text.len(),
            // The one the cards inherit from the window.
            font: gpui::Font {
                weight: FontWeight::SEMIBOLD,
                ..window.text_style().font()
            },
            ..Default::default()
        };
        let line = text.replace('\n', " ").into();
        let line = window
            .text_system()
            .shape_line(line, px(size), &[run], None);
        line.width.ceil()
    };
    let titles = view.read(cx).toasts.iter().map(|toast| {
        let title = crate::app::screenshot_mode::masked_string(toast.title.to_string());
        text(&title, 13.0)
    });
    // The card's padding and border, the dot with its gap, the button with its.
    let around = GPUI_APP_TOAST_HORIZONTAL_PADDING * 2.0 + 2.0;
    let around = around + GPUI_APP_TOAST_DOT_SIZE + 10.0 + 10.0 + 19.0;
    titles.fold(px(0.0), Pixels::max) + px(around) + text(ghostex_i18n::tr("Undo"), 12.0) + px(1.0)
}

/// CDXC:AppModal 2026-12-29 WHY:
/// The Settings window covers the lower middle of the main window, where the toasts are, so what a
/// click in Settings answered was never seen. While Settings is open it draws the main stack itself,
/// at its own bottom centre; the main window has it again when Settings closes, for the rest of its
/// time. Undo beside a sidebar row stays there: it belongs to a row of the main window.
impl GhostexGpuiApp {
    fn settings_over_toasts(&self) -> Option<gpui::Entity<GpuiSettingsModalWindow>> {
        let view = self.settings_window.as_ref()?.view.clone();
        view.downcast().ok()
    }

    /// The main `stack`, unless the open Settings window draws it.
    pub(crate) fn toasts_for_main_window(
        &self,
        stack: &Option<gpui::Entity<GpuiAppToastWindow>>,
    ) -> Option<gpui::Entity<GpuiAppToastWindow>> {
        stack
            .clone()
            .filter(|_| self.settings_over_toasts().is_none())
    }

    /// The main `stack` changed, or a window over the app opened or closed.
    pub(crate) fn hand_toasts_to_settings(
        &self,
        stack: Option<gpui::Entity<GpuiAppToastWindow>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if stack.is_some() {
            cx.notify();
        }
        let settings = self.settings_over_toasts();
        if let Some(stack) = stack.clone() {
            let over_settings = settings.is_some();
            cx.defer(move |cx| {
                stack.update(cx, |stack, cx| stack.drawn_by_settings(over_settings, cx))
            });
        }
        let Some(settings) = settings else {
            return;
        };
        let notices = stack.map(|stack| -> SettingsNotices {
            Rc::new(move || {
                let stack = ToastPlacement {
                    main: Some(stack.clone()),
                    beside: None,
                    chats: Vec::new(),
                };
                // The cards inherit the font; Settings has its own on macOS and Windows.
                let place = div().absolute().top_0().left_0().size_full();
                let place = place.font_family(super::super::native_modal_kit::MODAL_UI_FONT);
                Some(place.children(stack.into_overlay()).into_any_element())
            })
        });
        // A toast can be raised from inside an update of Settings itself.
        cx.defer(move |cx| settings.update(cx, |settings, cx| settings.show_notices(notices, cx)));
    }

    /// A toast a Settings page asked for, with Undo when `undo` is given.
    pub(crate) fn show_settings_toast(
        &mut self,
        level: &str,
        title: String,
        description: String,
        undo: Option<NoticeUndo>,
        cx: &mut gpui::Context<Self>,
    ) {
        if undo.is_none() {
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: GPUI_SETTINGS_RESULT_TOAST_ID.to_string(),
                    level: GpuiAppToastLevel::from_raw(Some(level)),
                    title,
                    description: (!description.is_empty()).then_some(description),
                    copy_text: None,
                    action: None,
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        self.show_settings_undo("settings-undo", level, title, description, undo, cx);
    }

    /// The same under an `id` of its own: it stands beside the others instead of taking the last
    /// one's place, so that one can still be undone.
    pub(crate) fn show_settings_undo(
        &mut self,
        id: &str,
        level: &str,
        title: String,
        description: String,
        undo: Option<NoticeUndo>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: id.to_string(),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title,
                description: (!description.is_empty()).then_some(description),
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    command: serde_json::json!({ "settingsUndo": true }),
                    label: None,
                    clock: Default::default(),
                    run: undo,
                }))),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }
}

impl GpuiAppToastWindow {
    pub(crate) fn sync_view(
        view: &mut Option<gpui::Entity<Self>>,
        toasts: Vec<GpuiAppToast>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) {
        if toasts.is_empty() {
            if let Some(view) = view.take() {
                view.read(cx).let_undo_clocks_run();
            }
        } else if let Some(view) = view {
            view.update(cx, |view, cx| view.set_toasts(toasts, cx));
        } else {
            let app = cx.weak_entity();
            *view = Some(cx.new(|_| Self {
                app,
                toasts,
                hovered_toast_id: None,
                hovered_switch_button: None,
                above: Default::default(),
                over_settings: false,
                drawn_in: None,
                open: Vec::new(),
                cut: Default::default(),
                measured_closed: Default::default(),
                escape: None,
                keyboard: Default::default(),
                compact_sidebar: Default::default(),
            }));
        }
        cx.notify();
    }

    /// Says which window draws the stack from now on. The one it leaves never tells that the pointer
    /// left its card, which would stay for good in the other one.
    pub(super) fn drawn_by_settings(&mut self, over_settings: bool, cx: &mut gpui::Context<Self>) {
        if std::mem::replace(&mut self.over_settings, over_settings) == over_settings {
            return;
        }
        if let Some(hovered) = self.hovered_toast_id.clone() {
            self.set_hovered_toast(&hovered, false, cx);
        }
    }

    /// The chats a toast in this stack came from (an Inbox Undo), newest first.
    pub(crate) fn source_chats(&self) -> impl Iterator<Item = gpui::Entity<NativeChatView>> + '_ {
        self.toasts
            .iter()
            .rev()
            .filter_map(|toast| match &toast.action {
                Some(GpuiAppToastAction::ChatUndo(undo)) => undo.chat.upgrade(),
                _ => None,
            })
    }
}

#[cfg(test)]
mod beside_tests {
    use super::*;

    fn area(width: f32) -> Bounds<Pixels> {
        Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(width), px(900.0)),
        }
    }

    /// The card's left and right edges beside a rail that ends at `edge`, with the × on the
    /// left (macOS) or the right.
    fn card(width: f32, edge: f32, close_on_left: bool) -> (f32, f32) {
        let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
        let shift = if close_on_left { outset } else { px(0.0) };
        let card = beside_width(area(width), px(edge), px(BESIDE_WIDTH));
        let size = gpui::size(card + outset, px(60.0));
        let origin = beside_origin(area(width), px(edge), size, shift);
        // The × itself stays off the rail too.
        assert!(origin.x >= px(edge));
        let left = origin.x + shift;
        (left.as_f32(), (left + card).as_f32())
    }

    #[test]
    fn the_notice_starts_the_same_gap_outside_the_sidebar_at_any_width() {
        // The rail alone, a narrow and a wide sidebar.
        for edge in [48.0, 220.0, 389.5, 560.0] {
            for close_on_left in [true, false] {
                let (left, right) = card(1650.0, edge, close_on_left);
                assert_eq!(left, edge + ANCHOR_GAP);
                assert_eq!(right - left, BESIDE_WIDTH);
            }
        }
    }

    #[test]
    fn a_narrow_window_narrows_the_notice_instead_of_moving_it_over_the_sidebar() {
        for close_on_left in [true, false] {
            let (left, right) = card(640.0, 389.5, close_on_left);
            assert_eq!(left, 389.5 + ANCHOR_GAP);
            assert!(right <= 640.0 - EDGE_MARGIN);
            assert!(right - left >= BESIDE_MIN_WIDTH);
        }
    }

    #[test]
    fn the_collapsed_sidebar_notice_sits_at_the_bottom_beside_the_rail() {
        let size = gpui::size(px(366.0), px(60.0));
        let origin = beside_origin(area(1650.0), px(52.0), size, px(0.0));
        assert_eq!(origin.x.as_f32(), 52.0 + ANCHOR_GAP);
        assert_eq!(origin.y.as_f32(), 900.0 - RAIL_BOTTOM_MARGIN - 60.0);
        // Very short window still stays below the top edge margin.
        let tiny = Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(800.0), px(50.0)),
        };
        let clamped = beside_origin(tiny, px(52.0), size, px(0.0));
        assert_eq!(clamped.y.as_f32(), EDGE_MARGIN);
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)))
    }

    #[test]
    fn main_toast_dodges_below_a_live_page_in_catch_up() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 962.0), px(EDGE_MARGIN));
        // Live page inside Catch up, with bottom bar + margin below y=800.
        let live_page = rect(520.0, 80.0, 890.0, 720.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(700.0), px(740.0));
        let dodged = dodge_main_non_top(preferred, size, viewport, &[live_page])
            .expect("fits cleanly below the Live page");
        assert_eq!(dodged.x, preferred.x);
        assert_eq!(dodged.y, live_page.bottom() + px(OCCLUSION_GAP));
        assert!(!overlaps_any(Bounds::new(dodged, size), &[live_page]));
    }

    #[test]
    fn main_toast_dodges_left_when_no_room_below_page() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 860.0), px(EDGE_MARGIN));
        // Live page reaches near the bottom; left list + sidebar sit to its left.
        let live_page = rect(520.0, 80.0, 890.0, 750.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(700.0), px(760.0));
        let dodged = dodge_main_non_top(preferred, size, viewport, &[live_page])
            .expect("fits cleanly to the left of the Live page");
        assert_eq!(dodged.x, live_page.left() - px(OCCLUSION_GAP) - size.width);
        assert!(!overlaps_any(Bounds::new(dodged, size), &[live_page]));
    }

    #[test]
    fn main_toast_finds_narrowed_sidebar_strip_beside_browser() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 962.0), px(EDGE_MARGIN));
        let browser = rect(300.0, 110.0, 1342.0, 844.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(642.0), px(850.0));
        assert!(dodge_main_non_top(preferred, size, viewport, &[browser]).is_none());
        let min_stack = px(MAIN_MIN_WIDTH + GPUI_APP_TOAST_CLOSE_OUTSET);
        let (is_left, room, edge_x, gap) =
            narrow_side_strip(preferred, size.height, min_stack, viewport, &[browser])
                .expect("300px sidebar leaves room for a narrowed toast");
        assert!(is_left);
        assert_eq!(edge_x, browser.left());
        assert_eq!(gap, px(OCCLUSION_GAP));
        assert!(room >= min_stack);
    }

    #[test]
    fn main_toast_moves_above_full_width_browser_when_sidebar_is_collapsed() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 962.0), px(EDGE_MARGIN));
        let browser = rect(56.0, 110.0, 1586.0, 844.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(642.0), px(850.0));
        assert!(dodge_main_non_top(preferred, size, viewport, &[browser]).is_none());
        let min_stack = px(MAIN_MIN_WIDTH + GPUI_APP_TOAST_CLOSE_OUTSET);
        assert!(
            narrow_side_strip(preferred, size.height, min_stack, viewport, &[browser]).is_none()
        );
        let above = dodge_main_above(preferred, size, viewport, &[browser])
            .expect("fits above the Browser tab");
        assert_eq!(above.y, browser.top() - px(OCCLUSION_GAP) - size.height);
        assert!(!overlaps_any(Bounds::new(above, size), &[browser]));
    }

    #[test]
    fn main_toast_clears_browser_and_docked_devtools_together() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 962.0), px(EDGE_MARGIN));
        let browser = rect(400.0, 110.0, 700.0, 844.0);
        let devtools = rect(1100.0, 110.0, 542.0, 844.0);
        let occlusions = [browser, devtools];
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(642.0), px(850.0));
        let dodged = dodge_main_non_top(preferred, size, viewport, &occlusions)
            .expect("fits to the left of both Browser and DevTools");
        assert!(!overlaps_any(Bounds::new(dodged, size), &occlusions));
    }

    #[test]
    fn beside_toast_shifts_vertically_above_browser_while_staying_outside_sidebar() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1650.0, 962.0), px(EDGE_MARGIN));
        let browser = rect(300.0, 110.0, 1342.0, 844.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(312.0), px(367.0));
        let dodged = dodge_beside_vertical(preferred, size, viewport, &[browser], None)
            .expect("fits above the Browser while keeping x outside the sidebar");
        assert_eq!(dodged.x, preferred.x);
        assert_eq!(dodged.y, browser.top() - px(OCCLUSION_GAP) - size.height);
        assert!(!overlaps_any(Bounds::new(dodged, size), &[browser]));
    }

    #[test]
    fn full_bleed_page_returns_none_for_dodge_so_click_dismiss_takes_over() {
        let viewport = inset_viewport(rect(0.0, 0.0, 1000.0, 700.0), px(EDGE_MARGIN));
        let full_bleed = rect(48.0, 40.0, 944.0, 652.0);
        let size = gpui::size(px(365.0), px(65.0));
        let preferred = gpui::point(px(320.0), px(580.0));
        assert!(dodge_main_non_top(preferred, size, viewport, &[full_bleed]).is_none());
        assert!(dodge_main_above(preferred, size, viewport, &[full_bleed]).is_none());
        let min_stack = px(MAIN_MIN_WIDTH + GPUI_APP_TOAST_CLOSE_OUTSET);
        assert!(
            narrow_side_strip(preferred, size.height, min_stack, viewport, &[full_bleed]).is_none()
        );
    }
}
