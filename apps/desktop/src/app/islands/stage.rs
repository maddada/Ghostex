//! The lanes on screen: where their islands are now (`Scene`), what each says and shows (`Face`,
//! from the app), and what the app hears about it (`StageChanged`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ghostex_islands_core::metrics::HEADER_H;
use ghostex_islands_core::spring::Spring;
use ghostex_islands_core::{
    Action, Content, ContentId, ContentKind, Focus, Frame, IslandFrame, LaneId, Lanes, Rect, Row,
    Scene, Size, TileId, Was,
};
use gpui::{
    Bounds, Context, EventEmitter, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, SharedString, Styled as _, Task, WeakEntity, Window, div,
};

use super::bar_buttons::DrawnBar;
use super::body::Body;
use super::driver::Driver;
use super::element::StageElement;
use super::empty_project::EmptyProjects;
use super::from_sidebar::Carried;
use super::new_pane_menu::PinnedView;
use super::page_bar::{Address, PageAsked, PageFace};
use super::page_swipe::Asked;
use super::picture::Pictures;
use super::pointer::Hold;
use super::terminal_computer::TabComputer;
use super::view_menu::ViewRow;
use crate::GhostexGpuiApp;
use crate::app::element::GroundCards;
use crate::app::model::{BrowserFaviconFetchSource, BrowserFaviconImage};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::panel_motion::{panel_motion_duration, panel_motion_pace};

/// What an island's bar says about its session, page or view, and the live view of it once there is one.
#[derive(Clone)]
pub(crate) struct Face {
    pub(super) title: SharedString,
    /// Its agent's.
    pub(super) icon: Option<&'static str>,
    /// A Classic view's icon path (titlebar/*.svg).
    pub(super) view_icon: Option<&'static str>,
    pub(super) terminal: bool,
    /// Where a terminal runs, while there is more than one computer.
    pub(super) computer: Option<TabComputer>,
    /// What only a page has.
    pub(super) page: Option<PageFace>,
    /// A sound of this chat plays (`sound_player/`).
    pub(super) heard: bool,
    /// What the menu can do with a view, besides what it can with any island.
    pub(super) view_rows: Vec<ViewRow>,
    pub(super) dot: Option<Hsla>,
    /// What the dot means, in a word.
    pub(super) doing: Option<&'static str>,
    /// The session can be shown as its chat and as its terminal.
    pub(super) both: bool,
    pub(super) body: Option<Body>,
}

/// A page's own icon: what is known of it, and where it is fetched from.
#[derive(Clone, PartialEq)]
pub(super) struct Favicon {
    pub(super) image: Option<BrowserFaviconImage>,
    pub(super) fetch: Option<BrowserFaviconFetchSource>,
}

/// Where the strip rests in the stage: past the sidebar's edge or the window's lights on the left,
/// and off the window's other edges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    pub(super) left: f32,
    pub(super) margin: f32,
    /// How much wider the strip is where the sidebar beside it comes to rest: the islands are laid
    /// out for that width before it moves.
    pub(super) to_come: f32,
    /// How far the window's lights reach into the stage from its top-left corner.
    pub(super) lights: Option<(f32, f32)>,
    /// How far the window's own buttons reach into the strip from its right edge (caption.rs).
    pub(super) caption: f32,
}

/// The lanes show or hold other sessions than before, another one or none has the focus, or something
/// else that is saved changed.
pub(crate) struct StageChanged;

/// A text field of the stage gave the keyboard back.
pub(crate) struct KeyboardLeft;

/// A button or a menu row wants this closed. The app does it (`islands_close`), which may have to ask.
pub(crate) struct CloseAsked(pub(super) Action);

/// A menu row wants the session shown as its other view.
pub(crate) struct OtherViewAsked(pub(super) ContentId);

/// A menu row wants the session in a window of its own.
pub(crate) struct PopOutAsked(pub(super) ContentId);

/// The `+` behind an island's tabs wants a new tab added inside that same island.
pub(crate) struct AddTabAsked(pub(super) TileId);

