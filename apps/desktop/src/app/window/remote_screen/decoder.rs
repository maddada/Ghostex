//! Unpacks the shared screen's H.264: on an NVIDIA graphics card when there is one
//! (native/linux/nvdec/nvdec_shim.c), else on the processor with OpenH264.
//!
//! CDXC:RemoteScreen 2026-12-22 WHY: OpenH264 needs 16 ms for a 4K frame on an idle computer and
//! 25 to 50 ms while a build keeps it busy, which is too slow for 60 a second. The card has a part
//! of its own for this, so it takes the same few milliseconds at any load.

use std::ffi::{c_int, c_void};
use std::ptr::NonNull;

use openh264::formats::YUVSource as _;

unsafe extern "C" {
    fn gx_nvdec_open() -> *mut c_void;
    fn gx_nvdec_close(card: *mut c_void);
    fn gx_nvdec_decode(
        card: *mut c_void,
        data: *const u8,
        len: usize,
        width: *mut c_int,
        height: *mut c_int,
    ) -> c_int;
    fn gx_nvdec_read(
        card: *mut c_void,
        brightness: *mut u8,
        colour: *mut u8,
        stride: usize,
    ) -> c_int;
}

/// A picture as its brightness, then blue and red side by side at half the size.
#[derive(Default)]
pub(super) struct Pixels {
    pub(super) width: u32,
    pub(super) height: u32,
    /// `width` bytes a row.
    pub(super) brightness: Vec<u8>,
    /// `colour_width() * 2` bytes a row.
    pub(super) colour: Vec<u8>,
}

impl Pixels {
    pub(super) fn colour_width(&self) -> u32 {
        self.width.div_ceil(2)
    }

    fn resize(&mut self, width: u32, height: u32) {
        (self.width, self.height) = (width, height);
        self.brightness.resize(width as usize * height as usize, 0);
        let colours = self.colour_width() as usize * height.div_ceil(2) as usize;
        self.colour.resize(colours * 2, 0);
    }
}

pub(super) enum Unpacked {
    Picture,
    Nothing,
    /// The card stopped: the processor goes on from the next whole picture, which has to be asked
    /// for.
    Restart,
}

pub(super) struct Decoder {
    card: Option<Card>,
    processor: openh264::decoder::Decoder,
}

impl Decoder {
    /// `alone`: this is the only decoder of its screen. A screen split into stripes would open the
    /// card once for each.
    pub(super) fn new(alone: bool) -> Option<Self> {
        Some(Self {
            card: alone.then(Card::open).flatten(),
            processor: openh264::decoder::Decoder::new().ok()?,
        })
    }

    /// Unpacks one frame into `to`.
    pub(super) fn unpack(&mut self, frame: &[u8], to: &mut Pixels) -> Unpacked {
        if let Some(card) = &mut self.card {
            return match card.unpack(frame, to) {
                Ok(true) => Unpacked::Picture,
                Ok(false) => Unpacked::Nothing,
                Err(code) => {
                    log::warn!("remote screen: the NVIDIA card stopped unpacking ({code})");
                    self.card = None;
                    Unpacked::Restart
                }
            };
        }
        let Ok(Some(yuv)) = self.processor.decode(frame) else {
            return Unpacked::Nothing;
        };
        let (width, height) = yuv.dimensions();
        let strides = yuv.strides();
        to.resize(width as u32, height as u32);
        for (to, from) in to
            .brightness
            .chunks_exact_mut(width.max(1))
            .zip(yuv.y().chunks(strides.0.max(1)))
        {
            to.copy_from_slice(&from[..width]);
        }
        let blues = yuv.u().chunks(strides.1.max(1));
        let reds = yuv.v().chunks(strides.2.max(1));
        let row = to.colour_width().max(1) as usize * 2;
        for (to, (blue, red)) in to.colour.chunks_exact_mut(row).zip(blues.zip(reds)) {
            for (to, (blue, red)) in to.chunks_exact_mut(2).zip(blue.iter().zip(red)) {
                to[0] = *blue;
                to[1] = *red;
            }
        }
        Unpacked::Picture
    }
}

/// An open NVIDIA decoder.
struct Card(NonNull<c_void>);

impl Card {
    fn open() -> Option<Self> {
        // SAFETY: it takes nothing, and gives NULL when it can't.
        NonNull::new(unsafe { gx_nvdec_open() }).map(Self)
    }

    fn unpack(&mut self, frame: &[u8], to: &mut Pixels) -> Result<bool, c_int> {
        let (mut width, mut height) = (0, 0);
        // SAFETY: an open decoder, and `frame` outlives the call.
        let got = unsafe {
            gx_nvdec_decode(
                self.0.as_ptr(),
                frame.as_ptr(),
                frame.len(),
                &mut width,
                &mut height,
            )
        };
        if got < 0 {
            return Err(got);
        }
        // Its two halves share one row length here, so an odd width is left to the processor.
        if got > 0 && (width <= 0 || height <= 0 || width % 2 != 0) {
            return Err(0);
        }
        if got == 0 {
            return Ok(false);
        }
        to.resize(width as u32, height as u32);
        // SAFETY: `resize` made room for `height` rows and half as many, of `width` bytes each.
        let read = unsafe {
            gx_nvdec_read(
                self.0.as_ptr(),
                to.brightness.as_mut_ptr(),
                to.colour.as_mut_ptr(),
                width as usize,
            )
        };
        if read == 0 { Ok(true) } else { Err(read) }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        // SAFETY: opened by `open` and closed once.
        unsafe { gx_nvdec_close(self.0.as_ptr()) }
    }
}
