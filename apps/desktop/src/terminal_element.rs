/*
CDXC:Terminal 2026-07-03:
P1c GPUI-composited terminal renderer over the P1b terminal model. One
`TerminalView` entity owns the model plus the render caches; `TerminalElement`
is a thin gpui::Element that reads them each frame. Replaces native Ghostty
child views for portability (P1e swaps it into the panes).

Frame flow: model wakeups arrive on background threads through the event sink,
get marshalled to the gpui foreground via an unbounded channel + entity task,
and each wakeup takes EXACTLY ONE snapshot immediately (row dirty flags are
relative to the previous snapshot, so skipping or coalescing snapshots would
lose that frame's diff). The latest snapshot is kept as the current frame;
prepaint never touches the model except on first layout and grid resize.

Caching: shaped rows are cached per viewport row and invalidated by the
snapshot's dirty info (`Clean` global → whole previous layout reused; row
dirty → that row reshaped). Background spans merge horizontally only, per
row, so a row's cache entry is self-contained and dirty tracking stays sound;
whole-frame vertical rect merging would couple rows and defeat the cache.

Column alignment: text runs are shaped with `force_width = cell_width`, which
snaps every base glyph to its cell. A Wide cell would receive only one forced
cell of advance inside a batch, so wide cells always flush the current batch
and paint as their own run positioned by grid column; spacer cells keep the
cells vector column-aligned and are skipped for text.

CDXC:Terminal 2026-07-04 (P1d):
Input rides libghostty-vt's own encoders so encoding always matches the modes
the running program set. Key path: the platform delivers plain-alt text keys
and IME composition to the InputHandler (marked text renders, commits write
UTF-8 to the PTY); every other key hits the on_key_event listener and goes
through the vt key encoder (kitty/legacy/DECCKM synced from live terminal
state) — an encoded key is consumed, an un-encoded one (bare mods, unbound
cmd chords) propagates so app bindings still work. Mouse path: with a
tracking mode active (and shift not held, the xterm local-override), events
encode through the vt mouse encoder in DEVICE pixels matching the PTY cell
sizes; otherwise the view owns click-to-focus plus cell/word/line drag
selection in viewport coordinates. Wheel routes by terminal state: reported,
arrow keys (alt screen + mode 1007), or local scrollback viewport scrolling.
Copy trims per-row trailing whitespace and joins rows with newlines; paste
uses the vt paste encoder (bracketed mode + unsafe byte stripping).

Known follow-ups: selection is viewport-relative (drifts under output,
no soft-wrap join on copy), modifier-only kitty events aren't wired.

CDXC:Terminal 2026-07-04 (P1e):
The view is the app-facing integration boundary: it emits TerminalViewEvent
(title/pwd readback after wakeups, bell, exit, cmd+click URL opens) instead
of letting pane code reach into the model, and it owns the parity features
the panes rely on: alt+drag rectangular selection, OSC 8 hyperlink hover
underline plus a conservative scheme-based URL scan of the hovered row
(libghostty-vt has no regex link detection), and a viewport-scoped search
(`set_search_needle`/`navigate_search`) whose matches recompute per
snapshot. pwd has no dedicated vt callback, so title/pwd re-read on every
wakeup and only changes are emitted.
*/

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Arc;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};
use web_time::Instant;

use futures::StreamExt as _;
use image::Frame;

use gpui::StatefulInteractiveElement as _;
use gpui::{
    App, BorderStyle, Bounds, BoxShadow, ClipboardItem, ContentMask, Context, Corners, CursorStyle,
    DevicePixels, DispatchPhase, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, Font, FontStyle,
    FontWeight, Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InteractiveElement,
    IntoElement, KeyContext, KeyDownEvent, KeyUpEvent, Keystroke, LayoutId, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, RenderImage, Rgba, ScrollEvent, ShapedLine, SharedString,
    Size, StrikethroughStyle, Style, Styled, TextAlign, TextRun, TextSystem, UTF16Selection,
    UnderlineStyle as GpuiUnderlineStyle, Window, canvas, div, fill, outline, point,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement, Tooltip};

use crate::app::window::native_modal_kit::{
    APP_SCROLLBAR_EDGE_GAP, APP_SCROLLBAR_NEAR_WIDTH, APP_SCROLLBAR_REST_WIDTH,
    APP_SCROLLBAR_STRIP, app_scrollbar_colors, app_scrollbars_always_shown,
};
use crate::ghostty_vt::{
    VtCellWide, VtDirty, VtImage, VtImageLayer, VtKey, VtKeyAction, VtKeyInput, VtMods,
    VtMouseAction, VtMouseButton, VtMouseInput, VtScrollViewport, VtScrollbar, ffi,
};
use crate::support_logs::{self, GpuiDiagnosticScenario, GpuiSupportLog};
use crate::terminal_model::{
    Rgb, SnapshotCell, SnapshotRow, TerminalConfirmCloseBehavior, TerminalEvent, TerminalEventSink,
    TerminalExit, TerminalModel, TerminalSnapshot, TerminalSpawnConfig, TerminalTextRow,
    UnderlineStyle as CellUnderline, WheelRoute,
};
use crate::terminal_scrollbar_reveal::ScrollbarReveal;
use crate::terminal_wheel;

gpui::actions!(
    ghostex_terminal,
    [
        TerminalContextMenuCopy,
        TerminalContextMenuPaste,
        TerminalContextMenuSelectAll,
        TerminalContextMenuAddToChat,
        TerminalCopyHotkey,
        TerminalSelectAllHotkey
    ]
);

/// The host's Edit menu actions the terminal answers. The host owns the menu,
/// and this file is also built into binaries without it, so the host hands the
/// action types in. Cut has no meaning in a terminal and stays unanswered.
#[derive(Clone, Copy)]
pub struct TerminalEditMenuActions {
    pub copy: TypeId,
    pub paste: TypeId,
    pub select_all: TypeId,
}

pub(crate) const TERMINAL_KEY_CONTEXT: &str = "GhostexGpuiTerminal";
const TERMINAL_CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);
/// How long a displayed zmx viewer holds its frame after a resize-and-claim.
/// The hold ends once PTY output has been quiet for `ZMX_REFLOW_QUIET`, so the
/// daemon's post-claim dump and the agent TUI's SIGWINCH redraw land in one
/// paint, and at `ZMX_REFLOW_CAP` after the last claim at the latest. The quiet
/// window must outlast the gap between the dump and the TUI's redraw (the dump
/// alone is the daemon's reflow of the old width, where long border lines
/// wrap) and the workarea's double layout pass on a session switch, where the
/// pane settles to its final height about 150ms after its first layout and
/// each layout claims again.
const ZMX_REFLOW_QUIET: Duration = Duration::from_millis(250);
const ZMX_REFLOW_CAP: Duration = Duration::from_millis(400);
/// Longest a synchronized-output update (DECSET 2026) may defer painting, so a
/// producer that never sends the closing reset cannot freeze the view.
const SYNCHRONIZED_OUTPUT_TIMEOUT: Duration = Duration::from_millis(300);
const TERMINAL_SCROLLBAR_MIN_KNOB_HEIGHT: f32 = 24.0;
const TERMINAL_SCROLL_BUTTON_SIZE: f32 = 28.125;
/// Edge inset for the terminal's remaining overlay chrome: scroll-to-top and
/// scroll-to-bottom sit 13px in from the bottom-right pane edge.
const TERMINAL_ACTION_BUTTON_EDGE_INSET: f32 = 13.0;
const TERMINAL_BUTTON_GAP: f32 = 0.0;
const TERMINAL_SCROLL_BUTTON_VISIBILITY_THRESHOLD: f32 = 200.0;
const TERMINAL_SCROLL_BUTTON_MIN_WIDTH: f32 = 80.0;
const TERMINAL_SCROLL_BUTTON_MIN_HEIGHT: f32 = 96.0;

/// Terminal font configuration used for cell metrics and run shaping.
/// TODO(P1e): sync from the app's terminal settings (shared_settings
/// font-family/size/weight) instead of this hardcoded app default.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalFontConfig {
    pub family: SharedString,
    pub size: Pixels,
    pub weight: FontWeight,
    /// Weight bold cells (SGR 1) draw at, resolved once per config change
    /// by [`TerminalFontConfig::resolve_bold_weight`].
    pub bold_weight: FontWeight,
    /// Ghostty's `bold-color`; `None` keeps bold cells in their own colour.
    pub bold_color: Option<TerminalBoldColor>,
    pub cell_width_adjustment: TerminalMetricAdjustment,
    pub cell_height_adjustment: TerminalMetricAdjustment,
}

impl Default for TerminalFontConfig {
    fn default() -> Self {
        Self {
            family: "JetBrains Mono".into(),
            size: px(13.),
            weight: FontWeight::LIGHT,
            bold_weight: FontWeight::BOLD,
            bold_color: None,
            cell_width_adjustment: TerminalMetricAdjustment::None,
            cell_height_adjustment: TerminalMetricAdjustment::None,
        }
    }
}

impl TerminalFontConfig {
    /// CDXC:Terminal 2026-10-20 DECISION:
    /// User: "fix this by adding a setting enabled by default" (GitHub issue #264, bold text always drew heavier and ignored Ghostty's bold keys). Settings > Terminal "Bold text uses a heavier font" (`terminalBoldUsesHeavierFont`, on) keeps the heavier bold; off draws bold cells at the regular weight so bold differs by colour only. An explicit `font-style-bold` or `font-variation-bold` in Ghostex's terminal config wins over the switch; `bold-color` is independent of it.
    pub fn resolve_bold_weight(
        &mut self,
        ghostty_bold_weight: Option<FontWeight>,
        heavier_font: bool,
    ) {
        self.bold_weight = ghostty_bold_weight.unwrap_or(if heavier_font {
            FontWeight::BOLD
        } else {
            self.weight
        });
    }
}

/// Ghostty's `bold-color`, applied the way Ghostty's own renderer does
/// (`Style.fg` in `.dependencies/ghostty/src/terminal/style.zig`): both forms
/// draw a bold palette 0-7 foreground with its bright twin (8-15), and a
/// colour also replaces the default foreground of bold text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TerminalBoldColor {
    Bright,
    Rgb(Rgb),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TerminalMetricAdjustment {
    #[default]
    None,
    Percent(f32),
    Absolute(f32),
}

impl TerminalMetricAdjustment {
    fn apply(self, value: Pixels) -> Pixels {
        match self {
            Self::None => value,
            Self::Percent(delta) => px((value.as_f32() * (1.0 + delta)).max(1.0)),
            Self::Absolute(delta) => px((value.as_f32() + delta).max(1.0)),
        }
    }
}

/// Cursor shape to draw. Defaults to Block; P1e syncs the real shape from
/// terminal modes/settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalCursorShape {
    Block,
    Bar,
    Underline,
}

/// Ghostty's `TerminalColor`: a colour, or the word `cell-foreground` or `cell-background` for a
/// colour of the cell the cursor or the selection is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalConfiguredColor {
    Rgb(Rgb),
    CellForeground,
    CellBackground,
}

impl TerminalConfiguredColor {
    /// The cell's colours are the ones it shows, so an inverse cell gives them swapped, and `faint`
    /// does not dim them, as in Ghostty (`rebuildCells` in
    /// `.dependencies/ghostty/src/renderer/generic.zig`).
    fn resolve(
        self,
        cell: Option<&SnapshotCell>,
        frame: &TerminalSnapshot,
        bold_color: Option<TerminalBoldColor>,
    ) -> Rgb {
        let (foreground, background) = cell.map_or((frame.foreground, None), |cell| {
            undimmed_cell_colors(cell, frame, bold_color)
        });
        match self {
            Self::Rgb(color) => color,
            Self::CellForeground => foreground,
            Self::CellBackground => background.unwrap_or(frame.background),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalMouseShiftCapture {
    #[default]
    False,
    True,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalBackgroundImageFit {
    Contain,
    #[default]
    Cover,
    Stretch,
    Natural,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalBackgroundImage {
    pub path: PathBuf,
    pub opacity: f32,
    pub fit: TerminalBackgroundImageFit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalViewSettings {
    /// CDXC:Theming 2026-09-14 DECISION:
    /// User: terminal scroll-to-top and scroll-to-bottom buttons use light colors when the terminal is set to light.
    /// Carry the resolved terminal appearance so these controls follow the terminal's override independently of the app theme.
    pub light_theme: bool,
    pub cursor_shape: TerminalCursorShape,
    pub background_image: Option<TerminalBackgroundImage>,
    /// How much of the default background the pane paints itself; window glass sets it to 0 so the
    /// frosted surface behind the pane shows through. Cells with an explicit background still
    /// paint it in full.
    pub background_alpha: f32,
    pub cursor_blink: bool,
    pub cursor_opacity: f32,
    /// `cursor-color` when it names a cell colour. A plain colour is the terminal's own cursor
    /// colour instead (`GpuiTerminalColorDefaults::cursor`), which programs can ask for and change;
    /// one a program sets wins over this.
    pub cursor_color: Option<TerminalConfiguredColor>,
    pub cursor_text: Option<TerminalConfiguredColor>,
    /// Only drawn when `selection_uses_cell_colors`; otherwise selected text keeps its own colours.
    pub selection_foreground: Option<TerminalConfiguredColor>,
    pub selection_background: Option<TerminalConfiguredColor>,
    pub selection_clear_on_copy: bool,
    pub selection_clear_on_typing: bool,
    pub selection_word_chars: String,
    pub copy_on_select: bool,
    pub selection_clipboard_enabled: bool,
    pub clipboard_trim_trailing_spaces: bool,
    pub mouse_hide_while_typing: bool,
    pub mouse_scroll_precision: f32,
    pub mouse_scroll_discrete: f32,
    pub mouse_shift_capture: TerminalMouseShiftCapture,
    pub scrollbar_visible: bool,
    pub scroll_to_bottom_when_typing: bool,
}

impl Default for TerminalViewSettings {
    fn default() -> Self {
        Self {
            light_theme: false,
            cursor_shape: TerminalCursorShape::Block,
            background_image: None,
            background_alpha: 1.0,
            cursor_blink: false,
            cursor_opacity: 1.0,
            cursor_color: None,
            cursor_text: None,
            selection_foreground: None,
            selection_background: None,
            selection_clear_on_copy: false,
            selection_clear_on_typing: true,
            selection_word_chars: " \t'\"│`|:;,()[]{}<>$".to_string(),
            copy_on_select: false,
            selection_clipboard_enabled: false,
            clipboard_trim_trailing_spaces: true,
            mouse_hide_while_typing: false,
            mouse_scroll_precision: 1.0,
            mouse_scroll_discrete: 3.0,
            mouse_shift_capture: TerminalMouseShiftCapture::False,
            scrollbar_visible: true,
            scroll_to_bottom_when_typing: true,
        }
    }
}

impl TerminalViewSettings {
    /// Whether a selection colour names a cell colour, so every selected cell has colours of its
    /// own (`selected_cell_colors`) and one tint over the row can't show them.
    fn selection_uses_cell_colors(&self) -> bool {
        [self.selection_foreground, self.selection_background]
            .into_iter()
            .flatten()
            .any(|color| !matches!(color, TerminalConfiguredColor::Rgb(_)))
    }
}

/// Selection over viewport cells. Linear selections cover every cell from
/// `start` (inclusive) walking left-to-right/top-to-bottom to `end`
/// (exclusive column on the end row); rectangular selections (alt+drag)
/// cover the column range on every row between start and end. Driven by
/// mouse selection below; ranges are normalized (start/end swapped as
/// needed) wherever they are consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSelection {
    pub start_row: u64,
    pub start_col: u16,
    pub end_row: u64,
    pub end_col: u16,
    pub rectangular: bool,
}

/// Drag granularity from the click count (single/double/triple click) plus
/// the alt+drag rectangular mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectMode {
    Cell,
    Block,
    Word,
    Line,
}

/// App-facing notifications from a live terminal view. The pane layer
/// subscribes to route titles/pwd into tab chrome, bell into the app's
/// bell path, exits into tab lifecycle, and cmd+click URLs into the app's
/// vetted opener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalViewEvent {
    TitleChanged(String),
    PwdChanged(String),
    Bell,
    Exited(TerminalExit),
    OpenUrlRequested(String),
    PasteRequested,
    /// The context menu's Add to Chat, with the selected text.
    AddToChatRequested(String),
    ControlVRequested,
    PathsDropped(Vec<PathBuf>),
    AttachPathsRequested,
    AgentActionRequested(TerminalAgentActionRequest),
    EscapePressed,
    FirstPromptTitleGenerationCancelRequested,
    PromptEditorShortcutRequested,
    FocusChanged {
        focused: bool,
    },
    KeyRouteDiagnostic(TerminalKeyRouteDiagnostic),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalAgentActionRequest {
    Rename,
    Sleep,
    DelayedActions,
    CloseAfterDone,
    Fork,
    FullReload,
    ExportTranscript,
    SessionNote,
    StashPrompt,
    StashedPrompts,
    ToggleChatView,
}

/// Text-free metadata for diagnosing the GPUI-to-libghostty key boundary.
/// Scalar values identify layout translation without retaining typed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalKeyRouteDiagnostic {
    pub action: &'static str,
    pub accepted: bool,
    pub consumed_mods: VtMods,
    pub key_name: &'static str,
    pub key_codepoint: Option<u32>,
    pub key_char_codepoint: Option<u32>,
    pub kitty_keyboard_flags: Option<u8>,
    pub mods: VtMods,
    pub option_as_alt_translation: bool,
    pub utf8_codepoint: Option<u32>,
}

/// Hovered link under the pointer: OSC 8 hyperlink or a scheme-scanned URL
/// in the hovered row. `row`/`cols` bound the hover underline.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HoveredLink {
    url: String,
    row: u16,
    cols: Range<u16>,
}

/// Viewport-scoped find state: matches recompute against the current
/// snapshot on every refresh, so highlights track live output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TerminalSearch {
    needle: String,
    /// `(absolute scrollback row, column range)` per match, in buffer order.
    matches: Vec<(u64, Range<u16>)>,
    /// Index into `matches` of the currently selected match.
    selected: usize,
}

/// An in-progress local selection drag, anchored at the mouse-down cell.
#[derive(Clone, Copy, Debug)]
struct SelectionDrag {
    mode: SelectMode,
    anchor: (u64, u16),
}

/// Per-cell metrics derived from the configured font.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CellMetrics {
    cell_width: Pixels,
    line_height: Pixels,
}

impl CellMetrics {
    /// The columns and rows that fit in a box.
    fn grid_in(self, room: Size<Pixels>) -> (u16, u16) {
        let width = room.width.max(self.cell_width);
        (
            ((width / self.cell_width) as u16).max(1),
            ((room.height / self.line_height) as u16).max(1),
        )
    }
}

/// The grid a terminal drawn with this font settles on in a box this size, for starting its viewer at the right size.
pub fn terminal_grid_in(
    font: &TerminalFontConfig,
    room: Size<Pixels>,
    text_system: &TextSystem,
) -> (u16, u16) {
    compute_cell_metrics(font, text_system).grid_in(room)
}

/// A horizontal run of same-colored cells within one row.
#[derive(Clone, Debug)]
struct CellSpan {
    col: u16,
    len: u16,
    color: Hsla,
}

/// A shaped text run anchored at a grid column.
struct PositionedRun {
    col: u16,
    shaped: ShapedLine,
}

/// Cached per-row layout: everything needed to paint one row except
/// selection/cursor/marked text, which change independently of row content.
struct RowLayout {
    bg_spans: Vec<CellSpan>,
    overline_spans: Vec<CellSpan>,
    runs: Vec<PositionedRun>,
    graphics: Vec<(Bounds<Pixels>, Hsla)>,
}

struct CursorLayout {
    col: u16,
    row: u16,
    width_cells: u16,
    shape: TerminalCursorShape,
    color: Hsla,
    /// Unfocused terminals draw a hollow (outline) block instead of a
    /// filled cursor.
    hollow: bool,
    /// Block cursors repaint the covered glyph in the inverted color.
    overlay: Option<ShapedLine>,
}

struct MarkedTextLayout {
    col: u16,
    row: u16,
    shaped: ShapedLine,
    background: Hsla,
    /// Caret x-offset inside the preedit, from the IME-reported selection.
    caret_x: Option<Pixels>,
    caret_color: Hsla,
}

