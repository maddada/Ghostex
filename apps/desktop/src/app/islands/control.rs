//! A socket that drives the window for tests, so trying Islands out takes nobody's mouse, keyboard
//! or focus. Only in builds made on a developer's computer (see `mod.rs`), and there only when
//! `GHOSTEX_ISLANDS_CONTROL` names the socket's path. One JSON value per line, one line back once
//! it is done. Points are the window's, from its top left corner.
//!
//! {"islands":true}                    the rail's switch
//! {"open":"<sidebar session id>"}     what clicking that row opens
//! {"open_beside":"<the same>"}        what Option- or Alt-clicking it opens
//! {"page":"http://localhost:8000"}    a page beside what is focused
//! {"do":"FocusRight"}                 one of the strip's actions, or for whole strips: LaneNext,
//!                                     LanePrev, Lane 2, Overview
//! {"key":"cmd-alt-right"}             a key press
//! {"type":"hello"}                    text into whatever has the keyboard
//! {"move":{"x":1,"y":2}}  {"click":{"x":1,"y":2,"count":1,"right":false,"alt":false}}   "cmd" and
//!                                     "shift" too, which select rows
//! {"in_popup":{"click":{"x":1,"y":2}}}   a press or gesture in the popup opened last
//! {"ask_docs":"how do I ..."}        opens the Docs window and asks there
//! {"drag":{"x":1,"y":2,"to_x":3,"to_y":4,"ms":400,"hold":false}}   hold: do not let go
//! {"release":{"x":3,"y":4}}
//! {"swipe":{"x":900,"y":500,"dx":-400,"dy":0,"ms":180}}   two fingers. "rest": milliseconds they lie
//!                                     still before they lift, "hold": they do not lift, "coast": the
//!                                     system's coasting follows, as after a real throw
//! {"pinch":{"x":900,"y":500,"by":-0.6,"ms":250}}   less than 0 zooms out
//! {"wait":500}                        milliseconds
//! "state"                             where everything is, and how many frames were drawn
//! "times"                             when each frame since the last "times" was drawn, in ms

