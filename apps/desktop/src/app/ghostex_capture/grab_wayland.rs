//! Reading the screen of a Wayland desktop.
//!
//! CDXC:GhostexCapture 2026-12-24 WHY: Ghostex runs as an X11 app there, and X11's own `GetImage`
//! (`grab.rs`) sees only other X11 apps: everything else comes back black. Hyprland, Sway and the
//! other wlroots-like desktops answer `wlr-screencopy`; GNOME and KDE only the screenshot portal,
//! which asks the user once.

use std::os::fd::{AsFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::fs::FileExt as _;

use image::{RgbaImage, imageops};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::ConnectionExt as _;

/// A monitor as X11 places it: its name is the Wayland output's too.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Monitor {
    pub(crate) name: String,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// The monitors in X11's pixels.
pub(crate) fn monitors() -> Vec<Monitor> {
    static CONNECTION: std::sync::OnceLock<
        Option<(x11rb::rust_connection::RustConnection, usize)>,
    > = std::sync::OnceLock::new();
    fn read() -> Option<Vec<Monitor>> {
        let (connection, screen) = CONNECTION
            .get_or_init(|| x11rb::connect(None).ok())
            .as_ref()?;
        let root = connection.setup().roots.get(*screen)?.root;
        let reply = connection
            .randr_get_monitors(root, true)
            .ok()?
            .reply()
            .ok()?;
        let mut monitors = Vec::new();
        for monitor in reply.monitors {
            let name = connection
                .get_atom_name(monitor.name)
                .ok()?
                .reply()
                .ok()?
                .name;
            monitors.push(Monitor {
                name: String::from_utf8_lossy(&name).into_owned(),
                x: i32::from(monitor.x),
                y: i32::from(monitor.y),
                width: u32::from(monitor.width),
                height: u32::from(monitor.height),
            });
        }
        Some(monitors)
    }
    read().unwrap_or_default()
}

/// The part of the desktop at `x`, `y` in X11's pixels.
pub(super) fn grab_device(x: i32, y: i32, width: u32, height: u32) -> Option<RgbaImage> {
    let mut picture = RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
    let wanted: Vec<Monitor> = monitors()
        .into_iter()
        .filter(|monitor| {
            monitor.x < x + width as i32
                && monitor.y < y + height as i32
                && monitor.x + monitor.width as i32 > x
                && monitor.y + monitor.height as i32 > y
        })
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let names: Vec<&str> = wanted.iter().map(|monitor| monitor.name.as_str()).collect();
    if let Some(shots) = screencopy(&names) {
        for (monitor, shot) in wanted.iter().zip(shots) {
            let shot = sized(shot, monitor.width, monitor.height);
            imageops::replace(
                &mut picture,
                &shot,
                i64::from(monitor.x - x),
                i64::from(monitor.y - y),
            );
        }
        return Some(picture);
    }
    // The portal answers one picture of all monitors.
    let all = monitors();
    let left = all.iter().map(|monitor| monitor.x).min()?;
    let top = all.iter().map(|monitor| monitor.y).min()?;
    let right = all
        .iter()
        .map(|monitor| monitor.x + monitor.width as i32)
        .max()?;
    let bottom = all
        .iter()
        .map(|monitor| monitor.y + monitor.height as i32)
        .max()?;
    let shot = sized(portal()?, (right - left) as u32, (bottom - top) as u32);
    imageops::replace(&mut picture, &shot, i64::from(left - x), i64::from(top - y));
    Some(picture)
}

fn sized(image: RgbaImage, width: u32, height: u32) -> RgbaImage {
    if image.dimensions() == (width, height) {
        image
    } else {
        imageops::resize(&image, width, height, imageops::FilterType::Triangle)
    }
}

fn portal() -> Option<RgbaImage> {
    let uri = futures::executor::block_on(async {
        let request = ashpd::desktop::screenshot::Screenshot::request()
            .interactive(false)
            .modal(false)
            .send()
            .await
            .ok()?;
        Some(request.response().ok()?.uri().to_string())
    })?;
    let path = url::Url::parse(&uri).ok()?.to_file_path().ok()?;
    let image = image::open(&path).ok().map(|image| image.into_rgba8());
    // The portal wrote this file for us; the picture the user keeps is the circled part.
    let _ = std::fs::remove_file(&path);
    image
}

struct Output {
    output: wl_output::WlOutput,
    name: String,
    transform: wl_output::Transform,
}

#[derive(Default)]
struct Shot {
    format: Option<(wl_shm::Format, u32, u32, u32)>,
    upside_down: bool,
    ready: bool,
    failed: bool,
}

#[derive(Default)]
struct State {
    manager: Option<ZwlrScreencopyManagerV1>,
    shm: Option<wl_shm::WlShm>,
    outputs: Vec<Output>,
    shot: Shot,
}

/// A picture of each named output, or `None` when this desktop has no such protocol.
fn screencopy(names: &[&str]) -> Option<Vec<RgbaImage>> {
    let display = crate::linux_inherited_wayland_display()?;
    let socket = std::path::Path::new(display);
    let socket = if socket.is_absolute() {
        socket.to_path_buf()
    } else {
        std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(socket)
    };
    let connection =
        Connection::from_socket(std::os::unix::net::UnixStream::connect(socket).ok()?).ok()?;
    let mut queue = connection.new_event_queue::<State>();
    let handle = queue.handle();
    connection.display().get_registry(&handle, ());
    let mut state = State::default();
    // The globals, then what they say about themselves.
    queue.roundtrip(&mut state).ok()?;
    queue.roundtrip(&mut state).ok()?;
    let manager = state.manager.clone()?;
    let shm = state.shm.clone()?;
    let mut shots = Vec::new();
    for name in names {
        let index = state
            .outputs
            .iter()
            .position(|output| output.name == *name)
            .or_else(|| {
                // An XWayland too old to pass names on, with one monitor.
                (state.outputs.len() == 1).then_some(0)
            })?;
        let transform = state.outputs[index].transform;
        state.shot = Shot::default();
        let frame = manager.capture_output(0, &state.outputs[index].output, &handle, ());
        while state.shot.format.is_none() && !state.shot.failed {
            queue.blocking_dispatch(&mut state).ok()?;
        }
        let (format, width, height, stride) = state.shot.format?;
        let bytes = stride as usize * height as usize;
        let file = memory_file(bytes)?;
        let pool = shm.create_pool(file.as_fd(), bytes as i32, &handle, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            &handle,
            (),
        );
        frame.copy(&buffer);
        while !state.shot.ready && !state.shot.failed {
            queue.blocking_dispatch(&mut state).ok()?;
        }
        frame.destroy();
        buffer.destroy();
        pool.destroy();
        if state.shot.failed {
            return None;
        }
        let mut data = vec![0; bytes];
        file.read_exact_at(&mut data, 0).ok()?;
        let mut image = pixels(&data, format, width, height, stride)?;
        if state.shot.upside_down {
            imageops::flip_vertical_in_place(&mut image);
        }
        shots.push(turned(image, transform));
    }
    Some(shots)
}

fn memory_file(bytes: usize) -> Option<std::fs::File> {
    // SAFETY: the name is a C string and the descriptor is checked before it is owned.
    let descriptor = unsafe { libc::memfd_create(c"ghostex-screen".as_ptr(), libc::MFD_CLOEXEC) };
    if descriptor < 0 {
        return None;
    }
    let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(descriptor) });
    file.set_len(bytes as u64).ok()?;
    Some(file)
}

