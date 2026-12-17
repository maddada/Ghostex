//! The remote screen window: one computer's screen, and nothing else, in a window of its own.
//!
//! CDXC:RemoteScreen 2026-11-27 DECISION: the user chose that a remote screen opens in its own
//! window (Q5111), and for the spike the window holds only the screen with the window's normal
//! title bar and close: any toolbar, control or menu waits for a Live page the user approves.
//! The app starts the stream on the computer's gxserver (`/api/remoteScreenStart`, this computer's
//! or a connected one's through its tunnel), shows the viewer address it answers in the system web
//! view (web_view.rs), and closing the window ends the stream (`/api/remoteScreenStop`). It is
//! opened by `ghostex screen open`, and since 2026-12-06 by Open screen on a connected computer
//! (app/remote_screen_state.rs).
//!
//! CDXC:RemoteScreen 2026-12-06 WHY: the computer can hold the start for up to a minute while
//! someone there answers the ask-once prompt, so the window opens at once with a "Waiting for
//! approval" card and the screen replaces it when the computer answers; a window closed while it
//! waits stops the stream the late answer started.
//!
//! CDXC:RemoteScreen 2026-12-06 WHY: while the computer's lock screen is up the stream shows
//! nothing useful, so a strip above the screen says so, from the `locked` of the status the app
//! keeps for that computer (app/remote_screen_state.rs), in the phone's words. It is a row of its
//! own above the screen, never drawn over it: the macOS and Windows web view covers anything drawn
//! under it.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked that the viewer always says why a screen
//! is not connecting and what to approve on the other computer, with "something i can share with
//! my agent to fix". A start that failed shows the computer's own title and steps in place of the
//! screen, and a screen that opened without control shows them in a strip above it, both with
//! Copy fix steps (the computer's `fixSteps`, server/src/remote_screen/diagnose.rs). The phone
//! shows the same (its src/screens/RemoteScreenScreen.tsx).
use std::cell::RefCell;
use std::time::Duration;

use gpui::{
    AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, point, px, rgb, size,
};
use serde_json::{Value, json};

#[cfg(target_os = "linux")]
use super::native_viewer::NativeRemoteScreenViewer;
#[cfg(not(target_os = "linux"))]
use super::shared_bar::{LOCKED_STRIP_HEIGHT, PROBLEM_STRIP_HEIGHT};
use super::shared_bar::{locked_strip, problem_card, problem_strip};
#[cfg(not(target_os = "linux"))]
use super::web_view::RemoteScreenWebView;
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_local_gxserver_api_port, gpui_remote_gxserver_post_typed_operation,
    gxserver_post_typed_operation, parse_gpui_gxserver_rpc_result,
};
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// The computer waits up to 60 s for the ask-once answer, then up to 15 s for the helper.
const START_TIMEOUT: Duration = Duration::from_secs(80);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_WIDTH: f32 = 1280.0;
const DEFAULT_HEIGHT: f32 = 760.0;

thread_local! {
    /// The open remote screen windows, told to draw again when a computer's status changes.
    static OPEN_WINDOWS: RefCell<Vec<gpui::WindowHandle<RemoteScreenWindowRoot>>> =
        const { RefCell::new(Vec::new()) };
}

/// A computer's Remote screen status changed: every open remote screen window draws again (its
/// locked strip). Windows that closed are dropped.
pub(crate) fn notify_remote_screen_windows(cx: &mut gpui::App) {
    let windows = OPEN_WINDOWS.with(|open| open.borrow().clone());
    let open: Vec<_> = windows
        .into_iter()
        .filter(|handle| handle.update(cx, |_, _, cx| cx.notify()).is_ok())
        .collect();
    OPEN_WINDOWS.with(|windows| *windows.borrow_mut() = open);
}

/// Whose gxserver serves the screen.
#[derive(Clone)]
enum ScreenServer {
    ThisComputer,
    Connected(GpuiRemoteGxserverRequestTarget),
    /// A viewer address given as it is: nothing to start or stop.
    Given,
}

impl ScreenServer {
    /// Which computer's status this window follows (app/remote_screen_state.rs keys): `""` for
    /// this computer, the machine id for a connected one, none for a given address.
    fn status_key(&self) -> Option<String> {
        match self {
            ScreenServer::ThisComputer => Some(String::new()),
            ScreenServer::Connected(target) => Some(target.machine_id.clone()),
            ScreenServer::Given => None,
        }
    }

