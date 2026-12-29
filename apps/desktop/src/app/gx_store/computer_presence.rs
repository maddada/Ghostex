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
    //! on X11 it is the screen saver extension. Where none answers, only input in Ghostex counts.
    //! The lock is systemd's `LockedHint`; a lock screen also takes the focus from the window.

    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_seat};
    use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
    use wayland_protocols::ext::idle_notify::v1::client::{
        ext_idle_notification_v1, ext_idle_notifier_v1,
    };
    use x11rb::connection::Connection as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;

    use super::ComputerPresence;
    use ghostex_gx_core::user_presence::SEEN_INPUT_LIMIT;

    /// A service that does not answer must not hold the check up.
    const BUS_TIMEOUT: Duration = Duration::from_secs(2);

    enum IdleSource {
        Compositor(Arc<AtomicU8>),
        Mutter(zbus::blocking::Connection),
        X11(x11rb::rust_connection::RustConnection, u32),
        Unknown,
    }

    struct Sources {
        idle: IdleSource,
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
        let sources = sources.get_or_insert_with(|| Sources {
            idle: find_idle_source(),
            login: None,
            lock: LockReading::default(),
        });
        let Sources { idle, login, lock } = sources;
        ComputerPresence {
            away: lock.locked(|again| {
                if again || login.is_none() {
                    *login = zbus::blocking::connection::Builder::system()
                        .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
                        .ok();
                }
                login.as_ref().map_or(Hint::Lost, locked_hint)
            }),
            recent_input: recent_input(idle),
        }
    }

    fn find_idle_source() -> IdleSource {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(state) = watch_compositor() {
                return IdleSource::Compositor(state);
            }
            return zbus::blocking::connection::Builder::session()
                .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
                .ok()
                .filter(|bus| mutter_idle_ms(bus).is_some())
                .map_or(IdleSource::Unknown, IdleSource::Mutter);
        }
        // Only a real X11 session: under Wayland, Xwayland sees just its own windows' input.
        match x11rb::connect(None) {
            Ok((connection, screen)) => {
                let root = connection.setup().roots[screen].root;
                match x11_idle_ms(&connection, root) {
                    Some(_) => IdleSource::X11(connection, root),
                    None => IdleSource::Unknown,
                }
            }
            Err(_) => IdleSource::Unknown,
        }
    }

    fn recent_input(source: &IdleSource) -> Option<bool> {
        let idle_ms = match source {
            IdleSource::Compositor(state) => {
                return match state.load(Ordering::Relaxed) {
                    IN_USE => Some(true),
                    IDLE => Some(false),
                    _ => None,
                };
            }
            IdleSource::Mutter(bus) => mutter_idle_ms(bus)?,
            IdleSource::X11(connection, root) => x11_idle_ms(connection, *root)?,
            IdleSource::Unknown => return None,
        };
        Some(u128::from(idle_ms) < SEEN_INPUT_LIMIT.as_millis())
    }

    fn mutter_idle_ms(bus: &zbus::blocking::Connection) -> Option<u64> {
        bus.call_method(
            Some("org.gnome.Mutter.IdleMonitor"),
            "/org/gnome/Mutter/IdleMonitor/Core",
            Some("org.gnome.Mutter.IdleMonitor"),
            "GetIdletime",
            &(),
        )
        .ok()?
        .body()
        .deserialize()
        .ok()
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

    struct IdleWatch(Arc<AtomicU8>);

    /// Has the compositor say when the computer goes idle and when it is used again, on a
    /// connection and thread of their own. `None` when it does not offer ext-idle-notify.
    fn watch_compositor() -> Option<Arc<AtomicU8>> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<IdleWatch>(&connection).ok()?;
        let handle = queue.handle();
        let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 =
            globals.bind(&handle, 1..=2, ()).ok()?;
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
        let timeout_ms = SEEN_INPUT_LIMIT.as_millis() as u32;
        // The plain notification waits while something keeps the screen on (a playing video),
        // which says nothing about anybody being there; version 2 counts input only.
        if wayland_client::Proxy::version(&notifier) >= 2 {
            notifier.get_input_idle_notification(timeout_ms, &seat, &handle, ());
        } else {
            notifier.get_idle_notification(timeout_ms, &seat, &handle, ());
        }
        let state = Arc::new(AtomicU8::new(IN_USE));
        let mut watch = IdleWatch(state.clone());
        queue.roundtrip(&mut watch).ok()?;
        std::thread::Builder::new()
            .name("ghostex-idle-watch".to_string())
            .spawn(move || {
                while queue.blocking_dispatch(&mut watch).is_ok() {}
                watch.0.store(GONE, Ordering::Relaxed);
            })
            .ok()?;
        Some(state)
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
                ext_idle_notification_v1::Event::Idled => watch.0.store(IDLE, Ordering::Relaxed),
                ext_idle_notification_v1::Event::Resumed => {
                    watch.0.store(IN_USE, Ordering::Relaxed)
                }
                _ => {}
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for IdleWatch {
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

    delegate_noop!(IdleWatch: ignore wl_seat::WlSeat);
    delegate_noop!(IdleWatch: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);

    #[cfg(test)]
    mod tests {
        use super::*;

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
    }
}
