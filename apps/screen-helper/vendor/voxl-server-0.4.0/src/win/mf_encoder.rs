//! Hardware-accelerated low-latency H.264 encoding on Windows via Microsoft Media Foundation
//! Transforms (MFTs).
//!
//! Covers NVIDIA, Intel Quick Sync, AMD AMF, and Qualcomm/ARM64 hardware H.264 encoders without
//! extra DLLs. `mfplat.dll` is loaded dynamically from System32 once per process so systems
//! without the Media Feature Pack (Windows N / Server Core) start cleanly and fall back to x264.
//!
//! CDXC:RemoteScreen 2026-12-28 WHY: Windows hosts previously defaulted to CPU x264 even when a
//! hardware video encoder was present, while `nvenc_shim.c` only covers NVIDIA cards. Enumerating
//! hardware-only Media Foundation H.264 MFTs (`MFT_ENUM_FLAG_HARDWARE`) covers every GPU vendor
//! with automatic fallback to x264 when no hardware MFT exists or the driver fails mid-stream.

#[cfg(not(has_libyuv))]
use crate::annexb::pack_i420_to_nv12;
use crate::annexb::{pack_i420_contiguous, H264ParamCache};
use crate::encoder::{Encoded, EncoderConfig, Planes};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::ffi::{c_void, CStr};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{implement, IUnknownImpl, Interface, GUID, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    E_NOTIMPL, HMODULE, RPC_E_CHANGED_MODE, S_FALSE, S_OK, VARIANT_BOOL,
};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_CBR, eAVEncCommonRateControlMode_PeakConstrainedVBR,
    eAVEncCommonRateControlMode_UnconstrainedVBR, eAVEncH264VProfile_High, eAVEncH264VProfile_Main,
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonLowLatency, CODECAPI_AVEncCommonMaxBitRate,
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonQualityVsSpeed,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVEncVideoMinQP,
    CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate, IMFAsyncCallback, IMFAsyncCallback_Impl,
    IMFAsyncResult, IMFAttributes, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample,
    IMFShutdown, IMFTransform, MEError, METransformHaveOutput, METransformNeedInput,
    MFMediaType_Video, MFNominalRange_16_235, MFT_FRIENDLY_NAME_Attribute, MFVideoFormat_H264,
    MFVideoFormat_I420, MFVideoFormat_IYUV, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    MFVideoPrimaries_BT709, MFVideoTransFunc_sRGB, MFVideoTransferMatrix_BT601,
    MFASYNC_CALLBACK_QUEUE_MULTITHREADED, MFASYNC_FAST_IO_PROCESSING_CALLBACK, MFSTARTUP_LITE,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_INPUT_STREAM_INFO, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_DATA_BUFFER_INCOMPLETE, MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_INFO,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_E_BUFFERTOOSMALL,
    MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MPEG2_PROFILE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoDecrementMTAUsage, CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    COINIT_MULTITHREADED, CO_MTA_USAGE_COOKIE,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4,
};

/// Maximum wait for an async hardware MFT event before declaring the driver hung and falling back
/// to software x264.
const EVENT_TIMEOUT: Duration = Duration::from_secs(2);

/// Maximum wait during teardown for an in-flight `IMFAsyncCallback::Invoke` to exit.
const TEARDOWN_WAIT: Duration = Duration::from_millis(500);

/// Maximum priming frames allowed in flight before an output must arrive.
const MAX_PRIMING_FRAMES: u32 = 4;

/// Grace period for a cold first frame (4K IDR can take >40 ms on an iGPU) before returning early
/// to feed a second priming frame.
const COLD_PRIMING_WAIT: Duration = Duration::from_millis(200);

/// Grace period once warm if the MFT drops a frame under VBV and asks for another input instead of
/// producing output.
const WARM_DROP_WAIT: Duration = Duration::from_millis(50);

/// Maximum `ProcessOutput` attempts per `encode` call (handles stream-change + `BUFFERTOOSMALL` +
/// `INCOMPLETE` + standalone SPS/PPS samples without ever looping infinitely).
const MAX_OUTPUT_ATTEMPTS: usize = 8;

/// Bitrate bounds handed to Media Foundation (bit/s).
const DEFAULT_UNCAPPED_KBPS: u32 = 30_000;
const MIN_BITRATE_BPS: u32 = 100_000;
const MAX_BITRATE_BPS: u32 = 100_000_000;

/// Client-allocated output buffer bounds when the MFT does not provide its own samples.
const MIN_OUT_BUF_BYTES: u32 = 512 * 1024;
const MAX_OUT_BUF_BYTES: u32 = 8 * 1024 * 1024;

/// Minimum VBV buffer size handed to Media Foundation at startup (bytes).
const MIN_BUFFER_BYTES: u32 = 16 * 1024;

/// Sticky latch set if a Media Foundation hardware encoder fails mid-stream so subsequent display
/// resizes or rebuilds stay on software x264 instead of repeatedly stalling for 2 seconds.
static MF_RUNTIME_FAILED: AtomicBool = AtomicBool::new(false);

pub(crate) fn mark_runtime_failed() {
    MF_RUNTIME_FAILED.store(true, Ordering::Relaxed);
}

#[cfg(has_libyuv)]
extern "C" {
    fn I420ToNV12(
        src_y: *const u8,
        src_stride_y: i32,
        src_u: *const u8,
        src_stride_u: i32,
        src_v: *const u8,
        src_stride_v: i32,
        dst_y: *mut u8,
        dst_stride_y: i32,
        dst_uv: *mut u8,
        dst_stride_uv: i32,
        width: i32,
        height: i32,
    ) -> i32;
}

/// Ensures COM is initialized in the Multithreaded Apartment on the current thread and uninitializes
/// it on that same thread when the thread exits. Fails cleanly if the thread is already in an STA
/// (`RPC_E_CHANGED_MODE`) so raw STA pointers are never moved across threads.
struct ThreadComGuard {
    should_uninit: bool,
    mta_ok: bool,
}

impl Drop for ThreadComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    static COM_MTA: ThreadComGuard = {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            ThreadComGuard { should_uninit: true, mta_ok: true }
        } else if hr == RPC_E_CHANGED_MODE {
            log::warn!("CoInitializeEx(MTA) refused: thread is already in STA");
            ThreadComGuard { should_uninit: false, mta_ok: false }
        } else {
            log::warn!("CoInitializeEx(MTA) failed on encoder thread: {hr}");
            ThreadComGuard { should_uninit: false, mta_ok: false }
        }
    };
}

fn ensure_com_mta() -> Result<(), String> {
    COM_MTA.with(|g| {
        if g.mta_ok {
            Ok(())
        } else {
            Err("COM multithreaded apartment unavailable on this thread".into())
        }
    })
}

