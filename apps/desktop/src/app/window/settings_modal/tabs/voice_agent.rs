//! Settings › Dictation and Settings › Voice Agent, two pages drawn by one view type
//! ([`VoiceAgentTab`], `page` says which). Dictation: the machine picker, Dictate's engine with
//! the key a cloud engine needs right under it (`voice_dictate.rs`) and the Dictation history. Voice Agent: the provider with its key right under it, the voice, speed and
//! call mode (catalog rows, `packages/settings-catalog/src/pages/voice_agent.rs`), the call's
//! language and its turn words (listed and saved by gxserver, `/api/setVoiceAgentSettings`), what
//! the agent reads out (the catalog's Read-out rows) and Memory.
//! A key is pasted, sent once to `/api/setVoiceAgentKey` (which checks it with the provider
//! before sealing it) and never shown again; the pages only learn whether each provider has one
//! (`/api/readVoiceAgent`). Both pages save the same key and say the other uses it too.
//!
//! The Memory row shows the remembered last voice conversation and forgets it
//! (`/api/forgetVoiceAgentMemory`).
//!
//! CDXC:VoiceMode 2026-10-20 DECISION: User: the API keys live on the computer, kept by gxserver. The split into two pages and the key under each picker are CDXC:VoiceMode 2026-11-08 in packages/settings-catalog/src/pages/dictation.rs.
//! SEE-ALSO: server/src/voice_agent/http.rs, server/src/voice_agent/keys.rs, server/src/voice_agent/memory.rs.
use super::super::super::native_modal_kit::*;
use super::super::catalog::{SettingOption, settings_catalog};
use super::super::fields::{
    ButtonVariant, FieldStates, RoomSide, RowCardTone, RowSpec, SettingsPage, Wait,
    bool_segmented_key, keep_answer, last_answer, reset_key, room_for, row_card, say_unread,
    select_field, setting_row, settings_button, settings_section, settings_text_input,
    settings_text_input_with_disabled, skeleton, unread_line, with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::saves::{Call, Notice, send};
use super::super::store::{
    SettingsStore, SettingsValues, store_gxserver_rpc, store_machine_gxserver_rpc,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::json;
use std::time::Duration;

mod remote;
pub(crate) mod shape;

const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Saving checks the key with the provider first, after 1Password unlocks for a reference.
const SAVE_TIMEOUT: Duration = Duration::from_secs(90);

const PROVIDER: &str = "voiceAgentProvider";
const XAI_VOICE: &str = "voiceAgentXaiVoice";
const OPENAI_VOICE: &str = "voiceAgentOpenaiVoice";
const SPEED: &str = "voiceAgentSpeed";
const CALL_MODE: &str = "voiceAgentCallMode";
const WAIT_FOR_REPLY: &str = "voiceAgentWaitForReply";
const XAI_KEY: &str = "voiceAgentXaiKey";
const LANGUAGE: &str = "voiceAgentLanguage";
const TURN_WORDS: &str = "voiceAgentTurnWords";
/// `voiceAgentLanguage` when a call speaks the language of the device that places it.
const DEVICE_LANGUAGE: &str = "device";
const OPENAI_KEY: &str = "voiceAgentOpenaiKey";
const MEMORY: &str = "voiceAgentMemory";
/// The catalog section of the read-out settings.
const READ_OUT: &str = "readOut";

/// How many buttons the last answer brought, for their skeletons (`SettingsStore::skeleton_rows`):
/// what stands beside a provider's key field, Use my ChatGPT sign-in, and Memory's Forget.
const KEY_BUTTONS: [(Provider, &str); 2] = [
    (Provider::Xai, "voiceAgent/keyButtons/xai"),
    (Provider::OpenAi, "voiceAgent/keyButtons/openai"),
];
const SIGN_IN_BUTTON: &str = "voiceAgent/signInButton";
pub(crate) const FORGET_BUTTON: &str = "voiceAgent/forgetButton";

/// Save, or Replace and Remove.
fn key_buttons(has_key: bool) -> usize {
    if has_key { 2 } else { 1 }
}

const DICTATION_HISTORY: &str = "voiceAgentDictationHistory";

fn store_request_key(store: &Entity<SettingsStore>, cx: &App) -> Option<String> {
    store.read(cx).request().initial_voice_agent_key.clone()
}

pub(crate) fn voice_agent_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| VoiceAgentTab::new(store.clone(), SettingsTabId::VoiceAgent, window, cx))
        .into()
}

pub(crate) fn dictation_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| VoiceAgentTab::new(store.clone(), SettingsTabId::Dictation, window, cx))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Provider {
    Xai,
    OpenAi,
}

/// The setting of the voice that Talk speaks with now, and the voices to pick from.
pub(crate) fn voice_choice(values: &SettingsValues) -> Option<(&'static str, Vec<SettingOption>)> {
    let key = match values.string(PROVIDER) == Provider::OpenAi.id() {
        true => OPENAI_VOICE,
        false => XAI_VOICE,
    };
    let (.., voices) = VoiceAgentTab::catalog_row(key)?;
    Some((key, voices))
}

impl Provider {
    fn id(self) -> &'static str {
        match self {
            Provider::Xai => "xai",
            Provider::OpenAi => "openai",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Provider::Xai => "xAI",
            Provider::OpenAi => "OpenAI",
        }
    }

    fn row_key(self) -> &'static str {
        match self {
            Provider::Xai => XAI_KEY,
            Provider::OpenAi => OPENAI_KEY,
        }
    }
}

/// What stands under a key field.
#[derive(Clone, Copy)]
pub(super) struct KeyHint<'a> {
    pub(super) text: &'a str,
    /// The longer one that an answer may bring: its room is kept.
    pub(super) longer: Option<&'a str>,
    /// Which provider's key it is isn't known yet either: the whole row is only its room.
    pub(super) likely: bool,
}

/// One provider's key field and what the page knows about its saved key.
struct KeyField {
    input: Entity<InputState>,
    /// `None` until `/api/readVoiceAgent` answered.
    configured: Option<bool>,
    /// A key is saved but can't be read anymore, so it has to be pasted again.
    unreadable: bool,
    /// The 1Password reference the key is read from, when it is kept there (Settings > Secrets).
    reference: Option<String>,
    /// The key is the ChatGPT sign-in Codex keeps (OpenAI only).
    chatgpt_signin: bool,
    busy: bool,
    /// The last save or remove: whether it worked and what to say.
    note: Option<(bool, String)>,
}

