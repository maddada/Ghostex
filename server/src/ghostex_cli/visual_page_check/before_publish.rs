//! The check a page passes before it is published.

use super::*;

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
    let run = request::check_from_cli(prepared_html, &show_checks(), flags, None);
    if let Some(error) = run.error {
        return Err(error);
    }
    Ok(publish_gate_report(&run.results))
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

pub(super) fn publish_gate_report(results: &[PageCheckResult]) -> PublishGateReport {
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