// Dynamic function pointer signatures in `mfplat.dll`.
type FnMfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type FnMfShutdown = unsafe extern "system" fn() -> HRESULT;
type FnMftEnumEx = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut *mut *mut c_void,
    *mut u32,
) -> HRESULT;
type FnMfCreateMediaType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type FnMfCreateSample = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type FnMfCreateMemoryBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
type FnMfCreateAlignedMemoryBuffer =
    unsafe extern "system" fn(u32, u32, *mut *mut c_void) -> HRESULT;

/// Process-wide dynamically loaded `mfplat.dll` entry points. Loaded once from System32 and never
/// unloaded via `FreeLibrary` (unloading `mfplat.dll` while MF work-queue threads or vendor MFTs
/// wind down causes access violations on Windows).
struct MfPlatFns {
    mf_startup: FnMfStartup,
    mf_shutdown: FnMfShutdown,
    mft_enum_ex: FnMftEnumEx,
    mf_create_media_type: FnMfCreateMediaType,
    mf_create_sample: FnMfCreateSample,
    mf_create_memory_buffer: FnMfCreateMemoryBuffer,
    mf_create_aligned_memory_buffer: Option<FnMfCreateAlignedMemoryBuffer>,
}

// SAFETY: Resolved function pointers in a permanently resident system DLL are immutable and safe
// to call from any MTA thread.
unsafe impl Send for MfPlatFns {}
unsafe impl Sync for MfPlatFns {}

static MFPLAT: OnceLock<Result<MfPlatFns, String>> = OnceLock::new();

