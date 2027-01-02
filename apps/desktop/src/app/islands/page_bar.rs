//! What a page adds to its island's bar: back, forward, reload, its address, which turns into a field
//! when it is clicked, and the buttons for the default browser and Annotate.

use ghostex_islands_core::{Action, ContentId, TileId};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MouseButton, MouseUpEvent, ParentElement as _, Pixels,
    Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size as ComponentSize};

use super::bar::{FAINT, button, button_that_says, still_button};
use super::page_cover::shown_address;
use super::page_menu::OPEN_OUTSIDE;
use super::pages::PageKey;
use super::stage::{Favicon, IslandsStage, KeyboardLeft};
use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::browser_tab_cover;
use crate::app::browser_tab_sound::tab_sound;
use crate::app::consts::{
    BROWSER_FEEDBACK_TOOL_AGENTATION_LABEL, BROWSER_FEEDBACK_TOOL_UNAVAILABLE_TOOLTIP,
    BROWSER_ICON_ANNOTATE, BROWSER_ICON_CHEVRON_RIGHT, BROWSER_ICON_RELOAD, BROWSER_KEY_CONTEXT,
    TITLEBAR_ICON_CHEVRON_LEFT, TITLEBAR_ICON_EXTERNAL_LINK,
};
use crate::app::element::cef_surface::CefSurface;
use crate::app::helpers::*;
use crate::app::hotkeys::gpui_platform_hotkey_for_action;
use crate::app::model::{BrowserTab, GpuiFocusedSurfaceZoomCommand, TabSound};
use crate::app::open_outside_notice::{OutsideFrom, OutsidePage};
use crate::app::page_find_bar::PageFindCommand;
use crate::app::titlebar::browser_toolbar_buttons::show_address_field_menu;

const TEXT: f32 = 13.5;
const BUTTON: f32 = 26.0;
const ADDRESS_LEAST: f32 = 60.0;
/// What tabs with room to spare leave it on top, which shows most sites whole.
pub(super) const ADDRESS_MORE: f32 = 90.0;
/// What is left of it in the narrowest pane, which has Back and Forward and fill in its bar too.
const ADDRESS_SHORTEST: f32 = 36.0;
/// Room for a whole address while it is typed, and as wide before, so a click moves nothing.
const FIELD: f32 = 420.0;
const GAP: f32 = 2.0;
/// Beside the letters of the address.
const ADDRESS_PAD: f32 = 9.0;
const NEW_ADDRESS: &str = "Search or enter address";
/// The button after the address that opens the page in the default browser, with the space before
/// it. A narrow bar goes without it.
pub(super) const OUTSIDE: f32 = BUTTON + GAP;

/// A page's buttons, with Annotate or without, and the least of its address.
pub(super) fn page_controls_least(annotate: bool) -> f32 {
    buttons_width(annotate) + ADDRESS_LEAST
}

fn buttons_width(annotate: bool) -> f32 {
    (3.0 + f32::from(u8::from(annotate))) * (BUTTON + GAP)
}

/// What the bar says of a page.
#[derive(Clone, PartialEq)]
pub(super) struct PageFace {
    pub(super) favicon: Favicon,
    /// Whole, as it is edited.
    address: SharedString,
    /// Broadcast mode hides the page, and all of its address but the site.
    covered: bool,
    /// Short, as it is read.
    pub(super) site: SharedString,
    /// The default browser can open it: no blank page, and no file of this computer.
    pub(super) web: bool,
    /// It is a Live page, whose menu has Find in page.
    pub(super) live_page: bool,
    /// It has no address yet.
    pub(super) empty: bool,
    back: bool,
    forward: bool,
    loading: bool,
    /// Its site can be annotated.
    annotates: bool,
    pub(super) sound: Option<TabSound>,
}

