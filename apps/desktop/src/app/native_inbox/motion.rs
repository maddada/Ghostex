//! The move between the list alone and the list beside an item, there and back. One spring, the one
//! every panel of the app slides on (panel_motion/tween.rs), drives all of it: the edge between the
//! list and the item, the rows, the fades. So a turn on the way goes on from what is on screen.
//!
//! CDXC:Inbox 2026-12-24 DECISION:
//! User, of the full screen Inbox: "when we click on one of the items and we show the cards on the right or a live page on the right please make the transition between the 2 states very smooth". The list and the item move as one, there and back, and a row stays where the eye is.
//!
//! CDXC:Inbox 2026-12-24 WHY:
//! The two lists are different columns, so squeezing one into the other cut every title again on every frame and jumped where one took the other's place. Each list and the item is laid out once, at the size it has at rest; on the way they are only moved, clipped and faded. A row is known by its name in both lists: it starts where the other list last drew it and ends at its own place, with both copies of its title on top of each other.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ghostex_gx_core::InboxRun;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Point, ScrollHandle, SharedString, Styled as _, Window, div,
    point, px, size,
};
use web_time::Instant;

use super::parts::at;
use crate::app::panel_motion::{PanelFrame, PanelMotion};

/// The parts of the way over which the list that comes fades in, the one that goes fades out, and
/// the wide list's rows are cut to the narrow one's titles or grow out of them. A title in both
/// never dims, and the narrow row's time is not on top of the wide row's title.
struct Parts {
    comes: (f32, f32),
    goes: (f32, f32),
    cuts: (f32, f32),
}

const OPENS: Parts = Parts {
    comes: (0.35, 0.7),
    goes: (0.5, 0.85),
    cuts: (0.0, 0.5),
};
const CLOSES: Parts = Parts {
    comes: (0.0, 0.35),
    goes: (0.15, 0.5),
    cuts: (0.4, 1.0),
};

/// Which of the two lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The list that has the page to itself.
    Alone,
    /// The narrow one beside an item.
    Beside,
}

fn between(from: f32, to: f32, at: f32) -> f32 {
    from + (to - from) * at
}

fn over(at: f32, (start, end): (f32, f32)) -> f32 {
    ((at - start) / (end - start)).clamp(0.0, 1.0)
}

/// A row at rest in its list: where its title is from the top of the list's content, and how high
/// the row is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    title: Pixels,
    height: Pixels,
}

/// Where the rows stand, by name.
#[derive(Default)]
struct Places {
    /// Where each list's rows are at rest, as they were last laid out.
    spots: [HashMap<SharedString, Spot>; 2],
    /// Where each list's rows were last drawn, from the top left of its content, which scrolling
    /// moves without drawing the rows again.
    drawn: [HashMap<SharedString, Point<Pixels>>; 2],
    /// Where each row was on screen when this way began.
    from: HashMap<SharedString, Point<Pixels>>,
    /// Where each row of the list that comes ends up, for the copy that goes to follow it there.
    landing: HashMap<SharedString, Point<Pixels>>,
    /// The top left of the content being drawn.
    content: Point<Pixels>,
    /// How far the row before was moved: one the other list does not have goes along with it.
    carry: Point<Pixels>,
    /// The same for a row that is not built, to tell whether it has to be: how far it starts and
    /// how far it ends from its place at rest.
    carry_unbuilt: (Pixels, Pixels),
    /// How far the list that comes was scrolled since its rows were noted in `landing`.
    scrolled: Pixels,
    /// The rows of which the first one found keeps its place on screen, by scrolling the list.
    hold: Vec<SharedString>,
}

/// One frame of the move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SplitFrame {
    /// The item's side: how much of it is on screen and how wide it is laid out.
    pub(super) pane: PanelFrame,
    /// How far this way has come, 0 to 1.
    pub(super) way: f32,
    /// The list that comes or is there.
    pub(super) to: Side,
    pub(super) comes: f32,
    pub(super) goes: f32,
    /// This way begins with this frame.
    pub(super) turned: bool,
}

impl SplitFrame {
    pub(super) fn moving(&self) -> bool {
        self.pane.animating
    }

    /// How far one of the lists shows.
    pub(super) fn shows(&self, side: Side) -> f32 {
        if side == self.to {
            self.comes
        } else {
            self.goes
        }
    }

