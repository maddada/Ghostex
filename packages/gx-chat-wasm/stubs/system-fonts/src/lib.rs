//! The parts of `system-fonts` 0.1.2 that ratex-unicode-font uses, answering as the real crate does
//! on wasm32: no system fonts. See ../Cargo.toml for why this stands in for it.

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStyle {
    Sans,
    Serif,
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontRegion {
    Unknown,
}

#[derive(Debug, Clone)]
pub struct FoundFont {
    pub family: String,
    pub key: String,
    pub source: FoundFontSource,
}

#[derive(Debug, Clone)]
pub enum FoundFontSource {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

/// The system's locale and its fonts: none here, as the real crate answers on wasm32.
pub fn find_for_system_locale(_style: FontStyle) -> (Option<String>, FontRegion, Vec<FoundFont>) {
    (None, FontRegion::Unknown, Vec::new())
}
