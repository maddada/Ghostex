//! `picture` on Linux and Windows: the live view moves, and the overview shows a picture of each
//! chat, terminal and page.
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User: "why on windows it doesn't show the actual panes in overview mode? unlike on mac where it works?" So the overview shows the real panes here too. Only the overview: while islands slide or are dragged the chats stay live, as the user wanted no pictures there (2026-12-28).
//!
//! A chat that was on screen as the overview opened is pictured off its last live frame, without
//! laying anything out. The others are laid out once off screen, at their full size, one a frame,
//! and only once the zoom is all but over, so opening takes no longer for them. What a chat says in
//! the overview shows in a new picture a moment later, so it costs nothing while all is quiet.
//!
//! CDXC:Islands 2026-12-30 DECISION:
//! User: "hmm i dont like the pop in for images every time what's best way to make this not happen??? some are loaded some aren't". So the pictures stay when the overview closes, as small as it shows them, and it opens with all of them; what changed since shows in their place a moment later. What leaves the screen is pictured off its last frame. The user also chose (2026-12-30) to have them saved on this computer (picture_files.rs), so the first overview after a start has them too, and web pages that have not run since. Only an island that never had a picture, or whose picture fails, has its card (card.rs).
//!
//! In the overview a picture is about as big as it is shown. So on the way back the focused chat
//! gets a whole one at once, and then, one a frame, the others that stay in view.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_islands_core::{ContentId, TileId};
use gpui::{
    AnyElement, App, Bounds, Context, Corners, EntityId, GroupPicture, Hsla, IntoElement as _,
    PaintedGroup, Pixels, RenderImage, Size, StyleRefinement, Styled as _, Subscription, Task,
    Window, canvas, div, px,
};

use super::bar::BarLook;
use super::body::Body;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::helpers::{chrome_ink, workspace_column_background};
use crate::app::screenshot_mode::screenshot_mode_on;

/// How long a picture stands before what its chat said since is worth another.
const FRESH: Duration = Duration::from_millis(250);
/// How long after a picture could not be drawn it is tried once more.
const ONCE_MORE: Duration = Duration::from_secs(1);
/// How long chats may take to draw what changed: no picture from the time after a new look is kept.
const NEW_LOOK: Duration = Duration::from_secs(1);
/// How far out the zoom is when the chats that were not on screen get their pictures.
const ALL_BUT_OUT: f32 = 0.97;
/// How much of a view its card's border covers, which its picture can do without.
const UNDER_THE_BORDER: Pixels = px(2.0);
/// How big the islands are on the way back when those still in view, but not focused, get sharp ones.
const NEAR: f32 = 0.4;

/// One chat, terminal or page to draw.
pub(super) struct Look<'a> {
    pub(super) id: ContentId,
    pub(super) body: &'a Body,
    /// Where in the window it goes, at the size it is laid out for.
    pub(super) place: Bounds<Pixels>,
    /// How much of that size it is drawn at, from its top left corner; 1 but for the overview.
    pub(super) scale: f32,
    #[allow(dead_code)]
    pub(super) opacity: f32,
    /// See `IslandFrame::resizes`.
    #[allow(dead_code)]
    pub(super) resizes: bool,
}

#[allow(dead_code)]
pub(super) struct Coming {
    pub(super) id: ContentId,
    pub(super) size: Size<Pixels>,
    pub(super) opacity: f32,
    pub(super) keyboard: bool,
}

/// Whether every island of the overview is a picture. Here one is only while `Pictures::has` it.
pub(super) const PICTURED: bool = false;

/// How an island lies on its picture or view when the two differ in size.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stands {
    /// A chat's message box is at its end.
    AtItsEnd,
    /// A terminal's rows start at the top.
    AtItsTop,
    /// A web page starts at the top too, and is as wide as its island.
    AsWide,
}

impl Stands {
    pub(super) fn of(body: &Body, cx: &App) -> Self {
        match body.stands_on_its_end() {
            true => Self::AtItsEnd,
            false if body.is_page(cx) => Self::AsWide,
            false => Self::AtItsTop,
        }
    }
}

/// Images nobody draws any more, for the window to forget (`Pictures::before_the_islands`).
type Gone = Rc<RefCell<Vec<Arc<RenderImage>>>>;

