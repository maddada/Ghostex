//! Every theme Settings > Themes and `ghostex theme` offer, as one list: Default, the art themes
//! (dark, then light) and the agent-made looks. Each theme carries the changes it makes (as
//! `ghostex theme set` takes them) and, apart from them, what each of its backgrounds changes:
//! Art (its artwork behind an opaque window), Live (its animation behind the glass, where it has
//! one), Transparent (the desktop through the glass) and Solid (no background).
//!
//! CDXC:Theming 2026-11-21 DECISION:
//! User: "i somehow want to make all the themes have a bg behind them that can be disabled or user can switch to transparent, so we need like presets for the themes so after i pick a theme i can switch the presets", "i wanna keep #2 and #3 themes but we must have image generated to be behind each one as 1 of the presets". Every theme has the same background choices, picked after the theme (Settings > Themes' Background row, `ghostex theme apply <theme> --background art|live|transparent|solid`): Art when its artwork is bundled (`ARTWORKS`), Live when it has an animation (Default and the agent-made looks), Transparent and Solid always. Applying a theme picks its own default: Art for an art theme, Live for Default and the agent-made looks (their look until now).
//!
//! CDXC:Theming 2026-11-28 DECISION:
//! User, on the themes review page: "Remove all the 'Presets' themes, no need for those they aren't best. And I want a few agent generated light themes please." The twenty named presets (Catppuccin, Dracula, Alucard, Solarized, Tokyo Night, Nord, Kanagawa, Everforest, Gruvbox Material) and their artworks are gone, and whoever is on one moves to Default (`migrate_removed_theme_presets` in lib.rs). Light themes are art themes with `mode: light` in theme_gallery.rs: they set light mode's colours, artwork and tints, switch the app to Light and leave dark mode as it is. A theme's artwork is the one its `windowArt` (or `windowArtLight`) names, so Polar Night can have its own while Default keeps the one Polar Night had (Aurora Fjord, id `polar-night`). Supersedes the presets of the 2026-11-21 decision above.
//! SEE-ALSO: theme_gallery.rs (the themes), apps/desktop/src/app/helpers/window_art.rs (Art), server/src/theme/gallery.rs (`apply`).

use super::theme_gallery::THEME_GALLERY;
use crate::json::{Json, J};
use crate::theme_roles::THEME_ROLES;
use crate::Platform;

/// The clean fills every theme takes for the colours it does not set itself (`fill_roles`): faint
/// borders and dividers, opaque card, control and menu fills a small step off the window colour,
/// see-through Your messages and Chat box fills, and quiet hover and selection washes (PR 757's
/// clean look).
///
/// CDXC:Theming 2026-12-05 DECISION:
/// User, of their own message and the chat box drawn solid over a built-in theme's artwork: "why 0 transparency for the messages here when i'm using the built in themes. also same for the chat box and inbox 0 transparency for it please fix these i want nice transparency please." Every built-in theme's Your messages and Chat box (which the Inbox card above it takes) are see-through: 45% opaque in dark mode and 60% in light mode, each a step further off the window colour than before so it still stands apart from the chat (dark base+10% and base+5%, light base+7%); Default's are 45% in dark mode and its cream bubble 60% in light mode (`themeRoles` in defaults.rs). Picked from screenshots over Inkstone, Aurora Fjord and Morning Tide: the work area tint already sits between the artwork and the text, so at these values the artwork shows through and text stays clearly readable, where 60% in dark mode still looked solid. A colour the user set keeps its own opacity. Supersedes the solid fills of the 2026-11-25 clean pass for these two colours.
const CLEAN_THEME_FILLS: &[(&str, &[(&str, &str)])] = &[
    (
        "dark",
        &[
            ("border", "8%"),
            ("divider", "6%"),
            ("userMessage", "base+10%/45%"),
            ("chatBox", "base+5%/45%"),
            ("surface", "base+3%"),
            ("control", "base+5%"),
            ("menu", "base+4%"),
            ("selection", "7%"),
            ("hover", "4%"),
        ],
    ),
    (
        "light",
        &[
            ("border", "9%"),
            ("divider", "7%"),
            ("userMessage", "base+7%/60%"),
            ("chatBox", "base-60%/60%"),
            ("surface", "base-60%"),
            ("control", "base+3%"),
            ("menu", "base-60%"),
            ("selection", "6%"),
            ("hover", "4%"),
        ],
    ),
];

