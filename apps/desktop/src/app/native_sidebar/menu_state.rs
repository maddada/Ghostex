use crate::app::helpers::menu_letters::{
    MENU_KEY_TEXT, hotkey_waits_for_pointer, menu_row_key, width_with_hidden_hotkeys,
};
use ghostex_gx_core::menu_letters::MenuRowLetters;
use gpui::{Bounds, FocusHandle, Pixels, Point};
use serde_json::Value;

/// The selected order is a setting value, not a keyboard shortcut or a hint.
/// The first choice identifies its submenu even when the selected value changes.
pub(super) fn order_menu_command(item: &Value) -> Option<&Value> {
    let command = item["children"][0].get("command")?;
    (item["suffix"].is_string() && ghostex_gx_core::owns_group_working_sessions_command(command))
        .then_some(command)
}

/// Which part of a menu lines up with what it hangs from, across.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum SidebarMenuAlign {
    /// The left edges meet.
    #[default]
    Left,
    /// The right edges meet.
    Right,
    /// The middles meet: a sidebar row's own menu.
    Center,
}

/// Where a panel sits relative to its anchor point.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum SidebarMenuPlacement {
    /// Centred across the sidebar at the anchor's height: submenus, and menus with nothing to hang
    /// from (a right-click on the list's empty space).
    #[default]
    Pointer,
    /// Hung from what opened it, a sidebar row or a button (`owner`): `gap` below it, and above it
    /// instead when the sidebar has no room below. Across, `align` says which part of it is on
    /// the same part of `from` (the button that opened it, a zero-width span at a right-click's
    /// pointer, or the owner itself). An edge goes to the other edge of `from` when that side runs
    /// out of sidebar; a centred menu moves just far enough to stay inside.
    Attached {
        owner: Bounds<Pixels>,
        from: Bounds<Pixels>,
        align: SidebarMenuAlign,
        gap: Pixels,
    },
    /// A submenu beside the panel that opened it (`parent`), `gap` to its right with its first
    /// row level with the row that opened it (`row`); to the panel's left when `room` ends before
    /// it fits on the right, and moved up or down to stay inside `room`. With no room on either
    /// side it opens as `Pointer` does, at the panel's anchor under its row.
    ///
    /// CDXC:ContextMenus 2026-11-11 WHY:
    /// `room` is where a panel can be drawn and reached, in the menu's window: the whole window where each panel is a window of its own (the frosted hosts, under window glass on macOS and Windows) and in the web page, which is one canvas; only the sidebar otherwise, because Browser, Files and Kanban pages are native views above everything the main window paints, so a panel painted beside the sidebar there could sit under one. The floating sidebar is a window as wide as the sidebar, and leaving it for a panel beside it would slide it away, so its submenus have no room beside and open under their row.
    Beside {
        parent: Bounds<Pixels>,
        row: Bounds<Pixels>,
        room: Bounds<Pixels>,
        gap: Pixels,
    },
}

/// Where a `width` by `height` submenu goes beside `parent` inside `room`, or `None` when it fits
/// on neither side: right of the parent, else left of it, its top `inset` above the opening row's
/// (the panel's own padding, so the first row sits level with that row) and kept `margin` inside
/// `room`'s top and bottom.
pub(crate) fn submenu_origin_beside(
    parent: Bounds<Pixels>,
    row: Bounds<Pixels>,
    room: Bounds<Pixels>,
    gap: Pixels,
    inset: Pixels,
    margin: Pixels,
    width: Pixels,
    height: Pixels,
) -> Option<Point<Pixels>> {
    let right = parent.right() + gap;
    let left = parent.left() - gap - width;
    let x = if right + width <= room.right() - margin {
        right
    } else if left >= room.left() + margin {
        left
    } else {
        return None;
    };
    let y = (row.top() - inset)
        .min(room.bottom() - height - margin)
        .max(room.top() + margin);
    Some(Point::new(x, y))
}

/// The left edge of a `width`-wide menu lined up with the button `from` between `min_left` and
/// `max_right`: its left edge on the button's, or its right edge with `align_right`; the other edge
/// when that side runs out of room, and shifted inside when neither fits. The sidebar's attached
/// menus and the chat's pill strip menus (native_chat/pills_strip.rs) both place menus with it.
pub(crate) fn menu_left_at_button(
    from: Bounds<Pixels>,
    align_right: bool,
    min_left: Pixels,
    max_right: Pixels,
    width: Pixels,
) -> Pixels {
    let fits = |left: Pixels| left >= min_left && left + width <= max_right;
    let (preferred, flipped) = if align_right {
        (from.right() - width, from.left())
    } else {
        (from.left(), from.right() - width)
    };
    if fits(preferred) || !fits(flipped) {
        preferred
    } else {
        flipped
    }
    .min(max_right - width)
    .max(min_left)
}

/// The left edge of a `width`-wide menu whose middle is at `center`, moved just far enough to stay
/// `side` inside `area`.
fn menu_left_centered(center: Pixels, area: Bounds<Pixels>, side: Pixels, width: Pixels) -> Pixels {
    (center - width / 2.0)
        .min(area.right() - side - width)
        .max(area.left() + side)
}

/// The height of a searchable menu's field row above its rows, before the zoom.
pub(crate) const SIDEBAR_MENU_SEARCH_HEIGHT: f32 = 40.0;

/// The row of icon buttons above a menu's rows (`tools` on its first row, the Inbox's Projects
/// menu), before the zoom. It stays in sight while the rows scroll.
pub(crate) const SIDEBAR_MENU_TOOLS_HEIGHT: f32 = 36.0;
/// One of those buttons, a square.
pub(crate) const SIDEBAR_MENU_TOOL: f32 = 28.0;

/// A sidebar menu row's height, before the zoom.
pub(crate) const SIDEBAR_MENU_ROW_HEIGHT: f32 = 34.0;
/// A searchable menu's row with a detail line under its label: the two lines and a little room.
pub(crate) const SIDEBAR_MENU_TWO_LINE_ROW_HEIGHT: f32 = 44.0;
/// A row the menu points out with a note of up to two lines under its label (`callout`, the
/// feedback bar's dismissal: native_sidebar/feedback_bar.rs).
pub(crate) const SIDEBAR_MENU_CALLOUT_ROW_HEIGHT: f32 = 64.0;
/// A menu's main action, drawn filled (`primary`, a computer tile's card: native_sidebar/machines.rs).
pub(crate) const SIDEBAR_MENU_PRIMARY_ROW_HEIGHT: f32 = 40.0;
pub(crate) const SIDEBAR_MENU_HEADING_HEIGHT: f32 = 24.0;
pub(crate) const SIDEBAR_MENU_SEPARATOR_HEIGHT: f32 = 13.0;
/// Under the rows below the scrolling ones (`foot`), before the zoom.
pub(crate) const SIDEBAR_MENU_FOOT_PADDING: f32 = 6.0;
/// The narrowest a quick row's button gets, before the zoom (gx-core's quick_fit.rs decides
/// which tiles fit at this width).
pub(crate) const QUICK_BUTTON_MIN_WIDTH: f32 = ghostex_gx_core::quick_tiles::QUICK_TILE_MIN_WIDTH;
/// A panel's padding and border on both sides, which its quick row's tiles sit inside.
const QUICK_ROW_INSET: f32 = 14.0;
/// A row of icon buttons (`quick`, the session menu's Rename, Pin and Copy ID): an icon over a
/// small label, with the row's own padding under it.
pub(crate) const SIDEBAR_MENU_QUICK_ROW_HEIGHT: f32 = 54.0;
/// What a quick row grows by when a tile's label takes a second line.
const QUICK_ROW_SECOND_LINE: f32 = 14.0;

/// How long an armed row or Remove button waits for its second click (gx-core confirm_in_place.rs).
pub(crate) const SIDEBAR_MENU_ARM_TIMEOUT: std::time::Duration =
    ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_TIMEOUT;

/// A menu narrowed by typing. Its first row asks for it with `search`.
///
/// CDXC:Sidebar 2026-10-31 DECISION:
/// User: "i want to be able to type here to search for a space or project please (in the filter dropdown)". The sidebar's menu draws in a frosted window that never takes keyboard focus, so it works the way Quick Access's pickers do (window/quick_access/chrome.rs, `menu_key` in its window.rs) with their field: the menu's focus takes the keys, and the field always reads as focused with a caret after the typed text. Up and Down walk the rows, Enter picks, Escape closes, Backspace takes off a letter.
#[derive(Clone)]
pub(crate) struct SidebarMenuSearch {
    pub(crate) placeholder: String,
    pub(crate) query: String,
    /// Every row; the panel's `items` hold the ones the query leaves.
    pub(crate) rows: Vec<Value>,
}

/// The rows `query` leaves: a row whose label, suffix and detail hold every typed word, with the headings
/// and separators of what is left. A row marked `searchHidden` (All sessions) leaves as soon as
/// anything is typed, so it can't take Enter from a match. A `foot` row stays, below the scrolling
/// ones (menus/panels.rs). When the first row's `search` has a
/// `submit`, a row that hands on the text itself comes first, so Enter takes it as typed; the
/// matches are a Down away.
pub(crate) fn searched_menu_rows(rows: &[Value], query: &str) -> Vec<Value> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return rows.to_vec();
    }
    let mut left: Vec<Value> = Vec::new();
    let mut heading: Option<&Value> = None;
    // The rows a folded one holds are found too.
    let folded = |row: &'_ Value| row["folded"].as_array().cloned().unwrap_or_default();
    let listed: Vec<Value> = (rows.iter())
        .flat_map(|row| std::iter::once(row.clone()).chain(folded(row)))
        .collect();
    for row in &listed {
        if row["separator"] == true || row["foot"] == true {
            heading = None;
        } else if row["heading"] == true {
            heading = Some(row);
        } else {
            let text = format!(
                "{} {} {}",
                row["label"].as_str().unwrap_or_default(),
                row["suffix"].as_str().unwrap_or_default(),
                row["detail"].as_str().unwrap_or_default()
            )
            .to_lowercase();
            let hidden = !words.is_empty() && row["searchHidden"] == true;
            if hidden || !words.iter().all(|word| text.contains(word)) {
                continue;
            }
            if let Some(heading) = heading.take() {
                if !left.is_empty() {
                    left.push(serde_json::json!({"separator": true}));
                }
                left.push(heading.clone());
            }
            left.push(row.clone());
        }
    }
    let typed = query.trim();
    if let Some(submit) = rows
        .first()
        .and_then(|row| row["search"].get("submit"))
        .filter(|_| !typed.is_empty())
    {
        let mut command = submit["command"].clone();
        command["text"] = Value::from(typed);
        if !left.is_empty() {
            left.insert(0, serde_json::json!({"separator": true}));
        }
        left.insert(
            0,
            serde_json::json!({
                "label": format!("{} \"{typed}\"", submit["label"].as_str().unwrap_or_default()),
                "icon": submit["icon"],
                "command": command,
            }),
        );
    }
    // The names one of whose words starts with the typed text come first, so Enter takes them.
    if rows
        .first()
        .is_some_and(|row| row["search"]["startsFirst"] == true)
    {
        let typed = typed.to_lowercase();
        left.sort_by_key(|row| {
            let label = row["label"].as_str().unwrap_or_default().to_lowercase();
            !(label.starts_with(&typed)
                || label
                    .split_whitespace()
                    .any(|word| word.starts_with(&typed)))
        });
    }
    if left.is_empty() {
        left.push(serde_json::json!({"label": "No matches", "disabled": true}));
    }
    left.extend(rows.iter().filter(|row| row["foot"] == true).cloned());
    left
}

