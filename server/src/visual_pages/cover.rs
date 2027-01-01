//! The cover of a Live page read outside the app: the reader's artwork behind the title, fading
//! into a page in the artwork's own colour.
//!
//! CDXC:LivePages 2027-01-01 DECISION:
//! User, of the fixed grey behind a shared page: "the one that appears when i share the app with people it's pretty bad". They picked "Cover on top" (Q4176) from four drawn looks, and asked that the picture shows at the top in light mode too ("it's not showing image t the top almost pls fix that"), so each artwork is cut around its own subject (`focus`).
//! It goes on every copy that leaves the app: a shared link, its copy online, an exported file and a page opened in a browser. The app and the phone hand the page their own picture (`data-gx-glass`) and never get a cover. Pages without the v2 marker, slide decks and Ghostex Apps keep their own background.
//! A picture of the user's own (Your image, a wallpaper) never goes along, so a private photo is not shared by accident: such a page gets Ghostex's default artwork.
//! SEE-ALSO: server/src/visual_pages/theme.rs (the grey backdrop this replaces), server/src/theme/art.rs (the artworks).

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{mpsc, Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_settings_catalog::artwork_by_id;
use serde_json::{Map, Value};

use crate::{paths::GxserverPaths, theme};

/// What a dark and a light page get when the theme names no artwork of Ghostex's.
const DEFAULT_DARK: &str = "polar-night";
const DEFAULT_LIGHT: &str = "gm-light";

/// The cover picture, in pixels: as wide as a laptop's browser, and the part of it that shows.
const WIDTH: u32 = 1400;
const HEIGHT: u32 = 490;

/// How long a copy that is made once waits for an artwork that is not on this computer yet.
pub(super) const COPY_WAITS: Duration = Duration::from_secs(15);

/// The artworks a page gets, each only once it is on this computer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Cover {
    dark: Option<&'static str>,
    light: Option<&'static str>,
}

/// Who reads the page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reader {
    /// A browser at the page's own address. A page inside another page has that one's background.
    Browser,
    /// Someone with a copy: a shared link, its copy online (which lies in a frame) or a file.
    Copy,
}

/// The covers of the artworks in the theme's settings. One that is not here yet is downloaded in
/// the background, and waited for at most `wait`.
pub(super) fn cover(paths: &GxserverPaths, wait: Duration) -> Cover {
    let settings = match crate::held_settings::read_with_held(paths) {
        Ok(settings) => settings,
        Err(_) => crate::shared_settings_file::read_shared_settings(paths),
    };
    let settings = match settings {
        Some(Value::Object(settings)) => settings,
        _ => Map::new(),
    };
    let (dark, light) = artworks(&settings);
    // Both are asked for before either is waited for.
    let dark = Fetched::of(dark);
    let light = Fetched::of(light);
    let until = Instant::now() + wait;
    Cover {
        dark: dark.here(until),
        light: light.here(until),
    }
}

/// The dark and the light artwork of Ghostex's own that `settings` name, never a picture of the
/// user's.
fn artworks(settings: &Map<String, Value>) -> (&'static str, &'static str) {
    let chosen = |key: &str, default: &'static str| {
        theme::current_setting(settings, key)
            .as_str()
            .and_then(artwork_by_id)
            .map_or(default, |artwork| artwork.id)
    };
    (
        chosen("windowArt", DEFAULT_DARK),
        chosen("windowArtLight", DEFAULT_LIGHT),
    )
}

/// An artwork, and what tells that its download ended when it is not on this computer.
struct Fetched {
    id: &'static str,
    ends: Option<mpsc::Receiver<bool>>,
}

impl Fetched {
    fn of(id: &'static str) -> Self {
        if artwork_by_id(id).is_some_and(theme::art::is_downloaded) {
            return Self { id, ends: None };
        }
        let (ended, ends) = mpsc::channel();
        // No test goes to the network.
        if !cfg!(test) {
            fetch(id, ended);
        }
        Self {
            id,
            ends: Some(ends),
        }
    }

    fn here(self, until: Instant) -> Option<&'static str> {
        let here = match self.ends {
            None => true,
            Some(ends) => ends
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap_or(false),
        };
        here.then_some(self.id)
    }
}

