//! Classic's header controls in a pane's bar: which of them the bar of the pane the user is in has,
//! which are rows of its three dots, and how a row runs.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "i really hate the current buttons in the top of the chat view in flow mode. how can we make it match exactly what i have in classic? we can move everything under the 3 dots tho except for the actual context % i think that one needs to be always shown on the currently active chat", and of the pictures they picked A. So the pane the user is in has what Classic's header has, with its pins (`workareaHeaderPins`), and the three dots with the rest; the context % goes last when there is no room. Any other pane shows nothing until the pointer is on it, and then only New pane, its three dots and its close button. Supersedes 2026-12-25, when Start, Open and Commit always showed there and the pins chose nothing.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User, of a right-click on the context %: "why when i right click on this butotn i can't see unpin instead?" So a right-click on any of these starts the pane's menu with Unpin for that one, and unpinned it sits in the three dots, with its pin. The context % is one of them: pinned until the user unpins it ("always shown on the currently active chat"). Supersedes the same day's context % that needed no pin.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "i don't like new pane in the sidebar honestly, i want to just make it a small button on the top right of the chat, should be somewhere around the x ... and context percentage buttons up there". So New pane is a button of every pane's bar, right before fill (bar.rs), and opens beside the pane it is in. A pane the user is not in shows it with its three dots while the pointer is on it. In a narrow bar it goes right before the context %, and is then a row of the three dots.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User, of New pane: "put this new button to the left of the maximise button we recently added. pelase move the 3 dots to always be the last on the left no matter what's there on top right area pls and please the icon for new pane should be something like the 4 squares icon that indicates apps/widgets etc". And later that day the whole row: "it should be like this in this order: 3 dots button, context percentage button, new pane button, maximize (faded/disabled if not usable), close button". So what else the user pinned is between the three dots and the context %. Supersedes 2026-12-26, when the three dots came after New pane, and Share and Popout after the context %.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User, about a row for Start, Open and Commit over the strip: "i dont like that we're bringing back the strip at the top there please live page about what we can do to keep flow pane's height full like we have now", and on that page they picked "In the bar of the pane you are in". So nothing takes height from the panes.
//!
//! SEE-ALSO: render/workarea_header/header_pins.rs (the controls, their pins and what a row does).

use std::cell::RefCell;
use std::rc::Rc;

use ghostex_gx_core::ProjectKey;
use ghostex_islands_core::{Action, ContentId, TabId, Tile, TileId};
use gpui::{
    AnyElement, App, Bounds, Context, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _, Window,
    div,
};
use serde_json::Value;

use super::bar::{BUTTON, GAP, text_width};
use super::chats::shell_id;
use super::middle::Middle;
use super::middle_click::BarButton;
use super::new_pane_menu::PinnedView;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::consts::{TITLEBAR_BUTTON_HORIZONTAL_PADDING, WORKAREA_HEADER_COMPACT_WIDTH};
use crate::app::helpers::{HEADER_ICON_BOX, HeaderSlot, TabStrip};
use crate::app::model::TitlebarMode;
use crate::app::native_chat::session_details::{RING, RING_LABEL};
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::render::workarea_header::header_pins::HeaderSlotState;

/// Classic's order, but the context % and New pane last, right before fill.
const ORDER: [HeaderSlot; 8] = [
    HeaderSlot::Voice,
    HeaderSlot::Start,
    HeaderSlot::Open,
    HeaderSlot::Commit,
    HeaderSlot::Share,
    HeaderSlot::Popout,
    HeaderSlot::SessionDetails,
    HeaderSlot::NewPane,
];

/// Which goes first where there is no room for all.
const GOES: [HeaderSlot; 7] = [
    HeaderSlot::Popout,
    HeaderSlot::Share,
    HeaderSlot::Voice,
    HeaderSlot::Start,
    HeaderSlot::Open,
    HeaderSlot::Commit,
    HeaderSlot::NewPane,
];

/// With what it says beside its icon where there is room (`project_button_words`).
pub(super) type SlotLook = (HeaderSlot, HeaderSlotState, Option<SharedString>);