/// A picture from the last time Ghostex ran.
pub(super) struct Saved {
    pub(super) image: Arc<RenderImage>,
    pub(super) size: Size<Pixels>,
    pub(super) sharp_to: f32,
    gone: Gone,
}

impl Drop for Saved {
    fn drop(&mut self) {
        self.gone.borrow_mut().push(self.image.clone());
    }
}

enum Drawn {
    Now {
        picture: GroupPicture,
        /// Its chat asked for a secret, so it is not for the disk.
        private: bool,
    },
    Before(Saved),
}

impl Drawn {
    fn is_there(&self) -> bool {
        match self {
            Self::Now { picture, .. } => picture.is_current(),
            Self::Before(_) => true,
        }
    }

    fn sharp_to(&self) -> f32 {
        match self {
            Self::Now { picture, .. } => picture.sharp_to(),
            Self::Before(saved) => saved.sharp_to,
        }
    }

    fn reduce_to(&mut self, scale: f32) {
        if let Self::Now { picture, .. } = self
            && let Err(error) = picture.reduce_to(scale)
        {
            log::warn!("a picture of an island stays as big as it is: {error:#}");
        }
    }

    /// Shows it in the place of a view of `size` drawn at `scale`, as wide as that.
    fn paint(
        &self,
        place: Bounds<Pixels>,
        (size, scale): (Size<Pixels>, f32),
        stands: Stands,
        window: &mut Window,
    ) {
        let own = match self {
            Self::Now { picture, .. } => picture.size(),
            Self::Before(saved) => saved.size,
        };
        let mut origin = place.origin;
        let mut scale = scale;
        if !same_size(own, size) {
            let height = size.height * scale;
            scale *= size.width / own.width.max(px(1.0));
            if stands == Stands::AtItsEnd {
                origin.y += height - own.height * scale;
            }
        }
        let shown = match self {
            Self::Now { picture, .. } => window.paint_group_picture(picture, origin, scale),
            Self::Before(saved) => {
                let bounds = Bounds::new(origin, own.map(|side| side * scale));
                let image = saved.image.clone();
                window.paint_image(bounds, bounds, Corners::default(), image, 0, false)
            }
        };
        if let Err(error) = shown {
            log::error!("a picture of an island was not shown: {error:#}");
        }
    }
}

struct Picture {
    /// Empty until the frame it is recorded in has.
    drawn: Rc<RefCell<Option<Drawn>>>,
    /// The size its chat was laid out for.
    size: Size<Pixels>,
    stands: Stands,
    taken: Instant,
    /// The chat changed since.
    stale: bool,
    /// The one on the disk is older.
    unsaved: bool,
    trouble: Rc<RefCell<Trouble>>,
}

/// The tries to draw a picture that failed since the last one that did not.
#[derive(Default)]
struct Trouble {
    tries: u32,
    /// What could not be drawn, or was cut off. The states of its chat, such as where a code block is
    /// scrolled to, are kept with it.
    _group: Option<PaintedGroup>,
}

impl Trouble {
    fn came(&mut self, group: PaintedGroup) {
        self.tries += 1;
        self.hold(group);
    }

    fn hold(&mut self, group: PaintedGroup) {
        self._group = Some(group);
    }
}

impl Picture {
    /// Nothing yet, so the island has its card.
    fn to_come(size: Size<Pixels>, stands: Stands) -> Self {
        Self {
            drawn: Rc::default(),
            size,
            stands,
            taken: Instant::now(),
            stale: true,
            unsaved: false,
            trouble: Rc::default(),
        }
    }

    /// The island has its card then. After the first time it is tried once more, as the graphics
    /// device may only have been on its way back.
    fn failed(&self) -> bool {
        self.trouble.borrow().tries > 1
    }

    fn is_there(&self) -> bool {
        self.drawn.borrow().as_ref().is_some_and(Drawn::is_there)
    }

    fn is_saved(&self) -> bool {
        matches!(*self.drawn.borrow(), Some(Drawn::Before(_)))
    }

    fn is_sharp_at(&self, scale: f32) -> bool {
        let drawn = self.drawn.borrow();
        drawn
            .as_ref()
            .is_some_and(|drawn| drawn.sharp_to() >= scale)
    }

