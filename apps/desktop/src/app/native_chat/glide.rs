//! The chat's rows gliding to their new place while the sidebar opens or closes, and in Flow while
//! the chat's card goes to another width.
//!
//! The rows take their new width in the slide's first frame (`hold_text_width_while_sliding`), which
//! moves nearly every line. Here each part of a message (a paragraph, a table, a code card) is drawn
//! from where it was and reaches its new place as the sidebar comes to rest. Letters are never
//! stretched: a row is laid out once for its new width and then only moved. Only the rows on screen
//! take part.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window, point, px,
};

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use crate::app::panel_motion::{SidebarSlide, sidebar_slide};

/// How visible text is in the moment its lines break anew.
const FADES_FROM: f32 = 0.5;
/// For how many frames a slide that turned round waits for the rows' new width.
const WAITS_FOR_WIDTH: u8 = 3;
/// The furthest a row or part comes from, in points. What was further away starts there.
const FURTHEST: f32 = 160.0;
/// A card this near to the width it goes to is there.
const AT_REST: f32 = 0.5;

/// A run of a message's text, and which of its blocks.
type Part = (u64, usize);

/// Where a part stands in its row.
#[derive(Clone, Copy)]
struct Mark {
    row: usize,
    top: f32,
    height: f32,
}

/// The edge of a part that keeps its height while the text wraps anew.
#[derive(Clone, Copy)]
struct Read {
    part: Part,
    bottom: bool,
    /// Where it was in the window.
    at: f32,
}

/// CDXC:SessionChat 2026-12-28 DECISION:
/// User: "can we please like after the sidebar settles maybe quickly animate the actual chat messages and cards inside the chat transcript basically?", and of the three ways shown as films (settling in the slide's first 160 ms, all along the slide, or once the sidebar rests) they picked all along the slide. The line about a third down the chat keeps its height, only text whose lines break anew fades in, and scrolling or typing ends it at once. With animations off or reduced there is no slide, so nothing glides.
struct Run {
    /// Which way of the card it goes along with (`CardMove::nth`); 0 beside Classic's sidebar.
    nth: u32,
    /// The sidebar, or the card, when the run began.
    slide: SidebarSlide,
    /// The rows' width before, and in this frame.
    old_width: f32,
    width: f32,
    /// How far the rows may reach over each side of the pane. In Flow a pane has the size it comes to
    /// rest at from the start, in the middle of a card that is still wider than its margins allow for.
    reach: f32,
    /// What the first row holds, to notice when rows come in above.
    first_row: Option<String>,
    count: usize,
    /// Where the column's left edge was, from the window's or in Flow from the card's.
    old_left: f32,
    /// Where the rows and parts on screen were, and how high the parts.
    old_rows: HashMap<usize, f32>,
    old_parts: HashMap<Part, (f32, f32)>,
    /// The places known so far are taken in this frame. A frame can lay its rows out more than once
    /// (transcript_stage.rs), and the last time counts.
    fresh: bool,
    /// How far each comes from, and the column's left edge.
    x_way: Option<f32>,
    row_ways: HashMap<usize, f32>,
    part_ways: HashMap<Part, f32>,
    /// Put right in the second frame at the new width, once the rows' new heights are known.
    read: Option<Read>,
    /// How far along it is, 0 to 1.
    done: f32,
    /// Where the column's left edge, the rows and the parts were shown last.
    shown_left: f32,
    shown_x: f32,
    shown_rows: HashMap<usize, f32>,
    shown_parts: HashMap<Part, f32>,
    /// The frames since the sidebar turned round in which the rows still had their width.
    waited: u8,
}

/// The card a chat lies in in Flow.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct FlowCard {
    left: f32,
    pub(super) width: f32,
    /// What the chat is laid out for, which is the card's width at rest.
    pub(super) pane: f32,
}

