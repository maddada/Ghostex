// The top bar's Updates list: what the update badge counts (app/updates/), with Update all and
// Open Updates… one click away. A row runs its own update and the list stays open on its spinner
// (rows drawn by updates_menu_rows.rs).

use gpui::Window;
use gpui_component::menu::PopupMenu;
use serde_json::{Value, json};

use super::popup_menu_builders::titlebar_popup_menu_with_scroll_behavior;
use super::updates_menu_rows::{
    UPDATES_MENU_HEADER_HEIGHT, updates_menu_header, updates_menu_item_row,
    updates_menu_update_all_row,
};
use crate::app::actions::*;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::popup_rows::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::titlebar_panels::*;

/// The list shows this many items; Open Updates… shows the rest.
const MAX_ROWS: usize = 8;

/// The items the open list was last built from: a refresh with nothing new leaves it alone, so a
/// tooltip being read doesn't vanish each time the watch reads the list.
static SHOWN_ITEMS: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn titlebar_updates_popup_content_height(rows: usize) -> f32 {
    let mut heights = vec![UPDATES_MENU_HEADER_HEIGHT];
    heights.extend(std::iter::repeat_n(
        TITLEBAR_POPUP_MENU_ROW_HEIGHT,
        rows.min(MAX_ROWS),
    ));
    heights.push(TITLEBAR_POPUP_MENU_SEPARATOR_HEIGHT);
    heights.push(TITLEBAR_POPUP_MENU_ROW_HEIGHT);
    heights.push(TITLEBAR_POPUP_MENU_ROW_HEIGHT);
    titlebar_popup_menu_height_for_rows(&heights)
}

pub(crate) fn build_gpui_titlebar_updates_popup_menu(
    menu: PopupMenu,
    items: &[Value],
    width: f32,
    max_height: f32,
    scrollable: bool,
) -> PopupMenu {
    let mut menu = titlebar_popup_menu_with_scroll_behavior(menu, width, max_height, scrollable);
    *SHOWN_ITEMS.lock().unwrap_or_else(|e| e.into_inner()) = items.to_vec();
    let count = items.len();
    let failed = items
        .iter()
        .filter(|item| item["state"] == "failed")
        .count();
    let other_computers = items.iter().any(|item| {
        item["computer"]
            .as_str()
            .is_some_and(|computer| computer != crate::app::updates::THIS_COMPUTER)
    });
    // Password updates still to run, and the computers whose terminal Update all opens.
    let password: Vec<&Value> = items
        .iter()
        .filter(|item| {
            crate::app::updates::is_password_update(item)
                && matches!(item["state"].as_str(), Some("available" | "failed"))
        })
        .collect();
    let mut password_computers: Vec<String> = Vec::new();
    for item in &password {
        let computer = item["computerName"]
            .as_str()
            .filter(|_| item["computer"].as_str().is_some_and(|c| c != "local"))
            .unwrap_or("this computer")
            .to_string();
        if !password_computers.contains(&computer) {
            password_computers.push(computer);
        }
    }
    let password_line = match (password.len(), password_computers.as_slice()) {
        (0, _) => None,
        (count, [computer]) => Some(format!(
            "{count} need{} your password on {computer}.",
            if count == 1 { "s" } else { "" }
        )),
        (count, _) => Some(format!("{count} need your password on their computers.")),
    };
    let terminals = password_computers.len();
    // Disabled header row: the placeholder action the Git, Tips and Help menus use for labels.
    menu =
        menu.menu_element_with_disabled(Box::new(CopyGpuiTitlebarGitBranch), true, move |_, _| {
            updates_menu_header(count, failed, other_computers, password_line.clone(), width)
        });
    for item in items.iter().take(MAX_ROWS) {
        let item = item.clone();
        let id = item["id"].as_str().unwrap_or_default().to_string();
        menu = menu.menu_element(Box::new(RunGpuiTitlebarUpdateItem { id }), move |_, _| {
            updates_menu_item_row(&item, width)
        });
    }
    menu = menu.separator();
    menu = menu.menu_element(
        Box::new(RunGpuiTitlebarUpdates { update_all: true }),
        move |_, _| updates_menu_update_all_row(terminals),
    );
    menu.menu_element(
        Box::new(RunGpuiTitlebarUpdates { update_all: false }),
        |_, _| {
            titlebar_popup_standard_menu_row(
                "titlebar/settings.svg",
                TITLEBAR_POPUP_MENU_ROW_ICON_SIZE,
                "Open Updates…".to_string(),
                false,
            )
        },
    )
}