struct ScrollbarLayout {
    slot: Bounds<Pixels>,
    knob: Bounds<Pixels>,
    knob_color: Hsla,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TerminalScrollButtonVisibility {
    top: bool,
    bottom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalScrollEdge {
    Top,
    Bottom,
}

/// Prepaint output consumed by paint; positions are grid coordinates
/// converted to pixels against the element origin at paint time.
pub struct TerminalLayout {
    metrics: CellMetrics,
    background: Hsla,
    rows: Vec<Arc<RowLayout>>,
    selection_spans: Vec<(u16, CellSpan)>,
    search_spans: Vec<(u16, CellSpan)>,
    link_underline: Option<(u16, CellSpan)>,
    cursor: Option<CursorLayout>,
    marked_text: Option<MarkedTextLayout>,
    scrollbar: Option<ScrollbarLayout>,
    /// Kitty graphics pictures in draw order (layer, then z).
    images: Vec<ImageLayout>,
}

/// One Kitty graphics picture to draw, relative to the element's origin. `dest` is the part shown (the placement's cells); `image_bounds` is where the whole texture would land at that scale, so `paint_image` crops it to the placement's source rectangle.
struct ImageLayout {
    layer: VtImageLayer,
    dest: Bounds<Pixels>,
    image_bounds: Bounds<Pixels>,
    image: Arc<RenderImage>,
}

impl TerminalLayout {
    /// A layout that paints only the pane background: no cells, cursor or overlays.
    fn background_only(metrics: CellMetrics, background: Hsla) -> Self {
        Self {
            metrics,
            background,
            rows: Vec::new(),
            selection_spans: Vec::new(),
            search_spans: Vec::new(),
            link_underline: None,
            cursor: None,
            marked_text: None,
            scrollbar: None,
            images: Vec::new(),
        }
    }
}

/// The right press's position, whether text is selected, and the link under the pointer (resolved
/// against the shell's folder, as Cmd+click opens it), for the host's Copy/Paste menu.
pub type TerminalContextMenuHandler =
    Box<dyn Fn(Point<Pixels>, bool, Option<String>, &mut Window, &mut App)>;

/// Called after this view writes the clipboard for the user (copy on select,
/// Cmd+C, OSC 52). The element stays host-agnostic: the app installs the copy
/// sound here, and the standalone demo binary installs nothing.
pub type TerminalCopyHandler = Box<dyn Fn(&mut App)>;

/// The armed reflow hold of a displayed zmx viewer (`TerminalView::zmx_reflow_hold`).
struct ZmxReflowHold {
    /// Identifies this hold to its settle timer, so a timer armed for an
    /// earlier hold does nothing.
    token: u64,
    /// When the hold ends regardless of output: `ZMX_REFLOW_CAP` after the
    /// latest claim.
    deadline: web_time::Instant,
    /// The latest claim or PTY output; the hold settles `ZMX_REFLOW_QUIET`
    /// after it.
    last_activity: web_time::Instant,
    /// Paint only the background while held: the viewer has no frame that
    /// shows current content at the grid last on screen (a new viewer, output
    /// that arrived while parked, or a frame taken at the chat width).
    blank: bool,
}

/// Viewport a zmx viewer had before it parked at another grid
/// (`TerminalView::parked_viewport`).
#[derive(Clone, Copy)]
struct ParkedViewport {
    cols: u16,
    rows: u16,
    offset: u64,
    at_bottom: bool,
}

/// Entity that owns a live terminal: the P1b model, the latest snapshot, and
/// the shaped-row cache. Rendered by [`TerminalElement`]; its own `Render`
/// impl just emits that element so `cx.notify()` re-renders naturally.
pub struct TerminalView {
    context_menu_handler: TerminalContextMenuHandler,
    copy_handler: Option<TerminalCopyHandler>,
    edit_menu_actions: Option<TerminalEditMenuActions>,
    model: TerminalModel,
    font: TerminalFontConfig,
    /// Settings/config-derived size restored by the focused-surface reset shortcut.
    configured_font_size: Pixels,
    frame: Option<TerminalSnapshot>,
    row_cache: Vec<Option<Arc<RowLayout>>>,
    /// Broadcast mode's screen mask the cached rows were laid out under
    /// (`broadcast_row_masks`); a change lays every row out again.
    row_mask_key: Option<u64>,
    /// The rows inside a private key block as they were last laid out (`broadcast_row_masks`).
    row_key_block: Vec<bool>,
    /// Atlas textures of the Kitty graphics pictures on screen: image id to (pixels generation, texture).
    image_textures: HashMap<u32, (u64, Arc<RenderImage>)>,
    /// Frees `image_textures` from the window's atlas when this view goes away.
    image_textures_release: Option<gpui::Subscription>,
    cached_metrics: Option<CellMetrics>,
    exit: Option<TerminalExit>,
    pub cursor_shape: TerminalCursorShape,
    settings: TerminalViewSettings,
    /// Selection over viewport cells, driven by the mouse handlers below.
    pub selection: Option<TerminalSelection>,
    /// IME marked (pre-edit) text drawn at the cursor, driven by the
    /// EntityInputHandler impl below.
    pub marked_text: Option<String>,
    /// Caret/selection inside `marked_text` in UTF-16 offsets, as reported
    /// by the IME. Backs `selected_text_range` so the IME sees a truthful
    /// client and keeps owning editing keys mid-composition, and places the
    /// caret inside the preedit overlay.
    marked_selection_utf16: Option<Range<usize>>,
    /// CDXC:Terminal 2026-10-21 WHY:
    /// Linux IMEs (Fcitx5 over Wayland text-input and X11 XIM) only learn where the cursor is when GPUI pushes it, so the candidate window stayed where it was when PTY output moved the cursor. Prepaint compares the cursor cell, element bounds and cell metrics and asks GPUI to re-send the rectangle on a change; the preedit itself is covered by the input-handler callbacks, which invalidate on every edit.
    last_reported_ime_cursor: Option<(Option<(u16, u16)>, Bounds<Pixels>, CellMetrics)>,
    /// CDXC:Terminal 2026-09-27 WHY:
    /// Windows dead keys need both the accent and the following text key to reach TranslateMessage; encoding the following key directly would leave Windows' dead-key state pending even after sending the composed character.
    pending_character_input: bool,
    /// CDXC:Terminal 2026-11-04 WHY:
    /// Dead keys (U.S. International: ' then e types é, maddada/Ghostex#416) are fixed in this view rather than in the Zed fork, since the fork's key path is right and this view is what kept AppKit from seeing them.
    /// GPUI gives a key to the view before AppKit's text input, and encoding every text key in key down meant AppKit never saw a dead key.
    /// On macOS the first press of a text key without Control, Command, Function or Option now goes to AppKit first, as Ghostty's macOS view does with `interpretKeyEvents`; this field holds that key and its Caps Lock state until AppKit commits text or starts composing.
    /// Option keys keep their own path below: as Alt they are encoded, otherwise their text (ß, ∑, Option dead keys) is written literally as before, because the key encoder would turn ∑ into Alt+W for a kitty report-all program.
    /// Text committed for the key is encoded with it, so kitty-protocol programs get the same key event as before; a dead key becomes marked text, and the composed character it produces with the next key is written as plain text, like other IME commits here and Ghostty's committed preedit.
    /// A held key keeps repeating through the encoder, so the press-and-hold accent picker never opens in a terminal, as in Ghostty, which turns press-and-hold off for itself so held keys repeat.
    awaiting_text_key: Option<(Keystroke, bool)>,
    /// Cmd+A ran Select All on press, so its release must not reach a program
    /// in kitty report-events mode either, as in Ghostty.
    select_all_release_pending: bool,
    focus_handle: FocusHandle,
    /// Focus state as of the last prepaint; edges send focus reports
    /// (mode 1004) and switch the cursor to hollow.
    focused: bool,
    last_modifiers: Modifiers,
    input_suppressed: bool,
    viewer_retired: bool,
    cursor_blink_visible: bool,
    /// CDXC:Terminal 2026-10-23 WHY:
    /// One blink loop per terminal used to wake every half second for as long as the terminal existed, and the focused one repainted the window on each wake even while the window sat in the background, minimized or covered, or the terminal was not on screen. The loop now runs only while the cursor can be seen blinking (`cursor_blink_wanted`): prepaint starts it and it ends itself on the first tick that finds the terminal unfocused, undrawn for two intervals, or its window inactive, and leaves the cursor drawn steadily until the next prepaint that finds it wanted again.
    cursor_blink_driving: bool,
    /// Whether the window this terminal was last drawn in was the active one at that prepaint; every activation change refreshes the window, so prepaint keeps it current.
    cursor_blink_window_active: bool,
    /// CDXC:Terminal 2026-12-26 WHY:
    /// When the terminal last took a key or paste, gained focus, or its window came to the front. A focused terminal nobody typed in kept repainting the whole window twice a second, which on a computer without a graphics card costs several processor cores; after the theme's caret idle time without any of these the cursor stays drawn steadily, as the text fields' caret does (`cursor_blink` set in main.rs and apps/gpui-web/src/lib.rs).
    cursor_blink_active_at: web_time::Instant,
    /// Local selection drag in progress (left button held, no reporting).
    drag: Option<SelectionDrag>,
    /// The left press was routed to PTY mouse reporting; drag sends motion
    /// and release goes to the PTY even if modes change mid-drag.
    reporting_drag: bool,
    left_button_down: bool,
    /// Sub-row wheel distance not yet dispatched (trackpad smoothness).
    wheel_accum: terminal_wheel::WheelAccumulator,
    /// Scroll-activity reveal state for the overlay scrollbar
    /// ([`terminal_scrollbar_reveal`]).
    scrollbar_reveal: ScrollbarReveal,
    /// A fade/auto-hide driver is running for `scrollbar_reveal`.
    scrollbar_reveal_driving: bool,
    scrollbar_drag_offset: Option<f32>,
    terminal_bounds: Option<Bounds<Pixels>>,
    scroll_button_visibility: TerminalScrollButtonVisibility,
    /// Last OSC title/pwd read back from the terminal, for change detection.
    title: Option<String>,
    pwd: Option<String>,
    /// Grid cell the pointer last hovered, gating link re-resolution.
    hover_cell: Option<(u16, u16)>,
    /// Link under the pointer, if any (underlined; cmd+click opens).
    hovered_link: Option<HoveredLink>,
    /// Active in-terminal find, if open.
    search: Option<TerminalSearch>,
    /// Set by the app's zmx visibility sync when this terminal becomes (or
    /// starts) displayed; the next prepaint writes `ZMX_VISIBLE` after the
    /// real grid resize so the claim carries the grid the slot actually has
    /// (CDXC:Terminal 2026-09-03).
    pending_zmx_visible_announce: bool,
    zmx_visibility_claims_enabled: bool,
    /// CDXC:Zmx 2026-09-19 WHY:
    /// A parked terminal sits at the zmx resting grid, so the first prepaint of a displayed slot resizes it and claims the grid, and the daemon resizes the session. A held "next tab" key passed one such terminal per key repeat. While the app holds the claim (the selection is still moving, app/gx_store/burst.rs) the prepaint keeps the parked grid and claims nothing; the app releases the hold when the selection settles, and the next prepaint resizes and claims once.
    zmx_grid_claim_held: bool,
    /// CDXC:Zmx 2026-09-25 WHY:
    /// Resizing a displayed zmx viewer used to paint the local VT reflow at once, and the daemon's post-claim refresh overwrote it a few frames later; the two reflows diverge (loop.zig handleVisibility), and the agent TUI's SIGWINCH redraw arrives as a third, separate burst, so every sidebar toggle, chat-to-terminal flip and viewer respawn showed several different screens.
    /// While a hold is armed the viewer keeps painting the frame it last showed at its previous grid (or only its background when it has no such frame, see `ZmxReflowHold::blank`), wakeups only record activity, and one refresh lands once output has been quiet for `ZMX_REFLOW_QUIET` or `ZMX_REFLOW_CAP` after the latest claim.
    /// This replaced a separate first-frame mount gate in the host, which kept a new viewer out of layout, so its first claim waited for the gate and the agent ran at the 80x24 spawn grid meanwhile.
    /// Terminals without zmx visibility claims refresh immediately, as before.
    zmx_reflow_hold: Option<ZmxReflowHold>,
    /// Monotonic token for `ZmxReflowHold::token`.
    zmx_reflow_hold_seq: u64,
    /// The grid of the latest prepaint: what a displayed slot last showed. Only a
    /// frame taken at this grid may stand in during a reflow hold.
    displayed_grid: Option<(u16, u16)>,
    /// The grid this view last settled on while displayed (not the chat or parked grid it may rest
    /// at afterwards). A replacement viewer for the same slot spawns its PTY at it (`shown_grid`).
    shown_grid: Option<(u16, u16)>,
    /// Diagnostic Terminal-focus scenario: sequence number of logged frames.
    diagnostic_frame_seq: u64,
    /// CDXC:Terminal 2026-09-25 WHY:
    /// A producer that wraps a redraw in synchronized output (DECSET 2026) asks the terminal not to paint until the matching reset: the zmx refresh dump does, and so do agent TUIs that stream a frame over several PTY reads. Refreshing mid-update painted half-drawn screens.
    /// This is when the mode was first seen active, bounded by `SYNCHRONIZED_OUTPUT_TIMEOUT`: past the bound the view paints normally until the mode resets, the way Ghostty expires a stuck mode.
    synchronized_output_since: Option<web_time::Instant>,
    /// CDXC:Zmx 2026-09-25 WHY:
    /// A viewer that parks at another grid (chat mode claims the 200-column resting width) reflows its local grid, and the redisplay reflow anchors at the bottom, so a viewer scrolled up into scrollback came back at the wrong scroll position.
    /// The viewport is saved when it first parks at another grid and restored by the first redisplay whose grid matches it; a redisplay at another size drops it.
    parked_viewport: Option<ParkedViewport>,
    /// CDXC:Terminal 2026-09-18 WHY:
    /// Every PTY wakeup used to refresh the grid snapshot and notify, and gpui redraws the whole window on any notify, so a hidden agent terminal streaming output behind its chat view redrew the window on every chunk.
    /// A parked or chat-mode terminal only marks its snapshot stale; the next prepaint of a displayed slot takes the fresh frame. Titles and pwd still sync so the sidebar stays current.
    displayed: bool,
    snapshot_stale: bool,
    last_prepaint: Option<web_time::Instant>,
    /// While a panel slides: the size this terminal first had in the slide, and whether it has
    /// changed since (`grid_resize_held`).
    motion_bounds: Option<(Size<Pixels>, bool)>,
}

pub(crate) use crate::hotkey_label::terminal_overlay_hotkey_chord_label;

impl TerminalView {
    /// Spawn the configured process and start pumping model events onto the
    /// gpui foreground. Every Wakeup takes one snapshot and notifies.
    #[allow(dead_code)] // public TerminalView API kept complete: the app drives this element through terminal_gpui_engine
    pub fn spawn(
        config: TerminalSpawnConfig,
        font: TerminalFontConfig,
        context_menu_handler: TerminalContextMenuHandler,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Self> {
        let (sink, event_rx) = Self::event_channel();
        let model = TerminalModel::spawn(config, sink)?;
        Ok(Self::from_model(
            model,
            event_rx,
            font,
            context_menu_handler,
            cx,
        ))
    }

    /// Sink/receiver pair for [`from_model`](Self::from_model), letting
    /// hosts spawn the model fallibly before creating the entity.
    pub fn event_channel() -> (
        TerminalEventSink,
        futures::channel::mpsc::UnboundedReceiver<TerminalEvent>,
    ) {
        let (event_tx, event_rx) = futures::channel::mpsc::unbounded::<TerminalEvent>();
        let sink: TerminalEventSink = Arc::new(move |event| {
            let _ = event_tx.unbounded_send(event);
        });
        (sink, event_rx)
    }

    /// Wrap an already-spawned model and start pumping its events onto the
    /// gpui foreground. The receiver must come from the same
    /// [`event_channel`](Self::event_channel) whose sink the model uses.
    pub fn from_model(
        model: TerminalModel,
        mut event_rx: futures::channel::mpsc::UnboundedReceiver<TerminalEvent>,
        font: TerminalFontConfig,
        context_menu_handler: TerminalContextMenuHandler,
        cx: &mut Context<Self>,
    ) -> Self {
        let configured_font_size = font.size;
        cx.spawn(async move |this, cx| {
            while let Some(event) = event_rx.next().await {
                let Ok(()) = this.update(cx, |view, cx| view.handle_event(event, cx)) else {
                    break;
                };
            }
        })
        .detach();

        Self {
            context_menu_handler,
            copy_handler: None,
            edit_menu_actions: None,
            model,
            font,
            configured_font_size,
            frame: None,
            row_cache: Vec::new(),
            row_mask_key: None,
            row_key_block: Vec::new(),
            image_textures: HashMap::new(),
            image_textures_release: None,
            cached_metrics: None,
            exit: None,
            cursor_shape: TerminalCursorShape::Block,
            settings: TerminalViewSettings::default(),
            selection: None,
            marked_text: None,
            marked_selection_utf16: None,
            last_reported_ime_cursor: None,
            pending_character_input: false,
            awaiting_text_key: None,
            select_all_release_pending: false,
            focus_handle: cx.focus_handle(),
            focused: false,
            last_modifiers: Modifiers::default(),
            input_suppressed: false,
            viewer_retired: false,
            cursor_blink_visible: true,
            cursor_blink_driving: false,
            cursor_blink_window_active: false,
            cursor_blink_active_at: web_time::Instant::now(),
            drag: None,
            reporting_drag: false,
            left_button_down: false,
            wheel_accum: terminal_wheel::WheelAccumulator::default(),
            scrollbar_reveal: ScrollbarReveal::default(),
            scrollbar_reveal_driving: false,
            scrollbar_drag_offset: None,
            terminal_bounds: None,
            scroll_button_visibility: TerminalScrollButtonVisibility::default(),
            title: None,
            pwd: None,
            hover_cell: None,
            hovered_link: None,
            search: None,
            pending_zmx_visible_announce: false,
            zmx_visibility_claims_enabled: false,
            zmx_grid_claim_held: false,
            zmx_reflow_hold: None,
            zmx_reflow_hold_seq: 0,
            displayed_grid: None,
            shown_grid: None,
            diagnostic_frame_seq: 0,
            synchronized_output_since: None,
            parked_viewport: None,
            displayed: true,
            snapshot_stale: false,
            last_prepaint: None,
            motion_bounds: None,
        }
    }

    /// Nothing of what runs in it was there yet when it was last laid out.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn was_blank(&self) -> bool {
        let frame = self.frame.as_ref();
        frame.is_none_or(|frame| frame.images.is_empty() && frame.rows.iter().all(row_is_blank))
    }

    pub fn model(&self) -> &TerminalModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut TerminalModel {
        &mut self.model
    }

    /// Release rendering memory after native routing moves this viewer to retirement.
    pub(crate) fn release_viewer_emulator(&mut self) {
        self.viewer_retired = true;
        self.input_suppressed = true;
        self.focused = false;
        self.pending_zmx_visible_announce = false;
        self.zmx_visibility_claims_enabled = false;
        self.zmx_reflow_hold = None;
        self.frame = None;
        self.row_cache = Vec::new();
        self.cached_metrics = None;
        self.search = None;
        self.selection = None;
        self.marked_text = None;
        self.marked_selection_utf16 = None;
        self.last_reported_ime_cursor = None;
        self.hover_cell = None;
        self.hovered_link = None;
        self.drag = None;
        self.scrollbar_reveal.reset();
        self.model.release_viewer_emulator();
    }

    /// The grid this view last settled on while displayed, for spawning its replacement viewer.
    pub fn shown_grid(&self) -> Option<(u16, u16)> {
        self.shown_grid
    }

    /// Enable ordered size claims for this live zmx attachment, including
    /// attachments first shown in chat or parked before their first prepaint.
    pub fn enable_zmx_visibility_claims(&mut self) {
        self.zmx_visibility_claims_enabled = true;
    }

    /// Ask the next prepaint to announce `ZMX_VISIBLE` with the grid it
    /// settles on. Called when the terminal becomes a displayed slot.
    pub fn request_zmx_visible_announce(&mut self) {
        self.enable_zmx_visibility_claims();
        self.pending_zmx_visible_announce = true;
    }

    /// True between a visible request and the prepaint that claims the real
    /// grid: until then `model().size()` is still the parked resting width and
    /// must not be reported to the daemon as a displayed size.
    pub fn zmx_visible_announce_pending(&self) -> bool {
        self.pending_zmx_visible_announce
    }

    /// Holds or releases the prepaint's grid resize and `ZMX_VISIBLE` claim (see `zmx_grid_claim_held`).
    /// Returns whether that changed, so the caller can ask for the prepaint that acts on it.
    pub fn set_zmx_grid_claim_held(&mut self, held: bool) -> bool {
        std::mem::replace(&mut self.zmx_grid_claim_held, held) != held
    }

    /// Whether the app currently shows this terminal in a slot; hidden terminals stop redrawing the window on output.
    /// Returns whether that changed, so the caller can ask for the prepaint that acts on it.
    pub fn set_displayed(&mut self, displayed: bool) -> bool {
        let changed = std::mem::replace(&mut self.displayed, displayed) != displayed;
        if changed && displayed {
            // A terminal hidden while focused never saw that focus go, so coming back counts here.
            self.cursor_blink_active_at = web_time::Instant::now();
        }
        changed
    }

    /// Resize the cell grid outside a layout pass, keeping the cell pixel
    /// sizes the last prepaint established. Used when a zmx viewer leaves its
    /// displayed slot (chat mode parks it at the resting width); the next
    /// prepaint of a displayed slot resizes back to the real bounds. Cancels a
    /// pending visible announce and any reflow hold: a parked terminal must
    /// not claim the grid.
    ///
    /// The painted snapshot is not refreshed here, so the frame keeps the
    /// content last shown on screen; the redisplay's reflow hold decides
    /// whether it may stand in (`ZmxReflowHold::blank`).
    pub fn resize_grid(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) {
        self.pending_zmx_visible_announce = false;
        self.zmx_reflow_hold = None;
        if (cols, rows) == self.model.size() {
            return;
        }
        if self.parked_viewport.is_none() {
            let (grid_cols, grid_rows) = self.model.size();
            self.parked_viewport = self.model.scrollbar().ok().map(|scrollbar| ParkedViewport {
                cols: grid_cols,
                rows: grid_rows,
                offset: scrollbar.offset,
                at_bottom: scrollbar.offset + scrollbar.len >= scrollbar.total,
            });
        }
        let _ = self.model.resize_grid(cols, rows);
        self.row_cache.clear();
        cx.notify();
    }

    /// Consume the viewport saved when the viewer parked: re-apply it if the
    /// grid is back at the size it was saved at, otherwise drop it. A viewer
    /// that followed the bottom keeps following it.
    fn restore_parked_viewport(&mut self) {
        let Some(parked) = self.parked_viewport.take() else {
            return;
        };
        if (parked.cols, parked.rows) == self.model.size() && !parked.at_bottom {
            self.model.scroll_viewport_to_row(parked.offset);
        }
    }

    pub fn paste_requires_confirmation(&mut self, text: &str) -> bool {
        if text.contains("\u{1b}[201~") {
            return true;
        }
        !self.model.mode_active(ffi::GHOSTTY_MODE_BRACKETED_PASTE) && text.contains('\n')
    }

    pub fn set_copy_handler(&mut self, handler: TerminalCopyHandler) {
        self.copy_handler = Some(handler);
    }

    pub fn set_edit_menu_actions(&mut self, actions: TerminalEditMenuActions) {
        self.edit_menu_actions = Some(actions);
    }

    fn notify_copied(&self, cx: &mut App) {
        if let Some(handler) = &self.copy_handler {
            handler(cx);
        }
    }

    pub fn apply_settings(&mut self, settings: TerminalViewSettings) {
        self.cursor_shape = settings.cursor_shape;
        self.cursor_blink_visible = true;
        self.settings = settings;
        self.cached_metrics = None;
        self.row_cache.fill(None);
    }

    /// CDXC:Theming 2026-09-16 DECISION:
    /// User: refresh all terminals after app or terminal theme changes that affect terminal appearance.
    /// Updating the model's colors alone leaves the displayed snapshot stale until the next PTY output, which idle terminals may never produce.
    pub fn refresh_appearance(&mut self, cx: &mut Context<Self>) {
        self.row_cache.fill(None);
        self.refresh_snapshot();
        cx.notify();
    }

    pub fn apply_font(&mut self, font: TerminalFontConfig) {
        self.configured_font_size = font.size;
        if self.font == font {
            return;
        }
        self.font = font;
        self.cached_metrics = None;
        self.row_cache.fill(None);
    }

    pub fn adjust_font_size(&mut self, delta: f32, min: f32, max: f32) -> bool {
        self.set_font_size(px((self.font.size.as_f32() + delta).clamp(min, max)))
    }

    pub fn reset_font_size(&mut self) -> bool {
        self.set_font_size(self.configured_font_size)
    }

    fn set_font_size(&mut self, size: Pixels) -> bool {
        if self.font.size == size {
            return false;
        }
        self.font.size = size;
        self.cached_metrics = None;
        self.row_cache.fill(None);
        true
    }

    pub fn set_input_suppressed(&mut self, suppressed: bool, cx: &mut Context<Self>) {
        if self.input_suppressed == suppressed {
            return;
        }
        self.input_suppressed = suppressed;
        if suppressed {
            self.marked_text = None;
            self.marked_selection_utf16 = None;
        }
        cx.notify();
    }

    pub fn scroll_to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_to_edge(TerminalScrollEdge::Top, window, cx);
    }

    pub fn scroll_to_bottom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_to_edge(TerminalScrollEdge::Bottom, window, cx);
    }

