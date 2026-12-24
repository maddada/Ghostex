//! Refuses a file that holds more than one page: something after the closing `</html>`, or a second
//! document's doctype, `<html>` or `<body>`. A browser draws all of it, so the reader sees the page
//! again under itself.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User, of a Live page whose author patched the built file with a script that pasted the whole page in a second time: "end of this live page. I see the live page repeated again but with another background and it's weird man ... I don't want to see the same live page twice." Every way of publishing or updating a page refuses such a file, `--allow-broken` included, since no emergency needs a page twice.
//! SEE-ALSO: server/src/ghostex_cli/show.rs and visual_page_check.rs (say it before the slow check), publish.rs (the gate every publish passes), source.rs and file_page.rs (updates from the page's file).

use super::markup::{tokens, Token};

/// How much of the extra content the message quotes.
const EXCERPT_CHARS: usize = 60;

/// What to tell the agent when `html` holds more than one page, or `None` for a single page.
pub(crate) fn doubled_page_refusal(html: &str) -> Option<String> {
    let start = second_start(html)?;
    let line = html[..start].matches('\n').count() + 1;
    let first_line = html[start..].lines().next().unwrap_or_default();
    let mut excerpt: String = first_line.chars().take(EXCERPT_CHARS).collect();
    if excerpt.len() < first_line.len() {
        excerpt.push('…');
    }
    let what = if holds_document(&html[start..]) {
        format!("this file holds two pages, one after the other. The second copy starts at line {line}: `{excerpt}`. The reader would see the page twice.")
    } else {
        format!("this file goes on after its closing </html>, at line {line}: `{excerpt}`. A page ends at </html>.")
    };
    Some(format!(
        "Refused: {what} Don't patch the built file by hand: change the spec and run `ghostex visual build` again, or write the file out again as one whole page. Then run ghostex show again."
    ))
}

fn is_html_doctype(declaration: &str) -> bool {
    // A pasted SVG file brings its own `<!DOCTYPE svg …>`, which the browser ignores.
    let mut words = declaration
        .trim_end_matches('>')
        .split_ascii_whitespace()
        .map(str::to_ascii_lowercase);
    words.next().as_deref() == Some("<!doctype") && words.next().as_deref() == Some("html")
}

fn holds_document(html: &str) -> bool {
    tokens(html).any(|token| match token {
        Token::Comment(range) => is_html_doctype(&html[range]),
        Token::Start(tag) => matches!(tag.name.as_str(), "html" | "body"),
        _ => false,
    })
}

/// Where the first thing that belongs to no single page starts. Scripts, styles, comments,
/// attribute values and `<template>` content are not the page's markup, so nothing in them counts.
fn second_start(html: &str) -> Option<usize> {
    let (mut doctype, mut any_tag, mut html_tag, mut body_tag) = (false, false, false, false);
    let (mut templates, mut foreign) = (0usize, 0usize);
    // Once the page closed: just past the last thing read, so text between tags is seen too.
    let mut closed: Option<usize> = None;
    for token in tokens(html) {
        let (start, end) = match &token {
            Token::Comment(range) => (range.start, range.end),
            Token::Start(tag) | Token::End(tag) => (tag.start, tag.end),
            Token::RawText => continue,
        };
        if let Some(from) = closed {
            if let Some(text) = text_start(html, from, start) {
                return Some(text);
            }
            closed = Some(end);
        }
        match token {
            Token::Comment(range) => {
                if templates == 0 && is_html_doctype(&html[range]) {
                    if closed.is_some() || html_tag || body_tag || (doctype && any_tag) {
                        return Some(start);
                    }
                    doctype = true;
                }
            }
            Token::Start(tag) => {
                if closed.is_some() {
                    return Some(start);
                }
                any_tag = true;
                match tag.name.as_str() {
                    "template" => templates += 1,
                    _ if templates > 0 => {}
                    // Drawing tools write `<foreignObject><body xmlns=…>` inside an SVG; the
                    // browser makes no second body of it.
                    "foreignobject" if !tag.head.ends_with('/') => foreign += 1,
                    "html" if foreign == 0 => {
                        if html_tag || body_tag {
                            return Some(start);
                        }
                        html_tag = true;
                    }
                    "body" if foreign == 0 => {
                        if body_tag {
                            return Some(start);
                        }
                        body_tag = true;
                    }
                    _ => {}
                }
            }
            Token::End(tag) => match tag.name.as_str() {
                "template" => templates = templates.saturating_sub(1),
                _ if templates > 0 => {}
                "foreignobject" => foreign = foreign.saturating_sub(1),
                "html" if foreign == 0 => closed = Some(end),
                _ => {}
            },
            Token::RawText => {}
        }
    }
    text_start(html, closed?, html.len())
}

