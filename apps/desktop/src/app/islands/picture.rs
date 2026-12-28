//! How an island's chat or terminal gets on screen: the live view at rest, a picture of it while the
//! strip slides.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! A chat that moves is laid out and painted again on every frame (a cached view is drawn again when
//! its bounds change), about 6 ms for the three on screen where a frame at 120 Hz has 8. So a chat
//! is pictured off the last frame it was live in and the picture slides instead. A chat that comes
//! into view on the way, gets another size or says something new is live for one frame, one chat a
//! frame, and pictured again from the next: a drag gives all chats on screen another size at once,
//! and laying out several in one frame takes longer than the frame has. Until its turn comes a chat
//! shows the picture it has, whatever its size. At rest the pictures turn live one a frame too, which
//! nobody can see, as they hold the same pixels.
//!
//! A chat that had the keyboard in its last live frame keeps it as a picture. One that gets it on the
//! way is live for a frame first, for input methods, and until then letters reach it through the
//! window's root (doorstep.rs), or they would be lost.
//!
//! In the overview every chat is a picture, drawn smaller: elements have no scale, and a chat that is
//! not on screen has no last frame to picture, so those are laid out once off screen, at their full
//! size, one a frame. What a chat says there shows in a new picture a moment later, so the overview
//! costs nothing while all is quiet.
//!
//! All of it goes for a terminal too, which draws every cell it shows.
//!
//! Only on macOS does the engine keep a picture as a texture, which can be drawn smaller and
//! translucent. On Linux and Windows it draws again what the chat last painted, without laying it out,
//! so there a picture stands in for a chat at its full size alone: the overview shows the islands
//! without what they hold, and one that fades is live. A web page is always live there: it is drawn
//! from a texture that its browser soon replaces.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_islands_core::{ContentId, TileId};
use gpui::{
    AnyElement, AnyView, Bounds, Context, EntityId, GroupPlacement, IntoElement, PaintedGroup,
    ParentElement as _, Pixels, Point, Size, Styled as _, Subscription, Task, Window, canvas, div,
    pictured, point,
};

use super::bar::BarLook;
use super::bar_picture::BarPictures;
use super::body::Body;
use super::doorstep::doorstep;
use super::stage::IslandsStage;

/// What the strip may take in a frame that lays out a chat for one to do so in every frame.
const QUICK: Duration = Duration::from_millis(3);
/// Where it takes longer, how many times as long the chats keep their pictures until the next.
const REST: u32 = 5;
const REST_MOST: Duration = Duration::from_millis(150);
/// How long a picture stands before what its chat said since is worth a live frame.
const FRESH: Duration = Duration::from_millis(100);
/// The same for a chat in the overview, where it is worth another picture.
const FRESH_SMALL: Duration = Duration::from_millis(250);

/// Whether the overview has pictures of what the islands show.
pub(super) const PICTURED: bool = cfg!(target_os = "macos");

struct Picture {
    /// Empty until the frame it is recorded in has.
    group: Rc<RefCell<Option<PaintedGroup>>>,
    /// Where in the window the chat was when it was taken.
    place: Bounds<Pixels>,
    taken: Instant,
    /// The chat changed since.
    stale: bool,
}

impl Picture {
    /// Whether it still shows what the chat drew. On Linux and Windows it reads the images in it
    /// from where the window keeps them, and once one is let go another can take its place, also
    /// one of another chat.
    fn is_whole(&self) -> bool {
        static TRY_HOLD: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TRY_HOLD").is_some());
        if *TRY_HOLD { return true; }
        self.group
            .borrow()
            .as_ref()
            .is_none_or(PaintedGroup::is_whole)
    }
}

/// Who is listened to for changes of a picture's chat.
struct Watched {
    view: EntityId,
    message_box: Option<EntityId>,
    _watch: Subscription,
}

/// One chat or terminal to draw.
pub(super) struct Look<'a> {
    pub(super) id: ContentId,
    pub(super) body: &'a Body,
    /// Where in the window it goes, at the size it is laid out for.
    pub(super) place: Bounds<Pixels>,
    /// How much of that size it is drawn at, from its top left corner; 1 but for the overview.
    pub(super) scale: f32,
    pub(super) opacity: f32,
}

