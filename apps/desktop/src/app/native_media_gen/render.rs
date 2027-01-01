//! Media Gen's buttons and the details of one thing it made.

use ghostex_gx_protocol::media_sound::SoundType;
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};

use super::model::{GalleryFilter, GalleryItem, GenKind, MediaGenPage};
use super::part::OpenPicture;
use crate::app::page_pictures::play_sign;
use crate::app::window::native_modal_kit::{ModalButtonTone, ModalPalette, hsla};

/// The details' width beside the list.
pub(crate) const DETAILS: f32 = 320.0;

impl MediaGenPage {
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

    pub(super) fn render_inspector(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        shown: Option<OpenPicture>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thumb = self.thumbs.get(&item.id).cloned();
        let file_path = item.file_path.clone().unwrap_or_default();
        let edit_path = (item.is_picture() && !file_path.is_empty()).then(|| file_path.clone());
        let edit_thumb = shown.as_ref().and_then(|s| s.small.clone());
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
            .when(!is_sound, |el| {
                let film = item.kind == "video";
                let (small, open) =
                    shown.map_or((None, None), |shown| (shown.small, Some(shown.open)));
                let picture = match (thumb, small) {
                    (Some(image), _) => Some(img(image)),
                    (None, small) => small.map(img),
                };
                el.child(
                    div()
                        .id("mg-details-picture")
                        .relative()
                        .w_full()
                        .h(px(240.0))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(hsla(p.raised))
                        .children(
                            picture.map(|it| it.w_full().h_full().object_fit(ObjectFit::Contain)),
                        )
                        .when(film, |el| el.child(play_sign(44.0)))
                        .when_some(open, |el, open| {
                            el.role(gpui::Role::Button)
                                .aria_label(tr("Open"))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| open(window, cx))
                        }),
                )
            })
            .when(is_sound, |el| el.child(self.render_sound_item(p, item)))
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
                    .when_some(edit_path, |el, edit_path| {
                        let edit_thumb = edit_thumb.clone();
                        el.child(self.action_button(
                            p,
                            "mg-edit-picture",
                            tr("Edit"),
                            ModalButtonTone::Neutral,
                            false,
                            move |this: &mut Self, window, cx| {
                                this.use_picture_to_edit(
                                    &edit_path,
                                    edit_thumb.clone(),
                                    window,
                                    cx,
                                );
                            },
                            cx,
                        ))
                    })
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
