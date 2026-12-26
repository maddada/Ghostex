//! Classic's header controls in a pane's bar: which of them the bar of the pane the user is in has,
//! which are rows of its three dots, and how a row runs.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "i really hate the current buttons in the top of the chat view in flow mode. how can we make it match exactly what i have in classic? we can move everything under the 3 dots tho except for the actual context % i think that one needs to be always shown on the currently active chat", and of the pictures they picked A. So the pane the user is in has what Classic's header has, in its order and with its pins (`workareaHeaderPins`), then the three dots with the rest; the context % needs no pin and goes last when there is no room. Any other pane shows nothing until the pointer is on it, and then only its three dots and its close button. Supersedes 2026-12-25, when Start, Open and Commit always showed there and the pins chose nothing.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User, about a row for Start, Open and Commit over the strip: "i dont like that we're bringing back the strip at the top there please live page about what we can do to keep flow pane's height full like we have now", and on that page they picked "In the bar of the pane you are in". So nothing takes height from the panes.
//!
//! SEE-ALSO: render/workarea_header/header_pins.rs (the controls, their pins and what a row does).

use std::cell::RefCell;
use std::rc::Rc;

use ghostex_gx_core::ProjectKey;
use ghostex_islands_core::{Action, ContentId, TabId, Tile, TileId};
use gpui::{AnyElement, App, Bounds, Context, Pixels, ScrollHandle, SharedString, Window};
use serde_json::Value;

use super::bar::{GAP, text_width};
use super::chats::shell_id;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::consts::{TITLEBAR_BUTTON_HORIZONTAL_PADDING, WORKAREA_HEADER_COMPACT_WIDTH};
use crate::app::helpers::{HEADER_ICON_BOX, HeaderSlot, TabStrip};
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::render::workarea_header::header_pins::HeaderSlotState;

/// Classic's order.
const ORDER: [HeaderSlot; 7] = [
    HeaderSlot::Voice,
    HeaderSlot::Start,
    HeaderSlot::Open,
    HeaderSlot::Commit,
    HeaderSlot::SessionDetails,
    HeaderSlot::Share,
    HeaderSlot::Popout,
];

/// Which goes first where there is no room for all.
const GOES: [HeaderSlot; 6] = [
    HeaderSlot::Popout,
    HeaderSlot::Share,
    HeaderSlot::Voice,
    HeaderSlot::Start,
    HeaderSlot::Open,
    HeaderSlot::Commit,
];

/// With what it says beside its icon where there is room (`project_button_words`).
pub(super) type SlotLook = (HeaderSlot, HeaderSlotState, Option<SharedString>);

/// How a bar was last drawn, for its menu.
#[derive(Default)]
pub(super) struct DrawnBar {
    /// It had the button that opens its page in the default browser.
    pub(super) outside: bool,
    pub(super) slots: Vec<HeaderSlot>,
    /// Its three dots.
    pub(super) more: MenuOwner,
    /// Where each of its tabs is.
    pub(super) tabs: Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>,
    pub(super) strip: TabStrip,
    pub(super) scroll: ScrollHandle,
    /// The tab the strip was last scrolled to, its place, and the room the tabs had.
    pub(super) revealed: Option<(TabId, usize, f32)>,
}

/// A row that waits for its pane to stand still, for what it opens hangs from the pane's bar.
pub(super) struct AskedSlot {
    tile: TileId,
    content: ContentId,
    slot: HeaderSlot,
}

/// The context %, whatever Classic's pin for it says.
pub(super) fn always_in_bar(slot: HeaderSlot) -> bool {
    slot == HeaderSlot::SessionDetails
}

/// How wide the control is with the space before it, as render/workarea_header draws it.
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
        let Some(app) = self.app.upgrade().filter(|_| self.is_current(tile)) else {
            return Vec::new();
        };
        let app = app.read(cx);
        let content = tile.content().id;
        let slots = ORDER.into_iter().filter_map(|slot| {
            let state = app.island_slot_state(content, slot, cx);
            let kept = always_in_bar(slot) || app.header_slot_pinned(slot);
            let there = state.available && (state.in_use || kept);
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

    pub(super) fn render_bar_slots(
        &self,
        tile: &Tile,
        slots: &[SlotLook],
        named: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if slots.is_empty() {
            return Vec::new();
        }
        let has = |slot| slots.iter().any(|(other, ..)| *other == slot);
        let session = shell_id(tile.content().id);
        let buttons = self.app.update(cx, |app, cx| {
            let mut buttons = Vec::new();
            if has(HeaderSlot::Voice) {
                buttons.push(gpui::IntoElement::into_any_element(
                    app.render_workarea_header_voice_button(cx),
                ));
            }
            buttons.extend(app.render_project_buttons(!named, has, window, cx));
            if has(HeaderSlot::SessionDetails) {
                buttons.extend(app.render_session_details_button(session, cx));
            }
            if has(HeaderSlot::Share) {
                buttons.extend(app.render_share_button(session, cx));
            }
            if has(HeaderSlot::Popout) {
                buttons.extend(app.render_popout_button(session, cx));
            }
            buttons
        });
        buttons.unwrap_or_default()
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
        self.header_pins.hang_from(dots);
        self.run_header_slot(asked.slot, window, cx);
    }
}
