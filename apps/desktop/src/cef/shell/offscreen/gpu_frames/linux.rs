//! Linux GPU frames: Chromium (Ozone X11, ANGLE on Vulkan) hands each frame as a dmabuf that is
//! only valid during `OnAcceleratedPaint`, so it is imported into GPUI's wgpu device and copied on
//! the GPU into a `WgpuDynamicTexture` before the call returns (the copy is waited on). The startup
//! probe and its fallback are described in mod.rs (CDXC:Extensions 2026-12-09).

use anyhow::{Context as _, Result, bail};
use cef::{AcceleratedPaintInfo, ColorType};
use gpui::{Bounds, Corners, DevicePixels, Pixels, Window, point, size};
use gpui_wgpu::{DmabufImport, WgpuContext, WgpuDynamicTexture, wgpu};
use std::ffi::{c_int, c_void};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

const UNTESTED: u8 = 0;
/// GBM made a linear buffer before CEF started, and Chromium got the Vulkan switches.
const BUFFER_OK: u8 = 1;
const ENABLED: u8 = 2;
const DISABLED: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(UNTESTED);
/// Frames need no second draw: the dmabuf's write fences are waited on and the GPU copy finished
/// before `OnAcceleratedPaint` returns.
pub(super) const SETTLE: Option<std::time::Duration> = None;
/// The render node the startup buffer was made on.
static RENDER_NODE: OnceLock<PathBuf> = OnceLock::new();

