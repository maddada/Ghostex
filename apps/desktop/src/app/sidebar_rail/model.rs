//! The rail's measures, each icon's artwork, what an icon shows, and the window's rail state.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Hsla, Pixels};

/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: "can we please make our sidebar more similar in terms of gaps between buttons and size of
/// buttons and font size to this?", next to another app's sidebar (only its spacing and sizes, not
/// its look). Measured from its @2x screenshot: a 52pt column, 36pt rounded-square buttons 8pt in
/// from each side and 44pt apart, 16pt glyphs. The rail takes those measures; this supersedes the
/// 2026-11-20 "40px max" column with 32pt buttons 2pt apart. The icons keep their 20pt box (their
/// glyphs were already the reference's size).
///
/// The rail's width, unscaled.
pub(crate) const RAIL_WIDTH: f32 = 52.0;
/// A rail button, square.
pub(crate) const RAIL_BUTTON: f32 = 36.0;
/// An outline icon's box (the user's "20px icons").
pub(crate) const RAIL_ICON: f32 = 20.0;
/// Between two buttons: a 44pt pitch.
pub(crate) const RAIL_GAP: f32 = 8.0;
pub(crate) const RAIL_BUTTON_RADIUS: f32 = 9.0;

/// How much of what the sidebar's tint lets through the rail's tint covers as well, under glass.
const RAIL_GLASS_EXTRA_COVER: f32 = 0.5;

/// The rail's tint under glass: the sidebar's colour (`sidebar_glass_tint`, which already follows
/// Sidebar tint, the art themes and Live) covering half of what the sidebar lets through, so 88%
/// becomes 94%, 93% becomes 96.5% and 70% becomes 85%.
pub(crate) fn rail_glass_tint(sidebar: Hsla) -> Hsla {
    Hsla {
        a: sidebar.a + (1.0 - sidebar.a) * RAIL_GLASS_EXTRA_COVER,
        ..sidebar
    }
}

/// What to lay over the sidebar's tint for the rail's: its colour at the extra cover. Over a tint of
/// alpha `a` it makes `a + (1 - a) * cover`, which is `rail_glass_tint`.
pub(crate) fn rail_glass_gutter_tint(sidebar: Hsla) -> Hsla {
    Hsla {
        a: RAIL_GLASS_EXTRA_COVER,
        ..sidebar
    }
}

/// The rail's fill: a little more solid than the sidebar's under glass, the sidebar's own with it off.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: the rail "is not taking the same bg config as the sidebar itself". It was the same tint; what showed through at the screen's edge (the Dock's or Stage Manager's icons) made it read differently. The user chose to make the rail slightly more solid than the sidebar so that is muted: under glass, art themes and Live, the rail's tint covers half of what the sidebar's leaves showing, never past opaque, in the sidebar's colour so the two read as one surface. A flat +12 points was weighed and left out: at the default 88% it would make the rail fully opaque. Themes without glass keep the sidebar's own gradient.
pub(crate) fn sidebar_rail_fill(glass: bool) -> gpui::Background {
    if glass {
        rail_glass_tint(crate::app::helpers::sidebar_glass_tint()).into()
    } else {
        crate::app::helpers::sidebar_chrome_fill(false, 180.0)
    }
}

/// The pinned items split into top and bottom sections.
pub(crate) fn sidebar_rail_layout() -> ghostex_gx_core::sidebar_rail::RailLayout {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    ghostex_gx_core::sidebar_rail::rail_layout(settings.object())
}

/// Which of `layout`'s icons stay in view.
pub(crate) fn sidebar_rail_kept(
    layout: &ghostex_gx_core::sidebar_rail::RailLayout,
) -> ghostex_gx_core::sidebar_rail::RailKept {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    ghostex_gx_core::sidebar_rail::rail_kept(settings.object(), layout)
}

/// The pinned items' keys, top to bottom across both sections: rail items' keys, links'
/// `link:<id>`, and separators' `sep:<id>`.
#[allow(dead_code)]
pub(crate) fn sidebar_rail_pins() -> Vec<String> {
    sidebar_rail_layout().all()
}

/// The artwork of the item `key`.
pub(crate) fn rail_item_icon(key: &str) -> &'static str {
    match key {
        "search" => "titlebar/search.svg",
        "agentsHub" => "titlebar/users-group.svg",
        "classic" => "titlebar/app-window.svg",
        "flow" => "titlebar/islands.svg",
        "allPanes" => "titlebar/panes-overview.svg",
        "allAutomations" => "titlebar/clock.svg",
        "commands" => "titlebar/bolt.svg",
        "remote" => "titlebar/devices.svg",
        "remoteScreen" => "titlebar/device-desktop.svg",
        "hermes" | "hermesWeb" => "agent-icons/hermes-agent.svg",
        "gbots" => "titlebar/ghost.svg",
        // Autopilot's mark everywhere else (Settings, the chat's pill).
        "autopilot" => "titlebar/plane.svg",
        "claude" => "agent-icons/claude.svg",
        "grok" => "agent-icons/grok-build.svg",
        "codexWeb" => "agent-icons/codex.svg",
        "voiceCall" => "titlebar/headset.svg",
        "freefall" => "titlebar/parachute.svg",
        "heyGhostex" => "titlebar/microphone.svg",
        "settings" => "titlebar/settings.svg",
        "theme" => "titlebar/palette.svg",
        "usage" => "titlebar/chart-line.svg",
        "storage" => "titlebar/database.svg",
        "mediaGen" => "titlebar/photo.svg",
        "achievements" => "titlebar/trophy.svg",
        "library" => "titlebar/folders.svg",
        "livePages" => "titlebar/file-type-html.svg",
        "docs" => "titlebar/book.svg",
        _ => "titlebar/dots.svg",
    }
}

