//! Static pre-publish guards for Live pages (Q644):
//! 1. Refuse generic page titles ("Report", "Options", "Mockups", "Questions", "Page", …).
//! 2. Refuse pages that group all visual blocks together and dump all questions at the bottom or top
//!    instead of placing each question right under its visual.
//!
//! Both run on raw source HTML and on prepared HTML (`rendered_markup` strips injected `<script>`
//! and `<style>`), so local pages and pages fetched from another computer (`--computer`) get the
//! exact same checks.

use super::autofix::parse_attributes;
use super::markup::{rendered_markup, tokens, Token};

/// Single-word generic titles that tell the reader nothing in the Inbox or `?` list.
const GENERIC_SINGLE_WORDS: &[&str] = &[
    "report",
    "reports",
    "options",
    "option",
    "mockups",
    "mockup",
    "questions",
    "question",
    "page",
    "pages",
    "summary",
    "summaries",
    "results",
    "result",
    "comparison",
    "comparisons",
    "review",
    "reviews",
    "overview",
    "update",
    "updates",
    "status",
    "plan",
    "plans",
    "decisions",
    "decision",
    "choices",
    "choice",
    "demo",
    "test",
    "tests",
    "untitled",
    "document",
    "doc",
    "docs",
    "index",
    "preview",
    "draft",
    "notes",
    "note",
    "findings",
    "analysis",
    "feedback",
    "proposal",
    "proposals",
    "design",
    "designs",
    "layout",
    "layouts",
    "ui",
    "changes",
    "output",
    "details",
    "info",
    "information",
    "list",
    "table",
    "chart",
    "graph",
    "visual",
    "visuals",
];

/// Common vague multi-word titles.
const GENERIC_PHRASES: &[&str] = &[
    "live page",
    "ghostex page",
    "gx page",
    "inline html",
    "html page",
    "status report",
    "summary report",
    "progress report",
    "test page",
    "demo page",
    "preview page",
    "draft page",
    "untitled page",
    "new page",
    "my page",
    "a few questions",
    "some questions",
    "open questions",
    "quick questions",
    "design options",
    "layout options",
    "ui options",
    "ui mockups",
    "design mockups",
    "layout mockups",
    "option comparison",
    "options comparison",
    "plan review",
    "code review",
    "status update",
    "quick update",
    "project status",
    "project update",
    "project report",
];

/// Returns a one-line refusal when `title` is empty or generic ("Report", "Options", "Mockups",
/// "Questions", "Page" and similar), or `None` when the title names a real subject.
pub(crate) fn generic_title_refusal(title: &str) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Some(
            "Refused: empty page title. Give the page a specific <title> or --title naming what it is about."
                .to_string(),
        );
    }
    let normalized = normalize_title(trimmed);
    if normalized.is_empty() || is_generic_title_phrase(&normalized) {
        return Some(format!(
            "Refused: generic page title \"{trimmed}\". Name what the page is actually about (for example \"Settings: where the extension catalog lives\") in <title> or --title."
        ));
    }
    // Strip a trailing number/version suffix like "Report 2", "Page #1", "Mockups v2", "Options (3)".
    if let Some(stem) = strip_trailing_counter(&normalized) {
        if is_generic_title_phrase(&stem) {
            return Some(format!(
                "Refused: generic page title \"{trimmed}\". Name what the page is actually about (for example \"Settings: where the extension catalog lives\") in <title> or --title."
            ));
        }
    }
    None
}

fn normalize_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_space = true;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

fn is_generic_title_phrase(normalized: &str) -> bool {
    GENERIC_SINGLE_WORDS.contains(&normalized) || GENERIC_PHRASES.contains(&normalized)
}

fn strip_trailing_counter(normalized: &str) -> Option<String> {
    let words: Vec<&str> = normalized.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    let last = *words.last()?;
    let is_counter = last.chars().all(|c| c.is_ascii_digit())
        || last
            .strip_prefix('v')
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
    if is_counter {
        Some(words[..words.len() - 1].join(" "))
    } else {
        None
    }
}

