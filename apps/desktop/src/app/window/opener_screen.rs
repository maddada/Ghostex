//! Where a window opens that belongs in the middle of a screen: the one its opener is on. GPUI alone
//! takes the main screen, and on Linux the middle of all screens together, because one X screen
//! spans every monitor.

use gpui::{AnyWindowHandle, App, Bounds, DisplayId, Pixels, Size};

use super::popup_frame::PopupOwner;

/// The middle of the screen `opener` is on, and that screen: the main one without an opener, when
/// its screen is gone, and while `opener` is being updated.
pub(crate) fn centered_over(
    opener: Option<AnyWindowHandle>,
    size: Size<Pixels>,
    cx: &mut App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    let place = opener.and_then(|opener| {
        opener
            .update(cx, |_, window, cx| {
                (PopupOwner::of(window, cx), window.scale_factor())
            })
            .ok()
    });
    match place {
        Some((owner, scale)) => centered_on_screen_of(owner, scale, size, cx),
        None => (Bounds::centered(None, size, cx), None),
    }
}

/// [`centered_over`] for an opener whose place is known already. `scale` is its scale factor.
pub(crate) fn centered_on_screen_of(
    owner: PopupOwner,
    scale: f32,
    size: Size<Pixels>,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    #[cfg(target_os = "linux")]
    {
        use crate::app::hey_ghostex::screens;
        let screens = screens::all(scale, cx);
        // The first monitor when the opener's is gone.
        let index = screens::at(&screens, owner.frame.center()).unwrap_or(0);
        if let Some(screen) = screens.get(index) {
            let room = screen.visible;
            return (
                Bounds::centered_at(room.center(), size.min(&room.size)),
                Some(screen.id),
            );
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = scale;
    let display_id = owner.display_id.filter(|id| cx.find_display(*id).is_some());
    (Bounds::centered(display_id, size, cx), display_id)
}
