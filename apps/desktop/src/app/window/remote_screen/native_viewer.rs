//! Native GPUI remote screen viewer for Linux (Wayland and X11):
//! connects directly to gxserver's proxied voxl WebSocket (`/api/remoteScreen/<ticket>/ws`),
//! decodes H.264 video stripes with OpenH264 (BSD-2-Clause, compiled from source, zero external
//! runtime libs), composites into a GPUI `RenderImage`, and forwards pointer, wheel, keyboard,
//! and clipboard events back using voxl's wire protocol. Its sound is native_sound.rs; the
//! window's top bar (top_bar.rs) controls it through `run` and hears from it in [`ViewerEvent`].

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    canvas, div, img, px, rgb,
};
use image::RgbaImage;
use openh264::decoder::Decoder;
use openh264::formats::YUVSource as _;
use serde_json::Value;
use tungstenite::Message;

use super::native_sound::{SoundPlayer, SoundSwitch};
use super::top_bar::{ScreenCommand, ScreenInfo};

/// How near the window's edge the mouse moves a screen shown at its actual size, and the most it
/// moves in a 60th of a second. The page viewer's numbers (the vendored page's web/src/client/pointer.ts).
const ACTUAL_EDGE: f32 = 56.0;
const ACTUAL_STEP: f32 = 24.0;

pub(super) enum ViewerEvent {
    /// The screen connected, closed, or changed what it offers.
    Info(ScreenInfo),
    SoundFailed,
}

/// Latest decoded frame and connection status shared between the WebSocket/decoder thread and GPUI.
struct ViewerShared {
    latest_frame: Option<(u32, u32, Arc<RenderImage>)>,
    remote_size: (u32, u32),
    /// The last hello, without its sound.
    info: ScreenInfo,
    status: ViewerStatus,
    incoming_clipboard: VecDeque<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ViewerStatus {
    Connecting,
    Connected,
    Closed(String),
}

pub(crate) struct NativeRemoteScreenViewer {
    focus_handle: FocusHandle,
    shared: Arc<Mutex<ViewerShared>>,
    cmd_tx: mpsc::Sender<String>,
    stop: Arc<AtomicBool>,
    current_image: Option<Arc<RenderImage>>,
    remote_size: (u32, u32),
    last_viewport: Bounds<Pixels>,
    sound: Arc<SoundSwitch>,
    /// What the bar was last told.
    info: ScreenInfo,
    /// What the window last showed.
    status: ViewerStatus,
    /// The person chose to only watch: nothing they do reaches the computer.
    view_only: bool,
    /// One pixel of the screen on one of this window's, instead of fitting it.
    actual_size: bool,
    /// Where the top left of a screen larger than the window is, in logical pixels from the
    /// window's; never above zero.
    pan: Point<f32>,
    scale_factor: f32,
    /// The mouse, while it is over the screen.
    mouse: Option<Point<Pixels>>,
    slid_at: Instant,
    _poller: gpui::Task<()>,
}

impl NativeRemoteScreenViewer {
    /// `own_screen`: this computer views itself, where playing the sound would feed it back into
    /// what is captured, so it is not offered.
    pub(crate) fn new(
        url: String,
        own_screen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let shared = Arc::new(Mutex::new(ViewerShared {
            latest_frame: None,
            remote_size: (0, 0),
            info: ScreenInfo::default(),
            status: ViewerStatus::Connecting,
            incoming_clipboard: VecDeque::new(),
        }));
        let (cmd_tx, cmd_rx) = mpsc::channel::<String>();
        let stop = Arc::new(AtomicBool::new(false));

        let sound = Arc::new(SoundSwitch::remembered());
        let sound_bg = (!own_screen).then(|| sound.clone());
        let ws_url = viewer_http_to_ws_url(&url);
        let shared_bg = shared.clone();
        let stop_bg = stop.clone();
        std::thread::Builder::new()
            .name("remote-screen-viewer".into())
            .spawn(move || run_viewer_loop(ws_url, shared_bg, cmd_rx, stop_bg, sound_bg))
            .ok();

        // Poll at ~60 Hz while the window is open to adopt newly decoded frames and clipboard text.
        let poller = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update_in(cx, |view, window, cx| {
                        let mut sh = view.shared.lock().unwrap_or_else(|e| e.into_inner());
                        let mut changed = false;
                        while let Some(text) = sh.incoming_clipboard.pop_front() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        if let Some((w, h, next_img)) = sh.latest_frame.take() {
                            view.remote_size = (w, h);
                            if let Some(old) = view.current_image.replace(next_img) {
                                cx.drop_image(old, None);
                            }
                            changed = true;
                        }
                        if sh.status != view.status {
                            view.status = sh.status.clone();
                            changed = true;
                        }
                        let mut info = sh.info.clone();
                        drop(sh);
                        if view.sound.failed.swap(false, Ordering::Relaxed) {
                            cx.emit(ViewerEvent::SoundFailed);
                        }
                        info.sound = view.sound.offered.load(Ordering::Relaxed);
                        if view.info.sound || info.sound {
                            info.sound_on = view.sound.on.load(Ordering::Relaxed);
                            info.volume = view.sound.volume.load(Ordering::Relaxed);
                        }
                        if info != view.info {
                            view.info = info.clone();
                            cx.emit(ViewerEvent::Info(info));
                            changed = true;
                        }
                        changed |= view.slide(window.is_window_hovered());
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        });

        Self {
            focus_handle,
            shared,
            cmd_tx,
            stop,
            current_image: None,
            remote_size: (0, 0),
            last_viewport: Bounds::default(),
            sound,
            info: ScreenInfo::default(),
            status: ViewerStatus::Connecting,
            view_only: false,
            actual_size: false,
            pan: Point::default(),
            scale_factor: window.scale_factor(),
            mouse: None,
            slid_at: Instant::now(),
            _poller: poller,
        }
    }