/// What a theme gives theme colour `role` of `appearance` (`dark` or `light`) when it does not set
/// it itself: the clean fill (`CLEAN_THEME_FILLS`), or `default` (the colour is taken off) where
/// there is none. The built-in themes take it through `fill_roles`; gxserver gives a community
/// theme the same (server/src/theme/community.rs).
pub fn clean_theme_fill(appearance: &str, role: &str) -> &'static str {
    CLEAN_THEME_FILLS
        .iter()
        .find(|(mode, _)| *mode == appearance)
        .and_then(|(_, fills)| fills.iter().find(|(id, _)| *id == role))
        .map(|(_, value)| *value)
        .unwrap_or("default")
}

/// The dimming, blur, style and glass tints an artwork is shown with when its theme names none, for
/// a dark theme or a light one: what Art sets for an art theme (`background_changes`).
pub fn art_background_defaults(dark: bool) -> Vec<(&'static str, &'static str)> {
    let mut defaults = vec![
        (
            "windowArtDim",
            if dark { ART_DIM_DARK } else { ART_DIM_LIGHT },
        ),
        ("windowArtBlur", "0"),
        ("windowArtStyle", "picture"),
        ("windowArtMonochrome", "false"),
    ];
    defaults.extend(if dark {
        ART_TINTS_DARK
    } else {
        ART_TINTS_LIGHT
    });
    defaults
}

/// The id and name of the theme that puts Ghostex's shipped look back.
pub const DEFAULT_LOOK_ID: &str = "default";
pub const DEFAULT_LOOK_NAME: &str = "Default";

/// One theme artwork: what Art paints behind the window, a theme's own or any theme's when it is
/// picked as a background (Settings > Themes' Backgrounds, `ghostex theme background set`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Artwork {
    pub id: &'static str,
    pub name: &'static str,
    /// The WebP's SHA-256 (lowercase hex) and size: gxserver downloads `<id>-<first 8 of the
    /// hash>.webp` from [`ARTWORK_RELEASE`] and keeps it only when both match.
    pub sha256: &'static str,
    pub size_bytes: u64,
}

/// Where the artworks are hosted: the components repository's `theme-art` release, the public
/// repository the app's other on-demand downloads come from (tooling/release-gpui/components-repo.mjs).
pub const ARTWORK_RELEASE: &str =
    "https://github.com/maddada/ghostex-components/releases/download/theme-art";

/// The artwork's file name in [`ARTWORK_RELEASE`] and in the download cache.
pub fn artwork_file_name(artwork: &Artwork) -> String {
    format!("{}-{}.webp", artwork.id, &artwork.sha256[..8])
}

/// The artwork `id`.
pub fn artwork_by_id(id: &str) -> Option<&'static Artwork> {
    ARTWORKS.iter().find(|artwork| artwork.id == id)
}

/// `windowArt` / `windowArtLight` value that paints the user's own picture (`windowArtImage` /
/// `windowArtImageLight`, a copy gxserver keeps beside the downloaded artworks) instead of one of
/// [`ARTWORKS`].
///
/// CDXC:Theming 2026-11-22 DECISION:
/// User (Q4473 note on the Themes reorganisation): "also add custom image picking at the end of the artworks so the user can add any image". Artwork ends with Your image…, which opens a file dialog; gxserver copies the picture into its `theme-art/yours/` folder (server/src/theme/art.rs) and the window paints it like any artwork, with the same Strength, Dimming and Blur. The picture's path is kept per computer (`windowArtImage`, `windowArtImageLight`, left out of Settings Sync), so a synced `yourImage` on a computer without the picture leaves the window solid, as an artwork that can't be downloaded does.
pub const YOUR_IMAGE_ART_ID: &str = "yourImage";

/// The per-computer picture key Your image reads in dark mode, or light mode with `light`.
pub fn your_image_key(light: bool) -> &'static str {
    if light {
        "windowArtImageLight"
    } else {
        "windowArtImage"
    }
}

/// Whether `id` (a `windowArt` value) paints something: one of [`ARTWORKS`] or Your image.
pub fn art_id_paints(id: &str) -> bool {
    id == YOUR_IMAGE_ART_ID || artwork_by_id(id).is_some()
}

