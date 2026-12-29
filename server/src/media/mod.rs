//! Ghostex Media Gen: unified image, image-edit, video, and sound generation across OpenRouter,
//! Google AI Studio (Gemini / Veo), fal.ai, and official subscription CLI workers (Antigravity
//! `agy` and OpenAI `codex`).
//!
//! Configuration, Vault/1Password keys, spending guardrails, and the SQLite gallery live on the
//! main computer (`main_computer/`), so the user configures Media Gen once and sees every
//! generation from every computer in one gallery.

pub(crate) mod cards;
pub(crate) mod catalog;
pub(crate) mod http;
pub(crate) mod keys;
pub(crate) mod main_computer;
pub(crate) mod providers;
pub(crate) mod runner;
mod second_model;
pub(crate) mod sound;
pub(crate) mod store;
pub(crate) mod types;

pub(crate) use cards::{
    answer_from_chat as answer_media_card_from_chat, is_media_card,
    waiting_card as waiting_media_card, waiting_cards_generation as waiting_media_cards_generation,
};
pub(crate) use http::{
    handle_media_http, is_media_endpoint, serve_media_file, DELETE_MEDIA_ITEM_ENDPOINT,
    MEDIA_FILE_ROUTE_PREFIX, READ_MEDIA_FILE_ENDPOINT, READ_MEDIA_GEN_SHAPE_ENDPOINT,
    READ_MEDIA_VOICE_SAMPLE_ENDPOINT, SET_MEDIA_GEN_KEY_ENDPOINT,
};
pub use http::{
    GENERATE_MEDIA_ENDPOINT, LIST_MEDIA_HISTORY_ENDPOINT, LIST_MEDIA_MODELS_ENDPOINT,
    READ_MEDIA_GEN_ENDPOINT, SET_MEDIA_GEN_CONFIG_ENDPOINT,
};
pub(crate) use keys::set_up;
pub(crate) use main_computer::{
    remember_state, MEDIA_REMOTE_ENDPOINT, SET_MEDIA_MAIN_COMPUTER_ENDPOINT,
};
pub use types::dollars;
