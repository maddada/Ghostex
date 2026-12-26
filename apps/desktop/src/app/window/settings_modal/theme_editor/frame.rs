//! The window's top and bottom bars, and the order of its sections.

use super::*;

impl GpuiThemeEditorWindow {
    // ---- sections ----------------------------------------------------------------------------

    fn header(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = hsla(p.foreground_alpha(0.08));
        let can_undo = !self.undo_stack.is_empty();
        let icon_btn =
            |id: &'static str, icon_path: &'static str, tip: &'static str, enabled: bool| {
                div()
                    .id(id)
                    .size(px(26.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled, |this| {
                        this.cursor_pointer().hover(move |s| s.bg(hover_bg))
                    })
                    .when(!enabled, |this| this.opacity(0.35))
                    .tooltip(tooltip_text(tip))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(settings_icon(icon_path, 14.0, p.muted))
            };
        let drag_band = h_flex()
            .id("theme-editor-drag-header")
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(6.0))
            .cursor_grab()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, event: &gpui::MouseDownEvent, _window, _cx| {
                    editor.drag_press = Some(event.position);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|editor, _, _, _| {
                    editor.drag_press = None;
                }),
            )
            .on_mouse_move(
                cx.listener(|editor, event: &gpui::MouseMoveEvent, window, _| {
                    let Some(press) = editor.drag_press else {
                        return;
                    };
                    if event.pressed_button != Some(MouseButton::Left) {
                        editor.drag_press = None;
                        return;
                    }
                    let dx = f32::from(event.position.x - press.x);
                    let dy = f32::from(event.position.y - press.y);
                    if dx.hypot(dy) >= DRAG_THRESHOLD {
                        editor.drag_press = None;
                        window.start_window_move();
                    }
                }),
            )
            .child(settings_icon(ICON_GRIP, 14.0, p.muted))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr("Theme")),
            );
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(HEADER_HEIGHT))
            .px(px(10.0))
            .gap(px(4.0))
            .items_center()
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(drag_band)
            .child(
                icon_btn("theme-editor-undo", ICON_UNDO, "Undo last change", can_undo).on_click(
                    cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        if can_undo {
                            editor.undo(cx);
                        }
                    }),
                ),
            )
            .child(
                icon_btn(
                    "theme-editor-close",
                    ICON_CLOSE,
                    "Close floating editor",
                    true,
                )
                .on_click(cx.listener(|editor, _: &ClickEvent, window, cx| {
                    editor.close_window(window, cx);
                })),
            )
            .into_any_element()
    }

    fn footer(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let fg = hsla(p.foreground);
        let muted = hsla(p.muted);
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(FOOTER_HEIGHT))
            .px(px(12.0))
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(
                h_flex()
                    .id("theme-editor-all-settings")
                    .gap(px(5.0))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(muted)
                    .hover(move |s| s.text_color(fg))
                    .on_click(cx.listener(|editor, _: &ClickEvent, _window, cx| {
                        let store = editor.store.clone();
                        store.update(cx, |store, cx| store.open_theme_settings(cx));
                    }))
                    .child(settings_icon(ICON_SETTINGS, 12.5, p.muted))
                    .child(ghostex_i18n::tr("All theme settings")),
            )
            .child(
                h_flex()
                    .id("theme-editor-reset")
                    .gap(px(4.0))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(muted)
                    .hover(move |s| s.text_color(fg))
                    .on_click(cx.listener(|editor, _: &ClickEvent, _window, cx| {
                        editor.reset_to_default(cx);
                    }))
                    .child(settings_icon(ICON_RESET, 11.5, p.muted))
                    .child(ghostex_i18n::tr("Reset")),
            )
            .into_any_element()
    }
}

impl Render for GpuiThemeEditorWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scheme_dark = !matches!(
            window.appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let (p, values) = {
            let store = self.store.read(cx);
            (store.palette(), store.values())
        };
        let appearance = values.string("sidebarTheme");
        let dark = preview_scheme_dark(&appearance, self.scheme_dark);
        let picked = backdrop(&values, dark);
        let appearance_section = Self::section_box(
            &p,
            vec![
                Self::section_heading(&p, "Appearance", None),
                self.segmented(
                    &p,
                    "float-appearance",
                    &[
                        ("system", "System"),
                        ("plain-light", "Light"),
                        ("dark-2", "Dark"),
                    ],
                    &appearance,
                    |editor, value, _window, cx| {
                        editor.artworks_revealed = None;
                        editor.save_one("sidebarTheme", json!(value), cx);
                    },
                    cx,
                ),
            ],
        );
        let themes_section = self.themes_grid_section(&p, &values, cx);
        let artwork_section = self.artwork_section(&p, &values, dark, &picked, window, cx);
        let colour_section = self.colour_section(&p, &values, dark, window, cx);
        let accent_section = self.accent_and_roles_section(&p, &values, !dark, window, cx);
        let transparency_section =
            self.window_transparency_section(&p, &values, dark, &picked, window, cx);
        let chat_term_section = self.chat_and_terminal_section(&p, &values, cx);
        let color_picker_overlay = self.active_color_picker_overlay(&p, &values, dark, window, cx);
        v_flex()
            .id("ghostex-floating-theme-editor")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(hsla(p.surface))
            .children(p.window_backdrop())
            .text_color(hsla(p.foreground))
            .font_family(SETTINGS_FONT)
            .overflow_hidden()
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.header(&p, cx))
            .child(
                div()
                    .id("theme-editor-scroll-body")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(12.0))
                    .pb(px(12.0))
                    .child(
                        v_flex()
                            .w_full()
                            .child(appearance_section)
                            .child(themes_section)
                            .child(artwork_section)
                            .child(transparency_section)
                            .child(colour_section)
                            .child(accent_section)
                            .child(chat_term_section),
                    ),
            )
            .child(self.footer(&p, cx))
            .children(color_picker_overlay)
    }
}