pub(crate) struct VoiceAgentTab {
    pub(super) store: Entity<SettingsStore>,
    /// Which page this view draws: `Dictation` or `VoiceAgent`.
    page: SettingsTabId,
    /// Dictate's half of the page (`voice_dictate.rs`).
    pub(super) dictate: super::voice_dictate::DictateState,
    fields: FieldStates,
    /// Hey Ghostex's shortcut (`hey_ghostex.rs`).
    pub(super) recorder: super::super::fields::HotkeyRecorder,
    xai: KeyField,
    openai: KeyField,
    /// Codex is signed in with ChatGPT on the shown computer (`chatgptSignInAvailable`), so
    /// OpenAI's key row offers "Use my ChatGPT sign-in". An older gxserver doesn't say, and never sees it.
    chatgpt_signin_available: bool,
    /// The machine whose keys the page shows and saves (`None`: this computer), the machine
    /// picker's at the last read.
    keys_machine: Option<String>,
    /// The shown remote machine's provider (`provider` of its `/api/readVoiceAgent`).
    remote_provider: Option<String>,
    /// The shown remote machine's whole `/api/readVoiceAgent` answer: its voice, speed, call mode,
    /// "The agent answers" and read-out levels (voice_agent/remote.rs).
    remote_status: Option<serde_json::Value>,
    /// The shown machine's gxserver takes `selectedProvider` (`providerChoice`).
    provider_choice: bool,
    /// A save on the remote machine is on its way.
    remote_busy: bool,
    /// Why the last save on the remote machine failed.
    remote_note: Option<String>,
    read_error: Option<String>,
    /// A read is on its way.
    reading: bool,
    /// The status shown is this visit's own answer. Until then what the last visit knew is only
    /// drawn: the turn words wait, because they are saved as one list.
    own_status: bool,
    /// Since when they wait.
    wait: Wait,
    /// The remembered last conversation (`memory` of `/api/readVoiceAgent`); `None` until read.
    memory: Option<serde_json::Value>,
    memory_pending: bool,
    memory_busy: bool,
    memory_error: Option<String>,
    /// Dictation history, Dictation's last section (`voice_agent_history.rs`).
    history: Option<Entity<super::voice_agent_history::DictationHistory>>,
    /// The saved call language (`language` of `/api/readVoiceAgent`): `device` or a code. `None`
    /// until read, and from a gxserver without the setting, which hides the Language and turn-word rows.
    language: Option<String>,
    /// The languages a call can speak (`languages`), as the Language picker lists them.
    languages: Vec<SettingOption>,
    /// The turn words per language (`turnWords`), the user's own or the defaults.
    turn_words: serde_json::Value,
    /// The comma-separated turn words of the language the editor shows.
    turn_words_input: Entity<InputState>,
    /// The language whose words `turn_words_input` holds; `None` refills it on the next render.
    turn_words_shown: Option<String>,
    /// What the page itself put into `turn_words_input` last. Anything else there was typed.
    turn_words_filled: String,
    /// The text of a save that went through, until the read after it brings the saved words.
    turn_words_sent: Option<String>,
    /// A Language or turn-word save is on its way.
    language_busy: bool,
    /// Why the last Language save failed.
    language_note: Option<String>,
    /// Why the last turn-word save failed.
    turn_words_note: Option<String>,
    /// This computer's language (`system_language`), which calls send while Language is "Same as
    /// the calling device".
    system_language: Option<String>,
}