/// What a page's buttons and its address ask for.
#[derive(Clone)]
pub(super) enum PageWish {
    Back,
    Forward,
    Reload,
    Stop,
    Go(String),
    /// Opens the find bar, or goes to another match.
    Find(Option<PageFindCommand>),
    Zoom(GpuiFocusedSurfaceZoomCommand),
    /// Shows Annotate's toolbar in the page, or takes it away.
    Annotate,
    History,
    ToggleMuted,
    /// The same address in a tab right behind.
    Duplicate,
    /// The tab of its project that closed last.
    ReopenClosed,
    OpenOutside {
        from: OutsideFrom,
        /// The address in the field of a page that has none itself.
        typed: Option<String>,
    },
    OpenInClassic,
}

pub(crate) struct PageAsked {
    pub(super) page: ContentId,
    pub(super) wish: PageWish,
}

/// A page's address while it is typed.
pub(super) struct Address {
    page: ContentId,
    input: Entity<InputState>,
    menu: FieldMenu,
    _subscription: Subscription,
}

/// The field's own menu. It holds the keyboard while it is open and gives it back.
enum FieldMenu {
    Closed,
    Asked,
    Open { _left: Subscription },
}

impl PageFace {
    pub(super) fn of(tab: &BrowserTab, runs: bool) -> Self {
        let covered = browser_tab_cover(tab).is_some();
        let address = match covered {
            true => shown_address(tab),
            false => tab.address_value(),
        };
        Self {
            favicon: Favicon {
                image: tab.runtime_favicon_image.clone(),
                fetch: tab.runtime_favicon_fetch.clone(),
            },
            site: crate::app::screenshot_mode::masked_string(short(&address)).into(),
            address: address.into(),
            web: is_web(&tab.url),
            live_page: runs
                && !covered
                && tab.runtime_crash.is_none()
                && crate::app::window::visual_page_modal::page_id(&tab.url).is_some(),
            empty: tab.has_no_page(),
            covered,
            back: tab.runtime_can_go_back,
            forward: tab.runtime_can_go_forward,
            loading: tab.runtime_is_loading,
            annotates: !browser_feedback_tool_unavailable_url(&tab.address_value()),
            sound: tab_sound(tab, runs),
        }
    }
}

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn short(address: &str) -> &str {
    let whole = address.split(['?', '#']).next().unwrap_or(address);
    // The bar has no room for the folders of a file.
    if let Some(name) = whole.strip_prefix("file://") {
        return name.rsplit('/').next().unwrap_or(name);
    }
    let rest = whole.split_once("://").map_or(whole, |(_, rest)| rest);
    rest.trim_start_matches("www.").trim_end_matches('/')
}

impl IslandsStage {
    pub(super) fn page_controls(
        &self,
        island: TileId,
        page: ContentId,
        face: &PageFace,
        annotate: bool,
        outside: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let press = |id, icon, label, keys, wish: PageWish, can: bool| {
            let side = (15.0, BUTTON);
            if !can {
                return still_button(id, icon, side, scale, label, keys).opacity(FAINT);
            }
            button(id, icon, side, scale, label, keys).on_click(cx.listener(
                move |stage, _, _, cx| {
                    stage.act(Action::FocusTile(island), cx);
                    let wish = wish.clone();
                    cx.emit(PageAsked { page, wish });
                },
            ))
        };
        let back = TITLEBAR_ICON_CHEVRON_LEFT;
        let forward = BROWSER_ICON_CHEVRON_RIGHT;
        let again = if face.loading {
            press("stop", "titlebar/x.svg", "Stop", "", PageWish::Stop, true)
        } else {
            press(
                "reload",
                BROWSER_ICON_RELOAD,
                "Reload",
                "cmd+r",
                PageWish::Reload,
                true,
            )
        };
        let editing = self.address.as_ref().filter(|address| address.page == page);
        let outside = outside.then(|| {
            let (id, icon) = ("open-outside", TITLEBAR_ICON_EXTERNAL_LINK);
            let wish = PageWish::OpenOutside {
                from: OutsideFrom::Button,
                typed: self.typed_address(page, face, cx),
            };
            let bars = self.bars.borrow();
            let at = bars.get(&island).map(|bar| bar.outside_at.clone());
            press(id, icon, OPEN_OUTSIDE, "", wish, true).on_prepaint(move |bounds, _, _| {
                if let Some(at) = &at {
                    at.set(Some(bounds));
                }
            })
        });
        let outside_room = outside.as_ref().map_or(0.0, |_| OUTSIDE);
        let room = buttons_width(annotate) + ADDRESS_SHORTEST + outside_room;
        div()
            .min_w(px(room * scale))
            .flex()
            .items_center()
            .gap(px(GAP * scale))
            .when(cfg!(target_os = "windows"), |controls| controls.occlude())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(press(
                "back",
                back,
                "Back",
                gpui_platform_hotkey_for_action("navigateHistoryBack", "cmd+["),
                PageWish::Back,
                face.back,
            ))
            .child(press(
                "forward",
                forward,
                "Forward",
                gpui_platform_hotkey_for_action("navigateHistoryForward", "cmd+]"),
                PageWish::Forward,
                face.forward,
            ))
            .child(again)
            .child(match editing {
                Some(address) => self.address_field(address, cx),
                None => self.address(island, page, face, cx),
            })
            .children(outside)
            .when(annotate, |controls| {
                controls.child(self.annotate_button(island, page, face, cx))
            })
            .into_any_element()
    }