/// Downloads artwork `id` on a thread of its own, once however many pages ask, and tells `ended`.
fn fetch(id: &'static str, ended: mpsc::Sender<bool>) {
    static FETCHING: Mutex<Vec<(&'static str, mpsc::Sender<bool>)>> = Mutex::new(Vec::new());
    let lock = || FETCHING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut fetching = lock();
    let runs = fetching.iter().any(|(other, _)| *other == id);
    fetching.push((id, ended));
    drop(fetching);
    if runs {
        return;
    }
    std::thread::spawn(move || {
        let here = theme::art::ensure_artwork(id).is_ok();
        lock().retain(|(other, ended)| {
            let asked = *other == id;
            if asked {
                let _ = ended.send(here);
            }
            !asked
        });
    });
}

/// An artwork's cover picture as a data address, and its average colour.
struct Picture {
    address: String,
    colour: [u8; 3],
}

fn picture(id: &'static str) -> Option<Arc<Picture>> {
    static MADE: Mutex<Option<HashMap<&'static str, Arc<Picture>>>> = Mutex::new(None);
    let lock = || MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(made) = lock().as_ref().and_then(|made| made.get(id)) {
        return Some(Arc::clone(made));
    }
    let bytes = std::fs::read(theme::art::kept_path(artwork_by_id(id)?)).ok()?;
    let whole = image::load_from_memory(&bytes).ok()?.to_rgb8();
    let height = (whole.height() * WIDTH / whole.width().max(1)).max(HEIGHT);
    let whole =
        image::imageops::resize(&whole, WIDTH, height, image::imageops::FilterType::Triangle);
    // The subject stands in the upper half of the cut, above where the picture fades.
    let wanted = height * u32::from(focus(id).1) / 100;
    let top = wanted.saturating_sub(HEIGHT / 2).min(height - HEIGHT);
    let cut = image::imageops::crop_imm(&whole, 0, top, WIDTH, HEIGHT).to_image();
    let mut jpeg = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 74)
        .encode_image(&cut)
        .ok()?;
    let average = image::imageops::thumbnail(&whole, 1, 1);
    let made = Arc::new(Picture {
        address: format!(
            "data:image/jpeg;base64,{}",
            STANDARD.encode(jpeg.into_inner())
        ),
        colour: average.get_pixel(0, 0).0,
    });
    lock()
        .get_or_insert_with(HashMap::new)
        .insert(id, Arc::clone(&made));
    Some(made)
}

/// Where an artwork's subject lies, in percent from its left and its top: what a narrow browser
/// keeps in sight, and the height the cover is cut around.
fn focus(id: &str) -> (u8, u8) {
    match id {
        "moonwater" => (40, 26),
        "polar-night" => (40, 35),
        "polar-floe" => (50, 72),
        "glasshouse" => (92, 62),
        "red-earth" => (70, 50),
        "deep-current" => (50, 35),
        "night-garden" => (30, 45),
        "nocturne-canyon" => (30, 38),
        "inkstone" => (70, 35),
        "firefly-forest" => (40, 50),
        "ember-forge" => (70, 45),
        "synthwave-84" => (35, 45),
        "orchid-dusk" => (35, 38),
        "morning-tide" => (30, 69),
        "sage-hill" => (15, 72),
        "lilac-hour" => (50, 62),
        "rice-paper" => (85, 35),
        "gm-light" => (78, 50),
        _ => (50, 45),
    }
}