    /// Read either the visible viewport or the complete scrollback using the
    /// same soft-wrap joining semantics as native Ghostty readback.
    #[allow(dead_code)] // public TerminalView API kept complete: the app drives this element through terminal_gpui_engine
    pub fn read_text(&mut self, visible_only: bool) -> Option<String> {
        let rows = if visible_only {
            let frame = self.frame.as_ref()?;
            frame
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| TerminalTextRow {
                    absolute_row: frame.scrollbar.offset + index as u64,
                    wraps: row.wraps,
                    wrap_continuation: row.wrap_continuation,
                    cells: row
                        .cells
                        .iter()
                        .enumerate()
                        .filter(|(_, cell)| {
                            !matches!(cell.width, VtCellWide::SpacerTail | VtCellWide::SpacerHead)
                        })
                        .map(|(column, cell)| {
                            let mut text = cell.base.to_string();
                            if let Some(combining) = &cell.combining {
                                text.push_str(combining);
                            }
                            let cell_width = if cell.width == VtCellWide::Wide { 2 } else { 1 };
                            crate::terminal_model::TerminalTextCell {
                                column: column as u16,
                                width: cell_width,
                                text,
                            }
                        })
                        .collect(),
                })
                .collect()
        } else {
            self.model.read_scrollback_rows().ok()?
        };
        let mut text = String::new();
        for (index, row) in rows.iter().enumerate() {
            text.push_str(row.text().trim_end());
            if index + 1 < rows.len() && !row.wraps {
                text.push('\n');
            }
        }
        Some(text)
    }

    pub fn exit_status(&self) -> Option<TerminalExit> {
        self.exit
    }

    /// Whether closing this terminal should ask for confirmation, per the
    /// app's confirm-close policy and the live process/prompt state.
    pub fn needs_confirm_close(&mut self, behavior: TerminalConfirmCloseBehavior) -> bool {
        self.model.needs_confirm_close(behavior)
    }

    fn handle_event(&mut self, event: TerminalEvent, cx: &mut Context<Self>) {
        if self.viewer_retired {
            if let TerminalEvent::Exited(exit) = event {
                self.exit = Some(exit);
            }
            if matches!(
                event,
                TerminalEvent::Wakeup | TerminalEvent::InputDrained | TerminalEvent::Exited(_)
            ) {
                cx.notify();
            }
            return;
        }
        match event {
            // Writing input does not change the screen; only output needs a snapshot.
            TerminalEvent::InputDrained => {}
            TerminalEvent::Wakeup => {
                // Titles still sync while a refresh waits, so the sidebar stays current.
                self.sync_title_and_pwd(cx);
                if let Some(hold) = self.zmx_reflow_hold.as_mut() {
                    // The daemon's dump and the TUI's redraw are still landing: the
                    // hold's settle timer reads this and waits out the quiet window.
                    hold.last_activity = web_time::Instant::now();
                    self.snapshot_stale = true;
                    return;
                }
                if self.synchronized_output_defers_refresh(cx) {
                    self.snapshot_stale = true;
                    return;
                }
                let drawn_recently = self
                    .last_prepaint
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1));
                if self.displayed || drawn_recently {
                    self.refresh_snapshot();
                    cx.notify();
                } else {
                    self.snapshot_stale = true;
                }
            }
            TerminalEvent::Exited(exit) => {
                // Contents stay readable after exit; the final Wakeup may
                // land before or after this by design.
                self.exit = Some(exit);
                cx.emit(TerminalViewEvent::Exited(exit));
                cx.notify();
            }
            TerminalEvent::Bell => cx.emit(TerminalViewEvent::Bell),
            // The changed title (and any pwd that came with it) is read back
            // from the terminal; the event itself carries no string.
            TerminalEvent::TitleChanged => self.sync_title_and_pwd(cx),
            // OSC 52 / OSC 1337 Copy: the mounted view is the authorized
            // owner (mirroring the embedded-Ghostty drain policy), and only
            // runtime-provided text is written — never logged or persisted.
            TerminalEvent::ClipboardWriteRequested => {
                for text in self.model.take_clipboard_write_requests() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.notify_copied(cx);
                }
            }
        }
    }

    /// Whether a refresh now would paint a synchronized-output update that has
    /// not finished (`synchronized_output_since`). The first sighting of the
    /// mode arms a repaint at the bound, so the final screen shows even when
    /// no further output arrives to wake the view.
    fn synchronized_output_defers_refresh(&mut self, cx: &mut Context<Self>) -> bool {
        if !self
            .model
            .mode_active(ffi::GHOSTTY_MODE_SYNCHRONIZED_OUTPUT)
        {
            self.synchronized_output_since = None;
            return false;
        }
        if let Some(since) = self.synchronized_output_since {
            return since.elapsed() < SYNCHRONIZED_OUTPUT_TIMEOUT;
        }
        self.synchronized_output_since = Some(web_time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SYNCHRONIZED_OUTPUT_TIMEOUT)
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.snapshot_stale && view.displayed {
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }

    /// Arm a reflow hold for the claim this prepaint just wrote, or extend the
    /// one already armed: a hold that is still waiting keeps its stand-in
    /// decision and its settle timer, so consecutive layouts (the workarea's
    /// double pass, a divider drag) swap once, after the last of them.
    fn arm_zmx_reflow_hold(&mut self, blank: bool, cx: &mut Context<Self>) {
        let now = web_time::Instant::now();
        if let Some(hold) = self.zmx_reflow_hold.as_mut() {
            hold.deadline = now + ZMX_REFLOW_CAP;
            hold.last_activity = now;
            return;
        }
        self.zmx_reflow_hold_seq += 1;
        let token = self.zmx_reflow_hold_seq;
        self.zmx_reflow_hold = Some(ZmxReflowHold {
            token,
            deadline: now + ZMX_REFLOW_CAP,
            last_activity: now,
            blank,
        });
        if support_logs::scenario_enabled(GpuiDiagnosticScenario::TerminalFocus) {
            let (cols, rows) = self.model.size();
            support_logs::append(
                GpuiSupportLog::TerminalFocus,
                "reflowHoldArmed",
                serde_json::json!({"token": token, "cols": cols, "rows": rows, "blank": blank}),
            );
        }
        self.schedule_zmx_reflow_settle(token, ZMX_REFLOW_QUIET, cx);
    }

    fn schedule_zmx_reflow_settle(&self, token: u64, after: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |view, cx| view.settle_zmx_reflow_hold(token, cx));
        })
        .detach();
    }

    /// End the reflow hold `token` once output has been quiet for
    /// `ZMX_REFLOW_QUIET` (the dump and the TUI redraw are both in) or its
    /// deadline has passed, with one refresh from the held frame to the final
    /// grid. Otherwise wait until the earlier of the two and check again.
    fn settle_zmx_reflow_hold(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some((deadline, last_activity)) = self
            .zmx_reflow_hold
            .as_ref()
            .filter(|hold| hold.token == token)
            .map(|hold| (hold.deadline, hold.last_activity))
        else {
            return;
        };
        let now = web_time::Instant::now();
        let quiet_at = last_activity + ZMX_REFLOW_QUIET;
        if now < deadline && now < quiet_at {
            let wait = quiet_at.min(deadline) - now;
            self.schedule_zmx_reflow_settle(token, wait, cx);
            return;
        }
        if now < deadline && self.synchronized_output_defers_refresh(cx) {
            // Quiet in the middle of a synchronized update: its end, or the
            // deadline, settles the hold.
            let wait = SYNCHRONIZED_OUTPUT_TIMEOUT.min(deadline - now);
            self.schedule_zmx_reflow_settle(token, wait, cx);
            return;
        }
        self.zmx_reflow_hold = None;
        // The viewport restore lands before the refresh: the settled frame is
        // the first one shown after the hold and must be at the right scroll.
        self.restore_parked_viewport();
        self.row_cache.clear();
        self.snapshot_stale = false;
        self.refresh_snapshot();
        if support_logs::scenario_enabled(GpuiDiagnosticScenario::TerminalFocus) {
            support_logs::append(
                GpuiSupportLog::TerminalFocus,
                "reflowHoldSettled",
                serde_json::json!({"token": token}),
            );
        }
        cx.notify();
    }

    /// Re-read title/pwd from the terminal and emit only actual changes.
    /// OSC 7 has no dedicated vt callback, so this also runs per wakeup.
    fn sync_title_and_pwd(&mut self, cx: &mut Context<Self>) {
        let title = self.model.title();
        if title != self.title {
            self.title = title.clone();
            cx.emit(TerminalViewEvent::TitleChanged(title.unwrap_or_default()));
        }
        let pwd = self.model.pwd();
        if pwd != self.pwd {
            self.pwd = pwd.clone();
            cx.emit(TerminalViewEvent::PwdChanged(pwd.unwrap_or_default()));
        }
    }

    /// Latest OSC title read back from the terminal, if any.
    #[allow(dead_code)] // public TerminalView API kept complete: the app drives this element through terminal_gpui_engine
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Latest OSC 7 pwd read back from the terminal, if any.
    #[allow(dead_code)] // public TerminalView API kept complete: the app drives this element through terminal_gpui_engine
    pub fn pwd(&self) -> Option<&str> {
        self.pwd.as_deref()
    }

    /// Take one snapshot and fold its dirty info into the row cache. Keeps
    /// the previous frame on snapshot errors so the next wakeup retries.
    fn refresh_snapshot(&mut self) {
        let Ok(frame) = self.model.snapshot() else {
            return;
        };
        if self.row_cache.len() != frame.rows.len() {
            self.row_cache = vec![None; frame.rows.len()];
        } else {
            match frame.dirty {
                VtDirty::Clean => {}
                VtDirty::Full => self.row_cache.fill(None),
                VtDirty::Partial => {
                    for (slot, row) in self.row_cache.iter_mut().zip(&frame.rows) {
                        if row.dirty {
                            *slot = None;
                        }
                    }
                }
            }
        }
        if support_logs::scenario_enabled(GpuiDiagnosticScenario::TerminalFocus) {
            self.log_diagnostic_frame(&frame);
        }
        /*
        CDXC:Terminal 2026-09-28 WHY:
        A selection is stored in absolute rows of the screen it was made on, and ghostty keeps one per screen. Switching between the primary and alternate screens (Codex's fullscreen view entering or quitting, Claude Code the same) left it highlighting and copying rows of the other screen, so it is dropped when the active screen changes.
        */
        if self
            .frame
            .as_ref()
            .is_some_and(|previous| previous.alternate_screen != frame.alternate_screen)
        {
            self.selection = None;
            self.drag = None;
        }
        self.frame = Some(frame);
        self.recompute_search_matches();
        self.update_scroll_button_visibility();
    }

    /// Terminal-focus diagnostic scenario: log a fingerprint of this frame
    /// (sizes, scroll offset, cursor row and a content hash, never the
    /// content) so a trace ties each painted screen to the output behind it.
    fn log_diagnostic_frame(&mut self, frame: &TerminalSnapshot) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        for row in &frame.rows {
            for cell in &row.cells {
                cell.base.hash(&mut hasher);
            }
        }
        self.diagnostic_frame_seq += 1;
        let pane_px = self
            .terminal_bounds
            .map(|bounds| (bounds.size.width.as_f32(), bounds.size.height.as_f32()));
        let cell_px = self
            .cached_metrics
            .map(|metrics| (metrics.cell_width.as_f32(), metrics.line_height.as_f32()));
        support_logs::append(
            GpuiSupportLog::TerminalFocus,
            "terminalFrame",
            serde_json::json!({
                "seq": self.diagnostic_frame_seq,
                "cols": frame.cols,
                "rowCount": frame.rows.len(),
                "offset": frame.scrollbar.offset,
                "cursorRow": frame.cursor.map(|(_, row)| row),
                "contentHash": hasher.finish(),
                "panePx": pane_px,
                "cellPx": cell_px,
            }),
        );
    }

    fn update_scroll_button_visibility(&mut self) -> bool {
        let visibility = self.compute_scroll_button_visibility();
        if visibility == self.scroll_button_visibility {
            return false;
        }
        self.scroll_button_visibility = visibility;
        true
    }

    fn compute_scroll_button_visibility(&self) -> TerminalScrollButtonVisibility {
        let Some(bounds) = self.terminal_bounds else {
            return TerminalScrollButtonVisibility::default();
        };
        if bounds.size.width < px(TERMINAL_SCROLL_BUTTON_MIN_WIDTH)
            || bounds.size.height < px(TERMINAL_SCROLL_BUTTON_MIN_HEIGHT)
        {
            return TerminalScrollButtonVisibility::default();
        }

        let Some(metrics) = self.cached_metrics else {
            return TerminalScrollButtonVisibility::default();
        };
        let Some(frame) = self.frame.as_ref() else {
            return TerminalScrollButtonVisibility::default();
        };
        let scrollbar = frame.scrollbar;
        if scrollbar.total <= scrollbar.len {
            return TerminalScrollButtonVisibility::default();
        }

        let line_height = f64::from(metrics.line_height.as_f32());
        let distance_from_top = scrollbar.offset.min(scrollbar.total) as f64 * line_height;
        let distance_from_bottom = scrollbar
            .total
            .saturating_sub(scrollbar.offset.saturating_add(scrollbar.len))
            as f64
            * line_height;
        let threshold = f64::from(TERMINAL_SCROLL_BUTTON_VISIBILITY_THRESHOLD);
        let bottom = distance_from_bottom > threshold;
        let top = distance_from_top > threshold && bottom;

        TerminalScrollButtonVisibility { top, bottom }
    }

    fn scroll_to_edge(
        &mut self,
        edge: TerminalScrollEdge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.model.scroll_viewport(match edge {
            TerminalScrollEdge::Top => VtScrollViewport::Top,
            TerminalScrollEdge::Bottom => VtScrollViewport::Bottom,
        });
        self.note_scrollbar_activity(cx);
        self.refresh_snapshot();
        cx.notify();
    }

    /// Recompute full-scrollback search matches,
    /// preserving the selected index when possible.
    fn recompute_search_matches(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        search.matches.clear();
        if search.needle.is_empty() {
            search.selected = 0;
            return;
        }
        if let Ok(rows) = self.model.read_scrollback_rows() {
            let needle = search.needle.to_lowercase();
            for row in rows {
                let (text, columns) = terminal_text_row_with_columns(&row);
                let haystack = text.to_lowercase();
                let mut from = 0;
                while let Some(found) = haystack[from..].find(&needle) {
                    let start = from + found;
                    let end = start + needle.len();
                    let start_col = columns.get(start).copied().unwrap_or(0);
                    let end_col = columns
                        .get(end.saturating_sub(1))
                        .map(|col| col + 1)
                        .unwrap_or_else(|| self.frame.as_ref().map_or(0, |frame| frame.cols));
                    search.matches.push((row.absolute_row, start_col..end_col));
                    from = end.max(from + 1);
                }
            }
        }
        if search.matches.is_empty() {
            search.selected = 0;
        } else {
            search.selected = search.selected.min(search.matches.len() - 1);
        }
    }

    /// Open (or retarget) the in-terminal find with the given needle.
    /// Passing the same needle keeps the current selected match.
    pub fn set_search_needle(&mut self, needle: &str, cx: &mut Context<Self>) {
        match self.search.as_mut() {
            Some(search) if search.needle == needle => return,
            Some(search) => {
                search.needle = needle.to_string();
                search.selected = 0;
            }
            None => {
                self.search = Some(TerminalSearch {
                    needle: needle.to_string(),
                    ..TerminalSearch::default()
                });
            }
        }
        self.recompute_search_matches();
        cx.notify();
    }

    /// Close the in-terminal find and drop its highlights.
    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            cx.notify();
        }
    }

    /// Step the selected match forward/backward, wrapping at the ends.
    pub fn navigate_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let count = search.matches.len();
        if count == 0 {
            return;
        }
        search.selected = if forward {
            (search.selected + 1) % count
        } else {
            (search.selected + count - 1) % count
        };
        let row = search.matches[search.selected].0;
        let viewport_len = self
            .frame
            .as_ref()
            .map(|frame| frame.scrollbar.len)
            .unwrap_or(1);
        self.model
            .scroll_viewport_to_row(row.saturating_sub(viewport_len / 2));
        self.note_scrollbar_activity(cx);
        self.refresh_snapshot();
        cx.notify();
    }

    /// `(total matches, selected 1-based index)` of the open find, if any.
    pub fn search_totals(&self) -> Option<(usize, usize)> {
        let search = self.search.as_ref()?;
        let total = search.matches.len();
        let selected = if total == 0 { 0 } else { search.selected + 1 };
        Some((total, selected))
    }

    /// Whether the in-terminal find is open.
    #[allow(dead_code)] // public TerminalView API kept complete: the app drives this element through terminal_gpui_engine
    pub fn search_active(&self) -> bool {
        self.search.is_some()
    }

    /// After writing user input to the PTY: drop the local selection, snap
    /// the viewport back to the live tail (ghostty behavior), and redraw.
    fn after_send_input(&mut self, cx: &mut Context<Self>) {
        if self.settings.mouse_hide_while_typing {
            hide_mouse_cursor_until_mouse_moves();
        }
        self.cursor_blink_visible = true;
        self.cursor_blink_active_at = web_time::Instant::now();
        if self.settings.selection_clear_on_typing {
            self.selection = None;
        }
        self.drag = None;
        if self.settings.scroll_to_bottom_when_typing {
            self.model.scroll_viewport(VtScrollViewport::Bottom);
        }
        self.refresh_snapshot();
        cx.notify();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, caps_lock: bool, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        self.last_modifiers = *modifiers;
        // Windows closes the window with this key, once nobody here took it.
        if closes_window_on_windows(keystroke) {
            return;
        }
        // A Cmd-A release lost to a focus change must not swallow a later one.
        self.select_all_release_pending = false;
        // A text key AppKit never committed must not pair with later text.
        self.awaiting_text_key = None;
        /*
        CDXC:SessionTitles 2026-07-26:
        While a first-prompt title is generating the pane is input-suppressed
        and shows the blocking "Generating title" overlay. Escape is the
        documented cancel affordance there, so it reports the cancel side band
        instead of the plain terminal-escape side band and never reaches the
        child process.
        */
        if self.input_suppressed {
            if keystroke.key == "escape" && !modifiers.modified() {
                cx.emit(TerminalViewEvent::FirstPromptTitleGenerationCancelRequested);
            }
            cx.stop_propagation();
            return;
        }

        // The web host receives clipboard data through the browser's trusted
        // paste event. Let Shift+Insert reach that event instead of the PTY.
        #[cfg(ghostex_web)]
        if keystroke.key == "insert"
            && modifiers.shift
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.alt
            && !modifiers.function
        {
            return;
        }

        if keystroke.key_char.is_some()
            && (event.prefer_character_input || self.pending_character_input)
        {
            self.pending_character_input = true;
            return;
        }

        if let Some(input) = terminal_line_editing_input(keystroke) {
            let _ = if input == b"\x15" {
                self.model.write_line_clear()
            } else {
                self.model.write_input(input)
            };
            self.after_send_input(cx);
            cx.stop_propagation();
            return;
        }

        /*
        CDXC:Terminal 2026-10-23 WHY:
        The composited libghostty-vt path owns terminal encoding but not the
        embedded surface's AppKit key-equivalent layer. Preserve the managed
        macOS pane contract here: natural line editing is
        `terminal_line_editing_input`, Cmd-G is the rich-editor Ctrl-G chord,
        and the remaining editing commands are sent as explicit Super CSI-u
        sequences before GPUI application bindings can claim them. Only a
        program that turned on the kitty keyboard protocol can read those
        sequences (Claude Code and Codex push flags 5 at start); a plain shell
        echoed "7;9u", and Claude Code typed a plain "a". Cmd-A is Ghostty's
        unconditional `super+a=select_all` binding, so it selects the
        scrollback in every program; without kitty flags the other keys send
        nothing, as in Ghostty.
        */
        if cfg!(all(target_os = "macos", not(ghostex_web)))
            && modifiers.platform
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.function
            && self.model.kitty_keyboard_flags().unwrap_or(0) != 0
        {
            let managed_editing_input: Option<Vec<u8>> =
                match (modifiers.shift, keystroke.key.as_str()) {
                    (false, key @ ("c" | "s" | "y" | "z")) => key
                        .chars()
                        .next()
                        .map(|key| format!("\x1b[{};9u", key as u32).into_bytes()),
                    (true, "z") => Some(b"\x1b[122;10u".to_vec()),
                    _ => None,
                };
            if let Some(input) = managed_editing_input {
                // Preserve native Copy semantics when the terminal owns a
                // local selection; otherwise Cmd-C remains Super-C for TUIs.
                if !modifiers.shift && keystroke.key == "c" && self.selection.is_some() {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                let _ = self.model.write_input(&input);
                self.after_send_input(cx);
                cx.stop_propagation();
                return;
            }
        }

        // Ghostty's `ctrl+insert=copy_to_clipboard` on Windows and Linux, a fixed second key beside
        // the Copy hotkey (`TerminalCopyHotkey`) as Shift+Insert is beside Paste.
        if !cfg!(all(target_os = "macos", not(ghostex_web)))
            && self.selection.is_some()
            && modifiers.control
            && !modifiers.shift
            && !modifiers.platform
            && !modifiers.alt
            && !modifiers.function
            && keystroke.key == "insert"
        {
            self.copy_selection(cx);
            cx.stop_propagation();
            return;
        }

        // Clipboard shortcuts are app-owned; they never reach the PTY. On macOS Cmd+C and Cmd+V
        // are the Copy and Paste hotkeys (Settings > Hotkeys > Terminal focused), so a key moved
        // or cleared there must not keep copying and pasting here; Windows and Linux keep Super+C
        // and Super+V.
        if !cfg!(all(target_os = "macos", not(ghostex_web)))
            && modifiers.platform
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.function
        {
            match keystroke.key.as_str() {
                "c" if self.selection.is_some() => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    cx.emit(TerminalViewEvent::PasteRequested);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        /*
        CDXC:Terminal 2026-08-22:
        Cmd-K is ghostty's default `clear_screen` binding on macOS. Ghostty
        marks it `performable`, so it is only consumed when it actually
        clears: on the alternate screen the clear is a no-op and the key
        reaches the running program instead.
        */
        if cfg!(all(target_os = "macos", not(ghostex_web)))
            && modifiers.platform
            && !modifiers.shift
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.function
            && keystroke.key == "k"
            && self.model.clear_screen()
        {
            // Ghostty drops the selection as part of the clear, and with the
            // scrollback gone there is no history left to stay scrolled into.
            self.selection = None;
            self.drag = None;
            self.model.scroll_viewport(VtScrollViewport::Bottom);
            self.refresh_snapshot();
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // Ctrl-V remains literal terminal input for text clipboards, but the
        // app must first get a chance to convert an image-only clipboard into
        // the same Markdown reference used by Cmd-V and contextual Paste.
        if modifiers.control
            && !modifiers.platform
            && !modifiers.alt
            && !modifiers.function
            && keystroke.key == "v"
        {
            cx.emit(TerminalViewEvent::ControlVRequested);
            cx.stop_propagation();
            return;
        }

        if self.marked_text.is_none()
            && let Some(input) = terminal_word_navigation_input(keystroke)
        {
            let _ = self.model.write_input(input);
            self.after_send_input(cx);
            cx.stop_propagation();
            return;
        }

        // macOS: a text key's first press goes to AppKit, so dead keys can
        // compose (see `awaiting_text_key`).
        if cfg!(all(target_os = "macos", not(ghostex_web)))
            && !event.is_held
            && self.marked_text.is_none()
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.function
            && !modifiers.alt
            && keystroke_text(keystroke).is_some()
        {
            self.awaiting_text_key = Some((keystroke.clone(), caps_lock));
            return;
        }

        // Plain option-modified text keys belong to the IME/insertText path
        // while option is not acting as alt: dead keys compose there
        // (option-e + e -> é) and option-symbols (ß, ∫) arrive as committed
        // text. Consuming them here would break composition, so let them
        // propagate to the platform text input path.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.function
            && keystroke.key_char.is_some()
            && !self.model.option_sends_alt()
        {
            return;
        }

        let option_as_alt_translation = modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.function
            && self.model.option_sends_alt();
        // While IME composition is active every key belongs to the marked
        // text (the platform routes it to the IME first; a key can only get
        // here when the IME declined it). The encoder drops everything but
        // plain modifiers for composing events, so e.g. Backspace can never
        // delete committed text behind an active pinyin preedit.
        let composing = self.marked_text.is_some();
        let input = terminal_key_press_input(
            keystroke,
            caps_lock,
            option_as_alt_translation,
            if event.is_held {
                VtKeyAction::Repeat
            } else {
                VtKeyAction::Press
            },
            composing,
        );
        let kitty_keyboard_flags = self.model.kitty_keyboard_flags();
        let accepted = self.model.send_key(&input);
        /*
        CDXC:SessionTitles 2026-07-26:
        The agent-cancel side band reports Escape only when Escape is actually
        forwarded to the terminal process, mirroring the managed pane. During
        IME composition Escape belongs to marked text and must not race agent
        status, and while input is suppressed it is the title-generation cancel
        instead (handled above).
        */
        if keystroke.key == "escape" && !modifiers.modified() && self.marked_text.is_none() {
            cx.emit(TerminalViewEvent::EscapePressed);
        }
        if keystroke.key == "tab"
            || (keystroke.key == "enter" && modifiers.shift)
            || (modifiers.alt && matches!(keystroke.key.as_str(), "," | "."))
        {
            cx.emit(TerminalViewEvent::KeyRouteDiagnostic(
                TerminalKeyRouteDiagnostic {
                    action: match input.action {
                        VtKeyAction::Press => "press",
                        VtKeyAction::Repeat => "repeat",
                        VtKeyAction::Release => "release",
                    },
                    accepted,
                    consumed_mods: input.consumed_mods,
                    key_name: match keystroke.key.as_str() {
                        "enter" => "enter",
                        "tab" => "tab",
                        _ => "option-symbol",
                    },
                    key_codepoint: single_scalar_codepoint(Some(keystroke.key.as_str())),
                    key_char_codepoint: single_scalar_codepoint(keystroke.key_char.as_deref()),
                    kitty_keyboard_flags,
                    mods: input.mods,
                    option_as_alt_translation,
                    utf8_codepoint: single_scalar_codepoint(input.utf8),
                },
            ));
        }
        if accepted {
            self.after_send_input(cx);
        }
        // Composition-owned keys are consumed even when the encoder emitted
        // nothing, so they cannot fall through to app keybindings mid-preedit.
        if accepted || composing {
            cx.stop_propagation();
        }
    }

    /// Key releases only produce output under kitty report-events mode;
    /// they never consume the event.
    fn handle_key_up(&mut self, event: &KeyUpEvent, caps_lock: bool) {
        let keystroke = &event.keystroke;
        self.last_modifiers = keystroke.modifiers;
        if closes_window_on_windows(keystroke) {
            return;
        }
        self.awaiting_text_key = None;
        // Shift+Insert's press went to the browser paste event, so its release
        // must not reach the PTY either.
        #[cfg(ghostex_web)]
        if keystroke.key == "insert"
            && keystroke.modifiers.shift
            && !keystroke.modifiers.control
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.function
        {
            return;
        }
        if terminal_word_navigation_input(keystroke).is_some()
            || terminal_line_editing_input(keystroke).is_some()
        {
            return;
        }
        if self.select_all_release_pending && keystroke.key == "a" {
            self.select_all_release_pending = false;
            return;
        }
        let (key, unshifted_codepoint) = keystroke_vt_key(keystroke);
        let _ = self.model.send_key(&VtKeyInput {
            action: VtKeyAction::Release,
            key,
            mods: vt_key_mods(&keystroke.modifiers, caps_lock),
            consumed_mods: 0,
            utf8: None,
            unshifted_codepoint,
            composing: self.marked_text.is_some(),
        });
    }

    /// Forward modifier-only transitions for kitty report-event mode. GPUI
    /// exposes semantic modifiers rather than left/right hardware keycodes, so
    /// use the canonical left-side identity while preserving the exact state
    /// after each transition, matching the managed surface's flagsChanged path.
    fn handle_modifiers_changed(&mut self, event: &ModifiersChangedEvent) {
        let previous = self.last_modifiers;
        let current = event.modifiers;
        self.last_modifiers = current;
        for (was_down, is_down, key) in [
            (previous.shift, current.shift, VtKey::ShiftLeft),
            (previous.control, current.control, VtKey::ControlLeft),
            (previous.alt, current.alt, VtKey::AltLeft),
            (previous.platform, current.platform, VtKey::MetaLeft),
        ] {
            if was_down == is_down {
                continue;
            }
            let _ = self.model.send_key(&VtKeyInput {
                action: if is_down {
                    VtKeyAction::Press
                } else {
                    VtKeyAction::Release
                },
                key,
                mods: vt_mods(&current),
                consumed_mods: 0,
                utf8: None,
                unshifted_codepoint: 0,
                composing: self.marked_text.is_some(),
            });
        }
    }

    /// Commit IME text (or press-and-hold repeats) to the PTY as UTF-8. The
    /// borrowed platform string is written immediately and never retained
    /// (AppKit reuses IME insert buffers; gpui also copies before this).
    fn commit_ime_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.pending_character_input = false;
        let awaiting_text_key = self.awaiting_text_key.take();
        if self.input_suppressed {
            self.marked_text = None;
            self.marked_selection_utf16 = None;
            cx.notify();
            return;
        }
        self.marked_text = None;
        self.marked_selection_utf16 = None;
        if text.is_empty() {
            cx.notify();
            return;
        }
        if let Some((keystroke, caps_lock)) = awaiting_text_key {
            let input = terminal_key_text_input(&keystroke, caps_lock, text);
            if self.model.send_key(&input) {
                self.after_send_input(cx);
            }
            return;
        }
        let _ = self.model.write_input(text.as_bytes());
        self.after_send_input(cx);
    }

    /// Host-initiated literal text input (prompt sends, rename flows):
    /// bytes go straight to the PTY like typed text.
    pub fn send_text_input(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let _ = self.model.write_input(text.as_bytes());
        self.after_send_input(cx);
    }

    /// Replays a keystroke that arrived while this terminal was still waking or before its view
    /// was painted focused. Unlike `handle_key_down`, never defers to AppKit's `insertText:`
    /// (`awaiting_text_key`) because no platform text-input callback will follow a replayed event.
    pub fn replay_buffered_key_down(
        &mut self,
        event: &KeyDownEvent,
        caps_lock: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        if closes_window_on_windows(keystroke) || self.input_suppressed {
            return false;
        }
        if let Some(input) = terminal_line_editing_input(keystroke) {
            let _ = if input == b"\x15" {
                self.model.write_line_clear()
            } else {
                self.model.write_input(input)
            };
            self.after_send_input(cx);
            return true;
        }
        if let Some(input) = terminal_word_navigation_input(keystroke) {
            let _ = self.model.write_input(input);
            self.after_send_input(cx);
            return true;
        }
        // Windows AltGr arrives as Ctrl+Alt with `prefer_character_input = true`; write the
        // resolved character directly instead of encoding a Ctrl+Alt chord.
        if event.prefer_character_input
            && modifiers.control
            && modifiers.alt
            && !modifiers.platform
            && !modifiers.function
            && let Some(text) = keystroke_text(keystroke)
        {
            let _ = self.model.write_input(text.as_bytes());
            self.after_send_input(cx);
            return true;
        }
        // Option-generated symbols on macOS when Option is not acting as Alt.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.function
            && !self.model.option_sends_alt()
            && let Some(text) = keystroke_text(keystroke)
        {
            let _ = self.model.write_input(text.as_bytes());
            self.after_send_input(cx);
            return true;
        }
        let option_as_alt_translation = modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.function
            && self.model.option_sends_alt();
        let input = terminal_key_press_input(
            keystroke,
            caps_lock,
            option_as_alt_translation,
            if event.is_held {
                VtKeyAction::Repeat
            } else {
                VtKeyAction::Press
            },
            false,
        );
        let accepted = self.model.send_key(&input);
        if accepted {
            self.after_send_input(cx);
        }
        accepted
    }

    /// Host-initiated paste (app-level Cmd+V routing): honors bracketed
    /// paste mode like the element's own clipboard shortcut. Returns whether
    /// the bytes actually reached the pty, so a caller that is holding the
    /// only in-memory copy of the text (the chat → terminal draft handoff)
    /// can keep it until the write is confirmed instead of before it.
    pub fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if text.is_empty() {
            return false;
        }
        let written = self.model.send_paste(text).is_ok();
        self.after_send_input(cx);
        written
    }

    /// [`Self::paste_text`] for words the user did not paste themselves, such as notes. False, and
    /// nothing sent, while every line break in them would be an Enter: the agent has not drawn since
    /// this terminal was attached.
    pub fn paste_as_a_whole(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        !self.paste_requires_confirmation(text) && self.paste_text(text, cx)
    }

    /// Host-initiated Return (delayed send, rename submission), encoded
    /// against the live keyboard modes like a pressed Enter key.
    pub fn send_return_key(&mut self, cx: &mut Context<Self>) {
        let input = VtKeyInput {
            action: VtKeyAction::Press,
            key: VtKey::Enter,
            mods: 0,
            consumed_mods: 0,
            utf8: None,
            unshifted_codepoint: 0,
            composing: false,
        };
        if self.model.send_key(&input) {
            self.after_send_input(cx);
        }
    }

    /// Host-initiated Ctrl+<letter> (rename flows kill/yank the composer line
    /// around a staged command), encoded against the live keyboard modes like
    /// a pressed key so kitty-protocol CLIs receive a real key event.
    pub fn send_ctrl_letter_key(&mut self, key: VtKey, letter: char, cx: &mut Context<Self>) {
        let input = VtKeyInput {
            action: VtKeyAction::Press,
            key,
            mods: ffi::GHOSTTY_MODS_CTRL,
            consumed_mods: 0,
            utf8: None,
            unshifted_codepoint: letter as u32,
            composing: false,
        };
        if self.model.send_key(&input) {
            self.after_send_input(cx);
        }
    }

    /// Host-initiated Tab for macOS, whose text-input system consumes the
    /// native event before GPUI's key callback. Encode it against the same
    /// live terminal modes as the normal element key path.
    pub fn send_tab_key_action(
        &mut self,
        action: VtKeyAction,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = if shift { ffi::GHOSTTY_MODS_SHIFT } else { 0 };
        let input = VtKeyInput {
            action,
            key: VtKey::Tab,
            mods,
            consumed_mods: 0,
            utf8: None,
            unshifted_codepoint: 0,
            composing: false,
        };
        let kitty_keyboard_flags = self.model.kitty_keyboard_flags();
        let accepted = self.model.send_key(&input);
        cx.emit(TerminalViewEvent::KeyRouteDiagnostic(
            TerminalKeyRouteDiagnostic {
                action: match input.action {
                    VtKeyAction::Press => "press",
                    VtKeyAction::Repeat => "repeat",
                    VtKeyAction::Release => "release",
                },
                accepted,
                consumed_mods: input.consumed_mods,
                key_name: "tab",
                key_codepoint: None,
                key_char_codepoint: None,
                kitty_keyboard_flags,
                mods: input.mods,
                option_as_alt_translation: false,
                utf8_codepoint: None,
            },
        ));
        if accepted && action != VtKeyAction::Release {
            self.after_send_input(cx);
        }
        accepted
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(mut text) = self.selection_text()
            && !text.is_empty()
        {
            if self.settings.clipboard_trim_trailing_spaces {
                text.truncate(text.trim_end().len());
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.notify_copied(cx);
            if self.settings.selection_clear_on_copy {
                self.selection = None;
                cx.notify();
            }
        }
    }

    /// Edit › Select All: the scrollback up to its last non-blank cell, as
    /// Ghostty's `select_all` does, so the empty rows under the prompt are not
    /// painted with the selection color. Those rows are in the active screen,
    /// so the visible frame is enough when the view is at the bottom; reading
    /// the whole scrollback here would stall the key press on a long history.
    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        let Some(last_row) = frame.scrollbar.total.checked_sub(1) else {
            return;
        };
        let at_bottom = frame.scrollbar.offset + frame.scrollbar.len >= frame.scrollbar.total;
        let last_text = at_bottom
            .then(|| {
                frame
                    .rows
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(index, row)| {
                        let col = row
                            .cells
                            .iter()
                            .rposition(|cell| cell.base != '\0' && !cell.base.is_whitespace())?;
                        let width = if row.cells[col].width == VtCellWide::Wide {
                            2
                        } else {
                            1
                        };
                        Some((frame.scrollbar.offset + index as u64, col as u16 + width))
                    })
            })
            .flatten();
        // A blank visible screen at the bottom selects nothing, as in Ghostty,
        // or ends at the scrollback row just above it when there is history.
        let (end_row, end_col) = match last_text {
            Some(end) => end,
            None if at_bottom => match frame.scrollbar.offset.checked_sub(1) {
                Some(row_above) => (row_above, frame.cols),
                None => {
                    self.drag = None;
                    self.selection = None;
                    cx.notify();
                    return;
                }
            },
            None => (last_row, frame.cols),
        };
        self.drag = None;
        self.selection = Some(TerminalSelection {
            start_row: 0,
            start_col: 0,
            end_row,
            end_col,
            rectangular: false,
        });
        cx.notify();
    }

    #[allow(dead_code)] // reached only from the demo binary input path; kept with the rest of the TerminalView input handling
    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        // Off the UI thread on Windows (CDXC:Clipboard in app/helpers/clipboard_read.rs); this
        // file is also built into binaries without the app's helpers.
        let read = cx.read_from_clipboard_async();
        cx.spawn(async move |this, cx| {
            let Some(text) = read.await.ok().flatten().and_then(|item| item.text()) else {
                return;
            };
            if text.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                let _ = this.model.send_paste(&text);
                this.after_send_input(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Copy from absolute scrollback rows so selections remain stable while
    /// output or autoscroll moves the viewport. Soft-wrapped rows join without
    /// injecting a newline; rectangular selections retain row boundaries.
    fn selection_text(&mut self) -> Option<String> {
        let selection = self.selection?;
        let cols = self.frame.as_ref()?.cols;
        let (start, end) = {
            let start = (selection.start_row, selection.start_col);
            let end = (selection.end_row, selection.end_col);
            if start <= end {
                (start, end)
            } else {
                (end, start)
            }
        };
        let rows = self.model.read_scrollback_rows().ok()?;
        let selected_rows = rows
            .iter()
            .filter(|row| row.absolute_row >= start.0 && row.absolute_row <= end.0)
            .collect::<Vec<_>>();
        let mut text = String::new();
        for (index, row) in selected_rows.iter().enumerate() {
            let range = selection_row_cols(selection, start, end, row.absolute_row, cols);
            let mut line = row.text_in_columns(range.start, range.end);
            if self.settings.clipboard_trim_trailing_spaces {
                line.truncate(line.trim_end().len());
            }
            text.push_str(&line);
            if index + 1 < selected_rows.len() && (selection.rectangular || !row.wraps) {
                text.push('\n');
            }
        }
        Some(text)
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        origin: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        if event.button == MouseButton::Left {
            self.left_button_down = true;
            if let Some(scrollbar) = self.current_scrollbar_layout()
                && scrollbar.slot.contains(&event.position)
            {
                let grab_offset = if scrollbar.knob.contains(&event.position) {
                    (event.position.y - scrollbar.knob.origin.y).as_f32()
                } else {
                    scrollbar.knob.size.height.as_f32() / 2.0
                };
                self.scrollbar_drag_offset = Some(grab_offset);
                self.scrollbar_reveal.set_dragging(true, Instant::now());
                self.drive_scrollbar_reveal(cx);
                self.scrollbar_to_pointer(event.position.y, grab_offset);
                self.refresh_snapshot();
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        /*
        CDXC:Terminal 2026-09-28 WHY:
        Cmd+click opens the link under the pointer (ghostty behavior) instead of starting a selection, and it is checked before mouse reporting the way ghostty's `mouseButtonCallback` handles a link before reporting, because a link click swallows the event. Codex's fullscreen view (its default since 0.157) captures the mouse for its whole session, so with the check after reporting every Cmd+click went to Codex, which opened the URL with the host's own opener and skipped Ghostex's link routing (browser pane, editor, remote sessions). A plain click still goes to the app. On Windows and Linux the modifier is Ctrl (`secondary()`), because `platform` there is the Windows/Super key; Cmd stays accepted so the web build still opens links from a Mac browser, where wasm reports Ctrl as secondary.
        */
        if event.button == MouseButton::Left
            && (event.modifiers.secondary(cx) || event.modifiers.platform)
        {
            let viewport_cell = self.grid_cell(event.position, origin);
            if let Some(link) = self
                .hovered_link
                .as_ref()
                .filter(|link| link.row == viewport_cell.0 && link.cols.contains(&viewport_cell.1))
            {
                let target = resolve_relative_link_target(&link.url, self.pwd.as_deref());
                cx.emit(TerminalViewEvent::OpenUrlRequested(target));
                return;
            }
        }

        let shift_captured = event.modifiers.shift
            && matches!(
                self.settings.mouse_shift_capture,
                TerminalMouseShiftCapture::True | TerminalMouseShiftCapture::Always
            );
        if (!event.modifiers.shift || shift_captured)
            && self.model.mouse_tracking()
            && let Some(button) = vt_mouse_button(event.button)
        {
            let (x, y) = self.device_position(event.position, origin, scale);
            let sent = self.model.send_mouse(
                &VtMouseInput {
                    action: VtMouseAction::Press,
                    button: Some(button),
                    mods: vt_mods(&event.modifiers),
                    x,
                    y,
                },
                true,
            );
            if sent {
                if event.button == MouseButton::Left {
                    self.reporting_drag = true;
                }
                if self.selection.take().is_some() {
                    cx.notify();
                }
                self.drag = None;
                cx.stop_propagation();
                return;
            }
        }

        /*
        CDXC:ContextMenus 2026-07-11:
        Match the managed macOS libghostty surface menu exactly: terminal body
        right-clicks ask the embedding host for its Copy/Paste menu, Copy reflects the live
        selection, and a terminal application that consumed mouse reporting
        above suppresses the menu. The menu is attached to this terminal's real
        hitbox and focus node; no overlay or hit-test rerouting is involved.
        */
        if event.button == MouseButton::Right {
            let link = self
                .resolve_link_at(self.grid_cell(event.position, origin))
                .map(|link| resolve_relative_link_target(&link.url, self.pwd.as_deref()));
            (self.context_menu_handler)(event.position, self.selection.is_some(), link, window, cx);
            cx.stop_propagation();
            return;
        }

        /*
        CDXC:Terminal 2026-10-28 WHY:
        On Linux a middle click pastes the primary selection, the text last selected in any app, as every Linux terminal does; Ghostex only pasted its own terminal's selection, and only with Copy on select turned on, so selecting a command in a browser and middle-clicking into a session did nothing. Linux reads the primary selection first and falls back to this terminal's own selection; other systems keep the setting-gated behavior.
        */
        #[cfg(all(target_os = "linux", not(ghostex_web)))]
        if event.button == MouseButton::Middle {
            let read = cx.read_from_primary_async();
            cx.spawn(async move |this, cx| {
                let primary = read
                    .await
                    .ok()
                    .flatten()
                    .and_then(|item| item.text())
                    .filter(|text| !text.is_empty());
                this.update(cx, |this, cx| {
                    let Some(text) = primary.or_else(|| this.selection_text()) else {
                        return;
                    };
                    let _ = this.model.send_paste(&text);
                    this.after_send_input(cx);
                })
                .ok();
            })
            .detach();
            cx.stop_propagation();
            return;
        }
        if event.button == MouseButton::Middle && self.settings.selection_clipboard_enabled {
            if let Some(text) = self.selection_text() {
                let _ = self.model.send_paste(&text);
                self.after_send_input(cx);
                cx.stop_propagation();
            }
            return;
        }

        if event.button != MouseButton::Left {
            return;
        }
        let viewport_cell = self.grid_cell(event.position, origin);
        // Rectangle (Alt+drag) corners keep the raw column: snapping one to a
        // wide character's head would shift the column range on every row.
        // Highlighting and copying already take the whole wide character.
        let viewport_cell = if event.click_count == 1 && event.modifiers.alt {
            viewport_cell
        } else {
            self.snap_cell_to_wide_head(viewport_cell)
        };
        let cell = self.absolute_cell(viewport_cell);

        match event.click_count {
            1 => {
                self.selection = None;
                self.drag = Some(SelectionDrag {
                    // Alt+drag selects a rectangular block (ghostty/xterm
                    // convention); plain drag selects linearly.
                    mode: if event.modifiers.alt {
                        SelectMode::Block
                    } else {
                        SelectMode::Cell
                    },
                    anchor: cell,
                });
            }
            2 => {
                self.drag = Some(SelectionDrag {
                    mode: SelectMode::Word,
                    anchor: cell,
                });
                self.selection = self.frame.as_ref().map(|frame| {
                    word_selection(
                        frame,
                        frame.scrollbar.offset,
                        cell,
                        cell,
                        &self.settings.selection_word_chars,
                    )
                });
            }
            _ => {
                self.drag = Some(SelectionDrag {
                    mode: SelectMode::Line,
                    anchor: cell,
                });
                self.selection = self
                    .frame
                    .as_ref()
                    .map(|frame| line_selection(frame.cols, cell.0, cell.0));
            }
        }
        cx.notify();
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        origin: Point<Pixels>,
        scale: f32,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let over_gutter = hovered
            && self
                .scrollbar_gutter_bounds()
                .is_some_and(|gutter| gutter.contains(&event.position));
        let was_held = self.scrollbar_reveal.held();
        self.scrollbar_reveal
            .set_hovered(over_gutter, Instant::now());
        if was_held != self.scrollbar_reveal.held() {
            // The bar widens as the pointer comes onto it and narrows as it leaves, also while a
            // reveal is already running (which does not redraw for the hover on its own).
            cx.notify();
        }
        if over_gutter {
            self.drive_scrollbar_reveal(cx);
        }
        if let Some(grab_offset) = self.scrollbar_drag_offset
            && event.pressed_button == Some(MouseButton::Left)
        {
            self.scrollbar_to_pointer(event.position.y, grab_offset);
            self.refresh_snapshot();
            cx.notify();
            return;
        }
        if self.reporting_drag && event.pressed_button == Some(MouseButton::Left) {
            let (x, y) = self.device_position(event.position, origin, scale);
            self.model.send_mouse(
                &VtMouseInput {
                    action: VtMouseAction::Motion,
                    button: Some(VtMouseButton::Left),
                    mods: vt_mods(&event.modifiers),
                    x,
                    y,
                },
                true,
            );
            return;
        }

        if self.drag.is_some() && event.pressed_button == Some(MouseButton::Left) {
            if let Some(metrics) = self.cached_metrics {
                let viewport_height = metrics.line_height * f32::from(self.model.size().1);
                let delta = if event.position.y < origin.y {
                    -1
                } else if event.position.y >= origin.y + viewport_height {
                    1
                } else {
                    0
                };
                if delta != 0 {
                    self.model.scroll_viewport(VtScrollViewport::Delta(delta));
                    self.note_scrollbar_activity(cx);
                    self.refresh_snapshot();
                }
            }
            let cell = self.grid_cell(event.position, origin);
            self.extend_selection(cell);
            cx.notify();
            return;
        }

        // Buttonless hover motion only reports in any-event tracking; the
        // encoder filters it out for other modes.
        if hovered
            && event.pressed_button.is_none()
            && (!event.modifiers.shift
                || matches!(
                    self.settings.mouse_shift_capture,
                    TerminalMouseShiftCapture::True | TerminalMouseShiftCapture::Always
                ))
            && self.model.mouse_tracking()
        {
            let (x, y) = self.device_position(event.position, origin, scale);
            self.model.send_mouse(
                &VtMouseInput {
                    action: VtMouseAction::Motion,
                    button: None,
                    mods: vt_mods(&event.modifiers),
                    x,
                    y,
                },
                false,
            );
        }

        if hovered && event.pressed_button.is_none() {
            self.update_hovered_link(event.position, origin, cx);
        } else if self.hover_cell.take().is_some() && self.hovered_link.take().is_some() {
            cx.notify();
        }
    }

    /// Resolve the link under the pointer when the hovered cell changes:
    /// OSC 8 hyperlinks first, then a conservative scheme scan of the
    /// hovered row's text (libghostty-vt exposes no regex link detection).
    fn update_hovered_link(
        &mut self,
        position: Point<Pixels>,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let cell = self.grid_cell(position, origin);
        if self.hover_cell == Some(cell) {
            return;
        }
        self.hover_cell = Some(cell);
        let link = self.resolve_link_at(cell);
        if link != self.hovered_link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    fn resolve_link_at(&mut self, cell: (u16, u16)) -> Option<HoveredLink> {
        let frame = self.frame.as_ref()?;
        let (row, col) = cell;
        let cells = &frame.rows.get(usize::from(row))?.cells;
        let hovered = cells.get(usize::from(col))?;

        if hovered.has_hyperlink {
            let url = self.model.hyperlink_uri_at_cell(col, row)?;
            // Underline the contiguous run of cells sharing this URI.
            let mut start = col;
            while start > 0
                && cells[usize::from(start - 1)].has_hyperlink
                && self.model.hyperlink_uri_at_cell(start - 1, row).as_deref() == Some(&url)
            {
                start -= 1;
            }
            let mut end = col + 1;
            while usize::from(end) < cells.len()
                && cells[usize::from(end)].has_hyperlink
                && self.model.hyperlink_uri_at_cell(end, row).as_deref() == Some(&url)
            {
                end += 1;
            }
            return Some(HoveredLink {
                url,
                row,
                cols: start..end,
            });
        }

        let (text, columns) = row_text_with_columns(&frame.rows[usize::from(row)]);
        scan_row_url(&text, &columns, col)
            .or_else(|| scan_row_file_path(&text, &columns, col))
            .map(|(url, cols)| HoveredLink { url, row, cols })
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        origin: Point<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left {
            self.left_button_down = false;
            if self.scrollbar_drag_offset.take().is_some() {
                self.scrollbar_reveal.set_dragging(false, Instant::now());
                self.drive_scrollbar_reveal(cx);
                cx.notify();
                return;
            }
        }
        // A press that went to the PTY gets its matching release even if
        // modes changed mid-drag; other buttons release per current mode.
        let route_release = if event.button == MouseButton::Left {
            self.reporting_drag
        } else {
            !event.modifiers.shift && self.model.mouse_tracking()
        };
        if route_release && let Some(button) = vt_mouse_button(event.button) {
            let (x, y) = self.device_position(event.position, origin, scale);
            self.model.send_mouse(
                &VtMouseInput {
                    action: VtMouseAction::Release,
                    button: Some(button),
                    mods: vt_mods(&event.modifiers),
                    x,
                    y,
                },
                false,
            );
        }
        if event.button == MouseButton::Left {
            self.reporting_drag = false;
            self.drag = None;
            // The primary selection is what other Linux apps paste on a middle click (see handle_mouse_down).
            #[cfg(all(target_os = "linux", not(ghostex_web)))]
            if self.selection.is_some()
                && let Some(text) = self.selection_text().filter(|text| !text.is_empty())
            {
                cx.write_to_primary(ClipboardItem::new_string(text));
            }
            if self.settings.copy_on_select && self.selection.is_some() {
                self.copy_selection(cx);
            }
        }
    }

    fn current_scrollbar_layout(&self) -> Option<ScrollbarLayout> {
        layout_scrollbar(
            self.settings.scrollbar_visible,
            terminal_scrollbar_alpha(&self.scrollbar_reveal),
            self.scrollbar_reveal.held(),
            self.frame.as_ref()?.scrollbar,
            self.terminal_bounds?,
            self.settings.light_theme,
        )
    }

    /// The user moved the viewport: reveal the bar and restart its countdown.
    /// Output that scrolls the screen on its own is not activity, so a busy
    /// terminal does not sit behind a permanently lit scrollbar.
    fn note_scrollbar_activity(&mut self, cx: &mut Context<Self>) {
        if !self.settings.scrollbar_visible {
            return;
        }
        self.scrollbar_reveal.note_scroll_activity(Instant::now());
        self.drive_scrollbar_reveal(cx);
    }

    /// Run the fade and auto-hide clock until the bar is hidden again. The
    /// state itself decides when it next needs attention, so a bar that is
    /// simply up costs one wakeup rather than a frame timer.
    fn drive_scrollbar_reveal(&mut self, cx: &mut Context<Self>) {
        if self.scrollbar_reveal_driving {
            return;
        }
        self.scrollbar_reveal_driving = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(delay)) = this.update(cx, |view, _cx| {
                    view.scrollbar_reveal.next_tick(Instant::now())
                }) else {
                    break;
                };
                cx.background_executor().timer(delay).await;
                let Ok(keep_running) = this.update(cx, |view, cx| {
                    if view.scrollbar_reveal.tick(Instant::now()) {
                        cx.notify();
                    }
                    if view.scrollbar_reveal.hidden() {
                        view.scrollbar_reveal_driving = false;
                        return false;
                    }
                    true
                }) else {
                    break;
                };
                if !keep_running {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether the cursor is on screen blinking: the blink setting is on, the terminal has focus in
    /// the active window, was used lately (see `cursor_blink_active_at`) and was drawn within the
    /// last two blink intervals (a terminal that is hidden, parked, or in a minimized or covered
    /// window is not drawn, see `cursor_blink_driving`).
    fn cursor_blink_wanted(&self, cx: &App) -> bool {
        self.settings.cursor_blink
            && self.focused
            && self.cursor_blink_window_active
            && self.displayed
            && !self.viewer_retired
            && self
                .last_prepaint
                .is_some_and(|at| at.elapsed() < TERMINAL_CURSOR_BLINK_INTERVAL * 2)
            && !cx
                .try_global::<gpui_component::Theme>()
                .and_then(|theme| theme.cursor_blink.idle_timeout())
                .is_some_and(|timeout| self.cursor_blink_active_at.elapsed() >= timeout)
    }

    /// Called by prepaint: starts the blink loop when the cursor should blink, and otherwise shows
    /// the cursor steadily.
    fn sync_cursor_blink(&mut self, cx: &mut Context<Self>) {
        if !self.cursor_blink_wanted(cx) {
            self.cursor_blink_visible = true;
            return;
        }
        if self.cursor_blink_driving {
            return;
        }
        self.cursor_blink_driving = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(TERMINAL_CURSOR_BLINK_INTERVAL)
                    .await;
                let Ok(keep_running) = this.update(cx, |view, cx| {
                    if view.cursor_blink_wanted(cx) {
                        view.cursor_blink_visible = !view.cursor_blink_visible;
                        cx.notify();
                        return true;
                    }
                    view.cursor_blink_driving = false;
                    view.cursor_blink_visible = true;
                    // Marks a minimized or covered window dirty, so the frame it draws once it is
                    // shown again restarts the blink from prepaint.
                    cx.notify();
                    false
                }) else {
                    break;
                };
                if !keep_running {
                    break;
                }
            }
        })
        .detach();
    }

    /// Pointer region that holds the bar open and widens it. The visible track
    /// is the grab target; the few pixels of gutter beside it only keep the bar
    /// up long enough to aim at it.
    fn scrollbar_gutter_bounds(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.terminal_bounds?;
        let scrollbar = self.frame.as_ref()?.scrollbar;
        if !self.settings.scrollbar_visible || scrollbar.total <= scrollbar.len {
            return None;
        }
        // The app scrollbar's strip: the pointer anywhere on it widens the bar, as on every
        // other app bar.
        let width = px(APP_SCROLLBAR_STRIP);
        Some(Bounds::new(
            point(bounds.right() - width, bounds.top()),
            size(width, bounds.size.height),
        ))
    }

    fn scrollbar_to_pointer(&mut self, pointer_y: Pixels, grab_offset: f32) {
        let Some(scrollbar) = self.current_scrollbar_layout() else {
            return;
        };
        let travel = (scrollbar.slot.size.height - scrollbar.knob.size.height)
            .as_f32()
            .max(0.0);
        let fraction = if travel == 0.0 {
            0.0
        } else {
            ((pointer_y - scrollbar.slot.origin.y).as_f32() - grab_offset).clamp(0.0, travel)
                / travel
        };
        let frame_scrollbar = self.frame.as_ref().map(|frame| frame.scrollbar);
        let Some(frame_scrollbar) = frame_scrollbar else {
            return;
        };
        let max_offset = frame_scrollbar.total.saturating_sub(frame_scrollbar.len);
        self.model
            .scroll_viewport_to_row((fraction * max_offset as f32).round() as u64);
    }

    fn handle_wheel(
        &mut self,
        event: &ScrollEvent,
        origin: Point<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let line_height = self
            .cached_metrics
            .map(|metrics| metrics.line_height)
            .unwrap_or(px(16.));
        let viewport_height = self.terminal_bounds.map_or_else(
            || line_height.as_f32(),
            |bounds| bounds.size.height.as_f32(),
        );
        let Some(scroll) = terminal_wheel::normalize(
            event.delta,
            event.modifiers.shift,
            line_height.as_f32(),
            viewport_height,
        ) else {
            return;
        };
        let steps = terminal_wheel::wheel_rows(
            &mut self.wheel_accum,
            scroll,
            line_height.as_f32(),
            self.settings.mouse_scroll_precision,
            self.settings.mouse_scroll_discrete,
        );
        if steps == 0 {
            return;
        }

        // Shift-wheel always scrolls locally (mirrors the selection
        // override for reporting modes).
        let route = if event.modifiers.shift {
            WheelRoute::Viewport
        } else {
            self.model.wheel_route()
        };
        match route {
            WheelRoute::Report => {
                // Ghostty clears a (shift-made) selection whenever it reports
                // the wheel: the app scrolls other text under the highlight.
                if self.selection.take().is_some() {
                    cx.notify();
                }
                let (x, y) = self.device_position(event.position, origin, scale);
                let button = if steps > 0 {
                    VtMouseButton::WheelUp
                } else {
                    VtMouseButton::WheelDown
                };
                // Wheel reports are press-only events (xterm buttons 64/65).
                // Ghostty queues every repeat onto one io write, so the
                // program reads a whole notch at once instead of waking up
                // and repainting per row.
                self.model.send_mouse_repeat(
                    &VtMouseInput {
                        action: VtMouseAction::Press,
                        button: Some(button),
                        mods: vt_mods(&event.modifiers),
                        x,
                        y,
                    },
                    self.left_button_down,
                    steps.unsigned_abs() as usize,
                );
            }
            WheelRoute::ArrowKeys => {
                let key = if steps > 0 {
                    VtKey::ArrowUp
                } else {
                    VtKey::ArrowDown
                };
                let input = VtKeyInput {
                    action: VtKeyAction::Press,
                    key,
                    mods: 0,
                    consumed_mods: 0,
                    utf8: None,
                    unshifted_codepoint: 0,
                    composing: false,
                };
                self.model
                    .send_key_repeat(&input, steps.unsigned_abs() as usize);
            }
            WheelRoute::Viewport => {
                // Viewport delta: up (positive wheel) is negative rows.
                self.model
                    .scroll_viewport(VtScrollViewport::Delta(-(steps as isize)));
                self.note_scrollbar_activity(cx);
                self.refresh_snapshot();
                cx.notify();
            }
            WheelRoute::None => {}
        }
    }

    fn snap_cell_to_wide_head(&self, (row, col): (u16, u16)) -> (u16, u16) {
        if let Some(frame) = self.frame.as_ref()
            && let Some(row_data) = frame.rows.get(usize::from(row))
            && col > 0
            && (col as usize) < row_data.cells.len()
            && matches!(
                row_data.cells[usize::from(col)].width,
                VtCellWide::SpacerTail
            )
        {
            return (row, col - 1);
        }
        (row, col)
    }

    fn extend_selection(&mut self, viewport_cell: (u16, u16)) {
        let Some(drag) = self.drag else {
            return;
        };
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        let viewport_cell = if matches!(drag.mode, SelectMode::Block) {
            viewport_cell
        } else {
            self.snap_cell_to_wide_head(viewport_cell)
        };
        let cell = (
            frame
                .scrollbar
                .offset
                .saturating_add(u64::from(viewport_cell.0)),
            viewport_cell.1,
        );
        self.selection = Some(match drag.mode {
            SelectMode::Cell => cell_selection(drag.anchor, cell, false),
            SelectMode::Block => cell_selection(drag.anchor, cell, true),
            SelectMode::Word => word_selection(
                frame,
                frame.scrollbar.offset,
                drag.anchor,
                cell,
                &self.settings.selection_word_chars,
            ),
            SelectMode::Line => line_selection(frame.cols, drag.anchor.0, cell.0),
        });
    }

    fn absolute_cell(&self, viewport_cell: (u16, u16)) -> (u64, u16) {
        (
            self.frame
                .as_ref()
                .map(|frame| frame.scrollbar.offset)
                .unwrap_or_default()
                .saturating_add(u64::from(viewport_cell.0)),
            viewport_cell.1,
        )
    }

    /// Viewport cell under a window position, clamped to the grid.
    fn grid_cell(&self, position: Point<Pixels>, origin: Point<Pixels>) -> (u16, u16) {
        let Some(metrics) = self.cached_metrics else {
            return (0, 0);
        };
        let (cols, rows) = self.model.size();
        let col = ((position.x - origin.x).as_f32() / metrics.cell_width.as_f32())
            .floor()
            .clamp(0., f32::from(cols.saturating_sub(1)));
        let row = ((position.y - origin.y).as_f32() / metrics.line_height.as_f32())
            .floor()
            .clamp(0., f32::from(rows.saturating_sub(1)));
        (row as u16, col as u16)
    }

    /// Window position -> DEVICE pixels relative to the grid origin,
    /// clamped inside the grid; matches the cell pixel sizes the model
    /// reported to the PTY so SGR-pixels reports and cell math line up.
    fn device_position(
        &self,
        position: Point<Pixels>,
        origin: Point<Pixels>,
        scale: f32,
    ) -> (f32, f32) {
        let Some(metrics) = self.cached_metrics else {
            return (0., 0.);
        };
        let (cols, rows) = self.model.size();
        let cell_width_px = ((metrics.cell_width.as_f32() * scale).round()).max(1.);
        let cell_height_px = ((metrics.line_height.as_f32() * scale).round()).max(1.);
        /*
        The renderer advances cells using the precise logical metrics, while
        the VT model must report whole device-pixel cell dimensions. Map the
        pointer proportionally from the rendered logical grid into that
        rounded device-pixel grid. Scaling the raw logical coordinate by the
        window scale instead makes every rounding difference accumulate across
        the row or column, so clicks drift farther from the painted cell toward
        the terminal's right or bottom edge.
        */
        let x = ((position.x - origin.x).as_f32() / metrics.cell_width.as_f32() * cell_width_px)
            .clamp(0., f32::from(cols) * cell_width_px - 1.);
        let y = ((position.y - origin.y).as_f32() / metrics.line_height.as_f32() * cell_height_px)
            .clamp(0., f32::from(rows) * cell_height_px - 1.);
        (x, y)
    }

    /// Build the frame layout for the element bounds: sync focus state and
    /// metrics/grid, reshape dirty rows, and lay out cursor/selection/marked
    /// text.
    fn prepaint_layout(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TerminalLayout {
        self.terminal_bounds = Some(bounds);
        self.last_prepaint = Some(web_time::Instant::now());
        // A reflow hold's settle takes the fresh frame itself; refreshing here
        // would paint the mid-settle grid the hold exists to cover.
        if self.snapshot_stale
            && self.zmx_reflow_hold.is_none()
            && !self.synchronized_output_defers_refresh(cx)
        {
            self.snapshot_stale = false;
            self.refresh_snapshot();
        }
        // Focus edges send focus reports (mode 1004) and toggle the hollow
        // cursor; gpui refreshes the window on focus changes, so prepaint
        // always observes them.
        let focused = self.focus_handle.is_focused(window);
        if focused != self.focused {
            self.focused = focused;
            self.cursor_blink_visible = true;
            self.cursor_blink_active_at = web_time::Instant::now();
            self.model.send_focus(focused);
            cx.emit(TerminalViewEvent::FocusChanged { focused });
            if focused {
                self.last_reported_ime_cursor = None;
            }
        }
        let window_active = window.is_window_active();
        if window_active && !self.cursor_blink_window_active {
            self.cursor_blink_active_at = web_time::Instant::now();
        }
        self.cursor_blink_window_active = window_active;
        self.sync_cursor_blink(cx);

        let metrics = compute_cell_metrics(&self.font, window.text_system());
        if self.cached_metrics != Some(metrics) {
            self.cached_metrics = Some(metrics);
            self.row_cache.fill(None);
        }

        // CDXC:DesignSystem 2026-09-20 DECISION:
        // User: terminal scrollbars share the floating app style and the thumb must not reserve terminal columns.
        // Supersedes the 2026-09-15 "hover-only" reveal: the bar now appears while the viewport is actually scrolled and fades out again (terminal_scrollbar_reveal.rs), matching what ghostty's overlay scrollbars do. The style is the app's hairline and it stays up when Scrollbars says always show (CDXC:DesignSystem 2026-12-05 in native_modal_kit/app_scrollbar.rs), which supersedes the 5px knob.
        let (cols, rows) = metrics.grid_in(bounds.size);
        let scale = window.scale_factor();
        let cell_width_px = ((metrics.cell_width.as_f32() * scale).round() as u32).max(1);
        let cell_height_px = ((metrics.line_height.as_f32() * scale).round() as u32).max(1);

        // A terminal whose size has not changed since the slide began (one inside the panel that
        // is opening, laid out at its settled size and only moving with it) resizes once instead
        // of waiting it out, so it is at its real size by the time the panel fades it in.
        let held = if grid_resize_held() {
            match self.motion_bounds {
                None => {
                    self.motion_bounds = Some((bounds.size, false));
                    true
                }
                Some((first, moved)) => {
                    let moved = moved || first != bounds.size;
                    self.motion_bounds = Some((first, moved));
                    moved
                }
            }
        } else {
            self.motion_bounds = None;
            false
        };
        let grid_changed = !self.zmx_grid_claim_held && !held && (cols, rows) != self.model.size();
        // A displayed zmx viewer holds its frame across a resize-and-claim
        // (`zmx_reflow_hold`): the local reflow below is overwritten by the
        // daemon's post-claim refresh and the TUI's redraw moments later, and
        // painting all three is the flicker.
        //
        // CDXC:Zmx 2026-11-06 WHY:
        // A new viewer now spawns at the grid it will be shown at (`shown_grid`), so its first
        // prepaint usually changes nothing; it still holds a blank frame while the attach dump and
        // the TUI's redraw land, as it did when every viewer started at 80x24 and resized here.
        let fresh_zmx_attach = self.frame.is_none() && self.zmx_visibility_claims_enabled;
        let hold_reflow = self.zmx_visibility_claims_enabled && (grid_changed || fresh_zmx_attach);
        let hold_blank = match &self.zmx_reflow_hold {
            Some(hold) => hold.blank,
            None => self.frame.as_ref().is_none_or(|frame| {
                Some((frame.cols, frame.rows.len() as u16)) != self.displayed_grid
            }),
        };
        if self.frame.is_none() || grid_changed {
            // Resize reflows the vt grid synchronously, so take the fresh
            // frame now instead of waiting for the SIGWINCH redraw wakeup.
            // Best-effort: the PTY side can only fail once the child is
            // gone, and the vt grid (which rendering reads) resizes first.
            if !self.zmx_grid_claim_held {
                let _ = self.model.resize(cols, rows, cell_width_px, cell_height_px);
            }
            if !hold_reflow {
                self.restore_parked_viewport();
                self.row_cache.clear();
                self.refresh_snapshot();
            } else if self.frame.is_none() {
                // A blank hold paints this frame's background only.
                self.refresh_snapshot();
            }
        }
        self.displayed_grid = Some(self.model.size());
        if self.displayed && !held && !self.zmx_grid_claim_held {
            self.shown_grid = Some(self.model.size());
        }
        if (self.pending_zmx_visible_announce && !held)
            || (self.zmx_visibility_claims_enabled && grid_changed)
        {
            // The grid above is the real one for this displayed slot, so the
            // visibility claim carries it (CDXC:Terminal
            // 2026-09-03).
            self.pending_zmx_visible_announce = false;
            let (cols, rows) = self.model.size();
            let _ = self.model.write_input(
                crate::terminal_model::zmx_client_visible_sequence(rows, cols).as_bytes(),
            );
        }
        if hold_reflow {
            self.arm_zmx_reflow_hold(hold_blank, cx);
        }

        if self.update_scroll_button_visibility() {
            cx.notify();
        }

        let Some(frame) = &self.frame else {
            return TerminalLayout::background_only(metrics, gpui::black());
        };
        if self.zmx_reflow_hold.as_ref().is_some_and(|hold| hold.blank) {
            return TerminalLayout::background_only(metrics, rgb_to_hsla(frame.background));
        }

        // A failed snapshot after a grid change can leave the cache length
        // stale; re-align before filling so indexing below stays in bounds.
        if self.row_cache.len() != frame.rows.len() {
            self.row_cache = vec![None; frame.rows.len()];
        }
        // Broadcast mode turning on or off (or new private values while on) lays every row out
        // again; while it is off this is the only cost.
        let mask_key = crate::app::screenshot_mode::screenshot_mode_on()
            .then(ghostex_gx_chat_core::screen_mask::known_values_generation);
        if mask_key != self.row_mask_key {
            self.row_mask_key = mask_key;
            self.row_cache.fill(None);
        }
        let mut selection_spans =
            layout_selection(self.selection, frame, self.settings.selection_background);
        let mut selected_cols: HashMap<usize, Range<u16>> = HashMap::new();
        if self.settings.selection_uses_cell_colors() {
            // These rows draw the selection themselves. They leave the cache before the masks are
            // worked out, which skips cached rows, and again below, as the selection can change
            // without the row changing.
            for (row, span) in selection_spans.drain(..) {
                self.row_cache[usize::from(row)] = None;
                selected_cols.insert(usize::from(row), span.col..span.col + span.len);
            }
        }
        let row_masks = mask_key
            .map(|_| broadcast_row_masks(frame, &mut self.row_cache, &mut self.row_key_block));
        for (index, row) in frame.rows.iter().enumerate() {
            if self.row_cache[index].is_none() {
                let masked = row_masks
                    .as_ref()
                    .map(|masks| masks[index].as_slice())
                    .filter(|masked| !masked.is_empty());
                let selected = selected_cols
                    .get(&index)
                    .map(|cols| (cols.clone(), &self.settings));
                self.row_cache[index] = Some(Arc::new(build_row_layout(
                    row, frame, &self.font, metrics, masked, selected, window,
                )));
            }
        }
        let rows = self
            .row_cache
            .iter()
            .map(|row| row.clone().expect("row layout built above"))
            .collect();
        for row in selected_cols.keys() {
            self.row_cache[*row] = None;
        }

        let images = layout_images(&mut self.image_textures, frame, metrics, window);
        if self.image_textures_release.is_none() && !self.image_textures.is_empty() {
            self.image_textures_release = Some(cx.on_release_in(window, |view, window, _| {
                for (_, (_, texture)) in view.image_textures.drain() {
                    let _ = window.drop_image(texture);
                }
            }));
        }

        if self.focused {
            let cursor_signature = (frame.cursor, bounds, metrics);
            if self.last_reported_ime_cursor != Some(cursor_signature) {
                self.last_reported_ime_cursor = Some(cursor_signature);
                window.invalidate_character_coordinates();
            }
        } else {
            self.last_reported_ime_cursor = None;
        }

        TerminalLayout {
            metrics,
            background: rgb_to_hsla(frame.background),
            rows,
            selection_spans,
            search_spans: layout_search(self.search.as_ref(), frame),
            link_underline: self.hovered_link.as_ref().map(|link| {
                (
                    link.row,
                    CellSpan {
                        col: link.cols.start,
                        len: link.cols.end.saturating_sub(link.cols.start),
                        color: rgb_to_hsla(frame.foreground),
                    },
                )
            }),
            cursor: if self.settings.cursor_blink && self.focused && !self.cursor_blink_visible {
                None
            } else {
                layout_cursor(
                    self.cursor_shape,
                    &self.settings,
                    self.focused,
                    frame,
                    &self.font,
                    metrics,
                    window,
                )
            },
            marked_text: layout_marked_text(
                self.marked_text.as_deref(),
                self.marked_selection_utf16.as_ref(),
                frame,
                &self.font,
                window,
            ),
            scrollbar: layout_scrollbar(
                self.settings.scrollbar_visible,
                terminal_scrollbar_alpha(&self.scrollbar_reveal),
                self.scrollbar_reveal.held(),
                frame.scrollbar,
                bounds,
                self.settings.light_theme,
            ),
            images,
        }
    }
}

/// Lay out this frame's Kitty graphics pictures, uploading a texture for each picture that is new or changed and freeing the textures of pictures that left the screen.
fn layout_images(
    textures: &mut HashMap<u32, (u64, Arc<RenderImage>)>,
    frame: &TerminalSnapshot,
    metrics: CellMetrics,
    window: &mut Window,
) -> Vec<ImageLayout> {
    let images: &[VtImage] = &frame.images;
    // Placement pixels are the terminal's, in the cell size it last got with `resize`.
    let x_per_px = metrics.cell_width.as_f32() / frame.cell_size_px.0.max(1) as f32;
    let y_per_px = metrics.line_height.as_f32() / frame.cell_size_px.1.max(1) as f32;
    let mut layouts = Vec::with_capacity(images.len());
    for image in images {
        let pixels = &image.pixels;
        let texture = match textures.get(&pixels.image_id) {
            Some((generation, texture)) if *generation == pixels.generation => texture.clone(),
            _ => {
                let Some(buffer) =
                    image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra.clone())
                else {
                    continue;
                };
                let texture = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
                if let Some((_, previous)) =
                    textures.insert(pixels.image_id, (pixels.generation, texture.clone()))
                {
                    let _ = window.drop_image(previous);
                }
                texture
            }
        };
        let dest = Bounds::new(
            point(
                px(image.viewport_col as f32 * metrics.cell_width.as_f32()
                    + image.cell_offset_x as f32 * x_per_px),
                px(image.viewport_row as f32 * metrics.line_height.as_f32()
                    + image.cell_offset_y as f32 * y_per_px),
            ),
            size(
                px(image.pixel_width as f32 * x_per_px),
                px(image.pixel_height as f32 * y_per_px),
            ),
        );
        // Source rectangle in texture pixels (a picture larger than a texture was scaled down).
        let texture_x = pixels.width as f32 / pixels.image_width.max(1) as f32;
        let texture_y = pixels.height as f32 / pixels.image_height.max(1) as f32;
        let x_per_texel = dest.size.width.as_f32() / (image.source_width as f32 * texture_x);
        let y_per_texel = dest.size.height.as_f32() / (image.source_height as f32 * texture_y);
        let image_bounds = Bounds::new(
            point(
                dest.origin.x - px(image.source_x as f32 * texture_x * x_per_texel),
                dest.origin.y - px(image.source_y as f32 * texture_y * y_per_texel),
            ),
            size(
                px(pixels.width as f32 * x_per_texel),
                px(pixels.height as f32 * y_per_texel),
            ),
        );
        layouts.push(ImageLayout {
            layer: image.layer,
            dest,
            image_bounds,
            image: texture,
        });
    }
    textures.retain(|image_id, (_, texture)| {
        let shown = images
            .iter()
            .any(|image| image.pixels.image_id == *image_id);
        if !shown {
            let _ = window.drop_image(texture.clone());
        }
        shown
    });
    layouts
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn hide_mouse_cursor_until_mouse_moves() {
    unsafe extern "C" {
        fn GhostexGpuiTerminalHideMouseCursorUntilMouseMoves();
    }

    unsafe {
        GhostexGpuiTerminalHideMouseCursorUntilMouseMoves();
    }
}

#[cfg(not(all(target_os = "macos", not(ghostex_web))))]
fn hide_mouse_cursor_until_mouse_moves() {}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The screen as text, one node per row, so a screen reader or an e2e run reads what the
        // terminal shows without pixels. Made only while an assistive client is connected; gpui
        // redraws when one connects.
        let a11y_rows: Vec<String> = match &self.frame {
            Some(frame) if window.is_a11y_active() => {
                frame.rows.iter().map(SnapshotRow::text).collect()
            }
            _ => Vec::new(),
        };
        let a11y_label = self.title.clone().unwrap_or_else(|| "Terminal".to_string());
        let mut root = div()
            .id("terminal-view")
            .role(gpui::Role::Terminal)
            .aria_label(a11y_label)
            .a11y_synthetic_children(move |builder| {
                for (index, row) in a11y_rows.iter().enumerate() {
                    let mut node = gpui::accesskit::Node::new(gpui::Role::Label);
                    node.set_label(row.trim_end().to_string());
                    builder.push_child(builder.synthetic_node_id(index), node);
                }
            })
            .relative()
            .size_full()
            .can_drop(|value, _window, _cx| value.is::<ExternalPaths>())
            .on_drop(cx.listener(|_view, paths: &ExternalPaths, _window, cx| {
                cx.emit(TerminalViewEvent::PathsDropped(paths.paths().to_vec()));
            }))
            .child(TerminalElement::new(cx.entity()));

        // Deliberate, user-approved terminal controls overlay: only exact,
        // visible button rectangles overlap the terminal. They block terminal
        // clicks while allowing wheel/trackpad scroll through; there is no
        // transparent shield or broad hit-test routing.
        if self.scroll_button_visibility.bottom {
            root = root.child(terminal_scroll_button(
                TerminalScrollEdge::Bottom,
                self.scroll_button_visibility.bottom,
                self.settings.light_theme,
                cx,
            ));
        }
        if self.scroll_button_visibility.top {
            root = root.child(terminal_scroll_button(
                TerminalScrollEdge::Top,
                self.scroll_button_visibility.bottom,
                self.settings.light_theme,
                cx,
            ));
        }
        // The agent action cluster used to float here, in the terminal's
        // top-right corner. It is now a bare bottom bar that lives in real
        // layout space below the terminal body
        // (apps/desktop/src/app/render/terminal_agent_action_bar.rs), so the
        // terminal no longer renders underneath any agent chrome at all.

        root
    }
}

/// Overlay chrome belongs to the terminal body, so it follows the same
/// centered width and inner padding as the grid instead of escaping into the
/// surrounding pane gutters.
fn terminal_overlay_edge_insets() -> (f32, f32) {
    (
        TERMINAL_ACTION_BUTTON_EDGE_INSET,
        TERMINAL_ACTION_BUTTON_EDGE_INSET,
    )
}

fn terminal_overlay_button(id: &'static str, light_theme: bool) -> gpui::Stateful<gpui::Div> {
    let (background, border, hover) = if light_theme {
        (0xf4f5f7, 0xdedfe3, 0xe5e7eb)
    } else {
        (0x101010, 0x2a2a2a, 0x343434)
    };
    div()
        .id(id)
        .absolute()
        .size(px(TERMINAL_SCROLL_BUTTON_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .border_color(gpui::rgb(border))
        .bg(gpui::rgb(background))
        .cursor_default()
        .hover(move |this| this.bg(gpui::rgb(hover)))
        .block_mouse_except_scroll()
        .shadow(vec![
            BoxShadow::new(
                px(0.0),
                px(10.0),
                Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: if light_theme { 0.12 } else { 0.32 },
                }
                .into(),
            )
            .blur_radius(px(22.0)),
        ])
}

fn terminal_scroll_button(
    edge: TerminalScrollEdge,
    bottom_button_visible: bool,
    light_theme: bool,
    cx: &mut Context<TerminalView>,
) -> impl IntoElement {
    let (edge_right, edge_bottom) = terminal_overlay_edge_insets();
    let (id, tooltip, hotkey_action_id, bottom) = match edge {
        TerminalScrollEdge::Top => (
            "ghostex-terminal-scroll-to-top",
            "Scroll terminal to top",
            "scrollTerminalToTop",
            edge_bottom + TERMINAL_SCROLL_BUTTON_SIZE + TERMINAL_BUTTON_GAP,
        ),
        TerminalScrollEdge::Bottom => (
            "ghostex-terminal-scroll-to-bottom",
            "Scroll terminal to bottom",
            "scrollTerminalToBottom",
            edge_bottom,
        ),
    };
    let tooltip = terminal_overlay_tooltip(tooltip, hotkey_action_id);

    terminal_overlay_button(id, light_theme)
        .right(px(edge_right))
        .bottom(px(bottom))
        .border_l_1()
        .border_r_1()
        .border_t_1()
        .when(
            edge == TerminalScrollEdge::Bottom || !bottom_button_visible,
            |this| this.border_b_1(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                view.scroll_to_edge(edge, window, cx);
            }),
        )
        .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
            Tooltip::new(tooltip.clone()).build(window, cx)
        })
        .child(terminal_scroll_button_glyph(edge, light_theme))
}

/// Shared by the terminal's own scroll buttons and by the pane's agent action
/// bar (apps/desktop/src/app/render/terminal_agent_action_bar.rs), so both
/// resolve the same persisted-or-default hotkey label for the same action id.
pub(crate) fn terminal_overlay_tooltip(label: &str, hotkey_action_id: &str) -> String {
    match terminal_overlay_hotkey_label(hotkey_action_id) {
        Some(hotkey) => format!("{label} ({hotkey})"),
        None => label.to_string(),
    }
}

/// Focus mode's hotkey id, which the bar's Maximize control names in its tooltip.
pub(crate) const TERMINAL_OVERLAY_FOCUS_MODE_HOTKEY_ACTION_ID: &str = "toggleAgentsFocusMode";

/// The effective (persisted-or-default) chord for an action, formatted for
/// display. `terminal_overlay_tooltip` wraps it in parentheses after a label;
/// the agent action bar's menu rows show it bare, in a column of its own.
pub(crate) fn terminal_overlay_hotkey_label(action_id: &str) -> Option<String> {
    /*
    Kept in step with `GPUI_DEFAULT_GHOSTEX_HOTKEYS` in
    apps/desktop/src/app/hotkeys.rs, which is where the bindings that actually
    fire come from. This file is also compiled standalone by the
    terminal-element-demo binary, which does not pull in the `app` module, so
    the defaults are mirrored rather than referenced.

    A default of "" means "no chord unless the user assigns one" — it must NOT
    be used for an action that has a real default binding, or the control
    silently advertises no shortcut while one works. That is exactly what Stash
    prompt and Saved prompts did until this table was corrected.
    */
    let default_key = match action_id {
        "renameActiveSession" => "cmd+r",
        // The default of its second key (`sleepFocusedSessionSecondKey`), which the bar names.
        "sleepFocusedSession" => "alt+shift+s",
        "delayedSend" => "ctrl+shift+s",
        "closeAfterDone" => "",
        "forkSession" => "cmd+ctrl+shift+f",
        "reloadSession" => "",
        "promptEditor" => "ctrl+g",
        "sessionNote" => "cmd+alt+n",
        "toggleChatView" => "alt+g",
        "stashPrompt" => "alt+s",
        "stashedPrompts" => "cmd+alt+s",
        TERMINAL_OVERLAY_FOCUS_MODE_HOTKEY_ACTION_ID => "cmd+ctrl+f",
        "attachFileOrFolder" => "cmd+alt+p",
        "exportTranscript" => "",
        "toggleAgentActions" => "cmd+alt+a",
        "scrollTerminalToTop" | "scrollTerminalToBottom" => "",
        _ => return None,
    };
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    let persisted_key = snapshot
        .object()
        .get("hotkeys")
        .and_then(serde_json::Value::as_object)
        .and_then(|hotkeys| hotkeys.get(action_id))
        .and_then(serde_json::Value::as_str)
        // Retired defaults, mirroring `gpui_migrated_hotkey_for_action`.
        .filter(|key| {
            let retired: &[&str] = match action_id {
                "forkSession" => &["ctrl+shift+f", "cmd+alt+f"],
                "reloadSession" => &["ctrl+shift+r", "cmd+alt+r"],
                "exportTranscript" => &["cmd+alt+e", "ctrl+alt+e", "cmd+alt+x"],
                _ => &[],
            };
            !retired
                .iter()
                .any(|retired| key.trim().eq_ignore_ascii_case(retired))
        });
    let key = terminal_overlay_platform_hotkey(action_id, persisted_key.unwrap_or(default_key));
    let terminal_key = terminal_overlay_terminal_hotkey(&snapshot, action_id);
    let key = terminal_key.as_deref().unwrap_or(key).trim();
    if key.is_empty() {
        return None;
    }
    Some(
        key.split(' ')
            .map(terminal_overlay_hotkey_chord_label)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// The bar sits on a terminal, so it names the Terminal focused key (`gpui_terminal_hotkey_key_in`
/// in apps/desktop/src/app/hotkeys.rs, mirrored here because this file is also built without the
/// `app` module). On macOS that key equals the normal one until the user records it, so the normal
/// label stands unless `terminalHotkeys` holds a value. Sleep's label names its second key, the
/// one a terminal keeps on Windows and Linux.
fn terminal_overlay_terminal_hotkey(
    snapshot: &crate::shared_settings::SharedSidebarSettingsSnapshot,
    action_id: &str,
) -> Option<String> {
    use ghostex_settings_catalog::{Platform, customized_normal_hotkey, terminal_hotkey};
    let action_id = match action_id {
        "sleepFocusedSession" => "sleepFocusedSessionSecondKey",
        other => other,
    };
    let platform = Platform::current();
    let saved_terminal = snapshot
        .object()
        .get(ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY)
        .and_then(serde_json::Value::as_object)
        .and_then(|hotkeys| hotkeys.get(action_id))
        .and_then(serde_json::Value::as_str);
    if platform == Platform::MacOs && saved_terminal.is_none() {
        return None;
    }
    let customized_normal = customized_normal_hotkey(
        action_id,
        snapshot
            .object()
            .get("hotkeys")
            .and_then(serde_json::Value::as_object)
            .and_then(|hotkeys| hotkeys.get(action_id))
            .and_then(serde_json::Value::as_str),
        platform,
    );
    terminal_hotkey(
        action_id,
        saved_terminal,
        customized_normal.as_deref(),
        platform,
    )
}

/// The chord a saved key runs on for this platform (`gpui_platform_hotkey_for_action` in
/// apps/desktop/src/app/hotkeys.rs), from the hotkey catalog both read.
fn terminal_overlay_platform_hotkey<'a>(action_id: &str, key: &'a str) -> &'a str {
    ghostex_settings_catalog::platform_hotkey(
        action_id,
        key,
        ghostex_settings_catalog::Platform::current(),
    )
}

fn terminal_scroll_button_glyph(edge: TerminalScrollEdge, light_theme: bool) -> impl IntoElement {
    canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _state: (), window, _cx| {
            let center_x = bounds.left().as_f32() + bounds.size.width.as_f32() / 2.0;
            let center_y = bounds.top().as_f32() + bounds.size.height.as_f32() / 2.0;
            let (left_y, center_y, right_y) = match edge {
                TerminalScrollEdge::Top => (center_y + 2.25, center_y - 3.0, center_y + 2.25),
                TerminalScrollEdge::Bottom => (center_y - 2.25, center_y + 3.0, center_y - 2.25),
            };
            let points = [
                point(px(center_x - 4.5), px(left_y)),
                point(px(center_x), px(center_y)),
                point(px(center_x + 4.5), px(right_y)),
            ];
            let color: Hsla = gpui::rgb(if light_theme { 0x626874 } else { 0xa6a6a6 }).into();

            // Separate segments plus filled endpoint circles reproduce the
            // deprecated NSBezierPath's round line caps and round line join.
            let mut stroke = gpui::PathBuilder::stroke(px(1.65));
            stroke.move_to(points[0]);
            stroke.line_to(points[1]);
            stroke.move_to(points[1]);
            stroke.line_to(points[2]);
            if let Ok(path) = stroke.build() {
                window.paint_path(path, color);
            }

            let radius = 1.65 / 2.0;
            let mut caps = gpui::PathBuilder::fill();
            for center in points {
                caps.move_to(point(px(center.x.as_f32() + radius), center.y));
                caps.arc_to(
                    point(px(radius), px(radius)),
                    px(0.0),
                    false,
                    true,
                    point(px(center.x.as_f32() - radius), center.y),
                );
                caps.arc_to(
                    point(px(radius), px(radius)),
                    px(0.0),
                    false,
                    true,
                    point(px(center.x.as_f32() + radius), center.y),
                );
                caps.close();
            }
            if let Ok(path) = caps.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// IME integration: composition text renders as the `marked_text` overlay at
/// the cursor cell, commits write UTF-8 straight to the PTY, and the
/// candidate window anchors to the cursor cell via `bounds_for_range`. The
/// terminal has no addressable document, so ranges are token values.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        // The marked text is the terminal's whole addressable document, so
        // the IME can read the preedit back (it consults this state before
        // consuming editing keys like Backspace mid-composition).
        self.marked_text.as_ref().and_then(|text| {
            let len_utf16 = text.encode_utf16().count();
            let start = range.start.min(len_utf16);
            let end = range.end.clamp(start, len_utf16);
            if start == end {
                return None;
            }
            if (start..end) != range {
                *adjusted_range = Some(start..end);
            }
            Some(
                text[utf16_offset_to_byte(text, start)..utf16_offset_to_byte(text, end)]
                    .to_string(),
            )
        })
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // The terminal has no editable backing document. During composition
        // the selection is the IME-reported caret inside the marked text;
        // otherwise a token empty range keeps the platform from treating the
        // terminal's scrollback as an editable text buffer.
        Some(UTF16Selection {
            range: self.marked_selection_utf16.clone().unwrap_or(0..0),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_text
            .as_ref()
            .map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_selection_utf16 = None;
        if self.marked_text.take().is_some() {
            cx.notify();
        }
        window.invalidate_character_coordinates();
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_ime_text(text, cx);
        window.invalidate_character_coordinates();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The key AppKit is composing with is not sent; the composed text is.
        self.awaiting_text_key = None;
        if self.input_suppressed {
            self.marked_selection_utf16 = None;
            if self.marked_text.take().is_some() {
                cx.notify();
            }
            window.invalidate_character_coordinates();
            return;
        }
        // Composing is typing too, before any of it reaches `after_send_input`.
        self.cursor_blink_visible = true;
        self.cursor_blink_active_at = web_time::Instant::now();
        if new_text.is_empty() {
            self.marked_text = None;
            self.marked_selection_utf16 = None;
        } else {
            let len_utf16 = new_text.encode_utf16().count();
            self.marked_text = Some(new_text.to_string());
            // Default to a caret at the end of the preedit when the IME
            // doesn't report one.
            self.marked_selection_utf16 = Some(match new_selected_range {
                Some(range) => {
                    let start = range.start.min(len_utf16);
                    start..range.end.clamp(start, len_utf16)
                }
                None => len_utf16..len_utf16,
            });
        }
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let metrics = self.cached_metrics?;
        let (col, row) = self.frame.as_ref()?.cursor?;
        let origin = element_bounds.origin
            + point(
                metrics.cell_width * (f32::from(col) + range_utf16.start as f32),
                metrics.line_height * f32::from(row),
            );
        Some(Bounds::new(
            origin,
            size(metrics.cell_width, metrics.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// gpui element that fills its bounds with the terminal grid.
pub struct TerminalElement {
    terminal: Entity<TerminalView>,
}

impl TerminalElement {
    pub fn new(terminal: Entity<TerminalView>) -> Self {
        Self { terminal }
    }

    /// Draws the configured background image over the pane's background fill and
    /// under the cell backgrounds. Cells only paint a quad when they carry an
    /// explicit background, so the image stays visible behind default-background
    /// text while selections and TUI colors still cover it.
    fn paint_background_image(
        &self,
        bounds: Bounds<Pixels>,
        background: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(settings) = self.terminal.read(cx).settings.background_image.clone() else {
            return;
        };
        let Some(image) = background_image_for_path(settings.path.as_path(), cx) else {
            return;
        };

        let image_bounds =
            background_image_bounds(bounds, image.size(0), settings.fit, window.scale_factor());
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window
                .paint_image(
                    image_bounds,
                    image_bounds,
                    Corners::default(),
                    image,
                    0,
                    false,
                )
                .ok();
        });

        // gpui's element opacity is crate-private, so dim by laying the pane
        // background back over the image at the inverse alpha.
        let opacity = settings.opacity.clamp(0.0, 1.0);
        if opacity < 1.0 {
            window.paint_quad(fill(
                bounds,
                Hsla {
                    a: 1.0 - opacity,
                    ..background
                },
            ));
        }
    }

    /// Register this frame's input surfaces: the IME input handler on the
    /// focus handle, key listeners on this dispatch node (focused path
    /// only), and window mouse listeners scoped by the hitbox.
    fn register_input(
        &self,
        bounds: Bounds<Pixels>,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity = self.terminal.clone();
        let focus_handle = entity.read(cx).focus_handle.clone();
        let cursor_style = if entity.read(cx).hovered_link.is_some() {
            CursorStyle::PointingHand
        } else {
            // Managed libghostty panes deliberately keep the normal pointer
            // over terminal cells; text selection remains drag-based.
            CursorStyle::Arrow
        };
        window.set_cursor_style(cursor_style, hitbox);
        /*
        GPUI Component's Root binds Tab and Shift+Tab to focus traversal before
        raw key listeners run. Mark the exact focused terminal dispatch node so
        the app keymap can disable those Root bindings here; the ordinary key
        listener below then sends both keys through libghostty's encoder.
        */
        window.set_key_context(
            KeyContext::parse(TERMINAL_KEY_CONTEXT)
                .expect("static terminal key context must be valid"),
        );
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, entity.clone()),
            cx,
        );

        // A Bubble-phase handler for `action` that runs `run` on the view.
        let on_view_action = |action: TypeId,
                              run: fn(&mut TerminalView, &mut Context<TerminalView>),
                              window: &mut Window| {
            let entity = entity.clone();
            window.on_action(action, move |_action, phase, _window, cx| {
                if phase == DispatchPhase::Bubble {
                    entity.update(cx, run);
                }
            });
        };
        let paste: fn(&mut TerminalView, &mut Context<TerminalView>) =
            |_view, cx| cx.emit(TerminalViewEvent::PasteRequested);
        on_view_action(
            TypeId::of::<TerminalContextMenuCopy>(),
            TerminalView::copy_selection,
            window,
        );
        on_view_action(TypeId::of::<TerminalContextMenuPaste>(), paste, window);
        on_view_action(
            TypeId::of::<TerminalContextMenuSelectAll>(),
            TerminalView::select_all,
            window,
        );
        let add_to_chat: fn(&mut TerminalView, &mut Context<TerminalView>) = |view, cx| {
            if let Some(text) = view.selection_text().filter(|text| !text.trim().is_empty()) {
                cx.emit(TerminalViewEvent::AddToChatRequested(text));
            }
        };
        on_view_action(
            TypeId::of::<TerminalContextMenuAddToChat>(),
            add_to_chat,
            window,
        );
        // The Copy hotkey copies a selection; without one the key goes on to the program, like
        // Ghostty's `performable` copy binding.
        {
            let entity = entity.clone();
            window.on_action(
                TypeId::of::<TerminalCopyHotkey>(),
                move |_action, phase, _window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let copied = entity.update(cx, |view, cx| {
                        view.selection.is_some() && {
                            view.copy_selection(cx);
                            true
                        }
                    });
                    if !copied {
                        cx.propagate();
                    }
                },
            );
        }
        /*
        CDXC:Terminal 2026-10-23 DECISION:
        Cmd+A always selects the terminal, as in Ghostty, even in full-screen
        editors like fresh or gte; Ctrl+A selects their text (user: "Always
        select the terminal"). Cmd+A (Ctrl+Shift+A on Windows and Linux) is now the Select All
        hotkey's default, which Settings > Hotkeys can change (CDXC:Hotkeys 2026-10-27 DECISION in
        packages/settings-catalog/src/hotkey_definitions.rs).
        */
        {
            let entity = entity.clone();
            window.on_action(
                TypeId::of::<TerminalSelectAllHotkey>(),
                move |_action, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble {
                        entity.update(cx, |view, cx| {
                            view.select_all(cx);
                            view.select_all_release_pending = true;
                        });
                    }
                },
            );
        }
        // GPUI enables a menu item only while a handler for its action sits on the focus
        // path, so Copy is registered only while there is a selection to copy.
        let (edit_menu_actions, has_selection) = {
            let view = entity.read(cx);
            (view.edit_menu_actions, view.selection.is_some())
        };
        if let Some(actions) = edit_menu_actions {
            if has_selection {
                on_view_action(actions.copy, TerminalView::copy_selection, window);
            }
            on_view_action(actions.paste, paste, window);
            on_view_action(actions.select_all, TerminalView::select_all, window);
        }

        window.on_key_event({
            let entity = entity.clone();
            move |event: &KeyDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let caps_lock = window.capslock().on;
                entity.update(cx, |view, cx| view.handle_key_down(event, caps_lock, cx));
            }
        });
        window.on_modifiers_changed({
            let entity = entity.clone();
            move |event, _window, cx| {
                entity.update(cx, |view, _cx| view.handle_modifiers_changed(event));
            }
        });
        window.on_key_event({
            let entity = entity.clone();
            move |event: &KeyUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let caps_lock = window.capslock().on;
                entity.update(cx, |view, _cx| view.handle_key_up(event, caps_lock));
            }
        });

        let origin = bounds.origin;
        let scale = window.scale_factor();
        window.on_mouse_event({
            let entity = entity.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                    return;
                }
                entity.update(cx, |view, cx| {
                    view.handle_mouse_down(event, origin, scale, window, cx)
                });
            }
        });
        // Drags leave the hitbox, so move/up listen window-wide and the view
        // gates on its own drag state.
        window.on_mouse_event({
            let entity = entity.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let hovered = hitbox.is_hovered(window);
                entity.update(cx, |view, cx| {
                    view.handle_mouse_move(event, origin, scale, hovered, cx)
                });
            }
        });
        window.on_mouse_event({
            let entity = entity.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                entity.update(cx, |view, cx| {
                    view.handle_mouse_up(event, origin, scale, cx)
                });
            }
        });
        window.on_mouse_event({
            let entity = entity.clone();
            let hitbox = hitbox.clone();
            move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                    return;
                }
                entity.update(cx, |view, cx| view.handle_wheel(event, origin, scale, cx));
            }
        });
    }
}

