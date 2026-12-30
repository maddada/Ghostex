//! Audio in Media Gen: what the Audio tab asks for (a voice with its language, or an effect or music
//! with its length), what it will cost, and the player of a finished sound.
//!
//! CDXC:MediaGen 2026-12-29 DECISION:
//! User: "add this also in media gen feasture in settings also. codex can generate audio so we need to add that / same for eleven labs through open router for example, we need tab for audio". Audio stands beside Image, Edit and Video everywhere those are. Only what the picked model can do is shown (its own voices, languages, longest text and lengths), and voices are never made from a real person's.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::{SoundFacts, SoundType, usd_words};
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::input::TextareaState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::model::{GalleryItem, GenKind, MediaGenPage, ModelOption};
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::helpers::download_button::DownloadPress;
use crate::app::sound_player::{
    SoundData, SoundFailure, SoundLoad, SoundLook, SoundSource, sound_player,
};
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

/// A long song from another computer takes a while.
const FILE_TIMEOUT: Duration = Duration::from_secs(3 * 60);
const LENGTHS: [u32; 10] = [2, 5, 10, 15, 30, 60, 90, 120, 180, 300];

/// What the Audio tab asks for.
pub(super) struct SoundForm {
    pub(super) sound: SoundType,
    pub(super) text: Entity<TextareaState>,
    voice: Option<String>,
    language: Option<String>,
    pub(super) seconds: Option<u32>,
    /// What gxserver wants a yes to: the request, and the sentence with its price.
    price_question: Option<(Value, String)>,
}

impl SoundForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MediaGenPage>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder(placeholder(SoundType::Voice))
        });
        // The price and the count of characters follow the text.
        cx.observe(&text, |_, _, cx| cx.notify()).detach();
        Self {
            sound: SoundType::Voice,
            text,
            voice: None,
            language: None,
            seconds: None,
            price_question: None,
        }
    }
}

fn placeholder(sound: SoundType) -> &'static str {
    match sound {
        SoundType::Voice => tr("Write what the voice should say..."),
        SoundType::Effect => tr("Describe the sound, for example heavy rain on a tin roof..."),
        SoundType::Music => tr("Describe the music, for example calm piano, slow, no drums..."),
    }
}

pub(super) fn sound_label(sound: SoundType) -> &'static str {
    match sound {
        SoundType::Voice => tr("Voice"),
        SoundType::Effect => tr("Sound effect"),
        SoundType::Music => tr("Music"),
    }
}

fn with_thousands(number: u32) -> String {
    if number < 1000 {
        return number.to_string();
    }
    format!("{},{:03}", number / 1000, number % 1000)
}

/// "30 seconds", "2 minutes".
pub(super) fn seconds_words(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, _) => tr_args("{count} seconds", &[("count", &seconds.to_string())]),
        (1, 0) => tr("1 minute").to_string(),
        (minutes, 0) => tr_args("{count} minutes", &[("count", &minutes.to_string())]),
        (minutes, rest) => format!("{minutes}:{rest:02}"),
    }
}

impl MediaGenPage {
    fn facts_now(&self) -> Option<SoundFacts> {
        self.active_sound_model()?.sound.clone()
    }

    /// The model's voices with a word about each, and which one is on.
    pub(super) fn voice_choices(&self) -> (Vec<(String, Option<String>)>, Option<usize>) {
        let voices = self.facts_now().unwrap_or_default().voices;
        let names = voices
            .iter()
            .map(|voice| (voice.label.clone(), voice.note.clone().map(Into::into)))
            .collect();
        (names, self.picked_voice_index())
    }

    pub(super) fn language_choices(&self) -> (Vec<String>, Option<usize>) {
        let languages = self.facts_now().unwrap_or_default().languages;
        let names = [tr("From the text").to_string()]
            .into_iter()
            .chain(languages.iter().map(|language| language.label.clone()))
            .collect();
        (names, self.picked_language_index())
    }

    pub(super) fn length_choices(&self) -> (Vec<u32>, Option<u32>) {
        let Some(facts) = self.facts_now() else {
            return (Vec::new(), None);
        };
        let now = self.sound_seconds(&facts);
        let Some(range) = facts.seconds else {
            return (Vec::new(), now);
        };
        let mut lengths: Vec<u32> = LENGTHS
            .into_iter()
            .filter(|length| (range.min..=range.max).contains(length))
            .chain([range.max])
            .chain(now)
            .collect();
        lengths.sort_unstable();
        lengths.dedup();
        (lengths, now)
    }

    /// The model takes the length as a wish and may miss it a little.
    pub(super) fn length_is_a_wish(&self) -> bool {
        self.facts_now()
            .and_then(|facts| facts.seconds)
            .is_some_and(|range| range.wish)
    }

