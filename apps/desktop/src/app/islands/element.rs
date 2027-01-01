//! Draws one frame of the strip: every island where it is now, the gaps between them, and what
//! floats over them during a drag. Built in prepaint, because where things are depends on the size
//! the stage got.

use std::time::Duration;

use ghostex_islands_core::metrics::{HEADER_H, RADIUS};
use ghostex_islands_core::{
    ContentId, Edge, Frame, GhostFrame, IslandFrame, Rect, Size, Tile,
    geom::{lerp, smoothstep},
};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AvailableSpace, Bounds, Context, CursorStyle,
    Div, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels,
    Stateful, Styled as _, Window, div, point, prelude::FluentBuilder as _, px, relative, size,
};

use super::body::Body;
use super::card::stand_in;
use super::doorstep::{doorstep, undrawn_keyboard};
use super::from_sidebar;
use super::overview::floating;
use super::picture::{Coming, Look, PICTURED};
use super::pointer::{self, Held};
use super::stage::IslandsStage;
use crate::app::element::{
    StepCorner, WorkAreaCardNotch, island_step_fill, island_step_overlay, work_area_ground_card,
};
use crate::app::helpers::*;

/// The card under the pointer while an island is dragged.
const GHOST_RADIUS: f32 = 12.0;
/// What the corner with the window's own buttons has left of the first of them (caption.rs).
pub(super) const BEFORE_BUTTONS: f32 = 6.0;
/// The least an island's bar shrinks to in the overview, so its title can still be read.
const BAR_LEAST: f32 = 24.0;
/// How far out a bar begins and ends to turn from a picture of itself into its title: from about
/// half its size, or sooner where the overview ends up no smaller than that.
const BAR_TURNS: (f32, f32) = (0.6, 0.85);
/// How long an empty window takes to say why.
const SAYS_SO_AFTER: Duration = Duration::from_millis(1200);

pub(super) struct StageElement {
    stage: Entity<IslandsStage>,
}

impl StageElement {
    pub(super) fn new(stage: Entity<IslandsStage>) -> Self {
        Self { stage }
    }
}

impl IntoElement for StageElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for StageElement {
    type RequestLayoutState = ();
    /// With the cursor as it was in the last frame.
    type PrepaintState = (AnyElement, Hitbox, CursorStyle);