impl IntoElement for TerminalElement {
    type Element = TerminalElement;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// Prepaint output: the frame layout plus the hitbox that scopes mouse
/// listeners and the cursor style to this element's bounds.
pub struct TerminalPrepaint {
    layout: TerminalLayout,
    hitbox: Hitbox,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: Size::full(),
            flex_shrink: 1.,
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let layout = self
            .terminal
            .update(cx, |view, cx| view.prepaint_layout(bounds, window, cx));
        // The focus handle attaches to this element's dispatch node so key
        // events only dispatch here while this terminal is focused; an
        // unfocused terminal never sees (or swallows) keys.
        let focus_handle = self.terminal.read(cx).focus_handle.clone();
        window.set_focus_handle(&focus_handle, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        TerminalPrepaint { layout, hitbox }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.register_input(bounds, &prepaint.hitbox, window, cx);
        let layout = &prepaint.layout;
        let origin = bounds.origin;
        let cell_width = layout.metrics.cell_width;
        let line_height = layout.metrics.line_height;
        let span_bounds = |row: u16, span_col: u16, span_len: u16| {
            let x = origin.x + cell_width * f32::from(span_col);
            let y = origin.y + line_height * f32::from(row);
            Bounds::new(
                point(x.floor(), y),
                size((cell_width * f32::from(span_len)).ceil(), line_height),
            )
        };

        let background_alpha = self.terminal.read(cx).settings.background_alpha;
        window.paint_quad(fill(
            bounds,
            Hsla {
                a: layout.background.a * background_alpha,
                ..layout.background
            },
        ));
        self.paint_background_image(bounds, layout.background, window, cx);
        let paint_images = |layer: VtImageLayer, window: &mut Window| {
            for image in layout.images.iter().filter(|image| image.layer == layer) {
                let shift = |rect: Bounds<Pixels>| Bounds::new(rect.origin + origin, rect.size);
                let _ = window.paint_image(
                    shift(image.dest),
                    shift(image.image_bounds),
                    Corners::default(),
                    image.image.clone(),
                    0,
                    false,
                );
            }
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            paint_images(VtImageLayer::BelowBackground, window);
            for (row, layout_row) in layout.rows.iter().enumerate() {
                for span in &layout_row.bg_spans {
                    window.paint_quad(fill(
                        span_bounds(row as u16, span.col, span.len),
                        span.color,
                    ));
                }
            }

            for (row, span) in &layout.selection_spans {
                window.paint_quad(fill(span_bounds(*row, span.col, span.len), span.color));
            }

            for (row, span) in &layout.search_spans {
                window.paint_quad(fill(span_bounds(*row, span.col, span.len), span.color));
            }

            paint_images(VtImageLayer::BelowText, window);

            for (row, layout_row) in layout.rows.iter().enumerate() {
                let y = origin.y + line_height * (row as f32);
                let scale = window.scale_factor();
                let snap = |value: Pixels| (value * scale).round() / scale;
                for (rect, color) in &layout_row.graphics {
                    let left = snap(origin.x + rect.origin.x);
                    let top = snap(y + rect.origin.y);
                    let right = snap(origin.x + rect.origin.x + rect.size.width);
                    let bottom = snap(y + rect.origin.y + rect.size.height);
                    window.paint_quad(fill(
                        Bounds::new(point(left, top), size(right - left, bottom - top)),
                        *color,
                    ));
                }
                for run in &layout_row.runs {
                    let run_origin = point(origin.x + cell_width * f32::from(run.col), y);
                    let _ = run.shaped.paint(
                        run_origin,
                        line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                for span in &layout_row.overline_spans {
                    let mut overline = span_bounds(row as u16, span.col, span.len);
                    overline.size.height = px(1.);
                    window.paint_quad(fill(overline, span.color));
                }
            }

            paint_images(VtImageLayer::AboveText, window);

            if let Some((row, span)) = &layout.link_underline {
                // Hover underline for the link under the pointer, painted
                // over the glyphs like overlines so it reads on any cell bg.
                let mut underline = span_bounds(*row, span.col, span.len);
                underline.origin.y = underline.origin.y + line_height - px(1.);
                underline.size.height = px(1.);
                window.paint_quad(fill(underline, span.color));
            }

            if let Some(marked) = &layout.marked_text {
                let marked_origin = point(
                    origin.x + cell_width * f32::from(marked.col),
                    origin.y + line_height * f32::from(marked.row),
                );
                window.paint_quad(fill(
                    Bounds::new(marked_origin, size(marked.shaped.width(), line_height)),
                    marked.background,
                ));
                let _ = marked.shaped.paint(
                    marked_origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if let Some(caret_x) = marked.caret_x {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(marked_origin.x + caret_x, marked_origin.y),
                            size(px(1.), line_height),
                        ),
                        marked.caret_color,
                    ));
                }
            }

            if let Some(cursor) = &layout.cursor {
                let cell_origin = point(
                    origin.x + cell_width * f32::from(cursor.col),
                    origin.y + line_height * f32::from(cursor.row),
                );
                let cursor_bounds = match cursor.shape {
                    TerminalCursorShape::Block => Bounds::new(
                        cell_origin,
                        size(cell_width * f32::from(cursor.width_cells), line_height),
                    ),
                    TerminalCursorShape::Bar => Bounds::new(cell_origin, size(px(2.), line_height)),
                    TerminalCursorShape::Underline => Bounds::new(
                        point(cell_origin.x, cell_origin.y + line_height - px(2.)),
                        size(cell_width * f32::from(cursor.width_cells), px(2.)),
                    ),
                };
                if cursor.hollow {
                    window.paint_quad(outline(cursor_bounds, cursor.color, BorderStyle::Solid));
                } else {
                    window.paint_quad(fill(cursor_bounds, cursor.color));
                }
                if let Some(overlay) = &cursor.overlay {
                    let _ =
                        overlay.paint(cell_origin, line_height, TextAlign::Left, None, window, cx);
                }
            }

            if let Some(scrollbar) = &layout.scrollbar {
                window.paint_quad(gpui::quad(
                    scrollbar.knob,
                    scrollbar.knob.size.width / 2.,
                    scrollbar.knob_color,
                    px(0.),
                    gpui::transparent_black(),
                    BorderStyle::Solid,
                ));
            }
        });
    }
}

