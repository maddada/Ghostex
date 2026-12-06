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
use std::time::Duration;

use gpui::{
    AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, point, px, rgb, size,
};
use serde_json::{Value, json};

#[cfg(target_os = "linux")]
use super::native_viewer::NativeRemoteScreenViewer;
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

/// Whose gxserver serves the screen.
#[derive(Clone)]
enum ScreenServer {
    ThisComputer,
    Connected(GpuiRemoteGxserverRequestTarget),
    /// A viewer address given as it is: nothing to start or stop.
    Given,
}

impl ScreenServer {
    fn post(&self, path: &str, params: &Value, timeout: Duration) -> Result<Value, String> {
        let (status, body) = match self {
            ScreenServer::ThisComputer => gxserver_post_typed_operation(path, params, timeout)?,
            ScreenServer::Connected(target) => {
                gpui_remote_gxserver_post_typed_operation(target, path, params, timeout)?
            }
            ScreenServer::Given => return Err("nothing to ask".to_string()),
        };
        if status == 404 {
            return Err("That computer's Ghostex has no remote screen.".to_string());
        }
        parse_gpui_gxserver_rpc_result(&body).map_err(|error| {
            let value = serde_json::from_str::<Value>(&body).ok();
            let code = value
                .as_ref()
                .and_then(|value| value.get("error"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Some(words) = refusal_words(code) {
                return words.to_string();
            }
            value
                .and_then(|value| {
                    value
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or(error)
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

    /// Starts (or joins) the stream at the computer's full size and answers the viewer address.
    fn start(&self) -> Result<String, String> {
        let result = self.post("/api/remoteScreenStart", &json!({}), START_TIMEOUT)?;
        let path = result
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| path.starts_with("/api/remoteScreen/"))
            .ok_or_else(|| "The computer sent an unreadable screen address.".to_string())?;
        Ok(format!("{}{path}", self.origin().unwrap_or_default()))
    }

    fn stop(&self) {
        if !matches!(self, ScreenServer::Given) {
            let _ = self.post("/api/remoteScreenStop", &json!({}), STOP_TIMEOUT);
        }
    }
}

/// What the viewer says when the computer refused the start, in the viewer's own words (the
/// server's are written for the computer it runs on).
fn refusal_words(code: &str) -> Option<&'static str> {
    Some(match code {
        "remoteScreenDeclined" => {
            "Screen sharing declined. The computer said no. Ask again when someone is there."
        }
        "remoteScreenApprovalTimeout" => {
            "No answer from the computer. Nobody allowed it in time. Close this window and try again."
        }
        "remoteScreenOff" => {
            "Remote screen is off on that computer. Turn it on in its Settings > Remote."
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
    #[cfg(not(target_os = "linux"))]
    web_view: Option<RemoteScreenWebView>,
    #[cfg(target_os = "linux")]
    native_viewer: Option<gpui::Entity<NativeRemoteScreenViewer>>,
    error: Option<String>,
}

impl Render for RemoteScreenWindowRoot {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "linux")]
        let _ = window;
        #[cfg(not(target_os = "linux"))]
        if let Some(web_view) = &self.web_view {
            web_view.place(Bounds {
                origin: point(px(0.0), px(0.0)),
                size: window.viewport_size(),
            });
        }
        let root = div().size_full().bg(rgb(0x000000));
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
                .text_color(rgb(0xd0d0d0))
                .child(error.clone()),
            None => {
                #[cfg(target_os = "linux")]
                if let Some(viewer) = &self.native_viewer {
                    return root.child(viewer.clone());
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
                Some(url) => Ok(url),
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
        address: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.waiting = false;
        match address {
            Err(error) => self.error = Some(error),
            Ok(url) => {
                #[cfg(not(target_os = "linux"))]
                match RemoteScreenWebView::new(window, &url) {
                    Ok(web_view) => self.web_view = Some(web_view),
                    Err(error) => {
                        self.error = Some(format!("The screen could not be shown: {error}"))
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    self.native_viewer =
                        Some(cx.new(|cx| NativeRemoteScreenViewer::new(url, window, cx)));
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
            #[cfg(not(target_os = "linux"))]
            web_view: None,
            #[cfg(target_os = "linux")]
            native_viewer: None,
            error: None,
        })
    });
    match opened {
        Ok(handle) => Some(handle),
        Err(error) => {
            log::warn!("remote screen window did not open: {error}");
            None
        }
    }
}