    /// Classic's own (titlebar/icon_button_and_browser_toolbar.rs): its icon, and its tooltip with
    /// the shortcut from Settings, or why it can't be pressed on this site.
    fn annotate_button(
        &self,
        island: TileId,
        page: ContentId,
        face: &PageFace,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = BROWSER_FEEDBACK_TOOL_AGENTATION_LABEL;
        let tip = match face.annotates {
            true => titlebar_tooltip_label(label, "toggleAnnotate"),
            false => ghostex_i18n::tr(BROWSER_FEEDBACK_TOOL_UNAVAILABLE_TOOLTIP)
                .to_string()
                .into(),
        };
        let icon = BROWSER_ICON_ANNOTATE;
        let button = button_that_says(
            "annotate",
            icon,
            (15.0, BUTTON),
            self.scale,
            label.into(),
            tip,
        );
        if !face.annotates {
            return button.opacity(FAINT);
        }
        button
            .hover(|button| button.bg(titlebar_button_hover_color()))
            .on_click(cx.listener(move |stage, _, _, cx| {
                stage.act(Action::FocusTile(island), cx);
                let wish = PageWish::Annotate;
                cx.emit(PageAsked { page, wish });
            }))
    }

    /// CDXC:Browser 2026-12-28 DECISION:
    /// User picked "Give the address a quiet field of its own, always visible", for it was plain text that nobody took for something to type in, and with two pages side by side tabs and addresses ran into each other. It is drawn in the text's own colour, so it shows in both themes and over an artwork.
    fn address(
        &self,
        island: TileId,
        page: ContentId,
        face: &PageFace,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let whole = face.address.clone();
        let scale = self.scale;
        let new = face.site.is_empty();
        let site = match new {
            true => ghostex_i18n::tr(NEW_ADDRESS).to_string().into(),
            false => face.site.clone(),
        };
        div()
            .id("address")
            .role(Role::Button)
            .aria_label(ghostex_i18n::tr("Edit address").to_string())
            .w(px(FIELD * scale))
            .min_w_0()
            .h(px(BUTTON * scale))
            .px(px(ADDRESS_PAD * scale))
            .rounded(px(6.0 * scale))
            .border_1()
            .border_color(titlebar_text_color().opacity(0.14))
            .bg(titlebar_text_color().opacity(0.06))
            .flex()
            .items_center()
            .cursor_text()
            .hover(|address| address.bg(titlebar_text_color().opacity(0.11)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |stage, _, window, cx| {
                stage.act(Action::FocusTile(island), cx);
                stage.edit_address(page, false, window, cx);
            }))
            .when(!whole.is_empty(), |address| {
                address.tooltip(move |window, cx| titlebar_tooltip(whole.clone(), window, cx))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT * scale))
                    .text_color(titlebar_text_color().opacity(if new { 0.5 } else { 0.7 }))
                    .child(site),
            )
            .into_any_element()
    }

    fn address_field(&self, address: &Address, cx: &mut Context<Self>) -> AnyElement {
        let input = address.input.clone();
        let scale = self.scale;
        div()
            .id("address-field")
            .key_context(BROWSER_KEY_CONTEXT)
            .w(px(FIELD * scale))
            .min_w_0()
            .h(px(BUTTON * scale))
            .px(px(ADDRESS_PAD * scale))
            .rounded(px(6.0 * scale))
            .border_1()
            .border_color(titlebar_text_color().opacity(0.5))
            .bg(workspace_column_background())
            .flex()
            .items_center()
            // Neither picks the island up nor opens its menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |stage, event: &MouseUpEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(address) = &mut stage.address {
                        address.menu = FieldMenu::Asked;
                    }
                    show_address_field_menu(&input, event.position, window, cx);
                }),
            )
            .on_action(cx.listener(|stage, _: &Escape, _, cx| {
                cx.stop_propagation();
                stage.end_address(cx);
            }))
            .child(
                Input::new(&address.input)
                    // Its own menu is the system's.
                    .context_menu(|menu, _, _| menu)
                    .with_size(ComponentSize::Small)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .w_full()
                    .p(px(0.0))
                    .text_size(px(TEXT * scale))
                    .text_color(titlebar_active_text_color()),
            )
            .into_any_element()
    }

    /// Opens the field for a page's address, all of it selected, or empty for a `new` page.
    pub(super) fn edit_address(
        &mut self,
        page: ContentId,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let face = self.face(page).and_then(|face| face.page.as_ref());
        // A new one has no face yet.
        let address = match new {
            true => Some(SharedString::default()),
            false => face
                .filter(|face| !face.covered)
                .map(|face| face.address.clone()),
        };
        let Some(address) = address else {
            return false;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(NEW_ADDRESS)
                .default_value(address.clone())
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |stage, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => stage.go_to_address(cx),
                InputEvent::Blur => stage.keyboard_left_address(window, cx),
                // A new page's outside button comes with the address.
                InputEvent::Change => cx.notify(),
                InputEvent::Focus => {}
            },
        );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..address.len(), cx);
        });
        self.address = Some(Address {
            page,
            input,
            menu: FieldMenu::Closed,
            _subscription: subscription,
        });
        cx.notify();
        true
    }

    /// The web address typed for a page that has none itself.
    pub(super) fn typed_address(
        &self,
        page: ContentId,
        face: &PageFace,
        cx: &App,
    ) -> Option<String> {
        let address = self.address.as_ref();
        let address = address.filter(|address| address.page == page && face.empty)?;
        normalize_address(address.input.read(cx).value().as_ref()).filter(|url| is_web(url))
    }

    fn go_to_address(&mut self, cx: &mut Context<Self>) {
        let Some(address) = &self.address else {
            return;
        };
        let page = address.page;
        if let Some(url) = normalize_address(address.input.read(cx).value().as_ref()) {
            let wish = PageWish::Go(url);
            cx.emit(PageAsked { page, wish });
        }
        self.end_address(cx);
    }

    /// Closes the field, unless it is its menu that has the keyboard now.
    fn keyboard_left_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = window.focused(cx);
        let asked = self.address.as_mut().zip(menu);
        let Some((address, menu)) =
            asked.filter(|(address, _)| matches!(address.menu, FieldMenu::Asked))
        else {
            return self.end_address(cx);
        };
        let left = cx.on_focus_out(&menu, window, |stage, _, window, cx| {
            if stage.address_focused(window, cx) {
                if let Some(address) = &mut stage.address {
                    address.menu = FieldMenu::Closed;
                }
            } else {
                stage.end_address(cx);
            }
        });
        address.menu = FieldMenu::Open { _left: left };
    }

    /// Closes the field. The page stays where it is.
    pub(super) fn end_address(&mut self, cx: &mut Context<Self>) {
        if self.address.take().is_some() {
            cx.emit(KeyboardLeft);
            cx.notify();
        }
    }

    /// The page whose address is typed has to stay in front.
    pub(super) fn keep_address_of(&mut self, focused: Option<ContentId>, cx: &mut Context<Self>) {
        let address = self.address.as_ref();
        if address.is_some_and(|address| focused != Some(address.page)) {
            self.end_address(cx);
        }
    }

    /// The keyboard would leave a field that is not in the frame, as one of a page that is only just
    /// opening. This is, in its place.
    pub(super) fn undrawn_address(
        &self,
        drawn: impl Fn(ContentId) -> bool,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let address = self
            .address
            .as_ref()
            .filter(|address| !drawn(address.page))?;
        let keyboard = address.input.focus_handle(cx);
        Some(div().absolute().size_0().track_focus(&keyboard))
    }

    pub(super) fn address_focused(&self, window: &Window, cx: &App) -> bool {
        let address = self.address.as_ref();
        address.is_some_and(|address| address.input.focus_handle(cx).is_focused(window))
    }
}

