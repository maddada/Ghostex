//! Colours: the squares, colourfulness, accent, and each colour role.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn open_role_picker(
        &mut self,
        role: &'static str,
        light: bool,
        hex: &str,
        default: Option<RoleValue>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = role_picker_key(role, light);
        open_tint_picker(self, key, hex, window, cx);
        let pre_roles = self.store.read(cx).values().value(THEME_ROLES_SETTING);
        let recorded = Rc::new(Cell::new(false));
        let editor = cx.weak_entity();
        let saver: ColorSaver = Rc::new(move |store, picked_hex, commit, cx| {
            let Ok(RoleValue::Colour { rgb, .. }) = parse_role_value(picked_hex) else {
                return;
            };
            let changed = store.update(cx, |store, cx| {
                let current = store.values().value(THEME_ROLES_SETTING);
                let alpha = saved_role(&current, light, role)
                    .or(default)
                    .map_or(1.0, alpha_of);
                let next = with_role(
                    &current,
                    light,
                    role,
                    Some(format_role_value(RoleValue::Colour { rgb, alpha })),
                );
                if next == current {
                    return false;
                }
                if commit {
                    store.update_setting(THEME_ROLES_SETTING, next, cx);
                } else {
                    store.update_setting_debounced(THEME_ROLES_SETTING, next, cx);
                }
                true
            });
            if changed && !recorded.replace(true) {
                let mut snapshot = Map::new();
                snapshot.insert(THEME_ROLES_SETTING.to_string(), pre_roles.clone());
                let editor = editor.clone();
                cx.defer(move |cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        editor.push_undo(UndoEntry::Patch(snapshot));
                        cx.notify();
                    });
                });
            }
        });
        set_color_saver(self, key, saver);
    }

    pub(super) fn colour_section(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preset_key = if dark {
            "darkThemePreset"
        } else {
            "lightThemePreset"
        };
        let selected = values.string(preset_key);
        let readout = if selected == "custom" {
            "Custom".to_string()
        } else {
            preset_label(dark, &selected)
        };
        let step = colourfulness_display_step(values.f64("themeSidebarContrast"));
        let mut squares: Vec<AnyElement> = preset_options(dark)
            .into_iter()
            .filter(|(value, _)| value != "custom")
            .map(|(value, label)| {
                let colour = swatch_colour(&swatch_paint(dark, &value, step));
                let is_selected = value == selected;
                let preset = value.clone();
                div()
                    .id(SharedString::from(format!("float-sq-{value}")))
                    .size(px(21.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(gpui::Hsla::from(colour.gpui()))
                    .border_color(if is_selected {
                        hsla(p.foreground)
                    } else {
                        hsla(p.foreground_alpha(0.14))
                    })
                    .when(is_selected, |this| this.border_2())
                    .when(!is_selected, |this| this.border_1())
                    .tooltip(tooltip_text(label))
                    .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        editor.select_colour_square(dark, preset.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let tint_key = custom_tint_key(dark);
        let tint = values.string(tint_key);
        let custom_selected = selected == "custom";
        squares.push(
            div()
                .id(SharedString::from(format!(
                    "float-sq-custom-{}",
                    if dark { "dark" } else { "light" }
                )))
                .relative()
                .size(px(21.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(custom_selected, |this| {
                    this.bg(gpui::Hsla::from(rgb_hex(&tint)))
                        .border_2()
                        .border_color(hsla(p.foreground))
                })
                .when(!custom_selected, |this| {
                    this.border_1()
                        .border_dashed()
                        .border_color(hsla(p.foreground_alpha(0.4)))
                })
                .tooltip(tooltip_text("Custom colour (uncapped)"))
                .on_click(cx.listener(move |editor, _: &ClickEvent, window, cx| {
                    editor.pick_custom_colour(dark, window, cx);
                }))
                .child(settings_icon(
                    ICON_PLUS,
                    11.0,
                    if custom_selected {
                        p.foreground
                    } else {
                        p.muted
                    },
                ))
                .into_any_element(),
        );
        let mut content = vec![
            Self::section_heading(
                p,
                if dark {
                    "Dark mode colour"
                } else {
                    "Light mode colour"
                },
                Some(readout),
            ),
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(6.0))
                .children(squares)
                .into_any_element(),
        ];
        let cf_pos = colourfulness_step_index(values).unwrap_or(step);
        let cf_name = colourfulness_name(colourfulness_points(cf_pos)).to_string();
        let cf_saver = self.tracked_slider_saver(
            "float-colourfulness",
            &[
                "themeSidebarContrast",
                "themeWorkAreaContrast",
                "customSidebarTitlebarBackgroundDarknessPercent",
                "customSidebarTitlebarLightBackgroundLightnessPercent",
            ],
            |store, value, _commit, cx| {
                let pos = value.round().clamp(0.0, COLOURFULNESS_LAST_POSITION as f64) as usize;
                if colourfulness_step_index(&store.values()) != Some(pos) {
                    store.apply_patch(colourfulness_patch(pos), "settings:control", cx);
                }
            },
            cx,
        );
        content.push(self.compact_slider_row(
            p,
            "Colourfulness",
            if self.split_areas {
                "Per area".to_string()
            } else {
                cf_name
            },
            SliderBinding {
                key: "float-colourfulness",
                min: 0.0,
                max: COLOURFULNESS_LAST_POSITION as f64,
                step: 1.0,
            },
            cf_pos as f64,
            cf_saver,
            window,
            cx,
        ));
        let more_open = self.more_colours_contrast;
        content.push(self.fold_button(
            p,
            "float-more-contrast",
            "Sidebar & work area contrast",
            more_open,
            |editor, cx| {
                editor.more_colours_contrast = !editor.more_colours_contrast;
                cx.notify();
            },
            cx,
        ));
        if more_open {
            let split = self.split_areas;
            content.push(self.compact_toggle_row(
                p,
                "float-split-areas",
                "Set sidebar and work area apart",
                split,
                |editor, checked, cx| {
                    editor.split_areas = checked;
                    if !checked {
                        let sidebar = editor.store.read(cx).values().f64("themeSidebarContrast");
                        editor.apply_tracked_patch(
                            colourfulness_patch(colourfulness_display_step(sidebar)),
                            cx,
                        );
                    }
                    cx.notify();
                },
                cx,
            ));
            if split {
                for (key, slider_key, label, undo_keys) in [
                    (
                        "themeSidebarContrast",
                        "float-sb-contrast",
                        "Sidebar contrast",
                        &[
                            "themeSidebarContrast",
                            "customSidebarTitlebarBackgroundDarknessPercent",
                            "customSidebarTitlebarLightBackgroundLightnessPercent",
                        ][..],
                    ),
                    (
                        "themeWorkAreaContrast",
                        "float-wa-contrast",
                        "Work area contrast",
                        &["themeWorkAreaContrast"][..],
                    ),
                ] {
                    let pos = colourfulness_display_step(values.f64(key));
                    let name = colourfulness_name(colourfulness_points(pos)).to_string();
                    let saver = self.tracked_slider_saver(
                        slider_key,
                        undo_keys,
                        move |store, value, _commit, cx| {
                            let position =
                                value.round().clamp(0.0, COLOURFULNESS_LAST_POSITION as f64)
                                    as usize;
                            if store.values().f64(key) != colourfulness_points(position) {
                                store.apply_patch(
                                    area_colourfulness_patch(key, position),
                                    "settings:control",
                                    cx,
                                );
                            }
                        },
                        cx,
                    );
                    content.push(self.compact_slider_row(
                        p,
                        label,
                        name,
                        SliderBinding {
                            key: slider_key,
                            min: 0.0,
                            max: COLOURFULNESS_LAST_POSITION as f64,
                            step: 1.0,
                        },
                        pos as f64,
                        saver,
                        window,
                        cx,
                    ));
                }
            }
        }
        Self::section_box(p, content)
    }

    pub(super) fn accent_and_roles_section(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        light: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saved_roles = values.value(THEME_ROLES_SETTING);
        let base_rgb = ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
            values.map(),
            light,
        );
        let current_accent = saved_role(&saved_roles, light, "accent")
            .or_else(|| role_default(&saved_roles, "accent", light))
            .map(|value| hex_of(value, light, base_rgb))
            .unwrap_or_else(|| "#86d3f8".to_string());
        let mut dots: Vec<AnyElement> = ACCENT_DOTS
            .iter()
            .map(|&hex| {
                let selected = current_accent.eq_ignore_ascii_case(hex);
                div()
                    .id(SharedString::from(format!("float-accent-{hex}")))
                    .size(px(19.0))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(gpui::Hsla::from(rgb_hex(hex)))
                    .border_color(if selected {
                        hsla(p.foreground)
                    } else {
                        hsla(p.foreground_alpha(0.18))
                    })
                    .when(selected, |this| this.border_2())
                    .when(!selected, |this| this.border_1())
                    .tooltip(tooltip_text(hex))
                    .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        editor.set_accent(hex, light, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let accent_hex_for_click = current_accent.clone();
        dots.push(
            div()
                .id("float-accent-custom")
                .relative()
                .size(px(19.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_1()
                .border_dashed()
                .border_color(hsla(p.foreground_alpha(0.45)))
                .tooltip(tooltip_text("Pick custom accent"))
                .on_click(cx.listener(move |editor, _: &ClickEvent, window, cx| {
                    editor.open_role_picker(
                        "accent",
                        light,
                        &accent_hex_for_click,
                        None,
                        window,
                        cx,
                    );
                }))
                .child(settings_icon(ICON_PLUS, 10.0, p.muted))
                .into_any_element(),
        );
        let mut content = vec![
            Self::section_heading(p, "Accent & colours", Some(current_accent)),
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(7.0))
                .items_center()
                .children(dots)
                .into_any_element(),
        ];
        let roles_open = self.more_roles;
        content.push(self.fold_button(
            p,
            "float-more-roles",
            "Fine-tune colour roles",
            roles_open,
            |editor, cx| {
                editor.more_roles = !editor.more_roles;
                cx.notify();
            },
            cx,
        ));
        if roles_open {
            for &(role_id, label) in &FINE_TUNE_ROLES {
                let value = saved_role(&saved_roles, light, role_id);
                let default = role_default(&saved_roles, role_id, light);
                let shown = value.or(default);
                let hex = shown
                    .map(|val| hex_of(val, light, base_rgb))
                    .unwrap_or_else(|| "#808080".to_string());
                let fill = shown.map(|val| {
                    let [r, g, b, a] = val.rgba_on_base(light, base_rgb);
                    gpui::Hsla::from(gpui::Rgba { r, g, b, a })
                });
                let display_text = value
                    .map(format_role_value)
                    .unwrap_or_else(|| "default".to_string());
                let click_hex = hex.clone();
                let is_set = value.is_some();
                let muted = hsla(p.muted);
                let fg = hsla(p.foreground);
                content.push(
                    h_flex()
                        .w_full()
                        .py(px(3.0))
                        .gap(px(6.0))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.5))
                                .text_color(fg)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(96.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.0))
                                .text_color(muted)
                                .child(display_text),
                        )
                        .when(is_set, |this| {
                            this.child(
                                div()
                                    .id(SharedString::from(format!("float-role-reset-{role_id}")))
                                    .flex_shrink_0()
                                    .size(px(18.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(tooltip_text("Reset role"))
                                    .on_click(cx.listener(
                                        move |editor, _: &ClickEvent, _window, cx| {
                                            editor.set_role_value(light, role_id, None, cx);
                                        },
                                    ))
                                    .child(settings_icon(ICON_RESET, 10.0, p.muted)),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("float-role-sw-{role_id}")))
                                .flex_shrink_0()
                                .relative()
                                .size(px(18.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .bg(hsla(p.surface))
                                .when_some(fill, |this, fill| {
                                    this.child(div().size_full().rounded(px(3.0)).bg(fill))
                                })
                                .tooltip(tooltip_text("Pick colour"))
                                .on_click(cx.listener(
                                    move |editor, _: &ClickEvent, window, cx| {
                                        editor.open_role_picker(
                                            role_id, light, &click_hex, default, window, cx,
                                        );
                                    },
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        Self::section_box(p, content)
    }

    /// The opacity line of role `role`'s Pick Color dialog: Settings > Themes' own role opacity
    /// slider and % readout (roles.rs), saving the same value (`#e6707a99`, or `8%` for an
    /// opacity) with one Undo step per drag. Your messages reads See-through, as in Settings.
    /// `None` while the role has neither a value nor a known default.
    fn role_opacity_line(
        &mut self,
        p: &SettingsPalette,
        saved_roles: &Value,
        role: &'static str,
        light: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let default = role_default(saved_roles, role, light);
        let shown = saved_role(saved_roles, light, role).or(default)?;
        let (reads, label) = if role == "userMessage" {
            (SliderReads::SeeThrough, "See-through")
        } else {
            (SliderReads::Opacity, "Opacity")
        };
        let key = role_picker_key(&format!("{role}-alpha"), light);
        let saver = self.tracked_slider_saver(
            key,
            &[THEME_ROLES_SETTING],
            move |store, percent, commit, cx| {
                save_role_opacity(store, light, role, reads, default, percent, commit, cx);
            },
            cx,
        );
        let slider = role_opacity_slider(self, p, key, shown, reads, true, saver, window, cx);
        Some(
            h_flex()
                .w_full()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .child(label),
                )
                .child(slider)
                .into_any_element(),
        )
    }

    /// Renders whichever Pick Color dialog is currently open (custom tint, accent, or fine-tune
    /// role) centered inside the floating Theme Editor window with zero clipping.
    pub(super) fn active_color_picker_overlay(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let light = !dark;
        let tint_key = custom_tint_key(dark);
        if self
            .fields
            .colors
            .get(tint_key)
            .is_some_and(|state| state.picker.open)
        {
            let tint = values.string(tint_key);
            return centered_tint_picker_overlay(
                self,
                p,
                tint_key,
                &tint,
                THEME_EDITOR_WIDTH,
                None,
                window,
                cx,
            );
        }
        let saved_roles = values.value(THEME_ROLES_SETTING);
        let base_rgb = ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
            values.map(),
            light,
        );
        let accent_key = role_picker_key("accent", light);
        if self
            .fields
            .colors
            .get(accent_key)
            .is_some_and(|state| state.picker.open)
        {
            let hex = saved_role(&saved_roles, light, "accent")
                .or_else(|| role_default(&saved_roles, "accent", light))
                .map(|val| hex_of(val, light, base_rgb))
                .unwrap_or_else(|| "#86d3f8".to_string());
            let opacity = self.role_opacity_line(p, &saved_roles, "accent", light, window, cx);
            return centered_tint_picker_overlay(
                self,
                p,
                accent_key,
                &hex,
                THEME_EDITOR_WIDTH,
                opacity,
                window,
                cx,
            );
        }
        for &(role_id, _) in &FINE_TUNE_ROLES {
            let key = role_picker_key(role_id, light);
            if self
                .fields
                .colors
                .get(key)
                .is_some_and(|state| state.picker.open)
            {
                let hex = saved_role(&saved_roles, light, role_id)
                    .or_else(|| role_default(&saved_roles, role_id, light))
                    .map(|val| hex_of(val, light, base_rgb))
                    .unwrap_or_else(|| "#808080".to_string());
                let opacity = self.role_opacity_line(p, &saved_roles, role_id, light, window, cx);
                return centered_tint_picker_overlay(
                    self,
                    p,
                    key,
                    &hex,
                    THEME_EDITOR_WIDTH,
                    opacity,
                    window,
                    cx,
                );
            }
        }
        None
    }
}