/// The row's two-click button (a `secondary` with `confirm`), by what it runs: it stays armed by
/// that across a re-filter that moves the row.
/// A quick row, or a tile a narrow panel moved out of one.
fn has_quick_tiles(item: &Value) -> bool {
    item["quick"].is_array() || ghostex_gx_core::quick_tiles::is_quick_overflow(item)
}

fn confirm_id(item: &Value) -> Option<String> {
    let secondary = item.get("secondary")?;
    (secondary["confirm"] == true).then(|| secondary["command"].to_string())
}

/// A row that asks "Are you sure?" in its own place (its `confirm`), by what it runs; apart from
/// its two-click button's id, so arming one never arms the other.
fn row_confirm_id(item: &Value) -> Option<String> {
    (item["confirm"] == true).then(|| format!("row:{}", item["command"]))
}

/// A text's width in the menu's font at a size, both before the zoom.
pub(crate) type MenuTextWidth = std::rc::Rc<dyn Fn(&str, f32) -> f32>;

/// The tallest a page with a filter field gets (a project list), before the zoom: about eight rows,
/// the last one cut so it shows there are more.
pub(crate) const MENU_SEARCH_PAGE_HEIGHT: f32 = 344.0;
/// The narrowest a menu gets, so one with short rows doesn't look thin.
pub(crate) const MENU_MIN_WIDTH: f32 = 178.0;
/// The widest rows make a menu; a longer text ends in "…".
pub(crate) const MENU_MAX_WIDTH: f32 = 400.0;
/// The button that leaves only its row ticked (`only`): its word, and the room on either side.
pub(crate) const ONLY_LABEL: &str = "Only";
pub(crate) const ONLY_PADDING: f32 = 6.0;
/// The dot of a chat a row hides, before the zoom.
pub(crate) const WAIT_DOT: f32 = 7.0;
/// Between a row's parts, and the size of its icons at the end (an arrow, a tick, a pin).
const ROW_GAP: f32 = 8.0;
const ROW_END_ICON: f32 = 14.0;

fn has_unfolded(rows: &[Value]) -> bool {
    rows.iter().any(|row| row["fold"] == true)
}

/// A list with the rows after its `fold` row standing in it (`open`), or held in the row
/// (`folded`), which keeps the menu as wide as they need.
fn with_fold(mut rows: Vec<Value>, open: bool) -> Vec<Value> {
    let Some(at) = rows.iter().position(|row| row["fold"].is_boolean()) else {
        return rows;
    };
    if has_unfolded(&rows) == open {
        return rows;
    }
    if open {
        let folded = rows[at]
            .as_object_mut()
            .and_then(|row| row.remove("folded"));
        if let Some(Value::Array(folded)) = folded {
            rows.splice(at + 1..at + 1, folded);
        }
    } else {
        let folded = rows.split_off(at + 1);
        rows[at]["folded"] = Value::Array(folded);
    }
    rows[at]["fold"] = Value::Bool(open);
    rows
}

/// The name of the list of computers `rows` is (gx-core sidebar_menu/computers.rs).
fn computers_list_name(rows: &Value) -> Option<&str> {
    rows[0][ghostex_gx_core::COMPUTERS_LIST_KEY].as_str()
}

#[derive(Clone)]
pub(crate) struct SidebarMenuPanel {
    pub(crate) items: Vec<Value>,
    pub(crate) scroll: gpui::ScrollHandle,
    pub(crate) anchor: Point<Pixels>,
    pub(crate) placement: SidebarMenuPlacement,
    /// The middle a `Pointer` panel is centred on: the row's, for a submenu of a menu centred on
    /// its row. `None` centres it across the sidebar.
    pub(crate) center_x: Option<Pixels>,
    pub(crate) selected: Option<usize>,
    /// Which of the icon buttons on top the keyboard is on, while `selected` is their row.
    pub(crate) tool: usize,
    pub(crate) pages: Vec<Vec<Value>>,
    /// Border-box height of the rendered rows, measured after layout.
    pub(crate) measured_height: Option<Pixels>,
    /// The row of this panel that opened the panel stacked on top of it, if one is open.
    pub(crate) child_item: Option<usize>,
    /// A dropdown's tallest height (scaled): it stays under what opened it, never taller than this
    /// or the room below, and its rows scroll inside it. `None` lets the panel grow to the sidebar.
    pub(crate) max_height: Option<Pixels>,
    /// Set for a menu that narrows as the user types.
    pub(crate) search: Option<SidebarMenuSearch>,
    /// The Space whose row a dragged one would land at, and whether below it (menus/space_rows.rs).
    pub(crate) space_drop: Option<(String, bool)>,
    /// The row whose two-click button took its first click (`confirm_id`), and which arming
    /// that was, so an older arming's timer doesn't disarm a newer one.
    pub(crate) armed: Option<(String, u64)>,
    /// When `armed` took its first click: a second one sooner than 200 ms counts for nothing.
    pub(crate) armed_at: Option<web_time::Instant>,
    /// The panel's width (before the zoom) and how many quick-row tiles it fits, from the last
    /// `fit_quick_tiles`; rows swapped in later keep that fit.
    pub(crate) quick_fit: Option<(f32, usize)>,
    /// Shows every row whole even in a sidebar narrower than that: the sidebar's ☰ menu and New
    /// session's, which then open wider than the sidebar.
    pub(crate) whole_rows: bool,
    /// Measures a text in the menu's font; `None` (tests) estimates it from its length.
    pub(crate) measure: Option<MenuTextWidth>,
    /// Snooze's Custom… picker, shown in place of the rows (window/snooze_picker.rs); the rows it
    /// came from are the last of `pages`.
    pub(crate) picker: Option<gpui::Entity<crate::app::window::snooze_picker::SnoozePicker>>,
    /// Set once rows were swapped under the pointer: the panel keeps its top and width.
    pub(crate) hold: Option<MenuHold>,
    /// How many times the list was sent back to its top, which a removal must not do. The handle
    /// only moves when it next lays out, so a test can't read the move from it.
    #[cfg(test)]
    pub(crate) back_to_top: u32,
}

pub(crate) struct SidebarMenuState {
    pub(crate) window: gpui::AnyWindowHandle,
    pub(crate) account_panel: Option<(String, usize)>,
    pub(crate) panels: Vec<SidebarMenuPanel>,
    pub(crate) focus: FocusHandle,
    pub(crate) previous_focus: Option<FocusHandle>,
    /// The button that opened the menu, when a button did: pressing it again closes the menu.
    pub(crate) trigger: Option<String>,
    pub(crate) scale: f32,
    /// Keeps `window`'s tooltips hidden while the menu is up (`Root::suppress_tooltips`). `None`
    /// only while the pointer is on a row's (i) or on a row with a hint of its own, the exceptions.
    pub(crate) tooltips: Option<gpui::TooltipSuppression>,
    /// The row under the pointer whose hint is up or on its way: its panel and place in it
    /// (menus/row_hint.rs).
    pub(crate) hinted: Option<(usize, usize)>,
    /// The row under the pointer, its panel and place in it, if its hotkey shows only then.
    pub(crate) hovered: Option<(usize, usize)>,
    /// Where the menu may sit, when it opens outside the sidebar (the Beads view's menus, in the
    /// side panel); `None` keeps it inside the sidebar.
    pub(crate) region: Option<Bounds<Pixels>>,
    /// A menu of the rail's (app/sidebar_rail/): the rail draws it, in the whole window
    /// (`region`), so it shows while the sidebar is hidden (`render_native_rail_menu`).
    pub(crate) rail: bool,
    /// When the menu opened: an outside press reported from before then cannot close it
    /// (`dismiss_gpui_sidebar_menu_for_outside_press`).
    pub(crate) opened_at: web_time::Instant,
}

/// What a row's x (its `turnOff`, menus/turn_off.rs) is armed by, apart from the row's other
/// two-click buttons.
pub(super) fn turn_off_id(item: &Value) -> Option<String> {
    let turn_off = item.get("turnOff")?;
    Some(format!("off:{}", turn_off["command"]))
}

/// Where a panel stays while its rows change under the pointer (menus/turn_off.rs).
#[derive(Clone, Copy)]
pub(crate) struct MenuHold {
    pub(crate) top: Pixels,
    /// Before the zoom.
    pub(crate) width: f32,
}

/// Whether a row ends in an arrow: it opens a submenu.
pub(super) fn row_has_arrow(item: &Value) -> bool {
    item.get("children").is_some()
        || item["command"]["type"] == "sessionAccounts" && item["command"]["action"] == "load"
}

/// Whether a row ends in an icon that shows only under the pointer, such as a pin.
pub(super) fn row_has_hover_pin(item: &Value) -> bool {
    item["secondary"]["hoverOnly"] == true
}

/// Whether these rows are a menu that shows no letters (`SidebarMenuPanel::letters`).
fn no_letters(rows: &[Value]) -> bool {
    rows.iter().any(|row| row["noLetters"] == true)
}

