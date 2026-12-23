//! Hardware-accelerated low-latency H.264 and HEVC encoding via Apple VideoToolbox.
//!
//! Uses Apple's Media Engine (`VTCompressionSession` with low-latency rate control, zero B-frames,
//! zero frame reordering, and IOSurface-backed NV12 pixel buffer pools) and emits Annex-B NAL
//! units (SPS/PPS for H.264; VPS/SPS/PPS for HEVC on every IDR) ready for WebCodecs decoding.

#![allow(non_upper_case_globals, non_snake_case)]

use crate::encoder::{Encoded, EncoderConfig, Planes, VideoCodec};
use crate::mac::ffi::{
    cf_string, kCFBooleanTrue, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, CFArrayGetCount,
    CFArrayGetValueAtIndex, CFArrayRef, CFBooleanGetValue, CFDictionaryGetValue, CFDictionaryRef,
    CFRelease, CFStringRef, CFTypeRef, CMSampleBufferGetFormatDescription,
    CMSampleBufferGetSampleAttachmentsArray, CMSampleBufferRef, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferRef, CVPixelBufferRelease,
    CVPixelBufferUnlockBaseAddress, OSStatus,
};
use parking_lot::{Condvar, Mutex};
use std::ffi::c_void;
use std::ptr;
use std::time::{Duration, Instant};

type CFAllocatorRef = *const c_void;
type CFBooleanRef = *const c_void;
type CFNumberRef = *const c_void;
type CVPixelBufferPoolRef = *mut c_void;
type VTCompressionSessionRef = *mut c_void;
type CMFormatDescriptionRef = *const c_void;
type CMBlockBufferRef = *const c_void;
type VTEncodeInfoFlags = u32;

const kCMVideoCodecType_H264: u32 = u32::from_be_bytes(*b"avc1");
const kCMVideoCodecType_HEVC: u32 = u32::from_be_bytes(*b"hvc1");
const kCFNumberSInt32Type: isize = 3;
const kCFNumberFloat32Type: isize = 5;
const kCFNumberFloat64Type: isize = 6;
const kVTEncodeInfo_Asynchronous: VTEncodeInfoFlags = 1 << 0;
const kVTEncodeInfo_FrameDropped: VTEncodeInfoFlags = 1 << 1;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

impl CMTime {
    fn ms(ms: i64) -> Self {
        CMTime {
            value: ms,
            timescale: 1000,
            flags: 1, // kCMTimeFlags_Valid
            epoch: 0,
        }
    }

    fn invalid() -> Self {
        CMTime {
            value: 0,
            timescale: 0,
            flags: 0,
            epoch: 0,
        }
    }
}

