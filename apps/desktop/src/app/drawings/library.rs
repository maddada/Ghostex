//! The library that draws diagrams and formulas (tooling/diagrams-maths, which says what crosses the
//! boundary), once it is on disk. The Docs preview (`native_docs_demo`) loads it with this file too.

use std::path::Path;

/// `DRAWINGS_ABI` in tooling/diagrams-maths/src/lib.rs.
const DRAWINGS_ABI: u32 = 1;
const DRAWN: u32 = 0;

#[cfg(target_os = "macos")]
pub(super) const LIBRARY: &str = "libghostex_diagrams_maths.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) const LIBRARY: &str = "libghostex_diagrams_maths.so";
#[cfg(windows)]
pub(super) const LIBRARY: &str = "ghostex_diagrams_maths.dll";

/// A formula as how much of each pixel its glyphs cover (0 to 255), row by row.
pub(crate) struct FormulaMask {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// How far the baseline sits below the top, in logical pixels.
    pub(crate) baseline: f32,
    pub(crate) coverage: Vec<u8>,
}

impl FormulaMask {
    /// The formula in `rgb` on nothing: straight (not premultiplied) BGRA, as `RenderImage` wants.
    pub(crate) fn painted(self, [r, g, b]: [u8; 3]) -> Option<std::sync::Arc<gpui::RenderImage>> {
        let pixels = self
            .coverage
            .iter()
            .flat_map(|alpha| [b, g, r, *alpha])
            .collect();
        let buffer = image::RgbaImage::from_raw(self.width, self.height, pixels)?;
        Some(std::sync::Arc::new(gpui::RenderImage::new(vec![
            image::Frame::new(buffer),
        ])))
    }
}

#[repr(C)]
struct Reply {
    outcome: u32,
    width: u32,
    height: u32,
    baseline: f32,
    bytes: *mut u8,
    len: usize,
}

pub(super) struct Library {
    diagram: unsafe extern "C" fn(*const u8, usize, bool) -> Reply,
    formula: unsafe extern "C" fn(*const u8, usize, f32, f32, f32) -> Reply,
    free: unsafe extern "C" fn(*mut u8, usize),
}

impl Library {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let failed = |error: libloading::Error| format!("What draws diagrams didn’t load: {error}");
        // SAFETY: a downloaded copy passed its size, SHA-256 and Ghostex's signature before it was
        // unpacked, and macOS loads only a library signed with Ghostex's Developer ID. It has no
        // initialisers. The functions have these signatures in every library with this ABI, and it
        // is never unloaded, so the pointers stay good.
        unsafe {
            let library = Box::leak(Box::new(libloading::Library::new(path).map_err(failed)?));
            let abi = library
                .get::<unsafe extern "C" fn() -> u32>(b"ghostex_drawings_abi\0")
                .map_err(failed)?;
            if abi() != DRAWINGS_ABI {
                return Err(format!(
                    "What draws diagrams is version {}, and this build needs {DRAWINGS_ABI}.",
                    abi()
                ));
            }
            Ok(Self {
                diagram: *library.get(b"ghostex_draw_diagram\0").map_err(failed)?,
                formula: *library.get(b"ghostex_draw_formula\0").map_err(failed)?,
                free: *library.get(b"ghostex_drawing_free\0").map_err(failed)?,
            })
        }
    }

    /// The reply's bytes when it is a drawing, else what the renderer said.
    fn take(&self, reply: &Reply) -> Result<Vec<u8>, String> {
        // SAFETY: the library filled `len` bytes at `bytes` and takes them back once.
        let bytes = unsafe {
            let bytes = std::slice::from_raw_parts(reply.bytes, reply.len).to_vec();
            (self.free)(reply.bytes, reply.len);
            bytes
        };
        if reply.outcome == DRAWN {
            Ok(bytes)
        } else {
            Err(String::from_utf8_lossy(&bytes).into_owned())
        }
    }

    pub(super) fn diagram(&self, source: &str, light: bool) -> Result<String, String> {
        // SAFETY: the text outlives the call.
        let reply = unsafe { (self.diagram)(source.as_ptr(), source.len(), light) };
        String::from_utf8(self.take(&reply)?).map_err(|error| error.to_string())
    }

    pub(super) fn formula(
        &self,
        latex: &str,
        font_size: f32,
        padding: f32,
        dpr: f32,
    ) -> Result<FormulaMask, String> {
        // SAFETY: the text outlives the call.
        let reply = unsafe { (self.formula)(latex.as_ptr(), latex.len(), font_size, padding, dpr) };
        Ok(FormulaMask {
            width: reply.width,
            height: reply.height,
            baseline: reply.baseline,
            coverage: self.take(&reply)?,
        })
    }
}
