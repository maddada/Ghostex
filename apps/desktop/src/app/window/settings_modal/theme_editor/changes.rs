//! Changing the theme: every pick, how it is saved, Undo and Reset.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn push_undo(&mut self, entry: UndoEntry) {
        if self.undo_stack.len() >= 25 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
    }

    fn record_undo(&mut self, keys: &[&str], values: &SettingsValues) {
        let mut snapshot = Map::new();
        for key in keys {
            snapshot.insert((*key).to_string(), values.value(key));
        }
        if !snapshot.is_empty() {
            self.push_undo(UndoEntry::Patch(snapshot));
        }
    }

    pub(super) fn tracked_slider_saver(
        &self,
        slider_id: &'static str,
        undo_keys: &'static [&'static str],
        apply: impl Fn(&mut SettingsStore, f64, bool, &mut Context<SettingsStore>) + 'static,
        cx: &mut Context<Self>,
    ) -> SliderSaver {
        let armed = self.slider_undo_armed.clone();
        let editor = cx.weak_entity();
        Rc::new(move |store, value, commit, cx| {
            let mut armed_set = armed.borrow_mut();
            let first_of_gesture = !armed_set.contains(slider_id);
            if first_of_gesture {
                let values = store.read(cx).values();
                let mut snapshot = Map::new();
                for key in undo_keys {
                    snapshot.insert((*key).to_string(), values.value(key));
                }
                if !snapshot.is_empty() {
                    let editor = editor.clone();
                    cx.defer(move |cx| {
                        let _ = editor.update(cx, |editor, cx| {
                            editor.push_undo(UndoEntry::Patch(snapshot));
                            cx.notify();
                        });
                    });
                }
                if !commit {
                    armed_set.insert(slider_id);
                }
            } else if commit {
                armed_set.remove(slider_id);
            }
            drop(armed_set);
            store.update(cx, |store, cx| apply(store, value, commit, cx));
        })
    }

    pub(super) fn apply_tracked_patch(
        &mut self,
        patch: Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        if patch.is_empty() {
            return;
        }
        let values = self.store.read(cx).values();
        let keys: Vec<&str> = patch.keys().map(String::as_str).collect();
        self.record_undo(&keys, &values);
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
    }

    pub(super) fn save_one(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let mut patch = Map::new();
        patch.insert(key.to_string(), value);
        self.apply_tracked_patch(patch, cx);
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };
        match entry {
            UndoEntry::ThemeRpc(change_id) => {
                if self.store.read(cx).request().gxserver_rpc_available {
                    self.theme_rpc(
                        "undo",
                        json!({ "op": "undo", "change": change_id }),
                        "Couldn't undo the theme",
                        cx,
                    );
                }
            }
            UndoEntry::Patch(snapshot) => {
                let store = self.store.clone();
                store.update(cx, |store, cx| {
                    store.apply_patch(snapshot, "settings:control", cx)
                });
            }
        }
    }

    pub(super) fn reset_to_default(&mut self, cx: &mut Context<Self>) {
        self.apply_gallery_theme("default", cx);
    }

    fn theme_rpc(&mut self, id: &str, params: Value, failed: &'static str, cx: &mut Context<Self>) {
        if self.busy_theme.is_some() {
            return;
        }
        let is_undo = params["op"] == "undo";
        self.busy_theme = Some(id.to_string());
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            params,
            THEME_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |editor, cx| {
                    editor.busy_theme = None;
                    match result {
                        Ok(_) if is_undo => {}
                        Ok(answer) => {
                            if let Some(change_id) = answer["change"]["changeId"]
                                .as_str()
                                .filter(|id| !id.is_empty())
                            {
                                editor.push_undo(UndoEntry::ThemeRpc(change_id.to_string()));
                            }
                        }
                        Err(message) => {
                            store.update(cx, |store, cx| {
                                store.toast("warning", failed, &message, cx)
                            });
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    pub(super) fn apply_gallery_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(theme) = gallery_themes().into_iter().find(|theme| theme.id == id) else {
            return;
        };
        let values = self.store.read(cx).values();
        let mut changes = theme.apply_changes();
        if theme.dark && !preview_scheme_dark(&values.string("sidebarTheme"), self.scheme_dark) {
            changes.insert("sidebarTheme".into(), json!("dark-2"));
        }
        // A light theme fills the Light setup (CDXC:Theming 2026-12-03 in the settings catalog's
        // setups.rs).
        let raw = self.store.read(cx).raw_values();
        let changes =
            ghostex_settings_catalog::setups::setup_changes(&changes, !theme.dark, raw.map());
        if self.store.read(cx).request().gxserver_rpc_available {
            self.theme_rpc(
                id,
                json!({ "op": "set", "changes": changes }),
                "Theme not applied",
                cx,
            );
        } else {
            self.apply_direct_theme_changes(&changes, cx);
        }
    }

    /// Fallback for offline / preview binary where gxserver `/api/theme` is not running: converts
    /// catalog string values into a settings patch and applies directly to `SettingsStore`.
    fn apply_direct_theme_changes(&mut self, changes: &Map<String, Value>, cx: &mut Context<Self>) {
        let mut patch = Map::new();
        let mut role_map = self
            .store
            .read(cx)
            .values()
            .value(THEME_ROLES_SETTING)
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut touched_roles = false;
        for (key, value) in changes {
            if let Some((appearance @ ("dark" | "light"), role_id)) = key.split_once('.') {
                touched_roles = true;
                let entry = role_map
                    .entry(appearance.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(obj) = entry.as_object_mut() {
                    if value.as_str() == Some("default") {
                        obj.remove(role_id);
                    } else {
                        obj.insert(role_id.to_string(), value.clone());
                    }
                }
                continue;
            }
            if let Some(text) = value.as_str() {
                if let Some(default) = settings_catalog().default_value(key) {
                    if default.is_number()
                        && let Ok(num) = text.parse::<f64>()
                    {
                        patch.insert(key.clone(), json!(num));
                        continue;
                    }
                    if default.is_boolean()
                        && let Ok(flag) = text.parse::<bool>()
                    {
                        patch.insert(key.clone(), json!(flag));
                        continue;
                    }
                }
            }
            patch.insert(key.clone(), value.clone());
        }
        if touched_roles {
            patch.insert(THEME_ROLES_SETTING.to_string(), Value::Object(role_map));
        }
        self.apply_tracked_patch(patch, cx);
    }

    pub(super) fn pick_no_artwork(
        &mut self,
        dark: bool,
        enable_transparency: bool,
        cx: &mut Context<Self>,
    ) {
        let values = self.store.read(cx).values();
        let mut changes = Map::new();
        changes.insert(art_key(dark).into(), json!("none"));
        if live_shows(&values, dark) {
            changes.insert("windowGlassSource".into(), json!("desktopAndWindows"));
        }
        if enable_transparency {
            let glass = values.string("windowGlass");
            if glass == "opaque" {
                changes.insert(
                    "windowGlass".into(),
                    json!(if dark { "auto" } else { "frosted" }),
                );
            } else if glass == "auto" && !dark {
                changes.insert("windowGlass".into(), json!("frosted"));
            }
        }
        if self.store.read(cx).request().gxserver_rpc_available {
            self.theme_rpc(
                "artwork-none",
                json!({ "op": "set", "changes": changes }),
                "Background not changed",
                cx,
            );
        } else {
            self.apply_tracked_patch(changes, cx);
        }
    }

    pub(super) fn pick_live(&mut self, dark: bool, cx: &mut Context<Self>) {
        let values = self.store.read(cx).values();
        let glass = values.string("windowGlass");
        let mut changes = Map::new();
        if values.string(art_key(dark)) != "none" {
            changes.insert(art_key(dark).into(), json!("none"));
        }
        changes.insert("windowGlassSource".into(), json!("live"));
        if glass == "opaque" {
            changes.insert(
                "windowGlass".into(),
                json!(if dark { "auto" } else { "frosted" }),
            );
        } else if glass == "auto" && !dark {
            changes.insert("windowGlass".into(), json!("frosted"));
        }
        if self.store.read(cx).request().gxserver_rpc_available {
            self.theme_rpc(
                "artwork-live",
                json!({ "op": "set", "changes": changes }),
                "Background not changed",
                cx,
            );
        } else {
            self.apply_tracked_patch(changes, cx);
        }
    }

    pub(super) fn pick_your_image(&mut self, dark: bool, change: bool, cx: &mut Context<Self>) {
        let values = self.store.read(cx).values();
        if change || your_image_path(&values, dark).is_none() {
            post_store_message(
                &self.store,
                json!({
                    "appearance": if dark { "dark" } else { "light" },
                    "type": "pickWindowArtImageFile",
                }),
                cx,
            );
            return;
        }
        let mut changes = Map::new();
        changes.insert(art_key(dark).into(), json!(YOUR_IMAGE_ART_ID));
        if self.store.read(cx).request().gxserver_rpc_available {
            self.theme_rpc(
                "artwork-yours",
                json!({ "op": "set", "changes": changes }),
                "Background not changed",
                cx,
            );
        } else {
            self.apply_tracked_patch(changes, cx);
        }
    }

    pub(super) fn select_artwork(&mut self, id: &str, dark: bool, cx: &mut Context<Self>) {
        if self.store.read(cx).request().gxserver_rpc_available {
            self.theme_rpc(
                &format!("artwork-{id}"),
                json!({ "op": "setArtwork", "id": id, "light": !dark }),
                "Background not changed",
                cx,
            );
        } else {
            let mut patch = Map::new();
            patch.insert(art_key(dark).into(), json!(id));
            self.apply_tracked_patch(patch, cx);
        }
    }

    pub(super) fn select_colour_square(
        &mut self,
        dark: bool,
        preset: String,
        cx: &mut Context<Self>,
    ) {
        // Each setup keeps its own colour (CDXC:Theming 2026-12-03 in setups.rs): the other no
        // longer follows.
        let own_key = if dark {
            "darkThemePreset"
        } else {
            "lightThemePreset"
        };
        let mut patch = Map::new();
        patch.insert(own_key.into(), json!(preset));
        self.apply_tracked_patch(patch, cx);
    }

    pub(super) fn pick_custom_colour(
        &mut self,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tint_key = custom_tint_key(dark);
        let values = self.store.read(cx).values();
        let tint = values.string(tint_key);
        let own_key = if dark {
            "darkThemePreset"
        } else {
            "lightThemePreset"
        };
        if values.string(own_key) != "custom" {
            let mut snapshot = Map::new();
            snapshot.insert(own_key.to_string(), values.value(own_key));
            snapshot.insert(tint_key.to_string(), values.value(tint_key));
            self.push_undo(UndoEntry::Patch(snapshot));
            let mut patch = Map::new();
            patch.insert(own_key.to_string(), json!("custom"));
            let store = self.store.clone();
            store.update(cx, |store, cx| {
                store.apply_patch(patch, "settings:control", cx)
            });
        }
        open_tint_picker(self, tint_key, &tint, window, cx);
        let pre_tint = self.store.read(cx).values().value(tint_key);
        let recorded = Rc::new(Cell::new(false));
        let editor = cx.weak_entity();
        let saver: ColorSaver = Rc::new(move |store, picked_hex, commit, cx| {
            let current = store.read(cx).values().string(tint_key);
            if current.eq_ignore_ascii_case(picked_hex) && !commit {
                return;
            }
            if !recorded.replace(true) && !current.eq_ignore_ascii_case(picked_hex) {
                let mut snapshot = Map::new();
                snapshot.insert(tint_key.to_string(), pre_tint.clone());
                let editor = editor.clone();
                cx.defer(move |cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        editor.push_undo(UndoEntry::Patch(snapshot));
                        cx.notify();
                    });
                });
            }
            store.update(cx, |store, cx| {
                if commit {
                    store.update_setting(tint_key, json!(picked_hex), cx);
                } else {
                    store.update_setting_debounced(tint_key, json!(picked_hex), cx);
                }
            });
        });
        set_color_saver(self, tint_key, saver);
    }

    pub(super) fn set_accent(&mut self, hex: &str, light: bool, cx: &mut Context<Self>) {
        let current = self.store.read(cx).values().value(THEME_ROLES_SETTING);
        let next = with_role(&current, light, "accent", Some(hex.to_string()));
        let next = with_role(&next, light, "focusRing", Some(hex.to_string()));
        self.save_one(THEME_ROLES_SETTING, next, cx);
    }

    pub(super) fn set_role_value(
        &mut self,
        light: bool,
        role: &'static str,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let current = self.store.read(cx).values().value(THEME_ROLES_SETTING);
        let next = with_role(&current, light, role, value);
        if next != current {
            self.save_one(THEME_ROLES_SETTING, next, cx);
        }
    }
}