impl SettingsPage for VoiceAgentTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl VoiceAgentTab {
    fn new(
        store: Entity<SettingsStore>,
        page: SettingsTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        // The Hex setup and Open Hex answer as host payloads (voice_dictate/hex.rs).
        cx.subscribe(
            &store,
            |tab: &mut Self, _store, event: &super::super::store::SettingsStoreEvent, cx| {
                let super::super::store::SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "hexSetupState" || kind == "hexOpenFailed" {
                    tab.receive_hex_payload(kind, cx);
                }
            },
        )
        .detach();
        let key_field =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| KeyField {
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder(crate::app::window::native_modal_kit::tr_text(placeholder))
                }),
                configured: None,
                unreadable: false,
                reference: None,
                chatgpt_signin: false,
                busy: false,
                note: None,
            };
        let dictation = page == SettingsTabId::Dictation;
        let history = dictation.then(|| {
            let store = store.clone();
            cx.new(|cx| super::voice_agent_history::DictationHistory::new(store, window, cx))
        });
        let dictate = super::voice_dictate::DictateState::new(cx);
        let mut tab = Self {
            page,
            history,
            dictate,
            store,
            fields: FieldStates::default(),
            recorder: Default::default(),
            xai: key_field("Paste your xAI API key or an op:// reference", window, cx),
            openai: key_field(
                "Paste your OpenAI API key or an op:// reference",
                window,
                cx,
            ),
            chatgpt_signin_available: false,
            keys_machine: None,
            remote_provider: None,
            remote_status: None,
            provider_choice: false,
            remote_busy: false,
            remote_note: None,
            read_error: None,
            reading: false,
            own_status: false,
            wait: Wait::begin(cx),
            language: None,
            languages: Vec::new(),
            turn_words: serde_json::Value::Null,
            turn_words_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder(ghostex_i18n::tr("reply, over, go ahead"))
            }),
            turn_words_shown: None,
            turn_words_filled: String::new(),
            turn_words_sent: None,
            language_busy: false,
            language_note: None,
            turn_words_note: None,
            system_language: system_language(),
            memory: None,
            memory_pending: false,
            memory_busy: false,
            memory_error: None,
        };
        tab.read_status(cx);
        super::machine_picker::request_machine_states(&tab.store, cx);
        if dictation {
            tab.read_dictate(cx);
            tab.apply_hex_preview_state(cx);
        }
        // Dictate's Add key / Check key lands with the caret in that key's field.
        let focus = match store_request_key(&tab.store, cx).as_deref() {
            Some("openai") => Some(tab.openai.input.clone()),
            Some("xai") => Some(tab.xai.input.clone()),
            _ => None,
        };
        if let Some(input) = focus {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        tab
    }

    fn key(&mut self, provider: Provider) -> &mut KeyField {
        match provider {
            Provider::Xai => &mut self.xai,
            Provider::OpenAi => &mut self.openai,
        }
    }

    /// Whether each provider has a key (never the key itself), on the machine the picker shows.
    fn read_status(&mut self, cx: &mut Context<Self>) {
        let machine = self.store.read(cx).picked_machine().map(str::to_string);
        if machine != self.keys_machine {
            // Another computer: nothing of the last one's keys stays on screen.
            self.forget_status();
            // Nor does what is still being saved there hold up this one.
            self.xai.busy = false;
            self.openai.busy = false;
            self.remote_busy = false;
            self.language_busy = false;
            self.memory_busy = false;
            self.keys_machine = machine.clone();
            self.read_error = None;
            self.wait = Wait::begin(cx);
        }
        self.reading = true;
        if self.unread()
            && let Some(status) = last_answer("voiceAgent", machine.as_deref(), "status")
        {
            self.take_status(&status);
        }
        let asked = machine.clone();
        let page = cx.entity().downgrade();
        store_machine_gxserver_rpc(
            &self.store,
            machine.as_deref(),
            "/api/readVoiceAgent",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.keys_machine != asked {
                        return;
                    }
                    page.reading = false;
                    match result {
                        Ok(status) => {
                            page.read_error = None;
                            page.own_status = true;
                            // The page doesn't draw the calls that run.
                            let mut known = status.clone();
                            if let Some(fields) = known.as_object_mut() {
                                fields.remove("conversations");
                            }
                            keep_answer("voiceAgent", asked.as_deref(), "status", known);
                            page.take_status(&status);
                            page.remember_buttons(cx);
                        }
                        Err(error) => {
                            // Known values make way for the error: they may be old.
                            if !page.own_status {
                                page.forget_status();
                            }
                            page.read_error = Some(error);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Nothing is known of what is set up on the computer the page shows.
    fn forget_status(&mut self) {
        for provider in [Provider::Xai, Provider::OpenAi] {
            let field = self.key(provider);
            field.configured = None;
            field.unreadable = false;
            field.reference = None;
            field.chatgpt_signin = false;
            field.note = None;
        }
        self.own_status = false;
        self.chatgpt_signin_available = false;
        self.remote_provider = None;
        self.remote_status = None;
        self.language = None;
        self.turn_words_shown = None;
        self.turn_words_sent = None;
        self.language_note = None;
        self.turn_words_note = None;
        self.memory = None;
        self.memory_error = None;
        self.provider_choice = false;
        self.remote_note = None;
    }

    /// Shows a `/api/readVoiceAgent` answer of the computer the page shows.
    fn take_status(&mut self, status: &serde_json::Value) {
        self.remote_provider = self
            .keys_machine
            .as_ref()
            .and(status["provider"].as_str().map(str::to_string));
        self.remote_status = self.keys_machine.as_ref().map(|_| status.clone());
        self.provider_choice = status["providerChoice"] == true;
        for provider in [Provider::Xai, Provider::OpenAi] {
            let key = &status["keys"][provider.id()];
            let field = self.key(provider);
            field.configured = key["configured"].as_bool();
            field.unreadable = key["unreadable"].as_bool() == Some(true);
            field.reference = key["reference"].as_str().map(str::to_string);
            field.chatgpt_signin = key["chatgptSignIn"] == true;
        }
        self.chatgpt_signin_available = status["chatgptSignInAvailable"] == true;
        self.memory = Some(status["memory"].clone());
        self.memory_pending = status["memorySummaryPending"].as_bool().unwrap_or(false);
        self.language = status["language"].as_str().map(str::to_string);
        self.languages = status["languages"]
            .as_array()
            .map(|languages| {
                languages
                    .iter()
                    .filter_map(|language| {
                        Some(SettingOption {
                            label: language["label"].as_str()?.to_string(),
                            value: language["code"].as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.turn_words = status["turnWords"].clone();
        if let Some(sent) = self.turn_words_sent.take() {
            // Saved: the field shows the words as gxserver keeps them, unless typing went on.
            self.turn_words_filled = sent;
        }
    }

    /// Nothing answered yet what is set up here, or it couldn't be read: what the answer brings are
    /// skeletons.
    fn unread(&self) -> bool {
        self.memory.is_none()
    }

    /// Why the page couldn't be read, in one line under its title.
    fn say_unread(&self, p: &super::super::palette::SettingsPalette, cx: &mut Context<Self>) {
        let dictation = self.page == SettingsTabId::Dictation;
        let of_dictate = self.dictate.read_error().filter(|_| dictation);
        let Some(error) = of_dictate.or(self.read_error.as_deref()) else {
            return;
        };
        let reading = self.reading || (dictation && self.dictate.reading());
        let line = unread_line(
            p,
            "voice-unread",
            error,
            reading,
            move |page: &mut Self, _window, cx| {
                page.read_status(cx);
                if dictation {
                    page.read_dictate(cx);
                }
                cx.notify();
            },
            cx,
        );
        say_unread(line, cx);
    }

    /// What the next visit's skeletons need of this computer's answer: only how many buttons.
    fn remember_buttons(&mut self, cx: &mut Context<Self>) {
        if self.keys_machine.is_some() {
            return;
        }
        let keys = KEY_BUTTONS.map(|(provider, list)| {
            let field = self.key(provider);
            let removes = field.configured == Some(true) || field.unreadable;
            (list, key_buttons(removes))
        });
        let signs_in = self.chatgpt_signin_available && !self.openai.chatgpt_signin;
        let forgets = self.memory_pending || self.memory.as_ref().is_some_and(|m| m.is_object());
        self.store.update(cx, |store, cx| {
            for (list, count) in keys {
                store.remember_rows(list, count, cx);
            }
            store.remember_rows(SIGN_IN_BUTTON, usize::from(signs_in), cx);
            store.remember_rows(FORGET_BUTTON, usize::from(forgets), cx);
        });
    }

    /// Sends the pasted key once (or an empty one to remove it). gxserver checks it with the
    /// provider and answers whether it is saved.
    fn save_key(
        &mut self,
        provider: Provider,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.key(provider).input.clone();
        let key = if remove {
            String::new()
        } else {
            input.read(cx).value().trim().to_string()
        };
        if !remove && key.is_empty() {
            self.key(provider).note = Some((false, "Paste a key first.".to_string()));
            cx.notify();
            return;
        }
        let field = self.key(provider);
        field.busy = true;
        field.note = None;
        // The key leaves the field as soon as it is sent, so it is never on screen again.
        input.update(cx, |input, cx| input.set_value("", window, cx));
        // Only a reference (not a secret) is kept to show where the key is read from.
        let typed_reference = key.starts_with("op://").then(|| key.clone());
        let removed = match self.keys_machine_name(cx) {
            Some(name) => ghostex_i18n::tr_args("Removed from {name}.", &[("name", &name)]),
            None => "Removed from this computer.".to_string(),
        };
        self.save(
            "/api/setVoiceAgentKey",
            json!({ "provider": provider.id(), "apiKey": key }),
            SAVE_TIMEOUT,
            (!remove).then_some("The key wasn't saved"),
            move |page, result, _| {
                let field = page.key(provider);
                field.busy = false;
                match result {
                    Ok(answer) => {
                        let configured = answer["configured"].as_bool().unwrap_or(!remove);
                        let from_reference = answer["reference"] == true;
                        field.configured = Some(configured);
                        field.unreadable = false;
                        field.reference = typed_reference.clone().filter(|_| from_reference);
                        field.chatgpt_signin = false;
                        field.note = Some((
                            true,
                            if from_reference {
                                ghostex_i18n::tr_args("Saved. {label} accepted the key 1Password gave; it is read from 1Password each time.", &[("label", &provider.label())])
                            } else if configured {
                                ghostex_i18n::tr_args("Saved. {label} accepted the key.", &[("label", &provider.label())])
                            } else {
                                removed.clone()
                            },
                        ));
                    }
                    Err(error) => field.note = Some((false, error)),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// "Use my ChatGPT sign-in": OpenAI's key becomes the token Codex keeps, which gxserver checks
    /// with OpenAI now and reads from Codex each time (server/src/voice_agent/chatgpt_signin.rs).
    fn use_chatgpt_signin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.key(Provider::OpenAi);
        field.busy = true;
        field.note = None;
        let input = field.input.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.save(
            "/api/setVoiceAgentKey",
            json!({ "provider": Provider::OpenAi.id(), "chatgptSignIn": true }),
            SAVE_TIMEOUT,
            None,
            |page, result, _| {
                let field = page.key(Provider::OpenAi);
                field.busy = false;
                match result {
                    Ok(_) => {
                        field.configured = Some(true);
                        field.unreadable = false;
                        field.reference = None;
                        field.chatgpt_signin = true;
                        field.note = Some((
                            true,
                            "Saved. OpenAI accepted your ChatGPT sign-in; Ghostex reads it from Codex each time.".to_string(),
                        ));
                    }
                    Err(error) => field.note = Some((false, error)),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Sends a change to the computer the page shows. `answered` gets the answer while it still
    /// shows that one; a change that failed is said in any case (saves.rs), as a notice under
    /// `title` or the page's name.
    fn save(
        &mut self,
        path: &str,
        params: serde_json::Value,
        timeout: Duration,
        title: Option<&'static str>,
        answered: impl FnOnce(&mut Self, Result<serde_json::Value, String>, &mut Context<Self>)
        + 'static,
        cx: &mut Context<Self>,
    ) {
        let machine = self.keys_machine.clone();
        let notice = Notice::new(&self.store, machine.as_deref(), cx);
        let call = Call {
            store: &self.store,
            machine: machine.as_deref(),
            path,
            params,
            timeout,
            notice: Some(match title {
                Some(title) => notice.titled(title),
                None => notice,
            }),
        };
        let shown = machine.clone();
        send(
            cx.entity().downgrade(),
            call,
            move |page| page.keys_machine == shown,
            answered,
            cx,
        );
    }

    fn forget_memory(&mut self, cx: &mut Context<Self>) {
        self.memory_busy = true;
        self.memory_error = None;
        self.save(
            "/api/forgetVoiceAgentMemory",
            json!({}),
            READ_TIMEOUT,
            None,
            |page, result, _| {
                page.memory_busy = false;
                match result {
                    Ok(_) => {
                        page.memory = Some(serde_json::Value::Null);
                        page.memory_pending = false;
                    }
                    Err(error) => page.memory_error = Some(error),
                }
            },
            cx,
        );
        cx.notify();
    }

    fn memory_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, _) = Self::catalog_row(MEMORY)?;
        let remembered = self.memory.as_ref().filter(|memory| memory.is_object());
        let status: String = match (&self.memory_error, remembered) {
            (Some(error), _) => error.clone(),
            (None, Some(memory)) => {
                let when = memory["endedAt"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| {
                        crate::app::window::settings_modal::fields::dates::date(
                            at.with_timezone(&chrono::Local),
                            "%-d %b, {time}",
                        )
                    })
                    .unwrap_or_default();
                format!("{when}: {}", memory["gist"].as_str().unwrap_or_default())
            }
            (None, None) if self.memory_pending => {
                "Saving a summary of the last conversation…".to_string()
            }
            (None, None) => "Nothing remembered yet.".to_string(),
        };
        let coming = self.unread();
        let can_forget = if coming {
            self.store.read(cx).skeleton_rows(FORGET_BUTTON, 0) > 0
        } else {
            remembered.is_some() || self.memory_pending
        };
        let failed = self.memory_error.is_some();
        let control = h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .text_color(hsla(if failed { p.destructive } else { p.muted }))
                    .child(if coming {
                        h_flex().child(skeleton(
                            p,
                            div().child(crate::app::window::native_modal_kit::tr_text(status)),
                        ))
                    } else {
                        div().child(crate::app::window::native_modal_kit::tr_text(status))
                    }),
            )
            .when(can_forget, |this| {
                let forget = settings_button(
                    p,
                    SharedString::from(format!("{MEMORY}-forget")),
                    super::machine_picker::label_naming(
                        "Forget",
                        "on",
                        super::machine_picker::changed_computer(self.store.read(cx)).as_deref(),
                    ),
                    None,
                    ButtonVariant::Outline,
                    self.memory_busy,
                    None,
                    move |page: &mut Self, _window, cx| page.forget_memory(cx),
                    cx,
                );
                this.child(or_skeleton(p, coming, forget))
            })
            .into_any_element();
        Some(setting_row(
            p,
            MEMORY,
            RowSpec::new(title).description(subtitle).wide(),
            None,
            control,
            cx,
        ))
    }

    /// Row `key` of the Dictation or the Voice Agent page.
    pub(super) fn catalog_row(key: &str) -> Option<(String, String, Vec<SettingOption>)> {
        let catalog = settings_catalog();
        [SettingsTabId::Dictation, SettingsTabId::VoiceAgent]
            .into_iter()
            .filter_map(|tab| catalog.extra_tab(tab.id()))
            .flat_map(|page| page.sections.iter())
            .flat_map(|section| section.settings.iter())
            .find(|row| row.key == key)
            .map(|row| (row.title.clone(), row.subtitle.clone(), row.options.clone()))
    }

    fn select_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        key: &'static str,
        dependent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, options) = Self::catalog_row(key)?;
        let values = self.store.read(cx).values();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let value = values.choice(key, &allowed);
        Some(select_field(
            self,
            p,
            key,
            {
                let spec = RowSpec::new(title)
                    .description(subtitle)
                    .keyed(&values, key);
                if dependent { spec.dependent() } else { spec }
            },
            Some(reset_key::<Self>(key)),
            &options,
            &value,
            None,
            move |page: &mut Self, next, _window, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(key, json!(next), cx));
            },
            window,
            cx,
        ))
    }

    /// `provider`'s key field as row `row_key`, described by `description` (which says the other
    /// page uses the same key).
    pub(super) fn key_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        provider: Provider,
        row_key: &'static str,
        hint: KeyHint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, _, _) = Self::catalog_row(row_key)?;
        let coming = self.unread() || hint.likely;
        let rows = |list: &str, guess: usize| self.store.read(cx).skeleton_rows(list, guess);
        let buttons = KEY_BUTTONS
            .iter()
            .find(|(known, _)| *known == provider)
            .map_or(1, |(_, list)| rows(list, 1));
        let sign_in_button = rows(SIGN_IN_BUTTON, 0) > 0;
        let field = self.key(provider);
        let input = field.input.clone();
        let configured = field.configured;
        let unreadable = field.unreadable;
        let reference = field.reference.clone();
        let chatgpt_signin = field.chatgpt_signin;
        let busy = field.busy;
        let note = field.note.clone();
        let saved_on = match self.keys_machine_name(cx) {
            Some(name) => ghostex_i18n::tr_args("A key is saved on {name}.", &[("name", &name)]),
            None => "A key is saved on this computer.".to_string(),
        };
        // CDXC:VoiceMode 2026-11-16 DECISION: GitHub #629, picked by the user: OpenAI voice can use
        // the ChatGPT sign-in Codex keeps instead of a pasted key, offered beside Save whenever Codex
        // is signed in with ChatGPT here and that sign-in isn't already in use.
        let offer_signin = provider == Provider::OpenAi
            && if coming {
                sign_in_button
            } else {
                self.chatgpt_signin_available && !chatgpt_signin
            };
        let can_remove = if coming {
            buttons > 1
        } else {
            configured == Some(true) || unreadable
        };
        let status: SharedString = match (busy, configured) {
            // Only its room: what is saved is still to come.
            _ if coming => saved_on.into(),
            (true, _) => ghostex_i18n::tr_args(
                "Checking the key with {label}…",
                &[("label", &provider.label())],
            )
            .into(),
            (false, _) if unreadable => {
                "This saved key can't be read anymore. Paste it again.".into()
            }
            (false, Some(true)) if chatgpt_signin => {
                "Using your ChatGPT sign-in from Codex.".into()
            }
            (false, Some(true)) => match &reference {
                Some(reference) => ghostex_i18n::tr_args(
                    "Read from 1Password: {reference}",
                    &[("reference", &reference)],
                )
                .into(),
                None => saved_on.into(),
            },
            (false, Some(false)) => "No key yet.".into(),
            (false, None) => "".into(),
        };
        let save_id = SharedString::from(format!("{row_key}-save"));
        let remove_id = SharedString::from(format!("{row_key}-remove"));
        let signin_id = SharedString::from(format!("{row_key}-chatgpt-signin"));
        // The field is there from the start, unless its provider isn't known yet.
        let key_input = settings_text_input(p, &input, None, true, window, cx);
        let key_input = if hint.likely {
            skeleton(p, key_input).flex_1().into_any_element()
        } else {
            key_input
        };
        let hint_line = |text: &str| {
            div()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(
                    text.to_string(),
                ))
                .into_any_element()
        };
        let hint_block = if hint.likely {
            skeleton(p, hint_line(hint.text))
        } else {
            room_for(
                RoomSide::Start,
                Some(hint_line(hint.text)),
                hint.longer.map(hint_line).into_iter().collect(),
            )
        };
        let control = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_basis(px(120.0))
                            .min_w_0()
                            .child(key_input),
                    )
                    .child({
                        let replaces = if coming {
                            can_remove
                        } else {
                            configured == Some(true)
                        };
                        let save = settings_button(
                            p,
                            save_id,
                            if replaces { "Replace" } else { "Save" },
                            None,
                            ButtonVariant::Outline,
                            busy,
                            None,
                            move |page: &mut Self, window, cx| {
                                page.save_key(provider, false, window, cx)
                            },
                            cx,
                        );
                        or_skeleton(p, coming, save)
                    })
                    .when(offer_signin, |this| {
                        let sign_in = settings_button(
                            p,
                            signin_id,
                            "Use my ChatGPT sign-in",
                            None,
                            ButtonVariant::Outline,
                            busy,
                            None,
                            move |page: &mut Self, window, cx| page.use_chatgpt_signin(window, cx),
                            cx,
                        );
                        this.child(or_skeleton(p, coming, sign_in))
                    })
                    .when(can_remove, |this| {
                        let remove = settings_button(
                            p,
                            remove_id,
                            super::machine_picker::label_naming(
                                "Remove",
                                "from",
                                super::machine_picker::changed_computer(self.store.read(cx))
                                    .as_deref(),
                            ),
                            None,
                            ButtonVariant::Outline,
                            busy,
                            None,
                            move |page: &mut Self, window, cx| {
                                page.save_key(provider, true, window, cx)
                            },
                            cx,
                        );
                        this.child(or_skeleton(p, coming, remove))
                    }),
            )
            // Where to get one, and that the other page uses the same key (Q1711), in full: rows
            // show no description text.
            .child(hint_block)
            .when(!status.is_empty() || note.is_some(), |this| {
                let line = div()
                    .text_size(px(12.5))
                    .text_color(hsla(match &note {
                        Some((false, _)) => p.destructive,
                        None if unreadable && !busy => p.destructive,
                        _ => p.muted,
                    }))
                    .child(match note {
                        Some((_, text)) => SharedString::from(text),
                        None => status,
                    });
                this.child(if coming {
                    h_flex().child(skeleton(p, line))
                } else {
                    line
                })
            })
            .into_any_element();
        if hint.likely {
            let spec = RowSpec::coming_name(1).wide();
            return Some(setting_row(p, row_key, spec, None, control, cx));
        }
        Some(setting_row(
            p,
            row_key,
            // Under the picker that needs it: Provider here, Engine on Dictation.
            RowSpec::new(title).wide().dependent(),
            None,
            control,
            cx,
        ))
    }
}

impl VoiceAgentTab {
    fn dictate_machine(&self) -> Option<&str> {
        self.dictate.machine()
    }

    /// The name of the remote machine whose keys the page shows; `None` for this computer.
    fn keys_machine_name(&self, cx: &App) -> Option<String> {
        let machine = self.keys_machine.as_deref()?;
        Some(
            super::machine_picker::machine_status(self.store.read(cx), machine)
                .map(|(name, _)| name)
                .unwrap_or_else(|| ghostex_i18n::tr("the remote machine").to_string()),
        )
    }

    /// The keys follow the machine picker, on both pages.
    fn sync_keys_machine(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).picked_machine() != self.keys_machine.as_deref() {
            self.read_status(cx);
        }
    }
}

impl Render for VoiceAgentTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page;
        let (p, values, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.values(),
                store.tab_search(page),
                matching,
            )
        };
        let mut blocks = if page == SettingsTabId::Dictation {
            self.dictation_blocks(&p, &search, window, cx)
        } else {
            self.voice_agent_blocks(&p, &values, &search, window, cx)
        };
        self.say_unread(&p, cx);
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                page,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        let dialog = if page == SettingsTabId::Dictation {
            self.render_hex_remove_dialog(&p, window, cx)
        } else {
            None
        };
        div()
            .size_full()
            .child(settings_page(&self.store, page, &p, blocks, cx))
            .children(dialog)
    }
}