    /// The list a press goes to. The rows of the one beside an item do nothing once its run is
    /// over, so on the way back it is the other one at once.
    pub(super) fn pressed(&self) -> Side {
        if self.to == Side::Beside && self.comes < self.goes {
            Side::Alone
        } else {
            self.to
        }
    }

    /// How far the item's side still stands out of its place, to the right.
    pub(super) fn aside(&self) -> f32 {
        if self.moving() {
            self.pane.content_extent - self.pane.extent
        } else {
            0.0
        }
    }
}

pub(super) struct SplitMotion {
    pane: PanelMotion,
    to: Side,
    /// How wide a title is beside an item.
    pub(super) title: Pixels,
    /// The item's width on screen, what showed of each list and how far the wide one's rows were
    /// cut, when this way began.
    began: (f32, [f32; 2], f32),
    shown: [f32; 2],
    cut: f32,
    places: Rc<RefCell<Places>>,
    /// The run whose item is on its way out.
    leaving: Option<Rc<InboxRun>>,
}

impl Default for SplitMotion {
    fn default() -> Self {
        Self {
            pane: PanelMotion::default(),
            to: Side::Alone,
            title: px(0.0),
            began: (0.0, [1.0, 0.0], 0.0),
            shown: [1.0, 0.0],
            cut: 0.0,
            places: Rc::default(),
            leaving: None,
        }
    }
}

impl SplitMotion {
    /// The run to draw while its item leaves.
    pub(super) fn leaving(&self) -> Option<&Rc<InboxRun>> {
        self.leaving.as_ref()
    }

    /// Notes what is on screen for the frame about to be drawn. `item` is the item's width beside
    /// the list, `scrolls` are the two lists' own.
    pub(super) fn sample(
        &mut self,
        run: Option<&Rc<InboxRun>>,
        item: f32,
        still: bool,
        scrolls: [&ScrollHandle; 2],
        now: Instant,
    ) -> SplitFrame {
        let open = run.is_some();
        let before = self.pane.frame();
        let to = if open { Side::Beside } else { Side::Alone };
        let turned = to != self.to;
        if turned {
            self.to = to;
            self.began = (before.extent, self.shown, self.cut);
            let mut places = self.places.borrow_mut();
            places.turn(to, scrolls);
        }
        let pane = self.pane.sample(open, item, 0.0, still, now);
        let target = if open { item } else { 0.0 };
        let all = target - self.began.0;
        let way = if !pane.animating || all.abs() < 1.0 {
            1.0
        } else {
            ((pane.extent - self.began.0) / all).clamp(0.0, 1.0)
        };
        let nth = |side: Side| side as usize;
        let (parts, cut) = if open { (OPENS, 1.0) } else { (CLOSES, 0.0) };
        let (comes, goes) = if pane.animating {
            let other = if open { Side::Alone } else { Side::Beside };
            (
                between(self.began.1[nth(to)], 1.0, over(way, parts.comes)),
                between(self.began.1[nth(other)], 0.0, over(way, parts.goes)),
            )
        } else {
            (1.0, 0.0)
        };
        self.cut = between(self.began.2, cut, over(way, parts.cuts));
        self.shown[nth(to)] = comes;
        self.shown[1 - nth(to)] = goes;
        if let Some(run) = run {
            self.leaving = Some(run.clone());
        }
        if !pane.animating {
            if !open {
                self.leaving = None;
            }
            self.places.borrow_mut().rest(to);
        }
        self.places.borrow_mut().start_frame();
        SplitFrame {
            pane,
            way,
            to,
            comes,
            goes,
            turned: turned && pane.animating,
        }
    }

    /// The first of `rows` that the list which comes has keeps its place on screen.
    pub(super) fn hold(&self, rows: Vec<SharedString>) {
        self.places.borrow_mut().hold = rows;
    }

    /// What the rows of one list are drawn with this frame.
    pub(super) fn rows(&self, side: Side, frame: &SplitFrame, scroll: &ScrollHandle) -> Rows {
        Rows {
            places: self.places.clone(),
            side,
            way: frame.moving().then_some(frame.way),
            comes: side == frame.to,
            seen: match side == frame.to {
                true => frame.comes > 0.0,
                false => frame.goes > 0.0,
            },
            cut: (side == Side::Alone && frame.moving()).then_some((self.cut, self.title)),
            scroll: scroll.clone(),
        }
    }
}