/// A chat the frame shows, before anything of it is drawn.
pub(super) struct Coming {
    pub(super) id: ContentId,
    /// What it is laid out for.
    pub(super) size: Size<Pixels>,
    pub(super) opacity: f32,
    /// It got the keyboard and has not been drawn live since.
    pub(super) keyboard: bool,
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    let off = a - b;
    off.width.as_f32().abs() < 0.5 && off.height.as_f32().abs() < 0.5
}

impl Look<'_> {
    fn small(&self) -> bool {
        self.scale != 1.0
    }
}

/// Shows a picture from this corner, at this much of its size.
pub(super) fn paint_shrunk(
    group: &PaintedGroup,
    origin: Point<Pixels>,
    scale: f32,
    window: &mut Window,
) {
    let clip = window.content_mask().bounds;
    let place = GroupPlacement {
        origin,
        scale,
        opacity: 1.0,
        clip,
        corner_radii: Default::default(),
    };
    window.paint_group(group, place);
}

enum How {
    Live,
    Picture,
    /// Not in this frame, for a frame or two at the edge it comes in from.
    Later,
}

#[derive(Default)]
pub(super) struct Pictures {
    sliding: bool,
    /// The window's scale factor in the last frame, and whether this one has another (zooming, or
    /// another display). Nothing from before fits then, so every chat is laid out once.
    factor: f32,
    rescaled: bool,
    kept: HashMap<ContentId, Picture>,
    /// The pictures of chats that are live again. Held until those have been drawn, because a
    /// picture also holds its chat's scroll position and the like.
    leaving: Vec<Picture>,
    /// The chats drawn live in the last frame and in this one, and where.
    live: HashMap<ContentId, Bounds<Pixels>>,
    live_now: HashMap<ContentId, Bounds<Pixels>>,
    seen: HashSet<ContentId>,
    /// The one chat this frame may lay out (`whose_turn`).
    turn: Option<ContentId>,
    /// When the last one had its turn, and how long the strip took in that frame.
    last_turn: Option<(Instant, Duration)>,
    focused: Option<ContentId>,
    /// In the overview, this frame has drawn the one chat it may for the sake of its picture.
    spent: bool,
    /// The chats are drawn small.
    small: bool,
    /// When a picture wants to be replaced.
    due: Option<Duration>,
    /// Draws the strip again although nothing moves (`draw_again_in`).
    again: Option<Task<()>>,
    watched: HashMap<ContentId, Watched>,
    /// The live chats that changed since they were last drawn. A picture of one is taken off that
    /// frame, so it is stale from the start.
    changed: HashSet<ContentId>,
    bars: BarPictures,
}

impl Pictures {
    pub(super) fn begin(
        &mut self,
        sliding: bool,
        focused: Option<ContentId>,
        chats: &[Coming],
        factor: f32,
    ) {
        self.sliding = sliding;
        self.leaving.clear();
        self.rescaled = std::mem::replace(&mut self.factor, factor) != factor;
        static TRY_RESCALE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TRY_RESCALE").is_some());
        if *TRY_RESCALE { self.rescaled = false; }
        if self.rescaled {
            self.leaving
                .extend(self.kept.drain().map(|(_, picture)| picture));
            self.bars.drop_all();
        }
        self.live = std::mem::take(&mut self.live_now);
        self.turn = self.whose_turn(focused, chats);
        if self.turn.is_some() {
            self.last_turn = Some((Instant::now(), Duration::ZERO));
        }
        self.focused = focused;
        self.seen.clear();
        self.spent = false;
        self.small = false;
        self.due = None;
        self.bars.begin();
    }

