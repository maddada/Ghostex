//! Linux GPU frames: Chromium (Ozone X11, ANGLE on EGL) hands each frame as a dmabuf that is
//! only valid during `OnAcceleratedPaint`, so each frame is handed to a triple-buffered Vulkan
//! transfer ring (`DmabufRing`) on a dedicated hardware DMA queue synchronized with `SYNC_FILE`
//! fences (or copied synchronously on GPUI's wgpu queue as fallback). The startup probe and its
//! fallback are described in mod.rs (CDXC:Extensions 2026-12-09).

use anyhow::{Context as _, Result, bail};
use cef::{AcceleratedPaintInfo, ColorType};
use gpui::{Bounds, Corners, DevicePixels, Pixels, Window, point, size};
use gpui_wgpu::{DmabufImport, DmabufRing, DmabufSourceKey, WgpuContext, WgpuDynamicTexture, wgpu};
use std::ffi::{c_int, c_void};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::PageInPicture;

const UNTESTED: u8 = 0;
/// GBM made a linear buffer before CEF started, and Chromium got the ANGLE EGL switches.
const BUFFER_OK: u8 = 1;
const ENABLED: u8 = 2;
const DISABLED: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(UNTESTED);
/// True when `--disable-gpu-process-crash-limit` was added to Chromium's command line this run.
static CRASH_LIMIT_DISABLED: AtomicBool = AtomicBool::new(false);
/// Frames need no second draw: each ring slot carries an explicit GPU fence and is promoted before
/// GPUI samples it (and the fallback path finishes its copy before `OnAcceleratedPaint` returns).
pub(super) const SETTLE: Option<std::time::Duration> = None;
/// The render node the startup buffer was made on.
static RENDER_NODE: OnceLock<PathBuf> = OnceLock::new();

const PROBE_SIZE: u32 = 16;
/// DRM_FORMAT_ARGB8888 ('AR24'): BGRA bytes in memory, wgpu's `Bgra8Unorm`.
const GBM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const GBM_BO_USE_RENDERING: u32 = 1 << 2;
const GBM_BO_USE_LINEAR: u32 = 1 << 4;
const GBM_BO_TRANSFER_WRITE: u32 = 1 << 1;
/// DRM_FORMAT_MOD_LINEAR.
const MODIFIER_LINEAR: u64 = 0;

/// Returns whether GPU frames were on until now (so the caller logs the change once).
pub(super) fn disable_for_new_pages() -> bool {
    STATE.swap(DISABLED, Ordering::AcqRel) != DISABLED
}

/// Whether `--disable-gpu-process-crash-limit` was passed to Chromium this run.
pub(super) fn crash_limit_disabled() -> bool {
    CRASH_LIMIT_DISABLED.load(Ordering::Acquire)
}

pub(super) fn append_command_line_switches(command_line: &mut cef::CommandLine) {
    use cef::ImplCommandLine as _;
    if STATE.load(Ordering::Acquire) == UNTESTED {
        let ready = startup_buffer_check();
        if let Err(error) = &ready {
            eprintln!("Ghostex: web pages use CPU frames: {error:#}");
        }
        STATE.store(
            if ready.is_ok() { BUFFER_OK } else { DISABLED },
            Ordering::Release,
        );
    }
    if STATE.load(Ordering::Acquire) != BUFFER_OK {
        return;
    }
    // CDXC:Browser 2026-12-12 WHY: supersedes the 2026-12-09 NVIDIA blocklist and Vulkan switches.
    // On NVIDIA's proprietary driver (RTX 4060, driver 620.73.04 under DRI3 Xwayland), enabling
    // Chromium's `Vulkan` feature puts Skia on `GaneshVulkan` (`SkiaVkOzoneImageRepresentation`),
    // whose exported `OnAcceleratedPaint` dmabufs arrive all zeros, while plain `--use-angle=gl`
    // uses GLX so `OzoneImageBacking::ProduceSkiaGanesh` fails. `--use-gl=angle --use-angle=gl-egl`
    // (CEF #3953 / #4237) keeps Skia (`GaneshGL`) and WebGL on one ANGLE EGL display that exports
    // populated dmabufs on NVIDIA and Mesa (AMD/Intel/NVK) alike, while WebGPU keeps native Vulkan.
    // `--disable-software-rasterizer` is left out on purpose so bundled SwiftShader remains a
    // fallback if Chromium refuses the GPU.
    command_line.append_switch_with_value(
        Some(&cef::CefString::from("use-gl")),
        Some(&cef::CefString::from("angle")),
    );
    command_line.append_switch_with_value(
        Some(&cef::CefString::from("use-angle")),
        Some(&cef::CefString::from("gl-egl")),
    );
    // gpu_loss.rs: Chromium's own answer to repeated crashes ends Ghostex here.
    command_line.append_switch(Some(&cef::CefString::from(
        "disable-gpu-process-crash-limit",
    )));
    CRASH_LIMIT_DISABLED.store(true, Ordering::Release);
}