impl Places {
    /// The other list comes from here on: what is on screen now is where its rows start.
    fn turn(&mut self, to: Side, scrolls: [&ScrollHandle; 2]) {
        self.from.clear();
        // A row in both lists is where the one that came showed it.
        let order = match to {
            Side::Beside => [Side::Beside, Side::Alone],
            Side::Alone => [Side::Alone, Side::Beside],
        };
        for side in order {
            let scroll = scrolls[side as usize];
            let content = scroll.bounds().origin + scroll.offset();
            let drawn = std::mem::take(&mut self.drawn[side as usize]);
            self.from
                .extend(drawn.into_iter().map(|(name, at)| (name, content + at)));
        }
        self.landing.clear();
        self.hold.clear();
    }

    fn rest(&mut self, on: Side) {
        self.spots[on as usize].clear();
        self.scrolled = px(0.0);
        self.from.clear();
        self.landing.clear();
        self.hold.clear();
    }

    fn start_frame(&mut self) {
        self.drawn.iter_mut().for_each(HashMap::clear);
    }
}

/// What a list's rows are wrapped with.
#[derive(Clone)]
pub(super) struct Rows {
    places: Rc<RefCell<Places>>,
    side: Side,
    /// How far the way has come while the lists move.
    way: Option<f32>,
    /// Whether this is the list that comes.
    comes: bool,
    /// Not before it fades in, nor once it is faded out.
    seen: bool,
    /// How far the wide list's rows are cut, and how wide a title is beside an item.
    cut: Option<(f32, Pixels)>,
    scroll: ScrollHandle,
}

impl Rows {
    /// The whole column in the list's scroll, around its rows.
    pub(super) fn content(&self, child: impl IntoElement) -> AnyElement {
        self.wrap(None, point(px(0.0), px(0.0)), child.into_any_element())
    }

    /// A row or a head called `name` in both lists. `title` is where its title starts and the
    /// middle of its line: the point that lies on top of the other list's copy.
    pub(super) fn row(
        &self,
        name: impl Into<SharedString>,
        title: (f32, f32),
        child: impl IntoElement,
    ) -> AnyElement {
        self.wrap(
            Some(name.into()),
            point(at(title.0), at(title.1)),
            child.into_any_element(),
        )
    }

    /// Empty room in place of a row that is not seen in this frame of the way, so a long list costs
    /// what is seen of it. `usual` is how high such a row is, where that is known before it
    /// was ever laid out.
    pub(super) fn space(
        &self,
        name: SharedString,
        title: (f32, f32),
        usual: Option<f32>,
    ) -> Option<AnyElement> {
        let way = self.way?;
        let height = {
            let mut places = self.places.borrow_mut();
            let places = &mut *places;
            let spot = places.spots[self.side as usize].get(&name).copied();
            let height = spot.map(|spot| spot.height).or(usual.map(at))?;
            if self.seen {
                let view = self.scroll.bounds();
                let rests = view.top() + self.scroll.offset().y + spot?.title;
                let from = places.from.get(&name).map(|from| from.y);
                let lands = (places.landing.get(&name)).map(|lands| lands.y + places.scrolled);
                let (starts, ends) = match (self.comes, from, lands) {
                    (true, Some(from), _) => (from - rests, px(0.0)),
                    (false, Some(from), Some(lands)) => (from - rests, lands - rests),
                    (false, Some(from), None) if places.landing.is_empty() => {
                        (from - rests, from - rests)
                    }
                    _ => places.carry_unbuilt,
                };
                places.carry_unbuilt = (starts, ends);
                let top = rests + starts + (ends - starts) * way - at(title.1);
                let near = at(48.0);
                if top + height > view.top() - near && top < view.bottom() + near {
                    return None;
                }
            }
            height
        };
        let room = div().flex_shrink_0().w_full().h(height);
        Some(self.wrap(
            Some(name),
            point(at(title.0), at(title.1)),
            room.into_any_element(),
        ))
    }

    fn wrap(
        &self,
        name: Option<SharedString>,
        title: Point<Pixels>,
        child: AnyElement,
    ) -> AnyElement {
        Moved {
            rows: self.clone(),
            mask: None,
            name,
            title,
            child,
        }
        .into_any_element()
    }

