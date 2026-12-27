//! The clipboard of an X11 desktop, and of GNOME through its X server.

use std::os::fd::AsRawFd as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, Property, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

use super::offered::{self, NotTaken};
use super::{Found, LOOK_EVERY, MAX_PICTURE};

/// How long the program that made the copy may take over each part of it.
const HAND_OVER: Duration = Duration::from_secs(3);

type Error = Box<dyn std::error::Error>;

struct Clipboard {
    connection: RustConnection,
    window: Window,
    selection: Atom,
    /// Where the copying program puts what was asked for.
    here: Atom,
    in_parts: Atom,
    /// Something was copied while a copy was read.
    changed: bool,
}

pub(super) fn run(stop: &AtomicBool, found: &Sender<Found>) -> Result<(), Error> {
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection
        .setup()
        .roots
        .get(screen)
        .ok_or("no X11 screen")?
        .root;
    let window = connection.generate_id()?;
    connection.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    let atom = |name: &str| -> Result<Atom, Error> {
        Ok(connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom)
    };
    let selection = atom("CLIPBOARD")?;
    let here = atom("GHOSTEX_REMOTE_SCREEN_CLIPBOARD")?;
    let in_parts = atom("INCR")?;
    let targets = atom("TARGETS")?;
    connection.xfixes_query_version(5, 0)?.reply()?;
    connection.xfixes_select_selection_input(
        window,
        selection,
        SelectionEventMask::SET_SELECTION_OWNER,
    )?;
    connection.flush()?;
    let mut clipboard = Clipboard {
        connection,
        window,
        selection,
        here,
        in_parts,
        changed: true,
    };
    while !stop.load(Ordering::Relaxed) {
        if std::mem::take(&mut clipboard.changed) {
            let copy = clipboard.read(targets);
            // Copied again while it was read: the newer one is read next.
            if !clipboard.changed && found.send(copy).is_err() {
                break;
            }
            continue;
        }
        match clipboard.next(LOOK_EVERY)? {
            Some(Event::XfixesSelectionNotify(_)) => clipboard.changed = true,
            _ => {}
        }
    }
    Ok(())
}

impl Clipboard {
    fn next(&self, wait: Duration) -> Result<Option<Event>, Error> {
        if let Some(event) = self.connection.poll_for_event()? {
            return Ok(Some(event));
        }
        let mut poll = libc::pollfd {
            fd: self.connection.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // Safe: one pollfd that outlives the call.
        unsafe { libc::poll(&mut poll, 1, wait.as_millis() as libc::c_int) };
        Ok(self.connection.poll_for_event()?)
    }

    /// The event `wanted` picks, unless it does not come in time.
    fn wait_for(&mut self, wanted: impl Fn(&Event) -> bool) -> Result<Event, NotTaken> {
        let until = Instant::now() + HAND_OVER;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(NotTaken::Failed);
            }
            match self.next(left).map_err(|_| NotTaken::Failed)? {
                Some(event) if wanted(&event) => return Ok(event),
                Some(Event::XfixesSelectionNotify(_)) => self.changed = true,
                _ => {}
            }
        }
    }

    fn read(&mut self, targets: Atom) -> Found {
        let Ok(list) = self.ask(targets) else {
            return Found::Nothing;
        };
        let formats: Vec<(Atom, String)> = list
            .chunks_exact(4)
            .map(|atom| Atom::from_ne_bytes([atom[0], atom[1], atom[2], atom[3]]))
            .filter_map(|atom| {
                let name = self.connection.get_atom_name(atom).ok()?.reply().ok()?.name;
                Some((atom, String::from_utf8(name).ok()?))
            })
            .collect();
        let names: Vec<String> = formats.iter().map(|(_, name)| name.clone()).collect();
        offered::read(&names, |format| {
            let atom = formats
                .iter()
                .find(|(_, name)| name == format)
                .map(|(atom, _)| *atom)
                .ok_or(NotTaken::Failed)?;
            self.ask(atom)
        })
    }

    fn ask(&mut self, format: Atom) -> Result<Vec<u8>, NotTaken> {
        let asked = self
            .connection
            .convert_selection(
                self.window,
                self.selection,
                format,
                self.here,
                x11rb::CURRENT_TIME,
            )
            .is_ok()
            && self.connection.flush().is_ok();
        if !asked {
            return Err(NotTaken::Failed);
        }
        let answer = self
            .wait_for(|event| matches!(event, Event::SelectionNotify(e) if e.target == format))?;
        let Event::SelectionNotify(answer) = answer else {
            return Err(NotTaken::Failed);
        };
        if answer.property == x11rb::NONE {
            return Err(NotTaken::Failed);
        }
        let (kind, first) = self.take_part()?;
        if kind != self.in_parts {
            return Ok(first);
        }
        // A large copy comes in parts, each after the one before was taken; an empty one ends it.
        let mut whole = Vec::new();
        loop {
            let here = self.here;
            self.wait_for(|event| {
                matches!(event, Event::PropertyNotify(e)
                    if e.atom == here && e.state == Property::NEW_VALUE)
            })?;
            let (_, part) = self.take_part()?;
            if part.is_empty() {
                return Ok(whole);
            }
            whole.extend_from_slice(&part);
            if whole.len() > MAX_PICTURE {
                return Err(NotTaken::TooLarge);
            }
        }
    }

    /// What the copying program left for us, taken away so that it leaves the next part.
    fn take_part(&self) -> Result<(Atom, Vec<u8>), NotTaken> {
        let part = self
            .connection
            .get_property(true, self.window, self.here, AtomEnum::ANY, 0, u32::MAX / 4)
            .map_err(|_| NotTaken::Failed)?
            .reply()
            .map_err(|_| NotTaken::Failed)?;
        Ok((part.type_, part.value))
    }
}