    /// The overview closed: it is kept as big as that showed it. What the chat says from now on is
    /// not seen here, so the next overview takes a new one.
    fn rest(&mut self, scale: f32) {
        self.stale = true;
        self.trouble.take();
        if let Some(drawn) = self.drawn.borrow_mut().as_mut() {
            if let Drawn::Now { picture, .. } = drawn {
                picture.forget_states();
            }
            drawn.reduce_to(scale);
        }
    }
}

/// How chats look, which can change without any of them saying so.
#[derive(Clone, PartialEq)]
pub(super) struct Looks {
    pub(super) broadcast: bool,
    pub(super) ink: Hsla,
    pub(super) background: Hsla,
}

impl Looks {
    pub(super) fn now() -> Self {
        Self {
            broadcast: screenshot_mode_on(),
            ink: chrome_ink().into(),
            background: workspace_column_background(),
        }
    }
}

/// A picture that is not on the disk yet; without `file` if it is not for that, or could not be read.
pub(super) struct Unsaved {
    pub(super) id: ContentId,
    pub(super) file: Option<super::picture_files::Shot>,
}

#[derive(Default)]
pub(super) struct Pictures {
    /// What the pictures were taken with.
    looks: Option<Looks>,
    looks_changed: Option<Instant>,
    /// Broadcast mode ended: what is on the disk from before it can be shown again.
    pub(super) read_again: bool,
    kept: HashMap<ContentId, Picture>,
    /// Those that may not show any more. The states of their chats are kept with them until there
    /// are new ones.
    put_away: Vec<(ContentId, Picture)>,
    /// What was drawn live in the last frame and in this one, and at what size.
    live: HashMap<ContentId, Size<Pixels>>,
    live_now: HashMap<ContentId, Size<Pixels>>,
    /// The chats that asked for a secret as they were last drawn, and since when they don't. A
    /// picture may show that a moment longer, as one off the last frame does.
    asked: HashMap<ContentId, Option<Instant>>,
    /// What was on screen as the overview opened, but not whole, so it has to be laid out for its
    /// picture. That does not wait for the zoom, which it is seen in.
    owed: HashSet<ContentId>,
    /// The islands that are pictures in this frame.
    shown: HashSet<ContentId>,
    /// The zoom is all but over and nothing is held.
    still: bool,
    /// The zoom goes back in.
    back: bool,
    /// Whose sharp picture comes before the others' on the way back.
    first: Option<ContentId>,
    /// This frame has laid out the one chat it may for the sake of its picture.
    spent: bool,
    /// The chats are drawn small.
    small: bool,
    /// They were since the pictures were last put to rest.
    opened: bool,
    /// The islands slid in the last frame.
    slid: bool,
    gone: Gone,
    /// Writes the new ones to the disk, one after the other (picture_files.rs).
    pub(super) saving: Option<Task<()>>,
    /// When a picture wants to be taken or replaced.
    due: Option<Duration>,
    /// Draws the strip again although nothing moves (`draw_again_in`).
    pub(super) again: Option<Task<()>>,
    watched: HashMap<ContentId, (EntityId, Subscription)>,
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    let off = a - b;
    off.width.as_f32().abs() < 0.5 && off.height.as_f32().abs() < 0.5
}

/// The view itself, as the strip has it at rest.
fn live(body: &Body) -> AnyElement {
    match body {
        Body::Chat(chat) => GhostexGpuiApp::cached_native_chat(chat.clone()).into_any_element(),
        body => body
            .view()
            .cached(StyleRefinement::default().size_full())
            .into_any_element(),
    }
}

/// Whether it is worth laying out. A terminal is once before it is attached, as only that says how
/// big it is to be, although there is nothing to see of it yet.
fn is_worth_drawing(body: &Body, cx: &App) -> bool {
    match body {
        Body::Terminal(pane) => {
            let pane = pane.read(cx);
            !pane.sleeps() && (!pane.waits() || pane.room().is_none())
        }
        // One that fades in goes on with that only while it is drawn.
        body => !body.waits(cx) || body.arrives(cx),
    }
}