/// Whether a row keeps the column right of a menu's keys for every row: it ends in an arrow, or in
/// a button that always shows (the workspace menu's new-window button). A pin stands in the key's
/// own place, and a tick alone before it (helpers/menu_letters.rs `menu_key_cell`).
pub(super) fn row_keeps_end_column(item: &Value) -> bool {
    let button = &item["secondary"];
    row_has_arrow(item)
        || button.is_object()
            && !matches!(button["icon"].as_str(), Some("pin-outline" | "pin-filled"))
}

impl SidebarMenuPanel {
    pub(crate) fn new(items: Vec<Value>, anchor: Point<Pixels>) -> Self {
        Self {
            items,
            scroll: Default::default(),
            anchor,
            placement: SidebarMenuPlacement::Pointer,
            center_x: None,
            selected: None,
            tool: 0,
            pages: vec![],
            measured_height: None,
            child_item: None,
            max_height: None,
            search: None,
            space_drop: None,
            armed: None,
            armed_at: None,
            quick_fit: None,
            whole_rows: false,
            measure: None,
            picker: None,
            hold: None,
            #[cfg(test)]
            back_to_top: 0,
        }
    }

    /// Moves the quick-row tiles that don't fit the panel's width in `sidebar` to regular rows
    /// under the row (gx-core `fit_quick_rows`, CDXC:ContextMenus 2026-11-29), and puts them back
    /// when the panel widens. Returns whether anything the panel draws changed.
    pub(crate) fn fit_quick_tiles(
        &mut self,
        sidebar: Bounds<Pixels>,
        scale: f32,
        nested: bool,
    ) -> bool {
        use ghostex_gx_core::quick_tiles::{fit_quick_rows, quick_tiles_that_fit};
        if !self.items.iter().any(has_quick_tiles) {
            return false;
        }
        let width =
            (f32::from(self.bounds(sidebar, scale, nested).size.width) / scale.max(0.01)).round();
        let fit = quick_tiles_that_fit(width - QUICK_ROW_INSET);
        // `replace_items` keeps the last fit, so an unchanged one has nothing to redo.
        if self.quick_fit == Some((width, fit)) {
            return false;
        }
        let fit_changed = self.quick_fit.is_none_or(|(_, old)| old != fit);
        self.quick_fit = Some((width, fit));
        if !fit_changed || !fit_quick_rows(&mut self.items, fit) {
            // Only the tiles' widths changed, which a quick row's height reads.
            return true;
        }
        // The rows moved: indices into them no longer name the same row.
        self.selected = None;
        self.measured_height = None;
        self.child_item = None;
        true
    }

    /// Makes the panel searchable when its first row asks for it, with the first row picked as
    /// Quick Access's pickers start.
    pub(crate) fn with_requested_search(mut self) -> Self {
        self.search_if_requested();
        self
    }

    fn search_if_requested(&mut self) -> bool {
        self.search = self
            .items
            .first()
            .and_then(|item| item["search"]["placeholder"].as_str())
            .map(|placeholder| SidebarMenuSearch {
                placeholder: super::menus::menu_text(placeholder),
                query: String::new(),
                rows: self.items.clone(),
            });
        if self.search.is_some() {
            self.select_first_row();
        }
        self.search.is_some()
    }

    /// Puts a row's page in the menu's place, with a way back: a Back row, or, on a page with a
    /// filter field (a project list), the arrow before the field.
    pub(crate) fn open_page(&mut self, children: Vec<Value>) {
        let menu = match self.search.take() {
            Some(search) => search.rows,
            None => self.items.clone(),
        };
        self.pages.push(menu);
        self.scroll.set_offset(Point::default());
        self.replace_items(children);
        if !self.search_if_requested() {
            let children = std::mem::take(&mut self.items);
            self.replace_items(
                [
                    serde_json::json!({"label": "Back", "icon": "chevron-left", "back": true}),
                    serde_json::json!({"separator": true}),
                ]
                .into_iter()
                .chain(children)
                .collect(),
            );
        }
    }

    /// Goes back to the menu a page stands in. `false` when no page is open.
    pub(crate) fn close_page(&mut self) -> bool {
        let Some(menu) = self.pages.pop() else {
            return false;
        };
        self.scroll.set_offset(Point::default());
        self.replace_items(menu);
        self.search_if_requested();
        true
    }

    /// Whether what is shown is a page with a filter field.
    pub(crate) fn is_search_page(&self) -> bool {
        self.search.is_some() && !self.pages.is_empty()
    }

    /// Every row, also the ones the typed text leaves out.
    pub(crate) fn all_items(&self) -> &[Value] {
        (self.search.as_ref()).map_or(&self.items, |search| &search.rows)
    }

    pub(crate) fn select_first_row(&mut self) {
        self.selected = self.items.iter().position(|item| {
            item["separator"] != true
                && item["heading"] != true
                && item["disabled"] != true
                && item.get("quick").is_none()
                && item.get("tools").is_none()
        });
    }

    /// The icon buttons above the rows.
    pub(crate) fn tools(&self) -> Option<&[Value]> {
        self.items.first()?["tools"].as_array().map(Vec::as_slice)
    }

    /// What stands above the rows and doesn't scroll with them, before the zoom.
    pub(crate) fn head_height(&self) -> f32 {
        let field = self.search.as_ref().map(|_| SIDEBAR_MENU_SEARCH_HEIGHT);
        let tools = self.tools().map(|_| SIDEBAR_MENU_TOOLS_HEIGHT);
        field.unwrap_or(0.0) + tools.unwrap_or(0.0)
    }

    /// Moves the keyboard to the next icon button that works, `forward` or back; the first one
    /// that works when it comes to their row.
    pub(crate) fn move_tool(&mut self, forward: Option<bool>) {
        let Some(tools) = self.tools() else { return };
        let works = |at: &usize| tools[*at]["disabled"] != true;
        let next = match forward {
            None => (0..tools.len()).find(works),
            Some(true) => (self.tool + 1..tools.len()).find(works),
            Some(false) => (0..self.tool.min(tools.len())).rev().find(works),
        };
        if let Some(next) = next {
            self.tool = next;
        }
    }

    /// Swaps the rows for the same ones as they are now, under the pointer: the keyboard stays on
    /// its row (by the rows' `id`), wherever that is, and the scroll where it was.
    pub(crate) fn replace_items_in_place(&mut self, items: Vec<Value>) {
        let id = (self.selected)
            .and_then(|at| self.items.get(at))
            .map(|item| item["id"].clone())
            .filter(Value::is_string);
        let selected = self.selected;
        let items = match &mut self.search {
            Some(search) => {
                search.rows = items;
                searched_menu_rows(&search.rows, &search.query)
            }
            None => items,
        };
        self.replace_items(items);
        self.selected = id
            .and_then(|id| self.items.iter().position(|item| item["id"] == id))
            .or_else(|| selected.and_then(|selected| self.selectable_near(selected)));
    }

    /// Folds or unfolds the rows its `fold` row holds.
    pub(crate) fn toggle_fold(&mut self) {
        let open = has_unfolded(self.all_items());
        let rows = with_fold(self.all_items().to_vec(), !open);
        self.replace_items_in_place(rows);
        // At the end of a long menu they unfold below its edge: as many as fit come into view.
        let head = self.items.iter().position(|item| item["fold"] == true);
        if let Some(head) = head {
            self.scroll.scroll_to_top_of_item(head);
        }
    }

    /// A row's height, before the zoom: a separator's, a heading's, or a selectable row's.
    ///
    /// CDXC:Sidebar 2026-11-01 DECISION:
    /// User, after the Unified filter dropdown's rows were made as tall as a session card: "wtf did you do with the height of the filter buttons here??? please fix! Each button's height needs to fit". Each row fits its own content: a one-line row is a compact menu row, as in the sidebar's other menus, and a row with a detail line (a project's machines, a remote Space's machine) gets just the height of its two lines. The X keeps a session row's hover button size. This supersedes the 2026-10-31 rule that matched rows to a Unified card. Other sidebar menus keep their rows as they were.
    pub(crate) fn item_height(&self, item: &Value) -> f32 {
        if self.picker.is_some() {
            crate::app::window::snooze_picker::SNOOZE_PICKER_HEIGHT
        } else if item["separator"] == true {
            SIDEBAR_MENU_SEPARATOR_HEIGHT
        } else if item["tools"].is_array() {
            // Above the rows (`head_height`).
            0.0
        } else if let Some(buttons) = item["quick"].as_array() {
            self.quick_row_height(buttons)
        } else if item["heading"] == true {
            SIDEBAR_MENU_HEADING_HEIGHT
        } else if item["callout"] == true {
            SIDEBAR_MENU_CALLOUT_ROW_HEIGHT
        } else if item["primary"] == true {
            SIDEBAR_MENU_PRIMARY_ROW_HEIGHT
        } else if (self.search.is_some() || item["twoLineRow"] == true)
            && item["detail"]
                .as_str()
                .is_some_and(|detail| !detail.is_empty())
        {
            // `twoLineRow`: a menu that is not searchable asks for the two-line height per row
            // (the folded computers button's, native_sidebar/machines.rs); the rest keep theirs.
            SIDEBAR_MENU_TWO_LINE_ROW_HEIGHT
        } else {
            SIDEBAR_MENU_ROW_HEIGHT
        }
    }

    /// What the rows below the scrolling ones add to the panel's height besides their own.
    pub(crate) fn foot_padding(&self) -> f32 {
        if self.items.iter().any(|item| item["foot"] == true) {
            SIDEBAR_MENU_FOOT_PADDING
        } else {
            0.0
        }
    }

    /// The letters its common actions are picked with (gx-core menu_letters.rs), read from the
    /// rows as they are now. A panel that narrows as the user types has none, nor has the Agent
    /// Launcher, whose rows are agents.
    ///
    /// CDXC:ContextMenus 2026-12-27 DECISION:
    /// User, pointing at the V beside Voice Call in the rail's ⋯ menu: "remove the v or hotkeys here pls in the 3 dots". That menu, and the menu of a link's row in it, shows no letters and picks nothing by one (`noLetters` on its rows). Every other menu keeps its letters.
    pub(crate) fn letters(&self) -> MenuRowLetters {
        if self.search.is_some()
            || self.picker.is_some()
            || self.is_agent_launcher()
            || no_letters(&self.items)
        {
            return MenuRowLetters::default();
        }
        MenuRowLetters::new(&self.items, super::menus::menu_text)
    }

    /// Whether this row's two-click button is waiting for its second click.
    pub(crate) fn row_is_armed(&self, item: &Value) -> bool {
        self.armed
            .as_ref()
            .is_some_and(|(armed, _)| confirm_id(item).as_ref() == Some(armed))
    }

