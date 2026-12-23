//! Microphone sink on macOS.
//!
//! Preferred path: Ghostex's MIT-licensed CoreAudio AudioServerPlugIn (`GhostexMicrophone.driver`),
//! which exposes a visible input-only device `"Ghostex Microphone"` (`com.madda.ghostex.microphone`)
//! and a hidden internal output sink (`com.madda.ghostex.microphone.sink`). Hidden devices are
//! omitted from `kAudioHardwarePropertyDevices` by CoreAudio, so we resolve the sink directly via
//! `kAudioHardwarePropertyTranslateUIDToDevice` and drive it with a low-latency 256-frame (~5.3 ms)
//! CoreAudio HAL IOProc (`AudioDeviceCreateIOProcID`), avoiding AudioQueue's extra buffering.
//!
//! Fallback path: if Ghostex's driver is not installed, or if `--microphone-device` explicitly
//! names another loopback output (e.g. BlackHole, Loopback, VB-Cable, Soundflower), we feed it
//! through a low-latency 2x10 ms AudioQueue.

use super::ffi::*;
use crate::jitter::RtRing;
use crate::mic::{warn_rarely, Listeners, SinkControl, RATE, SUBFRAME};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Visible input device UID exposed by `GhostexMicrophone.driver`.
pub const GHOSTEX_MIC_UID: &str = "com.madda.ghostex.microphone";
/// Hidden internal output sink UID exposed by `GhostexMicrophone.driver`.
pub const GHOSTEX_MIC_SINK_UID: &str = "com.madda.ghostex.microphone.sink";
/// Human-facing microphone name apps see in macOS Sound Input.
pub const GHOSTEX_MIC_DISPLAY_NAME: &str = "Ghostex Microphone";

/// Preferred CoreAudio IO buffer size in frames for the hidden Ghostex sink (~5.33 ms at 48 kHz).
const HAL_BUFFER_FRAMES: u32 = 256;

/// Fallback loopback devices picked when Ghostex Microphone is not installed and
/// `--microphone-device` is unset.
const FALLBACK_LOOPBACK: &[&str] = &["BlackHole", "Loopback", "VB-Cable", "Soundflower"];

#[allow(non_upper_case_globals)]
const kAudioObjectUnknown: u32 = 0;
#[allow(non_upper_case_globals)]
const kAudioHardwarePropertyTranslateUIDToDevice: u32 = u32::from_be_bytes(*b"uidd");
#[allow(non_upper_case_globals)]
const kAudioDevicePropertyDeviceIsAlive: u32 = u32::from_be_bytes(*b"livn");
#[allow(non_upper_case_globals)]
const kAudioDevicePropertyBufferFrameSize: u32 = u32::from_be_bytes(*b"fsiz");

type AudioDeviceID = u32;
type AudioDeviceIOProcID = *mut c_void;

#[repr(C)]
#[allow(non_snake_case)]
struct AudioTimeStamp {
    mSampleTime: f64,
    mHostTime: u64,
    mRateScalar: f64,
    mWordClockTime: u64,
    mSMPTETime: [u8; 24],
    mFlags: u32,
    mReserved: u32,
}

#[allow(non_snake_case)]
type AudioDeviceIOProc = unsafe extern "C" fn(
    inDevice: AudioDeviceID,
    inNow: *const AudioTimeStamp,
    inInputData: *const AudioBufferList8,
    inInputTime: *const AudioTimeStamp,
    outOutputData: *mut AudioBufferList8,
    inOutputTime: *const AudioTimeStamp,
    inClientData: *mut c_void,
) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectSetPropertyData(
        obj: u32,
        addr: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        data_size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn AudioDeviceCreateIOProcID(
        device: AudioDeviceID,
        proc: AudioDeviceIOProc,
        client_data: *mut c_void,
        out_proc_id: *mut AudioDeviceIOProcID,
    ) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(device: AudioDeviceID, proc_id: AudioDeviceIOProcID) -> OSStatus;
    fn AudioDeviceStart(device: AudioDeviceID, proc_id: AudioDeviceIOProcID) -> OSStatus;
    fn AudioDeviceStop(device: AudioDeviceID, proc_id: AudioDeviceIOProcID) -> OSStatus;
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueStop(queue: AudioQueueRef, immediate: bool) -> OSStatus;
}

