//! Linux has no one door for this, so the hold asks whoever runs the desktop's idle timers:
//!
//! - GNOME, Cinnamon, MATE, Budgie: the session manager, which holds off sleep and the lock apart.
//! - KDE Plasma, Xfce: the power manager's service for sleep, `org.freedesktop.ScreenSaver` for
//!   the lock.
//! - Hyprland and other compositors without a desktop: systemd's sleep lock for sleep; for the
//!   lock a Wayland idle inhibitor (`wayland.rs`), and `org.freedesktop.ScreenSaver` where an idle
//!   daemon serves it (hypridle, Omarchy's shell).
//!
//! CDXC:KeepAwake 2026-12-19 WHY:
//! Two easier doors would stop the screen from locking when only sleep was asked to wait, which is on for everyone. The desktop portal's Inhibit (what GPUI's `prevent_idle_sleep` uses) ends up at `org.freedesktop.ScreenSaver` on Hyprland, where xdg-desktop-portal-gtk forwards every inhibit to it, and hypridle takes systemd's `idle` lock as "run none of my timers", its lock included. So neither is used for `Hold::Awake` there.

mod login;
mod wayland;

use std::time::Duration;

use zbus::blocking::{connection::Builder, Connection};

use crate::{Hold, APP_NAME, AWAKE_REASON, SCREEN_REASON};
use wayland::Compositor;

/// A service that does not answer must not hold the others up.
const BUS_TIMEOUT: Duration = Duration::from_secs(2);

/// `org.gnome.SessionManager`'s flags: the session going to sleep, and the session being idle,
/// which is what locks it.
const SESSION_SUSPEND: u32 = 4;
const SESSION_IDLE: u32 = 8;

/// One request to one service. A service that restarted has a new owner, so its request is made
/// again.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Want {
    SessionManager { owner: String, flags: u32 },
    PowerManager { owner: String },
    ScreenSaver { owner: String },
}

impl Want {
    fn service(&self) -> Service {
        match self {
            Want::SessionManager { .. } => SESSION_MANAGER,
            Want::PowerManager { .. } => POWER_MANAGER,
            Want::ScreenSaver { .. } => SCREEN_SAVER,
        }
    }
}

#[derive(Clone, Copy)]
struct Service {
    name: &'static str,
    path: &'static str,
    interface: &'static str,
    release: &'static str,
}

const SESSION_MANAGER: Service = Service {
    name: "org.gnome.SessionManager",
    path: "/org/gnome/SessionManager",
    interface: "org.gnome.SessionManager",
    release: "Uninhibit",
};
const POWER_MANAGER: Service = Service {
    name: "org.freedesktop.PowerManagement",
    path: "/org/freedesktop/PowerManagement/Inhibit",
    interface: "org.freedesktop.PowerManagement.Inhibit",
    release: "UnInhibit",
};
const SCREEN_SAVER: Service = Service {
    name: "org.freedesktop.ScreenSaver",
    path: "/org/freedesktop/ScreenSaver",
    interface: "org.freedesktop.ScreenSaver",
    release: "UnInhibit",
};

struct Held {
    want: Want,
    cookie: u32,
}

pub(crate) struct Holder {
    wayland_display: Option<String>,
    /// The session bus, kept open: the services drop a request when its connection closes.
    session: Option<Connection>,
    held: Vec<Held>,
    compositor: Option<Compositor>,
}

impl Holder {
    pub(crate) fn new(wayland_display: Option<String>) -> Self {
        Self {
            wayland_display: wayland_display.filter(|display| !display.is_empty()),
            session: None,
            held: Vec::new(),
            compositor: None,
        }
    }