/// How a bar was last drawn, for its menu.
#[derive(Default)]
pub(super) struct DrawnBar {
    /// It had the button that opens its page in the default browser.
    pub(super) outside: bool,
    /// Where that button is.
    pub(super) outside_at: MenuOwner,
    pub(super) slots: Vec<HeaderSlot>,
    /// The pinned views it had room for.
    pub(super) views: Vec<TitlebarMode>,
    /// Its three dots.
    pub(super) more: MenuOwner,
    /// Its New pane.
    pub(super) new_pane: MenuOwner,
    /// Where each of its tabs is.
    pub(super) tabs: Rc<RefCell<Vec<(TabId, Bounds<Pixels>)>>>,
    /// Where it is itself, and what in it a middle click leaves alone (middle_click.rs).
    pub(super) place: MenuOwner,
    pub(super) buttons: Rc<RefCell<Vec<BarButton>>>,
    pub(super) strip: TabStrip,
    pub(super) scroll: ScrollHandle,
    /// The tab the strip was last scrolled to, its place, the room the tabs had, and how wide the
    /// strip was when it was last laid out.
    pub(super) revealed: Option<(TabId, usize, f32, Pixels)>,
    /// The active tab was scrolled out of view by hand, so a new width leaves it there.
    pub(super) scrolled_away: bool,
}

/// A row that waits for its pane to stand still, for what it opens hangs from the pane's bar.
pub(super) struct AskedSlot {
    tile: TileId,
    content: ContentId,
    slot: HeaderSlot,
}

/// How wide the control is at 100% zoom, with the space before it, as render/workarea_header draws it.
fn slot_width((slot, state, words): &SlotLook, named: bool, window: &Window) -> f32 {
    let label = |text: SharedString| 5.0 + text_width(&text, 12.0, window);
    let icon = 2.0 * TITLEBAR_BUTTON_HORIZONTAL_PADDING + HEADER_ICON_BOX;
    let width = match slot {
        HeaderSlot::Voice => 56.0,
        HeaderSlot::Start | HeaderSlot::Open | HeaderSlot::Commit => {
            let words = words.clone().filter(|_| named);
            62.0 + words.map_or(0.0, |words| 9.0 + text_width(&words, 12.5, window))
        }
        HeaderSlot::SessionDetails => {
            let percent = state.status.clone().unwrap_or_default();
            icon + label(percent.into()).max(35.0)
        }
        HeaderSlot::Share => {
            let dot = if state.live { 11.0 } else { 0.0 };
            // "Live · 2" in the menu is "Shared · 2" on the button.
            let status = state.status.as_deref();
            let text = status.map_or("Share".into(), |status| status.replace("Live", "Shared"));
            icon + dot + label(text.into())
        }
        HeaderSlot::NewPane => BUTTON,
        _ => icon,
    };
    width + GAP
}

pub(super) fn width(slots: &[SlotLook], named: bool, window: &Window) -> f32 {
    let widths = slots.iter().map(|slot| slot_width(slot, named, window));
    widths.sum()
}

impl IslandsStage {
    /// The pane the user is in.
    pub(super) fn is_current(&self, tile: &Tile) -> bool {
        let focused = self.scene.lanes.current().and_then(|lane| lane.focused());
        focused.is_some_and(|focused| focused.id == tile.id)
    }

    /// What the bar of `tile` has when there is room.
    pub(super) fn bar_slots(&self, tile: &Tile, cx: &App) -> Vec<SlotLook> {
        let Some(app) = self.app.upgrade() else {
            return Vec::new();
        };
        let current = self.is_current(tile);
        let app = app.read(cx);
        let content = tile.content().id;
        let slots = ORDER.into_iter();
        let slots = slots.filter(|slot| current || *slot == HeaderSlot::NewPane);
        let slots = slots.filter_map(|slot| {
            let state = app.island_slot_state(content, slot, cx);
            // Without its number yet, as in a new chat, the context % would only be a gap.
            let empty = slot == HeaderSlot::SessionDetails && state.status.is_none();
            let there = state.available && (state.in_use || app.header_slot_pinned(slot));
            let there = there && !empty;
            there.then(|| (slot, state, app.project_button_words(slot)))
        });
        slots.collect()
    }

