//! Diagrams and maths (app/drawings.rs) without the download: the preview draws with the library
//! built in this checkout (`cargo build --release` in tooling/diagrams-maths) and shows the sources
//! when there is none.

use std::path::Path;
use std::sync::LazyLock;

#[path = "../../app/drawings/library.rs"]
mod library;

use library::{FormulaMask, LIBRARY, Library};

static LOADED: LazyLock<Result<Library, String>> = LazyLock::new(|| {
    Library::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tooling/diagrams-maths/target/release")
            .join(LIBRARY),
    )
});

pub(crate) async fn diagram(source: &str, light: bool) -> Result<String, String> {
    LOADED
        .as_ref()
        .map_err(Clone::clone)?
        .diagram(source, light)
}

pub(crate) async fn formula(
    latex: &str,
    font_size: f32,
    padding: f32,
    dpr: f32,
) -> Option<FormulaMask> {
    let library = LOADED.as_ref().ok()?;
    library.formula(latex, font_size, padding, dpr).ok()
}

pub(crate) fn waiting_note(_source_below: bool) -> Option<String> {
    None
}

pub(crate) fn failed() -> bool {
    false
}

pub(crate) fn again() {}

pub(crate) fn generation() -> u64 {
    0
}