#[derive(Clone, Debug)]
pub enum MacSink {
    /// Ghostex's hidden 48 kHz mono float32 HAL sink driven directly by AudioDeviceIOProc.
    GhostexHal {
        device_id: AudioDeviceID,
        display_name: String,
    },
    /// Any third-party loopback output device driven via AudioQueue (handles format conversion).
    AudioQueue { uid: String, display_name: String },
}

impl MacSink {
    pub fn display_name(&self) -> &str {
        match self {
            Self::GhostexHal { display_name, .. } | Self::AudioQueue { display_name, .. } => {
                display_name
            }
        }
    }
}

/// Resolves a CoreAudio device by UID, including hidden devices (`kAudioDevicePropertyIsHidden`).
pub fn translate_uid_to_device(uid: &str) -> Option<AudioDeviceID> {
    let cf_uid = objc2_core_foundation::CFString::from_str(uid);
    let uid_ref: CFStringRef = &*cf_uid as *const _ as CFStringRef;
    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut device_id: AudioDeviceID = kAudioObjectUnknown;
    let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            std::mem::size_of::<CFStringRef>() as u32,
            &uid_ref as *const _ as *const c_void,
            &mut size,
            &mut device_id as *mut _ as *mut c_void,
        )
    };
    (status == 0 && device_id != kAudioObjectUnknown).then_some(device_id)
}

fn device_is_alive(device_id: AudioDeviceID) -> bool {
    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyDeviceIsAlive,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut alive: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    unsafe {
        AudioObjectGetPropertyData(
            device_id,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            &mut alive as *mut _ as *mut c_void,
        ) == 0
            && alive != 0
    }
}

fn device_has_output_streams(device_id: AudioDeviceID) -> bool {
    let streams = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreams,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut n = 0u32;
    unsafe {
        AudioObjectGetPropertyDataSize(device_id, &streams, 0, std::ptr::null(), &mut n) == 0
            && n > 0
    }
}

fn set_preferred_buffer_size(device_id: AudioDeviceID, frames: u32) {
    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyBufferFrameSize,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut value = frames;
    let _ = unsafe {
        AudioObjectSetPropertyData(
            device_id,
            &addr,
            0,
            std::ptr::null(),
            std::mem::size_of::<u32>() as u32,
            &mut value as *mut _ as *const c_void,
        )
    };
}

/// Visible output devices as `(name, UID)`.
fn output_devices() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size = 0u32;
        if AudioObjectGetPropertyDataSize(
            kAudioObjectSystemObject,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
        ) != 0
        {
            return out;
        }
        let mut ids = vec![0u32; size as usize / 4];
        if AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            ids.as_mut_ptr() as *mut c_void,
        ) != 0
        {
            return out;
        }
        for id in ids {
            if !device_has_output_streams(id) {
                continue;
            }
            let string = |sel: u32| {
                let a = AudioObjectPropertyAddress {
                    mSelector: sel,
                    mScope: kAudioObjectPropertyScopeGlobal,
                    mElement: kAudioObjectPropertyElementMain,
                };
                let mut s: CFStringRef = std::ptr::null();
                let mut size = std::mem::size_of::<CFStringRef>() as u32;
                if AudioObjectGetPropertyData(
                    id,
                    &a,
                    0,
                    std::ptr::null(),
                    &mut size,
                    &mut s as *mut _ as *mut c_void,
                ) != 0
                {
                    return String::new();
                }
                let r = cf_string(s);
                if !s.is_null() {
                    CFRelease(s);
                }
                r
            };
            out.push((
                string(kAudioObjectPropertyName),
                string(kAudioDevicePropertyDeviceUID),
            ));
        }
    }
    out
}

/// Probes CoreAudio for the Ghostex Microphone driver (visible mic + hidden sink) and any
/// installed third-party loopback fallback device.
pub fn probe_driver_devices() -> (bool, Option<String>) {
    let driver_loaded = translate_uid_to_device(GHOSTEX_MIC_UID).is_some_and(device_is_alive)
        && translate_uid_to_device(GHOSTEX_MIC_SINK_UID)
            .is_some_and(|id| device_is_alive(id) && device_has_output_streams(id));
    let fallback = output_devices()
        .into_iter()
        .find(|(d, _)| FALLBACK_LOOPBACK.iter().any(|l| d.contains(l)))
        .map(|(d, _)| d);
    (driver_loaded, fallback)
}