impl MfPlatFns {
    fn get() -> Result<&'static Self, String> {
        MFPLAT
            .get_or_init(|| {
                let wide = super::wide("mfplat.dll");
                let module: HMODULE = unsafe {
                    LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                }
                .map_err(|e| format!("mfplat.dll unavailable ({e})"))?;

                unsafe fn load_sym<T>(module: HMODULE, name: &CStr) -> Result<T, String> {
                    let proc = GetProcAddress(module, PCSTR(name.as_ptr().cast()))
                        .ok_or_else(|| format!("mfplat.dll missing {}", name.to_string_lossy()))?;
                    Ok(std::mem::transmute_copy(&proc))
                }

                unsafe {
                    Ok(MfPlatFns {
                        mf_startup: load_sym(module, c"MFStartup")?,
                        mf_shutdown: load_sym(module, c"MFShutdown")?,
                        mft_enum_ex: load_sym(module, c"MFTEnumEx")?,
                        mf_create_media_type: load_sym(module, c"MFCreateMediaType")?,
                        mf_create_sample: load_sym(module, c"MFCreateSample")?,
                        mf_create_memory_buffer: load_sym(module, c"MFCreateMemoryBuffer")?,
                        mf_create_aligned_memory_buffer: load_sym(
                            module,
                            c"MFCreateAlignedMemoryBuffer",
                        )
                        .ok(),
                    })
                }
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn startup(&self) -> Result<(), String> {
        let hr = unsafe { (self.mf_startup)(MF_VERSION, MFSTARTUP_LITE) };
        if hr.is_err() {
            return Err(format!("MFStartup failed ({hr})"));
        }
        Ok(())
    }

    fn shutdown(&self) {
        let _ = unsafe { (self.mf_shutdown)() };
    }

    fn create_media_type(&self) -> Result<IMFMediaType, String> {
        let mut raw = std::ptr::null_mut();
        let hr = unsafe { (self.mf_create_media_type)(&mut raw) };
        if hr.is_err() || raw.is_null() {
            return Err(format!("MFCreateMediaType failed ({hr})"));
        }
        Ok(unsafe { IMFMediaType::from_raw(raw) })
    }

    fn create_sample(&self) -> Result<IMFSample, String> {
        let mut raw = std::ptr::null_mut();
        let hr = unsafe { (self.mf_create_sample)(&mut raw) };
        if hr.is_err() || raw.is_null() {
            return Err(format!("MFCreateSample failed ({hr})"));
        }
        Ok(unsafe { IMFSample::from_raw(raw) })
    }

    fn create_memory_buffer(&self, bytes: u32, alignment: u32) -> Result<IMFMediaBuffer, String> {
        let mut raw = std::ptr::null_mut();
        let hr = if alignment > 0 {
            if let Some(aligned) = self.mf_create_aligned_memory_buffer {
                unsafe { aligned(bytes, alignment, &mut raw) }
            } else {
                unsafe { (self.mf_create_memory_buffer)(bytes, &mut raw) }
            }
        } else {
            unsafe { (self.mf_create_memory_buffer)(bytes, &mut raw) }
        };
        if hr.is_err() || raw.is_null() {
            return Err(format!("MFCreateMemoryBuffer({bytes}) failed ({hr})"));
        }
        Ok(unsafe { IMFMediaBuffer::from_raw(raw) })
    }

    fn enum_hardware_h264(&self) -> Result<Vec<IMFActivate>, String> {
        let out_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let flags = (MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0) as u32;
        let mut raw_list: *mut *mut c_void = std::ptr::null_mut();
        let mut count: u32 = 0;
        let hr = unsafe {
            (self.mft_enum_ex)(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags,
                std::ptr::null(),
                &out_type,
                &mut raw_list,
                &mut count,
            )
        };
        if hr.is_err() {
            return Err(format!("MFTEnumEx(H264 hardware) failed ({hr})"));
        }
        let mut activates = Vec::with_capacity(count as usize);
        if !raw_list.is_null() {
            for i in 0..count as usize {
                let ptr = unsafe { *raw_list.add(i) };
                if !ptr.is_null() {
                    activates.push(unsafe { IMFActivate::from_raw(ptr) });
                }
            }
            unsafe { CoTaskMemFree(Some(raw_list.cast())) };
        }
        Ok(activates)
    }
}

/// Process-level MTA usage guard keeping the COM MTA alive across thread transfers.
struct MtaCookie(CO_MTA_USAGE_COOKIE);

// SAFETY: `CO_MTA_USAGE_COOKIE` is a process-wide opaque token designed to be released via
// `CoDecrementMTAUsage` from any thread.
unsafe impl Send for MtaCookie {}

impl Drop for MtaCookie {
    fn drop(&mut self) {
        let _ = unsafe { CoDecrementMTAUsage(self.0) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputPixelFormat {
    Nv12,
    I420,
}

#[derive(Clone, Copy, Debug)]
enum MftEvent {
    NeedInput,
    HaveOutput,
    Error(HRESULT),
}

struct EventQueue {
    events: VecDeque<MftEvent>,
    generator: Option<IMFMediaEventGenerator>,
    closed: bool,
    in_flight: usize,
}

/// Asynchronous event pump for hardware MFTs (`IMFMediaEventGenerator::BeginGetEvent`).
struct EventShared {
    queue: Mutex<EventQueue>,
    ready: Condvar,
}

// SAFETY: `IMFMediaEventGenerator` lives in the COM MTA and is accessed under `Mutex<EventQueue>`
// or cloned before invoking COM methods outside the lock.
unsafe impl Send for EventShared {}
unsafe impl Sync for EventShared {}

struct InFlightGuard<'a>(&'a EventShared);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut q = self.0.queue.lock();
        q.in_flight = q.in_flight.saturating_sub(1);
        self.0.ready.notify_all();
    }
}

#[implement(IMFAsyncCallback)]
struct EventCallback {
    shared: Arc<EventShared>,
}

impl IMFAsyncCallback_Impl for EventCallback_Impl {
    fn GetParameters(&self, pdwflags: *mut u32, pdwqueue: *mut u32) -> windows::core::Result<()> {
        if !pdwflags.is_null() {
            unsafe { *pdwflags = MFASYNC_FAST_IO_PROCESSING_CALLBACK };
        }
        if !pdwqueue.is_null() {
            unsafe { *pdwqueue = MFASYNC_CALLBACK_QUEUE_MULTITHREADED };
        }
        Ok(())
    }

    fn Invoke(
        &self,
        pasyncresult: windows::core::Ref<'_, IMFAsyncResult>,
    ) -> windows::core::Result<()> {
        // Track active callback execution so teardown waits until every COM reference held by
        // `Invoke` has been dropped before `MFShutdown` runs.
        let generator = {
            let mut q = self.shared.queue.lock();
            if q.closed {
                return Ok(());
            }
            let Some(gen) = q.generator.clone() else {
                return Ok(());
            };
            q.in_flight += 1;
            gen
        };
        let _guard = InFlightGuard(&self.shared);

        let Some(result) = pasyncresult.as_ref() else {
            return Ok(());
        };
        let event = match unsafe { generator.EndGetEvent(result) } {
            Ok(ev) => ev,
            Err(err) => {
                let mut q = self.shared.queue.lock();
                if !q.closed {
                    q.events.push_back(MftEvent::Error(err.code()));
                    self.shared.ready.notify_all();
                }
                return Ok(());
            }
        };

        let event_type = unsafe { event.GetType() }.unwrap_or(0);
        let status = unsafe { event.GetStatus() }.unwrap_or(S_OK);
        drop(event);

        let mapped = if status.is_err() || event_type == MEError.0 as u32 {
            Some(MftEvent::Error(status))
        } else if event_type == METransformNeedInput.0 as u32 {
            Some(MftEvent::NeedInput)
        } else if event_type == METransformHaveOutput.0 as u32 {
            Some(MftEvent::HaveOutput)
        } else {
            None
        };

        let rearm = {
            let mut q = self.shared.queue.lock();
            if let Some(ev) = mapped {
                q.events.push_back(ev);
                self.shared.ready.notify_all();
            }
            !q.closed && !matches!(mapped, Some(MftEvent::Error(_)))
        };

        if rearm {
            let cb = self.as_interface::<IMFAsyncCallback>();
            if let Err(err) = unsafe { generator.BeginGetEvent(&*cb, None) } {
                let mut q = self.shared.queue.lock();
                if !q.closed {
                    q.events.push_back(MftEvent::Error(err.code()));
                    self.shared.ready.notify_all();
                }
            }
        }
        drop(generator);
        Ok(())
    }
}

struct AsyncPump {
    shared: Arc<EventShared>,
    pending_need_input: u32,
    pending_have_output: u32,
    last_error: Option<HRESULT>,
}

impl AsyncPump {
    fn start(generator: IMFMediaEventGenerator) -> Result<Self, String> {
        let shared = Arc::new(EventShared {
            queue: Mutex::new(EventQueue {
                events: VecDeque::new(),
                generator: Some(generator.clone()),
                closed: false,
                in_flight: 0,
            }),
            ready: Condvar::new(),
        });
        let cb: IMFAsyncCallback = EventCallback {
            shared: shared.clone(),
        }
        .into();
        unsafe { generator.BeginGetEvent(&cb, None) }.map_err(|e| {
            let mut q = shared.queue.lock();
            q.closed = true;
            q.generator = None;
            format!("BeginGetEvent failed ({e})")
        })?;
        Ok(AsyncPump {
            shared,
            pending_need_input: 0,
            pending_have_output: 0,
            last_error: None,
        })
    }

    fn drain_queued(
        q: &mut EventQueue,
        pending_need_input: &mut u32,
        pending_have_output: &mut u32,
        last_error: &mut Option<HRESULT>,
    ) {
        while let Some(ev) = q.events.pop_front() {
            match ev {
                MftEvent::NeedInput => *pending_need_input += 1,
                MftEvent::HaveOutput => *pending_have_output += 1,
                MftEvent::Error(hr) => {
                    if last_error.is_none() {
                        *last_error = Some(hr);
                    }
                }
            }
        }
    }

    fn wait_for_input(&mut self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut q = self.shared.queue.lock();
        loop {
            Self::drain_queued(
                &mut q,
                &mut self.pending_need_input,
                &mut self.pending_have_output,
                &mut self.last_error,
            );
            if let Some(hr) = self.last_error {
                return Err(format!("Media Foundation hardware encoder error ({hr})"));
            }
            if self.pending_need_input > 0 {
                self.pending_need_input -= 1;
                return Ok(());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("Media Foundation hardware encoder timed out waiting for input".into());
            }
            self.shared.ready.wait_for(&mut q, deadline - now);
        }
    }

    /// Waits for `METransformHaveOutput`. When `grace` is `Some(dur)` and the MFT is already
    /// asking for more input (`pending_need_input > 0`), waits up to `dur` for output before
    /// returning `Ok(false)` so the caller can feed another priming frame or recover from a
    /// VBV-dropped frame without stalling for `EVENT_TIMEOUT`.
    fn wait_for_output(
        &mut self,
        timeout: Duration,
        grace: Option<Duration>,
    ) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        let mut grace_deadline: Option<Instant> = None;
        let mut q = self.shared.queue.lock();
        loop {
            Self::drain_queued(
                &mut q,
                &mut self.pending_need_input,
                &mut self.pending_have_output,
                &mut self.last_error,
            );
            if let Some(hr) = self.last_error {
                return Err(format!("Media Foundation hardware encoder error ({hr})"));
            }
            if self.pending_have_output > 0 {
                self.pending_have_output -= 1;
                return Ok(true);
            }
            let now = Instant::now();
            if let Some(g) = grace {
                if self.pending_need_input > 0 {
                    let gd = *grace_deadline.get_or_insert_with(|| (now + g).min(deadline));
                    if now >= gd {
                        return Ok(false);
                    }
                    self.shared.ready.wait_for(&mut q, gd - now);
                    continue;
                }
            }
            if now >= deadline {
                return Err(
                    "Media Foundation hardware encoder timed out waiting for output".into(),
                );
            }
            self.shared.ready.wait_for(&mut q, deadline - now);
        }
    }

    /// Marks the pump closed and drops its `IMFMediaEventGenerator` ref to break any COM cycle.
    fn begin_close(&mut self) {
        let mut q = self.shared.queue.lock();
        q.closed = true;
        q.generator = None;
        self.shared.ready.notify_all();
    }

    /// Waits until every in-flight `Invoke` callback has dropped its COM objects and returned.
    fn wait_in_flight_zero(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut q = self.shared.queue.lock();
        while q.in_flight > 0 {
            let now = Instant::now();
            if now >= deadline {
                log::warn!("Media Foundation async callback still in flight during teardown");
                break;
            }
            self.shared.ready.wait_for(&mut q, deadline - now);
        }
    }
}

impl Drop for AsyncPump {
    fn drop(&mut self) {
        self.begin_close();
        self.wait_in_flight_zero(TEARDOWN_WAIT);
    }
}

pub struct MfEncoder {
    // Dropped in strict order inside `impl Drop`: stop pump -> shutdown MFT -> wait callbacks ->
    // drop COM objects -> MFShutdown -> release process MTA cookie.
    pump: Option<AsyncPump>,
    codec_api: Option<ICodecAPI>,
    mft: Option<IMFTransform>,
    activate: Option<IMFActivate>,
    mf: Option<&'static MfPlatFns>,
    mf_started: bool,
    mta_cookie: Option<MtaCookie>,
    in_stream_id: u32,
    out_stream_id: u32,
    input_format: InputPixelFormat,
    in_stride: usize,
    in_buf_bytes: usize,
    in_alignment: u32,
    out_provides_samples: bool,
    out_buf_bytes: u32,
    out_alignment: u32,
    width: u32,
    height: u32,
    fps: u32,
    frame_index: i64,
    frames_in: u32,
    frames_out: u32,
    last_bitrate_bps: u32,
    params: H264ParamCache,
    name: String,
}

// SAFETY: `MfEncoder` is exclusively owned by one stripe worker thread at a time. `mta_cookie`
// keeps the process COM MTA alive across thread transfers and every method verifies MTA init.
unsafe impl Send for MfEncoder {}

impl MfEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        let force_mf = std::env::var("VOXL_WIN_ENCODER").as_deref() == Ok("mf");
        if !force_mf && MF_RUNTIME_FAILED.load(Ordering::Relaxed) {
            return Err("Media Foundation hardware encoder failed earlier in this session".into());
        }
        if cfg.width < 2 || cfg.height < 2 || cfg.width % 2 != 0 || cfg.height % 2 != 0 {
            return Err(format!(
                "Media Foundation requires even dimensions >= 2x2 (got {}x{})",
                cfg.width, cfg.height
            ));
        }

