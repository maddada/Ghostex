//! Asks the operating system whether somebody is at this computer: how long ago any app got
//! keyboard or mouse input, and whether the screen is locked or asleep. The rule that uses it is
//! gx-core `user_presence` (GitHub #1816). The web build has its own file of this name.

use ghostex_gx_core::user_presence::ComputerPresence;

/// Reads off the main thread: on Linux the answer comes over a socket.
pub(crate) async fn read(executor: &gpui::BackgroundExecutor) -> ComputerPresence {
    executor.spawn(async { platform::read() }).await
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{CStr, c_char, c_void};

    use super::ComputerPresence;
    use ghostex_gx_core::user_presence::SEEN_INPUT_LIMIT;

    /// `kCGEventSourceStateHIDSystemState`: the real keyboard and mouse, so an agent that drives
    /// an app with made-up events is not taken for a person.
    const HID_SYSTEM_STATE: i32 = 1;
    /// `kCGAnyInputEventType`.
    const ANY_INPUT: u32 = u32::MAX;
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsAsleep(display: u32) -> u32;
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
        fn CFGetTypeID(value: *const c_void) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(value: *const c_void) -> u8;
        fn CFRelease(value: *const c_void);
    }

    pub(super) fn read() -> ComputerPresence {
        let idle_seconds =
            unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
        ComputerPresence {
            away: unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } != 0 || screen_is_locked(),
            recent_input: Some(idle_seconds < SEEN_INPUT_LIMIT.as_secs_f64()),
        }
    }

    /// The login session's `CGSSessionScreenIsLocked`, which is only there while it is locked.
    fn screen_is_locked() -> bool {
        const KEY: &CStr = c"CGSSessionScreenIsLocked";
        unsafe {
            let session = CGSessionCopyCurrentDictionary();
            if session.is_null() {
                return false;
            }
            let key = CFStringCreateWithCString(std::ptr::null(), KEY.as_ptr(), UTF8);
            let mut locked = false;
            if !key.is_null() {
                let value = CFDictionaryGetValue(session, key);
                locked = !value.is_null()
                    && CFGetTypeID(value) == CFBooleanGetTypeID()
                    && CFBooleanGetValue(value) != 0;
                CFRelease(key);
            }
            CFRelease(session);
            locked
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop,
    };
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    use super::ComputerPresence;
    use ghostex_gx_core::user_presence::SEEN_INPUT_LIMIT;

    pub(super) fn read() -> ComputerPresence {
        let mut last = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let known = unsafe { GetLastInputInfo(&mut last) } != 0;
        ComputerPresence {
            away: screen_is_locked(),
            // Both clocks are the same 32-bit tick count, which wraps after 49 days.
            recent_input: known.then(|| {
                let idle_ms = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
                u128::from(idle_ms) < SEEN_INPUT_LIMIT.as_millis()
            }),
        }
    }

    /// The lock screen runs on a desktop of its own that no app of the user may open.
    fn screen_is_locked() -> bool {
        unsafe {
            let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
            if desktop.is_null() {
                return true;
            }
            CloseDesktop(desktop);
        }
        false
    }
}

#[cfg(target_os = "linux")]
mod platform {
    //! Linux has no one door for this. On Wayland the compositor tells through ext-idle-notify
    //! (Hyprland, Sway, KDE, COSMIC, niri) or, on GNOME, Mutter's idle monitor on the session bus;
    //! on X11 (or a Wayland compositor offering neither) it falls back to the screen saver
    //! extension. Where none answers, only input in Ghostex counts.
    //! The lock is systemd's `LockedHint`; a lock screen also takes the focus from the window.

