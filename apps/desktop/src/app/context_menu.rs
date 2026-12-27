use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters};
use gpui::{AnyWindowHandle, SharedString, WeakEntity};
use gpui_component::{
    Root, Side,
    menu::{PopupMenu, PopupMenuItem},
};
use std::cell::Cell;
use std::rc::Rc;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::menu_letters::{menu_key_cell, menu_row_key};
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::titlebar::menu_picks::MenuPick;
use crate::app::titlebar::popup_menu_builders::titlebar_popup_menu_with_scroll_behavior;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;

/// A row's label or subtitle as the menu draws (and sizes) it: masked while Broadcast mode is on,
/// so a menu naming a project, session, worktree or path never shows it in full. The row's action
/// keeps the real value.
fn shown(text: impl Into<SharedString>) -> SharedString {
    let text = text.into();
    match crate::app::screenshot_mode::mask_for_screen(&text) {
        std::borrow::Cow::Owned(masked) => masked.into(),
        std::borrow::Cow::Borrowed(_) => text,
    }
}

/// Whether the row at `index` reads "Are you sure?" now.
fn row_is_armed(armed: &Cell<Option<(usize, web_time::Instant)>>, index: usize) -> bool {
    armed.get().is_some_and(|(armed, at)| {
        armed == index && at.elapsed() < ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_TIMEOUT
    })
}

/// A row with a `subtitle`: its label and the dimmed line under it.
const CONTEXT_MENU_SUBTITLE_ROW_HEIGHT: f32 = 46.0;
const CONTEXT_MENU_SUBTITLE_TEXT_SIZE: f32 = 11.5;

struct ContextMenuRow {
    label: SharedString,
    /// A dimmed second line under the label, cut with an ellipsis when it runs past the menu
    /// (`subtitle`).
    subtitle: Option<SharedString>,
    /// A leading glyph. A menu either gives every row one or none, so labels stay aligned.
    icon: Option<&'static str>,
    checked: bool,
    disabled: bool,
    /// Drawn in the destructive red and bold: an armed `confirm_in_place` row.
    destructive: bool,
    /// Asks "Are you sure?" in its own place before it runs (`confirm_in_place`).
    confirm: bool,
    action: Box<dyn gpui::Action>,
    /// Runs instead of `action` when set: a row that acts on something an action cannot carry
    /// (a Browser page's CEF menu, `menu_with_callback`).
    callback: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl ContextMenuRow {
    fn cloned(&self) -> Self {
        Self {
            label: self.label.clone(),
            subtitle: self.subtitle.clone(),
            icon: self.icon,
            checked: self.checked,
            disabled: self.disabled,
            destructive: self.destructive,
            confirm: self.confirm,
            action: self.action.boxed_clone(),
            callback: self.callback.clone(),
        }
    }
}

/// CDXC:ContextMenus 2026-09-27 WHY:
/// A submenu is a row kind rather than a second menu type so sizing, dispatch and dismissal stay in
/// one place, and it holds the same entries as the menu itself (ticks and separators included, for a
/// view tab's `Show in ▸`). Picking a submenu row reopens the menu in the same place showing that
/// submenu's rows, like the Kanban filters and Quick Access's Tag… do: the menu draws in a popup window
/// sized to itself, so gpui-component's flyout, which opens to the right of its row, was drawn outside
/// that window and never showed. Supersedes 2026-09-26, when submenus flew out.
enum ContextMenuEntry {
    Row(ContextMenuRow),
    /// A row with a ⋯ at its end that reopens the menu in place showing `more`: the row does
    /// one thing (open a drawing) and its ⋯ holds what else can be done to it (Canvas's switcher,
    /// CDXC:Canvas 2026-11-27 in app/canvas/menu.rs).
    RowWithMore {
        row: ContextMenuRow,
        more: Vec<ContextMenuEntry>,
    },
    Separator,
    Submenu {
        label: SharedString,
        icon: Option<&'static str>,
        disabled: bool,
        entries: Vec<ContextMenuEntry>,
    },
}

impl ContextMenuEntry {
    fn cloned(&self) -> Self {
        match self {
            Self::Row(row) => Self::Row(row.cloned()),
            Self::RowWithMore { row, more } => Self::RowWithMore {
                row: row.cloned(),
                more: more.iter().map(Self::cloned).collect(),
            },
            Self::Separator => Self::Separator,
            Self::Submenu {
                label,
                icon,
                disabled,
                entries,
            } => Self::Submenu {
                label: label.clone(),
                icon: *icon,
                disabled: *disabled,
                entries: entries.iter().map(Self::cloned).collect(),
            },
        }
    }
}

/// CDXC:ContextMenus 2026-09-11 DECISION:
/// User: convert titlebar, Agents-tab, command-tab, and other shell context menus to the shared GPUI popup so they stay above CEF on Linux, using the same menu across desktop platforms.
/// Size each menu to its labels so short menus such as Copy/Paste stay compact.
/// Menu contents and typed actions stay with their callers; the existing titlebar popup window owns layout, input, and dismissal.
#[derive(Default)]
pub(crate) struct GpuiContextMenu {
    entries: Vec<ContextMenuEntry>,
    source_window: Option<AnyWindowHandle>,
    source_focus: Option<FocusHandle>,
    /// Where the menu opened and for which app, so a submenu row can reopen it in the same place.
    app: Option<WeakEntity<GhostexGpuiApp>>,
    trigger_bounds: Option<Bounds<Pixels>>,
    /// Keeps the windows the menu was opened from free of tooltips while it is up.
    tooltips: Vec<gpui::TooltipSuppression>,
    /// The row (its index in `entries`) whose in-place confirmation took its first click, and
    /// when (`confirm_in_place`).
    armed: Rc<Cell<Option<(usize, web_time::Instant)>>>,
}

impl GpuiContextMenu {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Also hide `window`'s tooltips while the menu is up, for a trigger drawn in a child window
    /// (Docs' files list) whose menu is hosted over the main window.
    pub(crate) fn suppress_tooltips_in(mut self, window: &mut Window, cx: &mut App) -> Self {
        self.tooltips.push(Root::suppress_tooltips(window, cx));
        self
    }

