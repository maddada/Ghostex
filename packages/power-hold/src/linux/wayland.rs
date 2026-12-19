//! The compositor's side, on a connection of its own (the app itself runs as an X11 client): it
//! keeps the screen on with an idle inhibitor, and tells when nobody is at the computer.
//!
//! CDXC:KeepAwake 2026-12-19 WHY:
//! systemd's sleep lock refuses every request to sleep, the user's own Suspend included, and it cannot tell hypridle's `systemctl suspend` from a click on Suspend in the menu. So the lock is taken only once there has been no input for `AWAY_AFTER` and let go at the first key press or mouse move, which comes before any click: an idle timer is refused, the user never is. Closing the lid still sleeps either way, because systemd ignores this lock for the lid (`LidSwitchIgnoreInhibited`).

use std::io::{pipe, PipeReader, PipeWriter};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::event::{poll, PollFd, PollFlags};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_compositor, wl_registry, wl_seat, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1, ext_idle_notifier_v1,
};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1,
};

use super::login::SleepLock;

/// Well under any idle timer that suspends a computer, and long enough to rarely come and go.
const AWAY_AFTER: Duration = Duration::from_secs(30);

pub(super) struct Compositor {
    /// Closing it ends the thread that waits for the compositor's events.
    _stop: PipeWriter,
    connection: Connection,
    handle: QueueHandle<Events>,
    inhibit: Option<(
        wl_compositor::WlCompositor,
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
    )>,
    inhibitor: Option<(
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        wl_surface::WlSurface,
    )>,
    /// `None` when the compositor does not tell when the computer is idle.
    away: Option<Arc<Mutex<Away>>>,
    gone: Arc<AtomicBool>,
}

/// systemd's sleep lock while nobody is at the computer.
#[derive(Default)]
struct Away {
    nobody_here: bool,
    hold_sleep: bool,
    lock: Option<SleepLock>,
    refused: Option<String>,
}

impl Away {
    fn settle(&mut self) {
        if !(self.nobody_here && self.hold_sleep) {
            self.lock = None;
        } else if self.lock.is_none() {
            match SleepLock::take() {
                Ok(lock) => {
                    self.lock = Some(lock);
                    self.refused = None;
                }
                Err(error) => self.refused = Some(error),
            }
        }
    }
}

fn locked(away: &Mutex<Away>) -> MutexGuard<'_, Away> {
    away.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Compositor {
    pub(super) fn connect(display: &str) -> Result<Self, String> {
        Self::open(display).map_err(|error| error.to_string())
    }

    fn open(display: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let mut path = PathBuf::from(display);
        if path.is_relative() {
            path = PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?).join(path);
        }
        let stream = UnixStream::connect(path)?;
        let connection = Connection::from_socket(stream)?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let inhibit = globals
            .bind(&handle, 1..=1, ())
            .ok()
            .zip(globals.bind(&handle, 1..=1, ()).ok());
        let mut events = Events { away: None };
        if let (Ok(notifier), Ok(seat)) = (
            globals.bind::<ext_idle_notifier_v1::ExtIdleNotifierV1, _, _>(&handle, 1..=2, ()),
            globals.bind::<wl_seat::WlSeat, _, _>(&handle, 1..=1, ()),
        ) {
            let after = AWAY_AFTER.as_millis() as u32;
            // Version 2 counts input only; the plain notice waits while something keeps the screen
            // on, and then no idle timer runs either.
            if notifier.version() >= 2 {
                notifier.get_input_idle_notification(after, &seat, &handle, ());
            } else {
                notifier.get_idle_notification(after, &seat, &handle, ());
            }
            events.away = Some(Arc::default());
        }
        queue.roundtrip(&mut events)?;
        let away = events.away.clone();
        let gone = Arc::new(AtomicBool::new(false));
        let (stopped, stop) = pipe()?;
        std::thread::Builder::new()
            .name("ghostex-power-hold-wayland".to_string())
            .spawn({
                let gone = gone.clone();
                move || {
                    let _ = wait_for_events(&mut queue, &mut events, &stopped);
                    events.set_nobody_here(false);
                    gone.store(true, Ordering::Relaxed);
                }
            })?;
        Ok(Self {
            _stop: stop,
            connection,
            handle,
            inhibit,
            inhibitor: None,
            away,
            gone,
        })
    }

    /// The compositor went away, or this connection did.
    pub(super) fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    /// CDXC:KeepAwake 2026-12-19 WHY:
    /// The inhibitor sits on a surface that is never shown. Hyprland counts a window's inhibitor only while that window is on screen, and Ghostex is often on another workspace when the user walks away; a surface that is no window counts always. Sway ignores such a surface, so its screen still locks.
    pub(super) fn keep_screen_on(&mut self, on: bool) {
        if on == self.inhibitor.is_some() {
            return;
        }
        if let Some((inhibitor, surface)) = self.inhibitor.take() {
            inhibitor.destroy();
            surface.destroy();
        } else if let Some((compositor, manager)) = &self.inhibit {
            let surface = compositor.create_surface(&self.handle, ());
            let inhibitor = manager.create_inhibitor(&surface, &self.handle, ());
            self.inhibitor = Some((inhibitor, surface));
        }
        let _ = self.connection.flush();
    }

    pub(super) fn hold_sleep_while_away(&self, hold: bool) -> Result<(), String> {
        let Some(away) = &self.away else {
            return if hold {
                Err("the compositor does not tell when the computer is idle".to_string())
            } else {
                Ok(())
            };
        };
        let mut away = locked(away);
        away.hold_sleep = hold;
        away.settle();
        away.refused.take().map_or(Ok(()), Err)
    }
}

impl Drop for Compositor {
    fn drop(&mut self) {
        if let Some(away) = &self.away {
            let mut away = locked(away);
            away.hold_sleep = false;
            away.settle();
        }
    }
}

/// Runs until the compositor goes away or `stopped`'s other end is closed.
fn wait_for_events(
    queue: &mut EventQueue<Events>,
    events: &mut Events,
    stopped: &PipeReader,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        queue.dispatch_pending(events)?;
        queue.flush()?;
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let mut sources = [
            PollFd::from_borrowed_fd(read.connection_fd(), PollFlags::IN),
            PollFd::new(stopped, PollFlags::IN),
        ];
        match poll(&mut sources, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        if !sources[1].revents().is_empty() {
            return Ok(());
        }
        if !sources[0].revents().is_empty() {
            read.read()?;
        }
    }
}

struct Events {
    away: Option<Arc<Mutex<Away>>>,
}

impl Events {
    fn set_nobody_here(&self, nobody_here: bool) {
        if let Some(away) = &self.away {
            let mut away = locked(away);
            away.nobody_here = nobody_here;
            away.settle();
        }
    }
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => events.set_nobody_here(true),
            ext_idle_notification_v1::Event::Resumed => events.set_nobody_here(false),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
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

delegate_noop!(Events: ignore wl_seat::WlSeat);
delegate_noop!(Events: ignore wl_surface::WlSurface);
delegate_noop!(Events: wl_compositor::WlCompositor);
delegate_noop!(Events: ext_idle_notifier_v1::ExtIdleNotifierV1);
delegate_noop!(Events: zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1);
delegate_noop!(Events: zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