    pub(crate) fn apply(&mut self, hold: Hold) -> Result<(), String> {
        if !hold.awake() {
            self.release_except(&[]);
            // Closing the connection also ends a request whose release a service did not answer.
            self.session = None;
            self.compositor = None;
            return Ok(());
        }
        if self.session.is_none() {
            self.session = Builder::session()
                .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
                .ok();
        }
        let wants = self.wants(hold);
        self.release_except(&wants);
        let mut refused = None;
        for want in wants {
            if self.held.iter().all(|held| held.want != want) {
                match self.ask(&want) {
                    Ok(cookie) => self.held.push(Held { want, cookie }),
                    Err(error) => refused = Some(error),
                }
            }
        }
        let session_manager = self.holds(|want| matches!(want, Want::SessionManager { .. }));
        let power_manager = self.holds(|want| matches!(want, Want::PowerManager { .. }));
        let screen_saver = self.holds(|want| matches!(want, Want::ScreenSaver { .. }));
        let sleep = !session_manager && !power_manager;
        let compositor = self.hold_in_compositor(hold.screen() && !session_manager, sleep);
        if sleep || !screen_saver {
            compositor?;
        }
        refused.map_or(Ok(()), Err)
    }

    fn holds(&self, is: impl Fn(&Want) -> bool) -> bool {
        self.held.iter().any(|held| is(&held.want))
    }

    /// The requests the session bus has a taker for.
    fn wants(&self, hold: Hold) -> Vec<Want> {
        let owner = |service: Service| owner(self.session.as_ref()?, service);
        if let Some(owner) = owner(SESSION_MANAGER) {
            let flags = SESSION_SUSPEND | if hold.screen() { SESSION_IDLE } else { 0 };
            return vec![Want::SessionManager { owner, flags }];
        }
        let mut wants = Vec::new();
        wants.extend(owner(POWER_MANAGER).map(|owner| Want::PowerManager { owner }));
        if hold.screen() {
            wants.extend(owner(SCREEN_SAVER).map(|owner| Want::ScreenSaver { owner }));
        }
        wants
    }

    fn ask(&self, want: &Want) -> Result<u32, String> {
        let service = want.service();
        let session = self.session.as_ref().ok_or("no session bus")?;
        match want {
            Want::SessionManager { flags, .. } => {
                let reason = if flags & SESSION_IDLE != 0 {
                    SCREEN_REASON
                } else {
                    AWAKE_REASON
                };
                inhibit(session, service, &(APP_NAME, 0u32, reason, *flags))
            }
            Want::PowerManager { .. } => inhibit(session, service, &(APP_NAME, AWAKE_REASON)),
            Want::ScreenSaver { .. } => inhibit(session, service, &(APP_NAME, SCREEN_REASON)),
        }
        .map_err(|error| format!("{} refused the hold: {error}", service.name))
    }

    fn release_except(&mut self, wants: &[Want]) {
        let Some(session) = &self.session else {
            return;
        };
        self.held.retain(|held| {
            let keep = wants.contains(&held.want);
            if !keep {
                let service = held.want.service();
                let _ = session.call_method(
                    Some(service.name),
                    service.path,
                    Some(service.interface),
                    service.release,
                    &(held.cookie,),
                );
            }
            keep
        });
    }

    /// What no service on the session bus holds: the compositor's idle timers, and sleep itself.
    fn hold_in_compositor(&mut self, screen: bool, sleep: bool) -> Result<(), String> {
        if !(screen || sleep) || self.compositor.as_ref().is_some_and(Compositor::is_gone) {
            self.compositor = None;
        }
        if !(screen || sleep) {
            return Ok(());
        }
        if self.compositor.is_none() {
            let display = self
                .wayland_display
                .as_deref()
                .ok_or("this desktop has no service that keeps the computer awake")?;
            self.compositor = Some(Compositor::connect(display)?);
        }
        let Some(compositor) = &mut self.compositor else {
            return Ok(());
        };
        compositor.keep_screen_on(screen);
        compositor.hold_sleep_while_away(sleep)
    }
}

fn inhibit<B>(session: &Connection, service: Service, body: &B) -> zbus::Result<u32>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    session
        .call_method(
            Some(service.name),
            service.path,
            Some(service.interface),
            "Inhibit",
            body,
        )?
        .body()
        .deserialize()
}

/// The bus address of whoever runs `service`, if somebody does.
fn owner(bus: &Connection, service: Service) -> Option<String> {
    bus.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetNameOwner",
        &(service.name,),
    )
    .ok()?
    .body()
    .deserialize()
    .ok()
}