/// Before CEF starts: an X server with DRI3 (Chromium's Ozone X11 is the only backend whose
/// accelerated paint hands dmabufs, and it opens its GBM device through DRI3) and a GBM that can
/// make a small linear ARGB buffer on the render node.
fn startup_buffer_check() -> Result<()> {
    if super::turned_off_by_environment() {
        bail!("GHOSTEX_CEF_GPU_FRAMES is off");
    }
    if std::env::var_os("DISPLAY").is_none_or(|display| display.is_empty()) {
        bail!("no X server for Chromium's dmabuf frames");
    }
    x_server_has_dri3()?;
    let node = first_render_node().context("no DRM render node")?;
    ProbeBuffer::create(&node)?;
    let _ = RENDER_NODE.set(node);
    Ok(())
}

/// Chromium's X11 GPU process gets its GBM device from the X server's DRI3 extension. Without it
/// (Xvfb, Xvnc, X forwarding) Chromium cannot allocate a single shared buffer, so `OnAcceleratedPaint`
/// never comes and every page would stay blank.
fn x_server_has_dri3() -> Result<()> {
    use x11rb::connection::RequestConnection as _;
    let (connection, _) = x11rb::connect(None).context("connecting to the X server")?;
    let dri3 = connection
        .extension_information("DRI3")
        .context("asking the X server for DRI3")?;
    anyhow::ensure!(
        dri3.is_some(),
        "the X server has no DRI3 (Xvfb or similar), so Chromium cannot share GPU buffers"
    );
    Ok(())
}

fn first_render_node() -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("renderD"))
        })
        .collect();
    nodes.sort();
    nodes.into_iter().next()
}

pub(super) fn available() -> bool {
    match STATE.load(Ordering::Acquire) {
        ENABLED => true,
        BUFFER_OK => {
            // Needs GPUI's device, which exists once a window was opened; until then, CPU frames
            // and no decision yet.
            let Some(context) = WgpuContext::current() else {
                return false;
            };
            let probed = import_probe(&context);
            match &probed {
                Ok(()) => eprintln!(
                    "Ghostex: web pages use GPU frames (dmabuf import into {:?})",
                    context.adapter.get_info().name
                ),
                Err(error) => eprintln!("Ghostex: web pages use CPU frames: {error:#}"),
            }
            STATE.store(
                if probed.is_ok() { ENABLED } else { DISABLED },
                Ordering::Release,
            );
            probed.is_ok()
        }
        _ => false,
    }
}