/// The page's colour under the cover: the artwork's own hue, nearly black or nearly white.
fn page_colour([r, g, b]: [u8; 3], light: bool) -> String {
    let [r, g, b] = [r, g, b].map(|part| f32::from(part) / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (sum, range) = (most + least, most - least);
    let lightness: f32 = if light { 0.968 } else { 0.045 };
    let saturation = if range <= f32::EPSILON {
        0.0
    } else {
        (range / if sum <= 1.0 { sum } else { 2.0 - sum }).min(0.45)
    };
    let reach = saturation * lightness.min(1.0 - lightness);
    let part = |value: f32| {
        let place = if range <= f32::EPSILON {
            0.0
        } else {
            (value - least) / range * 2.0 - 1.0
        };
        ((lightness + reach * place) * 255.0).round() as u8
    };
    format!("#{:02x}{:02x}{:02x}", part(r), part(g), part(b))
}

fn is_bright([r, g, b]: [u8; 3]) -> bool {
    u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 128_000
}

/// A page that shows its cover.
const PAGE: &str = "html[data-gx-cover]:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-floating],[data-gx-app],[data-gx-thumbnail],[data-gx-glass],[data-gx-read-paint])";

/// `html` with its `cover`, for `reader`.
pub(super) fn with_cover(html: String, cover: Cover, reader: Reader) -> String {
    let mut looks = String::new();
    for (theme, id, muted) in [
        ("dark", cover.dark, "#9da3ac"),
        ("light", cover.light, "#62626b"),
    ] {
        let Some((id, picture)) = id.and_then(|id| Some((id, picture(id)?))) else {
            continue;
        };
        let colour = page_colour(picture.colour, theme == "light");
        let (left, _) = focus(id);
        let address = &picture.address;
        // A bright artwork on a dark page, or a dark one on a light page, ends above the title:
        // the small text there has the picture's own shade.
        let fade = if is_bright(picture.colour) == (theme == "light") {
            ""
        } else {
            "--gx-cover-fade:linear-gradient(#000 22%,rgba(0,0,0,.3) 36%,rgba(0,0,0,.08) 46%,transparent 62%);"
        };
        let this = format!("{PAGE}[data-gx-theme={theme}]");
        looks.push_str(&format!(
            "{this}{{--gx-backdrop:none;--gx-backdrop-top:{colour};--background:{colour};--gx-bg:{colour};--gx-muted:{muted};{fade}box-sizing:border-box;padding-top:calc(var(--gx-cover-height)*.4)}}\
{this}::before{{content:\"\";position:absolute;z-index:-1;top:0;left:0;right:0;height:var(--gx-cover-height);pointer-events:none;background:url({address}) {left}% 50%/cover no-repeat;\
-webkit-mask-image:var(--gx-cover-fade);mask-image:var(--gx-cover-fade)}}\
{this}[data-gx-bar=top] body>.gx-send{{background:none!important}}\
{this}[data-gx-bar=top]:not([data-gx-scrolled]) body>.gx-send>.gx-send-count{{background:color-mix(in srgb,{colour} 78%,transparent)}}\
{this}[data-gx-bar=top][data-gx-scrolled] body>.gx-send{{background:color-mix(in srgb,{colour} 62%,transparent)!important;-webkit-backdrop-filter:blur(16px);backdrop-filter:blur(16px)}}"
        ));
    }
    if looks.is_empty() {
        return html;
    }
    let when = match reader {
        Reader::Browser => "if(top===self)",
        Reader::Copy => "",
    };
    super::serve::in_head(
        html,
        &format!(
            "<script>{when}document.documentElement.setAttribute(\"data-gx-cover\",\"\")</script>\
<style>@media screen{{html[data-gx-cover]{{--gx-cover-height:clamp(270px,30vw,430px);--gx-cover-fade:linear-gradient(#000 38%,rgba(0,0,0,.42) 54%,rgba(0,0,0,.14) 72%,transparent 96%)}}{looks}}}</style>"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artworks_of(settings: Value) -> (&'static str, &'static str) {
        artworks(settings.as_object().expect("settings"))
    }

    #[test]
    fn a_picture_of_the_users_own_never_goes_along() {
        let own = serde_json::json!({
            "windowArt": "yourImage", "windowArtImage": "/home/me/family.jpg",
            "windowArtLight": "yourImage", "windowArtLightImage": "/home/me/family.jpg",
        });
        assert_eq!(artworks_of(own), (DEFAULT_DARK, DEFAULT_LIGHT));
        let chosen = serde_json::json!({ "windowArt": "moonwater", "windowArtLight": "sage-hill" });
        assert_eq!(artworks_of(chosen), ("moonwater", "sage-hill"));
    }

    #[test]
    fn a_page_without_an_artwork_at_hand_stays_as_it_is() {
        let html = "<html><head></head><body>Hello</body></html>".to_string();
        let none = Cover {
            dark: None,
            light: None,
        };
        assert_eq!(with_cover(html.clone(), none, Reader::Copy), html);
    }

    #[test]
    fn the_page_takes_the_artworks_own_hue() {
        assert_eq!(page_colour([128, 128, 128], false), "#0b0b0b");
        assert_eq!(page_colour([128, 128, 128], true), "#f7f7f7");
        let [r, b] = [1..3, 5..7].map(|part| {
            u8::from_str_radix(&page_colour([20, 40, 90], false)[part], 16).expect("hex")
        });
        assert!(b > r, "a blue artwork gives a blue page");
    }
}
