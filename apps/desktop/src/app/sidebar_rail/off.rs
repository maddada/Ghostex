//! The x on the rail's ⋯ rows, what it turns off, its Undo notice, and "Turned off" at the menu's
//! end. What each row's x means is gx-core's `sidebar_rail_off` (CDXC:Sidebar 2026-12-27 there).
//! The web build saves no settings, so its rows have no x, as they have no pin; it leaves out what
//! was turned off in the app.

use ghostex_gx_core::sidebar_rail_off::rail_is_off;

/// Whether rail item `key` was turned off from ⋯ and still is.
pub(crate) fn rail_item_off(key: &str) -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    rail_is_off(settings.object(), key)
}

#[cfg(not(ghostex_web))]
mod desktop {
    use std::rc::Rc;

    use ghostex_gx_core::sidebar_rail::{
        RAIL_COMMAND_TYPE, RAIL_MENU_PANELS, RailLayout, RailSection, rail_extension_pin_id,
        rail_item, rail_link_pin_id,
    };
    use ghostex_gx_core::sidebar_rail_off::{
        rail_can_turn_off, rail_is_off, rail_off_keys, rail_panel_id, rail_switch,
        rail_turn_off_hint, rail_turn_off_patch, rail_turn_on_patch,
    };
    use gpui::Context;
    use serde_json::{Map, Value, json};

    use crate::GhostexGpuiApp;
    use crate::app::claude_web::TakeoverPage;
    use crate::app::sidebar_rail::model::{sidebar_rail_kept, sidebar_rail_layout};
    use crate::app::window::toast::{
        GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast,
    };

    /// One notice at a time: what is turned off next replaces it, and "Turned off" keeps the rest.
    const TOAST_ID: &str = "sidebar-rail-off-undo";
    const UNDO_SHOWN_MS: u64 = 5_000;
    /// The trigger ⋯ opens its menu with (`open_sidebar_rail_more_menu`).
    const MORE_TRIGGER: &str = "rail-more";

    /// Where a pin was before it was removed.
    #[derive(Clone)]
    pub(crate) struct RailPinPlace {
        key: String,
        section: RailSection,
        index: usize,
        in_view: bool,
    }

    fn settings_now() -> Map<String, Value> {
        crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone()
    }

    fn command(op: &str, key: &str) -> Value {
        json!({ "type": RAIL_COMMAND_TYPE, "op": op, "key": key })
    }

    impl GhostexGpuiApp {
        /// `row` with the x of the entry `key`, when that can be turned off.
        pub(in crate::app::sidebar_rail) fn with_rail_turn_off(
            &self,
            mut row: Value,
            key: &str,
        ) -> Value {
            if rail_can_turn_off(key) {
                let running = match key {
                    "voiceCall" => self.voice_agent.active(),
                    "freefall" => self.freefall.active(),
                    _ => false,
                };
                row["turnOff"] = json!({
                    "hint": rail_turn_off_hint(key, running),
                    "command": command("turnOff", key),
                });
            }
            row
        }

        /// The menu's last row, "Turned off (3)": each thing turned off here, turned on again by a
        /// click. None while nothing is.
        pub(in crate::app::sidebar_rail) fn sidebar_rail_turned_off_row(&self) -> Option<Value> {
            let rows: Vec<Value> = rail_off_keys(&settings_now())
                .into_iter()
                .filter_map(|key| {
                    let mut row = self.rail_entry_face(&key)?;
                    row["command"] = command("turnOn", &key);
                    // The shared menu draws a suffix as given, so it is translated here.
                    row["suffix"] = json!(ghostex_i18n::tr("Turn on"));
                    row["keepOpen"] = json!(true);
                    Some(row)
                })
                .collect();
            if rows.is_empty() {
                return None;
            }
            let count = rows.len().to_string();
            Some(json!({
                "label": ghostex_i18n::tr_args("Turned off ({count})", &[("count", &count)]),
                "icon": "eye-off",
                "quiet": true,
                "turnedOff": true,
                "presentation": "beside",
                "children": rows,
            }))
        }

