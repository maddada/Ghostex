//! How Catch up's window looks and moves: the Live pages' blurred theme picture behind everything,
//! the current item as the top card of a deck, and a Live page that comes up as a card like any
//! other and then grows until it fills the room beside the list.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, on the look of Catch up, picked "Cards", "Beside the list" and "Like today" (Q2671, Q2684, Q2685): "need to see how live page would be shown please i think we can switch to it's card then have it expand to be bigger in a very nice animation", "add button to expand it to whole window tho". The current item is one card on the window's background; a Live page's card grows beside the list, and its button lets it take the list's room too.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User (W1068): "when I click on a live page, you show me the smaller version and then show it expanding every time. This is wrong. If I just click on it, we should just show it expanded at once. We only show the smaller version and then have it expand when I'm looking at cards, and then I switch to a live page". So a page grows out of its card only when Catch up goes on to it from a card that is not a page. Clicked in a list, opened with nothing on screen, or after another page, its card has its full size from the first frame, with its title in it until the page is there.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, of the line under the card that named the next item: "pls no need for this text i just like the cards effect to make it look like you're going thro a deck of cards but i dont like seeing anything about next one, even on mobile one pls". The cards behind the current one are blank and say nothing about what comes next.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User: "this loading here will kill me please think your hardest about how to shave the time to nothing so the inbox flow is SUPER smooth", then picked "Keep the next two pages open" (W96). A page is there with its card: the Inbox's Catch up opens the next ones out of sight (native_inbox/run/pages_ahead.rs), and a page that was not opened ahead shows as soon as its text can be read, with its pictures coming in after it. So a card no longer waits for a page that is ready, which it did for half a second to be seen as a card first.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! On the desktop a page is a native view: GPUI can't clip or fade it, and laying it out again for every size on the way would make its text jump. So it is laid out once at its final size just outside the window (a hidden view is one Chromium may stop drawing), the card grows over a picture of it, and the page takes the picture's place when the card stands still. The web build's page is a frame the browser clips, so there the page itself is in the card from the start.

use super::low_room::{FadeInto, ReadOn};
use super::size::PanelSize;
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::element::{CefSurface, decode_page_picture};
use crate::app::helpers::{LivePageGlass, PageBackdrop, layer_over};
#[cfg(not(ghostex_web))]
use crate::app::window::visual_page_modal::{
    in_window_look_script, in_window_picture_script, page_zoom_factor,
};
use gpui::{Bounds, Corners, Hsla, Pixels, RenderImage, Window, point, size};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// Answers once the page asked for is laid out with its fonts and pictures (or a second passed):
/// "other" from the page the browser showed before it, "failed" from the browser's own page for one
/// that did not open and from an address that has no page.
#[cfg(not(ghostex_web))]
pub(crate) const PAGE_LAID_OUT_SCRIPT: &str = r#"(async () => {
  if (location.protocol === 'chrome-error:') return 'failed';
  if (location.href.split('#')[0] !== __URL__) return 'other';
  if ((performance.getEntriesByType('navigation')[0] || {}).responseStatus >= 400) return 'failed';
  const late = new Promise((done) => setTimeout(done, 1000));
  const loaded = (async () => {
    if (document.readyState !== 'complete') await new Promise((done) => addEventListener('load', done, { once: true }));
    if (document.fonts) await document.fonts.ready;
    await Promise.all(Array.from(document.images, (img) => (img.complete ? null : img.decode().catch(() => null))));
    await new Promise((done) => setTimeout(done, 60));
  })();
  await Promise.race([loaded, late]);
  return 'ready';
})()"#;

/// Answers once the page asked for was parsed and drawn, so its text can be read. Its pictures and
/// films may still be on their way, and one that a script holds up is shown as far as it is.
#[cfg(not(ghostex_web))]
const PAGE_READABLE_SCRIPT: &str = r#"(async () => {
  if (location.protocol === 'chrome-error:') return 'failed';
  if (location.href.split('#')[0] !== __URL__) return 'other';
  if ((performance.getEntriesByType('navigation')[0] || {}).responseStatus >= 400) return 'failed';
  const late = new Promise((done) => setTimeout(done, 1000));
  const readable = (async () => {
    if (document.readyState === 'loading') await new Promise((done) => document.addEventListener('DOMContentLoaded', done, { once: true }));
    const drawn = () => performance.getEntriesByName('first-contentful-paint').length;
    if (!drawn()) await Promise.race([
      new Promise((done) => new PerformanceObserver(() => { if (drawn()) done(); }).observe({ type: 'paint', buffered: true })),
      new Promise((done) => setTimeout(done, 400)),
    ]);
  })();
  await Promise.race([readable, late]);
  return 'ready';
})()"#;

/// The theme's picture is looked at again this often while Catch up is open.
const GLASS_CHECK_EVERY: Duration = Duration::from_secs(1);

pub(crate) use super::page_background;

/// A card's width, its corners, and how far each card behind it shows.
pub(crate) const CARD_WIDTH: f32 = 640.0;
const CARD_RADIUS: f32 = 16.0;
const PEEK: f32 = 14.0;
/// A Live page's card before it grows.
const PAGE_CARD_HEIGHT: f32 = 380.0;
/// The line at the top of a Live page's card, and the notice under it.
const PAGE_HEAD: f32 = 38.0;
const PAGE_NOTICE: f32 = 48.0;
/// How far the page stays inside its card, whose round corners a native view can't follow. The
/// page paints the card's own background, so the edge between them never shows.
const PAGE_SIDE: f32 = 2.0;
const PAGE_FOOT: f32 = 7.0;

/// How long a card is on screen before it can be answered.
const SETTLE: Duration = Duration::from_millis(400);
const ARRIVE: Duration = Duration::from_millis(280);
const LEAVE: Duration = Duration::from_millis(220);
const GROW: Duration = Duration::from_millis(520);
/// A page that takes longer than this says that it is opening, and on the web a card waits at most
/// this long for its page.
const CARD_SEEN_FOR: Duration = Duration::from_millis(480);
const PAGE_WAIT: Duration = Duration::from_millis(2600);
/// A page that has not answered by then is shown as it is.
#[cfg(not(ghostex_web))]
const PAGE_GIVEN_UP: Duration = Duration::from_secs(10);
/// A page whose card came at full size comes in over its title this fast.
const PAGE_SHOWS: Duration = Duration::from_millis(160);
/// How long the page's picture stays under the page once its card stands still, while the browser
/// view comes in over it. Longer, and it would show through what the page's own box leaves free.
const STILL_STAYS: Duration = Duration::from_millis(400);
/// How long a page that was given another size may take to say that it drew itself there.
pub(crate) const RESIZE_WAIT: Duration = Duration::from_millis(600);

