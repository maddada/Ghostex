//! The artwork strip and the controls under it.

use super::*;

impl GpuiThemeEditorWindow {
    pub(super) fn cached_picture(
        &mut self,
        kind: &str,
        id: &str,
        bytes: fn(&str) -> Option<&'static [u8]>,
    ) -> Option<Arc<Image>> {
        let key = format!("{kind}-{id}");
        if let Some(picture) = self.posters.get(&key) {
            return Some(picture.clone());
        }
        let picture = Arc::new(Image::from_bytes(ImageFormat::Webp, bytes(id)?.to_vec()));
        self.posters.insert(key, picture.clone());
        Some(picture)
    }

    fn cached_live_poster(&mut self, style: &str, light: bool) -> Option<Arc<Image>> {
        let style = if style == "video" { "ink" } else { style };
        let key = format!("live-{style}-{}", if light { "light" } else { "dark" });
        if let Some(picture) = self.posters.get(&key) {
            return Some(picture.clone());
        }
        let picture = live_poster(style, light)?;
        self.posters.insert(key, picture.clone());
        Some(picture)
    }

    pub(super) fn cached_source_art(&mut self, source: &str) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.source_images.get(source) {
            return Some(image.clone());
        }
        let image = source_art(source)?;
        self.source_images.insert(source.to_string(), image.clone());
        Some(image)
    }

    fn artwork_strip_tile(
        p: &SettingsPalette,
        id: SharedString,
        title: String,
        tip: String,
        selected: bool,
        preview: AnyElement,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .id(id)
            .w(px(68.0))
            .flex_shrink_0()
            .gap(px(3.0))
            .cursor_pointer()
            .tooltip(tooltip_text(tip))
            .on_click(cx.listener(on_click))
            .child(
                div()
                    .w_full()
                    .h(px(36.0))
                    .rounded(px(5.0))
                    .overflow_hidden()
                    .bg(hsla(p.raised))
                    .border_color(if selected {
                        hsla(p.foreground)
                    } else {
                        hsla(p.hairline)
                    })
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
                    .child(title),
            )
            .into_any_element()
    }

    pub(super) fn artwork_section(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        dark: bool,
        picked: &Backdrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let labels: Vec<(String, String)> = gallery_themes()
            .into_iter()
            .map(|theme| {
                let label = theme.label.clone().unwrap_or_else(|| {
                    theme
                        .name
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_string()
                });
                (theme.id, label)
            })
            .collect();
        let active_name = match picked {
            Backdrop::None => "None".to_string(),
            Backdrop::Artwork(id) => artwork_by_id(id)
                .map(|a| a.name.to_string())
                .unwrap_or_else(|| (*id).to_string()),
            Backdrop::YourImage => "Your image".to_string(),
            Backdrop::Live => "Animated".to_string(),
        };

        let mut tiles: Vec<AnyElement> = Vec::with_capacity(ARTWORKS.len() + 3);
        tiles.push(Self::artwork_strip_tile(
            p,
            "float-artwork-none".into(),
            "None".into(),
            "No artwork".into(),
            *picked == Backdrop::None,
            div().size_full().bg(hsla(p.raised)).into_any_element(),
            move |editor, _, _, cx| editor.pick_no_artwork(dark, false, cx),
            cx,
        ));
        for artwork in ARTWORKS {
            let id = artwork.id;
            let short = labels
                .iter()
                .find(|(theme_id, _)| theme_id == id)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| artwork.name.to_string());
            let picture = self.cached_picture("theme-art", id, artwork_thumbnail_bytes);
            let preview = div()
                .size_full()
                .when_some(picture, |this, pic| {
                    this.child(img(pic).size_full().object_fit(ObjectFit::Cover))
                })
                .into_any_element();
            tiles.push(Self::artwork_strip_tile(
                p,
                SharedString::from(format!("float-art-{id}")),
                short,
                artwork.name.to_string(),
                *picked == Backdrop::Artwork(id),
                preview,
                move |editor, _, _, cx| editor.select_artwork(id, dark, cx),
                cx,
            ));
        }

        // Your image…
        let path = your_image_path(values, dark);
        let yours_picked = *picked == Backdrop::YourImage;
        let yours_preview = match path.clone() {
            Some(path) => file_preview(path, false),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(p.foreground_alpha(0.04)))
                .child(settings_icon(ICON_PLUS, 13.0, p.muted))
                .into_any_element(),
        };
        tiles.push(Self::artwork_strip_tile(
            p,
            "float-artwork-yours".into(),
            "Your image".into(),
            "Your image: any picture behind the window".into(),
            yours_picked,
            yours_preview,
            move |editor, _, _, cx| editor.pick_your_image(dark, yours_picked, cx),
            cx,
        ));

        // Animated at the end of the Artwork strip.
        let active_style = values.string(if dark || values.string("windowGlass") == "auto" {
            "windowGlassLiveStyleDark"
        } else {
            "windowGlassLiveStyleLight"
        });
        let live_pic = self.cached_live_poster(&active_style, !dark);
        let live_preview = div()
            .size_full()
            .when_some(live_pic, |this, pic| {
                this.child(img(pic).size_full().object_fit(ObjectFit::Cover))
            })
            .into_any_element();
        tiles.push(Self::artwork_strip_tile(
            p,
            "float-artwork-live".into(),
            "Animated".into(),
            "Animated: a calm animation in your theme colours, or your own video".into(),
            *picked == Backdrop::Live,
            live_preview,
            move |editor, _, _, cx| editor.pick_live(dark, cx),
            cx,
        ));

        let picked_slot = match picked {
            Backdrop::None => None,
            Backdrop::Artwork(id) => ARTWORKS
                .iter()
                .position(|artwork| artwork.id == *id)
                .map(|index| index + 1),
            Backdrop::YourImage => Some(ARTWORKS.len() + 1),
            Backdrop::Live => Some(ARTWORKS.len() + 2),
        };
        if let Some(slot) = picked_slot
            && self.artworks_revealed != Some(dark)
        {
            self.artworks_revealed = Some(dark);
            self.artworks_reveal.set(Some(slot));
        }
        let scroll = self.artworks_scroll.clone();
        let wheel = strip_wheel_layer(&scroll, &self.artworks_wheel);
        let reveal = self.artworks_reveal.clone();
        let measure = scroll.clone();
        let entity = cx.entity_id();

        let strip = div()
            .relative()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id("float-artworks-strip")
                    .w_full()
                    .flex()
                    .items_start()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&scroll)
                    .gap(px(6.0))
                    .pb(px(2.0))
                    .children(tiles),
            )
            .child(wheel)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, cx| {
                        if let Some(slot) = reveal.get()
                            && let Some(tile) = measure.bounds_for_item(slot)
                        {
                            reveal.set(None);
                            let view = measure.bounds();
                            let centre = tile.left() - view.left() + tile.size.width / 2.0;
                            let target = (view.size.width / 2.0 - centre)
                                .clamp(-measure.max_offset().x, px(0.0));
                            measure.set_offset(point(target, measure.offset().y));
                            cx.notify(entity);
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element();

        let mut content = vec![
            Self::section_heading(p, "Artwork", Some(active_name)),
            strip,
        ];

        match picked {
            Backdrop::Artwork(_) | Backdrop::YourImage => {
                if *picked == Backdrop::YourImage && path.is_none() {
                    let hover_bg = hsla(p.foreground_alpha(0.10));
                    content.push(
                        h_flex()
                            .w_full()
                            .pt(px(6.0))
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(11.0))
                                    .text_color(hsla(p.muted))
                                    .child(ghostex_i18n::tr("No picture chosen yet.")),
                            )
                            .child(
                                div()
                                    .id("float-artwork-choose-pic")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(hsla(p.hairline))
                                    .bg(hsla(p.foreground_alpha(0.05)))
                                    .hover(move |s| s.bg(hover_bg))
                                    .cursor_pointer()
                                    .text_size(px(11.0))
                                    .text_color(hsla(p.foreground))
                                    .on_click(cx.listener(move |editor, _, _, cx| {
                                        editor.pick_your_image(dark, true, cx);
                                    }))
                                    .child(ghostex_i18n::tr("Choose picture…")),
                            )
                            .into_any_element(),
                    );
                }
                content.push(self.strength_slider_row(p, values, window, cx));
                let dim = values.f64("windowArtDim");
                let dim_saver = self.tracked_slider_saver(
                    "float-art-dim",
                    &["windowArtDim"],
                    |store, value, commit, cx| {
                        if commit {
                            store.update_setting("windowArtDim", json!(value.round()), cx);
                        } else {
                            store.update_setting_debounced(
                                "windowArtDim",
                                json!(value.round()),
                                cx,
                            );
                        }
                    },
                    cx,
                );
                content.push(self.compact_slider_row(
                    p,
                    "Dimming",
                    format!("{}%", dim.round() as i64),
                    SliderBinding {
                        key: "float-art-dim",
                        min: settings_catalog().number(module::SETTINGS, "MIN_WINDOW_ART_DIM"),
                        max: settings_catalog().number(module::SETTINGS, "MAX_WINDOW_ART_DIM"),
                        step: 1.0,
                    },
                    dim,
                    dim_saver,
                    window,
                    cx,
                ));
                let blur = values.f64("windowArtBlur");
                let blur_saver = self.tracked_slider_saver(
                    "float-art-blur",
                    &["windowArtBlur"],
                    |store, value, commit, cx| {
                        if commit {
                            store.update_setting("windowArtBlur", json!(value.round()), cx);
                        } else {
                            store.update_setting_debounced(
                                "windowArtBlur",
                                json!(value.round()),
                                cx,
                            );
                        }
                    },
                    cx,
                );
                content.push(self.compact_slider_row(
                    p,
                    "Blur",
                    format!("{} pt", blur.round() as i64),
                    SliderBinding {
                        key: "float-art-blur",
                        min: settings_catalog().number(module::SETTINGS, "MIN_WINDOW_ART_BLUR"),
                        max: settings_catalog().number(module::SETTINGS, "MAX_WINDOW_ART_BLUR"),
                        step: 1.0,
                    },
                    blur,
                    blur_saver,
                    window,
                    cx,
                ));
            }
            Backdrop::Live => {
                let single =
                    values.string("windowGlass") == "auto" || same_for_light_and_dark(values);
                let live_key = if dark || single {
                    "windowGlassLiveStyleDark"
                } else {
                    "windowGlassLiveStyleLight"
                };
                let current_live = values.string(live_key);
                let options =
                    settings_catalog().options(module::SETTINGS, "WINDOW_GLASS_LIVE_STYLE_OPTIONS");
                let mut cards: Vec<AnyElement> = Vec::with_capacity(options.len());
                for option in options {
                    let style_id = option.value;
                    let style_name = option.label;
                    let selected = current_live == style_id;
                    let picture = self.cached_live_poster(&style_id, !dark);
                    cards.push(
                        v_flex()
                            .id(SharedString::from(format!("float-live-{style_id}")))
                            .w(px(68.0))
                            .gap(px(2.0))
                            .cursor_pointer()
                            .tooltip(tooltip_text(style_name.clone()))
                            .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                                let mut patch = Map::new();
                                patch.insert(live_key.into(), json!(style_id));
                                if single {
                                    patch.insert(
                                        "windowGlassLiveStyleLight".into(),
                                        json!(style_id),
                                    );
                                }
                                patch.insert("windowGlassSource".into(), json!("live"));
                                if editor.store.read(cx).values().string("windowGlass") == "opaque"
                                {
                                    patch.insert(
                                        "windowGlass".into(),
                                        json!(if dark { "auto" } else { "frosted" }),
                                    );
                                }
                                editor.apply_tracked_patch(patch, cx);
                            }))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(34.0))
                                    .rounded(px(5.0))
                                    .overflow_hidden()
                                    .bg(hsla(p.raised))
                                    .border_color(if selected {
                                        hsla(p.foreground)
                                    } else {
                                        hsla(p.hairline)
                                    })
                                    .when(selected, |this| this.border_2())
                                    .when(!selected, |this| this.border_1())
                                    .when_some(picture, |this, pic| {
                                        this.child(
                                            img(pic).size_full().object_fit(ObjectFit::Cover),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if selected {
                                        hsla(p.foreground)
                                    } else {
                                        hsla(p.muted)
                                    })
                                    .when(selected, |this| {
                                        this.font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .child(style_name),
                            )
                            .into_any_element(),
                    );
                }
                content.push(
                    h_flex()
                        .w_full()
                        .mt(px(8.0))
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(cards)
                        .into_any_element(),
                );
                content.push(self.strength_slider_row(p, values, window, cx));
                let speed = values.f64("windowGlassLiveSpeed");
                let speed_label = if (speed - speed.round()).abs() < 1e-6 {
                    format!("{}x", speed as i64)
                } else {
                    format!("{speed:.2}x").replace(".50x", ".5x")
                };
                let speed_saver = self.tracked_slider_saver(
                    "float-live-speed",
                    &["windowGlassLiveSpeed"],
                    |store, value, commit, cx| {
                        let rounded = (value * 4.0).round() / 4.0;
                        if commit {
                            store.update_setting("windowGlassLiveSpeed", json!(rounded), cx);
                        } else {
                            store.update_setting_debounced(
                                "windowGlassLiveSpeed",
                                json!(rounded),
                                cx,
                            );
                        }
                    },
                    cx,
                );
                content.push(
                    self.compact_slider_row(
                        p,
                        "Speed",
                        speed_label,
                        SliderBinding {
                            key: "float-live-speed",
                            min: settings_catalog()
                                .number(module::SETTINGS, "MIN_WINDOW_GLASS_LIVE_SPEED"),
                            max: settings_catalog()
                                .number(module::SETTINGS, "MAX_WINDOW_GLASS_LIVE_SPEED"),
                            step: 0.25,
                        },
                        speed,
                        speed_saver,
                        window,
                        cx,
                    ),
                );
                let bright = values.f64("windowGlassLiveBrightness");
                let bright_saver = self.tracked_slider_saver(
                    "float-live-brightness",
                    &["windowGlassLiveBrightness"],
                    |store, value, commit, cx| {
                        if commit {
                            store.update_setting(
                                "windowGlassLiveBrightness",
                                json!(value.round()),
                                cx,
                            );
                        } else {
                            store.update_setting_debounced(
                                "windowGlassLiveBrightness",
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
                        "Brightness",
                        format!("{}%", bright.round() as i64),
                        SliderBinding {
                            key: "float-live-brightness",
                            min: settings_catalog()
                                .number(module::SETTINGS, "MIN_WINDOW_GLASS_LIVE_BRIGHTNESS"),
                            max: settings_catalog()
                                .number(module::SETTINGS, "MAX_WINDOW_GLASS_LIVE_BRIGHTNESS"),
                            step: 1.0,
                        },
                        bright,
                        bright_saver,
                        window,
                        cx,
                    ),
                );
                let plugged = values.bool("windowGlassVideoOnlyOnPower");
                content.push(self.compact_toggle_row(
                    p,
                    "float-live-power",
                    "Play only when plugged in",
                    plugged,
                    |editor, checked, cx| {
                        editor.save_one("windowGlassVideoOnlyOnPower", json!(checked), cx)
                    },
                    cx,
                ));
            }
            Backdrop::None => {}
        }
        Self::section_box(p, content)
    }
}