    /// Something the person did, unless they only watch.
    fn send(&self, cmd: String) {
        if !self.view_only && !self.info.read_only {
            let _ = self.cmd_tx.send(cmd);
        }
    }

    /// Carries out the top bar's command.
    pub(super) fn run(&mut self, command: ScreenCommand, cx: &mut Context<Self>) {
        match command {
            ScreenCommand::Sound {
                on,
                volume,
                settled,
            } => {
                self.sound.volume.store(volume, Ordering::Relaxed);
                self.sound.on.store(on, Ordering::Relaxed);
                if settled {
                    let sound = self.sound.clone();
                    cx.background_executor()
                        .spawn(async move { sound.save() })
                        .detach();
                }
            }
            ScreenCommand::ViewOnly(on) => {
                // Whatever is held down is let go before nothing more gets through.
                self.send("r".into());
                self.view_only = on;
            }
            ScreenCommand::ActualSize(on) => {
                self.actual_size = on;
                self.pan = Point::default();
            }
            ScreenCommand::Display(id) => {
                self.send("r".into());
                // Watching only does not stop the person from choosing what they watch.
                let _ = self.cmd_tx.send(format!("ds,{id}"));
            }
            ScreenCommand::Keys(keys) => {
                for key in keys {
                    self.send(format!("k,{key},1"));
                }
                for key in keys.iter().rev() {
                    self.send(format!("k,{key},0"));
                }
            }
        }
        cx.notify();
    }

    /// Where the screen is drawn in the window, and how large one of its pixels is there.
    fn picture(&self) -> Option<(Bounds<f32>, f32)> {
        let (rw, rh) = self.remote_size;
        if rw == 0 || rh == 0 {
            return None;
        }
        let (rw, rh) = (rw as f32, rh as f32);
        let view = self.last_viewport;
        let vw = view.size.width.as_f32().max(1.0);
        let vh = view.size.height.as_f32().max(1.0);
        let scale = if self.actual_size {
            1.0 / self.scale_factor.max(0.1)
        } else {
            (vw / rw).min(vh / rh)
        };
        let place = |pan: f32, long: f32, view: f32| {
            if long <= view {
                (view - long) * 0.5
            } else {
                pan.clamp(view - long, 0.0)
            }
        };
        let (width, height) = (rw * scale, rh * scale);
        let origin = gpui::point(place(self.pan.x, width, vw), place(self.pan.y, height, vh));
        Some((Bounds::new(origin, gpui::size(width, height)), scale))
    }

    /// Moves a screen larger than the window, and says whether it went anywhere.
    fn pan_by(&mut self, dx: f32, dy: f32) -> bool {
        let Some((before, _)) = self.picture() else {
            return false;
        };
        self.pan = gpui::point(before.origin.x + dx, before.origin.y + dy);
        self.picture()
            .is_some_and(|(after, _)| after.origin != before.origin)
    }