/// How far a movement begun at `start` has come, eased out.
fn progress(start: Option<Instant>, length: Duration) -> f32 {
    let Some(start) = start else {
        return 1.0;
    };
    let t = (start.elapsed().as_secs_f32() / length.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

pub(super) fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// What a page's card keeps around its page once it has its full size.
///
/// CDXC:Inbox 2026-12-28 DECISION:
/// User, of a Live page in the Inbox's Catch up: "maximise the height of the embedded live pages ... they're squished now from top/bottom i dont like this", then on the page "Catch up: more height for the page" picked "One row for everything" and "Submit joins the row" (Q3482, Q3483). So there the page reaches from the top row to the row of buttons and from the list to the window's edge, without a head, a gap or round corners of its own, and ⤢ gives it the whole window (native_inbox/run/full_page.rs) in place of the list's room. A chat's Catch up keeps its card and its button of 2026-12-24.
struct Edges {
    /// Left of the card: beside the list, and without one.
    left: (f32, f32),
    right: f32,
    /// How far the card's own line lies outside the room, which cuts it off.
    out: Pixels,
    head: f32,
    side: f32,
    foot: f32,
    radius: f32,
}

impl Edges {
    fn of(has_head: bool) -> Self {
        if has_head {
            return Self {
                left: (4.0, 10.0),
                right: 10.0,
                out: px(0.0),
                head: PAGE_HEAD,
                side: PAGE_SIDE,
                foot: PAGE_FOOT,
                radius: CARD_RADIUS,
            };
        }
        Self {
            left: (0.0, 0.0),
            right: 0.0,
            out: px(1.0),
            head: 0.0,
            side: 0.0,
            foot: 0.0,
            radius: 0.0,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Growth {
    /// Shown as a card, until the page is ready.
    #[default]
    Card,
    Growing(Instant),
    Grown,
}

#[derive(Default)]
pub(crate) struct CatchUpLook {
    glass: Option<LivePageGlass>,
    /// Whether `glass` was looked at for the light appearance.
    glass_light: bool,
    /// When the picture was last looked at, and the window's size then.
    checked: Option<(Instant, gpui::Size<Pixels>)>,
    watch: Option<gpui::Task<()>>,
    /// The window `watch` and `again` look at.
    watched: Option<gpui::AnyWindowHandle>,
    /// Looks again soon, while a new picture is being made.
    #[cfg(not(ghostex_web))]
    again: Option<gpui::Task<()>>,
    /// The web build's softened picture and the artwork it was made from.
    #[cfg(ghostex_web)]
    softened: Option<(Arc<RenderImage>, Arc<RenderImage>, Arc<Vec<u8>>)>,
    /// The card on screen, and when it came. `came_at` is none where nothing moves for it.
    card: String,
    came_at: Option<Instant>,
    card_since: Option<Instant>,
    /// Where the card was last drawn, and the one that is on its way out.
    card_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    leaving: Option<(Bounds<Pixels>, Instant)>,
    /// The room cards are drawn in, as last laid out.
    room: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The list's share of its width when `room` was laid out.
    room_share: f32,
    growth: Growth,
    /// The page can be shown: its picture was taken, or on the web it has loaded.
    page_ready: bool,
    /// The card says that the page's computer is not connected.
    away: bool,
    /// A card came whose page was not asked for its picture yet.
    wants_picture: bool,
    still: Option<Arc<RenderImage>>,
    /// How far the page has come in over its card's title.
    #[cfg(ghostex_web)]
    pub(crate) page_in: f32,
    /// The size the page is laid out at, and the size it had when `still` was taken.
    slot: gpui::Size<Pixels>,
    still_size: gpui::Size<Pixels>,
    /// Takes `still` away once the page stands in its place.
    still_goes: Option<gpui::Task<()>>,
    /// Pictures no longer drawn, given back to the window on its next frame.
    retired: Vec<Arc<RenderImage>>,
    /// The page has the list's room too, and since when it moves there or back.
    whole: bool,
    /// The reader wants pages that way: the list comes back for the cards between them.
    wants_whole: bool,
    whole_since: Option<Instant>,
    /// The page has the whole window, without the list and the rows around it (native_inbox/run).
    bare: bool,
    /// Since when the page takes its new size out of sight, after the reader gave it the window or
    /// took it back.
    resizes_since: Option<Instant>,
    /// Wakes the card once it was seen long enough, and once the page took too long.
    wake: Option<gpui::Task<()>>,
    /// How far the whole room stands out of its place to the right, on its way in or out
    /// (native_inbox/motion.rs). The room and the card are noted where they rest.
    aside: Pixels,
    #[cfg_attr(ghostex_web, allow(dead_code))]
    leaves: bool,
    /// The room is on its way out, and `still` shows the page as it is.
    carried: bool,
    /// The card on screen came in with the room, so it has no way of its own to come.
    came_with_room: bool,
    /// The card on screen is a page's, and whether it stands at its full size from its first frame.
    page: bool,
    at_once: bool,
    /// The item the reader clicked in a list, until its card is there.
    picked: Option<String>,
    /// Since when the page comes in over its title, in a card that stood at full size at once.
    shows_since: Option<Instant>,
    /// The panel's own size, centered or filling the window (size.rs). Only a chat's has one.
    pub(super) size: PanelSize,
    /// The window is too low for the room a card usually has around it (low_room.rs).
    pub(crate) low: bool,
    /// Where the card's text and its answers are scrolled to.
    pub(crate) text: ReadOn,
    answers: ReadOn,
}

impl CatchUpLook {
    /// The list's share of its width now: 1 beside the card, 0 while the page has the window.
    pub(crate) fn list_share(&self) -> f32 {
        let t = progress(self.whole_since, GROW);
        if self.whole { 1.0 - t } else { t }
    }

    /// The page has the whole window from this frame on, or no longer.
    pub(crate) fn stand_bare(&mut self, bare: bool) {
        if self.bare != bare {
            self.bare = bare;
            self.whole = bare;
            self.whole_since = None;
        }
    }

    /// CDXC:Inbox 2026-12-28 WHY:
    /// A browser view that grows at once shows its window's own colour in the new part until the page draws there: a white flash over a dark page (seen on Linux). So the page takes its new size out of sight, behind the picture `with_page_picture` took, until it says that it drew (`page_resized`) or `RESIZE_WAIT` is over.
    #[cfg(not(ghostex_web))]
    pub(crate) fn page_resizes(&mut self) {
        self.resizes_since = self.still.is_some().then(Instant::now);
    }

    /// The page drew itself at its new size. Whether anything waited for it.
    #[cfg(not(ghostex_web))]
    pub(crate) fn page_resized(&mut self) -> bool {
        self.resizes_since.take().is_some()
    }

    /// Whether the page is out of sight for that now: its picture is all there is of it.
    pub(crate) fn resizing(&self) -> bool {
        (self.resizes_since).is_some_and(|since| since.elapsed() < RESIZE_WAIT)
    }

    pub(crate) fn is_bare(&self) -> bool {
        self.bare
    }

    /// `leaves` while it goes there to make room.
    pub(crate) fn stand_aside(&mut self, aside: Pixels, leaves: bool) {
        self.aside = aside;
        self.leaves = leaves;
    }

    /// How far the card on screen has come from the deck.
    fn arrived(&self) -> f32 {
        if self.came_with_room || self.at_once {
            1.0
        } else {
            progress(self.came_at, ARRIVE)
        }
    }

    fn moving_whole(&self) -> bool {
        self.whole_since.is_some_and(|since| since.elapsed() < GROW)
    }

    fn moving(&self) -> bool {
        self.moving_whole()
            || self.size.moving()
            || matches!(self.growth, Growth::Growing(_))
            || self.came_at.is_some_and(|at| at.elapsed() < ARRIVE)
            || self.leaving.is_some_and(|(_, at)| at.elapsed() < LEAVE)
            || (self.at_once && self.shows_since.is_some_and(|at| at.elapsed() < PAGE_SHOWS))
    }

    /// The page's picture for the way to its full size (desktop), or word that it loaded (web).
    pub(crate) fn page_is_ready(&mut self, still: Option<Arc<RenderImage>>) {
        self.page_ready = true;
        self.still_size = self.slot;
        self.still_goes = None;
        if let Some(old) = std::mem::replace(&mut self.still, still) {
            self.retired.push(old);
        }
    }

    /// The page stands in its card from this frame on, without coming in over its title.
    #[cfg(not(ghostex_web))]
    fn page_stands(&mut self) {
        self.shows_since = Instant::now().checked_sub(PAGE_SHOWS);
    }

    /// Whether the room is where it stays: until then only a picture of a page can move with it.
    fn room_stands(&self) -> bool {
        self.aside <= px(0.0) || self.leaves || self.carried
    }

    /// The size a page is laid out at beside the list, as last seen.
    #[cfg(not(ghostex_web))]
    pub(crate) fn page_size(&self) -> gpui::Size<Pixels> {
        self.slot
    }

    /// Whether the page on screen is there, or has kept the reader waiting for `long`.
    #[cfg(not(ghostex_web))]
    pub(crate) fn page_settled(&self, long: Duration) -> bool {
        self.page_ready || self.seen_for() >= long
    }

    /// The card on screen. A picture that took a moment asks again: it may be another one by then.
    fn card(&self) -> &str {
        &self.card
    }

    /// Whether this is the card on screen, as `note_catch_up_card` names it.
    pub(crate) fn shows(&self, card: &str) -> bool {
        self.card == card
    }

    /// Whether the card has been on screen long enough to be answered: an answer that comes up right
    /// under the pointer never takes the second click of a press meant for the card before it.
    pub(crate) fn settled(&self) -> bool {
        (self.card_since).is_none_or(|since| since.elapsed() >= SETTLE)
    }

    /// How long the card has been on screen.
    fn seen_for(&self) -> Duration {
        self.came_at
            .map_or(Duration::MAX, |came_at| came_at.elapsed())
    }

    /// Whether the page now in the card is to be pictured: once for each card.
    pub(crate) fn wants_picture(&mut self) -> bool {
        std::mem::take(&mut self.wants_picture)
    }

    fn forget_still(&mut self) {
        self.page_ready = false;
        self.away = false;
        self.carried = false;
        self.shows_since = None;
        self.wants_picture = true;
        self.still_goes = None;
        self.retired.extend(self.still.take());
    }

    pub(crate) fn glass(&self) -> Option<&LivePageGlass> {
        self.glass.as_ref()
    }
}

/// The layer a card lays over the background, at rest and once a page fills it, and the two cards
/// behind it.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User, of the Inbox cards on macOS: "can't we have the exact same bg but on linux/windows too ... and for light mode just whitish with transparency is good", then yes (Q2960) to one look for every dialog and card, Catch up's cards included. So a card at rest is the card colour at the cover every other card has (`card_glass`, helpers/frozen_glass.rs), over the window's own blurred picture. A card that a page fills still turns into the page's own colour, so the two read as one surface.
fn card_wash(light: bool) -> Hsla {
    crate::app::helpers::modal_surface_background().opacity(card_cover(light))
}

fn card_cover(light: bool) -> f32 {
    use crate::app::helpers::{FROSTED_PANEL_ALPHA_DARK, FROSTED_PANEL_ALPHA_LIGHT};
    if light {
        FROSTED_PANEL_ALPHA_LIGHT
    } else {
        FROSTED_PANEL_ALPHA_DARK
    }
}

pub(crate) fn page_wash(light: bool) -> Hsla {
    gpui::white().opacity(if light { 0.28 } else { 0.034 })
}

fn peek_wash(light: bool, second: bool) -> Hsla {
    card_wash(light).opacity(if second { 0.45 } else { 0.7 })
}

/// The layer on its way from `from` to `to`, mixed as they are seen: by how much each covers.
fn wash_between(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (from, to) = (gpui::Rgba::from(from), gpui::Rgba::from(to));
    let a = mix(from.a, to.a, t);
    let channel = |from_c: f32, to_c: f32| {
        if a <= f32::EPSILON {
            return to_c;
        }
        mix(from_c * from.a, to_c * to.a, t) / a
    };
    Hsla::from(gpui::Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a,
    })
}

/// A piece of the window filled with its background under `wash`: the theme's picture lined up
/// with the window, or the Live page's flat colour without one.
fn backed(
    piece: gpui::Div,
    glass: Option<&LivePageGlass>,
    radius: f32,
    wash: Hsla,
    light: bool,
) -> gpui::Div {
    faded(piece, glass, radius, wash, light, 1.0)
}

/// The same, as far as it is `shown` on its way in or out.
fn faded(
    piece: gpui::Div,
    glass: Option<&LivePageGlass>,
    radius: f32,
    wash: Hsla,
    light: bool,
    shown: f32,
) -> gpui::Div {
    let piece = piece.rounded(px(radius));
    match glass {
        Some(glass) => {
            let corners = Corners::all(px((radius - 1.0).max(0.0)));
            piece.child(glass.under(corners, wash, shown))
        }
        None => {
            let flat = layer_over(wash, gpui::Rgba::from(page_background(light)));
            piece.bg(Hsla::from(flat).opacity(shown))
        }
    }
}

/// Where a Live page's card and page stand in the room, in the room's coordinates.
struct PagePlace {
    small: Bounds<Pixels>,
    full: Bounds<Pixels>,
}

impl PagePlace {
    fn at(&self, t: f32) -> Bounds<Pixels> {
        let mix = |a: Pixels, b: Pixels| px(mix(f32::from(a), f32::from(b), t));
        Bounds::new(
            point(
                mix(self.small.origin.x, self.full.origin.x),
                mix(self.small.origin.y, self.full.origin.y),
            ),
            size(
                mix(self.small.size.width, self.full.size.width),
                mix(self.small.size.height, self.full.size.height),
            ),
        )
    }
}

/// A Live page's card, as the status or the ask gives it.
pub(crate) struct PageCard<'a> {
    pub url: &'a str,
    pub page_id: String,
    /// What opens the page some other way, for the view's own stand-in.
    pub open: Value,
    pub title: String,
    /// What stands at the top left of its card, beside the button that gives it more room. None
    /// where the row over the page has both, and the page then has all of its room (`Edges`).
    pub head: Option<AnyElement>,
    pub notice: Option<AnyElement>,
}

/// What a browser view in a card was given of the background behind it.
#[cfg(not(ghostex_web))]
#[derive(Default)]
pub(crate) struct PageBehind {
    /// Where the page ends up in the window, which its background is cut for.
    place: Option<(gpui::Point<Pixels>, bool)>,
    /// The picture and the look the browser was given: the current page's, and the one kept for
    /// the pages it loads later.
    given_picture: Option<Arc<Vec<u8>>>,
    given_look: Option<(PageBackdrop, bool)>,
    kept_look: Option<(PageBackdrop, bool)>,
    /// The page's picture being taken for its card (`picture_new_page`).
    picturing: Option<gpui::Task<()>>,
}

#[cfg(not(ghostex_web))]
impl PageBehind {
    /// For a page that is loaded before its card comes, and will stand at `at`.
    pub(crate) fn standing(at: gpui::Point<Pixels>, light: bool) -> Self {
        Self {
            place: Some((at, light)),
            ..Self::default()
        }
    }

    pub(crate) fn place(&self) -> Option<gpui::Point<Pixels>> {
        self.place.map(|(at, _)| at)
    }
}

/// A view that goes through its items as a deck of cards: a chat's Catch up, and the one of every
/// project (native_inbox/run/deck.rs).
pub(crate) trait CardDeck: Sized + 'static {
    fn look(&self) -> &CatchUpLook;
    fn look_mut(&mut self) -> &mut CatchUpLook;
    fn deck_is_open(&self, cx: &gpui::App) -> bool;
    /// How many cards are still to come after the one on screen.
    fn cards_to_come(&self, cx: &gpui::App) -> usize;
    fn deck_list_width(&self) -> f32;
    fn redraw_deck(&mut self, cx: &mut Context<Self>);
    /// What fills a page's card while there is no page to show.
    fn page_stand_in(
        &mut self,
        page: &PageCard<'_>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement;
    #[cfg(not(ghostex_web))]
    fn page_behind(&mut self) -> &mut PageBehind;
    #[cfg(not(ghostex_web))]
    fn page_surface(&self) -> Option<gpui::Entity<CefSurface>>;
    /// The address the browser was last told to load.
    #[cfg(not(ghostex_web))]
    fn page_load_url(&self) -> &str;

    /// Keeps the background in step with the theme while Catch up is open (called as the chat
    /// draws, which has the window).
    fn sync_catch_up_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.look_mut().retired.drain(..) {
            let _ = window.drop_image(old);
        }
        if !self.deck_is_open(cx) {
            if !self.look().card.is_empty() {
                let look = std::mem::take(self.look_mut());
                *self.look_mut() = CatchUpLook {
                    // The next run opens on its background at once.
                    glass: look.glass,
                    glass_light: look.glass_light,
                    #[cfg(ghostex_web)]
                    softened: look.softened,
                    retired: look.still.into_iter().collect(),
                    ..CatchUpLook::default()
                };
            }
            return;
        }
        // A chat can move to a window of its own with Catch up open: the looks follow it there.
        let here = window.window_handle();
        if self.look().watched != Some(here) {
            let look = self.look_mut();
            look.watched = Some(here);
            look.watch = None;
            look.checked = None;
            #[cfg(not(ghostex_web))]
            {
                look.again = None;
            }
        }
        let size = window.viewport_size();
        // A theme that went light or dark is looked at at once, and its own colour stands in until
        // its picture is there: its text can't be read on the other one's.
        let light = crate::app::helpers::chrome_uses_light_appearance();
        if self.look().glass_light != light {
            self.look_mut().glass_light = light;
            self.set_catch_up_glass(None, cx);
        } else if self
            .look()
            .checked
            .is_some_and(|(at, then)| then == size && at.elapsed() < GLASS_CHECK_EVERY)
        {
            return;
        }
        self.look_mut().checked = Some((Instant::now(), size));
        self.look_at_catch_up_glass(window, cx);
        if self.look().watch.is_none() {
            self.look_mut().watch = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(GLASS_CHECK_EVERY).await;
                    // CDXC:SessionChat 2026-12-31 WHY:
                    // User: "when i wasa typing in the reply box here the bg behind the catch up kept going away and coming back". `this.update_in` takes the window that drew the chat last, and while someone types that is the reply box: the picture was cut to that small window until the next draw of the chat. `cx.update` takes the window Catch up is in.
                    let open = cx.update(|window, cx| {
                        this.update(cx, |this, cx| {
                            let open = this.deck_is_open(cx);
                            if open {
                                this.look_at_catch_up_glass(window, cx);
                            } else {
                                this.look_mut().watch = None;
                            }
                            open
                        })
                    });
                    if !matches!(open, Ok(Ok(true))) {
                        return;
                    }
                }
            }));
        }
    }

    fn set_catch_up_glass(&mut self, glass: Option<LivePageGlass>, cx: &mut Context<Self>) {
        let look = self.look_mut();
        let same = match (&look.glass, &glass) {
            (Some(old), Some(new)) => old.same(new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(old) = look.glass.take()
            && glass
                .as_ref()
                .is_none_or(|new| !Arc::ptr_eq(&new.image, &old.image))
        {
            look.retired.push(old.image);
        }
        look.glass = glass;
        self.redraw_deck(cx);
    }

    #[cfg(not(ghostex_web))]
    fn look_at_catch_up_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::app::window::visual_page_modal::{
            GLASS_LOOK_AGAIN, InWindowGlass, in_window_glass,
        };
        match in_window_glass(self.look().glass.as_ref(), window, cx) {
            InWindowGlass::Ready(glass) => self.set_catch_up_glass(Some(glass), cx),
            InWindowGlass::None => self.set_catch_up_glass(None, cx),
            // The picture shown stays until the next one can take its place.
            InWindowGlass::Later { soon: false } => {}
            InWindowGlass::Later { soon: true } => {
                self.look_mut().again = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(GLASS_LOOK_AGAIN).await;
                    // The window Catch up is in, as in `sync_catch_up_look`.
                    let _ = cx.update(|window, cx| {
                        this.update(cx, |this, cx| this.look_at_catch_up_glass(window, cx))
                    });
                }));
            }
        }
        self.keep_catch_up_backdrop(cx);
    }

    /// The web build has the artwork's frosted copy only: softened once more, like the desktop's.
    #[cfg(ghostex_web)]
    fn look_at_catch_up_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        /// The softened copy's width, and 30 points of a 1500 point window at that width.
        const WIDTH: u32 = 320;
        const BLUR: f32 = 6.4;
        let Some((frost, _)) = crate::app::helpers::window_art_floating_frost() else {
            // An artwork still being made keeps the picture shown until it can take its place.
            if !crate::app::helpers::window_art_active() {
                self.set_catch_up_glass(None, cx);
            }
            return;
        };
        let look = self.look_mut();
        if look
            .softened
            .as_ref()
            .is_none_or(|(from, ..)| !Arc::ptr_eq(from, &frost.image))
        {
            look.softened = crate::app::helpers::soft_page_picture(&frost.image, WIDTH, BLUR)
                .map(|(image, jpeg)| (frost.image.clone(), image, jpeg));
        }
        let glass = look.softened.as_ref().map(|(_, image, jpeg)| {
            let whole = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
            let column = crate::app::helpers::workspace_column_background();
            let light = crate::app::helpers::chrome_uses_light_appearance();
            let tint = crate::app::helpers::live_page_art_tint(
                gpui::Rgba::from(column.opacity(1.0)),
                column.a,
                frost.dim,
                light,
            );
            let range = image
                .as_bytes(0)
                .and_then(crate::app::helpers::PictureRange::of);
            let page = crate::app::helpers::live_page_tint(tint, light, range);
            LivePageGlass {
                image: image.clone(),
                jpeg: jpeg.clone(),
                rect: gpui::ObjectFit::Cover.get_bounds(whole, image.size(0)),
                tint: page,
                words: crate::app::helpers::words_tint(page, tint, light, range),
            }
        });
        self.set_catch_up_glass(glass, cx);
    }

    /// The whole window's own background, first in its panel, as far as it is `shown`.
    fn catch_up_backed(
        &self,
        panel: gpui::Div,
        radius: f32,
        p: &ChatAppearance,
        shown: f32,
    ) -> gpui::Div {
        faded(
            panel,
            self.look().glass.as_ref(),
            radius,
            gpui::transparent_black(),
            p.light,
            shown,
        )
    }

    /// The reader clicked this item in a list: a page opens at its full size.
    fn catch_up_picked(&mut self, item: &str) {
        self.look_mut().picked = Some(item.to_string());
    }

    /// The page can't be reached now and its card says why: those words are there at once, with no
    /// browser to wait for.
    fn catch_up_page_away(&mut self, cx: &mut Context<Self>) {
        self.look_mut().away = true;
        if !std::mem::replace(&mut self.look_mut().page_ready, true) {
            self.redraw_deck(cx);
        }
    }

    /// The page can be reached: where the card said it could not, it stands under its title again
    /// until the page is there.
    fn catch_up_page_back(&mut self, cx: &mut Context<Self>) {
        if !self.look().away {
            return;
        }
        let look = self.look_mut();
        look.forget_still();
        look.growth = Growth::Grown;
        look.at_once = true;
        self.redraw_deck(cx);
    }

    /// Notes the card this frame shows. A new one comes from the deck while the last one leaves; a
    /// `page` that was clicked or follows no other card is there at once. `has_list`: it stands beside a list,
    /// whose room it can take.
    fn note_catch_up_card(
        &mut self,
        card: String,
        page: bool,
        has_list: bool,
        cx: &mut Context<Self>,
    ) {
        let look = self.look_mut();
        if look.card == card {
            return;
        }
        look.text = Default::default();
        look.answers = Default::default();
        let item = card.split_once(':').map(|(_, item)| item);
        let picked = look.picked.take().is_some_and(|id| item == Some(&*id));
        let first = std::mem::replace(&mut look.card, card).is_empty();
        look.came_with_room = first && look.aside > px(0.0);
        let still = cx.reduce_motion();
        let now = Instant::now();
        look.card_since = Some(now);
        let after_page = std::mem::replace(&mut look.page, page);
        look.at_once = page && (picked || first || after_page || still);
        look.leaving = look
            .card_at
            .take()
            .filter(|_| !first && !still && !look.at_once)
            .map(|at| (at, now));
        look.came_at = (page || !still).then_some(now);
        let whole = look.bare || (page && has_list && look.wants_whole);
        if look.whole != whole {
            look.whole = whole;
            look.whole_since = (!still).then_some(now);
        }
        look.growth = if still || look.at_once {
            Growth::Grown
        } else {
            Growth::Card
        };
        look.forget_still();
        look.wake = (page || !still).then(|| {
            cx.spawn(async move |this, cx| {
                for wait in [CARD_SEEN_FOR, PAGE_WAIT - CARD_SEEN_FOR] {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| this.redraw_deck(cx));
                }
            })
        });
    }

    /// Asks for the next frame while anything moves, the view's own things too when it says so
    /// with `moves`, from inside the view that draws the card.
    fn catch_up_pulse(&self, moves: bool) -> Option<AnyElement> {
        (moves || self.look().moving()).then(|| {
            gpui::canvas(
                |_, window, _| window.request_animation_frame(),
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
            .into_any_element()
        })
    }

    /// The room beside the list that the card stands in, measured for the next frame.
    fn catch_up_room(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        self.look_mut().room_share = self.look().list_share();
        self.look_mut().size.room_laid_out();
        let room = self.look().room.clone();
        let aside = self.look().aside;
        let chat = cx.weak_entity();
        div().relative().flex_1().min_h_0().w_full().child(
            gpui::canvas(
                move |mut bounds, _, cx| {
                    bounds.origin.x -= aside;
                    let near = |was: Bounds<Pixels>| {
                        // The way in ends a rounding away from where the room rests.
                        (was.origin.x - bounds.origin.x).abs() < px(0.5)
                            && was.origin.y == bounds.origin.y
                            && was.size == bounds.size
                    };
                    if !room.get().is_some_and(near) {
                        room.set(Some(bounds));
                        let chat = chat.clone();
                        cx.defer(move |cx| {
                            let _ = chat.update(cx, |chat, cx| chat.redraw_deck(cx));
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    /// The blank cards behind, back one first, each to be placed by `place` with how far it stands
    /// in from the card's sides and shows under it.
    fn catch_up_peeks(
        &self,
        opacity: f32,
        p: &ChatAppearance,
        cx: &gpui::App,
        place: impl Fn(gpui::Div, f32) -> gpui::Div,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        // None past the last item, two at most.
        (1..=self
            .cards_to_come(cx)
            .min(if self.look().low { 1 } else { 2 }))
            .rev()
            .map(|depth| {
                let peek = div()
                    .absolute()
                    .border_1()
                    .border_color(p.composer_border.opacity(opacity));
                faded(
                    place(peek, depth as f32 * PEEK * s),
                    self.look().glass.as_ref(),
                    CARD_RADIUS * s,
                    peek_wash(p.light, depth == 2),
                    p.light,
                    opacity,
                )
                .into_any_element()
            })
            .collect()
    }

    /// The empty card that just left, lifting off the deck.
    fn catch_up_leaving(&mut self, p: &ChatAppearance) -> Option<AnyElement> {
        let look = self.look_mut();
        let (from, since) = look.leaving?;
        if since.elapsed() >= LEAVE {
            look.leaving = None;
            return None;
        }
        let room = look.room.get()?;
        let s = p.scale;
        let t = progress(Some(since), LEAVE);
        // A page that filled the room leaves as a card again.
        let width = f32::from(from.size.width).min(CARD_WIDTH * s);
        let height = f32::from(from.size.height).min(PAGE_CARD_HEIGHT * s);
        let center = from.center() - room.origin;
        Some(
            faded(
                div()
                    .absolute()
                    .left(center.x - px(width / 2.0))
                    .top(center.y - px(height / 2.0) - px(46.0 * s * t))
                    .w(px(width))
                    .h(px(height))
                    .border_1()
                    .border_color(p.composer_border.opacity(1.0 - t)),
                look.glass.as_ref(),
                CARD_RADIUS * s,
                card_wash(p.light),
                p.light,
                1.0 - t,
            )
            .into_any_element(),
        )
    }

    /// Notes where the card is drawn, so it can leave from there.
    fn catch_up_card_mark(&self) -> AnyElement {
        let (at, aside) = (self.look().card_at.clone(), self.look().aside);
        let mark = move |mut bounds: Bounds<Pixels>, _: &mut Window, _: &mut gpui::App| {
            bounds.origin.x -= aside;
            at.set(Some(bounds));
        };
        gpui::canvas(mark, |_, _, _, _| {})
            .absolute()
            .inset_0()
            .into_any_element()
    }

    /// Any card that is not a page, as tall as its text, in the middle of the room. It scrolls when
    /// it is longer than that.
    fn catch_up_deck_card(
        &mut self,
        content: AnyElement,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let low = self.look().low;
        let t = self.look().arrived();
        let inset = px(PEEK * s * (1.0 - t));
        let peeks = self.catch_up_peeks(1.0, p, cx, |peek, out| {
            peek.left(px(out))
                .right(px(out))
                .bottom(px(-out))
                .h(px(out + 2.0 * CARD_RADIUS * s))
        });
        let card = backed(
            div()
                .relative()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .border_1()
                .border_color(p.composer_border)
                .shadow_lg(),
            self.look().glass.as_ref(),
            CARD_RADIUS * s,
            card_wash(p.light),
            p.light,
        )
        .child(self.catch_up_card_mark())
        .child(
            self.look()
                .text
                .around(
                    // Each card starts at its top.
                    gpui::SharedString::from(format!("inbox-catch-up-row-{}", self.look().card)),
                    div().child(content),
                    18.0,
                    FadeInto {
                        glass: self.look().glass.as_ref(),
                        wash: card_wash(p.light),
                        side: CARD_RADIUS,
                    },
                    p,
                    Self::redraws_deck(cx),
                )
                .opacity(((t - 0.4) / 0.6).max(0.0)),
        );
        let leaving = self.catch_up_leaving(p);
        self.catch_up_room(cx)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(24.0 * s))
            .pt(px(4.0 * s))
            .pb(px(if low { PEEK + 6.0 } else { 2.0 * PEEK + 8.0 } * s))
            .child(
                div()
                    .relative()
                    .top(inset)
                    .w_full()
                    .max_w(px(CARD_WIDTH * s))
                    .max_h_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(inset)
                    .children(peeks)
                    .child(card),
            )
            .children(leaving)
            .into_any_element()
    }

    /// The answers under the card. They scroll in their own room, `max` high at most, so the card
    /// keeps the rest; `edge` is the empty edge under the last one.
    fn catch_up_answers_room(
        &self,
        list: gpui::Div,
        edge: f32,
        max: Pixels,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let into = FadeInto {
            glass: self.look().glass.as_ref(),
            wash: gpui::transparent_black(),
            side: 0.0,
        };
        let id = "inbox-catch-up-answers";
        self.look()
            .answers
            .around(id, list, edge, into, p, Self::redraws_deck(cx))
            .flex_shrink_0()
            .max_h(max)
            .into_any_element()
    }

    /// What draws the deck again, for what is only known once it was laid out.
    fn redraws_deck(cx: &Context<Self>) -> impl Fn(&mut gpui::App) + 'static {
        let deck = cx.weak_entity();
        move |cx| {
            let _ = deck.update(cx, |deck, cx| deck.redraw_deck(cx));
        }
    }

    /// How far the card has grown, how far the page has come in over its title, and whether the
    /// page can stand in the card: moves them on when their time has come. `still` without motion.
    fn step_catch_up_growth(&mut self, still: bool) -> (f32, f32, bool) {
        let look = self.look_mut();
        let seen = look.seen_for();
        // The desktop always hears back from its page (`picture_new_page`), and one that is not
        // laid out yet would stand in the card as a white sheet.
        let waited = cfg!(ghostex_web) && seen >= PAGE_WAIT;
        if look.growth == Growth::Card && (waited || look.page_ready) {
            look.growth = Growth::Growing(Instant::now());
        }
        if look.at_once && look.shows_since.is_none() && (waited || look.page_ready) {
            look.shows_since = Some(Instant::now());
        }
        if let Growth::Growing(since) = look.growth
            && since.elapsed() >= GROW
        {
            look.growth = Growth::Grown;
        }
        let t = match look.growth {
            Growth::Card => 0.0,
            Growth::Growing(since) => progress(Some(since), GROW),
            Growth::Grown => 1.0,
        };
        let page_in = match look.shows_since {
            // A page that is there is in its card before the card grows.
            _ if !look.at_once && look.page_ready => 1.0,
            _ if !look.at_once => (t * 2.5).min(1.0),
            None => 0.0,
            Some(_) if still => 1.0,
            since => progress(since, PAGE_SHOWS),
        };
        // A native page would run ahead of a room that is still on its way in.
        let can_stand = !look.at_once || (page_in >= 1.0 && look.room_stands());
        let at_rest = look.growth == Growth::Grown
            && !look.moving_whole()
            && !look.resizing()
            && !look.size.moving()
            && can_stand;
        (t, page_in, at_rest)
    }

    /// The Live page's card: a card of the deck first, then as large as the room, or that large
    /// from the start (`at_once`).
    fn catch_up_page_card(
        &mut self,
        page: PageCard<'_>,
        live: impl FnOnce(&mut Self, &mut Context<Self>) -> Option<AnyElement>,
        has_list: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let Some(mut room) = self.look().room.get() else {
            return self.catch_up_room(cx).into_any_element();
        };
        let (t, page_in, at_rest) = self.step_catch_up_growth(cx.reduce_motion());
        let at_once = self.look().at_once;
        let arrive = self.look().arrived();
        let aside = self.look().aside;
        // The room without the list's slide, so the page is laid out once for where it ends up.
        let whole = self.look().whole;
        let share = self.look().list_share();
        let edges = Edges::of(page.head.is_some());
        let slide = px(if has_list {
            self.deck_list_width() * s
        } else {
            0.0
        });
        // The room was measured a frame ago: this is how far the panel and the list have moved
        // since, and then where the panel comes to rest.
        room = self.look().size.since_room().from(room);
        let moved = slide * (share - self.look().room_share);
        room.origin.x += moved;
        room.size.width -= moved;
        let rest = self.look().size.still_to_go().from(room);
        let place = |room: gpui::Size<Pixels>| {
            let out = edges.out;
            let alone = whole || !has_list;
            let left = px(if alone { edges.left.1 } else { edges.left.0 } * s);
            // Beside the list its line parts the two.
            let left = if alone { left - out } else { left };
            // Its lower line lies over the row under the page, whose own line it is.
            let full = Bounds::new(
                point(left, -out),
                size(
                    room.width - left - px(edges.right * s) + out,
                    room.height + out * 2.0,
                ),
            );
            let small = size(
                px(CARD_WIDTH * s).min(full.size.width),
                // Clear of the buttons with the card behind, in a low window too.
                px(PAGE_CARD_HEIGHT * s).min(full.size.height - px(2.0 * (PEEK + 6.0) * s)),
            );
            PagePlace {
                small: Bounds::new(
                    point(
                        full.center().x - small.width / 2.0,
                        full.center().y - small.height / 2.0,
                    ),
                    small,
                ),
                full,
            }
        };
        let settled_width = rest.size.width + slide * share - if whole { px(0.0) } else { slide };
        let settled = place(size(settled_width, rest.size.height)).full;
        let card_place = place(room.size);
        let mut now = card_place.at(t);
        if arrive < 1.0 {
            let inset = px(PEEK * s * (1.0 - arrive));
            now.origin = now.origin + point(inset, inset);
            now.size.width = now.size.width - inset * 2.0;
        }
        let head = px((edges.head
            + if page.notice.is_some() {
                PAGE_NOTICE
            } else {
                0.0
            })
            * s);
        // CDXC:Coordinators 2026-12-24 WHY: The page stands on whole points and is a whole number
        // of them tall: Chromium drew it up to two points short of a box with a fraction, and the
        // browser's first background colour showed there as a dark line after a switch to light.
        let top = rest.origin.y + settled.origin.y + px(1.0);
        let head = (top + head).round() - top;
        let slot = size(
            (settled.size.width - px(2.0 + 2.0 * edges.side * s))
                .max(px(0.0))
                .floor(),
            (settled.size.height - px(2.0 + edges.foot * s) - head)
                .max(px(0.0))
                .floor(),
        );
        // Where the page ends up, in the window: its background is cut from the picture there.
        let settled_left = rest.origin.x - slide * share + if whole { px(0.0) } else { slide };
        self.look_mut().slot = slot;
        let still_size = self.look().still_size;
        let page_at = point(
            settled_left + settled.origin.x + (settled.size.width - slot.width) / 2.0,
            top + head,
        );
        self.place_catch_up_backdrop(page_at, p.light, cx);
        #[cfg(ghostex_web)]
        {
            self.look_mut().page_in = page_in;
        }
        let live = live(self, cx);
        #[cfg(not(ghostex_web))]
        if at_rest {
            self.carry_page_out(cx);
        }
        let carried = self.look().carried;
        let still = self.look().still.clone();
        let made = live.is_some();
        if !at_rest || carried {
            self.look_mut().still_goes = None;
        } else if still.is_some() && made && self.look().still_goes.is_none() {
            self.look_mut().still_goes = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STILL_STAYS).await;
                let _ = this.update(cx, |this, cx| {
                    let look = this.look_mut();
                    look.retired.extend(look.still.take());
                    this.redraw_deck(cx);
                });
            }));
        }
        // The desktop's page waits just outside the window until its card stands still.
        let in_card = cfg!(ghostex_web) || (at_rest && !(carried && aside > px(0.0)));
        let (here, waiting) = if in_card { (live, None) } else { (None, live) };
        // It may still have the size its picture has.
        let widest = slot.width.max(still_size.width);
        let waiting = waiting.map(|live| {
            div()
                .absolute()
                .left(-(room.origin.x + aside + widest + px(40.0)))
                .top(settled.origin.y + head)
                .w(slot.width)
                .h(slot.height)
                .child(live)
        });
        let slot_left = (now.size.width - px(2.0) - slot.width) / 2.0;
        let slot_at = |piece: gpui::Div| {
            piece
                .absolute()
                .left(slot_left)
                .top(head)
                .w(slot.width)
                .h(slot.height)
        };
        let words = ((arrive - 0.4) / 0.6).max(0.0);
        // A page that takes its time says so, under its title. What stands in for a page that never
        // came may ask for its picture, which makes a browser of its own.
        let seen = self.look().seen_for();
        let late = seen >= CARD_SEEN_FOR;
        let never_came = seen >= PAGE_WAIT;
        let stand_in = (!made && if at_once { never_came } else { at_rest })
            .then(|| slot_at(div()).child(self.page_stand_in(&page, p, cx)));
        // Its title, where the page's own will be.
        let title = (page_in < 1.0 && stand_in.is_none()).then(|| {
            div()
                .absolute()
                .left_0()
                .top(head)
                .w_full()
                .px(px(26.0 * s))
                .pt(px(14.0 * s))
                .opacity(words * (1.0 - page_in))
                .text_size(px(super::super::dock_row_card::CATCH_UP_TITLE_SIZE * s))
                .line_height(px(super::super::dock_row_card::CATCH_UP_TITLE_LINE * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.foreground)
                .child(page.title.clone())
                .when(at_once && late, |title| {
                    title.child(
                        div()
                            .pt(px(8.0 * s))
                            .text_size(px(PROSE_SIZE * s))
                            .line_height(px(PROSE_LINE_HEIGHT * s))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(p.card_muted)
                            .child("Opening the page\u{2026}"),
                    )
                })
        });
        // At its own size, in the middle like the page's text: stretched, its letters would swell
        // while the card takes the list's room.
        // Once the card stands still it is cut to the page: it may be wider, from when the page had
        // the list's room.
        let still = still.filter(|_| page_in > 0.0).map(|still| {
            let frame = slot_at(div()).when(at_rest, |frame| frame.overflow_hidden());
            frame.child(
                img(still)
                    .absolute()
                    .top_0()
                    .left((slot.width - still_size.width) / 2.0)
                    .w(still_size.width)
                    .h(still_size.height)
                    .opacity(page_in),
            )
        });
        let peeks = self.catch_up_peeks((1.0 - t * 2.0).max(0.0), p, cx, |peek, out| {
            peek.left(card_place.small.origin.x + px(out))
                .top(card_place.small.bottom() - px(2.0 * CARD_RADIUS * s) + px(46.0 * s * t))
                .w(card_place.small.size.width - px(2.0 * out))
                .h(px(out + 2.0 * CARD_RADIUS * s))
        });
        let wash = wash_between(
            card_wash(p.light),
            page_wash(p.light),
            if at_once { 1.0 } else { page_in },
        );
        let whole_button =
            (has_list && t > 0.0 && page.head.is_some()).then(|| self.catch_up_whole_button(p, cx));
        // A card whose title stays above the page keeps the words' background.
        let behind = self
            .look()
            .glass
            .as_ref()
            .map(|glass| match page.head.is_some() {
                true => glass.clone(),
                false => glass.behind_page(if at_once { 1.0 } else { page_in }),
            });
        let card = backed(
            div()
                .absolute()
                .left(now.origin.x)
                .top(now.origin.y)
                .w(now.size.width)
                .h(now.size.height)
                .overflow_hidden()
                .border_1()
                .border_color(p.composer_border)
                // Between the rows it is no card any more.
                .when(t < 1.0 || page.head.is_some(), |card| card.shadow_lg()),
            behind.as_ref(),
            mix(CARD_RADIUS, edges.radius, t) * s,
            wash,
            p.light,
        )
        .child(self.catch_up_card_mark())
        .children(page.head.map(|head| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h(px(PAGE_HEAD * s))
                .flex()
                .items_center()
                .gap(px(12.0 * s))
                .pl(px(16.0 * s))
                .pr(px(6.0 * s))
                .opacity(words)
                .child(head)
                .children(whole_button)
        }))
        .children(page.notice.map(|notice| {
            div()
                .absolute()
                .left_0()
                .top(px(if edges.head > 0.0 { edges.head } else { 8.0 } * s))
                .w_full()
                .px(px(12.0 * s))
                .child(notice)
        }))
        .children(title)
        .children(stand_in)
        .children(still)
        .children(here.map(|page| slot_at(div()).child(page)));
        let leaving = self.catch_up_leaving(p);
        self.catch_up_room(cx)
            .children(waiting)
            .children(peeks)
            .child(card)
            .children(leaving)
            .into_any_element()
    }

    /// Gives the page the list's room too, and takes it back.
    fn catch_up_whole_button(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        let s = p.scale;
        let whole = self.look().whole;
        let (icon, tip) = if whole {
            ("titlebar/arrows-diagonal-minimize-2.svg", "Show the list")
        } else {
            ("titlebar/arrows-diagonal.svg", "Fill the window")
        };
        div()
            .id("inbox-catch-up-whole")
            .role(gpui::Role::Button)
            .aria_label(tip)
            .flex_shrink_0()
            .size(px(28.0 * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .child(svg().path(icon).size(px(14.0 * s)).text_color(p.card_muted))
            .with_tip_above(tip)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_catch_up_whole(cx);
            }))
            .into_any_element()
    }

    fn toggle_catch_up_whole(&mut self, cx: &mut Context<Self>) {
        if self.look().moving_whole() {
            return;
        }
        let moves = !cx.reduce_motion();
        let go = move |this: &mut Self, cx: &mut Context<Self>| {
            let look = this.look_mut();
            look.whole = !look.whole;
            look.wants_whole = look.whole;
            look.whole_since = moves.then(Instant::now);
            this.redraw_deck(cx);
        };
        self.with_page_picture(moves, go, cx);
    }

    /// Runs `go`, which moves the card on screen, once a page in it was pictured as it is scrolled
    /// now: its card moves with the picture. At once where nothing `moves` or the card is no page.
    fn with_page_picture(
        &mut self,
        moves: bool,
        go: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let look = self.look();
        // Until its page is there the browser still has the one before it.
        let has_page = look.page && (!look.at_once || look.page_ready);
        let picture = (moves && has_page)
            .then(|| self.picture_catch_up_page(cx))
            .flatten();
        let Some(picture) = picture else {
            return go(self, cx);
        };
        let card = self.look().card.clone();
        cx.spawn(async move |this, cx| {
            let picture = picture.await;
            let _ = this.update(cx, |this, cx| {
                if this.look().card() != card {
                    return;
                }
                if picture.is_some() {
                    this.look_mut().page_is_ready(picture);
                }
                go(this, cx);
            });
        })
        .detach();
    }

    /// What the page paints behind itself at `at` in the window.
    fn catch_up_backdrop(&self, at: gpui::Point<Pixels>, light: bool, zoom: f32) -> PageBackdrop {
        PageBackdrop::new(
            self.look().glass.as_ref(),
            page_background(light),
            page_wash(light),
            at,
            zoom,
        )
    }
    #[cfg(not(ghostex_web))]
    /// Notes where the page ends up in the window, and gives it its part of the background.
    fn place_catch_up_backdrop(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        light: bool,
        cx: &mut Context<Self>,
    ) {
        self.page_behind().place = Some((at, light));
        self.give_catch_up_backdrop(cx);
    }

    #[cfg(not(ghostex_web))]
    /// Hands the page the picture behind Catch up and its place in it, when either changed.
    fn give_catch_up_backdrop(&mut self, cx: &mut Context<Self>) -> Option<(PageBackdrop, bool)> {
        let (at, light) = self.page_behind().place?;
        let surface = self.page_surface()?;
        let zoom = page_zoom_factor(surface.read(cx).zoom_level());
        let look = (self.catch_up_backdrop(at, light, zoom), light);
        let glass = self.look().glass().cloned();
        let picture = glass
            .as_ref()
            .map(|glass| glass.jpeg.clone())
            .unwrap_or_else(Default::default);
        let new_picture = self
            .page_behind()
            .given_picture
            .as_ref()
            .is_none_or(|given| {
                !Arc::ptr_eq(given, &picture) && given.as_ref() != picture.as_ref()
            });
        // A script added to the browser runs in its page now and in every one it loads later.
        if new_picture {
            surface
                .read(cx)
                .add_page_script(&in_window_picture_script(glass.as_ref()));
            self.page_behind().given_picture = Some(picture);
        }
        if self.page_behind().given_look != Some(look) {
            self.page_behind().given_look = Some(look);
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&in_window_look_script(look.0, look.1))
            });
        }
        Some(look)
    }

    #[cfg(not(ghostex_web))]
    /// Keeps the background's place for the pages the browser loads later. Not for each step of a
    /// window being resized: every script it is given stays.
    fn keep_catch_up_backdrop(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.give_catch_up_backdrop(cx) else {
            return;
        };
        if self.page_behind().kept_look == Some(look) {
            return;
        }
        if let Some(surface) = self.page_surface() {
            surface
                .read(cx)
                .add_page_script(&in_window_look_script(look.0, look.1));
            self.page_behind().kept_look = Some(look);
        }
    }

    #[cfg(not(ghostex_web))]
    /// Takes the picture its card grows over, once the page just asked for is laid out.
    fn picture_new_page(&mut self, cx: &mut Context<Self>) {
        let Some(surface) = self.page_surface() else {
            return;
        };
        // The browser may still show the page before this one: only the one asked for answers.
        let wanted = self
            .page_load_url()
            .split('#')
            .next()
            .unwrap_or_default()
            .to_string();
        // A card that grows over the page's picture needs all of the page in it.
        let at_once = self.look().at_once;
        let (script, again) = if at_once {
            (PAGE_READABLE_SCRIPT, 8)
        } else {
            (PAGE_LAID_OUT_SCRIPT, 40)
        };
        let script = script.replace("__URL__", &json!(wanted).to_string());
        let card = self.look().card().to_string();
        let picturing = Some(cx.spawn(async move |this, cx| {
            // A slow page keeps its title on screen meanwhile. One that did not open or never answers
            // is shown as it is.
            let asked_at = Instant::now();
            while asked_at.elapsed() < PAGE_GIVEN_UP {
                let asked =
                    surface.read_with(cx, |surface, _| surface.evaluate_page_script(&script));
                if let Some(mut asked) = asked
                    && let Ok(Some(answer)) = (&mut asked.settled).await
                    && answer != "other"
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(again))
                    .await;
            }
            let stood = this.update(cx, |this, cx| {
                let look = this.look_mut();
                if !at_once || !look.room_stands() || look.card() != card {
                    return false;
                }
                look.page_is_ready(None);
                look.page_stands();
                this.redraw_deck(cx);
                true
            });
            if stood.unwrap_or(true) {
                return;
            }
            let Ok(picture) = this.update(cx, |this, cx| this.picture_catch_up_page(cx)) else {
                return;
            };
            let picture = match picture {
                Some(picture) => picture.await,
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                if this.look().card() != card {
                    return;
                }
                this.look_mut().page_is_ready(picture);
                if at_once {
                    this.look_mut().page_stands();
                }
                this.redraw_deck(cx);
            });
        }));
        self.page_behind().picturing = picturing;
    }

    #[cfg(not(ghostex_web))]
    /// The page of the card that just came was loaded beforehand, and `still` is its picture at
    /// `size`. A card that grows over it needs one, so without it the page is pictured as ever.
    fn page_came_ready(&mut self, still: Option<Arc<RenderImage>>, size: gpui::Size<Pixels>) {
        let look = self.look_mut();
        if still.is_none() && !(look.at_once && look.room_stands()) {
            return;
        }
        look.wants_picture = false;
        look.page_is_ready(still);
        look.still_size = size;
        if look.at_once {
            look.page_stands();
        }
    }

    #[cfg(not(ghostex_web))]
    /// CDXC:Inbox 2026-12-24 WHY:
    /// A page's own view (Linux, macOS and Windows alike) is put in its place while the frame around it is still being drawn, so a page that rode out with its card ran ahead of it and showed twice. Its card carries the latest picture of it instead: first under the page, where the page still stands, and from the next frame on alone.
    fn carry_page_out(&mut self, cx: &mut Context<Self>) {
        let look = self.look();
        if !look.leaves {
            self.look_mut().carried &= self.look().aside > px(0.0);
            return;
        }
        if look.carried {
            return;
        }
        let picture = self.page_surface().and_then(|surface| {
            let surface = surface.read(cx);
            (!surface.is_windowless())
                .then(|| surface.current_picture())
                .flatten()
        });
        if let Some(picture) = picture {
            let look = self.look_mut();
            look.page_is_ready(Some(picture));
            look.carried = true;
        }
    }

    #[cfg(not(ghostex_web))]
    /// The page as it stands now.
    fn picture_catch_up_page(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Task<Option<Arc<RenderImage>>>> {
        let shot = self
            .page_surface()?
            .read(cx)
            .browser()?
            .capture_viewport()?;
        Some(cx.spawn(async move |_, cx| {
            // Moved in whole: dropping the rest of it would stop listening for its answer.
            let mut shot = shot;
            let answer = (&mut shot.picture).await;
            drop(shot);
            let data = answer.ok().flatten()?;
            cx.background_executor()
                .spawn(async move { decode_page_picture(&data).ok() })
                .await
        }))
    }

    /// Nothing to keep: every paint tells the web build's frame its place in the picture.
    #[cfg(ghostex_web)]
    fn place_catch_up_backdrop(&mut self, _: gpui::Point<Pixels>, _: bool, _: &mut Context<Self>) {}

    /// The web build's frame itself moves with its card, so no picture stands in for it.
    #[cfg(ghostex_web)]
    fn picture_catch_up_page(
        &mut self,
        _: &mut Context<Self>,
    ) -> Option<gpui::Task<Option<Arc<RenderImage>>>> {
        None
    }
}
