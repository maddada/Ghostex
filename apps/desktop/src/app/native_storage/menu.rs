//! Right click on the Storage page: everything that can be done with the folder, file or panel row
//! under the pointer, in the sidebar's own menu. On something selected it acts on the whole
//! selection. Remove… only opens the review (review.rs).

use gpui::{Bounds, Context, Pixels, Point, Window, point, px, size};
use serde_json::{Value, json};

use super::format;
use super::model::{Pick, StoragePage};
use super::selection::tile_pick;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::menus::SidebarMenuOpener;

/// The right click menu while it is open.
pub(super) struct OpenMenu {
    /// What it acts on, outlined on the map.
    pub(super) paths: Vec<String>,
    /// The menu opens a moment after the press that asks for it; before that it isn't "closed".
    seen: bool,
}

fn row(label: impl Into<String>, icon: &str, op: &str) -> Value {
    json!({
        "label": label.into(),
        "iconPath": format!("titlebar/{icon}.svg"),
        "command": { "type": "storageMenu", "op": op },
    })
}

fn separator() -> Value {
    json!({ "separator": true })
}

/// "3 selected, 12 GB", the bar's words too.
pub(super) fn selection_label(count: usize, bytes: u64) -> String {
    format!("{count} selected, {}", format::bytes(bytes))
}

impl StoragePage {
    /// Right click on tile `index` of the map, or on the bare map.
    pub(super) fn tile_menu(
        &mut self,
        index: Option<usize>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.current() else {
            return;
        };
        let tile = index.and_then(|index| self.tiles.get(index)).cloned();
        let open = tile
            .as_ref()
            .and_then(|tile| Some((self.folder_to_open(tile)?, tile.is_dir)));
        let picked = tile.as_ref().and_then(|tile| tile_pick(data, tile));
        self.show_menu(picked, open, true, position, window, cx);
    }

    /// Right click on a row of the panel.
    pub(super) fn row_menu(
        &mut self,
        path: String,
        pick: Pick,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_menu(Some((path, pick)), None, false, position, window, cx);
    }