fn pixels(
    data: &[u8],
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
) -> Option<RgbaImage> {
    use wl_shm::Format;
    let ten_bit = |word: u32, shift: u32| ((word >> shift) & 0x3ff) as u16;
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for row in data.chunks_exact(stride as usize).take(height as usize) {
        for pixel in row[..width as usize * 4].chunks_exact(4) {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            let [red, green, blue] = match format {
                Format::Argb8888 | Format::Xrgb8888 => [pixel[2], pixel[1], pixel[0]],
                Format::Abgr8888 | Format::Xbgr8888 => [pixel[0], pixel[1], pixel[2]],
                Format::Argb2101010 | Format::Xrgb2101010 => {
                    [20, 10, 0].map(|shift| (ten_bit(word, shift) >> 2) as u8)
                }
                Format::Abgr2101010 | Format::Xbgr2101010 => {
                    [0, 10, 20].map(|shift| (ten_bit(word, shift) >> 2) as u8)
                }
                _ => return None,
            };
            out.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    RgbaImage::from_raw(width, height, out)
}

/// The picture as it is seen on a turned monitor.
fn turned(image: RgbaImage, transform: wl_output::Transform) -> RgbaImage {
    use wl_output::Transform;
    match transform {
        Transform::_90 => imageops::rotate270(&image),
        Transform::_180 => imageops::rotate180(&image),
        Transform::_270 => imageops::rotate90(&image),
        Transform::Flipped => imageops::flip_horizontal(&image),
        Transform::Flipped90 => imageops::rotate270(&imageops::flip_horizontal(&image)),
        Transform::Flipped180 => imageops::flip_vertical(&image),
        Transform::Flipped270 => imageops::rotate90(&imageops::flip_horizontal(&image)),
        _ => image,
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "zwlr_screencopy_manager_v1" => {
                state.manager = Some(registry.bind(name, version.min(1), handle, ()));
            }
            "wl_shm" => state.shm = Some(registry.bind(name, 1, handle, ())),
            // Version 4 says the output's name.
            "wl_output" if version >= 4 => state.outputs.push(Output {
                output: registry.bind(name, 4, handle, state.outputs.len()),
                name: String::new(),
                transform: wl_output::Transform::Normal,
            }),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(*index) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => output.name = name,
            wl_output::Event::Geometry {
                transform: WEnum::Value(transform),
                ..
            } => {
                output.transform = transform;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::{Event, Flags};
        match event {
            Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                state.shot.format = Some((format, width, height, stride));
            }
            Event::Flags {
                flags: WEnum::Value(flags),
            } => {
                state.shot.upside_down = flags.contains(Flags::YInvert);
            }
            Event::Ready { .. } => state.shot.ready = true,
            Event::Failed => state.shot.failed = true,
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwlrScreencopyManagerV1);