/// Finds the Ghostex hidden sink first, else a configured device or fallback loopback device.
pub fn find_device(preferred: Option<&str>) -> Option<MacSink> {
    let ghostex_sink = || {
        translate_uid_to_device(GHOSTEX_MIC_SINK_UID)
            .filter(|&id| device_is_alive(id) && device_has_output_streams(id))
            .map(|device_id| MacSink::GhostexHal {
                device_id,
                display_name: GHOSTEX_MIC_DISPLAY_NAME.to_string(),
            })
    };

    if let Some(name) = preferred {
        if name == GHOSTEX_MIC_SINK_UID
            || name == GHOSTEX_MIC_UID
            || name.eq_ignore_ascii_case(GHOSTEX_MIC_DISPLAY_NAME)
        {
            if let Some(sink) = ghostex_sink() {
                return Some(sink);
            }
        }
        // Allow direct lookup of any hidden UID.
        if let Some(id) = translate_uid_to_device(name) {
            if device_is_alive(id) && device_has_output_streams(id) {
                return Some(MacSink::AudioQueue {
                    uid: name.to_string(),
                    display_name: name.to_string(),
                });
            }
        }
        let devs = output_devices();
        let pick = devs
            .iter()
            .find(|(d, uid)| d == name || uid == name)
            .or_else(|| devs.iter().find(|(d, _)| d.starts_with(name)));
        return pick.map(|(d, uid)| MacSink::AudioQueue {
            uid: uid.clone(),
            display_name: d.clone(),
        });
    }

    if let Some(sink) = ghostex_sink() {
        return Some(sink);
    }

    let devs = output_devices();
    devs.iter()
        .find(|(d, _)| FALLBACK_LOOPBACK.iter().any(|l| d.contains(l)))
        .map(|(d, uid)| MacSink::AudioQueue {
            uid: uid.clone(),
            display_name: d.clone(),
        })
}

struct HalCtx {
    ring: Arc<RtRing>,
}

unsafe extern "C" fn hal_io_proc(
    _device: AudioDeviceID,
    _now: *const AudioTimeStamp,
    _in_data: *const AudioBufferList8,
    _in_time: *const AudioTimeStamp,
    out_data: *mut AudioBufferList8,
    _out_time: *const AudioTimeStamp,
    client_data: *mut c_void,
) -> OSStatus {
    let (Some(ctx), Some(list)) = ((client_data as *mut HalCtx).as_ref(), out_data.as_mut()) else {
        return 0;
    };
    if list.mNumberBuffers == 0 {
        return 0;
    }
    let buf = &mut list.mBuffers[0];
    if buf.mData.is_null() || buf.mDataByteSize < 4 {
        return 0;
    }
    let frames = (buf.mDataByteSize as usize) / std::mem::size_of::<f32>();
    let slice = std::slice::from_raw_parts_mut(buf.mData as *mut f32, frames);
    // Lock-free: the old try_lock here played a whole cycle of silence whenever the decoder held
    // the queue's lock at that moment.
    ctx.ring.pop_f32(slice);
    0
}

fn run_hal_session(device_id: AudioDeviceID, ring: Arc<RtRing>, control: &SinkControl) {
    set_preferred_buffer_size(device_id, HAL_BUFFER_FRAMES);
    let start_gen = control.sink_generation();
    let mut ctx = Box::new(HalCtx { ring });
    let mut proc_id: AudioDeviceIOProcID = std::ptr::null_mut();
    let create = unsafe {
        AudioDeviceCreateIOProcID(
            device_id,
            hal_io_proc,
            (&raw mut *ctx).cast::<c_void>(),
            &mut proc_id,
        )
    };
    if create != 0 || proc_id.is_null() {
        warn_rarely(format!("AudioDeviceCreateIOProcID failed ({create})"));
        std::thread::sleep(Duration::from_millis(250));
        return;
    }
    let start = unsafe { AudioDeviceStart(device_id, proc_id) };
    if start != 0 {
        unsafe {
            let _ = AudioDeviceDestroyIOProcID(device_id, proc_id);
        }
        warn_rarely(format!("AudioDeviceStart failed ({start})"));
        std::thread::sleep(Duration::from_millis(250));
        return;
    }
    log::info!(
        "microphone: HAL IOProc streaming into Ghostex Microphone (device {device_id}, {HAL_BUFFER_FRAMES} frames)"
    );
    while control.want_io() && device_is_alive(device_id) && control.sink_generation() == start_gen
    {
        std::thread::sleep(Duration::from_millis(25));
    }
    unsafe {
        let _ = AudioDeviceStop(device_id, proc_id);
        let _ = AudioDeviceDestroyIOProcID(device_id, proc_id);
    }
    // `ctx` drops only after AudioDeviceDestroyIOProcID has completed.
    drop(ctx);
    log::debug!("microphone: HAL IOProc stopped (device {device_id})");
}

