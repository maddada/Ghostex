//! Shared by desktop and web buttons. Accessible names are independent of hover text.
use gpui::{AnyView, App, SharedString, Window};
use gpui_component::tooltip::split_trailing_shortcut;

/// CDXC:Tooltips 2026-12-12 DECISION:
/// User: don't repeat visible button text in tooltips anywhere. Pass an empty visible label for icons and cut labels, which still need their full name on hover.
pub(crate) fn button_tooltip(
    visible: &str,
    title: &str,
    keys: &str,
) -> Option<impl Fn(&mut Window, &mut App) -> AnyView + use<>> {
    let (title, embedded) = split_trailing_shortcut(title).unwrap_or((title, ""));
    let keys = if keys.trim().is_empty() {
        embedded
    } else {
        keys.trim()
    };
    let detail = button_detail(visible, title);
    if detail.is_empty() && keys.is_empty() {
        return None;
    }
    let detail = SharedString::from(detail.to_owned());
    let keys = SharedString::from(keys.to_owned());
    Some(move |window: &mut Window, cx: &mut App| {
        crate::app::screenshot_mode::tooltip(detail.clone())
            .keys(keys.clone())
            .build(window, cx)
    })
}

/// Remove a redundant heading, never a word embedded in an explanation.
pub(crate) fn button_detail<'a>(visible: &str, title: &'a str) -> &'a str {
    let visible = visible.trim();
    let title = title.trim();
    if visible.is_empty() {
        return title;
    }
    let Some((heading, tail)) = title.split_at_checked(visible.len()) else {
        return title;
    };
    if !heading.eq_ignore_ascii_case(visible) {
        return title;
    }
    if tail.is_empty() {
        return "";
    }
    for separator in ["\n", ": ", " · ", " — "] {
        if let Some(rest) = tail.strip_prefix(separator) {
            return rest.trim();
        }
    }
    // Compact cards keep the shortcut in their text instead of drawing keycaps.
    if split_trailing_shortcut(title).is_some_and(|(label, _)| label == heading) {
        return tail.trim();
    }
    title
}
