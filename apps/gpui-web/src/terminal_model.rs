//! The terminal model of the browser build: the desktop's model (`apps/desktop/src/terminal_model.rs`) with its PTY half replaced by gxserver's `/api/terminal` WebSocket, which attaches to the session's zmx daemon on the computer that runs it. Everything that reads or encodes terminal STATE (snapshots, scrollback, key and mouse encoding, modes, titles, hyperlinks) is the desktop's code, lifted out of that file byte for byte by `build.rs` (`extracted-items.txt`), over the same libghostty-vt, here a static wasm32 archive. Only what owns a process or a thread there is written again here.
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

use ghostex_gx_chat_client::RECONNECT_DELAYS_MS;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{BinaryType, MessageEvent, WebSocket};
use web_time::{Duration, Instant};

use crate::ghostty_vt::{
    self, VtCellWide, VtClearScreen, VtDirty, VtError, VtHostCallbacks, VtKeyEncoder, VtKeyInput,
    VtMouseEncoder, VtMouseInput, VtOptionAsAlt, VtRenderState, VtScrollViewport, VtScrollbar,
    VtTerminal, ffi,
};

struct PtyWriteRequest {
    bytes: Vec<u8>,
    /// The desktop's writer needs it (`apps/desktop/src/terminal_model/pty_writer.rs`); nothing waits here.
    reply: bool,
}

/// A value that only ever lives on the page's one thread. libghostty's host callbacks are typed `Send` because the desktop calls them from its PTY reader thread; here they run inside `feed`, on the thread that owns the socket.
struct PageLocal<T>(T);
unsafe impl<T> Send for PageLocal<T> {}
unsafe impl<T> Sync for PageLocal<T> {}

/// A socket that stayed attached this long starts the retry ladder over when it drops.
const STEADY_AFTER: Duration = Duration::from_secs(5);
/// How often a session whose terminal isn't running is asked for again.
const NOT_RUNNING_RETRY_MS: u64 = 5_000;

/// Where the terminal's connection stands, for the notice over it (`app/terminal_host.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalLinkState {
    /// Attached, opening for the first time, or down for less than two tries.
    Fine,
    /// It dropped and is tried again.
    Reconnecting,
    /// Ghostex answers, but the session's terminal isn't running (asleep, or it ended).
    NotRunning,
    /// Ghostex no longer has this session. Not tried again.
    Gone,
    /// Ghostex doesn't accept this page any more (its sign-in ended, or Ghostex was updated). Not tried again.
    Refused,
}

/// One socket's handlers, kept as long as it is.
struct Handlers {
    _open: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut()>,
}

/// The socket and what was typed before it opened.
struct Link {
    socket: Option<WebSocket>,
    _handlers: Option<Handlers>,
    open: bool,
    waiting: Vec<Vec<u8>>,
    /// When this socket's `ready` came, and whether any socket of this view got that far.
    ready_at: Option<Instant>,
    was_ready: bool,
    state: TerminalLinkState,
    /// Why gxserver turned this socket away.
    refusal: Option<TerminalLinkState>,
    /// Tries in a row that didn't last, and the timer of the next one.
    attempts: usize,
    retry: Option<i32>,
    /// CDXC:WebGpui 2026-09-28 WHY:
    /// The grid this view last laid out, announced when the socket opens. The first layout resizes the view before the socket is open, and that resize control cannot be sent yet; announcing the attach-time 80x24 instead left the session's PTY at 80x24 in a full-size pane until the window was resized, which a full-screen TUI such as Codex's fullscreen view draws as a small box in the corner.
    size: (u16, u16),
    /// The zmx state this client claims (`visible`, `chat` or `parked`, the states of server/src/terminal_ws.rs's `visibility` control), and the state and grid last sent, so an unchanged claim is not sent again.
    zmx_state: &'static str,
    announced: Option<(&'static str, u16, u16)>,
    /// Whether gxserver's `ready` said it takes a `clearLine` control (server/src/terminal_ws.rs); an older gxserver never says so and gets Ctrl-U.
    line_clear_control: bool,
}

impl Link {
    /// CDXC:WebGpui 2026-12-24 WHY:
    /// Only what is typed while the view opens for the first time waits for the socket. What is typed into a terminal whose connection dropped is not sent later (the phone's rule, apps/mobile/app/src/terminal/notSentKeys.ts): an Enter that arrives seconds later could confirm something the agent asked meanwhile. The notice over the terminal says so.
    fn send(&mut self, bytes: &[u8]) {
        if let Some(socket) = self.socket.as_ref().filter(|_| self.open) {
            let _ = socket.send_with_u8_array(bytes);
        } else if !self.was_ready && self.attempts == 0 {
            self.waiting.push(bytes.to_vec());
        }
    }