    /// Whether this row's x is red, waiting for its second click.
    pub(crate) fn turn_off_is_armed(&self, item: &Value) -> bool {
        self.armed
            .as_ref()
            .is_some_and(|(armed, _)| turn_off_id(item).as_ref() == Some(armed))
    }

    /// The first row at or after `index` that can be picked, else the last one before it.
    pub(crate) fn selectable_near(&self, index: usize) -> Option<usize> {
        let enabled = |item: &Value| {
            item["separator"] != true
                && item["heading"] != true
                && item["disabled"] != true
                && item.get("quick").is_none()
                && item.get("tools").is_none()
        };
        let rows = || self.items.iter().enumerate();
        rows()
            .skip(index)
            .find(|(_, item)| enabled(item))
            .or_else(|| rows().rev().find(|(_, item)| enabled(item)))
            .map(|(index, _)| index)
    }

    /// The first click of a two-click button, or `false` when `item` has none.
    #[cfg(test)]
    pub(crate) fn arm_row(&mut self, item: &Value, arming: u64) -> bool {
        let Some(id) = confirm_id(item) else {
            return false;
        };
        self.armed = Some((id, arming));
        self.armed_at = Some(web_time::Instant::now());
        true
    }

    /// Whether this row reads "Are you sure?", waiting for its second click.
    pub(crate) fn row_confirm_is_armed(&self, item: &Value) -> bool {
        self.armed
            .as_ref()
            .is_some_and(|(armed, _)| row_confirm_id(item).as_ref() == Some(armed))
    }

    /// A click on a row or a two-click button that confirms in place (gx-core
    /// `confirm_in_place::confirm_press`): `id` is what it is armed by. Arms it on the first
    /// click (`arming` names the arming, for its timer), ignores a second one under 200 ms, and
    /// stands it down on the click that runs it.
    pub(super) fn press_confirm(
        &mut self,
        id: String,
        arming: u64,
    ) -> ghostex_gx_core::confirm_in_place::ConfirmPress {
        use ghostex_gx_core::confirm_in_place::{ConfirmPress, confirm_press};
        let since = self
            .armed
            .as_ref()
            .filter(|(armed, _)| *armed == id)
            .and(self.armed_at)
            .map(|at| at.elapsed());
        let press = confirm_press(since);
        match press {
            ConfirmPress::Arm => {
                self.armed = Some((id, arming));
                self.armed_at = Some(web_time::Instant::now());
            }
            ConfirmPress::Ignore => {}
            ConfirmPress::Run => self.armed = None,
        }
        press
    }

    /// A click on a row with `confirm`, or `None` when the row has none and runs at once.
    pub(crate) fn press_confirm_row(
        &mut self,
        item: &Value,
        arming: u64,
    ) -> Option<ghostex_gx_core::confirm_in_place::ConfirmPress> {
        let id = row_confirm_id(item)?;
        Some(self.press_confirm(id, arming))
    }

    /// A click on a row's two-click button, or `None` when it has none.
    pub(crate) fn press_confirm_secondary(
        &mut self,
        item: &Value,
        arming: u64,
    ) -> Option<ghostex_gx_core::confirm_in_place::ConfirmPress> {
        let id = confirm_id(item)?;
        Some(self.press_confirm(id, arming))
    }

    /// Takes the query to `query`: the rows narrow, the first one is picked and the list goes back
    /// to its top, for a new set of results.
    fn set_search_query(&mut self, query: String) {
        let Some(search) = &mut self.search else {
            return;
        };
        search.query = query;
        self.narrow_rows();
        self.select_first_row();
        // Enter takes a match, never what always stands below the list (New Space).
        if self.is_typed_into()
            && self
                .selected
                .is_some_and(|index| self.items[index]["foot"] == true)
        {
            self.selected = None;
        }
        self.scroll.scroll_to_item(0);
        #[cfg(test)]
        {
            self.back_to_top += 1;
        }
    }

