//! The page's side of the Beads view's Board (the desktop's `app/native_kanban/`, compiled here
//! file by file): the project it shows (the store's active project on this computer), the context
//! its Beads calls run with, the board's menus drawn over the board itself, and honest answers for
//! what only the desktop app can do (the board's own window, installing Beads).
//!
//! CDXC:WebGpui 2026-11-10 WHY:
//! The desktop's board menus are child windows hung off the titlebar's popup machinery, which the page does not have; the board's menus are drawn here as an overlay inside the board, with the same rows and the same actions (`NativeKanbanAction`).

use std::cell::RefCell;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Action, AnyElement, AnyWindowHandle, App, Bounds, Context, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, anchored, deferred, div, point, px,
};

use crate::GhostexGpuiApp;
use crate::app::helpers::menu_letters::{menu_key_cell, menu_letter_reader, menu_row_key};
use crate::app::helpers::titlebar_svg_icon;
use crate::app::model::{GpuiRemoteGxserverRequestTarget, TitlebarMode};
use crate::app::native_kanban::actions::NativeKanbanAction;
use crate::app::native_kanban::palette::KanbanPalette;
use crate::app::native_kanban::state::{KanbanProject, KanbanProjectKey};
use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters};

/// The desktop's `ProjectBoardBridgeRuntimeContext` (`helpers/board_gxserver/project_board_bridge.rs`):
/// the project a Beads call is for. The page reaches only this computer's gxserver, so
/// `remote_machine_id` and `remote_target` stay empty.
#[derive(Clone)]
pub(crate) struct ProjectBoardBridgeRuntimeContext {
    pub(crate) project_id: Option<String>,
    pub(crate) project_path: String,
    pub(crate) remote_machine_id: Option<String>,
    pub(crate) remote_target: Option<GpuiRemoteGxserverRequestTarget>,
}

/// The board's own window (Open in New Window); a page never opens one.
#[allow(dead_code)]
pub(crate) struct KanbanDetachedWindow {
    pub(crate) window: AnyWindowHandle,
}

/// The first load's skeleton pulse: the desktop's `session_chat_skeleton::skeleton_pulse`, read
/// from the same shared skeleton file.
pub(crate) fn skeleton_pulse() -> (Duration, f32) {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Pulse {
        pulse_ms: u64,
        pulse_min_opacity: f32,
    }
    thread_local! {
        static PULSE: Option<(Duration, f32)> = serde_json::from_str::<Pulse>(include_str!(
            "../../../../../packages/gx-chat-core/visual/transcript-skeleton.json"
        ))
        .ok()
        .map(|pulse| (Duration::from_millis(pulse.pulse_ms), pulse.pulse_min_opacity));
    }
    PULSE.with(|pulse| pulse.unwrap_or((Duration::from_millis(1600), 0.5)))
}

#[derive(Clone)]
enum WebMenuRow {
    Item {
        label: SharedString,
        /// The dimmed second line (`GpuiContextMenu::subtitle`).
        subtitle: Option<SharedString>,
        icon: Option<&'static str>,
        checked: bool,
        disabled: bool,
        /// Asks "Are you sure?" in its own place first (`GpuiContextMenu::confirm_in_place`).
        confirm: bool,
        action: Option<NativeKanbanAction>,
    },
    Separator,
}

/// The menu open over the board: its rows, where it hangs, and the button bounds that toggle it.
#[derive(Clone)]
struct WebMenuState {
    rows: Vec<WebMenuRow>,
    position: Point<Pixels>,
    trigger: Option<Bounds<Pixels>>,
    /// The row that took the first press of its in-place confirmation, and when.
    armed: Option<(usize, web_time::Instant)>,
}