        ensure_com_mta()?;
        let cookie = unsafe { CoIncrementMTAUsage() }
            .map(MtaCookie)
            .map_err(|e| format!("CoIncrementMTAUsage failed ({e})"))?;

        let mf = MfPlatFns::get()?;
        mf.startup()?;
        let res = Self::open_with_mf(mf, cfg, cookie);
        if res.is_err() {
            mf.shutdown();
        }
        res
    }

    fn open_with_mf(
        mf: &'static MfPlatFns,
        cfg: &EncoderConfig,
        mta_cookie: MtaCookie,
    ) -> Result<Self, String> {
        let activates = mf.enum_hardware_h264()?;
        if activates.is_empty() {
            return Err("no hardware H.264 Media Foundation encoder on this computer".into());
        }

        let mut last_err = String::from("no usable hardware H.264 Media Foundation encoder");
        for activate in activates {
            let name = friendly_name(&activate);
            if is_software_mft_name(&name) {
                log::debug!("skipping software Media Foundation encoder: {name}");
                continue;
            }
            match open_candidate(mf, &activate, &name, cfg) {
                Ok(mut enc) => {
                    enc.activate = Some(activate);
                    enc.mf = Some(mf);
                    enc.mf_started = true;
                    enc.mta_cookie = Some(mta_cookie);
                    log::info!(
                        "encoding with Windows Media Foundation hardware H.264 ({}, {:?}, stride {}, async={})",
                        enc.name,
                        enc.input_format,
                        enc.in_stride,
                        enc.pump.is_some()
                    );
                    return Ok(enc);
                }
                Err(err) => {
                    log::debug!("Media Foundation encoder {name} rejected config: {err}");
                    let _ = unsafe { activate.ShutdownObject() };
                    last_err = format!("{name}: {err}");
                }
            }
        }
        Err(last_err)
    }

    pub fn set_rate_buf(&mut self, crf: f32, max_kbps: u32, _buf_kbit: u32) {
        if ensure_com_mta().is_err() {
            return;
        }
        let Some(api) = self.codec_api.as_ref() else {
            return;
        };
        let bps = kbps_to_bps(max_kbps);
        apply_dynamic_rate(api, crf, bps, self.last_bitrate_bps);
        self.last_bitrate_bps = bps;
    }

    pub fn encode(
        &mut self,
        p: &Planes,
        _ts_ms: i64,
        force_idr: bool,
        out: &mut Vec<u8>,
    ) -> Result<Encoded, String> {
        ensure_com_mta()?;
        let start_len = out.len();
        let sample = self.build_input_sample(p)?;

        if force_idr {
            if let Some(api) = self.codec_api.as_ref() {
                let v = variant_u32(1);
                let _ = unsafe { api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &v) };
            }
        }

        let mut keyframe = false;
        let res = if self.pump.is_some() {
            self.encode_async(&sample, out, &mut keyframe)
        } else {
            self.encode_sync(&sample, out, &mut keyframe)
        };

        if let Err(err) = res {
            out.truncate(start_len);
            mark_runtime_failed();
            return Err(err);
        }

        Ok(Encoded {
            keyframe,
            qp: None,
            crf_avg: 0.0,
            quantizer: None,
            luma_error: None,
        })
    }

    fn build_input_sample(&mut self, p: &Planes) -> Result<IMFSample, String> {
        let mf = self.mf.ok_or("Media Foundation closed")?;
        let sample = mf.create_sample()?;
        let buffer = mf.create_memory_buffer(self.in_buf_bytes as u32, self.in_alignment)?;

        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len: u32 = 0;
        unsafe { buffer.Lock(&mut ptr, Some(&mut max_len), None) }
            .map_err(|e| format!("IMFMediaBuffer::Lock failed ({e})"))?;
        if ptr.is_null() || (max_len as usize) < self.in_buf_bytes {
            let _ = unsafe { buffer.Unlock() };
            return Err("input media buffer smaller than frame size".into());
        }

        let (w, h) = (self.width as usize, self.height as usize);
        let packed_min = self.in_stride * h * 3 / 2;
        if self.in_stride > w || self.in_buf_bytes > packed_min {
            // Zero padding bytes so uninitialized heap memory never feeds into edge macroblocks.
            unsafe { std::ptr::write_bytes(ptr, 0, self.in_buf_bytes) };
        }
        match self.input_format {
            InputPixelFormat::Nv12 => {
                #[cfg(has_libyuv)]
                unsafe {
                    I420ToNV12(
                        p.y.as_ptr(),
                        p.stride_y as i32,
                        p.u.as_ptr(),
                        p.stride_uv as i32,
                        p.v.as_ptr(),
                        p.stride_uv as i32,
                        ptr,
                        self.in_stride as i32,
                        ptr.add(self.in_stride * h),
                        self.in_stride as i32,
                        w as i32,
                        h as i32,
                    );
                }
                #[cfg(not(has_libyuv))]
                {
                    let dst = unsafe { std::slice::from_raw_parts_mut(ptr, self.in_buf_bytes) };
                    pack_i420_to_nv12(
                        p.y,
                        p.stride_y,
                        p.u,
                        p.v,
                        p.stride_uv,
                        w,
                        h,
                        dst,
                        self.in_stride,
                    );
                }
            }
            InputPixelFormat::I420 => {
                let dst = unsafe { std::slice::from_raw_parts_mut(ptr, self.in_buf_bytes) };
                pack_i420_contiguous(
                    p.y,
                    p.stride_y,
                    p.u,
                    p.v,
                    p.stride_uv,
                    w,
                    h,
                    dst,
                    self.in_stride,
                );
            }
        }
        unsafe { buffer.Unlock() }.map_err(|e| format!("IMFMediaBuffer::Unlock failed ({e})"))?;
        unsafe { buffer.SetCurrentLength(self.in_buf_bytes as u32) }
            .map_err(|e| format!("IMFMediaBuffer::SetCurrentLength failed ({e})"))?;
        unsafe { sample.AddBuffer(&buffer) }
            .map_err(|e| format!("IMFSample::AddBuffer failed ({e})"))?;

        // Fixed 1/fps intervals match x264 (`b_vfr_input = 0`) and `video.rs`'s span scaling,
        // preventing large post-idle bitrate bursts on damage-driven streams.
        let hns_dur = 10_000_000i64 / i64::from(self.fps.max(1));
        let hns_time = self.frame_index.saturating_mul(hns_dur);
        self.frame_index = self.frame_index.saturating_add(1);
        let _ = unsafe { sample.SetSampleTime(hns_time) };
        let _ = unsafe { sample.SetSampleDuration(hns_dur) };
        Ok(sample)
    }

    fn encode_async(
        &mut self,
        sample: &IMFSample,
        out: &mut Vec<u8>,
        keyframe: &mut bool,
    ) -> Result<(), String> {
        let pump = self.pump.as_mut().ok_or("async pump missing")?;
        pump.wait_for_input(EVENT_TIMEOUT)?;

        let mft = self.mft.as_ref().ok_or("MFT closed")?;
        unsafe { mft.ProcessInput(self.in_stream_id, sample, 0) }
            .map_err(|e| format!("ProcessInput failed ({e})"))?;
        self.frames_in = self.frames_in.saturating_add(1);

        let in_flight = self.frames_in.saturating_sub(self.frames_out);
        let grace = if in_flight < MAX_PRIMING_FRAMES {
            Some(if self.frames_out == 0 {
                COLD_PRIMING_WAIT
            } else {
                WARM_DROP_WAIT
            })
        } else {
            None
        };

        // Wait for one complete access unit (never concatenate two complete frames into `out`).
        for _ in 0..MAX_OUTPUT_ATTEMPTS {
            let has_output = self
                .pump
                .as_mut()
                .ok_or("async pump missing")?
                .wait_for_output(EVENT_TIMEOUT, grace)?;
            if !has_output {
                return Ok(());
            }
            match self.pull_one_access_unit(out, keyframe, true)? {
                PullResult::Produced => return Ok(()),
                PullResult::NeedAnotherEvent => continue,
                PullResult::NeedMoreInput => return Ok(()),
            }
        }
        Err("Media Foundation hardware encoder produced no VCL output".into())
    }

    fn encode_sync(
        &mut self,
        sample: &IMFSample,
        out: &mut Vec<u8>,
        keyframe: &mut bool,
    ) -> Result<(), String> {
        let mft = self.mft.as_ref().ok_or("MFT closed")?;
        match unsafe { mft.ProcessInput(self.in_stream_id, sample, 0) } {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                // Drain one pending access unit into a scratch buffer before feeding the new one.
                let mut discard = Vec::new();
                let mut dummy_kf = false;
                let _ = self.pull_one_access_unit(&mut discard, &mut dummy_kf, false)?;
                let mft = self.mft.as_ref().ok_or("MFT closed")?;
                unsafe { mft.ProcessInput(self.in_stream_id, sample, 0) }
                    .map_err(|e| format!("ProcessInput retry failed ({e})"))?;
            }
            Err(e) => return Err(format!("ProcessInput failed ({e})")),
        }
        self.frames_in = self.frames_in.saturating_add(1);
        for _ in 0..MAX_OUTPUT_ATTEMPTS {
            match self.pull_one_access_unit(out, keyframe, false)? {
                PullResult::Produced => return Ok(()),
                PullResult::NeedAnotherEvent => continue,
                PullResult::NeedMoreInput => break,
            }
        }
        if self.frames_out == 0 && self.frames_in >= MAX_PRIMING_FRAMES {
            return Err("Media Foundation hardware encoder produced no output frames".into());
        }
        Ok(())
    }

    /// Calls `ProcessOutput` for a single `METransformHaveOutput` event (or sync poll), handling
    /// `MF_E_TRANSFORM_STREAM_CHANGE`, `MF_E_BUFFERTOOSMALL`, `MFT_OUTPUT_DATA_BUFFER_INCOMPLETE`,
    /// and parameter-set-only samples cleanly.
    fn pull_one_access_unit(
        &mut self,
        out: &mut Vec<u8>,
        keyframe: &mut bool,
        is_async: bool,
    ) -> Result<PullResult, String> {
        let mut raw_au = Vec::new();
        for _ in 0..MAX_OUTPUT_ATTEMPTS {
            if self.mft.is_none() {
                return Err("MFT closed".into());
            }
            let client_sample = if self.out_provides_samples {
                None
            } else {
                let mf = self.mf.ok_or("Media Foundation closed")?;
                let sample = mf.create_sample()?;
                let buf = mf.create_memory_buffer(self.out_buf_bytes, self.out_alignment)?;
                unsafe { sample.AddBuffer(&buf) }
                    .map_err(|e| format!("output AddBuffer failed ({e})"))?;
                Some(sample)
            };

            let mut out_data = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: self.out_stream_id,
                pSample: ManuallyDrop::new(client_sample),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status: u32 = 0;
            let res = {
                let mft = self.mft.as_ref().expect("checked above");
                unsafe { mft.ProcessOutput(0, &mut out_data, &mut status) }
            };

            // Always reclaim ManuallyDrop COM fields before returning or branching.
            let produced_sample = unsafe { ManuallyDrop::take(&mut out_data[0].pSample) };
            let _produced_events = unsafe { ManuallyDrop::take(&mut out_data[0].pEvents) };
            let buf_status = out_data[0].dwStatus;

            match res {
                Ok(()) => {
                    let no_sample = (buf_status & MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE.0 as u32) != 0;
                    let incomplete = (buf_status & MFT_OUTPUT_DATA_BUFFER_INCOMPLETE.0 as u32) != 0;
                    if !no_sample {
                        if let Some(sample) = produced_sample {
                            copy_sample_bytes(&sample, &mut raw_au)?;
                        }
                    }
                    if incomplete {
                        continue;
                    }
                    if raw_au.is_empty() {
                        return Ok(PullResult::NeedAnotherEvent);
                    }
                    let (wrote_vcl, is_kf) = self.params.write_normalized(&raw_au, out);
                    raw_au.clear();
                    if wrote_vcl {
                        if is_kf {
                            *keyframe = true;
                        }
                        self.frames_out = self.frames_out.saturating_add(1);
                        return Ok(PullResult::Produced);
                    }
                    // Parameter-set-only or AUD-only sample: cached SPS/PPS, wait for actual slice.
                    return Ok(PullResult::NeedAnotherEvent);
                }
                Err(e) if e.code() == MF_E_BUFFERTOOSMALL && !self.out_provides_samples => {
                    let next = self.out_buf_bytes.saturating_mul(2).min(MAX_OUT_BUF_BYTES);
                    if next == self.out_buf_bytes {
                        return Err(format!("ProcessOutput buffer too small at {next} bytes"));
                    }
                    self.out_buf_bytes = next;
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.handle_stream_change()?;
                    if is_async {
                        // Async MFTs issue a fresh METransformHaveOutput after format renegotiation.
                        return Ok(PullResult::NeedAnotherEvent);
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    return Ok(PullResult::NeedMoreInput);
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    return Ok(PullResult::NeedAnotherEvent);
                }
                Err(e) => return Err(format!("ProcessOutput failed ({e})")),
            }
        }
        Err("Media Foundation exceeded ProcessOutput retry limit".into())
    }

    fn handle_stream_change(&mut self) -> Result<(), String> {
        let mft = self.mft.as_ref().ok_or("MFT closed")?;
        let mut chosen: Option<IMFMediaType> = None;
        for idx in 0..32u32 {
            let Ok(avail) = (unsafe { mft.GetOutputAvailableType(self.out_stream_id, idx) }) else {
                break;
            };
            if unsafe { avail.GetGUID(&MF_MT_SUBTYPE) }.ok() == Some(MFVideoFormat_H264) {
                chosen = Some(avail);
                break;
            }
        }
        let new_type = chosen.ok_or("no H.264 output type available after stream change")?;
        unsafe {
            if new_type.GetUINT32(&MF_MT_AVG_BITRATE).is_err() {
                let _ = new_type.SetUINT32(&MF_MT_AVG_BITRATE, self.last_bitrate_bps);
            }
            if new_type.GetUINT64(&MF_MT_FRAME_SIZE).is_err() {
                let _ = new_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(self.width, self.height));
            }
            if new_type.GetUINT64(&MF_MT_FRAME_RATE).is_err() {
                let _ = new_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(self.fps.max(1), 1));
            }
            if new_type.GetUINT32(&MF_MT_INTERLACE_MODE).is_err() {
                let _ = new_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
            }
        }
        unsafe { mft.SetOutputType(self.out_stream_id, &new_type, 0) }
            .map_err(|e| format!("SetOutputType after stream change failed ({e})"))?;
        let (provides, out_bytes, out_align) =
            query_output_stream_info(mft, self.out_stream_id, self.width, self.height)?;
        self.out_provides_samples = provides;
        self.out_buf_bytes = self.out_buf_bytes.max(out_bytes);
        self.out_alignment = out_align;
        if let Ok(cur) = unsafe { mft.GetOutputCurrentType(self.out_stream_id) } {
            seed_sps_pps_from_type(&cur, &mut self.params);
        }
        Ok(())
    }
}