    fn id(&self) -> Option<ElementId> {
        Some("islands-strip".into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        #[cfg(all(unix, any(debug_assertions, feature = "freeze-detector")))]
        super::control::count_frame();
        let cursor = window.last_cursor_style();
        crate::app::window::toast::begin_toast_frame(self.stage.entity_id());
        let mut strip = self.stage.update(cx, |stage, cx| {
            stage.settle_into(bounds, window, cx);
            stage.strip(window, cx)
        });
        self.stage.read(cx).ground_cards.borrow_mut().clear();
        let room = bounds.size.map(AvailableSpace::Definite);
        strip.prepaint_as_root(bounds.origin, room, window, cx);
        let lid = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        (strip, lid, cursor)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (strip, lid, cursor): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Before the islands, so the strip hears everything before a chat or a terminal does.
        pointer::listen(&self.stage, lid.clone(), window);
        self.stage
            .update(cx, |stage, _| stage.lid = Some(lid.clone()));
        strip.paint(window, cx);
        // After them, so a row let go of here reaches none of them.
        from_sidebar::listen(&self.stage, lid.clone(), window);
        let stage = self.stage.read(cx);
        let closed_hand = stage.closed_hand.take();
        match stage.held.as_ref().map(|hold| hold.what) {
            Some(Held::Gap(edge)) => window.set_window_cursor_style(gap_cursor(edge)),
            Some(Held::Island | Held::Zoomed(_)) if stage.scene.dragging() => {
                stage.closed_hand.set(true);
                window.set_window_cursor_style(CursorStyle::ClosedHand);
            }
            // Gaps and text pass under a pointer that rests, and the system can take longer than a
            // frame has to change the cursor, so it stays what it was until the strip rests. Only
            // the hand opens at once when it lets go of an island.
            _ if stage.scene.sliding() && !stage.scene.in_overview() => {
                window.set_window_cursor_style(match closed_hand {
                    true => CursorStyle::Arrow,
                    false => *cursor,
                });
            }
            _ => {}
        }
    }
}

fn gap_cursor(edge: Edge) -> CursorStyle {
    match edge {
        Edge::Columns { .. } => CursorStyle::ResizeLeftRight,
        Edge::Stack { .. } => CursorStyle::ResizeUpDown,
    }
}

/// A box at this place of the stage.
pub(super) fn at(r: Rect) -> Div {
    div()
        .absolute()
        .left(px(r.x))
        .top(px(r.y))
        .w(px(r.w.max(0.0)))
        .h(px(r.h.max(0.0)))
}

/// How a card lies on the ground (`IslandsStage::card`).
pub(super) struct Card {
    pub(super) place: Rect,
    pub(super) radius: f32,
    pub(super) opacity: f32,
    /// How much of the ground shows through while it fades: the ground is left out under a card,
    /// so it is put back that much. `None` on another card, whose colour shows through it.
    pub(super) bare: Option<f32>,
    /// How much of the focus look it has.
    pub(super) focus: f32,
    pub(super) overview: f32,
}

/// What a chat or a terminal is laid out for: its island but for the bar.
fn body_size(island: &IslandFrame, header: f32) -> gpui::Size<Pixels> {
    let Size { w, h } = island.content;
    size(px(w), px((h - header).max(0.0)))
}

/// The focused island's border, stronger in the overview, where the islands are small.
pub(super) fn focus_color(overview: f32) -> Hsla {
    if show_active_pane_outline() {
        workspace_pane_focused_border_color()
    } else {
        Hsla::from(chrome_ink()).opacity(lerp(0.19, 0.6, overview))
    }
}

impl IslandsStage {
    fn strip(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let frame = self.scene.frame();
        let mut strip = div().relative().size_full().overflow_hidden();
        if self.takes_whole_strip() {
            strip = strip.child(self.slot(self.scene.view(), 1.0));
        } else if self.scene.lanes.list().is_empty() && frame.islands.is_empty() {
            let there = 1.0 - frame.overview;
            strip = strip.child(
                at(self.scene.view())
                    .opacity(there)
                    .child(self.nothing_open(cx)),
            );
        }
        strip = strip.children(self.empty_strips(&frame, window, cx));
        if let Some((slot, shown)) = frame.slot {
            strip = strip.child(self.slot(slot, shown));
        }
        let focused = self.scene.focused().map(|tile| tile.content().id);
        // A gap in hand gives its chats another size with every step.
        let sliding = self.scene.sliding() || self.scene.resizing();
        let coming = self.coming(&frame, window, cx);
        self.pictures.borrow_mut().begin(sliding, focused, &coming);
        #[cfg(not(target_os = "macos"))]
        {
            let held = self.held.is_some() || self.scene.dragging();
            let back = !self.scene.in_overview();
            let mut pictures = self.pictures.borrow_mut();
            pictures.zoomed(frame.overview, held, back, focused);
            let body = |id| self.face(id)?.body.as_ref();
            let scale = self.scene.overview_scale();
            let slides = self.scene.sliding();
            pictures.before_the_islands(slides, &coming, scale, body, window, cx);
        }
        for island in &frame.islands {
            strip = strip.children(self.island(island, &frame, window, cx));
        }
        // Over the islands, whose edges they reach over.
        for (i, (edge, gap)) in self.scene.gaps().into_iter().enumerate() {
            let gap = at(gap).id(("islands-gap", i)).occlude();
            strip = strip.child(gap.cursor(gap_cursor(edge)));
        }
        let far = focused.filter(|id| coming.iter().all(|chat| chat.id != *id));
        let far = far.and_then(|id| self.face(id)?.body.as_ref());
        strip = strip.children(far.and_then(|body| doorstep(body, window, cx)));
        let drawn = |page| coming.iter().any(|coming| coming.id == page);
        strip = strip.children(self.undrawn_address(drawn, cx));
        #[cfg(target_os = "macos")]
        let due = self.pictures.borrow_mut().end();
        #[cfg(not(target_os = "macos"))]
        let due = {
            let scale = self.scene.overview_scale();
            let due = self.pictures.borrow_mut().end(scale);
            self.save_pictures_soon(cx);
            due
        };
        match due {
            Some(Duration::ZERO) => cx.on_next_frame(window, |_, _, cx| cx.notify()),
            Some(wait) => self.draw_again_in(wait, cx),
            None => {}
        }
        strip = strip.children(self.pointed_ring());
        if let Some(merge) = frame.merge {
            let ink = Hsla::from(chrome_ink());
            strip = strip.child(
                at(merge)
                    .rounded(px(RADIUS))
                    .bg(ink.opacity(0.03))
                    .border(px(1.5))
                    .border_color(ink.opacity(0.75)),
            );
        }
        strip = strip.children(self.lane_names(&frame, window));
        if let Some(ghost) = &frame.ghost {
            strip = strip.child(self.ghost(ghost, window));
        }
        strip.into_any_element()
    }