/// Reads Enter for as long as the board's menu is drawn, as `menu_letter_reader` reads its letters;
/// `answer` says whether the key was the menu's.
fn menu_enter_reader(
    id: &'static str,
    answer: impl Fn(&mut Window, &mut App) -> bool + 'static,
) -> impl IntoElement {
    gpui::canvas(
        move |_, window, cx| {
            window.use_keyed_state(id, cx, |window, cx| {
                let here = window.window_handle();
                cx.intercept_keystrokes(move |event, window, cx| {
                    let key = &event.keystroke;
                    if Window::window_handle(window) == here
                        && key.key == "enter"
                        && !key.modifiers.modified()
                        && answer(window, cx)
                    {
                        cx.stop_propagation();
                    }
                })
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

impl WebMenuState {
    /// The letter each row is picked with, as the desktop's `GpuiContextMenu` gives them.
    fn row_letters(&self) -> Vec<Option<MenuLetter>> {
        let labels: Vec<_> = self
            .rows
            .iter()
            .map(|row| match row {
                WebMenuRow::Item { label, .. } => Some(MenuLabel::english(label)),
                WebMenuRow::Separator => None,
            })
            .collect();
        menu_letters(&labels)
    }

    /// Whether row `index` reads "Are you sure?" now.
    fn row_is_armed(&self, index: usize) -> bool {
        self.armed.is_some_and(|(armed, at)| {
            armed == index
                && at.elapsed() < ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_TIMEOUT
        })
    }
}

thread_local! {
    /// The page is one thread; the board's menu functions build a menu without the app at hand
    /// (the desktop's `GpuiContextMenu` shape), so the open menu lives here until it is closed.
    static OPEN_MENU: RefCell<Option<WebMenuState>> = const { RefCell::new(None) };
}

/// The desktop's `GpuiContextMenu` builder, as far as the board uses it.
pub(crate) struct GpuiContextMenu {
    rows: Vec<WebMenuRow>,
}

impl GpuiContextMenu {
    pub(crate) fn new() -> Self {
        Self { rows: Vec::new() }
    }

    fn row(
        mut self,
        label: impl Into<SharedString>,
        icon: Option<&'static str>,
        checked: bool,
        disabled: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.rows.push(WebMenuRow::Item {
            label: label.into(),
            subtitle: None,
            icon,
            checked,
            disabled,
            confirm: false,
            action: action
                .as_any()
                .downcast_ref::<NativeKanbanAction>()
                .cloned(),
        });
        self
    }

    pub(crate) fn menu(self, label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        self.row(label, None, false, false, action)
    }

    pub(crate) fn menu_with_check(
        self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.row(label, None, checked, false, action)
    }

    pub(crate) fn menu_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: &'static str,
        disabled: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.row(label, Some(icon), false, disabled, action)
    }

    /// The board's Start work arrow menu: an icon and a tick on the project's default.
    pub(crate) fn menu_with_icon_and_check(
        self,
        label: impl Into<SharedString>,
        icon: &'static str,
        checked: bool,
        disabled: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.row(label, Some(icon), checked, disabled, action)
    }

    /// The desktop's `confirm_in_place`: the row just added asks "Are you sure?" in its own place
    /// before it runs (gx-core confirm_in_place.rs).
    pub(crate) fn confirm_in_place(mut self) -> Self {
        if let Some(WebMenuRow::Item { confirm, .. }) = self.rows.last_mut() {
            *confirm = true;
        }
        self
    }

    /// The desktop's dimmed second line under the row just added, cut with an ellipsis.
    pub(crate) fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        if let Some(WebMenuRow::Item { subtitle, .. }) = self.rows.last_mut() {
            *subtitle = Some(text.into()).filter(|text| !text.is_empty());
        }
        self
    }

    pub(crate) fn separator(mut self) -> Self {
        if self
            .rows
            .last()
            .is_some_and(|row| !matches!(row, WebMenuRow::Separator))
        {
            self.rows.push(WebMenuRow::Separator);
        }
        self
    }

    /// Opens the menu below `trigger`, or closes it when that button's menu is already open.
    pub(crate) fn toggle_below(self, trigger: Bounds<Pixels>, window: &mut Window, _cx: &mut App) {
        let already_open = OPEN_MENU
            .with(|open| open.borrow().as_ref().and_then(|menu| menu.trigger) == Some(trigger));
        self.open(
            (!already_open).then(|| WebMenuState {
                rows: Vec::new(),
                position: point(trigger.left(), trigger.bottom() + px(4.0)),
                trigger: Some(trigger),
                armed: None,
            }),
            window,
        );
    }

    /// Opens the menu at `position` (a card's right-click).
    pub(crate) fn show(self, position: Point<Pixels>, window: &mut Window, _cx: &mut App) {
        self.open(
            Some(WebMenuState {
                rows: Vec::new(),
                position,
                trigger: None,
                armed: None,
            }),
            window,
        );
    }

    fn open(mut self, state: Option<WebMenuState>, window: &mut Window) {
        while matches!(self.rows.last(), Some(WebMenuRow::Separator)) {
            self.rows.pop();
        }
        // A button near the window's bottom (the ticket panel's Start work arrow) opens its menu
        // above it, as the desktop's menus do, instead of under the edge.
        let height = px(self
            .rows
            .iter()
            .map(|row| match row {
                WebMenuRow::Item { subtitle, .. } if subtitle.is_some() => 42.0,
                WebMenuRow::Item { .. } => 28.0,
                WebMenuRow::Separator => 9.0,
            })
            .sum::<f32>()
            + 14.0);
        let window_height = window.viewport_size().height;
        let state = state
            .filter(|_| !self.rows.is_empty())
            .map(|state| WebMenuState {
                position: match state.trigger {
                    Some(trigger) if state.position.y + height > window_height => {
                        point(trigger.left(), trigger.top() - px(4.0) - height)
                    }
                    _ => state.position,
                },
                rows: self.rows,
                ..state
            });
        OPEN_MENU.with(|open| *open.borrow_mut() = state);
        window.refresh();
    }
}

fn close_menu() {
    OPEN_MENU.with(|open| open.borrow_mut().take());
}

/// A press on the open menu's row `index` that confirms in place: true when this press runs it
/// (gx-core confirm_in_place.rs).
fn press_confirm_row(index: usize, window: &mut Window, cx: &mut App) -> bool {
    use ghostex_gx_core::confirm_in_place::{
        CONFIRM_IN_PLACE_TIMEOUT, ConfirmPress, confirm_press,
    };
    let press = OPEN_MENU.with(|open| {
        let mut open = open.borrow_mut();
        let menu = open.as_mut()?;
        let since = menu
            .armed
            .filter(|(armed, _)| *armed == index)
            .map(|(_, at)| at.elapsed());
        let press = confirm_press(since);
        match press {
            ConfirmPress::Arm => menu.armed = Some((index, web_time::Instant::now())),
            ConfirmPress::Ignore => {}
            ConfirmPress::Run => menu.armed = None,
        }
        Some(press)
    });
    match press {
        Some(ConfirmPress::Arm) => {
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
        Some(ConfirmPress::Run) => true,
        _ => false,
    }
}

impl GhostexGpuiApp {
    /// The project the board shows: the store's active project, when it is on this computer and
    /// has a folder.
    pub(crate) fn native_kanban_project(&self) -> Option<KanbanProject> {
        let key = self.git_active_scoped_project_id()?;
        let scope = self.git_scope_for_project(&key).ok()?;
        if scope.is_remote() {
            return None;
        }
        Some(KanbanProject {
            key: KanbanProjectKey {
                project_id: Some(scope.project_id()),
                project_path: scope.path.clone()?,
                remote_machine_id: None,
            },
            display_name: scope.title,
        })
    }

    pub(crate) fn native_kanban_bridge_context(&self) -> Option<ProjectBoardBridgeRuntimeContext> {
        let project = self.native_kanban_project()?;
        Some(ProjectBoardBridgeRuntimeContext {
            project_id: project.key.project_id,
            project_path: project.key.project_path,
            remote_machine_id: None,
            remote_target: None,
        })
    }

    /// The page's text fields keep the keys on their own.
    pub(crate) fn native_kanban_input_focused(&mut self) {}

    /// The board polls while the Beads panel shows it (`native_kanban_shown`, set by the panel).
    pub(crate) fn native_kanban_visible(&self) -> bool {
        self.native_kanban_shown && self.native_kanban.project.is_some()
    }

    /// The page has no project editor surfaces to name.
    pub(crate) fn native_kanban_project_editor_id(&self) -> Option<String> {
        None
    }

    /// Updates `beadsCardStatusColors` for this browser page and redraws the board.
    pub(crate) fn native_kanban_set_card_status_colors(
        &mut self,
        style: crate::app::native_kanban::filters::KanbanCardStatusColors,
        cx: &mut Context<Self>,
    ) {
        let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        settings.insert(
            crate::app::native_kanban::filters::BEADS_CARD_STATUS_COLORS_SETTING.to_string(),
            serde_json::Value::String(style.setting_value().to_string()),
        );
        crate::shared_settings::install(settings);
        self.native_kanban_notify_appearance(cx);
    }

    /// The board never has a window of its own in a page.
    pub(crate) fn native_kanban_in_own_window(&self, _window: &Window) -> bool {
        false
    }

    pub(crate) fn native_kanban_sync_window_title(&mut self, _cx: &mut Context<Self>) {}

    /// Open in New Window is the desktop app's; the page never has the board out of its panel.
    #[allow(dead_code)] // for the Beads header's controls
    pub(crate) fn native_kanban_detached(&self) -> bool {
        false
    }

    #[allow(dead_code)] // for the Beads header's controls
    pub(crate) fn native_kanban_can_open_window(&self) -> bool {
        false
    }

    #[allow(dead_code)] // for the Beads header's controls
    pub(crate) fn native_kanban_open_window(&mut self, cx: &mut Context<Self>) {
        self.dispatch_gpui_app_modal_toast(
            "info",
            "Open the board in the Ghostex app",
            "A new window is only available in the app.",
            cx,
        );
    }

    /// A press on the board gives it the keyboard (the desktop routes it through the view
    /// panel's focus).
    pub(crate) fn focus_project_editor_surface(
        &mut self,
        _mode: TitlebarMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.default_prevented() {
            return;
        }
        if let Some(focus) = self.native_kanban.focus.clone() {
            window.focus(&focus, cx);
        }
    }

    /// The board's notice offers Install Beads; the page has nothing to read about it.
    pub(crate) fn native_kanban_fetch_beads_tool(&mut self, _cx: &mut Context<Self>) {
        self.native_kanban.beads_install.requested = true;
    }

    /// Installing Beads runs a download on the computer, which the Ghostex app does.
    pub(crate) fn native_kanban_install_beads(&mut self, cx: &mut Context<Self>) {
        self.dispatch_gpui_app_modal_toast(
            "info",
            "Install Beads in the Ghostex app",
            "The browser can't install tools on this computer.",
            cx,
        );
    }

    /// The board's agent and link requests, checked as the desktop checks them, to the store
    /// (`gx_store/create/board.rs`), which answers through
    /// `receive_sidebar_project_board_conversation_response_payload`.
    pub(crate) fn dispatch_gpui_project_board_conversation_request(
        &mut self,
        request: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let request_id_valid = request
            .get("requestId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .is_some_and(|value| {
                !value.is_empty()
                    && value.chars().count() <= crate::GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS
            });
        request_id_valid && self.gx_store_run_board_conversation_request(request, cx)
    }

    /// A press on row `index` of the board's menu.
    fn press_kanban_menu_row(
        &mut self,
        index: usize,
        confirm: bool,
        action: &NativeKanbanAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if confirm && !press_confirm_row(index, window, cx) {
            return;
        }
        close_menu();
        self.handle_native_kanban_action(action, window, cx);
    }

    /// An action's letter pressed while the board's menu is open: what a click on its row does.
    fn pick_kanban_menu_letter(
        &mut self,
        letter: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = OPEN_MENU.with(|open| open.borrow().clone()) else {
            return;
        };
        let picked = menu
            .row_letters()
            .iter()
            .position(|row| row.is_some_and(|row| row.letter == letter))
            .filter(|index| !menu.row_is_armed(*index));
        if let Some(index) = picked
            && let WebMenuRow::Item {
                disabled: false,
                confirm,
                action: Some(action),
                ..
            } = &menu.rows[index]
        {
            self.press_kanban_menu_row(index, *confirm, action, window, cx);
        }
    }

    /// Enter pressed while a row of the board's menu asks "Are you sure?": what a second click on
    /// it does. False when no row asks.
    fn answer_kanban_menu_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = OPEN_MENU.with(|open| open.borrow().clone()) else {
            return false;
        };
        let Some(index) = (0..menu.rows.len()).find(|index| menu.row_is_armed(*index)) else {
            return false;
        };
        if let WebMenuRow::Item {
            confirm,
            action: Some(action),
            ..
        } = &menu.rows[index]
        {
            self.press_kanban_menu_row(index, *confirm, action, window, cx);
        }
        true
    }

    /// The menu open over the board (Filters, card details, a card's right-click menu).
    pub(crate) fn native_kanban_menu_overlay(
        &self,
        p: &KanbanPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = OPEN_MENU.with(|open| open.borrow().clone())?;
        let hover = p.control_hover;
        let trigger = menu.trigger;
        let letters = menu.row_letters();
        let armed_row = (0..menu.rows.len()).find(|index| menu.row_is_armed(*index));
        let rows = menu
            .rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| match row {
                WebMenuRow::Separator => {
                    div().my(px(4.0)).h(px(1.0)).bg(p.border).into_any_element()
                }
                WebMenuRow::Item {
                    label,
                    subtitle,
                    icon,
                    checked,
                    disabled,
                    confirm,
                    action,
                } => {
                    let is_armed = confirm && armed_row == Some(index);
                    let letter = letters[index].filter(|_| !is_armed && !disabled);
                    let label: SharedString = if is_armed {
                        ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_LABEL.into()
                    } else {
                        label
                    };
                    div()
                        .id(ElementId::Name(format!("kanban-web-menu-{index}").into()))
                        .h(px(if subtitle.is_some() { 42.0 } else { 28.0 }))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(6.0))
                        .text_size(px(13.0))
                        .text_color(p.foreground)
                        .when(is_armed, |this| {
                            this.text_color(crate::app::helpers::titlebar_popup_menu_destructive())
                                .font_weight(gpui::FontWeight::BOLD)
                        })
                        .when(disabled, |this| this.opacity(0.45))
                        .when(!disabled, |this| {
                            this.cursor_pointer().hover(move |style| style.bg(hover))
                        })
                        .when_some(icon, |this, icon| {
                            this.child(titlebar_svg_icon(icon, 14.0, p.muted))
                        })
                        .child(match subtitle {
                            None => div().flex_1().truncate().child(label),
                            Some(subtitle) => div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(label))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(p.muted)
                                        .child(subtitle),
                                ),
                        })
                        .children(
                            menu_row_key(letter, None)
                                .map(|key| menu_key_cell(key, p.foreground.into(), 1.0)),
                        )
                        .when(checked, |this| {
                            this.child(titlebar_svg_icon("titlebar/check.svg", 14.0, p.muted))
                        })
                        .when_some(action.filter(|_| !disabled), |this, action| {
                            this.on_click(cx.listener(move |this, _, window, cx| {
                                this.press_kanban_menu_row(index, confirm, &action, window, cx);
                            }))
                        })
                        .into_any_element()
                }
            })
            .collect::<Vec<_>>();
        Some(
            deferred(
                anchored().position(menu.position).snap_to_window().child(
                    div()
                        .id("kanban-web-menu")
                        .min_w(px(200.0))
                        .max_w(px(320.0))
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .rounded(px(8.0))
                        // The menus' own opaque fill: the board's glass panel colour let the
                        // controls under the menu show through its rows.
                        .bg(crate::app::helpers::titlebar_popup_menu_background())
                        .children(crate::app::helpers::floating_glass_backdrop(
                            gpui::Corners::all(px(8.0)),
                            crate::app::helpers::titlebar_popup_menu_background(),
                            crate::app::helpers::chrome_uses_light_appearance(),
                        ))
                        .border_1()
                        .border_color(p.border_strong)
                        .font_family(p.font.clone())
                        // A press on the button that opened the menu is left to its toggle.
                        .on_mouse_down_out(cx.listener(
                            move |_, event: &gpui::MouseDownEvent, window, _| {
                                if trigger.is_some_and(|trigger| trigger.contains(&event.position))
                                {
                                    return;
                                }
                                close_menu();
                                window.refresh();
                            },
                        ))
                        .child(menu_letter_reader("kanban-web-menu-letters", {
                            let app = cx.weak_entity();
                            move |letter, window, cx| {
                                let _ = app.update(cx, |app, cx| {
                                    app.pick_kanban_menu_letter(letter, window, cx);
                                });
                            }
                        }))
                        .child(menu_enter_reader("kanban-web-menu-enter", {
                            let app = cx.weak_entity();
                            move |window, cx| {
                                app.update(cx, |app, cx| app.answer_kanban_menu_row(window, cx))
                                    .unwrap_or(false)
                            }
                        }))
                        .children(rows),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