    /// `open` is the folder Open goes into, and whether it is the thing itself (else the folder a
    /// file sits in).
    fn show_menu(
        &mut self,
        target: Option<(String, Pick)>,
        open: Option<(Vec<usize>, bool)>,
        on_map: bool,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = (target.as_ref().zip(self.current()))
            .is_some_and(|((path, _), data)| data.covered(path));
        let items = if selected {
            self.selection()
        } else {
            target.clone().into_iter().collect()
        };
        // Inside a selected folder the menu is that folder's, so Open would name the wrong one.
        let own = items.len() == 1 && target.as_ref().is_some_and(|(path, _)| *path == items[0].0);
        let mut rows = Vec::new();
        match items.as_slice() {
            [] => {}
            [(_, pick)] => rows.push(json!({
                "label": format!("{} \u{b7} {}", pick.title, format::bytes(pick.bytes)),
                "heading": true,
            })),
            many => rows.push(json!({
                "label": selection_label(many.len(), many.iter().map(|(_, pick)| pick.bytes).sum()),
                "heading": true,
            })),
        }
        self.menu_open = open
            .filter(|_| own || items.is_empty())
            .map(|(crumbs, itself)| {
                let mut entry = row(
                    if itself { "Open" } else { "Open its folder" },
                    "folder-open",
                    "open",
                );
                entry["keyLabel"] = json!("Enter");
                rows.push(entry);
                crumbs
            });
        if on_map && items.len() < 2 && self.can_go_up() {
            let mut entry = row("Go up", "arrow-up", "up");
            entry["keyLabel"] = json!("Backspace");
            rows.push(entry);
        }
        // Live pages have a name in place of a folder.
        let folders = items.iter().filter(|(_, pick)| !pick.live_pages).count();
        if folders > 0 {
            rows.push(separator());
            #[cfg(not(ghostex_web))]
            if folders == 1 && items.len() == 1 && self.selected == "local" {
                rows.push(row(
                    crate::app::path_links::REVEAL_LABEL,
                    "external-link",
                    "reveal",
                ));
            }
            rows.push(row(
                match folders {
                    1 => ghostex_gx_core::copy_path::copy_path_button(
                        self.other_computer_name().as_deref(),
                    ),
                    count => format!("Copy {count} paths"),
                },
                "copy",
                "copy",
            ));
        }
        if items.iter().any(|(_, pick)| pick.removable) {
            rows.push(separator());
            rows.push(match (selected, items.len()) {
                (false, _) => row("Select", "select-all", "select"),
                (true, 1) => row("Deselect", "x", "clear"),
                (true, _) => row("Clear selection", "x", "clear"),
            });
            rows.push(separator());
            let mut remove = row(
                match items.len() {
                    1 => "Remove\u{2026}".to_string(),
                    count => format!("Remove {count} items\u{2026}"),
                },
                "trash",
                "remove",
            );
            remove["danger"] = json!(true);
            rows.push(remove);
        }
        if items.is_empty() {
            rows.push(row("Rescan", "refresh", "rescan"));
        }
        self.menu = Some(OpenMenu {
            paths: items.iter().map(|(path, _)| path.clone()).collect(),
            seen: false,
        });
        self.menu_items = items;
        let region = self
            .page_bounds
            .get()
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()));
        // Hung from the pointer itself, so it opens there and flips up near the page's bottom.
        let mut opener = SidebarMenuOpener::below(Bounds::new(position, size(px(0.0), px(0.0))));
        opener.gap = 0.0;
        GhostexGpuiApp::show_native_menu_in_region(&Value::Array(rows), opener, region, window, cx);
        cx.notify();
    }

    /// Follows the menu, which the app holds: the outline goes when it closes.
    pub(super) fn watch_menu(app: &gpui::WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) {
        let Some(app) = app.upgrade() else {
            return;
        };
        cx.observe(&app, |this, app, cx| {
            let Some(menu) = this.menu.as_mut() else {
                return;
            };
            if app.read(cx).native_sidebar.menu.is_some() {
                menu.seen = true;
            } else if menu.seen {
                this.menu = None;
                cx.notify();
            }
        })
        .detach();
    }

    fn can_go_up(&self) -> bool {
        self.current().is_some_and(|data| {
            let separator = data.separator();
            !data.crumbs.is_empty()
                || (data.root.as_deref())
                    .is_some_and(|root| root.trim_end_matches(separator).contains(separator))
        })
    }

    fn run_menu(&mut self, op: &str, cx: &mut Context<Self>) {
        self.menu = None;
        let items = std::mem::take(&mut self.menu_items);
        match op {
            "open" => {
                if let Some(crumbs) = self.menu_open.take() {
                    self.open(crumbs, cx);
                }
            }
            "up" => {
                self.up(cx);
            }
            "rescan" => self.rescan(cx),
            "select" => {
                if let Some((path, pick)) = items.into_iter().next() {
                    self.toggle(path, pick, cx);
                }
            }
            "clear" => {
                self.clear_selection(cx);
            }
            "remove" => self.open_review(items, cx),
            "copy" => {
                let paths: Vec<String> = items
                    .into_iter()
                    .filter(|(_, pick)| !pick.live_pages)
                    .map(|(path, _)| path)
                    .collect();
                crate::app::helpers::gpui_copy_path_to_clipboard(
                    paths.join("\n"),
                    self.other_computer_name()
                        .as_deref()
                        .filter(|_| paths.len() == 1),
                    cx,
                );
            }
            #[cfg(not(ghostex_web))]
            "reveal" => {
                if let Some((path, _)) = items.into_iter().next() {
                    let app = self.app.clone();
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| app.reveal_storage_path(&path, cx));
                    });
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

impl GhostexGpuiApp {
    /// A row of the Storage page's menu (native_sidebar/actions.rs).
    pub(crate) fn run_storage_menu_command(&mut self, command: &Value, cx: &mut Context<Self>) {
        let (Some(page), Some(op)) = (self.storage_takeover.clone(), command["op"].as_str()) else {
            return;
        };
        page.update(cx, |page, cx| page.run_menu(op, cx));
    }

    #[cfg(not(ghostex_web))]
    fn reveal_storage_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let shown = crate::app::helpers::os_cli::open_target::gpui_reveal_path_in_finder(
            std::path::Path::new(path),
        );
        if let Err(message) = shown {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Couldn't show that folder",
                &message,
                cx,
            );
        }
    }
}
