//! Measuring only (W1273), never committed: notes what this process's own main thread is doing, two
//! thousand times a second, while a scroll is measured.

use std::ffi::{c_int, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const MOST: usize = 24_000;
const DEEP: usize = 96;
/// One sample: when (microseconds), how deep, then the addresses.
const SLOT: usize = DEEP + 2;

static SLOTS: OnceLock<Box<[AtomicU64]>> = OnceLock::new();
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Instant> = OnceLock::new();

unsafe extern "C" {
    fn _Unwind_Backtrace(
        each: extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        with: *mut c_void,
    ) -> c_int;
    fn _Unwind_GetIP(context: *mut c_void) -> usize;
}

struct Walk {
    slot: &'static [AtomicU64],
    deep: usize,
}

extern "C" fn each(context: *mut c_void, with: *mut c_void) -> c_int {
    let walk = unsafe { &mut *(with as *mut Walk) };
    if walk.deep >= DEEP {
        return 5;
    }
    walk.slot[2 + walk.deep].store(unsafe { _Unwind_GetIP(context) } as u64, Relaxed);
    walk.deep += 1;
    0
}

extern "C" fn note(_: c_int) {
    let (Some(slots), Some(start)) = (SLOTS.get(), START.get()) else {
        return;
    };
    let at = COUNT.fetch_add(1, Relaxed);
    if at >= MOST {
        return;
    }
    let slot = &slots[at * SLOT..(at + 1) * SLOT];
    slot[0].store(start.elapsed().as_micros() as u64, Relaxed);
    let mut walk = Walk { slot, deep: 0 };
    unsafe { _Unwind_Backtrace(each, &mut walk as *mut Walk as *mut c_void) };
    slot[1].store(walk.deep as u64, Relaxed);
}

/// Called on the main thread.
pub(super) fn start() {
    SLOTS.get_or_init(|| (0..MOST * SLOT).map(|_| AtomicU64::new(0)).collect());
    START.get_or_init(Instant::now);
    COUNT.store(0, Relaxed);
    let main = unsafe { libc::pthread_self() } as usize;
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = note as extern "C" fn(c_int) as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
    }
    ON.store(true, Relaxed);
    std::thread::spawn(move || {
        while ON.load(Relaxed) {
            unsafe { libc::pthread_kill(main as libc::pthread_t, libc::SIGPROF) };
            std::thread::sleep(Duration::from_micros(450));
        }
    });
}

/// Milliseconds on the samples' clock.
pub(super) fn clock(at: Instant) -> f64 {
    let start = START.get_or_init(Instant::now);
    at.saturating_duration_since(*start).as_secs_f64() * 1000.0
}

pub(super) fn stop() -> Value {
    ON.store(false, Relaxed);
    let Some(slots) = SLOTS.get() else {
        return Value::Null;
    };
    let count = COUNT.load(Relaxed).min(MOST);
    let samples = (0..count).map(|at| {
        let slot = &slots[at * SLOT..(at + 1) * SLOT];
        let deep = slot[1].load(Relaxed) as usize;
        let mut line = vec![json!(slot[0].load(Relaxed) as f64 / 1000.0)];
        line.extend((0..deep).map(|at| json!(slot[2 + at].load(Relaxed))));
        Value::Array(line)
    });
    #[cfg(target_os = "linux")]
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    #[cfg(target_os = "macos")]
    let maps = {
        unsafe extern "C" {
            fn _dyld_get_image_vmaddr_slide(at: u32) -> isize;
        }
        format!("slide {}", unsafe { _dyld_get_image_vmaddr_slide(0) })
    };
    let maps: Vec<&str> = (maps.lines())
        .filter(|line| {
            !line.contains("/memfd")
                && (line.contains("r-xp") || line.contains("slide") || line.contains("/Ghostex"))
        })
        .collect();
    json!({ "samples": samples.collect::<Vec<_>>(), "maps": maps })
}
