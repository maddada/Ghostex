//! Hey Ghostex: hearing the name, all day, on this computer only.
//!
//! `spectrum.rs` turns the microphone's sound into 40 loudness bands every 10 ms, `net.rs` runs a
//! small neural network over them, and `listener.rs` says when the name was heard and hands over the
//! last seconds, so Hex can check the words before anything shows (`words.rs`). Nothing is written to a file and
//! nothing leaves this crate until then. It is plain Rust with no dependencies: the network has
//! about 86,000 weights and takes far less than 1% of one processor core.
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: a model of our own, trained on synthetic voices saying "Hey Ghostex" (`training/`), because a general keyword spotter (sherpa-onnx, tried first) missed the name in 22 of 150 voices and would have added an ONNX runtime to every download.

pub mod by_itself;
pub mod guess;
mod listener;
mod net;
mod resample;
mod spectrum;
pub mod words;

pub use listener::{Heard, Listener, SAMPLE_RATE, SURE, THRESHOLD};
pub use resample::To16k;