type VTCompressionOutputCallback = extern "C" fn(
    output_callback_refcon: *mut c_void,
    source_frame_refcon: *mut c_void,
    status: OSStatus,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: CMSampleBufferRef,
);

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanFalse: CFBooleanRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFTypeArrayCallBacks: u8;

    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> CFNumberRef;
    fn CFNumberGetValue(number: CFNumberRef, the_type: isize, value_ptr: *mut c_void) -> bool;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFArrayCreate(
        allocator: CFAllocatorRef,
        values: *const *const c_void,
        num_values: isize,
        callbacks: *const c_void,
    ) -> CFArrayRef;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    static kCVPixelBufferWidthKey: CFStringRef;
    static kCVPixelBufferHeightKey: CFStringRef;
    static kCVPixelBufferIOSurfacePropertiesKey: CFStringRef;
    static kCVImageBufferColorPrimaries_ITU_R_709_2: CFStringRef;
    static kCVImageBufferTransferFunction_sRGB: CFStringRef;
    static kCVImageBufferYCbCrMatrix_ITU_R_601_4: CFStringRef;

    fn CVPixelBufferCreate(
        allocator: CFAllocatorRef,
        width: usize,
        height: usize,
        pixel_format_type: u32,
        pixel_buffer_attributes: CFDictionaryRef,
        pixel_buffer_out: *mut CVPixelBufferRef,
    ) -> i32;
    fn CVPixelBufferPoolCreatePixelBuffer(
        allocator: CFAllocatorRef,
        pixel_buffer_pool: CVPixelBufferPoolRef,
        pixel_buffer_out: *mut CVPixelBufferRef,
    ) -> i32;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    static kCMSampleAttachmentKey_NotSync: CFStringRef;

    fn CMSampleBufferGetDataBuffer(sbuf: CMSampleBufferRef) -> CMBlockBufferRef;
    fn CMBlockBufferGetDataLength(the_buffer: CMBlockBufferRef) -> usize;
    fn CMBlockBufferGetDataPointer(
        the_buffer: CMBlockBufferRef,
        offset: usize,
        length_at_offset_out: *mut usize,
        total_length_out: *mut usize,
        data_pointer_out: *mut *mut u8,
    ) -> OSStatus;
    fn CMBlockBufferCopyDataBytes(
        the_source_buffer: CMBlockBufferRef,
        offset_to_data: usize,
        data_length: usize,
        destination: *mut c_void,
    ) -> OSStatus;
    fn CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
        video_desc: CMFormatDescriptionRef,
        parameter_set_index: usize,
        parameter_set_pointer_out: *mut *const u8,
        parameter_set_size_out: *mut usize,
        parameter_set_count_out: *mut usize,
        nal_unit_header_length_out: *mut i32,
    ) -> OSStatus;
    fn CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
        video_desc: CMFormatDescriptionRef,
        parameter_set_index: usize,
        parameter_set_pointer_out: *mut *const u8,
        parameter_set_size_out: *mut usize,
        parameter_set_count_out: *mut usize,
        nal_unit_header_length_out: *mut i32,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    static kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: CFStringRef;
    static kVTVideoEncoderSpecification_EnableLowLatencyRateControl: CFStringRef;
    static kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder: CFStringRef;
    static kVTCompressionPropertyKey_EncoderID: CFStringRef;
    static kVTCompressionPropertyKey_RealTime: CFStringRef;
    static kVTCompressionPropertyKey_AllowFrameReordering: CFStringRef;
    static kVTCompressionPropertyKey_MaxFrameDelayCount: CFStringRef;
    static kVTCompressionPropertyKey_MaxKeyFrameInterval: CFStringRef;
    static kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: CFStringRef;
    static kVTCompressionPropertyKey_ExpectedFrameRate: CFStringRef;
    static kVTCompressionPropertyKey_AverageBitRate: CFStringRef;
    static kVTCompressionPropertyKey_DataRateLimits: CFStringRef;
    static kVTCompressionPropertyKey_Quality: CFStringRef;
    static kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality: CFStringRef;
    static kVTCompressionPropertyKey_MaximizePowerEfficiency: CFStringRef;
    static kVTCompressionPropertyKey_ReferenceBufferCount: CFStringRef;
    static kVTCompressionPropertyKey_MinAllowedFrameQP: CFStringRef;
    static kVTCompressionPropertyKey_CalculateMeanSquaredError: CFStringRef;
    static kVTSampleAttachmentKey_QualityMetrics: CFStringRef;
    static kVTSampleAttachmentQualityMetricsKey_LumaMeanSquaredError: CFStringRef;
    static kVTCompressionPropertyKey_ProfileLevel: CFStringRef;
    static kVTCompressionPropertyKey_H264EntropyMode: CFStringRef;
    static kVTH264EntropyMode_CABAC: CFStringRef;
    static kVTProfileLevel_H264_High_AutoLevel: CFStringRef;
    static kVTProfileLevel_H264_Main_AutoLevel: CFStringRef;
    static kVTProfileLevel_HEVC_Main_AutoLevel: CFStringRef;
    static kVTCompressionPropertyKey_ColorPrimaries: CFStringRef;
    static kVTCompressionPropertyKey_TransferFunction: CFStringRef;
    static kVTCompressionPropertyKey_YCbCrMatrix: CFStringRef;
    static kVTEncodeFrameOptionKey_ForceKeyFrame: CFStringRef;

    fn VTCompressionSessionCreate(
        allocator: CFAllocatorRef,
        width: i32,
        height: i32,
        codec_type: u32,
        encoder_specification: CFDictionaryRef,
        source_image_buffer_attributes: CFDictionaryRef,
        compressed_data_allocator: CFAllocatorRef,
        output_callback: Option<VTCompressionOutputCallback>,
        output_callback_refcon: *mut c_void,
        compression_session_out: *mut VTCompressionSessionRef,
    ) -> OSStatus;
    fn VTCompressionSessionGetPixelBufferPool(
        session: VTCompressionSessionRef,
    ) -> CVPixelBufferPoolRef;
    fn VTCompressionSessionPrepareToEncodeFrames(session: VTCompressionSessionRef) -> OSStatus;
    fn VTCompressionSessionEncodeFrame(
        session: VTCompressionSessionRef,
        image_buffer: CVPixelBufferRef,
        presentation_time_stamp: CMTime,
        duration: CMTime,
        frame_properties: CFDictionaryRef,
        source_frame_refcon: *mut c_void,
        info_flags_out: *mut VTEncodeInfoFlags,
    ) -> OSStatus;
    fn VTCompressionSessionCompleteFrames(
        session: VTCompressionSessionRef,
        complete_until_presentation_time_stamp: CMTime,
    ) -> OSStatus;
    fn VTCompressionSessionInvalidate(session: VTCompressionSessionRef);
    fn VTSessionSetProperty(
        session: CFTypeRef,
        property_key: CFStringRef,
        property_value: CFTypeRef,
    ) -> OSStatus;
    fn VTSessionCopyProperty(
        session: CFTypeRef,
        property_key: CFStringRef,
        allocator: CFAllocatorRef,
        property_value_out: *mut CFTypeRef,
    ) -> OSStatus;
}

/// RAII wrapper releasing any retained CoreFoundation object on drop.
struct CfOwned(CFTypeRef);

impl CfOwned {
    fn new(ptr: CFTypeRef) -> Option<Self> {
        (!ptr.is_null()).then_some(CfOwned(ptr))
    }

    fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

unsafe fn cf_num<T>(ty: isize, val: T) -> Option<CfOwned> {
    CfOwned::new(CFNumberCreate(ptr::null(), ty, (&val as *const T).cast()))
}

unsafe fn cf_i32(val: i32) -> Option<CfOwned> {
    cf_num(kCFNumberSInt32Type, val)
}

unsafe fn cf_dict(keys: &[CFTypeRef], values: &[CFTypeRef]) -> Option<CfOwned> {
    debug_assert_eq!(keys.len(), values.len());
    CfOwned::new(CFDictionaryCreate(
        ptr::null(),
        keys.as_ptr(),
        values.as_ptr(),
        keys.len() as isize,
        (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
        (&raw const kCFTypeDictionaryValueCallBacks).cast(),
    ))
}

unsafe fn cf_array(values: &[CFTypeRef]) -> Option<CfOwned> {
    CfOwned::new(CFArrayCreate(
        ptr::null(),
        values.as_ptr(),
        values.len() as isize,
        (&raw const kCFTypeArrayCallBacks).cast(),
    ))
}

unsafe fn vt_set(session: VTCompressionSessionRef, key: CFStringRef, val: CFTypeRef) -> OSStatus {
    VTSessionSetProperty(session.cast(), key, val)
}

unsafe fn vt_set_i32(session: VTCompressionSessionRef, key: CFStringRef, val: i32) -> OSStatus {
    cf_i32(val).map_or(-1, |n| vt_set(session, key, n.as_ptr()))
}

unsafe fn vt_set_f32(session: VTCompressionSessionRef, key: CFStringRef, val: f32) -> OSStatus {
    cf_num(kCFNumberFloat32Type, val).map_or(-1, |n| vt_set(session, key, n.as_ptr()))
}

unsafe fn vt_set_f64(session: VTCompressionSessionRef, key: CFStringRef, val: f64) -> OSStatus {
    cf_num(kCFNumberFloat64Type, val).map_or(-1, |n| vt_set(session, key, n.as_ptr()))
}

unsafe fn vt_copy_prop(
    session: VTCompressionSessionRef,
    key: CFStringRef,
) -> (OSStatus, Option<CfOwned>) {
    let mut out: CFTypeRef = ptr::null();
    let status = VTSessionCopyProperty(session.cast(), key, ptr::null(), &mut out);
    (status, (status == 0).then(|| CfOwned::new(out)).flatten())
}

unsafe fn vt_param_set(
    codec: VideoCodec,
    desc: CMFormatDescriptionRef,
    idx: usize,
    ptr_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    hdr_out: *mut i32,
) -> OSStatus {
    match codec {
        VideoCodec::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            desc, idx, ptr_out, size_out, count_out, hdr_out,
        ),
        VideoCodec::Hevc => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
            desc, idx, ptr_out, size_out, count_out, hdr_out,
        ),
    }
}

struct FrameResult {
    seq: u64,
    keyframe: bool,
    dropped: bool,
    error: Option<String>,
    bytes: Vec<u8>,
    luma_error: Option<f64>,
}

struct OutputSlot {
    codec: VideoCodec,
    state: Mutex<OutputState>,
    ready: Condvar,
}

struct OutputState {
    latest: Option<FrameResult>,
    scratch: Vec<u8>,
    out_buf: Vec<u8>,
}

/// VideoToolbox callback: converts one encoded `CMSampleBuffer` (AVCC/HVCC length-prefixed NALs)
/// into Annex-B (`00 00 00 01`) with parameter sets prefixed on keyframes, and wakes the caller.
extern "C" fn vt_output_callback(
    output_callback_refcon: *mut c_void,
    source_frame_refcon: *mut c_void,
    status: OSStatus,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: CMSampleBufferRef,
) {
    if output_callback_refcon.is_null() {
        return;
    }
    let slot = unsafe { &*(output_callback_refcon as *const OutputSlot) };
    let seq = source_frame_refcon as usize as u64;
    let mut st = slot.state.lock();
    let OutputState {
        latest,
        scratch,
        out_buf,
    } = &mut *st;
    *latest = Some(if status != 0 {
        FrameResult {
            seq,
            keyframe: false,
            dropped: false,
            error: Some(format!("VideoToolbox encode callback error {status}")),
            bytes: Vec::new(),
            luma_error: None,
        }
    } else if (info_flags & kVTEncodeInfo_FrameDropped) != 0 || sample_buffer.is_null() {
        FrameResult {
            seq,
            keyframe: false,
            dropped: true,
            error: None,
            bytes: Vec::new(),
            luma_error: None,
        }
    } else {
        out_buf.clear();
        match unsafe { extract_annexb(slot.codec, sample_buffer, scratch, out_buf) } {
            Ok(keyframe) => FrameResult {
                seq,
                keyframe,
                dropped: false,
                error: None,
                bytes: std::mem::take(out_buf),
                luma_error: unsafe { luma_error(sample_buffer) },
            },
            Err(error) => FrameResult {
                seq,
                keyframe: false,
                dropped: false,
                error: Some(error),
                bytes: Vec::new(),
                luma_error: None,
            },
        }
    });
    slot.ready.notify_one();
}

/// The mean squared luma error of an encoded picture against its source, which the encoder reports
/// with every frame once `CalculateMeanSquaredError` is on.
unsafe fn luma_error(sb: CMSampleBufferRef) -> Option<f64> {
    let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, false);
    if attachments.is_null() || CFArrayGetCount(attachments) == 0 {
        return None;
    }
    let dict = CFArrayGetValueAtIndex(attachments, 0);
    let metrics = CFDictionaryGetValue(dict, kVTSampleAttachmentKey_QualityMetrics);
    if metrics.is_null() {
        return None;
    }
    let number = CFDictionaryGetValue(
        metrics,
        kVTSampleAttachmentQualityMetricsKey_LumaMeanSquaredError,
    );
    let mut value = 0f64;
    let read = !number.is_null()
        && CFNumberGetValue(number, kCFNumberFloat64Type, (&raw mut value).cast());
    read.then_some(value)
}

const START_CODE: [u8; 4] = [0, 0, 0, 1];