    /// The chats and terminals of the frame's islands.
    fn coming(&self, frame: &Frame, window: &Window, cx: &App) -> Vec<Coming> {
        let coming = frame.islands.iter().filter_map(|island| {
            let id = self.tile_of(island, frame)?.content().id;
            let body = self.face(id)?.body.as_ref()?;
            Some(Coming {
                id,
                size: body_size(island, self.scene.header),
                opacity: island.opacity,
                keyboard: undrawn_keyboard(body, window, cx).is_some(),
            })
        });
        coming.collect()
    }

    fn tile_of<'a>(&'a self, island: &IslandFrame, frame: &'a Frame) -> Option<&'a Tile> {
        if island.closing {
            frame.closed.iter().find(|tile| tile.id == island.tile)
        } else {
            self.scene.lanes.tile(island.tile)
        }
    }

    /// The empty window gets a message box by itself, so for a moment this says nothing.
    ///
    /// CDXC:Islands 2026-12-24 WHY: it said "Pick a chat or a terminal in the sidebar" while an agent's first chat was still being made, which takes seconds, so a new person read that before the message box they should see alone (Q17).
    fn nothing_open(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, says) = match self.chat_comes {
            true => ("islands-chat-comes", "Starting a chat…"),
            false => ("islands-no-chat", "Click New chat to start"),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .items_center()
            .justify_center()
            .text_size(px(14.0 * self.scale))
            .text_color(titlebar_text_color().opacity(0.6))
            .child(ghostex_i18n::tr(says).to_string())
            .children((!self.chat_comes).then(|| self.first_pane_button(cx)))
            .with_animation(id, Animation::new(SAYS_SO_AFTER), |words, t| {
                words.opacity(smoothstep(0.75, 1.0, t))
            })
    }

    /// The opening for what is being dragged.
    fn slot(&self, r: Rect, shown: f32) -> Div {
        let ink = Hsla::from(chrome_ink());
        at(r)
            .rounded(px(RADIUS.min(r.w * 0.5).min(r.h * 0.5)))
            .bg(ink.opacity(0.03 * shown))
            .border_1()
            .border_color(ink.opacity(0.14 * shown))
    }