impl VoiceAgentTab {
    /// Settings › Dictation: the machine picker (connected machines only), Speech to text (engine,
    /// its key, language, hotkey, microphone, Insert with spacing) and Dictation history.
    fn dictation_blocks(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        search: &super::super::search::TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        // A machine picked at the top (or one that went away): Dictate follows it.
        self.sync_keys_machine(cx);
        self.sync_dictate_machine(cx);
        let remote = self.dictate_machine().is_some();
        let mut blocks = Vec::new();
        // CDXC:VoiceMode 2026-11-05 DECISION: User (Q1275): Dictate's settings belong to each
        // computer, so the page follows the computer picked in its title; a remote machine shows
        // its Dictate and the keys saved there.
        let dictate_visible = |key: &str| search.row_visible("dictate", key);
        let dictate_rows = self.dictate_rows(p, &dictate_visible, window, cx);
        if let Some(section) = settings_section(
            p,
            "Speech to text",
            Some("Dictate into the chat box: it types what you said and never sends it.".into()),
            None,
            dictate_rows,
        ) {
            blocks.push(PageBlock::section("dictate", section));
        }
        // A browser hears nothing while another app is in front.
        if !remote && !cfg!(ghostex_web) {
            let visible = |key: &str| search.row_visible("heyGhostex", key);
            let rows = self.hey_ghostex_rows(p, &visible, cx);
            if let Some(section) = settings_section(p, "Hey Ghostex", None, None, rows) {
                blocks.push(PageBlock::section("heyGhostex", section));
            }
        }
        if !remote
            && search.row_visible("dictations", DICTATION_HISTORY)
            && let Some(history) = self.history.clone()
            && let Some(section) = settings_section(
                p,
                "Past recordings",
                None,
                None,
                vec![history.into_any_element()],
            )
        {
            blocks.push(PageBlock::section("dictations", section));
        }
        blocks
    }

