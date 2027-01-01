//! The Live pages around the one on screen, each in a hidden browser of its own: the next two, laid
//! out before their cards come, and the one before, for a way back. live_page.rs draws whichever
//! comes on screen.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User, shown three ways to open Live pages at once (W96), picked "Keep the next two pages open": "While you read a page, Ghostex opens the next two out of sight. They sleep until you get to them." So a waiting page is laid out at its real size and then put away as a hidden page: it draws nothing, makes no sound and does not count as seen. Ones that were not picked: a picture of the page first, which dimmed when the real page took over on the Mac, and only taking the waiting out, which still showed an empty card.

use std::cell::{Cell, RefCell};
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::{Either, select};
use ghostex_gx_core::{InboxList, InboxMark, InboxRun, InboxRunEntry, InboxRunPhase, SessionKey};
use gpui::{
    AnyElement, Context, Entity, IntoElement as _, ParentElement as _, Pixels, Point, RenderImage,
    Size, Styled as _, Task, Window, div, point, px, size,
};
use serde_json::json;

use super::bar::BAR_HEIGHT;
use super::live_page::{PageView, Shown, base_of, load_url};
use crate::app::element::{CefSurface, decode_page_picture};
use crate::app::helpers::cef_parent_native_view;
use crate::app::native_chat::card_deck::{CardDeck as _, PAGE_LAID_OUT_SCRIPT, PageBehind};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::at;
use crate::app::visual_page_modal_lifecycle::ResolvedVisualPageUrl;

/// How many of the next pages are kept open.
const AHEAD: usize = 2;
/// How many are looked at for them, since some may not open.
const LOOKED_AT: usize = 5;
/// The page on screen comes first: a next one is opened this long after there was room for it.
const AFTER: Duration = Duration::from_millis(250);
/// A page that takes longer than this no longer holds up the one after it, and one that is not
/// there after `GIVEN_UP` is left out for `LEFT_OUT`.
const SLOW: Duration = Duration::from_millis(1500);
const GIVEN_UP: Duration = Duration::from_secs(10);
const LEFT_OUT: Duration = Duration::from_secs(5 * 60);
/// A page that left the screen has this long to save what was typed on it before it is closed to
/// make room.
const SAVES: Duration = Duration::from_secs(2);
/// With no page that takes its place it has this long: an answer with pictures is still on its way
/// for a while after the reader sent it and went on. After that it can send nothing.
pub(super) const SENDS: Duration = Duration::from_secs(30);
/// The pages are closed once Ghostex was not in front for this many minutes.
const IDLE_MINUTES: u32 = 10;

/// What plays stops when its page is put away. What started by itself on a page nobody saw yet
/// starts when it is shown.
const PAGE_RESTS: &str = "for(const m of document.querySelectorAll('audio,video'))if(!m.paused){m.pause();if(m.autoplay)m.dataset.gxRests='';}";
const PAGE_WAKES: &str = "for(const m of document.querySelectorAll('[data-gx-rests]')){delete m.dataset.gxRests;m.play().catch(()=>{});}";

/// Whose page a browser shows.
#[derive(Clone, PartialEq)]
pub(super) struct PageOf {
    /// The item's key in the run.
    item: String,
    session: SessionKey,
    url: String,
    /// What the list said of it. A page that was sent, taken back or changed since is loaded again.
    stood: u64,
}

impl PageOf {
    fn new(run: &InboxRun, entry: &InboxRunEntry) -> Option<Self> {
        let url = entry.row["page"]["url"].as_str()?.to_string();
        let mut stood = std::hash::DefaultHasher::new();
        for field in ["page", "at", "refused"] {
            entry.row[field].to_string().hash(&mut stood);
        }
        Some(Self {
            item: entry.key.clone(),
            session: run.session(entry)?,
            url,
            stood: stood.finish(),
        })
    }
}