/// Imports a 16x16 linear ARGB buffer with a known pattern into GPUI's device, copies it through
/// the external-texture path into a dynamic texture, and reads it back. All zeros or a different
/// picture means the driver cannot share memory this way.
fn import_probe(context: &WgpuContext) -> Result<()> {
    if !context.supports_dmabuf_import() {
        bail!("GPUI's GPU device cannot import dmabufs");
    }
    if context.color_texture_format() != wgpu::TextureFormat::Bgra8Unorm {
        bail!("GPUI's dynamic textures are not BGRA");
    }
    let node = context
        .drm_render_node()
        .map(|(_, minor)| PathBuf::from(format!("/dev/dri/renderD{minor}")))
        .or_else(|| RENDER_NODE.get().cloned())
        .context("no DRM render node")?;
    let buffer = ProbeBuffer::create(&node)?;
    let import = DmabufImport {
        fd: buffer.fd.as_fd_borrowed(),
        width: PROBE_SIZE,
        height: PROBE_SIZE,
        format: wgpu::TextureFormat::Bgra8Unorm,
        modifier: buffer.modifier,
        stride: buffer.stride,
        offset: buffer.offset,
    };
    // SAFETY: the buffer is PROBE_SIZE² ARGB8888 with this layout, written and unmapped by the CPU.
    let imported = unsafe { context.import_dmabuf(&import) }?;
    let probe_size = size(
        DevicePixels(PROBE_SIZE as i32),
        DevicePixels(PROBE_SIZE as i32),
    );
    let target = context.create_dynamic_texture(probe_size)?;
    target.copy_from_external_textures(
        &[(&imported, point(DevicePixels(0), DevicePixels(0)))],
        true,
    )?;
    let pixels = target.read_back()?;
    if pixels.iter().all(|byte| *byte == 0) {
        bail!("the imported buffer read back as all zeros");
    }
    if pixels != probe_pattern() {
        bail!("the imported buffer read back a different picture");
    }
    Ok(())
}

/// BGRA, rows top first: a gradient that is never zero.
fn probe_pattern() -> Vec<u8> {
    let mut pixels = Vec::with_capacity((PROBE_SIZE * PROBE_SIZE * 4) as usize);
    for y in 0..PROBE_SIZE {
        for x in 0..PROBE_SIZE {
            pixels.extend_from_slice(&[(x * 16) as u8, (y * 16) as u8, 0x80, 0xff]);
        }
    }
    pixels
}

trait AsFdBorrowed {
    fn as_fd_borrowed(&self) -> BorrowedFd<'_>;
}

impl AsFdBorrowed for OwnedFd {
    fn as_fd_borrowed(&self) -> BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(self)
    }
}

type GbmCreateDevice = unsafe extern "C" fn(c_int) -> *mut c_void;
type GbmDeviceDestroy = unsafe extern "C" fn(*mut c_void);
type GbmBoCreate = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> *mut c_void;
type GbmBoDestroy = unsafe extern "C" fn(*mut c_void);
type GbmBoMap = unsafe extern "C" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut u32,
    *mut *mut c_void,
) -> *mut c_void;
type GbmBoUnmap = unsafe extern "C" fn(*mut c_void, *mut c_void);
type GbmBoGetFd = unsafe extern "C" fn(*mut c_void) -> c_int;
type GbmBoGetStride = unsafe extern "C" fn(*mut c_void) -> u32;
type GbmBoGetOffset = unsafe extern "C" fn(*mut c_void, c_int) -> u32;
type GbmBoGetModifier = unsafe extern "C" fn(*mut c_void) -> u64;

/// A 16x16 linear ARGB8888 buffer made with the system's GBM (loaded at run time, so the app
/// starts without it) and filled with `probe_pattern`.
struct ProbeBuffer {
    fd: OwnedFd,
    stride: u32,
    offset: u64,
    modifier: u64,
}