    fn send_control(&self, message: serde_json::Value) {
        if let Some(socket) = self.socket.as_ref().filter(|_| self.open) {
            let _ = socket.send_with_str(&message.to_string());
        }
    }

    /// Lets go of the socket and its timer; nothing of it calls back afterwards.
    fn disconnect(&mut self) {
        if let Some(socket) = self.socket.take() {
            socket.set_onopen(None);
            socket.set_onmessage(None);
            socket.set_onclose(None);
            let _ = socket.close();
        }
        if let (Some(retry), Some(window)) = (self.retry.take(), web_sys::window()) {
            window.clear_timeout_with_handle(retry);
        }
        self.open = false;
        self.ready_at = None;
        self.refusal = None;
        self.announced = None;
    }

    /// Claims `state` at the grid this view has. gxserver resizes the session's PTY and types the matching `ZMX_VISIBLE` / `ZMX_CHAT` / `ZMX_HIDDEN` sequence into its `zmx attach` client, so the bytes are the other emitters' by construction.
    fn announce(&mut self) {
        let (cols, rows) = self.size;
        if !self.open || self.announced == Some((self.zmx_state, cols, rows)) {
            return;
        }
        self.announced = Some((self.zmx_state, cols, rows));
        self.send_control(
            serde_json::json!({"type": "visibility", "state": self.zmx_state, "cols": cols, "rows": rows}),
        );
    }
}

/// Everything a new socket needs, shared with the timers and handlers that open one.
struct Attachment {
    link: Arc<PageLocal<Rc<RefCell<Link>>>>,
    terminal: Arc<Mutex<Option<VtTerminal>>>,
    exit: Arc<Mutex<Option<TerminalExit>>>,
    events: TerminalEventSink,
    endpoint: Box<dyn Fn() -> Option<(String, String)>>,
    project_id: String,
    session_id: String,
    link_changed: Box<dyn Fn()>,
}

impl Attachment {
    /**
    CDXC:WebGpui 2026-12-24 WHY:
    The page's terminal used to stay on its last picture for good once its socket closed: every restart or update of Ghostex, and every sleep and wake of the session, left a terminal that looked alive and swallowed what was typed until another session was opened and this one again. It now opens a new socket by itself on the chat socket's ladder, and every few seconds while the session's terminal isn't running.
    */
    fn connect(self: &Rc<Self>) {
        let mut link = self.link.0.borrow_mut();
        link.disconnect();
        let socket = (self.endpoint)().and_then(|(base_url, auth_token)| {
            let (cols, rows) = link.size;
            WebSocket::new(&format!(
                "{}/api/terminal?authToken={}&protocolVersion=1&projectId={}&sessionId={}&cols={cols}&rows={rows}",
                base_url.replacen("http", "ws", 1),
                js_sys::encode_uri_component(&auth_token),
                js_sys::encode_uri_component(&self.project_id),
                js_sys::encode_uri_component(&self.session_id),
            ))
            .inspect_err(|error| log::warn!("could not open the terminal socket: {error:?}"))
            .ok()
        });
        let Some(socket) = socket else {
            drop(link);
            self.closed();
            return;
        };
        socket.set_binary_type(BinaryType::Arraybuffer);
        let weak = Rc::downgrade(self);
        let on_open = Closure::<dyn FnMut()>::new({
            let weak = weak.clone();
            move || {
                let Some(this) = weak.upgrade() else { return };
                let mut link = this.link.0.borrow_mut();
                link.open = true;
                // The same visibility contract every other client keeps with zmx: a visible client names its real grid (server/src/terminal_ws.rs translates it into ZMX_VISIBLE), and one the page has stopped showing says chat or parked.
                link.announce();
                for bytes in std::mem::take(&mut link.waiting) {
                    link.send(&bytes);
                }
            }
        });
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new({
            let weak = weak.clone();
            move |event: MessageEvent| {
                if let Some(this) = weak.upgrade() {
                    this.received(event.data());
                }
            }
        });
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        let on_close = Closure::<dyn FnMut()>::new(move || {
            if let Some(this) = weak.upgrade() {
                this.closed();
            }
        });
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        link.socket = Some(socket);
        link._handlers = Some(Handlers {
            _open: on_open,
            _message: on_message,
            _close: on_close,
        });
    }