    /// Settings › Voice Agent: the provider with its key right under it, the voice, speed and
    /// call mode, then Read-out and Memory. The page leaves the rail while the voice agent is off
    /// (`settingsPages` in official_extensions.rs).
    fn voice_agent_blocks(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        values: &SettingsValues,
        search: &super::super::search::TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        self.sync_keys_machine(cx);
        let mut blocks = Vec::new();
        if let Some(name) = self.keys_machine_name(cx) {
            let own = values.string(PROVIDER);
            blocks.extend(self.remote_voice_agent_blocks(p, &name, &own, search, window, cx));
            return blocks;
        }
        let provider = values.string(PROVIDER);
        let key_provider = if provider == "openai" {
            Provider::OpenAi
        } else {
            Provider::Xai
        };
        let mut provider_rows = Vec::new();
        for key in [PROVIDER, XAI_VOICE, OPENAI_VOICE, SPEED, CALL_MODE] {
            // Only the chosen provider's voice is offered.
            let shown = match key {
                XAI_VOICE => provider != "openai",
                OPENAI_VOICE => provider == "openai",
                _ => true,
            };
            if shown
                && search.row_visible("provider", key)
                && let Some(row) =
                    self.select_row(p, key, matches!(key, XAI_VOICE | OPENAI_VOICE), window, cx)
            {
                provider_rows.push(row);
            }
            // The call's language sits under the speed, with the voice it speaks in.
            if key == SPEED
                && search.row_visible("provider", LANGUAGE)
                && let Some(row) = self.call_language_row(p, window, cx)
            {
                let card = self.language_note.clone().map(|error| {
                    row_card(
                        "voice-agent-language-error",
                        RowCardTone::Error,
                        "Couldn't save the language",
                    )
                    .body("Pick the language again to try once more.")
                    .detail(Some(error))
                    .render(p)
                });
                provider_rows.push(with_row_card(row, card));
            }
            // CDXC:VoiceMode 2026-11-12 DECISION: User (Q2747, Q2748): "Answer when I say "reply""
            // sits right under Call mode as its dependent row, shown only while the mode is Regular,
            // since a push-to-talk turn ends when the talk button is let go (server/src/voice_agent/keys.rs).
            if key == CALL_MODE
                && values.string(CALL_MODE) != "pushToTalk"
                && search.row_visible("provider", WAIT_FOR_REPLY)
                && let Some((title, subtitle, _)) = Self::catalog_row(WAIT_FOR_REPLY)
            {
                let spec = RowSpec::new(title)
                    .description(subtitle)
                    .keyed(values, WAIT_FOR_REPLY)
                    .dependent();
                provider_rows.push(bool_segmented_key(
                    p,
                    WAIT_FOR_REPLY,
                    spec,
                    [("When I pause", false), ("When I say a turn word", true)],
                    values.bool(WAIT_FOR_REPLY),
                    cx,
                ));
            }
            // The turn words of the call's language, right under "The agent answers" while
            // "When I say a turn word" is picked.
            if key == CALL_MODE
                && values.string(CALL_MODE) != "pushToTalk"
                && values.bool(WAIT_FOR_REPLY)
                && search.row_visible("provider", TURN_WORDS)
                && let Some(row) = self.turn_words_row(p, window, cx)
            {
                provider_rows.push(row);
            }
            // The key the chosen provider needs, right under the picker (Q1711).
            if key == PROVIDER
                && (search.row_visible("provider", key_provider.row_key())
                    || search.row_visible("provider", PROVIDER))
            {
                let with_sign_in = "Get one at platform.openai.com under API keys, or use the ChatGPT sign-in Codex has on this computer. Dictation uses this key too when its engine is OpenAI. Each provider bills your account while a conversation is open.";
                let description = match key_provider {
                    Provider::Xai => {
                        "Get one at console.x.ai under API Keys. Dictation uses this key too when its engine is xAI. Each provider bills your account while a conversation is open."
                    }
                    Provider::OpenAi if self.chatgpt_signin_available => with_sign_in,
                    Provider::OpenAi => {
                        "Get one at platform.openai.com under API keys. Dictation uses this key too when its engine is OpenAI. Each provider bills your account while a conversation is open."
                    }
                };
                let may_sign_in = key_provider == Provider::OpenAi
                    && self.unread()
                    && self.store.read(cx).skeleton_rows(SIGN_IN_BUTTON, 0) > 0;
                let hint = KeyHint {
                    text: description,
                    longer: may_sign_in.then_some(with_sign_in),
                    likely: false,
                };
                if let Some(row) =
                    self.key_row(p, key_provider, key_provider.row_key(), hint, window, cx)
                {
                    provider_rows.push(row);
                }
            }
        }
        // What the agent reads out: every row of the catalog's Read-out section, each a picker of
        // the levels its kind offers (server/src/voice_agent/read_out.rs).
        let read_out = settings_catalog()
            .extra_tab(SettingsTabId::VoiceAgent.id())
            .and_then(|tab| tab.sections.iter().find(|section| section.id == READ_OUT));
        let mut read_out_rows = Vec::new();
        for row in read_out
            .map(|section| section.settings.as_slice())
            .unwrap_or_default()
        {
            let key: &'static str = row.key.as_str();
            if search.row_visible(READ_OUT, key)
                && let Some(row) = self.select_row(p, key, false, window, cx)
            {
                read_out_rows.push(row);
            }
        }
        let mut memory_rows = Vec::new();
        if search.row_visible("memory", MEMORY)
            && let Some(row) = self.memory_row(p, cx)
        {
            memory_rows.push(row);
        }
        if let Some(section) = settings_section(
            p,
            "Provider and voice",
            Some(
                "The voice agent has its own provider: it doesn't follow Dictation's engine."
                    .into(),
            ),
            None,
            provider_rows,
        ) {
            blocks.push(PageBlock::section("provider", section));
        }
        if let Some(section) = read_out.and_then(|section| {
            settings_section(p, section.title.clone(), None, None, read_out_rows)
        }) {
            blocks.push(PageBlock::section(READ_OUT, section));
        }
        if let Some(section) = settings_section(p, "Memory", None, None, memory_rows) {
            blocks.push(PageBlock::section("memory", section));
        }
        blocks
    }
}