enum PullResult {
    Produced,
    NeedAnotherEvent,
    NeedMoreInput,
}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        let _ = ensure_com_mta();
        // 1. Mark pump closed and break EventQueue -> generator ref cycle BEFORE shutdown so no
        //    new BeginGetEvent is armed while tearing down.
        if let Some(pump) = self.pump.as_mut() {
            pump.begin_close();
        }
        // 2. Shut down the MFT and activator to cancel any pending async BeginGetEvent cleanly.
        if let Some(mft) = self.mft.as_ref() {
            if let Ok(shutdown) = mft.cast::<IMFShutdown>() {
                let _ = unsafe { shutdown.Shutdown() };
            }
        }
        if let Some(activate) = self.activate.as_ref() {
            let _ = unsafe { activate.ShutdownObject() };
        }
        // 3. Wait for any in-flight Invoke callback to drop its COM refs and exit.
        if let Some(mut pump) = self.pump.take() {
            pump.wait_in_flight_zero(TEARDOWN_WAIT);
            drop(pump);
        }
        // 4. Drop all COM interfaces before MFShutdown and releasing the process MTA cookie.
        drop(self.codec_api.take());
        drop(self.mft.take());
        drop(self.activate.take());
        if self.mf_started {
            if let Some(mf) = self.mf.take() {
                mf.shutdown();
            }
            self.mf_started = false;
        }
        drop(self.mta_cookie.take());
    }
}