impl ProbeBuffer {
    fn create(node: &std::path::Path) -> Result<Self> {
        // SAFETY: libgbm's constructors only register its backends.
        let library = unsafe { libloading::Library::new("libgbm.so.1") }.context("loading GBM")?;
        // SAFETY: the signatures match gbm.h.
        unsafe {
            let create_device = *library.get::<GbmCreateDevice>(b"gbm_create_device\0")?;
            let destroy_device = *library.get::<GbmDeviceDestroy>(b"gbm_device_destroy\0")?;
            let bo_create = *library.get::<GbmBoCreate>(b"gbm_bo_create\0")?;
            let bo_destroy = *library.get::<GbmBoDestroy>(b"gbm_bo_destroy\0")?;
            let bo_map = *library.get::<GbmBoMap>(b"gbm_bo_map\0")?;
            let bo_unmap = *library.get::<GbmBoUnmap>(b"gbm_bo_unmap\0")?;
            let bo_get_fd = *library.get::<GbmBoGetFd>(b"gbm_bo_get_fd\0")?;
            let bo_get_stride = *library.get::<GbmBoGetStride>(b"gbm_bo_get_stride\0")?;
            let bo_get_offset = *library.get::<GbmBoGetOffset>(b"gbm_bo_get_offset\0")?;
            let bo_get_modifier = *library.get::<GbmBoGetModifier>(b"gbm_bo_get_modifier\0")?;

            let node_file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(node)
                .with_context(|| format!("opening {}", node.display()))?;
            let device = create_device(node_file.as_raw_fd());
            if device.is_null() {
                bail!("GBM could not open {}", node.display());
            }
            // NVIDIA's GBM refuses LINEAR together with RENDERING, Mesa takes either.
            let bo = [GBM_BO_USE_LINEAR, GBM_BO_USE_LINEAR | GBM_BO_USE_RENDERING]
                .into_iter()
                .map(|flags| bo_create(device, PROBE_SIZE, PROBE_SIZE, GBM_FORMAT_ARGB8888, flags))
                .find(|bo| !bo.is_null())
                .unwrap_or(std::ptr::null_mut());
            if bo.is_null() {
                destroy_device(device);
                bail!("GBM could not make a linear ARGB buffer");
            }
            let result = (|| -> Result<Self> {
                let mut map_stride = 0u32;
                let mut map_data = std::ptr::null_mut();
                let mapped = bo_map(
                    bo,
                    0,
                    0,
                    PROBE_SIZE,
                    PROBE_SIZE,
                    GBM_BO_TRANSFER_WRITE,
                    &mut map_stride,
                    &mut map_data,
                );
                if mapped.is_null() {
                    bail!("GBM could not map the buffer");
                }
                let pattern = probe_pattern();
                let row = (PROBE_SIZE * 4) as usize;
                for y in 0..PROBE_SIZE as usize {
                    std::ptr::copy_nonoverlapping(
                        pattern[y * row..].as_ptr(),
                        mapped.cast::<u8>().add(y * map_stride as usize),
                        row,
                    );
                }
                bo_unmap(bo, map_data);
                let modifier = bo_get_modifier(bo);
                // DRM_FORMAT_MOD_INVALID means an implicit layout, which Vulkan cannot be told.
                if modifier != MODIFIER_LINEAR {
                    bail!("GBM's buffer is not linear (modifier {modifier:#x})");
                }
                let fd = bo_get_fd(bo);
                if fd < 0 {
                    bail!("GBM could not export the buffer");
                }
                Ok(Self {
                    fd: OwnedFd::from_raw_fd(fd),
                    stride: bo_get_stride(bo),
                    offset: bo_get_offset(bo, 0) as u64,
                    modifier,
                })
            })();
            // The exported fd keeps the memory alive on its own.
            bo_destroy(bo);
            destroy_device(device);
            drop(node_file);
            result
        }
    }
}

/// `struct dma_buf_export_sync_file` / `struct dma_buf_import_sync_file` from linux/dma-buf.h.
#[repr(C)]
struct DmaBufSyncFile {
    flags: u32,
    fd: i32,
}

/// `DMA_BUF_IOCTL_EXPORT_SYNC_FILE`: `_IOWR('b', 2, struct dma_buf_export_sync_file)`.
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: libc::c_ulong = 0xC008_6202;
/// `DMA_BUF_IOCTL_IMPORT_SYNC_FILE`: `_IOW('b', 3, struct dma_buf_import_sync_file)`.
const DMA_BUF_IOCTL_IMPORT_SYNC_FILE: libc::c_ulong = 0x4008_6203;
/// `DMA_BUF_SYNC_READ`: wait for writers on export, attach a reader fence on import.
const DMA_BUF_SYNC_READ: u32 = 1;

/// Exports the dmabuf's current writer fences as a `sync_file` fd (Linux 6.0+).
fn export_read_sync_file(dmabuf_fd: c_int) -> Option<OwnedFd> {
    let mut export = DmaBufSyncFile {
        flags: DMA_BUF_SYNC_READ,
        fd: -1,
    };
    // SAFETY: a valid dmabuf fd and a struct matching `dma_buf_export_sync_file`.
    if unsafe { libc::ioctl(dmabuf_fd, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &mut export) } != 0
        || export.fd < 0
    {
        return None;
    }
    // SAFETY: the ioctl returned a new fd owned by this caller.
    Some(unsafe { OwnedFd::from_raw_fd(export.fd) })
}