#[derive(Default)]
pub(super) struct PagesAhead {
    /// The next pages, in the order they were opened.
    next: Vec<NextPage>,
    last: Option<LastPage>,
    plan: Option<Plan>,
    /// Pages that did not open, by address, and when that was seen.
    failed: Vec<(String, Instant)>,
    /// The size a page would have now, and since when.
    size: Option<(Size<Pixels>, Instant)>,
    /// A notice stands over the page on screen, which has less room for that time.
    noticed: bool,
    starts: Option<Task<()>>,
    /// Closes the pages while nobody is there, until Ghostex is in front again.
    idle: Option<Task<()>>,
    closed: bool,
}

/// A page nobody saw yet.
struct NextPage {
    view: PageView,
    place: Place,
    since: Instant,
    /// Laid out and put away. Its picture is for a card that still moves when it comes.
    ready: bool,
    still: Option<Arc<RenderImage>>,
    _opens: Task<()>,
}

/// The page that was on screen before.
struct LastPage {
    view: PageView,
    left: Instant,
    /// It can be shown again as it is.
    shows: bool,
}

/// Which pages come next, worked out again when the run or the list changed.
struct Plan {
    of: PlanOf,
    /// The page on screen, when the run is on one.
    here: Option<PageOf>,
    next: Vec<PageOf>,
    /// The page that was on screen before can still be shown as it is.
    keeps_last: bool,
}

#[derive(Clone)]
enum PlanOf {
    Run(Rc<InboxRun>),
    /// No Catch up is open: the pages it would start with.
    List(Rc<InboxList>),
}