/// Settings › Voice Agent's Language row and the turn words of a language.
///
/// CDXC:VoiceMode 2026-11-25 DECISION: User: the language the agent speaks is a setting, English by default
/// (or the calling device's), and each language has several turn words of its own. Both save through
/// `/api/setVoiceAgentSettings`, which checks them as it does for the phone (server/src/voice_agent/call_language.rs).
impl VoiceAgentTab {
    /// The language whose turn words the editor shows: the saved language, or with "Same as the
    /// calling device" this computer's language when a call can speak it (English otherwise).
    fn turn_words_language(&self) -> Option<String> {
        let saved = self.language.as_deref()?;
        if saved != DEVICE_LANGUAGE {
            return Some(saved.to_string());
        }
        let system = self.system_language.clone();
        Some(
            system
                .filter(|code| {
                    self.languages
                        .iter()
                        .any(|language| language.value == *code)
                })
                .unwrap_or_else(|| "en".to_string()),
        )
    }

    fn language_label(&self, code: &str) -> String {
        self.languages
            .iter()
            .find(|language| language.value == code)
            .map(|language| language.label.clone())
            .unwrap_or_else(|| code.to_string())
    }

    /// Saves `params` through `/api/setVoiceAgentSettings`, then reads the saved values back.
    fn save_language_settings(
        &mut self,
        params: serde_json::Value,
        turn_words: bool,
        cx: &mut Context<Self>,
    ) {
        self.language_busy = true;
        self.language_note = None;
        self.turn_words_note = None;
        let sent = turn_words.then(|| self.turn_words_input.read(cx).value().to_string());
        self.save(
            "/api/setVoiceAgentSettings",
            params,
            READ_TIMEOUT,
            None,
            move |page, result, cx| {
                page.language_busy = false;
                match result {
                    Ok(_) => {
                        if sent.is_some() {
                            page.turn_words_sent = sent;
                        }
                        page.read_status(cx);
                    }
                    Err(error) if turn_words => page.turn_words_note = Some(error),
                    Err(error) => page.language_note = Some(error),
                }
            },
            cx,
        );
        cx.notify();
    }