    /// How far a row that rests at `rests` is moved this frame.
    fn shift(&self, name: &SharedString, rests: Point<Pixels>) -> Point<Pixels> {
        let mut places = self.places.borrow_mut();
        let places = &mut *places;
        let shift = match self.way {
            None => Point::default(),
            Some(way) => {
                let from = places.from.get(name).copied();
                if self.comes {
                    places.landing.insert(name.clone(), rests);
                    if let Some(from) = from
                        && places.hold.contains(name)
                    {
                        places.hold.clear();
                        places.scrolled = self.keep_in_place(from.y, rests.y);
                    }
                    from.map_or(places.carry, |from| (from - rests) * (1.0 - way))
                } else {
                    let scrolled = point(px(0.0), places.scrolled);
                    match (from, places.landing.get(name)) {
                        (Some(from), Some(lands)) => {
                            from + (*lands + scrolled - from) * way - rests
                        }
                        // The first frame of the way: nothing has landed yet.
                        (Some(from), None) if places.landing.is_empty() => from - rests,
                        _ => places.carry,
                    }
                }
            }
        };
        places.carry = shift;
        places.drawn[self.side as usize].insert(name.clone(), rests + shift - places.content);
        shift
    }

    /// Scrolls the list so the row that rests at `rests` does so at `seen`, as far as it can. The
    /// next frame has it. The list that has the page to itself stays as it was left when the row
    /// is in view there. Returns how far it was scrolled.
    fn keep_in_place(&self, seen: Pixels, rests: Pixels) -> Pixels {
        let view = self.scroll.bounds();
        let in_view = rests > view.top() + at(18.0) && rests < view.bottom() - at(18.0);
        if self.side == Side::Alone && in_view {
            return px(0.0);
        }
        let mut offset = self.scroll.offset();
        let before = offset.y;
        offset.y = (offset.y + seen - rests).clamp(-self.scroll.max_offset().y, px(0.0));
        self.scroll.set_offset(offset);
        offset.y - before
    }
}

/// A row on its way, or at rest and only noted.
struct Moved {
    rows: Rows,
    /// What the row is cut to on its way.
    mask: Option<ContentMask<Pixels>>,
    /// `None` for the column around the rows.
    name: Option<SharedString>,
    title: Point<Pixels>,
    child: AnyElement,
}

impl IntoElement for Moved {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Moved {
    type RequestLayoutState = ();
    /// Whether any of it is on screen.
    type PrepaintState = bool;