        /// The name and icon of the entry `key` as a menu row; None for an extension that is on or
        /// no longer installed.
        fn rail_entry_face(&self, key: &str) -> Option<Value> {
            if let Some(item) = rail_item(key) {
                return Some(super::super::menu::item_face_row(item));
            }
            if let Some(panel) = rail_panel_id(key) {
                let (label, icon, _) = RAIL_MENU_PANELS.iter().find(|(_, _, id)| *id == panel)?;
                return Some(json!({ "label": label, "icon": icon }));
            }
            let id = rail_extension_pin_id(key)?;
            let extension = self.extensions_snapshot.installed.get(id)?;
            if self.rail_extension_on(id, extension.enabled) {
                return None;
            }
            Some(json!({
                "label": extension.title,
                "imageDataUrl":
                    crate::app::native_sidebar::images::svg_data_url(&extension.icon_image),
            }))
        }

        /// Whether extension `id` is on: what was asked of gxserver from here until its answer
        /// arrives, else `enabled`, what it last said.
        pub(in crate::app::sidebar_rail) fn rail_extension_on(
            &self,
            id: &str,
            enabled: bool,
        ) -> bool {
            self.sidebar_rail
                .extensions_switching
                .get(id)
                .copied()
                .unwrap_or(enabled)
        }

        /// gxserver's list of extensions arrived, or a change of one did not go through (`failed`).
        pub(crate) fn sidebar_rail_extensions_answered(
            &mut self,
            failed: Option<&str>,
            cx: &mut Context<Self>,
        ) {
            if self.sidebar_rail.extensions_switching.is_empty() {
                return;
            }
            let installed = &self.extensions_snapshot.installed;
            self.sidebar_rail.extensions_switching.retain(|id, on| {
                failed != Some(id.as_str())
                    && installed
                        .get(id)
                        .is_some_and(|extension| extension.enabled != *on)
            });
            self.refresh_sidebar_rail_more_menu(cx);
        }

        fn set_rail_extension_on(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
            self.sidebar_rail
                .extensions_switching
                .insert(id.to_string(), on);
            self.set_extension_enabled(id.to_string(), on, cx);
        }

        fn save_rail_off(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
            self.handle_gpui_app_modal_update_settings_patch_message(
                &json!({ "patch": patch, "source": "rail:turnOff" }),
                cx,
            );
        }

        /// The second click on a row's x.
        pub(in crate::app::sidebar_rail) fn turn_rail_entry_off(
            &mut self,
            key: &str,
            cx: &mut Context<Self>,
        ) {
            if !rail_can_turn_off(key) {
                return;
            }
            if let Some(id) = rail_link_pin_id(key) {
                self.remove_custom_link_with_undo(id, cx);
                self.refresh_sidebar_rail_more_menu(cx);
                return;
            }
            let extension = rail_extension_pin_id(key);
            let name = match extension {
                Some(id) => self
                    .extensions_snapshot
                    .installed
                    .get(id)
                    .map(|extension| extension.title.clone()),
                None => self.rail_entry_face(key).and_then(|row| {
                    row["label"]
                        .as_str()
                        .map(ghostex_i18n::tr)
                        .map(str::to_string)
                }),
            };
            let Some(name) = name else {
                return;
            };
            self.leave_rail_entry_page(key, cx);
            let patch = rail_turn_off_patch(&settings_now(), key);
            self.save_rail_off(patch, cx);
            if let Some(id) = extension {
                self.set_rail_extension_on(id, false, cx);
            }
            // A thing without a switch is only out of sight, and the notice says so.
            let title = if extension.is_some() || rail_switch(key).is_some() {
                ghostex_i18n::tr_args("{name} turned off", &[("name", &name)])
            } else {
                ghostex_i18n::tr_args("{name} hidden", &[("name", &name)])
            };
            let key = key.to_string();
            self.show_rail_undo(title, move |app, cx| app.turn_rail_entry_on(&key, cx), cx);
            self.refresh_sidebar_rail_more_menu(cx);
        }

        /// Undo, or a click under "Turned off".
        pub(in crate::app::sidebar_rail) fn turn_rail_entry_on(
            &mut self,
            key: &str,
            cx: &mut Context<Self>,
        ) {
            let settings = settings_now();
            if !rail_is_off(&settings, key) {
                return;
            }
            self.save_rail_off(rail_turn_on_patch(&settings, key), cx);
            if let Some(id) = rail_extension_pin_id(key) {
                self.set_rail_extension_on(id, true, cx);
            }
            // Its notice would offer to do this again.
            self.remove_gpui_app_toast(TOAST_ID, cx);
            self.refresh_sidebar_rail_more_menu(cx);
        }

