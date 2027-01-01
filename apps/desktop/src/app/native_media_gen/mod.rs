//! Media Gen: the quick generator for images, image edits, video, and sound across OpenRouter,
//! Google AI Studio, fal.ai, Antigravity, and Codex, and the details of what it made.
//!
//! It is a part of the Library (`native_library/`), which lists what was made and draws the pieces
//! `part.rs` hands it while its Media Gen button is on. The rail's own Media Gen button opens the
//! Library that way (`TakeoverPage::MediaGen`).
//! The web build compiles these same files unchanged via `apps/gpui-web/src/app/native_media_gen`.

mod bar;
mod file_actions;
mod layout;
mod menus;
mod model;
mod part;
mod render;
mod sound;

pub(crate) use model::MediaGenPage;
pub(crate) use part::OpenPicture;
pub(crate) use render::DETAILS;
