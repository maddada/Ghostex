//! Input, lock and in-use signs on Linux, read from the background without the app.
//!
//! On Wayland the compositor tells through ext-idle-notify (Hyprland, Sway, KDE, COSMIC, niri) or,
//! on GNOME, Mutter's idle monitor on the session bus; on X11 it is the screen saver extension.
//! With no screen at all (a server) the terminals people opened over SSH are read instead.
//!
//! CDXC:FreeComputers 2026-12-23 WHY:
//! logind's `IdleHint` is not used: on Omarchy it still said "not idle" long after the compositor had reported a minute without input. `LockedHint` is not set by hyprlock either, so a running lock screen program counts as locked too.
//! SEE-ALSO: apps/desktop/src/app/gx_store/computer_presence.rs (the app's own one-minute check, which keeps notifications quiet).

use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1, ext_idle_notifier_v1,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::screensaver::ConnectionExt as _;

use super::presence::{now_ms, Input, Look};

const BUS_TIMEOUT: Duration = Duration::from_secs(2);
/// The compositor says the input stopped this long after the last one.
const STEP_MS: u32 = 1_000;
/// How long without input before a program that keeps the screen on shows as doing so.
const KEPT_ON_MS: u32 = 60_000;

enum Source {
    Compositor(Arc<Seat>),
    Mutter(zbus::blocking::Connection),
    X11(x11rb::rust_connection::RustConnection, u32),
    Ssh,
    Unknown,
}

pub(super) struct Watch {
    source: Source,
    since: i64,
    controllers: Vec<Controller>,
    controller_at: Option<i64>,
}

impl Watch {
    pub(super) fn new() -> Self {
        Self {
            source: find_source(),
            since: now_ms(),
            controllers: Vec::new(),
            controller_at: None,
        }
    }

    pub(super) fn input(&mut self) -> Input {
        if matches!(self.source, Source::Unknown)
            || matches!(&self.source, Source::Compositor(seat) if seat.gone.load(Ordering::Relaxed))
        {
            // The desktop started after gxserver, or restarted.
            let next = find_source();
            if !matches!(next, Source::Unknown) {
                self.since = now_ms();
            }
            self.source = next;
        }
        match &self.source {
            Source::Compositor(seat) => {
                if seat.gone.load(Ordering::Relaxed) {
                    Input::Unknown
                } else if seat.active.load(Ordering::Relaxed) {
                    Input::At(now_ms())
                } else {
                    match seat.last.load(Ordering::Relaxed) {
                        0 => Input::NoneYet,
                        at => Input::At(at),
                    }
                }
            }
            Source::Mutter(bus) => match mutter_idle_ms(bus) {
                Some(idle) => Input::At(now_ms() - idle as i64),
                None => {
                    self.source = Source::Unknown;
                    Input::Unknown
                }
            },
            Source::X11(connection, root) => match x11_idle_ms(connection, *root) {
                Some(idle) => Input::At(now_ms() - idle as i64),
                None => {
                    self.source = Source::Unknown;
                    Input::Unknown
                }
            },
            Source::Ssh => {
                let typed = last_ssh_input();
                // A desktop may have started since.
                if graphical_session() {
                    self.source = Source::Unknown;
                }
                Input::NoScreen(typed)
            }
            Source::Unknown => Input::Unknown,
        }
    }

    /// The rest of a look, every few seconds: `quiet` says no input came for a while, which is
    /// when the signs of use without input matter.
    pub(super) fn look(&mut self, input: Input, quiet: bool) -> Look {
        let screen = !matches!(self.source, Source::Ssh);
        if screen {
            self.read_controllers();
        }
        Look {
            input,
            hardware_at: self.controller_at,
            watching_since: self.since,
            screen_off: screen && (screens_asleep() || locked()),
            busy: screen && quiet && self.busy(),
        }
    }

    fn busy(&self) -> bool {
        let sound = sound();
        let kept_on = match &self.source {
            Source::Compositor(seat) => seat.kept_on(),
            _ => false,
        };
        sound.microphone || (sound.playing && (kept_on || hyprland_fullscreen()))
    }

