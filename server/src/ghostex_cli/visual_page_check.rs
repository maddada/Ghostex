//! `ghostex visual check <page.html>`: opens a page the way `ghostex show` would publish it in a
//! headless Chrome at a phone's width, a large phone's or tablet's, a foldable's and a computer's,
//! and again with large text, saves a screenshot of each and says what does not fit, so an agent
//! sees its page on a phone before the user does. `ghostex show` runs the narrow half (no
//! screenshots) after publishing and prints what it found.
//!
//! CDXC:SessionChat 2026-10-28 WHY:
//! The page kit (server/src/visual_pages/fit.rs) fits a too-wide page to the phone, but a page that needs fitting still reads worse than one written for a phone: a stacked comparison loses its side-by-side, a scrolled mockup hides its right half. The check reports what the kit had to fit (`window.__ghostexFit`) and anything still past the screen's edge, so the agent fixes its CSS before sending. Chrome is driven over the DevTools protocol because a headless Chrome window cannot be narrower than 500px, and the phone's width only comes from device emulation.
//! CDXC:SessionChat 2026-11-15 DECISION:
//! User, with a screenshot of a page on their Android foldable (two option cards side by side where they did not fit, mockups cut at their card's edge, stat boxes drawn over each other, the answered pill over a card): "Please also make sure inline htmls don't look like this where stuff is over flowing and overlapping." That page had passed the check at 390 and 1280px, but the foldable's screen is about 750 to 900 CSS px with large text, a width neither run saw. So the check now opens every page at 360, 600, 900 and 1280px and again at 360 and 900px with text at 130% (Android's font size setting scales text, not boxes), and inspects the page itself rather than only what the kit fitted: a box whose own content spills past its edge or is cut off by `overflow:hidden` without an ellipsis, content a sideways scroller cannot scroll back to, text drawn over other text, and fixed boxes over text. (2026-11-15: the answered pill shows always, the user's "Always show", so it is checked only with the page scrolled to its end, where it must cover no text or control.) Each problem names its CSS selector and the width it showed at.
//! SEE-ALSO: server/src/visual_pages/fit.rs (`window.__ghostexFit`), server/src/visual_pages/kit.rs (the safe layout defaults), server/src/ghostex_cli/visual_guide.md (tells agents to run the check).

mod browser;
mod card_picture;
mod gate;
mod limits;
#[cfg(unix)]
mod link_pipe;
#[cfg(windows)]
mod link_port;
mod request;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Value};

pub(crate) use self::card_picture::{can_picture_cards, card_pictures};
pub(crate) use self::request::{
    handle_check_visual_page_http, CHECK_VISUAL_PAGE_BODY_LIMIT_BYTES, CHECK_VISUAL_PAGE_ENDPOINT,
};
use self::{browser::Browser, gate::Gate};
use crate::ghostex_cli::{
    args::Flags,
    rpc::{CliError, CliResult},
};
#[cfg(test)]
use crate::visual_pages::prepare_page;

/// The narrowest phone width pages are checked at: small Android phones, the bottom of the 360–430px
/// range phones have.
pub(crate) const PHONE_WIDTH: u32 = 360;
/// A large phone held sideways, a small tablet, or the Ghostex window narrowed on a computer.
pub(crate) const SMALL_TABLET_WIDTH: u32 = 600;
/// A foldable phone opened, or a tablet: wide enough for two columns that may not fit.
pub(crate) const FOLDABLE_WIDTH: u32 = 900;
pub(crate) const DESKTOP_WIDTH: u32 = 1280;
/// Android's large font size setting (and iOS's larger text) scales text, not boxes; 130% is a
/// common large setting.
pub(crate) const LARGE_TEXT_SCALE: f64 = 1.3;
/// What `ghostex visual check page.html` and `ghostex show` open a page at: each width at the
/// normal text size, then the phone and the foldable with large text.
pub(crate) const DEFAULT_CHECKS: [(u32, f64); 6] = [
    (PHONE_WIDTH, 1.0),
    (SMALL_TABLET_WIDTH, 1.0),
    (FOLDABLE_WIDTH, 1.0),
    (DESKTOP_WIDTH, 1.0),
    (PHONE_WIDTH, LARGE_TEXT_SCALE),
    (FOLDABLE_WIDTH, LARGE_TEXT_SCALE),
];
/// Widths at or below this are emulated as a phone or tablet (meta viewport, touch, a dense screen).
const MOBILE_MAX_WIDTH: u32 = 1024;
/// The tallest single screenshot, in CSS pixels: a longer page is saved in parts of this height
/// (`page-360.png`, `page-360-part2.png`, …), each under Chrome's largest picture at a phone's
/// double-density screen.
const SCREENSHOT_PART_HEIGHT: f64 = 6000.0;
/// The most of a page screenshotted, in CSS pixels; anything longer is cut there.
const SCREENSHOT_MAX_HEIGHT: f64 = 48000.0;
/// The most PNG bytes kept of one size's screenshot; a longer page is cut there. An answer from
/// gxserver holds at least one size (request.rs `ANSWER_MAX_BYTES`).
const SCREENSHOT_MAX_BYTES: usize = 18 * 1024 * 1024;
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
const SCRATCH_PREFIX: &str = "ghostex-page-check-";
const OWNER_PID_FILE: &str = "owner.pid";
const STALE_SCRATCH_AGE: Duration = Duration::from_secs(10 * 60);

/// Whether `ghostex visual check` was given a page rather than a block's JSON.
pub fn is_page_file(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

pub(crate) struct PageCheck {
    pub(crate) width: u32,
    /// How much larger than the page's own sizes text is drawn (1.0 as written).
    pub(crate) text_scale: f64,
    pub(crate) light: bool,
    pub(crate) screenshot: Option<PathBuf>,
    /// A named screen of the page's working example (`<gx-example screens>`), opened through
    /// `ghostex.example.show` before the page is inspected.
    pub(crate) screen: Option<String>,
}

/// What one width showed: the kit's fit report, what the page itself got wrong, and its size.
pub(crate) struct PageCheckResult {
    pub(crate) width: u32,
    pub(crate) screen: Option<String>,
    pub(crate) text_scale: f64,
    pub(crate) report: Value,
    /// The page's screenshot, top to bottom: one file, or several parts for a long page.
    pub(crate) screenshots: Vec<PathBuf>,
}

/// "Phone, 360px wide", "Foldable or tablet, 900px wide, text at 130%".
pub(crate) fn screen_label(width: u32, text_scale: f64) -> String {
    let kind = if width <= 480 {
        "Phone"
    } else if width <= 700 {
        "Large phone or small tablet"
    } else if width <= MOBILE_MAX_WIDTH {
        "Foldable or tablet"
    } else {
        "Computer"
    };
    let text = if is_large_text(text_scale) {
        format!(", text at {:.0}%", text_scale * 100.0)
    } else {
        String::new()
    };
    format!("{kind}, {width}px wide{text}")
}

fn is_large_text(text_scale: f64) -> bool {
    (text_scale - 1.0).abs() > 0.001
}

/// `ghostex visual check <page.html> [--width N] [--text-scale P] [--light] [--screens] [--out file.png]`.
/// Ends with an error when anything overflows or overlaps, so a script can rely on it.
pub fn check_page_command(
    file: &str,
    width: Option<u32>,
    text_scale: Option<f64>,
    light: bool,
    out: Option<PathBuf>,
    screens: bool,
    approved_folder: Option<&str>,
) -> CliResult<()> {
    let path = absolute(file);
    let runs: Vec<(u32, f64)> = match (width, text_scale) {
        (Some(width), scale) => vec![(width, scale.unwrap_or(1.0))],
        (None, Some(scale)) => [
            PHONE_WIDTH,
            SMALL_TABLET_WIDTH,
            FOLDABLE_WIDTH,
            DESKTOP_WIDTH,
        ]
        .into_iter()
        .map(|width| (width, scale))
        .collect(),
        (None, None) => DEFAULT_CHECKS.to_vec(),
    };
    let source = super::named_files::read_to_string(&path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    // First, since every other finding would be about both copies.
    if let Some(refusal) = crate::visual_pages::doubled_page_refusal(&source) {
        return Err(CliError::Other(refusal));
    }
    let base_dir = path.parent().unwrap_or(Path::new("/"));
    let named_screens = if screens {
        let names = example_screens(&source);
        if names.is_empty() {
            return Err(CliError::Other(
                "--screens checks the named screens of a working example, and this page has none: add `<gx-example screens=\"First, Second\">` around the example (or `\"screens\"` in a `ghostex visual build` example)."
                    .to_string(),
            ));
        }
        names
    } else {
        Vec::new()
    };
    let several = runs.len() > 1 || !named_screens.is_empty();
    let mut checks = Vec::new();
    for screen in std::iter::once(None).chain(named_screens.iter().map(Some)) {
        for &(width, text_scale) in &runs {
            let shot = screenshot_path(&path, out.as_deref(), width, text_scale, several);
            checks.push(PageCheck {
                width,
                text_scale,
                light,
                screenshot: Some(match screen {
                    Some(name) => with_screen(&shot, name),
                    None => shot,
                }),
                screen: screen.cloned(),
            });
        }
    }
    // Prepared once (its videos are converted and downloaded here), then opened once per width.
    let prepared = match crate::visual_pages::prepare_page(&source, base_dir) {
        Ok(prepared) => prepared,
        Err(error) => {
            for line in crate::visual_pages::size_report(&source, base_dir, None).lines() {
                println!("{line}");
            }
            return Err(CliError::Other(error));
        }
    };
    let title_refusal = prepared
        .title
        .as_deref()
        .and_then(crate::visual_pages::generic_title_refusal);
    let placement_refusal = crate::visual_pages::question_placement_refusal(&source);
    let results =
        request::check_from_cli(&prepared.html, &checks, &Flags::default(), approved_folder)?;
    let mut broken = 0;
    for result in &results {
        let shot = if result.screenshots.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                result
                    .screenshots
                    .iter()
                    .map(|shot| shot.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let screen = result
            .screen
            .as_ref()
            .map(|name| format!(", screen \"{name}\""))
            .unwrap_or_default();
        println!(
            "{} ({} theme{screen}){shot}",
            screen_label(result.width, result.text_scale),
            if light { "light" } else { "dark" }
        );
        if result.screen.is_some()
            && result.report.get("screenShown").and_then(Value::as_bool) == Some(false)
        {
            println!(
                "  - Nothing answered this screen: the page's script needs `ghostex.example.onScreen(name => …)` to open it."
            );
            broken += 1;
        }
        let problems = problem_findings(&result.report);
        let findings = page_findings(result.width, &result.report);
        let notes = kit_notes(&result.report);
        if problems.is_empty() && findings.is_empty() {
            println!("  Fits: nothing overflows or overlaps, and the kit had nothing to fix.");
        }
        if !problems.is_empty() || !overflow_findings(result.width, &result.report).is_empty() {
            broken += 1;
        }
        for finding in problems.iter().chain(findings.iter()).chain(notes.iter()) {
            println!("  - {finding}");
        }
    }
    // The Pick buttons do not depend on the width, so they are said once.
    let mut repeated = 0;
    let mut cards = 0;
    let mut unpicked = 0;
    if let Some(result) = results.first() {
        let picks = pick_findings(&result.report);
        unpicked = picks.len();
        if !picks.is_empty() {
            println!("Pick buttons:");
            for finding in picks {
                println!("  - {finding}");
            }
        }
        let unpickable = card_findings(&result.report);
        cards = unpickable.len();
        if !unpickable.is_empty() {
            println!("Nothing to pick:");
            for finding in unpickable {
                println!("  - {finding}");
            }
        }
        let lists = repeated_findings(&result.report);
        repeated = lists.len();
        if !lists.is_empty() {
            println!("Repeated lists:");
            for finding in lists {
                println!("  - {finding}");
            }
        }
    }
    let mixed = super::visual_choice_mix::page_warnings(&path);
    if !mixed.is_empty() {
        println!("Choices:");
        for warning in mixed {
            println!("  - {warning}");
        }
    }
    let videos = super::show::video_lines(&prepared.media);
    let media = super::visual_page_media::media_warnings(&prepared.html);
    if !videos.is_empty() || !media.is_empty() {
        println!("Video and audio:");
        for line in videos.iter().chain(&media) {
            println!("  - {line}");
        }
    }
    let fill = super::visual_page_fill::findings_across(&results);
    if !fill.is_empty() {
        println!("Page colour:");
        for warning in fill {
            println!("  - {warning}");
        }
    }
    let adrift = adrift_findings(&results);
    if !adrift.is_empty() {
        println!("Out of line:");
        for warning in adrift {
            println!("  - {warning}");
        }
    }
    let overlap_hints = overlap_hint_findings(&results);
    if !overlap_hints.is_empty() {
        println!("Covered text (hint):");
        for hint in overlap_hints {
            println!("  - {hint}");
        }
    }
    if results
        .first()
        .is_some_and(|result| auto_column(&result.report))
    {
        println!(
            "Layout: no <gx-page> or <gx-questions>; Ghostex gave this page its 720px column automatically (wrap the page in <gx-page> or <gx-questions> next time)."
        );
    }
    if let Some(refusal) = &title_refusal {
        println!("Title:\n  - {refusal}");
    }
    if let Some(refusal) = &placement_refusal {
        println!("Question placement:\n  - {refusal}");
    }
    for line in
        crate::visual_pages::size_report(&source, base_dir, Some(prepared.html.len())).lines()
    {
        println!("{line}");
    }
    println!("Look at each screenshot before sending the page.");
    if let Some(refusal) = title_refusal {
        return Err(CliError::Other(refusal));
    }
    if let Some(refusal) = placement_refusal {
        return Err(CliError::Other(refusal));
    }
    if cards > 0 {
        return Err(CliError::Other(format!(
            "{cards} question{} or option card{} on this page cannot be picked; fix what is listed under \"Nothing to pick\" and check again.",
            if cards == 1 { "" } else { "s" },
            if cards == 1 { "" } else { "s" },
        )));
    }
    if unpicked > 0 {
        return Err(CliError::Other(format!(
            "{unpicked} question{} {} under pictures with no Pick button; fix what is listed under \"Pick buttons\" (or build the page with `ghostex visual build`) and check again.",
            if unpicked == 1 { "" } else { "s" },
            if unpicked == 1 { "sits" } else { "sit" },
        )));
    }
    if repeated > 0 {
        return Err(CliError::Other(format!(
            "{repeated} question{} {} the items listed above {}; put the picks on the rows and check again.",
            if repeated == 1 { "" } else { "s" },
            if repeated == 1 { "repeats" } else { "repeat" },
            if repeated == 1 { "it" } else { "them" },
        )));
    }
    if broken > 0 {
        return Err(CliError::Other(format!(
            "The page overflows or overlaps (or a screen did not open) in {broken} of {} checks; fix what is listed above and check again.",
            results.len()
        )));
    }
    Ok(())
}

/// What the pre-publish gate (`ghostex show`, `forward.rs`) found at all six sizes.
#[derive(Default)]
pub(crate) struct PublishGateReport {
    /// Hard defects that refuse publishing before any card is printed (overflow, clipped text,
    /// unreachable scrollers, text/fixed overlaps, unpickable cards, missing Pick buttons,
    /// repeated lists).
    pub(crate) blocking: Vec<String>,
    /// Non-blocking layout adjustments the kit had to apply (stacked columns, nowrap pills,
    /// sideways-scrolling blocks).
    pub(crate) phone: Vec<String>,
    /// Non-blocking Pick button notes (empty now that `pick_findings` block publishing, Q641).
    pub(crate) picks: Vec<String>,
    /// Page-wide colours on a v2 page, which Ghostex does not show (visual_page_fill.rs).
    pub(crate) fill: Vec<String>,
    /// Words and controls left at the far side of a wide block (`adrift_findings`).
    pub(crate) adrift: Vec<String>,
    /// Solid in-flow elevated boxes covering text where intent is ambiguous (`overlap_hint_findings`).
    pub(crate) overlap_hints: Vec<String>,
}

/// Whether a headless Chrome/Chromium binary is available on this machine.
pub(crate) fn has_chrome() -> bool {
    chrome_binary().is_some()
}

/// Runs the full six-size check (`DEFAULT_CHECKS`, no screenshots) on already-prepared HTML,
/// returning blocking defects separately from non-blocking warnings. Runs in gxserver, for
/// `forward_thread_pages` and the page it builds from a long reply.
pub(crate) fn check_for_show(prepared_html: &str) -> CliResult<PublishGateReport> {
    let results = check_prepared_html(prepared_html, &show_checks())?;
    Ok(publish_gate_report(&results))
}

/// The same check for `ghostex show` (both local and `--computer` remote pages), run by the
/// gxserver the page is published on.
pub(crate) fn check_for_show_from_cli(
    prepared_html: &str,
    flags: &Flags,
) -> CliResult<PublishGateReport> {
    let results = request::check_from_cli(prepared_html, &show_checks(), flags, None)?;
    Ok(publish_gate_report(&results))
}

fn show_checks() -> Vec<PageCheck> {
    let mut checks: Vec<PageCheck> = DEFAULT_CHECKS
        .iter()
        .map(|&(width, text_scale)| PageCheck {
            width,
            text_scale,
            light: false,
            screenshot: None,
            screen: None,
        })
        .collect();
    // Coordinators v2: also validate a light-mode desktop render so dark-only contrast bugs fail
    // before a page reaches the user's Inbox.
    checks.push(PageCheck {
        width: 900,
        text_scale: 1.0,
        light: true,
        screenshot: None,
        screen: None,
    });
    checks
}

fn publish_gate_report(results: &[PageCheckResult]) -> PublishGateReport {
    let mut blocking = Vec::new();
    let mut phone = Vec::new();
    for result in results {
        let label = screen_label(result.width, result.text_scale);
        for problem in problem_findings(&result.report) {
            blocking.push(format!("{label}: {problem}"));
        }
        for overflow in overflow_findings(result.width, &result.report) {
            blocking.push(format!("{label}: {overflow}"));
        }
        for note in fit_notes(result.width, &result.report) {
            phone.push(format!("{label}: {note}"));
        }
    }
    let picks = Vec::new();
    if let Some(result) = results.first() {
        blocking.extend(card_findings(&result.report));
        blocking.extend(repeated_findings(&result.report));
        blocking.extend(pick_findings(&result.report));
    }
    let fill = super::visual_page_fill::findings_across(results);
    let adrift = adrift_findings(results);
    let overlap_hints = overlap_hint_findings(results);
    PublishGateReport {
        blocking,
        phone,
        picks,
        fill,
        adrift,
        overlap_hints,
    }
}

/// Prepares the page as `ghostex show` would and opens it once per width.
#[cfg(test)]
pub(crate) fn check_page(path: &Path, checks: &[PageCheck]) -> CliResult<Vec<PageCheckResult>> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    let base_dir = path.parent().unwrap_or(Path::new("/"));
    let prepared = prepare_page(&source, base_dir).map_err(CliError::Other)?;
    check_prepared_html(&prepared.html, checks)
}

/// Opens already-prepared HTML in headless Chrome once per requested `(width, text_scale)`, in this
/// process. A CLI goes through `request::check_from_cli` instead.
pub(crate) fn check_prepared_html(
    prepared_html: &str,
    checks: &[PageCheck],
) -> CliResult<Vec<PageCheckResult>> {
    let mut results = Vec::new();
    inspect_page(prepared_html, checks, |check, inspected| {
        results.push(inspected.saved(check, None)?);
        Ok(true)
    })?;
    Ok(results)
}

/// What the browser answered for one size, before anything is written.
struct Inspected {
    report: Value,
    /// The screenshot's PNG files, top to bottom.
    screenshots: Vec<Vec<u8>>,
}

impl Inspected {
    /// Writes the screenshots where the check asked for them.
    fn saved(self, check: &PageCheck, approved_folder: Option<&str>) -> CliResult<PageCheckResult> {
        let mut screenshots = Vec::new();
        if let Some(out) = &check.screenshot {
            for png in self.screenshots {
                let file = part_path(out, screenshots.len() + 1);
                crate::ghostex_tools::screenshot::write(&file, &png, approved_folder).map_err(
                    |error| CliError::Other(format!("Could not write {}: {error}", file.display())),
                )?;
                screenshots.push(file);
            }
        }
        Ok(PageCheckResult {
            width: check.width,
            screen: check.screen.clone(),
            text_scale: check.text_scale,
            report: self.report,
            screenshots,
        })
    }
}

/// Runs the checks in order, handing each answer to `take` until it returns false.
fn inspect_page(
    prepared_html: &str,
    checks: &[PageCheck],
    mut take: impl FnMut(&PageCheck, Inspected) -> CliResult<bool>,
) -> CliResult<()> {
    let chrome = chrome_binary().ok_or_else(|| {
        CliError::Other(
            "Checking a page needs Google Chrome, Chromium, Edge or Brave on this computer; none was found."
                .to_string(),
        )
    })?;
    let _turn = limits::Turn::take()?;
    let scratch = ScratchDir::new()?;
    let gate = Gate::open(prepared_html)?;
    let mut browser = Browser::start(
        &chrome,
        &scratch.path().join("profile"),
        &gate,
        Instant::now() + limits::RUN_TIME_LIMIT,
    )?;
    for check in checks {
        let inspected = check_width(&mut browser, gate.page_url(), check)?;
        if !take(check, inspected)? {
            break;
        }
    }
    Ok(())
}

fn check_width(browser: &mut Browser, page_url: &str, check: &PageCheck) -> CliResult<Inspected> {
    let mobile = check.width <= MOBILE_MAX_WIDTH;
    browser.call(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": check.width,
            "height": if mobile { 844 } else { 900 },
            "deviceScaleFactor": if mobile { 2 } else { 1 },
            "mobile": mobile,
        }),
    )?;
    browser.call(
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": mobile }),
    )?;
    let theme = if check.light { "light" } else { "dark" };
    // A screen check opens the page in a state of its own, so every check loads a fresh document:
    // a navigation to the same address with only the fragment kept the previous one.
    static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let load = LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let url = format!("{}?gx-check={load}#gx-theme={theme}", page_url);
    browser.call("Page.navigate", json!({ "url": url }))?;
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        let answer = browser.call(
            "Runtime.evaluate",
            json!({ "expression": PROBE, "awaitPromise": true, "returnByValue": true }),
        )?;
        if answer
            .pointer("/result/value/page")
            .and_then(Value::as_bool)
            == Some(true)
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err(CliError::Other(
                "The page did not finish loading in Chrome.".to_string(),
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let mut screen_shown = None;
    if let Some(name) = &check.screen {
        let answer = browser.call(
            "Runtime.evaluate",
            json!({
                "expression": format!("({SHOW_SCREEN})({})", Value::String(name.clone())),
                "awaitPromise": true,
                "returnByValue": true,
            }),
        )?;
        screen_shown = Some(
            answer
                .pointer("/result/value")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        );
    }
    let answer = browser.call(
        "Runtime.evaluate",
        json!({
            "expression": format!("({INSPECT})({})", check.text_scale),
            "awaitPromise": true,
            "returnByValue": true,
        }),
    )?;
    if let Some(error) = answer.pointer("/exceptionDetails") {
        return Err(CliError::Other(format!(
            "The check could not inspect the page: {}",
            error
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .unwrap_or("an error in the page")
        )));
    }
    let mut report = answer
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null);
    // The page's own page-wide colour, read with the theme's rules lifted (visual_page_fill.rs).
    let fill = browser.call(
        "Runtime.evaluate",
        json!({ "expression": super::visual_page_fill::PROBE, "returnByValue": true }),
    )?;
    if let (Some(report), Some(fill)) = (report.as_object_mut(), fill.pointer("/result/value")) {
        report.insert("pageFill".to_string(), fill.clone());
    }
    if let (Some(report), Some(shown)) = (report.as_object_mut(), screen_shown) {
        report.insert("screenShown".to_string(), Value::Bool(shown));
    }
    let mut screenshots = Vec::new();
    if check.screenshot.is_some() {
        let height = report
            .get("height")
            .and_then(Value::as_f64)
            .unwrap_or(900.0)
            .clamp(1.0, SCREENSHOT_MAX_HEIGHT);
        let (mut top, mut bytes) = (0.0, 0);
        while top < height {
            let part = (height - top).min(SCREENSHOT_PART_HEIGHT);
            let shot = browser.call(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "captureBeyondViewport": true,
                    "clip": { "x": 0, "y": top, "width": check.width, "height": part, "scale": 1 },
                }),
            )?;
            let data = shot.get("data").and_then(Value::as_str).unwrap_or_default();
            let png = BASE64_STANDARD.decode(data).map_err(|error| {
                CliError::Other(format!("Chrome's screenshot could not be read: {error}"))
            })?;
            bytes += png.len();
            if bytes > SCREENSHOT_MAX_BYTES && !screenshots.is_empty() {
                break;
            }
            screenshots.push(png);
            top += part;
        }
    }
    Ok(Inspected {
        report,
        screenshots,
    })
}

