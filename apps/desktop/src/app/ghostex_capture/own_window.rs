//! A picture of Ghostex's own window as a card opens over it, blurred once for the card's
//! background (helpers/frozen_glass.rs). It stays in memory and is never saved.
//!
//! The window's own pixels are read, not the screen's: the card, the menu it was opened from and
//! other apps over Ghostex have windows of their own and are left out, and a Wayland session shows
//! an X11 app no screen.

use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyWindowHandle, App, Bounds, Pixels, Window};

use crate::app::helpers::{FrozenGlass, POINTS_PER_PIXEL};

/// How long to wait for the app's next frame before taking the picture without it.
const NO_FRAME: Duration = Duration::from_millis(250);

/// One of the app's windows to picture: its native handle (an X11 window id, an HWND) and where its
/// content is, in screen points.
#[derive(Clone, Copy)]
pub(crate) struct PicturedWindow {
    pub(crate) native: usize,
    pub(crate) frame: Bounds<Pixels>,
}

impl PicturedWindow {
    fn of(window: &Window) -> Option<Self> {
        let native = crate::app::helpers::cef_parent_native_view(window).ok()?;
        Some(Self {
            native: native as usize,
            frame: Bounds::new(window.bounds().origin, window.viewport_size()),
        })
    }
}

/// Whether a card gets a picture at all: macOS blurs behind it by itself, and with window glass off
/// it is solid.
fn pictures_cards() -> bool {
    !cfg!(target_os = "macos") && crate::app::helpers::window_glass_active()
}

fn waiting(window: PicturedWindow, round: bool) -> FrozenGlass {
    let light = crate::app::helpers::chrome_uses_light_appearance();
    FrozenGlass::waiting(window.frame, light, round)
}

fn take(glass: &FrozenGlass, window: PicturedWindow, over: Vec<PicturedWindow>) {
    let base = gpui::Rgba::from(crate::app::helpers::workspace_background_color());
    let base = [base.b, base.g, base.r].map(|channel| (channel * 255.0).round() as u8);
    glass.take_in_background(crate::app::helpers::frosted_surface_blur(), move || {
        pixels(window, &over, base)
    });
}

/// The app's window `main` (`window` says where it is), with the app's dialogs `over` it (bottom
/// first), for a card in a window of its own. It is taken once the window has drawn its next frame,
/// so a menu inside it that the card was opened from is gone.
pub(crate) fn freeze_behind_card(
    main: Option<AnyWindowHandle>,
    window: PicturedWindow,
    over: Vec<AnyWindowHandle>,
    cx: &mut App,
) -> Option<FrozenGlass> {
    if !pictures_cards() {
        return None;
    }
    let round = see_through_windows();
    let glass = waiting(window, round);
    let start: Rc<dyn Fn(&mut App)> = {
        let glass = glass.clone();
        let started = std::cell::Cell::new(false);
        Rc::new(move |cx: &mut App| {
            if started.replace(true) {
                return;
            }
            let over = over
                .iter()
                .filter_map(|dialog| {
                    dialog
                        .update(cx, |_, window, _| PicturedWindow::of(window))
                        .ok()
                        .flatten()
                })
                .collect();
            take(&glass, window, over);
        })
    };
    // Without a compositing manager the card itself is in the window's pixels as soon as it shows.
    if !round {
        start(cx);
        return Some(glass);
    }
    let after_frame = start.clone();
    // Deferred: the click that opens a card arrives while the window is being updated.
    cx.defer(move |cx| {
        let Some(main) = main else {
            return after_frame(cx);
        };
        let _ = main.update(cx, |_, window, _| {
            // The first comes before the next frame is drawn, the second after it.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, cx| after_frame(cx));
            });
        });
    });
    cx.spawn(async move |cx| {
        cx.background_executor().timer(NO_FRAME).await;
        cx.update(|cx| start(cx));
    })
    .detach();
    Some(glass)
}

/// [`freeze_behind_card`] from inside an update of the window behind the card.
pub(crate) fn freeze_behind_card_over(window: &Window, cx: &mut App) -> Option<FrozenGlass> {
    let pictured = PicturedWindow::of(window)?;
    freeze_behind_card(Some(window.window_handle()), pictured, Vec::new(), cx)
}

/// `window` as it is on the screen now, for a card drawn inside it from its next frame on.
pub(crate) fn freeze_shown_window(window: &Window) -> Option<FrozenGlass> {
    if !pictures_cards() {
        return None;
    }
    let window = PicturedWindow::of(window)?;
    let glass = waiting(window, false);
    take(&glass, window, Vec::new());
    Some(glass)
}

/// Whether a window's transparent corners show what is behind them. Without a compositing manager
/// X11 draws them black (linux_x11_round_window.rs).
pub(crate) fn see_through_windows() -> bool {
    #[cfg(target_os = "linux")]
    return crate::linux_x11_round_window::RoundWindow::without_compositor(0).is_none();
    #[cfg(not(target_os = "linux"))]
    true
}