fn base_font(config: &TerminalFontConfig, bold: bool, italic: bool) -> Font {
    let mut font = gpui::font(config.family.clone());
    font.weight = if bold {
        config.bold_weight
    } else {
        config.weight
    };
    font.style = if italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    font
}

fn compute_cell_metrics(config: &TerminalFontConfig, text_system: &TextSystem) -> CellMetrics {
    let font_id = text_system.resolve_font(&base_font(config, false, false));
    let cell_width = config.cell_width_adjustment.apply(
        text_system
            .advance(font_id, config.size, 'm')
            .expect("terminal font advance for 'm'")
            .width,
    );
    // Terminal cell height: natural font extent, matching how monospace
    // grids are conventionally sized. gpui font metrics follow the font-kit
    // sign convention where descent is negative (below baseline), so the
    // extent is ascent plus |descent|. JetBrains Mono has no line gap;
    // revisit with real font config sync in P1e.
    let ascent = text_system.ascent(font_id, config.size).as_f32();
    let descent = text_system.descent(font_id, config.size).as_f32();
    let line_height = config
        .cell_height_adjustment
        .apply(px(ascent + descent.abs()).ceil());
    CellMetrics {
        cell_width,
        line_height,
    }
}

fn rgb_to_hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: f32::from(rgb.r) / 255.,
        g: f32::from(rgb.g) / 255.,
        b: f32::from(rgb.b) / 255.,
        a: 1.,
    }
    .into()
}