    fn post(&self, path: &str, params: &Value, timeout: Duration) -> Result<Value, ScreenProblem> {
        let (status, body) = match self {
            ScreenServer::ThisComputer => gxserver_post_typed_operation(path, params, timeout)
                .map_err(ScreenProblem::plain)?,
            ScreenServer::Connected(target) => {
                gpui_remote_gxserver_post_typed_operation(target, path, params, timeout)
                    .map_err(ScreenProblem::plain)?
            }
            ScreenServer::Given => return Err(ScreenProblem::plain("nothing to ask".to_string())),
        };
        if status == 404 {
            return Err(ScreenProblem::plain(
                "That computer's Ghostex has no remote screen.".to_string(),
            ));
        }
        parse_gpui_gxserver_rpc_result(&body).map_err(|error| {
            let value = serde_json::from_str::<Value>(&body).ok();
            // A computer new enough to say why answers the problem's own title and steps.
            if let Some(problem) = value.as_ref().and_then(ScreenProblem::from_json) {
                return problem;
            }
            let code = value
                .as_ref()
                .and_then(|value| value.get("error"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Some(words) = refusal_words(code) {
                return ScreenProblem::plain(words.to_string());
            }
            ScreenProblem::plain(
                value
                    .and_then(|value| {
                        value
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or(error),
            )
        })
    }

    /// The loopback origin that reaches this server's gxserver from here.
    fn origin(&self) -> Option<String> {
        match self {
            ScreenServer::ThisComputer => Some(format!(
                "http://127.0.0.1:{}",
                gpui_local_gxserver_api_port()
            )),
            ScreenServer::Connected(target) => {
                Some(format!("http://127.0.0.1:{}", target.local_port))
            }
            ScreenServer::Given => None,
        }
    }

    /// Starts (or joins) the stream at the computer's full size and answers the viewer address,
    /// with what works only in part there (watch without control).
    fn start(&self) -> Result<ScreenStart, ScreenProblem> {
        let result = self.post("/api/remoteScreenStart", &json!({}), START_TIMEOUT)?;
        let path = result
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| path.starts_with("/api/remoteScreen/"))
            .ok_or_else(|| {
                ScreenProblem::plain("The computer sent an unreadable screen address.".to_string())
            })?;
        let problems = result
            .get("problems")
            .and_then(Value::as_array)
            .map(|problems| {
                problems
                    .iter()
                    .filter_map(ScreenProblem::from_json)
                    .collect()
            })
            .unwrap_or_default();
        Ok(ScreenStart {
            url: format!("{}{path}", self.origin().unwrap_or_default()),
            problems,
        })
    }

    fn stop(&self) {
        if !matches!(self, ScreenServer::Given) {
            let _ = self.post("/api/remoteScreenStop", &json!({}), STOP_TIMEOUT);
        }
    }
}

/// The stream's address, and what works only in part there.
struct ScreenStart {
    url: String,
    problems: Vec<ScreenProblem>,
}

/// Why the screen did not open, or opened without control: the computer's own title and steps
/// (server/src/remote_screen/diagnose.rs) and the text Copy fix steps copies, or one line from an
/// older computer or a failed request.
#[derive(Clone)]
pub(crate) struct ScreenProblem {
    pub(crate) title: String,
    pub(crate) steps: String,
    pub(crate) fix_steps: Option<String>,
}

impl ScreenProblem {
    fn plain(title: String) -> Self {
        Self {
            title,
            steps: String::new(),
            fix_steps: None,
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Some(Self {
            title: text("title")?,
            steps: text("steps").unwrap_or_default(),
            fix_steps: text("fixSteps"),
        })
    }
}

/// What the viewer says when the computer refused the start, in the viewer's own words (the
/// server's are written for the computer it runs on).
fn refusal_words(code: &str) -> Option<&'static str> {
    Some(match code {
        "remoteScreenDeclined" => {
            "Remote screen declined. The computer said no. Ask again when someone is there."
        }
        "remoteScreenApprovalTimeout" => {
            "No answer from the computer. Nobody allowed it in time. Close this window and try again."
        }
        "remoteScreenOff" => {
            "Remote screen is off on that computer. Turn it on in its Settings > Devices."
        }
        "remoteScreenHelperMissing" => {
            "That computer's Ghostex can't share its screen. Update Ghostex there and try again."
        }
        _ => return None,
    })
}

struct RemoteScreenWindowRoot {
    /// The computer has not answered the start yet (it may be asking someone there).
    waiting: bool,
    /// Whose status says the computer is locked ([`ScreenServer::status_key`]).
    status_key: Option<String>,
    #[cfg(not(target_os = "linux"))]
    web_view: Option<RemoteScreenWebView>,
    #[cfg(target_os = "linux")]
    native_viewer: Option<gpui::Entity<NativeRemoteScreenViewer>>,
    /// This computer viewing itself: sound played here would be captured and played again, so its
    /// viewer offers none.
    own_screen: bool,
    error: Option<ScreenProblem>,
    /// What works only in part on the open screen, shown above it.
    partial: Option<ScreenProblem>,
    /// Copy fix steps was clicked (its label says Copied).
    copied: bool,
}

impl Render for RemoteScreenWindowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = !self.waiting
            && self.error.is_none()
            && self
                .status_key
                .as_deref()
                .is_some_and(crate::app::remote_screen_state::remote_screen_locked);
        #[cfg(target_os = "linux")]
        let _ = window;
        #[cfg(not(target_os = "linux"))]
        if let Some(web_view) = &self.web_view {
            // The web view sits under the locked and problem strips, never over them.
            let strip = if locked { LOCKED_STRIP_HEIGHT } else { 0.0 }
                + if self.partial.is_some() {
                    PROBLEM_STRIP_HEIGHT
                } else {
                    0.0
                };
            let viewport = window.viewport_size();
            web_view.place(Bounds {
                origin: point(px(0.0), px(strip)),
                size: size(
                    viewport.width,
                    px((f32::from(viewport.height) - strip).max(0.0)),
                ),
            });
        }
        let copied = self.copied;
        let on_copy = |fix_steps: String| {
            cx.listener(move |root: &mut Self, _: &gpui::ClickEvent, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(fix_steps.clone()));
                root.copied = true;
                cx.notify();
            })
        };
        let root = div().size_full().bg(rgb(0x000000));
        let root = if locked || self.partial.is_some() {
            root.flex().flex_col()
        } else {
            root
        };
        let root = if locked {
            root.child(locked_strip())
        } else {
            root
        };
        let root = match &self.partial {
            Some(problem) if !self.waiting && self.error.is_none() => root.child(problem_strip(
                &problem.title,
                &problem.steps,
                problem
                    .fix_steps
                    .clone()
                    .map(|fix_steps| (copied, on_copy(fix_steps))),
            )),
            _ => root,
        };
        if self.waiting {
            return root
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_color(rgb(0xd0d0d0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Waiting for approval"),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(0x9a9da6))
                        .child("Someone at the computer needs to allow this. The screen shows here once they do."),
                );
        }
        match &self.error {
            Some(error) => root
                .flex()
                .items_center()
                .justify_center()
                .child(problem_card(
                    &error.title,
                    &error.steps,
                    error
                        .fix_steps
                        .clone()
                        .map(|fix_steps| (copied, on_copy(fix_steps))),
                )),
            None => {
                #[cfg(target_os = "linux")]
                if let Some(viewer) = &self.native_viewer {
                    return root.child(div().flex_1().min_h_0().w_full().child(viewer.clone()));
                }
                root
            }
        }
    }
}