/// The hotkey that does what item `key`'s click does, for its tooltip; None for items without one
/// (links and extension views too).
///
/// CDXC:Sidebar 2026-12-03 DECISION:
/// User: "let's please show hotkeys when hovering over the buttons in the rail on the left". A rail
/// button's tooltip ends with the hotkey of the action its click runs, read from the current
/// bindings (`titlebar_tooltip_label`), so a rebinding in Settings > Hotkeys shows there and an
/// unbound one leaves the plain name. Toggle sidebar already had its own.
pub(crate) fn rail_item_hotkey(key: &str) -> Option<&'static str> {
    match key {
        "search" => Some("openSearch"),
        "commands" => Some("openCommandPalette"),
        "settings" => Some("openSettings"),
        "voiceCall" => Some("toggleVoiceAgent"),
        "usage" => Some("toggleUsageWindow"),
        _ => None,
    }
}

/// The icon's size in its 20pt box. Outline icons fill the box; the solid logos fill their square
/// edge to edge and look heavier, so they are drawn smaller (the header's rule, header_pins_look.rs).
pub(crate) fn rail_item_icon_size(key: &str) -> f32 {
    match key {
        "claude" => 15.0,
        "grok" | "codexWeb" => 16.0,
        "hermes" | "hermesWeb" => 18.0,
        _ => RAIL_ICON,
    }
}

/// What one item shows now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RailItemState {
    /// The item applies here (its extension is on, its view can open in this window).
    pub(crate) available: bool,
    /// Its page, view or popup is the one on screen: the filled tile, and an unpinned item shows
    /// on the rail while this holds.
    pub(crate) showing: bool,
    /// Something it shows needs the user (Autopilot's rows only): a small red dot on the button.
    pub(crate) dot: bool,
}

/// A pinned link, as its rail button shows it (packages/gx-core/src/sidebar_rail.rs,
/// `RAIL_LINK_PIN_PREFIX`). The web build has no links' page, so it never pins one.
#[cfg_attr(ghostex_web, allow(dead_code))]
#[derive(Clone)]
pub(crate) struct RailLinkPin {
    pub(crate) id: String,
    /// Its name, or its host and port without one: the tooltip.
    pub(crate) label: String,
    /// Optional chosen app icon SVG path (`titlebar/<name>.svg`). When `None`, `image` (or the
    /// globe fallback) is drawn instead.
    pub(crate) icon: Option<gpui::SharedString>,
    /// The site's icon once its page has been opened; the globe without one (ignored when `icon`
    /// is set).
    pub(crate) image: Option<std::sync::Arc<gpui::Image>>,
    /// Its page is the one on screen.
    pub(crate) showing: bool,
}

/// An enabled extension's side panel view, as its ⋯ row and its pin (`ext:<id>`) show it
/// (packages/gx-core/src/sidebar_rail.rs, `RAIL_EXTENSION_PIN_PREFIX`). The web build lists none.
#[cfg_attr(ghostex_web, allow(dead_code))]
#[derive(Clone)]
pub(crate) struct RailExtensionView {
    pub(crate) id: String,
    /// Its view's title: the tooltip and the ⋯ row's label.
    pub(crate) title: String,
    /// The extension's own icon.
    pub(crate) image: Option<std::sync::Arc<gpui::Image>>,
    /// Its view is the one in the side panel.
    pub(crate) showing: bool,
}

/// What a rail button draws: its tooltip, and its artwork (an image, such as a link's site icon,
/// stands in for the outline icon when there is one).
#[derive(Clone)]
pub(crate) struct RailButtonFace {
    pub(crate) label: String,
    pub(crate) icon: gpui::SharedString,
    pub(crate) icon_size: f32,
    pub(crate) image: Option<std::sync::Arc<gpui::Image>>,
}

/// What is being dragged along the rail: either a button (built-in or link) or a separator line.
#[derive(Clone)]
pub(crate) enum RailDragArtwork {
    Button(RailButtonFace),
    Separator,
}

/// A drop position on the rail: before `index` in `section` (or at the end when `index >= len`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RailDropTarget {
    pub(crate) section: ghostex_gx_core::sidebar_rail::RailSection,
    pub(crate) index: usize,
    /// Among the icons that stay in view, or among the tucked away ones (fold.rs).
    pub(crate) in_view: bool,
}

