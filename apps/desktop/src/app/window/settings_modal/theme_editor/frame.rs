//! The window's top and bottom bars around the Themes view.

use super::*;

impl GpuiThemeEditorWindow {
    fn header(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = hsla(p.foreground_alpha(0.08));
        let can_undo = self.page.read(cx).can_undo_look();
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
                    .child(ghostex_i18n::tr("Themes")),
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
                            let page = editor.page.clone();
                            page.update(cx, |page, cx| page.undo_look(cx));
                        }
                    }),
                ),
            )
            .child(
                icon_btn("theme-editor-close", ICON_CLOSE, "Close", true).on_click(cx.listener(
                    |editor, _: &ClickEvent, window, cx| {
                        editor.close_window(window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    /// All theme settings on the left; on the right the way back to the theme's own values, by the
    /// theme's name, or off while the look is none of the themes'.
    fn footer(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.page.update(cx, |page, cx| page.base_theme_name(cx));
        let link = |id: &'static str, icon: &'static str, text: SharedString| {
            let fg = hsla(p.foreground);
            h_flex()
                .id(id)
                .min_w_0()
                .gap(px(5.0))
                .items_center()
                .cursor_pointer()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .hover(move |s| s.text_color(fg))
                .child(settings_icon(icon, 12.0, p.muted).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(text),
                )
        };
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(FOOTER_HEIGHT))
            .px(px(14.0))
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(
                link(
                    "theme-editor-all-settings",
                    ICON_SETTINGS,
                    ghostex_i18n::tr("All theme settings").to_string().into(),
                )
                .flex_shrink_0()
                .on_click(cx.listener(|editor, _: &ClickEvent, _window, cx| {
                    let store = editor.store.clone();
                    store.update(cx, |store, cx| store.open_theme_settings(cx));
                })),
            )
            .child(match theme {
                Some(theme) => link(
                    "theme-editor-reset",
                    ICON_RESET,
                    ghostex_i18n::tr_args("Reset to {theme}", &[("theme", &theme)]).into(),
                )
                .on_click(cx.listener(|editor, _: &ClickEvent, _window, cx| {
                    let page = editor.page.clone();
                    page.update(cx, |page, cx| page.reset_to_base_theme(cx));
                })),
                None => link(
                    "theme-editor-reset",
                    ICON_RESET,
                    ghostex_i18n::tr("Reset").to_string().into(),
                )
                .opacity(0.45)
                .cursor_default()
                .tooltip(tooltip_text("Pick a theme first")),
            })
            .into_any_element()
    }
}

impl Render for GpuiThemeEditorWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.store.read(cx).palette();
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
            .child(div().flex_1().min_h_0().w_full().child(self.page.clone()))
            .child(self.footer(&p, cx))
    }
}