    /// Those of them that fit into `room`, and whether Start, Open and Commit say their names
    /// there, as in a header of Classic that is as wide as `pane`. The context % stays while it
    /// fits into `most`.
    pub(super) fn bar_slots_in(
        &self,
        tile: &Tile,
        pane: f32,
        room: f32,
        most: f32,
        window: &Window,
        cx: &App,
    ) -> (Vec<SlotLook>, bool) {
        let mut slots = self.bar_slots(tile, cx);
        if pane >= WORKAREA_HEADER_COMPACT_WIDTH && width(&slots, true, window) <= room {
            return (slots, true);
        }
        for goes in GOES {
            if width(&slots, false, window) <= room {
                return (slots, false);
            }
            slots.retain(|(slot, ..)| *slot != goes);
        }
        if width(&slots, false, window) > most {
            slots.clear();
        }
        (slots, false)
    }

    /// The first of the pinned views, as many as fit into `room`. The rest are rows of the three
    /// dots.
    pub(super) fn bar_views(&self, tile: &Tile, room: f32) -> &[PinnedView] {
        let views = &self.pinned_views;
        let fit = (room / (BUTTON + GAP)).max(0.0) as usize;
        let fit = if self.is_current(tile) { fit } else { 0 };
        &views[..fit.min(views.len())]
    }

    pub(super) fn render_bar_slots(
        &self,
        tile: &Tile,
        slots: &[SlotLook],
        views: &[PinnedView],
        named: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let session = shell_id(tile.content().id);
        let scale = self.scale;
        let middle = Middle::new(scale, window);
        let percent = middle.line(RING_LABEL * scale, window);
        let buttons = self.app.update(cx, |app, cx| {
            let mut button = |slot| match slot {
                HeaderSlot::Voice => Some(
                    app.render_workarea_header_voice_button(scale, cx)
                        .into_any_element(),
                ),
                HeaderSlot::SessionDetails => {
                    let on_middle = Some((middle.icon(RING * scale), percent));
                    app.render_session_details_button(session, scale, on_middle, cx)
                }
                HeaderSlot::Share => app.render_share_button(session, scale, cx),
                HeaderSlot::Popout => app.render_popout_button(session, scale, cx),
                HeaderSlot::NewPane => None,
                _ => {
                    let this = |other| other == slot;
                    let buttons = app.render_project_buttons(!named, scale, this, window, cx);
                    buttons.into_iter().next()
                }
            };
            let slots = slots.iter();
            let buttons = slots.map(|&(slot, ..)| (slot, button(slot)));
            buttons.collect::<Vec<_>>()
        });
        let buttons = buttons.unwrap_or_default().into_iter();
        let id = tile.id;
        let new_pane = {
            let bars = self.bars.borrow();
            bars.get(&id)
                .map(|bar| bar.new_pane.clone())
                .unwrap_or_default()
        };
        // The pinned views are between what else is pinned and the context %.
        let last = [HeaderSlot::SessionDetails, HeaderSlot::NewPane];
        let before = slots.iter().take_while(|(slot, ..)| !last.contains(slot));
        let before = before.count();
        let views = views
            .iter()
            .map(|view| self.pinned_view_button(id, view, cx));
        let views = views.collect::<Vec<_>>();
        let buttons = buttons.filter_map(|(slot, button)| {
            let button = match slot {
                HeaderSlot::NewPane => self.new_pane_button(id, &new_pane, cx),
                _ => button?,
            };
            // Before the button's own right-click, which is Classic's.
            let new_pane = new_pane.clone();
            let menu = cx.listener(move |stage, press: &MouseDownEvent, window, cx| {
                if press.button == MouseButton::Right {
                    window.prevent_default();
                    cx.stop_propagation();
                    if slot == HeaderSlot::NewPane {
                        let press = Some(press.position);
                        stage.ask_new_pane_menu(Some(id), new_pane.get(), press, window, cx);
                    } else {
                        stage.show_slot_menu(id, slot, press.position, window, cx);
                    }
                }
            });
            let button = div().flex_none().child(button);
            Some(button.capture_any_mouse_down(menu).into_any_element())
        });
        let mut buttons = buttons.collect::<Vec<_>>();
        // A button that could not be drawn is not among them.
        let before = before.min(buttons.len());
        buttons.splice(before..before, views);
        buttons
    }