/// Opens a named screen of the page's working example and waits for it to draw; true when the
/// page's script answered (`ghostex.example.onScreen`).
const SHOW_SCREEN: &str = r#"function(name){
var shown=!!(window.ghostex&&ghostex.example&&ghostex.example.show(name));
return new Promise(function(done){setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){done(shown);});});},250);});
}"#;

/// The screens a page's working examples name (`<gx-example screens="A, B">`), in order.
pub(crate) fn example_screens(source: &str) -> Vec<String> {
    let lower = source.to_ascii_lowercase();
    let mut names: Vec<String> = Vec::new();
    let mut index = 0;
    while let Some(offset) = lower[index..].find("<gx-example") {
        let at = index + offset;
        let end = lower[at..].find('>').map_or(source.len(), |end| at + end);
        let tag = &source[at..end];
        if let Some(start) = tag.to_ascii_lowercase().find("screens=") {
            let rest = &tag[start + "screens=".len()..];
            let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
            let value = match quote {
                Some(quote) => rest[1..].split(quote).next().unwrap_or_default(),
                None => rest.split_whitespace().next().unwrap_or_default(),
            };
            for name in value
                .replace("&amp;", "&")
                .replace("&quot;", "\"")
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
        index = end.max(at + 1);
    }
    names
}

/// `page-1280.png` for the screen "Waiting to switch" becomes `page-1280-waiting-to-switch.png`.
fn with_screen(shot: &Path, screen: &str) -> PathBuf {
    let slug: String = screen
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let stem = shot
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    shot.with_file_name(format!("{stem}-{slug}.png"))
}

/// Waits for the page to load and settle, then reads the kit's fit report and the page's size.
/// `page` is false while Chrome still shows the blank tab it started with.
const PROBE: &str = r#"(function(){
if(location.hostname!=="page.localhost")return Promise.resolve({page:false});
return new Promise(function(done){
  function settle(){setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){
    var d=document.documentElement,fit=window.__ghostexFit||null,kit=window.__ghostexKit||null;
    done({page:true,fit:fit?JSON.parse(JSON.stringify(fit)):null,kit:kit?JSON.parse(JSON.stringify(kit)):null,docWidth:d.scrollWidth,viewport:d.clientWidth,height:Math.max(d.scrollHeight,document.body?document.body.scrollHeight:0)});
  });});},300);}
  if(document.readyState==="complete")settle();else addEventListener("load",settle,{once:true});
});
})()"#;

