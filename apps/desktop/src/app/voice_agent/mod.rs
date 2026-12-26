//! The desktop half of the manager voice agent and of Grok dictation. gxserver owns the provider,
//! the keys, the tools and the idle hang-up (`server/src/voice_agent/`); this app streams the
//! microphone in, plays the agent's audio and draws state and captions.
//! Client contract: docs/2026-10-20/voice-mode/voice-agent-client-contract.md.
//!
//! - `endpoint.rs`: this computer's gxserver, which Dictate and the all-sessions call talk to.
//! - `focus.rs`: a call about one session, on that session's computer; `panel_focus_strip.rs` its
//!   strip in the panel, `sidebar_badge.rs` the headset on its sidebar row.
//! - `gbot_call.rs`: a call with a GBot (its row's Call, the header arrow on one of its chats),
//!   spoken in the GBot's voice; gxserver's side is `server/src/voice_agent/gbot_call/`.
//! - `audio.rs`: the microphone and speaker, one front over a `VoiceAudioBackend`
//!   (`audio_backend.rs`): `audio_mac.rs` (AVAudioEngine with voice-processing I/O) on macOS,
//!   `audio_cpal.rs` on Windows and Linux with `aec.rs` (echo cancellation) and `stretch.rs` (speed);
//!   `test_mic.rs` the developer-only WAV feed that stands in for the microphone.
//! - `conversation.rs`: the conversation the work area header's Voice button starts and ends.
//! - `panel.rs`: the panel that shows it (`panel_controls.rs` its hold button and Stop talking
//!   pill), `rows.rs` what gxserver's frames make of its rows;
//! - `hold_to_talk.rs`: holding to talk with the panel's button, Space or the Hold to Talk hotkey.
//!   `header_button.rs`: the Voice button.
//! - `memory.rs`: the remembered last conversation the panel offers to continue.
//! - `typing.rs`: whether the user is typing, which keeps the agent's follow from switching sessions.
//! - `dictation.rs`: the chat box's and the terminal bar's Dictate: `recorder.rs` records to a
//!   file first, then gxserver keeps and transcribes it with the engine picked in Settings ›
//!   Dictation (Hex, OpenAI or xAI), `level_meter.rs` the level its pill's waveform draws;
//!   `dictate_hotkey.rs` the hotkey's tap and hold;
//!   `microphones.rs` the input devices the microphone picker offers and whether the system lets
//!   Ghostex use one; `hex_open.rs` Settings' Open Hex.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use ghostex_desktop_base::app::voice_agent::aec;
pub(crate) mod audio;
use ghostex_desktop_base::app::voice_agent::audio_backend;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod audio_cpal;
#[cfg(target_os = "macos")]
mod audio_mac;
pub(crate) mod conversation;
pub(crate) mod dictate_hotkey;
pub(crate) mod dictation;
pub(crate) use ghostex_desktop_base::app::voice_agent::endpoint;
pub(crate) mod focus;
pub(crate) mod gbot_call;
pub(crate) mod header_button;
pub(crate) mod hex_open;
pub(crate) mod hold_to_talk;
use ghostex_desktop_base::app::voice_agent::level_meter;
pub(crate) mod memory;
pub(crate) mod microphones;
pub(crate) mod panel;
pub(crate) mod recorder;
pub(crate) use ghostex_desktop_base::app::voice_agent::rows;
pub(crate) mod sidebar_badge;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use ghostex_desktop_base::app::voice_agent::stretch;
use ghostex_desktop_base::app::voice_agent::test_mic;
pub(crate) use ghostex_desktop_base::app::voice_agent::typing;

pub(crate) use conversation::{VoiceAgent, voice_agent_on};
pub(crate) use dictation::{
    Dictate, DictateEvent, DictateFailure, DictatePhase, KeptAudio, MICROPHONE_REFUSED,
    clock as dictation_clock, dictate_engine, hand_over_unsent, hex_setup_percent,
    previous_recording, refresh_engine, refresh_previous, set_hex_setup_percent,
};
pub(crate) use endpoint::set_local_voice_endpoint;
