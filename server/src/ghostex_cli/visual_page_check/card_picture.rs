//! The picture on a Live page's chat card, taken in the page check's browser: the top of the page
//! at the card's size, in both themes. gxserver asks for it (visual_pages/picture_maker.rs).

use std::time::Instant;

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Value};

use super::{browser::Browser, gate::Gate, limits, ScratchDir, LOAD_TIMEOUT, PROBE};
use crate::ghostex_cli::rpc::{CliError, CliResult};

/// The page's CSS width and height in the picture, and the scale that makes it 1600×1000, as the
/// desktop app takes it (`CAPTURE_VIEWPORT` and `PICTURE` in
/// apps/desktop/src/app/visual_page_thumbnails.rs).
const VIEWPORT: (u32, u32) = (1200, 750);
const SCALE: f64 = 4.0 / 3.0;

/// Marks the page as being pictured (no Ghostex backdrop, less room at the top), waits for its
/// fonts, and answers whether its canvas is see-through and whether it has both themes. The desktop
/// app's `PREPARE_THUMBNAIL_SCRIPT` does the same.
const PREPARE: &str = r#"(async () => {
  const d = document.documentElement;
  d.setAttribute('data-gx-thumbnail', '');
  await Promise.race([document.fonts ? document.fonts.ready : 0, new Promise((done) => setTimeout(done, 3000))]);
  await new Promise((done) => setTimeout(done, 60));
  const clear = (el) => {
    if (!el) return true;
    const cs = getComputedStyle(el);
    if (cs.backgroundImage && cs.backgroundImage !== 'none') return false;
    const m = (cs.backgroundColor || '').match(/[\d.]+/g);
    return !m || (m.length > 3 && parseFloat(m[3]) < 0.05);
  };
  return { transparent: clear(d) && clear(document.body), oneTheme: d.getAttribute('data-gx-theme-from') === 'page' };
})()"#;

const SHOW_LIGHT: &str = r#"(async () => {
  document.documentElement.setAttribute('data-gx-theme', 'light');
  await new Promise((done) => setTimeout(done, 120));
  return true;
})()"#;

/// A page's pictures as PNG files.
pub(crate) struct CardPictures {
    /// The page has no background of its own, so the card shows through it.
    pub(crate) transparent: bool,
    pub(crate) dark: Vec<u8>,
    /// `None` for a page that keeps one look in both themes.
    pub(crate) light: Option<Vec<u8>>,
}

/// Whether this computer can take card pictures in gxserver: it has a browser, and drives it over a
/// pipe (browser.rs says why gxserver never does on native Windows).
pub(crate) fn can_picture_cards() -> bool {
    !cfg!(windows) && super::chrome_binary().is_some()
}

/// Opens `html` once and pictures its top. `None` when page checks have all the browsers this
/// computer runs at once, which says nothing about the page.
pub(crate) fn card_pictures(html: &str) -> CliResult<Option<CardPictures>> {
    let chrome = super::chrome_binary()
        .ok_or_else(|| CliError::Other("No browser to picture the page with.".to_string()))?;
    let Ok(_turn) = limits::Turn::take() else {
        return Ok(None);
    };
    let scratch = ScratchDir::new()?;
    let gate = Gate::open(html)?;
    let mut browser = Browser::start(
        &chrome,
        &scratch.path().join("profile"),
        &gate,
        Instant::now() + limits::RUN_TIME_LIMIT,
    )?;
    browser.call(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": VIEWPORT.0,
            "height": VIEWPORT.1,
            "deviceScaleFactor": SCALE,
            "mobile": false,
        }),
    )?;
    browser.call(
        "Page.navigate",
        json!({ "url": format!("{}#gx-theme=dark", gate.page_url()) }),
    )?;
    let deadline = Instant::now() + LOAD_TIMEOUT;
    while evaluate(&mut browser, PROBE)?["page"] != true {
        if Instant::now() >= deadline {
            return Err(CliError::Other(
                "The page did not finish loading.".to_string(),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let look = evaluate(&mut browser, PREPARE)?;
    let transparent = look["transparent"] == true;
    if transparent {
        browser.call(
            "Emulation.setDefaultBackgroundColorOverride",
            json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }),
        )?;
    }
    let dark = picture(&mut browser)?;
    let light = if look["oneTheme"] == true {
        None
    } else {
        evaluate(&mut browser, SHOW_LIGHT)?;
        Some(picture(&mut browser)?)
    };
    Ok(Some(CardPictures {
        transparent,
        dark,
        light,
    }))
}

fn evaluate(browser: &mut Browser, expression: &str) -> CliResult<Value> {
    let answer = browser.call(
        "Runtime.evaluate",
        json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
    )?;
    Ok(answer
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null))
}

fn picture(browser: &mut Browser) -> CliResult<Vec<u8>> {
    let shot = browser.call("Page.captureScreenshot", json!({ "format": "png" }))?;
    BASE64_STANDARD
        .decode(shot["data"].as_str().unwrap_or_default())
        .map_err(|error| CliError::Other(format!("The picture could not be read: {error}")))
}