    use std::io::{ErrorKind, PipeReader, PipeWriter, pipe};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use wayland_client::backend::WaylandError;
    use wayland_client::protocol::{wl_callback, wl_registry, wl_seat};
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy as _, QueueHandle, delegate_noop,
    };
    use wayland_protocols::ext::idle_notify::v1::client::{
        ext_idle_notification_v1, ext_idle_notifier_v1,
    };
    use x11rb::connection::Connection as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;

    use super::ComputerPresence;
    use ghostex_gx_core::user_presence::SEEN_INPUT_LIMIT;

    /// A service that does not answer must not hold the check up.
    const BUS_TIMEOUT: Duration = Duration::from_secs(2);
    /// Minimum wait before retrying after an idle source disconnects or is unavailable.
    const RECONNECT_BACKOFF: Duration = Duration::from_secs(30);

    enum IdleSource {
        Compositor(CompositorWatch),
        Mutter(zbus::blocking::Connection),
        X11(x11rb::rust_connection::RustConnection, u32),
        Unknown,
    }

    struct Sources {
        idle: IdleSource,
        retry_idle_after: Option<Instant>,
        login: Option<zbus::blocking::Connection>,
        lock: LockReading,
    }

    /// What asking logind for the lock came to.
    enum Hint {
        Is(bool),
        /// logind answered that it has no such reading, or there is no logind.
        Refused,
        /// No answer: the connection is gone.
        Lost,
    }

    /// What asking Mutter's idle monitor came to.
    enum MutterReading {
        IdleMs(u64),
        /// The session bus answered with a D-Bus error (e.g. service absent or restarting).
        Unavailable,
        /// The session bus connection itself dropped or timed out.
        Lost,
    }

    enum CompositorProbe {
        Ready(CompositorWatch),
        /// The compositor answered `wl_display.sync`, and does not advertise ext-idle-notify.
        NotOffered,
        /// Socket connect failed or the handshake timed out / broke transiently.
        Unavailable,
    }

    enum MutterProbe {
        Ready(zbus::blocking::Connection),
        /// The session bus answered that Mutter's idle monitor is not offered.
        NotOffered,
        /// The session bus could not be reached or timed out.
        Unavailable,
    }

    /// CDXC:Notifications 2026-12-27 WHY:
    /// The system bus can drop a connection, so a lost one is opened again at once. Once the lock could be read, a reading that fails counts as locked. A computer that never had the reading counts as unlocked.
    #[derive(Default)]
    struct LockReading {
        worked: bool,
        given_up: bool,
    }

    impl LockReading {
        /// `ask` gets whether to open a new connection first.
        fn locked(&mut self, mut ask: impl FnMut(bool) -> Hint) -> bool {
            if self.given_up {
                return false;
            }
            let hint = match ask(false) {
                Hint::Lost => ask(true),
                answered => answered,
            };
            match hint {
                Hint::Is(locked) => {
                    self.worked = true;
                    locked
                }
                Hint::Refused => {
                    self.given_up = !self.worked;
                    self.worked
                }
                Hint::Lost => self.worked,
            }
        }
    }

    static SOURCES: Mutex<Option<Sources>> = Mutex::new(None);

    pub(super) fn read() -> ComputerPresence {
        let mut sources = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
        let sources = sources.get_or_insert_with(|| {
            let idle = find_idle_source();
            let retry_idle_after =
                matches!(idle, IdleSource::Unknown).then(|| Instant::now() + RECONNECT_BACKOFF);
            Sources {
                idle,
                retry_idle_after,
                login: None,
                lock: LockReading::default(),
            }
        });
        let recent_input = recent_input(sources);
        let Sources { login, lock, .. } = sources;
        ComputerPresence {
            away: lock.locked(|again| {
                if again || login.is_none() {
                    *login = zbus::blocking::connection::Builder::system()
                        .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
                        .ok();
                }
                login.as_ref().map_or(Hint::Lost, locked_hint)
            }),
            recent_input,
        }
    }

    /// CDXC:PlatformSupport 2026-12-30 WHY:
    /// `main.rs` removes `WAYLAND_DISPLAY` from the process environment before GPUI starts so the
    /// app runs as an X11 client for windowed CEF; reading `std::env::var_os("WAYLAND_DISPLAY")`
    /// here always saw `None`, skipped both Wayland idle listeners, and fell back to XWayland's
    /// XScreenSaver, which misses input in native Wayland apps. Reading the saved inherited display
    /// connects the idle listener directly while keeping X11 forced for the rest of the process.
    /// Only when the compositor and session bus cleanly report that neither `ext_idle_notify_v1`
    /// nor Mutter's idle monitor is offered do we fall back to XScreenSaver; a transient connect or
    /// handshake failure stays `Unknown` and retries after `RECONNECT_BACKOFF` instead of trapping
    /// Hyprland, Sway, KDE or GNOME on XWayland forever.
    fn find_idle_source() -> IdleSource {
        if let Some(display) = crate::linux_inherited_wayland_display() {
            let compositor = watch_compositor(display, SEEN_INPUT_LIMIT, BUS_TIMEOUT);
            let compositor_not_offered = match compositor {
                CompositorProbe::Ready(watch) => return IdleSource::Compositor(watch),
                CompositorProbe::NotOffered => true,
                CompositorProbe::Unavailable => false,
            };
            let mutter_not_offered = match connect_mutter() {
                MutterProbe::Ready(bus) => return IdleSource::Mutter(bus),
                MutterProbe::NotOffered => true,
                MutterProbe::Unavailable => false,
            };
            if !(compositor_not_offered && mutter_not_offered) {
                return IdleSource::Unknown;
            }
        }
        // Real X11 sessions, and Wayland compositors that cleanly offer neither ext-idle-notify
        // nor Mutter's idle monitor.
        connect_x11().unwrap_or(IdleSource::Unknown)
    }

    fn connect_mutter() -> MutterProbe {
        let Ok(bus) = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
        else {
            return MutterProbe::Unavailable;
        };
        match mutter_idle_ms(&bus) {
            MutterReading::IdleMs(_) => MutterProbe::Ready(bus),
            MutterReading::Unavailable => MutterProbe::NotOffered,
            MutterReading::Lost => MutterProbe::Unavailable,
        }
    }

    fn connect_x11() -> Option<IdleSource> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        x11_idle_ms(&connection, root)?;
        Some(IdleSource::X11(connection, root))
    }

    fn recent_input(sources: &mut Sources) -> Option<bool> {
        if matches!(sources.idle, IdleSource::Unknown)
            && sources
                .retry_idle_after
                .is_some_and(|at| Instant::now() >= at)
        {
            sources.idle = find_idle_source();
            sources.retry_idle_after = matches!(sources.idle, IdleSource::Unknown)
                .then(|| Instant::now() + RECONNECT_BACKOFF);
        }
        let idle_ms = match &sources.idle {
            IdleSource::Compositor(watch) => {
                return match watch.state() {
                    IN_USE => Some(true),
                    IDLE => Some(false),
                    _ => {
                        sources.idle = IdleSource::Unknown;
                        sources.retry_idle_after = Some(Instant::now() + RECONNECT_BACKOFF);
                        None
                    }
                };
            }
            IdleSource::Mutter(bus) => match mutter_idle_ms(bus) {
                MutterReading::IdleMs(idle_ms) => idle_ms,
                MutterReading::Unavailable => return None,
                MutterReading::Lost => {
                    sources.idle = IdleSource::Unknown;
                    sources.retry_idle_after = Some(Instant::now() + RECONNECT_BACKOFF);
                    return None;
                }
            },
            IdleSource::X11(connection, root) => match x11_idle_ms(connection, *root) {
                Some(idle_ms) => idle_ms,
                None => {
                    sources.idle = IdleSource::Unknown;
                    sources.retry_idle_after = Some(Instant::now() + RECONNECT_BACKOFF);
                    return None;
                }
            },
            IdleSource::Unknown => return None,
        };
        Some(u128::from(idle_ms) < SEEN_INPUT_LIMIT.as_millis())
    }

    fn mutter_idle_ms(bus: &zbus::blocking::Connection) -> MutterReading {
        let reply = match bus.call_method(
            Some("org.gnome.Mutter.IdleMonitor"),
            "/org/gnome/Mutter/IdleMonitor/Core",
            Some("org.gnome.Mutter.IdleMonitor"),
            "GetIdletime",
            &(),
        ) {
            Ok(reply) => reply,
            Err(zbus::Error::MethodError(..)) => return MutterReading::Unavailable,
            Err(_) => return MutterReading::Lost,
        };
        match reply.body().deserialize::<u64>() {
            Ok(idle_ms) => MutterReading::IdleMs(idle_ms),
            Err(_) => MutterReading::Unavailable,
        }
    }

    fn x11_idle_ms(connection: &x11rb::rust_connection::RustConnection, root: u32) -> Option<u64> {
        let info = connection.screensaver_query_info(root).ok()?.reply().ok()?;
        Some(u64::from(info.ms_since_user_input))
    }

    fn locked_hint(bus: &zbus::blocking::Connection) -> Hint {
        let reply = match bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "LockedHint"),
        ) {
            Ok(reply) => reply,
            Err(zbus::Error::MethodError(..)) => return Hint::Refused,
            Err(_) => return Hint::Lost,
        };
        let value = reply.body().deserialize::<zbus::zvariant::OwnedValue>();
        match value.map(bool::try_from) {
            Ok(Ok(locked)) => Hint::Is(locked),
            _ => Hint::Refused,
        }
    }

    const IN_USE: u8 = 0;
    const IDLE: u8 = 1;
    const GONE: u8 = 2;

    struct CompositorWatch {
        state: Arc<AtomicU8>,
        /// Closing the write end wakes the event thread so it cleans up and exits.
        stop: Option<PipeWriter>,
        #[cfg(test)]
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl CompositorWatch {
        fn state(&self) -> u8 {
            self.state.load(Ordering::Relaxed)
        }
    }

    impl Drop for CompositorWatch {
        fn drop(&mut self) {
            self.stop.take();
        }
    }

    struct IdleWatch {
        state: Arc<AtomicU8>,
        notifier_global: Option<(u32, u32)>,
        seat_global: Option<u32>,
        sync_done: bool,
    }

    fn resolve_wayland_socket(display: &str) -> Option<PathBuf> {
        let path = Path::new(display);
        if path.is_absolute() {
            Some(path.to_path_buf())
        } else {
            let runtime_dir =
                std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty())?;
            Some(PathBuf::from(runtime_dir).join(path))
        }
    }

    fn connect_wayland(display: &str) -> Option<Connection> {
        let socket = resolve_wayland_socket(display)?;
        let stream = UnixStream::connect(socket).ok()?;
        Connection::from_socket(stream).ok()
    }

    fn flush_nonblocking(queue: &EventQueue<IdleWatch>) -> bool {
        match queue.flush() {
            Ok(()) => true,
            Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => true,
            Err(_) => false,
        }
    }

    fn read_result_ok(result: Result<usize, WaylandError>, hup: bool) -> bool {
        match result {
            Ok(0) if hup => false,
            Ok(_) => true,
            Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => !hup,
            Err(_) => false,
        }
    }

    fn roundtrip_within(
        queue: &mut EventQueue<IdleWatch>,
        watch: &mut IdleWatch,
        connection: &Connection,
        timeout: Duration,
    ) -> Option<()> {
        watch.sync_done = false;
        let _callback = connection.display().sync(&queue.handle(), ());
        let deadline = Instant::now() + timeout;
        while !watch.sync_done {
            queue.dispatch_pending(watch).ok()?;
            if watch.sync_done {
                return Some(());
            }
            if !flush_nonblocking(queue) {
                return None;
            }
            let Some(guard) = queue.prepare_read() else {
                continue;
            };
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let wait_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
            let mut pfd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` points to one valid `pollfd` for the duration of `poll`.
            let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
            if ready < 0 {
                if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                    continue;
                }
                return None;
            }
            if ready == 0 {
                return None;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                return None;
            }
            let hup = pfd.revents & libc::POLLHUP != 0;
            if pfd.revents & libc::POLLIN != 0 {
                if !read_result_ok(guard.read(), hup) {
                    return None;
                }
            } else if hup {
                return None;
            }
        }
        Some(())
    }

    fn wait_for_events(
        queue: &mut EventQueue<IdleWatch>,
        watch: &mut IdleWatch,
        stopped: &PipeReader,
    ) {
        loop {
            if queue.dispatch_pending(watch).is_err() {
                break;
            }
            if !flush_nonblocking(queue) {
                break;
            }
            let Some(guard) = queue.prepare_read() else {
                continue;
            };
            let mut pfds = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: stopped.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: `pfds` points to two valid `pollfd` structs for the duration of `poll`.
            let ready = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1) };
            if ready < 0 {
                if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if pfds[1].revents != 0 {
                break;
            }
            if pfds[0].revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                break;
            }
            let hup = pfds[0].revents & libc::POLLHUP != 0;
            if pfds[0].revents & libc::POLLIN != 0 {
                if !read_result_ok(guard.read(), hup) {
                    break;
                }
            } else if hup {
                break;
            }
        }
    }

    /// Has the compositor say when the computer goes idle and when it is used again, on a
    /// connection and thread of their own. Distinguishes a compositor that answered cleanly without
    /// ext-idle-notify (`NotOffered`) from a transient connect or handshake failure (`Unavailable`).
    fn watch_compositor(
        wayland_display: &str,
        idle_timeout: Duration,
        setup_timeout: Duration,
    ) -> CompositorProbe {
        let Some(connection) = connect_wayland(wayland_display) else {
            return CompositorProbe::Unavailable;
        };
        let mut queue = connection.new_event_queue::<IdleWatch>();
        let handle = queue.handle();
        let registry = connection.display().get_registry(&handle, ());
        let state = Arc::new(AtomicU8::new(IN_USE));
        let mut watch = IdleWatch {
            state: state.clone(),
            notifier_global: None,
            seat_global: None,
            sync_done: false,
        };
        if roundtrip_within(&mut queue, &mut watch, &connection, setup_timeout).is_none() {
            return CompositorProbe::Unavailable;
        }
        let (Some((notifier_name, notifier_version)), Some(seat_name)) =
            (watch.notifier_global, watch.seat_global)
        else {
            return CompositorProbe::NotOffered;
        };
        let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 =
            registry.bind(notifier_name, notifier_version, &handle, ());
        let seat: wl_seat::WlSeat = registry.bind(seat_name, 1, &handle, ());
        let timeout_ms = idle_timeout.as_millis().min(u32::MAX as u128) as u32;
        // The plain notification waits while something keeps the screen on (a playing video),
        // which says nothing about anybody being there; version 2 counts input only.
        let notification = if notifier.version() >= 2 {
            notifier.get_input_idle_notification(timeout_ms, &seat, &handle, ())
        } else {
            notifier.get_idle_notification(timeout_ms, &seat, &handle, ())
        };
        if roundtrip_within(&mut queue, &mut watch, &connection, setup_timeout).is_none() {
            return CompositorProbe::Unavailable;
        }
        let Ok((stopped, stop)) = pipe() else {
            return CompositorProbe::Unavailable;
        };
        let Ok(thread) = std::thread::Builder::new()
            .name("ghostex-idle-watch".to_string())
            .spawn(move || {
                let _connection = connection;
                let _registry = registry;
                let _seat = seat;
                wait_for_events(&mut queue, &mut watch, &stopped);
                notification.destroy();
                notifier.destroy();
                let _ = queue.flush();
                watch.state.store(GONE, Ordering::Relaxed);
            })
        else {
            return CompositorProbe::Unavailable;
        };
        #[cfg(not(test))]
        let _ = thread;
        CompositorProbe::Ready(CompositorWatch {
            state,
            stop: Some(stop),
            #[cfg(test)]
            thread: Some(thread),
        })
    }

    impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for IdleWatch {
        fn event(
            watch: &mut Self,
            _: &ext_idle_notification_v1::ExtIdleNotificationV1,
            event: ext_idle_notification_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                ext_idle_notification_v1::Event::Idled => {
                    watch.state.store(IDLE, Ordering::Relaxed)
                }
                ext_idle_notification_v1::Event::Resumed => {
                    watch.state.store(IN_USE, Ordering::Relaxed)
                }
                _ => {}
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for IdleWatch {
        fn event(
            watch: &mut Self,
            _: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                if interface == ext_idle_notifier_v1::ExtIdleNotifierV1::interface().name
                    && watch.notifier_global.is_none()
                {
                    watch.notifier_global = Some((name, version.min(2)));
                } else if interface == wl_seat::WlSeat::interface().name
                    && watch.seat_global.is_none()
                {
                    watch.seat_global = Some(name);
                }
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for IdleWatch {
        fn event(
            watch: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(event, wl_callback::Event::Done { .. }) {
                watch.sync_done = true;
            }
        }
    }

    delegate_noop!(IdleWatch: ignore wl_seat::WlSeat);
    delegate_noop!(IdleWatch: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);

    #[cfg(test)]
    mod tests {
        use std::io::{Read as _, Write as _};
        use std::os::unix::net::UnixListener;

        use super::*;

        /// Writes one Wayland wire message (little-endian object id, size<<16 | opcode, payload).
        fn write_wl_msg(stream: &mut UnixStream, object: u32, opcode: u16, payload: &[u8]) {
            stream
                .write_all(&wl_msg_bytes(object, opcode, payload))
                .unwrap();
        }

        fn wl_msg_bytes(object: u32, opcode: u16, payload: &[u8]) -> Vec<u8> {
            let size = (8 + payload.len()) as u16;
            let mut packet = Vec::with_capacity(size as usize);
            packet.extend_from_slice(&object.to_le_bytes());
            packet.extend_from_slice(&((u32::from(size) << 16) | u32::from(opcode)).to_le_bytes());
            packet.extend_from_slice(payload);
            packet
        }

        /// Answers `wl_display.sync` with `done` and `delete_id` in one write: the client may hang
        /// up as soon as it has read `done`, and a second write would then fail with a broken pipe.
        fn write_sync_done(stream: &mut UnixStream, callback: u32) {
            let mut packet = wl_msg_bytes(callback, 0, &1u32.to_le_bytes());
            packet.extend(wl_msg_bytes(1, 1, &callback.to_le_bytes()));
            stream.write_all(&packet).unwrap();
        }

        fn wl_string_bytes(text: &str) -> Vec<u8> {
            let len = text.len() + 1;
            let padded = (len + 3) & !3;
            let mut out = Vec::with_capacity(4 + padded);
            out.extend_from_slice(&(len as u32).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
            out.resize(4 + padded, 0);
            out
        }

        fn read_wl_msg(stream: &mut UnixStream) -> Option<(u32, u16, Vec<u8>)> {
            let mut header = [0u8; 8];
            stream.read_exact(&mut header).ok()?;
            let object = u32::from_le_bytes(header[0..4].try_into().unwrap());
            let word = u32::from_le_bytes(header[4..8].try_into().unwrap());
            let size = (word >> 16) as usize;
            let opcode = (word & 0xffff) as u16;
            let mut payload = vec![0u8; size.saturating_sub(8)];
            stream.read_exact(&mut payload).ok()?;
            Some((object, opcode, payload))
        }

        fn temp_socket_path(label: &str) -> PathBuf {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            std::env::temp_dir().join(format!(
                "gx-presence-{label}-{}-{nanos}.sock",
                std::process::id()
            ))
        }

        fn wait_until(limit: Duration, check: impl Fn() -> bool) -> bool {
            let deadline = Instant::now() + limit;
            while Instant::now() < deadline {
                if check() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            check()
        }

        #[test]
        fn a_lock_that_can_not_be_read_any_more_counts_as_locked() {
            let mut lock = LockReading::default();
            assert!(!lock.locked(|_| Hint::Is(false)));
            // The connection is gone and none can be opened, or logind restarts.
            assert!(lock.locked(|_| Hint::Lost));
            assert!(lock.locked(|_| Hint::Refused));
            // A new connection answers at once.
            for locked in [true, false] {
                let ask = |again| if again { Hint::Is(locked) } else { Hint::Lost };
                assert_eq!(lock.locked(ask), locked);
            }

            // Never readable here: unlocked, and not asked again.
            let mut never = LockReading::default();
            assert!(!never.locked(|_| Hint::Refused));
            assert!(!never.locked(|_| panic!("asked again")));
            // Cut off before the first answer: asked again next time.
            let mut early = LockReading::default();
            assert!(!early.locked(|_| Hint::Lost));
            assert!(early.locked(|_| Hint::Is(true)));
        }

        #[test]
        fn wayland_idle_watch_tracks_idled_resumed_and_disconnects_cleanly() {
            let path = temp_socket_path("idle");
            let listener = UnixListener::bind(&path).unwrap();
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<&'static str>();

            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut registry_id = 0u32;
                let mut notifier_id = 0u32;
                let mut notification_id = 0u32;
                // Handle initial registry + sync, bind, get_input_idle_notification + sync.
                while let Some((obj, opcode, payload)) = read_wl_msg(&mut stream) {
                    if obj == 1 && opcode == 1 {
                        // wl_display.get_registry(new_id)
                        registry_id = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        for (name, iface, ver) in [
                            (1u32, "wl_seat", 5u32),
                            (2u32, "ext_idle_notifier_v1", 2u32),
                        ] {
                            let mut p = Vec::new();
                            p.extend_from_slice(&name.to_le_bytes());
                            p.extend_from_slice(&wl_string_bytes(iface));
                            p.extend_from_slice(&ver.to_le_bytes());
                            write_wl_msg(&mut stream, registry_id, 0, &p);
                        }
                    } else if obj == 1 && opcode == 0 {
                        // wl_display.sync(callback)
                        let cb = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        write_sync_done(&mut stream, cb);
                        if notification_id != 0 {
                            break;
                        }
                    } else if obj == registry_id && opcode == 0 {
                        // wl_registry.bind(name, iface_str, version, new_id)
                        let name = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        let new_id =
                            u32::from_le_bytes(payload[payload.len() - 4..].try_into().unwrap());
                        if name == 2 {
                            notifier_id = new_id;
                        }
                    } else if obj == notifier_id && (opcode == 1 || opcode == 2) {
                        // get_idle_notification (1) or get_input_idle_notification (2)
                        notification_id = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                    }
                }
                assert_ne!(notification_id, 0);
                for cmd in cmd_rx {
                    match cmd {
                        "idled" => write_wl_msg(&mut stream, notification_id, 0, &[]),
                        "resumed" => write_wl_msg(&mut stream, notification_id, 1, &[]),
                        "close" => break,
                        _ => {}
                    }
                }
            });

            // Connects by explicit socket path even when WAYLAND_DISPLAY is absent.
            let CompositorProbe::Ready(mut watch) = watch_compositor(
                path.to_str().unwrap(),
                Duration::from_secs(60),
                Duration::from_secs(2),
            ) else {
                panic!("watch should bind ext_idle_notifier_v1");
            };
            assert_eq!(watch.state(), IN_USE);

            cmd_tx.send("idled").unwrap();
            assert!(wait_until(Duration::from_secs(2), || watch.state() == IDLE));

            cmd_tx.send("resumed").unwrap();
            assert!(wait_until(Duration::from_secs(2), || {
                watch.state() == IN_USE
            }));

            // Server disconnects: thread exits cleanly and marks state GONE without spinning.
            cmd_tx.send("close").unwrap();
            server.join().unwrap();
            assert!(wait_until(Duration::from_secs(2), || watch.state() == GONE));
            watch.thread.take().unwrap().join().unwrap();

            let _ = std::fs::remove_file(&path);
        }

        #[test]
        fn wayland_idle_watch_stops_cleanly_on_drop_and_skips_compositor_without_protocol() {
            // 1. Compositor without ext_idle_notifier_v1 returns None promptly.
            let path_none = temp_socket_path("no-idle");
            let listener = UnixListener::bind(&path_none).unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                // Stays until the client hangs up, as a compositor does: an answer followed by a
                // hang-up reads as a lost connection (`Unavailable`).
                while let Some((obj, opcode, payload)) = read_wl_msg(&mut stream) {
                    if obj == 1 && opcode == 0 {
                        let cb = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        write_sync_done(&mut stream, cb);
                    }
                }
            });
            assert!(matches!(
                watch_compositor(
                    path_none.to_str().unwrap(),
                    Duration::from_secs(60),
                    Duration::from_secs(2),
                ),
                CompositorProbe::NotOffered
            ));
            server.join().unwrap();
            let _ = std::fs::remove_file(&path_none);

            // 2. Hung compositor times out cleanly within setup_timeout as Unavailable.
            let path_hung = temp_socket_path("hung");
            let listener = UnixListener::bind(&path_hung).unwrap();
            let server = std::thread::spawn(move || {
                let (_stream, _) = listener.accept().unwrap();
                std::thread::sleep(Duration::from_millis(300));
            });
            let started = Instant::now();
            assert!(matches!(
                watch_compositor(
                    path_hung.to_str().unwrap(),
                    Duration::from_secs(60),
                    Duration::from_millis(100),
                ),
                CompositorProbe::Unavailable
            ));
            assert!(started.elapsed() < Duration::from_secs(1));
            server.join().unwrap();
            let _ = std::fs::remove_file(&path_hung);

            // 3. v1 ext_idle_notifier_v1 binds get_idle_notification and stops cleanly on drop.
            let path_v1 = temp_socket_path("v1-drop");
            let listener = UnixListener::bind(&path_v1).unwrap();
            let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut registry_id = 0u32;
                let mut notifier_id = 0u32;
                let mut used_v1_opcode = false;
                while let Some((obj, opcode, payload)) = read_wl_msg(&mut stream) {
                    if obj == 1 && opcode == 1 {
                        registry_id = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        for (name, iface, ver) in [
                            (1u32, "wl_seat", 1u32),
                            (2u32, "ext_idle_notifier_v1", 1u32),
                        ] {
                            let mut p = Vec::new();
                            p.extend_from_slice(&name.to_le_bytes());
                            p.extend_from_slice(&wl_string_bytes(iface));
                            p.extend_from_slice(&ver.to_le_bytes());
                            write_wl_msg(&mut stream, registry_id, 0, &p);
                        }
                    } else if obj == 1 && opcode == 0 {
                        let cb = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        write_sync_done(&mut stream, cb);
                    } else if obj == registry_id && opcode == 0 {
                        let name = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                        let new_id =
                            u32::from_le_bytes(payload[payload.len() - 4..].try_into().unwrap());
                        if name == 2 {
                            notifier_id = new_id;
                        }
                    } else if obj == notifier_id && opcode == 1 {
                        used_v1_opcode = true;
                    } else if obj == notifier_id && opcode == 0 {
                        // ext_idle_notifier_v1.destroy sent on clean drop.
                        let _ = done_tx.send(());
                        break;
                    }
                }
                assert!(
                    used_v1_opcode,
                    "v1 notifier should call get_idle_notification"
                );
            });
            let CompositorProbe::Ready(mut watch) = watch_compositor(
                path_v1.to_str().unwrap(),
                Duration::from_secs(60),
                Duration::from_secs(2),
            ) else {
                panic!("v1 watch should bind ext_idle_notifier_v1");
            };
            let thread = watch.thread.take().unwrap();
            drop(watch);
            thread.join().unwrap();
            done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            server.join().unwrap();
            let _ = std::fs::remove_file(&path_v1);
        }
    }
}