struct AqCtx {
    ring: Arc<RtRing>,
    frame: Vec<i16>,
}

extern "C" fn aq_refill(user: *mut c_void, aq: AudioQueueRef, buf: *mut AudioQueueBuffer) {
    unsafe {
        let (Some(ctx), Some(b)) = ((user as *mut AqCtx).as_mut(), buf.as_mut()) else {
            return;
        };
        if b.mAudioData.is_null() || (b.mAudioDataBytesCapacity as usize) < SUBFRAME * 2 {
            return;
        }
        ctx.ring.pop_i16(&mut ctx.frame);
        std::ptr::copy_nonoverlapping(ctx.frame.as_ptr(), b.mAudioData as *mut i16, SUBFRAME);
        b.mAudioDataByteSize = (SUBFRAME * 2) as u32;
        AudioQueueEnqueueBuffer(aq, buf, 0, std::ptr::null());
    }
}

fn run_audio_queue_session(uid: &str, name: &str, ring: Arc<RtRing>, control: &SinkControl) {
    let start_gen = control.sink_generation();
    let fmt = AudioStreamBasicDescription {
        mSampleRate: RATE as f64,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 2,
        mFramesPerPacket: 1,
        mBytesPerFrame: 2,
        mChannelsPerFrame: 1,
        mBitsPerChannel: 16,
        mReserved: 0,
    };
    let mut ctx = Box::new(AqCtx {
        ring: ring.clone(),
        frame: vec![0; SUBFRAME],
    });
    unsafe {
        let mut aq: AudioQueueRef = std::ptr::null_mut();
        let st = AudioQueueNewOutput(
            &fmt,
            aq_refill,
            (&raw mut *ctx).cast::<c_void>(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut aq,
        );
        if st != 0 || aq.is_null() {
            warn_rarely(format!("AudioQueueNewOutput failed ({st})"));
            std::thread::sleep(Duration::from_millis(250));
            return;
        }
        let cf_uid = objc2_core_foundation::CFString::from_str(uid);
        let uid_ref: CFStringRef = &*cf_uid as *const _ as CFStringRef;
        let st = AudioQueueSetProperty(
            aq,
            kAudioQueueProperty_CurrentDevice,
            &uid_ref as *const _ as *const c_void,
            std::mem::size_of::<CFStringRef>() as u32,
        );
        if st != 0 {
            warn_rarely(format!("cannot select output device \"{name}\" ({st})"));
            AudioQueueDispose(aq, true);
            std::thread::sleep(Duration::from_millis(250));
            return;
        }
        // Two 10 ms buffers (~20 ms total) for low latency on fallback loopback devices.
        for _ in 0..2 {
            let mut b: *mut AudioQueueBuffer = std::ptr::null_mut();
            if AudioQueueAllocateBuffer(aq, (SUBFRAME * 2) as u32, &mut b) == 0 && !b.is_null() {
                aq_refill((&raw mut *ctx).cast::<c_void>(), aq, b);
            }
        }
        let st = AudioQueueStart(aq, std::ptr::null());
        if st != 0 {
            warn_rarely(format!("AudioQueueStart failed ({st})"));
            AudioQueueDispose(aq, true);
            std::thread::sleep(Duration::from_millis(250));
            return;
        }
        log::info!("microphone: AudioQueue streaming into fallback device \"{name}\"");
        // The queue says nothing when Core Audio restarts or the device goes, so it is watched: the
        // supervisor opens the right device again. The same once Ghostex Microphone was installed.
        let mut handed = ring.handed();
        let mut looked_at = Instant::now();
        while control.want_io() && control.sink_generation() == start_gen {
            std::thread::sleep(Duration::from_millis(25));
            if looked_at.elapsed() < Duration::from_millis(500) {
                continue;
            }
            looked_at = Instant::now();
            let stands = std::mem::replace(&mut handed, ring.handed()) == ring.handed();
            if stands || !translate_uid_to_device(uid).is_some_and(device_is_alive) {
                warn_rarely(format!(
                    "\"{name}\" takes no sound any more; opening it again"
                ));
                std::thread::sleep(Duration::from_millis(250));
                break;
            }
            if control.preferred().is_none()
                && translate_uid_to_device(GHOSTEX_MIC_SINK_UID)
                    .is_some_and(|id| device_is_alive(id) && device_has_output_streams(id))
            {
                log::info!("microphone: Ghostex Microphone is there now");
                break;
            }
        }
        AudioQueueStop(aq, true);
        AudioQueueDispose(aq, true);
    }
    drop(ctx);
}

/// Supervises the macOS virtual microphone sink: idle with 0 CPU until a viewer activates the mic,
/// then streams low-latency audio into `GhostexMicrophone.driver` (or a fallback loopback device).
pub fn run_supervisor(ring: Arc<RtRing>, control: Arc<SinkControl>) {
    loop {
        if !control.want_io() {
            control.wait_while_idle(Duration::from_secs(1));
            continue;
        }
        let Some(sink) = find_device(control.preferred().as_deref()) else {
            control.set_device_status(false, None);
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        control.set_device_status(true, Some(sink.display_name().to_string()));
        match sink {
            MacSink::GhostexHal { device_id, .. } => {
                run_hal_session(device_id, ring.clone(), &control);
            }
            MacSink::AudioQueue { uid, display_name } => {
                run_audio_queue_session(&uid, &display_name, ring.clone(), &control);
            }
        }
    }
}

#[allow(non_upper_case_globals)]
const kAudioHardwarePropertyDefaultInputDevice: u32 = u32::from_be_bytes(*b"dIn ");
#[allow(non_upper_case_globals)]
const kAudioHardwarePropertyProcessObjectList: u32 = u32::from_be_bytes(*b"prs#");
#[allow(non_upper_case_globals)]
const kAudioProcessPropertyPID: u32 = u32::from_be_bytes(*b"ppid");
#[allow(non_upper_case_globals)]
const kAudioProcessPropertyBundleID: u32 = u32::from_be_bytes(*b"pbid");
#[allow(non_upper_case_globals)]
const kAudioProcessPropertyDevices: u32 = u32::from_be_bytes(*b"pdv#");
#[allow(non_upper_case_globals)]
const kAudioProcessPropertyIsRunningInput: u32 = u32::from_be_bytes(*b"piri");
#[allow(non_upper_case_globals)]
const kAudioAggregateDevicePropertyActiveSubDeviceList: u32 = u32::from_be_bytes(*b"agrp");
#[allow(non_upper_case_globals)]
const kAudioDevicePropertyDeviceIsRunningSomewhere: u32 = u32::from_be_bytes(*b"gone");
#[allow(non_upper_case_globals)]
const kAudioDevicePropertyTransportType: u32 = u32::from_be_bytes(*b"tran");
const kAudioDevicePropertyDeviceCanBeDefaultDevice: u32 = u32::from_be_bytes(*b"dflt");
#[allow(non_upper_case_globals)]
const kAudioObjectPropertyScopeInput: u32 = u32::from_be_bytes(*b"inpt");

fn global_address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn object_list(object: u32, selector: u32, scope: u32) -> Vec<u32> {
    let addr = global_address(selector, scope);
    let mut size = 0u32;
    // SAFETY: plain Core Audio property reads into buffers of the size Core Audio reported.
    unsafe {
        if AudioObjectGetPropertyDataSize(object, &addr, 0, std::ptr::null(), &mut size) != 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / 4];
        if ids.is_empty()
            || AudioObjectGetPropertyData(
                object,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                ids.as_mut_ptr() as *mut c_void,
            ) != 0
        {
            return Vec::new();
        }
        ids.truncate(size as usize / 4);
        ids
    }
}

fn u32_property(object: u32, selector: u32) -> Option<u32> {
    u32_property_in(object, selector, kAudioObjectPropertyScopeGlobal)
}

fn u32_property_in(object: u32, selector: u32, scope: u32) -> Option<u32> {
    let addr = global_address(selector, scope);
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: a fixed-size property read into a u32.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            &mut value as *mut _ as *mut c_void,
        )
    };
    (status == 0).then_some(value)
}