/// Where a pinned entry is drawn (fold.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RailPlace {
    /// Always in view.
    Kept,
    /// Behind the arrow.
    Tucked,
    /// Tucked away and the fold is closed, but its page is on screen: under the dashed line until
    /// that closes.
    Showing,
}

impl RailPlace {
    pub(super) fn of(kept: bool, showing: bool) -> Self {
        match (kept, showing) {
            (true, _) => Self::Kept,
            (false, true) => Self::Showing,
            (false, false) => Self::Tucked,
        }
    }
}

/// One pinned entry, ready to draw.
pub(super) struct RailEntry {
    pub(super) button: gpui::AnyElement,
    /// Its slot's height, the gap to its neighbours included.
    pub(super) height: f32,
    pub(super) place: RailPlace,
    pub(super) separator: bool,
    /// Classic or Flow, which a line sets apart from the icons under them.
    pub(super) window_kind: bool,
    /// All panes, which that line lets stand above them.
    pub(super) all_panes: bool,
    /// Something it shows needs the user.
    pub(super) dot: bool,
}

/// A pinned icon or separator being dragged along the rail.
#[derive(Clone)]
pub(crate) struct DraggedRailItem {
    pub(crate) key: String,
    pub(crate) artwork: RailDragArtwork,
}

/// The ghost that follows the pointer while an icon or separator is dragged.
pub(crate) struct RailDragPreview {
    pub(crate) artwork: RailDragArtwork,
    pub(crate) fill: Hsla,
    pub(crate) border: Hsla,
    pub(crate) color: Hsla,
}

/// Where a rail button was last painted.
pub(crate) type RailBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

/// The window's rail: where its buttons were painted, for the menus and popups they open.
#[derive(Default)]
pub(crate) struct SidebarRailState {
    /// The ⋯ button.
    pub(crate) more_bounds: RailBounds,
    /// The rail column itself, where its menus are drawn from (`render_native_rail_menu`).
    pub(crate) frame: RailBounds,
    /// Where the next compact Theme editor opens beside: the pinned Theme button just clicked, or
    /// ⋯ for its menu's Theme row (host.rs); taken when the editor opens
    /// (native_app_modal_lifecycle.rs). None opens it at its usual place.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) theme_editor_anchor: Cell<Option<Bounds<Pixels>>>,
    /// The icons tucked away behind the arrow, open or closed (fold.rs).
    pub(super) fold: super::fold::RailFold,
    items: RefCell<HashMap<String, RailBounds>>,
    /// The buttons Tab reaches.
    focus_handles: RefCell<HashMap<&'static str, gpui::FocusHandle>>,
    /// Which half of the rail has the pointer (`Some(true)`: the top), for the hidden sidebar's
    /// reveal (`sidebar_rail_reveal_hover` in host.rs). None off the rail.
    #[cfg(not(ghostex_web))]
    pub(crate) reveal_half: Option<bool>,
    /// Counts the pointer's moves between halves, so a dwell that ended elsewhere does nothing.
    #[cfg(not(ghostex_web))]
    pub(crate) reveal_generation: u64,
    /// The sidebar was just closed from the rail, or the column pressed: nothing floats out until
    /// the pointer has left.
    #[cfg(not(ghostex_web))]
    pub(crate) reveal_held: bool,
    /// The rail armed the reveal, so leaving it disarms what it armed.
    #[cfg(not(ghostex_web))]
    pub(crate) reveal_armed: bool,
    /// The tooltip of the button under the pointer (tooltip.rs).
    #[cfg(not(ghostex_web))]
    pub(crate) tooltip: super::tooltip::RailTooltipState,
    /// Cached GPUI view hosting the rail column so chat frames replay it instead of rebuilding.
    pub(super) host: Option<gpui::Entity<super::render::SidebarRailHost>>,
    /// Extensions turned on or off from ⋯ that gxserver has not answered for yet (off.rs).
    #[cfg(not(ghostex_web))]
    pub(super) extensions_switching: HashMap<String, bool>,
    pub(super) host_key: Cell<Option<super::render::SidebarRailKey>>,
}

impl SidebarRailState {
    /// The rail of a window whose saved layout had its other icons pinned open, or not.
    #[cfg(not(ghostex_web))]
    pub(crate) fn restored(pinned_open: bool) -> Self {
        Self {
            fold: super::fold::RailFold::restored(pinned_open),
            ..Self::default()
        }
    }

    /// Whether the icons behind the arrow are pinned open.
    #[cfg(not(ghostex_web))]
    pub(crate) fn pinned_open(&self) -> bool {
        self.fold.pinned
    }

    pub(super) fn focus_handle(&self, key: &'static str, cx: &gpui::App) -> gpui::FocusHandle {
        self.focus_handles
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The rail button that has the keyboard.
    pub(super) fn focused(&self, window: &gpui::Window) -> Option<gpui::FocusHandle> {
        let handles = self.focus_handles.borrow();
        handles
            .values()
            .find(|focus| focus.is_focused(window))
            .cloned()
    }

    /// Where item `key`'s button was last painted.
    pub(crate) fn item_bounds(&self, key: &str) -> RailBounds {
        self.items
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }
}