    /// Actual size: while the mouse is near the window's edge, the screen moves that way.
    fn slide(&mut self, window_hovered: bool) -> bool {
        // By the time that passed, so a slow frame does not slow it down.
        let frames = (self.slid_at.elapsed().as_secs_f32() * 60.0).min(6.0);
        self.slid_at = Instant::now();
        if !self.actual_size {
            return false;
        }
        let Some(mouse) = self.mouse.filter(|_| window_hovered) else {
            return false;
        };
        let view = self.last_viewport;
        let toward = |at: f32, long: f32| {
            let into = if at < ACTUAL_EDGE {
                ACTUAL_EDGE - at
            } else if at > long - ACTUAL_EDGE {
                long - ACTUAL_EDGE - at
            } else {
                0.0
            };
            (into / ACTUAL_EDGE).clamp(-1.0, 1.0) * ACTUAL_STEP * frames
        };
        let at = mouse - view.origin;
        let dx = toward(at.x.as_f32(), view.size.width.as_f32());
        let dy = toward(at.y.as_f32(), view.size.height.as_f32());
        if (dx == 0.0 && dy == 0.0) || !self.pan_by(dx, dy) {
            return false;
        }
        if let Some((x, y)) = self.map_point(mouse) {
            self.send(format!("m,{x},{y}"));
        }
        true
    }

    /// Maps window coordinates onto the remote desktop's pixels.
    fn map_point(&self, pos: Point<Pixels>) -> Option<(i32, i32)> {
        let (picture, scale) = self.picture()?;
        let (rw, rh) = self.remote_size;
        let pos = pos - self.last_viewport.origin;
        let rx = ((pos.x.as_f32() - picture.origin.x) / scale).round() as i32;
        let ry = ((pos.y.as_f32() - picture.origin.y) / scale).round() as i32;
        Some((rx.clamp(0, rw as i32 - 1), ry.clamp(0, rh as i32 - 1)))
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.mouse = Some(event.position);
        if let Some((x, y)) = self.map_point(event.position) {
            self.send(format!("m,{x},{y}"));
        }
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if let Some((x, y)) = self.map_point(event.position) {
            self.send(format!("m,{x},{y}"));
        }
        if let Some(btn) = mouse_button_code(event.button) {
            self.send(format!("b,{btn},1"));
        }
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if let Some((x, y)) = self.map_point(event.position) {
            self.send(format!("m,{x},{y}"));
        }
        if let Some(btn) = mouse_button_code(event.button) {
            self.send(format!("b,{btn},0"));
        }
    }

    fn handle_scroll(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (-p.x.as_f32() as f64, -p.y.as_f32() as f64),
            ScrollDelta::Lines(l) => (-l.x as f64 * 48.0, -l.y as f64 * 48.0),
        };
        // Only watching: the wheel moves the view, since it reaches nothing over there.
        if self.actual_size && (self.view_only || self.info.read_only) {
            if self.pan_by(-dx as f32, -dy as f32) {
                cx.notify();
            }
            return;
        }
        if dx.abs() > 0.01 || dy.abs() > 0.01 {
            self.send(format!("sp,{dx:.1},{dy:.1}"));
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Sync local clipboard before forwarding Ctrl+V / Cmd+V so remote paste gets fresh text.
        if (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && event.keystroke.key.eq_ignore_ascii_case("v")
        {
            if let Some(item) = cx.read_from_clipboard() {
                if let Some(text) = item.text() {
                    self.send(format!("c,{text}"));
                }
            }
        }
        for ks in modifier_keysyms(&event.keystroke) {
            self.send(format!("k,{ks},1"));
        }
        if let Some(ks) = keystroke_to_x11_keysym(&event.keystroke) {
            self.send(format!("k,{ks},1"));
        }
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if let Some(ks) = keystroke_to_x11_keysym(&event.keystroke) {
            self.send(format!("k,{ks},0"));
        }
        for ks in modifier_keysyms(&event.keystroke) {
            self.send(format!("k,{ks},0"));
        }
    }
}

impl Drop for NativeRemoteScreenViewer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send("r".into());
    }
}

impl EventEmitter<ViewerEvent> for NativeRemoteScreenViewer {}

impl Focusable for NativeRemoteScreenViewer {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NativeRemoteScreenViewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();

