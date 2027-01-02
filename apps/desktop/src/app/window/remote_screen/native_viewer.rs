//! Native GPUI remote screen viewer for Linux (Wayland and X11):
//! connects directly to gxserver's proxied voxl WebSocket (`/api/remoteScreen/<ticket>/ws`),
//! unpacks H.264 video stripes (decoder.rs), draws them on the graphics card (picture.rs), and forwards pointer, wheel, keyboard,
//! and clipboard events back using voxl's wire protocol. Its sound is native_sound.rs; the
//! window's top bar (top_bar.rs) controls it through `run` and hears from it in [`ViewerEvent`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use futures::{FutureExt as _, StreamExt as _, channel::mpsc as wake};
use gpui::{
    Bounds, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, px, rgb,
};
use serde_json::Value;
use tungstenite::Message;

use super::clipboard_sync::{self, ClipboardSync};
use super::decoder::{Decoder, Unpacked};
use super::key_map::{self, System};
use super::local_clipboard::{Copied, MAX_TEXT};
use super::native_keys::{HeldKeys, KeyboardGrab};
use super::native_sound::{SoundPlayer, SoundSwitch};
use super::picture::{Decoded, Picture};
use super::scroll_direction;
use super::top_bar::{ScreenCommand, ScreenInfo};

/// How near the window's edge the mouse moves a screen shown at its actual size, and the most it
/// moves in a 60th of a second. The page viewer's numbers (the vendored page's web/src/client/pointer.ts).
const ACTUAL_EDGE: f32 = 56.0;
const ACTUAL_STEP: f32 = 24.0;

pub(super) enum ViewerEvent {
    /// The screen connected, closed, or changed what it offers.
    Info(ScreenInfo),
    SoundFailed,
    /// A copy made here is too large for the shared clipboard.
    CopyTooLarge,
}

/// The connection's status and what arrived, shared between the WebSocket/decoder thread and GPUI.
struct ViewerShared {
    /// The size of a picture that arrived since the window last looked.
    new_picture: Option<(u32, u32)>,
    remote_size: (u32, u32),
    /// The last hello, without its sound.
    info: ScreenInfo,
    status: ViewerStatus,
    incoming_clipboard: VecDeque<Copied>,
    copy_too_large_there: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ViewerStatus {
    Connecting,
    Connected,
    Closed(String),
}

enum DeferredKeyEvent {
    Down(gpui::Keystroke),
    Up(gpui::Keystroke),
    Modifiers(gpui::Modifiers),
}

struct PendingPaste {
    generation: u64,
    keystroke: gpui::Keystroke,
    deferred: VecDeque<DeferredKeyEvent>,
}

pub(crate) struct NativeRemoteScreenViewer {
    focus_handle: FocusHandle,
    shared: Arc<Mutex<ViewerShared>>,
    cmd_tx: mpsc::Sender<Message>,
    stop: Arc<AtomicBool>,
    decoded: Arc<Decoded>,
    picture: Rc<RefCell<Picture>>,
    remote_size: (u32, u32),
    last_viewport: Bounds<Pixels>,
    sound: Arc<SoundSwitch>,
    /// The shared clipboard, while the screen is connected and may be controlled. Not for this
    /// computer's own screen, which has the same clipboard.
    clipboard: Option<ClipboardSync>,
    /// Pending paste waiting briefly for an async clipboard read, plus any key events buffered
    /// behind it so later typing, releases, and modifier changes stay in order.
    pending_paste: Option<PendingPaste>,
    /// Monotonic token invalidated when the viewer gives up the keyboard or disconnects.
    pending_paste_generation: u64,
    own_screen: bool,
    /// What the bar was last told.
    info: ScreenInfo,
    keys: HeldKeys,
    grab: Option<KeyboardGrab>,
    /// What the window last showed.
    status: ViewerStatus,
    /// Which device the scrolling comes from, for Reverse mouse and trackpad scrolling.
    scroll_device: scroll_direction::ScrollDevice,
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
    _focus: [gpui::Subscription; 3],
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
        let focus = focus_handle.clone();

        let shared = Arc::new(Mutex::new(ViewerShared {
            new_picture: None,
            remote_size: (0, 0),
            info: ScreenInfo::default(),
            status: ViewerStatus::Connecting,
            incoming_clipboard: VecDeque::new(),
            copy_too_large_there: false,
        }));
        let (cmd_tx, cmd_rx) = mpsc::channel::<Message>();
        let stop = Arc::new(AtomicBool::new(false));

