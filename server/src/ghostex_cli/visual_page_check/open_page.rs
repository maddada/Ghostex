//! Opens a page in headless Chrome, once per size.

use super::*;

/// The tallest single screenshot, in CSS pixels: a longer page is saved in parts of this height
/// (`page-360.png`, `page-360-part2.png`, …), each under Chrome's largest picture at a phone's
/// double-density screen.
const SCREENSHOT_PART_HEIGHT: f64 = 6000.0;
/// The most of a page screenshotted, in CSS pixels; anything longer is cut there.
const SCREENSHOT_MAX_HEIGHT: f64 = 48000.0;
/// The most PNG bytes kept of one size's screenshot; a longer page is cut there. An answer from
/// gxserver holds at least one size (request.rs `ANSWER_MAX_BYTES`).
const SCREENSHOT_MAX_BYTES: usize = 18 * 1024 * 1024;
/// The most PNG bytes kept in a single slice; a heavier slice is retaken at half height so at
/// least two parts fit within `SCREENSHOT_MAX_BYTES` instead of cutting after the first slice.
const SCREENSHOT_PART_MAX_BYTES: usize = SCREENSHOT_MAX_BYTES / 2;
pub(super) const LOAD_TIMEOUT: Duration = Duration::from_secs(20);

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
    /// Why the screenshot stopped before the bottom of the page, if it did.
    pub(crate) screenshot_cut: Option<String>,
}

/// What a page check finished before it stopped (or all of it, when `error` is `None`).
pub(crate) struct PageCheckRun {
    pub(crate) results: Vec<PageCheckResult>,
    pub(crate) error: Option<CliError>,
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
    let run = check_prepared_html_partial(prepared_html, checks, None);
    if let Some(error) = run.error {
        return Err(error);
    }
    Ok(run.results)
}

/// Like `check_prepared_html`, keeping every width that finished before a later one failed.
pub(crate) fn check_prepared_html_partial(
    prepared_html: &str,
    checks: &[PageCheck],
    approved_folder: Option<&str>,
) -> PageCheckRun {
    let mut results = Vec::new();
    let outcome = inspect_page(prepared_html, checks, |check, inspected| {
        results.push(inspected.saved(check, approved_folder)?);
        Ok(true)
    });
    PageCheckRun {
        results,
        error: outcome.err(),
    }
}

/// What the browser answered for one size, before anything is written.
pub(super) struct Inspected {
    pub(super) report: Value,
    /// The screenshot's PNG files, top to bottom.
    pub(super) screenshots: Vec<Vec<u8>>,
    /// Why the screenshot stopped before the bottom of the page, if it did.
    pub(super) screenshot_cut: Option<String>,
}

impl Inspected {
    /// Writes the screenshots where the check asked for them.
    pub(super) fn saved(
        self,
        check: &PageCheck,
        approved_folder: Option<&str>,
    ) -> CliResult<PageCheckResult> {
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
            screenshot_cut: self.screenshot_cut,
        })
    }
}

fn check_error_label(check: &PageCheck) -> String {
    let label = screen_label(check.width, check.text_scale);
    match &check.screen {
        Some(name) => format!("{label}, screen \"{name}\""),
        None => label,
    }
}