fn string_property(object: u32, selector: u32) -> Option<String> {
    let addr = global_address(selector, kAudioObjectPropertyScopeGlobal);
    let mut s: CFStringRef = std::ptr::null();
    let mut size = std::mem::size_of::<CFStringRef>() as u32;
    // SAFETY: Core Audio hands back a retained CFString, released here.
    unsafe {
        if AudioObjectGetPropertyData(
            object,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            &mut s as *mut _ as *mut c_void,
        ) != 0
            || s.is_null()
        {
            return None;
        }
        let text = cf_string(s);
        CFRelease(s);
        Some(text)
    }
}

/// The computer's default input device as (Core Audio id, UID, name).
pub fn default_input() -> Option<(u32, String, String)> {
    let id = u32_property(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyDefaultInputDevice,
    )
    .filter(|&id| id != kAudioObjectUnknown)?;
    Some((
        id,
        string_property(id, kAudioDevicePropertyDeviceUID).unwrap_or_default(),
        string_property(id, kAudioObjectPropertyName).unwrap_or_default(),
    ))
}

/// Every device with an input stream as (UID, name, transport type).
pub fn input_devices() -> Vec<(String, String, u32)> {
    object_list(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    )
    .into_iter()
    .filter(|&id| {
        !object_list(
            id,
            kAudioDevicePropertyStreams,
            kAudioObjectPropertyScopeInput,
        )
        .is_empty()
    })
    // Inputs the computer itself refuses as its default input (an aggregate's parts, some
    // virtual devices) are no place to give the input back to.
    .filter(|&id| {
        u32_property_in(
            id,
            kAudioDevicePropertyDeviceCanBeDefaultDevice,
            kAudioObjectPropertyScopeInput,
        ) != Some(0)
    })
    .map(|id| {
        (
            string_property(id, kAudioDevicePropertyDeviceUID).unwrap_or_default(),
            string_property(id, kAudioObjectPropertyName).unwrap_or_default(),
            u32_property(id, kAudioDevicePropertyTransportType).unwrap_or(0),
        )
    })
    .collect()
}