fn open_candidate(
    mf: &'static MfPlatFns,
    activate: &IMFActivate,
    name: &str,
    cfg: &EncoderConfig,
) -> Result<MfEncoder, String> {
    let mft: IMFTransform =
        unsafe { activate.ActivateObject() }.map_err(|e| format!("ActivateObject failed ({e})"))?;

    let init = (|| -> Result<MfEncoder, String> {
        let mut is_async = false;
        if let Ok(attrs) = unsafe { mft.GetAttributes() } {
            if unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.unwrap_or(0) != 0 {
                unsafe { attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }
                    .map_err(|e| format!("MF_TRANSFORM_ASYNC_UNLOCK failed ({e})"))?;
                is_async = true;
            }
            let _ = unsafe { attrs.SetUINT32(&MF_LOW_LATENCY, 1) };
        }

        let (in_stream_id, out_stream_id) = query_stream_ids(&mft);
        let codec_api = mft.cast::<ICodecAPI>().ok();

        let init_bps = kbps_to_bps(cfg.max_kbps);
        let effective_kbps = init_bps / 1000;
        let buf_kbit = (effective_kbps * 5).div_ceil(4 * cfg.fps.max(1)).max(1);
        if let Some(api) = codec_api.as_ref() {
            apply_static_low_latency(api, cfg.fps);
            apply_initial_rate(api, cfg.crf, init_bps, buf_kbit);
        }

        configure_output_type(mf, &mft, out_stream_id, cfg, init_bps)?;
        let (input_format, in_stride, in_buf_bytes, in_alignment) =
            configure_input_type(mf, &mft, in_stream_id, cfg)?;

        // Re-apply ICodecAPI settings after both media types are negotiated: some drivers only
        // accept bitrate / low-latency controls once input and output types are set.
        if let Some(api) = codec_api.as_ref() {
            apply_static_low_latency(api, cfg.fps);
            apply_initial_rate(api, cfg.crf, init_bps, buf_kbit);
        }

        let (out_provides_samples, out_buf_bytes, out_alignment) =
            query_output_stream_info(&mft, out_stream_id, cfg.width, cfg.height)?;

        let mut params = H264ParamCache::default();
        if let Ok(cur_out) = unsafe { mft.GetOutputCurrentType(out_stream_id) } {
            seed_sps_pps_from_type(&cur_out, &mut params);
        }

        let mut pump = if is_async {
            let generator: IMFMediaEventGenerator = mft
                .cast()
                .map_err(|e| format!("async MFT missing IMFMediaEventGenerator ({e})"))?;
            Some(AsyncPump::start(generator)?)
        } else {
            None
        };

        if let Err(e) = unsafe { mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0) } {
            if e.code() != E_NOTIMPL {
                if let Some(p) = pump.as_mut() {
                    p.begin_close();
                }
                return Err(format!("MFT_MESSAGE_NOTIFY_BEGIN_STREAMING failed ({e})"));
            }
        }
        if let Err(e) = unsafe { mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0) } {
            if is_async || e.code() != E_NOTIMPL {
                if let Some(p) = pump.as_mut() {
                    p.begin_close();
                }
                return Err(format!("MFT_MESSAGE_NOTIFY_START_OF_STREAM failed ({e})"));
            }
        }

        Ok(MfEncoder {
            pump,
            codec_api,
            mft: Some(mft.clone()),
            activate: None,
            mf: None,
            mf_started: false,
            mta_cookie: None,
            in_stream_id,
            out_stream_id,
            input_format,
            in_stride,
            in_buf_bytes,
            in_alignment,
            out_provides_samples,
            out_buf_bytes,
            out_alignment,
            width: cfg.width,
            height: cfg.height,
            fps: cfg.fps,
            frame_index: 0,
            frames_in: 0,
            frames_out: 0,
            last_bitrate_bps: init_bps,
            params,
            name: name.to_string(),
        })
    })();

    if init.is_err() {
        if let Ok(shutdown) = mft.cast::<IMFShutdown>() {
            let _ = unsafe { shutdown.Shutdown() };
        }
    }
    init
}