/// The card on its way to another width.
///
/// CDXC:Islands 2027-01-01 WHY:
/// User, of Fill the window and Share the window with the Work panel open beside the chat: "this needs to be better animation here for this it's just so jumpy now". The chat has its last width from the first frame, in the middle of a card that is not there yet, so the panel docked at its right edge leapt past the card's edge or into its middle, and rows that wrap anew leapt as well. Now the panel stands at the card's own edge all the way, with its width, the chat's middle and the rows going along with the card, both ways. A panel that the new width has no room for, or has room for again, slides with the card instead of popping.
#[derive(Clone, Copy)]
pub(super) struct CardMove {
    /// Each new way has its own number, from 1.
    pub(super) nth: u32,
    /// How much of it is done, 0 to 1.
    pub(super) done: f32,
    wider: bool,
    pub(super) card: FlowCard,
}

#[derive(Clone, Default)]
pub(crate) struct Glide {
    run: Rc<RefCell<Option<Run>>>,
    /// The reader ended it: nothing glides until the sidebar rests.
    stopped: Rc<Cell<bool>>,
    /// Set as it ends, for the frame that puts every part where it belongs.
    ended: Rc<Cell<bool>>,
    /// The reader ended it since the chat was drawn.
    stop_seen: Rc<Cell<bool>>,
    marks: Rc<RefCell<HashMap<Part, Mark>>>,
    /// The edge the last glide kept in its place.
    kept: Rc<Cell<Option<Read>>>,
    /// The card in this frame, and in the last one the chat was drawn in.
    whole: Rc<Cell<Option<FlowCard>>>,
    whole_before: Rc<Cell<Option<FlowCard>>>,
    /// The number of the way the card is on, and its width when that began.
    way: Rc<Cell<Option<(u32, f32)>>>,
    ways: Rc<Cell<u32>>,
    /// The same card less what is docked beside the chat in it: what the rows and the chat box have.
    card: Rc<Cell<Option<FlowCard>>>,
    card_before: Rc<Cell<Option<FlowCard>>>,
    /// The chat's column and the whole pane as last laid out, and how much wider each is in this
    /// frame.
    grown: Rc<Cell<(Bounds<Pixels>, f32)>>,
    whole_grown: Rc<Cell<(Bounds<Pixels>, f32)>>,
    /// The chat box on the card's way.
    chat_box: Rc<Cell<Option<ChatBox>>>,
    /// The row being made stands at the column's right edge, as the reader's own messages do.
    at_right: Rc<Cell<bool>>,
}

/// The chat box's width on one way of its card (`CardMove::nth`).
#[derive(Clone, Copy)]
struct ChatBox {
    nth: u32,
    from: f32,
    shown: f32,
    to: f32,
}

/// The row being placed.
#[derive(Clone)]
struct Placing {
    glide: Glide,
    row: usize,
    /// Where its top is drawn, and how far that is from where it belongs.
    top: f32,
    shift: f32,
    /// The run of text being placed in it.
    text: u64,
    /// What it is in fades in already.
    fades: bool,
}