fn blend_rgb(a: Rgb, b: Rgb, factor: f32) -> Rgb {
    let mix = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * factor).round() as u8
    };
    Rgb {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
    }
}

/// Regular files only, and bounded on both ends so a mistyped path pointing at
/// a device node, a huge file, or a decompression-bomb image cannot stall or
/// exhaust the app: the source read and the decoded pixel count are capped.
const TERMINAL_BACKGROUND_IMAGE_MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// 36 MP comfortably covers 8K wallpapers (7680x4320 ≈ 33 MP).
const TERMINAL_BACKGROUND_IMAGE_MAX_PIXELS: u64 = 36_000_000;

/// Background images, keyed by path. Paint never touches the filesystem: a
/// cache miss records `Loading`, kicks decode onto the background executor, and
/// paints nothing this frame; the completion writes `Ready`/`Failed` back and
/// refreshes windows so panes pick the texture up on the next frame. A path
/// that fails caches `Failed` so a bad path is not retried per frame.
enum TerminalBackgroundImageState {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

#[derive(Default)]
struct TerminalBackgroundImageCache {
    entries: HashMap<PathBuf, TerminalBackgroundImageState>,
}

impl Global for TerminalBackgroundImageCache {}

fn background_image_for_path(path: &Path, cx: &mut App) -> Option<Arc<RenderImage>> {
    match cx
        .try_global::<TerminalBackgroundImageCache>()
        .and_then(|cache| cache.entries.get(path))
    {
        Some(TerminalBackgroundImageState::Ready(image)) => return Some(image.clone()),
        Some(TerminalBackgroundImageState::Loading)
        | Some(TerminalBackgroundImageState::Failed) => return None,
        None => {}
    }

    cx.default_global::<TerminalBackgroundImageCache>()
        .entries
        .insert(path.to_path_buf(), TerminalBackgroundImageState::Loading);

    let owned_path = path.to_path_buf();
    let decode = cx.background_executor().spawn(async move {
        let decoded = decode_background_image(&owned_path);
        (owned_path, decoded)
    });
    cx.spawn(async move |cx| {
        let (path, decoded) = decode.await;
        cx.update(|cx| {
            let state = match decoded {
                Some(image) => TerminalBackgroundImageState::Ready(image),
                None => TerminalBackgroundImageState::Failed,
            };
            cx.default_global::<TerminalBackgroundImageCache>()
                .entries
                .insert(path, state);
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

fn decode_background_image(path: &Path) -> Option<Arc<RenderImage>> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > TERMINAL_BACKGROUND_IMAGE_MAX_SOURCE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    // Reject oversized images from the header alone, before full decode.
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if u64::from(width) * u64::from(height) > TERMINAL_BACKGROUND_IMAGE_MAX_PIXELS {
        return None;
    }
    let mut data = image::load_from_memory(&bytes).ok()?.into_rgba8();
    // gpui uploads sprite atlas tiles as BGRA.
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(data)])))
}

/// Where to draw the image inside `container`. Oversized results are expected for
/// `Cover`; the caller clips with a content mask.
fn background_image_bounds(
    container: Bounds<Pixels>,
    image_size: Size<DevicePixels>,
    fit: TerminalBackgroundImageFit,
    scale_factor: f32,
) -> Bounds<Pixels> {
    let scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let natural_width = image_size.width.0 as f32 / scale;
    let natural_height = image_size.height.0 as f32 / scale;
    if natural_width <= 0.0 || natural_height <= 0.0 {
        return container;
    }

    let container_width = f32::from(container.size.width);
    let container_height = f32::from(container.size.height);
    let (width, height) = match fit {
        TerminalBackgroundImageFit::Stretch => (container_width, container_height),
        TerminalBackgroundImageFit::Natural => (natural_width, natural_height),
        TerminalBackgroundImageFit::Contain | TerminalBackgroundImageFit::Cover => {
            let scale_x = container_width / natural_width;
            let scale_y = container_height / natural_height;
            let factor = if matches!(fit, TerminalBackgroundImageFit::Contain) {
                scale_x.min(scale_y)
            } else {
                scale_x.max(scale_y)
            };
            (natural_width * factor, natural_height * factor)
        }
    };

    Bounds::new(
        point(
            container.origin.x + px((container_width - width) / 2.0),
            container.origin.y + px((container_height - height) / 2.0),
        ),
        size(px(width), px(height)),
    )
}

/// Effective cell colors after defaults and attribute resolution: `inverse`
/// arrives un-applied from the snapshot and is swapped here; `faint` dims the
/// foreground toward the effective background. Returns `(fg, Option<bg>)`
/// where `None` bg means the element's default background quad shows through.
/// Bold cells take `bold-color` first, before inverse swaps them, as in Ghostty.
fn resolve_cell_colors(
    cell: &SnapshotCell,
    frame: &TerminalSnapshot,
    bold_color: Option<TerminalBoldColor>,
) -> (Rgb, Option<Rgb>) {
    let (mut fg, bg) = undimmed_cell_colors(cell, frame, bold_color);
    if cell.faint {
        fg = blend_rgb(fg, bg.unwrap_or(frame.background), 0.5);
    }
    (fg, bg)
}

/// `resolve_cell_colors` for a selected cell when a selection colour names a cell colour. Ghostty's
/// rule: a selection key that is not set is the other default colour of the terminal.
fn selected_cell_colors(
    cell: &SnapshotCell,
    frame: &TerminalSnapshot,
    settings: &TerminalViewSettings,
    bold_color: Option<TerminalBoldColor>,
) -> (Rgb, Rgb) {
    let resolve = |color: Option<TerminalConfiguredColor>, unset: Rgb| {
        color.map_or(unset, |color| color.resolve(Some(cell), frame, bold_color))
    };
    let mut fg = resolve(settings.selection_foreground, frame.background);
    let bg = resolve(settings.selection_background, frame.foreground);
    if cell.faint {
        fg = blend_rgb(fg, bg, 0.5);
    }
    (fg, bg)
}

/// `resolve_cell_colors` before `faint`.
fn undimmed_cell_colors(
    cell: &SnapshotCell,
    frame: &TerminalSnapshot,
    bold_color: Option<TerminalBoldColor>,
) -> (Rgb, Option<Rgb>) {
    let mut fg = match bold_color {
        Some(bold_color) if cell.bold => match (cell.fg_palette, cell.fg, bold_color) {
            (Some(index), _, _) if index < 8 => frame.palette[usize::from(index) + 8],
            (None, None, TerminalBoldColor::Rgb(color)) => color,
            (None, Some(rgb), TerminalBoldColor::Rgb(color)) if rgb == frame.foreground => color,
            (_, fg, _) => fg.unwrap_or(frame.foreground),
        },
        _ => cell.fg.unwrap_or(frame.foreground),
    };
    let mut bg = cell.bg;
    if cell.inverse {
        let inverted_bg = fg;
        fg = bg.unwrap_or(frame.background);
        bg = Some(inverted_bg);
    }
    (fg, bg)
}

/// How a cell's text is drawn: cells that agree on it and touch become one text run.
///
/// CDXC:Terminal 2026-12-26 WHY:
/// Small and `Copy` on purpose. A row used to build a whole `TextRun` for every cell just to compare it with the run before it, and a `TextRun` owns a `Font` (its name, features and fallbacks), so a full repaint cloned, compared and dropped one for each of its 10,000 cells. Now one is built per run.
#[derive(Clone, Copy, PartialEq)]
struct CellLook {
    fg: Rgb,
    weight: FontWeight,
    italic: bool,
    /// The colour, and whether it is wavy.
    underline: Option<(Rgb, bool)>,
    strikethrough: bool,
}

impl CellLook {
    fn of(cell: &SnapshotCell, fg: Rgb, config: &TerminalFontConfig) -> Self {
        let wavy = match cell.underline {
            CellUnderline::None => None,
            // gpui underlines are plain or wavy; Double/Dotted/Dashed render as
            // Single for now (P1e parity polish).
            CellUnderline::Curly => Some(true),
            CellUnderline::Single
            | CellUnderline::Double
            | CellUnderline::Dotted
            | CellUnderline::Dashed => Some(false),
        };
        Self {
            fg,
            weight: if cell.bold {
                config.bold_weight
            } else {
                config.weight
            },
            italic: cell.italic,
            underline: wavy.map(|wavy| (cell.underline_color.unwrap_or(fg), wavy)),
            strikethrough: cell.strikethrough,
        }
    }

    fn text_run(self, len: usize, config: &TerminalFontConfig) -> TextRun {
        let color = rgb_to_hsla(self.fg);
        let mut font = base_font(config, false, self.italic);
        font.weight = self.weight;
        TextRun {
            len,
            font,
            color,
            // Backgrounds paint as merged quads, not text decorations.
            background_color: None,
            underline: self.underline.map(|(color, wavy)| GpuiUnderlineStyle {
                thickness: px(1.),
                color: Some(rgb_to_hsla(color)),
                wavy,
            }),
            strikethrough: self.strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        }
    }
}

/// Whether a cell contributes no glyphs or text decorations. Its background
/// still paints via bg spans.
fn cell_is_blank(cell: &SnapshotCell) -> bool {
    cell.invisible
        || (cell.base == ' '
            && cell.combining.is_none()
            && cell.underline == CellUnderline::None
            && !cell.strikethrough)
}

/// `last` is the colour of the last span, so that only a new one is converted.
fn push_span(spans: &mut Vec<CellSpan>, last: &mut Option<Rgb>, col: u16, color: Rgb) {
    if *last == Some(color)
        && let Some(span) = spans.last_mut()
        && span.col + span.len == col
    {
        span.len += 1;
        return;
    }
    *last = Some(color);
    spans.push(CellSpan {
        col,
        len: 1,
        color: rgb_to_hsla(color),
    });
}

/// CDXC:Terminal 2026-09-28 WHY:
/// Font bearings and line spacing leave seams between terminal block glyphs and straight borders. Draw their geometry against the cell edges on desktop and web, snapping shared edges to the same device pixel.
fn push_cell_graphics(
    ch: char,
    col: u16,
    color: Rgb,
    metrics: CellMetrics,
    graphics: &mut Vec<(Bounds<Pixels>, Hsla)>,
) -> bool {
    // Box drawing and block elements; everything else leaves here.
    if !matches!(ch, '\u{2500}'..='\u{259f}') {
        return false;
    }
    let color = rgb_to_hsla(color);
    let mut rect = |x: f32, y: f32, width: f32, height: f32| {
        graphics.push((
            Bounds::new(
                point(
                    metrics.cell_width * (f32::from(col) + x),
                    metrics.line_height * y,
                ),
                size(metrics.cell_width * width, metrics.line_height * height),
            ),
            color,
        ));
    };
    match ch {
        '▀' => rect(0., 0., 1., 0.5),
        '▁'..='█' => {
            let height = (ch as u32 - 0x2580) as f32 / 8.;
            rect(0., 1. - height, 1., height);
        }
        '▉'..='▏' => rect(0., 0., (0x2590 - ch as u32) as f32 / 8., 1.),
        '▐' => rect(0.5, 0., 0.5, 1.),
        '▔' => rect(0., 0., 1., 0.125),
        '▕' => rect(0.875, 0., 0.125, 1.),
        '▖'..='▟' => {
            let quadrants = match ch {
                '▖' => 0b0100,
                '▗' => 0b1000,
                '▘' => 0b0001,
                '▙' => 0b1101,
                '▚' => 0b1001,
                '▛' => 0b0111,
                '▜' => 0b1011,
                '▝' => 0b0010,
                '▞' => 0b0110,
                '▟' => 0b1110,
                _ => unreachable!(),
            };
            for index in 0..4 {
                if quadrants & (1 << index) != 0 {
                    rect((index % 2) as f32 * 0.5, (index / 2) as f32 * 0.5, 0.5, 0.5);
                }
            }
        }
        '─' | '━' | '│' | '┃' | '╴'..='╻' => {
            let heavy = matches!(ch, '━' | '┃' | '╸'..='╻');
            let vertical = matches!(ch, '│' | '┃' | '╵' | '╷' | '╹' | '╻');
            let thickness = if heavy { 2. } else { 1. };
            let width = thickness / f32::from(metrics.cell_width);
            let height = thickness / f32::from(metrics.line_height);
            let start = if matches!(ch, '╶' | '╷' | '╺' | '╻') {
                0.5
            } else {
                0.
            };
            let length = if matches!(ch, '╴'..='╻') { 0.5 } else { 1. };
            if vertical {
                rect((1. - width) / 2., start, width, length);
            } else {
                rect(start, (1. - height) / 2., length, height);
            }
        }
        _ => return false,
    }
    true
}

/// Shape one row into cached layout: merged background/overline spans plus
/// batched same-style text runs with forced cell advance.
/// The columns of each row that Broadcast mode masks, for the rows about to be laid out.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY:
/// Terminals are masked where a row is laid out, keeping every cell: each masked character is drawn as `•` in its own cell with its own colours, so the cursor, selection, copy (which reads the terminal, not the layout) and the boxes agent screens draw stay where they are. Soft-wrapped rows are joined into one line before matching, so a key split over two rows is still caught; when any row of a line must be laid out again, the whole line is, since a mask can reach across its rows. Only rows already being laid out are scanned, so an unchanged screen costs nothing more.
/// SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector, `MaskStyle::Cells`), apps/desktop/src/app/screenshot_mode.rs.
fn broadcast_row_masks(
    frame: &TerminalSnapshot,
    row_cache: &mut [Option<Arc<RowLayout>>],
    key_block_rows: &mut Vec<bool>,
) -> Vec<Vec<std::ops::Range<u16>>> {
    let rows = &frame.rows;
    // No row to lay out: nothing changed, so no row went in or out of a key block either.
    if key_block_rows.len() == rows.len() && row_cache.iter().all(Option::is_some) {
        return Vec::new();
    }
    // A private key printed with hard newlines (`cat id_rsa`): the rows between its BEGIN and END
    // lines are masked whole, as the detector only sees one line at a time and a short last line
    // looks like nothing. A row that goes in or out of such a block is laid out again.
    let mut inside = false;
    let in_block: Vec<bool> = rows
        .iter()
        .map(|row| {
            let end = row_contains(row, "-----END");
            if row_contains(row, "PRIVATE KEY-----") && row_contains(row, "BEGIN") {
                // A block on one line is the detector's; only an open header starts one here.
                inside = !end;
                return false;
            }
            // Only base64 body lines are the key: any other line (the END line, code or prose that
            // names the markers) ends the block, so it can't blank the rest of the screen. An
            // encrypted key's `Proc-Type:` and `DEK-Info:` lines and the blank line after them
            // keep it open (the header lines masked too).
            if !inside || end {
                inside = false;
                return false;
            }
            if row_is_blank(row) {
                return false;
            }
            let header = row_contains(row, "Proc-Type:") || row_contains(row, "DEK-Info:");
            inside = header || row_is_base64(row);
            inside
        })
        .collect();
    if *key_block_rows != in_block {
        for (index, (now, was)) in in_block
            .iter()
            .zip(key_block_rows.iter().chain(std::iter::repeat(&false)))
            .enumerate()
        {
            if now != was {
                row_cache[index] = None;
            }
        }
        *key_block_rows = in_block.clone();
    }
    // Nothing to lay out: no masks needed (the caller asks only for rows it lays out).
    if row_cache.iter().all(Option::is_some) {
        return Vec::new();
    }
    let mut masks = vec![Vec::new(); rows.len()];
    for (index, row) in rows.iter().enumerate() {
        if in_block[index] && row_cache[index].is_none() {
            masks[index].push(0..row.cells.len() as u16);
        }
    }
    let mut start = 0;
    while start < rows.len() {
        let mut end = start;
        while end + 1 < rows.len() && rows[end].wraps {
            end += 1;
        }
        if row_cache[start..=end].iter().any(Option::is_none) {
            // The line's text, with where each character sits: (byte offset, row, column, cells).
            let mut text = String::new();
            let mut places: Vec<(usize, usize, u16, u16, char)> = Vec::new();
            for (row_index, row) in rows.iter().enumerate().take(end + 1).skip(start) {
                for (col, cell) in row.cells.iter().enumerate() {
                    let cells = match cell.width {
                        VtCellWide::SpacerTail | VtCellWide::SpacerHead => continue,
                        VtCellWide::Wide => 2,
                        VtCellWide::Narrow => 1,
                    };
                    let base = if cell.invisible { ' ' } else { cell.base };
                    places.push((text.len(), row_index, col as u16, cells, base));
                    text.push(base);
                    if let Some(combining) = &cell.combining {
                        text.push_str(combining);
                    }
                }
            }
            for span in ghostex_gx_chat_core::screen_mask::screen_spans(&text) {
                use ghostex_gx_chat_core::screen_mask::MaskKind;
                let from = span.start + span.keep;
                // An address keeps its `@`, dots and colons, as the labels' masks do.
                let structural = matches!(
                    span.kind,
                    MaskKind::Email | MaskKind::Target | MaskKind::Ipv4 | MaskKind::Ipv6
                );
                for &(offset, row_index, col, cells, base) in &places {
                    if structural && matches!(base, '@' | '.' | ':') {
                        continue;
                    }
                    if offset >= from && offset < span.end {
                        let row_masks: &mut Vec<std::ops::Range<u16>> = &mut masks[row_index];
                        match row_masks.last_mut() {
                            Some(last) if last.end == col => last.end = col + cells,
                            _ => row_masks.push(col..col + cells),
                        }
                    }
                }
            }
            row_cache[start..=end].fill(None);
        }
        start = end + 1;
    }
    masks
}

/// Whether `row` holds nothing but spaces.
fn row_is_blank(row: &SnapshotRow) -> bool {
    row.cells.iter().all(|cell| matches!(cell.base, ' ' | '\0'))
}

/// Whether `row` reads as a line of a PEM block's body: base64 characters only, and some.
fn row_is_base64(row: &SnapshotRow) -> bool {
    let mut any = false;
    for cell in &row.cells {
        match cell.base {
            ' ' => {}
            c if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') => any = true,
            _ => return false,
        }
    }
    any
}

/// Whether `row`'s characters hold `needle` (ASCII), without building the row's text.
fn row_contains(row: &SnapshotRow, needle: &str) -> bool {
    let needle = needle.as_bytes();
    let cells = &row.cells;
    'start: for start in 0..cells.len() {
        let (mut at, mut matched) = (start, 0);
        while matched < needle.len() {
            let Some(cell) = cells.get(at) else {
                continue 'start;
            };
            at += 1;
            if matches!(cell.width, VtCellWide::SpacerTail | VtCellWide::SpacerHead) {
                continue;
            }
            if cell.base as u32 != u32::from(needle[matched]) {
                continue 'start;
            }
            matched += 1;
        }
        return true;
    }
    false
}