/// Where the window is among its lanes, as `StageChanged` last said.
#[derive(Clone, Copy, PartialEq)]
struct Whereabouts {
    lane: Option<LaneId>,
    focus: Focus,
    scroll: f32,
    focused: Option<ContentId>,
    zoomed: bool,
}

pub(crate) struct IslandsStage {
    /// For the header's controls in a bar (`bar_buttons`).
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(crate) scene: Scene,
    pub(super) place: Place,
    /// How big the bars and names are drawn: the chat's zoom, as of this frame.
    pub(super) scale: f32,
    pub(super) driver: Driver,
    pub(super) held: Option<Hold>,
    /// The pane whose bar the middle button went down on.
    pub(super) middle_pressed: Option<TileId>,
    /// Where the middle button closed a tab, until the pointer moves away.
    pub(super) middle_closed_tab: Option<gpui::Point<Pixels>>,
    /// The last click closed a tab or a pane. A second one right after it is no double-click on
    /// the bar that is under the pointer then.
    pub(super) click_closed: bool,
    /// The last swipe or turn of the wheel was for a bar's tabs.
    pub(super) tabs_scrolled: bool,
    /// The last swipe has ended and what still comes of it coasts.
    pub(super) fingers_left: bool,
    /// The sidebar's row that is over the strip.
    pub(super) carried: Option<Carried>,
    /// The Escape being handled let go of something, which is all it does.
    pub(super) escape_used: bool,
    /// Where the stage was last drawn in the window.
    pub(super) origin: gpui::Point<Pixels>,
    pub(super) size: gpui::Size<Pixels>,
    /// Over the whole stage as it was last drawn, above the islands.
    pub(super) lid: Option<gpui::Hitbox>,
    /// The last frame showed the closed hand of a dragged island.
    pub(super) closed_hand: Cell<bool>,
    /// When fingers last pinched, while they are.
    pub(super) pinched: Option<Instant>,
    faces: HashMap<ContentId, Face>,
    /// With nothing open: a chat is being started.
    pub(super) chat_comes: bool,
    pub(super) empty: EmptyProjects,
    /// The page whose address is being typed.
    pub(super) address: Option<Address>,
    /// The page the last swipe began over.
    pub(super) asked: Option<Asked>,
    /// The strip was coasting when the app last heard of it.
    coasted: bool,
    /// The lanes changed since `StageChanged` last said so.
    changed: bool,
    whereabouts: Option<Whereabouts>,
    /// Runs when something is due although nothing moves (`Scene::wakes_in`).
    pub(super) due: Option<Task<()>>,
    on_screen: BTreeSet<ContentId>,
    /// The chats are kept from putting anything up while they slide.
    pub(super) hushed: bool,
    /// The chats know that the overview shows pictures of them.
    pub(super) pictured: bool,
    /// The islands move or something of them is held, so the app puts off what it can.
    pub(super) under_way: bool,
    /// The islands slide or change their size, so a terminal keeps the size it has.
    pub(super) busy: Rc<Cell<bool>>,
    pub(super) pictures: RefCell<Pictures>,
    pub(super) bars: RefCell<HashMap<TileId, DrawnBar>>,
    /// The views in the bar of the pane the user is in (new_pane_menu.rs).
    pub(super) pinned_views: Vec<PinnedView>,
    /// Where New pane is while nothing is open, for its menu.
    pub(super) first_pane: MenuOwner,
    /// Where the islands are, for the ground's tint to leave out.
    pub(super) ground_cards: GroundCards,
    /// The trigger id of the currently open native menu, so a chat island's bar keeps its buttons
    /// visible while its menu is open.
    pub(super) open_menu_trigger: Option<String>,
    /// The pane whose row in the sidebar is under the pointer (open_rows.rs).
    pub(super) pointed_at: Option<ContentId>,
}

/// The islands stopped sliding, so what waited for that can go on.
pub(crate) struct SlideEnded;

/// Nothing moves any more, and the islands were drawn where they are now.
pub(crate) struct CameToRest;