    /// The chat that needs to be laid out most: one there is nothing to show of yet or that got the
    /// keyboard, then one that got another size, then the focused one once all rests, then the one
    /// with the oldest picture. In the frame the focus moves in, the sidebar and more of the window
    /// are drawn anew, so whoever has something to show waits for the next.
    fn whose_turn(&self, focused: Option<ContentId>, chats: &[Coming]) -> Option<ContentId> {
        let busy = self.sliding && focused != self.focused;
        let waiting = chats.iter().filter_map(|chat| {
            let last = self.live.get(&chat.id);
            if busy && (last.is_some() || self.kept.contains_key(&chat.id)) {
                return None;
            }
            let (need, age) = if chat.keyboard && last.is_none() && chat.opacity == 1.0 {
                (3, Duration::ZERO)
            } else if let Some(picture) = self.kept.get(&chat.id) {
                let age = picture.taken.elapsed();
                let need = match same_size(picture.place.size, chat.size) {
                    // It stays a picture until it is whole.
                    _ if !self.sliding && chat.opacity < 1.0 => return None,
                    false => 2,
                    true if !self.sliding => (focused == Some(chat.id)) as u8,
                    true if picture.stale && age >= FRESH => 0,
                    true => return None,
                };
                (need, age)
            } else if !self.sliding {
                // Live whoever's turn it is.
                return None;
            } else {
                match last {
                    Some(place) if same_size(place.size, chat.size) => return None,
                    Some(_) => (2, Duration::ZERO),
                    None => (3, Duration::ZERO),
                }
            };
            Some((need, age, chat.id))
        });
        let (need, _, id) = waiting.max()?;
        (need == 3 || self.turn_in().is_zero()).then_some(id)
    }

    /// How long the chats that have something to show keep it for now.
    ///
    /// CDXC:Islands 2026-12-28 WHY:
    /// A gap in hand gives the chats another size with every step. Where laying one out takes longer
    /// than a frame has, one in every frame would drop them all, and the gap would trail behind the
    /// pointer. So there the text wraps anew a few times a second and the edges stay smooth.
    fn turn_in(&self) -> Duration {
        static TRY_OFTEN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TRY_OFTEN").is_some());
        match self.last_turn {
            Some((at, took)) if self.sliding && !*TRY_OFTEN && took > QUICK => {
                let rest = (took * REST).min(REST_MOST);
                rest.saturating_sub(at.elapsed())
            }
            _ => Duration::ZERO,
        }
    }

    /// The strip took this long to lay out and paint in the frame just drawn.
    pub(super) fn drawn_in(&mut self, took: Duration) {
        if let (Some(_), Some(last)) = (self.turn, &mut self.last_turn) {
            last.1 = took;
        }
    }

    /// Whether there is a picture of it.
    pub(super) fn has(&self, id: ContentId) -> bool {
        self.kept.contains_key(&id)
    }

    /// See `BarPictures::draw`.
    pub(super) fn bar(
        &mut self,
        id: TileId,
        look: BarLook,
        size: Size<Pixels>,
        scale: f32,
        bar: impl FnOnce() -> AnyElement,
    ) -> Option<AnyElement> {
        if !PICTURED {
            return None;
        }
        self.bars.draw(id, look, size, scale, bar)
    }

    /// Returns how soon another frame is due: at once while a chat that rests is still a picture.
    pub(super) fn end(&mut self) -> Option<Duration> {
        if self.sliding {
            return self.due;
        }
        self.bars.drop_all();
        let seen = &self.seen;
        self.kept.retain(|id, _| seen.contains(id));
        self.watched.retain(|id, _| seen.contains(id));
        self.changed.retain(|id| seen.contains(id));
        (!self.kept.is_empty()).then_some(Duration::ZERO)
    }

    fn due_in(&mut self, wait: Duration) {
        self.due = Some(self.due.map_or(wait, |due| due.min(wait)));
    }

