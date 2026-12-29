//! `picture` on Linux and Windows: the live view moves, and the overview shows a picture of each
//! chat, terminal and page.
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User: "why on windows it doesn't show the actual panes in overview mode? unlike on mac where it works?" So the overview shows the real panes here too. Only the overview: while islands slide or are dragged the chats stay live, as the user wanted no pictures there (2026-12-28).
//!
//! A chat that was on screen as the overview opened is pictured off its last live frame, without
//! laying anything out. The others are laid out once off screen, at their full size, one a frame,
//! and only once the zoom is all but over, so opening takes no longer for them. Until then, and
//! where a picture fails, an island has its card (card.rs). What a chat says in the overview shows
//! in a new picture a moment later, so it costs nothing while all is quiet, and all pictures go with
//! the first frame at full size.
//!
//! In the overview a picture is about as big as it is shown. So on the way back the focused chat
//! gets a whole one at once, and then, one a frame, the others that stay in view.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_islands_core::{ContentId, TileId};
use gpui::{
    AnyElement, App, Bounds, Context, EntityId, GroupPicture, Hsla, IntoElement as _, PaintedGroup,
    Pixels, Size, StyleRefinement, Styled as _, Subscription, Task, Window, canvas, div, px,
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

struct Picture {
    /// Empty until the frame it is recorded in has.
    drawn: Rc<RefCell<Option<GroupPicture>>>,
    /// The size its chat was laid out for.
    size: Size<Pixels>,
    taken: Instant,
    /// The chat changed since.
    stale: bool,
    trouble: Rc<RefCell<Trouble>>,
}

/// The tries to draw a picture that failed since the last one that did not.
#[derive(Default)]
struct Trouble {
    tries: u32,
    /// What could not be drawn. The states of its chat, such as where a code block is scrolled to,
    /// are kept with it.
    _group: Option<PaintedGroup>,
}

impl Trouble {
    fn came(&mut self, group: PaintedGroup) {
        self.tries += 1;
        self._group = Some(group);
    }
}

impl Picture {
    /// The island has its card then. After the first time it is tried once more, as the graphics
    /// device may only have been on its way back.
    fn failed(&self) -> bool {
        self.trouble.borrow().tries > 1
    }

    fn is_there(&self) -> bool {
        let drawn = self.drawn.borrow();
        drawn.as_ref().is_some_and(GroupPicture::is_current)
    }

    fn is_sharp_at(&self, scale: f32) -> bool {
        let drawn = self.drawn.borrow();
        drawn
            .as_ref()
            .is_some_and(|drawn| drawn.sharp_to() >= scale)
    }
}

/// What changes how chats draw without any of them saying so: Broadcast mode, which hides private
/// text, and the theme.
#[derive(PartialEq)]
struct Looks {
    broadcast: bool,
    ink: Hsla,
    background: Hsla,
}

impl Looks {
    fn now() -> Self {
        Self {
            broadcast: screenshot_mode_on(),
            ink: chrome_ink().into(),
            background: workspace_column_background(),
        }
    }
}

#[derive(Default)]
pub(super) struct Pictures {
    /// What the pictures were taken with.
    looks: Option<Looks>,
    kept: HashMap<ContentId, Picture>,
    /// Those that may not show any more. The states of their chats are kept with them until there
    /// are new ones.
    put_away: Vec<(ContentId, Picture)>,
    /// What was drawn live in the last frame and in this one, and at what size.
    live: HashMap<ContentId, Size<Pixels>>,
    live_now: HashMap<ContentId, Size<Pixels>>,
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

/// Whether laying it out would show something. A terminal is laid out once before it is attached,
/// as only that says how big it is to be.
fn is_worth_drawing(body: &Body, cx: &App) -> bool {
    match body {
        Body::Terminal(pane) => {
            let pane = pane.read(cx);
            !pane.sleeps() && (!pane.waits() || pane.room().is_none())
        }
        body => !body.waits(cx),
    }
}

fn is_worth_showing(body: &Body, cx: &App) -> bool {
    !body.waits(cx) && !matches!(body, Body::Terminal(pane) if pane.read(cx).sleeps())
}

impl Pictures {
    pub(super) fn begin(&mut self, _: bool, _: Option<ContentId>, _: &[Coming]) {
        self.live = std::mem::take(&mut self.live_now);
        let looks = Some(Looks::now());
        if self.looks != looks {
            // Not shown until there are new ones: they could show what is hidden now.
            self.looks = looks;
            self.put_away.extend(self.kept.drain());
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

    /// Returns how soon another frame is due.
    pub(super) fn end(&mut self) -> Option<Duration> {
        if !self.small {
            self.kept.clear();
            self.put_away.clear();
            self.watched.clear();
            self.owed.clear();
        }
        self.due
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
        if look.scale == 1.0 {
            self.live_now.insert(look.id, look.place.size);
            return live(look.body);
        }
        self.small = true;
        self.watch(look.id, look.body, cx);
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
        let shows = picture.is_there() && !picture.failed() && is_worth_showing(look.body, cx);
        if shows {
            self.shown.insert(look.id);
        } else if !record {
            return nothing();
        }
        let (drawn, trouble) = (picture.drawn.clone(), picture.trouble.clone());
        let (id, size, scale, still) = (look.id, look.place.size, look.scale, self.still);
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
                    match window.draw_group(&group, workspace_column_background()) {
                        Ok(picture) => {
                            *drawn.borrow_mut() = Some(picture);
                            trouble.take();
                        }
                        Err(error) => {
                            log::error!("no picture of an island for the overview: {error:#}");
                            trouble.borrow_mut().came(group);
                        }
                    }
                }
                if still
                    && let Some(picture) = drawn.borrow_mut().as_mut()
                    && let Err(error) = picture.reduce_to(scale)
                {
                    log::warn!("a picture of an island stays as big as it is: {error:#}");
                }
            },
            move |bounds, (), window, _| {
                // The card is still over one that has just been taken, but for what was seen all along.
                if (shows || owed)
                    && let Some(picture) = shown.borrow().as_ref()
                    && let Err(error) = window.paint_group_picture(picture, bounds.origin, scale)
                {
                    log::error!("a picture of an island was not shown: {error:#}");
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
                if !wait.is_zero() && !self.owed.contains(&id) {
                    self.due_in(wait);
                    return false;
                }
            }
        }
        if !is_worth_drawing(look.body, cx) {
            return false;
        }
        if self.live.contains_key(&id) {
            self.owed.insert(id);
        }
        if self.live.get(&id).is_some_and(|had| same_size(*had, size))
            && let Some((group, missing)) = window.capture_shown(id.0, &look.body.view())
        {
            let drawn = window.draw_group(&group, workspace_column_background());
            // What the window cut off comes into view now, so that one is drawn whole right after.
            let part = missing > UNDER_THE_BORDER;
            if !part {
                self.owed.remove(&id);
            }
            let picture = self.take(id, size);
            picture.stale = part;
            match drawn {
                Ok(drawn) => {
                    *picture.drawn.borrow_mut() = Some(drawn);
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
        self.take(id, size);
        true
    }

    /// A picture of it is taken now. What it showed before stays until there is a new one.
    fn take(&mut self, id: ContentId, size: Size<Pixels>) -> &mut Picture {
        let before = self.kept.remove(&id);
        let before = before.map(|picture| (picture.drawn, picture.trouble));
        let (drawn, trouble) = before.unwrap_or_default();
        self.kept.entry(id).or_insert(Picture {
            drawn,
            size,
            taken: Instant::now(),
            stale: false,
            trouble,
        })
    }

    fn watch(&mut self, id: ContentId, body: &Body, cx: &mut Context<IslandsStage>) {
        let view = body.id();
        match self.watched.get(&id) {
            Some((at, _)) if *at == view => return,
            // The island shows its session's other view now.
            Some(_) => {
                self.kept.remove(&id);
                self.live.remove(&id);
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
