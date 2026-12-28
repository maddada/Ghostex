//! The small Mac installer: `payload` packs and unpacks Ghostex.app, the rest is the installer app itself.
//! `payload` and `messages` build everywhere, so the release packs with the code that unpacks and both can be tried on Linux.
pub mod messages;
pub mod payload;
