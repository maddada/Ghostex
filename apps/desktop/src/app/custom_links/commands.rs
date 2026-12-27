//! What a link row, Add link… and a row's Edit… and Remove do, and saving the links.

use ghostex_gx_core::custom_links::{
    CUSTOM_LINK_COMMAND_TYPE, CUSTOM_LINKS_MAX, CUSTOM_LINKS_SETTING, CustomLink,
    custom_links_value,
};
use serde_json::{Map, Value, json};

use super::store::*;
use crate::app::claude_web::WebPlace;
use crate::app::core::*;

/// A new link id, unique enough for one person's links.
fn new_link_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

impl GhostexGpuiApp {
    /// A `customLink` command from the rail's ⋯ menu. Returns whether it was one.
    pub(crate) fn run_custom_link_command(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command["type"] != CUSTOM_LINK_COMMAND_TYPE {
            return false;
        }
        let id = command["id"].as_str().map(str::to_string);
        self.dismiss_native_sidebar_menu(cx);
        match (command["op"].as_str(), id) {
            (Some("open"), Some(id)) => {
                self.defer_in_main_window(cx, move |app, _window, cx| {
                    app.open_custom_link(&id, cx);
                });
            }
            (Some("add"), _) => self.open_gpui_custom_link_modal(
                None,
                crate::app::window::CustomLinkModalMode::Full,
                cx,
            ),
            (Some("edit"), Some(id)) => self.open_gpui_custom_link_modal(
                Some(&id),
                crate::app::window::CustomLinkModalMode::Full,
                cx,
            ),
            (Some("changeIcon"), Some(id)) => self.open_gpui_custom_link_modal(
                Some(&id),
                crate::app::window::CustomLinkModalMode::IconOnly,
                cx,
            ),
            (Some("remove"), Some(id)) => self.remove_custom_link_with_undo(&id, cx),
            _ => {}
        }
        true
    }

    /// Opens `id`'s page in the sessions column's place, the way Grok Bot's opens, or with the page
    /// already on, loads the link there.
    pub(crate) fn open_custom_link(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let Some(link) = saved_custom_link(id) else {
            return;
        };
        // Links open in the default browser while the built-in one is uninstalled
        // (CDXC:CefRuntime 2026-12-08 in app/helpers/web_runtime_removed.rs).
        if crate::app::helpers::web_runtime_removed::web_runtime_removed() {
            let _ = crate::app::helpers::gpui_open_external_http_url(&link.url);
            return;
        }
        set_custom_link_page_link(Some(&link.id));
        self.load_custom_link_page(&link.url, cx);
        if !self.show_web_place(WebPlace::Link, cx) {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Link could not open",
                "Open a project in this window first.",
                cx,
            );
        }
    }

    fn save_custom_links(&mut self, links: &[CustomLink], cx: &mut gpui::Context<Self>) {
        let mut patch = Map::new();
        patch.insert(CUSTOM_LINKS_SETTING.to_string(), custom_links_value(links));
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({ "patch": patch, "source": "customLinks" }),
            cx,
        );
    }

    /// The dialog's Add or Save: a new link goes last, an edited one keeps its place. An edited
    /// link whose page is on screen reloads on its new address.
    pub(crate) fn save_custom_link(
        &mut self,
        id: Option<String>,
        name: String,
        url: String,
        icon: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let icon = icon.map(|i| i.trim().to_string()).filter(|i| !i.is_empty());
        let mut links = saved_custom_links();
        match id.and_then(|id| links.iter_mut().find(|link| link.id == id)) {
            Some(link) => {
                let moved = link.url != url;
                let id = link.id.clone();
                link.name = name;
                link.url = url.clone();
                link.icon = icon;
                self.save_custom_links(&links, cx);
                let showing = custom_link_page_link().is_some_and(|link| link.id == id);
                if moved && showing && self.web_place_open(WebPlace::Link) {
                    self.load_custom_link_page(&url, cx);
                }
            }
            None => {
                if links.len() >= CUSTOM_LINKS_MAX {
                    links.remove(0);
                }
                links.push(CustomLink {
                    id: new_link_id(),
                    name,
                    url,
                    icon,
                });
                self.save_custom_links(&links, cx);
            }
        }
        cx.notify();
    }

    /// Removes `id` and shows a short notice whose Undo brings it back, its place on the rail too.
    pub(crate) fn remove_custom_link_with_undo(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let links = saved_custom_links();
        let Some(index) = links.iter().position(|link| link.id == id) else {
            return;
        };
        let link = links[index].clone();
        let place = self.rail_pin_place(
            &ghostex_gx_core::sidebar_rail::rail_link_pin_key(id),
            &crate::app::sidebar_rail::sidebar_rail_layout(),
        );
        self.remove_custom_link(id, cx);
        self.show_rail_undo(
            ghostex_i18n::tr("Link removed").to_string(),
            move |app, cx| {
                let mut links = saved_custom_links();
                if links.iter().any(|saved| saved.id == link.id) {
                    return;
                }
                links.insert(index.min(links.len()), link.clone());
                app.save_custom_links(&links, cx);
                if let Some(place) = &place {
                    app.put_rail_pin_back(place, cx);
                }
                app.refresh_sidebar_rail_more_menu(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// The link leaves the menu, and its page closes when it is on screen.
    pub(crate) fn remove_custom_link(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let mut links = saved_custom_links();
        let listed = links.len();
        links.retain(|link| link.id != id);
        if links.len() == listed {
            return;
        }
        let showing = custom_link_page_link().is_some_and(|link| link.id == id);
        self.save_custom_links(&links, cx);
        // Its rail pin goes with it (packages/gx-core/src/sidebar_rail.rs), preserving top/bottom
        // placement of all remaining pins.
        let pin = ghostex_gx_core::sidebar_rail::rail_link_pin_key(id);
        let layout = crate::app::sidebar_rail::sidebar_rail_layout();
        if layout.contains(&pin) {
            self.save_sidebar_rail_layout(&layout.without(&pin), cx);
        }
        if showing {
            set_custom_link_page_link(None);
            if self.web_place_open(WebPlace::Link) {
                self.close_web_place(WebPlace::Link, cx);
            }
            self.forget_custom_link_page(cx);
        }
        cx.notify();
    }
}