/// It had nothing to show yet as it was last drawn. A terminal is attached before the first it has to
/// show arrives, and a web page runs before it draws. Both say so when that comes.
fn was_blank(body: &Body, cx: &App) -> bool {
    match body {
        Body::Terminal(pane) => pane.read(cx).was_blank(cx),
        Body::Page(pane) => pane.read(cx).was_blank(cx),
        Body::View(pane) => pane.read(cx).was_blank(cx),
        Body::Chat(_) | Body::Failed(_) => false,
    }
}

fn had_no_page(body: &Body, cx: &App) -> bool {
    !matches!(body, Body::Terminal(_)) && was_blank(body, cx)
}

/// Its chat asks for a secret, which is not for the disk however well its field hides it.
fn asks_in_private(body: &Body, cx: &App) -> bool {
    matches!(body, Body::Chat(chat) if chat.read(cx).secret_request_waits())
}

/// The card of a terminal that sleeps says so.
fn sleeps(body: &Body, cx: &App) -> bool {
    matches!(body, Body::Terminal(pane) if pane.read(cx).sleeps())
}

impl Pictures {
    pub(super) fn begin(&mut self, _: bool, _: Option<ContentId>, _: &[Coming]) {
        self.live = std::mem::take(&mut self.live_now);
        let looks = Some(Looks::now());
        if self.looks != looks {
            // Not shown any more: the new ones look as the chats do now. A web page looks after itself,
            // and one that does not run now would have a card until it does.
            let before = std::mem::replace(&mut self.looks, looks);
            let was_broadcast = before.as_ref().is_some_and(|before| before.broadcast);
            let broadcast = screenshot_mode_on();
            self.looks_changed = before.map(|_| Instant::now());
            self.read_again |= was_broadcast && !broadcast;
            let stays = |picture: &Picture| {
                picture.stands == Stands::AsWide && !was_broadcast && !broadcast
            };
            let old = self.kept.extract_if(|_, picture| !stays(picture));
            self.put_away.extend(old);
            self.kept
                .values_mut()
                .for_each(|picture| picture.stale = true);
            self.live.clear();
        }
        let kept = &self.kept;
        self.put_away
            .retain(|(id, _)| !kept.get(id).is_some_and(Picture::is_there));
        self.shown.clear();
        self.still = false;
        self.spent = false;
        self.small = false;
        self.due = None;
    }

    /// How far out this frame is, whether something is held or pinched in it, and whether it is on
    /// the way back to `focused`.
    pub(super) fn zoomed(&mut self, out: f32, held: bool, back: bool, focused: Option<ContentId>) {
        self.still = out >= ALL_BUT_OUT && !held && !back;
        self.back = back;
        self.first = focused.filter(|_| back);
    }

    /// Whether a picture that is too small for this frame is worth drawing again on the way back.
    fn is_wanted_sharp(&self, look: &Look, window: &Window) -> bool {
        if !self.back {
            return false;
        }
        let blurs = |id: ContentId| {
            let picture = self.kept.get(&id);
            picture.is_some_and(|picture| !picture.failed() && !picture.is_sharp_at(1.0))
        };
        if self.first.is_some_and(blurs) {
            return self.first == Some(look.id);
        }
        let size = look.place.size.map(|side| side * look.scale);
        let shown = Bounds::new(look.place.origin, size);
        let view = Bounds::new(Default::default(), window.viewport_size());
        look.scale >= NEAR && view.intersects(&shown) && blurs(look.id)
    }