impl EventEmitter<SlideEnded> for IslandsStage {}
impl EventEmitter<CameToRest> for IslandsStage {}
impl EventEmitter<StageChanged> for IslandsStage {}
impl EventEmitter<KeyboardLeft> for IslandsStage {}
impl EventEmitter<CloseAsked> for IslandsStage {}
impl EventEmitter<OtherViewAsked> for IslandsStage {}
impl EventEmitter<PopOutAsked> for IslandsStage {}
impl EventEmitter<PageAsked> for IslandsStage {}
impl EventEmitter<AddTabAsked> for IslandsStage {}

impl IslandsStage {
    pub(super) fn new(app: WeakEntity<GhostexGpuiApp>, lanes: Lanes) -> Self {
        Self {
            app,
            scene: Scene::new(lanes),
            place: Place::default(),
            scale: 1.0,
            driver: Driver::new(),
            held: None,
            middle_pressed: None,
            middle_closed_tab: None,
            click_closed: false,
            tabs_scrolled: false,
            fingers_left: false,
            carried: None,
            escape_used: false,
            origin: gpui::Point::default(),
            size: gpui::Size::default(),
            lid: None,
            closed_hand: Cell::new(false),
            pinched: None,
            faces: HashMap::new(),
            pinned_views: Vec::new(),
            first_pane: MenuOwner::default(),
            chat_comes: true,
            empty: EmptyProjects::default(),
            address: None,
            asked: None,
            coasted: false,
            changed: false,
            whereabouts: None,
            due: None,
            on_screen: BTreeSet::new(),
            hushed: false,
            pictured: false,
            under_way: false,
            busy: Rc::default(),
            pictures: RefCell::default(),
            bars: RefCell::default(),
            ground_cards: GroundCards::default(),
            open_menu_trigger: None,
            pointed_at: None,
        }
    }

    /// The app says what the sessions look like now. A closing island keeps its last look.
    pub(super) fn show(
        &mut self,
        faces: HashMap<ContentId, Face>,
        pinned_views: Vec<PinnedView>,
        place: Place,
    ) {
        self.pinned_views = pinned_views;
        let mut last = std::mem::replace(&mut self.faces, faces);
        for tile in &self.scene.frame().closed {
            let id = tile.content().id;
            if let Some(face) = last.remove(&id) {
                self.faces.entry(id).or_insert(face);
            }
        }
        self.place = place;
    }

    /// Nothing fades any more, and a page plays on for as long as anything holds it.
    pub(super) fn let_closed_pages_go(&mut self) {
        let lanes = &self.scene.lanes;
        self.bars
            .get_mut()
            .retain(|id, _| lanes.tile(*id).is_some());
        self.faces.retain(|id, face| {
            !matches!(face.body, Some(Body::Page(_) | Body::View(_))) || lanes.place(*id).is_some()
        });
    }

    pub(super) fn face(&self, id: ContentId) -> Option<&Face> {
        self.faces.get(&id)
    }

    /// The sessions to keep live: those of the islands in view, and while something moves those that
    /// were a moment ago.
    pub(super) fn on_screen(&self) -> BTreeSet<ContentId> {
        self.on_screen.clone()
    }

    /// The same, the focused island and those beside it before the ones further away.
    pub(super) fn nearest_first(&self) -> Vec<ContentId> {
        let frame = self.scene.frame();
        let center = |island: &IslandFrame| island.rect.center();
        let focused = self.scene.focused().map(|tile| tile.id);
        let of_focus = frame.islands.iter().find(|at| Some(at.tile) == focused);
        let from = of_focus.map_or_else(|| self.scene.view().center(), center);
        let away = |island: &IslandFrame| {
            let at = center(island);
            (at.x - from.x).hypot(at.y - from.y)
        };
        let mut islands = frame.islands.iter().collect::<Vec<_>>();
        islands.sort_by(|a, b| away(a).total_cmp(&away(b)));
        let content = |island: &IslandFrame| {
            let id = self.scene.lanes.tile(island.tile)?.content().id;
            self.on_screen.contains(&id).then_some(id)
        };
        let mut ids = islands.into_iter().filter_map(content).collect::<Vec<_>>();
        let rest = self.on_screen.iter().filter(|id| !ids.contains(id));
        ids.extend(rest.copied().collect::<Vec<_>>());
        ids
    }