        let base = div()
            .id("remote-screen-viewer")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(0x000000))
            // Where the screen is drawn: the bar and the strips push it down.
            .child(
                canvas(
                    {
                        let viewer = cx.entity();
                        move |bounds, window, cx| {
                            let scale_factor = window.scale_factor();
                            let moved = viewer.update(cx, |viewer, _| {
                                let moved = viewer.last_viewport != bounds
                                    || viewer.scale_factor != scale_factor;
                                viewer.last_viewport = bounds;
                                viewer.scale_factor = scale_factor;
                                moved && viewer.actual_size
                            });
                            if moved {
                                let viewer = viewer.clone();
                                window.on_next_frame(move |_, cx| {
                                    viewer.update(cx, |_, cx| cx.notify())
                                });
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .track_focus(&self.focus_handle)
            .on_hover(cx.listener(|viewer, over: &bool, _, _| {
                if !over {
                    viewer.mouse = None;
                }
            }))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
            .on_scroll_wheel(cx.listener(Self::handle_scroll))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up));

        if let Some(frame) = self.current_image.clone() {
            let actual = self.picture().filter(|_| self.actual_size);
            base.child(match actual {
                Some((picture, _)) => img(frame)
                    .absolute()
                    .left(px(picture.origin.x))
                    .top(px(picture.origin.y))
                    .w(px(picture.size.width))
                    .h(px(picture.size.height))
                    .object_fit(ObjectFit::Fill),
                None => img(frame).size_full().object_fit(ObjectFit::Contain),
            })
        } else {
            let label = match status {
                ViewerStatus::Connecting => "Connecting to remote screen…".to_string(),
                ViewerStatus::Connected => "Waiting for first frame…".to_string(),
                ViewerStatus::Closed(msg) => msg,
            };
            base.flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xd0d0d0))
                .child(label)
        }
    }
}

fn viewer_http_to_ws_url(http_url: &str) -> String {
    let base = http_url.trim_end_matches('/');
    let ws = if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else {
        base.to_string()
    };
    if ws.ends_with("/ws") {
        ws
    } else {
        format!("{ws}/ws")
    }
}

fn mouse_button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(1),
        MouseButton::Middle => Some(2),
        MouseButton::Right => Some(3),
        MouseButton::Navigate(gpui::NavigationDirection::Back) => Some(8),
        MouseButton::Navigate(gpui::NavigationDirection::Forward) => Some(9),
    }
}

fn modifier_keysyms(ks: &Keystroke) -> Vec<u32> {
    let mut out = Vec::new();
    if ks.modifiers.control {
        out.push(0xffe3); // Control_L
    }
    if ks.modifiers.alt {
        out.push(0xffe9); // Alt_L
    }
    if ks.modifiers.platform {
        out.push(0xffeb); // Super_L
    }
    if ks.modifiers.shift {
        out.push(0xffe1); // Shift_L
    }
    out
}

fn keystroke_to_x11_keysym(ks: &Keystroke) -> Option<u32> {
    let key = ks.key.as_str();
    match key {
        "enter" | "return" => return Some(0xff0d),
        "backspace" => return Some(0xff08),
        "tab" => return Some(0xff09),
        "escape" => return Some(0xff1b),
        "space" => return Some(0x0020),
        "delete" => return Some(0xffff),
        "insert" => return Some(0xff63),
        "home" => return Some(0xff50),
        "end" => return Some(0xff57),
        "pageup" => return Some(0xff55),
        "pagedown" => return Some(0xff56),
        "left" => return Some(0xff51),
        "up" => return Some(0xff52),
        "right" => return Some(0xff53),
        "down" => return Some(0xff54),
        "f1" => return Some(0xffbe),
        "f2" => return Some(0xffbf),
        "f3" => return Some(0xffc0),
        "f4" => return Some(0xffc1),
        "f5" => return Some(0xffc2),
        "f6" => return Some(0xffc3),
        "f7" => return Some(0xffc4),
        "f8" => return Some(0xffc5),
        "f9" => return Some(0xffc6),
        "f10" => return Some(0xffc7),
        "f11" => return Some(0xffc8),
        "f12" => return Some(0xffc9),
        _ => {}
    }

    // Prefer printable key_char when no non-shift shortcut modifier is held.
    if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
        if let Some(text) = &ks.key_char {
            let mut chars = text.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                return char_to_keysym(ch);
            }
        }
    }

    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        let ch = if ks.modifiers.shift {
            ch.to_ascii_uppercase()
        } else {
            ch
        };
        return char_to_keysym(ch);
    }
    None
}