fn copy_sample_bytes(sample: &IMFSample, out: &mut Vec<u8>) -> Result<(), String> {
    let buf = unsafe { sample.ConvertToContiguousBuffer() }
        .map_err(|e| format!("ConvertToContiguousBuffer failed ({e})"))?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut cur_len: u32 = 0;
    unsafe { buf.Lock(&mut ptr, None, Some(&mut cur_len)) }
        .map_err(|e| format!("output Lock failed ({e})"))?;
    if !ptr.is_null() && cur_len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
        out.extend_from_slice(bytes);
    }
    let _ = unsafe { buf.Unlock() };
    Ok(())
}

fn query_stream_ids(mft: &IMFTransform) -> (u32, u32) {
    let mut in_ids = [0u32; 1];
    let mut out_ids = [0u32; 1];
    if unsafe { mft.GetStreamIDs(&mut in_ids, &mut out_ids) }.is_ok() {
        (in_ids[0], out_ids[0])
    } else {
        (0, 0)
    }
}

fn configure_output_type(
    mf: &MfPlatFns,
    mft: &IMFTransform,
    out_stream_id: u32,
    cfg: &EncoderConfig,
    bitrate_bps: u32,
) -> Result<(), String> {
    let profiles: [Option<u32>; 3] = [
        Some(eAVEncH264VProfile_High.0 as u32),
        Some(eAVEncH264VProfile_Main.0 as u32),
        None,
    ];
    let mut last_err = String::from("SetOutputType failed");
    // Try with explicit colorimetry first, then without for strict drivers that reject mixed tags.
    for with_color in [true, false] {
        for profile in profiles {
            let mt = mf.create_media_type()?;
            unsafe {
                let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
                let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264);
                let _ = mt.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps);
                let _ = mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
                let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(cfg.width, cfg.height));
                let _ = mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(cfg.fps.max(1), 1));
                let _ = mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1));
                if with_color {
                    set_colorimetry(&mt);
                }
                if let Some(p) = profile {
                    let _ = mt.SetUINT32(&MF_MT_MPEG2_PROFILE, p);
                }
            }
            match unsafe { mft.SetOutputType(out_stream_id, &mt, 0) } {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = format!(
                        "SetOutputType(profile={profile:?}, color={with_color}) failed ({e})"
                    );
                }
            }
        }
    }
    Err(last_err)
}

