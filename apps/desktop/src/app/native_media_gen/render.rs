//! Native GPUI renderer for the Media Gen view (works identically in Desktop and Web).

use ghostex_gx_protocol::media_sound::SoundType;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::input::{Input, Textarea};
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};

use super::model::{GalleryFilter, GalleryItem, GenKind, MediaGenPage};
use crate::app::helpers::workspace_column_background;
use crate::app::window::native_modal_kit::{ModalButtonTone, ModalPalette, hsla, modal_icon};

fn truncate_words(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let slice: String = trimmed.chars().take(max_chars).collect();
    if let Some(idx) = slice.rfind(char::is_whitespace) {
        if idx >= max_chars / 2 {
            return format!("{}…", slice[..idx].trim_end());
        }
    }
    format!("{}…", slice.trim_end())
}

impl MediaGenPage {
    fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => ModalPalette::resolve(false, None),
        }
    }

    pub(super) fn action_button(
        &self,
        p: &ModalPalette,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        tone: ModalButtonTone,
        disabled: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = label.into();
        let (bg, bg_hover, border, text_color) = match tone {
            ModalButtonTone::Primary => (p.accent, p.accent, p.accent, p.primary_button_text()),
            ModalButtonTone::Neutral => (p.raised, p.raised_hover, p.hairline, p.foreground),
            ModalButtonTone::Danger => (p.raised, p.raised_hover, p.destructive, p.destructive),
        };
        h_flex()
            .id(id.into())
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .h(px(32.0))
            .px(px(14.0))
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(border))
            .bg(hsla(bg))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(text_color))
            .whitespace_nowrap()
            .when(disabled, |this| this.opacity(0.5).cursor_default())
            .when(!disabled, |this| {
                this.cursor_pointer()
                    .hover(move |s| s.bg(hsla(bg_hover)))
                    .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            })
            .child(label)
            .into_any_element()
    }

    pub(super) fn pill_button(
        &self,
        p: &ModalPalette,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = label.into();
        div()
            .id(id.into())
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(hsla(if active { p.accent } else { p.hairline }))
            .bg(hsla(if active { p.raised_hover } else { p.raised }))
            .text_size(px(12.0))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(hsla(if active { p.foreground } else { p.muted }))
            .whitespace_nowrap()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            .child(label)
            .into_any_element()
    }

    fn render_header(&mut self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let spend_pct = if self.daily_cap_usd > 0.0 {
            (self.today_spend_usd / self.daily_cap_usd).min(1.0)
        } else {
            0.0
        };
        let spend_color = if spend_pct >= 0.9 {
            p.destructive
        } else if spend_pct >= 0.6 {
            p.accent
        } else {
            p.muted
        };

        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(20.0))
            .py(px(14.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(modal_icon("titlebar/photo.svg", 18.0, p.foreground))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child("Media Gen"),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(hsla(p.raised))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .text_size(px(11.5))
                            .text_color(hsla(p.muted))
                            .child(format!("Main: {}", self.main_name)),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(hsla(p.raised))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .text_size(px(11.5))
                            .text_color(hsla(spend_color))
                            .child(format!(
                                "${:.2} / ${:.2} today",
                                self.today_spend_usd, self.daily_cap_usd
                            )),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.action_button(
                        p,
                        "media-gen-refresh",
                        if self.loading {
                            "Refreshing..."
                        } else {
                            "Refresh"
                        },
                        ModalButtonTone::Neutral,
                        self.loading,
                        |this: &mut Self, _, cx| this.reload(cx),
                        cx,
                    ))
                    .child(self.action_button(
                        p,
                        "media-gen-open-settings",
                        "Providers & Settings",
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, _, cx| this.open_media_settings(cx),
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn render_generator_bar(&mut self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.kind;
        let active_default = self.active_default_spec().map(str::to_string);
        let active_selected = if kind == GenKind::Audio {
            self.active_sound_model(cx).map(|model| model.spec.clone())
        } else {
            self.selected_model.clone().or(active_default.clone())
        };
        let candidates: Vec<_> = self
            .models_for_active_kind()
            .into_iter()
            .take(9)
            .cloned()
            .collect();
        let dur = self.video_duration;
        let res = self.video_resolution;

        let mut model_chips = h_flex().gap(px(6.0)).flex_wrap().items_center();
        for m in &candidates {
            let spec = m.spec.clone();
            let is_picked = active_selected.as_deref() == Some(spec.as_str());
            let price_hint = if kind == GenKind::Video {
                let est = m.est_for_video(dur, res);
                format!("~${est:.2}")
            } else if kind == GenKind::Audio {
                self.sound_price_text(m, cx)
            } else if m.included_in_plan {
                "Included".to_string()
            } else {
                m.price_label.clone()
            };
            let ready_suffix = if m.ready { "" } else { " (setup needed)" };
            let chip_label = format!("{} · {price_hint}{ready_suffix}", m.label);
            let spec_for_click = spec.clone();
            model_chips = model_chips.child(self.pill_button(
                p,
                format!("mg-model-{spec}"),
                chip_label,
                is_picked,
                move |this, _, cx| {
                    this.selected_model = Some(spec_for_click.clone());
                    if !this.generating {
                        this.banner = None;
                    }
                    cx.notify();
                },
                cx,
            ));
        }

        let sound_locked = kind == GenKind::Audio && !self.sound_ready;
        let sound_options = (kind == GenKind::Audio)
            .then(|| self.render_sound_options(p, cx))
            .flatten();
        let price_question = (kind == GenKind::Audio)
            .then(|| self.render_price_question(p, cx))
            .flatten();
        let prompt_input = if kind == GenKind::Audio {
            Textarea::new(&self.sound.text)
                .with_size(ComponentSize::Medium)
                .into_any_element()
        } else {
            Input::new(&self.prompt_input)
                .with_size(ComponentSize::Medium)
                .into_any_element()
        };
        let ref_input = Input::new(&self.ref_image_input).with_size(ComponentSize::Small);
        let custom_input = Input::new(&self.custom_model_input).with_size(ComponentSize::Small);

        let kind_bar = h_flex()
            .gap(px(6.0))
            .items_center()
            .child(self.pill_button(
                p,
                "mg-kind-image",
                "Image",
                kind == GenKind::Image,
                |this, _, cx| this.set_kind(GenKind::Image, cx),
                cx,
            ))
            .child(self.pill_button(
                p,
                "mg-kind-edit",
                "Edit",
                kind == GenKind::Edit,
                |this, _, cx| this.set_kind(GenKind::Edit, cx),
                cx,
            ))
            .child(self.pill_button(
                p,
                "mg-kind-video",
                "Video",
                kind == GenKind::Video,
                |this, _, cx| this.set_kind(GenKind::Video, cx),
                cx,
            ))
            .child(self.pill_button(
                p,
                "mg-kind-audio",
                "Audio",
                kind == GenKind::Audio,
                |this, _, cx| this.set_kind(GenKind::Audio, cx),
                cx,
            ));

        let mut usual_sounds = self.usual_sound_models().into_iter();
        let (first, active_secondary) = match kind {
            GenKind::Image => (
                active_default.as_deref(),
                self.default_image_secondary.as_deref(),
            ),
            GenKind::Edit => (
                active_default.as_deref(),
                self.default_edit_secondary.as_deref(),
            ),
            GenKind::Video => (
                active_default.as_deref(),
                self.default_video_secondary.as_deref(),
            ),
            GenKind::Audio => (
                usual_sounds.next().map(|model| model.spec.as_str()),
                usual_sounds.next().map(|model| model.spec.as_str()),
            ),
        };
        let hint_text = if kind == GenKind::Video {
            "Pick a video model. The prices are for this length and size:".to_string()
        } else if let Some(def) = first {
            let name = |spec: &str| {
                self.models_for_active_kind()
                    .into_iter()
                    .find(|model| model.spec == spec)
                    .map_or_else(|| spec.to_string(), |model| model.label.clone())
            };
            let def = name(def);
            match active_secondary.map(name) {
                Some(sec) => {
                    format!("{def} makes it, and {sec} if that fails. Or pick another one:")
                }
                None => format!("{def} makes it. Or pick another one:"),
            }
        } else {
            "Pick a model, or type one as provider:model:".to_string()
        };

        v_flex()
            .w_full()
            .gap(px(10.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(hsla(p.surface))
            .border_1()
            .border_color(hsla(p.hairline))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(kind_bar)
                    .when(kind == GenKind::Audio, |el| {
                        el.child(self.render_sound_types(p, cx))
                    })
                    .when(kind == GenKind::Video, |el| {
                        el.child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(hsla(p.muted))
                                        .child("Clip:"),
                                )
                                .child(self.pill_button(
                                    p,
                                    "mg-dur-5",
                                    "5s",
                                    dur == 5,
                                    |this, _, cx| {
                                        this.video_duration = 5;
                                        cx.notify();
                                    },
                                    cx,
                                ))
                                .child(self.pill_button(
                                    p,
                                    "mg-dur-8",
                                    "8s",
                                    dur == 8,
                                    |this, _, cx| {
                                        this.video_duration = 8;
                                        cx.notify();
                                    },
                                    cx,
                                ))
                                .child(self.pill_button(
                                    p,
                                    "mg-res-480",
                                    "480p",
                                    res == "480p",
                                    |this, _, cx| {
                                        this.video_resolution = "480p";
                                        cx.notify();
                                    },
                                    cx,
                                ))
                                .child(self.pill_button(
                                    p,
                                    "mg-res-720",
                                    "720p",
                                    res == "720p",
                                    |this, _, cx| {
                                        this.video_resolution = "720p";
                                        cx.notify();
                                    },
                                    cx,
                                ))
                                .child(self.pill_button(
                                    p,
                                    "mg-res-1080",
                                    "1080p",
                                    res == "1080p",
                                    |this, _, cx| {
                                        this.video_resolution = "1080p";
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(div().flex_1().child(prompt_input))
                    .child(self.action_button(
                        p,
                        "mg-generate-btn",
                        if self.generating {
                            "Generating..."
                        } else {
                            "Generate"
                        },
                        ModalButtonTone::Primary,
                        self.generating || sound_locked || self.pause_message.is_some(),
                        |this: &mut Self, _, cx| this.generate_now(false, cx),
                        cx,
                    ))
                    .when(active_default.is_none() && kind != GenKind::Video, |el| {
                        el.child(self.action_button(
                            p,
                            "mg-save-and-gen-btn",
                            "Save default & Generate",
                            ModalButtonTone::Neutral,
                            self.generating || sound_locked || self.pause_message.is_some(),
                            |this: &mut Self, _, cx| this.generate_now(true, cx),
                            cx,
                        ))
                    }),
            )
            .children(sound_options)
            .children(price_question)
            .when(sound_locked, |el| {
                el.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.destructive))
                        .child(ghostex_i18n::tr_args(
                            "{computer} keeps your keys and runs an older Ghostex without sound. Update it, then try again.",
                            &[("computer", &self.main_name)],
                        )),
                )
            })
            .when(kind == GenKind::Edit || kind == GenKind::Video, |el| {
                el.child(div().w_full().child(ref_input))
            })
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(p.muted))
                            .child(hint_text),
                    )
                    .child(model_chips)
                    .child(div().w_full().child(custom_input)),
            )
            .when_some(self.banner.clone(), |el, (ok, msg)| {
                el.child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(hsla(p.raised))
                        .border_1()
                        .border_color(hsla(if ok { p.accent } else { p.destructive }))
                        .text_size(px(12.0))
                        .text_color(hsla(if ok { p.foreground } else { p.destructive }))
                        .child(msg),
                )
            })
            .into_any_element()
    }

    fn render_gallery_card(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thumb = self.thumbs.get(&item.id).cloned();
        let id_for_click = item.id.clone();
        let prompt_short = truncate_words(&item.prompt, 74);
        let cost = item.cost_text();
        let dims = match (item.width, item.height, item.duration_secs) {
            (Some(w), Some(h), _) => format!("{w}x{h}"),
            _ if item.kind == "audio" => super::sound::length_words(item),
            (_, _, Some(d)) => format!("{}s {}", d, item.resolution.as_deref().unwrap_or("720p")),
            _ => item.kind.clone(),
        };

        // A sound's button is in its player, a picture's and a film's on their corner.
        let group = format!("mg-media-{}", item.id);
        let download = (item.status == "completed" && item.kind != "audio")
            .then(|| self.item_download_press(item, cx))
            .flatten();
        let media_box = div()
            .group(group.clone())
            .relative()
            .w_full()
            .h(px(156.0))
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(hsla(p.raised))
            .border_1()
            .border_color(hsla(p.hairline))
            .flex()
            .items_center()
            .justify_center()
            .child(if let Some(image) = thumb {
                img(image)
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else if item.kind == "audio" && item.status == "completed" {
                self.render_sound_card(p, item, cx)
            } else if item.kind == "video" {
                v_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(modal_icon("modals/settings/player-play.svg", 24.0, p.muted))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(p.muted))
                            .child(format!("Video · {dims}")),
                    )
                    .into_any_element()
            } else if item.status == "failed" {
                div()
                    .px(px(10.0))
                    .text_size(px(11.5))
                    .text_color(hsla(p.destructive))
                    .child("Generation failed")
                    .into_any_element()
            } else {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child("Loading preview...")
                    .into_any_element()
            })
            .children(download.map(|press| {
                crate::app::helpers::download_button::picture_download_button(
                    format!("mg-card-download-{}", item.id),
                    &prompt_short,
                    group,
                    1.0,
                    crate::app::helpers::window_glass_active(),
                    press,
                )
            }));

        v_flex()
            .id(SharedString::from(format!("mg-card-{}", item.id)))
            .w(px(236.0))
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(hsla(p.surface))
            .border_1()
            .border_color(hsla(if selected { p.accent } else { p.hairline }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_id = Some(id_for_click.clone());
                this.copied_note = None;
                cx.notify();
            }))
            .child(media_box)
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(prompt_short),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(div().text_size(px(11.0)).text_color(hsla(p.muted)).child(
                        if dims.is_empty() {
                            item.provider.clone()
                        } else {
                            format!("{} · {dims}", item.provider)
                        },
                    ))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(999.0))
                            .bg(hsla(p.raised))
                            .text_size(px(11.0))
                            .text_color(hsla(if item.included_in_plan {
                                p.success
                            } else {
                                p.muted
                            }))
                            .child(cost),
                    ),
            )
            .when(!item.origin_computer.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(p.muted))
                        .child(format!("From {}", item.origin_computer)),
                )
            })
            .into_any_element()
    }

    fn render_inspector(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thumb = self.thumbs.get(&item.id).cloned();
        let file_path = item.file_path.clone().unwrap_or_default();
        let reused = item.clone();
        let is_sound = item.kind == "audio" && item.status == "completed";
        let id_del = item.id.clone();

        v_flex()
            .w(px(320.0))
            .flex_shrink_0()
            .gap(px(10.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(hsla(p.surface))
            .border_1()
            .border_color(hsla(p.hairline))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child("Details"),
                    )
                    .child(self.action_button(
                        p,
                        "mg-close-inspector",
                        "Close",
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, _, cx| {
                            this.selected_id = None;
                            cx.notify();
                        },
                        cx,
                    )),
            )
            .when_some(thumb, |el, image| {
                el.child(
                    div()
                        .w_full()
                        .h(px(240.0))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(hsla(p.raised))
                        .child(img(image).w_full().h_full().object_fit(ObjectFit::Contain)),
                )
            })
            .when(is_sound, |el| {
                el.child(self.render_sound_item(p, item, true, None))
            })
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(p.foreground))
                    .child(item.prompt.clone()),
            )
            .child(
                v_flex()
                    .gap(px(4.0))
                    .text_size(px(11.5))
                    .text_color(hsla(p.muted))
                    .when(item.kind == "audio", |el| {
                        el.child(super::sound::sound_kind_words(item))
                    })
                    .child(format!("Model: {}:{}", item.provider, item.model))
                    .child(format!("Cost: {}", item.cost_text()))
                    .child(format!("Origin computer: {}", item.origin_computer))
                    .when_some(item.fallback_from.clone(), |el, fb| {
                        el.child(format!("The first model couldn't make it: {fb}"))
                    })
                    .when_some(item.error.clone(), |el, err| {
                        el.child(
                            div()
                                .text_color(hsla(p.destructive))
                                .child(format!("Error: {err}")),
                        )
                    })
                    .when(!file_path.is_empty(), |el| {
                        el.child(format!("Path: {file_path}"))
                    }),
            )
            .children(self.render_file_actions(p, item, cx))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .child(self.action_button(
                        p,
                        "mg-reuse-prompt",
                        "Reuse prompt",
                        ModalButtonTone::Neutral,
                        false,
                        move |this: &mut Self, window, cx| this.reuse_prompt(&reused, window, cx),
                        cx,
                    ))
                    .child(self.action_button(
                        p,
                        "mg-delete-item",
                        "Delete",
                        ModalButtonTone::Danger,
                        false,
                        move |this: &mut Self, _, cx| this.delete_item(id_del.clone(), cx),
                        cx,
                    )),
            )
            .when_some(self.copied_note.clone(), |el, (ok, msg)| {
                el.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(if ok { p.success } else { p.destructive }))
                        .child(msg),
                )
            })
            .into_any_element()
    }
}