const PROBE_SIZE: u32 = 16;
/// CDXC:Browser 2026-12-09 WHY: on NVIDIA's own driver (checked on an RTX 4060 under a DRI3 Xwayland) every dmabuf Chromium hands from `OnAcceleratedPaint` reads back empty, both imported into Vulkan and mapped on the CPU, with ANGLE on Vulkan, Skia on native Vulkan and ANGLE on GL alike, while the same import of a GBM buffer works; opencode-rune ends up on CPU frames there too. NVK (Mesa) is not this driver and is probed normally. `GHOSTEX_CEF_GPU_FRAMES=force` skips this rule to re-check a newer driver.
const NVIDIA_VENDOR_ID: u32 = 0x10de;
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
    // Chromium's compositor and ANGLE share one Vulkan device (with two, WebGL canvases came out
    // black in opencode-rune). `--disable-software-rasterizer` is left out on purpose: Ghostex's CEF
    // ships SwiftShader, which keeps WebGL working when Chromium refuses the GPU.
    command_line.append_switch_with_value(
        Some(&cef::CefString::from("use-gl")),
        Some(&cef::CefString::from("angle")),
    );
    command_line.append_switch_with_value(
        Some(&cef::CefString::from("use-angle")),
        Some(&cef::CefString::from("vulkan")),
    );
    for feature in ["Vulkan", "VulkanFromANGLE", "DefaultANGLEVulkan"] {
        crate::cef::shell::append_chromium_feature(command_line, "enable-features", feature);
    }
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
    // The NVIDIA rule (`NVIDIA_VENDOR_ID`), decided before Chromium gets its Vulkan switches.
    let kernel_driver = node
        .file_name()
        .and_then(|name| {
            std::fs::read_link(
                PathBuf::from("/sys/class/drm")
                    .join(name)
                    .join("device/driver"),
            )
            .ok()
        })
        .and_then(|driver| {
            driver
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
    if kernel_driver.as_deref() == Some("nvidia") && !super::forced_by_environment() {
        bail!("NVIDIA's driver: Chromium's shared frames come out empty there");
    }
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

/// Imports a 16x16 linear ARGB buffer with a known pattern into GPUI's device and reads it back.
/// All zeros or a different picture means the driver cannot share memory this way.
fn import_probe(context: &WgpuContext) -> Result<()> {
    let adapter = context.adapter.get_info();
    if adapter.vendor == NVIDIA_VENDOR_ID
        && adapter.driver.to_ascii_lowercase().contains("nvidia")
        && !super::forced_by_environment()
    {
        bail!(
            "NVIDIA's driver ({} {}): Chromium's shared frames come out empty there",
            adapter.driver,
            adapter.driver_info
        );
    }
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
    let texture = unsafe { context.import_dmabuf(&import) }?;
    let pixels = context.read_texture(&texture)?;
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

/// Waits (briefly) until whoever writes the dmabuf finished, through its implicit fences: CEF hands
/// no fence of its own. Kernels before 6.0 and drivers without implicit sync have nothing to export,
/// and then Chromium's own flush before the callback is all there is.
fn wait_for_writers(fd: c_int) {
    /// `struct dma_buf_export_sync_file` from linux/dma-buf.h.
    #[repr(C)]
    struct ExportSyncFile {
        flags: u32,
        fd: i32,
    }
    /// `DMA_BUF_IOCTL_EXPORT_SYNC_FILE`: `_IOWR('b', 2, struct dma_buf_export_sync_file)`.
    const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: libc::c_ulong = 0xC008_6202;
    /// `DMA_BUF_SYNC_READ`: the fences a reader waits for.
    const DMA_BUF_SYNC_READ: u32 = 1;
    let mut export = ExportSyncFile {
        flags: DMA_BUF_SYNC_READ,
        fd: -1,
    };
    // SAFETY: a valid dmabuf fd and a struct of the ioctl's layout.
    if unsafe { libc::ioctl(fd, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &mut export) } != 0 || export.fd < 0
    {
        return;
    }
    // SAFETY: the ioctl returned a new fd that this function owns.
    let sync_file = unsafe { OwnedFd::from_raw_fd(export.fd) };
    let mut poll = libc::pollfd {
        fd: sync_file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut poll, 1, 100) };
}

/// One texture per picture: the view, and a `<select>` popup drawn over it.
#[derive(Default)]
struct Target {
    texture: Option<WgpuDynamicTexture>,
    /// The device the texture was made on (`Arc` address), to remake it after device recovery.
    device: usize,
    /// Copied into since the last paint: the window must be told before it samples it.
    dirty: bool,
}

impl Target {
    /// Copies the frame in; returns its size in pixels.
    fn accept(&mut self, info: &AcceleratedPaintInfo, check_visible: bool) -> Result<(u32, u32)> {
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
        let wanted = size(DevicePixels(width), DevicePixels(height));
        if self.device != device
            || self
                .texture
                .as_ref()
                .is_none_or(|texture| texture.size() != wanted)
        {
            self.texture = None;
            self.texture = Some(context.create_dynamic_texture(wanted)?);
            self.device = device;
        }
        let plane = &info.planes[0];
        anyhow::ensure!(plane.fd >= 0, "no dmabuf fd");
        wait_for_writers(plane.fd);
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
        if super::trace() {
            let nonzero = context
                .read_texture(&imported)
                .map(|px| px.iter().filter(|b| **b != 0).count());
            eprintln!(
                "[gpu-frames] frame coded={}x{} visible={}x{} fmt={:?} modifier={:#x} stride={} offset={} planes={} nonzero_bytes={:?} adapter={:?}",
                coded.width,
                coded.height,
                width,
                height,
                format,
                info.modifier,
                plane.stride,
                plane.offset,
                info.plane_count,
                nonzero,
                context.adapter.get_info().name
            );
        }
        if check_visible {
            let pixels = context.read_texture(&imported)?;
            anyhow::ensure!(
                pixels.iter().any(|byte| *byte != 0),
                "Chromium's first GPU frame was empty"
            );
        }
        let texture = self.texture.as_ref().expect("made above");
        // Waited on: CEF gives the buffer back to Chromium's pool when the callback returns.
        texture.copy_from_textures(
            &[(&imported, point(DevicePixels(0), DevicePixels(0)))],
            true,
        )?;
        self.dirty = true;
        Ok((width as u32, height as u32))
    }

    fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
    ) -> Result<bool> {
        let Some(texture) = &self.texture else {
            return Ok(false);
        };
        if std::mem::take(&mut self.dirty) {
            texture.refresh(window)?;
        }
        texture.paint_with_corners(window, bounds, corner_radii)?;
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Frames {
    view: Target,
    popup: Target,
}

impl Frames {
    /// Keeps a frame; returns the view's size in pixels.
    pub(super) fn accept(
        &mut self,
        popup: bool,
        info: &AcceleratedPaintInfo,
        check_visible: bool,
    ) -> Result<(u32, u32)> {
        if popup {
            self.popup.accept(info, false)?;
            self.view
                .texture
                .as_ref()
                .map(|texture| {
                    let size = texture.size();
                    (size.width.0 as u32, size.height.0 as u32)
                })
                .context("a popup before the page's first frame")
        } else {
            self.view.accept(info, check_visible)
        }
    }

    pub(super) fn clear_popup(&mut self) {
        self.popup = Target::default();
    }

    /// Draws the view, then the popup over it.
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        popup_bounds: Option<Bounds<Pixels>>,
    ) -> Result<()> {
        anyhow::ensure!(
            self.view.paint(window, bounds, corner_radii)?,
            "no frame to draw"
        );
        if let Some(popup_bounds) = popup_bounds {
            self.popup.paint(window, popup_bounds, Corners::default())?;
        }
        Ok(())
    }

    /// The view's pixels (BGRA, top row first), for a picture of the page.
    pub(super) fn read_back(&self) -> Option<(u32, u32, Vec<u8>)> {
        let texture = self.view.texture.as_ref()?;
        let size = texture.size();
        let pixels = texture
            .read_back()
            .inspect_err(|error| log::warn!("reading a GPU frame back failed: {error:#}"))
            .ok()?;
        Some((size.width.0 as u32, size.height.0 as u32, pixels))
    }
}