    pub(super) fn draw(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<IslandsStage>,
    ) -> AnyElement {
        let Look {
            id,
            body,
            place,
            scale: shrunk,
            ..
        } = look;
        if !PICTURED && look.small() {
            return div().size_full().into_any_element();
        }
        self.small |= look.small();
        self.seen.insert(id);
        self.watch(id, body, cx);
        if body.arrives(cx)
            && let Some(picture) = self.kept.get_mut(&id)
        {
            picture.stale = true;
        }
        let view = body.view();
        static TRY_LIVE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TRY_LIVE").is_some());
        let live = !PICTURED && (look.opacity < 1.0 || body.is_page(cx) || *TRY_LIVE);
        let how = match live {
            true => How::Live,
            false => self.how(&look, window, &view),
        };
        match how {
            How::Live => {
                self.leaving.extend(self.kept.remove(&id));
                self.changed.remove(&id);
                self.live_now.insert(id, place);
                return body.host(pictured(view).into_any_element());
            }
            How::Later => {
                return div()
                    .children(doorstep(body, window, cx))
                    .into_any_element();
            }
            How::Picture => {}
        }
        let picture = &self.kept[&id];
        let group = picture.group.clone();
        let record = group.borrow().is_none().then(|| view.clone());
        let recorded = (group.clone(), body.clone(), cx.entity());
        // One of another size is centred like the text in it, with its message box where the chat's
        // is. A terminal stands at the top left, where its live view has it too until all rests.
        let had = picture.place.size;
        let off = if shrunk != 1.0 || !body.stands_on_its_end() || same_size(had, place.size) {
            Point::default()
        } else {
            let room = place.size - had;
            point(room.width * 0.5, room.height)
        };
        let shown = canvas(
            move |bounds, window, cx| {
                if let Some(view) = record {
                    let element = pictured(view).into_any_element();
                    let whole = Bounds::new(bounds.origin, place.size);
                    let (group, body, stage) = recorded;
                    // Drawn into a picture, it takes no input.
                    let typed_in = body.painted_focused(cx);
                    *group.borrow_mut() = Some(window.record_element(id.0, whole, element, cx));
                    body.set_painted_focused(typed_in, cx);
                    if body.arrives(cx) {
                        cx.notify(stage.entity_id());
                    }
                }
            },
            move |bounds, (), window, _| {
                if let Some(group) = group.borrow().as_ref() {
                    paint_shrunk(group, bounds.origin + off, shrunk, window);
                }
            },
        );
        let scale = window.scale_factor();
        let snap = |at: Point<Pixels>| at.map(|v| (v * scale).round() / scale);
        let by = snap(place.origin + off) - snap(picture.place.origin);
        let both = div()
            .size_full()
            .relative()
            .child(shown.absolute().inset_0())
            .children(doorstep(body, window, cx))
            .child(pictured(view).parked(true));
        if shrunk != 1.0 {
            // Its moving parts are in the picture or not at all.
            return both.into_any_element();
        }
        body.host_picture(by, both.into_any_element())
    }

