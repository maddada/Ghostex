//! The clipboard of a Wayland desktop, through the data-control protocols: a program without the
//! keyboard hears of every copy. Hyprland, Sway and KDE offer one or both of them.

use std::io::{Read as _, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::offered::{self, NotTaken};
use super::{Copied, Found, LOOK_EVERY, MAX_PICTURE};

/// How long the program that made the copy may take to hand it over.
const HAND_OVER: Duration = Duration::from_secs(5);

#[derive(PartialEq)]
pub(super) enum Watched {
    /// It was watched until the end.
    Done,
    /// This desktop has no such protocol.
    NotOffered,
}

/// What the watch is to put on the clipboard.
#[derive(Default)]
pub(super) struct Puts {
    /// The watch runs, and takes them.
    open: AtomicBool,
    next: Mutex<Option<Copied>>,
}

impl Puts {
    pub(super) fn take(&self, copy: Copied) -> Option<Copied> {
        if !self.open.load(Ordering::Relaxed) {
            return Some(copy);
        }
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = Some(copy);
        None
    }

    fn next(&self) -> Option<Copied> {
        self.next.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

pub(super) fn run(stop: &AtomicBool, found: &Sender<Found>, puts: &Puts) -> Watched {
    let watched = if ext::run(stop, found, puts) == Watched::Done {
        Watched::Done
    } else {
        wlr::run(stop, found, puts)
    };
    puts.open.store(false, Ordering::Relaxed);
    watched
}

/// CDXC:RemoteScreen 2026-12-27 WHY: the app removes `WAYLAND_DISPLAY` from its own environment to
/// run as an X11 program, so asking the environment always said "no Wayland" and every desktop got
/// the X11 way, which Hyprland and Sway refuse to a program that is not in front.
fn connect() -> Option<wayland_client::Connection> {
    let display = std::path::Path::new(crate::linux_inherited_wayland_display()?);
    let socket = if display.is_absolute() {
        display.to_path_buf()
    } else {
        std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(display)
    };
    let socket = std::os::unix::net::UnixStream::connect(socket).ok()?;
    wayland_client::Connection::from_socket(socket).ok()
}

fn formats(copy: &Copied) -> &'static [&'static str] {
    const TEXT: [&str; 4] = [
        "text/plain;charset=utf-8",
        "text/plain",
        "UTF8_STRING",
        "text/html",
    ];
    match copy {
        Copied::Text(_) => &TEXT[..3],
        Copied::Formatted { .. } => &TEXT,
        Copied::Picture(_) => &["image/png"],
    }
}

/// Hands the copy to the program that pastes it, which may take its time.
fn hand_over(copy: Arc<Copied>, format: String, to: OwnedFd) {
    std::thread::spawn(move || {
        let bytes = match &*copy {
            Copied::Formatted { html, .. } if format == "text/html" => html.as_bytes(),
            Copied::Text(text) | Copied::Formatted { text, .. } => text.as_bytes(),
            Copied::Picture(png) => png,
        };
        // It may stop reading at any time.
        let _ = std::fs::File::from(to).write_all(bytes);
    });
}

/// Waits until `fd` can be read, and says whether it can.
fn readable(fd: RawFd, wait: Duration) -> bool {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // Safe: one pollfd that outlives the call.
    unsafe { libc::poll(&mut poll, 1, wait.as_millis() as libc::c_int) > 0 }
}

/// Everything the copying program writes, up to the largest copy that goes over.
fn take(mut from: std::io::PipeReader) -> Result<Vec<u8>, NotTaken> {
    let until = Instant::now() + HAND_OVER;
    let mut taken = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || !readable(from.as_raw_fd(), left) {
            return Err(NotTaken::Failed);
        }
        match from.read(&mut part) {
            Ok(0) => return Ok(taken),
            Ok(read) => taken.extend_from_slice(&part[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(NotTaken::Failed),
        }
        if taken.len() > MAX_PICTURE {
            return Err(NotTaken::TooLarge);
        }
    }
}

/// The two protocols are the same but for their names: `ext` is the newer, shared one, `wlr` the
/// one older desktops have.
macro_rules! data_control {
    ($name:ident, $($path:ident)::+, $manager_mod:ident::$Manager:ident, $device_mod:ident::$Device:ident, $offer_mod:ident::$Offer:ident, $source_mod:ident::$Source:ident) => {
        mod $name {
            use super::*;
            use wayland_client::globals::{GlobalListContents, registry_queue_init};
            use wayland_client::protocol::{wl_registry, wl_seat};
            use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle, delegate_noop};
            use $($path)::+::{
                $device_mod::{self, $Device},
                $manager_mod::$Manager,
                $offer_mod::{self, $Offer},
                $source_mod::{self, $Source},
            };

            #[derive(Default)]
            struct Copies {
                /// Offers the desktop announced, with their formats.
                offers: Vec<($Offer, Vec<String>)>,
                /// The newest copy, not read yet (none: the clipboard was emptied).
                newest: Option<Option<$Offer>>,
                /// What came from the other computer, while it is this desktop's clipboard.
                own: Option<(Arc<Copied>, $Source)>,
                ended: bool,
            }

            pub(super) fn run(stop: &AtomicBool, found: &Sender<Found>, puts: &Puts) -> Watched {
                let Some(connection) = connect() else {
                    return Watched::NotOffered;
                };
                let Ok((globals, mut queue)) = registry_queue_init::<Copies>(&connection) else {
                    return Watched::NotOffered;
                };
                let handle = queue.handle();
                let (Ok(manager), Ok(seat)) = (
                    globals.bind::<$Manager, _, _>(&handle, 1..=1, ()),
                    globals.bind::<wl_seat::WlSeat, _, _>(&handle, 1..=1, ()),
                ) else {
                    return Watched::NotOffered;
                };
                let device = manager.get_data_device(&seat, &handle, ());
                let mut copies = Copies::default();
                puts.open.store(true, Ordering::Relaxed);
                // A copy that came from there stays after the screen was closed, until the next one.
                while !copies.ended && (copies.own.is_some() || !stop.load(Ordering::Relaxed)) {
                    if let Some(copy) = puts.next() {
                        let source = manager.create_data_source(&handle, ());
                        for format in formats(&copy) {
                            source.offer((*format).to_string());
                        }
                        device.set_selection(Some(&source));
                        copies.own = Some((Arc::new(copy), source));
                        let _ = found.send(Found::Placed);
                    }
                    if queue.dispatch_pending(&mut copies).is_err() || connection.flush().is_err() {
                        break;
                    }
                    if let Some(newest) = copies.newest.take() {
                        // Its own copy, which it would wait for in vain.
                        if copies.own.is_some() {
                            for (offer, _) in copies.offers.drain(..) {
                                offer.destroy();
                            }
                            continue;
                        }
                        let copy = read(&connection, &mut copies, newest);
                        if found.send(copy).is_err() {
                            break;
                        }
                        continue;
                    }
                    let Some(events) = queue.prepare_read() else {
                        continue;
                    };
                    if readable(events.connection_fd().as_raw_fd(), LOOK_EVERY)
                        && events.read().is_err()
                    {
                        break;
                    }
                }
                Watched::Done
            }

            fn read(connection: &Connection, copies: &mut Copies, newest: Option<$Offer>) -> Found {
                let Some(offer) = newest else {
                    return Found::Nothing;
                };
                let formats = copies
                    .offers
                    .iter()
                    .find(|(known, _)| *known == offer)
                    .map(|(_, formats)| formats.clone())
                    .unwrap_or_default();
                let copy = offered::read(&formats, |format| {
                    let (from, to) = std::io::pipe().map_err(|_| NotTaken::Failed)?;
                    offer.receive(format.to_string(), to.as_fd());
                    connection.flush().map_err(|_| NotTaken::Failed)?;
                    // Only the copying program may hold it, or its end never comes.
                    drop(to);
                    take(from)
                });
                for (offer, _) in copies.offers.drain(..) {
                    offer.destroy();
                }
                copy
            }

            impl Dispatch<$Device, ()> for Copies {
                fn event(
                    copies: &mut Self,
                    _: &$Device,
                    event: $device_mod::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $device_mod::Event::DataOffer { id } => copies.offers.push((id, Vec::new())),
                        $device_mod::Event::Selection { id } => copies.newest = Some(id),
                        $device_mod::Event::Finished => copies.ended = true,
                        // What is only selected is not copied.
                        $device_mod::Event::PrimarySelection { id: Some(id) } => {
                            copies.offers.retain(|(known, _)| *known != id);
                            id.destroy();
                        }
                        _ => {}
                    }
                }

                wayland_client::event_created_child!(Copies, $Device, [
                    $device_mod::EVT_DATA_OFFER_OPCODE => ($Offer, ()),
                ]);
            }

            impl Dispatch<$Offer, ()> for Copies {
                fn event(
                    copies: &mut Self,
                    offer: &$Offer,
                    event: $offer_mod::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    if let $offer_mod::Event::Offer { mime_type } = event
                        && let Some((_, formats)) = copies
                            .offers
                            .iter_mut()
                            .find(|(known, _)| known.id() == offer.id())
                    {
                        formats.push(mime_type);
                    }
                }
            }

            impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Copies {
                fn event(
                    _: &mut Self,
                    _: &wl_registry::WlRegistry,
                    _: wl_registry::Event,
                    _: &GlobalListContents,
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }

            impl Dispatch<$Source, ()> for Copies {
                fn event(
                    copies: &mut Self,
                    source: &$Source,
                    event: $source_mod::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    let own = copies.own.as_ref().filter(|(_, own)| own == source);
                    match event {
                        $source_mod::Event::Send { mime_type, fd } => {
                            if let Some((copy, _)) = own {
                                hand_over(copy.clone(), mime_type, fd);
                            }
                        }
                        $source_mod::Event::Cancelled => {
                            if own.is_some() {
                                copies.own = None;
                            }
                            source.destroy();
                        }
                        _ => {}
                    }
                }
            }

            delegate_noop!(Copies: ignore wl_seat::WlSeat);
            delegate_noop!(Copies: $Manager);
        }
    };
}

data_control!(
    ext,
    wayland_protocols::ext::data_control::v1::client,
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::ExtDataControlSourceV1
);
data_control!(
    wlr,
    wayland_protocols_wlr::data_control::v1::client,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1
);