/// Makes the device with `uid` the computer's default input.
pub fn set_default_input(uid: &str) -> Result<(), String> {
    let id = translate_uid_to_device(uid).ok_or_else(|| format!("no device {uid}"))?;
    let addr = global_address(
        kAudioHardwarePropertyDefaultInputDevice,
        kAudioObjectPropertyScopeGlobal,
    );
    // SAFETY: a fixed-size property write of a device id.
    let status = unsafe {
        AudioObjectSetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            0,
            std::ptr::null(),
            std::mem::size_of::<u32>() as u32,
            &id as *const _ as *const c_void,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Core Audio refused ({status})"))
    }
}

extern "C" {
    /// Private but stable since macOS 10.14 (libsystem `responsibility.h`): the app a helper
    /// process (a WebKit GPU process, a Chrome helper) works for.
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

/// How the system's screen capture service is named for a viewer: it records the microphone for
/// apps that capture the screen (Skydive, screen recorders), and Core Audio does not say for which.
pub const SCREEN_CAPTURE_READER: &str = "an app that captures the screen";

/// The app's name for a process: the outermost `.app` in the path of the app responsible for it.
fn app_name(pid: libc::pid_t, bundle_id: Option<&str>) -> Option<String> {
    // SAFETY: plain system calls with a buffer of PROC_PIDPATHINFO_MAXSIZE.
    let responsible = unsafe { responsibility_get_pid_responsible_for_pid(pid) };
    let owner = if responsible > 0 { responsible } else { pid };
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let len =
        unsafe { libc::proc_pidpath(owner, path.as_mut_ptr() as *mut c_void, path.len() as u32) };
    if len > 0 {
        let path = String::from_utf8_lossy(&path[..len as usize]).into_owned();
        // ScreenCaptureKit's replayd opens the microphone for the app that asked: "replayd" would
        // tell the viewer nothing (apps such as Skydive capture microphone audio this way).
        if path == "/usr/libexec/replayd" {
            return Some(SCREEN_CAPTURE_READER.to_string());
        }
        if let Some(app) = path
            .split('/')
            .find(|part| part.ends_with(".app"))
            .map(|part| part.trim_end_matches(".app").to_string())
        {
            return Some(app);
        }
        if let Some(name) = path.rsplit('/').next().filter(|n| !n.is_empty()) {
            return Some(name.to_string());
        }
    }
    bundle_id
        .and_then(|b| b.rsplit('.').next())
        .filter(|n| !n.is_empty())
        .map(str::to_string)
}

/// Whether some app reads Ghostex Microphone right now; `None` while Core Audio cannot tell.
/// Usually cheap (one property, no names), but now and then Core Audio takes ~100 ms to answer,
/// so the microphone's playout thread never asks itself (`crate::mic`, `ReaderWatch`).
///
/// CDXC:RemoteScreen 2026-12-23 WHY: when Core Audio loads the driver (a restart), the hidden sink is there at once and takes sound, but Ghostex Microphone only 3 s later. No app can read it until then, so that is "nobody", not "cannot tell": the words would play to nobody.
/// SEE-ALSO: apps/desktop/native/macos/ghostex-microphone/GhostexMicrophoneDriver.h (`GHOSTEX_MIC_ARRIVAL_DELAY_MS`).
pub fn virtual_mic_is_read() -> Option<bool> {
    let Some(mic) = translate_uid_to_device(GHOSTEX_MIC_UID) else {
        return translate_uid_to_device(GHOSTEX_MIC_SINK_UID).map(|_| false);
    };
    u32_property(mic, kAudioDevicePropertyDeviceIsRunningSomewhere).map(|v| v != 0)
}

/// Which apps record from Ghostex Microphone right now (directly, or through a voice processing
/// aggregate device), and the computer's default input.
pub fn listeners() -> Listeners {
    let mic = translate_uid_to_device(GHOSTEX_MIC_UID);
    let default = default_input();
    let mut out = Listeners {
        default_input: default.as_ref().map(|(_, _, name)| name.clone()),
        default_is_virtual_mic: default.as_ref().map(|(_, uid, _)| uid == GHOSTEX_MIC_UID),
        ..Default::default()
    };
    let Some(mic) = mic else {
        return out;
    };
    out.any = u32_property(mic, kAudioDevicePropertyDeviceIsRunningSomewhere).map(|v| v != 0);
    let reads_mic = |device: u32| {
        device == mic
            || object_list(
                device,
                kAudioAggregateDevicePropertyActiveSubDeviceList,
                kAudioObjectPropertyScopeGlobal,
            )
            .contains(&mic)
    };
    // The input a device stands for: a voice processing aggregate is named after itself, so use
    // the sub-device it records from.
    let input_name = |device: u32| {
        object_list(
            device,
            kAudioAggregateDevicePropertyActiveSubDeviceList,
            kAudioObjectPropertyScopeGlobal,
        )
        .into_iter()
        .find(|&sub| {
            !object_list(
                sub,
                kAudioDevicePropertyStreams,
                kAudioObjectPropertyScopeInput,
            )
            .is_empty()
        })
        .or(Some(device))
        .and_then(|d| string_property(d, kAudioObjectPropertyName))
    };
    let own_pid = std::process::id() as i32;
    for process in object_list(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyProcessObjectList,
        kAudioObjectPropertyScopeGlobal,
    ) {
        // A Core Audio boolean: any non-zero value is true.
        if u32_property(process, kAudioProcessPropertyIsRunningInput).unwrap_or(0) == 0 {
            continue;
        }
        let pid = u32_property(process, kAudioProcessPropertyPID).map_or(0, |p| p as i32);
        if pid == own_pid {
            continue;
        }
        let devices = object_list(
            process,
            kAudioProcessPropertyDevices,
            kAudioObjectPropertyScopeInput,
        );
        let bundle = string_property(process, kAudioProcessPropertyBundleID);
        let Some(name) = app_name(pid, bundle.as_deref()) else {
            continue;
        };
        if devices.iter().copied().any(reads_mic) {
            if !out.apps.contains(&name) {
                out.apps.push(name);
            }
        } else if let Some(input) = devices.first().copied().and_then(input_name) {
            if !out.elsewhere.iter().any(|(app, _)| *app == name) {
                out.elsewhere.push((name, input));
            }
        }
    }
    out.apps.sort();
    out.elsewhere.sort();
    out
}
