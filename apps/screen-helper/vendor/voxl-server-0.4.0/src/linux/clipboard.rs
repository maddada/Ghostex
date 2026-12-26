//! Ghostex: the clipboard of a Wayland desktop, both ways and without window focus, through the
//! data-control protocols: `zwlr_data_control_manager_v1` (Hyprland, Sway and older desktops) and
//! its successor `ext_data_control_manager_v1` (which KDE and newer ones offer). GNOME has neither
//! (`portal_clipboard.rs`).

use crate::hub::{wake_pipe, Hub, Out};
use crate::linux::desktop::{ClipContent, ClipboardHandle, ClipboardMode};
use bytes::Bytes;
use nix::unistd::read;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::{mpsc, Arc};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

const MAX: usize = 15 << 20;

/// On a password manager's copy, which other programs are to leave alone.
const HIDDEN: &str = "x-kde-passwordManagerHint";

/// The format to take of a copy, and whether it is a picture. Text wins when both are offered.
pub(super) fn wanted(mimes: &[String]) -> Option<(&'static str, bool)> {
    let has = |mime: &str| mimes.iter().any(|m| m == mime);
    if has(HIDDEN) {
        return None;
    }
    [
        ("text/plain;charset=utf-8", false),
        ("text/plain", false),
        ("UTF8_STRING", false),
        ("image/png", true),
    ]
    .into_iter()
    .find(|(mime, _)| has(mime))
}

pub(super) const HTML: &str = "text/html";

pub(super) fn formats(content: &ClipContent) -> &'static [&'static str] {
    match content {
        ClipContent::Text(_) => &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"],
        ClipContent::Rich { .. } => &[
            "text/plain;charset=utf-8",
            "text/plain",
            "UTF8_STRING",
            HTML,
        ],
        ClipContent::Image(_) => &["image/png"],
    }
}

/// Hands the copy to the program that pastes it, in the format it asked for.
pub(super) fn write_copy(fd: &OwnedFd, content: &ClipContent, format: &str) -> bool {
    let bytes: &[u8] = match content {
        ClipContent::Rich { html, .. } if format == HTML => html.as_bytes(),
        ClipContent::Text(text) | ClipContent::Rich { text, .. } => text.as_bytes(),
        ClipContent::Image(png) => png,
    };
    let mut written = 0;
    while written < bytes.len() {
        match nix::unistd::write(fd, &bytes[written..]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => written += n,
        }
    }
    true
}

/// Reads what was copied and tells the viewers. A copy that is too large is not sent at all: half
/// a picture or text would be worse. `html` is the same text with its formatting.
pub(super) fn publish(hub: &Hub, from: OwnedFd, html: Option<OwnedFd>, is_png: bool) {
    let Some(copy) = take(from).filter(|copy| !copy.is_empty()) else {
        return;
    };
    if is_png {
        let mut message = Vec::with_capacity(1 + copy.len());
        message.push(0x04);
        message.extend_from_slice(&copy);
        let message = Bytes::from(message);
        hub.broadcast(|| Out::Bin(message.clone()));
    } else if let Ok(text) = String::from_utf8(copy) {
        let html = html.and_then(take).map(html_text);
        hub.send_copied_text(&text, html.as_deref());
        *hub.last_clipboard.lock() = Some(text);
    }
}

/// Programs offer HTML in UTF-8; Firefox on X11 did in UTF-16.
pub fn html_text(bytes: Vec<u8>) -> String {
    let utf16 = bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0);
    let text = if utf16 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    text.trim_matches(['\0', '\u{feff}']).to_string()
}

/// `None` when it could not be read or is too large.
fn take(from: OwnedFd) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    loop {
        match read(&from, &mut chunk) {
            Ok(0) => break,
            Ok(n) => copy.extend_from_slice(&chunk[..n]),
            Err(nix::errno::Errno::EINTR) => {}
            Err(_) => return None,
        }
        if copy.len() > MAX {
            return None;
        }
    }
    Some(copy)
}