    fn id(&self) -> Option<gpui::ElementId> {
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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(name) = &self.name else {
            let mut places = self.rows.places.borrow_mut();
            places.content = bounds.origin;
            places.carry = Point::default();
            places.carry_unbuilt = Default::default();
            if self.rows.comes {
                places.scrolled = px(0.0);
            }
            drop(places);
            self.child.prepaint(window, cx);
            return true;
        };
        let rests = bounds.origin + self.title;
        let shift = self.rows.shift(name, rests);
        {
            let mut places = self.rows.places.borrow_mut();
            let spot = Spot {
                title: rests.y - places.content.y,
                height: bounds.size.height,
            };
            places.spots[self.rows.side as usize].insert(name.clone(), spot);
        }
        if self.rows.way.is_some() {
            let drawn = Bounds::new(bounds.origin + shift, bounds.size);
            // Most of a long list is far off screen on every frame of the way.
            if !drawn.intersects(&window.content_mask().bounds) {
                return false;
            }
        }
        self.mask = self.rows.cut.map(|(cut, title)| {
            let row = Bounds::new(bounds.origin + shift, bounds.size);
            let end = rests.x + shift.x + title;
            let width = row.size.width + (end - row.right()) * cut;
            ContentMask {
                bounds: Bounds::new(row.origin, size(width.max(px(0.0)), row.size.height)),
            }
        });
        window.with_content_mask(self.mask.clone(), |window| {
            window.with_element_offset(shift, |window| self.child.prepaint(window, cx))
        });
        true
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        on_screen: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *on_screen {
            window.with_content_mask(self.mask.clone(), |window| self.child.paint(window, cx));
        }
    }
}

/// The names a row or a head goes by in both lists.
pub(super) fn row_name(key: &str) -> SharedString {
    format!("row:{key}").into()
}

pub(super) fn finished_name(project: &str) -> SharedString {
    format!("finished:{project}").into()
}

/// `None` is Urgent.
pub(super) fn head_name(project: Option<&str>) -> SharedString {
    match project {
        Some(project) => format!("head:{project}").into(),
        None => "urgent".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn names(places: &[(&str, f32)]) -> HashMap<SharedString, Point<Pixels>> {
        places
            .iter()
            .map(|(name, y)| (SharedString::from(name.to_string()), point(px(0.0), px(*y))))
            .collect()
    }

    fn a_run() -> Rc<InboxRun> {
        Rc::new(InboxRun::new(&Default::default()))
    }

    struct Way {
        motion: SplitMotion,
        scrolls: [ScrollHandle; 2],
        now: Instant,
    }

    impl Way {
        fn new() -> Self {
            let mut way = Self {
                motion: SplitMotion::default(),
                scrolls: [ScrollHandle::new(), ScrollHandle::new()],
                now: Instant::now(),
            };
            way.frame(None);
            way
        }

        fn frame(&mut self, run: Option<&Rc<InboxRun>>) -> SplitFrame {
            self.now += Duration::from_millis(8);
            let [alone, beside] = &self.scrolls;
            self.motion
                .sample(run, 1000.0, false, [alone, beside], self.now)
        }
    }

    #[test]
    fn opens_and_closes_and_then_nothing_moves() {
        let mut way = Way::new();
        let run = a_run();
        let first = way.frame(Some(&run));
        assert!(first.turned && first.moving());
        // The first frame is what was on screen before the press.
        assert_eq!(
            (first.pane.extent, first.comes, first.goes),
            (0.0, 0.0, 1.0)
        );
        let mut last = first;
        let mut frames = 0;
        while last.moving() {
            let next = way.frame(Some(&run));
            assert!(next.comes >= last.comes && next.goes <= last.goes);
            // A press always finds a list whose rows are there.
            assert!(next.shows(next.pressed()) > 0.0);
            assert!(!next.turned);
            last = next;
            frames += 1;
            assert!(frames < 100, "it never came to rest");
        }
        assert_eq!((last.comes, last.goes, last.aside()), (1.0, 0.0, 0.0));
        assert_eq!(last.pane.extent, 1000.0);
        assert!(way.frame(None).moving());
        assert!(way.motion.leaving().is_some());
        while way.frame(None).moving() {}
        assert!(way.motion.leaving().is_none());
    }

    #[test]
    fn a_turn_on_the_way_goes_on_from_what_is_on_screen() {
        let mut way = Way::new();
        let run = a_run();
        let mut last = way.frame(Some(&run));
        for _ in 0..8 {
            last = way.frame(Some(&run));
        }
        assert!(last.moving() && last.comes > 0.0 && last.goes > 0.0);
        let back = way.frame(None);
        assert!(back.turned);
        assert_eq!(back.pane.extent, last.pane.extent);
        // What came is what goes now, as far as it was there.
        assert_eq!((back.comes, back.goes), (last.goes, last.comes));
    }

    #[test]
    fn the_wide_rows_are_cut_and_grow_back_without_a_jump() {
        let mut way = Way::new();
        let run = a_run();
        let mut last = way.motion.cut;
        let mut step = |way: &mut Way, run: Option<&Rc<InboxRun>>, grows: bool| {
            let moving = way.frame(run).moving();
            let cut = way.motion.cut;
            assert!(if grows { cut >= last } else { cut <= last });
            last = cut;
            moving
        };
        for _ in 0..4 {
            step(&mut way, Some(&run), true);
        }
        assert!(way.motion.cut > 0.0 && way.motion.cut < 1.0);
        while step(&mut way, None, false) {}
        assert_eq!(way.motion.cut, 0.0);
    }

    #[test]
    fn without_motion_it_is_there_at_once() {
        let mut way = Way::new();
        let [alone, beside] = &way.scrolls;
        let frame = way.motion.sample(
            Some(&a_run()),
            1000.0,
            true,
            [alone, beside],
            Instant::now(),
        );
        assert!(!frame.moving() && !frame.turned);
        assert_eq!(frame.pane.extent, 1000.0);
    }

    #[test]
    fn a_row_in_both_lists_starts_where_the_one_that_came_showed_it() {
        let mut places = Places {
            drawn: [names(&[("a", 10.0), ("b", 50.0)]), names(&[("a", 12.0)])],
            ..Default::default()
        };
        let (alone, beside) = (ScrollHandle::new(), ScrollHandle::new());
        places.turn(Side::Alone, [&alone, &beside]);
        assert_eq!(places.from, names(&[("a", 12.0), ("b", 50.0)]));
        assert!(places.drawn.iter().all(HashMap::is_empty));
    }
}
