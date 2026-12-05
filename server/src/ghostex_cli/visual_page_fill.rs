//! The page colour check `ghostex show` and `ghostex visual check` run in Chrome: a v2 page
//! (`<meta name="ghostex-page" content="v2">`) that gives `html`, `:root` or `body` a background
//! is told that Ghostex doesn't show it, and to put the colour on a card or panel.
//!
//! CDXC:SessionChat 2026-12-04 DECISION:
//! User picked "A. Artwork always shows" (Q398): on a v2 page Ghostex ignores a page-wide background, so the reader's artwork, wallpaper, dusk or dawn always shows behind the page (server/src/visual_pages/theme.rs). The page guide already says to leave `html` and `body` transparent; this check tells the agent who did it anyway, without refusing the page.
//! CDXC:SessionChat 2026-12-04 WHY:
//! Read from the page Chrome has already drawn, not from its source: a hand-written CSS scan misread gradients, `color-mix()`, `::selection` and `:is(html, body)` rules, nested rules and data URLs. `PROBE` lifts the theme's backdrop and the v2 rules for one synchronous read (`data-gx-thumbnail` and `data-gx-read-paint`, as the kit's follow paint does), so what is left on `html` and `body` is the page's own, and a canvas tells whether its colour shows at all, whatever colour syntax it uses. `ghostex show` without Chrome skips this as it skips its other page checks.

use serde_json::Value;

/// Runs in the checked page; answers the page-wide backgrounds of a v2 page, or `[]`.
pub(crate) const PROBE: &str = r#"(() => {
  const d = document.documentElement;
  const meta = document.querySelector('meta[name="ghostex-page" i]');
  if (!meta || (meta.getAttribute('content') || '').trim().toLowerCase() !== 'v2' || d.hasAttribute('data-gx-app')) return [];
  const lifted = ['data-gx-read-paint', 'data-gx-thumbnail'].filter((name) => !d.hasAttribute(name));
  const found = [];
  try {
    for (const name of lifted) d.setAttribute(name, '');
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    // Without a canvas, only a colour Chrome spells as fully clear counts as clear.
    const shows = (colour) => {
      if (!ctx) return !/^(transparent|rgba\(0, 0, 0, 0\))$/.test(colour);
      ctx.clearRect(0, 0, 1, 1);
      ctx.fillStyle = 'transparent';
      ctx.fillStyle = colour;
      ctx.fillRect(0, 0, 1, 1);
      return ctx.getImageData(0, 0, 1, 1).data[3] > 0;
    };
    for (const [element, node] of [['html', d], ['body', document.body]]) {
      if (!node) continue;
      const style = getComputedStyle(node);
      const image = style.backgroundImage !== 'none' ? style.backgroundImage : '';
      const colour = shows(style.backgroundColor) ? style.backgroundColor : '';
      if (image || colour) found.push({ element, colour, image: image.length > 80 ? image.slice(0, 77) + '...' : image });
    }
  } finally {
    for (const name of lifted) d.removeAttribute(name);
  }
  return found;
})()"#;

/// The warnings from every width the page was checked at, each once, so a colour a page sets only
/// at some widths (an `@media` rule) is found too.
pub(crate) fn findings_across(
    results: &[super::visual_page_check::PageCheckResult],
) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for finding in results.iter().flat_map(|result| findings(&result.report)) {
        if !all.contains(&finding) {
            all.push(finding);
        }
    }
    all
}

/// One warning per element `PROBE` found coloured (`report.pageFill`).
pub(crate) fn findings(report: &Value) -> Vec<String> {
    let Some(found) = report.get("pageFill").and_then(Value::as_array) else {
        return Vec::new();
    };
    found
        .iter()
        .filter_map(|item| {
            let element = item.get("element").and_then(Value::as_str)?;
            let text = |key: &str| {
                item.get(key)
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
            };
            let what = match (text("colour"), text("image")) {
                (Some(colour), Some(image)) => format!("{colour} and {image}"),
                (Some(colour), None) => colour.to_string(),
                (None, Some(image)) => image.to_string(),
                (None, None) => return None,
            };
            let name = if element == "html" {
                "`html` (or `:root`)"
            } else {
                "`body`"
            };
            Some(format!(
                "The page gives {name} a background ({what}), which colours the whole page. Ghostex doesn't show a page-wide colour on a Ghostex page: the reader's artwork or wallpaper shows behind it instead. Remove it, and put the colour on a card or panel (`.gx-card`, or your own box with `background: var(--gx-card)`)."
            ))
        })
        .collect()
}
