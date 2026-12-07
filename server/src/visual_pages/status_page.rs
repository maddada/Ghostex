//! The status page ("B. Headline and chips"): a report that asks nothing, laid out as a title that
//! says the outcome, a one-line lede, a row of state chips, two to four short bullets, and a
//! "What's left" line only when something is. A Details fold with more is optional and off by
//! default (CDXC:SessionChat 2026-12-07 DECISION in server/src/coordinators/report_page.rs): the
//! full report stays in the chat.
//!
//! CDXC:SessionChat 2026-12-06 DECISION:
//! User picked "B. Headline and chips" (Q686, "Which status page should Ghostex use?") after calling the old fallback page (the raw reply in one card under a title cut from its first sentence) "very ugly and bad". `ghostex visual build` writes this layout from a status spec and Ghostex's own long-reply fallback (coordinators/report_page.rs) builds the same one, so both look alike.
//! SEE-ALSO: server/src/ghostex_cli/visual_page_build.rs (the spec), server/src/coordinators/report_page.rs (the fallback), server/src/ghostex_cli/visual_guide.md ("A status page is short").

/// What a status page holds. Bullets, "What's left" items and the optional details are Markdown;
/// the title, eyebrow, lede and chips are plain text.
#[derive(Debug, Default)]
pub(crate) struct StatusPage {
    pub(crate) eyebrow: Option<String>,
    pub(crate) title: String,
    pub(crate) lede: Option<String>,
    pub(crate) chips: Vec<String>,
    pub(crate) bullets: Vec<String>,
    pub(crate) left: Vec<String>,
    pub(crate) details: Option<String>,
    /// The `<meta name="generator">` value, when a tool wrote the page.
    pub(crate) generator: Option<String>,
}

const STATUS_PAGE_STYLE: &str = "  .gx-status-points { margin: 0; padding-left: 20px; }
  .gx-status-points li + li { margin-top: 6px; }
  .gx-left { color: var(--gx-muted); }
  .gx-left b { color: var(--gx-fg); font-weight: 600; }
  .gx-left ul { margin: 4px 0 0; padding-left: 20px; }
  details.gx-full { border-top: 1px solid var(--gx-line); padding-top: 12px; }
  details.gx-full > summary { cursor: pointer; color: var(--gx-muted); font-size: 13px; }
  details.gx-full[open] > summary { margin-bottom: 10px; }
  details.gx-full ul ul { margin-top: 4px; }
";

/// The page's HTML: a v2 `<gx-page>` (a status, Mark as read) in the page kit's own classes.
pub(crate) fn render_status_page(page: &StatusPage) -> String {
    let mut header = String::from("  <header>\n");
    if let Some(eyebrow) = page.eyebrow.as_deref().filter(|e| !e.trim().is_empty()) {
        header.push_str(&format!(
            "    <span class=\"gx-eyebrow\">{}</span>\n",
            esc(eyebrow.trim())
        ));
    }
    header.push_str(&format!("    <h1>{}</h1>\n", esc(page.title.trim())));
    if let Some(lede) = page.lede.as_deref().filter(|l| !l.trim().is_empty()) {
        header.push_str(&format!(
            "    <p class=\"gx-lede\">{}</p>\n",
            inline_markdown(lede)
        ));
    }
    if !page.chips.is_empty() {
        header.push_str("    <div class=\"gx-chips\">");
        for chip in &page.chips {
            header.push_str(&format!("<span class=\"gx-chip\">{}</span>", esc(chip)));
        }
        header.push_str("</div>\n");
    }
    header.push_str("  </header>\n");

    let mut body = String::new();
    if !page.bullets.is_empty() {
        body.push_str("  <ul class=\"gx-status-points\">\n");
        for bullet in &page.bullets {
            body.push_str(&format!(
                "    <li>{}</li>\n",
                inline_markdown(standalone(bullet))
            ));
        }
        body.push_str("  </ul>\n");
    }
    match page.left.as_slice() {
        [] => {}
        [one] => body.push_str(&format!(
            "  <p class=\"gx-left\"><b>What's left:</b> {}</p>\n",
            inline_markdown(standalone(one))
        )),
        many => {
            body.push_str("  <div class=\"gx-left\"><b>What's left:</b>\n    <ul>\n");
            for item in many {
                body.push_str(&format!(
                    "      <li>{}</li>\n",
                    inline_markdown(standalone(item))
                ));
            }
            body.push_str("    </ul>\n  </div>\n");
        }
    }
    if let Some(details) = page.details.as_deref().filter(|d| !d.trim().is_empty()) {
        body.push_str(&format!(
            "  <details class=\"gx-full\"><summary>Details</summary>\n{}\n  </details>\n",
            block_markdown(details)
        ));
    }
    let generator = page
        .generator
        .as_deref()
        .map(|name| format!("<meta name=\"generator\" content=\"{}\">\n", attr(name)))
        .unwrap_or_default();
    format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
{generator}<title>{title}</title>
<style>
{STATUS_PAGE_STYLE}</style>
</head>
<body>
<gx-page>
{header}{body}</gx-page>
</body>
</html>
",
        title = esc(page.title.trim()),
    )
}

/// A bullet without the colon of a lead-in whose sub-points are not on the page: a page never
/// shows a line that ends in a colon with nothing under it.
fn standalone(line: &str) -> &str {
    line.trim().trim_end_matches(':').trim_end()
}

/// Markdown for one line (a bullet, a lede): links, bold and the like, without the `<p>` around
/// it. Raw HTML in the text is shown as text.
pub(crate) fn inline_markdown(text: &str) -> String {
    let html = block_markdown(text.trim());
    let trimmed = html.trim();
    match trimmed
        .strip_prefix("<p>")
        .and_then(|rest| rest.strip_suffix("</p>"))
    {
        Some(inner) if !inner.contains("<p>") => inner.to_string(),
        _ => trimmed.to_string(),
    }
}

/// Markdown for a whole report (GitHub flavour). Raw HTML in the text is shown as text.
pub(crate) fn block_markdown(text: &str) -> String {
    markdown::to_html_with_options(text, &markdown::Options::gfm())
        .unwrap_or_else(|_| format!("<p>{}</p>", esc(text)))
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn attr(text: &str) -> String {
    esc(text).replace('"', "&quot;")
}