    pub(crate) fn is_typed_into(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| !search.query.trim().is_empty())
    }

    /// Moves a Space's row next to another's, where the list stands. Returns the Spaces' order from
    /// before, or `None` when the row is there already.
    pub(crate) fn move_space_row(
        &mut self,
        id: &str,
        target: &str,
        after: bool,
    ) -> Option<Vec<String>> {
        // Typed into while a row was held: the rows left are not the whole list to put in order.
        if self.is_typed_into() {
            return None;
        }
        let space = |row: &Value| {
            row[super::menus::space_rows::DRAG_SPACE]
                .as_str()
                .map(str::to_owned)
        };
        let order: Vec<String> = self.items.iter().filter_map(space).collect();
        let mut rows = self.items.clone();
        let from = rows
            .iter()
            .position(|row| space(row).as_deref() == Some(id))?;
        // The menu's field hangs on whichever row is first.
        let field = rows[0].as_object_mut()?.remove("search");
        let row = rows.remove(from);
        let at = rows
            .iter()
            .position(|row| space(row).as_deref() == Some(target))?
            + usize::from(after);
        if at == from {
            return None;
        }
        rows.insert(at, row);
        if let Some(field) = field {
            rows[0]["search"] = field;
        }
        if let Some(search) = &mut self.search {
            search.rows = rows.clone();
        }
        self.items = rows;
        self.selected = Some(at);
        Some(order)
    }

    /// The rows the current query leaves. An armed button stands down because its row may have
    /// gone. The scroll position is the caller's to change.
    fn narrow_rows(&mut self) {
        let Some(search) = &self.search else {
            return;
        };
        let rows = searched_menu_rows(&search.rows, &search.query);
        self.replace_items(rows);
        self.armed = None;
    }

    /// A key for the search field; `true` when it changed the query. Backspace takes off a letter;
    /// text without a command modifier is typed, a space included.
    pub(crate) fn search_key(&mut self, keystroke: &gpui::Keystroke) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        let mut query = search.query.clone();
        if keystroke.key == "backspace" {
            if query.pop().is_none() {
                return false;
            }
        } else if !keystroke.modifiers.platform
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && let Some(text) = keystroke.key_char.as_deref()
            && text.chars().all(|character| !character.is_control())
        {
            query.push_str(text);
        } else {
            return false;
        }
        self.set_search_query(query);
        true
    }

    /// A row whose project has just been removed leaves the list, and the rest stay where they
    /// are: the query, the scroll position (the next layout only pulls it back if the list now
    /// ends above it) and the keyboard cursor's place.
    ///
    /// CDXC:Sidebar 2026-10-31 DECISION:
    /// User: "pleae dont scroll me to the top when i click on [the X] to confirm closing project". A removal is one row leaving a list you are working through, not new results, so it doesn't go through `set_search_query`'s return to the top.
    pub(crate) fn drop_confirmed_row(&mut self, item: &Value) {
        self.armed = None;
        let Some(id) = confirm_id(item) else {
            return;
        };
        let Some(search) = &mut self.search else {
            return;
        };
        search
            .rows
            .retain(|row| confirm_id(row).as_ref() != Some(&id));
        let selected = self.selected;
        self.narrow_rows();
        if let Some(selected) = selected {
            self.selected = self.selectable_near(selected);
        }
    }

    /// The rows the panel's width is worked out from, by page: all of them, so typing doesn't
    /// resize it.
    /// CDXC:ContextMenus 2026-11-07 WHY:
    /// A row that opens a page (Sort & Filter in the sidebar's ☰ menu) swaps the rows in place, and the panel used to refit to the page's labels, so the page opened wider and further left than the menu it replaced and the menu jumped sideways. The panel now fits the longest row of its first page and every page it can open, so each page keeps the same width and edges.
    fn width_pages(&self) -> Vec<&[Value]> {
        fn with_pages<'a>(rows: &'a [Value], out: &mut Vec<&'a [Value]>) {
            out.push(rows);
            for row in rows {
                if row["presentation"] == "page"
                    && let Some(children) = row["children"].as_array()
                {
                    with_pages(children, out);
                }
                // The rows a folded one holds: the menu keeps its width as they unfold.
                if let Some(folded) = row["folded"].as_array() {
                    out.push(folded);
                }
            }
        }
        let mut pages = Vec::new();
        with_pages(
            self.pages.first().map_or(self.all_items(), Vec::as_slice),
            &mut pages,
        );
        pages
    }

    pub(crate) fn replace_items(&mut self, items: Vec<Value>) {
        self.items = items;
        if let Some((_, fit)) = self.quick_fit {
            ghostex_gx_core::quick_tiles::fit_quick_rows(&mut self.items, fit);
        }
        self.selected = None;
        self.measured_height = None;
        self.child_item = None;
    }

    pub(crate) fn is_agent_launcher(&self) -> bool {
        self.items
            .first()
            .is_some_and(|item| item["menuStyle"] == "agentLauncher")
    }

    /// A quick row's height: one line of labels, or two when a label is wider than its tile
    /// ("Files & Links"); the tiles share the panel's width.
    pub(crate) fn quick_row_height(&self, buttons: &[Value]) -> f32 {
        let count = buttons.len().max(1) as f32;
        let width = self
            .quick_fit
            .map_or_else(|| self.fitted_width(), |(width, _)| width);
        let tile = (width - QUICK_ROW_INSET - 4.0 * (count - 1.0)) / count - 8.0;
        let wraps = buttons.iter().any(|button| {
            self.text_width(button["label"].as_str().unwrap_or_default(), 11.0) > tile
        });
        if wraps {
            SIDEBAR_MENU_QUICK_ROW_HEIGHT + QUICK_ROW_SECOND_LINE
        } else {
            SIDEBAR_MENU_QUICK_ROW_HEIGHT
        }
    }

    /// The width of `text` (as the menu shows it) at `size`, before the zoom.
    fn text_width(&self, text: &str, size: f32) -> f32 {
        let text = super::menus::menu_text(text);
        match &self.measure {
            Some(measure) => measure(&text, size),
            None => text.chars().count() as f32 * size * 0.58,
        }
    }

    /// CDXC:ContextMenus 2026-12-27 DECISION:
    /// User, of the sidebar's ☰ menu: "way too wide man". A menu is as wide as its longest row needs, measured in the menu's own font and language from the parts the row draws, and never narrower than 178px or wider than 400px, where the text is cut. Widths used to be guessed at 8px a letter from the English words, with room for an arrow and a key on every row, so menus were wide in English and still cut longer words in other languages. Everything a row can show counts (its letter or pin, "Are you sure?"), so the width doesn't change under the pointer.
    fn fitted_width(&self) -> f32 {
        if self.is_agent_launcher() {
            return super::agent_launcher_menu::AGENT_LAUNCHER_MENU_WIDTH;
        }
        if self.picker.is_some() {
            return crate::app::window::snooze_picker::SNOOZE_PICKER_WIDTH + QUICK_ROW_INSET;
        }
        let (rows, lit) = self.rows_width();
        let rows = rows.min(MENU_MAX_WIDTH);
        let lit = lit.min(MENU_MAX_WIDTH);
        // As wide as the button that opened it, and wider only for a text that needs it.
        if let Some(button) = self.button_width() {
            return if self.whole_rows {
                width_with_hidden_hotkeys(rows.max(button), lit)
            } else {
                button
            };
        }
        let min = if self.search.is_some() && self.pages.is_empty() {
            // The field's placeholder has to fit.
            260.0
        } else {
            MENU_MIN_WIDTH
        };
        // Rows that change under the pointer keep the width they had.
        let held = self.hold.map_or(0.0, |hold| hold.width);
        let resting = rows.max(self.tiles_width()).max(min);
        width_with_hidden_hotkeys(resting, lit).max(held).ceil()
    }

    /// The width its quick row needs: its tiles side by side, 4px apart, each wide enough for the
    /// longest word of any of them. Tiles a narrow panel moved to rows still count, so the width a
    /// fit is worked out from never changes with the fit.
    fn tiles_width(&self) -> f32 {
        let mut tiles = 0;
        let mut tile_width = QUICK_BUTTON_MIN_WIDTH;
        for item in self.width_pages().into_iter().flatten() {
            let quick = item["quick"].as_array().into_iter().flatten();
            let moved = ghostex_gx_core::quick_tiles::is_quick_overflow(item).then_some(item);
            for tile in quick.chain(moved) {
                tiles += 1;
                let label = super::menus::menu_text(tile["label"].as_str().unwrap_or_default());
                for word in label.split_whitespace() {
                    tile_width = tile_width.max(self.text_width(word, 11.0).ceil() + 10.0);
                }
            }
        }
        if tiles == 0 {
            return 0.0;
        }
        let tiles = tiles as f32;
        QUICK_ROW_INSET + tiles * tile_width + (tiles - 1.0) * 4.0
    }

    /// The width that shows the longest row whole, and the one that also shows the hotkeys that wait
    /// for the pointer.
    fn rows_width(&self) -> (f32, f32) {
        // Panel padding 6+6, border 1+1, row inset 10+10, and 2px for rounding.
        const CHROME: f32 = 36.0;
        let mut widest: f32 = 0.0;
        let mut lit: f32 = 0.0;
        for page in self.width_pages() {
            // A search page keeps the width of the menu it stands in, letters and all.
            let typed_in = self.search.is_some() && self.pages.is_empty();
            let letters = if typed_in || no_letters(page) {
                MenuRowLetters::default()
            } else {
                MenuRowLetters::new(page, super::menus::menu_text)
            };
            let end_column = page.iter().any(row_keeps_end_column);
            for (index, item) in page.iter().enumerate() {
                if item["separator"] == true || item["quick"].is_array() {
                    continue;
                }
                let hotkey = item["keyLabel"].as_str();
                let key = if hotkey_waits_for_pointer(hotkey) {
                    if item.get("turnOff").is_none() {
                        lit = lit.max(self.row_width(item, hotkey, false));
                    }
                    None
                } else {
                    menu_row_key(letters.letter(index, None), hotkey)
                };
                widest = widest.max(self.row_width(item, key.as_deref(), end_column));
            }
        }
        ((widest + CHROME).ceil(), (lit + CHROME).ceil())
    }

    /// What one row's parts take side by side, as menus/panels.rs draws them.
    fn row_width(&self, item: &Value, key: Option<&str>, end_column: bool) -> f32 {
        let text = |value: &Value, size| self.text_width(value.as_str().unwrap_or_default(), size);
        let heading = item["heading"] == true;
        let confirm = item["secondary"]["confirm"] == true;
        let hover_pin = row_has_hover_pin(item);

        let mut label = text(&item["label"], if heading { 11.0 } else { 13.0 });
        if item["primary"] == true {
            // Semibold runs wider.
            label *= 1.06;
        }
        if item["tag"].is_string() {
            // The chip's 5px of padding, its border and the 4px before it.
            label += 16.0 + text(&item["tag"], 11.0);
        }
        if item["suffix"].is_string() {
            let size = if order_menu_command(item).is_some() {
                13.0
            } else {
                11.0
            };
            label += 4.0 + text(&item["suffix"], size);
        }
        if item["confirm"] == true {
            let ask = ghostex_gx_core::confirm_in_place::question(item);
            label = label.max(self.text_width(ghostex_i18n::tr(ask), 13.0));
        }
        if item["callout"] != true {
            label = label.max(text(&item["detail"], 11.0));
        }

        let mut width = label;
        let mut part = |size: f32| width += size + ROW_GAP;
        let badge = item["badge"] == true;
        if !badge && (item["icon"].is_string() || item["iconPath"].is_string()) {
            part(16.0);
        }
        if item["imageDataUrl"].is_string() {
            part(16.0);
        }
        if item["color"].is_string() {
            part(if badge { 16.0 } else { 14.0 });
        }
        // "+1.3k −184" in 12px text, 6px apart (`commit_lines`).
        if let Some(lines) = item["lines"].as_array() {
            use super::project_status::compact_count;
            let counts = lines.iter().filter_map(Value::as_u64);
            let counts: Vec<_> = counts.filter(|lines| *lines > 0).collect();
            if !counts.is_empty() {
                let numbers = counts.iter().map(|lines| {
                    // Medium weight runs wider.
                    self.text_width(&format!("+{}", compact_count(*lines)), 12.0) * 1.04
                });
                part(numbers.sum::<f32>() + 6.0 * (counts.len() - 1) as f32);
            }
        }
        let key_width = key.map(|key| 8.0 + self.text_width(key, MENU_KEY_TEXT));
        let turn_off = item.get("turnOff").is_some();
        if turn_off && hover_pin {
            // Beside the x the pin is a button of its own: 22px, 4px of it in the row's padding.
            part(18.0);
        }
        match key_width {
            // Its x stands in the key's place, right of its pin.
            key if turn_off => part(key.unwrap_or(0.0).max(ROW_END_ICON)),
            Some(key) if hover_pin => part(key.max(ROW_END_ICON)),
            Some(key) => part(key),
            None if hover_pin => part(ROW_END_ICON),
            None => {}
        }
        if item["info"].is_string() {
            part(18.0);
        }
        if item["supportsChat"] == true {
            part(ROW_END_ICON);
        }
        // The row's start button and its ⋯, each 20px and 6px into the padding.
        for button in ["rowAction", "rowMenu"] {
            if item.get(button).is_some() {
                part(14.0);
            }
        }
        if let Some(button) = item.get("secondary").filter(|_| !hover_pin) {
            let label = text(&button["label"], 13.0);
            part(if confirm {
                17.0
            } else if label > 0.0 {
                27.0 + label
            } else {
                18.0
            });
        }
        let ticked = item["checked"] == true;
        // A row that can be ticked keeps the room for it, and for its "Only", in every state.
        let picks = item["picks"] == true;
        if (ticked && !confirm) || picks {
            part(ROW_END_ICON);
        }
        if picks {
            part(ONLY_PADDING * 2.0 + self.text_width(ONLY_LABEL, 11.0));
        }
        // A computer's icon, and the dot of a chat it hides: kept while it shows, so the list stays
        // as wide when it is hidden.
        let computer = item["computerIcon"].is_string();
        if computer {
            part(16.0);
        }
        if computer || item["wait"].is_string() {
            part(WAIT_DOT);
        }
        if item["fold"].is_boolean() {
            part(ROW_END_ICON);
        }
        // The arrow, or its column beside this row's key.
        let keeps_column = end_column
            && !heading
            && key.is_some()
            && !ticked
            && (hover_pin || item.get("secondary").is_none());
        if row_has_arrow(item) || keeps_column {
            part(ROW_END_ICON);
        }
        width
    }

    /// The width (before the zoom) of the button this menu matches, when it asks for that.
    pub(crate) fn button_width(&self) -> Option<f32> {
        let width = self.items.first()?["menuButtonWidth"].as_f64()?;
        Some(width as f32)
    }

    /// The middle this panel's submenus are centred on, when it is centred on a row itself.
    pub(crate) fn row_center(&self) -> Option<Pixels> {
        match self.placement {
            SidebarMenuPlacement::Attached {
                from,
                align: SidebarMenuAlign::Center,
                ..
            } => Some(from.center().x),
            _ => self.center_x,
        }
    }

    /// How tall the panel is with every row in sight: as measured, or an estimate before the first
    /// layout.
    pub(crate) fn wanted_height(&self, width: Pixels, scale: f32) -> Pixels {
        // A search page keeps its height while the typed text leaves fewer rows.
        if self.is_search_page() {
            let rows: f32 = (self.all_items().iter())
                .map(|item| self.item_height(item))
                .sum();
            return gpui::px(
                (14.0 + self.head_height() + rows).min(MENU_SEARCH_PAGE_HEIGHT) * scale,
            );
        }
        if let Some(height) = self.measured_height {
            return height;
        }
        if self.is_agent_launcher() {
            super::agent_launcher_menu::estimated_height(&self.items, width, scale)
        } else {
            gpui::px(
                (14.0
                    + self.head_height()
                    + self.foot_padding()
                    + self
                        .items
                        .iter()
                        .map(|item| self.item_height(item))
                        .sum::<f32>())
                    * scale,
            )
        }
    }

    /// CDXC:AgentLauncher 2026-09-19 DECISION:
    /// User: the GPUI Select Agent menu and its account page must fit every account without cutting off the last row, like the React sidebar.
    /// The panel takes the measured height of its rows; the per-row estimate only places the first frame, because two-line account rows and wrapped hints outgrow any fixed row height.
    pub(crate) fn bounds(
        &self,
        sidebar: Bounds<Pixels>,
        scale: f32,
        nested: bool,
    ) -> Bounds<Pixels> {
        let margin = gpui::px(12.0 * scale);
        let launcher = self.is_agent_launcher();
        let fitted_width = gpui::px(self.fitted_width() * scale);
        // A menu wider than the sidebar's inner width may come closer to its sides than `margin`,
        // so a label keeps its last letters beside its row's key.
        let side = if launcher {
            margin
        } else {
            gpui::px(4.0 * scale)
        };
        let center = self.center_x.unwrap_or(sidebar.center().x);
        // A row that must not be cut (`whole`: Copy Path on another computer) lets the menu grow
        // past the sidebar's right side, by what it needs.
        let sidebar = if self.items.iter().any(|item| item["whole"] == true) {
            Bounds {
                size: gpui::size(
                    sidebar.size.width.max(fitted_width + side * 2.0),
                    sidebar.size.height,
                ),
                ..sidebar
            }
        } else {
            sidebar
        };
        let width = fitted_width.min((sidebar.size.width - side * 2.0).max(gpui::px(0.0)));
        let wanted = self.wanted_height(width, scale);
        if let SidebarMenuPlacement::Beside {
            parent,
            row,
            room,
            gap,
        } = self.placement
        {
            // Beside the menu the panel has its own width and the room's height to fit in, not
            // the sidebar's.
            let height = wanted
                .min(self.max_height.unwrap_or(wanted))
                .min((room.size.height - margin * 2.0).max(gpui::px(0.0)));
            if let Some(origin) = submenu_origin_beside(
                parent,
                row,
                room,
                gap,
                gpui::px(6.0 * scale),
                margin,
                fitted_width,
                height,
            ) {
                // Held where it was, moved up only for rows that came back.
                let top = self.hold.map_or(origin.y, |hold| {
                    hold.top
                        .min(room.bottom() - height - margin)
                        .max(room.top() + margin)
                });
                return Bounds {
                    origin: Point::new(origin.x, top),
                    size: gpui::size(fitted_width, height),
                };
            }
        }
        let height = wanted.min((sidebar.size.height - margin * 2.0).max(gpui::px(0.0)));
        if let SidebarMenuPlacement::Attached {
            owner,
            from,
            align,
            gap,
        } = self.placement
        {
            // Still under its button, and past the sidebar's side only by what its rows need.
            let whole = if self.whole_rows {
                fitted_width
            } else {
                gpui::px(0.0)
            };
            let right = sidebar.right().max(sidebar.left() + side + whole);
            let width = width.max(whole);
            let left = match align {
                SidebarMenuAlign::Center => {
                    menu_left_centered(from.center().x, sidebar, side, width)
                }
                // No margin against the sidebar's sides: the owner sits inside them, and the
                // panel's edge has to meet the owner's exactly.
                SidebarMenuAlign::Left | SidebarMenuAlign::Right => menu_left_at_button(
                    from,
                    align == SidebarMenuAlign::Right,
                    sidebar.left(),
                    right,
                    width,
                ),
            };
            let below = owner.bottom() + gap;
            if let Some(max_height) = self.max_height {
                let room = (sidebar.bottom() - margin - below).max(gpui::px(0.0));
                return Bounds {
                    origin: Point::new(left, below),
                    size: gpui::size(width, height.min(max_height).min(room)),
                };
            }
            let above = owner.top() - gap - height;
            let top = if below + height <= sidebar.bottom() - margin {
                below
            } else if above >= sidebar.top() + margin {
                above
            } else if sidebar.bottom() - owner.bottom() >= owner.top() - sidebar.top() {
                below.min(sidebar.bottom() - height - margin)
            } else {
                above.max(sidebar.top() + margin)
            };
            return Bounds {
                origin: Point::new(left, top),
                size: gpui::size(width, height),
            };
        }
        // The React launcher sits right-aligned under its chevron; other sidebar menus are centered in the sidebar.
        let left = if launcher {
            (self.anchor.x - width)
                .min(sidebar.right() - width - margin)
                .max(sidebar.left() + margin)
        } else {
            menu_left_centered(center, sidebar, side, width)
        };
        Bounds {
            origin: Point::new(
                left,
                self.anchor
                    .y
                    .min(sidebar.bottom() - height - margin)
                    .max(sidebar.top() + margin),
            ),
            size: gpui::size(width, height),
        }
    }

    pub(crate) fn move_selection(&mut self, key: &str) {
        let enabled: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item["separator"] != true
                    && item["heading"] != true
                    && item["disabled"] != true
                    && item.get("quick").is_none()
                    && (item["tools"].as_array())
                        .is_none_or(|tools| tools.iter().any(|tool| tool["disabled"] != true))
            })
            .map(|(index, _)| index)
            .collect();
        if enabled.is_empty() {
            return;
        }
        let current = self
            .selected
            .and_then(|selected| enabled.iter().position(|index| *index == selected));
        let index = match key {
            "home" => 0,
            "end" => enabled.len() - 1,
            "up" => current
                .map(|index| (index + enabled.len() - 1) % enabled.len())
                .unwrap_or(enabled.len() - 1),
            _ => current
                .map(|index| (index + 1) % enabled.len())
                // The first Down goes to the first row, past the icon buttons.
                .unwrap_or_else(|| {
                    let row = |at: &usize| self.items[*at].get("tools").is_none();
                    enabled.iter().position(row).unwrap_or(0)
                }),
        };
        self.selected = Some(enabled[index]);
        self.move_tool(None);
        self.scroll.scroll_to_item(enabled[index]);
    }
}