/// Run once the page has loaded (`PROBE`), as `(INSPECT)(textScale)`: draws the text larger when
/// asked (every element's font size and pixel line height times the scale, the way Android's font
/// size setting does, then a `load` event so the kit fits the page again), waits for the page to
/// settle, then answers the kit's reports, the page's size and `problems`, what the page itself
/// gets wrong:
///
/// - `spill`: a box whose own child or text reaches past its edge (the deepest box: a box whose
///   overflow comes only from a grandchild is left to the child that holds it);
/// - `clipped`: the same in a box that hides its overflow without an ellipsis, so content is cut;
/// - `unreachable`: content placed left of where a sideways scroller starts, which no scrolling
///   reaches (a centred row in an `overflow-x:auto` box);
/// - `overlap`: text drawn over other text (ignoring text cleanly covered by a solid, opaque
///   floating layer painted above it such as an open dropdown or dialog, while still catching
///   same-layer text, translucent overlays, viewport-fixed boxes, text spilling out of a menu, and
///   normal-flow boxes that slide over text); the answered pill floats over the page on purpose, so
///   it counts only when it covers text or a control with the page scrolled to its end, where the
///   kit gives it room;
/// - `overlapHints`: solid in-flow boxes with explicit elevation (`z-index > 0` and shadow) that
///   cover text without spilling out of their container (reported as a non-blocking hint);
/// - `offcentre`: a block of a `<gx-wide>` band, or an option card in it, whose mockups fill only
///   one side of it, as when a second column wrapped under the first;
/// - `adrift`: words or controls (a tab bar, a caption) that start at the far left of a block wider
///   than the page's text, left of both the text and the mockups they belong to;
/// - `ink`: how many of the page's characters show (`blank_finding`).
///
/// Each of the others names the element by a CSS selector unique in the page.
///
/// CDXC:SessionChat 2026-12-27 WHY:
/// Comparing only text bounding rectangles refused solid open dropdowns and popovers in mockups at
/// 130% text, forcing pages to hide covered rows by hand (S790). When two text rects intersect, the
/// check now queries `document.elementsFromPoint` across the intersection (scrolling into view and
/// briefly lifting `pointer-events:none` only when needed) and verifies CSS stacking order,
/// effective opacity, blend mode and solid background. Per CSS 2.1 Appendix E, a `position:static`
/// non-stacking-context block paints its background in Step 4 behind Step 7 inline text, so only
/// positioned or stacking-context layers count as painting over sibling text. Out-of-flow solid
/// layers (`position:absolute`, top-layer `<dialog open>` / `:popover-open`, or `fixed` inside a
/// transformed container) pass cleanly; normal-flow boxes that cover text (including solid cards
/// spilling vertically over the next paragraph via padding) remain refusals unless explicit
/// `z-index > 0` plus shadow with no container spill makes intent ambiguous, which emits a hint.
const INSPECT: &str = r###"function(scale){
return new Promise(function(done){
var LIMIT=8000,SHOWN=12,SKIP=/^(SCRIPT|STYLE|TEMPLATE|NOSCRIPT|BR|WBR|HEAD|META|LINK|TITLE|OPTION|TEXTAREA|INPUT|SELECT)$/;
var KIT_CHROME=".gx-tally,.gx-rowbar,.gx-send,.gx-float,.gx-bar-panels,.gx-theme-switch,#gx-tip,#gx-peek";
function svgPart(e){return typeof SVGElement!=="undefined"&&e instanceof SVGElement&&!(e instanceof SVGSVGElement);}
if(Math.abs(scale-1)>0.001&&document.body){
  var sized=[];
  [document.documentElement,document.body].concat(Array.prototype.slice.call(document.body.querySelectorAll("*"))).forEach(function(e){
    if(svgPart(e)||SKIP.test(e.tagName)&&e.tagName!=="TEXTAREA"&&e.tagName!=="INPUT"&&e.tagName!=="SELECT")return;
    var cs=getComputedStyle(e);sized.push([e,parseFloat(cs.fontSize),cs.lineHeight]);
  });
  sized.forEach(function(v){
    if(v[1])v[0].style.setProperty("font-size",(v[1]*scale)+"px","important");
    if(/px$/.test(v[2]))v[0].style.setProperty("line-height",(parseFloat(v[2])*scale)+"px","important");
  });
  dispatchEvent(new Event("load"));
}
setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){
  var d=document.documentElement,fit=window.__ghostexFit||null,kit=window.__ghostexKit||null;
  done({page:true,fit:fit?JSON.parse(JSON.stringify(fit)):null,kit:kit?JSON.parse(JSON.stringify(kit)):null,docWidth:d.scrollWidth,viewport:d.clientWidth,height:Math.max(d.scrollHeight,document.body?document.body.scrollHeight:0),problems:problems()});
});});},400);
function visible(e){return e.checkVisibility?e.checkVisibility({opacityProperty:true,visibilityProperty:true}):true;}
function classes(e){var c=e.getAttribute&&e.getAttribute("class");return c?c.trim().split(/\s+/).filter(function(x){return x&&!/^gx-(fit|more|has-)/.test(x);}):[];}
function esc(t){return window.CSS&&CSS.escape?CSS.escape(t):t;}
function part(e){
  var s=e.tagName.toLowerCase();if(e.id)return s+"#"+esc(e.id);
  var c=classes(e).slice(0,2);if(c.length)s+="."+c.map(esc).join(".");
  ["data-choice","data-tab","tag"].forEach(function(a){var v=e.getAttribute(a);if(v!==null&&v.length<40)s+="["+a+"=\""+v.replace(/["\\]/g,"\\$&")+"\"]";});
  return s;
}
function selector(e){
  var parts=[],n=e;
  while(n&&n.nodeType===1&&n!==document.documentElement&&n!==document.body){
    var p=part(n),parent=n.parentElement;
    if(parent){var twins=0;for(var c=parent.firstElementChild;c;c=c.nextElementSibling){try{if(c.matches(p))twins++;}catch(_){twins=2;}}if(twins>1)p+=":nth-child("+(Array.prototype.indexOf.call(parent.children,n)+1)+")";}
    parts.unshift(p);
    if(n.id)break;
    try{if(document.querySelectorAll(parts.join(" > ")).length===1&&parts.length>1)break;}catch(_){}
    n=parent;
  }
  return parts.join(" > ");
}
function said(e){var t=(e.textContent||"").replace(/\s+/g," ").trim();return t.length>40?t.slice(0,39)+"…":t;}
function textSaid(t){var s=t.data.replace(/\s+/g," ").trim();return s.length>40?s.slice(0,39)+"…":s;}
function textRects(t){var r=document.createRange();r.selectNodeContents(t);return Array.prototype.filter.call(r.getClientRects(),function(x){return x.width>=1&&x.height>=1;});}
/* The child (or text) of e reaching furthest past e's inside edges. */
function worst(e,left,right,leftOnly){
  var best=null,most=1;
  for(var n=e.firstChild;n;n=n.nextSibling){
    var rects,what;
    if(n.nodeType===1){
      if(SKIP.test(n.tagName)||svgPart(n))continue;
      var cs=getComputedStyle(n);if(cs.position==="absolute"||cs.position==="fixed"||cs.display==="none")continue;
      var r=n.getBoundingClientRect();if(!r.width||!r.height)continue;rects=[r];what=n;
    }else if(n.nodeType===3&&n.data.trim()){rects=textRects(n);what=n;}else continue;
    rects.forEach(function(r){
      var past=Math.max(leftOnly?0:r.right-right,left-r.left);
      if(past>most){most=past;best=what;}
    });
  }
  return best&&{node:best,past:Math.round(most)};
}
function name(node){if(node.nodeType!==3)return selector(node);var t=textSaid(node);return /"/.test(t)?"its text "+t:"its text \""+t+"\"";}
function colorAlpha(c){
  if(!c||c==="none"||c==="transparent")return 0;
  var b=rgba(c);if(b)return b.a;
  var m=/\/\s*([\d.]+)(%?)\s*\)$/.exec(c.trim());
  if(m){var a=parseFloat(m[1]);return isNaN(a)?0:(m[2]?a/100:a);}
  return /^[a-z-]+\([^)]+\)$/i.test(c.trim())?1:0;
}
function gradientAlpha(img){
  if(!img||img==="none"||!/^(repeating-)?(linear|radial|conic)-gradient\(/i.test(img.trim()))return 0;
  if(/\btransparent\b/i.test(img))return 0;
  var colors=img.match(/rgba?\([^)]+\)|(?:oklch|oklab|lab|lch|hwb|color)\([^)]+\)/gi);
  if(!colors||!colors.length)return 0;
  for(var i=0;i<colors.length;i++)if(colorAlpha(colors[i])<0.95)return 0;
  return 1;
}
function bgAlpha(cs){
  if(cs.backgroundClip==="text"||cs.webkitBackgroundClip==="text")return 0;
  var a=colorAlpha(cs.backgroundColor);
  if(a>=0.95)return a;
  var ga=gradientAlpha(cs.backgroundImage);
  return ga>a?ga:a;
}
function lcaOf(a,b){
  var anc=new Set();
  for(var n=a;n;n=n.parentElement)anc.add(n);
  for(var m=b;m;m=m.parentElement)if(anc.has(m))return m;
  return document.documentElement;
}
function chainOpacity(el,stop){
  var op=1;
  for(var n=el;n&&n!==stop;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(cs.mixBlendMode&&cs.mixBlendMode!=="normal")return 0;
    var o=parseFloat(cs.opacity);
    if(!isNaN(o))op*=o;
    if(op<0.01)return 0;
  }
  return op;
}
function isTopLayer(el){
  try{if(el.matches&&el.matches(":popover-open"))return true;}catch(_){}
  return el.tagName==="DIALOG"&&!!el.open;
}
function createsStacking(el,cs){
  if(isTopLayer(el))return true;
  if(parseFloat(cs.opacity)<1)return true;
  if(cs.transform&&cs.transform!=="none")return true;
  if((cs.translate&&cs.translate!=="none")||(cs.rotate&&cs.rotate!=="none")||(cs.scale&&cs.scale!=="none"))return true;
  if(cs.filter&&cs.filter!=="none")return true;
  if((cs.backdropFilter&&cs.backdropFilter!=="none")||(cs.webkitBackdropFilter&&cs.webkitBackdropFilter!=="none"))return true;
  if(cs.perspective&&cs.perspective!=="none")return true;
  if(cs.clipPath&&cs.clipPath!=="none")return true;
  if(cs.maskImage&&cs.maskImage!=="none")return true;
  if(cs.isolation==="isolate")return true;
  if(cs.mixBlendMode&&cs.mixBlendMode!=="normal")return true;
  if(cs.contain&&/\b(layout|paint|strict|content)\b/.test(cs.contain))return true;
  if(cs.zIndex&&cs.zIndex!=="auto")return true;
  if(cs.willChange&&/\b(transform|opacity|filter|backdrop-filter|clip-path|perspective|z-index)\b/.test(cs.willChange))return true;
  return false;
}
function paintsAboveText(el,stop){
  for(var n=el;n&&n!==stop;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(cs.position!=="static"||createsStacking(n,cs))return true;
  }
  return false;
}
function fixedContained(el){
  for(var n=el.parentElement;n&&n!==document.body&&n!==document.documentElement;n=n.parentElement){
    var cs=getComputedStyle(n);
    if((cs.transform&&cs.transform!=="none")||(cs.translate&&cs.translate!=="none")||(cs.rotate&&cs.rotate!=="none")||(cs.scale&&cs.scale!=="none")||(cs.filter&&cs.filter!=="none")||(cs.backdropFilter&&cs.backdropFilter!=="none")||(cs.webkitBackdropFilter&&cs.webkitBackdropFilter!=="none")||(cs.perspective&&cs.perspective!=="none")||(cs.contain&&/\b(layout|paint|strict|content)\b/.test(cs.contain))||(cs.willChange&&/\b(transform|filter|perspective|backdrop-filter)\b/.test(cs.willChange)))return true;
  }
  return false;
}
function stickyOf(el){for(var n=el;n&&n!==document.body;n=n.parentElement){if(getComputedStyle(n).position==="sticky")return n;}return null;}
function hitStack(px,py){
  var raw=document.elementsFromPoint(px,py),out=[];
  for(var i=0;i<raw.length;i++){var e=raw[i];if(!e.closest||!e.closest(KIT_CHROME))out.push(e);}
  return out;
}
function withPointerEvents(els,fn){
  var lifted=[];
  for(var i=0;i<els.length;i++){
    var e=els[i];
    if(!e||getComputedStyle(e).pointerEvents!=="none")continue;
    for(var n=e;n&&n!==document.documentElement;n=n.parentElement){
      if(getComputedStyle(n).pointerEvents==="none"){
        lifted.push([n,n.style.getPropertyValue("pointer-events"),n.style.getPropertyPriority("pointer-events")]);
        n.style.setProperty("pointer-events","auto","important");
      }
    }
  }
  try{return fn();}finally{
    for(var j=lifted.length-1;j>=0;j--){
      var item=lifted[j];
      if(item[1])item[0].style.setProperty("pointer-events",item[1],item[2]);
      else item[0].style.removeProperty("pointer-events");
    }
  }
}
function spillsOutside(box,stop,dSX,dSY){
  for(var a=box.el;a&&a!==stop;a=a.parentElement){
    var cs=getComputedStyle(a);
    if(cs.display==="inline"||cs.display==="contents")continue;
    var r=a.getBoundingClientRect();
    var al=r.left+dSX,at=r.top+dSY,ar=r.right+dSX,ab=r.bottom+dSY;
    if(box.b>ab+3||box.t<at-3||box.r>ar+3||box.l<al-3)return true;
  }
  return false;
}
function layerKind(cover,underEl){
  var lca=lcaOf(cover,underEl),outOfFlow=false,vpFixed=false,posZ=false,shadow=false;
  for(var n=cover;n&&n!==lca;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(isTopLayer(n)||cs.position==="absolute")outOfFlow=true;
    else if(cs.position==="fixed"){if(fixedContained(n))outOfFlow=true;else vpFixed=true;}
    if(cs.zIndex&&cs.zIndex!=="auto"&&parseFloat(cs.zIndex)>0)posZ=true;
    if((cs.boxShadow&&cs.boxShadow!=="none")||(cs.filter&&/drop-shadow\(/i.test(cs.filter)))shadow=true;
  }
  return {lca:lca,outOfFlow:outOfFlow,vpFixed:vpFixed,posZ:posZ,shadow:shadow};
}
function solidCoverAt(stack,underEl,topEl){
  var iu=stack.indexOf(underEl);
  if(iu===0)return null;
  var limit=iu>0?iu:stack.length,solid=[],rem=1,accEl=null;
  for(var j=0;j<limit;j++){
    var el=stack[j];
    if(el===underEl||el.contains(underEl))continue;
    var lca=lcaOf(el,underEl);
    if(!paintsAboveText(el,lca))continue;
    var op=chainOpacity(el,lca);
    if(op<0.01)continue;
    var a=bgAlpha(getComputedStyle(el));
    if(a*op>=0.95){solid.push(el);}
    else if(op>=0.95&&a>0.02){
      rem*=(1-a);accEl=el;
      if(1-rem>=0.95){solid.push(accEl);rem=1;}
    }
  }
  if(!solid.length)return null;
  var best=null;
  if(topEl){
    for(var i=solid.length-1;i>=0;i--){
      if(solid[i]===topEl||solid[i].contains(topEl)){
        if(layerKind(solid[i],underEl).outOfFlow)return solid[i];
        if(!best)best=solid[i];
      }
    }
    if(best)return best;
  }
  return solid[solid.length-1];
}
function problems(){
  var out={spill:[],clipped:[],unreachable:[],overlap:[],overlapHints:[],offcentre:offcentre(),adrift:adrift()};if(!document.body)return out;
  var all=document.body.querySelectorAll("*"),n=Math.min(all.length,LIMIT),vSpills=[];
  for(var i=0;i<n;i++){
    var e=all[i];if(SKIP.test(e.tagName)||svgPart(e)||e.tagName==="svg")continue;
    var hOver=e.scrollWidth>e.clientWidth+1,vOver=vSpills.length<40&&e.scrollHeight>e.clientHeight+4;
    if(!hOver&&!vOver)continue;
    var cs=getComputedStyle(e);if(/^(inline|contents|none)$/.test(cs.display)||!visible(e))continue;
    var r=e.getBoundingClientRect();
    if(hOver){
      var left=r.left+parseFloat(cs.borderLeftWidth),right=Math.min(r.right-parseFloat(cs.borderRightWidth),left+e.clientWidth);
      var ox=cs.overflowX,scroller=ox==="auto"||ox==="scroll",found;
      if(scroller){
        if(e.scrollLeft<=0&&(found=worst(e,left,right,true))&&out.unreachable.length<SHOWN)out.unreachable.push({element:selector(e),text:said(e),culprit:name(found.node),past:found.past});
      }else{
        var clips=ox==="hidden"||ox==="clip";
        if(!(clips&&cs.textOverflow==="ellipsis")&&(found=worst(e,left,right,false))){
          var list=clips?out.clipped:out.spill;
          if(list.length<SHOWN)list.push({element:selector(e),text:said(e),culprit:name(found.node),past:found.past,width:Math.round(right-left)});
        }
      }
    }
    if(vOver&&cs.overflowY==="visible"&&cs.display!=="table-row"){
      var top=r.top+parseFloat(cs.borderTopWidth),bottom=r.bottom-parseFloat(cs.borderBottomWidth);
      for(var ch=e.firstElementChild;ch&&vSpills.length<40;ch=ch.nextElementSibling){
        if(SKIP.test(ch.tagName)||svgPart(ch))continue;
        var ccs=getComputedStyle(ch);if(ccs.position==="absolute"||ccs.position==="fixed"||ccs.display==="none")continue;
        var cr=ch.getBoundingClientRect();
        if(cr.width>=4&&cr.height>=4&&(cr.bottom>bottom+3||cr.top<top-3))vSpills.push({el:ch,host:e,l:cr.left,t:cr.top,r:cr.right,b:cr.bottom});
      }
    }
  }
  /* Text over text. Each text's line boxes, cut to what its scrolling or clipping boxes show. */
  var clipsOf=new Map(),NONE={l:-1e9,t:-1e9,r:1e9,b:1e9};
  function clipOf(e){
    if(!e||e===document.body||e===document.documentElement)return NONE;
    if(clipsOf.has(e))return clipsOf.get(e);
    var cs=getComputedStyle(e),c=cs.position==="fixed"?NONE:clipOf(e.parentElement);
    if(cs.overflowX!=="visible"||cs.overflowY!=="visible"){var r=e.getBoundingClientRect();c={l:Math.max(c.l,r.left),t:Math.max(c.t,r.top),r:Math.min(c.r,r.right),b:Math.min(c.b,r.bottom)};}
    clipsOf.set(e,c);return c;
  }
  function fixedOf(e){for(;e&&e!==document.body;e=e.parentElement){if(getComputedStyle(e).position==="fixed")return e;}return null;}
  var boxes=[],walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t;
  while((t=walker.nextNode())&&boxes.length<6000){
    if(!t.data.trim())continue;var p=t.parentElement;
    if(!p||p.closest("script,style,textarea,svg,noscript,template,select,.gx-tally,.gx-rowbar,.gx-send,.gx-float,.gx-bar-panels")||!visible(p))continue;
    var c=clipOf(p),fixed=fixedOf(p);
    textRects(t).forEach(function(r){
      var b={l:Math.max(r.left,c.l),t:Math.max(r.top,c.t),r:Math.min(r.right,c.r),b:Math.min(r.bottom,c.b)};
      if(b.r-b.l>=1&&b.b-b.t>=1)boxes.push({node:t,el:p,fixed:fixed,l:b.l,t:b.t,r:b.r,b:b.b});
    });
  }
  boxes.sort(function(a,b){return a.t-b.t;});
  var se=document.scrollingElement||document.documentElement,baseSX=se.scrollLeft,baseSY=se.scrollTop,curSX=baseSX,curSY=baseSY;
  function ensureView(l,t,r,b,pinBase){
    if(pinBase){if(curSX!==baseSX||curSY!==baseSY){se.scrollLeft=baseSX;se.scrollTop=baseSY;curSX=se.scrollLeft;curSY=se.scrollTop;}return;}
    var dSX=curSX-baseSX,dSY=curSY-baseSY;
    if(l-dSX>=1&&r-dSX<=innerWidth-1&&t-dSY>=1&&b-dSY<=innerHeight-1)return;
    var cx=(l+r)/2+baseSX,cy=(t+b)/2+baseSY;
    se.scrollTop=Math.max(0,cy-innerHeight/2);
    se.scrollLeft=Math.max(0,cx-innerWidth/2);
    curSX=se.scrollLeft;curSY=se.scrollTop;
  }
  var idMap=new WeakMap(),nextId=1;
  function eid(el){var id=idMap.get(el);if(!id){id=nextId++;idMap.set(el,id);}return id;}
  var seenOver={},seenHint={};
  function pairKey(a,b){var ia=eid(a),ib=eid(b);return ia<ib?ia+"|"+ib:ib+"|"+ia;}
  function judgePair(x,y,il,it,ir,ib){
    var w=ir-il,h=ib-it,dx=Math.min(2,w*0.2),dy=Math.min(2,h*0.2);
    var pts=[[(il+ir)/2,(it+ib)/2],[il+dx,it+dy],[ir-dx,it+dy],[il+dx,ib-dy],[ir-dx,ib-dy]];
    var pin=!!(x.fixed||y.fixed||stickyOf(x.el)||stickyOf(y.el));
    ensureView(il,it,ir,ib,pin);
    var dSX=curSX-baseSX,dSY=curSY-baseSY;
    return withPointerEvents([x.el,y.el],function(){
      var cx=pts[0][0]-dSX,cy=pts[0][1]-dSY;
      var fbTop=y.fixed&&!x.fixed?y:x,fbUnder=fbTop===y?x:y;
      if(cx<0||cx>=innerWidth||cy<0||cy>=innerHeight)return {kind:"overlap",top:fbTop,under:fbUnder,fixed:!!fbTop.fixed};
      var cst=hitStack(cx,cy),ix=cst.indexOf(x.el),iy=cst.indexOf(y.el);
      if(ix<0||iy<0||ix===iy)return {kind:"overlap",top:fbTop,under:fbUnder,fixed:!!fbTop.fixed};
      var top=ix<iy?x:y,under=top===x?y:x;
      var cover=solidCoverAt(cst,under.el,top.el);
      if(!cover)return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};
      for(var pi=1;pi<pts.length;pi++){
        var vx=pts[pi][0]-dSX,vy=pts[pi][1]-dSY;
        if(vx<0||vx>=innerWidth||vy<0||vy>=innerHeight)continue;
        var st=hitStack(vx,vy);
        if(st.indexOf(under.el)>=0){if(!solidCoverAt(st,under.el,top.el))return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};}
        else if(st.indexOf(cover)<0){return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};}
      }
      var info=layerKind(cover,under.el);
      if(info.outOfFlow&&!info.vpFixed)return {kind:"allow"};
      if(info.vpFixed)return {kind:"overlap",top:top,under:under,fixed:true};
      if(spillsOutside(under,info.lca,dSX,dSY)||spillsOutside(top,info.lca,dSX,dSY))return {kind:"overlap",top:top,under:under,fixed:false};
      if(info.posZ&&info.shadow)return {kind:"hint",top:top,under:under,cover:cover};
      return {kind:"overlap",top:top,under:under,fixed:false};
    });
  }
  for(var a=0;a<boxes.length&&(out.overlap.length<SHOWN||out.overlapHints.length<SHOWN);a++){
    var x=boxes[a];
    for(var k=a+1;k<boxes.length&&boxes[k].t<x.b;k++){
      var y=boxes[k];if(y.node===x.node)continue;
      var il=Math.max(x.l,y.l),it=Math.max(x.t,y.t),ir=Math.min(x.r,y.r),ib=Math.min(x.b,y.b);
      var w=ir-il,h=ib-it;
      if(w<=2||h<=0)continue;
      var smallH=Math.min(x.b-x.t,y.b-y.t),smallA=Math.min((x.r-x.l)*(x.b-x.t),(y.r-y.l)*(y.b-y.t));
      if(h<0.4*smallH||w*h<0.2*smallA)continue;
      var pk=pairKey(x.el,y.el);
      if(seenOver[pk])continue;
      var verdict=judgePair(x,y,il,it,ir,ib);
      if(verdict.kind==="allow")continue;
      if(verdict.kind==="hint"){
        if(!seenHint[pk]&&out.overlapHints.length<SHOWN){
          seenHint[pk]=1;
          out.overlapHints.push({element:selector(verdict.cover),text:textSaid(verdict.top.node),other:selector(verdict.under.el),otherText:textSaid(verdict.under.node)});
        }
        continue;
      }
      seenOver[pk]=1;
      if(out.overlap.length<SHOWN)out.overlap.push({element:selector(verdict.top.el),text:textSaid(verdict.top.node),fixed:!!verdict.fixed,other:selector(verdict.under.el),otherText:textSaid(verdict.under.node)});
      if(out.overlap.length>=SHOWN&&out.overlapHints.length>=SHOWN)break;
    }
  }
  /* Solid normal-flow boxes that spilled vertically out of their container over other text (even with empty padding). */
  for(var si=0;si<vSpills.length&&out.overlap.length<SHOWN;si++){
    var sp=vSpills[si];
    for(var bi=0;bi<boxes.length&&out.overlap.length<SHOWN;bi++){
      var tb=boxes[bi];
      if(tb.b<=sp.t)continue;if(tb.t>=sp.b)break;
      if(tb.fixed||sp.host.contains(tb.el)||tb.el.contains(sp.host))continue;
      var il2=Math.max(sp.l,tb.l),it2=Math.max(sp.t,tb.t),ir2=Math.min(sp.r,tb.r),ib2=Math.min(sp.b,tb.b);
      var w2=ir2-il2,h2=ib2-it2;
      if(w2<=2||h2<=0)continue;
      var tbH=tb.b-tb.t,tbA=(tb.r-tb.l)*tbH;
      if(h2<0.4*tbH||w2*h2<0.2*tbA)continue;
      var spk=pairKey(sp.el,tb.el);
      if(seenOver[spk])continue;
      ensureView(il2,it2,ir2,ib2,!!stickyOf(tb.el));
      var dSX2=curSX-baseSX,dSY2=curSY-baseSY;
      var coveredBySpill=withPointerEvents([sp.el,tb.el],function(){
        var cx2=(il2+ir2)/2-dSX2,cy2=(it2+ib2)/2-dSY2;
        if(cx2<0||cx2>=innerWidth||cy2<0||cy2>=innerHeight)return false;
        var st2=hitStack(cx2,cy2),cov=solidCoverAt(st2,tb.el,sp.el);
        return !!(cov&&(cov===sp.el||sp.el.contains(cov)||cov.contains(sp.el))&&!layerKind(cov,tb.el).outOfFlow);
      });
      if(coveredBySpill){
        seenOver[spk]=1;
        out.overlap.push({element:selector(sp.el),text:said(sp.el),fixed:false,other:selector(tb.el),otherText:textSaid(tb.node)});
      }
    }
  }
  if(curSX!==baseSX||curSY!==baseSY){se.scrollLeft=baseSX;se.scrollTop=baseSY;}
  /* The send bar has a row of its own at the top of the page, or flat on a phone's bottom edge (CDXC:SessionChat 2026-12-23 DECISION in kit/send_bar.js), so it covers no text or control where it rests: with the page at its start for the row at the top, at its end for the one at the bottom (between the two, the page scrolls behind it). Submit on a computer may float over the page until its end, where it has a strip of its own (CDXC:SessionChat 2026-12-25 DECISION there). The answered pill and the list bar of older kits rest at the end. */
  Array.prototype.forEach.call(document.querySelectorAll(".gx-tally,.gx-rowbar,body>.gx-send,.gx-float"),function(pill){
  if(pill&&visible(pill)){
    var atEnd=!pill.classList.contains("gx-send")||document.documentElement.getAttribute("data-gx-bar")==="bottom";
    var se=document.scrollingElement||document.documentElement,was=se.scrollTop;se.scrollTop=atEnd?se.scrollHeight:0;
    var q=pill.getBoundingClientRect(),hit=null;
    var covers=function(r){return Math.min(q.right,r.right)-Math.max(q.left,r.left)>2&&Math.min(q.bottom,r.bottom)-Math.max(q.top,r.top)>2;};
    Array.prototype.some.call(document.querySelectorAll("button,a[href],input,select,textarea,label,[role=button]"),function(e){
      if(pill.contains(e)||!visible(e))return false;var r=e.getBoundingClientRect();if(r.width&&r.height&&covers(r)){hit=e;return true;}return false;
    });
    if(!hit){var w2=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t2;
      while(!hit&&(t2=w2.nextNode())){var p2=t2.parentElement;if(!t2.data.trim()||!p2||pill.contains(p2)||p2.closest("script,style,noscript,template")||!visible(p2))continue;if(textRects(t2).some(covers))hit=p2;}}
    se.scrollTop=was;
    if(hit&&out.overlap.length<SHOWN)out.overlap.push({element:selector(pill),text:pill.textContent.trim(),fixed:true,other:selector(hit),otherText:hit.textContent.trim().slice(0,60),end:atEnd});
  }
  });
  out.ink=ink();
  return out;
}
function painted(e){
  if(/^(IMG|SVG|CANVAS|VIDEO|IFRAME|PICTURE)$/i.test(e.tagName)||e.shadowRoot)return true;
  var cs=getComputedStyle(e),b=rgba(cs.backgroundColor);
  return !!(b&&b.a>0.02)||cs.backgroundImage!=="none"||cs.boxShadow!=="none"||(parseFloat(cs.borderLeftWidth)>0&&parseFloat(cs.borderRightWidth)>0);
}
function collect(e,into){
  Array.prototype.forEach.call(e.children,function(c){
    if(SKIP.test(c.tagName)||/^(P|H[1-6]|BUTTON|A|UL|OL|TABLE|PRE|GX-QUESTION)$/.test(c.tagName)||!visible(c))return;
    var cs=getComputedStyle(c);if(cs.position==="absolute"||cs.position==="fixed")return;
    if(painted(c)){var r=c.getBoundingClientRect();if(r.width>=240&&r.height>=80)into.push(r);}
    else collect(c,into);
  });
}
/* Blocks of a wide band whose mockups (the outermost painted boxes or pictures of a mockup's size) leave one side empty. Text and small controls may start at the left; a mockup that does so beside empty room looks lost. */
function offcentre(){
  var found=[];
  Array.prototype.forEach.call(document.querySelectorAll("gx-wide>*,gx-wide>.gx-options>*"),function(e){
    if(found.length>=SHOWN||!visible(e)||e.matches(".gx-options"))return;
    var cs=getComputedStyle(e),r=e.getBoundingClientRect();
    var left=r.left+parseFloat(cs.borderLeftWidth)+parseFloat(cs.paddingLeft),right=r.right-parseFloat(cs.borderRightWidth)-parseFloat(cs.paddingRight);
    var boxes=[];collect(e,boxes);if(!boxes.length)return;
    var l=Math.min.apply(null,boxes.map(function(b){return b.left;})),t=Math.max.apply(null,boxes.map(function(b){return b.right;}));
    var before=l-left,after=right-t;
    if(t-l>=(right-left)*0.8||Math.abs(before-after)<80)return;
    found.push({element:selector(e),text:said(e),width:Math.round(right-left),filled:Math.round(t-l),left:Math.round(before),right:Math.round(after)});
  });
  return found;
}
/* Words and controls left behind at the edge of a block wider than the text column, while the column and the block's own mockups start further right. The kit lines these up inside a wide band (`alignLeads`, visual_pages/fit.rs), so this finds what the page's own CSS keeps there. */
function adrift(){
  var found=[],page=document.querySelector("gx-page,gx-questions:not([data-gx-seen])")||document.body,ps=getComputedStyle(page),tracks=ps.gridTemplateColumns.split(/\s+/);
  if(ps.display!=="grid"||tracks.length!==3)return found;
  var start=page.getBoundingClientRect().left+parseFloat(ps.borderLeftWidth)+parseFloat(ps.paddingLeft)+parseFloat(tracks[0]),column=parseFloat(tracks[1]);
  function visit(e,depth){
    if(found.length>=SHOWN||SKIP.test(e.tagName)||svgPart(e)||!visible(e))return;
    var cs=getComputedStyle(e),r=e.getBoundingClientRect();
    if(e!==page){
      if(painted(e)||cs.position==="absolute"||cs.position==="fixed"||cs.overflowX==="auto"||cs.overflowX==="scroll"||e.matches("gx-question,.gx-options,.gx-grid,p,h1,h2,h3,h4,h5,h6,ul,ol,table,pre"))return;
      if(r.left<start-40&&r.width>column+40&&(/^(block|flow-root)$/.test(cs.display)||(cs.display==="flex"&&cs.flexDirection==="column")||(cs.display==="grid"&&cs.gridTemplateColumns.split(/\s+/).length<2)))leads(e,r);
    }
    if(depth<8)Array.prototype.forEach.call(e.children,function(c){visit(c,depth+1);});
  }
  function leads(e,box){
    var boxes=[];collect(e,boxes);if(!boxes.length)return;
    var from=Math.min(start,Math.min.apply(null,boxes.map(function(b){return b.left;})));
    Array.prototype.forEach.call(e.children,function(c){
      if(found.length>=SHOWN||SKIP.test(c.tagName)||svgPart(c)||!visible(c)||c.matches("table,pre,gx-tabs"))return;
      var look=getComputedStyle(c),inside=[],r=c.getBoundingClientRect();if(look.position==="absolute"||look.position==="fixed"||look.textAlign==="center")return;
      if(painted(c)&&r.width>=240&&r.height>=80)return;
      collect(c,inside);if(inside.length)return;
      var left=Infinity,right=-Infinity,w=document.createTreeWalker(c,NodeFilter.SHOW_TEXT),t;
      while((t=w.nextNode()))if(t.data.trim())textRects(t).forEach(function(x){left=Math.min(left,x.left);right=Math.max(right,x.right);});
      if(left>=from-40||Math.abs((left-box.left)-(box.right-right))<24)return;
      found.push({element:selector(c),text:said(c),past:Math.round(from-left)});
    });
  }
  visit(page,0);
  return found;
}
/* How much of the page's own text a reader can see (characters, spaces aside): text that is hidden, see-through, the colour of what is behind it, or placed off the page does not count; the kit's own controls are left out. `media` is whether a picture, chart or frame shows. */
function ink(){
  var KIT=".gx-theme-switch,#gx-tip,#gx-peek,#gx-layout-notice,.gx-outside-bar,.gx-tally,.gx-rowbar,gx-questions[data-gx-seen]";
  var de=document.documentElement,W=Math.max(de.scrollWidth,de.clientWidth),H=Math.max(de.scrollHeight,document.body.scrollHeight),sx=scrollX,sy=scrollY;
  var total=0,seen=0,w=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t;
  while((t=w.nextNode())){
    var chars=t.data.replace(/\s+/g,"").length;if(!chars)continue;var p=t.parentElement;
    if(!p||p.closest("script,style,noscript,template,textarea,select,title")||p.closest(KIT))continue;
    total+=chars;
    if(!visible(p)||!inked(p))continue;
    if(textRects(t).some(function(r){var x=r.left+sx,y=r.top+sy;return x+r.width>0&&y+r.height>0&&x<W&&y<H;}))seen+=chars;
  }
  var media=Array.prototype.some.call(document.body.querySelectorAll("img,svg,canvas,video,iframe,object,embed"),function(m){
    if(m.closest(KIT)||!visible(m))return false;var r=m.getBoundingClientRect();return r.width>=24&&r.height>=24;
  });
  return {text:total,shown:seen,media:media};
}
function rgba(c){
  var m=/^rgba?\(([^)]*)\)$/.exec((c||"").trim());if(!m)return null;
  var v=m[1].split(/[\s,\/]+/).filter(Boolean).map(parseFloat);if(v.length<3||v.some(isNaN))return null;
  return {r:v[0],g:v[1],b:v[2],a:v.length>3?v[3]:1};
}
function lum(c){return [c.r,c.g,c.b].map(function(x){x/=255;return x<=0.03928?x/12.92:Math.pow((x+0.055)/1.055,2.4);}).reduce(function(s,x,i){return s+x*[0.2126,0.7152,0.0722][i];},0);}
/* Whether the text of `e` is drawn in a colour that stands out from the solid colour behind it. A colour the check cannot read counts as drawn. */
function inked(e){
  var cs=getComputedStyle(e),fill=rgba(cs.webkitTextFillColor)||rgba(cs.color);
  if(!fill)return true;if(fill.a<0.15)return false;
  var back=null;
  for(var n=e;n;n=n.parentElement){
    var ns=getComputedStyle(n),b=rgba(ns.backgroundColor);
    if(n!==document.documentElement&&ns.backgroundImage&&ns.backgroundImage!=="none")return true;
    if(b&&b.a>=0.9){back=b;break;}
  }
  if(!back)return true;
  var a=lum(fill),b2=lum(back);return (Math.max(a,b2)+0.05)/(Math.min(a,b2)+0.05)>=1.15;
}
});
}"###;