    fn call_language_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let coming = self.unread();
        let saved = match self.language.clone() {
            None if coming => String::new(),
            saved => saved?,
        };
        let (title, subtitle, _) = Self::catalog_row(LANGUAGE)?;
        let mut options = vec![SettingOption {
            label: "Same as the calling device".to_string(),
            value: DEVICE_LANGUAGE.to_string(),
        }];
        options.extend(self.languages.iter().cloned());
        Some(select_field(
            self,
            p,
            LANGUAGE,
            RowSpec::new(title).description(subtitle).coming(coming),
            None,
            &options,
            &saved,
            None,
            move |page: &mut Self, next, _window, cx| {
                page.save_language_settings(json!({ "language": next }), false, cx);
            },
            window,
            cx,
        ))
    }

    fn turn_words_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let coming = self.unread();
        let code = match self.turn_words_language() {
            None if coming => "en".to_string(),
            code => code?,
        };
        let (title, subtitle, _) = Self::catalog_row(TURN_WORDS)?;
        // The editor holds the shown language's words, refilled after a language change, and after
        // a read while nothing was typed.
        let words: Vec<&str> = self.turn_words[code.as_str()]
            .as_array()
            .map(|words| words.iter().filter_map(|word| word.as_str()).collect())
            .unwrap_or_default();
        let words = words.join(", ");
        let same_language = self.turn_words_shown.as_deref() == Some(code.as_str());
        let in_field = self.turn_words_input.read(cx).value().to_string();
        if !coming
            && !self.language_busy
            && refills_words(same_language, &in_field, &self.turn_words_filled, &words)
        {
            self.turn_words_filled = words.clone();
            self.turn_words_input
                .update(cx, |input, cx| input.set_value(words, window, cx));
            self.turn_words_shown = Some(code.clone());
        }
        let label = self.language_label(&code);
        let which = if self.language.as_deref() == Some(DEVICE_LANGUAGE) {
            ghostex_i18n::tr_args(
                "Words for {label}, this computer's language; a phone in another language uses that language's words.",
                &[("label", &label)],
            )
        } else {
            ghostex_i18n::tr_args("Words for {label}.", &[("label", &label)])
        };
        let failed = self.read_error.is_some();
        let unread = self.wait.off(self.own_status, failed, cx);
        let busy = unread.or(self.language_busy);
        let note = self.turn_words_note.clone();
        let save_id = SharedString::from(format!("{TURN_WORDS}-save"));
        let reset_id = SharedString::from(format!("{TURN_WORDS}-reset"));
        let save_code = code.clone();
        let words_input = settings_text_input_with_disabled(
            p,
            &self.turn_words_input,
            None,
            false,
            unread,
            window,
            cx,
        );
        let hint = div()
            .text_size(px(12.5))
            .text_color(hsla(p.muted))
            .child(format!("{subtitle} {which}"));
        let control = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(if coming {
                        skeleton(p, words_input).flex_1().into_any_element()
                    } else {
                        words_input
                    })
                    .child(settings_button(
                        p,
                        save_id,
                        "Save",
                        None,
                        ButtonVariant::Outline,
                        busy,
                        None,
                        move |page: &mut Self, _window, cx| {
                            let words = typed_words(&page.turn_words_input.read(cx).value());
                            page.save_language_settings(
                                json!({ "turnWordsLanguage": &save_code, "turnWords": words }),
                                true,
                                cx,
                            );
                        },
                        cx,
                    ))
                    .child(settings_button(
                        p,
                        reset_id,
                        "Reset to defaults",
                        None,
                        ButtonVariant::Outline,
                        busy,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.save_language_settings(
                                json!({ "turnWordsLanguage": &code, "turnWords": [] }),
                                true,
                                cx,
                            );
                        },
                        cx,
                    )),
            )
            // Which language's words these are comes with them.
            .child(if coming { skeleton(p, hint) } else { hint })
            .when_some(note, |this, text| {
                this.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.destructive))
                        .child(text),
                )
            })
            .into_any_element();
        Some(setting_row(
            p,
            TURN_WORDS,
            RowSpec::new(title).wide().dependent(),
            None,
            control,
            cx,
        ))
    }
}