/// Attaches a GPU reader completion `sync_file` fd back to `dmabuf_fd` so the producer waits on
/// the GPU before reusing the buffer without stalling the CPU (Linux 6.0+).
fn import_read_sync_file(dmabuf_fd: c_int, sync_file: &OwnedFd) -> bool {
    let import = DmaBufSyncFile {
        flags: DMA_BUF_SYNC_READ,
        fd: sync_file.as_raw_fd(),
    };
    // SAFETY: valid dmabuf and sync_file fds and a struct matching `dma_buf_import_sync_file`.
    unsafe { libc::ioctl(dmabuf_fd, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &import) == 0 }
}

/// Waits (briefly) until whoever writes the dmabuf finished, through its implicit fences: CEF hands
/// no fence of its own. Kernels before 6.0 and drivers without implicit sync have nothing to export,
/// and then Chromium's own flush before the callback is all there is.
fn wait_for_writers(fd: c_int) {
    let Some(sync_file) = export_read_sync_file(fd) else {
        return;
    };
    let mut poll = libc::pollfd {
        fd: sync_file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut poll, 1, 100) };
}

/// Maximum number of pooled Chromium dmabuf imports cached per page target on the fallback path.
const MAX_CACHED_IMPORTS: usize = 6;

/// Set once creating a dedicated-queue `DmabufRing` fails so later targets skip retrying it.
static ASYNC_RING_DISABLED: AtomicBool = AtomicBool::new(false);

/// GPU resources detached from a `Target` while holding `PageTextures::frames`, to be dropped
/// after releasing the lock. Dropping a `DmabufRing` synchronously detaches its GPUI handles and
/// hands blocking Vulkan fence waits / `vkDestroy*` teardown to the background worker thread in
/// `gpui_wgpu`.
#[derive(Default)]
pub(super) struct Retired {
    _rings: Vec<DmabufRing>,
    _textures: Vec<WgpuDynamicTexture>,
    _imports: Vec<wgpu::Texture>,
}

/// One texture target: either the dedicated-queue triple-buffered `DmabufRing` (zero CPU wait
/// inside `OnAcceleratedPaint`) or the fallback single `WgpuDynamicTexture` on GPUI's queue.
#[derive(Default)]
struct Target {
    ring: Option<DmabufRing>,
    texture: Option<WgpuDynamicTexture>,
    /// The device the target was made on (`Arc` address), to remake it after device recovery.
    device: usize,
    /// Last coded buffer size imported into `import_cache`, cleared on resize.
    coded_size: (u32, u32),
    /// LRU cache of imported Chromium pool dmabufs for the fallback path (newest at the back).
    import_cache: Vec<(DmabufSourceKey, wgpu::Texture)>,
    /// Copied into since the last paint on the fallback path.
    dirty: bool,
}

impl Target {
    fn clear_into(&mut self, retired: &mut Retired) {
        if let Some(ring) = self.ring.take() {
            retired._rings.push(ring);
        }
        if let Some(texture) = self.texture.take() {
            retired._textures.push(texture);
        }
        retired
            ._imports
            .extend(self.import_cache.drain(..).map(|(_, tex)| tex));
        self.device = 0;
        self.coded_size = (0, 0);
        self.dirty = false;
    }

    fn size(&self) -> Option<(u32, u32)> {
        if let Some(ring) = &self.ring {
            Some(ring.size())
        } else {
            self.texture.as_ref().map(|texture| {
                let size = texture.size();
                (size.width.0 as u32, size.height.0 as u32)
            })
        }
    }

