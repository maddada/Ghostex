//! The small rows and headings the sections share.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn strength_slider_row(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (exact, strength) = strength_from_settings(values);
        let strength_label = if exact.is_some() {
            format!("{}%", strength.round() as i64)
        } else {
            format!("~{}%", strength.round() as i64)
        };
        let strength_saver = self.tracked_slider_saver(
            "float-glass-strength",
            &[
                "windowGlassSidebarOpacityDark",
                "windowGlassWorkAreaTintDark",
                "windowGlassSidebarOpacityLight",
                "windowGlassWorkAreaTintLight",
            ],
            |store, value, _commit, cx| {
                let gaps = strength_gaps(&store.values());
                store.apply_patch(strength_patch(value, gaps), "settings:control", cx);
            },
            cx,
        );
        self.compact_slider_row(
            p,
            "Strength",
            strength_label,
            SliderBinding {
                key: "float-glass-strength",
                min: STRENGTH_MIN,
                max: STRENGTH_MAX,
                step: STRENGTH_STEP,
            },
            strength,
            strength_saver,
            window,
            cx,
        )
    }

    // ---- compact UI building blocks ----------------------------------------------------------

    pub(super) fn section_heading(
        p: &SettingsPalette,
        title: &str,
        readout: Option<String>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .mb(px(6.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(hsla(p.muted))
                    .child(title.to_uppercase()),
            )
            .when_some(readout, |this, text| {
                this.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(11.0))
                        .text_color(hsla(p.muted))
                        .child(text),
                )
            })
            .into_any_element()
    }

    pub(super) fn section_box(p: &SettingsPalette, content: Vec<AnyElement>) -> AnyElement {
        v_flex()
            .w_full()
            .py(px(10.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .children(content)
            .into_any_element()
    }

    pub(super) fn segmented(
        &self,
        p: &SettingsPalette,
        id_prefix: &'static str,
        options: &[(&'static str, &'static str)],
        current: &str,
        on_pick: impl Fn(&mut Self, &'static str, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let track_bg = hsla(p.foreground_alpha(0.06));
        let active_bg = hsla(p.foreground_alpha(if p.light { 0.14 } else { 0.16 }));
        let hover_bg = hsla(p.foreground_alpha(0.09));
        let fg = hsla(p.foreground);
        let muted = hsla(p.muted);
        h_flex()
            .w_full()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(track_bg)
            .children(options.iter().map(|&(value, label)| {
                let selected = value == current;
                let on_pick = on_pick.clone();
                div()
                    .id(SharedString::from(format!("{id_prefix}-{value}")))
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
                    .on_click(cx.listener(move |editor, _: &ClickEvent, window, cx| {
                        on_pick(editor, value, window, cx);
                    }))
                    .child(label)
            }))
            .into_any_element()
    }

    pub(super) fn compact_slider_row(
        &mut self,
        p: &SettingsPalette,
        label: &'static str,
        readout: String,
        binding: SliderBinding,
        value: f64,
        saver: SliderSaver,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let track = step_slider(self, p, binding, value, saver, window, cx);
        v_flex()
            .w_full()
            .gap(px(4.0))
            .pt(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(p.foreground))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(p.muted))
                            .child(readout),
                    ),
            )
            .child(div().w_full().child(track))
            .into_any_element()
    }

    pub(super) fn fold_button(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        open: bool,
        on_toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fg = hsla(p.foreground);
        let muted = hsla(p.muted);
        h_flex()
            .id(id)
            .w_full()
            .mt(px(6.0))
            .py(px(4.0))
            .gap(px(5.0))
            .items_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .text_color(muted)
            .hover(move |s| s.text_color(fg))
            .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                on_toggle(editor, cx);
            }))
            .child(settings_icon(
                if open {
                    ICON_CHEVRON_DOWN
                } else {
                    ICON_CHEVRON_RIGHT
                },
                12.0,
                p.muted,
            ))
            .child(label)
            .into_any_element()
    }

    pub(super) fn compact_toggle_row(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        checked: bool,
        on_toggle: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let track_bg = if checked {
            hsla(p.foreground)
        } else {
            hsla(p.foreground_alpha(0.14))
        };
        let knob_bg = if checked {
            hsla(p.modal.solid_surface)
        } else {
            hsla(p.foreground_alpha(0.75))
        };
        h_flex()
            .id(id)
            .w_full()
            .pt(px(6.0))
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                on_toggle(editor, !checked, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.foreground))
                    .child(label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(30.0))
                    .h(px(17.0))
                    .rounded(px(9.0))
                    .bg(track_bg)
                    .p(px(2.0))
                    .flex()
                    .items_center()
                    .when(checked, |this| this.justify_end())
                    .child(div().size(px(13.0)).rounded_full().bg(knob_bg)),
            )
            .into_any_element()
    }
}