fn build_row_layout(
    row: &SnapshotRow,
    frame: &TerminalSnapshot,
    config: &TerminalFontConfig,
    metrics: CellMetrics,
    masked: Option<&[std::ops::Range<u16>]>,
    selected: Option<(Range<u16>, &TerminalViewSettings)>,
    window: &mut Window,
) -> RowLayout {
    let mut bg_spans: Vec<CellSpan> = Vec::new();
    let mut overline_spans: Vec<CellSpan> = Vec::new();
    let mut runs: Vec<PositionedRun> = Vec::new();
    let mut graphics = Vec::new();
    let (mut last_bg, mut last_overline) = (None, None);

    let mut batch_col: u16 = 0;
    let mut batch_cells: u16 = 0;
    let mut batch_text = String::new();
    let mut batch_look: Option<CellLook> = None;

    // Shapes the batched cells, if any, and empties the batch.
    let flush = |look: Option<CellLook>,
                 text: &mut String,
                 col: u16,
                 force_width: Option<Pixels>,
                 runs: &mut Vec<PositionedRun>,
                 window: &mut Window| {
        let Some(look) = look else {
            return;
        };
        let shaped = window.text_system().shape_line(
            SharedString::new(text.as_str()),
            config.size,
            &[look.text_run(text.len(), config)],
            force_width,
        );
        text.clear();
        runs.push(PositionedRun { col, shaped });
    };

    for (col, cell) in row.cells.iter().enumerate() {
        let col = col as u16;
        let (fg, bg) = match &selected {
            Some((cols, settings)) if cols.contains(&col) => {
                let (fg, bg) = selected_cell_colors(cell, frame, settings, config.bold_color);
                (fg, Some(bg))
            }
            _ => resolve_cell_colors(cell, frame, config.bold_color),
        };

        // Spacer cells carry the wide char's style: include their background
        // so wide-cell backgrounds cover both columns, but never their text.
        if let Some(bg) = bg {
            push_span(&mut bg_spans, &mut last_bg, col, bg);
        }
        if cell.overline {
            push_span(&mut overline_spans, &mut last_overline, col, fg);
        }
        match cell.width {
            VtCellWide::SpacerTail | VtCellWide::SpacerHead => continue,
            VtCellWide::Narrow | VtCellWide::Wide => {}
        }
        if cell_is_blank(cell) {
            continue;
        }
        let mut look = CellLook::of(cell, fg, config);
        // Broadcast mode: a masked cell draws one bullet per cell it covers (`broadcast_row_masks`).
        let masked = masked.is_some_and(|masked| masked.iter().any(|range| range.contains(&col)));
        if masked {
            look.underline = None;
            look.strikethrough = false;
        } else if cell.width == VtCellWide::Narrow
            && cell.combining.is_none()
            && look.underline.is_none()
            && !look.strikethrough
            && push_cell_graphics(cell.base, col, fg, metrics, &mut graphics)
        {
            continue;
        }

        // Wide glyphs take two columns; forced single-cell advance would
        // misplace anything batched after them, so they run alone.
        let alone = cell.width == VtCellWide::Wide && !masked;
        if alone || batch_look != Some(look) || batch_col + batch_cells != col {
            flush(
                batch_look.take(),
                &mut batch_text,
                batch_col,
                Some(metrics.cell_width),
                &mut runs,
                window,
            );
            batch_col = col;
            batch_cells = 0;
        }
        if masked {
            let cells: u16 = if cell.width == VtCellWide::Wide { 2 } else { 1 };
            for _ in 0..cells {
                batch_text.push('•');
            }
            batch_cells += cells;
        } else {
            batch_text.push(cell.base);
            if let Some(combining) = &cell.combining {
                batch_text.push_str(combining);
            }
            batch_cells += 1;
        }
        if alone {
            flush(Some(look), &mut batch_text, col, None, &mut runs, window);
        } else {
            batch_look = Some(look);
        }
    }
    flush(
        batch_look,
        &mut batch_text,
        batch_col,
        Some(metrics.cell_width),
        &mut runs,
        window,
    );

    RowLayout {
        bg_spans,
        overline_spans,
        runs,
        graphics,
    }
}

/// Alt+F4. A program in the terminal never gets it, as in Windows' own terminal, and a web page
/// drawn in the window (page_keys.rs) doesn't either, as in a browser.
pub(crate) fn closes_window_on_windows(keystroke: &Keystroke) -> bool {
    cfg!(target_os = "windows")
        && keystroke.key == "f4"
        && keystroke.modifiers.alt
        && keystroke.modifiers.number_of_modifiers() == 1
}

/// CDXC:Terminal 2026-09-11 WHY:
/// Ghostty's macOS Option+Left/Right bindings send ESC-b/f independently of `macos-option-as-alt`; libghostty-vt only encodes keys and does not apply those bindings.
/// Passing these arrows to the encoder instead produces modified-arrow sequences that shell prompts can leave behind as literal D/C characters.
fn terminal_word_navigation_input(keystroke: &Keystroke) -> Option<&'static [u8]> {
    let modifiers = &keystroke.modifiers;
    if !uses_macos_text_editing()
        || !modifiers.alt
        || modifiers.shift
        || modifiers.control
        || modifiers.platform
        || modifiers.function
    {
        return None;
    }
    match keystroke.key.as_str() {
        "left" => Some(b"\x1bb"),
        "right" => Some(b"\x1bf"),
        _ => None,
    }
}

/// CDXC:Terminal 2026-10-16 DECISION:
/// The user: "in our ghostty in this app Cmd + Backspace is not deleting whole row while in normal ghostty app it does". Ghostty's macOS default keybinds send Cmd+Left as Ctrl-A, Cmd+Right as Ctrl-E and Cmd+Backspace as Ctrl-U; libghostty-vt only encodes keys and does not apply keybinds, so the pane sends them itself. Ghostty binds none of these on Linux or Windows.
fn terminal_line_editing_input(keystroke: &Keystroke) -> Option<&'static [u8]> {
    let modifiers = &keystroke.modifiers;
    if !uses_macos_text_editing()
        || !modifiers.platform
        || modifiers.shift
        || modifiers.control
        || modifiers.alt
        || modifiers.function
    {
        return None;
    }
    match keystroke.key.as_str() {
        "left" => Some(b"\x01"),
        "right" => Some(b"\x05"),
        "backspace" => Some(b"\x15"),
        _ => None,
    }
}

/// Whether text editing keys follow the Mac table (Cmd+Backspace, Cmd+Left/Right, Option word moves): the terminal's Ghostty keybinds, the text inputs' key table (`gpui_component::input::MacTextKeys`) and the chat composer's line commands.
///
/// CDXC:Terminal 2026-10-16 WHY:
/// Ghostty's natural text editing keybinds are macOS-only. The browser build is compiled for wasm32, so it asks the browser whether the keyboard in use is a Mac's (the same test gpui's web platform uses to map Cmd).
#[cfg(not(ghostex_web))]
pub(crate) fn uses_macos_text_editing() -> bool {
    cfg!(all(target_os = "macos", not(ghostex_web)))
}

#[cfg(ghostex_web)]
pub(crate) fn uses_macos_text_editing() -> bool {
    thread_local! {
        static IS_MAC: bool = web_sys::window().is_some_and(|window| {
            let navigator = window.navigator();
            #[allow(deprecated)]
            let platform = navigator.platform().unwrap_or_default();
            platform.contains("Mac") || navigator.user_agent().unwrap_or_default().contains("Mac")
        });
    }
    IS_MAC.with(|is_mac| *is_mac)
}

/// gpui modifiers -> vt modifier bitmask (sides unavailable from gpui).
fn vt_mods(modifiers: &Modifiers) -> VtMods {
    let mut mods: VtMods = 0;
    if modifiers.shift {
        mods |= ffi::GHOSTTY_MODS_SHIFT;
    }
    if modifiers.control {
        mods |= ffi::GHOSTTY_MODS_CTRL;
    }
    if modifiers.alt {
        mods |= ffi::GHOSTTY_MODS_ALT;
    }
    if modifiers.platform {
        mods |= ffi::GHOSTTY_MODS_SUPER;
    }
    mods
}

/*
CDXC DECISION:Terminal 2026-11-02:
The user: "I should be able to do caps lock, type, and see everything all
caps on macOS, Linux, and Windows in terminals." The typed text is the
platform's own `key_char`, which carries Caps Lock on every desktop platform
(GPUI's macOS key parsing now passes alphaLock to UCKeyTranslate; Windows'
ToUnicode and Linux's xkb state already did). So Caps Lock+letter types the
capital, Shift+letter with Caps Lock follows the OS (lowercase on Windows and
Linux, still uppercase on macOS, like Terminal.app and Ghostty), and digits
and symbols are unchanged. Caps Lock also reaches libghostty as a lock
modifier, as Ghostty's own macOS surface sends it: the encoder strips lock
modifiers before matching Ctrl/Alt sequences, so Ctrl-C and the app's
shortcuts behave the same with Caps Lock on, and kitty's report-all mode can
tell `A` from Caps Lock apart from Shift+`a`.
*/
/// The key press libghostty encodes for a keystroke the terminal did not
/// handle itself: the physical key, the platform's typed text, and the
/// modifiers with Caps Lock.
fn terminal_key_press_input(
    keystroke: &Keystroke,
    caps_lock: bool,
    option_as_alt_translation: bool,
    action: VtKeyAction,
    composing: bool,
) -> VtKeyInput<'_> {
    let (key, unshifted_codepoint) = keystroke_vt_key(keystroke);
    let utf8 = if option_as_alt_translation {
        keystroke_option_as_alt_text(keystroke)
    } else {
        keystroke_text(keystroke)
    };
    let mods = vt_key_mods(&keystroke.modifiers, caps_lock);
    VtKeyInput {
        action,
        key,
        mods,
        // GPUI's key_char has already folded shift/option/caps lock into
        // produced text. When Option acts as Alt, use GPUI's documented
        // physical layout key instead and leave every modifier unconsumed
        // so libghostty performs the configured Alt/Shift encoding itself.
        consumed_mods: vt_consumed_mods(mods, utf8.is_some(), option_as_alt_translation),
        utf8,
        unshifted_codepoint,
        composing,
    }
}

/// The press of a text key whose text AppKit committed (macOS): the key's
/// own physical key and modifiers, with the committed text as its `utf8`, as
/// Ghostty's macOS view encodes `interpretKeyEvents` text with its key.
fn terminal_key_text_input<'a>(
    keystroke: &Keystroke,
    caps_lock: bool,
    text: &'a str,
) -> VtKeyInput<'a> {
    let (key, unshifted_codepoint) = keystroke_vt_key(keystroke);
    let mods = vt_key_mods(&keystroke.modifiers, caps_lock);
    VtKeyInput {
        action: VtKeyAction::Press,
        key,
        mods,
        consumed_mods: vt_consumed_mods(mods, true, false),
        utf8: Some(text),
        unshifted_codepoint,
        composing: false,
    }
}

/// Modifiers for a key event, including the Caps Lock state that GPUI keeps
/// on the window rather than on `Modifiers`.
fn vt_key_mods(modifiers: &Modifiers, caps_lock: bool) -> VtMods {
    let mut mods = vt_mods(modifiers);
    if caps_lock {
        mods |= ffi::GHOSTTY_MODS_CAPS_LOCK;
    }
    mods
}

/// Modifiers the platform already applied to produce `utf8` (Shift in `A`,
/// Option in `ß`, Caps Lock in `A`), mirroring Ghostty's macOS
/// `translationMods - [ctrl, super]`. Control and Command never are.
fn vt_consumed_mods(mods: VtMods, has_text: bool, option_as_alt_translation: bool) -> VtMods {
    if has_text && !option_as_alt_translation {
        mods & (ffi::GHOSTTY_MODS_SHIFT | ffi::GHOSTTY_MODS_ALT | ffi::GHOSTTY_MODS_CAPS_LOCK)
    } else {
        0
    }
}

fn vt_mouse_button(button: MouseButton) -> Option<VtMouseButton> {
    match button {
        MouseButton::Left => Some(VtMouseButton::Left),
        MouseButton::Right => Some(VtMouseButton::Right),
        MouseButton::Middle => Some(VtMouseButton::Middle),
        _ => None,
    }
}

/// gpui keystroke -> vt physical key + unshifted codepoint. gpui reports
/// layout-resolved key names (letters already unshifted; shifted symbols
/// arrive shifted, a known encoding approximation), so single characters
/// map by identity and named keys by table. Unknown keys stay Unidentified
/// and encode through their codepoint/text.
fn keystroke_vt_key(keystroke: &Keystroke) -> (VtKey, u32) {
    let key = keystroke.key.as_str();
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let vt = match c.to_ascii_lowercase() {
            'a' => VtKey::A,
            'b' => VtKey::B,
            'c' => VtKey::C,
            'd' => VtKey::D,
            'e' => VtKey::E,
            'f' => VtKey::F,
            'g' => VtKey::G,
            'h' => VtKey::H,
            'i' => VtKey::I,
            'j' => VtKey::J,
            'k' => VtKey::K,
            'l' => VtKey::L,
            'm' => VtKey::M,
            'n' => VtKey::N,
            'o' => VtKey::O,
            'p' => VtKey::P,
            'q' => VtKey::Q,
            'r' => VtKey::R,
            's' => VtKey::S,
            't' => VtKey::T,
            'u' => VtKey::U,
            'v' => VtKey::V,
            'w' => VtKey::W,
            'x' => VtKey::X,
            'y' => VtKey::Y,
            'z' => VtKey::Z,
            '0' => VtKey::Digit0,
            '1' => VtKey::Digit1,
            '2' => VtKey::Digit2,
            '3' => VtKey::Digit3,
            '4' => VtKey::Digit4,
            '5' => VtKey::Digit5,
            '6' => VtKey::Digit6,
            '7' => VtKey::Digit7,
            '8' => VtKey::Digit8,
            '9' => VtKey::Digit9,
            '`' => VtKey::Backquote,
            '\\' => VtKey::Backslash,
            '[' => VtKey::BracketLeft,
            ']' => VtKey::BracketRight,
            ',' => VtKey::Comma,
            '=' => VtKey::Equal,
            '-' => VtKey::Minus,
            '.' => VtKey::Period,
            '\'' => VtKey::Quote,
            ';' => VtKey::Semicolon,
            '/' => VtKey::Slash,
            _ => VtKey::Unidentified,
        };
        return (vt, c as u32);
    }
    let vt = match key {
        "space" => VtKey::Space,
        "tab" => VtKey::Tab,
        "enter" => VtKey::Enter,
        "backspace" => VtKey::Backspace,
        "escape" => VtKey::Escape,
        "up" => VtKey::ArrowUp,
        "down" => VtKey::ArrowDown,
        "left" => VtKey::ArrowLeft,
        "right" => VtKey::ArrowRight,
        "pageup" => VtKey::PageUp,
        "pagedown" => VtKey::PageDown,
        "home" => VtKey::Home,
        "end" => VtKey::End,
        "delete" => VtKey::Delete,
        "insert" => VtKey::Insert,
        "f1" => VtKey::F1,
        "f2" => VtKey::F2,
        "f3" => VtKey::F3,
        "f4" => VtKey::F4,
        "f5" => VtKey::F5,
        "f6" => VtKey::F6,
        "f7" => VtKey::F7,
        "f8" => VtKey::F8,
        "f9" => VtKey::F9,
        "f10" => VtKey::F10,
        "f11" => VtKey::F11,
        "f12" => VtKey::F12,
        "f13" => VtKey::F13,
        "f14" => VtKey::F14,
        "f15" => VtKey::F15,
        "f16" => VtKey::F16,
        "f17" => VtKey::F17,
        "f18" => VtKey::F18,
        "f19" => VtKey::F19,
        "f20" => VtKey::F20,
        "f21" => VtKey::F21,
        "f22" => VtKey::F22,
        "f23" => VtKey::F23,
        "f24" => VtKey::F24,
        "f25" => VtKey::F25,
        _ => VtKey::Unidentified,
    };
    let codepoint = if vt == VtKey::Space {
        u32::from(' ')
    } else {
        0
    };
    (vt, codepoint)
}

/// Text the key would insert, filtered per the encoder contract: no empty
/// strings (dead keys mid-composition), no C0 controls (enter/tab arrive as
/// "\n"/"\t"), and no macOS PUA function-key codes.
fn keystroke_text(keystroke: &Keystroke) -> Option<&str> {
    terminal_key_text(keystroke.key_char.as_deref()?)
}

/// With macos-option-as-alt enabled, GPUI's `key_char` is the Option-produced
/// symbol (Option+, -> ≤), while `key` is explicitly the character printed on
/// the physical layout key (","). Ghostty needs the latter plus an unconsumed
/// Alt modifier so its own encoder can produce the terminal escape sequence.
fn keystroke_option_as_alt_text(keystroke: &Keystroke) -> Option<&str> {
    let key = keystroke.key.as_str();
    (key.chars().count() == 1)
        .then(|| terminal_key_text(key))
        .flatten()
}

fn terminal_key_text(text: &str) -> Option<&str> {
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() || ('\u{F700}'..='\u{F8FF}').contains(&c))
    {
        return None;
    }
    Some(text)
}

fn single_scalar_codepoint(text: Option<&str>) -> Option<u32> {
    let mut scalars = text?.chars();
    let scalar = scalars.next()?;
    scalars.next().is_none().then_some(scalar as u32)
}

/// Cell-granularity drag: the anchor cell always stays selected; the end
/// column is exclusive. Rectangular (alt+drag) selections normalize to
/// top-left/bottom-right here because their per-row column range is the
/// same on every row, unlike the linear walk order.
fn cell_selection(anchor: (u64, u16), cell: (u64, u16), rectangular: bool) -> TerminalSelection {
    if rectangular {
        return TerminalSelection {
            start_row: anchor.0.min(cell.0),
            start_col: anchor.1.min(cell.1),
            end_row: anchor.0.max(cell.0),
            end_col: anchor.1.max(cell.1) + 1,
            rectangular: true,
        };
    }
    if cell >= anchor {
        TerminalSelection {
            start_row: anchor.0,
            start_col: anchor.1,
            end_row: cell.0,
            end_col: cell.1 + 1,
            rectangular,
        }
    } else {
        TerminalSelection {
            start_row: cell.0,
            start_col: cell.1,
            end_row: anchor.0,
            end_col: anchor.1 + 1,
            rectangular,
        }
    }
}

/// Word-granularity drag: the union of the words under the anchor and the
/// current cell.
fn word_selection(
    frame: &TerminalSnapshot,
    viewport_offset: u64,
    anchor: (u64, u16),
    cell: (u64, u16),
    word_chars: &str,
) -> TerminalSelection {
    let anchor_viewport_row = anchor.0.saturating_sub(viewport_offset) as u16;
    let cell_viewport_row = cell.0.saturating_sub(viewport_offset) as u16;
    let (anchor_start, anchor_end) = word_bounds(frame, anchor_viewport_row, anchor.1, word_chars);
    let (cell_start, cell_end) = word_bounds(frame, cell_viewport_row, cell.1, word_chars);
    if (cell.0, cell_start) >= (anchor.0, anchor_start) {
        TerminalSelection {
            start_row: anchor.0,
            start_col: anchor_start,
            end_row: cell.0,
            end_col: cell_end,
            rectangular: false,
        }
    } else {
        TerminalSelection {
            start_row: cell.0,
            start_col: cell_start,
            end_row: anchor.0,
            end_col: anchor_end,
            rectangular: false,
        }
    }
}

/// Line-granularity drag: whole rows between the anchor and current row.
fn line_selection(cols: u16, row_a: u64, row_b: u64) -> TerminalSelection {
    TerminalSelection {
        start_row: row_a.min(row_b),
        start_col: 0,
        end_row: row_a.max(row_b),
        end_col: cols,
        rectangular: false,
    }
}

/// A row's text plus a per-byte column map: `columns[i]` is the grid column
/// of the cell that produced byte `i`. Spacer cells contribute no bytes.
fn row_text_with_columns(row: &SnapshotRow) -> (String, Vec<u16>) {
    let mut text = String::new();
    let mut columns: Vec<u16> = Vec::new();
    for (col, cell) in row.cells.iter().enumerate() {
        match cell.width {
            VtCellWide::SpacerTail | VtCellWide::SpacerHead => continue,
            VtCellWide::Narrow | VtCellWide::Wide => {}
        }
        let before = text.len();
        text.push(cell.base);
        if let Some(combining) = &cell.combining {
            text.push_str(combining);
        }
        columns.resize(text.len(), 0);
        for slot in &mut columns[before..] {
            *slot = col as u16;
        }
    }
    (text, columns)
}

fn terminal_text_row_with_columns(row: &TerminalTextRow) -> (String, Vec<u16>) {
    let mut text = String::new();
    let mut columns = Vec::new();
    for cell in &row.cells {
        text.push_str(&cell.text);
        columns.resize(text.len(), cell.column);
    }
    (text, columns)
}

/// URL schemes recognized by the plain-text row scan. Deliberately narrow:
/// this approximates ghostty's regex link detection for the common cases
/// without inheriting its full pattern set.
const ROW_SCAN_URL_SCHEMES: &[&str] = &["https://", "http://", "file://"];

/// Trailing characters that read as prose punctuation, not URL content.
const ROW_SCAN_URL_TRAILING: &[char] = &['.', ',', ';', ':', '!', '?', '"', '\'', '>', ')'];

/// Find a URL in the row text whose cells cover `hover_col`. Returns the
/// URL string and the grid column range it occupies.
fn scan_row_url(text: &str, columns: &[u16], hover_col: u16) -> Option<(String, Range<u16>)> {
    for scheme in ROW_SCAN_URL_SCHEMES {
        let mut from = 0;
        while let Some(found) = text[from..].find(scheme) {
            let start = from + found;
            let tail = &text[start..];
            let mut len = tail
                .find(|c: char| c.is_whitespace() || c == '<' || c == '"' || c == '\'')
                .unwrap_or(tail.len());
            // Trim prose punctuation so "see https://x.dev." opens x.dev.
            while len > 0 {
                let last = tail[..len].chars().next_back().unwrap();
                if ROW_SCAN_URL_TRAILING.contains(&last)
                    && !(last == ')'
                        && tail[..len].matches('(').count() >= tail[..len].matches(')').count())
                {
                    len -= last.len_utf8();
                } else {
                    break;
                }
            }
            if len <= scheme.len() {
                from = start + scheme.len();
                continue;
            }
            let end = start + len;
            let start_col = columns.get(start).copied()?;
            let end_col = columns.get(end - 1).copied()? + 1;
            if (start_col..end_col).contains(&hover_col) {
                return Some((text[start..end].to_string(), start_col..end_col));
            }
            from = end;
        }
    }
    None
}