    pub(crate) fn menu(
        self,
        label: impl Into<SharedString>,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.menu_with_disabled(label, false, action)
    }

    pub(crate) fn menu_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: None,
            checked: false,
            disabled,
            destructive: false,
            confirm: false,
            subtitle: None,
            action,
            callback: None,
        }));
        self
    }

    pub(crate) fn menu_with_icon(
        mut self,
        label: impl Into<SharedString>,
        icon: &'static str,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: Some(icon),
            checked: false,
            disabled,
            destructive: false,
            confirm: false,
            subtitle: None,
            action,
            callback: None,
        }));
        self
    }

    /// A row that runs `callback` in the window the menu opened from, for rows that act on
    /// something an action cannot carry (a Browser page's CEF menu).
    pub(crate) fn menu_with_callback(
        mut self,
        label: impl Into<SharedString>,
        disabled: bool,
        callback: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: None,
            checked: false,
            disabled,
            destructive: false,
            confirm: false,
            subtitle: None,
            action: Box::new(gpui::NoAction {}),
            callback: Some(Rc::new(callback)),
        }));
        self
    }

    /// A row with an optional leading icon and a check, running `callback` like
    /// `menu_with_callback`.
    pub(crate) fn menu_with_icon_check_callback(
        mut self,
        label: impl Into<SharedString>,
        icon: Option<&'static str>,
        checked: bool,
        callback: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon,
            checked,
            disabled: false,
            destructive: false,
            confirm: false,
            subtitle: None,
            action: Box::new(gpui::NoAction {}),
            callback: Some(Rc::new(callback)),
        }));
        self
    }

    /// Gives the row just added a ⋯ at its end that shows `more` in the menu's place.
    pub(crate) fn with_more(mut self, mut more: GpuiContextMenu) -> Self {
        more.trim_trailing_separators();
        if more.entries.is_empty() {
            return self;
        }
        if let Some(ContextMenuEntry::Row(_)) = self.entries.last() {
            let Some(ContextMenuEntry::Row(row)) = self.entries.pop() else {
                return self;
            };
            self.entries.push(ContextMenuEntry::RowWithMore {
                row,
                more: more.entries,
            });
        }
        self
    }

    /// The row just added asks "Are you sure?" in its own place before it runs: the first click
    /// arms it and the menu stays open, a second under 200 ms counts for nothing, and it stands
    /// down after 4 s (gx-core confirm_in_place.rs, CDXC:ContextMenus 2026-12-07). While armed it
    /// draws in the destructive red, bold.
    ///
    /// CDXC:ContextMenus 2026-10-10 DECISION:
    /// User: "please when i click on delete in the files list make confirm delete text show red color text not stay normal color and make it bold so it's noticeable". A menu row asking to confirm a destructive action draws its label and icon in the destructive red the native modals use for their destructive buttons (`titlebar_popup_menu_destructive`), bold, until it is confirmed or the menu closes. Since 2026-12-06 that row reads "Are you sure?" (CDXC:ContextMenus 2026-12-07 in gx-core confirm_in_place.rs).
    pub(crate) fn confirm_in_place(mut self) -> Self {
        if let Some(ContextMenuEntry::Row(row)) = self.entries.last_mut() {
            row.confirm = true;
        }
        self
    }

    /// Gives the row just added a dimmed second line, cut with an ellipsis when it is wider than
    /// the menu, which stays as wide as its labels.
    ///
    /// CDXC:ProjectBoard 2026-12-05 DECISION:
    /// User, of the Start work menu's "Send to coordinator (Acme coordinator)": "just dont mention the name of the coordinator here in the same row, put it in 2nd row as dimmed subtitle there and truncate if too long".
    pub(crate) fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        if let Some(ContextMenuEntry::Row(row)) = self.entries.last_mut() {
            row.subtitle = Some(shown(subtitle)).filter(|text| !text.is_empty());
        }
        self
    }

    pub(crate) fn menu_with_check(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: None,
            checked,
            disabled: false,
            destructive: false,
            confirm: false,
            subtitle: None,
            action,
            callback: None,
        }));
        self
    }

    /// A row with a leading icon and a tick: one of a few choices that each do something now (the
    /// board's Start work menu, whose tick marks the project's default).
    pub(crate) fn menu_with_icon_and_check(
        mut self,
        label: impl Into<SharedString>,
        icon: &'static str,
        checked: bool,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: Some(icon),
            checked,
            disabled,
            destructive: false,
            confirm: false,
            subtitle: None,
            action,
            callback: None,
        }));
        self
    }

    /// A row that can be both ticked and greyed out: the current choice of a list that cannot
    /// change right now.
    pub(crate) fn menu_with_check_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.entries.push(ContextMenuEntry::Row(ContextMenuRow {
            label: shown(label),
            icon: None,
            checked,
            disabled,
            destructive: false,
            confirm: false,
            subtitle: None,
            action,
            callback: None,
        }));
        self
    }

    /// A nested menu. An empty `rows` draws the parent row disabled rather than a submenu that opens
    /// onto nothing.
    pub(crate) fn submenu_with_icon(
        mut self,
        label: impl Into<SharedString>,
        icon: Option<&'static str>,
        rows: Vec<(SharedString, Box<dyn gpui::Action>)>,
    ) -> Self {
        let disabled = rows.is_empty();
        self.entries.push(ContextMenuEntry::Submenu {
            label: shown(label),
            icon,
            disabled,
            entries: rows
                .into_iter()
                .map(|(label, action)| {
                    ContextMenuEntry::Row(ContextMenuRow {
                        label: shown(label),
                        icon: None,
                        checked: false,
                        disabled: false,
                        destructive: false,
                        confirm: false,
                        subtitle: None,
                        action,
                        callback: None,
                    })
                })
                .collect(),
        });
        self
    }

    /// A nested menu built with the same row builders as this one, so its rows can carry ticks and
    /// separators. A submenu with nothing in it is left out rather than drawn disabled.
    pub(crate) fn submenu_menu(
        mut self,
        label: impl Into<SharedString>,
        mut submenu: GpuiContextMenu,
    ) -> Self {
        submenu.trim_trailing_separators();
        if submenu.entries.is_empty() {
            return self;
        }
        self.entries.push(ContextMenuEntry::Submenu {
            label: shown(label),
            icon: None,
            disabled: false,
            entries: submenu.entries,
        });
        self
    }

    fn trim_trailing_separators(&mut self) {
        while self
            .entries
            .last()
            .is_some_and(|entry| matches!(entry, ContextMenuEntry::Separator))
        {
            self.entries.pop();
        }
    }

    pub(crate) fn separator(mut self) -> Self {
        if self
            .entries
            .last()
            .is_some_and(|entry| !matches!(entry, ContextMenuEntry::Separator))
        {
            self.entries.push(ContextMenuEntry::Separator);
        }
        self
    }

    /// The window the menu opened over, once it is shown.
    pub(crate) fn source_window(&self) -> Option<AnyWindowHandle> {
        self.source_window
    }

    pub(crate) fn show(self, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        self.show_anchored(
            Bounds {
                origin: position,
                size: size(px(1.0), px(1.0)),
            },
            false,
            window,
            cx,
        );
    }

    /// CDXC:ContextMenus 2026-09-22 DECISION:
    /// User: the Browser profile button and the view strip's `+` open their menu like the "Browser pane actions menu" button: always below the button in a set position, never where the pointer landed, and clicking the button while its menu is open closes it.
    /// The button's bounds are the popup's trigger bounds, so the root's outside-click capture leaves that click to this toggle.
    pub(crate) fn toggle_below(
        self,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.show_anchored(trigger_bounds, true, window, cx);
    }

    fn show_anchored(
        mut self,
        trigger_bounds: Bounds<Pixels>,
        toggle: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.trim_trailing_separators();
        if self.entries.is_empty() {
            return;
        }
        let Some(root) = window.root::<Root>().flatten() else {
            return;
        };
        let view = root.read(cx).view().clone();
        // A popped-out tab window draws the app inside a root of its own
        // (app/side_panel_window/), so its menus find the app through that root.
        let app = match view.clone().downcast::<GhostexGpuiApp>() {
            Ok(app) => app,
            Err(_) => match view
                .downcast::<crate::app::side_panel_window::SidePanelWindowRoot>()
                .ok()
                .and_then(|root| root.read(cx).app())
            {
                Some(app) => app,
                None => return,
            },
        };
        self.show_for_app_anchored(app, trigger_bounds, toggle, window, cx);
    }

    pub(crate) fn show_for_app(
        self,
        app: Entity<GhostexGpuiApp>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.show_for_app_anchored(
            app,
            Bounds {
                origin: position,
                size: size(px(1.0), px(1.0)),
            },
            false,
            window,
            cx,
        );
    }

    /// `toggle_below` for a trigger drawn in another window than the app's own root, given in
    /// `window`'s coordinates.
    pub(crate) fn toggle_below_for_app(
        self,
        app: Entity<GhostexGpuiApp>,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.show_for_app_anchored(app, trigger_bounds, true, window, cx);
    }

    fn show_for_app_anchored(
        mut self,
        app: Entity<GhostexGpuiApp>,
        trigger_bounds: Bounds<Pixels>,
        toggle: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let source_window = Window::window_handle(window);
        self.source_window = Some(source_window);
        self.source_focus = window.focused(cx);
        self.app = Some(app.downgrade());
        self.trigger_bounds = Some(trigger_bounds);
        // Defer beyond the caller's entity borrow, including terminal-body callers.
        cx.defer(move |cx| {
            let _ = source_window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    if app.close_titlebar_popup_of_pressed_button(window, cx) {
                        return;
                    }
                    let already_open = toggle
                        && app.titlebar_popup_menu.as_ref().is_some_and(|state| {
                            state.kind == GpuiTitlebarPopupKind::ContextMenu
                                && state.trigger_bounds == trigger_bounds
                        });
                    app.close_gpui_titlebar_popup(None, window, cx);
                    if already_open {
                        return;
                    }
                    self.tooltips.push(Root::suppress_tooltips(window, cx));
                    app.context_menu = Some(self);
                    app.set_gpui_titlebar_popup_open(
                        GpuiTitlebarPopupKind::ContextMenu,
                        true,
                        Some(trigger_bounds),
                        window,
                        cx,
                    );
                })
            });
        });
    }

    fn row_width(row: &ContextMenuRow, window: &Window, extra: f32) -> f32 {
        let mut style = window.text_style();
        // A destructive row draws bold, which runs wider.
        if row.destructive || row.confirm {
            style.font_weight = gpui::FontWeight::BOLD;
        }
        let shape = |label: SharedString| {
            window.text_system().shape_line(
                label.clone(),
                px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE),
                &[style.to_run(label.len())],
                None,
            )
        };
        let mut line = shape(row.label.clone());
        // An armed row reads "Are you sure?" in the same place, so the menu fits that too.
        if row.confirm {
            let armed = shape(ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_LABEL.into());
            if armed.width > line.width {
                line = armed;
            }
        }
        // Shared menu geometry: 10px row insets, 6px outer padding, and a 1px border.
        let icon_width = if row.icon.is_some() {
            TITLEBAR_POPUP_MENU_ROW_ICON_SIZE + 8.0
        } else {
            0.0
        };
        // The 24px slack keeps the widest row whole: this measures with the main window's text style,
        // which can run narrower than the popup's, and with less slack "Browser Tab" drew as "Browser…".
        line.width.as_f32() + 34.0 + 24.0 + icon_width + extra
    }

    pub(crate) fn content_width(&self, window: &Window) -> f32 {
        let label_width = self
            .entries
            .iter()
            .map(|entry| match entry {
                ContextMenuEntry::Separator => 0.0,
                ContextMenuEntry::Row(row) => Self::row_width(row, window, 0.0),
                // Room for the ⋯ button.
                ContextMenuEntry::RowWithMore { row, .. } => Self::row_width(row, window, 30.0),
                ContextMenuEntry::Submenu { label, icon, .. } => Self::row_width(
                    &ContextMenuRow {
                        label: label.clone(),
                        icon: *icon,
                        checked: false,
                        disabled: false,
                        destructive: false,
                        confirm: false,
                        subtitle: None,
                        action: Box::new(gpui::NoAction {}),
                        callback: None,
                    },
                    window,
                    0.0,
                ),
            })
            .fold(0.0_f32, f32::max);
        // Every row's letter column and the arrows' or ticks', the gaps included.
        let keys_width = match self.marks_width() {
            // A tick's own room, which its row's label must not run into.
            0.0 if self.has_tick() => 54.0,
            0.0 => 26.0,
            marks => 34.0 + marks,
        };
        (label_width + keys_width)
            .ceil()
            .clamp(96.0, 400.0)
            .min((window.bounds().size.width.as_f32() - 16.0).max(0.0))
    }

    pub(crate) fn content_height(&self) -> f32 {
        titlebar_popup_menu_height_for_rows(
            &self
                .entries
                .iter()
                .map(|entry| match entry {
                    ContextMenuEntry::Separator => TITLEBAR_POPUP_MENU_SEPARATOR_HEIGHT,
                    ContextMenuEntry::Row(row) | ContextMenuEntry::RowWithMore { row, .. }
                        if row.subtitle.is_some() =>
                    {
                        CONTEXT_MENU_SUBTITLE_ROW_HEIGHT
                    }
                    _ => TITLEBAR_POPUP_MENU_ROW_HEIGHT,
                })
                .collect::<Vec<_>>(),
        )
    }

    /// The letter each entry is picked with (gx-core menu_letters.rs), by its place.
    fn letters(&self) -> Vec<Option<MenuLetter>> {
        let labels: Vec<_> = self
            .entries
            .iter()
            .map(|entry| match entry {
                ContextMenuEntry::Separator => None,
                ContextMenuEntry::Row(row) | ContextMenuEntry::RowWithMore { row, .. } => {
                    Some(MenuLabel::english(&row.label))
                }
                ContextMenuEntry::Submenu { label, .. } => Some(MenuLabel::english(label)),
            })
            .collect();
        menu_letters(&labels)
    }

    /// The width of the column right of the letters, in a menu with a submenu's arrow: the arrow's,
    /// or the popup's own tick's (its margin and size, less the row's gap) when a row is ticked too.
    /// Without an arrow the letters end at the right edge (helpers/menu_letters.rs `menu_key_cell`).
    fn marks_width(&self) -> f32 {
        if !self
            .entries
            .iter()
            .any(|entry| matches!(entry, ContextMenuEntry::Submenu { .. }))
        {
            0.0
        } else if self.has_tick() {
            20.0
        } else {
            12.0
        }
    }

    fn has_tick(&self) -> bool {
        self.entries.iter().any(|entry| {
            matches!(entry, ContextMenuEntry::Row(row) | ContextMenuEntry::RowWithMore { row, .. } if row.checked)
        })
    }

    /// What each letter does: what a click on its row does (titlebar/menu_picks.rs).
    pub(crate) fn picks(&self) -> Vec<MenuPick> {
        self.entries
            .iter()
            .zip(self.letters())
            .enumerate()
            .filter_map(|(index, (entry, letter))| {
                let letter = letter?.letter;
                match entry {
                    ContextMenuEntry::Row(row) | ContextMenuEntry::RowWithMore { row, .. }
                        if row.disabled =>
                    {
                        None
                    }
                    ContextMenuEntry::Row(row) if row.confirm => {
                        let armed = self.armed.clone();
                        Some(MenuPick {
                            letter,
                            armed: Rc::new(move || row_is_armed(&armed, index)),
                            press: self.confirm_press(index, row),
                        })
                    }
                    ContextMenuEntry::Row(row) | ContextMenuEntry::RowWithMore { row, .. } => {
                        let run = self.row_runner(row);
                        Some(MenuPick::new(letter, move |_, cx| {
                            run(cx);
                            true
                        }))
                    }
                    ContextMenuEntry::Submenu {
                        disabled: false,
                        entries,
                        ..
                    } => {
                        // Opening it closes this menu. Dismissing this one as well would arrive
                        // after the submenu opened, and the app would forget the submenu.
                        let open = self.reopen_with(entries);
                        Some(MenuPick::new(letter, move |window, cx| {
                            open(window, cx);
                            false
                        }))
                    }
                    ContextMenuEntry::Submenu { .. } | ContextMenuEntry::Separator => None,
                }
            })
            .collect()
    }

    fn row_element(
        label: SharedString,
        letter: Option<MenuLetter>,
        icon: Option<&'static str>,
        disabled: bool,
        chevron: bool,
        marks: f32,
        destructive: bool,
    ) -> PopupMenuItem {
        Self::row_element_with_more(
            label,
            letter,
            None,
            icon,
            disabled,
            chevron,
            marks,
            destructive,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn row_element_with_more(
        label: SharedString,
        letter: Option<MenuLetter>,
        subtitle: Option<SharedString>,
        icon: Option<&'static str>,
        disabled: bool,
        chevron: bool,
        marks: f32,
        destructive: bool,
        more: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    ) -> PopupMenuItem {
        PopupMenuItem::element(move |_, _| {
            Self::row_content(
                label.clone(),
                letter,
                subtitle.clone(),
                icon,
                disabled,
                chevron,
                marks,
                destructive,
                more.clone(),
            )
        })
    }

    /// A row's contents: its icon, label, subtitle, letter, chevron and ⋯.
    /// `marks` is the width of the arrows' and ticks' column (`marks_width`), kept in a row that
    /// has neither, so the letters line up.
    #[allow(clippy::too_many_arguments)]
    fn row_content(
        label: SharedString,
        letter: Option<MenuLetter>,
        subtitle: Option<SharedString>,
        icon: Option<&'static str>,
        disabled: bool,
        chevron: bool,
        marks: f32,
        destructive: bool,
        more: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    ) -> gpui::Div {
        {
            let letter = letter.filter(|_| !disabled);
            let ink = if destructive {
                titlebar_popup_menu_destructive()
            } else {
                titlebar_popup_menu_foreground()
            };
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .items_center()
                .min_h(px(if subtitle.is_some() {
                    CONTEXT_MENU_SUBTITLE_ROW_HEIGHT
                } else {
                    TITLEBAR_POPUP_MENU_ROW_HEIGHT
                }))
                .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
                .text_color(ink)
                .when(destructive, |row| row.font_weight(gpui::FontWeight::BOLD))
                .gap(px(8.0))
                .when(disabled, |row| row.opacity(0.42))
                // An empty icon keeps the row's place in a menu whose other rows have one
                // (Canvas's switcher ticks the open drawing where the icon goes).
                .when_some(icon, |row, icon| {
                    if icon.is_empty() {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(TITLEBAR_POPUP_MENU_ROW_ICON_SIZE)),
                        )
                    } else {
                        row.child(titlebar_svg_icon(
                            icon,
                            TITLEBAR_POPUP_MENU_ROW_ICON_SIZE,
                            ink,
                        ))
                    }
                })
                // The menu is sized to its widest label, so a label keeps its full width rather
                // than shrinking into an ellipsis ("Browser…" for "Browser Tab").
                .map(|row| match subtitle.clone() {
                    None => row.child(div().flex_none().child(label.clone())),
                    Some(subtitle) => row.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().flex_none().child(label.clone()))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(CONTEXT_MENU_SUBTITLE_TEXT_SIZE))
                                    .font_weight(gpui::FontWeight::NORMAL)
                                    .text_color(titlebar_popup_menu_foreground().opacity(0.55))
                                    .child(subtitle),
                            ),
                    ),
                })
                .child(div().flex_1())
                .children(
                    menu_row_key(letter, None)
                        .map(|key| menu_key_cell(key, titlebar_popup_menu_foreground(), 1.0)),
                )
                .when(chevron, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .ml(px((marks - 12.0).max(0.0)))
                            .opacity(0.6)
                            .child(titlebar_svg_icon(
                                TITLEBAR_ICON_CHEVRON_RIGHT,
                                12.0,
                                titlebar_popup_menu_foreground(),
                            )),
                    )
                })
                .when(marks > 0.0 && !chevron && more.is_none(), |row| {
                    row.child(div().flex_none().w(px(marks)))
                })
                .when_some(more.clone(), |row, more| {
                    row.child(
                        div()
                            .id("context-menu-row-more")
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.0))
                            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                            .opacity(0.7)
                            .hover(|button| button.opacity(1.0).bg(titlebar_button_hover_color()))
                            .child(titlebar_svg_icon(
                                "titlebar/dots.svg",
                                14.0,
                                titlebar_popup_menu_foreground(),
                            ))
                            // The row's own click must not run: this opens the row's ⋯ instead.
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                more(window, cx);
                            }),
                    )
                })
        }
    }

    /// CDXC:ContextMenus 2026-09-28 WHY:
    /// A row dispatches from the element that had focus when the menu opened, so handlers local to
    /// that element still see it. When that element is no longer drawn (the Code tab was closed
    /// while it held focus) or nothing had focus, GPUI starts the dispatch at the window root, above
    /// the app's `on_action` listeners, and the row did nothing: `+` → Code after closing Code. Those
    /// rows dispatch from the app's always-drawn `root_action_focus_handle` instead; menus opened
    /// from another window keep the old path because that handle is not drawn there. Whether the
    /// opener still reaches a handler is asked with `is_action_available_in` (an undrawn handle
    /// resolves to the window root), because the fallback handle sits on a zero-size leaf and no
    /// longer contains the rest of the body.
    fn popup_menu_item(&self, row: &ContextMenuRow, letter: Option<MenuLetter>) -> PopupMenuItem {
        self.popup_menu_item_with_more(row, letter, None)
    }

    fn popup_menu_item_with_more(
        &self,
        row: &ContextMenuRow,
        letter: Option<MenuLetter>,
        more: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    ) -> PopupMenuItem {
        let run = self.row_runner(row);
        Self::row_element_with_more(
            row.label.clone(),
            letter,
            row.subtitle.clone(),
            row.icon,
            row.disabled,
            false,
            // The popup draws a ticked row's tick there itself.
            if row.checked { 0.0 } else { self.marks_width() },
            row.destructive,
            more,
        )
        .disabled(row.disabled)
        .checked(row.checked)
        .on_click(move |_, _, cx| run(cx))
    }

    /// What picking `row` does: its callback or action, run from the window the menu opened over.
    fn row_runner(&self, row: &ContextMenuRow) -> Rc<dyn Fn(&mut App)> {
        let action = row.action.boxed_clone();
        let callback = row.callback.clone();
        let source_window = self.source_window;
        let source_focus = self.source_focus.clone();
        let app = self.app.clone();
        Rc::new(move |cx: &mut App| {
            let action = action.boxed_clone();
            let callback = callback.clone();
            let source_focus = source_focus.clone();
            let app = app.clone();
            // PopupMenu dismisses after this callback; dispatch afterward so an action
            // that opens another popup cannot have it closed by this menu's dismissal.
            cx.defer(move |cx| {
                let Some(source_window) = source_window else {
                    return;
                };
                if let Some(callback) = callback {
                    let _ = source_window.update(cx, |_, window, cx| callback(window, cx));
                    return;
                }
                let _ = source_window.update(cx, |_, window, cx| {
                    // Only the window the app itself draws has the handle to fall back to.
                    let root_focus = app.and_then(|app| app.upgrade()).filter(|app| {
                        window
                            .root::<Root>()
                            .flatten()
                            .is_some_and(|root| root.read(cx).view().entity_id() == app.entity_id())
                    });
                    let root_focus =
                        root_focus.map(|app| app.read(cx).root_action_focus_handle.clone());
                    let drawn_source_focus = source_focus.filter(|focus| {
                        root_focus.is_none()
                            || window.is_action_available_in(action.as_ref(), focus)
                    });
                    match (drawn_source_focus, root_focus) {
                        (Some(focus), _) => {
                            focus.focus(window, cx);
                            window.dispatch_action(action, cx);
                        }
                        (None, Some(root)) => root.dispatch_action(action.as_ref(), window, cx),
                        (None, None) => window.dispatch_action(action, cx),
                    }
                });
            });
        })
    }

    /// A press on the `confirm_in_place` row at `index`; true when it runs.
    fn confirm_press(
        &self,
        index: usize,
        row: &ContextMenuRow,
    ) -> Rc<dyn Fn(&mut Window, &mut App) -> bool> {
        use ghostex_gx_core::confirm_in_place::{
            CONFIRM_IN_PLACE_TIMEOUT, ConfirmPress, confirm_press,
        };
        let run = self.row_runner(row);
        let armed = self.armed.clone();
        Rc::new(move |window, cx| {
            let since = armed
                .get()
                .filter(|(armed, _)| *armed == index)
                .map(|(_, at)| at.elapsed());
            match confirm_press(since) {
                ConfirmPress::Arm => {
                    armed.set(Some((index, web_time::Instant::now())));
                    // Back to its label once the wait is over.
                    let handle = Window::window_handle(window);
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(CONFIRM_IN_PLACE_TIMEOUT)
                            .await;
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                    })
                    .detach();
                    window.refresh();
                    false
                }
                ConfirmPress::Ignore => false,
                ConfirmPress::Run => {
                    armed.set(None);
                    run(cx);
                    true
                }
            }
        })
    }

    /// A `confirm_in_place` row. The row takes its own clicks across its whole width (as a row's
    /// ⋯ takes its own), so the popup menu, which closes on every click it handles, never sees the
    /// first one and stays open while the row reads "Are you sure?"; the click that runs it closes
    /// the menu with the popup's own Cancel. Enter on the row reaches the popup instead, which
    /// closes the menu, so the keyboard's first Enter shows the menu again in the same place with
    /// the row armed.
    fn popup_confirm_item(
        &self,
        index: usize,
        row: &ContextMenuRow,
        letter: Option<MenuLetter>,
    ) -> PopupMenuItem {
        use ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_LABEL;
        let armed = self.armed.clone();
        let press = self.confirm_press(index, row);
        let reopen = self.reopen_armed();
        let keyboard_press = press.clone();
        let marks = if row.checked { 0.0 } else { self.marks_width() };
        let (label, subtitle, icon, disabled, destructive) = (
            row.label.clone(),
            row.subtitle.clone(),
            row.icon,
            row.disabled,
            row.destructive,
        );
        PopupMenuItem::element(move |_, _| {
            let is_armed = row_is_armed(&armed, index);
            let press = press.clone();
            Self::row_content(
                if is_armed {
                    CONFIRM_IN_PLACE_LABEL.into()
                } else {
                    label.clone()
                },
                letter.filter(|_| !is_armed),
                subtitle.clone(),
                icon,
                disabled,
                false,
                marks,
                destructive || is_armed,
                None,
            )
            .id(("context-menu-confirm-row", index))
            // Over the item's side padding too, so no part of the row reaches the popup's click.
            .mx(px(-TITLEBAR_POPUP_MENU_ITEM_PADDING_X))
            .px(px(TITLEBAR_POPUP_MENU_ITEM_PADDING_X))
            .when(!disabled, |row| {
                row.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if press(window, cx) {
                            window.dispatch_action(Box::new(gpui_base::actions::Cancel), cx);
                        }
                    })
            })
        })
        .disabled(row.disabled)
        .checked(row.checked)
        .on_click(move |_, window, cx| {
            if !keyboard_press(window, cx) {
                reopen(window, cx);
            }
        })
    }

    /// Shows this menu again in the same place with its armed row still armed, after the popup
    /// closed itself on a press it handled (`popup_confirm_item`).
    fn reopen_armed(&self) -> Rc<dyn Fn(&mut Window, &mut App)> {
        self.reopen_showing(&self.entries, Some(self.armed.clone()))
    }

    /// What a row's ⋯ does: closes this menu and opens `entries` in its place.
    fn reopen_with(&self, entries: &[ContextMenuEntry]) -> Rc<dyn Fn(&mut Window, &mut App)> {
        self.reopen_showing(entries, None)
    }

    /// Closes this menu and opens `entries` in its place, keeping `armed` when it is given.
    fn reopen_showing(
        &self,
        entries: &[ContextMenuEntry],
        armed: Option<Rc<Cell<Option<(usize, web_time::Instant)>>>>,
    ) -> Rc<dyn Fn(&mut Window, &mut App)> {
        let entries = Rc::new(
            entries
                .iter()
                .map(ContextMenuEntry::cloned)
                .collect::<Vec<_>>(),
        );
        let source_window = self.source_window;
        let source_focus = self.source_focus.clone();
        let app = self.app.clone();
        let trigger_bounds = self.trigger_bounds;
        Rc::new(move |_, cx| {
            let (Some(source_window), Some(app), Some(trigger_bounds)) = (
                source_window,
                app.as_ref().and_then(WeakEntity::upgrade),
                trigger_bounds,
            ) else {
                return;
            };
            let submenu = GpuiContextMenu {
                entries: entries.iter().map(ContextMenuEntry::cloned).collect(),
                armed: armed.clone().unwrap_or_default(),
                ..GpuiContextMenu::default()
            };
            let source_focus = source_focus.clone();
            cx.defer(move |cx| {
                let _ = source_window.update(cx, |_, window, cx| {
                    if let Some(focus) = source_focus {
                        focus.focus(window, cx);
                    }
                    submenu.show_for_app_anchored(app, trigger_bounds, false, window, cx);
                });
            });
        })
    }

    /// A submenu row: picking it reopens this menu where it was, showing the submenu's rows.
    fn popup_submenu_item(
        &self,
        label: &SharedString,
        letter: Option<MenuLetter>,
        icon: Option<&'static str>,
        entries: &[ContextMenuEntry],
    ) -> PopupMenuItem {
        let entries = entries
            .iter()
            .map(ContextMenuEntry::cloned)
            .collect::<Vec<_>>();
        let source_window = self.source_window;
        let source_focus = self.source_focus.clone();
        let app = self.app.clone();
        let trigger_bounds = self.trigger_bounds;
        let marks = self.marks_width();
        Self::row_element(label.clone(), letter, icon, false, true, marks, false).on_click(
            move |_, _, cx| {
                let (Some(source_window), Some(app), Some(trigger_bounds)) = (
                    source_window,
                    app.as_ref().and_then(WeakEntity::upgrade),
                    trigger_bounds,
                ) else {
                    return;
                };
                let submenu = GpuiContextMenu {
                    entries: entries.iter().map(ContextMenuEntry::cloned).collect(),
                    ..GpuiContextMenu::default()
                };
                let source_focus = source_focus.clone();
                // PopupMenu dismisses after this callback, so the submenu opens afterward.
                cx.defer(move |cx| {
                    let _ = source_window.update(cx, |_, window, cx| {
                        if let Some(focus) = source_focus {
                            focus.focus(window, cx);
                        }
                        submenu.show_for_app_anchored(app, trigger_bounds, false, window, cx);
                    });
                });
            },
        )
    }

    pub(crate) fn build(
        &self,
        menu: PopupMenu,
        width: f32,
        max_height: f32,
        scrollable: bool,
    ) -> PopupMenu {
        let mut menu =
            titlebar_popup_menu_with_scroll_behavior(menu, width, max_height, scrollable)
                .check_side(Side::Right);
        for (index, (entry, letter)) in self.entries.iter().zip(self.letters()).enumerate() {
            match entry {
                ContextMenuEntry::Separator => menu = menu.separator(),
                ContextMenuEntry::Row(row) if row.confirm => {
                    menu = menu.item(self.popup_confirm_item(index, row, letter))
                }
                ContextMenuEntry::Row(row) => menu = menu.item(self.popup_menu_item(row, letter)),
                ContextMenuEntry::RowWithMore { row, more } => {
                    menu = menu.item(self.popup_menu_item_with_more(
                        row,
                        letter,
                        Some(self.reopen_with(more)),
                    ))
                }
                ContextMenuEntry::Submenu {
                    label,
                    icon,
                    disabled,
                    entries,
                } => {
                    menu = if *disabled {
                        menu.item(
                            Self::row_element(label.clone(), None, *icon, true, false, 0.0, false)
                                .disabled(true),
                        )
                    } else {
                        menu.item(self.popup_submenu_item(label, letter, *icon, entries))
                    };
                }
            }
        }
        menu
    }
}