/// `window` with `over` on it, opaque on `base`, blue first, at `POINTS_PER_PIXEL`. Each window is
/// shrunk before its see-through parts are laid on the others: a glass window is all see-through,
/// and a big one has millions of pixels.
fn pixels(
    window: PicturedWindow,
    over: &[PicturedWindow],
    base: [u8; 3],
) -> Option<image::RgbaImage> {
    let small = |window: &PicturedWindow| {
        let side = |points: Pixels| (f32::from(points) / POINTS_PER_PIXEL).round().max(1.0) as u32;
        let size = window.frame.size;
        window_pixels(window.native).map(|full| shrink(&full, side(size.width), side(size.height)))
    };
    let mut image = small(&window)?;
    for pixel in image.pixels_mut() {
        pixel.0 = blend(pixel.0, base);
    }
    for dialog in over {
        let Some(top) = small(dialog) else {
            continue;
        };
        let at = dialog.frame.origin - window.frame.origin;
        let place = |value: Pixels| (f32::from(value) / POINTS_PER_PIXEL).round() as i64;
        lay_over(&mut image, &top, place(at.x), place(at.y));
    }
    Some(image)
}

/// CDXC:AppModal 2026-12-26 WHY:
/// Each small pixel is the average of `SAMPLES` x `SAMPLES` spread over the ones it stands for. `image::imageops::thumbnail` reads all of them, which took over two seconds for a full window in a local start (the app's own crate, generic code included, is not optimized there), so its cards never got their picture. The blur that follows is far wider than what is skipped.
pub(crate) fn shrink(full: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    const SAMPLES: usize = 3;
    let (from_width, from_height) = (full.width() as usize, full.height() as usize);
    let (width, height) = (width as usize, height as usize);
    let source: &[u8] = full.as_raw();
    let at = |index: usize, small: usize, full: usize| {
        ((2 * index + 1) * full / (2 * small * SAMPLES)).min(full - 1)
    };
    let columns: Vec<usize> = (0..width * SAMPLES)
        .map(|column| at(column, width, from_width) * 4)
        .collect();
    let mut small = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let rows: [usize; SAMPLES] = std::array::from_fn(|sample| {
            at(row * SAMPLES + sample, height, from_height) * from_width * 4
        });
        for columns in columns.chunks_exact(SAMPLES) {
            let mut sum = [0usize; 4];
            for row in rows {
                for column in columns {
                    let pixel = &source[row + column..row + column + 4];
                    sum[0] += pixel[0] as usize;
                    sum[1] += pixel[1] as usize;
                    sum[2] += pixel[2] as usize;
                    sum[3] += pixel[3] as usize;
                }
            }
            small.extend(sum.map(|sum| (sum / (SAMPLES * SAMPLES)) as u8));
        }
    }
    image::RgbaImage::from_raw(width as u32, height as u32, small).unwrap_or_default()
}

/// `top`, whose colours are premultiplied, on the opaque `under`. A channel above the alpha means the
/// alpha is not one (a page's 24-bit window leaves it 0), so the pixel is opaque.
fn blend(top: [u8; 4], under: [u8; 3]) -> [u8; 4] {
    let [b, g, r, a] = top;
    let shows = if a < b.max(g).max(r) {
        0
    } else {
        u32::from(255 - a)
    };
    let mix = |top: u8, under: u8| {
        (u32::from(top) + (u32::from(under) * shows + 127) / 255).min(255) as u8
    };
    [mix(b, under[0]), mix(g, under[1]), mix(r, under[2]), 255]
}

fn lay_over(image: &mut image::RgbaImage, top: &image::RgbaImage, x: i64, y: i64) {
    for (column, row, pixel) in top.enumerate_pixels() {
        let (x, y) = (x + i64::from(column), y + i64::from(row));
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            continue;
        };
        if let Some(under) = image.get_pixel_mut_checked(x, y) {
            let [b, g, r, _] = under.0;
            under.0 = blend(pixel.0, [b, g, r]);
        }
    }
}

#[cfg(target_os = "macos")]
fn window_pixels(_native: usize) -> Option<image::RgbaImage> {
    None
}

/// An X11 window's content with the pages inside it, blue first, with the alpha it holds.
#[cfg(target_os = "linux")]
fn window_pixels(native: usize) -> Option<image::RgbaImage> {
    use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};

    let window = native as u32;
    let (connection, _) = x11rb::connect(None).ok()?;
    let geometry = connection.get_geometry(window).ok()?.reply().ok()?;
    let (width, height) = (geometry.width, geometry.height);
    let reply = connection
        .get_image(ImageFormat::Z_PIXMAP, window, 0, 0, width, height, !0)
        .ok()?
        .reply()
        .ok()?;
    let mut pixels = reply.data;
    pixels.truncate(width as usize * height as usize * 4);
    image::RgbaImage::from_raw(u32::from(width), u32::from(height), pixels)
}

/// A window's content with the pages inside it, blue first, as the desktop compositor has it.
#[cfg(target_os = "windows")]
fn window_pixels(native: usize) -> Option<image::RgbaImage> {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::{PW_CLIENTONLY, PrintWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, PW_RENDERFULLCONTENT};

    let window = native as HWND;
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetClientRect(window, &mut rect) == 0 || rect.right <= 0 || rect.bottom <= 0 {
            return None;
        }
        let (width, height) = (rect.right, rect.bottom);
        let screen = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap);
        let printed = PrintWindow(window, memory, PW_CLIENTONLY | PW_RENDERFULLCONTENT);
        SelectObject(memory, previous);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        if printed == 0 || lines == 0 {
            return None;
        }
        image::RgbaImage::from_raw(width as u32, height as u32, pixels)
    }
}