/// `control`, or a skeleton of its size while what it shows is still to come.
fn or_skeleton(
    p: &super::super::palette::SettingsPalette,
    coming: bool,
    control: AnyElement,
) -> AnyElement {
    if coming {
        skeleton(p, control).into_any_element()
    } else {
        control
    }
}

/// The primary language subtag, lowercase, of this computer's first preferred language ("de" for
/// German (Germany)): what a call sends as `language`. `None` when the system says none.
///
/// CDXC:VoiceMode 2026-11-26 DECISION: User picked the `sys-locale` library for this (Cargo.toml), so
/// macOS, Windows and Linux all read the system's preferred languages the same way; the first one
/// is the computer's language. It replaces the first version's macOS preferences file and POSIX
/// variables, which left Windows without a language.
pub(crate) fn system_language() -> Option<String> {
    primary_language_subtag(&sys_locale::get_locales().next()?)
}

/// "de" from "de-DE", "de_DE.UTF-8" or "DE".
fn primary_language_subtag(tag: &str) -> Option<String> {
    let primary = tag
        .split(['-', '_', '.', '@'])
        .next()?
        .trim()
        .to_ascii_lowercase();
    (!primary.is_empty() && primary.len() <= 8 && primary.chars().all(|c| c.is_ascii_alphabetic()))
        .then_some(primary)
}

/// Whether the turn words' field takes `words`: always for another language, else only while it
/// still shows what the page put there. Typed words stay when an answer comes.
fn refills_words(same_language: bool, in_field: &str, filled: &str, words: &str) -> bool {
    !same_language || (in_field == filled && words != filled)
}

/// The words in the turn words' field, separated by the comma of the keyboard they were typed on:
/// "," or "、" (Japanese) or "，" (Chinese).
fn typed_words(field: &str) -> Vec<String> {
    field
        .split([',', '、', '，'])
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{refills_words, typed_words};

    #[test]
    fn turn_words_split_at_every_keyboards_comma() {
        assert_eq!(typed_words("over, and out,"), ["over", "and out"]);
        assert_eq!(typed_words("どうぞ、以上"), ["どうぞ", "以上"]);
        assert_eq!(typed_words("完毕，请说， "), ["完毕", "请说"]);
    }

    #[test]
    fn an_answer_leaves_typed_turn_words_alone() {
        assert!(refills_words(true, "over", "over", "over, done"));
        assert!(!refills_words(true, "over", "over", "over"));
        assert!(!refills_words(true, "over, and out", "over", "over"));
        assert!(!refills_words(true, "over, and out", "over", "over, done"));
        assert!(refills_words(false, "over, and out", "over", "fertig"));
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod save_tests {
    use super::super::sync::tests::settings;
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_key_the_last_computer_did_not_take_is_said(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        store.update(cx, |store, cx| {
            store.set_active_tab(SettingsTabId::VoiceAgent, cx)
        });
        let cx = cx.add_empty_window();
        let page = cx.update(|window, cx| voice_agent_tab_view(&store, window, cx));
        let Ok(page) = page.downcast::<VoiceAgentTab>() else {
            panic!("the Voice Agent page");
        };
        cx.run_until_parked();
        host.borrow_mut().asked.clear();
        cx.update(|window, cx| {
            page.update(cx, |page, cx| {
                let input = page.xai.input.clone();
                input.update(cx, |input, cx| input.set_value("a-key", window, cx));
                page.save_key(Provider::Xai, false, window, cx);
                assert!(page.xai.busy);
            });
        });
        let asked = host.borrow_mut().asked.pop();
        let Some((path, reply)) = asked else {
            panic!("nothing was saved");
        };
        assert_eq!(path, "/api/setVoiceAgentKey");

        store.update(cx, |store, cx| {
            store.set_picked_machine(Some("b".to_string()), cx)
        });
        page.update(cx, |page, cx| {
            page.sync_keys_machine(cx);
            assert!(!page.xai.busy);
        });
        cx.update(|_, cx| reply(Err("no answer".to_string()), cx));
        page.read_with(cx, |page, _| assert!(page.xai.note.is_none()));
        assert_eq!(host.borrow().told, ["This computer: no answer"]);
    }

    #[gpui::test]
    fn the_buttons_are_known_before_the_page_was_ever_opened(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, _host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = cx.update(|window, cx| voice_agent_tab_view(&store, window, cx));
        let Ok(page) = page.downcast::<VoiceAgentTab>() else {
            panic!("the Voice Agent page");
        };
        let key = |configured: bool, unreadable: bool| json!({ "configured": configured, "unreadable": unreadable });
        let signed_in = json!({ "configured": true, "unreadable": false, "chatgptSignIn": true });
        for (own, beforehand) in [
            (
                json!({ "keys": { "xai": key(true, false), "openai": key(false, false) },
                    "chatgptSignInAvailable": true, "memory": { "gist": "a" } }),
                json!({ "keys": { "xai": true, "openai": false },
                    "offersSignIn": true, "remembers": true }),
            ),
            (
                json!({ "keys": { "xai": key(false, true), "openai": signed_in },
                    "chatgptSignInAvailable": true, "memory": null }),
                json!({ "keys": { "xai": true, "openai": true },
                    "offersSignIn": false, "remembers": false }),
            ),
        ] {
            page.update(cx, |page, cx| {
                page.take_status(&own);
                page.remember_buttons(cx);
            });
            let shape = shape::shape(&beforehand);
            assert_eq!(shape.len(), 4);
            store.read_with(cx, |store, _| {
                for (list, rows) in shape {
                    assert_eq!(store.skeleton_rows(list, 9), rows, "{list}: {own}");
                }
            });
        }
        assert!(shape::shape(&serde_json::Value::Null).is_empty());
    }
}
