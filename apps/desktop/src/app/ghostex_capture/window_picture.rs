//! A picture of Ghostex's own main window as a PNG, for Submit to Community themes (Settings >
//! Themes > Your themes): the reviewer sees the theme as the person sees it.
use gpui::{Bounds, Pixels};

/// The widest picture sent: a full Retina window is several megabytes, more than a preview needs.
const MAX_WIDTH: u32 = 1800;

/// Everything on screen inside the main window's `frame`, scaled down to `MAX_WIDTH` and encoded
/// as PNG. Fails when Ghostex may not read the screen (macOS Screen Recording) or the display
/// server gives no pixels (a Wayland session without XWayland capture).
pub(crate) fn main_window_png(frame: Bounds<Pixels>, scale: f32) -> Result<Vec<u8>, String> {
    if !super::grab::screen_access(false) {
        return Err("Ghostex may not take pictures of the screen.".to_string());
    }
    let image = super::grab::grab_area(frame, scale)
        .ok_or_else(|| "Ghostex couldn\u{2019}t take a picture of the window.".to_string())?;
    let image = if image.width() > MAX_WIDTH {
        let height = (image.height() as f32 * MAX_WIDTH as f32 / image.width() as f32).round();
        image::imageops::resize(
            &image,
            MAX_WIDTH,
            height.max(1.0) as u32,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image
    };
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("The picture couldn\u{2019}t be saved: {error}"))?;
    Ok(bytes)
}