unsafe fn extract_annexb(
    codec: VideoCodec,
    sb: CMSampleBufferRef,
    scratch: &mut Vec<u8>,
    out: &mut Vec<u8>,
) -> Result<bool, String> {
    let mut keyframe = true;
    let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, false);
    if !attachments.is_null() && CFArrayGetCount(attachments) > 0 {
        let dict = CFArrayGetValueAtIndex(attachments, 0);
        if !dict.is_null() {
            let not_sync = CFDictionaryGetValue(dict, kCMSampleAttachmentKey_NotSync);
            if !not_sync.is_null() && CFBooleanGetValue(not_sync) {
                keyframe = false;
            }
        }
    }

    let mut nal_len_size: usize = 4;
    let desc = CMSampleBufferGetFormatDescription(sb);
    if !desc.is_null() {
        let mut param_count: usize = 0;
        let mut header_len: i32 = 4;
        if vt_param_set(
            codec,
            desc,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut param_count,
            &mut header_len,
        ) == 0
        {
            if matches!(header_len, 1 | 2 | 4) {
                nal_len_size = header_len as usize;
            }
            if keyframe {
                for idx in 0..param_count {
                    let mut ptr_out: *const u8 = ptr::null();
                    let mut size_out: usize = 0;
                    if vt_param_set(
                        codec,
                        desc,
                        idx,
                        &mut ptr_out,
                        &mut size_out,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ) == 0
                        && !ptr_out.is_null()
                        && size_out > 0
                    {
                        out.extend_from_slice(&START_CODE);
                        out.extend_from_slice(std::slice::from_raw_parts(ptr_out, size_out));
                    }
                }
            }
        }
    }

    let block = CMSampleBufferGetDataBuffer(sb);
    if block.is_null() {
        return Ok(keyframe);
    }
    let total_len = CMBlockBufferGetDataLength(block);
    if total_len == 0 {
        return Ok(keyframe);
    }
    let mut len_at_offset: usize = 0;
    let mut total_out: usize = 0;
    let mut data_ptr: *mut u8 = ptr::null_mut();
    let status =
        CMBlockBufferGetDataPointer(block, 0, &mut len_at_offset, &mut total_out, &mut data_ptr);
    let data: &[u8] = if status == 0 && !data_ptr.is_null() && len_at_offset >= total_len {
        std::slice::from_raw_parts(data_ptr, total_len)
    } else {
        scratch.resize(total_len, 0);
        let copy_status =
            CMBlockBufferCopyDataBytes(block, 0, total_len, scratch.as_mut_ptr().cast());
        if copy_status != 0 {
            return Err(format!("CMBlockBufferCopyDataBytes failed ({copy_status})"));
        }
        &scratch[..total_len]
    };

    out.reserve(data.len() + 32);
    let mut off = 0usize;
    while off + nal_len_size <= data.len() {
        let nal_len = match nal_len_size {
            4 => u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                as usize,
            2 => u16::from_be_bytes([data[off], data[off + 1]]) as usize,
            1 => data[off] as usize,
            _ => break,
        };
        off += nal_len_size;
        if nal_len == 0 {
            continue;
        }
        if off + nal_len > data.len() {
            return Err(format!(
                "truncated NAL unit ({nal_len} bytes at offset {off} of {})",
                data.len()
            ));
        }
        let nal = &data[off..off + nal_len];
        off += nal_len;
        // Skip access-unit delimiters (H.264 type 9, HEVC type 35): WebCodecs does not need them.
        let is_aud = match codec {
            VideoCodec::H264 => (nal[0] & 0x1f) == 9,
            VideoCodec::Hevc => ((nal[0] >> 1) & 0x3f) == 35,
        };
        if is_aud {
            continue;
        }
        out.extend_from_slice(&START_CODE);
        out.extend_from_slice(nal);
    }

    Ok(keyframe)
}

pub struct VtEncoder {
    session: VTCompressionSessionRef,
    slot: *mut OutputSlot,
    force_keyframe_props: CfOwned,
    pixel_buffer_attrs: CfOwned,
    codec: VideoCodec,
    low_latency_rc: bool,
    using_hardware: bool,
    width: u32,
    height: u32,
    fps: u32,
    seq: u64,
    vt_pts_ms: i64,
    last_raw_ts: i64,
    applied_kbps: u32,
    applied_min_qp: i32,
    takes_min_qp: bool,
    applied_quality: f32,
}

// SAFETY: `VtEncoder` is exclusively owned by a single stripe worker thread at a time;
// VideoToolbox sessions are thread-safe to transfer between threads.
unsafe impl Send for VtEncoder {}