    fn island(
        &self,
        island: &IslandFrame,
        frame: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tile = self.tile_of(island, frame)?;
        let IslandFrame {
            rect,
            visible,
            content,
            scale,
            ..
        } = *island;
        let header = self.scene.header;
        let radius = (RADIUS * scale).max(6.0).min(visible.w * 0.5);
        let step = self.step(visible, radius);
        let turned = smoothstep(BAR_TURNS.0, BAR_TURNS.1, frame.overview);
        let bar_picture = (scale != 1.0 && turned < 1.0)
            .then(|| {
                let whole = size(px(content.w), px(header));
                let look = self.bar_look(tile, cx);
                let bar = || {
                    let bar = div().w(whole.width).h(whole.height);
                    self.bar(bar, content.w, false, tile, window, cx)
                        .into_any_element()
                };
                let mut pictures = self.pictures.borrow_mut();
                pictures.bar(tile.id, look, whole, scale, bar)
            })
            .flatten();
        let turned = if bar_picture.is_some() { turned } else { 1.0 };
        let shrunk = header * scale;
        let bar_height = lerp(shrunk, shrunk.max(BAR_LEAST * self.scale), turned);
        // Children are placed from inside the border.
        let slid = rect.x - visible.x - 1.0;
        let id = tile.content().id;
        let body = self.face(id).and_then(|face| face.body.as_ref());
        let view = body.map(|body| {
            // Only a chat is centred. What starts at its top left corner stands at the island's.
            let x = match scale == 1.0 && !body.stands_on_its_end() {
                true => 0.0,
                false => (rect.w - content.w * scale) * 0.5,
            };
            let room = body_size(island, header);
            let (w, h) = (room.width.as_f32(), room.height.as_f32());
            // Drawn small, its card is no measure of its width.
            let wide = if scale == 1.0 { rect.w } else { w };
            body.lies_in(self.origin.x.as_f32() + rect.x, wide, w, cx);
            body.may_resize(island.resizes, cx);
            // The message box stays whole and at the end of the island: it is the top, under the bar,
            // that goes, in the overview, where a stack's islands get a little less than their scaled
            // height for wider gaps, and while an island grows to the height its chat already has.
            let y = rect.h - h * scale;
            let mut place = Rect::new(x, y, w * scale, h * scale);
            let mut scale = scale;
            if (y - shrunk).abs() < 0.5 {
                place.y = shrunk;
            }
            // A terminal's rows start at its top, which may be all it says. So it stands there, and
            // in the overview it is drawn small enough to fit under the bar. A page stands there
            // too, but keeps the island's width: beside its own colour a strip left over would show.
            if !body.stands_on_its_end() {
                if scale != 1.0 && !self.lies_as_a_page(id, body, cx) {
                    scale = scale.min((rect.h - bar_height).max(0.0) / h.max(1.0));
                }
                place = Rect::new(x, bar_height, w * scale, h * scale);
            }
            let look = Look {
                id,
                body,
                place: Bounds::new(
                    self.origin + point(px(rect.x + place.x), px(rect.y + place.y)),
                    room,
                ),
                scale,
                opacity: island.opacity,
                resizes: island.resizes,
            };
            let view = self.pictures.borrow_mut().draw(look, window, cx);
            place.y -= bar_height;
            at(Rect::new(
                slid,
                bar_height - 1.0,
                rect.w,
                rect.h - bar_height,
            ))
            .overflow_hidden()
            .child(at(place).child(view))
        });
        #[cfg(not(target_os = "macos"))]
        let view = view.or_else(|| self.picture_without_view(id, island, (slid, bar_height)));
        // Where not every island is a picture, one without has a card with all it says.
        let pictured = PICTURED || self.pictures.borrow().has(id);
        let small = self.face(id).filter(|_| PICTURED && scale != 1.0);
        let stand_in = small.and_then(|face| {
            let drawn = self.pictures.borrow().has(id);
            let mut stands = stand_in(face, drawn, rect.w, self.scale, window, cx)?;
            let place = Rect::new(slid, bar_height, rect.w, rect.h - bar_height);
            stands.card = at(place).opacity(frame.overview).child(stands.card);
            Some(stands)
        });
        let bar = at(Rect::new(slid, -1.0, rect.w, bar_height));
        // Over the view: how much a slice is dimmed, and what keeps the pointer off one that
        // only slides into view when clicked.
        let veil = (island.dim > 0.0 || !island.whole || island.closing).then(|| {
            let shade = Hsla::from(chrome_color(0x000000, 0xffffff));
            div()
                .absolute()
                .top(px(-1.0))
                .left(px(-1.0))
                .w(px(visible.w))
                .h(px(visible.h))
                .bg(shade.opacity(0.45 * island.dim))
                .when(!island.whole || island.closing, |veil| {
                    veil.block_mouse_except_scroll()
                })
                .when(scale != 1.0, |veil| veil.cursor_pointer())
        });
        let on_card = self.empty_card_under(island.lane);
        let card = Card {
            place: visible,
            radius,
            opacity: island.opacity,
            bare: (!on_card).then_some(1.0 - island.opacity),
            focus: island.focus,
            overview: frame.overview,
        };
        let inside = |body: Stateful<Div>| {
            body.occlude()
                .map(|body| match (view, stand_in) {
                    (Some(view), Some(card)) if card.instead => body
                        .child(view.opacity(1.0 - frame.overview))
                        .child(card.card),
                    (view, card) => body.children(view).children(card.map(|card| card.card)),
                })
                .map(|body| {
                    if scale == 1.0 {
                        // Past the window's lights.
                        let past = match step {
                            Some((StepCorner::Left, step)) => (step.width - slid - 1.0).max(0.0),
                            _ => 0.0,
                        };
                        // Before the window's own buttons, for a pane that reaches under them.
                        let under = self.place.caption > 0.0 && rect.y < HEADER_H;
                        let under = match under {
                            true => self.under_caption(rect.right()),
                            false => 0.0,
                        };
                        let room = (rect.w - past - under).max(0.0);
                        // Its padding keeps a bar wider than a sliver of room, so there the room cuts it.
                        let cut = under > 0.0;
                        let (x, y) = if cut { (0.0, 0.0) } else { (slid + past, -1.0) };
                        let bar = bar.left(px(x)).top(px(y)).w(px(room));
                        let touches_top =
                            island.whole && !island.closing && self.touches_top(tile.id);
                        let bar = self.bar(bar, room, touches_top, tile, window, cx);
                        let place = Rect::new(slid + past, -1.0, room, bar_height);
                        body.child(match cut {
                            true => at(place).overflow_hidden().child(bar).into_any_element(),
                            false => bar.into_any_element(),
                        })
                    } else if !pictured {
                        // The bar goes as the card comes, which has all it says.
                        let out = smoothstep(0.0, 0.5, frame.overview);
                        let place = at(Rect::new(slid, -1.0, rect.w, rect.h));
                        let card = self.whole_card(tile, (rect.w, rect.h), cx);
                        let card = card.map(|card| place.opacity(out).child(card));
                        let bar = (out < 1.0).then(|| self.small_bar(bar, rect.w, tile, window));
                        body.children(bar.map(|bar| bar.opacity(1.0 - out)))
                            .children(card)
                    } else {
                        let w = content.w * scale;
                        let place = Rect::new(slid + (rect.w - w) * 0.5, -1.0, w, shrunk);
                        let picture =
                            bar_picture.map(|bar| at(place).opacity(1.0 - turned).child(bar));
                        body.children(picture).when(turned > 0.0, |body| {
                            body.child(self.small_bar(bar, rect.w, tile, window).opacity(turned))
                        })
                    }
                })
                .children(veil)
        };
        Some(self.card(("island", tile.id.0), card, inside))
    }