    /// The session of every island in this frame.
    pub(super) fn sessions<'a>(
        &'a self,
        frame: &'a Frame,
    ) -> impl Iterator<Item = (ContentId, &'a Face)> {
        frame
            .islands
            .iter()
            .filter(|island| !island.closing)
            .filter_map(|island| {
                let id = self.scene.lanes.tile(island.tile)?.content().id;
                Some((id, self.faces.get(&id)?))
            })
    }

    /// The stage is drawn here now.
    pub(super) fn settle_into(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.origin = bounds.origin;
        self.size = bounds.size;
        self.scale = chat_scale();
        // A bar reaches at least as far down as the window's lights beside it.
        let lights = self.place.lights.map_or(0.0, |(_, bottom)| bottom);
        self.scene.header = (HEADER_H * self.scale).max(lights.min(HEADER_H));
        let stage = Size {
            w: bounds.size.width.as_f32(),
            h: bounds.size.height.as_f32(),
        };
        let Place {
            left,
            margin,
            to_come,
            ..
        } = self.place;
        let mut view = Rect::new(
            left,
            0.0,
            stage.w - left - margin + to_come,
            stage.h - margin,
        );
        // The two sides of the sidebar's edge add up to the same width but for the last bit, which
        // must not lay the lanes out on every frame of its slide.
        if (view.w - self.scene.view().w).abs() < 0.05 {
            view.w = self.scene.view().w;
        }
        self.scene.pace = panel_motion_pace();
        // Settings' Animations is off, or the system's animations are. Without a graphics card a
        // frame takes about a quarter of a second: a slide is four pictures, a jump is one.
        self.scene.reduce_motion =
            cx.reduce_motion() || panel_motion_duration().is_zero() || draws_in_software(window);
        self.scene.set_area(stage, view);
        if self.scene.gliding() {
            self.driver.moving = true;
            self.driver.drawn_at_rest = false;
        }
        self.announce(cx);
    }

    /// The sidebar beside the stage is `width` wide, or goes there from now on (`sent`). Returns it
    /// on its way.
    pub(crate) fn sidebar_is(&mut self, width: f32, sent: bool) -> Spring {
        if sent {
            self.catch_up();
            self.scene.side_to(width);
            self.driver.moving = true;
            self.driver.drawn_at_rest = false;
        } else {
            self.scene.side_at(width);
        }
        self.scene.side()
    }

    /// Runs a key's or a button's action. Returns whether it did anything.
    pub(super) fn act(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        self.change(|scene| scene.act(action), cx)
    }

    fn change(&mut self, change: impl FnOnce(&mut Scene) -> bool, cx: &mut Context<Self>) -> bool {
        self.catch_up();
        let did = change(&mut self.scene);
        if did {
            self.note_change();
            self.nudge(cx);
            self.announce(cx);
        }
        did
    }

    /// Goes to it where it is open, or opens it in `row`.
    /// `order` is the lanes' order with this one among them, so it opens in its place.
    /// Not open yet, it takes the place of the first of `over` that is in front in the strip of `row`.
    pub(super) fn open_content(
        &mut self,
        content: Content,
        row: &Row,
        order: &[LaneId],
        over: &[ContentId],
        cx: &mut Context<Self>,
    ) {
        self.held = None;
        self.catch_up();
        if !order.is_empty() {
            self.scene.arrange(order);
        }
        self.scene.open_over(content, row, over);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Puts it right of `by`, or of the focused island.
    pub(super) fn open_beside(
        &mut self,
        content: Content,
        by: Option<ContentId>,
        go: bool,
        cx: &mut Context<Self>,
    ) {
        self.held = None;
        self.catch_up();
        self.scene.open_beside(content, by, go);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Opens it right of `by` and goes there, with both whole in view when there is room.
    pub(super) fn open_with(&mut self, content: Content, by: ContentId, cx: &mut Context<Self>) {
        self.held = None;
        self.catch_up();
        self.scene.open_beside(content, Some(by), true);
        self.scene.show_with(content.id, by);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Puts it in a tab right behind the one of `by`.
    pub(super) fn open_tab_behind(
        &mut self,
        content: Content,
        by: ContentId,
        go: bool,
        cx: &mut Context<Self>,
    ) {
        self.held = None;
        self.catch_up();
        self.scene.open_tab_behind(content, by, go);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Adds a new active tab directly inside `tile`.
    pub(super) fn open_tab_in(&mut self, tile: TileId, content: Content, cx: &mut Context<Self>) {
        self.held = None;
        self.catch_up();
        self.scene.open_tab_in(tile, content);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// What a close takes out of the lanes.
    pub(super) fn closing(&self, action: Action) -> Vec<Content> {
        let lanes = &self.scene.lanes;
        let (tile, tab) = match action {
            Action::CloseTab(tile, tab) => (lanes.tile(tile), Some(tab)),
            Action::CloseTile(tile) => (lanes.tile(tile), None),
            _ => return Vec::new(),
        };
        let tabs = tile.into_iter().flat_map(|tile| &tile.tabs);
        tabs.filter(|open| tab.is_none_or(|tab| tab == open.id))
            .map(|open| open.content)
            .collect()
    }

    /// Escape: what is being dragged goes back, an island to its place or a gap to the widths it
    /// had. Returns whether something was.
    pub(super) fn put_back(&mut self, cx: &mut Context<Self>) -> bool {
        let dragging = self.scene.dragging();
        if !dragging && !self.scene.resize_cancel() {
            return false;
        }
        self.held = None;
        if dragging {
            self.scene.drag_cancel();
        }
        self.nudge(cx);
        true
    }

    /// The keyboard went into this chat's message box, or into this terminal.
    pub(super) fn focus_content(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let focused = self.scene.focused();
        if focused.is_some_and(|tile| tile.content().id == id) {
            return;
        }
        if let Some(at) = self.scene.lanes.place(id) {
            self.act(Action::SelectTab(at.tile, at.tab), cx);
        }
    }

    /// The focus goes to what a closed page was opened from, while that is in the lane in view.
    pub(super) fn go_back_to(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let lane = self.scene.lanes.current();
        if !self.scene.in_overview() && lane.is_some_and(|lane| lane.place(id).is_some()) {
            self.focus_content(id, cx);
        }
    }

    /// A key came while fingers have the strip or it coasts: what it stops at gets the focus. `None`
    /// when no swipe is at work (`key_goes_where_a_swipe_stops`).
    pub(super) fn focus_where_it_stops(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ContentId> {
        if self.scene.focus_where_it_stops() {
            self.wake(window, cx);
        } else if !self.scene.coasting() {
            return None;
        }
        self.announce(cx);
        self.scene.focused().map(|tile| tile.content().id)
    }

    /// The keyboard goes back to the last island of the lane when nothing had it. Returns whether
    /// that was so.
    pub(super) fn unblur(&mut self, cx: &mut Context<Self>) -> bool {
        self.catch_up();
        let did = self.scene.unblur();
        if did {
            self.nudge(cx);
            self.announce(cx);
        }
        did
    }

    pub(super) fn remove_contents(&mut self, gone: &[ContentId], cx: &mut Context<Self>) {
        self.catch_up();
        for id in gone {
            if self.scene.remove_content(*id) {
                self.note_change();
            }
        }
        self.nudge(cx);
        self.announce(cx);
    }

    /// Opens something where it was before it was closed (`Scene::bring_back`).
    pub(super) fn bring_back(
        &mut self,
        content: Content,
        was: &Was,
        go: bool,
        cx: &mut Context<Self>,
    ) {
        self.held = None;
        self.catch_up();
        self.scene.bring_back(content, was, go);
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// The island of `id` stays as wide as it is, or as one with a `kind` (`Scene::as_wide_as`).
    pub(super) fn as_wide_as(
        &mut self,
        id: ContentId,
        kind: Option<ContentKind>,
        cx: &mut Context<Self>,
    ) {
        self.catch_up();
        self.scene.as_wide_as(id, kind);
        self.nudge(cx);
    }

    /// The same island shows another session from now on.
    pub(super) fn replace_content(&mut self, old: ContentId, new: Content, cx: &mut Context<Self>) {
        if self.scene.replace_content(old, new) {
            if let Some(face) = self.faces.remove(&old) {
                self.faces.insert(new.id, face);
            }
            self.note_change();
            self.nudge(cx);
            self.announce(cx);
        }
    }

    /// Something worth saving happened to the lanes.
    pub(super) fn note_change(&mut self) {
        self.changed = true;
    }

    /// Tells the app when the sessions in view, the focus or the lanes are not what they were.
    pub(super) fn announce(&mut self, cx: &mut Context<Self>) {
        let focused = self.scene.focused().map(|tile| tile.content().id);
        let shown = focused.filter(|_| !self.scene.in_overview());
        self.keep_address_of(shown, cx);
        let mut on_screen = self
            .scene
            .frame()
            .islands
            .iter()
            .filter(|island| !island.closing)
            .filter_map(|island| {
                let id = self.scene.lanes.tile(island.tile)?.content().id;
                // What a swipe only flies past is not woken.
                let wakes = self.on_screen.contains(&id) || !self.scene.comes_by(island.tile);
                wakes.then_some(id)
            })
            .collect::<BTreeSet<_>>();
        if self.driver.moving {
            let open = |id: &&ContentId| self.scene.lanes.place(**id).is_some();
            on_screen.extend(self.on_screen.iter().filter(open));
        }
        if on_screen != self.on_screen {
            self.on_screen = on_screen;
            self.changed = true;
        }
        let lane = self.scene.lanes.current();
        let whereabouts = Some(Whereabouts {
            lane: lane.map(|lane| lane.id),
            focus: lane.map(|lane| lane.focus).unwrap_or_default(),
            scroll: lane.map_or(0.0, |lane| lane.scroll),
            focused,
            zoomed: self.scene.away_from_lane(),
        });
        // While a gap is dragged the strip shifts with every step; where it ends up counts.
        if whereabouts != self.whereabouts && self.held.is_none() {
            self.whereabouts = whereabouts;
            self.changed = true;
        }
        // Where a swipe ends counts as visited once the strip is there (`islands_project_now`).
        let coasts = self.scene.coasting();
        if std::mem::replace(&mut self.coasted, coasts) && !coasts {
            self.changed = true;
        }
        if std::mem::take(&mut self.changed) {
            cx.emit(StageChanged);
        }
    }
}

impl IslandsStage {
    /// Draws the strip again after `wait` although nothing moves, for its pictures, unless it will
    /// be sooner already.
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

impl Render for IslandsStage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.driver.moving {
            self.wake(window, cx);
        }
        // Between and around the islands the window moves, as at the top of today's window.
        crate::app::render::window_drag_region::window_drag_region(div().id("islands-stage"))
            .size_full()
            .child(StageElement::new(cx.entity()))
    }
}

/// A point of the window, on the stage.
pub(super) fn on_stage(
    position: gpui::Point<Pixels>,
    origin: gpui::Point<Pixels>,
) -> ghostex_islands_core::Point {
    ghostex_islands_core::Point {
        x: (position.x - origin.x).as_f32(),
        y: (position.y - origin.y).as_f32(),
    }
}

/// The same for as long as the app runs. Asked first when the strip is laid out, in an open window.
///
/// CDXC:Islands 2026-12-27 WHY:
/// Without a graphics driver, Windows draws on its "Microsoft Basic Render Driver" and does not mark it as software, so `gpui_draws_in_software` says no there and the strip crawled at 15 to 20 pictures a second. It is asked by name here and not corrected there, because that answer also decides how web pages are drawn (`windowless_pages`), and those work in the strip on such a computer.
fn draws_in_software(window: &Window) -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| {
        crate::cef::gpui_draws_in_software()
            || cfg!(target_os = "windows")
                && window
                    .gpu_specs()
                    .is_some_and(|gpu| gpu.device_name == "Microsoft Basic Render Driver")
    })
}