impl VtEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        let codec = cfg.codec;
        let codec_type = match codec {
            VideoCodec::H264 => kCMVideoCodecType_H264,
            VideoCodec::Hevc => kCMVideoCodecType_HEVC,
        };

        let slot = Box::into_raw(Box::new(OutputSlot {
            codec,
            state: Mutex::new(OutputState {
                latest: None,
                scratch: Vec::new(),
                out_buf: Vec::with_capacity(64 << 10),
            }),
            ready: Condvar::new(),
        }));

        // SAFETY: `create_inner` either transfers `slot` ownership into `VtEncoder` (whose `Drop`
        // invalidates the session before freeing `slot`) or cleans up any created session and
        // frees `slot` before returning `Err`.
        unsafe { Self::create_inner(cfg, codec, codec_type, slot) }
    }

    unsafe fn create_inner(
        cfg: &EncoderConfig,
        codec: VideoCodec,
        codec_type: u32,
        slot: *mut OutputSlot,
    ) -> Result<Self, String> {
        // RAII guard ensures any early Err invalidates the session (if created) and frees `slot`
        // exactly once, with zero risk of leaks or double-frees.
        struct InitGuard {
            session: VTCompressionSessionRef,
            slot: *mut OutputSlot,
        }
        impl Drop for InitGuard {
            fn drop(&mut self) {
                unsafe {
                    if !self.session.is_null() {
                        VTCompressionSessionInvalidate(self.session);
                        CFRelease(self.session.cast());
                    }
                    if !self.slot.is_null() {
                        drop(Box::from_raw(self.slot));
                    }
                }
            }
        }
        let mut guard = InitGuard {
            session: ptr::null_mut(),
            slot,
        };

        let fmt_num = cf_i32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange as i32)
            .ok_or("CFNumberCreate pixel format failed")?;
        let w_num = cf_i32(cfg.width as i32).ok_or("CFNumberCreate width failed")?;
        let h_num = cf_i32(cfg.height as i32).ok_or("CFNumberCreate height failed")?;
        let empty_dict = cf_dict(&[], &[]).ok_or("CFDictionaryCreate empty failed")?;
        let pb_attrs = cf_dict(
            &[
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferWidthKey,
                kCVPixelBufferHeightKey,
                kCVPixelBufferIOSurfacePropertiesKey,
            ],
            &[
                fmt_num.as_ptr(),
                w_num.as_ptr(),
                h_num.as_ptr(),
                empty_dict.as_ptr(),
            ],
        )
        .ok_or("CFDictionaryCreate pixel buffer attrs failed")?;

        // First attempt: require Apple hardware encoder AND enable low-latency rate control;
        // if rejected, retry hardware encoder without low-latency rate control.
        let mut session: VTCompressionSessionRef = ptr::null_mut();
        let mut low_latency_rc = false;
        let mut status: OSStatus = -1;
        for (try_ll, keys) in [
            (
                true,
                &[
                    kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
                    kVTVideoEncoderSpecification_EnableLowLatencyRateControl,
                ][..],
            ),
            (
                false,
                &[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder][..],
            ),
        ] {
            let vals = vec![kCFBooleanTrue; keys.len()];
            let spec = cf_dict(keys, &vals).ok_or("CFDictionaryCreate encoder spec failed")?;
            status = VTCompressionSessionCreate(
                ptr::null(),
                cfg.width as i32,
                cfg.height as i32,
                codec_type,
                spec.as_ptr(),
                pb_attrs.as_ptr(),
                ptr::null(),
                Some(vt_output_callback),
                slot.cast(),
                &mut session,
            );
            if status == 0 && !session.is_null() {
                low_latency_rc = try_ll;
                break;
            }
        }

        if status != 0 || session.is_null() {
            return Err(format!(
                "VTCompressionSessionCreate ({}, {}x{}) failed with OSStatus {status}",
                codec.name(),
                cfg.width,
                cfg.height
            ));
        }
        guard.session = session;

        // Configure low-latency real-time encoding and ScreenCaptureKit NV12 colorimetry
        // (BT.601 YCbCr + sRGB transfer + Rec.709 primaries), favoring minimum per-frame latency
        // over multi-pass refinement or battery-saving DVFS downclocking.
        for (k, v) in [
            (kVTCompressionPropertyKey_RealTime, kCFBooleanTrue),
            (
                kVTCompressionPropertyKey_AllowFrameReordering,
                kCFBooleanFalse,
            ),
            (
                kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality,
                kCFBooleanTrue,
            ),
            (
                kVTCompressionPropertyKey_MaximizePowerEfficiency,
                kCFBooleanFalse,
            ),
            (
                kVTCompressionPropertyKey_CalculateMeanSquaredError,
                kCFBooleanTrue,
            ),
            (
                kVTCompressionPropertyKey_ColorPrimaries,
                kCVImageBufferColorPrimaries_ITU_R_709_2,
            ),
            (
                kVTCompressionPropertyKey_TransferFunction,
                kCVImageBufferTransferFunction_sRGB,
            ),
            (
                kVTCompressionPropertyKey_YCbCrMatrix,
                kCVImageBufferYCbCrMatrix_ITU_R_601_4,
            ),
        ] {
            vt_set(session, k, v);
        }
        // Zero frame delay forces immediate output; zero keyframe interval lets voxl drive IDRs.
        if vt_set_i32(session, kVTCompressionPropertyKey_MaxFrameDelayCount, 0) != 0 {
            vt_set_i32(session, kVTCompressionPropertyKey_MaxFrameDelayCount, 1);
        }
        vt_set_i32(session, kVTCompressionPropertyKey_MaxKeyFrameInterval, 0);
        vt_set_f64(
            session,
            kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
            0.0,
        );
        vt_set_i32(
            session,
            kVTCompressionPropertyKey_ExpectedFrameRate,
            cfg.fps.max(1) as i32,
        );
        vt_set_i32(session, kVTCompressionPropertyKey_ReferenceBufferCount, 1);

        match codec {
            VideoCodec::H264 => {
                if vt_set(
                    session,
                    kVTCompressionPropertyKey_ProfileLevel,
                    kVTProfileLevel_H264_High_AutoLevel,
                ) != 0
                {
                    vt_set(
                        session,
                        kVTCompressionPropertyKey_ProfileLevel,
                        kVTProfileLevel_H264_Main_AutoLevel,
                    );
                }
                vt_set(
                    session,
                    kVTCompressionPropertyKey_H264EntropyMode,
                    kVTH264EntropyMode_CABAC,
                );
            }
            VideoCodec::Hevc => {
                vt_set(
                    session,
                    kVTCompressionPropertyKey_ProfileLevel,
                    kVTProfileLevel_HEVC_Main_AutoLevel,
                );
            }
        }

        let force_keyframe_props =
            cf_dict(&[kVTEncodeFrameOptionKey_ForceKeyFrame], &[kCFBooleanTrue])
                .ok_or("CFDictionaryCreate force_keyframe failed")?;

        // Disarm init guard and transfer session + slot ownership to `VtEncoder`.
        guard.session = ptr::null_mut();
        guard.slot = ptr::null_mut();
        let mut enc = VtEncoder {
            session,
            slot,
            force_keyframe_props,
            pixel_buffer_attrs: pb_attrs,
            codec,
            low_latency_rc,
            using_hardware: false,
            width: cfg.width,
            height: cfg.height,
            fps: cfg.fps.max(1),
            seq: 0,
            vt_pts_ms: 0,
            last_raw_ts: 0,
            applied_kbps: 0,
            applied_min_qp: -1,
            takes_min_qp: false,
            applied_quality: -1.0,
        };

        let initial_kbps = if cfg.max_kbps > 0 {
            cfg.max_kbps
        } else {
            12_000
        };
        enc.set_rate_buf(
            cfg.crf,
            initial_kbps,
            (initial_kbps * 5).div_ceil(4 * enc.fps),
        );

        let prep = VTCompressionSessionPrepareToEncodeFrames(enc.session);
        if prep != 0 {
            return Err(format!(
                "VTCompressionSessionPrepareToEncodeFrames failed ({prep})"
            ));
        }

        // Session was created with RequireHardwareAcceleratedVideoEncoder=true, which fails
        // session creation if hardware encoding is unavailable. Confirm via property when exposed;
        // Apple Silicon low-latency sessions may return kVTPropertyNotSupportedErr (-12900).
        let (hw_status, hw_prop) = vt_copy_prop(
            enc.session,
            kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
        );
        enc.using_hardware = hw_prop.map_or(true, |p| CFBooleanGetValue(p.as_ptr()));
        let enc_id_str = vt_copy_prop(enc.session, kVTCompressionPropertyKey_EncoderID)
            .1
            .map_or_else(String::new, |p| cf_string(p.as_ptr()));

        log::info!(
            "encoder: VideoToolbox {} {}x{} @ {} fps (hardware={}, hw_prop_status={}, low_latency_rc={}, id={})",
            codec.name(),
            cfg.width,
            cfg.height,
            enc.fps,
            enc.using_hardware,
            hw_status,
            enc.low_latency_rc,
            enc_id_str
        );

        Ok(enc)
    }

    pub fn codec(&self) -> VideoCodec {
        self.codec
    }

    pub fn using_hardware(&self) -> bool {
        self.using_hardware
    }

    /// Whether the lowest quantizer allowed sizes a frame, given the bits: low-latency rate control
    /// takes the finest it may. Not every encoder takes the setting in every mode.
    pub fn quantizer_sizes(&self) -> bool {
        self.low_latency_rc && self.takes_min_qp
    }

    pub fn backend_name(&self) -> &'static str {
        match self.codec {
            VideoCodec::H264 => "videotoolbox-h264",
            VideoCodec::Hevc => "videotoolbox-hevc",
        }
    }

    /// Reconfigure target bitrate, tight VBV burst window, and CRF-matched QP floor on the fly.
    pub fn set_rate_buf(&mut self, crf: f32, max_kbps: u32, _buf_kbit: u32) {
        let clamped_kbps = if max_kbps > 0 {
            max_kbps.clamp(250, 50_000)
        } else {
            16_000
        };
        // Match x264's CRF quality envelope so VideoToolbox doesn't burn unnecessary bandwidth
        // quantizing simple desktop frames below the configured CRF (e.g. QP 24 motion, 16 paintover).
        let min_qp = (crf.round() as i32).clamp(14, 51);
        let quality = crf_to_vt_quality(crf);
        unsafe {
            if min_qp != self.applied_min_qp {
                let status = vt_set_i32(
                    self.session,
                    kVTCompressionPropertyKey_MinAllowedFrameQP,
                    min_qp,
                );
                self.applied_min_qp = min_qp;
                self.takes_min_qp = status == 0;
            }
            if clamped_kbps != self.applied_kbps {
                // Leave ~12% TCP/WebSocket framing headroom on constrained cellular links so
                // rate control never queues packets in the kernel send buffer.
                let eff_kbps = if clamped_kbps <= 2_500 {
                    ((clamped_kbps as f64) * 0.88).round() as i64
                } else {
                    clamped_kbps as i64
                };
                let bps = (eff_kbps * 1000).min(i32::MAX as i64) as i32;
                vt_set_i32(self.session, kVTCompressionPropertyKey_AverageBitRate, bps);
                // Tight sub-second hard burst cap on constrained/cellular links prevents oversized
                // IDR/motion bursts from filling TCP queues; wider 1s window on high-bandwidth links.
                let window_s = if clamped_kbps <= 4_000 { 0.25 } else { 1.0 };
                let burst_bytes = if clamped_kbps <= 4_000 {
                    ((eff_kbps as f64) * 1000.0 / 8.0 * window_s).max(8_192.0)
                } else {
                    ((eff_kbps as f64) * 1000.0 / 8.0 * 1.15).max(32_000.0)
                };
                if let (Some(bytes_num), Some(secs_num)) = (
                    cf_num(kCFNumberFloat64Type, burst_bytes),
                    cf_num(kCFNumberFloat64Type, window_s),
                ) {
                    if let Some(limits) = cf_array(&[bytes_num.as_ptr(), secs_num.as_ptr()]) {
                        vt_set(
                            self.session,
                            kVTCompressionPropertyKey_DataRateLimits,
                            limits.as_ptr(),
                        );
                    }
                }
                self.applied_kbps = clamped_kbps;
            }
            if !self.low_latency_rc && (quality - self.applied_quality).abs() >= 0.04 {
                vt_set_f32(self.session, kVTCompressionPropertyKey_Quality, quality);
                self.applied_quality = quality;
            }
        }
    }

    /// Encode one I420 frame by uploading into VideoToolbox's IOSurface-backed NV12 buffer pool.
    pub fn encode(
        &mut self,
        p: &Planes,
        ts_ms: i64,
        force_idr: bool,
        out: &mut Vec<u8>,
    ) -> Result<Encoded, String> {
        let pb = unsafe { self.acquire_nv12_buffer(p)? };
        let result = self.encode_pixel_buffer_inner(pb, ts_ms, force_idr, out);
        unsafe { CVPixelBufferRelease(pb) };
        result
    }

    /// Encode a retained `CVPixelBuffer` directly with zero pixel copy (for ScreenCaptureKit NV12).
    #[allow(dead_code)]
    pub fn encode_pixel_buffer(
        &mut self,
        pb: *mut c_void,
        ts_ms: i64,
        force_idr: bool,
        out: &mut Vec<u8>,
    ) -> Result<Encoded, String> {
        if pb.is_null() {
            return Err("null CVPixelBuffer".into());
        }
        self.encode_pixel_buffer_inner(pb, ts_ms, force_idr, out)
    }

    unsafe fn acquire_nv12_buffer(&self, p: &Planes) -> Result<CVPixelBufferRef, String> {
        let mut pb: CVPixelBufferRef = ptr::null_mut();
        let pool = VTCompressionSessionGetPixelBufferPool(self.session);
        let status = if !pool.is_null() {
            CVPixelBufferPoolCreatePixelBuffer(ptr::null(), pool, &mut pb)
        } else {
            CVPixelBufferCreate(
                ptr::null(),
                self.width as usize,
                self.height as usize,
                kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                self.pixel_buffer_attrs.as_ptr(),
                &mut pb,
            )
        };
        if status != 0 || pb.is_null() {
            return Err(format!("CVPixelBuffer allocation failed ({status})"));
        }

        let lock_err = CVPixelBufferLockBaseAddress(pb, 0);
        if lock_err != 0 {
            CVPixelBufferRelease(pb);
            return Err(format!("CVPixelBufferLockBaseAddress failed ({lock_err})"));
        }

        let w = (self.width as usize).min(CVPixelBufferGetWidth(pb));
        let h = (self.height as usize).min(CVPixelBufferGetHeight(pb));
        let dst_y = CVPixelBufferGetBaseAddressOfPlane(pb, 0).cast_mut();
        let dst_y_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
        let dst_uv = CVPixelBufferGetBaseAddressOfPlane(pb, 1).cast_mut();
        let dst_uv_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);

        if !dst_y.is_null() && !dst_uv.is_null() {
            // Plane 0: Y luma copy.
            for row in 0..h {
                ptr::copy_nonoverlapping(
                    p.y.as_ptr().add(row * p.stride_y),
                    dst_y.add(row * dst_y_stride),
                    w,
                );
            }
            // Plane 1: interleave U + V into NV12 CbCr pairs (auto-vectorizes to NEON st2).
            let cw = w / 2;
            let ch = h / 2;
            for row in 0..ch {
                let u_row = &p.u[row * p.stride_uv..row * p.stride_uv + cw];
                let v_row = &p.v[row * p.stride_uv..row * p.stride_uv + cw];
                let dst_row =
                    std::slice::from_raw_parts_mut(dst_uv.add(row * dst_uv_stride), cw * 2);
                for (pair, (&u, &v)) in dst_row
                    .chunks_exact_mut(2)
                    .zip(u_row.iter().zip(v_row.iter()))
                {
                    pair[0] = u;
                    pair[1] = v;
                }
            }
        }

        CVPixelBufferUnlockBaseAddress(pb, 0);
        Ok(pb)
    }

    fn encode_pixel_buffer_inner(
        &mut self,
        pb: CVPixelBufferRef,
        ts_ms: i64,
        force_idr: bool,
        out: &mut Vec<u8>,
    ) -> Result<Encoded, String> {
        let frame_ms = (1000 / self.fps.max(1) as i64).max(1);
        // Cap idle timestamp gaps so VideoToolbox's rate controller doesn't dump a multi-second
        // bitrate spike on the first frame after an idle pause (crucial on cellular links).
        let dt_ms = if self.seq == 0 {
            frame_ms
        } else {
            (ts_ms - self.last_raw_ts).clamp(1, (frame_ms * 4).max(80))
        };
        self.last_raw_ts = ts_ms;
        self.vt_pts_ms += dt_ms;
        self.seq = self.seq.wrapping_add(1);
        let expected_seq = self.seq;

        let pts = CMTime::ms(self.vt_pts_ms);
        let dur = CMTime::ms(dt_ms);
        let frame_props = if force_idr {
            self.force_keyframe_props.as_ptr()
        } else {
            ptr::null()
        };

        let mut info_flags: VTEncodeInfoFlags = 0;
        let status = unsafe {
            VTCompressionSessionEncodeFrame(
                self.session,
                pb,
                pts,
                dur,
                frame_props,
                expected_seq as usize as *mut c_void,
                &mut info_flags,
            )
        };
        if status != 0 {
            return Err(format!("VTCompressionSessionEncodeFrame failed ({status})"));
        }
        if (info_flags & kVTEncodeInfo_FrameDropped) != 0 {
            return Ok(Encoded {
                keyframe: false,
                qp: None,
                crf_avg: 0.0,
                quantizer: None,
                luma_error: None,
            });
        }

        // Wait for our output callback. In low-latency mode it typically fires before or within
        // 1-3 ms of EncodeFrame returning; only call CompleteFrames as a backstop if delayed.
        let slot = unsafe { &*self.slot };
        let mut st = slot.state.lock();
        let mut flushed = false;
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            if st.latest.as_ref().is_some_and(|r| r.seq == expected_seq) {
                let mut res = st.latest.take().unwrap();
                if let Some(err) = res.error {
                    drop(st);
                    return Err(err);
                }
                if !res.dropped && !res.bytes.is_empty() {
                    out.extend_from_slice(&res.bytes);
                }
                // Return buffer capacity to `out_buf` so steady-state encodes do zero heap allocs.
                res.bytes.clear();
                if res.bytes.capacity() > st.out_buf.capacity() {
                    st.out_buf = res.bytes;
                }
                drop(st);
                return Ok(Encoded {
                    keyframe: res.keyframe,
                    qp: None,
                    crf_avg: 0.0,
                    quantizer: None,
                    luma_error: res.luma_error,
                });
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("VideoToolbox encode timed out".into());
            }
            // If async and still pending after 30 ms, flush up to this PTS once.
            if !flushed && (info_flags & kVTEncodeInfo_Asynchronous) != 0 {
                let wait_slice = Duration::from_millis(30).min(deadline - now);
                let timed_out = slot.ready.wait_for(&mut st, wait_slice).timed_out();
                if timed_out && !st.latest.as_ref().is_some_and(|r| r.seq == expected_seq) {
                    flushed = true;
                    drop(st);
                    unsafe {
                        let _ = VTCompressionSessionCompleteFrames(self.session, pts);
                    }
                    st = slot.state.lock();
                }
            } else {
                let rem = deadline - now;
                let _ = slot.ready.wait_for(&mut st, rem);
            }
        }
    }
}

