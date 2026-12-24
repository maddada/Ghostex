//! Letters typed while the keyboard goes to a chat or a terminal that is not drawn yet: it is a
//! picture, or the strip is still on its way to it.

use gpui::{App, FocusHandle, InteractiveElement as _, IntoElement, Styled as _, Window, div};

use super::body::Body;

/// The message box or the terminal that got the keyboard and has not been drawn live since.
pub(super) fn undrawn_keyboard(body: &Body, window: &Window, cx: &App) -> Option<FocusHandle> {
    let keyboard = body.keyboard(cx)?;
    (keyboard.is_focused(window) && !body.painted_focused(cx)).then_some(keyboard)
}

/// Keys go to what is focused only if that is in the frame. This is, in its place: the window's
/// root takes them on the way and types them into the chat or the terminal (render/root.rs).
pub(super) fn doorstep(body: &Body, window: &Window, cx: &App) -> Option<impl IntoElement> {
    let keyboard = undrawn_keyboard(body, window, cx)?;
    Some(div().absolute().size_0().track_focus(&keyboard))
}