impl GhostexGpuiApp {
    /// `openRemoteScreen`: opens the window at once and starts the stream on that computer (or
    /// takes `viewer_url` as it is); the computer's answer shows in the window. Only a computer
    /// that is not connected comes back to the caller as an error.
    pub(crate) fn open_remote_screen_window(
        &mut self,
        machine_id: Option<String>,
        viewer_url: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        #[cfg(not(target_os = "linux"))]
        let supported = RemoteScreenWebView::SUPPORTED;
        #[cfg(target_os = "linux")]
        let supported = true;
        if !supported {
            return Err(
                "The remote screen window is not available on this platform yet.".to_string(),
            );
        }
        let (server, title) = match (&viewer_url, &machine_id) {
            (Some(_), _) => (ScreenServer::Given, "Remote screen".to_string()),
            (None, Some(machine_id)) => {
                let target = self
                    .gpui_remote_gxserver_request_target(machine_id)
                    .ok_or_else(|| "Connect to that computer first.".to_string())?;
                (
                    ScreenServer::Connected(target),
                    format!(
                        "{} screen",
                        crate::app::remote_conn::app_update::remote_machine_name(machine_id)
                    ),
                )
            }
            (None, None) => (
                ScreenServer::ThisComputer,
                "This computer's screen".to_string(),
            ),
        };
        let background = cx.background_executor().clone();
        let closed = std::rc::Rc::new(std::cell::Cell::new(false));
        let started = std::rc::Rc::new(std::cell::Cell::new(false));
        let handle = open_window(title, server.clone(), closed.clone(), started.clone(), cx);
        let viewer_url_given = viewer_url.clone();
        cx.spawn(async move |_this, cx| {
            let starter = server.clone();
            let address = match viewer_url {
                Some(url) => Ok(ScreenStart {
                    url,
                    problems: Vec::new(),
                }),
                None => background.spawn(async move { starter.start() }).await,
            };
            if closed.get() {
                // Closed while the computer was asking: the stream it then started has no viewer.
                if address.is_ok() && viewer_url_given.is_none() {
                    background.spawn(async move { server.stop() }).detach();
                }
                return;
            }
            started.set(address.is_ok() && viewer_url_given.is_none());
            if let Some(handle) = handle {
                let _ = handle.update(cx, |root, window, cx| root.attach(address, window, cx));
            }
        })
        .detach();
        Ok(())
    }
}