impl Drop for VtEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = VTCompressionSessionCompleteFrames(self.session, CMTime::invalid());
            VTCompressionSessionInvalidate(self.session);
            CFRelease(self.session.cast());
            // SAFETY: Invalidate waits for any in-flight callback to finish before returning.
            drop(Box::from_raw(self.slot));
        }
    }
}

fn crf_to_vt_quality(crf: f32) -> f32 {
    (1.0 - (crf - 8.0) / 40.0).clamp(0.30, 0.92)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::EncoderPreference;

    fn make_pattern(w: usize, h: usize, frame: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut y = vec![0u8; w * h];
        let (u, v) = (
            vec![128u8; (w / 2) * (h / 2)],
            vec![128u8; (w / 2) * (h / 2)],
        );
        for row in 0..h {
            for x in 0..w {
                let shift = (x + frame * 12) % w;
                let glyph = ((shift / 8) ^ (row / 16)) & 1;
                y[row * w + x] = if glyph == 1 { 32 } else { 228 };
            }
        }
        (y, u, v)
    }

    fn nal_types(annexb: &[u8], codec: VideoCodec) -> Vec<u8> {
        let mut types = Vec::new();
        let mut i = 0;
        while i + 4 < annexb.len() {
            if annexb[i..i + 4] == START_CODE {
                let hdr = annexb[i + 4];
                types.push(match codec {
                    VideoCodec::H264 => hdr & 0x1f,
                    VideoCodec::Hevc => (hdr >> 1) & 0x3f,
                });
                i += 4;
            } else {
                i += 1;
            }
        }
        types
    }

    fn encode_idr_and_delta(codec: VideoCodec) -> (Encoded, Vec<u8>, Encoded, Vec<u8>) {
        let (w, h) = (1280usize, 720usize);
        let cfg = EncoderConfig {
            width: w as u32,
            height: h as u32,
            fps: 60,
            preset: "superfast".into(),
            threads: 1,
            crf: 24.0,
            max_kbps: 8_000,
            codec,
            preference: EncoderPreference::Hardware,
        };
        let mut enc = VtEncoder::new(&cfg).expect("VideoToolbox init");
        assert!(enc.using_hardware(), "expected Apple hardware encoder");
        let mut idr_out = Vec::new();
        let (y0, u0, v0) = make_pattern(w, h, 0);
        let p0 = Planes {
            y: &y0,
            u: &u0,
            v: &v0,
            stride_y: w,
            stride_uv: w / 2,
        };
        let e0 = enc.encode(&p0, 0, true, &mut idr_out).expect("encode IDR");
        let mut delta_out = Vec::new();
        let (y1, u1, v1) = make_pattern(w, h, 1);
        let p1 = Planes {
            y: &y1,
            u: &u1,
            v: &v1,
            stride_y: w,
            stride_uv: w / 2,
        };
        let e1 = enc
            .encode(&p1, 16, false, &mut delta_out)
            .expect("encode delta");
        (e0, idr_out, e1, delta_out)
    }

    #[test]
    fn vt_h264_emits_annexb_sps_pps_idr_and_delta() {
        let (e0, idr_out, e1, delta_out) = encode_idr_and_delta(VideoCodec::H264);
        assert!(e0.keyframe, "first frame must be keyframe");
        let t0 = nal_types(&idr_out, VideoCodec::H264);
        assert!(t0.contains(&7), "H.264 keyframe missing SPS: {t0:?}");
        assert!(t0.contains(&8), "H.264 keyframe missing PPS: {t0:?}");
        assert!(t0.contains(&5), "H.264 keyframe missing IDR: {t0:?}");
        assert!(!e1.keyframe, "second frame should be P-frame");
        let t1 = nal_types(&delta_out, VideoCodec::H264);
        assert!(t1.contains(&1), "H.264 delta missing non-IDR slice: {t1:?}");
    }

    #[test]
    fn vt_hevc_emits_annexb_vps_sps_pps_idr_and_delta() {
        let (e0, idr_out, e1, delta_out) = encode_idr_and_delta(VideoCodec::Hevc);
        assert!(e0.keyframe, "first HEVC frame must be keyframe");
        let t0 = nal_types(&idr_out, VideoCodec::Hevc);
        assert!(t0.contains(&32), "HEVC keyframe missing VPS: {t0:?}");
        assert!(t0.contains(&33), "HEVC keyframe missing SPS: {t0:?}");
        assert!(t0.contains(&34), "HEVC keyframe missing PPS: {t0:?}");
        assert!(
            t0.iter().any(|&n| matches!(n, 19 | 20 | 21)),
            "HEVC keyframe missing IDR/CRA slice: {t0:?}"
        );
        assert!(!e1.keyframe, "second HEVC frame should be delta");
        assert!(!delta_out.is_empty(), "HEVC delta must emit NAL bytes");
    }
}
