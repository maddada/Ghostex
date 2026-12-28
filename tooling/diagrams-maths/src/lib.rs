//! The `diagrams-maths` first-use part: Mermaid diagrams (mermaid-rs-renderer) and maths formulas
//! (RaTeX) behind three plain C functions, which the desktop loads the first time it needs one
//! (apps/desktop/src/app/drawings.rs).
//!
//! Only plain bytes and numbers cross the boundary, because the two sides are built apart: text
//! goes in as UTF-8, and a [`Reply`] comes back that [`ghostex_drawing_free`] takes again. Raise
//! `DRAWINGS_ABI` when any of it changes, and the part's `contract` in packages/first-use/parts.json
//! with it.

use std::panic::catch_unwind;

pub const DRAWINGS_ABI: u32 = 1;

/// The bytes are the drawing.
pub const DRAWN: u32 = 0;
/// The bytes are UTF-8 text that says why there is no drawing.
pub const REFUSED: u32 = 1;

/// One drawing. A diagram's bytes are its SVG. A formula's are how dark each pixel is, one byte a
/// pixel, `width` by `height`, so the desktop paints it in any colour.
#[repr(C)]
pub struct Reply {
    pub outcome: u32,
    pub width: u32,
    pub height: u32,
    /// How far a formula's baseline sits below its top, in logical pixels.
    pub baseline: f32,
    pub bytes: *mut u8,
    pub len: usize,
}

#[derive(Default)]
struct Drawing {
    width: u32,
    height: u32,
    baseline: f32,
    bytes: Vec<u8>,
}

/// Runs `draw` on the text at `text`; a panic inside it is a refusal.
///
/// # Safety
/// `text` points at `len` readable bytes.
unsafe fn reply(
    text: *const u8,
    len: usize,
    draw: impl FnOnce(&str) -> Result<Drawing, String> + std::panic::UnwindSafe,
) -> Reply {
    let text = if len == 0 {
        &[]
    } else {
        // SAFETY: the caller's promise.
        unsafe { std::slice::from_raw_parts(text, len) }
    };
    let drawn = std::str::from_utf8(text)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            catch_unwind(|| draw(text)).unwrap_or_else(|_| Err("the renderer stopped".to_string()))
        });
    let (outcome, drawing) = match drawn {
        Ok(drawing) => (DRAWN, drawing),
        Err(why) => (
            REFUSED,
            Drawing {
                bytes: why.into_bytes(),
                ..Drawing::default()
            },
        ),
    };
    let bytes = Box::leak(drawing.bytes.into_boxed_slice());
    Reply {
        outcome,
        width: drawing.width,
        height: drawing.height,
        baseline: drawing.baseline,
        len: bytes.len(),
        bytes: bytes.as_mut_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ghostex_drawings_abi() -> u32 {
    DRAWINGS_ABI
}

/// Mermaid text to SVG: a transparent background and Inter, in the dark or light theme.
///
/// # Safety
/// `text` points at `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ghostex_draw_diagram(text: *const u8, len: usize, light: bool) -> Reply {
    // SAFETY: the caller's promise.
    unsafe { reply(text, len, |source| diagram(source, light)) }
}

fn diagram(source: &str, light: bool) -> Result<Drawing, String> {
    let mut theme = if light {
        mermaid_rs_renderer::Theme::modern()
    } else {
        mermaid_rs_renderer::Theme::dark()
    };
    theme.background = "transparent".into();
    theme.font_family = "Inter, Helvetica Neue, Arial, sans-serif".into();
    let options = mermaid_rs_renderer::RenderOptions {
        theme,
        ..Default::default()
    };
    let svg = mermaid_rs_renderer::render_with_options(source, options)
        .map_err(|error| error.to_string())?;
    Ok(Drawing {
        bytes: svg.into_bytes(),
        ..Drawing::default()
    })
}

/// LaTeX typeset at `font_size` logical pixels per em and `dpr` device pixels per logical pixel,
/// with `padding` logical pixels of air around it.
///
/// # Safety
/// `text` points at `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ghostex_draw_formula(
    text: *const u8,
    len: usize,
    font_size: f32,
    padding: f32,
    dpr: f32,
) -> Reply {
    // SAFETY: the caller's promise.
    unsafe { reply(text, len, |latex| formula(latex, font_size, padding, dpr)) }
}

fn formula(latex: &str, font_size: f32, padding: f32, dpr: f32) -> Result<Drawing, String> {
    let nodes = ratex_parser::parse(latex).map_err(|error| format!("{error:?}"))?;
    let laid_out = ratex_layout::layout(&nodes, &ratex_layout::LayoutOptions::default());
    let list = ratex_layout::to_display_list(&laid_out);
    let options = ratex_render::RenderOptions {
        font_size,
        padding,
        device_pixel_ratio: dpr,
        ..Default::default()
    };
    let picture = ratex_render::render_to_png(&list, &options)?;
    let mut reader = png::Decoder::new(picture.as_slice())
        .read_info()
        .map_err(|error| error.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut pixels)
        .map_err(|error| error.to_string())?;
    pixels.truncate(frame.buffer_size());
    let step = frame.color_type.samples();
    if frame.bit_depth != png::BitDepth::Eight || pixels.len() % step != 0 {
        return Err("the formula's picture has an unknown format".to_string());
    }
    // RaTeX draws black on opaque white, so a pixel's darkness is how much of it a glyph covers.
    let bytes: Vec<u8> = pixels
        .chunks_exact(step)
        .map(|pixel| 255 - pixel[0])
        .collect();
    Ok(Drawing {
        width: frame.width,
        height: frame.height,
        baseline: padding + laid_out.height as f32 * font_size,
        bytes,
    })
}

/// Takes a reply's bytes back.
///
/// # Safety
/// `bytes` and `len` come from one [`Reply`] of this library, given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ghostex_drawing_free(bytes: *mut u8, len: usize) {
    if !bytes.is_null() {
        // SAFETY: `reply` leaked exactly this boxed slice.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes, len)) });
    }
}