impl RemoteScreenWindowRoot {
    /// The computer answered: the screen, or why there is none.
    fn attach(
        &mut self,
        address: Result<ScreenStart, ScreenProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.waiting = false;
        match address {
            Err(error) => {
                log::warn!(
                    "remote screen did not open: {} {}",
                    error.title,
                    error.steps
                );
                self.error = Some(error);
            }
            Ok(ScreenStart { url, problems }) => {
                if let Some(problem) = problems.first() {
                    log::warn!(
                        "remote screen opened in part: {} {}",
                        problem.title,
                        problem.steps
                    );
                }
                self.partial = problems.into_iter().next();
                #[cfg(not(target_os = "linux"))]
                let url = if self.own_screen {
                    format!("{url}?sound=off")
                } else {
                    url
                };
                #[cfg(not(target_os = "linux"))]
                match RemoteScreenWebView::new(window, &url) {
                    Ok(web_view) => self.web_view = Some(web_view),
                    Err(error) => {
                        self.error = Some(ScreenProblem::plain(format!(
                            "The screen could not be shown: {error}"
                        )))
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    let own_screen = self.own_screen;
                    self.native_viewer = Some(
                        cx.new(|cx| NativeRemoteScreenViewer::new(url, own_screen, window, cx)),
                    );
                }
            }
        }
        cx.notify();
    }
}

/// Opens the window with its waiting card. Closing it marks `closed` and, once this window
/// `started` the stream, stops it there.
fn open_window(
    title: String,
    server: ScreenServer,
    closed: std::rc::Rc<std::cell::Cell<bool>>,
    started: std::rc::Rc<std::cell::Cell<bool>>,
    cx: &mut gpui::App,
) -> Option<gpui::WindowHandle<RemoteScreenWindowRoot>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.clone().into()),
            appears_transparent: false,
            traffic_light_position: None,
        }),
        window_min_size: Some(size(px(480.0), px(300.0))),
        app_id: crate::gpui_platform_window_app_id(),
        icon: crate::gpui_platform_window_icon(),
        focus: true,
        show: true,
        ..Default::default()
    };
    let status_key = server.status_key();
    let own_screen = matches!(server, ScreenServer::ThisComputer);
    let opened = cx.open_window(options, move |window, cx| {
        window.set_window_title(&title);
        // The window's own close ends the stream on that computer, off the main thread.
        window.on_window_should_close(cx, move |_, cx| {
            closed.set(true);
            if started.get() {
                let server = server.clone();
                cx.background_executor()
                    .spawn(async move { server.stop() })
                    .detach();
            }
            true
        });
        cx.new(|_| RemoteScreenWindowRoot {
            waiting: true,
            status_key,
            #[cfg(not(target_os = "linux"))]
            web_view: None,
            #[cfg(target_os = "linux")]
            native_viewer: None,
            own_screen,
            error: None,
            partial: None,
            copied: false,
        })
    });
    match opened {
        Ok(handle) => {
            OPEN_WINDOWS.with(|open| open.borrow_mut().push(handle));
            Some(handle)
        }
        Err(error) => {
            log::warn!("remote screen window did not open: {error}");
            None
        }
    }
}
