//! Minimal runtime `dlopen("libpipewire-0.3.so.0")` bindings for GNOME/KDE ScreenCast portal
//! video capture. Loading PipeWire at runtime keeps `ghostex-screen` runnable on minimal Linux
//! systems (e.g., X11 or wlroots without PipeWire installed).

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;

pub enum pw_main_loop {}
pub enum pw_loop {}
pub enum pw_context {}
pub enum pw_core {}
pub enum pw_stream {}
pub enum pw_properties {}

pub const PW_VERSION_STREAM_EVENTS: u32 = 2;
pub const PW_DIRECTION_INPUT: u32 = 0;

pub const PW_STREAM_FLAG_AUTOCONNECT: u32 = 1 << 0;
pub const PW_STREAM_FLAG_MAP_BUFFERS: u32 = 1 << 2;

pub const SPA_TYPE_OBJECT_FORMAT: u32 = 0x40003;
pub const SPA_PARAM_ENUM_FORMAT: u32 = 3;
pub const SPA_PARAM_FORMAT: u32 = 4;

pub const SPA_FORMAT_MEDIA_TYPE: u32 = 1;
pub const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 2;
pub const SPA_FORMAT_VIDEO_FORMAT: u32 = 0x20001;
pub const SPA_FORMAT_VIDEO_SIZE: u32 = 0x20003;

pub const SPA_MEDIA_TYPE_VIDEO: u32 = 2;
pub const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;

pub const SPA_VIDEO_FORMAT_RGBX: u32 = 7;
pub const SPA_VIDEO_FORMAT_BGRX: u32 = 8;
pub const SPA_VIDEO_FORMAT_RGBA: u32 = 11;
pub const SPA_VIDEO_FORMAT_BGRA: u32 = 12;

pub const SPA_TYPE_NONE: u32 = 1;
pub const SPA_TYPE_ID: u32 = 3;
pub const SPA_TYPE_INT: u32 = 4;
pub const SPA_TYPE_RECTANGLE: u32 = 10;
pub const SPA_TYPE_OBJECT: u32 = 15;
pub const SPA_TYPE_CHOICE: u32 = 19;

pub const SPA_CHOICE_ENUM: u32 = 3;

pub const SPA_DATA_MEMPTR: u32 = 1;
pub const SPA_DATA_MEMFD: u32 = 2;
pub const SPA_DATA_DMABUF: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct spa_hook {
    pub link: [*mut c_void; 2],
    pub cb_funcs: *const c_void,
    pub cb_data: *mut c_void,
    pub removed: Option<unsafe extern "C" fn(*mut spa_hook)>,
    pub priv_: *mut c_void,
}

impl Default for spa_hook {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
pub struct spa_pod {
    pub size: u32,
    pub type_: u32,
}

#[repr(C)]
pub struct spa_chunk {
    pub offset: u32,
    pub size: u32,
    pub stride: i32,
    pub flags: i32,
}

#[repr(C)]
pub struct spa_data {
    pub type_: u32,
    pub flags: u32,
    pub fd: i64,
    pub mapoffset: u32,
    pub maxsize: u32,
    pub data: *mut c_void,
    pub chunk: *mut spa_chunk,
}

#[repr(C)]
pub struct spa_meta {
    pub type_: u32,
    pub size: u32,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct spa_buffer {
    pub n_metas: u32,
    pub n_datas: u32,
    pub metas: *mut spa_meta,
    pub datas: *mut spa_data,
}

#[repr(C)]
pub struct pw_buffer {
    pub buffer: *mut spa_buffer,
    pub user_data: *mut c_void,
    pub size: u64,
    pub requested: u64,
    pub time: u64,
}

#[repr(C)]
pub struct pw_stream_events {
    pub version: u32,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    pub state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    pub control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    pub io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
    pub param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const spa_pod)>,
    pub add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut pw_buffer)>,
    pub remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut pw_buffer)>,
    pub process: Option<unsafe extern "C" fn(*mut c_void)>,
    pub drained: Option<unsafe extern "C" fn(*mut c_void)>,
    pub command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    pub trigger_done: Option<unsafe extern "C" fn(*mut c_void)>,
}

impl Default for pw_stream_events {
    fn default() -> Self {
        Self {
            version: PW_VERSION_STREAM_EVENTS,
            destroy: None,
            state_changed: None,
            control_info: None,
            io_changed: None,
            param_changed: None,
            add_buffer: None,
            remove_buffer: None,
            process: None,
            drained: None,
            command: None,
            trigger_done: None,
        }
    }
}

