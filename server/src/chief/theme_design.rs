//! Design a theme with AI: the request Settings > Themes' AI card sends to Ask Ghostex AI, built
//! here so the desktop, the phone and `ghostex chief design-theme` send the same one.
//!
//! CDXC:Theming 2026-12-07 DECISION:
//! User, on the line beside Design a theme (7 Dec): "we shouldn't just say codex here and that we can use other subs or ways to draw artwork not just codex ... can u make it general please?" The card shows one line for every case, naming every way the artwork can be drawn, never only the one picked. The artist itself is still the one the user has (Q692, "codex or gemini account are fine and if he doesn't have either one then we can just design the theme with claude doing artwork using code also"): Codex when a Codex account is added and on, else Gemini through the Antigravity CLI when it is signed in on this computer, else Ask Ghostex AI draws it in code (an SVG made into a picture). Ghostex AI then sets the matching colours either way. Supersedes the 2026-12-06 line that named only the picked artist, and the 2026-11 Design a theme with Ask Ghostex AI row, which needed a Codex account and stayed off without one.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/theme/ai_card.rs (the card), apps/mobile/app/src/screens/settings/ThemeAiCard.tsx (the phone's), server/src/ghostex_cli/chief.rs (`design-theme`, `theme-artist`).

use serde_json::{json, Value};

use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// Who draws a designed theme's artwork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThemeArtist {
    Codex,
    Gemini,
    Code,
}

impl ThemeArtist {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Code => "code",
        }
    }
}

/// The artist this computer has: a Codex account that is added and on, else Antigravity signed in
/// here (Gemini makes pictures on the user's plan), else none, so the artwork is drawn in code.
pub(super) fn theme_artist(state: &AppState) -> ThemeArtist {
    let codex = open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| crate::accounts::store::read(&db).ok())
        .is_some_and(|registry| {
            registry.accounts.iter().any(|account| {
                account.provider == crate::accounts::model::Provider::Codex
                    && !account.user_disabled
                    && account.disabled.is_none()
            })
        });
    if codex {
        return ThemeArtist::Codex;
    }
    let gemini = crate::accounts::usage_only::provider_counts(&state.paths)
        .unwrap_or_default()
        .iter()
        .any(|(provider, count)| *provider == "antigravity" && *count > 0);
    if gemini {
        ThemeArtist::Gemini
    } else {
        ThemeArtist::Code
    }
}

/// The line the card shows beside its button, the same whoever draws the artwork.
const ARTIST_NOTE: &str =
    "The artwork is drawn with what you already have: a Codex account, Gemini through Antigravity, or code.";

/// `themeArtist`: who will draw the artwork, and the card's line about it.
pub(super) fn artist_value(artist: ThemeArtist) -> Value {
    json!({ "artist": artist.id(), "note": ARTIST_NOTE })
}

const ASK_FIRST: &str = "I want to design a custom Ghostex theme with artwork and matching colours.\n\nBefore making anything, ask me a couple of short questions about what I want (mood, colour palette, the Dark or Light setup, and what the artwork should show). Keep it brief so I can answer in a line or two.\n\nOnce I reply:";

const APPLY_AND_SHARE: &str = "2. Apply the artwork right away with `ghostex theme background image \"<path>\"` (add `--light` for the Light setup; Ghostex checks it and keeps its own copy).\n3. Apply matching colours right away with `ghostex theme set` (the custom base tint, dimming and blur, the sidebar and work area tints, and matching theme colour roles like accent, text, mutedText, border, divider, userMessage and chatBox). Leave my fonts as they are unless I ask.\n4. Tell me what you applied, and offer to change the artwork or colours, to save it under Your themes with `ghostex theme save \"<name>\"`, and to share it with everyone under Community themes (Your themes, then Submit to Community themes in its menu).";

/// The request sent to Ask Ghostex AI, its artwork step written for `artist`.
pub(super) fn design_prompt(artist: ThemeArtist) -> String {
    let artwork = match artist {
        ThemeArtist::Codex => "1. Make a 16:9 landscape wallpaper from my description, with no text or watermarks, using Codex's built-in image_gen tool:\n   - If you are running on Codex, call your image_gen tool directly (it saves a PNG under $CODEX_HOME/generated_images/...).\n   - Otherwise run Codex through Ghostex's Codex account: `xswap run --share-history -- exec --ephemeral --skip-git-repo-check --enable image_generation \"<a prompt asking Codex to make the 16:9 artwork with its image_gen tool and reply with ONLY the saved PNG path>\"`.",
        ThemeArtist::Gemini => "1. Make a 16:9 landscape wallpaper from my description, with no text or watermarks, with Gemini through the Antigravity CLI signed in on this computer:\n   - If you are running on Antigravity, make the picture yourself and save it as a PNG.\n   - Otherwise run it headless: `agy -p \"<a prompt asking Gemini to make the 16:9 artwork, save it as a PNG in ~/Pictures/Ghostex themes/ and reply with ONLY the saved path>\"`.\n   - If Gemini can't make the picture, draw it in code instead (a 1920x1080 SVG of layered shapes and gradients, no text, made into a PNG with a tool on this computer such as rsvg-convert, magick or a headless browser) and tell me you did.",
        ThemeArtist::Code => "1. Draw a 16:9 landscape wallpaper from my description in code: write a 1920x1080 SVG of layered shapes, gradients and soft light (no text or watermarks), then make it a PNG with a tool on this computer (rsvg-convert, magick or a headless browser). Save both in ~/Pictures/Ghostex themes/.",
    };
    format!("{ASK_FIRST}\n{artwork}\n{APPLY_AND_SHARE}")
}