use std::io::{BufRead as _, BufReader, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use ghostex_islands_core::{Action, ContentKind, Rect};
use gpui::{
    AnyWindowHandle, AsyncApp, Context, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase,
    WeakEntity, Window, point, px,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::chats::shell_id;
use crate::GhostexGpuiApp;
use crate::app::gx_store::RowFocusOptions;

const STEP: f32 = 8.0;

static LISTENING: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static TIMES: Mutex<Vec<f64>> = Mutex::new(Vec::new());

/// The strip was drawn.
pub(super) fn count_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    if let (true, Ok(mut times)) = (LISTENING.load(Ordering::Relaxed), TIMES.lock()) {
        times.push(START.elapsed().as_secs_f64() * 1000.0);
    }
}

#[derive(Clone, Copy, Deserialize)]
struct At {
    x: f32,
    y: f32,
}

#[derive(Deserialize)]
struct Click {
    x: f32,
    y: f32,
    count: Option<usize>,
    #[serde(default)]
    right: bool,
    #[serde(default)]
    alt: bool,
    #[serde(default)]
    cmd: bool,
    #[serde(default)]
    shift: bool,
}

#[derive(Deserialize)]
struct Drag {
    x: f32,
    y: f32,
    to_x: f32,
    to_y: f32,
    #[serde(default)]
    ms: f32,
    #[serde(default)]
    hold: bool,
}

#[derive(Deserialize)]
struct Swipe {
    x: f32,
    y: f32,
    #[serde(default)]
    dx: f32,
    #[serde(default)]
    dy: f32,
    #[serde(default)]
    ms: f32,
    #[serde(default)]
    rest: f32,
    #[serde(default)]
    hold: bool,
    #[serde(default)]
    coast: bool,
}

#[derive(Deserialize)]
struct Pinch {
    x: f32,
    y: f32,
    by: f32,
    #[serde(default)]
    ms: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    Islands(bool),
    Open(String),
    OpenBeside(String),
    Page(String),
    Do(String),
    Key(String),
    Type(String),
    Move(At),
    Click(Click),
    Drag(Drag),
    Release(At),
    Swipe(Swipe),
    Pinch(Pinch),
    InPopup(Box<Command>),
    AskDocs(String),
    Wait(u64),
    State,
    Times,
    Scroll(super::control_scroll::Scroll),
    /// Drags something at a mouse's rate and notes every picture (control_pull.rs).
    Pull(super::control_pull::Pull),
    InWindow(usize, Box<Command>),
    Windows,
    /// A file with every computer's made-up list, or "" for the real ones.
    Inbox(String),
    /// Changes a made-up row every so many ms, so many times.
    InboxChurn(u64, u32),
    ShowInbox,
    /// The window's size.
    Size(f32, f32),
    /// The app's zoom (zed#39).
    Zoom(f32),
    /// "files" or "changes", in the side panel.
    View(String),
    /// A file of the project, in Files.
    File(String),
    /// The list of files over Changes, open or closed.
    ChangesMenu,
    /// One of the app's hotkeys by its id.
    Hotkey(String),
}

struct Request {
    command: Command,
    reply: mpsc::Sender<Value>,
}

/// Listens for the process's first window.
pub(crate) fn listen(window: &Window, cx: &mut Context<GhostexGpuiApp>) {
    let Some(path) = std::env::var_os("GHOSTEX_ISLANDS_CONTROL").filter(|path| !path.is_empty())
    else {
        return;
    };
    if LISTENING.swap(true, Ordering::Relaxed) {
        return;
    }
    let (sender, mut requests) = unbounded::<Request>();
    let bound = bind(std::path::Path::new(&path)).and_then(|listener| {
        std::thread::Builder::new()
            .name("islands-control".into())
            .spawn(move || serve(listener, sender))
    });
    if let Err(error) = bound {
        log::error!("the Islands test socket did not open: {error}");
        return;
    }
    let window = window.window_handle();
    cx.spawn(async move |app, cx| {
        while let Some(request) = requests.next().await {
            let answer = run(&request.command, &app, window, cx).await;
            let answer = answer.unwrap_or_else(|error| json!({ "error": error.to_string() }));
            let _ = request.reply.send(answer);
        }
    })
    .detach();
}

/// On Windows a port of this computer in the socket's place, its number in the file. A web page can
/// reach a port too, but what it sends starts with a line that is no command, which ends the connection.
#[cfg(windows)]
type Listener = std::net::TcpListener;
#[cfg(unix)]
type Listener = std::os::unix::net::UnixListener;

#[cfg(windows)]
fn bind(path: &std::path::Path) -> std::io::Result<Listener> {
    let listener = Listener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    std::fs::write(path, listener.local_addr()?.port().to_string())?;
    Ok(listener)
}

#[cfg(unix)]
fn bind(path: &std::path::Path) -> std::io::Result<Listener> {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::remove_file(path);
    let listener = Listener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn serve(listener: Listener, sender: UnboundedSender<Request>) {
    for stream in listener.incoming().flatten() {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let Ok(mut out) = stream.try_clone() else {
                return;
            };
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                let answer = match serde_json::from_str::<Command>(&line) {
                    Ok(command) => {
                        let (reply, answer) = mpsc::channel();
                        if sender.unbounded_send(Request { command, reply }).is_err() {
                            return;
                        }
                        answer
                            .recv_timeout(Duration::from_secs(60))
                            .unwrap_or_else(|_| json!({ "error": "no answer" }))
                    }
                    Err(_) if cfg!(windows) => return,
                    Err(error) => json!({ "error": error.to_string() }),
                };
                if writeln!(out, "{answer}").is_err() {
                    return;
                }
            }
        });
    }
}