    /// The picked voice to listen to.
    pub(super) fn voice_sample(&self, p: &ModalPalette) -> Option<AnyElement> {
        let facts = self.facts_now()?;
        let voice = facts.voice(&self.sound_voice(&facts)?)?.clone();
        let sample = voice.sample?;
        Some(
            div()
                .w_full()
                .child(sound_player(
                    sample_source(&voice.label, sample),
                    SoundLook::of_palette(p),
                ))
                .into_any_element(),
        )
    }

    /// How much of the longest text is written, once there is a text.
    pub(super) fn characters(&self, p: &ModalPalette, cx: &App) -> Option<AnyElement> {
        if self.kind != GenKind::Audio {
            return None;
        }
        let most = self.facts_now()?.max_characters?;
        let now = self.sound.text.read(cx).value().trim().chars().count() as u32;
        (now > 0).then(|| {
            div()
                .flex_none()
                .py(px(6.0))
                .text_size(px(12.0))
                .text_color(hsla(if now > most { p.destructive } else { p.muted }))
                .child(tr_args(
                    "{now} of {most}",
                    &[
                        ("now", &with_thousands(now)),
                        ("most", &with_thousands(most)),
                    ],
                ))
                .into_any_element()
        })
    }

    /// The model the Audio tab uses now: what was typed or picked, else the saved one or its
    /// fallback, whichever makes this kind of sound.
    pub(super) fn active_sound_model(&self) -> Option<&ModelOption> {
        let sound = self.sound.sound;
        let known = |spec: &str| {
            self.models.iter().find(|model| {
                model.spec == spec
                    && model
                        .sound
                        .as_ref()
                        .is_some_and(|facts| facts.can_make(sound))
            })
        };
        if let Some(typed) = &self.typed_model {
            return known(typed);
        }
        if let Some(picked) = &self.selected_model {
            return known(picked);
        }
        self.usual_sound_models().into_iter().next()
    }

    /// The saved model and its fallback, without one that can't make this kind of sound.
    pub(super) fn usual_sound_models(&self) -> Vec<&ModelOption> {
        let makes_it = |model: &&ModelOption| {
            model
                .sound
                .as_ref()
                .is_some_and(|facts| facts.can_make(self.sound.sound))
        };
        [&self.default_audio_primary, &self.default_audio_secondary]
            .into_iter()
            .flatten()
            .filter_map(|spec| self.models.iter().find(|model| &model.spec == spec))
            .filter(makes_it)
            .collect()
    }

    /// What a sound of `model` costs in dollars: 0 in a plan, `None` while there is no text to price.
    pub(super) fn sound_usd(&self, model: &ModelOption, cx: &App) -> Option<f64> {
        let facts = model.sound.as_ref()?;
        if facts.price.is_none() {
            return Some(0.0);
        }
        let text = self.sound.text.read(cx).value();
        let usd = facts.estimate_usd(self.sound.sound, text.trim(), self.sound.seconds);
        (usd > 0.0).then_some(usd)
    }

    /// What a sound of `model` costs with what is asked for now.
    pub(super) fn sound_price_text(&self, model: &ModelOption, cx: &App) -> String {
        let Some(facts) = &model.sound else {
            return model.price_label.clone();
        };
        if facts.price.is_none() {
            return tr("Included").to_string();
        }
        let text = self.sound.text.read(cx).value();
        let usd = facts.estimate_usd(self.sound.sound, text.trim(), self.sound.seconds);
        // A price per character says nothing before there is a text.
        if usd <= 0.0 || (self.sound.sound == SoundType::Voice && text.trim().is_empty()) {
            model.price_label.clone()
        } else {
            format!("~{}", usd_words(usd))
        }
    }

    pub(super) fn set_sound_type(
        &mut self,
        sound: SoundType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sound.sound = sound;
        self.sound.seconds = None;
        self.selected_model = None;
        self.typed_model = None;
        self.banner = None;
        self.sound.text.update(cx, |input, cx| {
            input.set_placeholder(placeholder(sound), window, cx)
        });
        cx.notify();
    }

    fn sound_params(&self, spec: &str, facts: Option<&SoundFacts>, cx: &App) -> Value {
        let form = &self.sound;
        let mut params = json!({
            "kind": GenKind::Audio.id(),
            "prompt": form.text.read(cx).value().trim(),
            "model": spec,
            "soundType": form.sound,
        });
        if form.sound == SoundType::Voice {
            if let Some(voice) = facts.and_then(|facts| self.sound_voice(facts)) {
                params["voice"] = json!(voice);
            }
            let known = |code: &&String| {
                facts.is_some_and(|facts| facts.languages.iter().any(|it| &it.code == *code))
            };
            if let Some(language) = form.language.as_ref().filter(known) {
                params["language"] = json!(language);
            }
        } else if let Some(seconds) = facts.and_then(|facts| self.sound_seconds(facts)) {
            params["durationSecs"] = json!(seconds);
        }
        params
    }