thread_local! {
    static PLACING: RefCell<Option<Placing>> = const { RefCell::new(None) };
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Around each top block of a message's text (`TextView::block_frame`).
pub(super) fn text_block(index: usize, words: bool, child: AnyElement) -> AnyElement {
    moved(What::Block { index, words }, child)
}

fn moved(what: What, child: AnyElement) -> AnyElement {
    Moved {
        what,
        opacity: 1.0,
        mask: None,
        child,
    }
    .into_any_element()
}

/// Something else in a message with a way of its own, such as the time under it.
pub(super) fn part(name: &str, child: AnyElement) -> AnyElement {
    moved(What::Named(hash_of(name)), child)
}

fn hash_of(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// Whether the text being laid out can't be drawn again from the last frame, which GPUI does with one
/// that stands where it stood. On the way it never does, with the sidebar pushing it, but at the end
/// its parts may still be a hair off.
pub(super) fn text_settles() -> bool {
    PLACING.with_borrow(|placing| {
        placing
            .as_ref()
            .is_some_and(|placing| placing.glide.ended.get())
    })
}

/// Around the placing of a run of a message's text (rich_markdown.rs).
pub(super) fn placing_text<R>(id: &str, place: impl FnOnce() -> R) -> R {
    let text = hash_of(id);
    let swap = |text| {
        PLACING.with_borrow_mut(|placing| {
            placing
                .as_mut()
                .map(|placing| std::mem::replace(&mut placing.text, text))
        })
    };
    let outer = swap(text);
    let placed = place();
    if let Some(outer) = outer {
        swap(outer);
    }
    placed
}

impl Glide {
    pub(crate) fn running(&self) -> bool {
        self.run.borrow().is_some()
    }

    /// The reader scrolls or types: everything is where it belongs at once.
    pub(crate) fn stop(&self) {
        // A scroll comes while nothing is drawn, so the run is never borrowed then.
        if let Ok(mut run) = self.run.try_borrow_mut()
            && run.take().is_some()
        {
            self.stopped.set(true);
            self.ended.set(true);
            self.stop_seen.set(true);
        }
    }

    pub(super) fn row_is_at_right(&self) {
        self.at_right.set(true);
    }

    pub(super) fn row(&self, index: usize, child: AnyElement) -> AnyElement {
        let what = What::Row {
            glide: self.clone(),
            index,
            at_right: self.at_right.take(),
        };
        moved(what, child)
    }

    /// Flow says where the card is that this frame draws the chat in, and for which width.
    #[cfg(not(ghostex_web))]
    pub(crate) fn lies_in(&self, left: f32, width: f32, pane: f32) {
        let last = self.whole.replace(Some(FlowCard { left, width, pane }));
        let way = last
            .filter(|_| (width - pane).abs() > AT_REST)
            .and_then(|last| {
                if (last.pane - pane).abs() <= AT_REST {
                    // A new card grows out of its place, which is no way to another width.
                    return self.way.get();
                }
                self.ways.set(self.ways.get() + 1);
                Some((self.ways.get(), last.width))
            });
        self.way.set(way);
    }

    /// It lies in no card of Flow any more.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leaves_its_card(&self) {
        self.whole.set(None);
        self.way.set(None);
    }

    /// The card's way to another width, while it is on one.
    pub(super) fn card_move(&self) -> Option<CardMove> {
        let (card, (nth, from)) = (self.whole.get()?, self.way.get()?);
        let way = card.pane - from;
        let done = match way.abs() > AT_REST {
            true => ((card.width - from) / way).clamp(0.0, 1.0),
            false => 1.0,
        };
        Some(CardMove {
            nth,
            done,
            wider: way > 0.0,
            card,
        })
    }

    /// What of the card is the chat's own.
    pub(super) fn chat_card(&self) -> Option<FlowCard> {
        self.card.get()
    }

    /// The chat is about to be drawn, with the whole pane it had last.
    fn enter_whole(&self, pane: Bounds<Pixels>) {
        let grown = grown_by(self.whole_before.get(), self.whole.get(), pane);
        self.whole_grown.set((pane, grown));
    }

    /// The same for its own column, with `docked` of the card beside it in this frame and `rest` once
    /// the card is there.
    fn enter_frame(&self, pane: Bounds<Pixels>, docked: f32, rest: f32) {
        self.card.set(self.whole.get().map(|card| FlowCard {
            left: card.left,
            width: (card.width - docked).max(0.0),
            pane: (card.pane - rest).max(0.0),
        }));
        let grown = grown_by(self.card_before.get(), self.card.get(), pane);
        self.grown.set((pane, grown));
    }

    /// The rows may be drawn this far over each side of the pane.
    pub(super) fn reach(&self) -> Option<Pixels> {
        let reach = self.run.borrow().as_ref()?.reach;
        (reach > 0.0).then(|| px(reach))
    }

    /// How far the card's edge is from the pane's while rows may be drawn between them. What belongs
    /// at the edge goes there.
    pub(super) fn to_card_edge(&self) -> Pixels {
        let card = self.reach().and_then(|_| self.card.get());
        px(card.map_or(0.0, |card| ((card.width - card.pane) * 0.5).max(0.0)))
    }

    /// The chat box's column in this frame, in a card of Flow that goes to another width. It is laid
    /// out for each frame's width, so the box grows and narrows with the card and stays in its middle.
    pub(super) fn box_width(&self) -> Option<f32> {
        self.chat_box.get().map(|chat_box| chat_box.shown)
    }

    /// How far the chat box's column reaches over each side of a pane this wide.
    pub(super) fn box_over(&self, pane: f32) -> f32 {
        self.box_width()
            .map_or(0.0, |width| ((width - pane) * 0.5).max(0.0))
    }

    fn box_moves(&self) -> bool {
        let chat_box = self.chat_box.get();
        chat_box.is_some_and(|chat_box| (chat_box.shown - chat_box.to).abs() > AT_REST)
    }

    /// Whether anything is drawn over the pane's sides, whose card ends it.
    pub(super) fn reaches_over(&self, pane: f32) -> bool {
        self.reach().is_some() || self.box_over(pane) > 0.0
    }

    /// Beside Classic's sidebar, a chat box as wide as the transcript glides with the rows, as far as
    /// it has room beside it.
    pub(super) fn chat_box(&self, child: AnyElement) -> AnyElement {
        moved(What::ChatBox(self.clone()), child)
    }
}

/// How much wider the pane of a card is than it was when it was laid out as `pane`.
fn grown_by(before: Option<FlowCard>, now: Option<FlowCard>, pane: Bounds<Pixels>) -> f32 {
    match (now, before) {
        (Some(now), Some(before)) if pane.size.width > px(0.0) => now.pane - before.pane,
        _ => 0.0,
    }
}

impl Run {
    /// How far along it is when the sidebar has gone `done` of its whole way.
    fn along(&self, done: f32) -> f32 {
        let way = (1.0 - self.slide.done).max(0.01);
        ((done - self.slide.done) / way).clamp(0.0, 1.0)
    }

    /// How far a row is drawn from where it is laid out, in this frame.
    fn row_offset(
        &mut self,
        index: usize,
        at_right: bool,
        card_left: f32,
        bounds: Bounds<Pixels>,
    ) -> (f32, f32) {
        let (left, top) = (bounds.left().as_f32(), bounds.top().as_f32());
        let room = bounds.size.width.as_f32();
        let natural = left - card_left + ((room - self.width) * 0.5).max(0.0);
        let still = 1.0 - self.done;
        if self.fresh || self.x_way.is_none() {
            self.x_way = Some(self.old_left - natural);
        }
        // The narrower column stands further in, so that way glides too.
        let mut x = self.x_way.unwrap_or_default() * still;
        self.shown_left = natural + x;
        self.shown_x = x;
        if at_right {
            x += (self.old_width - self.width) * still;
        }
        let known = self.row_ways.get(&index).copied().filter(|_| !self.fresh);
        let way = known.unwrap_or_else(|| match self.old_rows.get(&index) {
            Some(old) => (old - top).clamp(-FURTHEST, FURTHEST),
            // It was not on screen: it comes with the row beside it.
            None => index
                .checked_sub(1)
                .and_then(|before| self.row_ways.get(&before))
                .or_else(|| self.row_ways.get(&(index + 1)))
                .copied()
                .unwrap_or(0.0),
        });
        self.row_ways.insert(index, way);
        let y = way * still;
        self.shown_rows.insert(index, top + y);
        (x, y)
    }

    /// The same for a part of a row that is drawn `shift` from its place, how visible it is, and how
    /// much of its height shows when that is not all.
    ///
    /// CDXC:Islands 2027-01-02 WHY:
    /// With Share the window a paragraph gets many more lines at once, while what stands below it is still on its way down, and the two were drawn over each other. So in Flow it unfolds, from the height it had.
    fn part_offset(
        &mut self,
        part: Part,
        words: bool,
        bounds: Bounds<Pixels>,
        shift: f32,
    ) -> (f32, f32, Option<f32>) {
        let Some((old, old_height)) = self.old_parts.get(&part).copied() else {
            self.shown_parts.insert(part, bounds.top().as_f32());
            return (0.0, 1.0, None);
        };
        let (natural, height) = (bounds.top().as_f32() - shift, bounds.size.height.as_f32());
        let known = self.part_ways.get(&part).copied().filter(|_| !self.fresh);
        let way = known.unwrap_or_else(|| (old - natural).clamp(-FURTHEST, FURTHEST));
        self.part_ways.insert(part, way);
        // Lines break anew where the height says so, and mostly where a paragraph has more than one.
        let anew = (height - old_height).abs() > 1.0 || words && height > 50.0;
        let opacity = match anew {
            true => FADES_FROM + (1.0 - FADES_FROM) * smooth(self.done),
            false => 1.0,
        };
        let still = 1.0 - self.done;
        let y = way * still;
        self.shown_parts.insert(part, natural + y);
        let folded = (height - old_height) * still;
        let shows = (self.nth > 0 && folded > 0.5).then_some(height - folded);
        (y - shift, opacity, shows)
    }
}

/// Where everything on screen is, before the rows take another width.
struct Before {
    rows: HashMap<usize, f32>,
    parts: HashMap<Part, (f32, f32)>,
    read: Option<Read>,
}

impl NativeChatView {
    /// `last` is the run that is cut short, whose rows and parts are still on their way.
    fn before_glide(&self, last: Option<&Run>) -> Before {
        let view = self.list.viewport_bounds();
        let count = self.list.item_count();
        let mut before = Before {
            rows: HashMap::new(),
            parts: HashMap::new(),
            read: None,
        };
        // Following the tail, the list's top is past its last row.
        let mut tops = HashMap::new();
        for index in self.list.last_measured_range() {
            let Some(row) = (index < count)
                .then(|| self.list.bounds_for_item(index))
                .flatten()
            else {
                continue;
            };
            if row.bottom() > view.top() && row.top() < view.bottom() {
                let shown = last.and_then(|last| last.shown_rows.get(&index)).copied();
                let top = shown.unwrap_or(row.top().as_f32());
                tops.insert(index, top);
                before.rows.insert(index, top);
            }
        }
        // About where one reads: a third down the view.
        let line = (view.top() + view.size.height / 3.0).as_f32();
        let mut nearest = view.size.height.as_f32();
        for (part, mark) in self.glide.marks.borrow().iter() {
            let Some(row) = tops.get(&mark.row) else {
                continue;
            };
            let shown = last.and_then(|last| last.shown_parts.get(part)).copied();
            let top = shown.unwrap_or(row + mark.top);
            before.parts.insert(*part, (top, mark.height));
            for (bottom, at) in [(false, top), (true, top + mark.height)] {
                if (at - line).abs() < nearest && at > view.top().as_f32() {
                    nearest = (at - line).abs();
                    before.read = Some(Read {
                        part: *part,
                        bottom,
                        at,
                    });
                }
            }
        }
        // While nobody scrolls it is the same edge each time. With another one for closing than for
        // opening, a line that comes and goes between the two moved the chat on with every round.
        if let Some(kept) = self.glide.kept.get()
            && let Some((top, height)) = before.parts.get(&kept.part)
            && (top + if kept.bottom { *height } else { 0.0 } - kept.at).abs() < 1.0
        {
            before.read = Some(kept);
        }
        if self.list.is_following_tail() {
            before.read = None;
        }
        self.glide.kept.set(before.read);
        before
    }

    /// How wide the pane is in this frame. It is measured as it is laid out, after the chat was
    /// built, so what Flow said about its card goes first.
    pub(super) fn pane_width(&self) -> f32 {
        let pane = self.bounds.get();
        let (measured, grown) = self.glide.grown.get();
        let grown = if measured == pane { grown } else { 0.0 };
        pane.size.width.as_f32() + grown
    }

    /// The same with what is docked beside the chat in it.
    pub(super) fn whole_pane_width(&self) -> f32 {
        let pane = self.session_details_pane_bounds().get();
        let (measured, grown) = self.glide.whole_grown.get();
        let grown = if measured == pane { grown } else { 0.0 };
        pane.size.width.as_f32() + grown
    }

    /// Before anything asks for the whole pane's width in this frame.
    pub(super) fn note_whole_pane_width(&self) {
        if !self.config.in_flow {
            self.glide.whole.set(None);
            self.glide.way.set(None);
        }
        self.glide
            .enter_whole(self.session_details_pane_bounds().get());
    }

    /// The same for the chat's own column, once it is known what is docked beside it.
    pub(super) fn note_pane_width(&self) {
        let moves = self.glide.card_move().is_some();
        let docks = [
            self.board.motion.frame(),
            self.session_details.motion.frame(),
        ];
        let docked = docks.iter().map(|dock| dock.extent).sum::<f32>();
        let to_come = docks.iter().map(|dock| dock.remaining).sum::<f32>();
        let rest = if moves { docked + to_come } else { docked };
        self.glide.enter_frame(self.bounds.get(), docked, rest);
    }

    /// Parts of it go their own ways while its card moves, which a picture of it would not show.
    #[cfg(not(ghostex_web))]
    pub(crate) fn moves_in_parts(&self) -> bool {
        let docks = self.docked_columns_width() > 0.0
            || self.work_panel_open()
            || self.session_details_wanted();
        self.glide.running() || self.glide.box_moves() || docks && self.glide.card_move().is_some()
    }

    /// The chat box's width in this frame, going by the card and not by the rows' glide, which ends
    /// when the reader scrolls or types and never begins in an empty chat.
    fn sync_chat_box(&self, p: &ChatAppearance) {
        let glide = &self.glide;
        let chat_box = glide.card_move().zip(glide.card.get()).map(|(way, card)| {
            let to = self.chat_box_column_width(card.pane, p);
            let last = glide.chat_box.get();
            let from = match (last, glide.card_before.get()) {
                (Some(last), _) if last.nth == way.nth => last.from,
                (Some(last), _) => last.shown,
                (None, Some(before)) => self.chat_box_column_width(before.pane, p),
                (None, None) => to,
            };
            ChatBox {
                nth: way.nth,
                from,
                shown: from + (to - from) * way.done,
                to,
            }
        });
        glide.chat_box.set(chat_box);
    }

    /// Takes the glide on to this frame, after `hold_text_width_while_sliding` has said which width
    /// the rows have in it. `before` is the width they had in the last one.
    pub(super) fn sync_glide(
        &mut self,
        before: Option<f32>,
        p: &ChatAppearance,
        window: &mut Window,
    ) {
        self.sync_chat_box(p);
        let glide = self.glide.clone();
        // Flow's cards say themselves how far along they are, also beside the sidebar.
        let slide = match self.config.in_flow {
            true => glide.card_move().map(|way| {
                let slide = SidebarSlide {
                    opening: way.wider,
                    done: way.done,
                };
                (way.nth, slide)
            }),
            false => sidebar_slide(window).map(|slide| (0, slide)),
        };
        if slide.is_none() {
            glide.stopped.set(false);
        }
        let mut run = glide.run.borrow_mut();
        let was_running = run.is_some();
        *run = slide.and_then(|slide| self.glide_on(slide, run.take(), before));
        let ends = was_running && run.is_none();
        glide.ended.set(ends || glide.stop_seen.take());
        glide.card_before.set(glide.card.get());
        glide.whole_before.set(glide.whole.get());
        if run.is_some() || glide.box_moves() {
            window.request_animation_frame();
        }
    }

    /// The run for this frame, while the sidebar slides or the card moves.
    fn glide_on(
        &self,
        (nth, slide): (u32, SidebarSlide),
        last: Option<Run>,
        before: Option<f32>,
    ) -> Option<Run> {
        let width = self.held_text_width.unwrap_or(self.frame_text_width);
        let count = self.list.item_count();
        let first_row = || {
            let first = self.items.first()?;
            super::pagination::row_ids(first).into_iter().next()
        };
        if self.glide.stopped.get() || count == 0 {
            return None;
        }
        // Rows that came in above, or went, leave the places it knows to others.
        let last = last.filter(|last| count >= last.count && first_row() == last.first_row);
        let turned = last
            .as_ref()
            .is_some_and(|last| last.slide.opening != slide.opening || last.nth != nth);
        // In Flow a chat can get its new width later than the others, so each starts with its own.
        let changed = before.filter(|before| (before - width).abs() > 0.5);
        let mut run = match (last, changed) {
            (Some(last), _) if !turned => Run {
                fresh: false,
                ..last
            },
            // The chat can get its new width a frame or two after the sidebar turned. Until then the
            // rows stay on their old way, as far along it as the sidebar is.
            (Some(last), None) if nth == 0 && last.waited < WAITS_FOR_WIDTH => {
                return Some(Run {
                    fresh: false,
                    waited: last.waited + 1,
                    done: last.along(1.0 - slide.done),
                    ..last
                });
            }
            (Some(last), _) => {
                let shown_width = last.width + (last.old_width - last.width) * (1.0 - last.done);
                self.start_glide((nth, slide), shown_width, width, first_row(), Some(&last))?
            }
            (None, Some(before)) => {
                self.start_glide((nth, slide), before, width, first_row(), None)?
            }
            (None, None) => return None,
        };
        run.count = count;
        run.width = width;
        // The rows' new heights are known in the second frame at the new width: the line being read
        // goes back to its height, and every way is taken anew.
        if let Some(read) = run.read.take_if(|_| !run.fresh)
            && let Some(mark) = self.glide.marks.borrow().get(&read.part)
            && let Some(row) = self.list.bounds_for_item(mark.row)
        {
            let edge = mark.top + if read.bottom { mark.height } else { 0.0 };
            self.list.scroll_by(row.top() + px(edge - read.at));
            run.row_ways.clear();
            run.part_ways.clear();
            run.fresh = true;
        }
        run.done = run.along(slide.done);
        Some(run)
    }

    /// The sidebar just started, or turned round on its way.
    fn start_glide(
        &self,
        (nth, slide): (u32, SidebarSlide),
        old_width: f32,
        width: f32,
        first_row: Option<String>,
        last: Option<&Run>,
    ) -> Option<Run> {
        if last.is_none() && (old_width - width).abs() <= 0.5 {
            return None;
        }
        let view = self.list.viewport_bounds();
        let (card, card_before) = (self.glide.card.get(), self.glide.card_before.get());
        let left = view.left().as_f32() - card_before.map_or(0.0, |card| card.left);
        let natural = left + ((view.size.width.as_f32() - old_width) * 0.5).max(0.0);
        // It stays as it is all the way: rows are measured anew when the list's width changes.
        let reach = card.map_or(0.0, |card| {
            let beside = ((card.pane - width) * 0.5).max(0.0);
            ((card.width - card.pane) * 0.5 - beside).max(0.0).ceil()
        });
        let old_left = last.map_or(natural, |last| last.shown_left);
        let before = self.before_glide(last);
        Some(Run {
            nth,
            slide,
            old_width,
            width,
            reach,
            first_row,
            count: 0,
            old_left,
            old_rows: before.rows,
            old_parts: before.parts,
            fresh: true,
            x_way: None,
            row_ways: HashMap::new(),
            part_ways: HashMap::new(),
            read: before.read,
            done: 0.0,
            shown_left: old_left,
            shown_x: 0.0,
            shown_rows: HashMap::new(),
            shown_parts: HashMap::new(),
            waited: 0,
        })
    }
}

enum What {
    Row {
        glide: Glide,
        index: usize,
        at_right: bool,
    },
    Block {
        index: usize,
        words: bool,
    },
    Named(u64),
    ChatBox(Glide),
}

/// Something drawn some way from where it is laid out. What can be clicked in it goes along.
struct Moved {
    what: What,
    opacity: f32,
    /// What of it shows, when that is not all.
    mask: Option<ContentMask<Pixels>>,
    child: AnyElement,
}

impl Moved {
    /// What is in a row knows it, and where it is drawn. Returns the row around this one.
    fn enter_row(&self, top: f32, shift: f32) -> Option<Option<Placing>> {
        let What::Row { glide, index, .. } = &self.what else {
            return None;
        };
        Some(PLACING.replace(Some(Placing {
            glide: glide.clone(),
            row: *index,
            top,
            shift,
            text: 0,
            fades: false,
        })))
    }

    /// What is in a part goes along with it, and has only the rest of its own way to go. Returns
    /// what is around the part.
    fn enter_part(&self, y: f32, opacity: f32) -> Option<Placing> {
        if !matches!(self.what, What::Block { .. } | What::Named(_)) {
            return None;
        }
        PLACING.with_borrow_mut(|placing| {
            let placing = placing.as_mut()?;
            let outer = placing.clone();
            placing.top += y;
            placing.shift += y;
            placing.fades |= opacity < 1.0;
            Some(outer)
        })
    }

    /// How far it is moved in this frame, how visible it is, and how much of its height shows when
    /// that is not all.
    fn way(&self, bounds: Bounds<Pixels>) -> (f32, f32, f32, Option<f32>) {
        match &self.what {
            What::Row {
                glide,
                index,
                at_right,
            } => glide
                .run
                .borrow_mut()
                .as_mut()
                .map_or((0.0, 0.0, 1.0, None), |run| {
                    let card_left = glide.card.get().map_or(0.0, |card| card.left);
                    let (x, y) = run.row_offset(*index, *at_right, card_left, bounds);
                    (x, y, 1.0, None)
                }),
            What::ChatBox(glide) => {
                let run = glide.run.borrow();
                run.as_ref().map_or((0.0, 0.0, 1.0, None), |run| {
                    let room = ((bounds.size.width.as_f32() - run.width) * 0.5).max(0.0);
                    (run.shown_x.clamp(-room, room), 0.0, 1.0, None)
                })
            }
            What::Block { .. } | What::Named(_) => PLACING.with_borrow(|placing| {
                let Some(placing) = placing else {
                    return (0.0, 0.0, 1.0, None);
                };
                let (part, words) = match &self.what {
                    What::Block { index, words } => ((placing.text, *index), *words),
                    What::Named(name) => ((*name, usize::MAX), false),
                    _ => return (0.0, 0.0, 1.0, None),
                };
                let top = bounds.top().as_f32();
                let mark = Mark {
                    row: placing.row,
                    top: top - placing.top,
                    height: bounds.size.height.as_f32(),
                };
                let mut marks = placing.glide.marks.borrow_mut();
                // Those of rows long gone are only a waste of room.
                if marks.len() > 2000 {
                    marks.clear();
                }
                marks.insert(part, mark);
                let mut run = placing.glide.run.borrow_mut();
                run.as_mut().map_or((0.0, 0.0, 1.0, None), |run| {
                    let (y, opacity, shows) = run.part_offset(part, words, bounds, placing.shift);
                    (0.0, y, if placing.fades { 1.0 } else { opacity }, shows)
                })
            }),
        }
    }
}

impl IntoElement for Moved {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Moved {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
        let outer = self.enter_row(0.0, 0.0);
        let layout = self.child.request_layout(window, cx);
        if let Some(outer) = outer {
            PLACING.set(outer);
        }
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (x, y, opacity, shows) = self.way(bounds);
        self.opacity = opacity;
        // Whole pixels, so letters stay as sharp as at rest.
        let scale = window.scale_factor();
        let snap = |v: f32| (v * scale).round() / scale;
        let (x, y) = (snap(x), snap(y));
        // Only its height: what hangs over at its sides stays.
        self.mask = shows.map(|height| {
            let whole = window.content_mask().bounds;
            ContentMask {
                bounds: Bounds::from_corners(
                    point(whole.left(), whole.top()),
                    point(whole.right(), bounds.top() + px(y + snap(height))),
                ),
            }
        });
        let outer = self
            .enter_row(bounds.top().as_f32() + y, y)
            .or_else(|| self.enter_part(y, opacity).map(Some));
        window.with_element_opacity(Some(opacity), |window| {
            window.with_element_offset(point(px(x), px(y)), |window| {
                window.with_content_mask(self.mask, |window| self.child.prepaint(window, cx))
            })
        });
        if let Some(outer) = outer {
            PLACING.set(outer);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_opacity(Some(self.opacity), |window| {
            window.with_content_mask(self.mask, |window| self.child.paint(window, cx))
        });
    }
}