pub struct PipeWireLib {
    _handle: *mut c_void,
    pub pw_init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char),
    pub pw_main_loop_new: unsafe extern "C" fn(*const c_void) -> *mut pw_main_loop,
    pub pw_main_loop_get_loop: unsafe extern "C" fn(*mut pw_main_loop) -> *mut pw_loop,
    pub pw_main_loop_run: unsafe extern "C" fn(*mut pw_main_loop) -> c_int,
    pub pw_main_loop_quit: unsafe extern "C" fn(*mut pw_main_loop) -> c_int,
    pub pw_main_loop_destroy: unsafe extern "C" fn(*mut pw_main_loop),
    pub pw_context_new:
        unsafe extern "C" fn(*mut pw_loop, *mut pw_properties, usize) -> *mut pw_context,
    pub pw_context_connect_fd:
        unsafe extern "C" fn(*mut pw_context, c_int, *mut pw_properties, usize) -> *mut pw_core,
    pub pw_core_disconnect: unsafe extern "C" fn(*mut pw_core) -> c_int,
    pub pw_context_destroy: unsafe extern "C" fn(*mut pw_context),
    pub pw_properties_new: unsafe extern "C" fn(*const c_char, ...) -> *mut pw_properties,
    pub pw_stream_new:
        unsafe extern "C" fn(*mut pw_core, *const c_char, *mut pw_properties) -> *mut pw_stream,
    pub pw_stream_add_listener:
        unsafe extern "C" fn(*mut pw_stream, *mut spa_hook, *const pw_stream_events, *mut c_void),
    pub pw_stream_connect: unsafe extern "C" fn(
        *mut pw_stream,
        u32,
        u32,
        u32,
        *mut *const spa_pod,
        u32,
    ) -> c_int,
    pub pw_stream_dequeue_buffer: unsafe extern "C" fn(*mut pw_stream) -> *mut pw_buffer,
    pub pw_stream_queue_buffer: unsafe extern "C" fn(*mut pw_stream, *mut pw_buffer) -> c_int,
    pub pw_stream_destroy: unsafe extern "C" fn(*mut pw_stream),
}

unsafe impl Send for PipeWireLib {}
unsafe impl Sync for PipeWireLib {}

unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Result<T, String> {
    let p = libc::dlsym(handle, name.as_ptr());
    if p.is_null() {
        return Err(format!("missing PipeWire symbol {}", name.to_string_lossy()));
    }
    Ok(std::mem::transmute_copy(&p))
}

impl PipeWireLib {
    pub fn load() -> Result<Self, String> {
        unsafe {
            let handle = libc::dlopen(c"libpipewire-0.3.so.0".as_ptr(), libc::RTLD_LAZY);
            if handle.is_null() {
                let err = libc::dlerror();
                let msg = if err.is_null() {
                    "unknown error".into()
                } else {
                    CStr::from_ptr(err).to_string_lossy().into_owned()
                };
                return Err(format!("could not load libpipewire-0.3.so.0: {msg}"));
            }
            Ok(Self {
                _handle: handle,
                pw_init: load_sym(handle, c"pw_init")?,
                pw_main_loop_new: load_sym(handle, c"pw_main_loop_new")?,
                pw_main_loop_get_loop: load_sym(handle, c"pw_main_loop_get_loop")?,
                pw_main_loop_run: load_sym(handle, c"pw_main_loop_run")?,
                pw_main_loop_quit: load_sym(handle, c"pw_main_loop_quit")?,
                pw_main_loop_destroy: load_sym(handle, c"pw_main_loop_destroy")?,
                pw_context_new: load_sym(handle, c"pw_context_new")?,
                pw_context_connect_fd: load_sym(handle, c"pw_context_connect_fd")?,
                pw_core_disconnect: load_sym(handle, c"pw_core_disconnect")?,
                pw_context_destroy: load_sym(handle, c"pw_context_destroy")?,
                pw_properties_new: load_sym(handle, c"pw_properties_new")?,
                pw_stream_new: load_sym(handle, c"pw_stream_new")?,
                pw_stream_add_listener: load_sym(handle, c"pw_stream_add_listener")?,
                pw_stream_connect: load_sym(handle, c"pw_stream_connect")?,
                pw_stream_dequeue_buffer: load_sym(handle, c"pw_stream_dequeue_buffer")?,
                pw_stream_queue_buffer: load_sym(handle, c"pw_stream_queue_buffer")?,
                pw_stream_destroy: load_sym(handle, c"pw_stream_destroy")?,
            })
        }
    }
}