    /// The picked voice where this model has it, else its usual one.
    fn sound_voice(&self, facts: &SoundFacts) -> Option<String> {
        let picked = self.sound.voice.as_deref();
        picked
            .and_then(|voice| facts.voice(voice))
            .or_else(|| facts.voices.first())
            .map(|voice| voice.id.clone())
    }

    fn sound_seconds(&self, facts: &SoundFacts) -> Option<u32> {
        let range = facts.seconds?;
        let picked = self
            .sound
            .seconds
            .filter(|picked| (range.min..=range.max).contains(picked));
        facts.seconds_for(self.sound.sound, picked)
    }

    fn sound_banner(&mut self, words: String, cx: &mut Context<Self>) {
        self.banner = Some((false, words));
        cx.notify();
    }

    /// Makes the sound. A price above the user's limits comes back as a question first, and
    /// `price_approved` is the answer to it.
    pub(super) fn generate_sound(&mut self, price_approved: bool, cx: &mut Context<Self>) {
        if self.generating {
            return;
        }
        if self.sound.text.read(cx).value().trim().is_empty() {
            let words = match self.sound.sound {
                SoundType::Voice => tr("Write what the voice should say first."),
                _ => tr("Describe the sound first."),
            };
            return self.sound_banner(words.to_string(), cx);
        }
        let model = self.active_sound_model().cloned();
        let Some(spec) = self
            .typed_model
            .clone()
            .or_else(|| model.as_ref().map(|model| model.spec.clone()))
        else {
            return self.sound_banner(tr("Choose a model first.").to_string(), cx);
        };
        let facts = model.and_then(|model| model.sound);
        let asked = self.sound_params(&spec, facts.as_ref(), cx);
        let mut params = asked.clone();
        params["spendApproved"] = json!(price_approved);

        self.generating = true;
        self.sound.price_question = None;
        self.banner = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let made = gx_rpc_with_timeout(
                None,
                "/api/generateMedia",
                params,
                super::model::GENERATE_TIMEOUT,
            )
            .await;
            let _ = this.update(cx, |page, cx| {
                if let Err(error) = &made
                    && error.code.as_deref() == Some("spendApprovalRequired")
                {
                    page.generating = false;
                    page.banner = None;
                    page.sound.price_question = Some((asked, error.message.clone()));
                    cx.notify();
                    return;
                }
                page.generation_finished(made, cx);
            });
        })
        .detach();
    }

    /// The question about a price above the user's limits, while it still fits what is asked for.
    pub(super) fn render_price_question(
        &self,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (asked, words) = self.sound.price_question.clone()?;
        let spec = asked["model"].as_str()?.to_string();
        let model = self.models.iter().find(|model| model.spec == spec)?;
        let facts = model.sound.clone();
        if self.generating || self.sound_params(&spec, facts.as_ref(), cx) != asked {
            return None;
        }
        let price = self.sound_price_text(model, cx);
        let price = price.trim_start_matches('~');
        Some(
            h_flex()
                .w_full()
                .gap(px(12.0))
                .px(px(12.0))
                .py(px(10.0))
                .items_center()
                .justify_between()
                .rounded(px(8.0))
                .bg(hsla(p.raised))
                .border_1()
                .border_color(hsla(p.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(hsla(p.foreground))
                        .child(words),
                )
                .child(self.action_button(
                    p,
                    "mg-approve-price",
                    tr_args("Make it for about {price}", &[("price", price)]),
                    crate::app::window::native_modal_kit::ModalButtonTone::Primary,
                    false,
                    |this: &mut Self, _, cx| this.generate_sound(true, cx),
                    cx,
                ))
                .into_any_element(),
        )
    }

    fn picked_voice_index(&self) -> Option<usize> {
        let facts = self.active_sound_model()?.sound.as_ref()?;
        let picked = self.sound_voice(facts)?;
        facts.voices.iter().position(|voice| voice.id == picked)
    }

    fn picked_language_index(&self) -> Option<usize> {
        let facts = self.active_sound_model()?.sound.as_ref()?;
        let picked = self.sound.language.as_deref();
        Some(
            facts
                .languages
                .iter()
                .position(|language| Some(language.code.as_str()) == picked)
                .map_or(0, |at| at + 1),
        )
    }

    pub(super) fn choose_voice(&mut self, index: usize, cx: &mut Context<Self>) {
        let voices = self
            .active_sound_model()
            .and_then(|model| model.sound.as_ref())
            .map(|facts| &facts.voices);
        self.sound.voice = voices
            .and_then(|voices| voices.get(index))
            .map(|voice| voice.id.clone());
        cx.notify();
    }

    pub(super) fn choose_language(&mut self, index: usize, cx: &mut Context<Self>) {
        let languages = self
            .active_sound_model()
            .and_then(|model| model.sound.as_ref())
            .map(|facts| &facts.languages);
        self.sound.language = index
            .checked_sub(1)
            .and_then(|index| languages.and_then(|all| all.get(index)))
            .map(|language| language.code.clone());
        cx.notify();
    }

    /// The player of a finished sound, on its card and in its details.
    pub(super) fn render_sound_item(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        shows_name: bool,
        download: Option<DownloadPress>,
    ) -> AnyElement {
        let mut look = SoundLook::of_palette(p);
        look.shows_name = shows_name;
        // Playing is not picking the card under it.
        div()
            .w_full()
            .block_mouse_except_scroll()
            .child(sound_player(
                self.sound_source(item).download(download),
                look,
            ))
            .into_any_element()
    }

    pub(super) fn render_sound_card(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        cx: &Context<Self>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .px(px(8.0))
            .gap(px(10.0))
            .items_center()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(sound_kind_words(item)),
            )
            .child(self.render_sound_item(p, item, false, self.item_download_press(item, cx)))
            .into_any_element()
    }

    fn sound_source(&self, item: &GalleryItem) -> SoundSource {
        let name = item.file_name.clone().unwrap_or_else(|| item.id.clone());
        let length = item
            .duration_secs
            .map(|seconds| Duration::from_secs(seconds.into()));
        let load = match self.file_here(item) {
            Some(path) => SoundLoad::Ready(SoundData::File(path)),
            None => {
                let id = item.id.clone();
                SoundLoad::Fetch(Rc::new(move |cx| {
                    fetched("/api/readMediaFile", json!({ "id": id }), cx)
                }))
            }
        };
        SoundSource::new(sound_key(&item.id), name, load).length(length)
    }

    /// The item's file, when it is on the computer this app runs on.
    pub(super) fn file_here(&self, item: &GalleryItem) -> Option<PathBuf> {
        let path = item.file_path.as_ref().filter(|path| !path.is_empty())?;
        (!cfg!(ghostex_web) && self.main_state == "here").then(|| path.into())
    }
}