    /// The Work card, and the Session details card without its button in the bar, hang from the
    /// three dots of the pane the user is in, wherever they are opened from.
    pub(super) fn cards_hang_from_dots(
        &self,
        details_too: bool,
        cx: &App,
    ) -> impl Fn(Bounds<Pixels>) + 'static {
        let cells = self.app.upgrade().map(|app| {
            let details = &app.read(cx).session_details;
            (
                details.work_button_bounds.clone(),
                details.button_bounds.clone(),
            )
        });
        move |dots| {
            if let Some((work, details)) = &cells {
                work.set(dots);
                if details_too {
                    details.set(dots);
                }
            }
        }
    }

    fn dots_of(&self, tile: TileId) -> Option<Bounds<Pixels>> {
        self.bars.borrow().get(&tile)?.more.get()
    }
}

impl GhostexGpuiApp {
    /// What a control of the header is doing for the pane that shows `pane`. Not there: what its
    /// chat or project does not have, and Classic's own two panels.
    pub(super) fn island_slot_state(
        &self,
        pane: ContentId,
        slot: HeaderSlot,
        cx: &App,
    ) -> HeaderSlotState {
        let session = self.islands.contents.key(pane).map(|_| shell_id(pane));
        match slot {
            HeaderSlot::BottomPanel | HeaderSlot::SidePanel => HeaderSlotState::default(),
            HeaderSlot::NewPane => HeaderSlotState {
                available: true,
                ..Default::default()
            },
            HeaderSlot::Start | HeaderSlot::Open | HeaderSlot::Commit
                if !self.island_acts_on_project(pane) =>
            {
                HeaderSlotState::default()
            }
            _ => self.header_slot_state_for(slot, session, session, cx),
        }
    }

    /// Whether Start, Open and Commit would work in the project that this pane is of.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// They work in the strip's project (`view_project_snapshot`). A chat or web page brought here from another project's strip, and VS Code opened for another folder, keep their own, so on those Commit would commit something else than what the pane shows. The strips without a project have no folder to run, open or commit anything in.
    fn island_acts_on_project(&self, pane: ContentId) -> bool {
        let Some(id) = self.view_project_id() else {
            return false;
        };
        let Some(project) = ProjectKey::parse_workspace_project_id(id) else {
            return false;
        };
        if !self.gx_store_is_project(&project) {
            return false;
        }
        let contents = &self.islands.contents;
        if let Some(session) = contents.key(pane) {
            return session.project_key() == project;
        }
        if let Some(page) = contents.page(pane) {
            return page.project == id;
        }
        let own = contents.view(pane).and_then(|view| view.project.as_deref());
        own.is_none_or(|own| own == id)
    }

    /// A row of a pane's three dots that is a control of the header. All of those work on the pane
    /// the user is in, so this one becomes that first.
    pub(super) fn run_island_slot(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let tile = TileId(command["island"].as_u64()?);
        let content = ContentId(command["content"].as_u64()?);
        let slot = HeaderSlot::from_key(command["slot"].as_str()?)?;
        let stage = self.islands.stage.clone()?;
        let still = stage.update(cx, |stage, cx| {
            stage.act(Action::FocusTile(tile), cx);
            stage.at_rest()
        });
        self.islands_reconcile(cx);
        self.islands.asked_slot = Some(AskedSlot {
            tile,
            content,
            slot,
        });
        if still {
            self.run_asked_island_slot(window, cx);
        }
        Some(())
    }

    /// Runs it, if the user is still in that pane and it still has it.
    pub(super) fn run_asked_island_slot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.islands.asked_slot.take() else {
            return;
        };
        if !self.islands_on()
            || self.islands.focused != Some(asked.content)
            || !self
                .island_slot_state(asked.content, asked.slot, cx)
                .available
        {
            return;
        }
        let stage = self.islands.stage.as_ref();
        let dots = stage.and_then(|stage| stage.read(cx).dots_of(asked.tile));
        if asked.slot == HeaderSlot::NewPane {
            return self.islands_open_new_pane(cx);
        }
        self.header_pins.hang_from(dots);
        self.run_header_slot(asked.slot, window, cx);
    }
}