fn action(name: &str) -> Option<Action> {
    Some(match name {
        "FocusLeft" => Action::FocusLeft,
        "FocusRight" => Action::FocusRight,
        "FocusUp" => Action::FocusUp,
        "FocusDown" => Action::FocusDown,
        "MoveLeft" => Action::MoveLeft,
        "MoveRight" => Action::MoveRight,
        "MoveUp" => Action::MoveUp,
        "MoveDown" => Action::MoveDown,
        "Merge" => Action::Merge,
        "NextTab" => Action::NextTab,
        "PrevTab" => Action::PrevTab,
        "Close" => Action::Close,
        "ToggleFill" => Action::ToggleFill,
        "LaneNext" => Action::LaneNext,
        "LanePrev" => Action::LanePrev,
        "Overview" => Action::ToggleOverview,
        _ => Action::Lane(counted(name.strip_prefix("Lane ")?)?),
    })
}

/// A lane by its number, the first being 1, as its index.
fn counted(number: &str) -> Option<usize> {
    number.trim().parse::<usize>().ok()?.checked_sub(1)
}

fn moved(at: At, pressed: bool) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(at.x), px(at.y)),
        pressed_button: pressed.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    })
}

fn down(at: At, button: MouseButton, click_count: usize, alt: bool) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position: point(px(at.x), px(at.y)),
        modifiers: Modifiers {
            alt,
            ..Default::default()
        },
        click_count,
        first_mouse: false,
    })
}

fn up(at: At, button: MouseButton, click_count: usize, alt: bool) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position: point(px(at.x), px(at.y)),
        modifiers: Modifiers {
            alt,
            ..Default::default()
        },
        click_count,
    })
}

fn holding(mut event: PlatformInput, held: Modifiers) -> PlatformInput {
    match &mut event {
        PlatformInput::MouseDown(event) => event.modifiers = held,
        PlatformInput::MouseUp(event) => event.modifiers = held,
        _ => {}
    }
    event
}

fn scrolled(at: At, dx: f32, dy: f32, touch_phase: TouchPhase) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: point(px(at.x), px(at.y)),
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        touch_phase,
        ..Default::default()
    })
}

fn pinched(at: At, delta: f32, phase: TouchPhase) -> PlatformInput {
    PlatformInput::Pinch(PinchEvent {
        position: point(px(at.x), px(at.y)),
        delta,
        modifiers: Modifiers::default(),
        phase,
    })
}

/// What a command puts through the window's own event path, each after a pause.
fn events(command: &Command) -> Vec<(f32, PlatformInput)> {
    let steps = |ms: f32| (ms / STEP).round().max(4.0) as usize;
    match *command {
        Command::Move(at) => vec![(0.0, moved(at, false))],
        Command::Click(Click {
            x,
            y,
            count,
            right,
            alt,
            cmd,
            shift,
        }) => {
            let held = Modifiers {
                alt,
                platform: cmd,
                shift,
                ..Modifiers::default()
            };
            let at = At { x, y };
            let button = if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            };
            let mut events = vec![(0.0, moved(at, false))];
            for n in 1..=count.unwrap_or(1) {
                events.push((30.0, holding(down(at, button, n, alt), held)));
                events.push((30.0, holding(up(at, button, n, alt), held)));
            }
            events
        }
        Command::Drag(ref drag) => {
            let from = At {
                x: drag.x,
                y: drag.y,
            };
            let to = At {
                x: drag.to_x,
                y: drag.to_y,
            };
            let n = steps(drag.ms.max(120.0));
            let mut events = vec![
                (0.0, moved(from, false)),
                (30.0, down(from, MouseButton::Left, 1, false)),
            ];
            for i in 1..=n {
                let t = i as f32 / n as f32;
                let at = At {
                    x: from.x + (to.x - from.x) * t,
                    y: from.y + (to.y - from.y) * t,
                };
                events.push((STEP, moved(at, true)));
            }
            if !drag.hold {
                events.push((250.0, up(to, MouseButton::Left, 1, false)));
            }
            events
        }
        Command::Release(at) => vec![(0.0, up(at, MouseButton::Left, 1, false))],
        Command::Swipe(Swipe {
            x,
            y,
            dx,
            dy,
            ms,
            rest,
            hold,
            coast,
        }) => {
            let at = At { x, y };
            let n = steps(ms.max(60.0));
            let mut events = vec![
                (0.0, moved(at, false)),
                (0.0, scrolled(at, 0.0, 0.0, TouchPhase::Started)),
            ];
            let (mut dx, mut dy) = (dx / n as f32, dy / n as f32);
            for _ in 0..n {
                events.push((STEP, scrolled(at, dx, dy, TouchPhase::Moved)));
            }
            if hold {
                return events;
            }
            events.push((STEP + rest, scrolled(at, 0.0, 0.0, TouchPhase::Ended)));
            while coast && dx.hypot(dy) > 0.1 {
                (dx, dy) = (dx * 0.975, dy * 0.975);
                events.push((STEP, scrolled(at, dx, dy, TouchPhase::Moved)));
            }
            events
        }
        Command::Pinch(Pinch { x, y, by, ms }) => {
            let at = At { x, y };
            let n = steps(ms.max(60.0));
            let mut events = vec![
                (0.0, moved(at, false)),
                (0.0, pinched(at, 0.0, TouchPhase::Started)),
            ];
            events.extend((0..n).map(|_| (STEP, pinched(at, by / n as f32, TouchPhase::Moved))));
            events.push((STEP, pinched(at, 0.0, TouchPhase::Ended)));
            events
        }
        _ => Vec::new(),
    }
}

