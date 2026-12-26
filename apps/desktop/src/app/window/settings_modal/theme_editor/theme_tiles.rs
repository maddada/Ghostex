//! The theme tiles.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn themes_grid_section(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let themes: Vec<GalleryTheme> = gallery_themes();
        let active_id: Option<String> =
            applied_theme(&themes, values).map(|(t, _, _)| t.id.clone());
        let active_name = active_id
            .as_deref()
            .and_then(|id| themes.iter().find(|t| t.id == id))
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Custom colour".to_string());
        let total = themes.len();
        let count = if self.all_themes {
            total
        } else {
            INITIAL_THEME_TILES.min(total)
        };
        let mut tiles: Vec<AnyElement> = Vec::with_capacity(count);
        for theme in themes.iter().take(count) {
            let id = theme.id.clone();
            let label = theme.label.clone().unwrap_or_else(|| {
                theme
                    .name
                    .split_whitespace()
                    .next()
                    .unwrap_or(&theme.name)
                    .to_string()
            });
            let selected = active_id.as_deref() == Some(id.as_str());
            let preview = theme_preview(
                &gallery_theme_values(theme),
                theme.dark,
                &mut |art| self.cached_picture("theme-art", art, artwork_thumbnail_bytes),
                40.0,
                0.0,
            );
            let ring_color = if selected {
                hsla(p.foreground)
            } else {
                hsla(p.hairline)
            };
            let title = theme.name.clone();
            tiles.push(
                v_flex()
                    .id(SharedString::from(format!("float-theme-tile-{id}")))
                    .w(px(68.0))
                    .gap(px(3.0))
                    .cursor_pointer()
                    .tooltip(tooltip_text(title))
                    .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        editor.apply_gallery_theme(&id, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(40.0))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(hsla(p.raised))
                            .border_color(ring_color)
                            .when(selected, |this| this.border_2())
                            .when(!selected, |this| this.border_1())
                            .child(preview),
                    )
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.0))
                            .text_color(if selected {
                                hsla(p.foreground)
                            } else {
                                hsla(p.muted)
                            })
                            .when(selected, |this| {
                                this.font_weight(gpui::FontWeight::SEMIBOLD)
                            })
                            .child(label),
                    )
                    .into_any_element(),
            );
        }
        let mut content = vec![
            Self::section_heading(p, "Theme", Some(active_name)),
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(6.0))
                .children(tiles)
                .into_any_element(),
        ];
        if total > INITIAL_THEME_TILES {
            let expanded = self.all_themes;
            let fg = hsla(p.foreground);
            let muted = hsla(p.muted);
            content.push(
                h_flex()
                    .id("float-theme-toggle-all")
                    .mt(px(6.0))
                    .gap(px(4.0))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(muted)
                    .hover(move |s| s.text_color(fg))
                    .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                        editor.all_themes = !expanded;
                        cx.notify();
                    }))
                    .child(settings_icon(
                        if expanded {
                            ICON_CHEVRON_DOWN
                        } else {
                            ICON_CHEVRON_RIGHT
                        },
                        12.0,
                        p.muted,
                    ))
                    .child(if expanded {
                        "Show fewer".to_string()
                    } else {
                        format!("Show all {total}")
                    })
                    .into_any_element(),
            );
        }
        Self::section_box(p, content)
    }
}
