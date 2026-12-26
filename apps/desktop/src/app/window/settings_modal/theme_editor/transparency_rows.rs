//! Window transparency, and the Chat & Terminal rows.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn window_transparency_section(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        dark: bool,
        picked: &Backdrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(name) = painted_name(values, dark) {
            let hover_bg = hsla(p.foreground_alpha(0.10));
            return Self::section_box(
                p,
                vec![
                    Self::section_heading(p, "Window transparency", Some("Paused".into())),
                    v_flex()
                        .w_full()
                        .gap(px(8.0))
                        .p(px(9.0))
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.foreground_alpha(0.03)))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(15.5))
                                .text_color(hsla(p.muted))
                                .child(format!(
                                    "{name} is behind the window in {} mode, so the window is solid and transparency is paused.",
                                    if dark { "dark" } else { "light" }
                                )),
                        )
                        .child(
                            div()
                                .id("float-transparency-resume")
                                .self_start()
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .bg(hsla(p.foreground_alpha(0.06)))
                                .hover(move |s| s.bg(hover_bg))
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .on_click(cx.listener(move |editor, _, _, cx| {
                                    editor.pick_no_artwork(dark, true, cx);
                                }))
                                .child(ghostex_i18n::tr("Use transparency")),
                        )
                        .into_any_element(),
                ],
            );
        }

        let glass = values.string("windowGlass");
        let source = values.string("windowGlassSource");
        // Off or On for the setup on show (CDXC:Theming 2026-12-03 in transparency.rs).
        let choices = setup_transparency_choices();
        let active_bg = hsla(p.foreground_alpha(if p.light { 0.14 } else { 0.16 }));
        let hover_bg = hsla(p.foreground_alpha(0.09));
        let fg = hsla(p.foreground);
        let muted = hsla(p.muted);
        let glass_bar = h_flex()
            .w_full()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(hsla(p.foreground_alpha(0.06)))
            .children(choices.into_iter().map(|opt| {
                let selected = opt.value == glass;
                let value = opt.value;
                div()
                    .id(SharedString::from(format!("float-glass-{value}")))
                    .flex_1()
                    .min_w_0()
                    .h(px(24.0))
                    .px(px(4.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .when(selected, |this| {
                        this.bg(active_bg)
                            .text_color(fg)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!selected, |this| {
                        this.text_color(muted)
                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                    })
                    .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        editor.save_one("windowGlass", json!(value), cx);
                    }))
                    .child(opt.label)
            }))
            .into_any_element();

        let mut content = vec![
            Self::section_heading(p, "Window transparency", None),
            glass_bar,
        ];

        let active_here = glass != "opaque" && !(glass == "auto" && !dark);
        if active_here {
            let mut tiles: Vec<AnyElement> = Vec::with_capacity(SHOW_BEHIND.len());
            for &(value, title, sub_text) in &SHOW_BEHIND {
                let selected = source == value;
                let swatch = self.cached_source_art(value);
                let border_hover = hsla(p.foreground_alpha(0.3));
                tiles.push(
                    v_flex()
                        .id(SharedString::from(format!("float-show-behind-{value}")))
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.0))
                        .p(px(6.0))
                        .rounded(px(7.0))
                        .border_color(hsla(if selected {
                            p.foreground_alpha(0.85)
                        } else {
                            p.hairline
                        }))
                        .when(selected, |this| this.border_2())
                        .when(!selected, |this| {
                            this.border_1().hover(move |s| s.border_color(border_hover))
                        })
                        .bg(hsla(p.foreground_alpha(0.03)))
                        .cursor_pointer()
                        .tooltip(tooltip_text(format!("{title}: {sub_text}")))
                        .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                            editor.save_one("windowGlassSource", json!(value), cx);
                        }))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(26.0))
                                .rounded(px(4.0))
                                .overflow_hidden()
                                .when_some(swatch, |this, image| {
                                    this.child(
                                        img(image)
                                            .absolute()
                                            .inset_0()
                                            .size_full()
                                            .object_fit(ObjectFit::Fill),
                                    )
                                })
                                .when(value == "desktopAndWindows", |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left(px(5.0))
                                            .top(px(5.0))
                                            .w(px(22.0))
                                            .h(px(14.0))
                                            .rounded(px(2.5))
                                            .bg(hsla(modal_rgba(0xffffff, 0.38))),
                                    )
                                }),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .line_height(px(13.5))
                                        .text_color(hsla(p.foreground))
                                        .when(selected, |this| {
                                            this.font_weight(gpui::FontWeight::SEMIBOLD)
                                        })
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .line_height(px(12.5))
                                        .text_color(hsla(p.muted))
                                        .child(sub_text),
                                ),
                        )
                        .into_any_element(),
                );
            }
            if source == "live" {
                content.push(
                    div()
                        .pt(px(6.0))
                        .text_size(px(11.0))
                        .line_height(px(14.5))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Animated is active in Artwork above. Pick one of these to see through the window instead."))
                        .into_any_element(),
                );
            }
            content.push(
                h_flex()
                    .w_full()
                    .pt(px(6.0))
                    .gap(px(6.0))
                    .children(tiles)
                    .into_any_element(),
            );

            if *picked == Backdrop::None {
                content.push(self.strength_slider_row(p, values, window, cx));
                let blur = values.f64("windowGlassBlurRadius");
                let blur_saver = self.tracked_slider_saver(
                    "float-glass-blur",
                    &["windowGlassBlurRadius"],
                    |store, value, commit, cx| {
                        if commit {
                            store.update_setting("windowGlassBlurRadius", json!(value.round()), cx);
                        } else {
                            store.update_setting_debounced(
                                "windowGlassBlurRadius",
                                json!(value.round()),
                                cx,
                            );
                        }
                    },
                    cx,
                );
                content.push(
                    self.compact_slider_row(
                        p,
                        "Blur",
                        format!("{} pt", blur.round() as i64),
                        SliderBinding {
                            key: "float-glass-blur",
                            min: settings_catalog()
                                .number(module::SETTINGS, "MIN_WINDOW_GLASS_BLUR_RADIUS"),
                            max: settings_catalog()
                                .number(module::SETTINGS, "MAX_WINDOW_GLASS_BLUR_RADIUS"),
                            step: 1.0,
                        },
                        blur,
                        blur_saver,
                        window,
                        cx,
                    ),
                );
            }
            let more_open = self.more_glass;
            content.push(self.fold_button(
                p,
                "float-more-glass",
                "More transparency",
                more_open,
                |editor, cx| {
                    editor.more_glass = !editor.more_glass;
                    cx.notify();
                },
                cx,
            ));
            if more_open {
                let menu_blur = values.f64("windowGlassMenuBlurRadius");
                let menu_blur_saver = self.tracked_slider_saver(
                    "float-menu-blur",
                    &["windowGlassMenuBlurRadius"],
                    |store, value, commit, cx| {
                        if commit {
                            store.update_setting(
                                "windowGlassMenuBlurRadius",
                                json!(value.round()),
                                cx,
                            );
                        } else {
                            store.update_setting_debounced(
                                "windowGlassMenuBlurRadius",
                                json!(value.round()),
                                cx,
                            );
                        }
                    },
                    cx,
                );
                content.push(
                    self.compact_slider_row(
                        p,
                        "Menu blur",
                        format!("{} pt", menu_blur.round() as i64),
                        SliderBinding {
                            key: "float-menu-blur",
                            min: settings_catalog()
                                .number(module::SETTINGS, "MIN_WINDOW_GLASS_MENU_BLUR_RADIUS"),
                            max: settings_catalog()
                                .number(module::SETTINGS, "MAX_WINDOW_GLASS_MENU_BLUR_RADIUS"),
                            step: 1.0,
                        },
                        menu_blur,
                        menu_blur_saver,
                        window,
                        cx,
                    ),
                );
            }
        } else if glass == "auto" && !dark {
            content.push(
                div()
                    .pt(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(14.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(
                        "Transparency is set to Dark only. Pick Always for light mode too.",
                    ))
                    .into_any_element(),
            );
        }
        Self::section_box(p, content)
    }

    pub(super) fn chat_and_terminal_section(
        &self,
        p: &SettingsPalette,
        values: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chat = values.string("sessionChatTheme");
        let term = values.string("terminalColorScheme");
        v_flex()
            .w_full()
            .py(px(10.0))
            .gap(px(8.0))
            .child(Self::section_heading(p, "Chat & terminal", None))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr("Chat theme")),
                    )
                    .child(self.segmented(
                        p,
                        "float-chat-theme",
                        &[("auto", "Follow app"), ("dark", "Dark"), ("light", "Light")],
                        &chat,
                        |editor, value, _window, cx| {
                            editor.save_one("sessionChatTheme", json!(value), cx)
                        },
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr("Terminal theme")),
                    )
                    .child(self.segmented(
                        p,
                        "float-term-theme",
                        &[("auto", "Follow app"), ("dark", "Dark"), ("light", "Light")],
                        &term,
                        |editor, value, _window, cx| {
                            editor.save_one("terminalColorScheme", json!(value), cx)
                        },
                        cx,
                    )),
            )
            .into_any_element()
    }
}