    /// Game controllers are not input to Linux desktops. A button press is; a stick is not, since
    /// a worn one moves by itself.
    fn read_controllers(&mut self) {
        let paths: Vec<PathBuf> = std::fs::read_dir("/dev/input")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("js"))
            .map(|entry| entry.path())
            .collect();
        self.controllers.retain(|c| paths.contains(&c.path));
        for path in paths {
            if self.controllers.iter().any(|c| c.path == path) {
                continue;
            }
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
            {
                self.controllers.push(Controller { path, file });
            }
        }
        for controller in &mut self.controllers {
            // `struct js_event`: time u32, value i16, type u8 (1 button, 2 axis, 0x80 the state
            // it sends when opened), number u8.
            let mut events = [0u8; 8 * 64];
            while let Ok(read) = controller.file.read(&mut events) {
                if events[..read].chunks_exact(8).any(|event| event[6] == 1) {
                    self.controller_at = Some(now_ms());
                }
                if read < events.len() {
                    break;
                }
            }
        }
    }
}

struct Controller {
    path: PathBuf,
    file: std::fs::File,
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(
        || PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })),
        PathBuf::from,
    )
}

/// Windows' Linux: the input is Windows', which only the Ghostex app there can read
/// (`mod.rs`).
fn is_wsl() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"))
}

fn find_source() -> Source {
    if is_wsl() {
        return Source::Unknown;
    }
    let wayland_session = has_non_empty_env("WAYLAND_DISPLAY")
        || std::env::var("XDG_SESSION_TYPE").ok().as_deref() == Some("wayland")
        || graphical_session_kind() == Some(SessionKind::Wayland);
    if let Some(connection) = compositor() {
        if let Some(seat) = watch_compositor(connection) {
            return Source::Compositor(seat);
        }
        return connect_mutter().map_or(Source::Unknown, Source::Mutter);
    }
    // Under Wayland, XWayland's XScreenSaver sees only X11 windows and would falsely report
    // "away" while the user works in native Wayland apps; try Mutter, else report Unknown
    // ("notSure") so agents and auto-updates do not interrupt the user.
    if wayland_session {
        return connect_mutter().map_or(Source::Unknown, Source::Mutter);
    }
    if std::env::var_os("DISPLAY").is_some() {
        if let Ok((connection, screen)) = x11rb::connect(None) {
            let root = connection.setup().roots[screen].root;
            if x11_idle_ms(&connection, root).is_some() {
                return Source::X11(connection, root);
            }
        }
        return Source::Unknown;
    }
    if graphical_session() {
        return Source::Unknown;
    }
    Source::Ssh
}

fn connect_mutter() -> Option<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.method_timeout(BUS_TIMEOUT).build())
        .ok()
        .filter(|bus| mutter_idle_ms(bus).is_some())
}