        /// Leaves the page of an entry that has no switch: its button, which closes it, is going.
        /// A switch closes its own page.
        fn leave_rail_entry_page(&mut self, key: &str, cx: &mut Context<Self>) {
            let page = match key {
                "agentsHub" => Some(TakeoverPage::AgentsHub),
                "allAutomations" => Some(TakeoverPage::AllAutomations),
                "usage" => Some(TakeoverPage::Usage),
                "storage" => Some(TakeoverPage::Storage),
                "mediaGen" => Some(TakeoverPage::MediaGen),
                _ => None,
            };
            if page.is_some() && self.takeover_page_on() == page {
                self.turn_claude_off(cx);
            }
            if key == "autopilot" && self.sidebar_rail_item_state(key, cx).showing {
                self.toggle_native_sidebar_autopilot_mode(cx);
            }
        }

        /// The notice for the entry `key` taken off the rail for good, `layout` being the rail with
        /// it: Undo puts it back in its place.
        pub(in crate::app::sidebar_rail) fn show_rail_pin_undo(
            &mut self,
            title: &'static str,
            key: &str,
            layout: &RailLayout,
            cx: &mut Context<Self>,
        ) {
            let place = self.rail_pin_place(key, layout);
            self.show_rail_undo(
                ghostex_i18n::tr(title).to_string(),
                move |app, cx| {
                    if let Some(place) = &place {
                        app.put_rail_pin_back(place, cx);
                    }
                },
                cx,
            );
        }

        /// Where `key` sits in `layout`; None when it is not pinned.
        pub(crate) fn rail_pin_place(
            &self,
            key: &str,
            layout: &RailLayout,
        ) -> Option<RailPinPlace> {
            let (section, index) = layout.position(key)?;
            Some(RailPinPlace {
                key: key.to_string(),
                section,
                index,
                in_view: sidebar_rail_kept(layout).contains(key),
            })
        }

        pub(crate) fn put_rail_pin_back(&mut self, place: &RailPinPlace, cx: &mut Context<Self>) {
            let layout = sidebar_rail_layout();
            let kept = sidebar_rail_kept(&layout);
            self.save_sidebar_rail(
                &layout.moved_in_section(&place.key, place.section, place.index),
                &kept.with(&place.key, place.in_view),
                cx,
            );
        }

        /// A short notice with Undo.
        pub(crate) fn show_rail_undo(
            &mut self,
            title: String,
            undo: impl Fn(&mut Self, &mut Context<Self>) + 'static,
            cx: &mut Context<Self>,
        ) {
            let app = cx.weak_entity();
            let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx: &mut gpui::App| {
                let _ = app.update(cx, |app, cx| undo(app, cx));
            });
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: TOAST_ID.to_string(),
                    level: GpuiAppToastLevel::Success,
                    title,
                    description: None,
                    copy_text: None,
                    action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                        chat: gpui::WeakEntity::new_invalid(),
                        command: json!({ "railUndo": true }),
                        label: None,
                        run: Some(run),
                    }))),
                    loading: false,
                    persistent: false,
                    duration_ms: UNDO_SHOWN_MS,
                    epoch: 0,
                },
                cx,
            );
        }

        /// Whether ⋯'s menu is up, alone or with "Turned off" open beside it.
        pub(in crate::app::sidebar_rail) fn sidebar_rail_more_menu_open(&self) -> bool {
            self.native_sidebar.menu.as_ref().is_some_and(|menu| {
                menu.opened_by(MORE_TRIGGER)
                    && menu.panels.get(1).is_none_or(|panel| {
                        panel
                            .items
                            .first()
                            .is_some_and(|row| row["command"]["op"] == "turnOn")
                    })
            })
        }

        /// Brings the open ⋯ menu up to date where it stands, for the next row to be right there.
        pub(crate) fn refresh_sidebar_rail_more_menu(&mut self, cx: &mut Context<Self>) {
            if !self.sidebar_rail_more_menu_open() {
                return;
            }
            if let Value::Array(rows) = self.sidebar_rail_more_menu(cx) {
                self.replace_native_sidebar_menu_rows(rows, "turnedOff", cx);
            }
        }
    }
}