/// CDXC:Theming 2026-11-21 DECISION:
/// User: "i wanna reduce the bundle size not increase it": no theme artwork ships inside the app. Each is downloaded the first time it is shown, from the components repository the app's other on-demand parts come from, checked against the hash and size listed here (they are built into the app, so a changed file is refused), and kept on disk (gxserver's component store, `theme-art/`). Only small thumbnails are bundled. A theme whose artwork is not here yet applies its colours at once and the artwork fades in when it arrives; offline, the window stays solid in the theme's colour. Supersedes the six artworks bundled on 2026-11-21 (e05a071ea).
/// SEE-ALSO: server/src/theme/art.rs (the download and cache), apps/desktop/src/app/helpers/window_art.rs.
pub const ARTWORKS: &[Artwork] = &[
    Artwork {
        id: "moonwater",
        name: "Moonwater",
        sha256: "6d080bb4daa871d95cc0836de35d26adfbe72ed418eff348740b2d3868a71798",
        size_bytes: 350522,
    },
    Artwork {
        id: "polar-night",
        name: "Aurora Fjord",
        sha256: "a7184e97de83d179f177f9235edceb50f3fa3cdd515c1244e8ffde8d81589c36",
        size_bytes: 113042,
    },
    Artwork {
        id: "polar-floe",
        name: "Polar Night",
        sha256: "ae6512edd5673e835ec58a6768f88e68b03384adbd1cb46f1077a0b84d14448e",
        size_bytes: 122146,
    },
    Artwork {
        id: "glasshouse",
        name: "Glasshouse",
        sha256: "227a8951f7a9e0d2edba812bd1ce2ded74ab233d66f9b878b4f040822ab5c0e2",
        size_bytes: 90612,
    },
    Artwork {
        id: "red-earth",
        name: "Red Earth",
        sha256: "ef33c19f7263dda906f69ac4bc5b568a871160546dbc51c624f81a7550753f75",
        size_bytes: 126482,
    },
    Artwork {
        id: "deep-current",
        name: "Deep Current",
        sha256: "4060531dad7f13bb48cb7d73d95bbc60ed5f24ca69da3ad3958daa50d965703e",
        size_bytes: 294282,
    },
    Artwork {
        id: "night-garden",
        name: "Night Garden",
        sha256: "29317325308c19394aa7b56d053fcc60f593572c2dab81f62deb2e64d825ba7f",
        size_bytes: 282744,
    },
    Artwork {
        id: "nocturne-canyon",
        name: "Nocturne Canyon",
        sha256: "87f5accc7e668b918a68d67ef21cbcfe623088184e9c0940b35b0ee8062c5863",
        size_bytes: 189330,
    },
    Artwork {
        id: "inkstone",
        name: "Inkstone",
        sha256: "53fbe6af737e817d671f8654aea9ca73393776f57949e7dd7a6ca3076cef4821",
        size_bytes: 189638,
    },
    Artwork {
        id: "firefly-forest",
        name: "Firefly Forest",
        sha256: "9c0d8ff86fa22ee9dcdd3153ad4246231953ac94fee363c4f58ddf87cac3e4fc",
        size_bytes: 168822,
    },
    Artwork {
        id: "ember-forge",
        name: "Ember Forge",
        sha256: "403ad58947132977ddc15e530afef0f976e49c8272b4e6cc563ab6973b2dbf40",
        size_bytes: 93516,
    },
    Artwork {
        id: "synthwave-84",
        name: "Synthwave '84",
        sha256: "6a0c9321e30d0d1e6e7ad6783a2809b63c4755910a98e887dc98ea4a3e6960a1",
        size_bytes: 173314,
    },
    Artwork {
        id: "orchid-dusk",
        name: "Orchid Dusk",
        sha256: "c26bc583df15d8cf4e2fbd81875697cbb467da0f110a8c80bc405c92f98f4773",
        size_bytes: 106318,
    },
    Artwork {
        id: "morning-tide",
        name: "Morning Tide",
        sha256: "b5726f6e26f7ef24343d90d3266fd335428d8f2e14c0c564a19a06074f093fdc",
        size_bytes: 71290,
    },
    Artwork {
        id: "sage-hill",
        name: "Sage Hill",
        sha256: "2ac9f90ec4da88a9410b62cdf985acd8127e83126f8aed57807e24d1ba84a364",
        size_bytes: 131416,
    },
    Artwork {
        id: "lilac-hour",
        name: "Lilac Hour",
        sha256: "15e3643b027e17ffeb47de9df9935518b010e3123c745d389f6a07b44048ec8b",
        size_bytes: 56936,
    },
    Artwork {
        id: "rice-paper",
        name: "Rice Paper",
        sha256: "c6fd13efca5ed444714735019a77c38cd81697d7a02fcb163c879f6b540d4235",
        size_bytes: 92272,
    },
    Artwork {
        id: "gm-light",
        name: "Hillside Farm",
        sha256: "eba8a362ed0cfcf78960e0f7439560a09d0bb74fb5de650c3db6fb355c4fa62c",
        size_bytes: 378868,
    },
];