    fn received(&self, data: wasm_bindgen::JsValue) {
        // `feed` and `reset` may answer through the link, so it is never borrowed around them.
        if let Ok(buffer) = data.clone().dyn_into::<js_sys::ArrayBuffer>() {
            let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
            if let Some(terminal) = self
                .terminal
                .lock()
                .expect("terminal lock poisoned")
                .as_mut()
            {
                terminal.feed(&bytes);
            }
            (self.events)(TerminalEvent::Wakeup);
        } else if let Some(text) = data.as_string()
            && let Ok(control) = serde_json::from_str::<serde_json::Value>(&text)
        {
            match control["type"].as_str() {
                Some("ready") => {
                    let again = {
                        let mut link = self.link.0.borrow_mut();
                        link.line_clear_control = control["lineClear"].as_bool() == Some(true);
                        link.ready_at = Some(Instant::now());
                        std::mem::replace(&mut link.was_ready, true)
                    };
                    if again {
                        // The daemon sends the whole screen and its scrollback again.
                        if let Some(terminal) = self
                            .terminal
                            .lock()
                            .expect("terminal lock poisoned")
                            .as_mut()
                        {
                            terminal.reset();
                        }
                        *self.exit.lock().expect("terminal exit lock poisoned") = None;
                    }
                    self.set_state(TerminalLinkState::Fine);
                }
                Some("exit") => {
                    let code = control["code"].as_i64().map(|code| code as u32);
                    let status = TerminalExit {
                        code,
                        success: code == Some(0),
                    };
                    *self.exit.lock().expect("terminal exit lock poisoned") = Some(status);
                    (self.events)(TerminalEvent::Exited(status));
                }
                Some("error") => {
                    log::warn!("terminal socket: {}", control["message"]);
                    // gxserver closes the socket after it (`closed`).
                    self.link.0.borrow_mut().refusal = Some(match control["code"].as_str() {
                        Some("notFound") => TerminalLinkState::Gone,
                        Some("unauthorized" | "protocolMismatch") => TerminalLinkState::Refused,
                        _ => TerminalLinkState::NotRunning,
                    });
                }
                _ => {}
            }
        }
    }

    /// The socket closed, or could not be opened: what the notice says, and when it is tried again.
    fn closed(self: &Rc<Self>) {
        let (state, delay_ms) = {
            let mut link = self.link.0.borrow_mut();
            let steady = link
                .ready_at
                .is_some_and(|ready| ready.elapsed() >= STEADY_AFTER);
            link.open = false;
            link.ready_at = None;
            link.announced = None;
            link.waiting.clear();
            if steady {
                link.attempts = 0;
            }
            let delay_ms = RECONNECT_DELAYS_MS[link.attempts.min(RECONNECT_DELAYS_MS.len() - 1)];
            link.attempts += 1;
            match link.refusal {
                Some(TerminalLinkState::NotRunning) => {
                    (TerminalLinkState::NotRunning, Some(NOT_RUNNING_RETRY_MS))
                }
                Some(refusal) => (refusal, None),
                // A blink isn't worth a notice.
                None if link.attempts <= 2 => (link.state, Some(delay_ms)),
                None => (TerminalLinkState::Reconnecting, Some(delay_ms)),
            }
        };
        self.set_state(state);
        let Some(delay_ms) = delay_ms else { return };
        let weak = Rc::downgrade(self);
        let retry = Closure::once_into_js(move || {
            if let Some(this) = weak.upgrade() {
                this.link.0.borrow_mut().retry = None;
                this.connect();
            }
        });
        self.link.0.borrow_mut().retry = web_sys::window().and_then(|window| {
            window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    retry.unchecked_ref(),
                    delay_ms as i32,
                )
                .ok()
        });
    }

    fn set_state(&self, state: TerminalLinkState) {
        let before = std::mem::replace(&mut self.link.0.borrow_mut().state, state);
        if before != state {
            (self.link_changed)();
        }
    }
}