async fn run(
    command: &Command,
    app: &WeakEntity<GhostexGpuiApp>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> anyhow::Result<Value> {
    let did = json!({ "ok": true });
    match command {
        Command::Islands(on) => {
            app.update(cx, |app, cx| app.set_islands_on(*on, cx))?;
            Ok(did)
        }
        Command::Open(row) | Command::OpenBeside(row) => {
            let beside = matches!(command, Command::OpenBeside(_));
            let known = app.update(cx, |app, cx| {
                app.note_row_click(row, beside);
                app.gx_store_focus_session_row(row, RowFocusOptions::default(), cx)
            })?;
            Ok(json!({ "ok": known }))
        }
        Command::Page(url) => {
            let opened = app.update(cx, |app, cx| {
                let project = app.island_page_project()?;
                let reuse = crate::app::model::GpuiBrowserRendererOpenReuse::None;
                let near = super::page_links::Near::Island(None);
                app.islands_open_page(project, url.clone(), reuse, near, true, cx)
            })?;
            Ok(json!({ "ok": opened.is_some() }))
        }
        Command::Do(name) => {
            let stage = app.update(cx, |app, cx| app.islands_stage(cx))?;
            let action = action(name).ok_or_else(|| anyhow::anyhow!("no such action"))?;
            let done = stage.update(cx, |stage, cx| stage.act(action, cx));
            Ok(json!({ "ok": done }))
        }
        Command::Key(key) => {
            let os = cx.update(|cx| cx.platform_info().os);
            let key = Keystroke::parse_with_os(key, os)?;
            window.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx))?;
            Ok(did)
        }
        Command::Type(text) => {
            for letter in text.chars() {
                let key = Keystroke {
                    key: match letter {
                        ' ' => "space".into(),
                        letter => letter.to_lowercase().collect(),
                    },
                    key_char: Some(letter.into()),
                    modifiers: Modifiers::default(),
                };
                window.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx))?;
            }
            Ok(did)
        }
        Command::InPopup(command) => {
            let popup = app.update(cx, |app, _| {
                app.session_popups.iter().last().map(|popup| popup.window)
            })?;
            let popup = popup.ok_or_else(|| anyhow::anyhow!("no popup is open"))?;
            Box::pin(run(command, app, popup, cx)).await
        }
        Command::AskDocs(question) => {
            app.update(cx, |app, cx| app.open_docs_window(None, None, cx))?;
            pause(800.0, cx).await;
            app.update(cx, |app, cx| {
                app.ask_ghostex_ai_from_docs(question.clone(), cx)
            })?;
            Ok(did)
        }
        Command::Wait(ms) => {
            pause(*ms as f32, cx).await;
            Ok(did)
        }
        Command::Times => Ok(json!(
            TIMES
                .lock()
                .map(|mut times| std::mem::take(&mut *times))
                .unwrap_or_default()
        )),
        Command::State => app.update(cx, |app, cx| app.islands_state(cx)),
        Command::Scroll(plan) => {
            let plan = plan.clone();
            let (wait, result) = window.update(cx, |_, window, cx| {
                super::control_scroll::start(plan, window, cx)
            })?;
            let _ = wait.await;
            // The last frame's own numbers.
            pause(60.0, cx).await;
            Ok(result())
        }
        Command::Pull(plan) => {
            let stage = app.update(cx, |app, cx| app.islands_stage(cx))?;
            super::control_pull::run(plan, stage, window, cx).await
        }
        Command::Windows => cx.update(|cx| {
            Ok(json!(
                cx.windows()
                    .iter()
                    .map(|own| {
                        let size = own.update(cx, |_, window, _| {
                            let size = window.viewport_size();
                            json!([size.width.as_f32(), size.height.as_f32()])
                        });
                        json!({ "size": size.unwrap_or_default(), "main": *own == window })
                    })
                    .collect::<Vec<_>>()
            ))
        }),
        Command::InWindow(index, command) => {
            let own = cx.update(|cx| match index {
                // The largest window that is not the main one.
                99 => (cx.windows().into_iter().filter(|own| *own != window)).max_by_key(|own| {
                    let size = own.update(cx, |_, window, _| window.viewport_size());
                    size.map_or(0, |size| {
                        (size.width.as_f32() * size.height.as_f32()) as u64
                    })
                }),
                _ => cx.windows().get(*index).copied(),
            });
            let own = own.ok_or_else(|| anyhow::anyhow!("no such window"))?;
            Box::pin(run(command, app, own, cx)).await
        }
        Command::Inbox(path) => {
            let lists = match path.as_str() {
                "" => None,
                path => Some(serde_json::from_slice(&std::fs::read(path)?)?),
            };
            app.update(cx, |app, cx| app.gx_store_fake_inbox(lists, cx))?;
            Ok(did)
        }
        Command::InboxChurn(every, times) => {
            let (every, times, app) = (*every, *times, app.clone());
            cx.spawn(async move |cx| {
                for turn in 0..times {
                    pause(every as f32, cx).await;
                    let _ = app.update(cx, |app, cx| app.gx_store_churn_fake_inbox(turn, cx));
                }
            })
            .detach();
            Ok(did)
        }
        Command::ShowInbox => {
            app.update(cx, |app, cx| app.show_inbox_page(cx))?;
            Ok(did)
        }
        Command::Size(width, height) => {
            let size = gpui::size(px(*width), px(*height));
            window.update(cx, |_, window, _| window.resize(size))?;
            Ok(did)
        }
        Command::Zoom(zoom) => {
            app.update(cx, |_, cx| (**cx).set_zoom(*zoom))?;
            Ok(did)
        }
        Command::View(name) => {
            let mode = match name.as_str() {
                "changes" => crate::app::model::TitlebarMode::Changes,
                _ => crate::app::model::TitlebarMode::Manage,
            };
            let app = app.upgrade().ok_or_else(|| anyhow::anyhow!("closed"))?;
            window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.open_view_tab(mode, window, cx);
                })
            })?;
            Ok(did)
        }
        Command::File(path) => {
            app.update(cx, |app, cx| {
                app.native_docs_open_external(path.clone(), cx)
            })?;
            Ok(did)
        }
        Command::ChangesMenu => {
            app.update(cx, |app, cx| {
                if let Some(view) = &app.native_changes {
                    view.update(cx, |view, cx| {
                        view.jump_open = !view.jump_open;
                        cx.notify();
                    });
                }
            })?;
            Ok(did)
        }
        Command::Hotkey(id) => {
            let app = app.upgrade().ok_or_else(|| anyhow::anyhow!("closed"))?;
            let known = window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.run_configured_ghostex_hotkey(id, window, cx)
                })
            })?;
            Ok(json!({ "ok": known }))
        }
        gesture => {
            // By the clock, so a gesture lasts its time however busy the app is.
            let started = Instant::now();
            let mut due = 0.0;
            for (after, event) in events(gesture) {
                due += after;
                pause(due - started.elapsed().as_secs_f32() * 1000.0, cx).await;
                window.update(cx, |_, window, cx| {
                    window.dispatch_event(event, cx);
                })?;
            }
            Ok(did)
        }
    }
}