/// A newer Ghostex for this computer, which nothing has started to install yet.
fn is_new_ghostex(item: &Value) -> bool {
    item["id"] == "app" && item["state"] == "available"
}

impl GhostexGpuiApp {
    /// The update button's click: the Updates list, or the Ghostex update window while a new
    /// Ghostex is all there is (also before gxserver's list arrived).
    ///
    /// CDXC:Updates 2026-12-30 DECISION:
    /// User: "i want the update button to show the same notice we see in what's new not the full changelog this is to entice people to upgrade basically". So the button opens the update window, whose notice that is, when only Ghostex has an update, and Ghostex's row in the list opens it when others wait too. Before, the row installed at once and nobody saw what the new version brings. Update all still installs without asking, and a failed update's row still tries again.
    pub(crate) fn toggle_gpui_titlebar_updates_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let items = self.updates_badge_items();
        if items.iter().all(is_new_ghostex) {
            self.check_for_gpui_updates_from_any_window(window, cx);
            return;
        }
        let open = !self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Updates);
        let trigger_bounds = self.titlebar_update_button_bounds.get();
        self.set_gpui_titlebar_popup_open(
            GpuiTitlebarPopupKind::Updates,
            open,
            trigger_bounds,
            window,
            cx,
        );
    }

    /// A row of the Updates list: Update all runs the updates this list shows (never one it
    /// leaves out, such as Fast Computer Use's patch updates); every other row opens Settings >
    /// Updates.
    pub(crate) fn run_gpui_titlebar_updates(
        &mut self,
        update_all: bool,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        if update_all {
            let ids = self.titlebar_update_all_ids();
            if ids.is_empty() {
                // Nothing here can update with a click (another computer's password updates, a
                // manual one): the Updates page says what to do instead of the click doing nothing.
                self.defer_in_main_window(cx, |app, window, cx| {
                    app.close_gpui_titlebar_popup(Some(GpuiTitlebarPopupKind::Updates), window, cx);
                    app.run_gpui_titlebar_updates(false, Some(window), cx);
                });
                return;
            }
            self.install_updates(ids, cx);
            return;
        }
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = json!({
            "initialTab": "updates",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// An item row of the Updates list: Ghostex's own opens the update window; any other runs (or
    /// retries) its update while the list stays open,
    /// or opens Settings > Updates when only the page can finish it (Needs you, a manual update).
    pub(crate) fn run_gpui_titlebar_update_item(
        &mut self,
        id: &str,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let item = self
            .updates_badge_items()
            .into_iter()
            .find(|item| item["id"] == id);
        let Some(item) = item else {
            return;
        };
        if is_new_ghostex(&item) {
            // Deferred, as below.
            self.defer_in_main_window(cx, |app, window, cx| {
                app.close_gpui_titlebar_popup(Some(GpuiTitlebarPopupKind::Updates), window, cx);
                app.open_app_update_window(cx);
            });
            return;
        }
        // A password update's row opens its terminal, also while it waits (which brings it back).
        if crate::app::updates::is_password_update(&item) {
            self.install_updates(vec![id.to_string()], cx);
            return;
        }
        if item["state"] == "updating" {
            return;
        }
        if matches!(item["state"].as_str(), Some("available" | "failed"))
            && item["canUpdate"] == true
        {
            self.install_updates(vec![id.to_string()], cx);
            return;
        }
        // Deferred: this runs inside the list window's own action, which closing it would re-enter.
        self.defer_in_main_window(cx, |app, window, cx| {
            app.close_gpui_titlebar_popup(Some(GpuiTitlebarPopupKind::Updates), window, cx);
            app.run_gpui_titlebar_updates(false, Some(window), cx);
        });
    }

    /// Redraws an open Updates list from the latest list (its spinners and failures change while
    /// it is open), resized to its rows; closes it once nothing is left to show.
    pub(crate) fn refresh_open_updates_popup(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Updates) {
            return;
        }
        let items = self.updates_badge_items();
        if items.is_empty() {
            self.close_gpui_titlebar_popup(Some(GpuiTitlebarPopupKind::Updates), window, cx);
            return;
        }
        if *SHOWN_ITEMS.lock().unwrap_or_else(|e| e.into_inner()) == items {
            return;
        }
        let content_height = titlebar_updates_popup_content_height(items.len());
        self.rebuild_open_titlebar_menu(
            content_height,
            true,
            move |_, menu, width, max_height, scrollable| {
                build_gpui_titlebar_updates_popup_menu(menu, &items, width, max_height, scrollable)
            },
            window,
            cx,
        );
    }
}