/// Which session to attach to, and the grid to start at.
pub struct TerminalAttachConfig {
    /// The address and sign-in of the gxserver that runs the session, asked for at every connection.
    pub endpoint: Box<dyn Fn() -> Option<(String, String)>>,
    /// Called when [`TerminalModel::link_state`] changed.
    pub link_changed: Box<dyn Fn()>,
    pub project_id: String,
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
    pub max_scrollback: usize,
}

pub struct TerminalModel {
    terminal: Arc<Mutex<Option<VtTerminal>>>,
    render_state: Option<VtRenderState>,
    link: Arc<PageLocal<Rc<RefCell<Link>>>>,
    /// Always `None`: the process belongs to the zmx daemon on the session's computer. The lifted paste path reads it for its diagnostics.
    child_pid: Option<u32>,
    size: (u16, u16),
    cell_size_px: (u32, u32),
    key_encoder: VtKeyEncoder,
    mouse_encoder: VtMouseEncoder,
    option_as_alt: VtOptionAsAlt,
    clipboard_writes: Arc<Mutex<VecDeque<String>>>,
    exit: Arc<Mutex<Option<TerminalExit>>>,
    /// Keeps the socket coming back; its handlers and timers only hold it weakly.
    _attachment: Rc<Attachment>,
    /// The grid this view had when it last left the screen, given back when it is shown again.
    displayed_size: Option<(u16, u16)>,
}

include!(concat!(env!("OUT_DIR"), "/terminal_model.rs"));

impl TerminalModel {
    /// The desktop's entry point, which starts a local shell. A page cannot start a process; `attach` is this build's way in.
    pub fn spawn(_config: TerminalSpawnConfig, _events: TerminalEventSink) -> anyhow::Result<Self> {
        anyhow::bail!("a browser cannot start a local process; attach to a session instead")
    }

    pub fn attach(config: TerminalAttachConfig, events: TerminalEventSink) -> anyhow::Result<Self> {
        let link = Arc::new(PageLocal(Rc::new(RefCell::new(Link {
            socket: None,
            _handlers: None,
            open: false,
            waiting: Vec::new(),
            ready_at: None,
            was_ready: false,
            state: TerminalLinkState::Fine,
            refusal: None,
            attempts: 0,
            retry: None,
            size: (config.cols, config.rows),
            zmx_state: "visible",
            announced: None,
            line_clear_control: false,
        }))));

        let mut vt = VtTerminal::new(config.cols, config.rows, config.max_scrollback)?;
        let clipboard_writes: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        {
            let reply_link = Arc::clone(&link);
            let bell_events = Arc::clone(&events);
            let title_events = Arc::clone(&events);
            let clipboard_events = Arc::clone(&events);
            let clipboard_write_queue = Arc::clone(&clipboard_writes);
            vt.set_host_callbacks(VtHostCallbacks {
                // The terminal answering a query (cursor position, device attributes) from inside `feed`.
                write_pty: Some(Box::new(move |bytes| reply_link.0.borrow_mut().send(bytes))),
                bell: Some(Box::new(move || bell_events(TerminalEvent::Bell))),
                title_changed: Some(Box::new(move || title_events(TerminalEvent::TitleChanged))),
                clipboard_write: Some(Box::new(move |text| {
                    if let Ok(mut queue) = clipboard_write_queue.lock() {
                        if queue.len() >= CLIPBOARD_WRITE_QUEUE_LIMIT {
                            queue.pop_front();
                        }
                        queue.push_back(text);
                    }
                    clipboard_events(TerminalEvent::ClipboardWriteRequested);
                })),
            })?;
        }
        let terminal = Arc::new(Mutex::new(Some(vt)));
        let exit: Arc<Mutex<Option<TerminalExit>>> = Arc::new(Mutex::new(None));

        let attachment = Rc::new(Attachment {
            link: Arc::clone(&link),
            terminal: Arc::clone(&terminal),
            exit: Arc::clone(&exit),
            events,
            endpoint: config.endpoint,
            project_id: config.project_id,
            session_id: config.session_id,
            link_changed: config.link_changed,
        });
        attachment.connect();

        Ok(Self {
            terminal,
            render_state: Some(VtRenderState::new()?),
            link,
            child_pid: None,
            size: (config.cols, config.rows),
            cell_size_px: (0, 0),
            key_encoder: VtKeyEncoder::new()?,
            mouse_encoder: VtMouseEncoder::new()?,
            option_as_alt: VtOptionAsAlt::default(),
            clipboard_writes,
            exit,
            _attachment: attachment,
            displayed_size: None,
        })
    }