/// The background choices, in the order Settings shows them.
pub const BACKGROUNDS: &[(&str, &str)] = &[
    ("art", "Art"),
    ("live", "Animated"),
    ("transparent", "Glass"),
    ("solid", "Solid"),
];

/// The settings a background sets. A theme's own changes never name them, so switching the
/// background after a theme leaves its colours alone.
pub const BACKGROUND_KEYS: &[&str] = &[
    "windowArt",
    "windowArtLight",
    "windowArtDim",
    "windowArtBlur",
    "windowArtStyle",
    "windowArtMonochrome",
    "windowGlass",
    "windowGlassSource",
    "windowGlassLiveStyleDark",
    "windowGlassLiveStyleLight",
    "windowGlassLiveSpeed",
    "windowGlassLiveBrightness",
    "windowGlassSidebarOpacityDark",
    "windowGlassWorkAreaTintDark",
    "windowGlassSidebarOpacityLight",
    "windowGlassWorkAreaTintLight",
];

/// The tints the artwork shows through under Art, sidebar and work area (the art themes' own, 86
/// and 76 in dark mode; light artwork is pale, so light mode covers less of it), and the dimming
/// it starts with when the theme names none.
const ART_TINTS_DARK: [(&str, &str); 2] = [
    ("windowGlassSidebarOpacityDark", "86"),
    ("windowGlassWorkAreaTintDark", "76"),
];
const ART_TINTS_LIGHT: [(&str, &str); 2] = [
    ("windowGlassSidebarOpacityLight", "80"),
    ("windowGlassWorkAreaTintLight", "68"),
];
const ART_DIM_DARK: &str = "45";
const ART_DIM_LIGHT: &str = "12";

/// The glass tints keys of one appearance.
const TINT_KEYS_DARK: [&str; 2] = [
    "windowGlassSidebarOpacityDark",
    "windowGlassWorkAreaTintDark",
];
const TINT_KEYS_LIGHT: [&str; 2] = [
    "windowGlassSidebarOpacityLight",
    "windowGlassWorkAreaTintLight",
];

fn artwork(id: &str) -> Option<&'static str> {
    let id = if id == DEFAULT_LOOK_ID {
        crate::default_value("windowArt")
            .and_then(J::as_str)
            .filter(|art| *art != "none")
            .unwrap_or("inkstone")
    } else {
        id
    };
    artwork_by_id(id).map(|artwork| artwork.id)
}

fn number_text(number: f64) -> String {
    Json::Num(number).to_pretty_string()
}

/// A setting's catalog default for `platform`, written the way `ghostex theme set` takes it.
fn default_text(platform: Platform, key: &str) -> Option<String> {
    if let Some((appearance, role)) = key.split_once('.') {
        let roles = crate::default_value(crate::theme_roles::THEME_ROLES_SETTING)?;
        return Some(
            roles
                .get(appearance)
                .and_then(|roles| roles.get(role))
                .and_then(J::as_str)
                .unwrap_or("default")
                .to_string(),
        );
    }
    Some(
        match crate::availability::default_value_on(platform, key)? {
            J::Str(text) => text.to_string(),
            J::Bool(flag) => flag.to_string(),
            J::Num(number) => number_text(*number),
            _ => return None,
        },
    )
}

/// Ordered `key -> value` changes.
#[derive(Default, Clone)]
struct Changes(Vec<(String, String)>);