/// Returns a one-line refusal when a page groups all its visual blocks together and puts all its
/// `<gx-question>` elements at the bottom or at the top instead of placing each question right
/// under its visual.
pub(crate) fn question_placement_refusal(html: &str) -> Option<String> {
    let rendered = rendered_markup(html);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum EntryKind {
        Visual,
        Question,
    }
    struct PendingGroup {
        tag_name: String,
        depth: usize,
        order_slot: usize,
        has_visual: bool,
        has_question: bool,
        has_options: bool,
    }
    struct IconHost {
        tag_name: String,
        depth: usize,
    }
    struct OptionsGroup {
        tag_name: String,
        depth: usize,
        order_slot: usize,
        has_visual: bool,
    }

    let mut timeline: Vec<Option<EntryKind>> = Vec::new();
    let mut header_depth = 0usize;
    let mut question_depth = 0usize;
    let mut fixed_visual_depth: Option<(String, usize)> = None;
    let mut options_group: Option<OptionsGroup> = None;
    let mut pending_groups: Vec<PendingGroup> = Vec::new();
    let mut icon_host_stack: Vec<IconHost> = Vec::new();

    let mark_pending_visual = |pending: &mut [PendingGroup]| {
        if let Some(group) = pending.last_mut() {
            group.has_visual = true;
        }
    };

    for token in tokens(&rendered) {
        match token {
            Token::Start(tag) => {
                let attrs = parse_attributes(tag.head);
                let attr = |name: &str| {
                    attrs
                        .iter()
                        .find(|a| a.name == name)
                        .map(|a| a.value.trim())
                };
                let classes: Vec<&str> = attr("class")
                    .map(|c| c.split_whitespace().collect())
                    .unwrap_or_default();
                let has_class = |name: &str| classes.iter().any(|c| *c == name);

                if tag.name == "header" {
                    header_depth += 1;
                    continue;
                }
                if header_depth > 0 {
                    continue;
                }

                if tag.name == "gx-question" {
                    for group in &mut pending_groups {
                        group.has_question = true;
                    }
                    timeline.push(Some(EntryKind::Question));
                    question_depth += 1;
                    continue;
                }
                if question_depth > 0 {
                    continue;
                }

                if is_icon_host(&tag.name, &classes) {
                    icon_host_stack.push(IconHost {
                        tag_name: tag.name.clone(),
                        depth: 1,
                    });
                } else if let Some(host) = icon_host_stack.last_mut() {
                    if host.tag_name == tag.name {
                        host.depth += 1;
                    }
                }

                if let Some((ref name, ref mut depth)) = fixed_visual_depth {
                    if *name == tag.name {
                        *depth += 1;
                    }
                    continue;
                }

                if let Some(group) = options_group.as_mut() {
                    if tag.name == group.tag_name {
                        group.depth += 1;
                    }
                    if attr("data-question").is_some()
                        || is_visual_media_tag(&tag.name, &attrs, !icon_host_stack.is_empty())
                        || tag.name == "figure"
                        || has_class("gx-figure")
                        || has_class("gx-frame")
                        || has_class("flow")
                        || has_class("mini-win")
                    {
                        group.has_visual = true;
                    }
                    continue;
                }

                if has_class("gx-options") {
                    for group in &mut pending_groups {
                        group.has_options = true;
                    }
                    let slot = timeline.len();
                    timeline.push(None);
                    options_group = Some(OptionsGroup {
                        tag_name: tag.name.clone(),
                        depth: 1,
                        order_slot: slot,
                        has_visual: false,
                    });
                    continue;
                }

                if tag.name == "gx-wide" || has_class("gx-grid") {
                    let slot = timeline.len();
                    timeline.push(None);
                    pending_groups.push(PendingGroup {
                        tag_name: tag.name.clone(),
                        depth: 1,
                        order_slot: slot,
                        has_visual: false,
                        has_question: false,
                        has_options: false,
                    });
                    continue;
                }

                if let Some(group) = pending_groups.last_mut() {
                    if group.tag_name == tag.name {
                        group.depth += 1;
                    }
                }

                if tag.name == "figure" || has_class("gx-figure") || has_class("gx-frame") {
                    if !pending_groups.is_empty() {
                        mark_pending_visual(&mut pending_groups);
                    } else {
                        timeline.push(Some(EntryKind::Visual));
                    }
                    fixed_visual_depth = Some((tag.name.clone(), 1));
                    continue;
                }

                if is_visual_media_tag(&tag.name, &attrs, !icon_host_stack.is_empty()) {
                    if !pending_groups.is_empty() {
                        mark_pending_visual(&mut pending_groups);
                    } else {
                        timeline.push(Some(EntryKind::Visual));
                    }
                }
            }
            Token::End(tag) => {
                if tag.name == "header" && header_depth > 0 {
                    header_depth -= 1;
                    continue;
                }
                if header_depth > 0 {
                    continue;
                }
                if tag.name == "gx-question" && question_depth > 0 {
                    question_depth -= 1;
                    continue;
                }
                if question_depth > 0 {
                    continue;
                }
                if let Some(host) = icon_host_stack.last_mut() {
                    if host.tag_name == tag.name {
                        host.depth = host.depth.saturating_sub(1);
                        if host.depth == 0 {
                            icon_host_stack.pop();
                        }
                    }
                }
                if let Some((ref name, ref mut depth)) = fixed_visual_depth {
                    if *name == tag.name {
                        *depth = depth.saturating_sub(1);
                        if *depth == 0 {
                            fixed_visual_depth = None;
                        }
                    }
                    continue;
                }
                if let Some(group) = options_group.as_mut() {
                    if tag.name == group.tag_name {
                        group.depth = group.depth.saturating_sub(1);
                        if group.depth == 0 {
                            let done = options_group.take().expect("options group");
                            if done.has_visual {
                                timeline[done.order_slot] = Some(EntryKind::Visual);
                            }
                        }
                    }
                    continue;
                }
                if let Some(group) = pending_groups.last_mut() {
                    if group.tag_name == tag.name {
                        group.depth = group.depth.saturating_sub(1);
                        if group.depth == 0 {
                            let done = pending_groups.pop().expect("pending group");
                            if done.has_visual && !done.has_question && !done.has_options {
                                // If nested inside an outer pending group, bubble up instead of counting twice.
                                if let Some(parent) = pending_groups.last_mut() {
                                    parent.has_visual = true;
                                } else {
                                    timeline[done.order_slot] = Some(EntryKind::Visual);
                                }
                            } else if done.has_question {
                                for parent in &mut pending_groups {
                                    parent.has_question = true;
                                }
                            } else if done.has_options {
                                for parent in &mut pending_groups {
                                    parent.has_options = true;
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let entries: Vec<EntryKind> = timeline.into_iter().flatten().collect();
    let visual_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, kind)| (*kind == EntryKind::Visual).then_some(idx))
        .collect();
    let question_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, kind)| (*kind == EntryKind::Question).then_some(idx))
        .collect();

    if visual_indices.len() < 2 || question_indices.len() < 2 {
        return None;
    }
    let first_visual = *visual_indices.first()?;
    let last_visual = *visual_indices.last()?;
    let first_question = *question_indices.first()?;
    let last_question = *question_indices.last()?;

    if last_visual < first_question {
        return Some(format!(
            "Questions are grouped at the bottom instead of under each visual ({} visual blocks before all {} questions): put each <gx-question> right after the visual it asks about.",
            visual_indices.len(),
            question_indices.len()
        ));
    }
    if last_question < first_visual {
        return Some(format!(
            "Questions are grouped at the top instead of under each visual (all {} questions before {} visual blocks): put each <gx-question> right after the visual it asks about.",
            question_indices.len(),
            visual_indices.len()
        ));
    }
    None
}

fn is_icon_host_tag(tag: &str) -> bool {
    matches!(
        tag,
        "button" | "a" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
    )
}

fn is_icon_host(tag: &str, classes: &[&str]) -> bool {
    is_icon_host_tag(tag)
        || classes.iter().any(|c| {
            matches!(
                *c,
                "gx-chip" | "gx-eyebrow" | "gx-ribbon" | "gx-pill" | "gx-badge"
            )
        })
}

fn is_visual_media_tag(
    tag: &str,
    attrs: &[super::autofix::ParsedAttr<'_>],
    inside_icon_host: bool,
) -> bool {
    match tag {
        "img" | "video" | "canvas" => {
            if inside_icon_host {
                return false;
            }
            !is_tiny_dimension(attrs)
        }
        "svg" => {
            if inside_icon_host {
                return false;
            }
            !is_tiny_dimension(attrs)
        }
        _ => false,
    }
}

fn is_tiny_dimension(attrs: &[super::autofix::ParsedAttr<'_>]) -> bool {
    let numeric = |name: &str| -> Option<f64> {
        attrs
            .iter()
            .find(|a| a.name == name)
            .and_then(|a| a.value.trim().trim_end_matches("px").parse::<f64>().ok())
    };
    let tiny = |n: f64| n > 0.0 && n <= 32.0;
    match (numeric("width"), numeric("height")) {
        (Some(w), Some(h)) => tiny(w) && tiny(h),
        (Some(w), None) => tiny(w),
        (None, Some(h)) => tiny(h),
        (None, None) => false,
    }
}

/// Refuses page titles containing raw internal Ghostex identifiers (`W12`, `Q4816`, global refs
/// like `S1u:P2alb:G5a3u`), so Inbox rows read in plain language.
pub(crate) fn internal_id_title_refusal(title: &str) -> Option<String> {
    for raw in title.split_whitespace() {
        let tok = raw.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '{' | '}' | ':' | ';' | ',' | '.' | '"' | '\'' | '`'
            )
        });
        if tok.is_empty() {
            continue;
        }
        // Global session ref: S<id>:P<id>:G<id>
        let parts: Vec<&str> = tok.split(':').collect();
        if parts.len() == 3
            && parts[0].starts_with('S')
            && parts[1].starts_with('P')
            && parts[2].starts_with('G')
            && parts
                .iter()
                .all(|p| p.len() >= 2 && p.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            return Some(format!(
                "Refused: page title \"{title}\" contains internal session ref \"{tok}\". Use plain product words instead."
            ));
        }
        // Bare W<digits> or Q<digits> handle
        if let Some(rest) = tok.strip_prefix(['W', 'Q']) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return Some(format!(
                    "Refused: page title \"{title}\" contains internal ID \"{tok}\". Name the subject in plain words instead."
                ));
            }
        }
    }
    None
}

/// Refuses common visual defects on Live pages before they reach the user's Inbox (Coordinators v2):
/// 1. Worker threads must use the Ghostex v2 page kit (`<meta name="ghostex-page" content="v2">`
///    or `<gx-page>`), never hand-rolled legacy HTML.
/// 2. Author `<style>` blocks must not hard-code opaque black fills (`#000` / `#000000` /
///    `rgb(0,0,0)`) or pure `#fff` overrides directly on `body` / `.gx-btn` / `button` instead of
///    Ghostex `--gx-*` tokens (which breaks dark/light theme adaptation and glass surfaces).
/// 3. Empty `<img src="">` elements fail before publishing.
pub(crate) fn page_look_refusal(html: &str, require_v2: bool) -> Option<String> {
    let rendered = rendered_markup(html);
    if require_v2
        && !super::version::is_current_layout(html)
        && !super::version::uses_standard_layout(&rendered)
    {
        return Some(
            "Refused: worker Live pages must use the Ghostex v2 page kit (`<meta name=\"ghostex-page\" content=\"v2\">` and `<gx-page>`). Build from a JSON spec with `ghostex visual build` (`--example` or `--example status`)."
                .to_string(),
        );
    }
    // Check empty img src in rendered markup.
    for token in tokens(&rendered) {
        if let Token::Start(tag) = token {
            if tag.name == "img" {
                let attrs = parse_attributes(tag.head);
                let src = attrs
                    .iter()
                    .find(|a| a.name == "src")
                    .map(|a| a.value.trim())
                    .unwrap_or("");
                if src.is_empty() {
                    return Some(
                        "Refused: page contains an <img> with an empty src attribute. Embed a real image or remove the empty <img>."
                            .to_string(),
                    );
                }
            }
        }
    }
    // Inspect author <style> blocks (skip injected Ghostex kit/theme styles).
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(open_off) = lower[cursor..].find("<style") {
        let open = cursor + open_off;
        let Some(head_end_off) = lower[open..].find('>') else {
            break;
        };
        let head = &lower[open..open + head_end_off];
        let body_start = open + head_end_off + 1;
        let Some(close_off) = lower[body_start..].find("</style>") else {
            break;
        };
        let css = &lower[body_start..body_start + close_off];
        cursor = body_start + close_off + "</style>".len();
        if head.contains("data-ghostex")
            || head.contains("id=\"gx-")
            || head.contains("id=\"ghostex-theme\"")
            || head.contains("id=\"ghostex-kit\"")
        {
            continue;
        }
        let stripped = strip_css_comments(css);
        for rule in stripped.split('}') {
            let Some((selector, decls)) = rule.split_once('{') else {
                continue;
            };
            let sel = selector.trim();
            let targets_body = sel
                .split(',')
                .any(|s| matches!(s.trim(), "body" | "html" | "html, body" | "gx-page"));
            if targets_body && has_hardcoded_body_bg(decls) {
                return Some(
                    "Refused: author CSS overrides body/html background with a hard-coded colour. Let Ghostex's `--gx-bg` theme token style the canvas so light and dark modes stay legible."
                        .to_string(),
                );
            }
            let targets_glass_surface = sel.split(',').any(|s| {
                let s = s.trim();
                s.contains("button")
                    || s.contains(".gx-btn")
                    || s.contains(".gx-card")
                    || s.contains(".gx-pill")
                    || s.contains(".gx-chip")
                    || s.contains(".btn")
                    || s.contains(".card")
                    || s.contains(".pill")
                    || s.contains(".chip")
                    || s.contains(".badge")
            });
            if targets_glass_surface && has_solid_black_bg(decls) {
                return Some(
                    "Refused: author CSS uses a solid black fill (`#000` / `rgb(0,0,0)`) on a button, card, or pill. Use Ghostex's neutral `--gx-*` tokens instead."
                        .to_string(),
                );
            }
        }
    }
    None
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn has_hardcoded_body_bg(decls: &str) -> bool {
    for decl in decls.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim();
        if !matches!(prop, "background" | "background-color") {
            continue;
        }
        let val = val.trim().replace(' ', "");
        if val.contains("var(--gx-") || val == "transparent" || val == "inherit" || val == "none" {
            continue;
        }
        if matches!(
            val.as_str(),
            "#000"
                | "#000000"
                | "#111"
                | "#111111"
                | "#fff"
                | "#ffffff"
                | "black"
                | "white"
                | "rgb(0,0,0)"
                | "rgb(255,255,255)"
        ) {
            return true;
        }
    }
    false
}

fn has_solid_black_bg(decls: &str) -> bool {
    for decl in decls.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim();
        if !matches!(prop, "background" | "background-color") {
            continue;
        }
        let val = val.trim().replace(' ', "");
        if matches!(
            val.as_str(),
            "#000"
                | "#000000"
                | "black"
                | "rgb(0,0,0)"
                | "rgba(0,0,0,1)"
                | "rgba(0,0,0,0.9)"
                | "rgba(0,0,0,0.95)"
        ) {
            return true;
        }
    }
    false
}
