//! Ghostex: the clipboard of a GNOME desktop, through `org.freedesktop.portal.Clipboard` on the
//! same session as the screen, so the person allows both at once.

use super::clipboard::{formats, publish, wanted, write_copy, Newest, HTML};
use crate::hub::Hub;
use crate::linux::desktop::{ClipContent, ClipboardHandle, ClipboardMode};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd as ZOwnedFd, OwnedObjectPath, OwnedValue, Value};

const BUS: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Clipboard";

type Details = HashMap<String, OwnedValue>;

fn portal(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new_owned(conn.clone(), BUS, PATH, IFACE)
}

/// Asks for the clipboard with the session that is about to start. A desktop without this portal
/// says no, and shares only its screen.
pub(super) fn request(conn: &Connection, session: &OwnedObjectPath) -> bool {
    let none: HashMap<&str, Value<'_>> = HashMap::new();
    portal(conn)
        .and_then(|portal| portal.call::<_, _, ()>("RequestClipboard", &(session, none)))
        .is_ok()
}

#[derive(Clone)]
pub struct PortalClipboard {
    portal: Proxy<'static>,
    session: OwnedObjectPath,
    to_server: bool,
    /// What a viewer copied last, for the programs that paste it.
    own: Arc<Mutex<Option<Arc<ClipContent>>>>,
    newest: Newest,
    hub: Arc<Hub>,
}

impl PortalClipboard {
    pub fn set(&self, content: ClipContent) {
        if !self.to_server {
            return;
        }
        let mimes: Vec<&str> = formats(&content).to_vec();
        *self.own.lock() = Some(Arc::new(content));
        self.newest.next();
        self.hub.viewer_copied();
        let options = HashMap::from([("mime_types", Value::from(mimes))]);
        if let Err(e) = self
            .portal
            .call::<_, _, ()>("SetSelection", &(&self.session, options))
        {
            log::warn!("portal clipboard: SetSelection: {e}");
        }
    }

    /// A program pastes what a viewer copied.
    fn hand_over(&self, format: &str, serial: u32) {
        let Some(copy) = self.own.lock().clone() else {
            return;
        };
        let written = self
            .portal
            .call::<_, _, ZOwnedFd>("SelectionWrite", &(&self.session, serial))
            .is_ok_and(|fd| write_copy(&OwnedFd::from(fd), &copy, format));
        let _ = self
            .portal
            .call::<_, _, ()>("SelectionWriteDone", &(&self.session, serial, written));
    }

    /// Something was copied on this desktop.
    fn take(&self, details: &Details) {
        let own = details
            .get("session_is_owner")
            .and_then(|v| bool::try_from(v.clone()).ok())
            == Some(true);
        let mimes = mime_types(details);
        if own {
            return;
        }
        let turn = self.newest.next();
        let Some((mime, is_png)) = wanted(&mimes) else {
            return;
        };
        let ask = |mime: &str| {
            self.portal
                .call::<_, _, ZOwnedFd>("SelectionRead", &(&self.session, mime))
                .ok()
                .map(OwnedFd::from)
        };
        if let Some(from) = ask(mime) {
            let html = if !is_png && mimes.iter().any(|m| m == HTML) {
                ask(HTML)
            } else {
                None
            };
            // A program that never finishes must not hold up the copies after its own.
            let hub = self.hub.clone();
            std::thread::spawn(move || publish(&hub, &turn, from, html, is_png));
        }
    }
}

/// GNOME wraps the list in a structure of one, other desktops do not.
fn mime_types(details: &Details) -> Vec<String> {
    let Some(value) = details.get("mime_types") else {
        return Vec::new();
    };
    Vec::<String>::try_from(value.clone())
        .or_else(|_| <(Vec<String>,)>::try_from(value.clone()).map(|(list,)| list))
        .unwrap_or_default()
}

pub(super) fn spawn(
    conn: &Connection,
    session: &OwnedObjectPath,
    hub: Arc<Hub>,
    mode: ClipboardMode,
) -> Result<ClipboardHandle, String> {
    let portal = portal(conn).map_err(|e| e.to_string())?;
    let clipboard = PortalClipboard {
        portal,
        session: session.clone(),
        to_server: mode.to_server,
        own: Arc::default(),
        newest: Newest::default(),
        hub,
    };
    let asked = clipboard
        .portal
        .receive_signal("SelectionTransfer")
        .map_err(|e| e.to_string())?;
    let copied = clipboard
        .portal
        .receive_signal("SelectionOwnerChanged")
        .map_err(|e| e.to_string())?;
    let giving = clipboard.clone();
    std::thread::Builder::new()
        .name("portal-clip-out".into())
        .spawn(move || {
            for signal in asked {
                if let Ok((session, format, serial)) = signal
                    .body()
                    .deserialize::<(OwnedObjectPath, String, u32)>()
                {
                    if session == giving.session {
                        let giving = giving.clone();
                        std::thread::spawn(move || giving.hand_over(&format, serial));
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    if mode.to_client {
        let taking = clipboard.clone();
        std::thread::Builder::new()
            .name("portal-clip-in".into())
            .spawn(move || {
                for signal in copied {
                    if let Ok((session, details)) =
                        signal.body().deserialize::<(OwnedObjectPath, Details)>()
                    {
                        if session == taking.session {
                            taking.take(&details);
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(ClipboardHandle::Portal(clipboard))
}