impl SidebarMenuState {
    /// Opens a submenu, which measures its rows as the menu it opens from does.
    pub(super) fn push_panel(&mut self, mut panel: SidebarMenuPanel) {
        panel.measure = self.panels.first().and_then(|root| root.measure.clone());
        if self.hovered.is_some_and(|(at, _)| at >= self.panels.len()) {
            self.hovered = None;
        }
        self.panels.push(panel);
    }

    /// Whether the button `trigger` opened this menu.
    pub(crate) fn opened_by(&self, trigger: &str) -> bool {
        self.trigger.as_deref() == Some(trigger)
    }

    pub(crate) fn refresh(&mut self, snapshot: &super::model::NativeSidebarSnapshot) {
        let groups = snapshot.groups.iter().map(|group| &*group.menu);
        let collections = snapshot.collections.iter();
        let collections = collections.map(|collection| &*collection.menu);
        let more = std::iter::once(&snapshot.more_menu);
        self.refresh_from(more.chain(groups).chain(collections));
    }

    /// Brings the open menu's rows up to date with the same rows in `menus`.
    pub(crate) fn refresh_from<'a>(&mut self, menus: impl Iterator<Item = &'a Value>) {
        // Keep the order value current even on a saved page behind Back. A choice
        // submenu has no command of its own, but its first command is stable across picks.
        fn refresh_key(item: &Value) -> Option<String> {
            if let Some(command) = item.get("command") {
                return Some(command.to_string());
            }
            let label = item["label"].as_str().unwrap_or_default();
            if let Some(name) = computers_list_name(&item["children"]) {
                return Some(format!("computers:{name}"));
            }
            if item["children"].is_array() && label == ghostex_gx_core::SHOW_ONLY_TAGGED_LABEL {
                return Some(format!("submenu:{label}"));
            }
            order_menu_command(item).map(|command| format!("choice:{command}"))
        }
        fn collect(value: &Value, items: &mut std::collections::HashMap<String, Value>) {
            match value {
                Value::Array(values) => {
                    for value in values {
                        collect(value, items);
                    }
                }
                Value::Object(object) => {
                    if let Some(key) = refresh_key(value) {
                        items.insert(key, value.clone());
                    }
                    if let Some(children) = object.get("children") {
                        collect(children, items);
                    }
                }
                _ => {}
            }
        }
        let mut current = std::collections::HashMap::new();
        for menu in menus {
            collect(menu, &mut current);
        }
        /// Refreshes a row and every row of the submenu it carries: a submenu reopened from its
        /// row (Show only tagged, or a page after Back) draws that row's own copy of its rows.
        fn update(item: &mut Value, current: &std::collections::HashMap<String, Value>) {
            if let Some(updated) = refresh_key(item).and_then(|key| current.get(&key)) {
                // Its rows come and go with the computers.
                if computers_list_name(&item["children"]).is_some() {
                    item["suffix"] = updated["suffix"].clone();
                    item["children"] = updated["children"].clone();
                    return;
                }
                if item.get("children").is_some() && updated["suffix"].is_string() {
                    item["suffix"] = updated["suffix"].clone();
                }
                for key in ["label", "checked", "disabled"] {
                    if let Some(value) = updated.get(key) {
                        item[key] = value.clone();
                    }
                }
            }
            if let Some(children) = item.get_mut("children").and_then(Value::as_array_mut) {
                for child in children {
                    update(child, current);
                }
            }
        }
        for panel in &mut self.panels {
            let list = (panel.all_items().first())
                .and_then(|row| row[ghostex_gx_core::COMPUTERS_LIST_KEY].as_str())
                .and_then(|name| current.get(&format!("computers:{name}")))
                .and_then(|item| item["children"].as_array());
            if let Some(rows) = list {
                let rows = with_fold(rows.clone(), has_unfolded(panel.all_items()));
                if rows != panel.all_items() {
                    panel.replace_items_in_place(rows);
                }
                continue;
            }
            for item in panel
                .items
                .iter_mut()
                .chain(panel.pages.iter_mut().flatten())
            {
                update(item, &current);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    fn dropdown(rows: usize) -> SidebarMenuPanel {
        let items = (0..rows)
            .map(|row| serde_json::json!({"label": format!("Project {row}")}))
            .collect();
        let owner = Bounds::new(Point::new(px(8.0), px(40.0)), size(px(200.0), px(28.0)));
        SidebarMenuPanel {
            placement: SidebarMenuPlacement::Attached {
                owner,
                from: owner,
                align: SidebarMenuAlign::Left,
                gap: px(3.0),
            },
            max_height: Some(px(420.0)),
            ..SidebarMenuPanel::new(items, Point::default())
        }
    }

    fn sidebar(height: f32) -> Bounds<Pixels> {
        Bounds::new(Point::default(), size(px(300.0), px(height)))
    }

    #[test]
    fn a_menu_that_is_typed_in_has_no_letters() {
        let rows = vec![serde_json::json!({"label": "Rename", "command": {}})];
        let mut panel = SidebarMenuPanel::new(rows, Point::default());
        assert_eq!(panel.letters().picks('r'), Some((0, None)));
        panel.search = Some(SidebarMenuSearch {
            placeholder: "Search".into(),
            query: String::new(),
            rows: Vec::new(),
        });
        assert_eq!(panel.letters().picks('r'), None);
    }

    fn filter_rows() -> Vec<Value> {
        let remove = |key: &str| {
            serde_json::json!({
                "icon": "x",
                "label": "",
                "confirm": true,
                "command": {"type": "unifiedRemoveProject", "key": key},
            })
        };
        serde_json::json!([
            {
                "label": "All sessions",
                "searchHidden": true,
                "search": {"placeholder": "Search"},
                "command": {"type": "unifiedFilter", "kind": "clear"},
            },
            {"separator": true},
            {"label": "Machines", "heading": true},
            {"label": "Local", "command": {"kind": "machine", "key": "local"}},
            {"label": "Windows", "command": {"kind": "machine", "key": "windows"}},
            {"separator": true},
            {"label": "Spaces", "heading": true},
            {"label": "My Apps", "command": {"kind": "space", "key": "a"}},
            {"label": "Active", "detail": "Windows", "command": {"kind": "space", "key": "b"}},
            {"separator": true},
            {"label": "Projects", "heading": true},
            {"label": "Ghostex", "detail": "Local, Windows", "secondary": remove("ghostex"),
             "command": {"kind": "repo", "key": "ghostex"}},
            {"label": "my-apps", "secondary": remove("my-apps"),
             "command": {"kind": "repo", "key": "my-apps"}},
        ])
        .as_array()
        .unwrap()
        .clone()
    }

    fn labels(rows: &[Value]) -> Vec<&str> {
        rows.iter()
            .map(|row| {
                if row["separator"] == true {
                    "--"
                } else {
                    row["label"].as_str().unwrap_or_default()
                }
            })
            .collect()
    }

    fn searchable() -> SidebarMenuPanel {
        SidebarMenuPanel::new(filter_rows(), Point::default()).with_requested_search()
    }

    fn typed(text: &str) -> gpui::Keystroke {
        gpui::Keystroke {
            key: text.to_string(),
            key_char: Some(text.to_string()),
            ..Default::default()
        }
    }

    fn space_rows() -> Vec<Value> {
        let mut rows: Vec<Value> = ["Acme", "Old clock", "Client", "Notes"]
            .iter()
            .map(|name| serde_json::json!({"label": name, "dragSpace": name}))
            .collect();
        rows[0]["search"] = serde_json::json!({"placeholder": "Find", "startsFirst": true});
        rows.push(serde_json::json!({"separator": true, "foot": true}));
        rows.push(serde_json::json!({"label": "New Space", "foot": true}));
        rows
    }

    #[test]
    fn a_dragged_space_moves_alone_and_the_list_still_searches() {
        let mut panel =
            SidebarMenuPanel::new(space_rows(), Point::default()).with_requested_search();
        assert_eq!(panel.move_space_row("Client", "Old clock", true), None);
        let before = panel.move_space_row("Notes", "Acme", false);
        assert_eq!(before.unwrap(), ["Acme", "Old clock", "Client", "Notes"]);
        let moved = ["Notes", "Acme", "Old clock", "Client", "--", "New Space"];
        assert_eq!(labels(&panel.items), moved);
        assert!(panel.search_key(&typed("c")));
        assert_eq!(
            labels(&panel.items),
            ["Old clock", "Client", "Acme", "--", "New Space"]
        );
        assert!(panel.search_key(&typed("l")));
        assert_eq!(
            labels(&panel.items),
            ["Old clock", "Client", "--", "New Space"]
        );
        // Nothing is put in order while only some of the rows show, and Enter takes no New Space.
        assert_eq!(panel.move_space_row("Client", "Old clock", false), None);
        assert!(panel.search_key(&typed("z")));
        assert_eq!(labels(&panel.items), ["No matches", "--", "New Space"]);
        assert_eq!(panel.selected, None);
    }

    #[test]
    fn an_empty_query_leaves_every_row() {
        assert_eq!(
            labels(&searched_menu_rows(&filter_rows(), "  ")),
            labels(&filter_rows())
        );
    }

    #[test]
    fn typing_narrows_spaces_and_projects_under_their_own_headings() {
        assert_eq!(
            labels(&searched_menu_rows(&filter_rows(), "my")),
            ["Spaces", "My Apps", "--", "Projects", "my-apps"]
        );
    }

    #[test]
    fn typing_finds_another_machines_entries_by_its_name() {
        // Words match across a row's name and its machine, in any order and case.
        assert_eq!(
            labels(&searched_menu_rows(&filter_rows(), "WINDOWS act")),
            ["Spaces", "Active"]
        );
        assert_eq!(
            labels(&searched_menu_rows(&filter_rows(), "windows")),
            [
                "Machines", "Windows", "--", "Spaces", "Active", "--", "Projects", "Ghostex"
            ]
        );
    }

    #[test]
    fn nothing_matching_says_so_and_cannot_be_picked() {
        let rows = searched_menu_rows(&filter_rows(), "zzz");
        assert_eq!(labels(&rows), ["No matches"]);
        assert_eq!(rows[0]["disabled"], true);
    }

    fn with_text_search() -> Vec<Value> {
        let mut rows = filter_rows();
        rows[0]["search"]["submit"] = serde_json::json!({
            "label": "Search sessions for",
            "icon": "search",
            "command": {"type": "unifiedFilter", "kind": "text"},
        });
        rows
    }

    #[test]
    fn a_typed_text_is_offered_first_with_the_matches_under_it() {
        let rows = searched_menu_rows(&with_text_search(), " my ");
        assert_eq!(
            labels(&rows),
            [
                "Search sessions for \"my\"",
                "--",
                "Spaces",
                "My Apps",
                "--",
                "Projects",
                "my-apps"
            ]
        );
        assert_eq!(rows[0]["command"]["text"], "my");
    }

    #[test]
    fn a_text_nothing_matches_is_still_offered() {
        let rows = searched_menu_rows(&with_text_search(), "zzz");
        assert_eq!(labels(&rows), ["Search sessions for \"zzz\""]);
        assert_ne!(rows[0]["disabled"], true);
    }

    #[test]
    fn nothing_typed_offers_no_text() {
        assert_eq!(
            labels(&searched_menu_rows(&with_text_search(), "  ")),
            labels(&filter_rows())
        );
    }

    #[test]
    fn enter_takes_the_text_and_down_reaches_the_matches() {
        let mut panel =
            SidebarMenuPanel::new(with_text_search(), Point::default()).with_requested_search();
        panel.search_key(&typed("g"));
        assert_eq!(
            panel.items[panel.selected.unwrap()]["command"]["kind"],
            "text"
        );
        panel.move_selection("down");
        assert_eq!(panel.items[panel.selected.unwrap()]["label"], "Ghostex");
    }

    #[test]
    fn the_cursor_starts_on_the_first_row_and_follows_the_matches() {
        let mut panel = searchable();
        assert_eq!(panel.selected, Some(0));
        assert!(panel.search_key(&typed("g")));
        assert_eq!(panel.items[panel.selected.unwrap()]["label"], "Ghostex");
        assert!(panel.search_key(&gpui::Keystroke {
            key: "backspace".to_string(),
            ..Default::default()
        }));
        assert_eq!(panel.search.as_ref().unwrap().query, "");
        assert_eq!(
            panel.items[panel.selected.unwrap()]["label"],
            "All sessions"
        );
        // Nothing left to take off: Backspace is not the field's.
        assert!(!panel.search_key(&gpui::Keystroke {
            key: "backspace".to_string(),
            ..Default::default()
        }));
    }

    #[test]
    fn a_space_is_typed_and_a_command_key_is_not() {
        let mut panel = searchable();
        assert!(panel.search_key(&typed("a")));
        assert!(panel.search_key(&gpui::Keystroke {
            key: "space".to_string(),
            key_char: Some(" ".to_string()),
            ..Default::default()
        }));
        assert_eq!(panel.search.as_ref().unwrap().query, "a ");
        assert!(!panel.search_key(&gpui::Keystroke {
            key: "a".to_string(),
            key_char: Some("a".to_string()),
            modifiers: gpui::Modifiers {
                platform: true,
                ..Default::default()
            },
            ..Default::default()
        }));
        assert!(!panel.search_key(&gpui::Keystroke {
            key: "enter".to_string(),
            key_char: Some("\r".to_string()),
            ..Default::default()
        }));
    }

    #[test]
    fn a_panel_that_did_not_ask_for_search_is_left_alone() {
        let items = vec![serde_json::json!({"label": "Rename"})];
        let mut panel = SidebarMenuPanel::new(items, Point::default()).with_requested_search();
        assert!(panel.search.is_none());
        assert_eq!(panel.selected, None);
        assert!(!panel.search_key(&typed("r")));
    }

    #[test]
    fn typing_stands_an_armed_button_down() {
        let mut panel = searchable();
        let row = panel.items[11].clone();
        assert!(panel.arm_row(&row, 1));
        assert!(panel.row_is_armed(&row));
        assert!(!panel.row_is_armed(&panel.items[12].clone()));
        panel.search_key(&typed("g"));
        assert!(!panel.row_is_armed(&row));
    }

    #[test]
    fn only_a_row_with_a_confirm_button_arms() {
        let mut panel = searchable();
        let space = panel.items[7].clone();
        assert!(!panel.arm_row(&space, 1));
        assert!(panel.armed.is_none());
    }

    #[test]
    fn a_removed_row_leaves_and_the_query_stays() {
        let mut panel = searchable();
        panel.search_key(&typed("m"));
        panel.search_key(&typed("y"));
        let row = panel
            .items
            .iter()
            .find(|row| row["label"] == "my-apps")
            .unwrap()
            .clone();
        panel.arm_row(&row, 1);
        panel.drop_confirmed_row(&row);
        assert!(panel.armed.is_none());
        assert_eq!(labels(&panel.items), ["Spaces", "My Apps"]);
        assert_eq!(panel.search.as_ref().unwrap().query, "my");
        assert_eq!(panel.items[panel.selected.unwrap()]["label"], "My Apps");
        // A later search does not bring it back.
        panel.set_search_query(String::new());
        assert!(!panel.items.iter().any(|item| item["label"] == "my-apps"));
    }

    fn row_labelled(panel: &SidebarMenuPanel, label: &str) -> Value {
        panel
            .items
            .iter()
            .find(|row| row["label"] == label)
            .unwrap()
            .clone()
    }

    #[test]
    fn a_removal_keeps_the_scroll_where_typing_goes_back_to_the_top() {
        let mut panel = searchable();
        let scrolled = Point::new(px(0.0), px(-240.0));
        panel.scroll.set_offset(scrolled);
        let row = row_labelled(&panel, "Ghostex");
        panel.arm_row(&row, 1);
        panel.drop_confirmed_row(&row);
        assert_eq!(panel.back_to_top, 0, "the removal sent the list to its top");
        assert_eq!(panel.scroll.offset(), scrolled);
        panel.search_key(&typed("m"));
        assert_eq!(panel.back_to_top, 1);
    }

    #[test]
    fn removing_the_last_row_keeps_the_scroll_and_the_cursor_on_what_is_left() {
        let mut panel = searchable();
        let scrolled = Point::new(px(0.0), px(-240.0));
        panel.scroll.set_offset(scrolled);
        let last = row_labelled(&panel, "my-apps");
        panel.selected = panel.items.iter().position(|row| row["label"] == "my-apps");
        panel.arm_row(&last, 1);
        panel.drop_confirmed_row(&last);
        assert_eq!(panel.back_to_top, 0);
        assert_eq!(panel.scroll.offset(), scrolled);
        assert_eq!(panel.items[panel.selected.unwrap()]["label"], "Ghostex");
    }

    #[test]
    fn removing_a_row_in_a_search_keeps_the_scroll_too() {
        let mut panel = searchable();
        panel.search_key(&typed("m"));
        panel.search_key(&typed("y"));
        let resets = panel.back_to_top;
        let row = row_labelled(&panel, "my-apps");
        panel.drop_confirmed_row(&row);
        assert_eq!(panel.back_to_top, resets);
    }

    #[test]
    fn the_cursor_stays_in_place_after_a_removal_above_it() {
        let mut panel = searchable();
        let first = row_labelled(&panel, "Ghostex");
        panel.selected = panel.items.iter().position(|row| row["label"] == "Ghostex");
        panel.drop_confirmed_row(&first);
        // The row that was under it moved up into its place.
        assert_eq!(panel.items[panel.selected.unwrap()]["label"], "my-apps");
    }

    #[test]
    fn a_row_fits_its_content_and_other_menus_keep_theirs() {
        let panel = searchable();
        let one_line = row_labelled(&panel, "My Apps");
        let two_lines = row_labelled(&panel, "Ghostex");
        assert_eq!(panel.item_height(&one_line), SIDEBAR_MENU_ROW_HEIGHT);
        assert_eq!(
            panel.item_height(&two_lines),
            SIDEBAR_MENU_TWO_LINE_ROW_HEIGHT
        );
        let other = SidebarMenuPanel::new(
            vec![serde_json::json!({"label": "Agent", "detail": "Account"})],
            Point::default(),
        );
        assert_eq!(other.item_height(&other.items[0]), SIDEBAR_MENU_ROW_HEIGHT);
    }

    #[test]
    fn the_panels_height_counts_the_field_and_each_rows_own_height() {
        let mut panel = searchable();
        panel.search_key(&typed("a"));
        panel.search_key(&typed("c"));
        panel.search_key(&typed("t"));
        // Spaces, then Active with its machine on a second line.
        let rows = SIDEBAR_MENU_HEADING_HEIGHT + SIDEBAR_MENU_TWO_LINE_ROW_HEIGHT;
        let expected = 14.0 + SIDEBAR_MENU_SEARCH_HEIGHT + rows;
        assert_eq!(
            panel.bounds(sidebar(1000.0), 1.0, false).size.height,
            px(expected)
        );
        // The zoom scales all of it.
        assert_eq!(
            panel.bounds(sidebar(1000.0), 1.5, false).size.height,
            px(expected * 1.5)
        );
    }

    #[test]
    fn a_tall_filter_dropdown_stops_at_its_cap_and_never_passes_the_window() {
        let owner = Bounds::new(Point::new(px(8.0), px(40.0)), size(px(200.0), px(28.0)));
        let mut panel = searchable();
        panel.placement = SidebarMenuPlacement::Attached {
            owner,
            from: owner,
            align: SidebarMenuAlign::Left,
            gap: px(3.0),
        };
        panel.measured_height = Some(px(5000.0));
        panel.max_height = Some(px(675.0));
        let tall = panel.bounds(sidebar(900.0), 1.0, false);
        assert_eq!(tall.top(), px(71.0));
        assert_eq!(tall.size.height, px(675.0));
        // A short window: the room below wins.
        let short = panel.bounds(sidebar(500.0), 1.0, false);
        assert_eq!(short.bottom(), px(500.0 - 12.0));
    }

    #[test]
    fn the_width_does_not_change_as_rows_narrow() {
        let mut panel = searchable();
        let wide = panel.bounds(sidebar(1000.0), 1.0, false).size.width;
        panel.search_key(&typed("z"));
        assert_eq!(panel.bounds(sidebar(1000.0), 1.0, false).size.width, wide);
    }

    #[test]
    fn a_long_dropdown_hangs_under_its_button_and_stops_at_its_cap() {
        let bounds = dropdown(60).bounds(sidebar(1000.0), 1.0, false);
        assert_eq!(bounds.top(), px(71.0));
        assert_eq!(bounds.left(), px(8.0));
        assert_eq!(bounds.size.height, px(420.0));
    }

    #[test]
    fn a_short_dropdown_shrinks_to_its_rows() {
        let bounds = dropdown(3).bounds(sidebar(1000.0), 1.0, false);
        assert_eq!(bounds.top(), px(71.0));
        assert_eq!(bounds.size.height, px(14.0 + 3.0 * 34.0));
    }

    #[test]
    fn a_dropdown_never_runs_past_the_window() {
        let bounds = dropdown(60).bounds(sidebar(400.0), 1.0, false);
        assert_eq!(bounds.top(), px(71.0));
        assert_eq!(bounds.bottom(), px(400.0 - 12.0));
    }

    /// A row's own menu in `sidebar`, the row `left` and `right` points in from its sides.
    fn row_menu(sidebar: Bounds<Pixels>, left: f32, right: f32, scale: f32) -> SidebarMenuPanel {
        let row = Bounds::new(
            Point::new(sidebar.left() + px(left * scale), px(100.0)),
            size(
                sidebar.size.width - px((left + right) * scale),
                px(32.0 * scale),
            ),
        );
        let items = ["New chat here", "Rename", "Move to Space", "Hide"]
            .map(|label| serde_json::json!({ "label": label }))
            .to_vec();
        SidebarMenuPanel {
            placement: SidebarMenuPlacement::Attached {
                owner: row,
                from: row,
                align: SidebarMenuAlign::Center,
                gap: px(3.0 * scale),
            },
            ..SidebarMenuPanel::new(items, Point::default())
        }
    }

    fn assert_near(a: Pixels, b: Pixels) {
        assert!((a - b).abs() < px(0.01), "{a:?} is not {b:?}");
    }

    #[test]
    fn a_rows_menu_is_centered_on_the_row() {
        // The sidebar on the window's left and right, at zoom 1 and 2; the row's sides differ by
        // the scrollbar's room.
        for (x, scale) in [(0.0, 1.0), (48.0, 1.0), (1300.0, 1.0), (48.0, 2.0)] {
            let sidebar = Bounds::new(
                Point::new(px(x), px(0.0)),
                size(px(342.0 * scale), px(900.0 * scale)),
            );
            let panel = row_menu(sidebar, 12.0, 18.0, scale);
            let menu = panel.bounds(sidebar, scale, false);
            let row = sidebar.center().x - px(3.0 * scale);
            assert_near(menu.center().x, row);
            // Its submenu sits on the same middle, not the sidebar's.
            let submenu = SidebarMenuPanel {
                center_x: panel.row_center(),
                ..SidebarMenuPanel::new(panel.items.clone(), Point::new(px(x), px(200.0)))
            };
            assert_near(submenu.bounds(sidebar, scale, true).center().x, row);
            assert_eq!(submenu.row_center(), panel.row_center());
        }
    }

    #[test]
    fn a_rows_menu_stays_inside_a_narrow_sidebar() {
        for (width, left, right) in [
            (160.0, 12.0, 18.0),
            (342.0, 4.0, 310.0),
            (342.0, 310.0, 4.0),
        ] {
            let sidebar = Bounds::new(Point::new(px(48.0), px(0.0)), size(px(width), px(900.0)));
            let menu = row_menu(sidebar, left, right, 1.0).bounds(sidebar, 1.0, false);
            assert!(menu.left() >= sidebar.left() + px(4.0));
            assert!(menu.right() <= sidebar.right() - px(4.0));
        }
    }

    #[test]
    fn a_whole_row_grows_the_menu_past_a_narrow_sidebar() {
        let sidebar = Bounds::new(Point::new(px(48.0), px(0.0)), size(px(180.0), px(900.0)));
        let mut panel = row_menu(sidebar, 12.0, 12.0, 1.0);
        panel.items[0] =
            serde_json::json!({"label": "Copy Path on The Computer in the Studio", "whole": true});
        for menu in [panel.bounds(sidebar, 1.0, false), {
            panel.placement = SidebarMenuPlacement::Pointer;
            panel.bounds(sidebar, 1.0, false)
        }] {
            assert_near(menu.size.width, px(panel.fitted_width()));
            assert!(menu.right() > sidebar.right());
            assert!(menu.left() >= sidebar.left());
        }
    }

    #[test]
    fn a_page_keeps_the_width_of_the_menu_it_replaces() {
        let page = serde_json::json!({
            "label": "Sort & Filter",
            "presentation": "page",
            "children": [{"label": "Hide Projects Without Sessions, a much longer label"}],
        });
        let root = vec![serde_json::json!({"label": "Add Project"}), page.clone()];
        let mut panel = SidebarMenuPanel::new(root.clone(), Point::default());
        let menu = panel.bounds(sidebar(1000.0), 1.0, false);
        panel.pages.push(root);
        panel.replace_items(
            std::iter::once(serde_json::json!({"label": "Back", "back": true}))
                .chain(page["children"].as_array().cloned().unwrap_or_default())
                .collect(),
        );
        let opened = panel.bounds(sidebar(1000.0), 1.0, false);
        assert_eq!(opened.size.width, menu.size.width);
        assert_eq!(opened.left(), menu.left());
    }
}