    /// Before the islands of a frame: what is about to leave the screen, all of it when a slide
    /// begins, is pictured off the last frame, which had it whole. `scale` is what it has in the
    /// overview, and `body` says nothing of an island that closed.
    pub(super) fn before_the_islands<'a>(
        &mut self,
        sliding: bool,
        coming: &[Coming],
        scale: f32,
        body: impl Fn(ContentId) -> Option<&'a Body>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.drop_gone(cx);
        let slid = std::mem::replace(&mut self.slid, sliding);
        if slid || self.opened || !self.is_in_its_look(Instant::now()) {
            return;
        }
        let stays = |id: ContentId| coming.iter().any(|coming| coming.id == id);
        let leaving = self.live.iter().filter(|(id, _)| sliding || !stays(**id));
        let leaving = leaving.map(|(id, size)| (*id, *size)).collect::<Vec<_>>();
        for (id, size) in leaving {
            let shows = |body: &&Body| {
                let blank = body.waits(cx) || body.arrives(cx) || was_blank(body, cx);
                !blank && !sleeps(body, cx) && !body.lacks_its_page(cx)
            };
            let Some(body) = body(id).filter(shows) else {
                continue;
            };
            if self.outlives_a_start(id, body, cx) {
                continue;
            }
            let Some((group, missing)) = window.capture_shown(id.0, &body.view()) else {
                continue;
            };
            if missing > UNDER_THE_BORDER {
                continue;
            }
            match window.draw_group(&group, workspace_column_background()) {
                Ok(drawn) => {
                    let private = self.asked.contains_key(&id) || asks_in_private(body, cx);
                    let picture = self.take(id, size, Stands::of(body, cx));
                    *picture.drawn.borrow_mut() = Some(Drawn::Now {
                        picture: drawn,
                        private,
                    });
                    picture.rest(scale);
                }
                Err(error) => log::error!("no picture of an island that leaves: {error:#}"),
            }
        }
    }

    /// Its web page was started since its picture was taken, and still loads. The picture says more
    /// until that is done.
    fn outlives_a_start(&self, id: ContentId, body: &Body, cx: &App) -> bool {
        let since = match body {
            Body::Page(pane) => pane.read(cx).loads_since(cx),
            Body::View(pane) => pane.read(cx).loads_since(cx),
            Body::Chat(_) | Body::Terminal(_) | Body::Failed(_) => None,
        };
        let picture = self.kept.get(&id).filter(|picture| picture.is_there());
        let before =
            |(picture, since): (&Picture, Instant)| picture.is_saved() || picture.taken < since;
        picture.zip(since).is_some_and(before)
    }

    /// Whether a picture of it may show that its chat asks for a secret. Asked with every draw.
    fn is_private(&mut self, id: ContentId, body: &Body, cx: &App) -> bool {
        if asks_in_private(body, cx) {
            self.asked.insert(id, None);
        } else if let Some(since) = self.asked.get_mut(&id)
            && since.get_or_insert_with(Instant::now).elapsed() > NEW_LOOK
        {
            self.asked.remove(&id);
        }
        self.asked.contains_key(&id)
    }

    fn drop_gone(&self, cx: &mut App) {
        let gone = self.gone.take();
        if !gone.is_empty() {
            // Once no window is being drawn: the one that is would keep its copy.
            cx.defer(move |cx| {
                gone.into_iter()
                    .for_each(|image| cx.drop_image(image, None))
            });
        }
    }

    /// Returns how soon another frame is due. `scale` is what the islands have in the overview.
    pub(super) fn end(&mut self, scale: f32) -> Option<Duration> {
        if self.small {
            self.opened = true;
        } else {
            self.put_away.clear();
            self.watched.clear();
            self.owed.clear();
            if std::mem::take(&mut self.opened) {
                let mut kept = std::mem::take(&mut self.kept);
                kept.retain(|_, picture| {
                    let sure = picture.is_saved() || self.is_in_its_look(picture.taken);
                    picture.is_there() && sure
                });
                self.kept = kept;
                let kept = self.kept.values_mut();
                kept.for_each(|picture| picture.rest(scale));
            }
        }
        self.due
    }

    /// Whether a chat pictured then had surely drawn itself as chats looked by then.
    fn is_in_its_look(&self, taken: Instant) -> bool {
        self.looks_changed
            .is_none_or(|changed| taken < changed || taken - changed > NEW_LOOK)
    }

    /// Lets go of the pictures of what is no island any more.
    pub(super) fn keep(&mut self, islands: &HashSet<ContentId>) {
        self.kept.retain(|id, _| islands.contains(id));
        self.put_away.retain(|(id, _)| islands.contains(id));
        self.asked.retain(|id, _| islands.contains(id));
    }

    /// Classic took the strip's place. No frame of the strip comes to let go of the images.
    pub(super) fn clear(&mut self, cx: &mut App) {
        let gone = self.gone.clone();
        *self = Self {
            gone,
            ..Self::default()
        };
        self.drop_gone(cx);
    }

    /// A picture came from the disk. One taken since is better.
    pub(super) fn came(
        &mut self,
        id: ContentId,
        (image, size, sharp_to): (Arc<RenderImage>, Size<Pixels>, f32),
        stands: Stands,
        looks: &Looks,
    ) {
        let now = self.looks.get_or_insert_with(Looks::now);
        let fits = *now == *looks || stands == Stands::AsWide && !now.broadcast;
        if self.kept.contains_key(&id) || !fits {
            return;
        }
        let saved = Saved {
            image,
            size,
            sharp_to,
            gone: self.gone.clone(),
        };
        let picture = Picture {
            drawn: Rc::new(RefCell::new(Some(Drawn::Before(saved)))),
            size,
            stands,
            taken: Instant::now(),
            stale: true,
            unsaved: false,
            trouble: Rc::default(),
        };
        self.kept.insert(id, picture);
    }

    /// Whether one is newer than what is on the disk. In Broadcast mode what is private is masked in
    /// them, and they go when it ends, so none of those is saved.
    pub(super) fn has_unsaved(&self) -> bool {
        let broadcast = self.looks.as_ref().is_none_or(|looks| looks.broadcast);
        !broadcast && self.kept.values().any(|picture| picture.unsaved)
    }

    /// One that is not on the disk yet, with how its chat looked, for picture_files.rs.
    pub(super) fn next_unsaved(&mut self) -> Option<Unsaved> {
        if !self.has_unsaved() {
            return None;
        }
        let looks = self.looks.clone()?;
        let mut unsaved = self.kept.iter_mut().filter(|(_, picture)| picture.unsaved);
        let (id, picture) = unsaved.next()?;
        picture.unsaved = false;
        let drawn = picture.drawn.borrow();
        let Some(Drawn::Now {
            picture: drawn,
            private: false,
        }) = drawn.as_ref()
        else {
            return Some(Unsaved {
                id: *id,
                file: None,
            });
        };
        let read = drawn.read_back();
        if let Err(error) = &read {
            log::warn!("a picture of an island was not saved: {error:#}");
        }
        let file = read.ok().map(|(sides, pixels)| super::picture_files::Shot {
            sides: [sides.width.0 as u32, sides.height.0 as u32],
            pixels,
            size: drawn.size(),
            sharp_to: drawn.sharp_to(),
            stands: picture.stands,
            looks,
        });
        Some(Unsaved { id: *id, file })
    }

    /// How an island lies that there is a picture but no view of.
    pub(super) fn stands(&self, id: ContentId) -> Option<Stands> {
        let picture = self.kept.get(&id).filter(|picture| picture.is_there())?;
        Some(picture.stands)
    }

    /// How its view lies, or will once it has its page.
    pub(super) fn stands_now(&self, id: ContentId, body: &Body, cx: &App) -> Stands {
        let as_wide = self.stands(id) == Some(Stands::AsWide) && body.lacks_its_page(cx);
        match as_wide {
            true => Stands::AsWide,
            false => Stands::of(body, cx),
        }
    }

    /// The picture of a chat that is still being made.
    pub(super) fn draw_without_view(
        &mut self,
        id: ContentId,
        size: Size<Pixels>,
        scale: f32,
    ) -> Option<AnyElement> {
        let picture = self.kept.get(&id).filter(|picture| picture.is_there())?;
        self.small = true;
        self.shown.insert(id);
        let (drawn, stands) = (picture.drawn.clone(), picture.stands);
        let paint = move |bounds, (), window: &mut Window, _: &mut App| {
            if let Some(drawn) = drawn.borrow().as_ref() {
                drawn.paint(bounds, (size, scale), stands, window);
            }
        };
        let picture = canvas(|_, _, _| (), paint).size_full();
        Some(picture.into_any_element())
    }

    /// Whether this frame has a picture of it.
    pub(super) fn has(&self, id: ContentId) -> bool {
        self.shown.contains(&id)
    }

    pub(super) fn bar(
        &mut self,
        _: TileId,
        _: BarLook,
        _: Size<Pixels>,
        _: f32,
        _: impl FnOnce() -> AnyElement,
    ) -> Option<AnyElement> {
        None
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
        let private = self.is_private(look.id, look.body, cx);
        if look.scale == 1.0 {
            // What waits shows a stand-in, and may have what it waits for by the next frame.
            if !look.body.waits(cx) {
                self.live_now.insert(look.id, look.place.size);
            }
            return live(look.body);
        }
        self.small = true;
        self.watch(look.id, look.body, cx);
        let stands = self.stands_now(look.id, look.body, cx);
        let other = |picture: &Picture| picture.stands != stands;
        if self.kept.get(&look.id).is_some_and(other) {
            // It shows its session's other view now, or a page in the place of files.
            self.kept.remove(&look.id);
        }
        if look.body.arrives(cx)
            && let Some(picture) = self.kept.get_mut(&look.id)
        {
            picture.stale = true;
        }
        let record = self.wants_recording(&look, window, cx);
        // Taken while the zoom is on its way, so it was on screen before.
        let owed = record && !self.still && !self.back;
        let nothing = || div().size_full().into_any_element();
        let Some(picture) = self.kept.get(&look.id) else {
            return nothing();
        };
        // One from before stays also while what it shows now is still being read.
        let shows = picture.is_there() && !picture.failed() && !sleeps(look.body, cx);
        if shows {
            self.shown.insert(look.id);
        } else if !record {
            return nothing();
        }
        let (drawn, trouble) = (picture.drawn.clone(), picture.trouble.clone());
        let (id, size, scale, still) = (look.id, look.place.size, look.scale, self.still);
        let blank = look.body.waits(cx);
        let body = record.then(|| look.body.clone());
        let shown = drawn.clone();
        canvas(
            move |bounds, window, cx| {
                if let Some(body) = body {
                    let whole = Bounds::new(bounds.origin, size);
                    // Drawn into a picture, it takes no input.
                    let typed_in = body.painted_focused(cx);
                    let group = window.record_element(id.0, whole, live(&body), cx);
                    body.set_painted_focused(typed_in, cx);
                    // What it showed before stays, or the card of a page that never drew.
                    let was_blank = drawn.borrow().is_some() && was_blank(&body, cx);
                    if blank || was_blank || had_no_page(&body, cx) {
                        return;
                    }
                    match window.draw_group(&group, workspace_column_background()) {
                        Ok(picture) => {
                            let private = private || asks_in_private(&body, cx);
                            *drawn.borrow_mut() = Some(Drawn::Now { picture, private });
                            trouble.take();
                        }
                        Err(error) => {
                            log::error!("no picture of an island for the overview: {error:#}");
                            trouble.borrow_mut().came(group);
                        }
                    }
                }
                if still && let Some(picture) = drawn.borrow_mut().as_mut() {
                    picture.reduce_to(scale);
                }
            },
            move |bounds, (), window, _| {
                // The card is still over one that has just been taken, but for what was seen all along.
                if (shows || owed)
                    && let Some(picture) = shown.borrow().as_ref()
                {
                    picture.paint(bounds, (size, scale), stands, window);
                }
            },
        )
        .size_full()
        .into_any_element()
    }

    /// Whether this frame has to lay the chat out for a new picture. One of its last live frame is
    /// taken at once.
    fn wants_recording(
        &mut self,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<IslandsStage>,
    ) -> bool {
        let (id, size) = (look.id, look.place.size);
        if let Some(picture) = self.kept.get(&id) {
            if picture.failed() {
                return false;
            }
            // Its pane says so when its page has loaded.
            if self.outlives_a_start(id, look.body, cx) {
                return false;
            }
            // Its page says so when it draws. Until then another try would show no more.
            let tried = !picture.stale && same_size(picture.size, size);
            if tried && had_no_page(look.body, cx) {
                return false;
            }
            if picture.trouble.borrow().tries > 0 {
                let wait = ONCE_MORE.saturating_sub(picture.taken.elapsed());
                if !wait.is_zero() {
                    self.due_in(wait);
                    return false;
                }
            }
            // At rest it is as big as it is shown, which can be more than when it was taken.
            let sharp = !self.still || picture.is_sharp_at(look.scale);
            let wanted = self.is_wanted_sharp(look, window);
            if picture.is_there() && same_size(picture.size, size) && !wanted {
                if !picture.stale && sharp {
                    return false;
                }
                let wait = FRESH.saturating_sub(picture.taken.elapsed());
                // The overview opens over what is live, and the picture of it from before is small.
                let opens = self.live.contains_key(&id);
                if !wait.is_zero() && !self.owed.contains(&id) && !opens {
                    self.due_in(wait);
                    return false;
                }
            }
        }
        let stands = self.stands_now(id, look.body, cx);
        // A view whose page is not run for the overview has only a stand-in for it.
        let stand_in = look.body.lacks_its_page(cx) && self.stands(id).is_some();
        if stand_in || !is_worth_drawing(look.body, cx) {
            return false;
        }
        if self.live.contains_key(&id) {
            self.owed.insert(id);
        }
        if self.live.get(&id).is_some_and(|had| same_size(*had, size))
            && !was_blank(look.body, cx)
            && let Some((group, missing)) = window.capture_shown(id.0, &look.body.view())
        {
            let part = missing > UNDER_THE_BORDER;
            if part && self.still {
                // No zoom brings into view what the window cut off, so a part of it would be all
                // there is. The one from before stays, or the card, until it is drawn whole.
                let picture = self.kept.entry(id);
                let picture = picture.or_insert_with(|| Picture::to_come(size, stands));
                picture.stale = true;
                picture.trouble.borrow_mut().hold(group);
                self.due_in(Duration::ZERO);
                return false;
            }
            let drawn = window.draw_group(&group, workspace_column_background());
            // What the window cut off comes into view now, so that one is drawn whole right after.
            if !part {
                self.owed.remove(&id);
            }
            let private = self.asked.contains_key(&id);
            let picture = self.take(id, size, stands);
            picture.stale = part;
            match drawn {
                Ok(drawn) => {
                    *picture.drawn.borrow_mut() = Some(Drawn::Now {
                        picture: drawn,
                        private,
                    });
                    picture.trouble.take();
                }
                Err(error) => {
                    log::error!("no picture of an island for the overview: {error:#}");
                    picture.trouble.borrow_mut().came(group);
                }
            }
            return false;
        }
        if !self.still && !self.owed.contains(&id) && !self.is_wanted_sharp(look, window) {
            // The strip is drawn again anyway while it moves.
            return false;
        }
        self.due_in(Duration::ZERO);
        if std::mem::replace(&mut self.spent, true) {
            return false;
        }
        self.owed.remove(&id);
        let blank = look.body.waits(cx);
        let before = self.kept.get(&id).map(|picture| picture.taken);
        let before = before.filter(|_| had_no_page(look.body, cx));
        let picture = self.take(id, size, stands);
        (picture.stale, picture.unsaved) = (blank, !blank);
        // Nothing new comes of a page that has not drawn, so what stays is as old as it was.
        picture.taken = before.unwrap_or(picture.taken);
        true
    }

    /// A picture of it is taken now. What it showed before stays until there is a new one.
    fn take(&mut self, id: ContentId, size: Size<Pixels>, stands: Stands) -> &mut Picture {
        let before = self.kept.remove(&id);
        let before = before.map(|picture| (picture.drawn, picture.trouble));
        let (drawn, trouble) = before.unwrap_or_default();
        self.kept.entry(id).or_insert(Picture {
            drawn,
            size,
            stands,
            taken: Instant::now(),
            stale: false,
            unsaved: true,
            trouble,
        })
    }

    fn watch(&mut self, id: ContentId, body: &Body, cx: &mut Context<IslandsStage>) {
        let view = body.id();
        match self.watched.get(&id) {
            Some((at, _)) if *at == view => return,
            // The island shows its session's other view now.
            Some(_) => {
                self.live.remove(&id);
                if let Some(picture) = self.kept.get_mut(&id) {
                    picture.stale = true;
                }
            }
            None => {}
        }
        // One of another lane, which was not in view when the zoom began.
        if !self.back {
            body.set_pictured(true, cx);
        }
        let watch = body.watch(cx, move |stage, cx| {
            let mut pictures = stage.pictures.borrow_mut();
            let mut wait = Duration::ZERO;
            if let Some(picture) = pictures.kept.get_mut(&id) {
                picture.stale = true;
                wait = FRESH.saturating_sub(picture.taken.elapsed());
            }
            let small = pictures.small;
            drop(pictures);
            if small {
                stage.draw_again_in(wait, cx);
            }
        });
        self.watched.insert(id, (view, watch));
    }
}