/// Where the text between two tags starts, or `None` when there is only space.
fn text_start(html: &str, from: usize, to: usize) -> Option<usize> {
    let text = &html[from..to];
    let trimmed = text.trim_start();
    (!trimmed.is_empty()).then(|| from + text.len() - trimmed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<title>Merge it</title>\n</head>\n<body>\n<gx-questions><p>One background.</p></gx-questions>\n</body>\n</html>\n";

    fn with_body(body: &str) -> String {
        PAGE.replace("<p>One background.</p>", body)
    }

    #[test]
    fn the_page_a_failed_hand_edit_doubled_is_refused_with_its_line() {
        // Python's `rfind` found nothing (-1), so the edit became page + stray tag + page[7:].
        let doubled = format!(
            "{}<section data-question=\"auto\" data-choice=\"merge\"{}",
            PAGE,
            &PAGE[7..]
        );
        let refusal = doubled_page_refusal(&doubled).expect("refused");
        assert!(refusal.contains("two pages"), "{refusal}");
        assert!(refusal.contains("line 10:"), "{refusal}");
        assert!(refusal.contains("`<section data-question"), "{refusal}");
        assert!(refusal.contains("ghostex visual build"), "{refusal}");
    }

    #[test]
    fn other_second_pages_are_refused() {
        let inner = with_body("<div><!DOCTYPE html><html><body>again</body></html></div>");
        let unclosed = PAGE.replace("</body>\n</html>\n", "");
        for doubled in [
            format!("{PAGE}{PAGE}"),
            format!("{PAGE}<BODY><p>again</p>"),
            format!("{unclosed}{PAGE}"),
            format!("{unclosed}<body><p>again</p>"),
            "<!doctype html><gx-page>a</gx-page><!doctype html><gx-page>a</gx-page>".to_string(),
            inner,
        ] {
            let refusal = doubled_page_refusal(&doubled).expect(&doubled);
            assert!(refusal.contains("two pages"), "{refusal}");
        }
        for trailing in ["<p>more</p>", "more", "<!-- note --> more"] {
            let refusal = doubled_page_refusal(&format!("{PAGE}{trailing}")).expect(trailing);
            assert!(refusal.contains("goes on after"), "{refusal}");
        }
    }

    #[test]
    fn one_page_is_not_refused() {
        for page in [
            PAGE.to_string(),
            format!("{PAGE}\n  <!-- built by <html><body></html> -->\n\n"),
            "<gx-page><h1>No document tags</h1></gx-page>".to_string(),
            "<meta charset=\"utf-8\"><!doctype html><html><body>x</body></html>".to_string(),
            with_body("<script>var page = \"<!doctype html><html><body></body></html>\";</script>"),
            with_body("<style>/* </html><html><body> */</style>"),
            with_body("<!-- <!doctype html><html><body></body></html> -->"),
            with_body("<iframe srcdoc=\"<!doctype html><html><body>hi</body></html>\"></iframe>"),
            with_body("<template><html><body>row</body></html></template>"),
            with_body("<pre><code>&lt;!doctype html&gt;\n&lt;html&gt;&lt;body&gt;&lt;/html&gt;</code></pre>"),
            with_body("<textarea><html><body></html></textarea>"),
            with_body("<?xml version=\"1.0\"?><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x\"><svg></svg>"),
            with_body("<svg><foreignObject><body xmlns=\"http://www.w3.org/1999/xhtml\">label</body></foreignObject></svg>"),
        ] {
            assert_eq!(doubled_page_refusal(&page), None, "{page}");
        }
    }

    /// Reads the pages stored on this computer (never writes): `GHOSTEX_LIVE_PAGES_DIR=<gxserver
    /// state>/visual-pages cargo test stored_live_pages -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads a folder of real pages"]
    fn stored_live_pages() {
        let folder = std::env::var("GHOSTEX_LIVE_PAGES_DIR").expect("GHOSTEX_LIVE_PAGES_DIR");
        let (mut read, mut refused) = (0, 0);
        for entry in std::fs::read_dir(folder).expect("the folder").flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "html") {
                continue;
            }
            let Ok(html) = std::fs::read_to_string(&path) else {
                continue;
            };
            read += 1;
            if let Some(refusal) = doubled_page_refusal(&html) {
                refused += 1;
                println!("{}: {refusal}", path.display());
            }
        }
        println!("{read} pages read, {refused} refused");
    }
}