/// Hard horizontal overflow past the screen edge at `width`.
pub(crate) fn overflow_findings(width: u32, report: &Value) -> Vec<String> {
    let mut findings = Vec::new();
    let Some(fit) = report.get("fit").filter(|fit| !fit.is_null()) else {
        if report
            .get("docWidth")
            .and_then(Value::as_f64)
            .is_some_and(|wide| wide > f64::from(width) + 1.0)
        {
            findings.push(format!(
                "The page is wider than a {width}px screen. Phones zoom the whole page out to fit it, so everything turns small and narrow."
            ));
        }
        return findings;
    };
    let overflow = fit
        .get("overflow")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !overflow.is_empty() {
        let list = overflow
            .iter()
            .map(|item| {
                let right = item.get("right").and_then(Value::as_f64).unwrap_or(0.0);
                format!("{} (ends at {right:.0}px)", describe(item))
            })
            .collect::<Vec<_>>();
        findings.push(format!(
            "Reaches past the {width}px screen: {}. Make it fit the column: let it wrap or stack, give it max-width:100%, or put a fixed-width mockup in a .gx-frame (or <gx-wide>) so it scrolls sideways in its own box.",
            join(&list)
        ));
    }
    findings
}

/// Non-blocking adjustments the kit made at `width` (stacked grids, nowrap pills, scrollers).
fn fit_notes(_width: u32, report: &Value) -> Vec<String> {
    let mut findings = Vec::new();
    let Some(fit) = report.get("fit").filter(|fit| !fit.is_null()) else {
        return findings;
    };
    let entries = |key: &str| -> Vec<String> {
        fit.get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().map(describe).collect())
            .unwrap_or_default()
    };
    let stacked = entries("stacked");
    if !stacked.is_empty() {
        findings.push(format!(
            "The kit stacked side-by-side columns that did not fit: {}. Write a stacking rule yourself (.gx-grid, or @media (max-width:600px) {{ grid-template-columns: 1fr }}) so the page reads the same without the kit's help.",
            join(&stacked)
        ));
    }
    let nowrap = entries("nowrap");
    if !nowrap.is_empty() {
        findings.push(format!(
            "The kit kept pills from breaking mid-word: {}. Give pills, chips and badges white-space:nowrap and flex:none.",
            join(&nowrap)
        ));
    }
    let scroll = entries("scroll");
    if !scroll.is_empty() {
        findings.push(format!(
            "Scrolls sideways inside its own box (with a fade at the edge): {}. Fine for a fixed-width mockup of a real screen; anything else should wrap or stack to the column instead.",
            join(&scroll)
        ));
    }
    findings
}

/// What to tell the agent about one width, from the probe's answer.
pub(crate) fn page_findings(width: u32, report: &Value) -> Vec<String> {
    let mut findings = overflow_findings(width, report);
    findings.extend(fit_notes(width, report));
    findings
}

/// Whether the page had no `<gx-page>` or `<gx-questions>`, so Ghostex gave it the 720px column
/// itself (`window.__ghostexFit.autoColumn`, visual_pages/fit.rs).
pub(crate) fn auto_column(report: &Value) -> bool {
    report.pointer("/fit/autoColumn").and_then(Value::as_bool) == Some(true)
}

/// What the kit adjusted that needs no fix (`ghostex visual check` says it; `ghostex show` does
/// not, since the page reads well as it is).
pub(crate) fn kit_notes(report: &Value) -> Vec<String> {
    let widened = report
        .pointer("/fit/widened")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(describe).collect::<Vec<_>>())
        .unwrap_or_default();
    if widened.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "The kit gave columns more room so what they hold fits (a mockup, or a value's longest word), which puts fewer side by side: {}. Fine as it is; to choose the width yourself, set --gx-option-min, --gx-grid-min or --gx-stat-min on the row (for a mockup: its width plus the card's padding).",
        join(&widened)
    )]
}