impl PlanOf {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Run(a), Self::Run(b)) => Rc::ptr_eq(a, b),
            (Self::List(a), Self::List(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Where a page stands once its card has its full size.
#[derive(Clone, Copy)]
struct Place {
    size: Size<Pixels>,
    at: Point<Pixels>,
    /// Seen on a page in this very layout, not worked out for one.
    seen: bool,
}

/// What `Place` depends on: the Inbox's own size and text size, whether a list stands beside a page,
/// and whether the page is alone in the window.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    inbox: Size<Pixels>,
    text: Pixels,
    list: bool,
    alone: bool,
}

thread_local! {
    /// Where a page stood last, for the first one of the next Catch up.
    static STOOD: Cell<Option<(Layout, Place)>> = const { Cell::new(None) };
}

fn put_to_rest(surface: &Entity<CefSurface>, cx: &mut gpui::App) {
    surface.update(cx, |surface, _| {
        surface.execute_app_owned_script(PAGE_RESTS);
        surface.set_waiting(true);
        surface.set_muted(true);
        surface.set_visible(false);
    });
}

/// Closes a page the reader went on from, once what they sent or typed there had the time to land:
/// closing a page ends the task that hears it.
fn let_page_go(page: LastPage, cx: &mut Context<InboxPage>) {
    let rest = SAVES.saturating_sub(page.left.elapsed());
    cx.spawn(async move |_, cx| {
        cx.background_executor().timer(rest).await;
        drop(page);
    })
    .detach();
}

impl PagesAhead {
    /// Closes every page that is not on screen, and the one about to be opened stays closed.
    pub(super) fn close(&mut self, cx: &mut Context<InboxPage>) {
        self.starts = None;
        self.next.clear();
        if let Some(last) = self.last.take() {
            let_page_go(last, cx);
        }
    }

    fn is_empty(&self) -> bool {
        self.next.is_empty() && self.last.is_none()
    }

    fn has(&self, load: &str) -> bool {
        (self.next.iter().map(|page| &page.view))
            .chain(self.last.as_ref().map(|last| &last.view))
            .any(|view| base_of(&view.load) == base_of(load))
    }

    /// The size a page will have. None while it changes, as in a window that is being resized.
    fn settled_size(&self) -> Option<Size<Pixels>> {
        let (size, since) = self.size?;
        (since.elapsed() >= AFTER).then_some(size)
    }

    /// Whether a page is on its way that the next one should wait for.
    fn is_opening(&self) -> bool {
        (self.next.iter()).any(|page| !page.ready && page.since.elapsed() < SLOW)
    }
}

impl InboxPage {
    /// Before the page is drawn: closes the pages that are not next any more or have changed, and
    /// opens the ones that are.
    pub(in crate::app::native_inbox) fn keep_pages_ahead(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plan_pages(cx);
        self.close_old_pages(cx);
        self.note_page_place(cx);
        let ahead = &mut self.run_view.live.ahead;
        if ahead.closed && window.is_window_active() {
            ahead.closed = false;
        }
        // Pages of another size are closed once it is known which one they need.
        let resized = !ahead.next.is_empty() && ahead.settled_size().is_none();
        if ahead.starts.is_none() && (resized || self.page_to_open(cx).is_some()) {
            self.run_view.live.ahead.starts = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(AFTER).await;
                // An Inbox that was open when Ghostex closed is back before any browser can be made.
                while !crate::cef::context_initialized() {
                    cx.background_executor().timer(4 * AFTER).await;
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    this.run_view.live.ahead.starts = None;
                    this.open_next_page(window, cx);
                    cx.notify();
                });
            }));
        }
    }

    fn plan_pages(&mut self, cx: &gpui::App) {
        let of = match self.run(cx) {
            Some(run) => PlanOf::Run(run),
            None => PlanOf::List(self.list(cx)),
        };
        let ahead = &mut self.run_view.live.ahead;
        if (ahead.plan.as_ref()).is_some_and(|plan| plan.of.same(&of)) {
            return;
        }
        let (run, next) = match &of {
            PlanOf::Run(run) => (run.clone(), run.pages_to_come(LOOKED_AT)),
            PlanOf::List(list) => {
                let (run, next) = InboxRun::first_pages(list, LOOKED_AT);
                (Rc::new(run), next)
            }
        };
        let here = (run.step())
            .filter(|_| run.phase == InboxRunPhase::Item)
            .and_then(|step| PageOf::new(&run, step.entry));
        let last = ahead.last.as_ref().and_then(|last| last.view.of.as_ref());
        let keeps_last = last.is_some_and(|last| {
            run.entry(&last.item).is_some_and(|entry| {
                !entry.gone
                    && entry.mark.is_none_or(|mark| mark == InboxMark::Later)
                    && PageOf::new(&run, entry).as_ref() == Some(last)
            })
        });
        let next = (next.iter())
            .filter_map(|entry| PageOf::new(&run, entry))
            .collect();
        ahead.plan = Some(Plan {
            of,
            here,
            next,
            keeps_last,
        });
    }

    /// The next pages with their addresses, without those that did not open.
    fn next_pages(&self, cx: &gpui::App) -> Vec<(PageOf, String, Shown)> {
        let ahead = &self.run_view.live.ahead;
        let light = self.palette(cx).light;
        let pages = ahead.plan.iter().flat_map(|plan| &plan.next);
        pages
            .filter_map(|of| {
                let (load, shown) = self.page_address(&of.session, &of.url, light, cx)?;
                Some((of.clone(), load, shown))
            })
            .filter(|(_, load, _)| {
                !(ahead.failed.iter()).any(|(failed, at)| failed == load && at.elapsed() < LEFT_OUT)
            })
            .take(AHEAD)
            .collect()
    }

    fn page_address(
        &self,
        session: &SessionKey,
        url: &str,
        light: bool,
        cx: &gpui::App,
    ) -> Option<(String, Shown)> {
        let machine = (session.machine.remote_id()).unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
        let app = self.app.upgrade()?;
        let resolved =
            (app.read(cx)).resolve_machine_visual_page_url(machine, &session.project_id, url);
        let ResolvedVisualPageUrl::Ready {
            url,
            remote_project,
            ..
        } = resolved
        else {
            return None;
        };
        let load = load_url(&url, light)?;
        let remote = remote_project;
        let shown = Shown {
            url,
            remote,
            reached: false,
            left: None,
        };
        Some((load, shown))
    }

    /// Only what is next and unchanged stays, at the size it will have. gxserver masks a page when
    /// it is loaded, so one from before Broadcast mode went on or off goes too.
    fn close_old_pages(&mut self, cx: &gpui::App) {
        if self.run_view.live.ahead.is_empty() {
            return;
        }
        let light = self.palette(cx).light;
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        let wanted = self.next_pages(cx);
        let same_address = |view: &PageView| {
            view.of.as_ref().is_some_and(|of| {
                (self.page_address(&of.session, &of.url, light, cx))
                    .is_some_and(|(load, _)| load == view.load)
            })
        };
        let size = self.run_view.live.ahead.settled_size();
        let plan = self.run_view.live.ahead.plan.as_ref();
        let here = plan.and_then(|plan| plan.here.as_ref());
        let next: Vec<bool> = (self.run_view.live.ahead.next.iter())
            .map(|page| {
                let of = page.view.of.as_ref();
                page.view.broadcast == broadcast
                    && (here == of || wanted.iter().any(|(wanted, _, _)| Some(wanted) == of))
                    && size.is_none_or(|size| size == page.place.size)
                    && same_address(&page.view)
            })
            .collect();
        let last = (self.run_view.live.ahead.last.as_ref()).is_some_and(|last| {
            plan.is_some_and(|plan| plan.keeps_last)
                && last.view.broadcast == broadcast
                && same_address(&last.view)
        });
        let ahead = &mut self.run_view.live.ahead;
        let mut stays = next.into_iter();
        ahead.next.retain(|_| stays.next().unwrap_or(false));
        if let Some(page) = &mut ahead.last {
            page.shows = last;
        }
        ahead
            .last
            .take_if(|page| !page.shows && page.left.elapsed() >= SENDS);
    }

    /// The first of the next pages that is not open yet, when there is a reason to open it now.
    fn page_to_open(&self, cx: &gpui::App) -> Option<(PageOf, String, Shown)> {
        let live = &self.run_view.live;
        let ahead = &live.ahead;
        let on_screen = !live.hidden && live.view.surface.is_some();
        if ahead.closed || ahead.is_opening() || (on_screen && !self.look().page_settled(SLOW)) {
            return None;
        }
        (self.next_pages(cx).into_iter())
            .find(|(_, load, _)| !ahead.has(load) && base_of(&live.view.load) != base_of(load))
    }

    fn open_next_page(&mut self, window: &Window, cx: &mut Context<Self>) {
        let ahead = &mut self.run_view.live.ahead;
        ahead.failed.retain(|(_, at)| at.elapsed() < LEFT_OUT);
        let settled = ahead.settled_size().is_some();
        let (Some((of, load, shown)), Some(place), true) =
            (self.page_to_open(cx), self.page_place(), settled)
        else {
            return;
        };
        let Ok(parent) = cef_parent_native_view(window) else {
            return;
        };
        let mut view = PageView {
            of: Some(of),
            load: load.clone(),
            behind: PageBehind::standing(place.at, self.palette(cx).light),
            ..PageView::default()
        };
        *view.shown.borrow_mut() = shown;
        if !self.make_page_browser(&mut view, parent, cx) {
            self.run_view.live.ahead.failed.push((load, Instant::now()));
            return;
        }
        // The background is given to the page that `live.view` holds.
        let on_screen = std::mem::replace(&mut self.run_view.live.view, view);
        self.keep_catch_up_backdrop(cx);
        let view = std::mem::replace(&mut self.run_view.live.view, on_screen);
        let Some(surface) = view.surface.clone() else {
            return;
        };
        surface.update(cx, |surface, _| {
            surface.set_waiting(true);
            surface.set_muted(true);
        });
        let opens = cx.spawn(async move |this, cx| {
            let laid_out = Box::pin(lay_out(surface.clone(), load, cx.clone()));
            let answer = match select(laid_out, cx.background_executor().timer(SLOW)).await {
                Either::Left((answer, _)) => answer,
                Either::Right((_, laid_out)) => {
                    // The next one starts meanwhile.
                    let _ = this.update(cx, |_, cx| cx.notify());
                    let rest = cx.background_executor().timer(GIVEN_UP - SLOW);
                    match select(laid_out, rest).await {
                        Either::Left((answer, _)) => answer,
                        Either::Right(_) => None,
                    }
                }
            };
            let _ = this.update(cx, |this, cx| this.next_page_opened(&surface, answer, cx));
        });
        self.run_view.live.ahead.next.push(NextPage {
            view,
            place,
            since: Instant::now(),
            ready: false,
            still: None,
            _opens: opens,
        });
        self.watch_idle_pages(cx);
    }

    /// The page in `surface` is laid out, with its picture, or did not open.
    fn next_page_opened(
        &mut self,
        surface: &Entity<CefSurface>,
        answer: Option<Option<Arc<RenderImage>>>,
        cx: &mut Context<Self>,
    ) {
        let ahead = &mut self.run_view.live.ahead;
        let Some(index) =
            (ahead.next.iter()).position(|page| page.view.surface.as_ref() == Some(surface))
        else {
            return;
        };
        match answer {
            Some(still) => {
                let page = &mut ahead.next[index];
                page.still = still;
                page.ready = true;
                put_to_rest(surface, cx);
            }
            // The task that runs this goes with it, after its last step.
            None => {
                let page = ahead.next.remove(index);
                ahead.failed.push((page.view.load.clone(), Instant::now()));
                cx.defer(move |_| drop(page));
            }
        }
        cx.notify();
    }

    /// Before the item's card is drawn: its page, when it is open already, takes the place of the
    /// one on screen, which is kept for a way back. `plain` when nothing stands over the page.
    pub(super) fn bring_page(
        &mut self,
        session: &SessionKey,
        url: &str,
        light: bool,
        plain: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((load, _)) = self.page_address(session, url, light, cx) else {
            return;
        };
        self.let_go_of_sent_page(cx);
        let place = self.page_place();
        let live = &mut self.run_view.live;
        live.ahead.noticed = !plain;
        if base_of(&live.view.load) == base_of(&load) {
            return;
        }
        let here = live.ahead.plan.as_ref().and_then(|plan| plan.here.clone());
        let is_it = |view: &PageView| base_of(&view.load) == base_of(&load);
        let mut came = None;
        if let Some(index) = (live.ahead.next.iter()).position(|page| is_it(&page.view)) {
            let page = live.ahead.next.remove(index);
            let fits = plain
                && page.place.seen
                && place.is_some_and(|place| place.seen && place.size == page.place.size);
            came = Some((page.view, page.still, page.ready && fits));
        } else if let Some(last) = live
            .ahead
            .last
            .take_if(|last| last.shows && is_it(&last.view))
        {
            came = Some((last.view, None, true));
        } else if live.view.surface.is_none() {
            // Not a page that was expected: the browser of the one before loads it.
            if let Some(last) = (live.ahead.last).take_if(|last| last.left.elapsed() >= SENDS) {
                let _ = live.change_view(last.view, cx);
            }
        }
        let Some((view, still, ready)) = came else {
            let live = &mut self.run_view.live;
            live.view.of = here;
            if let Some(surface) = &live.view.surface {
                surface.update(cx, |surface, _| {
                    surface.set_waiting(false);
                    surface.set_muted(false);
                });
            }
            return;
        };
        let surface = view.surface.clone();
        let left = live.change_view(view, cx);
        live.hidden = false;
        self.put_page_away(left, cx);
        if let Some(surface) = surface {
            surface.update(cx, |surface, _| {
                surface.set_waiting(false);
                surface.set_muted(false);
                surface.execute_app_owned_script(PAGE_WAKES);
            });
        }
        if let (true, Some(place)) = (ready, place) {
            self.page_came_ready(still, place.size);
        }
    }

    /// A page an Undo brought back is loaded again: where it is open still, it says it was sent.
    fn let_go_of_sent_page(&mut self, cx: &mut Context<Self>) {
        let back = (self.app.upgrade())
            .and_then(|app| app.update(cx, |app, _| app.take_inbox_page_back()));
        let Some(back) = back else { return };
        let is_it = |view: &PageView| {
            crate::app::window::visual_page_modal::page_id(&view.load)
                .is_some_and(|id| id.eq_ignore_ascii_case(&back))
        };
        let live = &mut self.run_view.live;
        live.view.again = is_it(&live.view);
        if let Some(last) = live.ahead.last.take_if(|last| is_it(&last.view)) {
            cx.defer(move |_| drop(last));
        }
        live.ahead.next.retain(|page| !is_it(&page.view));
    }

    /// A page that sends answers while the reader is not at it is closed, and is not opened ahead
    /// for a while: the reader finds it as it was, with nothing sent.
    pub(super) fn leave_page_out(&mut self, shown: &Rc<RefCell<Shown>>, cx: &mut Context<Self>) {
        let ahead = &mut self.run_view.live.ahead;
        let is_it = |view: &PageView| Rc::ptr_eq(&view.shown, shown);
        if let Some(last) = ahead.last.take_if(|last| is_it(&last.view)) {
            ahead.failed.push((last.view.load.clone(), Instant::now()));
            cx.defer(move |_| drop(last));
        }
        let Some(index) = ahead.next.iter().position(|page| is_it(&page.view)) else {
            return;
        };
        let page = ahead.next.remove(index);
        ahead.failed.push((page.view.load.clone(), Instant::now()));
        // This runs in a task of the page's own.
        cx.defer(move |_| drop(page));
        cx.notify();
    }

    /// The page leaves the screen, and waits for a way back to it.
    pub(super) fn put_page_away(&mut self, view: PageView, cx: &mut Context<Self>) {
        let Some(surface) = &view.surface else {
            return;
        };
        put_to_rest(surface, cx);
        view.shown.borrow_mut().left = Some(Instant::now());
        let ahead = &mut self.run_view.live.ahead;
        let before = ahead.last.replace(LastPage {
            view,
            left: Instant::now(),
            shows: false,
        });
        if let Some(before) = before {
            let_page_go(before, cx);
        }
        // Whether it can still be shown is worked out anew.
        ahead.plan = None;
        self.watch_idle_pages(cx);
    }

    /// Closes the hidden pages once Ghostex was not in front for a while.
    fn watch_idle_pages(&mut self, cx: &mut Context<Self>) {
        if self.run_view.live.ahead.idle.is_some() {
            return;
        }
        self.run_view.live.ahead.idle = Some(cx.spawn(async move |this, cx| {
            let mut minutes = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let goes_on = this.update(cx, |this, cx| {
                    minutes = if cx.active_window().is_some() {
                        0
                    } else {
                        minutes + 1
                    };
                    let ahead = &mut this.run_view.live.ahead;
                    if minutes >= IDLE_MINUTES {
                        ahead.close(cx);
                        ahead.closed = true;
                    }
                    if ahead.is_empty() {
                        ahead.idle = None;
                    }
                    !ahead.is_empty()
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    /// The pages that are being laid out, at their size beside the window's left edge. One that is
    /// put away needs no place.
    pub(in crate::app::native_inbox) fn pages_being_opened(&self) -> Vec<AnyElement> {
        let mut left = px(-600.0);
        (self.run_view.live.ahead.next.iter())
            .filter(|page| !page.ready)
            .filter_map(|page| {
                let surface = page.view.surface.clone()?;
                left -= page.place.size.width + px(40.0);
                Some(
                    div()
                        .absolute()
                        .left(left)
                        .top_0()
                        .w(page.place.size.width)
                        .h(page.place.size.height)
                        .child(surface)
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn page_layout(&self) -> Option<Layout> {
        Some(Layout {
            inbox: self.page_bounds.get()?.size,
            text: at(1.0),
            list: self.has_run_list() && !self.look().is_bare(),
            alone: self.look().is_bare(),
        })
    }

    /// Remembers where the page on screen stands, and since when a page would have the size it has
    /// now. The next page has the usual room, also while a notice or a reply takes some of it.
    fn note_page_place(&mut self, cx: &gpui::App) {
        let live = &self.run_view.live;
        let size = self.look().page_size();
        if !(live.hidden || live.ahead.noticed || self.run_view.reply.is_some())
            && self.run(cx).is_some()
            && size.width > px(0.0)
            && let (Some(at), Some(layout)) = (live.view.behind.place(), self.page_layout())
        {
            let place = Place {
                size,
                at,
                seen: true,
            };
            STOOD.set(Some((layout, place)));
        }
        let now = self.page_place().map(|place| place.size);
        let ahead = &mut self.run_view.live.ahead;
        if ahead.size.map(|(size, _)| size) != now {
            ahead.size = now.map(|size| (size, Instant::now()));
        }
    }

    /// Where a page that comes now would stand.
    fn page_place(&self) -> Option<Place> {
        let layout = self.page_layout()?;
        if let Some((then, place)) = STOOD.get() {
            if then == layout {
                return Some(place);
            }
            if (then.text, then.list, then.alone) == (layout.text, layout.list, layout.alone) {
                // The room around a page is as wide as it was.
                return Some(Place {
                    size: size(
                        place.size.width + layout.inbox.width - then.inbox.width,
                        place.size.height + layout.inbox.height - then.inbox.height,
                    ),
                    seen: false,
                    ..place
                });
            }
        }
        // None stood in such a room yet. This is near enough to load a page; it is laid out again
        // once its card is there.
        let origin = self.page_bounds.get()?.origin;
        let list = at(if layout.list {
            self.run_list_width()
        } else {
            0.0
        });
        // Without a list the card's line lies outside on the left too (`Edges` in look.rs).
        let line = px(if layout.list { 1.0 } else { 0.0 });
        let (over, under) = match layout.alone {
            true => (px(0.0), px(0.0)),
            false => (self.top_height() + px(1.0), at(BAR_HEIGHT)),
        };
        Some(Place {
            size: size(
                (layout.inbox.width - list - line).floor(),
                (layout.inbox.height - over - under).floor(),
            ),
            at: point(origin.x + list + line, (origin.y + over).round()),
            seen: false,
        })
    }
}

/// Waits until the page is laid out, and takes its picture. `None` when it did not open.
async fn lay_out(
    surface: Entity<CefSurface>,
    load: String,
    cx: gpui::AsyncApp,
) -> Option<Option<Arc<RenderImage>>> {
    let script = PAGE_LAID_OUT_SCRIPT.replace("__URL__", &json!(base_of(&load)).to_string());
    loop {
        let asked = surface.read_with(&cx, |surface, _| surface.evaluate_page_script(&script));
        if let Some(mut asked) = asked
            && let Ok(Some(answer)) = (&mut asked.settled).await
        {
            match answer.as_str() {
                "ready" => break,
                "failed" => return None,
                _ => {}
            }
        }
        let wait = Duration::from_millis(40);
        cx.background_executor().timer(wait).await;
    }
    let shot = surface.read_with(&cx, |surface, _| {
        surface
            .browser()
            .and_then(|browser| browser.capture_viewport())
    });
    let Some(mut shot) = shot else {
        return Some(None);
    };
    let Some(data) = (&mut shot.picture).await.ok().flatten() else {
        return Some(None);
    };
    let decoded = cx
        .background_executor()
        .spawn(async move { decode_page_picture(&data).ok() });
    Some(decoded.await)
}