impl GhostexGpuiApp {
    /// What was asked for on a page itself. Another computer's localhost that is typed there goes to
    /// its Tailscale address (helpers/remote/tailnet_address.rs).
    pub(super) fn island_page_asked(&mut self, asked: &PageAsked, cx: &mut Context<Self>) {
        let page = self.islands.contents.page(asked.page).cloned();
        let shown = page.and_then(|page| {
            let tab = self.browser_tabs_of(&page.project)?.tab(page.tab)?;
            Some((page, tab.url.clone(), tab.remote_machine_id.clone()))
        });
        let (PageWish::Go(typed), Some((page, before, machine))) = (&asked.wish, shown) else {
            return self.island_page_does(asked, cx);
        };
        let Some(look) = self.tailnet_look(typed, machine.as_deref()) else {
            return self.island_page_does(asked, cx);
        };
        let (content, typed) = (asked.page, typed.clone());
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { look.address() });
            let wish = PageWish::Go(found.await.unwrap_or(typed));
            let _ = this.update(cx, |this, cx| {
                let tabs = this.browser_tabs_of(&page.project);
                let tab = tabs.and_then(|tabs| tabs.tab(page.tab));
                // It was sent elsewhere meanwhile.
                if tab.is_some_and(|tab| tab.url == before) {
                    let page = content;
                    this.island_page_does(&PageAsked { page, wish }, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn island_page_does(&mut self, asked: &PageAsked, cx: &mut Context<Self>) {
        let Some(page) = self.islands.contents.page(asked.page).cloned() else {
            return;
        };
        let surface = self.island_page_surface(asked.page).cloned();
        match &asked.wish {
            PageWish::Go(url) => self.go_island_page_to(&page, url, cx),
            PageWish::History => self.show_island_page_history(asked.page, cx),
            PageWish::ToggleMuted => self.toggle_island_page_muted(&page, surface.as_ref(), cx),
            PageWish::OpenOutside { from, typed } => {
                self.open_island_page_outside(&page, *from, typed.clone(), cx);
            }
            PageWish::Duplicate => self.duplicate_island_page(asked.page, &page, cx),
            PageWish::ReopenClosed => self.reopen_closed_island_page(asked.page, &page, cx),
            PageWish::OpenInClassic => self.open_island_page_in_classic(&page, cx),
            PageWish::Annotate => self.annotate_island_page(&page, surface.as_ref(), cx),
            _ => {}
        }
        let Some(surface) = surface else {
            return;
        };
        if let PageWish::Find(command) = asked.wish
            && let Some(page) = self.islands.pages.get(&asked.page)
        {
            let pane = page.pane().clone();
            pane.update(cx, |pane, cx| pane.find(command, cx));
        }
        surface.update(cx, |surface, _| match &asked.wish {
            PageWish::Back => surface.go_back(),
            PageWish::Forward => surface.go_forward(),
            PageWish::Reload => surface.reload(),
            PageWish::Stop => surface.stop_load(),
            PageWish::Go(url) => surface.load_url(url),
            PageWish::Find(_)
            | PageWish::Annotate
            | PageWish::History
            | PageWish::ToggleMuted
            | PageWish::Duplicate
            | PageWish::ReopenClosed
            | PageWish::OpenOutside { .. }
            | PageWish::OpenInClassic => {}
            PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::In) => surface.zoom_in(),
            PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::Out) => surface.zoom_out(),
            PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::Reset) => surface.reset_zoom(),
        });
    }

    /// What Classic's button does (`run_browser_feedback_tool_from_toolbar`).
    fn annotate_island_page(
        &mut self,
        page: &PageKey,
        surface: Option<&Entity<CefSurface>>,
        cx: &mut Context<Self>,
    ) {
        let address = self.island_page_tab(page).map(BrowserTab::address_value);
        if address.is_none_or(|address| browser_feedback_tool_unavailable_url(&address)) {
            return;
        }
        let script = browser_agentation_feedback_injection_script();
        let injected = surface.is_some_and(|surface| {
            surface.update(cx, |surface, _| {
                surface.inject_feedback_tool_script(&script)
            })
        });
        if !injected {
            self.say_nothing_to_annotate(cx);
        }
    }

    fn go_island_page_to(&mut self, page: &PageKey, url: &str, cx: &mut Context<Self>) {
        if let Some(tabs) = self.browser_tabs_of_mut(&page.project) {
            tabs.load_tab_url(page.tab, url.to_string());
            self.persist_shell_layout_state();
            cx.notify();
        }
    }

    /// The same from the keyboard, for the page that has the focus. `None` when a session has it.
    pub(super) fn ask_focused_island_page(
        &mut self,
        wish: PageWish,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let page = self.islands.focused?;
        self.islands.contents.page(page)?;
        self.ask_island_page(page, wish, cx);
        Some(())
    }

    pub(super) fn ask_island_page(
        &mut self,
        page: ContentId,
        wish: PageWish,
        cx: &mut Context<Self>,
    ) {
        self.island_page_asked(&PageAsked { page, wish }, cx);
    }

    fn island_of_outside_page_id(&self, page: &OutsidePage) -> Option<ContentId> {
        let key = PageKey {
            project: page.project.clone()?,
            tab: page.tab,
        };
        self.islands.contents.id_of_page(&key)
    }

    pub(crate) fn island_shows_outside_page(&self, page: &OutsidePage) -> bool {
        self.island_of_outside_page_id(page).is_some()
    }

    /// The button a notice about opening `page` outside hangs from. `None` when none is drawn.
    pub(crate) fn island_outside_button(
        &self,
        page: &OutsidePage,
        from: OutsideFrom,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        let page = self.island_of_outside_page_id(page)?;
        let stage = self.islands.stage.as_ref()?.read(cx);
        if stage.scene.in_overview() || !stage.on_screen().contains(&page) {
            return None;
        }
        let place = stage.scene.lanes.place(page)?;
        let bars = stage.bars.borrow();
        let bar = bars.get(&place.tile)?;
        match from {
            OutsideFrom::Button => bar.outside_at.get().filter(|_| bar.outside),
            OutsideFrom::Menu => bar.more.get(),
        }
    }

    /// The address of the page that has the focus, ready to be typed over.
    pub(super) fn edit_focused_island_address(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(page) = self.islands.focused else {
            return false;
        };
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| {
            !stage.scene.in_overview() && stage.edit_address(page, false, window, cx)
        })
    }
}