    /// How this frame shows the chat. For `How::Picture` it has one now.
    fn how(&mut self, look: &Look, window: &mut Window, view: &AnyView) -> How {
        if self.rescaled || (self.turn == Some(look.id) && !look.small()) {
            if look.opacity == 1.0 && !look.small() {
                return How::Live;
            }
            // What fades in or out is never whole on screen, so it has to be drawn for its picture.
            self.keep(look.id, look.place, None);
            return How::Picture;
        }
        if look.small() {
            return self.how_small(look, window, view);
        }
        if let Some(picture) = self.kept.get(&look.id) {
            static TRY_SWAP: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TRY_SWAP").is_some());
            thread_local! { static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }
            if *TRY_SWAP && self.sliding && LAST.get().is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
                LAST.set(Some(Instant::now()));
                let gone = picture.group.borrow().as_ref().map_or(0, |g| g.try_swap());
                eprintln!("TRY_SWAP {} images of {:?} taken away, whole now: {}", gone, look.id, picture.group.borrow().as_ref().is_none_or(PaintedGroup::is_whole));
            }
            if !picture.is_whole() {
                return How::Live;
            }
            let fits = same_size(picture.place.size, look.place.size);
            if self.sliding && !fits {
                self.due_in(self.turn_in());
            } else if self.sliding && picture.stale {
                let fresh = FRESH.saturating_sub(picture.taken.elapsed());
                self.due_in(fresh.max(self.turn_in()));
            }
            return How::Picture;
        }
        if !self.sliding {
            return How::Live;
        }
        let Some(place) = self.live.get(&look.id).copied() else {
            self.due_in(Duration::ZERO);
            return How::Later;
        };
        let group = window.capture_view(look.id.0, view);
        if group.is_some() {
            self.keep(look.id, place, group);
        } else if look.opacity < 1.0 {
            self.keep(look.id, look.place, None);
        } else {
            return How::Live;
        }
        How::Picture
    }

    /// The same in the overview, where nothing is live.
    fn how_small(&mut self, look: &Look, window: &mut Window, view: &AnyView) -> How {
        let same_size = |at: &Bounds<Pixels>| same_size(at.size, look.place.size);
        let kept = self.kept.get(&look.id);
        if let Some(picture) = kept {
            let wait = FRESH_SMALL.saturating_sub(picture.taken.elapsed());
            let fresh = !picture.stale || !wait.is_zero();
            if fresh && picture.is_whole() && same_size(&picture.place) {
                if picture.stale {
                    self.due_in(wait);
                }
                return How::Picture;
            }
        }
        let (known, last) = (kept.is_some(), self.live.get(&look.id).copied());
        if let Some(place) = last.filter(same_size)
            && let Some(group) = window.capture_view(look.id.0, view)
        {
            self.keep(look.id, place, Some(group));
        } else if std::mem::replace(&mut self.spent, true) {
            self.due_in(Duration::ZERO);
            return if known { How::Picture } else { How::Later };
        } else {
            self.keep(look.id, look.place, None);
        }
        How::Picture
    }

    /// Without a `group` the frame being drawn records it.
    fn keep(&mut self, id: ContentId, place: Bounds<Pixels>, group: Option<PaintedGroup>) {
        let changed = self.changed.remove(&id);
        let stale = changed && group.is_some();
        if stale {
            self.due_in(if self.small { FRESH_SMALL } else { FRESH });
        }
        let picture = Picture {
            group: Rc::new(RefCell::new(group)),
            place,
            taken: Instant::now(),
            stale,
        };
        self.leaving.extend(self.kept.insert(id, picture));
    }

    fn watch(&mut self, id: ContentId, body: &Body, cx: &mut Context<IslandsStage>) {
        let (view, message_box) = (body.id(), body.message_box(cx));
        match self.watched.get(&id) {
            Some(now) if now.view == view && now.message_box == message_box => return,
            // Its message box is made when it is first drawn.
            Some(now) if now.view == view => {}
            // The island shows its session's other view now.
            Some(_) => {
                self.leaving.extend(self.kept.remove(&id));
                self.live.remove(&id);
            }
            None => {}
        }
        let watch = body.watch(cx, move |stage, cx| {
            let mut pictures = stage.pictures.borrow_mut();
            let Pictures { small, sliding, .. } = *pictures;
            let Some(picture) = pictures.kept.get_mut(&id) else {
                pictures.changed.insert(id);
                return;
            };
            picture.stale = true;
            let whole = picture.is_whole();
            let fresh = if small { FRESH_SMALL } else { FRESH };
            let wait = fresh.saturating_sub(picture.taken.elapsed());
            drop(pictures);
            // Nothing may move for a while with an island or a gap in hand.
            if !whole {
                cx.notify();
            } else if small || sliding {
                stage.draw_again_in(wait, cx);
            }
        });
        let watched = Watched {
            view,
            message_box,
            _watch: watch,
        };
        self.watched.insert(id, watched);
    }
}

impl IslandsStage {
    /// Unless it will be sooner already.
    pub(super) fn draw_again_in(&self, wait: Duration, cx: &mut Context<Self>) {
        let mut pictures = self.pictures.borrow_mut();
        if pictures.again.is_some() {
            return;
        }
        let timer = cx.background_executor().timer(wait);
        pictures.again = Some(cx.spawn(async move |stage, cx| {
            timer.await;
            let _ = stage.update(cx, |stage, cx| {
                stage.pictures.borrow_mut().again = None;
                cx.notify();
            });
        }));
    }
}