/// Characters that may appear inside a scanned file path. Approximates
/// ghostty's path character class minus prose punctuation (commas,
/// quotes, brackets) that usually delimits paths in terminal output.
/// Backslash is the Windows separator (`C:\Users\...`).
fn is_row_scan_path_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '_' | '-' | '.' | '/' | '\\' | '~' | ':' | '@' | '#' | '$' | '%' | '+' | '='
        )
}

/// `C:\...` or `C:/...` with something after the separator.
fn is_row_scan_windows_drive_path(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

/// Find a file path covering `hover_col` in the row text, approximating
/// ghostty's path regex for the common cases: absolute (`/`), Windows drive
/// (`C:\`, `C:/`), dot-relative (`./`, `../`, `.\`, `..\`), home (`~/`),
/// `$VAR/`, and bare relative paths containing
/// a dot (`src/config/url.zig`). Returns the path text and the grid column
/// range it occupies.
fn scan_row_file_path(text: &str, columns: &[u16], hover_col: u16) -> Option<(String, Range<u16>)> {
    let (hover_byte, hover_char) = text
        .char_indices()
        .find(|(index, _)| columns.get(*index).copied() == Some(hover_col))?;
    if !is_row_scan_path_char(hover_char) {
        return None;
    }
    let start = text[..hover_byte]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_row_scan_path_char(*c))
        .last()
        .map(|(index, _)| index)
        .unwrap_or(hover_byte);
    let mut end = text[hover_byte..]
        .char_indices()
        .take_while(|(_, c)| is_row_scan_path_char(*c))
        .last()
        .map(|(index, c)| hover_byte + index + c.len_utf8())
        .unwrap_or(hover_byte);
    // Trim trailing prose punctuation ("edit src/main.rs.") the way the
    // URL scan does; a trailing colon is a suffix separator, not path.
    while end > start {
        let last = text[start..end].chars().next_back().unwrap();
        if matches!(last, '.' | ',' | ':' | ';' | '!' | '?') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    if end <= start {
        return None;
    }
    let token = &text[start..end];
    let looks_like_path = if is_row_scan_windows_drive_path(token) {
        true
    } else if let Some(rest) = token.strip_prefix('/') {
        // Absolute path; a second leading slash reads as a comment.
        !rest.is_empty() && !rest.starts_with('/')
    } else if let Some(rest) = token
        .strip_prefix("./")
        .or_else(|| token.strip_prefix("../"))
        .or_else(|| token.strip_prefix("~/"))
        .or_else(|| token.strip_prefix(".\\"))
        .or_else(|| token.strip_prefix("..\\"))
    {
        !rest.is_empty()
    } else {
        // Bare relative paths need an interior slash and a dot so prose
        // like "and/or" stays plain text (ghostty's dotted-path rule).
        token.contains('/') && token.contains('.')
    };
    if !looks_like_path {
        return None;
    }
    let start_col = columns.get(start).copied()?;
    let end_col = columns.get(end - 1).copied()? + 1;
    if !(start_col..end_col).contains(&hover_col) {
        return None;
    }
    Some((token.to_string(), start_col..end_col))
}

/// Resolve a relative file-path link against the terminal pwd before
/// opening, mirroring ghostty's resolvePathForOpening: URLs, absolute,
/// and `~` paths pass through, and the raw text is kept when the
/// resolved file does not exist.
fn resolve_relative_link_target(url: &str, pwd: Option<&str>) -> String {
    if url.contains("://")
        || url.starts_with('/')
        || url.starts_with('~')
        || is_row_scan_windows_drive_path(url)
    {
        return url.to_string();
    }
    if let Some(pwd) = pwd {
        let resolved = std::path::Path::new(pwd).join(url);
        if std::fs::metadata(&resolved).is_ok() {
            return resolved.to_string_lossy().into_owned();
        }
    }
    url.to_string()
}

/// Character classes for double-click word selection: whitespace, word
/// characters, and separator symbols each form their own runs. Path-ish
/// punctuation (./-_~) stays inside words so file paths select whole.
fn word_char_class(c: char, separators: &str) -> u8 {
    if c.is_whitespace() {
        return 0;
    }
    if separators.contains(c) { 2 } else { 1 }
}

/// Half-open column range of the same-class run around `col`. Wide-cell
/// spacers inherit the class of their head cell.
fn word_bounds(frame: &TerminalSnapshot, row: u16, col: u16, separators: &str) -> (u16, u16) {
    let Some(cells) = frame.rows.get(usize::from(row)).map(|row| &row.cells) else {
        return (col, col.saturating_add(1));
    };
    if cells.is_empty() {
        return (col, col.saturating_add(1));
    }
    let col = usize::from(col).min(cells.len() - 1);
    let class_at = |index: usize| -> u8 {
        let mut index = index;
        while index > 0
            && matches!(
                cells[index].width,
                VtCellWide::SpacerTail | VtCellWide::SpacerHead
            )
        {
            index -= 1;
        }
        word_char_class(cells[index].base, separators)
    };
    let class = class_at(col);
    let mut start = col;
    while start > 0 && class_at(start - 1) == class {
        start -= 1;
    }
    let mut end = col + 1;
    while end < cells.len() && class_at(end) == class {
        end += 1;
    }
    (start as u16, end as u16)
}

fn layout_selection(
    selection: Option<TerminalSelection>,
    frame: &TerminalSnapshot,
    configured_background: Option<TerminalConfiguredColor>,
) -> Vec<(u16, CellSpan)> {
    let Some(selection) = selection else {
        return Vec::new();
    };
    let viewport_rows = frame.rows.len() as u16;
    if viewport_rows == 0 || frame.cols == 0 {
        return Vec::new();
    }
    let (start, end) = {
        let start = (selection.start_row, selection.start_col);
        let end = (selection.end_row, selection.end_col);
        if start <= end {
            (start, end)
        } else {
            (end, start)
        }
    };
    // Selection tint: default foreground at low alpha adapts to any theme. A cell colour is not one
    // tint, so the caller colours those cells and only takes the columns from here.
    let color = match configured_background {
        Some(TerminalConfiguredColor::Rgb(color)) => rgb_to_hsla(color),
        _ => Hsla {
            a: 0.25,
            ..rgb_to_hsla(frame.foreground)
        },
    };

    let mut spans = Vec::new();
    for viewport_row in 0..viewport_rows {
        let row = frame
            .scrollbar
            .offset
            .saturating_add(u64::from(viewport_row));
        if row < start.0 || row > end.0 {
            continue;
        }
        let cols = selection_row_cols(selection, start, end, row, frame.cols);
        let mut col_start = cols.start;
        let mut col_end = cols.end.min(frame.cols);
        if col_start >= col_end {
            continue;
        }

        if let Some(row_data) = frame.rows.get(viewport_row as usize) {
            // Expand col_start left if it falls on a wide character's spacer tail
            if col_start > 0
                && (col_start as usize) < row_data.cells.len()
                && matches!(
                    row_data.cells[col_start as usize].width,
                    VtCellWide::SpacerTail
                )
            {
                col_start = col_start.saturating_sub(1);
            }
            // Expand col_end right if the wide character's head was included but its spacer tail was excluded
            if col_end > 0
                && (col_end as usize) < row_data.cells.len()
                && matches!(
                    row_data.cells[(col_end - 1) as usize].width,
                    VtCellWide::Wide
                )
                && matches!(
                    row_data.cells[col_end as usize].width,
                    VtCellWide::SpacerTail
                )
            {
                col_end = (col_end + 1).min(frame.cols);
            }
        }

        spans.push((
            viewport_row,
            CellSpan {
                col: col_start,
                len: col_end - col_start,
                color,
            },
        ));
    }
    spans
}

/// Search highlight spans for the open find, if any: every viewport match
/// gets a translucent highlight, with the selected match emphasized.
fn layout_search(
    search: Option<&TerminalSearch>,
    frame: &TerminalSnapshot,
) -> Vec<(u16, CellSpan)> {
    let Some(search) = search else {
        return Vec::new();
    };
    search
        .matches
        .iter()
        .enumerate()
        .filter_map(|(index, (row, cols))| {
            let viewport_row = row.checked_sub(frame.scrollbar.offset)?;
            if viewport_row >= frame.scrollbar.len {
                return None;
            }
            let color = if index == search.selected {
                Rgba {
                    r: 1.,
                    g: 0.62,
                    b: 0.1,
                    a: 0.55,
                }
            } else {
                Rgba {
                    r: 1.,
                    g: 0.85,
                    b: 0.2,
                    a: 0.3,
                }
            };
            Some((
                viewport_row as u16,
                CellSpan {
                    col: cols.start,
                    len: cols.end.saturating_sub(cols.start),
                    color: color.into(),
                },
            ))
        })
        .collect()
}

/// The bar's opacity: full while Scrollbars says always show (CDXC:DesignSystem
/// 2026-12-05 in native_modal_kit/app_scrollbar.rs), else the scroll reveal's fade.
fn terminal_scrollbar_alpha(reveal: &ScrollbarReveal) -> f32 {
    if app_scrollbars_always_shown() {
        1.0
    } else {
        reveal.alpha(Instant::now())
    }
}

fn layout_scrollbar(
    enabled: bool,
    alpha: f32,
    near: bool,
    scrollbar: VtScrollbar,
    bounds: Bounds<Pixels>,
    light_theme: bool,
) -> Option<ScrollbarLayout> {
    if !enabled || alpha <= 0. || scrollbar.total <= scrollbar.len || bounds.size.height <= px(0.) {
        return None;
    }

    // The app's hairline: 3px at rest, 8px while the pointer is near or drags it.
    let thickness = px(if near {
        APP_SCROLLBAR_NEAR_WIDTH
    } else {
        APP_SCROLLBAR_REST_WIDTH
    });
    let gap = px(APP_SCROLLBAR_EDGE_GAP);
    let slot_height = (bounds.size.height - gap * 2.).max(px(0.));
    let slot = Bounds::new(
        point(bounds.right() - thickness - gap, bounds.top() + gap),
        size(thickness, slot_height),
    );
    let knob_height = (slot_height * (scrollbar.len as f32 / scrollbar.total as f32))
        .max(px(TERMINAL_SCROLLBAR_MIN_KNOB_HEIGHT))
        .min(slot_height);
    let max_offset = scrollbar.total.saturating_sub(scrollbar.len);
    let offset_fraction = if max_offset == 0 {
        0.
    } else {
        (scrollbar.offset.min(max_offset) as f32 / max_offset as f32).clamp(0., 1.)
    };
    let knob_y = slot.origin.y + (slot_height - knob_height) * offset_fraction;
    let knob = Bounds::new(point(slot.origin.x, knob_y), size(thickness, knob_height));

    let (rest, widened) = app_scrollbar_colors(light_theme);
    let mut knob_color = if near { widened } else { rest };
    knob_color.a *= alpha.clamp(0., 1.);
    Some(ScrollbarLayout {
        slot,
        knob,
        knob_color,
    })
}

/// Column range a selection covers on one row: rectangular selections use
/// the same normalized column range on every row; linear selections walk
/// from the start position to the end position.
fn selection_row_cols(
    selection: TerminalSelection,
    start: (u64, u16),
    end: (u64, u16),
    row: u64,
    cols: u16,
) -> Range<u16> {
    if selection.rectangular {
        return selection.start_col.min(selection.end_col)
            ..selection.start_col.max(selection.end_col);
    }
    let col_start = if row == start.0 { start.1 } else { 0 };
    let col_end = if row == end.0 { end.1 } else { cols };
    col_start..col_end
}

/// The cursor's colour and the colour of the glyph a block cursor covers. A program's own cursor
/// colour (OSC 12) and a plain `cursor-color` both arrive as `frame.cursor_color`.
fn cursor_colors(
    cell: Option<&SnapshotCell>,
    frame: &TerminalSnapshot,
    settings: &TerminalViewSettings,
    bold_color: Option<TerminalBoldColor>,
) -> (Rgb, Rgb) {
    let resolve = |color: TerminalConfiguredColor| color.resolve(cell, frame, bold_color);
    (
        frame
            .cursor_color
            .or_else(|| settings.cursor_color.map(resolve))
            .unwrap_or(frame.foreground),
        settings.cursor_text.map_or(frame.background, resolve),
    )
}

fn layout_cursor(
    shape: TerminalCursorShape,
    settings: &TerminalViewSettings,
    focused: bool,
    frame: &TerminalSnapshot,
    config: &TerminalFontConfig,
    metrics: CellMetrics,
    window: &mut Window,
) -> Option<CursorLayout> {
    if !frame.cursor_visible {
        return None;
    }
    let (col, row) = frame.cursor?;
    let cell = frame
        .rows
        .get(usize::from(row))
        .and_then(|r| r.cells.get(usize::from(col)));
    let width_cells = match cell.map(|cell| cell.width) {
        Some(VtCellWide::Wide) => 2,
        _ => 1,
    };
    let (cursor_color, text_color) = cursor_colors(cell, frame, settings, config.bold_color);
    let mut color = rgb_to_hsla(cursor_color);
    color.a = settings.cursor_opacity.clamp(0.0, 1.0);

    // Unfocused terminals draw a hollow block regardless of the configured
    // shape (ghostty/Zed convention) and keep the covered glyph as-is.
    if !focused {
        return Some(CursorLayout {
            col,
            row,
            width_cells,
            shape: TerminalCursorShape::Block,
            color,
            hollow: true,
            overlay: None,
        });
    }

    // Block cursors invert the glyph they cover so it stays readable.
    let overlay = match (shape, cell) {
        (TerminalCursorShape::Block, Some(cell)) if !cell_is_blank(cell) => {
            let mut text = String::new();
            text.push(cell.base);
            if let Some(combining) = &cell.combining {
                text.push_str(combining);
            }
            let run = TextRun {
                len: text.len(),
                font: base_font(config, cell.bold, cell.italic),
                color: rgb_to_hsla(text_color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(window.text_system().shape_line(
                SharedString::from(text),
                config.size,
                &[run],
                Some(metrics.cell_width),
            ))
        }
        _ => None,
    };

    Some(CursorLayout {
        col,
        row,
        width_cells,
        shape,
        color,
        hollow: false,
        overlay,
    })
}

/// Byte index in `text` for a UTF-16 code-unit offset (clamped to the end).
fn utf16_offset_to_byte(text: &str, offset_utf16: usize) -> usize {
    let mut utf16 = 0;
    for (byte_index, ch) in text.char_indices() {
        if utf16 >= offset_utf16 {
            return byte_index;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}

fn layout_marked_text(
    marked_text: Option<&str>,
    marked_selection_utf16: Option<&Range<usize>>,
    frame: &TerminalSnapshot,
    config: &TerminalFontConfig,
    window: &mut Window,
) -> Option<MarkedTextLayout> {
    let text = marked_text?.trim_end_matches('\n');
    if text.is_empty() {
        return None;
    }
    let (col, row) = frame.cursor?;
    let fg = rgb_to_hsla(frame.foreground);
    let run = TextRun {
        len: text.len(),
        font: base_font(config, false, false),
        color: fg,
        background_color: None,
        underline: Some(GpuiUnderlineStyle {
            thickness: px(1.),
            color: Some(fg),
            wavy: false,
        }),
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        config.size,
        &[run],
        None,
    );
    let caret_x = marked_selection_utf16.map(|selection| {
        shaped.x_for_index(utf16_offset_to_byte(text, selection.start).min(text.len()))
    });
    Some(MarkedTextLayout {
        col,
        row,
        shaped,
        background: rgb_to_hsla(frame.background),
        caret_x,
        caret_color: fg,
    })
}

/// Set while a panel of the window slides open or shut. A terminal whose bounds move keeps its
/// grid (painted clipped or with an empty margin) and resizes once the panel settles, so a slide
/// sends the PTY and the zmx daemon one resize instead of one per frame; one whose size stays put
/// resizes once on its second frame. The pending visible claim waits with it, so it
/// never announces the size the terminal is about to leave.
static GRID_RESIZE_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_grid_resize_held(held: bool) {
    GRID_RESIZE_HELD.store(held, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the window's panels are sliding (`panel_motion.rs`), so a size seen this frame is not
/// the one the layout will settle at.
pub(crate) fn grid_resize_held() -> bool {
    GRID_RESIZE_HELD.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod caps_lock_key_tests {
    use super::*;
    use crate::ghostty_vt::{VtKeyEncoder, VtOptionAsAlt, VtTerminal};

    /// A keystroke as GPUI's platform code delivers it: `key` is the layout
    /// key (letters always lowercase) and `key_char` the text the OS layout
    /// typed, which carries Shift, Option and Caps Lock.
    fn keystroke(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    fn shift() -> Modifiers {
        Modifiers {
            shift: true,
            ..Modifiers::default()
        }
    }

    fn control() -> Modifiers {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }

    fn alt() -> Modifiers {
        Modifiers {
            alt: true,
            ..Modifiers::default()
        }
    }

    /// Bytes the terminal sends for a key press, through the real
    /// libghostty-vt encoder. `kitty_flags` is what the running program
    /// pushed (`CSI > flags u`); Claude Code and Codex push 5.
    fn encode(
        keystroke: &Keystroke,
        caps_lock: bool,
        option_as_alt: bool,
        kitty_flags: u8,
    ) -> Vec<u8> {
        let mut terminal = VtTerminal::new(80, 24, 0).expect("terminal");
        if kitty_flags != 0 {
            terminal.feed(format!("\x1b[>{kitty_flags}u").as_bytes());
        }
        let mut encoder = VtKeyEncoder::new().expect("encoder");
        encoder.sync_from_terminal(
            &mut terminal,
            if option_as_alt {
                VtOptionAsAlt::True
            } else {
                VtOptionAsAlt::False
            },
        );
        let input = terminal_key_press_input(
            keystroke,
            caps_lock,
            option_as_alt && keystroke.modifiers.alt,
            VtKeyAction::Press,
            false,
        );
        let mut out = Vec::new();
        encoder.encode(&input, &mut out).expect("encode");
        out
    }

    #[test]
    fn caps_lock_types_capital_letters() {
        let off = keystroke("a", Some("a"), Modifiers::default());
        let on = keystroke("a", Some("A"), Modifiers::default());
        for flags in [0, 5] {
            assert_eq!(encode(&off, false, false, flags), b"a");
            assert_eq!(encode(&on, true, false, flags), b"A");
        }
    }

    #[test]
    fn shift_with_caps_lock_types_what_the_os_produced() {
        // Windows and Linux invert Caps Lock with Shift; macOS keeps capitals.
        let windows_linux = keystroke("a", Some("a"), shift());
        let macos = keystroke("a", Some("A"), shift());
        for flags in [0, 5] {
            assert_eq!(encode(&windows_linux, true, false, flags), b"a");
            assert_eq!(encode(&macos, true, false, flags), b"A");
            assert_eq!(encode(&macos, false, false, flags), b"A");
        }
    }

    #[test]
    fn caps_lock_leaves_digits_and_symbols_alone() {
        for flags in [0, 5] {
            for (key, text) in [("1", "1"), ("[", "["), (";", ";"), ("space", " ")] {
                let k = keystroke(key, Some(text), Modifiers::default());
                assert_eq!(encode(&k, true, false, flags), text.as_bytes(), "{key}");
            }
            assert_eq!(
                encode(&keystroke("1", Some("!"), shift()), true, false, flags),
                b"!"
            );
        }
    }

    #[test]
    fn caps_lock_keeps_control_and_alt_combos() {
        // GPUI gives Control combos no key_char on every platform.
        let ctrl_c = keystroke("c", None, control());
        assert_eq!(
            encode(&ctrl_c, true, false, 0),
            encode(&ctrl_c, false, false, 0)
        );
        assert_eq!(encode(&ctrl_c, true, false, 0), b"\x03");
        // Kitty programs see Ctrl-C plus the lock bit (5 + 64), as Ghostty
        // sends it; they decode modifiers bitwise, so it is still Ctrl-C.
        assert_eq!(encode(&ctrl_c, false, false, 5), b"\x1b[99;5u");
        assert_eq!(encode(&ctrl_c, true, false, 5), b"\x1b[99;69u");

        let enter = keystroke("enter", Some("\n"), Modifiers::default());
        assert_eq!(encode(&enter, true, false, 0), b"\r");
        assert_eq!(encode(&enter, true, false, 5), b"\r");

        // Option as Alt encodes the layout key, so Caps Lock changes nothing.
        let option_a = keystroke("a", Some("\u{c5}"), alt());
        assert_eq!(encode(&option_a, true, true, 0), b"\x1ba");
        assert_eq!(
            encode(&option_a, true, true, 0),
            encode(&option_a, false, true, 0)
        );
    }

    #[test]
    fn caps_lock_is_a_lock_modifier_not_shift() {
        let mods = vt_key_mods(&Modifiers::default(), true);
        assert_eq!(mods, ffi::GHOSTTY_MODS_CAPS_LOCK);
        assert_eq!(
            vt_consumed_mods(mods, true, false),
            ffi::GHOSTTY_MODS_CAPS_LOCK
        );
        assert_eq!(vt_consumed_mods(mods, false, false), 0);
        assert_eq!(vt_consumed_mods(mods, true, true), 0);
        assert_eq!(
            vt_key_mods(&control(), true),
            ffi::GHOSTTY_MODS_CTRL | ffi::GHOSTTY_MODS_CAPS_LOCK
        );
    }
}

#[cfg(test)]
mod configured_color_tests {
    use super::*;

    const WHITE: Rgb = rgb(0xff, 0xff, 0xff);
    const BLACK: Rgb = rgb(0, 0, 0);
    const RED: Rgb = rgb(0xff, 0, 0);
    const BLUE: Rgb = rgb(0, 0, 0xff);
    const GREEN: Rgb = rgb(0, 0xff, 0);
    const FOREGROUND: Option<TerminalConfiguredColor> =
        Some(TerminalConfiguredColor::CellForeground);
    const BACKGROUND: Option<TerminalConfiguredColor> =
        Some(TerminalConfiguredColor::CellBackground);
    const PLAIN: Option<TerminalConfiguredColor> = Some(TerminalConfiguredColor::Rgb(GREEN));

    const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    fn cell(base: char, fg: Option<Rgb>, bg: Option<Rgb>) -> SnapshotCell {
        SnapshotCell {
            base,
            combining: None,
            width: VtCellWide::Narrow,
            fg,
            fg_palette: None,
            bg,
            bold: false,
            italic: false,
            faint: false,
            blink: false,
            inverse: false,
            invisible: false,
            strikethrough: false,
            overline: false,
            underline: CellUnderline::None,
            underline_color: None,
            has_hyperlink: false,
        }
    }

    /// White on black.
    fn frame(cells: Vec<SnapshotCell>) -> TerminalSnapshot {
        TerminalSnapshot {
            cols: cells.len() as u16,
            rows: vec![SnapshotRow {
                dirty: true,
                wraps: false,
                wrap_continuation: false,
                cells,
            }],
            dirty: VtDirty::Full,
            cursor: Some((0, 0)),
            cursor_visible: true,
            background: BLACK,
            foreground: WHITE,
            cursor_color: None,
            scrollbar: VtScrollbar {
                total: 1,
                offset: 0,
                len: 1,
            },
            alternate_screen: false,
            images: Vec::new(),
            cell_size_px: (8, 17),
            palette: crate::ghostty_vt::default_color_palette(),
        }
    }

    fn cursor(
        cell: &SnapshotCell,
        color: Option<TerminalConfiguredColor>,
        text: Option<TerminalConfiguredColor>,
    ) -> (Rgb, Rgb) {
        let settings = TerminalViewSettings {
            cursor_color: color,
            cursor_text: text,
            ..TerminalViewSettings::default()
        };
        cursor_colors(Some(cell), &frame(vec![cell.clone()]), &settings, None)
    }

    fn selected(
        cell: &SnapshotCell,
        foreground: Option<TerminalConfiguredColor>,
        background: Option<TerminalConfiguredColor>,
    ) -> (Rgb, Rgb) {
        let settings = TerminalViewSettings {
            selection_foreground: foreground,
            selection_background: background,
            ..TerminalViewSettings::default()
        };
        assert!(settings.selection_uses_cell_colors());
        selected_cell_colors(cell, &frame(vec![cell.clone()]), &settings, None)
    }

    #[test]
    fn the_cursor_takes_the_colours_of_the_cell_it_is_on() {
        let plain = cell('a', None, None);
        let colored = cell('a', Some(RED), Some(BLUE));
        let mut inverse = colored.clone();
        inverse.inverse = true;
        let mut faint = colored.clone();
        faint.faint = true;

        assert_eq!(cursor(&colored, None, None), (WHITE, BLACK));
        // `cursor-invert-fg-bg = true` is this pair.
        assert_eq!(cursor(&plain, FOREGROUND, BACKGROUND), (WHITE, BLACK));
        assert_eq!(cursor(&colored, FOREGROUND, BACKGROUND), (RED, BLUE));
        assert_eq!(cursor(&colored, BACKGROUND, FOREGROUND), (BLUE, RED));
        assert_eq!(cursor(&inverse, FOREGROUND, BACKGROUND), (BLUE, RED));
        assert_eq!(cursor(&faint, FOREGROUND, BACKGROUND), (RED, BLUE));
        assert_eq!(cursor(&colored, FOREGROUND, PLAIN), (RED, GREEN));
    }

    #[test]
    fn a_cursor_colour_the_terminal_has_wins_over_the_cells() {
        let colored = cell('a', Some(RED), Some(BLUE));
        let mut frame = frame(vec![colored.clone()]);
        frame.cursor_color = Some(GREEN);
        let settings = TerminalViewSettings {
            cursor_color: FOREGROUND,
            ..TerminalViewSettings::default()
        };
        assert_eq!(
            cursor_colors(Some(&colored), &frame, &settings, None),
            (GREEN, BLACK)
        );
    }

    #[test]
    fn a_selected_cell_takes_its_own_colours_or_the_terminals_other_default() {
        let plain = cell('a', None, None);
        let colored = cell('a', Some(RED), Some(BLUE));
        let mut inverse = colored.clone();
        inverse.inverse = true;

        // `selection-invert-fg-bg = true` is this pair.
        assert_eq!(selected(&plain, BACKGROUND, FOREGROUND), (BLACK, WHITE));
        assert_eq!(selected(&colored, BACKGROUND, FOREGROUND), (BLUE, RED));
        assert_eq!(selected(&inverse, BACKGROUND, FOREGROUND), (RED, BLUE));
        assert_eq!(selected(&colored, None, FOREGROUND), (BLACK, RED));
        assert_eq!(selected(&colored, None, BACKGROUND), (BLACK, BLUE));
        assert_eq!(selected(&colored, PLAIN, FOREGROUND), (GREEN, RED));
        assert_eq!(selected(&colored, FOREGROUND, PLAIN), (RED, GREEN));
        assert_eq!(selected(&colored, BACKGROUND, None), (BLUE, WHITE));
    }

    #[test]
    fn plain_selection_colours_keep_the_one_tint() {
        let selection = TerminalSelection {
            start_row: 0,
            start_col: 0,
            end_row: 0,
            end_col: 2,
            rectangular: false,
        };
        let frame = frame(vec![cell('a', Some(RED), None), cell('b', None, None)]);
        for (foreground, background, tint) in [
            (None, None, rgb_to_hsla(WHITE).opacity(0.25)),
            (PLAIN, None, rgb_to_hsla(WHITE).opacity(0.25)),
            (PLAIN, PLAIN, rgb_to_hsla(GREEN)),
        ] {
            let settings = TerminalViewSettings {
                selection_foreground: foreground,
                selection_background: background,
                ..TerminalViewSettings::default()
            };
            assert!(!settings.selection_uses_cell_colors());
            let spans = layout_selection(Some(selection), &frame, settings.selection_background);
            assert_eq!(spans.len(), 1);
            assert_eq!((spans[0].1.col, spans[0].1.len), (0, 2));
            assert_eq!(spans[0].1.color, tint);
        }
    }
}