async fn pause(ms: f32, cx: &mut AsyncApp) {
    if ms > 0.0 {
        cx.background_executor()
            .timer(Duration::from_secs_f32(ms / 1000.0))
            .await;
    }
}

impl GhostexGpuiApp {
    /// In the window's points, like the commands.
    fn islands_state(&self, cx: &gpui::App) -> Value {
        let mut state = json!({
            "on": self.islands_on(),
            "offered": self.islands_offered(),
            "frames": FRAMES.load(Ordering::Relaxed),
        });
        let popups = self.session_popups.iter().map(|popup| {
            let tabs = popup.keys_in_order().into_iter().map(|key| {
                let shell = self.session_popup_shell_session(&key);
                json!({
                    "session": key.to_sidebar_session_id(),
                    "on_show": popup.visible_keys().contains(&key),
                    "drawn": shell.is_some_and(|shell| match self.is_island_shell_session(shell) {
                        true => self.render_popped_out(shell, cx).is_some(),
                        false => true,
                    }),
                    "of_flow": shell.is_some_and(|shell| self.is_island_shell_session(shell)),
                    "in_step": self.popped_out_in_step(&key),
                })
            });
            json!({ "pinned": popup.pinned, "tabs": tabs.collect::<Vec<_>>() })
        });
        state["popups"] = popups.collect();
        let Some(stage) = self.islands.stage.as_ref().map(|stage| stage.read(cx)) else {
            return state;
        };
        let place = |r: Rect| {
            json!([
                stage.origin.x.as_f32() + r.x,
                stage.origin.y.as_f32() + r.y,
                r.w,
                r.h
            ])
        };
        let frame = stage.scene.frame();
        let lanes = &stage.scene.lanes;
        let focused = stage.scene.focused().map(|tile| tile.id);
        let rows = lanes.list().iter().map(|lane| {
            let row = frame.rows.iter().find(|row| row.lane == lane.id);
            json!({
                "lane": lane.id.0,
                "name": lane.name,
                "ungrouped": lane.ungrouped,
                "in_view": lanes.current().is_some_and(|current| current.id == lane.id),
                "islands": lane.tiles().count(),
                "at": row.map(|row| place(row.rect)),
                "name_at": row.and_then(|row| row.label).map(place),
            })
        });
        let islands = frame.islands.iter().map(|island| {
            let tabs = lanes.tile(island.tile).map(|tile| {
                tile.tabs
                    .iter()
                    .map(|tab| {
                        json!({
                            "session": self.islands.contents.key(tab.content.id)
                                .map(|key| key.to_sidebar_session_id()),
                            "title": stage.face(tab.content.id).map(|face| face.title.to_string()),
                            "live": self.islands.chats.contains_key(&tab.content.id)
                                || self.island_terminal_record(shell_id(tab.content.id)).is_some()
                                || self.island_page_surface(tab.content.id).is_some(),
                            "page": self.islands.contents.page(tab.content.id)
                                .and_then(|page| self.island_page_tab(page))
                                .map(|tab| tab.url.clone()),
                            "terminal": tab.content.kind == ContentKind::Terminal,
                        })
                    })
                    .collect::<Vec<_>>()
            });
            json!({
                "island": island.tile.0,
                "lane": island.lane.0,
                "scale": island.scale,
                "at": place(island.rect),
                "whole": island.whole,
                "closing": island.closing,
                "opacity": island.opacity,
                "focused": focused == Some(island.tile),
                "tabs": tabs,
            })
        });
        let gaps = stage.scene.gaps();
        state["view"] = place(stage.scene.view());
        state["moving"] = json!(stage.driver.moving);
        state["open"] = json!(lanes.contents().count());
        state["overview"] = json!(frame.overview);
        state["inbox"] = json!(self.islands_inbox().is_some());
        state["fullPage"] = json!(self.islands_full_page().map(|page| page.slug()));
        state["lanes"] = rows.collect();
        state["islands"] = islands.collect();
        state["gaps"] = gaps.into_iter().map(|(_, gap)| place(gap)).collect();
        state
    }
}