    #[cfg(target_os = "macos")]
    fn lies_as_a_page(&self, _: ContentId, body: &Body, cx: &App) -> bool {
        body.is_page(cx)
    }

    #[cfg(not(target_os = "macos"))]
    fn lies_as_a_page(&self, id: ContentId, body: &Body, cx: &App) -> bool {
        self.pictures.borrow().stands_now(id, body, cx) == super::picture::Stands::AsWide
    }

    /// In the overview: the picture of a chat that is still being made, where its view will be.
    #[cfg(not(target_os = "macos"))]
    fn picture_without_view(
        &self,
        id: ContentId,
        island: &IslandFrame,
        (left, bar_height): (f32, f32),
    ) -> Option<Div> {
        use super::picture::Stands;

        let IslandFrame { rect, scale, .. } = *island;
        if scale == 1.0 {
            return None;
        }
        let mut pictures = self.pictures.borrow_mut();
        let room = body_size(island, self.scene.header);
        let (w, h) = (room.width.as_f32(), room.height.as_f32());
        let below = (rect.h - bar_height).max(0.0);
        let (scale, y) = match pictures.stands(id)? {
            Stands::AtItsEnd => (scale, below - h * scale),
            Stands::AtItsTop => (scale.min(below / h.max(1.0)), 0.0),
            Stands::AsWide => (scale, 0.0),
        };
        let x = (rect.w - island.content.w * island.scale) * 0.5;
        let picture = pictures.draw_without_view(id, room, scale)?;
        let place = Rect::new(left, bar_height - 1.0, rect.w, below);
        let picture = at(Rect::new(x, y, w * scale, h * scale)).child(picture);
        Some(at(place).overflow_hidden().child(picture))
    }

    /// The corner a card leaves to the window's buttons where it is under them: the macOS lights, or
    /// the ones Ghostex draws at the right. No window has both.
    fn step(&self, place: Rect, radius: f32) -> Option<(StepCorner, WorkAreaCardNotch)> {
        let (corner, width, bottom) = match self.place.lights {
            Some((right, bottom)) => (StepCorner::Left, right - place.x, bottom),
            None if self.place.caption > 0.0 => {
                let width = self.under_caption(place.right());
                (StepCorner::Right, width, self.scene.header)
            }
            None => return None,
        };
        let height = bottom - place.y;
        let under = width > 1.0 && height > 1.0;
        let past = place.w > width + 2.0 * radius;
        // One with no room beside the buttons Ghostex draws starts below them.
        let width = match corner {
            StepCorner::Right if !past => place.w,
            _ => width,
        };
        let room = (past || corner == StepCorner::Right) && place.h > height + 2.0 * radius;
        (under && room).then_some((corner, WorkAreaCardNotch { width, height }))
    }

