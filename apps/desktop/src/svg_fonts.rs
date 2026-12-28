//! The fonts for text in an SVG that Ghostex turns into a picture itself with resvg: diagrams,
//! copied tables, `.svg` files in Files and the marks on a screenshot.

use std::sync::{Arc, OnceLock};

use resvg::usvg::{
    Options,
    fontdb::{Database, Family, Language, Query, Source},
};

use crate::ui_fonts::{
    INTER_BOLD_TTF, INTER_ITALIC_TTF, INTER_LIGHT_TTF, INTER_MEDIUM_TTF, INTER_REGULAR_TTF,
    INTER_SEMIBOLD_TTF,
};

const OWN_SANS: &str = "Ghostex SVG Sans";
const OWN_MONO: &str = "Ghostex SVG Mono";

/// Parser options with this computer's fonts, and Ghostex's own behind them.
pub(crate) fn options() -> Options<'static> {
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    let fontdb = FONTS
        .get_or_init(|| {
            let mut fonts = Database::new();
            fonts.load_system_fonts();
            add_own(&mut fonts);
            Arc::new(fonts)
        })
        .clone();
    Options {
        fontdb,
        ..Default::default()
    }
}

/// CDXC:Docs 2026-12-28 WHY:
/// resvg leaves text out when no family it asks for is installed, and on Linux "sans-serif" is whatever the last fontconfig file names, installed or not (FreeSans on a plain Ubuntu and on Arch). Diagrams had empty boxes there.
/// Ghostex's faces get names of their own, so they are only the last choice: as "Inter" they would win on every computer, over the font the diagram's boxes were measured with.
fn add_own(fonts: &mut Database) {
    let missing = |fonts: &Database, family: Family| {
        fonts
            .query(&Query {
                families: &[family],
                ..Query::default()
            })
            .is_none()
    };
    // usvg asks for a serif after everything else, so with one that exists no text is left out.
    let (sans, serif) = (
        missing(fonts, Family::SansSerif),
        missing(fonts, Family::Serif),
    );
    if sans || serif {
        for face in [
            INTER_LIGHT_TTF,
            INTER_REGULAR_TTF,
            INTER_MEDIUM_TTF,
            INTER_SEMIBOLD_TTF,
            INTER_BOLD_TTF,
            INTER_ITALIC_TTF,
        ] {
            add_as(fonts, OWN_SANS, Source::Binary(Arc::new(face)));
        }
    }
    if sans {
        fonts.set_sans_serif_family(OWN_SANS);
    }
    if serif {
        fonts.set_serif_family(OWN_SANS);
    }
    if missing(fonts, Family::Monospace) {
        for face in crate::terminal_gpui_engine::upright_terminal_font_faces() {
            add_as(fonts, OWN_MONO, Source::Binary(Arc::new(face)));
        }
        fonts.set_monospace_family(OWN_MONO);
    }
}

fn add_as(fonts: &mut Database, name: &str, source: Source) {
    for id in fonts.load_font_source(source) {
        if let Some(mut face) = fonts.face(id).cloned() {
            fonts.remove_face(id);
            face.families = vec![(name.to_string(), Language::English_UnitedStates)];
            fonts.push_face_info(face);
        }
    }
}
