//! Native GPUI renderer for the Media Gen view (works identically in Desktop and Web).

use ghostex_gx_protocol::media_sound::SoundType;
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};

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

const CARD_GAP: f32 = 12.0;
/// The details' width beside the gallery.
const DETAILS: f32 = 320.0;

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

    /// As many cards beside each other as fit, together as wide as their room.
    fn card_width(&self, beside_details: bool) -> f32 {
        const LEAST: f32 = 205.0;
        let details = if beside_details { DETAILS + 16.0 } else { 0.0 };
        let room = (self.bar.width.get() - 40.0 - details).max(LEAST);
        let columns = ((room + CARD_GAP) / (LEAST + CARD_GAP)).floor();
        ((room - CARD_GAP * (columns - 1.0)) / columns).floor()
    }

    fn render_gallery_card(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        width: f32,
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
            _ => match item.kind.as_str() {
                "image" | "edit" => tr("Picture").to_string(),
                "video" => tr("Video").to_string(),
                other => other.to_string(),
            },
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
            .h(px((width - 22.0) * 0.73))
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
                            .child(format!("{} · {dims}", tr("Video"))),
                    )
                    .into_any_element()
            } else if item.status == "failed" {
                div()
                    .px(px(10.0))
                    .text_size(px(11.5))
                    .text_color(hsla(p.destructive))
                    .child(tr("Generation failed"))
                    .into_any_element()
            } else {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(tr("Loading…"))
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
            .w(px(width))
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
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(hsla(p.muted))
                            .child(if dims.is_empty() {
                                item.provider.clone()
                            } else {
                                format!("{} · {dims}", item.provider)
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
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
                        .child(tr_args(
                            "From {computer}",
                            &[("computer", &item.origin_computer)],
                        )),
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
            .map(|el| match self.narrow() {
                true => el.w_full(),
                false => el.w(px(DETAILS)).flex_shrink_0(),
            })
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
                            .child(tr("Details")),
                    )
                    .child(self.action_button(
                        p,
                        "mg-close-inspector",
                        tr("Close"),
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
                    .child(tr_args(
                        "Model: {model}",
                        &[("model", &format!("{}:{}", item.provider, item.model))],
                    ))
                    .child(tr_args("Cost: {cost}", &[("cost", &item.cost_text())]))
                    .child(tr_args(
                        "Origin computer: {computer}",
                        &[("computer", &item.origin_computer)],
                    ))
                    .when_some(item.fallback_from.clone(), |el, fb| {
                        el.child(tr_args(
                            "The first model couldn't make it: {why}",
                            &[("why", &fb)],
                        ))
                    })
                    .when_some(item.error.clone(), |el, err| {
                        el.child(
                            div()
                                .text_color(hsla(p.destructive))
                                .child(tr_args("Error: {error}", &[("error", &err)])),
                        )
                    })
                    .when(!file_path.is_empty(), |el| {
                        el.child(tr_args("Path: {path}", &[("path", &file_path)]))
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
                        tr("Reuse prompt"),
                        ModalButtonTone::Neutral,
                        false,
                        move |this: &mut Self, window, cx| this.reuse_prompt(&reused, window, cx),
                        cx,
                    ))
                    .child(self.action_button(
                        p,
                        "mg-delete-item",
                        tr("Delete"),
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
    fn render_empty(&self, p: &ModalPalette, cx: &gpui::App) -> AnyElement {
        let looked_for = !self.search_input.read(cx).value().trim().is_empty();
        let (title, words) = if looked_for {
            (
                tr("Nothing found"),
                tr("Try other words, or look under All.").to_string(),
            )
        } else {
            (
                tr("Nothing here yet"),
                tr_args(
                    "Write below what you want, or ask any agent for it. Everything made on any of your computers shows up here, kept on {computer}.",
                    &[("computer", &self.main_name)],
                ),
            )
        };
        v_flex()
            .w_full()
            .py(px(48.0))
            .items_center()
            .gap(px(8.0))
            .child(modal_icon("titlebar/photo.svg", 28.0, p.muted))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(title.to_string()),
            )
            .child(
                div()
                    .max_w(px(520.0))
                    .text_center()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(words),
            )
            .into_any_element()
    }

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
            // The tabs say what is made too, so they follow.
            if self.filter != GalleryFilter::All {
                self.set_filter(self.kind.filter(), cx);
            }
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
            let input = &self.bar.text;
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        cx.notify();
    }
}

impl Render for MediaGenPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let bg = workspace_column_background();
        self.sync_text(window, cx);

        let items = self.items.clone();
        let selected_item = self
            .selected_id
            .as_ref()
            .and_then(|sel| items.iter().find(|i| &i.id == sel))
            .cloned();

        let grid: AnyElement = if items.is_empty() {
            self.render_empty(&p, cx)
        } else {
            let card = self.card_width(selected_item.is_some());
            let mut wrap = h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(CARD_GAP))
                .items_start();
            for item in &items {
                let is_sel = self.selected_id.as_deref() == Some(item.id.as_str());
                wrap = wrap.child(self.render_gallery_card(&p, item, card, is_sel, cx));
            }
            wrap.into_any_element()
        };

        let inspector = selected_item
            .as_ref()
            .map(|it| self.render_inspector(&p, it, cx));

        // A narrow pane has room for one of the two.
        let grid =
            (inspector.is_none() || !self.narrow()).then(|| div().flex_1().min_w_0().child(grid));
        let gallery = h_flex()
            .w_full()
            .items_start()
            .gap(px(16.0))
            .children(grid)
            .when_some(inspector, |el, panel| el.child(panel))
            .into_any_element();
        let body = self.page_body(&p, gallery, cx);
        let menu = self.open_menu(&p, window, cx);
        let width = self.bar.width.clone();
        v_flex()
            .id("ghostex-media-gen-page")
            .track_focus(&self.focus)
            .size_full()
            .bg(bg)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.model_menu_key(&event.keystroke.key, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.bar.menu.is_some() {
                        this.close_menu(cx);
                    } else if this.selected_id.is_some() {
                        this.selected_id = None;
                        cx.notify();
                    } else if let Some(app) = this.app.upgrade() {
                        app.update(cx, |app, cx| app.leave_media_gen_page(cx));
                    }
                }
            }))
            .relative()
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let now = bounds.size.width.as_f32();
                        if (width.replace(now) - now).abs() > 0.5 {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset(px(0.0)),
            )
            .child(body)
            .children(menu)
    }
}