    /// How far a pane that ends at `right` reaches into the corner with the window's own buttons:
    /// not at all while it ends in the room before the first of them, where it needs no step. The
    /// widest pane with a neighbour peeking in ends right at that button, so half a point is let go.
    fn under_caption(&self, right: f32) -> f32 {
        let corner = self.size.width.as_f32() - self.place.margin - self.place.caption;
        let under = right - corner;
        if under > BEFORE_BUTTONS * self.scale + 0.5 {
            under
        } else {
            0.0
        }
    }

    /// A card on the ground: every island, and what a strip with nothing open has in its place.
    pub(super) fn card(
        &self,
        id: impl Into<ElementId>,
        card: Card,
        inside: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> AnyElement {
        let Card {
            place,
            radius,
            opacity,
            overview,
            ..
        } = card;
        let step = self.step(place, radius);
        let focus = focus_color(overview).opacity(card.focus);
        let line = work_area_frame_border_color().blend(focus);
        let fill = card.bare.map(|_| workspace_column_background());
        let body = at(place)
            .id(id)
            .rounded(px(radius))
            .overflow_hidden()
            .opacity(opacity)
            .border_1()
            .map(|body| match step {
                Some(_) => body.border_color(gpui::transparent_black()),
                None => body
                    .when_some(fill, |body, fill| body.bg(fill))
                    .border_color(line),
            });
        // Thicker when zoomed out: the keys walk the islands there.
        let ring = (overview > 0.0 && card.focus > 0.0).then(|| {
            at(place.inset(-1.0))
                .rounded(px(radius + 1.0))
                .border_1()
                .border_color(focus.opacity(overview * opacity))
        });
        let ground = card
            .bare
            .map(|_| at(place).child(work_area_ground_card(self.ground_cards.clone(), px(radius))));
        let bare = card
            .bare
            .filter(|bare| *bare > 0.0 && window_glass_active());
        let faded = bare.map(|bare| {
            at(place)
                .rounded(px(radius))
                .bg(sidebar_glass_tint().opacity(bare))
        });
        at(Rect::default())
            .children(ground)
            .children(faded)
            .children(ring)
            .children(step.filter(|_| fill.is_some()).map(|step| {
                at(place)
                    .opacity(opacity)
                    .child(island_step_fill(step, radius))
            }))
            .child(inside(body))
            .children(step.map(|step| {
                at(place)
                    .opacity(opacity)
                    .child(island_step_overlay(step, radius, line))
            }))
            .into_any_element()
    }

    /// The card under the pointer.
    fn ghost(&self, ghost: &GhostFrame, window: &Window) -> Div {
        let shown = ghost.lift.clamp(0.0, 1.0);
        let grow = 0.96 + 0.04 * shown;
        let (w, h) = (ghost.rect.w * grow, ghost.rect.h * grow);
        let r = Rect::new(
            ghost.rect.x + (ghost.rect.w - w) * 0.5,
            ghost.rect.y + (ghost.rect.h - h) * 0.5,
            w,
            h,
        );
        let ink = Hsla::from(chrome_ink());
        let face = self.face(ghost.content.id);
        let scale = self.scale;
        floating(at(r), GHOST_RADIUS, window)
            .border_color(ink.opacity(if ghost.lands { 0.22 } else { 0.08 }))
            .opacity(shown)
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(16.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .opacity(if ghost.lands { 1.0 } else { 0.6 })
                    .children(face.and_then(|face| super::bar::face_icon(face, 16.5 * scale)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.3 * scale))
                            .text_color(titlebar_active_text_color())
                            .children(face.map(|face| face.title.clone())),
                    )
                    .when(ghost.more > 0, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(px(12.0 * scale))
                                .text_color(titlebar_text_color())
                                .child(format!("+{}", ghost.more)),
                        )
                    }),
            )
    }
}