/// Runs the checks in order, handing each answer to `take` until it returns false.
pub(super) fn inspect_page(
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
        let inspected = check_width(&mut browser, gate.page_url(), check)
            .map_err(|error| CliError::Other(format!("{}: {error}", check_error_label(check))))?;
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
    let mut screenshot_cut = None;
    if check.screenshot.is_some() {
        let full_height = report
            .get("height")
            .and_then(Value::as_f64)
            .unwrap_or(900.0)
            .max(1.0);
        let height = full_height.min(SCREENSHOT_MAX_HEIGHT);
        let (mut top, mut bytes) = (0.0, 0);
        let mut part_limit = SCREENSHOT_PART_HEIGHT;
        while top < height {
            let mut part = (height - top).min(part_limit);
            let png = loop {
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
                if png.len() <= SCREENSHOT_PART_MAX_BYTES || part <= 1.0 {
                    break png;
                }
                part = (part / 2.0).floor().max(1.0);
                part_limit = part;
            };
            if bytes + png.len() > SCREENSHOT_MAX_BYTES && !screenshots.is_empty() {
                screenshot_cut = Some(format!(
                    "Screenshot cut at {}px of {}px ({} MiB size limit per width).",
                    top.round() as u32,
                    full_height.round() as u32,
                    SCREENSHOT_MAX_BYTES / (1024 * 1024),
                ));
                break;
            }
            bytes += png.len();
            screenshots.push(png);
            top += part;
        }
        if screenshot_cut.is_none() && full_height > SCREENSHOT_MAX_HEIGHT {
            screenshot_cut = Some(format!(
                "Screenshot cut at {}px of {}px ({}px height limit).",
                SCREENSHOT_MAX_HEIGHT as u32,
                full_height.round() as u32,
                SCREENSHOT_MAX_HEIGHT as u32,
            ));
        }
    }
    Ok(Inspected {
        report,
        screenshots,
        screenshot_cut,
    })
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
        let folder = page_folder(page);
        let desktop = screenshot_path(page, None, 1280, 1.0, true);
        let large = screenshot_path(page, None, 900, 1.3, true);
        assert!(desktop.ends_with(format!("ghostex-visuals/{folder}/mock-1280.png")));
        assert!(large.ends_with(format!("ghostex-visuals/{folder}/mock-900-text130.png")));
        assert_eq!(desktop.parent(), large.parent());

        // Another page with the same file name gets its own folder so they never overwrite.
        let other = screenshot_path(Path::new("/other/mock.html"), None, 1280, 1.0, true);
        assert_ne!(desktop.parent(), other.parent());
        assert_eq!(
            other.parent().and_then(Path::parent),
            desktop.parent().and_then(Path::parent)
        );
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

    /// The library's promise (visual_pages/parts): what an agent makes of parts needs no look first.
    #[test]
    fn every_part_fits_a_phone_and_a_computer() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        image::RgbImage::from_fn(900, 600, |x, y| {
            image::Rgb([(x / 4) as u8, (y / 3) as u8, 90])
        })
        .save(dir.path().join("example.png"))
        .expect("a picture");
        let checks = [PHONE_WIDTH, DESKTOP_WIDTH].map(|width| PageCheck {
            width,
            text_scale: 1.0,
            light: false,
            screenshot: None,
            screen: None,
        });
        for part in crate::visual_pages::parts::all() {
            let example: Value = serde_json::from_str(part.example).expect("an example");
            let spec = json!({ "title": part.name, "parts": [{ part.name: example }] });
            let html = crate::visual_pages::parts::page::build(&spec, dir.path())
                .unwrap_or_else(|error| panic!("{}: {error}", part.name));
            let page = dir.path().join(format!("{}.html", part.name));
            std::fs::write(&page, html).expect("the page");
            for result in check_page(&page, &checks).expect("the check") {
                let found = overflow_findings(result.width, &result.report);
                assert!(found.is_empty(), "{}: {found:?}", part.name);
                let found = problem_findings(&result.report);
                assert!(found.is_empty(), "{}: {found:?}", part.name);
            }
        }
    }

    /// Windows' own count of this account's failed sign-ins since its last good one.
    #[cfg(windows)]
    fn failed_sign_ins() -> u32 {
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "([ADSI]\"WinNT://./$([Environment]::UserName),user\").BadPasswordAttempts.Value",
            ])
            .output()
            .expect("PowerShell");
        let text = String::from_utf8_lossy(&output.stdout);
        text.trim()
            .parse()
            .unwrap_or_else(|_| panic!("no count: {output:?}"))
    }

    /// A browser that no longer takes the answer in its new profile (`settle_blank_password_test`)
    /// signs in with a blank password again, and enough page checks lock the Windows account.
    #[cfg(windows)]
    #[test]
    fn a_page_check_is_no_failed_windows_sign_in() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        let page = dir.path().join("page.html");
        std::fs::write(&page, "<!doctype html><title>Page</title><p>Hello</p>").expect("the page");
        let check = PageCheck {
            width: DESKTOP_WIDTH,
            text_scale: 1.0,
            light: false,
            screenshot: None,
            screen: None,
        };
        let before = failed_sign_ins();
        check_page(&page, &[check]).expect("the check");
        assert_eq!(failed_sign_ins(), before);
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
            q6v = "<section data-question=\"Q6\" data-choice=\"x\"><h3>A. First tied</h3><div class=\"gx-frame\">m</div></section><section data-question=\"Q6\" data-choice=\"y\"><h3>B. Second tied</h3><div class=\"gx-frame\">m</div></section><section><h3>C. Not tied</h3><div class=\"gx-frame\">m</div></section>",
            q6 = question("Q6", "Which tied?", &["x", "y", "z"]),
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
            ],
            "{page}"
        );
        let untied = kit["untied"]
            .as_array()
            .expect("untied")
            .iter()
            .map(|item| item["tag"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(untied, vec!["Q3", "Q4", "Q5"], "{page}");
        // Q6 is tied by its author: the kit leaves its third heading alone.
        assert_eq!(kit["tied"], 2, "{page}");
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
                "A. First tied",
                "B. Second tied",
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
        assert_eq!(findings.len(), 3);
        assert!(findings[0].contains("Q3 \"Which colour?\""), "{findings:?}");
        assert!(findings[1].contains("Q4 \"Which name?\""), "{findings:?}");
        assert!(findings[2].contains("data-question=\"Q5\""), "{findings:?}");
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
        assert!(findings[0].contains("data-gx-no-pick"));
        assert!(findings[0].contains("never tie one picture to a single choice"));
        assert!(findings[0].contains("never use data-gx-no-pick on options"));
        assert!(findings[1].starts_with("\"Plain\" sits under mockups"));
        assert!(
            pick_findings(&json!({"page":true,"kit":{"tied":1,"auto":[],"untied":[]}})).is_empty()
        );
        assert!(pick_findings(&json!({"page":true,"kit":null})).is_empty());
    }

    /// Issue #3208 and before/after pairs (Q3565): `ghostex visual build`'s plain choices
    /// (`data-plain`) and context pictures marked `data-gx-no-pick` (including report sections
    /// built by `visual build`) pass `autoTie`, while real designs without Pick buttons — both
    /// lettered options under one combined picture and unmarked mockup pairs — are still refused.
    #[test]
    fn builder_plain_choices_and_marked_before_after_pass_while_real_designs_still_fail() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        // Tiny valid 1x1 PNG (issue #3208's dot.png) and 300x160 PNGs for before/after pictures.
        let dot = dir.path().join("dot.png");
        let before = dir.path().join("before.png");
        let after = dir.path().join("after.png");
        let write_png = |path: &Path, width: u32, height: u32, rgb: [u8; 3]| {
            let img = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(img)
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("encode png");
            std::fs::write(path, png.into_inner()).expect("write png");
        };
        write_png(&dot, 1, 1, [100, 140, 200]);
        write_png(&before, 300, 160, [180, 60, 60]);
        write_png(&after, 300, 160, [60, 180, 90]);

        let check_html = |name: &str, html: &str| -> Value {
            let page = dir.path().join(format!("{name}.html"));
            std::fs::write(&page, html).expect("write page");
            let checks = [PageCheck {
                width: DESKTOP_WIDTH,
                text_scale: 1.0,
                light: false,
                screenshot: None,
                screen: None,
            }];
            check_page(&page, &checks).expect("check page")[0]
                .report
                .clone()
        };

        // 1. Issue #3208: `visual build`'s plain choices (`data-plain`) under one picture pass
        // cleanly.
        let timer_report = check_html(
            "timer",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Timer</title></head><body>
<gx-questions>
  <header><h1>Timer</h1></header>
  <figure class="gx-figure"><img src="dot.png" alt=""></figure>
  <gx-question name="How long?" title="How long?" data-plain>
    <gx-choice value="5-min">A. 5 min</gx-choice>
    <gx-choice value="10-min">B. 10 min</gx-choice>
    <gx-choice value="15-min">C. 15 min</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        assert!(pick_findings(&timer_report).is_empty(), "{timer_report}");

        // 2. Author-lettered choices (no `data-plain`, as `visual build` emits when titles carry
        // their own letters) under one picture still fail.
        let lettered_spec_report = check_html(
            "lettered-spec",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Settings layout</title></head><body>
<gx-questions>
  <header><h1>Settings layout</h1></header>
  <figure class="gx-figure"><img src="before.png" alt=""></figure>
  <gx-question name="Which layout?" title="Which layout?">
    <gx-choice value="a-tabs">A. Tabs</gx-choice>
    <gx-choice value="b-one-long-page">B. One long page</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        let findings = pick_findings(&lettered_spec_report);
        assert_eq!(findings.len(), 1, "{lettered_spec_report}");
        assert!(findings[0].contains("combined picture"), "{findings:?}");

        // 3. Hand-written Q641 page (lettered choices under one picture) still fails.
        let q641_report = check_html(
            "q641",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Settings layout</title></head><body>
<gx-questions>
  <header><h1>Settings layout</h1></header>
  <figure class="gx-figure"><img src="before.png" alt="Combined"></figure>
  <gx-question tag="Q1" title="Which layout?">
    <gx-choice value="tabs">A. Tabs</gx-choice>
    <gx-choice value="long">B. One long page</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        let findings = pick_findings(&q641_report);
        assert_eq!(findings.len(), 1, "{q641_report}");
        assert!(findings[0].contains("combined picture"), "{findings:?}");

        // 4. Before-and-after report sections marked by `visual build` (`data-gx-no-pick` +
        // `data-plain`) pass cleanly, even for a non-verdict question.
        let ba_built_report = check_html(
            "ba-built",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Project icon margin fix</title></head><body>
<gx-questions>
  <header><h1>Project icon margin fix</h1></header>
  <h2>Before</h2>
  <figure class="gx-figure" data-gx-no-pick><img src="before.png" alt=""></figure>
  <h2>After</h2>
  <figure class="gx-figure" data-gx-no-pick><img src="after.png" alt=""></figure>
  <gx-question name="How many pixels of margin?" title="How many pixels of margin?" data-plain>
    <gx-choice value="1-px">A. 1 px</gx-choice>
    <gx-choice value="2-px">B. 2 px</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        assert!(
            pick_findings(&ba_built_report).is_empty(),
            "{ba_built_report}"
        );

        // 5. Hand-written before-and-after marked with `data-gx-no-pick` (both on each figure and
        // on a wrapper inside `<gx-wide>`) passes cleanly.
        let ba_marked_report = check_html(
            "ba-marked",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Icon fix</title></head><body>
<gx-questions>
  <header><h1>Icon fix</h1></header>
  <figure class="gx-figure" data-gx-no-pick><img src="before.png" alt="Before"></figure>
  <figure class="gx-figure" data-gx-no-pick><img src="after.png" alt="After"></figure>
  <gx-question tag="Q1" title="Repair the first?">
    <gx-choice value="yes">Repair it</gx-choice>
    <gx-choice value="no">Leave it</gx-choice>
  </gx-question>
  <gx-wide>
    <div class="gx-grid" data-gx-no-pick>
      <figure class="gx-figure"><img src="before.png" alt="Before"></figure>
      <figure class="gx-figure"><img src="after.png" alt="After"></figure>
    </div>
  </gx-wide>
  <gx-question tag="Q2" title="Repair the second?">
    <gx-choice value="yes">Repair it</gx-choice>
    <gx-choice value="no">Leave it</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        assert!(
            pick_findings(&ba_marked_report).is_empty(),
            "{ba_marked_report}"
        );

        // 6. Real unmarked designs above a question (even with `data-plain`, and even beside a
        // marked context figure) are still refused.
        let real_designs_report = check_html(
            "real-designs",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Choose a layout</title></head><body>
<gx-questions>
  <header><h1>Choose a layout</h1></header>
  <figure class="gx-figure" data-gx-no-pick><img src="before.png" alt="Today"></figure>
  <figure class="gx-figure"><img src="before.png" alt="Design one"></figure>
  <figure class="gx-figure"><img src="after.png" alt="Design two"></figure>
  <gx-question tag="Q1" title="Which design?" data-plain>
    <gx-choice value="one">One</gx-choice>
    <gx-choice value="two">Two</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        let findings = pick_findings(&real_designs_report);
        assert_eq!(findings.len(), 1, "{real_designs_report}");
        assert!(findings[0].contains("sits under mockups"), "{findings:?}");
        assert!(findings[0].contains("data-gx-no-pick"), "{findings:?}");

        // 7. Pictures of finished work above one verdict question ("Merge it?" / "Change
        // something", Yes / No, "Repair it?" / "Leave it") pass without any Pick button or
        // `data-gx-no-pick`, even when one picture was previously tied to a single choice.
        let finished_work_report = check_html(
            "finished-work-verdict",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Add Antigravity on connected computers</title></head><body>
<gx-questions>
  <header><h1>Add Antigravity on connected computers</h1></header>
  <h2>Step 1</h2>
  <figure class="gx-figure"><img src="before.png" alt="Step 1"></figure>
  <h2>Step 2</h2>
  <figure class="gx-figure"><img src="after.png" alt="Step 2"></figure>
  <gx-question name="merge" title="Merge it?">
    <gx-choice value="merge" recommended>A. Merge it</gx-choice>
    <gx-choice value="change">B. Change something first</gx-choice>
  </gx-question>
  <h2>Before</h2>
  <figure class="gx-figure"><img src="before.png" alt="Before"></figure>
  <h2>After</h2>
  <figure class="gx-figure"><img src="after.png" alt="After"></figure>
  <gx-question tag="Q2" title="Repair it?">
    <gx-choice value="repair" recommended>Repair it</gx-choice>
    <gx-choice value="leave">Leave it</gx-choice>
  </gx-question>
  <figure class="gx-figure"><img src="before.png" alt="A"></figure>
  <figure class="gx-figure"><img src="after.png" alt="B"></figure>
  <gx-question tag="Q3" title="Look right?">
    <gx-choice value="yes">Yes</gx-choice>
    <gx-choice value="no">No</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        assert!(
            pick_findings(&finished_work_report).is_empty(),
            "{finished_work_report}"
        );

        // 8. When only ONE choice of a question has a tied drawing (like the already-sent
        // "Add Antigravity on connected computers" page), no star and no Pick/Picked button
        // shows on that drawing, and the verdict question still passes cleanly. A real design
        // question with only one choice tied gets no lonely Pick button AND is still refused.
        let single_tie_verdict = eval_in_page(
            r#"<gx-questions>
              <header><h1>Add Antigravity on connected computers</h1></header>
              <h2>Step 1</h2>
              <div class="gx-frame"><div style="width:300px;height:120px">step 1</div></div>
              <section data-question="merge" data-choice="merge">
                <h2>In the list</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">in list</div></div>
              </section>
              <gx-question name="merge" title="Merge it?">
                <gx-choice value="merge" recommended>A. Merge it</gx-choice>
                <gx-choice value="change">B. Change something first</gx-choice>
              </gx-question>
            </gx-questions>"#,
            r#"JSON.stringify({kit:window.__ghostexKit,picks:document.querySelectorAll(".gx-pick").length,cardStars:document.querySelectorAll("section[data-question] .gx-star").length,pickedCard:document.querySelectorAll("section.gx-picked").length,solo:document.querySelector("section[data-question]").hasAttribute("data-gx-solo"),border:getComputedStyle(document.querySelector("section[data-question]")).borderTopWidth})"#,
        )
        .expect("eval single tie verdict");
        assert_eq!(single_tie_verdict["picks"], 0, "{single_tie_verdict}");
        assert_eq!(single_tie_verdict["cardStars"], 0, "{single_tie_verdict}");
        assert_eq!(single_tie_verdict["pickedCard"], 0, "{single_tie_verdict}");
        assert_eq!(single_tie_verdict["solo"], true, "{single_tie_verdict}");
        assert_eq!(single_tie_verdict["border"], "0px", "{single_tie_verdict}");
        assert_eq!(single_tie_verdict["kit"]["tied"], 0, "{single_tie_verdict}");
        assert!(
            pick_findings(&json!({ "kit": single_tie_verdict["kit"] })).is_empty(),
            "{single_tie_verdict}"
        );
        let bad = card_findings(&json!({ "kit": single_tie_verdict["kit"] }));
        assert_eq!(bad.len(), 1, "{single_tie_verdict}");
        assert!(bad[0].contains("yes/change question"), "{bad:?}");

        let single_tie_designs = eval_in_page(
            r#"<gx-questions>
              <header><h1>Settings layout</h1></header>
              <section data-question="Q1" data-choice="tabs">
                <h3>Tabs</h3>
                <div class="gx-frame"><div style="width:300px;height:120px">tabs</div></div>
              </section>
              <section>
                <h3>One long page</h3>
                <div class="gx-frame"><div style="width:300px;height:120px">long</div></div>
              </section>
              <gx-question tag="Q1" title="Which layout?">
                <gx-choice value="tabs" recommended>Tabs</gx-choice>
                <gx-choice value="long">One long page</gx-choice>
              </gx-question>
            </gx-questions>"#,
            r#"JSON.stringify({kit:window.__ghostexKit,picks:document.querySelectorAll(".gx-pick").length})"#,
        )
        .expect("eval single tie designs");
        assert_eq!(single_tie_designs["picks"], 0, "{single_tie_designs}");
        let findings = pick_findings(&json!({ "kit": single_tie_designs["kit"] }));
        assert_eq!(findings.len(), 1, "{single_tie_designs}");
        assert!(findings[0].contains("sits under mockups"), "{findings:?}");
        let bad_single = card_findings(&json!({ "kit": single_tie_designs["kit"] }));
        assert_eq!(bad_single.len(), 1, "{single_tie_designs}");
        assert!(
            bad_single[0].contains("tied to only one choice"),
            "{bad_single:?}"
        );

        // 9. Competing designs whose labels happen to start with "Keep", "Fix", "Ship", "Update"
        // or "Change <noun>" are NOT verdict questions and are still refused.
        let competing_report = check_html(
            "competing-designs",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Choose an approach</title></head><body>
<gx-questions>
  <header><h1>Choose an approach</h1></header>
  <figure class="gx-figure"><img src="before.png" alt="Sidebar"></figure>
  <figure class="gx-figure"><img src="after.png" alt="Header"></figure>
  <gx-question tag="Q1" title="Where should it live?">
    <gx-choice value="sidebar">Fix in sidebar</gx-choice>
    <gx-choice value="header">Fix in header</gx-choice>
  </gx-question>
  <figure class="gx-figure"><img src="before.png" alt="A"></figure>
  <figure class="gx-figure"><img src="after.png" alt="B"></figure>
  <gx-question tag="Q2" title="Which button?">
    <gx-choice value="a">Keep A</gx-choice>
    <gx-choice value="b">Keep B</gx-choice>
  </gx-question>
  <figure class="gx-figure"><img src="before.png" alt="Ship A"></figure>
  <figure class="gx-figure"><img src="after.png" alt="Ship B"></figure>
  <gx-question tag="Q3" title="Which to ship?">
    <gx-choice value="a">Ship A</gx-choice>
    <gx-choice value="b">Ship B</gx-choice>
    <gx-choice value="wait">Wait</gx-choice>
  </gx-question>
  <figure class="gx-figure"><img src="before.png" alt="Header"></figure>
  <figure class="gx-figure"><img src="after.png" alt="Footer"></figure>
  <gx-question tag="Q4" title="Which part?">
    <gx-choice value="header">Update the header</gx-choice>
    <gx-choice value="footer">Change the footer</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        let findings = pick_findings(&competing_report);
        assert_eq!(findings.len(), 4, "{competing_report}");

        // 10. Verdict questions never show Pick/Picked/star/frame/ribbon however the agent wrote
        // them: several pictures tied to the same choice, a tie on "change", ties on BOTH
        // "Approve" and "Change it", "Build it?", and single-choice "Seen".
        let verdict_ties = eval_in_page(
            r#"<gx-questions>
              <header><h1>Verdict edge cases</h1></header>
              <section data-question="merge" data-choice="merge">
                <span class="gx-ribbon">Recommended</span>
                <h2>Picture 1</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">p1</div></div>
              </section>
              <section data-question="merge" data-choice="merge">
                <h2>Picture 2</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">p2</div></div>
              </section>
              <gx-question name="merge" title="Merge it?">
                <gx-choice value="merge" recommended>A. Merge it</gx-choice>
                <gx-choice value="change">B. Change something</gx-choice>
              </gx-question>
              <section data-question="build" data-choice="build">
                <h2>Built view</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">b1</div></div>
              </section>
              <section data-question="build" data-choice="change">
                <h2>Change note</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">b2</div></div>
              </section>
              <gx-question name="build" title="Build it?">
                <gx-choice value="build" recommended>Build it</gx-choice>
                <gx-choice value="change">Change it</gx-choice>
              </gx-question>
              <section data-question="seen" data-choice="seen">
                <h2>Result</h2>
                <div class="gx-frame"><div style="width:300px;height:120px">s1</div></div>
              </section>
              <gx-question name="seen" title="Seen?">
                <gx-choice value="seen" recommended>Seen</gx-choice>
              </gx-question>
            </gx-questions>"#,
            r#"JSON.stringify({kit:window.__ghostexKit,picks:document.querySelectorAll(".gx-pick").length,cardStars:document.querySelectorAll("section[data-question] .gx-star").length,pickedCard:document.querySelectorAll("section.gx-picked").length,soloCount:document.querySelectorAll("section[data-gx-solo]").length,ribbonDisplay:getComputedStyle(document.querySelector("section .gx-ribbon")).display,borders:Array.from(document.querySelectorAll("section[data-question]")).map(s=>getComputedStyle(s).borderTopWidth)})"#,
        )
        .expect("eval verdict ties");
        assert_eq!(verdict_ties["picks"], 0, "{verdict_ties}");
        assert_eq!(verdict_ties["cardStars"], 0, "{verdict_ties}");
        assert_eq!(verdict_ties["pickedCard"], 0, "{verdict_ties}");
        assert_eq!(verdict_ties["soloCount"], 5, "{verdict_ties}");
        assert_eq!(verdict_ties["ribbonDisplay"], "none", "{verdict_ties}");
        assert_eq!(
            verdict_ties["borders"],
            json!(["0px", "0px", "0px", "0px", "0px"]),
            "{verdict_ties}"
        );
        let bad = card_findings(&json!({ "kit": verdict_ties["kit"] }));
        assert_eq!(bad.len(), 3, "{verdict_ties}");
        assert!(
            bad.iter().all(|f| f.contains("yes/change question")),
            "{bad:?}"
        );

        // 11. Unmarked before/after pairs pass without `data-gx-no-pick`, and a single stray
        // lettered heading with no picture does not trigger "sits under mockups".
        let ba_and_stray = check_html(
            "ba-unmarked-and-stray",
            r#"<!doctype html><html><head><meta name="ghostex-page" content="v2"><title>Before and after</title></head><body>
<gx-questions>
  <header><h1>Before and after</h1></header>
  <h2>Before</h2>
  <figure class="gx-figure"><img src="before.png" alt="Before"><figcaption>Before</figcaption></figure>
  <h2>After</h2>
  <figure class="gx-figure"><img src="after.png" alt="After"><figcaption>After</figcaption></figure>
  <gx-question tag="Q1" title="How many pixels of margin?">
    <gx-choice value="1">1 px</gx-choice>
    <gx-choice value="2">2 px</gx-choice>
  </gx-question>
  <h2>A. What happened</h2>
  <p>Only text here, no picture.</p>
  <gx-question tag="Q2" title="Which next?">
    <gx-choice value="one">One</gx-choice>
    <gx-choice value="two">Two</gx-choice>
  </gx-question>
</gx-questions></body></html>"#,
        );
        assert!(pick_findings(&ba_and_stray).is_empty(), "{ba_and_stray}");
        assert!(card_findings(&ba_and_stray).is_empty(), "{ba_and_stray}");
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
    /// Near a page's end an iPhone moves the page up by itself and measures from what shows: the bar stays on the keyboard there too, also once the page zoomed into the box.
    #[test]
    fn a_phones_bar_stays_above_the_keyboard_while_typing() {
        let body = format!(
            r#"<script>window.ReactNativeWebView={{postMessage:function(){{}}}};
              var fake=new EventTarget();fake.scale=1;fake.offsetTop=fake.offsetLeft=0;fake.width=innerWidth;fake.height=innerHeight;
              Object.defineProperty(fake,"pageTop",{{get:function(){{return scrollY+(fake.fromShown?0:fake.offsetTop);}}}});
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
              .then(function(){at("inSteps");var up=full-310;bar.getBoundingClientRect=function(){var b=Element.prototype.getBoundingClientRect.call(bar);return new DOMRect(b.x,b.y-up,b.width,b.height);};
                shows({fromShown:true,height:300,offsetTop:up});return frame();})
              .then(function(){at("pageEnd");shows({scale:1.25,height:240});return frame();})
              .then(function(){at("zoomedEnd");shows({scale:1});delete bar.getBoundingClientRect;shows({fromShown:false,offsetTop:0});var own=document.getElementById("own");shows({height:full});own.focus();own.value="x";own.setSelectionRange(1,1);shows({height:300});return frame();})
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
        assert_eq!(seen["pageEnd"]["bottom"], 300, "{seen}");
        assert_eq!(seen["zoomedEnd"]["bottom"], 240, "{seen}");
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
            screenshot_cut: None,
        };
        let dup = PageCheckResult {
            width: DESKTOP_WIDTH,
            screen: None,
            text_scale: 1.0,
            report: result.report.clone(),
            screenshots: Vec::new(),
            screenshot_cut: None,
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

    /// Issue #3367: a dense noise page at 1000px (double density) exceeds `SCREENSHOT_MAX_BYTES`
    /// for a full 6000px slice; the check retakes at half height so every part stays within the
    /// limit, finishes cleanly, and says when the page's picture was cut.
    #[test]
    fn dense_noise_page_at_1000px_splits_slices_and_notes_when_cut() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        let page = dir.path().join("noise.html");
        let shot = dir.path().join("noise-1000.png");
        std::fs::write(
            &page,
            r#"<!doctype html><html><head><title>Noise</title><style>
body{margin:0;padding:0;background:#000}canvas{display:block;width:1000px;max-width:none;height:3000px}
</style></head><body>
<canvas id="a" width="2000" height="6000"></canvas>
<canvas id="b" width="2000" height="6000"></canvas>
<script>
let s = 0x12345678;
for (const id of ['a', 'b']) {
  const c = document.getElementById(id);
  const ctx = c.getContext('2d');
  const img = ctx.createImageData(c.width, c.height);
  const u = new Uint32Array(img.data.buffer);
  for (let i = 0; i < u.length; i++) {
    s ^= s << 13; s ^= s >>> 17; s ^= s << 5;
    u[i] = (s | 0xff000000) >>> 0;
  }
  ctx.putImageData(img, 0, 0);
}
</script></body></html>"#,
        )
        .expect("the noise page");
        let checks = [PageCheck {
            width: 1000,
            text_scale: 1.0,
            light: false,
            screenshot: Some(shot),
            screen: None,
        }];
        let results = check_page(&page, &checks).expect("noise check finishes");
        assert_eq!(results.len(), 1);
        let result = &results[0];
        assert!(
            result.screenshots.len() >= 2,
            "expected halved slices to produce multiple part files, got {:?}",
            result.screenshots
        );
        let mut total_bytes = 0usize;
        for file in &result.screenshots {
            let len = std::fs::metadata(file).expect("part file exists").len() as usize;
            assert!(
                len > 0 && len <= SCREENSHOT_PART_MAX_BYTES,
                "part {} size {} must fit within {}",
                file.display(),
                len,
                SCREENSHOT_PART_MAX_BYTES
            );
            total_bytes += len;
        }
        assert!(
            total_bytes <= SCREENSHOT_MAX_BYTES,
            "total bytes {total_bytes} exceeded {SCREENSHOT_MAX_BYTES}"
        );
        let cut = result
            .screenshot_cut
            .as_deref()
            .expect("6000px noise page should note that its screenshot was cut");
        assert!(cut.contains("Screenshot cut"), "{cut}");
        let mut printed = Vec::new();
        write_width_results(&mut printed, &results, false);
        let text = String::from_utf8(printed).expect("utf8");
        assert!(text.contains("Screenshot cut"), "{text}");
    }

    /// Issue #3367: when a second width fails, the finished first width is still returned and
    /// printed, the error names the failing width, and the pre-publish check still fails as a whole.
    #[test]
    fn an_error_at_the_second_width_still_prints_the_first() {
        if chrome_binary().is_none() {
            eprintln!("skipped: no Chrome to check pages with");
            return;
        }
        let dir = tempfile::tempdir().expect("a scratch folder");
        let page = dir.path().join("second-fails.html");
        std::fs::write(
            &page,
            r#"<!doctype html><html><head><title>Partial</title></head><body>
<p>Hello</p>
<script>
if (window.innerWidth > 500) {
  Object.defineProperty(document.documentElement, 'scrollWidth', {
    get() { throw new Error('second-width-boom'); }
  });
}
</script></body></html>"#,
        )
        .expect("the page");
        let source = std::fs::read_to_string(&page).expect("read page");
        let prepared = prepare_page(&source, dir.path()).expect("prepare");
        let checks = [PHONE_WIDTH, DESKTOP_WIDTH].map(|width| PageCheck {
            width,
            text_scale: 1.0,
            light: false,
            screenshot: None,
            screen: None,
        });
        let run = check_prepared_html_partial(&prepared.html, &checks, None);
        assert_eq!(run.results.len(), 1, "first width should finish");
        assert_eq!(run.results[0].width, PHONE_WIDTH);
        let error = run.error.expect("second width should fail").to_string();
        assert!(
            error.contains(&screen_label(DESKTOP_WIDTH, 1.0)),
            "error should name the failed width: {error}"
        );
        let mut printed = Vec::new();
        write_width_results(&mut printed, &run.results, false);
        let text = String::from_utf8(printed).expect("utf8");
        assert!(
            text.contains(&screen_label(PHONE_WIDTH, 1.0)),
            "first width should be printed: {text}"
        );
        // The pre-publish check must still fail as a whole.
        let gate = check_for_show(&prepared.html);
        assert!(
            gate.is_err(),
            "pre-publish check must still fail as a whole"
        );
    }
}