/// Whether this desktop offers its clipboard directly.
pub fn offered() -> bool {
    wlr::connect().is_some() || ext::connect().is_some()
}

pub fn spawn(hub: &Arc<Hub>, mode: ClipboardMode) -> Option<ClipboardHandle> {
    wlr::spawn(hub, mode).or_else(|| ext::spawn(hub, mode))
}

macro_rules! data_control {
    ($name:ident, $($path:ident)::+, $interface:literal,
     $manager:ident::$Manager:ident, $device:ident::$Device:ident,
     $offer:ident::$Offer:ident, $source:ident::$Source:ident) => {
        mod $name {
            use super::*;
            use $($path)::+::{
                $device::{self, $Device},
                $manager::{self, $Manager},
                $offer::{self, $Offer},
                $source::{self, $Source},
            };

            #[derive(Default)]
            pub(super) struct Globals {
                seat: Option<wl_seat::WlSeat>,
                manager: Option<$Manager>,
            }

            pub(super) struct State {
                globals: Globals,
                hub: Option<Arc<Hub>>,
                to_client: bool,
                pending_mimes: HashMap<u32, Vec<String>>,
                /// What a viewer copied, while it is the desktop's clipboard, and its source.
                own: Option<(Arc<ClipContent>, $Source)>,
            }

            pub(super) struct Connected {
                connection: Connection,
                queue: EventQueue<State>,
                state: State,
                manager: $Manager,
                seat: wl_seat::WlSeat,
            }

            pub(super) fn connect() -> Option<Connected> {
                let connection = Connection::connect_to_env().ok()?;
                let mut queue: EventQueue<State> = connection.new_event_queue();
                let _registry = connection.display().get_registry(&queue.handle(), ());
                let mut state = State {
                    globals: Globals::default(),
                    hub: None,
                    to_client: false,
                    pending_mimes: HashMap::new(),
                    own: None,
                };
                queue.roundtrip(&mut state).ok()?;
                let manager = state.globals.manager.clone()?;
                let seat = state.globals.seat.clone()?;
                Some(Connected { connection, queue, state, manager, seat })
            }

            pub(super) fn spawn(hub: &Arc<Hub>, mode: ClipboardMode) -> Option<ClipboardHandle> {
                let connected = connect()?;
                let (tx, rx) = mpsc::channel::<(ClipContent, mpsc::SyncSender<()>)>();
                let (wake_r, wake_w) = wake_pipe().ok()?;
                let hub = hub.clone();
                std::thread::Builder::new()
                    .name("wl-clip".into())
                    .spawn(move || run(connected, hub, mode, rx, wake_r))
                    .ok()?;
                Some(ClipboardHandle::new(tx, Arc::new(wake_w)))
            }

            fn run(
                connected: Connected,
                hub: Arc<Hub>,
                mode: ClipboardMode,
                rx: mpsc::Receiver<(ClipContent, mpsc::SyncSender<()>)>,
                wake_r: OwnedFd,
            ) {
                let Connected { connection, mut queue, mut state, manager, seat } = connected;
                state.hub = Some(hub);
                state.to_client = mode.to_client;
                let qh = queue.handle();
                let device = manager.get_data_device(&seat, &qh, ());
                let _ = connection.flush();
                loop {
                    while let Ok((content, done)) = rx.try_recv() {
                        if mode.to_server {
                            let source = manager.create_data_source(&qh, ());
                            for format in formats(&content) {
                                source.offer((*format).into());
                            }
                            device.set_selection(Some(&source));
                            state.own = Some((Arc::new(content), source));
                            // Round trip: a paste shortcut that follows finds the copy there.
                            let _ = queue.roundtrip(&mut state);
                        }
                        let _ = done.send(());
                    }
                    let mut drain = [0u8; 32];
                    while matches!(read(&wake_r, &mut drain), Ok(n) if n > 0) {}
                    if queue.dispatch_pending(&mut state).is_err() || connection.flush().is_err() {
                        return;
                    }
                    let Some(events) = queue.prepare_read() else {
                        continue;
                    };
                    let mut fds = [events.connection_fd().as_raw_fd(), wake_r.as_raw_fd()].map(
                        |fd| libc::pollfd {
                            fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    );
                    let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, 200) };
                    if ready > 0 && fds[0].revents != 0 && events.read().is_err() {
                        return;
                    }
                }
            }

            impl Dispatch<wl_registry::WlRegistry, ()> for State {
                fn event(
                    state: &mut Self,
                    registry: &wl_registry::WlRegistry,
                    event: wl_registry::Event,
                    _: &(),
                    _: &Connection,
                    qh: &QueueHandle<Self>,
                ) {
                    let wl_registry::Event::Global { name, interface, .. } = event else {
                        return;
                    };
                    if interface == "wl_seat" && state.globals.seat.is_none() {
                        state.globals.seat = Some(registry.bind(name, 1, qh, ()));
                    } else if interface == $interface {
                        state.globals.manager = Some(registry.bind(name, 1, qh, ()));
                    }
                }
            }

            wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
            wayland_client::delegate_noop!(State: ignore $manager::$Manager);

            impl Dispatch<$Offer, ()> for State {
                fn event(
                    state: &mut Self,
                    offer: &$Offer,
                    event: $offer::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    if let $offer::Event::Offer { mime_type } = event {
                        let id = wayland_client::Proxy::id(offer).protocol_id();
                        state.pending_mimes.entry(id).or_default().push(mime_type);
                    }
                }
            }

            impl Dispatch<$Source, ()> for State {
                fn event(
                    state: &mut Self,
                    source: &$Source,
                    event: $source::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $source::Event::Send { fd, mime_type } => {
                            if let Some((copy, own)) = &state.own {
                                if own == source {
                                    let copy = copy.clone();
                                    std::thread::spawn(move || write_copy(&fd, &copy, &mime_type));
                                }
                            }
                        }
                        $source::Event::Cancelled => {
                            // A viewer's older copy ends here too, when it sends a newer one.
                            if state.own.as_ref().is_some_and(|(_, own)| own == source) {
                                state.own = None;
                            }
                            source.destroy();
                        }
                        _ => {}
                    }
                }
            }

            impl Dispatch<$Device, ()> for State {
                fn event(
                    state: &mut Self,
                    _: &$Device,
                    event: $device::Event,
                    _: &(),
                    connection: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    let (offer, copied) = match event {
                        $device::Event::Selection { id: Some(offer) } => (offer, true),
                        $device::Event::PrimarySelection { id: Some(offer) } => (offer, false),
                        _ => return,
                    };
                    let id = wayland_client::Proxy::id(&offer).protocol_id();
                    let mimes = state.pending_mimes.remove(&id).unwrap_or_default();
                    let take = copied && state.to_client && state.own.is_none();
                    if let (true, Some((mime, is_png)), Some(hub)) =
                        (take, wanted(&mimes), state.hub.clone())
                    {
                        let ask = |mime: &str| {
                            let (from, to) = nix::unistd::pipe().ok()?;
                            offer.receive(mime.to_string(), to.as_fd());
                            let _ = connection.flush();
                            Some(from)
                        };
                        // The plain text first: a program may write one after the other.
                        if let Some(from) = ask(mime) {
                            let html = if !is_png && mimes.iter().any(|m| m == HTML) {
                                ask(HTML)
                            } else {
                                None
                            };
                            std::thread::spawn(move || publish(&hub, from, html, is_png));
                        }
                    }
                    offer.destroy();
                }

                wayland_client::event_created_child!(State, $Device, [
                    $device::EVT_DATA_OFFER_OPCODE => ($Offer, ()),
                ]);
            }
        }
    };
}

data_control!(
    wlr,
    wayland_protocols_wlr::data_control::v1::client,
    "zwlr_data_control_manager_v1",
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1
);
data_control!(
    ext,
    wayland_protocols::ext::data_control::v1::client,
    "ext_data_control_manager_v1",
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::ExtDataControlSourceV1
);