    /// Where the connection to the session's terminal stands.
    pub fn link_state(&self) -> TerminalLinkState {
        self.link.0.borrow().state
    }

    fn queue_input(&self, request: PtyWriteRequest) -> std::io::Result<()> {
        self.link.0.borrow_mut().send(&request.bytes);
        Ok(())
    }

    /// Clear the line typed at the prompt (Cmd+Backspace on a Mac keyboard). gxserver types the session shell's own clear, which on a native Windows computer is not Ctrl-U (CDXC:Terminal 2026-12-03 in server/src/terminal_ws.rs).
    pub fn write_line_clear(&self) -> std::io::Result<()> {
        let link = self.link.0.borrow();
        if link.open && link.line_clear_control {
            link.send_control(serde_json::json!({"type": "clearLine"}));
            return Ok(());
        }
        drop(link);
        self.write_input(b"\x15")
    }

    pub fn has_pending_input(&self) -> bool {
        !self.link.0.borrow().waiting.is_empty()
    }

    pub fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        cell_width_px: u32,
        cell_height_px: u32,
    ) -> anyhow::Result<()> {
        if (cols, rows) == self.size && (cell_width_px, cell_height_px) == self.cell_size_px {
            return Ok(());
        }
        self.terminal
            .lock()
            .expect("terminal lock poisoned")
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("terminal viewer retired"))?
            .resize(cols, rows, cell_width_px, cell_height_px)?;
        if (cols, rows) != self.size {
            let mut link = self.link.0.borrow_mut();
            link.size = (cols, rows);
            link.announce();
        }
        self.size = (cols, rows);
        self.cell_size_px = (cell_width_px, cell_height_px);
        Ok(())
    }

    /// The zmx state this client claims: `visible` while the page shows this terminal, `chat` while it shows the session's chat instead, `parked` while it shows another session. Returns the grid to resize the view to before `announce_zmx_visibility`, or `None` when the view's next prepaint resizes it back to its slot and that resize announces. A chat rests at least `ZMX_RESTING_GRID_COLS` wide, the same `max` the daemon applies to a chat-claimed grid, and a parked view keeps its grid (CDXC:Zmx 2026-09-25 and 2026-10-23 in the desktop's visibility pass).
    ///
    /// CDXC:Zmx 2026-10-23 WHY: the page kept the terminal it had shown attached and claiming `visible` while it showed the chat or another session, so a terminal nobody looked at led the daemon's grid: after a desktop terminal on the same session parked, the grid jumped back to the browser window's size. This is the desktop's visibility pass (apps/desktop/src/app/terminal_sync/gpui_engine_terminal_visibility.rs) for the page's one work area.
    pub fn set_zmx_visibility(&mut self, state: &'static str) -> Option<(u16, u16)> {
        let mut link = self.link.0.borrow_mut();
        if link.zmx_state == state {
            return None;
        }
        if link.zmx_state == "visible" {
            self.displayed_size = Some(self.size);
        }
        link.zmx_state = state;
        let (cols, rows) = self.size;
        match state {
            "chat" => Some((cols.max(ZMX_RESTING_GRID_COLS), rows)),
            "visible" => match self.displayed_size.take() {
                Some(size) if size != self.size => None,
                _ => Some(self.size),
            },
            _ => Some(self.size),
        }
    }

    /// Sends the state `set_zmx_visibility` chose, at the grid this view has now, unless the resize already did.
    pub fn announce_zmx_visibility(&mut self) {
        self.link.0.borrow_mut().announce();
    }

    /// The desktop retires its emulator when a zmx viewer detaches to free memory; a page's terminal lives as long as its view.
    pub fn release_viewer_emulator(&mut self) {}

    pub fn exit_status(&self) -> Option<TerminalExit> {
        *self.exit.lock().expect("terminal exit lock poisoned")
    }

    /// Closing the view only detaches this client; the session keeps running in its daemon, so there is never anything to confirm.
    pub fn needs_confirm_close(&mut self, _behavior: TerminalConfirmCloseBehavior) -> bool {
        false
    }
}

impl Drop for TerminalModel {
    fn drop(&mut self) {
        self.link.0.borrow_mut().disconnect();
    }
}
