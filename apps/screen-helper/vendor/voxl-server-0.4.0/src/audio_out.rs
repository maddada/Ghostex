//! Desktop audio on its way to the viewers, the same for every capture backend: 10 ms
//! frames, as Opus or (for a browser that cannot decode Opus) as PCM, only while a viewer
//! asked for sound and the host allows it.

use crate::hub::Hub;
use bytes::Bytes;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg_attr(not(windows), link(name = "opus"))]
// build.rs links the static Opus from vcpkg on Windows (a #[link] would ask for a DLL).
extern "C" {
    fn opus_encoder_create(
        fs: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut c_void;
    fn opus_encoder_ctl(st: *mut c_void, request: c_int, ...) -> c_int;
    fn opus_encode(
        st: *mut c_void,
        pcm: *const i16,
        frame_size: c_int,
        data: *mut u8,
        max: i32,
    ) -> i32;
}

pub const RATE: u32 = 48000;
/// Samples per channel in one 10 ms frame.
pub const FRAME: usize = 480;

/// What a viewer asked for (`au,0|1|2`, kept in `Client::audio`).
pub const OFF: u8 = 0;
pub const OPUS: u8 = 1;
pub const PCM: u8 = 2;

/// Type bytes of the two audio messages (web/src/protocol.ts `Bin`).
const MSG_OPUS: u8 = 0x02;
const MSG_PCM: u8 = 0x05;

/// Digital silence is still sent for this many frames (300 ms), so a short gap in music or
/// speech keeps its length on the viewer; after that nothing is sent until sound returns.
const SILENT_FRAMES: u32 = 30;

/// Frames that may wait for one viewer's socket (200 ms); past that they are dropped.
pub const MAX_QUEUED: u32 = 20;

/// Whether the host lets viewers hear it (`voxl::allow_audio`).
static ALLOWED: AtomicBool = AtomicBool::new(true);

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

pub fn set_allowed(on: bool) -> bool {
    ALLOWED.swap(on, Ordering::Relaxed) != on
}

/// Someone listens now, so the backend should be capturing.
pub fn wanted(hub: &Hub) -> bool {
    allowed()
        && hub
            .clients
            .lock()
            .iter()
            .any(|c| c.audio.load(Ordering::Relaxed) != OFF)
}

pub struct AudioOut {
    enc: *mut c_void,
    /// Interleaved stereo samples waiting for a whole frame.
    pending: Vec<i16>,
    out: Vec<u8>,
    silent: u32,
}
// The encoder is only ever used by whoever holds this value.
unsafe impl Send for AudioOut {}

impl AudioOut {
    pub fn new(bitrate: i32) -> Option<Self> {
        let mut err = 0;
        // 2051: restricted low delay.
        let enc = unsafe { opus_encoder_create(RATE as i32, 2, 2051, &mut err) };
        if enc.is_null() {
            log::error!("opus init failed: {err}");
            return None;
        }
        unsafe { opus_encoder_ctl(enc, 4002, bitrate as c_int) };
        Some(Self {
            enc,
            pending: Vec::with_capacity(FRAME * 4),
            out: vec![0u8; 4000],
            silent: 0,
        })
    }

    /// Forgets a partial frame, for a capture that stopped.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.silent = 0;
    }

    /// Adds interleaved stereo samples at 48 kHz and sends every whole frame.
    pub fn push(&mut self, hub: &Hub, stereo: impl Iterator<Item = i16>) {
        self.pending.extend(stereo);
        let mut pcm = [0i16; FRAME * 2];
        while self.pending.len() >= pcm.len() {
            pcm.copy_from_slice(&self.pending[..FRAME * 2]);
            self.pending.drain(..FRAME * 2);
            self.frame(hub, &pcm);
        }
    }

    fn frame(&mut self, hub: &Hub, pcm: &[i16; FRAME * 2]) {
        if pcm.iter().all(|&s| s == 0) {
            self.silent = self.silent.saturating_add(1);
            if self.silent > SILENT_FRAMES {
                return;
            }
        } else {
            self.silent = 0;
        }
        if !allowed() {
            return;
        }
        let (mut opus, mut raw) = (None, None);
        for c in hub.clients.lock().iter() {
            let msg = match c.audio.load(Ordering::Relaxed) {
                OPUS => opus.get_or_insert_with(|| self.opus(pcm)),
                PCM => raw.get_or_insert_with(|| {
                    let mut m = Vec::with_capacity(pcm.len() * 2 + 1);
                    m.push(MSG_PCM);
                    m.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
                    Some(Bytes::from(m))
                }),
                _ => continue,
            };
            if let Some(b) = msg {
                c.send_audio(b.clone());
            }
        }
    }

    fn opus(&mut self, pcm: &[i16; FRAME * 2]) -> Option<Bytes> {
        let n = unsafe {
            opus_encode(
                self.enc,
                pcm.as_ptr(),
                FRAME as c_int,
                self.out.as_mut_ptr(),
                self.out.len() as i32,
            )
        };
        if n <= 0 {
            return None;
        }
        let mut m = Vec::with_capacity(n as usize + 1);
        m.push(MSG_OPUS);
        m.extend_from_slice(&self.out[..n as usize]);
        Some(Bytes::from(m))
    }
}

/// A float sample as 16-bit PCM.
#[cfg(not(target_os = "linux"))]
pub fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}