    /// Copies the frame in; returns its size in pixels.
    fn accept(
        &mut self,
        info: &AcceleratedPaintInfo,
        check_visible: bool,
        retired: &mut Retired,
    ) -> Result<(u32, u32)> {
        anyhow::ensure!(
            info.plane_count == 1,
            "{} dmabuf planes (one expected)",
            info.plane_count
        );
        let format = if info.format == ColorType::BGRA_8888 {
            wgpu::TextureFormat::Bgra8Unorm
        } else if info.format == ColorType::RGBA_8888 {
            wgpu::TextureFormat::Rgba8Unorm
        } else {
            bail!("unsupported frame format");
        };
        let coded = &info.extra.coded_size;
        let visible = &info.extra.visible_rect;
        anyhow::ensure!(coded.width > 0 && coded.height > 0, "empty frame");
        let (width, height) = if visible.width > 0 && visible.height > 0 {
            (visible.width, visible.height)
        } else {
            (coded.width, coded.height)
        };
        let context = WgpuContext::current().context("GPUI has no GPU device")?;
        let device = std::sync::Arc::as_ptr(&context.device) as usize;
        let wanted = (width as u32, height as u32);
        let plane = &info.planes[0];
        anyhow::ensure!(plane.fd >= 0, "no dmabuf fd");

        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let cache_key =
            (unsafe { libc::fstat(plane.fd, &mut st) } == 0).then_some(DmabufSourceKey {
                dev: st.st_dev as u64,
                ino: st.st_ino as u64,
                width: coded.width as u32,
                height: coded.height as u32,
                format,
                modifier: info.modifier,
                stride: plane.stride,
                offset: plane.offset,
            });

        let trace = super::trace();
        let t0 = trace.then(std::time::Instant::now);

        // Prefer the dedicated Vulkan transfer-queue triple-buffered ring (off GPUI's graphics
        // queue, zero CPU wait via SYNC_FILE). Fall back cleanly to GPUI's own queue if a driver
        // cannot open the secondary transfer device.
        if !ASYNC_RING_DISABLED.load(Ordering::Acquire) {
            let needs_ring = self.device != device
                || self
                    .ring
                    .as_ref()
                    .is_none_or(|ring| ring.size() != wanted || ring.format() != format);
            if needs_ring {
                if let Some(old_ring) = self.ring.take() {
                    retired._rings.push(old_ring);
                }
                if let Some(old_texture) = self.texture.take() {
                    retired._textures.push(old_texture);
                }
                retired
                    ._imports
                    .extend(self.import_cache.drain(..).map(|(_, tex)| tex));
                match context.create_dmabuf_ring(wanted.0, wanted.1, format) {
                    Ok(ring) => {
                        self.ring = Some(ring);
                        self.device = device;
                    }
                    Err(error) => {
                        if !ASYNC_RING_DISABLED.swap(true, Ordering::AcqRel) {
                            log::info!(
                                "dmabuf async transfer ring unavailable, falling back to GPUI queue: {error:#}"
                            );
                        }
                    }
                }
            }
        }

        if let Some(ring) = self.ring.as_mut() {
            let coded_size = (coded.width as u32, coded.height as u32);
            if self.coded_size != coded_size {
                ring.clear_source_cache();
                self.coded_size = coded_size;
            }
            let wait_sync_fd = if ring.supports_sync_file_import() {
                export_read_sync_file(plane.fd)
            } else {
                wait_for_writers(plane.fd);
                None
            };
            let t1 = trace.then(std::time::Instant::now);
            let import = DmabufImport {
                // SAFETY: CEF keeps the fd open for the whole callback; the ring duplicates it on miss.
                fd: unsafe { BorrowedFd::borrow_raw(plane.fd) },
                width: coded.width as u32,
                height: coded.height as u32,
                format,
                modifier: info.modifier,
                stride: plane.stride,
                offset: plane.offset,
            };
            // SAFETY: CEF describes the buffer it hands; writer sync is attached via `wait_sync_fd`
            // (or waited on above).
            let (cache_hit, signal_sync_fd) =
                unsafe { ring.copy_from_dmabuf(cache_key, &import, wait_sync_fd) }?;
            let synced_async = signal_sync_fd
                .as_ref()
                .is_some_and(|fd| import_read_sync_file(plane.fd, fd));
            if !synced_async {
                ring.wait_pending_copy()?;
            }
            if let (Some(t0), Some(t1)) = (t0, t1) {
                let t2 = std::time::Instant::now();
                eprintln!(
                    "[gpu-frames] ring hit={cache_hit} async_sync={synced_async} ino={} coded={}x{} visible={}x{} fmt={:?} modifier={:#x} prep_us={} submit_us={} total_us={} adapter={:?}",
                    cache_key.map_or(0, |k| k.ino),
                    coded.width,
                    coded.height,
                    width,
                    height,
                    format,
                    info.modifier,
                    t1.duration_since(t0).as_micros(),
                    t2.duration_since(t1).as_micros(),
                    t2.duration_since(t0).as_micros(),
                    context.adapter.get_info().name
                );
            }
            if check_visible {
                let pixels = ring.read_back()?;
                anyhow::ensure!(
                    pixels.iter().any(|byte| *byte != 0),
                    "Chromium's first GPU frame was empty"
                );
            }
            return Ok(wanted);
        }

        // Fallback path: copy into a WgpuDynamicTexture on GPUI's graphics queue.
        let wanted_size = size(DevicePixels(width), DevicePixels(height));
        if self.device != device
            || self
                .texture
                .as_ref()
                .is_none_or(|texture| texture.size() != wanted_size)
        {
            retired
                ._imports
                .extend(self.import_cache.drain(..).map(|(_, tex)| tex));
            if let Some(old_texture) = self.texture.take() {
                retired._textures.push(old_texture);
            }
            self.texture = Some(context.create_dynamic_texture(wanted_size)?);
            self.device = device;
        }
        let coded_size = (coded.width as u32, coded.height as u32);
        if self.coded_size != coded_size {
            retired
                ._imports
                .extend(self.import_cache.drain(..).map(|(_, tex)| tex));
            self.coded_size = coded_size;
        }
        wait_for_writers(plane.fd);
        let t1 = trace.then(std::time::Instant::now);
        let (cache_hit, uncached_texture) = if let Some(key) = cache_key {
            if let Some(pos) = self.import_cache.iter().position(|(k, _)| *k == key) {
                let entry = self.import_cache.remove(pos);
                self.import_cache.push(entry);
                (true, None)
            } else {
                let import = DmabufImport {
                    // SAFETY: CEF keeps the fd open for the whole callback; the import duplicates it.
                    fd: unsafe { BorrowedFd::borrow_raw(plane.fd) },
                    width: coded.width as u32,
                    height: coded.height as u32,
                    format,
                    modifier: info.modifier,
                    stride: plane.stride,
                    offset: plane.offset,
                };
                // SAFETY: CEF describes the buffer it hands; Chromium finished drawing before the call.
                let imported = unsafe { context.import_dmabuf(&import) }?;
                if self.import_cache.len() >= MAX_CACHED_IMPORTS {
                    let (_, evicted) = self.import_cache.remove(0);
                    retired._imports.push(evicted);
                }
                self.import_cache.push((key, imported));
                (false, None)
            }
        } else {
            let import = DmabufImport {
                // SAFETY: CEF keeps the fd open for the whole callback; the import duplicates it.
                fd: unsafe { BorrowedFd::borrow_raw(plane.fd) },
                width: coded.width as u32,
                height: coded.height as u32,
                format,
                modifier: info.modifier,
                stride: plane.stride,
                offset: plane.offset,
            };
            // SAFETY: CEF describes the buffer it hands; Chromium finished drawing before the call.
            (false, Some(unsafe { context.import_dmabuf(&import) }?))
        };
        let imported_ref: &wgpu::Texture = if let Some(tex) = uncached_texture.as_ref() {
            tex
        } else {
            &self.import_cache.last().expect("inserted above").1
        };
        let t2 = trace.then(std::time::Instant::now);
        let texture = self.texture.as_ref().expect("made above");
        // Waited on: CEF gives the buffer back to Chromium's pool when the callback returns.
        texture.copy_from_external_textures(
            &[(imported_ref, point(DevicePixels(0), DevicePixels(0)))],
            true,
        )?;
        let t3 = trace.then(std::time::Instant::now);
        if let Some(tex) = uncached_texture {
            retired._imports.push(tex);
        }
        if let (Some(t0), Some(t1), Some(t2), Some(t3)) = (t0, t1, t2, t3) {
            let t4 = std::time::Instant::now();
            eprintln!(
                "[gpu-frames] frame hit={cache_hit} ino={} coded={}x{} visible={}x{} content={}x{}+{}+{} source={}x{} fmt={:?} modifier={:#x} stride={} offset={} wait_us={} import_us={} copy_us={} drop_us={} total_us={} adapter={:?}",
                cache_key.map_or(0, |k| k.ino),
                coded.width,
                coded.height,
                width,
                height,
                info.extra.content_rect.width,
                info.extra.content_rect.height,
                info.extra.content_rect.x,
                info.extra.content_rect.y,
                info.extra.source_size.width,
                info.extra.source_size.height,
                format,
                info.modifier,
                plane.stride,
                plane.offset,
                t1.duration_since(t0).as_micros(),
                t2.duration_since(t1).as_micros(),
                t3.duration_since(t2).as_micros(),
                t4.duration_since(t3).as_micros(),
                t4.duration_since(t0).as_micros(),
                context.adapter.get_info().name
            );
        }
        if check_visible {
            let pixels = texture.read_back()?;
            anyhow::ensure!(
                pixels.iter().any(|byte| *byte != 0),
                "Chromium's first GPU frame was empty"
            );
        }
        self.dirty = true;
        Ok(wanted)
    }

    fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
    ) -> Result<bool> {
        if let Some(ring) = self.ring.as_mut() {
            return ring.paint(window, bounds, corner_radii);
        }
        let Some(texture) = &self.texture else {
            return Ok(false);
        };
        if std::mem::take(&mut self.dirty) {
            texture.refresh(window)?;
        }
        texture.paint_with_corners(window, bounds, corner_radii)?;
        Ok(true)
    }

    fn read_back(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        if let Some(ring) = self.ring.as_mut() {
            let (width, height) = ring.size();
            let pixels = ring
                .read_back()
                .inspect_err(|error| log::warn!("reading a GPU frame back failed: {error:#}"))
                .ok()?;
            return Some((width, height, pixels));
        }
        let texture = self.texture.as_ref()?;
        let size = texture.size();
        let pixels = texture
            .read_back()
            .inspect_err(|error| log::warn!("reading a GPU frame back failed: {error:#}"))
            .ok()?;
        Some((size.width.0 as u32, size.height.0 as u32, pixels))
    }
}

#[derive(Default)]
pub(super) struct Frames {
    view: Target,
    /// Set when the page does not fill the view's picture at its own size.
    squeezed: Option<PageInPicture>,
    popup: Target,
}

impl Frames {
    /// Keeps a frame; returns the view's size in pixels and any retired GPU resources to drop
    /// outside the `frames` lock.
    pub(super) fn accept(
        &mut self,
        popup: bool,
        info: &AcceleratedPaintInfo,
        check_visible: bool,
    ) -> (Result<(u32, u32)>, Retired) {
        let mut retired = Retired::default();
        let result = if popup {
            self.popup.accept(info, false, &mut retired).and_then(|_| {
                self.view
                    .size()
                    .context("a popup before the page's first frame")
            })
        } else {
            self.squeezed = PageInPicture::of(info);
            self.view.accept(info, check_visible, &mut retired)
        };
        let result = result.map(|size| self.squeezed.map_or(size, |squeezed| squeezed.page));
        (result, retired)
    }

    pub(super) fn clear_popup(&mut self) -> Retired {
        let mut retired = Retired::default();
        self.popup.clear_into(&mut retired);
        retired
    }

    /// Draws the view, then the popup over it.
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        popup_bounds: Option<Bounds<Pixels>>,
    ) -> Result<()> {
        let (view_bounds, view_corners) = match self.squeezed.zip(self.view.size()) {
            Some((squeezed, picture)) => {
                (squeezed.picture_bounds(bounds, picture), Corners::default())
            }
            None => (bounds, corner_radii),
        };
        // The bars around a squeezed page stay outside.
        let painted = window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            self.view.paint(window, view_bounds, view_corners)
        })?;
        anyhow::ensure!(painted, "no frame to draw");
        if let Some(popup_bounds) = popup_bounds {
            self.popup.paint(window, popup_bounds, Corners::default())?;
        }
        Ok(())
    }

    /// The view's pixels (BGRA, top row first), for a picture of the page.
    pub(super) fn read_back(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.view.read_back()
    }
}