        let sound = Arc::new(SoundSwitch::remembered());
        let sound_bg = (!own_screen).then(|| sound.clone());
        let ws_url = viewer_http_to_ws_url(&url);
        let shared_bg = shared.clone();
        let stop_bg = stop.clone();
        let decoded = Arc::new(Decoded::default());
        let decoded_bg = decoded.clone();
        // Rung for each new picture; one ring waiting is enough.
        let (ring, mut rung) = wake::channel::<()>(0);
        let mut thread = std::thread::Builder::new()
            .name("remote-screen-viewer".into())
            .spawn(move || {
                run_viewer_loop(
                    ws_url, shared_bg, decoded_bg, ring, cmd_rx, stop_bg, sound_bg,
                )
            })
            .ok();
        // The driver is taken down as the app ends, and crashes if the thread is still using it.
        cx.on_app_quit(move |viewer, cx| {
            viewer.stop.store(true, Ordering::Relaxed);
            let thread = thread.take();
            cx.background_executor().spawn(async move {
                if let Some(thread) = thread {
                    let _ = thread.join();
                }
            })
        })
        .detach();

        // Adopts a new picture as soon as it is ready, and at ~60 Hz everything else (clipboard text,
        // the status, a screen sliding under the mouse).
        let poller = cx.spawn_in(window, async move |this, cx| {
            loop {
                let mut tick = cx
                    .background_executor()
                    .timer(Duration::from_millis(16))
                    .fuse();
                futures::select_biased! {
                    _ = rung.select_next_some() => {}
                    _ = tick => {}
                }
                let keep_going = this
                    .update_in(cx, |view, window, cx| {
                        let mut sh = view.shared.lock().unwrap_or_else(|e| e.into_inner());
                        let mut changed = false;
                        let arrived: Vec<Copied> = sh.incoming_clipboard.drain(..).collect();
                        let too_large_there = std::mem::take(&mut sh.copy_too_large_there);
                        if let Some(size) = sh.new_picture.take() {
                            view.remote_size = size;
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
                        view.share_clipboard(&info, arrived, cx);
                        if too_large_there && view.clipboard.is_some() {
                            cx.emit(ViewerEvent::CopyTooLarge);
                        }
                        info.sound = view.sound.offered.load(Ordering::Relaxed);
                        if view.info.sound || info.sound {
                            info.sound_on = view.sound.on.load(Ordering::Relaxed);
                            info.volume = view.sound.volume.load(Ordering::Relaxed);
                        }
                        if info != view.info {
                            if !info.connected || info.read_only {
                                view.cancel_pending_paste();
                            }
                            view.info = info.clone();
                            cx.emit(ViewerEvent::Info(info));
                            changed = true;
                        }
                        view.follow_full_screen(window);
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
            decoded,
            picture: Rc::default(),
            remote_size: (0, 0),
            last_viewport: Bounds::default(),
            sound,
            clipboard: None,
            pending_paste: None,
            pending_paste_generation: 0,
            own_screen,
            info: ScreenInfo::default(),
            status: ViewerStatus::Connecting,
            keys: HeldKeys::default(),
            grab: None,
            scroll_device: Default::default(),
            actual_size: false,
            pan: Point::default(),
            scale_factor: window.scale_factor(),
            mouse: None,
            slid_at: Instant::now(),
            _poller: poller,
            _focus: [
                cx.on_blur(&focus, window, |viewer, _, _| viewer.let_go()),
                Self::take_shortcuts(window, cx),
                cx.observe_window_activation(window, |viewer, window, _| {
                    if !window.is_window_active() {
                        viewer.let_go();
                    }
                }),
            ],
        }
    }

    /// Something the person did, unless that computer can only be watched.
    fn send(&self, cmd: String) {
        if !self.info.read_only {
            let _ = self.cmd_tx.send(Message::Text(cmd.into()));
        }
    }

    /// Sends what was copied here, and takes what was copied there (clipboard_sync.rs).
    fn share_clipboard(&mut self, info: &ScreenInfo, arrived: Vec<Copied>, cx: &mut Context<Self>) {
        if self.own_screen
            || !info.connected
            || info.read_only
            || !info.clipboard
            || !clipboard_sync::shared()
        {
            self.clipboard = None;
            return;
        }
        let clipboard = self.clipboard.get_or_insert_with(ClipboardSync::start);
        if clipboard.look() {
            cx.emit(ViewerEvent::CopyTooLarge);
        }
        for copy in arrived {
            if clipboard.arrived(&copy) {
                clipboard.put(copy, cx);
            }
        }
        if let Some((number, copy)) = clipboard.waiting() {
            let message = match copy {
                Copied::Formatted { text, html } if info.formatted_clipboard => Message::Text(
                    format!("cf,{}", serde_json::json!({ "text": text, "html": html })).into(),
                ),
                Copied::Text(text) | Copied::Formatted { text, .. } => {
                    Message::Text(format!("c,{text}").into())
                }
                // 0x11: a PNG for the clipboard there.
                Copied::Picture(png) => {
                    let mut picture = Vec::with_capacity(png.len() + 1);
                    picture.push(0x11);
                    picture.extend_from_slice(png);
                    Message::Binary(picture.into())
                }
            };
            clipboard.sent(number);
            let _ = self.cmd_tx.send(message);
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
            ScreenCommand::ActualSize(on) => {
                self.actual_size = on;
                self.pan = Point::default();
            }
            ScreenCommand::Display(id) => {
                self.let_go();
                // Watching only does not stop the person from choosing what they watch.
                let _ = self.cmd_tx.send(Message::Text(format!("ds,{id}").into()));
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
    fn placed(&self) -> Option<(Bounds<f32>, f32)> {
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
        let Some((before, _)) = self.placed() else {
            return false;
        };
        self.pan = gpui::point(before.origin.x + dx, before.origin.y + dy);
        self.placed()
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
        let (picture, scale) = self.placed()?;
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
        let trackpad = self.scroll_device.is_trackpad(&event.delta);
        let (mut dx, mut dy) = match event.delta {
            ScrollDelta::Pixels(p) => (-p.x.as_f32() as f64, -p.y.as_f32() as f64),
            ScrollDelta::Lines(l) => (-l.x as f64 * 48.0, -l.y as f64 * 48.0),
        };
        // Only watching: the wheel moves the view, since it reaches nothing over there.
        if self.actual_size && self.info.read_only {
            if self.pan_by(-dx as f32, -dy as f32) {
                cx.notify();
            }
            return;
        }
        if scroll_direction::reversed(trackpad) {
            (dx, dy) = (-dx, -dy);
        }
        if dx.abs() > 0.01 || dy.abs() > 0.01 {
            self.send(format!("sp,{dx:.1},{dy:.1}"));
        }
    }

    /// The app's own shortcuts are for that computer too while the person types there, and they are
    /// looked up before a view gets the key.
    fn take_shortcuts(window: &mut Window, cx: &mut Context<Self>) -> gpui::Subscription {
        let viewer = cx.weak_entity();
        let own = window.window_handle();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own {
                return;
            }
            let taken = viewer.update(cx, |viewer, cx| {
                let typing = viewer.focus_handle.is_focused(window)
                    && viewer.info.connected
                    && !viewer.info.read_only;
                if typing {
                    viewer.key_down(&event.keystroke, cx);
                }
                typing
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        })
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.key_down(&event.keystroke, cx);
    }

    fn key_down(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_paste.as_mut() {
            pending
                .deferred
                .push_back(DeferredKeyEvent::Down(keystroke.clone()));
            return;
        }
        // Super+V pastes everywhere on Omarchy.
        if (keystroke.modifiers.control || keystroke.modifiers.platform)
            && keystroke.key.eq_ignore_ascii_case("v")
            && self.bring_along_and_paste(keystroke.clone(), cx)
        {
            return;
        }
        self.modifiers_now(keystroke.modifiers);
        self.with_keys(|keys, send| keys.down(keystroke, send));
    }

    /// A password manager's copy is not shared by itself, so a paste brings it along off the UI
    /// thread before forwarding the paste keystroke, capped at a brief wait so a hung clipboard
    /// owner never stalls typing or the window.
    fn bring_along_and_paste(
        &mut self,
        keystroke: gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        // Copied just now: it goes over before the paste.
        let info = self.info.clone();
        self.share_clipboard(&info, Vec::new(), cx);
        if self.clipboard.is_none() || self.pending_paste.is_some() {
            return false;
        }
        self.pending_paste_generation = self.pending_paste_generation.wrapping_add(1);
        let generation = self.pending_paste_generation;
        self.pending_paste = Some(PendingPaste {
            generation,
            keystroke,
            deferred: VecDeque::new(),
        });
        let read = cx.read_from_clipboard_async();
        let timer = cx.background_executor().timer(Duration::from_millis(150));
        cx.spawn(async move |this, cx| {
            let text = futures::select_biased! {
                result = read.fuse() => result.ok().flatten().and_then(|item| item.text()),
                _ = timer.fuse() => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_pending_paste(generation, text, cx);
            });
        })
        .detach();
        true
    }

    fn finish_pending_paste(
        &mut self,
        generation: u64,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending_paste
            .as_ref()
            .is_none_or(|pending| pending.generation != generation)
        {
            return;
        }
        let Some(pending) = self.pending_paste.take() else {
            return;
        };
        if !self.info.connected || self.info.read_only {
            return;
        }
        if let Some(text) = text
            && let Some(clipboard) = self.clipboard.as_mut().filter(|c| !c.is_there(&text))
        {
            if text.len() > MAX_TEXT {
                cx.emit(ViewerEvent::CopyTooLarge);
            } else {
                clipboard.pasted(&text);
                self.send(format!("c,{text}"));
            }
        }
        self.modifiers_now(pending.keystroke.modifiers);
        self.with_keys(|keys, send| keys.down(&pending.keystroke, send));
        self.replay_deferred_keys(pending.deferred, cx);
    }

    fn replay_deferred_keys(
        &mut self,
        mut deferred: VecDeque<DeferredKeyEvent>,
        cx: &mut Context<Self>,
    ) {
        while let Some(event) = deferred.pop_front() {
            match event {
                DeferredKeyEvent::Down(keystroke) => {
                    self.key_down(&keystroke, cx);
                    if let Some(next_pending) = self.pending_paste.as_mut() {
                        next_pending.deferred.extend(deferred);
                        return;
                    }
                }
                DeferredKeyEvent::Up(keystroke) => {
                    self.with_keys(|keys, send| keys.up(&keystroke, send));
                    self.modifiers_now(keystroke.modifiers);
                }
                DeferredKeyEvent::Modifiers(modifiers) => {
                    self.modifiers_now(modifiers);
                }
            }
        }
    }

    fn cancel_pending_paste(&mut self) {
        self.pending_paste_generation = self.pending_paste_generation.wrapping_add(1);
        self.pending_paste = None;
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(pending) = self.pending_paste.as_mut() {
            pending
                .deferred
                .push_back(DeferredKeyEvent::Up(event.keystroke.clone()));
            return;
        }
        self.with_keys(|keys, send| keys.up(&event.keystroke, send));
        self.modifiers_now(event.keystroke.modifiers);
    }

    fn handle_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if let Some(pending) = self.pending_paste.as_mut() {
            pending
                .deferred
                .push_back(DeferredKeyEvent::Modifiers(event.modifiers));
            return;
        }
        self.modifiers_now(event.modifiers);
    }

    fn modifiers_now(&mut self, modifiers: gpui::Modifiers) {
        let map = key_map::current(System::named(&self.info.os));
        self.with_keys(|keys, send| keys.modifiers(modifiers, map, send));
    }

    fn with_keys(&mut self, act: impl FnOnce(&mut HeldKeys, &mut dyn FnMut(u32, bool))) {
        let mut keys = std::mem::take(&mut self.keys);
        act(&mut keys, &mut |keysym, down| {
            self.send(format!("k,{keysym},{}", u8::from(down)))
        });
        self.keys = keys;
    }

    /// The keyboard went elsewhere, and what is let go there is never heard here.
    fn let_go(&mut self) {
        self.cancel_pending_paste();
        self.keys.forget();
        self.send("r".into());
    }

    /// In full screen the desktop's own shortcuts go over too, while the screen has the keyboard.
    fn follow_full_screen(&mut self, window: &Window) {
        let wanted = window.is_fullscreen()
            && window.is_window_active()
            && self.focus_handle.is_focused(window)
            && self.info.connected
            && !self.info.read_only;
        if !wanted {
            self.grab = None;
        } else if self.grab.is_none() {
            self.grab = KeyboardGrab::take(window);
        }
    }
}

impl Drop for NativeRemoteScreenViewer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(Message::Text("r".into()));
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
                            viewer.update(cx, |viewer, _| {
                                viewer.last_viewport = bounds;
                                viewer.scale_factor = scale_factor;
                            });
                        }
                    },
                    {
                        let viewer = cx.entity();
                        move |bounds, _, window, cx| {
                            let viewer = viewer.read(cx);
                            let Some((placed, _)) = viewer.placed() else {
                                return;
                            };
                            let placed = placed.map(px) + bounds.origin;
                            let picture = viewer.picture.clone();
                            let painted =
                                picture.borrow_mut().paint(&viewer.decoded, window, placed);
                            if let Err(error) = painted {
                                log::warn!("remote screen: picture not drawn: {error:#}");
                            }
                        }
                    },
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
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_modifiers_changed(cx.listener(Self::handle_modifiers));

        if self.remote_size != (0, 0) {
            base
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

fn run_viewer_loop(
    ws_url: String,
    shared: Arc<Mutex<ViewerShared>>,
    decoded: Arc<Decoded>,
    mut ring: wake::Sender<()>,
    cmd_rx: mpsc::Receiver<Message>,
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
    let connect_timeout = Duration::from_secs(10);
    let stream = {
        use std::net::ToSocketAddrs;
        let addrs = match (host, port).to_socket_addrs() {
            Ok(addrs) => addrs,
            Err(e) => {
                set_closed(&shared, format!("Could not resolve remote screen: {e}"));
                return;
            }
        };
        let mut connected = None;
        let mut last_err = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, connect_timeout) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        match connected {
            Some(s) => s,
            None => {
                let message = last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "no address resolved".to_string());
                set_closed(&shared, format!("Could not reach remote screen: {message}"));
                return;
            }
        }
    };
    let _ = stream.set_nodelay(true);
    // A computer further away answers the opening later than one picture takes to arrive.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    // A large picture comes in one frame, and the usual 16 MB limit would end the connection.
    let limits = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(64 << 20))
        .max_frame_size(Some(64 << 20));
    let (mut socket, _resp) =
        match tungstenite::client::client_with_config(ws_url.as_str(), stream, Some(limits)) {
            Ok(v) => v,
            Err(e) => {
                set_closed(&shared, format!("WebSocket handshake failed: {e}"));
                return;
            }
        };
    // Also the longest a click or key waits before it is sent.
    let _ = socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(4)));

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
    let mut player: Option<SoundPlayer> = None;
    let offer_sound = |offered: bool| {
        if let Some(sound) = &sound {
            sound.offered.store(offered, Ordering::Relaxed);
        }
    };