impl Changes {
    fn set(&mut self, key: &str, value: &str) {
        match self.0.iter_mut().find(|(name, _)| name == key) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.0.push((key.to_string(), value.to_string())),
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Every theme colour of `appearance` that is not set yet takes the clean fill
    /// (`CLEAN_THEME_FILLS`), or goes back to the theme's own where there is none, so a colour an
    /// earlier theme set never lingers.
    ///
    /// CDXC:Theming 2026-11-25 DECISION:
    /// User: "fix the color scheme for all the themes and make them look good ... clean and minimal", choosing "Clean pass, keep identity": every theme (Default, the art themes, the agent-made looks and the presets) takes the clean Default's borders, dividers, card, control, menu and chat box fills, hover and selected row for the colours it does not set itself, and keeps its own window colour, text, grey text, accent, links, status colours and terminal palette. Before, a colour a preset or look left unset was taken off (`default`), which fell back to the older built-in fills.
    /// CDXC:Theming 2026-11-25 WHY: the clean fills were the catalog's default `themeRoles` in PR 757, but the user kept their own default look (Polar Night's colours in `themeRoles`) when it was merged, so the fills have their own list here instead of following the default.
    fn fill_roles(&mut self, appearance: &str) {
        for role in THEME_ROLES {
            let key = format!("{appearance}.{}", role.id);
            if self.get(&key).is_none() {
                self.set(&key, clean_theme_fill(appearance, role.id));
            }
        }
    }

    fn json(&self) -> Json {
        Json::obj(
            self.0
                .iter()
                .map(|(key, value)| (key.clone(), Json::str(value.clone()))),
        )
    }
}

/// One theme as the list carries it.
struct Theme {
    id: String,
    name: String,
    label: Option<String>,
    kind: &'static str,
    /// Dark or light: the appearance its colours, artwork and tints are for.
    dark: bool,
    prompt: Option<String>,
    changes: Changes,
    /// Its artwork (`ARTWORKS`), when it has one.
    art: Option<&'static str>,
    /// The Live animation: style, speed and brightness.
    live: Option<(String, String, String)>,
    /// The art dimming and blur it shows its artwork with.
    art_look: Option<(String, String)>,
    /// How Art draws its artwork (`windowArtStyle`): the one it names, Picture when it names none.
    ///
    /// CDXC:Theming 2026-12-14 WHY: Orchid Dusk draws its artwork in Dither (CDXC:Theming 2026-12-14 in theme_gallery.rs), so every theme's Art sets the style, or a Dither left behind by Orchid Dusk would draw the next theme's artwork in dots.
    art_style: String,
    /// Whether Art draws it in Black and white (`windowArtMonochrome`). Set by every theme's Art
    /// for the same reason as the style.
    art_monochrome: bool,
    /// Its glass tints (sidebar, work area) for Live and Transparent; the shipped ones when it
    /// names none.
    tints: [String; 2],
    default_background: Option<&'static str>,
}

impl Theme {
    fn art_key(dark: bool) -> &'static str {
        if dark {
            "windowArt"
        } else {
            "windowArtLight"
        }
    }