/// What the page itself gets wrong at one size (`problems` from `INSPECT`): one finding per kind of
/// problem, saying how to fix it, then each place it happens by its CSS selector (on its own
/// indented line). Empty when the page fits.
pub(crate) fn problem_findings(report: &Value) -> Vec<String> {
    let Some(problems) = report.get("problems").filter(|value| value.is_object()) else {
        return Vec::new();
    };
    let list = |key: &str| {
        problems
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let px = |item: &Value, key: &str| item.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let said = |item: &Value, key: &str| match text(item, key) {
        said if said.is_empty() => String::new(),
        said if said.contains('"') => format!(" ({said})"),
        said => format!(" (\"{said}\")"),
    };
    let group = |head: &str, lines: Vec<String>| -> Option<String> {
        (!lines.is_empty()).then(|| {
            let mut finding = head.to_string();
            for line in lines {
                finding.push_str("\n    ");
                finding.push_str(&line);
            }
            finding
        })
    };
    let mut findings = Vec::new();
    findings.extend(group(
        "Overflows its box, over whatever is beside it. Let it shrink and wrap (min-width:0 on grid and flex children, overflow-wrap:anywhere on long words, no white-space:nowrap on long values), give it max-width:100%, or put a fixed-width mockup in a .gx-frame so it scrolls in its own box:",
        list("spill")
            .iter()
            .map(|item| {
                format!(
                    "`{}`{}, {:.0}px wide: {} reaches {:.0}px past its edge",
                    text(item, "element"),
                    said(item, "text"),
                    px(item, "width"),
                    text(item, "culprit"),
                    px(item, "past"),
                )
            })
            .collect(),
    ));
    findings.extend(group(
        "Cut off by overflow:hidden. Let the content wrap or fit the box, or end the cut with text-overflow:ellipsis:",
        list("clipped")
            .iter()
            .map(|item| {
                format!(
                    "`{}`{} hides {:.0}px of {}",
                    text(item, "element"),
                    said(item, "text"),
                    px(item, "past"),
                    text(item, "culprit"),
                )
            })
            .collect(),
    ));
    findings.extend(group(
        "Can't be scrolled to: a box scrolls sideways, but part of its content starts left of where scrolling begins. Use justify-content:safe center (or flex-start) in a box that scrolls:",
        list("unreachable")
            .iter()
            .map(|item| {
                format!(
                    "`{}`: {} starts {:.0}px left of it",
                    text(item, "element"),
                    text(item, "culprit"),
                    px(item, "past"),
                )
            })
            .collect(),
    ));
    findings.extend(group(
        "Sits off centre with one side empty (a second column that did not fit wraps under the first). Centre the mockups (justify-content:center, or margin-inline:auto on a fixed width), or size the columns to fit:",
        list("offcentre")
            .iter()
            .map(|item| {
                format!(
                    "`{}`{}, {:.0}px wide: its mockups fill {:.0}px, with {:.0}px empty on the left and {:.0}px on the right",
                    text(item, "element"),
                    said(item, "text"),
                    px(item, "width"),
                    px(item, "filled"),
                    px(item, "left"),
                    px(item, "right"),
                )
            })
            .collect(),
    ));
    let overlaps = list("overlap");
    let (pill_at_end, overlaps): (Vec<_>, Vec<_>) = overlaps
        .iter()
        .partition(|item| item.get("end").and_then(Value::as_bool) == Some(true));
    let (fixed, text_over): (Vec<_>, Vec<_>) = overlaps
        .into_iter()
        .partition(|item| item.get("fixed").and_then(Value::as_bool) == Some(true));
    let over = |items: Vec<&Value>| {
        items
            .into_iter()
            .map(|item| {
                format!(
                    "`{}`{} over `{}`{}",
                    text(item, "element"),
                    said(item, "text"),
                    text(item, "other"),
                    said(item, "otherText"),
                )
            })
            .collect::<Vec<_>>()
    };
    findings.extend(group(
        "Text drawn over other text. Let each text wrap inside its own box (min-width:0, overflow-wrap:anywhere) or give the boxes room to stack:",
        over(text_over),
    ));
    findings.extend(group(
        "A box fixed to the screen covers text. Give it room of its own, or move it off the content:",
        over(fixed),
    ));
    findings.extend(group(
        "Scrolled to the end, the send bar or the answered pill covers content. The kit leaves room for it after the page's last box, so something reaches into that room (a fixed height on html or body, or a box placed at the bottom):",
        over(pill_at_end),
    ));
    findings.extend(blank_finding(problems.get("ink")));
    findings
}

/// Words and controls that start far left of the page's text and of the mockups they belong to
/// (`adrift` in `INSPECT`), each named once, at the first size that shows it. A warning, never a
/// refusal: the page still reads.
pub(crate) fn adrift_findings(results: &[PageCheckResult]) -> Vec<String> {
    let mut named = Vec::new();
    let mut findings = Vec::new();
    for result in results {
        let items = result
            .report
            .pointer("/problems/adrift")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in items {
            let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
            let element = text("element").to_string();
            if named.contains(&element) {
                continue;
            }
            findings.push(format!(
                "{}: `{element}` (\"{}\") starts {:.0}px left of the page's text and of what it belongs to. Ghostex lines these up inside <gx-wide> unless the page's own CSS holds them: drop the margin or position it sets there, or start it at the text column with margin-left:max(0px,(100% - var(--gx-text-width))/2).",
                screen_label(result.width, result.text_scale),
                text("text"),
                item.get("past").and_then(Value::as_f64).unwrap_or(0.0),
            ));
            named.push(element);
        }
    }
    findings
}

/// Solid boxes in normal flow with floating elevation (`z-index > 0` and shadow) that cover text
/// without spilling out of their container (`overlapHints` in `INSPECT`), each pair named once at
/// the first size that shows it. A hint, never a refusal: check the screenshot to confirm whether
/// the box is meant to float over the covered text.
pub(crate) fn overlap_hint_findings(results: &[PageCheckResult]) -> Vec<String> {
    let mut named = Vec::new();
    let mut findings = Vec::new();
    for result in results {
        let items = result
            .report
            .pointer("/problems/overlapHints")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in items {
            let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
            let element = text("element");
            let other = text("other");
            let key = format!("{element}|{other}");
            if named.contains(&key) {
                continue;
            }
            let said = |val: &str| match val {
                "" => String::new(),
                s if s.contains('"') => format!(" ({s})"),
                s => format!(" (\"{s}\")"),
            };
            findings.push(format!(
                "{}: `{element}`{} covers `{other}`{} in normal flow (elevated with z-index and shadow). If it is meant to float like a menu, give it position:absolute; if it slid over the text by accident, give the boxes room to stack.",
                screen_label(result.width, result.text_scale),
                said(text("text")),
                said(text("otherText")),
            ));
            named.push(key);
        }
    }
    findings
}

/// A page that shows the reader none of its text (and no picture in its place) reads as blank.
///
/// CDXC:SessionChat 2026-12-07 WHY:
/// A status page with its words in the HTML reached the user as "completely blank"; the other checks only look at boxes that overflow or overlap, so nothing ever asked whether the words show. Words that are hidden, see-through, drawn in the colour of the solid box behind them, or placed off the page count as not shown; a colour the check cannot read counts as shown, so it never refuses a page it cannot judge.
fn blank_finding(ink: Option<&Value>) -> Option<String> {
    let ink = ink.filter(|ink| ink.is_object())?;
    let count = |key: &str| ink.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    if count("shown") > 0.0 {
        return None;
    }
    if count("text") > 0.0 {
        return Some("The page shows none of its text: every word is hidden (display:none, visibility:hidden or opacity:0 on it or a box around it), see-through, the same colour as the box behind it, or placed off the page. Make the text visible.".to_string());
    }
    (ink.get("media").and_then(Value::as_bool) != Some(true)).then(|| {
        "The page shows nothing: it has no text and no picture, chart or frame. Put what the page is about in it.".to_string()
    })
}

/// The questions that sit under mockups although none of the mockups got a Pick button, from the
/// kit's report (`window.__ghostexKit.untied`, visual_pages/kit.rs `autoTie`): the author ties them
/// before sending, since the reader would have to scroll down to the question to pick.
///
/// CDXC:SessionChat 2026-10-30 DECISION:
/// User: "PLEASE for inline htmls we must show the pick button on the top right so i can pick one easily instead of having to pick below". The kit ties untied variants itself where it can; when it cannot, `ghostex show` and `ghostex visual check` say so plainly, naming the question.
///
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User picked "Built-in builder + stricter checker" (Q641) after a page asked A/B choices under one stacked picture: `ghostex visual check` now fails (no longer warns) on a question left without Pick buttons, including lettered choices under one combined picture (`combined` in the kit's report), and points at `ghostex visual build`, which writes option pages that always have them. Supersedes "a warning, never a refusal" above for the check.
pub(crate) fn pick_findings(report: &Value) -> Vec<String> {
    report
        .pointer("/kit/untied")
        .and_then(Value::as_array)
        .map(|questions| {
            questions
                .iter()
                .map(|question| {
                    let text = |key: &str| {
                        question
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                    };
                    let title = text("title");
                    let tag = text("tag");
                    let key = text("question").unwrap_or("a question");
                    let name = match (tag, title) {
                        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
                        (None, Some(title)) => format!("\"{title}\""),
                        (Some(tag), None) => tag.to_string(),
                        (None, None) => format!("\"{key}\""),
                    };
                    let asked = tag.unwrap_or(key);
                    if question.get("combined").and_then(Value::as_bool) == Some(true) {
                        return format!(
                            "{name} asks between lettered options under one combined picture, so the reader can't pick an option where it is drawn. Draw each option in its own card in a .gx-options row: <section data-question=\"{asked}\" data-choice=\"<the choice's value>\"> holding its heading and its own picture, a <span class=\"gx-ribbon\">Recommended</span> on the recommended one, and the <gx-question> right below the row. `ghostex visual build` writes this for you from a short spec."
                        );
                    }
                    format!(
                        "{name} sits under mockups but none of them got a Pick button, so the reader has to scroll down to the question to choose. Put data-question=\"{asked}\" and data-choice=\"<the choice's letter or label>\" on each variant's section (the element holding its heading and mockup), or start each variant's heading with its choice's letter (\"A. Tabs\") or exactly its label."
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The questions that list again, as their choices, the items the page shows above them, from the
/// kit's report (`window.__ghostexKit.repeated`, visual_pages/kit.rs `repeatedLists`): the reader
/// would read a row, scroll down to find it in the question, pick, and scroll back. `ghostex visual
/// check` fails on them; `ghostex show` warns.
///
/// CDXC:SessionChat 2026-11-20 DECISION:
/// User: "I want ALWAYS to add the pick buttons there on the same row instead of having to scroll down to pick from there, that makes no sense at all." So the check refuses a page whose question repeats its rows, and says how to put the picks on them (`data-pick`, `<gx-pick>`; the kit's `bindRows`).
pub(crate) fn repeated_findings(report: &Value) -> Vec<String> {
    report
        .pointer("/kit/repeated")
        .and_then(Value::as_array)
        .map(|questions| {
            questions
                .iter()
                .map(|question| {
                    let text = |key: &str| {
                        question
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                    };
                    let tag = text("tag");
                    let asked = tag.or(text("question")).unwrap_or("Q1");
                    let name = match (tag, text("title")) {
                        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
                        (_, Some(title)) => format!("\"{title}\""),
                        (Some(tag), None) => tag.to_string(),
                        (None, None) => "A question".to_string(),
                    };
                    let items: Vec<&str> = question
                        .get("items")
                        .and_then(Value::as_array)
                        .map(|items| items.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    let first = items.first().copied().unwrap_or("FB-1");
                    format!(
                        "{name} repeats {} items listed above it ({}), so the reader scrolls between a row and its pick. Put the picks on the rows: data-question=\"{asked}\" on the list and data-pick=\"{first}\" on each row (or write each item as <gx-pick value=\"{first}\"> with Markdown inside), and drop the question's <gx-choice> lines: the kit makes them from the rows.",
                        items.len(),
                        items.join(", ")
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The questions and option cards a reader could not pick from, from the kit's report
/// (`window.__ghostexKit`, visual_pages/kit.rs `addCardChoices`, `bindOptions`, `looseCards`): a
/// question with no `<gx-choice>` (`made` when the kit made its choices from the cards tied to it,
/// `empty` when it was left with only "Other"), a tied card whose question or choice does not exist
/// (`orphans`), and an option card with no Pick button (`loose`). Each line says the markup that
/// fixes it. `ghostex visual check` fails on them; `ghostex show` warns.
///
/// CDXC:SessionChat 2026-11-26 DECISION:
/// User, on a page whose two option cards sat above a question that listed no choice, so the cards had no Pick button and the question offered only "Other / none of these" (and `ghostex visual check` had passed it): "You sent me this question with 2 choices but without the ability to pick :( please fix this so it never happens again". The kit now makes such a question's choices from its cards, and the check refuses the page anyway, since older Ghostex versions make no choices from cards and only the written `<gx-choice>` lines are the documented way.
pub(crate) fn card_findings(report: &Value) -> Vec<String> {
    let list = |key: &str| {
        report
            .pointer(&format!("/kit/{key}"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let name = |item: &Value| match (text(item, "tag"), text(item, "title")) {
        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
        (None, Some(title)) => format!("\"{title}\""),
        (Some(tag), None) => tag,
        (None, None) => format!(
            "\"{}\"",
            text(item, "question").unwrap_or_else(|| "a question".to_string())
        ),
    };
    let mut findings = Vec::new();
    for question in list("made") {
        let choices: Vec<String> = question
            .get("choices")
            .and_then(Value::as_array)
            .map(|choices| {
                choices
                    .iter()
                    .map(|choice| {
                        let value = text(choice, "value").unwrap_or_default();
                        let label = text(choice, "label").unwrap_or_else(|| value.clone());
                        let recommended = if choice
                            .get("recommended")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            " recommended"
                        } else {
                            ""
                        };
                        format!(
                            "<gx-choice value=\"{}\"{recommended}>{}<small>its trade-off in one line</small></gx-choice>",
                            attr(&value),
                            html(&label)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        findings.push(format!(
            "{} lists no <gx-choice>, so older Ghostex versions show its {} cards with no Pick button and the question with no choices. Write one <gx-choice> per card inside the <gx-question>, in the cards' order, its value exactly the card's data-choice: {}",
            name(&question),
            choices.len(),
            choices.join(" ")
        ));
    }
    for question in list("empty") {
        let asked = text(&question, "tag")
            .or_else(|| text(&question, "question"))
            .unwrap_or_else(|| "Q1".to_string());
        findings.push(format!(
            "{} has no choices of its own, so the reader sees no options to pick. Write one <gx-choice value=\"…\">Label<small>one line</small></gx-choice> per option inside the <gx-question>; for option cards above it, also put data-question=\"{asked}\" and data-choice=\"<that choice's value>\" on each card (the element holding its heading). If it asks for words, not a pick, give it type=\"text\".",
            name(&question)
        ));
    }
    for card in list("orphans") {
        let asked = text(&card, "question").unwrap_or_default();
        let wanted = text(&card, "choice").unwrap_or_default();
        let label = text(&card, "label").unwrap_or_else(|| wanted.clone());
        let found = card.get("found").and_then(Value::as_bool).unwrap_or(false);
        if found {
            let choices: Vec<String> = card
                .get("choices")
                .and_then(Value::as_array)
                .map(|choices| {
                    choices
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|value| format!("\"{value}\""))
                        .collect()
                })
                .unwrap_or_default();
            findings.push(format!(
                "The card \"{label}\" has data-choice=\"{wanted}\", but {} has no such choice (its choices: {}), so the card got no Pick button. Set data-choice to one of those values, or add <gx-choice value=\"{}\">{}</gx-choice> to the question.",
                name(&card),
                if choices.is_empty() { "none".to_string() } else { choices.join(", ") },
                attr(&wanted),
                html(&label)
            ));
        } else {
            findings.push(format!(
                "The card \"{label}\" has data-question=\"{asked}\", but no <gx-question> has that tag, name or title, so the card got no Pick button. Set data-question to the tag of the question it answers (for example data-question=\"Q1\" for <gx-question tag=\"Q1\">), or write that question under the cards."
            ));
        }
    }
    for card in list("loose") {
        let label = text(&card, "label").unwrap_or_else(|| "an option card".to_string());
        let ribbon = card.get("ribbon").and_then(Value::as_bool).unwrap_or(false);
        findings.push(format!(
            "The option card \"{label}\"{} looks pickable but has no Pick button, because no question is tied to it. Put data-question=\"<the question's tag>\" and data-choice=\"<its choice's value>\" on the card and list that <gx-choice> in the question under it; if the cards are not options to pick from, use a .gx-grid of .gx-card instead of .gx-options{}.",
            if ribbon { " (marked Recommended)" } else { "" },
            if ribbon { " and drop the .gx-ribbon" } else { "" }
        ));
    }
    findings
}

/// `text` safe inside a double-quoted HTML attribute.
fn attr(text: &str) -> String {
    html(text).replace('"', "&quot;")
}

/// `text` safe as HTML text.
fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn describe(item: &Value) -> String {
    let element = item
        .get("element")
        .and_then(Value::as_str)
        .unwrap_or("an element");
    match item
        .get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        Some(text) => format!("{element} \"{text}\""),
        None => element.to_string(),
    }
}

/// At most six items, then how many more.
fn join(items: &[String]) -> String {
    const SHOWN: usize = 6;
    let mut text = items
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > SHOWN {
        text.push_str(&format!(" and {} more", items.len() - SHOWN));
    }
    text
}

/// Where a size's screenshot goes: `--out` as given for one size, with `-<width>` (and
/// `-text<percent>` for large text) before the extension for several, else beside the system's
/// temporary files.
pub(crate) fn screenshot_path(
    page: &Path,
    out: Option<&Path>,
    width: u32,
    text_scale: f64,
    several: bool,
) -> PathBuf {
    let size = if is_large_text(text_scale) {
        format!("{width}-text{:.0}", text_scale * 100.0)
    } else {
        width.to_string()
    };
    match out {
        Some(out) if !several => out.to_path_buf(),
        Some(out) => {
            let stem = out
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            out.with_file_name(format!("{stem}-{size}.png"))
        }
        None => {
            let stem = page
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            std::env::temp_dir()
                .join("ghostex-visuals")
                .join(format!("{stem}-{size}.png"))
        }
    }
}

/// The file for part `n` (from 1) of a long screenshot: the path itself for the first part,
/// `-part<n>` before the extension for the rest.
fn part_path(out: &Path, n: usize) -> PathBuf {
    if n == 1 {
        return out.to_path_buf();
    }
    let stem = out
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    out.with_file_name(format!("{stem}-part{n}.png"))
}

fn absolute(file: &str) -> PathBuf {
    let path = PathBuf::from(file);
    if path.is_absolute() {
        return path;
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(&path))
        .unwrap_or(path)
}

/// A Chromium browser to check with: the `GHOSTEX_CHROME` of this process's own environment
/// (gxserver's, never a caller's) when set, else a standalone headless shell
/// when installed (no Dock icon on macOS, no 2 GB code-sign bundle copy), else the usual install
/// places.
fn chrome_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GHOSTEX_CHROME")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    {
        return Some(path);
    }
    chrome_candidates().into_iter().find(|path| path.is_file())
}

fn chrome_candidates() -> Vec<PathBuf> {
    let mut candidates = headless_shell_candidates();
    if cfg!(target_os = "macos") {
        let apps = [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Chromium.app/Contents/MacOS/Chromium",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        let mut roots = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Applications"));
        }
        for root in &roots {
            for app in apps {
                candidates.push(root.join(app));
            }
        }
    } else if cfg!(windows) {
        let programs = [
            "Google/Chrome/Application/chrome.exe",
            "Microsoft/Edge/Application/msedge.exe",
            "BraveSoftware/Brave-Browser/Application/brave.exe",
            "Chromium/Application/chrome.exe",
        ];
        for root in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(root) {
                for program in programs {
                    candidates.push(PathBuf::from(&root).join(program));
                }
            }
        }
    } else {
        let names = [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ];
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                for name in names {
                    candidates.push(dir.join(name));
                }
            }
        }
    }
    candidates
}

/// Standalone `chrome-headless-shell` builds (Playwright cache, Puppeteer cache, PATH), newest
/// first. On macOS this avoids launching `Google Chrome.app`, so LaunchServices never flashes a
/// Dock icon and Chrome never clones its 2 GB bundle.
fn headless_shell_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let subpaths: &[&str] = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            &[
                "chrome-headless-shell-mac-arm64/chrome-headless-shell",
                "chrome-headless-shell-mac-x64/chrome-headless-shell",
                "chrome-headless-shell-mac/chrome-headless-shell",
                "chrome-mac/headless_shell",
            ]
        } else {
            &[
                "chrome-headless-shell-mac-x64/chrome-headless-shell",
                "chrome-headless-shell-mac-arm64/chrome-headless-shell",
                "chrome-headless-shell-mac/chrome-headless-shell",
                "chrome-mac/headless_shell",
            ]
        }
    } else if cfg!(windows) {
        &[
            "chrome-headless-shell-win64/chrome-headless-shell.exe",
            "chrome-headless-shell-win32/chrome-headless-shell.exe",
            "chrome-win/headless_shell.exe",
        ]
    } else if cfg!(target_arch = "aarch64") {
        &[
            "chrome-headless-shell-linux-arm64/chrome-headless-shell",
            "chrome-headless-shell-linux64/chrome-headless-shell",
            "chrome-linux/headless_shell",
        ]
    } else {
        &[
            "chrome-headless-shell-linux64/chrome-headless-shell",
            "chrome-headless-shell-linux-arm64/chrome-headless-shell",
            "chrome-linux/headless_shell",
        ]
    };

    // 1. Playwright browser caches (newest revision first).
    let mut playwright_roots = Vec::new();
    if let Some(env_path) = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH") {
        if !env_path.is_empty() && env_path != "0" {
            playwright_roots.push(PathBuf::from(env_path));
        }
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            playwright_roots.push(home.join("Library/Caches/ms-playwright"));
            playwright_roots.push(home.join(".cache/ms-playwright"));
        }
    } else if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            playwright_roots.push(PathBuf::from(local).join("ms-playwright"));
        }
    } else {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
            if !xdg.is_empty() {
                playwright_roots.push(PathBuf::from(xdg).join("ms-playwright"));
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            playwright_roots.push(PathBuf::from(home).join(".cache/ms-playwright"));
        }
    }
    for root in playwright_roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut revisions: Vec<(u64, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let rev = name
                    .to_str()?
                    .strip_prefix("chromium_headless_shell-")?
                    .parse::<u64>()
                    .ok()?;
                Some((rev, entry.path()))
            })
            .collect();
        revisions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, dir) in revisions {
            for subpath in subpaths {
                candidates.push(dir.join(subpath));
            }
        }
    }

    // 2. Puppeteer browser caches (newest version first).
    let mut puppeteer_roots = Vec::new();
    if let Some(env_path) = std::env::var_os("PUPPETEER_CACHE_DIR") {
        if !env_path.is_empty() {
            puppeteer_roots.push(PathBuf::from(env_path));
        }
    }
    if cfg!(windows) {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            puppeteer_roots.push(PathBuf::from(profile).join(".cache/puppeteer"));
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        puppeteer_roots.push(PathBuf::from(home).join(".cache/puppeteer"));
    }
    for root in puppeteer_roots {
        let shell_root = root.join("chrome-headless-shell");
        let Ok(entries) = std::fs::read_dir(&shell_root) else {
            continue;
        };
        let mut versions: Vec<(Vec<u64>, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let key = version_sort_key(name.to_str()?);
                Some((key, entry.path()))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, dir) in versions {
            for subpath in subpaths {
                candidates.push(dir.join(subpath));
            }
        }
    }

    // 3. Standalone binary on PATH (and Homebrew bins on macOS for GUI-launched callers).
    let bin_names: &[&str] = if cfg!(windows) {
        &["chrome-headless-shell.exe", "headless_shell.exe"]
    } else {
        &["chrome-headless-shell", "headless_shell"]
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in bin_names {
                candidates.push(dir.join(name));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            for name in bin_names {
                candidates.push(Path::new(dir).join(name));
            }
        }
    }

    candidates
}

fn version_sort_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

/// Throwaway scratch folder for one page check; cleans up identifiable leftovers from earlier
/// crashed runs on creation, and retries removal on drop so transient Chrome file locks never
/// strand the profile folder.
struct ScratchDir(Option<tempfile::TempDir>);

impl ScratchDir {
    fn new() -> CliResult<Self> {
        let dir = tempfile::Builder::new()
            .prefix(SCRATCH_PREFIX)
            .tempdir()
            .map_err(|error| {
                CliError::Other(format!("Could not make a scratch folder: {error}"))
            })?;
        let _ = std::fs::write(
            dir.path().join(OWNER_PID_FILE),
            std::process::id().to_string(),
        );
        cleanup_stale_scratch_dirs(dir.path());
        Ok(Self(Some(dir)))
    }

    fn path(&self) -> &Path {
        self.0
            .as_ref()
            .expect("scratch directory exists while alive")
            .path()
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let Some(dir) = self.0.take() else {
            return;
        };
        let path = dir.path().to_path_buf();
        remove_singleton_socket_dir(&path.join("profile"));
        if dir.close().is_err() {
            for _ in 0..10 {
                if !path.exists() {
                    break;
                }
                if std::fs::remove_dir_all(&path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Removes stale `ghostex-page-check-*` folders left in `temp_dir` by earlier killed or crashed
/// runs, without touching the current run or any live concurrent check.
fn cleanup_stale_scratch_dirs(current: &Path) {
    let temp_dir = std::env::temp_dir();
    let Ok(entries) = std::fs::read_dir(&temp_dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path == current {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(SCRATCH_PREFIX) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        if !is_scratch_dir_stale(&path) {
            continue;
        }
        remove_singleton_socket_dir(&path.join("profile"));
        let _ = std::fs::remove_dir_all(&path);
    }
}

fn is_scratch_dir_stale(dir: &Path) -> bool {
    if let Ok(text) = std::fs::read_to_string(dir.join(OWNER_PID_FILE)) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            return !is_pid_alive(pid);
        }
    }
    #[cfg(unix)]
    if let Ok(target) = std::fs::read_link(dir.join("profile").join("SingletonLock")) {
        if let Some(pid) = target
            .to_string_lossy()
            .rsplit('-')
            .next()
            .and_then(|value| value.parse::<u32>().ok())
        {
            return !is_pid_alive(pid);
        }
    }
    let modified = std::fs::metadata(dir).and_then(|meta| meta.modified()).ok();
    modified
        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
        .is_some_and(|age| age >= STALE_SCRATCH_AGE)
}

/// When Chrome exits abnormally on Unix, its `profile/SingletonSocket` symlink points to a
/// per-instance socket folder directly inside `temp_dir` (e.g. `com.google.Chrome.XXXXXX`).
/// Remove that folder when we know its owning check is finished or dead.
fn remove_singleton_socket_dir(profile: &Path) {
    #[cfg(unix)]
    {
        let Ok(target) = std::fs::read_link(profile.join("SingletonSocket")) else {
            return;
        };
        let Some(socket_dir) = target.parent() else {
            return;
        };
        let temp_dir = std::env::temp_dir();
        let Ok(temp_canon) = std::fs::canonicalize(&temp_dir) else {
            return;
        };
        let Ok(parent_canon) = socket_dir
            .parent()
            .ok_or(())
            .and_then(|p| std::fs::canonicalize(p).map_err(|_| ()))
        else {
            return;
        };
        if parent_canon != temp_canon {
            return;
        }
        let Some(name) = socket_dir.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        let browser_socket = name.starts_with("com.google.Chrome.")
            || name.starts_with("org.chromium.")
            || name.starts_with("com.microsoft.edgemac.")
            || name.starts_with("com.brave.Browser.");
        if browser_socket {
            let _ = std::fs::remove_dir_all(socket_dir);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
    }
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: `kill(pid, 0)` only checks process existence without sending a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: Win32 handle opened for query-only and closed immediately below.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
        unsafe { CloseHandle(handle) };
        ok != 0 && exit_code == STILL_ACTIVE as u32
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_files_are_pages() {
        assert!(is_page_file("mockup.html"));
        assert!(is_page_file("/a/B.HTM"));
        assert!(!is_page_file("chart.json"));
        assert!(!is_page_file("-"));
    }

    #[test]
    fn a_page_that_fits_has_no_findings() {
        let report = json!({"page":true,"docWidth":390,"fit":{"width":390,"stacked":[],"nowrap":[],"scroll":[],"overflow":[]}});
        assert!(page_findings(390, &report).is_empty());
    }

    #[test]
    fn what_the_kit_fitted_is_reported_with_how_to_fix_it() {
        let report = json!({"page":true,"fit":{
            "stacked":[{"element":"div.grid","text":"Today Proposed"}],
            "nowrap":[{"element":"span.pill","text":"Workers 2"}],
            "scroll":[{"element":"div.card","text":"Editing links.rs"}],
            "overflow":[]}});
        let findings = page_findings(390, &report);
        assert_eq!(findings.len(), 3);
        assert!(findings[0].contains("div.grid \"Today Proposed\""));
        assert!(findings[0].contains("stacking rule"));
        assert!(findings[1].contains("span.pill \"Workers 2\""));
        assert!(findings[1].contains("white-space:nowrap"));
        assert!(findings[2].contains("div.card"));
    }

    #[test]
    fn content_past_the_screen_comes_first_with_where_it_ends() {
        let report = json!({"page":true,"fit":{"stacked":[{"element":"div.grid"}],"nowrap":[],"scroll":[],
            "overflow":[{"element":"div.phone","text":"","right":612}]}});
        let findings = page_findings(390, &report);
        assert!(findings[0].starts_with("Reaches past the 390px screen: div.phone (ends at 612px)"));
        assert!(findings[1].contains("div.grid"));
    }

    #[test]
    fn a_page_without_the_kit_is_judged_by_its_width() {
        let wide = json!({"page":true,"fit":null,"docWidth":694});
        assert_eq!(page_findings(390, &wide).len(), 1);
        let fits = json!({"page":true,"fit":null,"docWidth":390});
        assert!(page_findings(390, &fits).is_empty());
    }

    #[test]
    fn long_lists_are_cut_short() {
        let items = (0..9).map(|n| format!("e{n}")).collect::<Vec<_>>();
        assert_eq!(join(&items), "e0, e1, e2, e3, e4, e5 and 3 more");
    }

    #[test]
    fn screenshots_get_the_width_when_several_are_taken() {
        let page = Path::new("/w/mock.html");
        assert_eq!(
            screenshot_path(page, Some(Path::new("/o/shot.png")), 390, 1.0, false),
            PathBuf::from("/o/shot.png")
        );
        assert_eq!(
            screenshot_path(page, Some(Path::new("/o/shot.png")), 390, 1.0, true),
            PathBuf::from("/o/shot-390.png")
        );
        assert!(
            screenshot_path(page, None, 1280, 1.0, true).ends_with("ghostex-visuals/mock-1280.png")
        );
        assert!(screenshot_path(page, None, 900, 1.3, true)
            .ends_with("ghostex-visuals/mock-900-text130.png"));
    }

    /// The kit's phone fit (visual_pages/fit.rs) in a real browser: a fixed two-column grid, pills
    /// that wrap and a fixed-width mockup. Runs only where a Chrome is installed.
    #[test]
    fn the_kit_fits_a_wide_page_to_a_phone_and_leaves_the_computer_alone() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        let page = dir.path().join("wide.html");
        std::fs::write(
            &page,
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Wide</title>
<style>body{padding:20px}.two{display:grid;grid-template-columns:1fr 1fr;gap:14px}
.row{display:flex;gap:8px;white-space:nowrap}.pill{display:inline-flex;padding:0 10px;border:1px solid;border-radius:13px}
.phone{width:600px;height:40px}</style></head><body><gx-page>
<header><h1>Wide</h1></header>
<div class="two"><div class="row">A row that is long enough to overflow a phone column</div><div class="row">Another long row of words here</div></div>
<div class="bar" style="display:flex;gap:6px"><span class="pill">Workers 2</span><span class="pill">SPX-123 +2</span><span class="pill">Resources 3</span><span class="pill">Tasks 6/11</span><span class="pill">Workers 1</span><span class="pill">3 suggested</span></div>
<div class="phone">fixed-width mockup</div>
</gx-page></body></html>"#,
        )
        .expect("the page");
        let checks = [PHONE_WIDTH, DESKTOP_WIDTH].map(|width| PageCheck {
            width,
            text_scale: 1.0,
            light: false,
            screenshot: None,
            screen: None,
        });
        let results = check_page(&page, &checks).expect("the check");
        let fit = |index: usize, key: &str| {
            results[index].report["fit"][key]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        let phone = &results[0].report;
        assert!(phone["docWidth"].as_f64().unwrap() <= f64::from(PHONE_WIDTH) + 1.0);
        assert!(fit(0, "overflow").is_empty(), "{phone}");
        assert_eq!(fit(0, "stacked").len(), 1, "{phone}");
        assert!(fit(0, "nowrap").len() >= 2, "{phone}");
        assert!(
            fit(0, "scroll")
                .iter()
                .any(|item| item["element"] == "div.phone"),
            "{phone}"
        );
        let computer = &results[1].report;
        assert!(
            fit(1, "stacked").is_empty() && fit(1, "nowrap").is_empty(),
            "{computer}"
        );
        assert!(fit(1, "overflow").is_empty(), "{computer}");
    }

    /// Opens a page the way `ghostex show` would publish it in a headless Chrome at the computer's
    /// width, then evaluates the expression there. `None` where no Chrome is installed.
    fn eval_in_page(body: &str, expression: &str) -> Option<Value> {
        let chrome = chrome_binary().or_else(|| {
            eprintln!("skipped: no Chrome to check pages with");
            None
        })?;
        let dir = tempfile::tempdir().expect("a scratch folder");
        let html = format!(
            "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\"><title>Pick</title></head><body>{body}</body></html>"
        );
        let prepared = prepare_page(&html, dir.path()).expect("a prepared page");
        // As every real check: browsers that all start at once can take longer than one may.
        let _turn = limits::Turn::take().expect("a turn");
        let gate = Gate::open(&prepared.html).expect("a gate");
        let mut browser = Browser::start(
            &chrome,
            &dir.path().join("profile"),
            &gate,
            Instant::now() + limits::RUN_TIME_LIMIT,
        )
        .expect("a browser");
        browser
            .call(
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": DESKTOP_WIDTH, "height": 900, "deviceScaleFactor": 1, "mobile": false }),
            )
            .expect("a window size");
        browser
            .call("Page.navigate", json!({ "url": gate.page_url() }))
            .expect("the page opens");
        let deadline = Instant::now() + LOAD_TIMEOUT;
        loop {
            let answer = browser
                .call(
                    "Runtime.evaluate",
                    json!({ "expression": PROBE, "awaitPromise": true, "returnByValue": true }),
                )
                .expect("the probe");
            if answer
                .pointer("/result/value/page")
                .and_then(Value::as_bool)
                == Some(true)
            {
                break;
            }
            assert!(Instant::now() < deadline, "the page did not load");
            std::thread::sleep(Duration::from_millis(150));
        }
        let answer = browser
            .call(
                "Runtime.evaluate",
                json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
            )
            .expect("the expression");
        let text = answer
            .pointer("/result/value")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("no answer: {answer}"));
        Some(serde_json::from_str(text).expect("JSON"))
    }

    /// What the kit tied and what is on the page, as JSON text.
    const PICKS: &str = r#"JSON.stringify({kit:window.__ghostexKit,picks:Array.prototype.map.call(document.querySelectorAll(".gx-pick"),function(p){var h=p.parentElement,n=h.querySelector(".gx-n");return{text:h.textContent.slice(n?n.textContent.length:0).replace(/Pick$/,"").trim(),tag:h.tagName,last:h.lastElementChild===p};})})"#;

    fn question(tag: &str, title: &str, choices: &[&str]) -> String {
        let choices = choices
            .iter()
            .map(|choice| format!("<gx-choice>{choice}</gx-choice>"))
            .collect::<String>();
        format!("<gx-question tag=\"{tag}\" title=\"{title}\">{choices}</gx-question>")
    }

    fn variants(headings: &[&str]) -> String {
        let sections = headings
            .iter()
            .map(|heading| {
                format!("<section><h3>{heading}</h3><div class=\"gx-frame\"><div style=\"width:300px;height:80px\">mockup</div></div></section>")
            })
            .collect::<String>();
        format!("<gx-wide>{sections}</gx-wide>")
    }

    fn pairs(list: &Value) -> Vec<(String, String)> {
        list.as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|item| {
                (
                    item["question"].as_str().unwrap_or_default().to_string(),
                    format!(
                        "{}={}",
                        item["heading"].as_str().unwrap_or_default(),
                        item["choice"].as_str().unwrap_or_default()
                    ),
                )
            })
            .collect()
    }

    /// The matching of untied variants to choices (visual_pages/kit.rs `autoTie`): by letter, by
    /// label, never for an ambiguous or unmatched heading, never for a heading of an earlier
    /// question, and not at all for a question that has tied variants.
    #[test]
    fn untied_variants_get_pick_buttons_only_where_the_match_is_certain() {
        let body = format!(
            "<gx-questions><header><h2>Header heading</h2></header>{q1v}{q1}{q2v}{q2}{q3v}{q3}{q4v}{q4}{q5v}{q5}{q6v}{q6}<h3>C. Stray after the last question</h3>{q7}</gx-questions>",
            q1v = variants(&[
                "A. Whatever the first looks like",
                "B. Something else again"
            ]),
            q1 = question("Q1", "Which layout?", &["Tabs", "One long page"]),
            q2v = variants(&["Compact", "Roomy"]),
            q2 = question("Q2", "How dense?", &["Compact", "Roomy"]),
            q3v = variants(&["A. Red", "A. Green"]),
            q3 = question("Q3", "Which colour?", &["Red", "Green"]),
            q4v = variants(&["Alpha", "Alpha"]),
            q4 = question("Q4", "Which name?", &["Alpha", "Beta"]),
            q5v = variants(&["Unrelated heading", "Another heading"]),
            q5 = question("Q5", "Which other?", &["One", "Two"]),
            q6v = "<section data-question=\"Q6\" data-choice=\"x\"><h3>A. Already tied</h3><div class=\"gx-frame\">m</div></section><section><h3>B. Not tied</h3><div class=\"gx-frame\">m</div></section>",
            q6 = question("Q6", "Which tied?", &["x", "y"]),
            q7 = question("Q7", "Anything with no mockups?", &["Yes", "No"]),
        );
        let Some(page) = eval_in_page(&body, PICKS) else {
            return;
        };
        let kit = &page["kit"];
        assert_eq!(
            pairs(&kit["auto"]),
            vec![
                (
                    "Which layout?".into(),
                    "A. Whatever the first looks like=a".into()
                ),
                ("Which layout?".into(), "B. Something else again=b".into()),
                ("How dense?".into(), "Compact=a".into()),
                ("How dense?".into(), "Roomy=b".into()),
                ("Which colour?".into(), "A. Red=a".into()),
            ],
            "{page}"
        );
        let untied = kit["untied"]
            .as_array()
            .expect("untied")
            .iter()
            .map(|item| item["tag"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(untied, vec!["Q4", "Q5"], "{page}");
        // Q6 is tied by its author: the kit leaves its other heading alone.
        assert_eq!(kit["tied"], 1, "{page}");
        let picks = page["picks"].as_array().expect("picks");
        let texts = picks
            .iter()
            .map(|pick| pick["text"].as_str().unwrap_or_default())
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            vec![
                "A. Whatever the first looks like",
                "B. Something else again",
                "Compact",
                "Roomy",
                "A. Red",
                "A. Already tied",
            ],
            "{page}"
        );
        // Each button is the last thing in its heading's row.
        assert!(picks
            .iter()
            .all(|pick| pick["last"] == true && pick["tag"] == "H3"));
        // The messages name the questions.
        let report = json!({ "kit": kit });
        let findings = pick_findings(&report);
        assert_eq!(findings.len(), 2);
        assert!(findings[0].contains("Q4 \"Which name?\""), "{findings:?}");
        assert!(findings[1].contains("data-question=\"Q5\""), "{findings:?}");
    }

    /// A tied heading's Pick button picks its choice and shows it picked in both places; clicking
    /// either one clears both.
    #[test]
    fn an_auto_tied_pick_and_its_choice_pick_and_clear_together() {
        let body = format!(
            "<gx-questions>{}{}</gx-questions>",
            variants(&["A. Tabs", "B. One long page"]),
            question("Q1", "Which layout?", &["Tabs", "One long page"])
        );
        let expression = r#"(function(){
          var picks=document.querySelectorAll(".gx-pick"),radios=Array.prototype.slice.call(document.querySelectorAll(".gx-choices .gx-choice")),log=[];
          function state(){return Array.prototype.map.call(picks,function(p){return p.getAttribute("aria-pressed")+":"+p.textContent;}).concat(Array.prototype.map.call(radios,function(r){return r.getAttribute("aria-checked");}));}
          log.push(state());picks[1].click();log.push(state());picks[1].click();log.push(state());
          radios[0].click();log.push(state());picks[1].click();log.push(state());radios[1].click();log.push(state());
          log.push([String(!!document.querySelector("gx-question.gx-q-tied"))]);
          return JSON.stringify(log);})()"#;
        let Some(log) = eval_in_page(&body, expression) else {
            return;
        };
        let log: Vec<Vec<String>> = serde_json::from_value(log).expect("states");
        // Order: pick A, pick B, choice a, choice b.
        assert_eq!(log[0], ["false:Pick", "false:Pick", "false", "false"]);
        assert_eq!(log[1], ["false:Pick", "true:Picked", "false", "true"]);
        assert_eq!(log[2], ["false:Pick", "false:Pick", "false", "false"]);
        assert_eq!(log[3], ["true:Picked", "false:Pick", "true", "false"]);
        assert_eq!(log[4], ["false:Pick", "true:Picked", "false", "true"]);
        assert_eq!(log[5], ["false:Pick", "false:Pick", "false", "false"]);
        // Every choice has its Pick, so the card shows what was picked instead of its list.
        assert_eq!(log[6], ["true"]);
    }

    /// Pages whose variants are tied by their author behave as before: the kit ties nothing more
    /// and says nothing.
    #[test]
    fn variants_tied_by_the_author_are_left_exactly_as_they_were() {
        let body = "<gx-questions><gx-wide><section data-question=\"Q1\" data-choice=\"a\"><h3>A. Tabs</h3><div class=\"gx-frame\">m</div></section><section data-question=\"Q1\" data-choice=\"One long page\"><h3>Second</h3><div class=\"gx-frame\">m</div></section></gx-wide>".to_string()
            + &question("Q1", "Which layout?", &["Tabs", "One long page"])
            + "</gx-questions>";
        let Some(page) = eval_in_page(&body, PICKS) else {
            return;
        };
        assert_eq!(page["kit"]["tied"], 2, "{page}");
        assert!(page["kit"]["auto"].as_array().unwrap().is_empty(), "{page}");
        assert!(
            page["kit"]["untied"].as_array().unwrap().is_empty(),
            "{page}"
        );
        assert_eq!(page["picks"].as_array().unwrap().len(), 2, "{page}");
    }

    #[test]
    fn a_question_without_a_pick_is_named_and_a_tied_page_is_quiet() {
        let report = json!({"page":true,"kit":{"tied":0,"auto":[],"untied":[
            {"question":"Which layout?","tag":"Q1","title":"Which layout?"},
            {"question":"Plain","tag":"","title":""}]}});
        let findings = pick_findings(&report);
        assert_eq!(findings.len(), 2);
        assert!(findings[0].starts_with("Q1 \"Which layout?\" sits under mockups"));
        assert!(findings[0].contains("data-question=\"Q1\""));
        assert!(findings[1].starts_with("\"Plain\" sits under mockups"));
        assert!(
            pick_findings(&json!({"page":true,"kit":{"tied":1,"auto":[],"untied":[]}})).is_empty()
        );
        assert!(pick_findings(&json!({"page":true,"kit":null})).is_empty());
    }

    /// The agy page (Q5147): two tied cards over a question that listed no `<gx-choice>`. The kit
    /// makes the choices from the cards so each gets its Pick button, and reports the question; a
    /// question left with only "Other", tied cards naming a missing question or choice, and a
    /// Recommended card tied to nothing are reported too. A page written the documented way, and
    /// a Today vs proposal comparison row, report nothing.
    #[test]
    fn cards_the_reader_cannot_pick_are_reported_and_tied_cards_always_get_a_pick() {
        const KIT: &str = r#"JSON.stringify({kit:window.__ghostexKit,picks:Array.prototype.map.call(document.querySelectorAll(".gx-pick"),function(p){return p.closest("[data-question]")?p.closest("[data-question]").getAttribute("data-choice"):"";})})"#;
        let page = format!(
            "<gx-questions>{}{}{}{}{}</gx-questions>",
            "<gx-wide><div class=\"gx-options\"><section data-question=\"Q1\" data-choice=\"agy usage\"><span class=\"gx-ribbon\">Recommended</span><h3>A. From agy's own /usage</h3></section><section data-question=\"Q1\" data-choice=\"notices\"><h3>B. Only the notice</h3></section></div></gx-wide><gx-question tag=\"Q1\" title=\"How should usage show?\"><p>Why.</p></gx-question>",
            "<gx-question tag=\"Q2\" title=\"Nothing here\"></gx-question>",
            "<section data-question=\"Q3\" data-choice=\"gamma\"><h3>A. Alpha</h3></section><section data-question=\"Q9\" data-choice=\"x\"><h3>B. Lost</h3></section><gx-question tag=\"Q3\" title=\"Which?\"><gx-choice value=\"alpha\">A. Alpha</gx-choice></gx-question>",
            "<div class=\"gx-options\"><div class=\"gx-card\"><span class=\"gx-ribbon\">Recommended</span><h3>Fast lane</h3></div><div class=\"gx-card\"><h3>Slow lane</h3></div></div>",
            "<div class=\"gx-options\"><section><h3>Today</h3></section><section><h3>With the new rules</h3></section></div><gx-question tag=\"Q4\" title=\"Notes?\" type=\"text\"></gx-question>",
        );
        let Some(found) = eval_in_page(&page, KIT) else {
            return;
        };
        let kit = &found["kit"];
        assert_eq!(found["picks"], json!(["agy usage", "notices"]), "{found}");
        assert_eq!(kit["made"][0]["tag"], "Q1", "{found}");
        assert_eq!(kit["made"][0]["choices"][0]["recommended"], true, "{found}");
        assert_eq!(
            kit["made"][0]["choices"][1]["label"], "B. Only the notice",
            "{found}"
        );
        assert_eq!(kit["empty"].as_array().unwrap().len(), 1, "{found}");
        assert_eq!(kit["empty"][0]["tag"], "Q2", "{found}");
        let orphans: Vec<(&str, bool)> = kit["orphans"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["choice"].as_str().unwrap(), o["found"].as_bool().unwrap()))
            .collect();
        assert_eq!(orphans, vec![("gamma", true), ("x", false)], "{found}");
        let loose: Vec<&str> = kit["loose"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["label"].as_str().unwrap())
            .collect();
        assert_eq!(loose, vec!["Fast lane", "Slow lane"], "{found}");
        let findings = card_findings(&json!({ "kit": kit }));
        assert_eq!(findings.len(), 6, "{findings:#?}");

        let good = "<gx-questions><gx-wide><div class=\"gx-options\"><section data-question=\"Q1\" data-choice=\"a\"><span class=\"gx-ribbon\">Recommended</span><h3>A. One</h3></section><section data-question=\"Q1\" data-choice=\"b\"><h3>B. Two</h3></section></div></gx-wide><gx-question tag=\"Q1\" title=\"Which?\"><gx-choice value=\"a\" recommended>A. One</gx-choice><gx-choice value=\"b\">B. Two</gx-choice></gx-question></gx-questions>";
        let Some(found) = eval_in_page(good, KIT) else {
            return;
        };
        assert_eq!(found["picks"], json!(["a", "b"]), "{found}");
        assert!(
            card_findings(&json!({ "kit": found["kit"] })).is_empty(),
            "{found}"
        );
    }

    #[test]
    fn each_unpickable_finding_says_the_markup_that_fixes_it() {
        let report = json!({"kit":{
            "made":[{"question":"How?","tag":"Q5147","title":"How?","choices":[
                {"value":"agy usage","label":"A. From agy's own /usage","recommended":true},
                {"value":"notices","label":"B. <Only> notices","recommended":false}]}],
            "empty":[{"question":"Why?","tag":"Q2","title":"Why?"}],
            "orphans":[{"question":"Colour theme","choice":"Ocean","label":"Ocean","found":false},
                       {"question":"Q3","choice":"gamma","label":"A. Alpha","found":true,"tag":"Q3","title":"Which?","choices":["alpha"]}],
            "loose":[{"label":"Fast lane","ribbon":true}]}});
        let findings = card_findings(&report);
        assert_eq!(findings.len(), 5, "{findings:#?}");
        assert!(findings[0].starts_with("Q5147 \"How?\" lists no <gx-choice>"));
        assert!(findings[0].contains(
            "<gx-choice value=\"agy usage\" recommended>A. From agy's own /usage<small>"
        ));
        assert!(findings[0].contains("<gx-choice value=\"notices\">B. &lt;Only&gt; notices<small>"));
        assert!(findings[1].starts_with("Q2 \"Why?\" has no choices of its own"));
        assert!(findings[1].contains("data-question=\"Q2\""));
        assert!(findings[2].contains("data-question=\"Colour theme\", but no <gx-question>"));
        assert!(findings[3].contains("its choices: \"alpha\""));
        assert!(findings[4].contains("(marked Recommended) looks pickable"));
        assert!(findings[4].contains(".gx-grid of .gx-card"));
        assert!(card_findings(&json!({"kit":{"tied":1}})).is_empty());
        assert!(card_findings(&json!({"kit":null})).is_empty());
    }

    /// What the page sends when its Send button is pressed, as JSON text (`ghostex.submit` caught).
    /// `__press` stands for the reader: a script's own click sends nothing.
    const SENT: &str = r#"(function(){var sent=null;ghostex.submit=function(out){sent=out;return Promise.resolve({});};
      ghostex.__press();document.querySelector(".gx-send-button").click();return JSON.stringify({sent:sent,keys:sent?Object.keys(sent):[],notes:document.querySelectorAll(".gx-notes").length});})()"#;

    /// Every question page ends with the kit's "Anything else?" box, with nothing after it (the send bar and Submit are outside the questions); its
    /// text arrives last under "Additional notes", and an empty box sends nothing extra
    /// (CDXC:SessionChat 2026-11-04 DECISION on KIT_SCRIPT).
    #[test]
    fn a_question_page_ends_with_an_anything_else_box_sent_as_additional_notes() {
        let body = format!(
            "<gx-questions>{}</gx-questions>",
            question("Q1", "Which layout?", &["Tabs", "One long page"])
        );
        let expression = format!(
            r#"(function(){{var card=document.querySelector(".gx-notes"),next=card&&card.nextElementSibling;while(next&&next.hidden)next=next.nextElementSibling;
              var empty=JSON.parse({SENT});
              return {{after:next&&next.className,bar:!!document.querySelector("body>.gx-send"),title:card&&card.querySelector(".gx-q-title").textContent,empty:empty}};}})()"#
        );
        let Some(empty) = eval_in_page(&body, &format!("JSON.stringify({expression})")) else {
            return;
        };
        assert_eq!(empty["after"], Value::Null);
        assert_eq!(empty["bar"], true);
        assert_eq!(empty["title"], "Anything else?");
        assert_eq!(empty["empty"]["notes"], 1);
        assert_eq!(
            empty["empty"]["sent"],
            json!({ "Which layout?": "skipped" })
        );

        let expression = format!(
            r#"(function(){{document.querySelectorAll(".gx-choice")[0].click();var t=document.querySelector(".gx-notes textarea");t.value="  Ship macOS first  ";t.dispatchEvent(new Event("input",{{bubbles:true}}));return {SENT};}})()"#
        );
        let Some(written) = eval_in_page(&body, &expression) else {
            return;
        };
        assert_eq!(
            written["sent"],
            json!({ "Which layout?": "Tabs", "Additional notes": "Ship macOS first" })
        );
        assert_eq!(
            written["keys"],
            json!(["Which layout?", "Additional notes"])
        );
    }

    /// A question that already answers under "Additional notes" moves the box's key on, the way the
    /// chat's forms number it; a page whose last question is its own "Anything else?" text question
    /// gets no second box.
    #[test]
    fn the_anything_else_box_keeps_clear_of_the_pages_own_questions() {
        let taken = format!(
            "<gx-questions>{}</gx-questions>",
            question("Q1", "Additional notes", &["Yes", "No"])
        );
        let expression = format!(
            r#"(function(){{var t=document.querySelector(".gx-notes textarea");t.value="more";t.dispatchEvent(new Event("input",{{bubbles:true}}));return {SENT};}})()"#
        );
        let Some(numbered) = eval_in_page(&taken, &expression) else {
            return;
        };
        assert_eq!(
            numbered["sent"],
            json!({ "Additional notes": "skipped", "Additional notes (2)": "more" })
        );

        let own = format!(
            "<gx-questions>{}<gx-question title=\"Anything else?\" type=\"text\"></gx-question></gx-questions>",
            question("Q1", "Which layout?", &["Tabs", "One long page"])
        );
        let Some(sent) = eval_in_page(&own, SENT) else {
            return;
        };
        assert_eq!(sent["notes"], 0);
        assert_eq!(
            sent["sent"],
            json!({ "Which layout?": "skipped", "Anything else?": "skipped" })
        );
    }

    /// An image pasted into the box goes through the page's `/image` route like a note's, is written
    /// in as `[Image #1](path)` so the answers carry it, and shows as a thumbnail that removes it.
    #[test]
    fn an_image_pasted_into_the_anything_else_box_shows_as_a_thumbnail_and_is_sent() {
        let body = format!(
            "<gx-questions>{}</gx-questions>",
            question("Q1", "Which layout?", &["Tabs", "One long page"])
        );
        let expression = format!(
            r#"new Promise(function(done){{
              window.fetch=function(url){{return Promise.resolve(new Response(JSON.stringify({{ok:true,path:"/Users/me/pasted shot.png"}}),{{status:200}}));}};
              var c=document.createElement("canvas");c.width=40;c.height=30;var g=c.getContext("2d");g.fillStyle="red";g.fillRect(0,0,40,30);
              c.toBlob(function(blob){{var t=document.querySelector(".gx-notes textarea"),dt=new DataTransfer();t.value="See this";t.focus();t.setSelectionRange(8,8);
                dt.items.add(new File([blob],"shot.png",{{type:"image/png"}}));
                t.dispatchEvent(new ClipboardEvent("paste",{{clipboardData:dt,bubbles:true,cancelable:true}}));
                (function wait(n){{var thumb=document.querySelector(".gx-notes .gx-thumb img");
                  if(!thumb&&n<50)return setTimeout(function(){{wait(n+1);}},50);
                  var text=t.value,sent=JSON.parse({SENT});
                  done(JSON.stringify({{text:text,thumb:!!thumb&&/^blob:/.test(thumb.src),pills:document.querySelectorAll(".gx-notes .gx-pill").length,sent:sent.sent}}));}})(0);
              }},"image/png");}})"#
        );
        let Some(pasted) = eval_in_page(&body, &expression) else {
            return;
        };
        assert_eq!(
            pasted["text"],
            "See this [Image #1](/Users/me/pasted shot.png) "
        );
        assert_eq!(pasted["thumb"], true);
        assert_eq!(pasted["pills"], 0);
        assert_eq!(
            pasted["sent"]["Additional notes"],
            "See this [Image #1](/Users/me/pasted shot.png)"
        );
    }

    /// A phone's bar was hidden while a box had the focus. With a stand-in for the part of the page a
    /// keyboard leaves showing (an iPhone's web view keeps the page's own height), the bar sits on the keyboard, the box
    /// ends above it, nothing moves when Submit takes the focus, and the bar goes back down with the keyboard.
    #[test]
    fn a_phones_bar_stays_above_the_keyboard_while_typing() {
        let body = format!(
            r#"<script>window.ReactNativeWebView={{postMessage:function(){{}}}};
              var fake=new EventTarget();fake.scale=1;fake.offsetTop=fake.offsetLeft=0;fake.width=innerWidth;fake.height=innerHeight;
              Object.defineProperty(window,"visualViewport",{{value:fake}});
              window.shows=function(v){{Object.assign(fake,v);fake.dispatchEvent(new Event("resize"));}};</script>
              <textarea id="own" style="display:block;width:300px;height:700px;font:16px/20px monospace"></textarea>
              <gx-questions>{}</gx-questions>"#,
            question("Q1", "Which layout?", &["Tabs", "One long page"])
        );
        let expression = r#"new Promise(function(done){
              var out={},bar=document.querySelector("body>.gx-send"),box=document.querySelector(".gx-notes .gx-box"),full=innerHeight,wide=innerWidth;
              function at(name){var b=bar.getBoundingClientRect(),x=box.getBoundingClientRect();
                out[name]={shown:getComputedStyle(bar).visibility==="visible",bottom:Math.round(b.bottom),left:Math.round(b.left),width:Math.round(b.width),clear:x.bottom<=b.top,inView:x.bottom>0};}
              function frame(){return new Promise(function(r){requestAnimationFrame(function(){requestAnimationFrame(r);});});}
              box.focus();shows({height:300});
              frame().then(function(){at("typing");bar.querySelector(".gx-send-button").focus();return frame();})
              .then(function(){at("pressed");box.focus();shows({scale:1.25,height:240,width:wide/1.25,offsetLeft:20,offsetTop:10});return frame();})
              .then(function(){at("zoomed");shows({height:full/1.25,offsetLeft:0,offsetTop:0});return frame();})
              .then(function(){at("stayedZoomed");shows({scale:1,height:full,width:wide,offsetLeft:0,offsetTop:0});return frame();})
              .then(function(){at("closed");return [710,620,530,460].reduce(function(p,h){return p.then(function(){shows({height:h});return frame();});},Promise.resolve());})
              .then(function(){at("inSteps");var own=document.getElementById("own");shows({height:full});own.focus();own.value="x";own.setSelectionRange(1,1);shows({height:300});return frame();})
              .then(function(){var own=document.getElementById("own");out.shortText=own.getBoundingClientRect().top;own.value=Array(30).join("line\n")+"end";own.setSelectionRange(own.value.length,own.value.length);own.dispatchEvent(new Event("input",{bubbles:true}));return frame();})
              .then(function(){out.longText=document.getElementById("own").getBoundingClientRect().top+30*20;out.barTop=bar.getBoundingClientRect().top;out.full=full;out.wide=wide;done(JSON.stringify(out));});})"#;
        let Some(seen) = eval_in_page(&body, expression) else {
            return;
        };
        for state in [
            "typing",
            "pressed",
            "zoomed",
            "stayedZoomed",
            "closed",
            "inSteps",
        ] {
            assert_eq!(seen[state]["shown"], true, "{state}: {seen}");
        }
        for state in ["typing", "pressed", "zoomed", "inSteps"] {
            assert_eq!(seen[state]["clear"], true, "{state}: {seen}");
            assert_eq!(seen[state]["inView"], true, "{state}: {seen}");
        }
        assert_eq!(seen["typing"]["bottom"], 300, "{seen}");
        assert_eq!(seen["pressed"]["bottom"], 300, "{seen}");
        assert_eq!(seen["zoomed"]["bottom"], 250, "{seen}");
        assert_eq!(seen["zoomed"]["left"], 20, "{seen}");
        assert_eq!(
            seen["zoomed"]["width"],
            (seen["wide"].as_f64().unwrap() / 1.25).round() as i64,
            "{seen}"
        );
        assert_eq!(seen["stayedZoomed"]["width"], seen["zoomed"]["width"]);
        assert_eq!(
            seen["stayedZoomed"]["bottom"],
            (seen["full"].as_f64().unwrap() / 1.25).round() as i64,
            "{seen}"
        );
        assert_eq!(seen["closed"]["bottom"], seen["full"], "{seen}");
        assert_eq!(seen["inSteps"]["bottom"], 460, "{seen}");
        let short_text = seen["shortText"].as_f64().unwrap();
        assert!((0.0..200.0).contains(&short_text), "{seen}");
        let (long_text, bar_top) = (
            seen["longText"].as_f64().unwrap(),
            seen["barTop"].as_f64().unwrap(),
        );
        assert!(long_text <= bar_top && long_text > bar_top - 60.0, "{seen}");
    }

    #[test]
    fn overlap_hints_are_deduplicated_and_non_blocking() {
        let result = PageCheckResult {
            width: FOLDABLE_WIDTH,
            screen: None,
            text_scale: LARGE_TEXT_SCALE,
            report: json!({
                "problems": {
                    "overlap": [],
                    "overlapHints": [
                        {"element": "div.raised", "text": "Raised panel", "other": "p", "otherText": "Covered line"}
                    ]
                }
            }),
            screenshots: Vec::new(),
        };
        let dup = PageCheckResult {
            width: DESKTOP_WIDTH,
            screen: None,
            text_scale: 1.0,
            report: result.report.clone(),
            screenshots: Vec::new(),
        };
        let gate = publish_gate_report(&[result, dup]);
        assert!(gate.blocking.is_empty(), "{:?}", gate.blocking);
        assert_eq!(gate.overlap_hints.len(), 1, "{:?}", gate.overlap_hints);
        assert!(gate.overlap_hints[0].contains("div.raised"));
        assert!(gate.overlap_hints[0].contains("position:absolute"));
    }

    /// Solid opaque floating overlays (dropdown menus, partial cover, open dialogs) do not count
    /// as overlapping text at 130% text scale, while same-layer text, translucent overlays,
    /// menu-internal collisions, text spilling out of a menu, clipped text, viewport-fixed bars,
    /// and normal-flow cards sliding over paragraphs still fail, and ambiguous elevated in-flow
    /// boxes report a non-blocking hint.
    #[test]
    fn opaque_floating_overlays_pass_while_real_overlaps_still_fail() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        let run = |name: &str, body_and_style: &str, scale: f64| -> Value {
            let page = dir.path().join(format!("{name}.html"));
            std::fs::write(
                &page,
                format!(
                    "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\"><title>{name}</title>{body_and_style}</body></html>"
                ),
            )
            .expect("write page");
            let checks = [PageCheck {
                width: FOLDABLE_WIDTH,
                text_scale: scale,
                light: false,
                screenshot: None,
                screen: None,
            }];
            check_page(&page, &checks).expect("check page")[0]
                .report
                .clone()
        };

        // 1. Solid opaque dropdown over mockup rows at 130% text: passes cleanly.
        let dropdown = run(
            "opaque-dropdown",
            r#"<style>
              .mock{position:relative;width:300px;background:#161616;padding:12px}
              .row{padding:8px 6px}
              .menu{position:absolute;top:24px;left:16px;width:190px;background:#1e1e1e;border:1px solid #3a3a3a;box-shadow:0 8px 24px rgba(0,0,0,.5);padding:6px;z-index:10}
            </style></head><body><gx-page>
              <div class="mock">
                <div class="row">Trigger row label here</div>
                <div class="row">Covered row one beneath menu</div>
                <div class="row">Covered row two beneath menu</div>
                <div class="menu"><div>Claude Sonnet</div><div>Gemini Neon</div><div>Codex Spark</div></div>
              </div>
            </gx-page>"#,
            LARGE_TEXT_SCALE,
        );
        assert!(problem_findings(&dropdown).is_empty(), "{dropdown}");

        // 2. Partial cover + pointer-events:none + below the fold: passes cleanly.
        let partial = run(
            "partial-cover",
            r#"<style>
              .spacer{height:1200px}
              .mock{position:relative;width:360px;background:#161616;padding:12px;pointer-events:none}
              .menu{position:absolute;top:12px;left:130px;width:160px;background:#202020;border:1px solid #444;padding:6px}
            </style></head><body><gx-page>
              <div class="spacer">Top</div>
              <div class="mock">
                <div>Left visible part and right covered part of this line</div>
                <div class="menu"><div>Option Alpha</div><div>Option Beta</div></div>
              </div>
            </gx-page>"#,
            LARGE_TEXT_SCALE,
        );
        assert!(problem_findings(&partial).is_empty(), "{partial}");

        // 3. See-through rgba box over text: still refused.
        let translucent = run(
            "translucent-menu",
            r#"<style>
              .mock{position:relative;width:300px;background:#161616;padding:12px}
              .menu{position:absolute;top:12px;left:12px;width:200px;background:rgba(30,30,30,0.65);padding:8px;z-index:10}
            </style></head><body><gx-page>
              <div class="mock">
                <div>Underlying line one showing through glass</div>
                <div>Underlying line two showing through glass</div>
                <div class="menu"><div>Menu item one</div><div>Menu item two</div></div>
              </div>
            </gx-page>"#,
            1.0,
        );
        assert!(
            !translucent["problems"]["overlap"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{translucent}"
        );

        // 4. Opacity < 1 on overlay ancestor: still refused.
        let faded = run(
            "faded-menu",
            r#"<style>
              .mock{position:relative;width:300px;background:#161616;padding:12px}
              .wrap{position:absolute;top:12px;left:12px;opacity:0.7;z-index:10}
              .menu{width:200px;background:#1e1e1e;padding:8px}
            </style></head><body><gx-page>
              <div class="mock">
                <div>Underlying line under semi-opaque wrapper</div>
                <div class="wrap"><div class="menu"><div>Menu item one</div></div></div>
              </div>
            </gx-page>"#,
            1.0,
        );
        assert!(
            !faded["problems"]["overlap"].as_array().unwrap().is_empty(),
            "{faded}"
        );

        // 5. Menu whose own words collide inside the menu: still refused.
        let inner_collide = run(
            "menu-inner-collide",
            r#"<style>
              .mock{position:relative;width:300px;height:140px;background:#161616;padding:12px}
              .menu{position:absolute;top:12px;left:12px;width:180px;background:#1e1e1e;padding:8px;z-index:10}
              .i1{height:10px}
            </style></head><body><gx-page>
              <div class="mock">
                <div>Background line</div>
                <div class="menu"><div class="i1">First item<br>wraps down</div><div>Second item collided</div></div>
              </div>
            </gx-page>"#,
            1.0,
        );
        assert!(
            !inner_collide["problems"]["overlap"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{inner_collide}"
        );

        // 6. Normal-flow solid card sliding over next paragraph at 130% text: still refused.
        let flow_slide = run(
            "flow-card-slide",
            r#"<style>
              .slot{height:44px;width:260px}
              .card{position:relative;background:#1e1e1e;padding:8px 12px}
              .next{margin-top:8px;width:260px}
            </style></head><body><gx-page>
              <div class="slot"><div class="card">A card whose text wraps onto multiple lines when enlarged to 130 percent</div></div>
              <p class="next">Next paragraph covered by the card above</p>
            </gx-page>"#,
            LARGE_TEXT_SCALE,
        );
        assert!(
            !flow_slide["problems"]["overlap"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{flow_slide}"
        );

        // 7. Ambiguous in-flow elevated box (z-index > 0 + shadow, no spill): hint, not refusal.
        let ambiguous = run(
            "indoubt-hint",
            r#"<style>
              .box p.u{margin:0;line-height:20px}
              .raised{position:relative;margin-top:-20px;z-index:10;background:#1e1e1e;box-shadow:0 10px 28px rgba(0,0,0,.5);padding:2px 8px;width:240px}
            </style></head><body><gx-page>
              <div class="box">
                <p class="u">Paragraph under an in-flow elevated box</p>
                <div class="raised">Raised panel in normal flow</div>
              </div>
            </gx-page>"#,
            1.0,
        );
        assert!(
            ambiguous["problems"]["overlap"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{ambiguous}"
        );
        assert!(
            !ambiguous["problems"]["overlapHints"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{ambiguous}"
        );
    }
}