    while !stop.load(Ordering::Relaxed) {
        // Flush outgoing input commands first.
        while let Ok(cmd) = cmd_rx.try_recv() {
            if socket.send(cmd).is_err() {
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
                                let next_stripes = if parsed_stripes.is_empty() {
                                    vec![(0, h)]
                                } else {
                                    parsed_stripes
                                };
                                let geometry_changed =
                                    w != remote_w || h != remote_h || next_stripes != stripes;
                                if geometry_changed {
                                    remote_w = w;
                                    remote_h = h;
                                    stripes = next_stripes;
                                    decoders.clear();
                                    let alone = stripes.len() == 1;
                                    decoders
                                        .extend(stripes.iter().map_while(|_| Decoder::new(alone)));
                                }
                                let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                                sh.remote_size = (w, h);
                                sh.info = ScreenInfo {
                                    connected: true,
                                    ..ScreenInfo::default()
                                }
                                .with_shared(&val);
                                if geometry_changed {
                                    let _ = socket.send(Message::Text("v,1".into()));
                                }
                            }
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
                                let text = d.to_string();
                                sh.incoming_clipboard.push_back(
                                    match val.get("html").and_then(Value::as_str) {
                                        Some(html) => Copied::Formatted {
                                            text,
                                            html: html.to_string(),
                                        },
                                        None => Copied::Text(text),
                                    },
                                );
                            }
                        }
                        Some("clipTooLarge") => {
                            let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                            sh.copy_too_large_there = true;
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
                // 0x04: a PNG that was copied there.
                if data.len() > 1 && data[0] == 0x04 {
                    let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                    sh.incoming_clipboard
                        .push_back(Copied::Picture(data[1..].to_vec()));
                }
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
                    // Before unpacking it, which takes 16 ms at 4K and would look like a slow
                    // connection. Falling behind still shows: the next one is answered late.
                    let _ = socket.send(Message::Text(format!("a,{frame_id}").into()));
                    let stripe_idx = data[10] as usize;
                    let nalu = &data[16..];
                    if let (Some(dec), Some(&(sy, sh))) =
                        (decoders.get_mut(stripe_idx), stripes.get(stripe_idx))
                    {
                        let mut pixels = decoded.spare();
                        match dec.unpack(nalu, &mut pixels) {
                            Unpacked::Picture => {
                                decoded.leave(pixels, (remote_w, remote_h), sy, sh);
                                let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                                sh.new_picture = Some((remote_w, remote_h));
                                drop(sh);
                                let _ = ring.try_send(());
                            }
                            Unpacked::Nothing => {}
                            Unpacked::Restart => {
                                let _ = socket.send(Message::Text("kf".into()));
                            }
                        }
                    }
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
    }
}

fn set_closed(shared: &Arc<Mutex<ViewerShared>>, reason: String) {
    let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
    sh.status = ViewerStatus::Closed(reason);
    sh.info.connected = false;
}