    fn backgrounds(&self) -> Vec<&'static str> {
        BACKGROUNDS
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| match *id {
                "art" => self.art.is_some(),
                "live" => self.live.is_some(),
                _ => true,
            })
            .collect()
    }

    /// What `background` changes for this theme's own appearance.
    fn background_changes(&self, background: &str) -> Changes {
        let mut changes = Changes::default();
        let art_key = Self::art_key(self.dark);
        match background {
            "art" => {
                if let Some(artwork) = self.art {
                    changes.set(art_key, artwork);
                }
                if self.kind == "default" {
                    if let Some(light_art) = crate::default_value("windowArtLight")
                        .and_then(J::as_str)
                        .filter(|art| !art.is_empty())
                    {
                        changes.set("windowArtLight", light_art);
                    }
                }
                let (dim, blur) = self.art_look.clone().unwrap_or_else(|| {
                    let dim = if self.dark {
                        ART_DIM_DARK
                    } else {
                        ART_DIM_LIGHT
                    };
                    (dim.to_string(), "0".to_string())
                });
                changes.set("windowArtDim", &dim);
                changes.set("windowArtBlur", &blur);
                changes.set("windowArtStyle", &self.art_style);
                changes.set("windowArtMonochrome", &self.art_monochrome.to_string());
                // An art theme's tints are for its artwork; the agent-made looks' are for Live.
                if self.kind != "look" {
                    self.set_tints(&mut changes);
                } else {
                    let tints = if self.dark {
                        ART_TINTS_DARK
                    } else {
                        ART_TINTS_LIGHT
                    };
                    for (key, value) in tints {
                        changes.set(key, value);
                    }
                }
            }
            "live" => {
                self.set_tints(&mut changes);
                changes.set(art_key, "none");
                changes.set("windowGlass", "frosted");
                changes.set("windowGlassSource", "live");
                if let Some((style, speed, brightness)) = &self.live {
                    changes.set("windowGlassLiveStyleDark", style);
                    changes.set("windowGlassLiveSpeed", speed);
                    changes.set("windowGlassLiveBrightness", brightness);
                }
            }
            "transparent" => {
                self.set_tints(&mut changes);
                changes.set(art_key, "none");
                changes.set("windowGlass", "frosted");
                changes.set("windowGlassSource", "desktopAndWindows");
            }
            _ => {
                changes.set(art_key, "none");
                changes.set("windowGlass", "opaque");
            }
        }
        changes
    }

    fn set_tints(&self, changes: &mut Changes) {
        let keys = if self.dark {
            TINT_KEYS_DARK
        } else {
            TINT_KEYS_LIGHT
        };
        for (key, value) in keys.iter().zip(&self.tints) {
            changes.set(key, value);
        }
    }

    fn json(&self) -> Json {
        let mut fields: Vec<(String, Json)> = vec![
            ("id".into(), Json::str(&self.id)),
            ("name".into(), Json::str(&self.name)),
            ("kind".into(), Json::str(self.kind)),
            (
                "mode".into(),
                Json::str(if self.dark { "dark" } else { "light" }),
            ),
        ];
        if let Some(label) = &self.label {
            fields.push(("label".into(), Json::str(label)));
        }
        if self.kind == "art" {
            fields.push(("art".into(), Json::Bool(true)));
        }
        if let Some(prompt) = &self.prompt {
            fields.push(("prompt".into(), Json::str(prompt)));
        }
        fields.push(("changes".into(), self.changes.json()));
        let backgrounds = self.backgrounds();
        fields.push((
            "backgrounds".into(),
            Json::Arr(backgrounds.iter().map(|id| Json::str(*id)).collect()),
        ));
        fields.push((
            "defaultBackground".into(),
            self.default_background
                .filter(|background| backgrounds.contains(background))
                .map(Json::str)
                .unwrap_or(Json::Null),
        ));
        fields.push((
            "backgroundChanges".into(),
            Json::obj(
                backgrounds
                    .iter()
                    .map(|id| (*id, self.background_changes(id).json())),
            ),
        ));
        Json::Obj(fields)
    }
}

fn look_text(look: &J, key: &str) -> Option<String> {
    look.get(key).and_then(J::as_str).map(str::to_string)
}

