//! What does not fit the screen, and what the kit adjusted.

use super::*;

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
pub(super) fn fit_notes(_width: u32, report: &Value) -> Vec<String> {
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
pub(super) fn join(items: &[String]) -> String {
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
