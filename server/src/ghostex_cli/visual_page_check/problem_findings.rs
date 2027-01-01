//! What the page itself gets wrong at one size.

use super::*;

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