fn has_non_empty_env(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

/// The desktop's compositor: the one named in gxserver's environment, else (gxserver started by
/// systemd, over SSH, or kept alive across a compositor restart) the first live socket in the
/// user's runtime folder.
fn compositor() -> Option<Connection> {
    if let Some(connection) = has_non_empty_env("WAYLAND_DISPLAY")
        .then(|| Connection::connect_to_env().ok())
        .flatten()
    {
        return Some(connection);
    }
    if !graphical_session() {
        return None;
    }
    let mut sockets: Vec<PathBuf> = std::fs::read_dir(runtime_dir())
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("wayland-"))
                .is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()))
        })
        .collect();
    sockets.sort();
    sockets.into_iter().find_map(|path| {
        let stream = std::os::unix::net::UnixStream::connect(path).ok()?;
        Connection::from_socket(stream).ok()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionKind {
    Wayland,
    X11,
}

/// Whether logind has a desktop session of this user, from the state files `loginctl` reads.
fn graphical_session() -> bool {
    graphical_session_kind().is_some()
}

fn graphical_session_kind() -> Option<SessionKind> {
    let uid = format!("UID={}", unsafe { libc::getuid() });
    let mut found_x11 = false;
    for text in std::fs::read_dir("/run/systemd/sessions")
        .into_iter()
        .flatten()
        .flatten()
        // systemd 255 keeps `<id>.ref` named pipes alongside session files; reading one blocks
        // until that login session ends.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
    {
        let has = |line: &str| text.lines().any(|l| l == line);
        if !(has(&uid) && has("CLASS=user")) {
            continue;
        }
        if has("TYPE=wayland") {
            return Some(SessionKind::Wayland);
        }
        if has("TYPE=x11") {
            found_x11 = true;
        }
    }
    found_x11.then_some(SessionKind::X11)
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

// ---- ext-idle-notify ----

#[derive(Default)]
struct Seat {
    active: AtomicBool,
    /// When the last input was, 0 before any.
    last: AtomicI64,
    gone: AtomicBool,
    /// A minute passed without input.
    quiet: AtomicBool,
    /// The same minute, by the clock that stops while a program keeps the screen on.
    quiet_unless_kept_on: AtomicBool,
    /// The compositor offers the input-only clock, so the two can differ.
    tells_apart: AtomicBool,
}

impl Seat {
    /// Something (a playing film, a call) keeps the screen on while nobody touches anything.
    fn kept_on(&self) -> bool {
        self.tells_apart.load(Ordering::Relaxed)
            && self.quiet.load(Ordering::Relaxed)
            && !self.quiet_unless_kept_on.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy)]
enum Clock {
    Input,
    Quiet,
    QuietUnlessKeptOn,
}

struct SeatWatch(Arc<Seat>);

/// Has the compositor say when input stops and starts, on a connection and thread of their own.
/// `None` when it does not offer ext-idle-notify.
fn watch_compositor(connection: Connection) -> Option<Arc<Seat>> {
    let (globals, mut queue) = registry_queue_init::<SeatWatch>(&connection).ok()?;
    let handle = queue.handle();
    let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 =
        globals.bind(&handle, 1..=2, ()).ok()?;
    let wl_seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
    let seat = Arc::new(Seat::default());
    // The plain clock stops while something keeps the screen on; version 2 has one that counts
    // input only.
    if notifier.version() >= 2 {
        seat.tells_apart.store(true, Ordering::Relaxed);
        notifier.get_input_idle_notification(STEP_MS, &wl_seat, &handle, Clock::Input);
        notifier.get_input_idle_notification(KEPT_ON_MS, &wl_seat, &handle, Clock::Quiet);
        notifier.get_idle_notification(KEPT_ON_MS, &wl_seat, &handle, Clock::QuietUnlessKeptOn);
    } else {
        notifier.get_idle_notification(STEP_MS, &wl_seat, &handle, Clock::Input);
    }
    let mut watch = SeatWatch(seat.clone());
    queue.roundtrip(&mut watch).ok()?;
    std::thread::Builder::new()
        .name("gx-seat-watch".to_string())
        .spawn(move || {
            while queue.blocking_dispatch(&mut watch).is_ok() {}
            watch.0.gone.store(true, Ordering::Relaxed);
        })
        .ok()?;
    Some(seat)
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, Clock> for SeatWatch {
    fn event(
        watch: &mut Self,
        _: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        clock: &Clock,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let idle = match event {
            ext_idle_notification_v1::Event::Idled => true,
            ext_idle_notification_v1::Event::Resumed => false,
            _ => return,
        };
        let seat = &watch.0;
        match clock {
            Clock::Input => {
                // The first "idle" only says nothing happened since the watch began.
                if !idle {
                    seat.last.store(now_ms(), Ordering::Relaxed);
                } else if seat.active.load(Ordering::Relaxed) {
                    seat.last
                        .store(now_ms() - i64::from(STEP_MS), Ordering::Relaxed);
                }
                seat.active.store(!idle, Ordering::Relaxed);
            }
            Clock::Quiet => seat.quiet.store(idle, Ordering::Relaxed),
            Clock::QuietUnlessKeptOn => seat.quiet_unless_kept_on.store(idle, Ordering::Relaxed),
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for SeatWatch {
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

delegate_noop!(SeatWatch: ignore wl_seat::WlSeat);
delegate_noop!(SeatWatch: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);

// ---- lock, screens, sound, full screen ----

fn locked() -> bool {
    crate::remote_screen::is_screen_locked()
}

/// Every connected screen is switched off. With no screen connected (a headless desktop) nothing
/// can be said.
fn screens_asleep() -> bool {
    let mut connected = 0;
    for entry in std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
    {
        let read = |name: &str| {
            std::fs::read_to_string(entry.path().join(name))
                .map(|text| text.trim().to_string())
                .unwrap_or_default()
        };
        if read("status") != "connected" {
            continue;
        }
        connected += 1;
        if read("dpms") != "Off" {
            return false;
        }
    }
    connected > 0
}

#[derive(Default)]
struct Sound {
    playing: bool,
    microphone: bool,
}

/// Whether sound plays, and whether a program listens to a microphone, from PipeWire or
/// PulseAudio. Paused programs do not count.
fn sound() -> Sound {
    let running = |kind: &str| -> Vec<String> {
        std::process::Command::new("pactl")
            .args(["list", "short", kind])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter(|line| line.trim_end().ends_with("RUNNING"))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    Sound {
        playing: !running("sinks").is_empty(),
        microphone: running("sources")
            .iter()
            .any(|line| !line.contains(".monitor"))
            && !ghostex_listens(),
    }
}

/// Whether Ghostex is the only program with a microphone open, and plays nothing: Hey Ghostex
/// waiting for its name (see `only_ghostex_listens` in input_macos.rs).
fn ghostex_listens() -> bool {
    let list = |kind: &str| -> Option<Vec<serde_json::Value>> {
        let output = std::process::Command::new("pactl")
            .args(["--format=json", "list", kind])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        serde_json::from_slice(&output.stdout).ok()
    };
    let (Some(sources), Some(clients), Some(listening), Some(playing)) = (
        list("sources"),
        list("clients"),
        list("source-outputs"),
        list("sink-inputs"),
    ) else {
        return false;
    };
    only_ghostex(&sources, &clients, &listening, &playing, |pid| {
        std::fs::read_link(format!("/proc/{pid}/exe"))
            .is_ok_and(|path| super::presence::is_ghostex_program(&path.to_string_lossy()))
    })
}

fn only_ghostex(
    sources: &[serde_json::Value],
    clients: &[serde_json::Value],
    listening: &[serde_json::Value],
    playing: &[serde_json::Value],
    is_ghostex: impl Fn(&str) -> bool,
) -> bool {
    let monitor = |stream: &serde_json::Value| {
        sources.iter().any(|source| {
            source["index"] == stream["source"]
                && source["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with(".monitor"))
        })
    };
    // Whether an open stream is Ghostex's. A stream without a client is the sound server's own,
    // such as a filter in between. An ALSA program's process is only told by its client.
    let program = |stream: &serde_json::Value| {
        let client = stream["client"]
            .as_str()
            .filter(|_| stream["corked"] != true)?;
        let client = clients.iter().find(|known| {
            known["index"]
                .as_u64()
                .map(|index| index.to_string())
                .as_deref()
                == Some(client)
        });
        let pid = ["application.process.id", "pipewire.sec.pid"]
            .into_iter()
            .find_map(|key| client?["properties"][key].as_str());
        Some(pid.is_some_and(&is_ghostex))
    };
    let mut listeners = listening
        .iter()
        .filter(|stream| !monitor(stream))
        .filter_map(program)
        .peekable();
    listeners.peek().is_some()
        && listeners.all(|ghostex| ghostex)
        && !playing.iter().filter_map(program).any(|ghostex| ghostex)
}

/// Whether Hyprland's active window is full screen (not merely maximised).
fn hyprland_fullscreen() -> bool {
    let folder = runtime_dir().join("hypr");
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .map(|name| folder.join(name))
        .filter(|path| path.is_dir())
        .or_else(|| {
            std::fs::read_dir(&folder)
                .ok()?
                .flatten()
                .map(|entry| entry.path())
                .max_by_key(|path| path.metadata().and_then(|meta| meta.modified()).ok())
        });
    let Some(instance) = instance else {
        return false;
    };
    let answer = (|| -> std::io::Result<String> {
        let mut socket = std::os::unix::net::UnixStream::connect(instance.join(".socket.sock"))?;
        socket.set_read_timeout(Some(Duration::from_secs(1)))?;
        socket.write_all(b"j/activewindow")?;
        let mut text = String::new();
        socket.read_to_string(&mut text)?;
        Ok(text)
    })();
    answer
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|window| window.get("fullscreen").and_then(serde_json::Value::as_i64))
        .is_some_and(|mode| mode >= 2)
}

// ---- servers ----

/// The last time someone typed in a terminal opened over SSH: the terminal's access time, which
/// is what `w` shows as idle.
fn last_ssh_input() -> Option<i64> {
    let snapshot = crate::proc_snapshot_linux::snapshot_cached()?;
    snapshot
        .entries()
        .values()
        .filter(|entry| entry.stat.name.starts_with("sshd"))
        .filter_map(|entry| {
            // `sshd: user@pts/3`, or `sshd-session: user@pts/3`.
            let title = snapshot.cmdline_bytes(entry.pid)?;
            let title = String::from_utf8_lossy(&title);
            let title = title.strip_prefix("sshd")?;
            let terminal = title.split_once("@pts/")?.1;
            let number: u32 = terminal
                .trim_end_matches(|c: char| !c.is_ascii_digit())
                .parse()
                .ok()?;
            let terminal = Path::new("/dev/pts").join(number.to_string());
            Some(terminal.metadata().ok()?.atime() * 1_000)
        })
        .max()
}