fn configure_input_type(
    mf: &MfPlatFns,
    mft: &IMFTransform,
    in_stream_id: u32,
    cfg: &EncoderConfig,
) -> Result<(InputPixelFormat, usize, usize, u32), String> {
    let mut formats = Vec::new();
    let mut has_nv12 = false;
    let mut has_i420 = false;
    let mut i420_subtype = MFVideoFormat_IYUV;

    for idx in 0..32u32 {
        let Ok(avail) = (unsafe { mft.GetInputAvailableType(in_stream_id, idx) }) else {
            break;
        };
        let Ok(subtype) = (unsafe { avail.GetGUID(&MF_MT_SUBTYPE) }) else {
            continue;
        };
        if subtype == MFVideoFormat_NV12 {
            has_nv12 = true;
        } else if subtype == MFVideoFormat_IYUV || subtype == MFVideoFormat_I420 {
            if !has_i420 {
                i420_subtype = subtype;
            }
            has_i420 = true;
        }
    }

    if has_nv12 || !has_i420 {
        formats.push((InputPixelFormat::Nv12, MFVideoFormat_NV12));
    }
    if has_i420 {
        formats.push((InputPixelFormat::I420, i420_subtype));
    }

    let mut last_err = String::from("SetInputType failed");
    for (fmt, subtype) in formats {
        // Let the MFT pick its own aligned stride; try with colorimetry first, then without.
        for with_color in [true, false] {
            let mt = mf.create_media_type()?;
            unsafe {
                let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
                let _ = mt.SetGUID(&MF_MT_SUBTYPE, &subtype);
                let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(cfg.width, cfg.height));
                let _ = mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(cfg.fps.max(1), 1));
                let _ = mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
                let _ = mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1));
                if with_color {
                    set_colorimetry(&mt);
                }
            }
            match unsafe { mft.SetInputType(in_stream_id, &mt, 0) } {
                Ok(()) => {
                    let mut stride = cfg.width as usize;
                    if let Ok(cur) = unsafe { mft.GetInputCurrentType(in_stream_id) } {
                        if let Ok(reported) = unsafe { cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
                            let signed = reported as i32;
                            if signed <= 0 {
                                return Err(format!(
                                    "unsupported bottom-up input stride ({signed})"
                                ));
                            }
                            let s = signed as usize;
                            if s < cfg.width as usize || s % 2 != 0 {
                                return Err(format!(
                                    "unsupported input stride {s} for width {}",
                                    cfg.width
                                ));
                            }
                            stride = s;
                        }
                    }
                    let min_bytes = stride * (cfg.height as usize) * 3 / 2;
                    let mut in_info = MFT_INPUT_STREAM_INFO::default();
                    let (info_bytes, alignment) =
                        if unsafe { mft.GetInputStreamInfo(in_stream_id, &mut in_info) }.is_ok() {
                            (in_info.cbSize as usize, in_info.cbAlignment)
                        } else {
                            (0, 0)
                        };
                    return Ok((fmt, stride, min_bytes.max(info_bytes), alignment));
                }
                Err(e) => {
                    last_err = format!("SetInputType({fmt:?}, color={with_color}) failed ({e})")
                }
            }
        }
    }
    Err(last_err)
}

fn query_output_stream_info(
    mft: &IMFTransform,
    out_stream_id: u32,
    width: u32,
    height: u32,
) -> Result<(bool, u32, u32), String> {
    let info: MFT_OUTPUT_STREAM_INFO = unsafe { mft.GetOutputStreamInfo(out_stream_id) }
        .map_err(|e| format!("GetOutputStreamInfo failed ({e})"))?;
    let provides = (info.dwFlags
        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32)
        != 0;
    let frame_est = width.saturating_mul(height).min(MAX_OUT_BUF_BYTES);
    let buf_bytes = info
        .cbSize
        .max(frame_est)
        .max(MIN_OUT_BUF_BYTES)
        .min(MAX_OUT_BUF_BYTES);
    Ok((provides, buf_bytes, info.cbAlignment))
}

fn set_colorimetry(mt: &IMFMediaType) {
    // Matches x264_shim.c and nvenc_shim.c: BT.601 studio range YUV with BT.709 primaries / sRGB.
    unsafe {
        let _ = mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        let _ = mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32);
        let _ = mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_sRGB.0 as u32);
    }
}

fn kbps_to_bps(max_kbps: u32) -> u32 {
    let effective = if max_kbps == 0 {
        DEFAULT_UNCAPPED_KBPS
    } else {
        max_kbps
    };
    effective
        .saturating_mul(1000)
        .clamp(MIN_BITRATE_BPS, MAX_BITRATE_BPS)
}

fn apply_static_low_latency(api: &ICodecAPI, fps: u32) {
    let yes = variant_bool(true);
    let _ = unsafe { api.SetValue(&CODECAPI_AVLowLatencyMode, &yes) };
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncCommonLowLatency, &yes) };

    let zero = variant_u32(0);
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &zero) };

    // Long GOP; voxl requests explicit IDR frames when viewers connect or recover.
    let gop = variant_u32(fps.max(1).saturating_mul(600).max(300));
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncMPVGOPSize, &gop) };

    // Speed-leaning real-time balance (0 = fastest, 100 = highest quality).
    let qvs = variant_u32(33);
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &qvs) };

    // Prefer peak-constrained VBR so still/low-change desktop frames stay small while motion
    // stays under the link cap; fall back to CBR / unconstrained VBR if a driver rejects it.
    let modes = [
        eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
        eAVEncCommonRateControlMode_CBR.0 as u32,
        eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32,
    ];
    for mode in modes {
        let v = variant_u32(mode);
        if unsafe { api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &v) }.is_ok() {
            break;
        }
    }
}

fn apply_initial_rate(api: &ICodecAPI, crf: f32, bitrate_bps: u32, buf_kbit: u32) {
    let buf_bytes = buf_kbit
        .max(1)
        .saturating_mul(125)
        .clamp(MIN_BUFFER_BYTES, MAX_OUT_BUF_BYTES);
    let buf = variant_u32(buf_bytes);
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncCommonBufferSize, &buf) };
    apply_dynamic_rate(api, crf, bitrate_bps, 0);
}

fn apply_dynamic_rate(api: &ICodecAPI, crf: f32, bitrate_bps: u32, prev_bps: u32) {
    let min_qp = crf.clamp(1.0, 51.0).round() as u32;
    let mean = variant_u32(bitrate_bps);
    let max = variant_u32(bitrate_bps);
    let qp = variant_u32(min_qp);
    unsafe {
        // Strict PeakConstrainedVBR drivers reject MeanBitRate > current MaxBitRate when raising
        // bitrate, so update MaxBitRate first when increasing and MeanBitRate first when lowering.
        if bitrate_bps >= prev_bps {
            let _ = api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &max);
            let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &mean);
        } else {
            let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &mean);
            let _ = api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &max);
        }
        let _ = api.SetValue(&CODECAPI_AVEncVideoMinQP, &qp);
    }
}

fn seed_sps_pps_from_type(mt: &IMFMediaType, cache: &mut H264ParamCache) {
    let Ok(len) = (unsafe { mt.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) }) else {
        return;
    };
    if len == 0 || len > 4096 {
        return;
    }
    let mut blob = vec![0u8; len as usize];
    if unsafe { mt.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None) }.is_ok() {
        cache.seed_sequence_header(&blob);
    }
}

fn friendly_name(activate: &IMFActivate) -> String {
    let attrs: IMFAttributes = match activate.cast() {
        Ok(a) => a,
        Err(_) => return "Media Foundation H.264".into(),
    };
    let Ok(len) = (unsafe { attrs.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) }) else {
        return "Media Foundation H.264".into();
    };
    let mut buf = vec![0u16; len as usize + 1];
    if unsafe { attrs.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None) }.is_ok() {
        super::from_wide(&buf)
    } else {
        "Media Foundation H.264".into()
    }
}

fn is_software_mft_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("microsoft h264")
        || lower.contains("microsoft basic")
        || lower.contains("software")
}

fn pack_u64(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

fn variant_bool(v: bool) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_BOOL,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 {
                    boolVal: VARIANT_BOOL(if v { -1 } else { 0 }),
                },
            }),
        },
    }
}

fn variant_u32(v: u32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { ulVal: v },
            }),
        },
    }
}