impl MediaGenPage {
    /// Puts an item's text back where it was asked for.
    fn reuse_prompt(&mut self, item: &GalleryItem, window: &mut Window, cx: &mut Context<Self>) {
        let is_sound = item.kind == "audio";
        if is_sound != (self.kind == GenKind::Audio) {
            self.set_kind(
                if is_sound {
                    GenKind::Audio
                } else {
                    GenKind::Image
                },
                cx,
            );
        }
        let sound = item.sound_type.as_deref().and_then(SoundType::from_str_id);
        if let Some(sound) = sound.filter(|sound| *sound != self.sound.sound) {
            self.set_sound_type(sound, window, cx);
        }
        let text = item.prompt.clone();
        if is_sound {
            let input = &self.sound.text;
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        } else {
            let input = &self.prompt_input;
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        cx.notify();
    }
}

impl Render for MediaGenPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let bg = workspace_column_background();
        let header = self.render_header(&p, cx);
        let generator = self.render_generator_bar(&p, cx);
        let filter = self.filter;
        let search_input = Input::new(&self.search_input).with_size(ComponentSize::Small);

        let filter_bar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(self.pill_button(
                        &p,
                        "mg-f-all",
                        "All",
                        filter == GalleryFilter::All,
                        |this, _, cx| this.set_filter(GalleryFilter::All, cx),
                        cx,
                    ))
                    .child(self.pill_button(
                        &p,
                        "mg-f-image",
                        "Images",
                        filter == GalleryFilter::Image,
                        |this, _, cx| this.set_filter(GalleryFilter::Image, cx),
                        cx,
                    ))
                    .child(self.pill_button(
                        &p,
                        "mg-f-edit",
                        "Edits",
                        filter == GalleryFilter::Edit,
                        |this, _, cx| this.set_filter(GalleryFilter::Edit, cx),
                        cx,
                    ))
                    .child(self.pill_button(
                        &p,
                        "mg-f-video",
                        "Videos",
                        filter == GalleryFilter::Video,
                        |this, _, cx| this.set_filter(GalleryFilter::Video, cx),
                        cx,
                    ))
                    .child(self.pill_button(
                        &p,
                        "mg-f-audio",
                        "Audio",
                        filter == GalleryFilter::Audio,
                        |this, _, cx| this.set_filter(GalleryFilter::Audio, cx),
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(div().w(px(260.0)).child(search_input))
                    .child(self.action_button(
                        &p,
                        "mg-search-apply",
                        "Search",
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, _, cx| this.reload(cx),
                        cx,
                    )),
            );

        let items = self.items.clone();
        let selected_item = self
            .selected_id
            .as_ref()
            .and_then(|sel| items.iter().find(|i| &i.id == sel))
            .cloned();

        let grid: AnyElement = if items.is_empty() {
            v_flex()
                .w_full()
                .py(px(48.0))
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(modal_icon("titlebar/photo.svg", 28.0, p.muted))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child("No generated media yet"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child(format!(
                            "Generate above or ask any agent (`ghostex media image \"...\"`). Every output from every computer appears here on {}.",
                            self.main_name
                        )),
                )
                .into_any_element()
        } else {
            let mut wrap = h_flex().w_full().flex_wrap().gap(px(12.0)).items_start();
            for item in &items {
                let is_sel = self.selected_id.as_deref() == Some(item.id.as_str());
                wrap = wrap.child(self.render_gallery_card(&p, item, is_sel, cx));
            }
            wrap.into_any_element()
        };

        let inspector = selected_item
            .as_ref()
            .map(|it| self.render_inspector(&p, it, cx));

        let menus = self.render_sound_menus(&p, window, cx);
        v_flex()
            .id("ghostex-media-gen-page")
            .track_focus(&self.focus)
            .size_full()
            .bg(bg)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.sound_menu_key(&event.keystroke.key, cx) {
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" {
                    if this.selected_id.is_some() {
                        this.selected_id = None;
                        cx.notify();
                    } else if let Some(app) = this.app.upgrade() {
                        app.update(cx, |app, cx| app.leave_media_gen_page(cx));
                    }
                }
            }))
            .child(header)
            .child(
                div()
                    .id("ghostex-media-gen-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(20.0))
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(16.0))
                            .when_some(self.pause_message.clone(), |el, msg| {
                                el.child(
                                    div()
                                        .p(px(12.0))
                                        .rounded(px(10.0))
                                        .bg(hsla(p.surface))
                                        .border_1()
                                        .border_color(hsla(p.destructive))
                                        .text_size(px(12.5))
                                        .text_color(hsla(p.destructive))
                                        .child(msg),
                                )
                            })
                            .child(generator)
                            .child(filter_bar)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .gap(px(16.0))
                                    .child(div().flex_1().child(grid))
                                    .when_some(inspector, |el, panel| el.child(panel)),
                            ),
                    ),
            )
            .children(menus)
    }
}
