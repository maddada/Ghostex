//! Opening Hey Ghostex's own windows over other apps: the tab, the pictures to draw on and the card.
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: these are windows of their own although Ghostex draws what floats
//! inside its window: they belong over the app the user is in, like the capture tool's. They never
//! take the keyboard by themselves, so typing and shortcuts keep going to that app; the card does after
//! a click on its list, and when the shortcut opened it to type in (`typing.rs`).

use gpui::{
    App, Bounds, Context, Entity, Pixels, Render, Subscription, TitlebarOptions, WeakEntity,
    Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};

use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform::{self, NativeWindow};
use crate::app::window::popup_frame;

/// Told when something in these windows changed. They watch this and not the app: the pen and the
/// words change many times a second, and Ghostex's own window must not draw itself again with them.
pub(crate) struct Redraw;

impl GhostexGpuiApp {
    pub(super) fn redraw_hey_ghostex(&self, cx: &mut App) {
        if let Some(redraw) = &self.hey_ghostex.redraw {
            redraw.update(cx, |_, cx| cx.notify());
        }
    }

    /// What was drawn on the pictures of the screens changed. They are as big as the screens, so
    /// they don't draw themselves again with every word and every sound.
    pub(super) fn redraw_hey_ghostex_ink(&self, cx: &mut App) {
        if let Some(ink) = &self.hey_ghostex.ink {
            ink.update(cx, |_, cx| cx.notify());
        }
        self.redraw_hey_ghostex(cx);
    }
}

pub(super) fn watch<V: 'static>(
    app: &WeakEntity<GhostexGpuiApp>,
    cx: &mut Context<V>,
) -> Subscription {
    let redraw = app
        .upgrade()
        .and_then(|app| app.read(cx).hey_ghostex.redraw.clone());
    watch_only(redraw, cx)
}

pub(super) fn watch_only<V: 'static>(
    redraw: Option<Entity<Redraw>>,
    cx: &mut Context<V>,
) -> Subscription {
    match redraw {
        Some(redraw) => cx.observe(&redraw, |_, _, cx| cx.notify()),
        None => Subscription::new(|| {}),
    }
}

/// The name of these windows on Linux, where the desktop lists them among the user's own
/// (`app_windows.rs`) and has rules by name (`linux_hyprland.rs`).
pub(crate) const TITLE: &str = "Hey Ghostex";
/// The card's own, which gets the keyboard by it.
pub(crate) const CARD_TITLE: &str = "Hey Ghostex card";
/// The pictures of the screens, which stay under the card.
pub(crate) const PICTURE_TITLE: &str = "Hey Ghostex picture";
/// Every window of these.
pub(crate) const TITLES: [&str; 3] = [TITLE, CARD_TITLE, PICTURE_TITLE];

/// What a window of Hey Ghostex is, which says how far to the front it stays.
///
/// CDXC:HeyGhostex 2026-12-28 DECISION: User, after a click on Ghostex put its window over Hey Ghostex: "Can we please not have this happen at all? Like we should always have it on top". The pill, the card and the pictures stay over every app and over all of Ghostex's own windows, whatever is clicked. Only the system's own questions, such as for a permission, come over them.
/// SEE-ALSO: apps/desktop/native/macos/GpuiHeyGhostexLevels.m.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub(super) enum Piece {
    Pill = 0,
    /// A still picture of a whole screen, to draw on.
    Picture = 1,
    /// Over the pictures.
    Card = 2,
}

impl Piece {
    fn keep_in_front(self, native: NativeWindow) {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn GhostexGpuiHeyGhostexSetPiece(native_view: *mut std::ffi::c_void, piece: i32);
            }
            unsafe { GhostexGpuiHeyGhostexSetPiece(native as *mut std::ffi::c_void, self as i32) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = native;
    }
}

pub(super) struct Floating<V> {
    pub(super) handle: WindowHandle<V>,
    pub(super) native: NativeWindow,
    pub(super) scale: f32,
    pub(super) frame: Bounds<Pixels>,
}

impl<V: Render + 'static> Floating<V> {
    /// `under` is a window it must not cover, not even for a moment. macOS sees to that by the level
    /// of the `piece`, and X11 has nothing for it.
    pub(super) fn open(
        piece: Piece,
        frame: Bounds<Pixels>,
        under: Option<NativeWindow>,
        background: WindowBackgroundAppearance,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Option<Self> {
        let title = match piece {
            Piece::Card => CARD_TITLE,
            Piece::Pill => TITLE,
            Piece::Picture => PICTURE_TITLE,
        };
        let (bounds, display_id) = popup_frame::place_global(frame, cx);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id,
                    titlebar: cfg!(target_os = "linux").then(|| TitlebarOptions {
                        title: Some(title.into()),
                        ..Default::default()
                    }),
                    focus: false,
                    show: !(cfg!(target_os = "windows") && under.is_some()),
                    kind: WindowKind::PopUp,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    app_id: crate::gpui_platform_window_app_id(),
                    icon: crate::gpui_platform_window_icon(),
                    window_background: background,
                    ..Default::default()
                },
                move |window, cx| {
                    popup_frame::strip_gpui_popup_window_frame(window);
                    build(window, cx)
                },
            )
            .ok()?;
        let native = handle.update(cx, |_, window, _| {
            crate::app::helpers::cef_parent_native_view(window)
                .ok()
                .map(|view| (view as usize, window.scale_factor()))
        });
        let Some((native, scale)) = native.ok().flatten() else {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            return None;
        };
        platform::prepare_floating_window(native, false);
        match under {
            #[cfg(target_os = "windows")]
            Some(over) => platform::show_window_under(native, over, frame, scale),
            _ => platform::set_window_frame(native, frame, scale),
        }
        if piece == Piece::Picture {
            platform::cover_screen(native, frame);
        }
        piece.keep_in_front(native);
        Some(Self {
            handle,
            native,
            scale,
            frame,
        })
    }

    pub(super) fn close(self, cx: &mut App) {
        cx.defer(move |cx| {
            let _ = self
                .handle
                .update(cx, |_, window, _| window.remove_window());
        });
    }

    /// The app's zoom is `by` times what it was: the window keeps its corner on the screen and
    /// grows with what it shows.
    pub(super) fn follow_zoom(&mut self, by: f32, cx: &mut App) {
        self.scale *= by;
        let frame = Bounds::new(self.frame.origin.map(|side| side / by), self.frame.size);
        // The same numbers are another place now.
        self.frame = Bounds::default();
        self.place(frame, cx);
    }

    pub(super) fn place(&mut self, frame: Bounds<Pixels>, cx: &mut App) {
        if self.frame == frame {
            return;
        }
        let resized = self.frame.size != frame.size;
        self.frame = frame;
        let handle = self.handle;
        #[cfg(not(target_os = "linux"))]
        platform::set_window_frame(self.native, frame, self.scale);
        // GPUI holds the frame a pop-up opened at for a moment, and undoes one it wasn't told of.
        // The tab is dragged from its own window's event, which has to end first.
        #[cfg(target_os = "linux")]
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.set_x11_frame(frame));
        });
        if resized {
            // GPUI learns a new size only from the platform's resize callback, which gives up while
            // the app is borrowed; the bounds are read again once this update has ended.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| window.bounds_changed(cx));
            });
        }
    }
}