fn char_to_keysym(ch: char) -> Option<u32> {
    let cp = ch as u32;
    if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) {
        Some(cp)
    } else if cp > 0xff {
        Some(0x0100_0000 | cp)
    } else {
        None
    }
}

fn run_viewer_loop(
    ws_url: String,
    shared: Arc<Mutex<ViewerShared>>,
    cmd_rx: mpsc::Receiver<String>,
    stop: Arc<AtomicBool>,
    sound: Option<Arc<SoundSwitch>>,
) {
    let parsed = match url::Url::parse(&ws_url) {
        Ok(u) => u,
        Err(e) => {
            set_closed(&shared, format!("Invalid viewer URL: {e}"));
            return;
        }
    };
    let host = parsed.host_str().unwrap_or("127.0.0.1");
    let port = parsed.port_or_known_default().unwrap_or(80);
    let stream = match TcpStream::connect((host, port)) {
        Ok(s) => s,
        Err(e) => {
            set_closed(&shared, format!("Could not reach remote screen: {e}"));
            return;
        }
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
    let (mut socket, _resp) = match tungstenite::client(ws_url.as_str(), stream) {
        Ok(v) => v,
        Err(e) => {
            set_closed(&shared, format!("WebSocket handshake failed: {e}"));
            return;
        }
    };

    {
        let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
        sh.status = ViewerStatus::Connected;
    }

    // Request video stream immediately.
    let _ = socket.send(Message::Text("v,1".into()));

    let mut remote_w: u32 = 0;
    let mut remote_h: u32 = 0;
    let mut stripes: Vec<(u32, u32)> = Vec::new();
    let mut decoders: Vec<Decoder> = Vec::new();
    let mut canvas_bgra: Vec<u8> = Vec::new();
    let mut last_present = Instant::now() - Duration::from_secs(1);
    let mut dirty_canvas = false;
    let mut player: Option<SoundPlayer> = None;
    let offer_sound = |offered: bool| {
        if let Some(sound) = &sound {
            sound.offered.store(offered, Ordering::Relaxed);
        }
    };

    while !stop.load(Ordering::Relaxed) {
        // Flush outgoing input commands first.
        while let Ok(cmd) = cmd_rx.try_recv() {
            if socket.send(Message::Text(cmd.into())).is_err() {
                set_closed(&shared, "Connection closed.".into());
                return;
            }
        }

        // Asked for only while it plays here: the computer captures nothing otherwise.
        if let Some(sound) = &sound {
            let wanted = sound.on.load(Ordering::Relaxed) && sound.offered.load(Ordering::Relaxed);
            if wanted != player.is_some() {
                player = wanted
                    .then(|| SoundPlayer::new(sound.volume.clone()))
                    .flatten();
                let asked = u8::from(player.is_some());
                if wanted && asked == 0 {
                    sound.on.store(false, Ordering::Relaxed);
                    sound.failed.store(true, Ordering::Relaxed);
                }
                let _ = socket.send(Message::Text(format!("au,{asked}").into()));
            }
        }

        match socket.read() {
            Ok(Message::Text(text)) => {
                if let Ok(val) = serde_json::from_str::<Value>(text.as_str()) {
                    match val.get("t").and_then(Value::as_str) {
                        Some("hello") => {
                            let w = val.get("w").and_then(Value::as_u64).unwrap_or(0) as u32;
                            let h = val.get("h").and_then(Value::as_u64).unwrap_or(0) as u32;
                            let parsed_stripes: Vec<(u32, u32)> = val
                                .get("stripes")
                                .and_then(Value::as_array)
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|s| {
                                            let a = s.as_array()?;
                                            Some((
                                                a.first()?.as_u64()? as u32,
                                                a.get(1)?.as_u64()? as u32,
                                            ))
                                        })
                                        .collect()
                                })
                                .unwrap_or_else(|| if h > 0 { vec![(0, h)] } else { Vec::new() });
                            if w > 0 && h > 0 {
                                remote_w = w;
                                remote_h = h;
                                stripes = if parsed_stripes.is_empty() {
                                    vec![(0, h)]
                                } else {
                                    parsed_stripes
                                };
                                decoders.clear();
                                for _ in 0..stripes.len() {
                                    if let Ok(d) = Decoder::new() {
                                        decoders.push(d);
                                    }
                                }
                                canvas_bgra = vec![0u8; (w as usize) * (h as usize) * 4];
                                let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                                sh.remote_size = (w, h);
                                sh.info = ScreenInfo {
                                    connected: true,
                                    ..ScreenInfo::default()
                                }
                                .with_shared(&val);
                            }
                            let _ = socket.send(Message::Text("v,1".into()));
                            offer_sound(val.get("audio").and_then(Value::as_bool) == Some(true));
                        }
                        // The computer's Sound switch was turned on or off while it is viewed.
                        Some("audio") => {
                            offer_sound(val.get("on").and_then(Value::as_bool) == Some(true));
                        }
                        Some("ping") => {
                            if let Some(s) = val.get("s").and_then(Value::as_u64) {
                                let _ = socket.send(Message::Text(format!("po,{s}").into()));
                            }
                        }
                        Some("clip") => {
                            if let Some(d) = val.get("d").and_then(Value::as_str) {
                                let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                                sh.incoming_clipboard.push_back(d.to_string());
                            }
                        }
                        Some("close") => {
                            set_closed(&shared, "Remote screen session ended.".into());
                            return;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Message::Binary(data)) => {
                // 0x02: an Opus packet.
                if data.len() > 1
                    && data[0] == 0x02
                    && let Some(player) = &mut player
                {
                    player.push(&data[1..]);
                }
                // 0x01: H.264 stripe packet (16-byte header + Annex-B payload)
                if data.len() > 16 && data[0] == 0x01 {
                    let frame_id = u32::from_be_bytes([data[2], data[3], data[4], data[5]]);
                    let stripe_idx = data[10] as usize;
                    let nalu = &data[16..];
                    if let (Some(dec), Some(&(sy, sh))) =
                        (decoders.get_mut(stripe_idx), stripes.get(stripe_idx))
                    {
                        if let Ok(Some(yuv)) = dec.decode(nalu) {
                            let (dw, dh) = yuv.dimensions();
                            if dw == remote_w as usize && dh > 0 && !canvas_bgra.is_empty() {
                                let copy_h = dh.min(sh as usize).min((remote_h - sy) as usize);
                                write_yuv420_to_bgra(
                                    yuv.y(),
                                    yuv.u(),
                                    yuv.v(),
                                    yuv.strides(),
                                    dw,
                                    copy_h,
                                    &mut canvas_bgra[(sy as usize) * dw * 4..],
                                );
                                dirty_canvas = true;
                            }
                        }
                    }
                    // Acknowledge immediately so voxl's congestion controller stays at 60 fps.
                    let _ = socket.send(Message::Text(format!("a,{frame_id}").into()));
                }
            }
            Ok(Message::Close(_)) => {
                set_closed(&shared, "Remote screen disconnected.".into());
                return;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => {
                set_closed(&shared, format!("Connection lost: {e}"));
                return;
            }
        }

        if dirty_canvas
            && remote_w > 0
            && remote_h > 0
            && last_present.elapsed() >= Duration::from_millis(12)
        {
            if let Some(rgba_img) = RgbaImage::from_raw(remote_w, remote_h, canvas_bgra.clone()) {
                let render_img = Arc::new(RenderImage::new(vec![image::Frame::new(rgba_img)]));
                let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                sh.latest_frame = Some((remote_w, remote_h, render_img));
            }
            dirty_canvas = false;
            last_present = Instant::now();
        }
    }
}

fn set_closed(shared: &Arc<Mutex<ViewerShared>>, reason: String) {
    let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
    sh.status = ViewerStatus::Closed(reason);
    sh.info.connected = false;
}

/// Converts OpenH264 BT.601 YUV420 planes directly into GPUI's BGRA layout (`[B, G, R, 255]`).
fn write_yuv420_to_bgra(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    strides: (usize, usize, usize),
    w: usize,
    h: usize,
    dst: &mut [u8],
) {
    let (sy, su, sv) = strides;
    for row in 0..h {
        let y_row = &y_plane[row * sy..];
        let u_row = &u_plane[(row / 2) * su..];
        let v_row = &v_plane[(row / 2) * sv..];
        let out_row = &mut dst[row * w * 4..(row + 1) * w * 4];
        for x in 0..w {
            let c = 298 * (y_row[x] as i32 - 16);
            let d = u_row[x / 2] as i32 - 128;
            let e = v_row[x / 2] as i32 - 128;
            let b = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
            let g = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
            let r = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
            let o = x * 4;
            out_row[o] = b;
            out_row[o + 1] = g;
            out_row[o + 2] = r;
            out_row[o + 3] = 255;
        }
    }
}