/// An agent-made look or art theme from `THEME_GALLERY`, its background settings set apart. A
/// light theme (`mode: light`) sets light mode's colours, artwork and tints and switches the app
/// to Light; it has no Live animation.
fn gallery_theme(look: &J) -> Theme {
    let dark = look_text(look, "mode").as_deref() != Some("light");
    let appearance = if dark { "dark" } else { "light" };
    let mut changes = Changes::default();
    let mut all = Changes::default();
    for (key, value) in look.get("changes").map(J::entries).unwrap_or_default() {
        let value = value.as_str().unwrap_or_default();
        all.set(key, value);
        if !BACKGROUND_KEYS.contains(key) {
            changes.set(key, value);
        }
    }
    if !dark && changes.get("sidebarTheme").is_none() {
        changes.set("sidebarTheme", "plain-light");
    }
    changes.fill_roles(appearance);
    let id = look_text(look, "id").unwrap_or_default();
    // Its own artwork is the one it names, else the one with its id.
    let art = all
        .get(Theme::art_key(dark))
        .and_then(artwork)
        .or_else(|| artwork(&id));
    let is_art_theme = look.get("art").and_then(|art| match art {
        J::Bool(flag) => Some(*flag),
        _ => None,
    }) == Some(true);
    let live = all
        .get("windowGlassLiveStyleDark")
        .filter(|_| dark)
        .map(|style| {
            (
                style.to_string(),
                all.get("windowGlassLiveSpeed").unwrap_or("1").to_string(),
                all.get("windowGlassLiveBrightness")
                    .unwrap_or("80")
                    .to_string(),
            )
        });
    let tint_keys = if dark {
        TINT_KEYS_DARK
    } else {
        TINT_KEYS_LIGHT
    };
    Theme {
        id,
        name: look_text(look, "name").unwrap_or_default(),
        label: look_text(look, "label"),
        kind: if is_art_theme { "art" } else { "look" },
        dark,
        prompt: look_text(look, "prompt"),
        art_look: art.map(|_| {
            (
                all.get("windowArtDim")
                    .unwrap_or(if dark { ART_DIM_DARK } else { ART_DIM_LIGHT })
                    .to_string(),
                all.get("windowArtBlur").unwrap_or("0").to_string(),
            )
        }),
        art_style: all.get("windowArtStyle").unwrap_or("picture").to_string(),
        art_monochrome: all.get("windowArtMonochrome") == Some("true"),
        tints: tint_keys.map(|key| {
            all.get(key)
                .map(str::to_string)
                .unwrap_or_else(|| default_text(Platform::current(), key).unwrap_or_default())
        }),
        art,
        live,
        changes,
        default_background: Some(if art.is_some() { "art" } else { "live" }),
    }
}

/// Default: every key a dark look sets back to `platform`'s shipped value, its Live animation the
/// shipped one, and its background the shipped one (Live, or Solid where transparency is off out
/// of the box).
fn default_theme(platform: Platform) -> Theme {
    let mut keys: Vec<&'static str> = Vec::new();
    for look in THEME_GALLERY.as_array() {
        if look.get("mode").and_then(J::as_str) == Some("light") {
            continue;
        }
        for (key, _) in look.get("changes").map(J::entries).unwrap_or_default() {
            if !keys.contains(key) && !BACKGROUND_KEYS.contains(key) {
                keys.push(key);
            }
        }
    }
    let mut changes = Changes::default();
    for key in keys {
        if let Some(value) = default_text(platform, key) {
            changes.set(key, &value);
        }
    }
    // Default puts back the shipped theme colours themselves (Aurora Fjord's borders and fills
    // too), not the clean fills the other looks take (CDXC:Theming 2026-11-25 WHY on
    // `fill_roles`).
    for role in THEME_ROLES {
        let key = format!("dark.{}", role.id);
        if changes.get(&key).is_none() {
            if let Some(value) = default_text(platform, &key) {
                changes.set(&key, &value);
            }
        }
    }
    let shipped = |key: &str| default_text(platform, key).unwrap_or_default();
    let solid = shipped("windowGlass") == "opaque";
    let art = artwork(DEFAULT_LOOK_ID);
    let has_default_art = artwork_by_id(&shipped("windowArt")).is_some();
    Theme {
        id: DEFAULT_LOOK_ID.into(),
        name: DEFAULT_LOOK_NAME.into(),
        label: None,
        kind: "default",
        dark: true,
        prompt: Some(
            "Put Ghostex's own look back: its default colours, artwork, glass and Animated background.".into(),
        ),
        live: Some((
            shipped("windowGlassLiveStyleDark"),
            shipped("windowGlassLiveSpeed"),
            shipped("windowGlassLiveBrightness"),
        )),
        art_look: has_default_art.then(|| (shipped("windowArtDim"), shipped("windowArtBlur"))),
        art_style: shipped("windowArtStyle"),
        art_monochrome: shipped("windowArtMonochrome") == "true",
        tints: TINT_KEYS_DARK.map(|key| shipped(key)),
        art,
        changes,
        default_background: Some(if has_default_art {
            "art"
        } else if solid {
            "solid"
        } else {
            "live"
        }),
    }
}

/// Every theme in the order Settings shows them: Default, the art themes (dark, then light),
/// then the agent-made looks.
pub fn theme_gallery(platform: Platform) -> Json {
    let mut themes = vec![default_theme(platform)];
    themes.extend(THEME_GALLERY.as_array().iter().map(gallery_theme));
    Json::Arr(themes.iter().map(Theme::json).collect())
}