/// A sound's identity in the player.
pub(super) fn sound_key(id: &str) -> String {
    format!("media-gen\n{id}")
}

fn voice_words(label: &str, note: Option<&str>) -> String {
    match note {
        Some(note) => format!("{label} · {note}"),
        None => label.to_string(),
    }
}

/// "Voice · George", "Music".
pub(super) fn sound_kind_words(item: &GalleryItem) -> String {
    let sound = item
        .sound_type
        .as_deref()
        .and_then(SoundType::from_str_id)
        .map_or(tr("Audio"), sound_label);
    voice_words(sound, item.voice.as_deref())
}

fn sample_source(label: &str, sample: String) -> SoundSource {
    SoundSource::new(
        format!("media-gen-voice\n{sample}"),
        tr_args("Sample of {voice}", &[("voice", label)]),
        SoundLoad::Fetch(Rc::new(move |cx| {
            let params = json!({ "sample": sample });
            fetched("/api/readMediaVoiceSample", params, cx)
        })),
    )
}

/// A sound gxserver answers with as base64.
fn fetched(
    path: &'static str,
    params: Value,
    cx: &mut App,
) -> Task<Result<SoundData, SoundFailure>> {
    cx.spawn(async move |_| {
        let answer = gx_rpc_with_timeout(None, path, params, FILE_TIMEOUT)
            .await
            .map_err(|error| {
                if error.unanswered {
                    SoundFailure::Unreachable
                } else {
                    SoundFailure::Said(error.message)
                }
            })?;
        file_bytes(&answer)
            .map(|bytes| SoundData::Bytes(Arc::from(bytes)))
            .ok_or(SoundFailure::Unreadable)
    })
}

pub(super) fn file_bytes(answer: &Value) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(answer["dataBase64"].as_str()?)
        .ok()
}

/// How long a sound is, or whatever else tells a card's item from others.
pub(super) fn length_words(item: &GalleryItem) -> String {
    item.duration_secs.map_or_else(String::new, |seconds| {
        ghostex_gx_protocol::sound_file::clock(Duration::from_secs(seconds.into()))
    })
}
