//! How Media Gen is laid out: the title line with one row of tabs, the gallery, and the box that
//! says what to make at the bottom.
//!
//! CDXC:MediaGen 2026-12-29 DECISION:
//! User, about the top of Media Gen: "please this area not the best gimme live page how to make it better". Of three ways built in a test copy they picked "Pictures first, box at the bottom": the pictures get the page and the box stays in place under them, as in a chat; one row of tabs says both what you see and what you make; the model, its price and the one that steps in are in one menu; the button shows the price before it is pressed.

use ghostex_gx_protocol::media_sound::SoundType;
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::bar::{BarMenu, SHAPES, act, kind_icon};
use super::menus::count_words;
use super::model::{GalleryFilter, GenKind, MediaGenPage};
use super::sound::{seconds_words, sound_label};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, modal_icon};

/// The chat box's width on a wide pane.
const BOX_WIDTH: f32 = 860.0;

impl MediaGenPage {
    pub(super) fn page_body(
        &self,
        p: &ModalPalette,
        gallery: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = self.tabs(p, cx);
        let (middle, under) = if self.narrow() {
            (None, Some(tabs))
        } else {
            (Some(tabs), None)
        };
        let content = v_flex()
            .w_full()
            .px(px(20.0))
            .pb(px(20.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .child(self.gallery_search(p, cx)),
            )
            .child(gallery);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.page_header(p, middle, cx))
            .children(under.map(|tabs| div().flex_none().px(px(16.0)).pb(px(6.0)).child(tabs)))
            .child(
                div()
                    .id("ghostex-media-gen-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(self.bottom(p, cx))
            .into_any_element()
    }

    /// What is shown and what is made next.
    fn tabs(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            GenKind::Image,
            GenKind::Edit,
            GenKind::Video,
            GenKind::Audio,
        ];
        let tabs = std::iter::once((
            tr("All"),
            self.filter == GalleryFilter::All,
            act(|this, _, cx| this.set_filter(GalleryFilter::All, cx)),
        ))
        .chain(kinds.into_iter().map(|kind| {
            (
                kind.label(),
                self.filter == kind.filter(),
                act(move |this, _, cx| {
                    if this.kind != kind {
                        this.set_kind(kind, cx);
                    }
                    this.set_filter(kind.filter(), cx);
                }),
            )
        }))
        .collect();
        self.segments(p, "mg-tabs", self.narrow(), tabs, cx)
    }

    /// The box, with what needs an answer above it.
    fn bottom(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let paused = self.pause_message.clone().map(|words| {
            div()
                .text_size(px(12.5))
                .text_color(hsla(p.destructive))
                .child(words)
        });
        v_flex()
            .flex_none()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(14.0))
            .items_center()
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(BOX_WIDTH))
                    .gap(px(6.0))
                    .children(paused)
                    .children(self.bar_notes(p, cx))
                    .child(self.the_box(p, cx)),
            )
            .into_any_element()
    }

    fn the_box(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let model = self.first_spec(cx).map_or_else(
            || tr("Choose a model").to_string(),
            |spec| self.spec_name(&spec),
        );
        let settings = h_flex()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap(px(2.0))
            .child(
                h_flex()
                    .h(px(28.0))
                    .px(px(9.0))
                    .gap(px(6.0))
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(modal_icon(kind_icon(self.kind), 15.0, p.muted))
                    .child(self.kind.label()),
            )
            .child(self.box_button(p, BarMenu::Model, None, model, cx))
            .children(self.setting_buttons(p, cx));
        v_flex()
            .w_full()
            .rounded(px(18.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.solid_surface))
            .shadow_lg()
            .when(matches!(self.kind, GenKind::Edit | GenKind::Video), |el| {
                el.child(div().px(px(8.0)).pt(px(8.0)).child(self.source_tile(p, cx)))
            })
            .child(div().px(px(16.0)).pt(px(10.0)).child(self.text_field(p)))
            .child(
                h_flex()
                    .items_end()
                    .gap(px(8.0))
                    .p(px(7.0))
                    .child(settings)
                    .children(self.characters(p, cx))
                    .child(self.go_button(p, cx)),
            )
            .into_any_element()
    }

    /// The small menus of what is asked for, after the model.
    fn setting_buttons(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let icon = |path| Some(modal_icon(path, 15.0, p.muted).into_any_element());
        let options = icon("titlebar/adjustments-horizontal.svg");
        match self.kind {
            GenKind::Image | GenKind::Edit => {
                let words = format!(
                    "{} · {}",
                    tr(SHAPES[self.picked_shape()].0),
                    count_words(self.bar.count)
                );
                vec![self.box_button(p, BarMenu::Options, options, words, cx)]
            }
            GenKind::Video => {
                let words = format!(
                    "{} · {}",
                    seconds_words(self.video_duration),
                    self.video_resolution
                );
                vec![self.box_button(p, BarMenu::Options, options, words, cx)]
            }
            GenKind::Audio => {
                let sound = sound_label(self.sound.sound);
                let wave = icon("titlebar/voice-wave.svg");
                let mut out = vec![self.box_button(p, BarMenu::Sound, wave, sound, cx)];
                if self.sound.sound == SoundType::Voice {
                    out.extend(self.voice_buttons(p, cx));
                } else {
                    let clock = icon("titlebar/clock.svg");
                    out.extend(self.length_button(p, clock, cx));
                }
                out
            }
        }
    }

    fn voice_buttons(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let (voices, now) = self.voice_choices(cx);
        if let Some((name, _)) = now.and_then(|at| voices.get(at)) {
            out.push(self.box_button(p, BarMenu::Voice, None, name.clone(), cx));
        }
        let (languages, now) = self.language_choices(cx);
        if languages.len() > 1
            && let Some(at) = now
        {
            let words = match at {
                0 => tr("Language from the text").to_string(),
                _ => languages[at].clone(),
            };
            out.push(self.box_button(p, BarMenu::Language, None, words, cx));
        }
        out
    }

    /// The length, as a menu when the model leaves a choice.
    fn length_button(
        &self,
        p: &ModalPalette,
        clock: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (lengths, now) = self.length_choices(cx);
        let words = seconds_words(now?);
        if lengths.len() > 1 {
            return Some(self.box_button(p, BarMenu::Length, clock, words, cx));
        }
        Some(
            h_flex()
                .h(px(28.0))
                .px(px(8.0))
                .gap(px(6.0))
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .children(clock)
                .child(words)
                .into_any_element(),
        )
    }
}