/// Builds a SPA `EnumFormat` pod requesting raw video in BGRx / BGRA / RGBx / RGBA.
pub fn build_raw_video_format_pod() -> Vec<u32> {
    // Helper to build 8-byte aligned SPA pods directly as u32 words.
    // Object header: size (filled later), SPA_TYPE_OBJECT, SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_ENUM_FORMAT
    let mut pod: Vec<u32> = Vec::with_capacity(64);
    pod.push(0); // byte size placeholder (size of body after 8-byte header)
    pod.push(SPA_TYPE_OBJECT);
    pod.push(SPA_TYPE_OBJECT_FORMAT);
    pod.push(SPA_PARAM_ENUM_FORMAT);

    // Property 1: mediaType = video (Id)
    // prop: key (u32), flags (u32), pod(size=4, type=SPA_TYPE_ID), value (u32), pad (u32)
    pod.extend_from_slice(&[
        SPA_FORMAT_MEDIA_TYPE,
        0,
        4,
        SPA_TYPE_ID,
        SPA_MEDIA_TYPE_VIDEO,
        0,
    ]);

    // Property 2: mediaSubtype = raw (Id)
    pod.extend_from_slice(&[
        SPA_FORMAT_MEDIA_SUBTYPE,
        0,
        4,
        SPA_TYPE_ID,
        SPA_MEDIA_SUBTYPE_RAW,
        0,
    ]);

    // Property 3: video.format = Choice(Enum, Id, default=BGRX, BGRX, BGRA, RGBX, RGBA)
    // Choice pod: size = 8 (choice header) + 8 (child pod header) + 5*4 = 36 bytes -> padded to 40
    // Choice body: type=SPA_CHOICE_ENUM, flags=0, child.size=4, child.type=SPA_TYPE_ID, 5 values, pad
    let choice_body_bytes = 8 + 8 + 5 * 4;
    pod.extend_from_slice(&[
        SPA_FORMAT_VIDEO_FORMAT,
        0,
        choice_body_bytes,
        SPA_TYPE_CHOICE,
        SPA_CHOICE_ENUM,
        0,
        4,
        SPA_TYPE_ID,
        SPA_VIDEO_FORMAT_BGRX,
        SPA_VIDEO_FORMAT_BGRX,
        SPA_VIDEO_FORMAT_BGRA,
        SPA_VIDEO_FORMAT_RGBX,
        SPA_VIDEO_FORMAT_RGBA,
        0, // pad to 8-byte boundary
    ]);

    let body_bytes = ((pod.len() - 2) * 4) as u32;
    pod[0] = body_bytes;
    pod
}

/// Extracts `(spa_video_format, width, height)` from a `SPA_PARAM_FORMAT` pod delivered on
/// `param_changed`.
pub unsafe fn parse_video_format_pod(pod: *const spa_pod) -> Option<(u32, u32, u32)> {
    if pod.is_null() {
        return None;
    }
    let header = &*pod;
    if header.type_ != SPA_TYPE_OBJECT || header.size < 8 {
        return None;
    }
    let base = pod as *const u8;
    let total = 8 + header.size as usize;
    let obj_type = *(base.add(8) as *const u32);
    if obj_type != SPA_TYPE_OBJECT_FORMAT {
        return None;
    }
    let mut format = SPA_VIDEO_FORMAT_BGRX;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut off = 16usize; // 8 (pod header) + 8 (object body: type + id)
    while off + 16 <= total {
        let key = *(base.add(off) as *const u32);
        let val_size = *(base.add(off + 8) as *const u32) as usize;
        let mut val_type = *(base.add(off + 12) as *const u32);
        let mut val_ptr = base.add(off + 16);
        if off + 16 + val_size > total {
            break;
        }
        let step = (16 + val_size + 7) & !7;
        // A negotiated value keeps the Choice it was picked from (choice type, flags, then the
        // value's own size and type), with the picked value first.
        let mut val_size = val_size;
        if val_type == SPA_TYPE_CHOICE && val_size >= 16 {
            let picked_size = *(val_ptr.add(8) as *const u32) as usize;
            val_type = *(val_ptr.add(12) as *const u32);
            val_ptr = val_ptr.add(16);
            val_size = picked_size.min(val_size - 16);
        }
        if key == SPA_FORMAT_VIDEO_FORMAT && val_type == SPA_TYPE_ID && val_size >= 4 {
            format = *(val_ptr as *const u32);
        } else if key == SPA_FORMAT_VIDEO_SIZE && val_type == SPA_TYPE_RECTANGLE && val_size >= 8 {
            width = *(val_ptr as *const u32);
            height = *(val_ptr.add(4) as *const u32);
        }
        off += step;
    }
    if width > 0 && height > 0 {
        Some((format, width, height))
    } else {
        None
    }
}

pub fn c_str_opt(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

pub fn null_c_ptr() -> *const c_char {
    ptr::null()
}
