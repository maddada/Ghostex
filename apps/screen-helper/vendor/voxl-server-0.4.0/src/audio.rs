//! Desktop audio on Linux: what the default output plays, from its PulseAudio monitor
//! (PipeWire answers the same API), while any viewer listens.
//!
//! libpulse-simple is loaded when the server starts instead of linked, so the program also
//! runs on a computer without it and just offers no sound.

use crate::audio_out::{wanted, AudioOut, FRAME, RATE};
use crate::hub::Hub;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type PaSimpleNew = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    dir: c_int,
    dev: *const c_char,
    stream: *const c_char,
    ss: *const PaSampleSpec,
    map: *const c_void,
    attr: *const PaBufferAttr,
    error: *mut c_int,
) -> *mut c_void;
type PaSimpleRead = unsafe extern "C" fn(
    s: *mut c_void,
    data: *mut c_void,
    bytes: usize,
    error: *mut c_int,
) -> c_int;
type PaSimpleFree = unsafe extern "C" fn(s: *mut c_void);

struct Pulse {
    new: PaSimpleNew,
    read: PaSimpleRead,
    free: PaSimpleFree,
}

fn pulse() -> Option<&'static Pulse> {
    static PULSE: OnceLock<Option<Pulse>> = OnceLock::new();
    PULSE
        .get_or_init(|| unsafe {
            let handle = libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW);
            if handle.is_null() {
                return None;
            }
            let symbol = |name: &CStr| {
                let p = libc::dlsym(handle, name.as_ptr());
                (!p.is_null()).then_some(p)
            };
            // The signatures are libpulse-simple's, unchanged since its first release.
            Some(Pulse {
                new: std::mem::transmute::<*mut c_void, PaSimpleNew>(symbol(c"pa_simple_new")?),
                read: std::mem::transmute::<*mut c_void, PaSimpleRead>(symbol(c"pa_simple_read")?),
                free: std::mem::transmute::<*mut c_void, PaSimpleFree>(symbol(c"pa_simple_free")?),
            })
        })
        .as_ref()
}

/// Whether this computer has the library sound is captured through.
pub fn available() -> bool {
    pulse().is_some()
}

pub fn spawn(device: String, bitrate: i32, hub: Arc<Hub>) {
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            let (Some(pulse), Some(mut out)) = (pulse(), AudioOut::new(bitrate)) else {
                return;
            };
            // The name sound settings show for this recording.
            let name = c"Ghostex Remote screen";
            let Ok(dev) = CString::new(device) else {
                return;
            };
            let ss = PaSampleSpec {
                format: 3, // s16le
                rate: RATE,
                channels: 2,
            };
            let frag = (FRAME * 4) as u32;
            let attr = PaBufferAttr {
                maxlength: frag * 8,
                tlength: u32::MAX,
                prebuf: u32::MAX,
                minreq: u32::MAX,
                fragsize: frag,
            };
            let mut err = 0;
            let mut pcm = vec![0i16; FRAME * 2];
            loop {
                if !wanted(&hub) {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let s = unsafe {
                    (pulse.new)(
                        std::ptr::null(),
                        name.as_ptr(),
                        2, // record
                        dev.as_ptr(),
                        name.as_ptr(),
                        &ss,
                        std::ptr::null(),
                        &attr,
                        &mut err,
                    )
                };
                if s.is_null() {
                    log::warn!("pulse connect failed ({err}); retrying");
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                log::info!("audio capture started");
                let mut checked = 0u32;
                loop {
                    let read = unsafe {
                        (pulse.read)(s, pcm.as_mut_ptr().cast(), pcm.len() * 2, &mut err)
                    };
                    if read < 0 {
                        log::warn!("pulse read failed ({err})");
                        break;
                    }
                    checked += 1;
                    if checked % 20 == 0 && !wanted(&hub) {
                        break;
                    }
                    out.push(&hub, pcm.iter().copied());
                }
                unsafe { (pulse.free)(s) };
                out.reset();
                log::info!("audio capture stopped");
            }
        })
        .unwrap();
}
