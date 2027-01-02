//! Attention on the desktop: `report.rs` tells a session's daemon what the user did (web-ready:
//! `gx_rpc` and gx-core only), `host.rs` feeds the store's attention intents and performs what they
//! ask for (the acknowledgement timer, the report, the completion sound). The rules are gx-core's
//! `attention.rs`.

mod host;
mod pane_state;
mod report;
mod sound;
mod updates_read;

pub(crate) use sound::{AlertSoundKind, attention_sound_choice, play_alert_sound};
