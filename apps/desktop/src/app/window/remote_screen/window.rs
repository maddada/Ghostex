//! The remote screen window: one computer's screen, in a window of its own, under a top bar that
//! holds its name and controls (top_bar.rs).
//!
//! CDXC:RemoteScreen 2026-11-27 DECISION: the user chose that a remote screen opens in its own
//! window (Q5111). Any new control in it waits for a Live page the user approves; the top bar and
//! what is in it were approved on 2026-12-17 (top_bar.rs).
//!
//! The app starts the stream on the computer's gxserver (`/api/remoteScreenStart`, this computer's
//! or a connected one's through its tunnel), shows the viewer address it answers in the system web
//! view (web_view.rs), and closing the window ends its own viewer (`/api/remoteScreenLeave`,
//! or `/api/remoteScreenStop` on an older computer). It is opened by `ghostex screen open`, and since
//! 2026-12-06 by Open screen on a connected computer (app/remote_screen_state.rs).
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
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Styled as _, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, point, prelude::FluentBuilder as _, px, rgb, size,
};
use serde_json::{Value, json};

#[cfg(not(target_os = "linux"))]
use super::files_panel::FILES_PANEL_WIDTH;
use super::files_panel::{FilesEvent, FilesPanel};
use super::key_map::{self, System};
use super::keys_dialog::{KeysDialog, KeysDialogEvent};
#[cfg(target_os = "linux")]
use super::native_viewer::{NativeRemoteScreenViewer, ViewerEvent};
#[cfg(not(target_os = "linux"))]
use super::page_clipboard::PageClipboard;
use super::screen_link::ScreenLink;
use super::scroll_direction;
use super::shared_bar::{LOCKED_STRIP_HEIGHT, PROBLEM_STRIP_HEIGHT};
use super::shared_bar::{locked_strip, problem_card, problem_strip};
use super::top_bar::{BarEvent, ScreenBar, ScreenCommand, TOP_BAR_HEIGHT, TRAFFIC_LIGHTS};
#[cfg(not(target_os = "linux"))]
use super::{top_bar::ScreenInfo, web_view::RemoteScreenWebView};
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
/// The top bar's controls, the window's own buttons and a few letters of the computer's name.
const MIN_WIDTH: f32 = 600.0;
const MIN_HEIGHT: f32 = 300.0;
/// In full screen the Mac slides its menu bar and the window's title bar down over the top of the
/// window while the mouse is there, so the bar's controls start below them.
const MAC_MENU_ROOM: f32 = 52.0;
/// Full screen: how far under the bar the mouse goes before it hides again.
const BAR_LEAVE: f32 = 8.0;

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

/// Whether this app currently has any Remote screen viewer window open.
pub(crate) fn any_open(cx: &gpui::App) -> bool {
    let open_windows = cx.windows();
    OPEN_WINDOWS.with(|open| {
        open.borrow().iter().any(|handle| {
            let any: gpui::AnyWindowHandle = (*handle).into();
            open_windows.contains(&any)
        })
    })
}

/// The settings were read again: the open screens follow the ones about viewing another computer
/// at once (scroll_direction.rs, key_map.rs, clipboard_sync.rs).
pub(crate) fn remote_screen_settings_changed(
    settings: &crate::shared_settings::SharedSidebarSettingsSnapshot,
    cx: &mut gpui::App,
) {
    super::clipboard_sync::read(settings);
    let scrolling = scroll_direction::read(settings);
    if !key_map::read(settings.object()) && !scrolling {
        return;
    }
    // The Linux viewer looks both up as it sends.
    #[cfg(target_os = "linux")]
    let _ = cx;
    // Not now: a choice in a screen's own pop-up comes while that window is being updated, and
    // it can't be reached until that is over.
    #[cfg(not(target_os = "linux"))]
    cx.defer(|cx| {
        for handle in OPEN_WINDOWS.with(|open| open.borrow().clone()) {
            let _ = handle.update(cx, |root, _, _| {
                if let Some(web_view) = &root.web_view {
                    web_view.tell(&scroll_direction::for_page());
                }
                root.tell_keys();
            });
        }
    });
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
            ScreenServer::Connected(target) => target.tunnel_origin(),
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
            started_at_ms: result.get("startedAtMs").and_then(Value::as_u64),
            lease_id: result
                .get("leaseId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string),
            idle_timeout_secs: result.get("idleTimeoutSecs").and_then(Value::as_u64),
        })
    }

    /// Leaves this window's own lease when the server supports leases (`lease_id` present), or
    /// falls back to `/api/remoteScreenStop` on an older server so single-viewer teardown still
    /// works without disconnecting other viewers on newer servers.
    fn leave(&self, lease_id: Option<&str>) {
        if matches!(self, ScreenServer::Given) {
            return;
        }
        if let Some(lease_id) = lease_id {
            let _ = self.post(
                "/api/remoteScreenLeave",
                &json!({ "leaseId": lease_id }),
                STOP_TIMEOUT,
            );
        } else {
            let _ = self.post("/api/remoteScreenStop", &json!({}), STOP_TIMEOUT);
        }
    }

    /// Renews this window's viewer lease.
    fn heartbeat(&self, lease_id: &str) {
        if !matches!(self, ScreenServer::Given) {
            let _ = self.post(
                "/api/remoteScreenHeartbeat",
                &json!({ "leaseId": lease_id }),
                STOP_TIMEOUT,
            );
        }
    }
}

/// The stream's address, and what works only in part there.
struct ScreenStart {
    url: String,
    problems: Vec<ScreenProblem>,
    /// When the computer started the stream, which its status names while it runs.
    started_at_ms: Option<u64>,
    /// This window's own viewer lease id (absent on older gxservers).
    lease_id: Option<String>,
    /// Server idle timeout in seconds (used to pace lease heartbeats).
    idle_timeout_secs: Option<u64>,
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

    /// A problem the computer's status reports now ([`remote_screen_live_problems`]).
    ///
    /// [`remote_screen_live_problems`]: crate::app::remote_screen_state::remote_screen_live_problems
    fn from_status(problem: ghostex_gx_protocol::remote_screen::RemoteScreenProblem) -> Self {
        Self {
            title: problem.title,
            steps: problem.steps,
            fix_steps: problem.fix_steps.filter(|text| !text.trim().is_empty()),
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

/// The computer's report with the system it was viewed from, which only this side knows (no names:
/// CDXC:RemoteScreen 2026-12-24 in server/src/remote_screen/report.rs).
fn with_viewer(report: &str) -> String {
    format!(
        "{}\n\nViewed from:\n- System: {}, {}\n- Ghostex: {}\n",
        report.trim_end(),
        crate::crash_report::os_description(),
        std::env::consts::ARCH,
        crate::crash_report::APP_VERSION,
    )
}

struct RemoteScreenWindowRoot {
    bar: Entity<ScreenBar>,
    /// Kept once opened, with the files it is moving, while `files_open` is off.
    files: Option<(Entity<FilesPanel>, Subscription)>,
    files_open: bool,
    link: Option<ScreenLink>,
    /// For the bar's own close button, where the system does not close the window itself, and
    /// the Quality menu's choice.
    server: ScreenServer,
    #[cfg(target_os = "linux")]
    ending: Ending,
    /// Full screen: the mouse is at the top edge, so the bar lies over the screen.
    bar_over_screen: bool,
    /// Where the mouse was last, which an open menu keeps from hiding the bar.
    mouse_at_bar: bool,
    /// How far the page was last told the bar pushed it down.
    #[cfg(not(target_os = "linux"))]
    inset: f32,
    _bar_events: Subscription,
    #[cfg(target_os = "linux")]
    _viewer_events: Option<Subscription>,
    /// The computer has not answered the start yet (it may be asking someone there).
    waiting: bool,
    /// Whose status says the computer is locked ([`ScreenServer::status_key`]).
    status_key: Option<String>,
    #[cfg(not(target_os = "linux"))]
    web_view: Option<RemoteScreenWebView>,
    /// The clipboard shared with the viewed computer, through its page.
    #[cfg(not(target_os = "linux"))]
    clipboard: PageClipboard,
    #[cfg(target_os = "linux")]
    native_viewer: Option<Entity<NativeRemoteScreenViewer>>,
    /// This computer viewing itself: sound played here would be captured and played again, so its
    /// viewer offers none.
    own_screen: bool,
    error: Option<ScreenProblem>,
    /// What works only in part on the open screen, shown above it.
    partial: Option<ScreenProblem>,
    /// When the computer started the open stream: its status then says what still works only in
    /// part, and the strip follows it.
    started_at_ms: Option<u64>,
    /// This window's own viewer lease id, kept alive by the heartbeats.
    lease_id: Option<String>,
    /// Periodic lease heartbeat task; dropped automatically when the window closes.
    _heartbeat: Option<gpui::Task<()>>,
    /// Copy fix steps was clicked (its label says Copied).
    copied: bool,
    /// The kind of computer viewed, once it says.
    #[cfg(not(target_os = "linux"))]
    viewed: Option<System>,
    /// The page takes Windows' own shortcuts, and it is getting them now.
    #[cfg(target_os = "windows")]
    system_keys: (bool, Option<super::system_keys::SystemKeys>),
    /// The Remote screen keys pop-up while it is open.
    keys_dialog: Option<(Entity<KeysDialog>, Subscription)>,
    /// The viewed computer's Picture while things move as its status last said, so the bar's
    /// own choice stands until the status moves.
    status_quality: Option<String>,
    /// A top-bar menu is open over the screen, which steps aside behind its picture meanwhile.
    #[cfg(target_os = "macos")]
    covered: bool,
    #[cfg(target_os = "macos")]
    picture: Option<std::sync::Arc<gpui::RenderImage>>,
}

impl Render for RemoteScreenWindowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = !self.waiting
            && self.error.is_none()
            && self
                .status_key
                .as_deref()
                .is_some_and(crate::app::remote_screen_state::remote_screen_locked);
        let full_screen = window.is_fullscreen();
        self.bar_over_screen &= full_screen;
        // The computer says what still works only in part now: Accessibility allowed while
        // watching takes the strip away (CDXC:RemoteScreen 2026-12-18 in
        // server/src/remote_screen/watch.rs).
        if let (Some(key), Some(started_at_ms)) = (self.status_key.as_deref(), self.started_at_ms)
            && let Some(problems) =
                crate::app::remote_screen_state::remote_screen_live_problems(key, started_at_ms)
        {
            self.partial = problems
                .into_iter()
                .find(|problem| !problem.blocking)
                .map(ScreenProblem::from_status);
        }
        if let Some(key) = self.status_key.as_deref() {
            let quality = crate::app::remote_screen_state::remote_screen_quality(key);
            if quality != self.status_quality {
                self.status_quality = quality.clone();
                self.bar.update(cx, |bar, cx| bar.set_quality(quality, cx));
            }
        }
        // The helper there ended by itself: say so, in place of a picture that stands still.
        if self.error.is_none()
            && let (Some(key), Some(started_at_ms)) =
                (self.status_key.as_deref(), self.started_at_ms)
            && let Some(problem) =
                crate::app::remote_screen_state::remote_screen_stop_problem(key, started_at_ms)
        {
            self.error = Some(ScreenProblem::from_status(problem));
            self._heartbeat = None;
            #[cfg(not(target_os = "linux"))]
            {
                self.web_view = None;
            }
            #[cfg(target_os = "macos")]
            {
                self.covered = false;
                if let Some(picture) = self.picture.take() {
                    window.drop_image(picture).ok();
                }
            }
            #[cfg(target_os = "linux")]
            {
                self.native_viewer = None;
            }
        }
        let partial = self.partial.is_some() && !self.waiting && self.error.is_none();
        let strips = if locked { LOCKED_STRIP_HEIGHT } else { 0.0 }
            + if partial { PROBLEM_STRIP_HEIGHT } else { 0.0 };
        // Full screen: how much of the top the bar covers.
        let bar_over = if self.bar_over_screen {
            bar_room() + TOP_BAR_HEIGHT
        } else {
            0.0
        };
        #[cfg(not(target_os = "linux"))]
        if let Some(web_view) = &self.web_view {
            // The web view covers whatever the app draws under it, so it makes room: for the
            // strips, the Files panel, and in full screen the bar. The page draws the screen that
            // much higher, so the screen itself stays where it was.
            let inset = (bar_over - strips).max(0.0);
            let row = if full_screen { 0.0 } else { TOP_BAR_HEIGHT };
            let top = row + strips + inset;
            let viewport = window.viewport_size();
            let files = if self.files_open {
                FILES_PANEL_WIDTH
            } else {
                0.0
            };
            if self.inset != inset {
                self.inset = inset;
                web_view.tell(&json!({ "t": "inset", "top": inset }));
            }
            web_view.place(Bounds {
                origin: point(px(0.0), px(top)),
                size: size(
                    px((f32::from(viewport.width) - files).max(0.0)),
                    px((f32::from(viewport.height) - top).max(0.0)),
                ),
            });
        }
        // The screen's picture where the web view was, while it steps aside for a menu.
        #[cfg(target_os = "macos")]
        let picture = self
            .picture
            .clone()
            .filter(|_| self.covered)
            .map(|picture| {
                let row = if full_screen { 0.0 } else { TOP_BAR_HEIGHT };
                let top = row + strips + (bar_over - strips).max(0.0);
                let files = if self.files_open {
                    FILES_PANEL_WIDTH
                } else {
                    0.0
                };
                let viewport = window.viewport_size();
                div()
                    .absolute()
                    .left_0()
                    .top(px(top))
                    .w(px((f32::from(viewport.width) - files).max(0.0)))
                    .h(px((f32::from(viewport.height) - top).max(0.0)))
                    .child(gpui::StyledImage::object_fit(
                        gpui::img(picture).size_full(),
                        gpui::ObjectFit::Fill,
                    ))
            });
        #[cfg(not(target_os = "macos"))]
        let picture: Option<gpui::Div> = None;
        let copied = self.copied;
        let on_copy = |fix_steps: String| {
            cx.listener(move |root: &mut Self, _: &gpui::ClickEvent, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(with_viewer(&fix_steps)));
                root.copied = true;
                cx.notify();
            })
        };
        let strip = self.partial.as_ref().filter(|_| partial).map(|problem| {
            problem_strip(
                &problem.title,
                &problem.steps,
                problem
                    .fix_steps
                    .clone()
                    .map(|fix_steps| (copied, on_copy(fix_steps))),
            )
        });
        let screen = div().flex_1().min_w_0().h_full();
        let screen = if self.waiting {
            screen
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
                )
        } else if let Some(error) = &self.error {
            screen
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
                ))
        } else {
            #[cfg(target_os = "linux")]
            let screen = screen.children(self.native_viewer.clone());
            screen
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x000000))
            .when(!full_screen, |root| root.child(self.bar.clone()))
            .when(locked, |root| root.child(locked_strip()))
            .children(strip)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(screen)
                    .children(
                        self.files
                            .as_ref()
                            .filter(|_| self.files_open)
                            .map(|(files, _)| {
                                div()
                                    .flex_none()
                                    .h_full()
                                    .pt(px((bar_over - strips).max(0.0)))
                                    .bg(rgb(0x1c1c1c))
                                    .child(files.clone())
                            }),
                    ),
            )
            .children(picture)
            .children(self.keys_dialog.as_ref().map(|(dialog, _)| {
                div()
                    .id("remote-screen-keys-overlay")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000099))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|root, _, window, cx| root.close_keys(window, cx)),
                    )
                    .child(dialog.clone())
            }))
            .when(self.bar_over_screen, |root| {
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .pt(px(bar_room()))
                        .bg(rgb(0x1c1c1c))
                        .occlude()
                        .child(self.bar.clone()),
                )
            })
            .capture_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && root.bar.update(cx, |bar, cx| bar.close_menu(cx))
                {
                    cx.stop_propagation();
                    root.focus_screen(window, cx);
                }
            }))
            .when(full_screen, |root| {
                root.on_mouse_move(cx.listener(|root, event: &gpui::MouseMoveEvent, _, cx| {
                    let y = event.position.y.as_f32();
                    if y <= 1.0 {
                        root.show_bar_over_screen(true, cx);
                    } else if y > bar_room() + TOP_BAR_HEIGHT + BAR_LEAVE {
                        root.show_bar_over_screen(false, cx);
                    }
                }))
            })
    }
}

/// What the Mac draws over the top of a full-screen window while the mouse is there.
fn bar_room() -> f32 {
    if cfg!(target_os = "macos") {
        MAC_MENU_ROOM
    } else {
        0.0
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
        // The window's title names it in the system's window lists; its bar has only the computer.
        let (server, title, name) = match (&viewer_url, &machine_id) {
            (Some(_), _) => (
                ScreenServer::Given,
                "Remote screen".to_string(),
                "Remote screen".to_string(),
            ),
            (None, Some(machine_id)) => {
                let target = self
                    .gpui_remote_gxserver_request_target(machine_id)
                    .ok_or_else(|| "Connect to that computer first.".to_string())?;
                let name = crate::app::remote_conn::app_update::remote_machine_name(machine_id);
                (
                    ScreenServer::Connected(target),
                    format!("{name} screen"),
                    name,
                )
            }
            (None, None) => (
                ScreenServer::ThisComputer,
                "This computer's screen".to_string(),
                "This computer".to_string(),
            ),
        };
        remote_screen_settings_changed(
            &crate::shared_settings::shared_sidebar_settings_snapshot(),
            cx,
        );
        let background = cx.background_executor().clone();
        let ending = Ending::default();
        let place = crate::app::window::opener_screen::centered_on_screen_of(
            self.main_window_popup_owner(),
            crate::app::app_zoom::main_window_scale(),
            size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)),
            cx,
        );
        let handle = open_window(title, name, server.clone(), ending.clone(), place, cx);
        let viewer_url_given = viewer_url.clone();
        cx.spawn(async move |_this, cx| {
            let starter = server.clone();
            let address = match viewer_url {
                Some(url) => Ok(ScreenStart {
                    url,
                    problems: Vec::new(),
                    started_at_ms: None,
                    lease_id: None,
                    idle_timeout_secs: None,
                }),
                None => background.spawn(async move { starter.start() }).await,
            };
            if ending.closed.get() {
                // Closed while the computer was asking: leave only the lease this window started.
                if let Ok(start) = &address
                    && viewer_url_given.is_none()
                {
                    let lease_id = start.lease_id.clone();
                    background
                        .spawn(async move { server.leave(lease_id.as_deref()) })
                        .detach();
                }
                return;
            }
            if let Ok(start) = &address
                && viewer_url_given.is_none()
            {
                *ending.lease_id.borrow_mut() = start.lease_id.clone();
                ending.started.set(true);
            } else {
                ending.started.set(false);
            }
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
            Ok(ScreenStart {
                url,
                problems,
                started_at_ms,
                lease_id,
                idle_timeout_secs,
            }) => {
                if let Some(problem) = problems.first() {
                    log::warn!(
                        "remote screen opened in part: {} {}",
                        problem.title,
                        problem.steps
                    );
                }
                self.partial = problems.into_iter().next();
                self.started_at_ms = started_at_ms;
                self.lease_id = lease_id.clone();
                self._heartbeat = lease_id.map(|id| {
                    let server = self.server.clone();
                    let every =
                        Duration::from_secs((idle_timeout_secs.unwrap_or(90) / 3).clamp(10, 45));
                    cx.spawn(async move |root, cx| {
                        loop {
                            cx.background_executor().timer(every).await;
                            if root.upgrade().is_none() {
                                break;
                            }
                            let srv = server.clone();
                            let lease = id.clone();
                            cx.background_executor()
                                .spawn(async move { srv.heartbeat(&lease) })
                                .await;
                        }
                    })
                });
                let link = ScreenLink::new(&url);
                self.link = Some(link.clone());
                self.bar.update(cx, |bar, cx| bar.screen_opened(link, cx));
                // The page leaves its own toolbar out and takes the bar's commands instead. An
                // older computer's page knows nothing of this and keeps its toolbar.
                #[cfg(not(target_os = "linux"))]
                let url = format!(
                    "{url}{}bar=1{}",
                    if url.contains('?') { '&' } else { '?' },
                    if self.own_screen { "&sound=off" } else { "" }
                );
                #[cfg(not(target_os = "linux"))]
                let heard = self.hear_page(window, cx);
                #[cfg(not(target_os = "linux"))]
                match RemoteScreenWebView::new(window, &url, heard) {
                    Ok(web_view) => {
                        self.web_view = Some(web_view);
                        self.share_clipboard(window, cx);
                    }
                    Err(error) => {
                        self.error = Some(ScreenProblem::plain(format!(
                            "The screen could not be shown: {error}"
                        )))
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    let own_screen = self.own_screen;
                    let viewer =
                        cx.new(|cx| NativeRemoteScreenViewer::new(url, own_screen, window, cx));
                    self._viewer_events = Some(cx.subscribe_in(
                        &viewer,
                        window,
                        |root, _, event, window, cx| {
                            root.bar.update(cx, |bar, cx| match event {
                                ViewerEvent::Info(info) => bar.set_info(info.clone(), window, cx),
                                ViewerEvent::SoundFailed => bar.sound_failed(window, cx),
                                ViewerEvent::CopyTooLarge => bar.show_notice(copy_too_large(), cx),
                            })
                        },
                    ));
                    self.native_viewer = Some(viewer);
                }
            }
        }
        cx.notify();
    }

    /// The top bar was used.
    fn bar_event(&mut self, event: &BarEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            BarEvent::Command(command) => self.run(command.clone(), cx),
            BarEvent::Quality(quality) => self.set_quality(quality, cx),
            #[cfg(target_os = "macos")]
            BarEvent::MenuShown(shown) => self.step_aside(*shown, window, cx),
            BarEvent::Files(open) => self.show_files(*open, window, cx),
            BarEvent::FullScreen => {
                self.bar_over_screen = false;
                self.mouse_at_bar = false;
                window.toggle_fullscreen();
            }
            #[cfg(target_os = "linux")]
            BarEvent::Close => {
                self.ending.window_closed(&self.server, cx);
                window.remove_window();
            }
            #[cfg(target_os = "windows")]
            BarEvent::Menu(menu) => {
                let mut menu = menu
                    .clone()
                    .unwrap_or_else(|| json!({ "t": "menu", "right": 0, "items": [] }));
                // The bar measures from the window's right edge, the page from its own.
                if self.files_open {
                    let right = menu["right"].as_f64().unwrap_or(0.0);
                    menu["right"] = json!(right - f64::from(FILES_PANEL_WIDTH));
                }
                if let Some(web_view) = &self.web_view {
                    web_view.tell(&menu);
                }
            }
            BarEvent::ChangeKeys => self.change_keys(window, cx),
            BarEvent::Refocus => self.focus_screen(window, cx),
        }
        cx.notify();
    }

    /// Picture while things move, set on the viewed computer (`remoteScreenSwitch` `quality`,
    /// server/src/remote_screen/switch.rs); its status frame then carries it. One that did not
    /// take it shows its own setting again, with a notice in the bar.
    fn set_quality(&mut self, quality: &'static str, cx: &mut Context<Self>) {
        let server = self.server.clone();
        let bar = self.bar.downgrade();
        let set = cx.background_executor().spawn(async move {
            server.post(
                "/api/remoteScreenSwitch",
                &json!({ "action": "quality", "quality": quality }),
                Duration::from_secs(30),
            )
        });
        cx.spawn(async move |root, cx| {
            let answer = set.await;
            let _ = root.update(cx, |root, cx| {
                if let Err(problem) = answer {
                    log::warn!("remote screen: quality not set: {}", problem.title);
                    let quality = root.status_quality.clone();
                    let _ = bar.update(cx, |bar, cx| bar.quality_failed(quality, cx));
                }
            });
        })
        .detach();
    }

    /// A top-bar menu opened over the screen: the web view hides behind a picture of itself while
    /// it is open, so the menu can hang from its button over the screen (CDXC:RemoteScreen
    /// 2026-12-18 in top_bar.rs). The menu shows once the picture is in place.
    #[cfg(target_os = "macos")]
    fn step_aside(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.covered = shown;
        if !shown {
            if let Some(web_view) = &self.web_view {
                web_view.set_covered(false);
            }
            if let Some(picture) = self.picture.take() {
                window.drop_image(picture).ok();
            }
            return;
        }
        let Some(web_view) = &self.web_view else {
            self.bar.update(cx, |bar, cx| bar.menu_covered(cx));
            return;
        };
        let (taken, picture) = futures::channel::oneshot::channel();
        web_view.take_picture(move |picture| {
            let _ = taken.send(picture);
        });
        cx.spawn_in(window, async move |root, cx| {
            let picture = picture.await.ok().flatten();
            let _ = root.update_in(cx, |root, window, cx| {
                if !root.covered {
                    if let Some(picture) = picture {
                        window.drop_image(picture).ok();
                    }
                    return;
                }
                if let Some(old) = std::mem::replace(&mut root.picture, picture) {
                    window.drop_image(old).ok();
                }
                if let Some(web_view) = &root.web_view {
                    web_view.set_covered(true);
                }
                root.bar.update(cx, |bar, cx| bar.menu_covered(cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn run(&mut self, command: ScreenCommand, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if let Some(viewer) = &self.native_viewer {
            viewer.update(cx, |viewer, cx| viewer.run(command, cx));
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(web_view) = &self.web_view {
            let _ = cx;
            web_view.tell(&command.for_page());
        }
    }

    /// Keys go to the viewed computer again.
    fn focus_screen(&self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if let Some(viewer) = &self.native_viewer {
            let viewer = gpui::Focusable::focus_handle(viewer, cx);
            window.focus(&viewer, cx);
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(web_view) = &self.web_view {
            let _ = (window, cx);
            web_view.focus();
        }
    }

    fn show_files(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.files_open = open;
        if let Some((files, _)) = self.files.as_ref().filter(|_| open) {
            files.update(cx, |files, cx| files.read_folder(cx));
            return;
        }
        let offered = self.bar.read(cx).info().cloned();
        if let (true, Some(link), Some(info)) = (open, self.link.clone(), offered) {
            let panel = cx
                .new(|cx| FilesPanel::new(link, info.files_folder, info.download, info.upload, cx));
            let events =
                cx.subscribe_in(&panel, window, |root, _, event, window, cx| match event {
                    FilesEvent::Closed => {
                        root.files_open = false;
                        root.bar.update(cx, |bar, cx| bar.set_files_open(false, cx));
                        root.focus_screen(window, cx);
                        cx.notify();
                    }
                    FilesEvent::Refocus => root.focus_screen(window, cx),
                });
            self.files = Some((panel, events));
        }
    }

    /// What this computer's modifier keys are on the viewed one.
    #[cfg(not(target_os = "linux"))]
    fn tell_keys(&self) {
        if let (Some(web_view), Some(viewed)) = (&self.web_view, self.viewed) {
            web_view.tell(&key_map::current(viewed).for_page());
            #[cfg(target_os = "macos")]
            web_view.set_plain_left_option(viewed != System::Mac);
        }
    }

    /// Change keys…: the pop-up shows over the screen, the viewed computer's kind first.
    fn change_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setting = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get(key_map::SETTING)
            .cloned();
        let viewed = self.bar.read(cx).info().map(|info| System::named(&info.os));
        // The viewer is dark whatever the theme (top_bar.rs).
        let palette = super::super::native_modal_kit::ModalPalette::resolve(false, None);
        let dialog = cx.new(|cx| KeysDialog::new(palette, setting, viewed, window, cx));
        let events = cx.subscribe_in(&dialog, window, |root, _, event, window, cx| match event {
            KeysDialogEvent::Changed(setting) => save_keys(setting.clone(), cx),
            KeysDialogEvent::Closed => root.close_keys(window, cx),
        });
        self.keys_dialog = Some((dialog, events));
        #[cfg(target_os = "macos")]
        self.step_aside(true, window, cx);
        #[cfg(target_os = "windows")]
        if let Some(web_view) = &self.web_view {
            web_view.set_covered(true);
        }
        cx.notify();
    }

    fn close_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys_dialog = None;
        #[cfg(target_os = "macos")]
        self.step_aside(false, window, cx);
        #[cfg(target_os = "windows")]
        if let Some(web_view) = &self.web_view {
            web_view.set_covered(false);
        }
        self.focus_screen(window, cx);
        cx.notify();
    }

    /// Full screen: the mouse reached the top edge, or left the bar. An open menu keeps the bar.
    fn show_bar_over_screen(&mut self, show: bool, cx: &mut Context<Self>) {
        self.mouse_at_bar = show;
        if self.bar_over_screen == show || (!show && self.bar.read(cx).menu_open()) {
            return;
        }
        self.bar_over_screen = show;
        cx.notify();
    }

    /// Windows' own shortcuts go to the viewed computer while its screen fills this one and has the
    /// keyboard.
    #[cfg(target_os = "windows")]
    fn follow_system_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let wanted = self.system_keys.0
            && window.is_fullscreen()
            && window.is_window_active()
            && self.keys_dialog.is_none();
        if wanted == self.system_keys.1.is_some() {
            return;
        }
        self.system_keys.1 = None;
        if !wanted {
            return;
        }
        let Some((taken, mut keys)) = super::system_keys::SystemKeys::take() else {
            // Not tried again on every look.
            self.system_keys.0 = false;
            log::warn!("remote screen: Windows' own shortcuts stay here");
            return;
        };
        self.system_keys.1 = Some(taken);
        cx.spawn(async move |root, cx| {
            while let Some(key) = keys.next().await {
                let open = root.update(cx, |root, _| {
                    if let Some(web_view) = &root.web_view {
                        web_view.tell(&key);
                    }
                });
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Looks for new copies while the window is open. Dropped with the window.
    #[cfg(not(target_os = "linux"))]
    fn share_clipboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        const EVERY: Duration = Duration::from_millis(100);
        cx.spawn_in(window, async move |root, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let open = root.update_in(cx, |root, window, cx| {
                    #[cfg(target_os = "windows")]
                    root.follow_system_keys(window, cx);
                    #[cfg(not(target_os = "windows"))]
                    let _ = window;
                    let (command, too_large) = root.clipboard.look();
                    if let (Some(command), Some(web_view)) = (command, &root.web_view) {
                        web_view.tell(&command);
                    }
                    if too_large {
                        root.bar
                            .update(cx, |bar, cx| bar.show_notice(copy_too_large(), cx));
                    }
                });
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Where the viewer page's messages go (the vendored page's web/src/client/host.ts).
    #[cfg(not(target_os = "linux"))]
    fn hear_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Box<dyn Fn(String)> {
        use futures::StreamExt as _;
        let (said, mut heard) = futures::channel::mpsc::unbounded::<String>();
        cx.spawn_in(window, async move |root, cx| {
            while let Some(message) = heard.next().await {
                let Ok(message) = serde_json::from_str::<Value>(&message) else {
                    continue;
                };
                let open = root.update_in(cx, |root, window, cx| {
                    root.page_said(&message, window, cx);
                });
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
        Box::new(move |message| {
            let _ = said.unbounded_send(message);
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn page_said(&mut self, message: &Value, window: &mut Window, cx: &mut Context<Self>) {
        match message["t"].as_str().unwrap_or_default() {
            "bridgeReady" => {
                if let Some(web_view) = &self.web_view {
                    web_view.tell(&scroll_direction::for_page());
                }
                self.tell_keys();
            }
            "state" => {
                let info = ScreenInfo::from_page(message);
                let viewed = Some(info.os.as_str())
                    .filter(|os| !os.is_empty())
                    .map(System::named);
                if viewed.is_some() && viewed != self.viewed {
                    self.viewed = viewed;
                    self.tell_keys();
                }
                let share = info.connected && info.clipboard && !info.read_only && !self.own_screen;
                #[cfg(target_os = "windows")]
                {
                    let takes = message["capabilities"]
                        .as_array()
                        .is_some_and(|all| all.iter().any(|able| able == "systemKeysV1"));
                    self.system_keys.0 = takes && info.connected && !info.read_only;
                }
                self.clipboard.page_state(share, message);
                self.bar
                    .update(cx, |bar, cx| bar.set_info(info, window, cx));
            }
            "clipboard" | "clipboardCopied" | "clipboardResult" => {
                if let Some(copy) = self.clipboard.page_said(message) {
                    self.clipboard.put(copy, cx);
                }
            }
            "clipTooLarge" => {
                self.bar
                    .update(cx, |bar, cx| bar.show_notice(copy_too_large(), cx));
            }
            "pick" => {
                let row = message["id"].as_u64().unwrap_or(u64::MAX) as usize;
                self.bar.update(cx, |bar, cx| bar.pick(row, cx));
                self.show_bar_over_screen(self.mouse_at_bar, cx);
            }
            "menuClosed" => {
                self.bar.update(cx, |bar, cx| bar.close_menu(cx));
                self.show_bar_over_screen(self.mouse_at_bar, cx);
            }
            "edge" if window.is_fullscreen() => {
                self.show_bar_over_screen(message["top"].as_bool() == Some(true), cx);
            }
            _ => {}
        }
    }
}

/// Saves the choices of the Remote screen keys pop-up; the open screens follow at once.
fn save_keys(setting: Value, cx: &mut gpui::App) {
    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .clone();
    settings.insert(key_map::SETTING.to_string(), setting);
    if let Err(error) = crate::shared_settings::write_shared_sidebar_settings_object(settings) {
        log::warn!("remote screen: keys not saved: {error:?}");
    }
    remote_screen_settings_changed(
        &crate::shared_settings::shared_sidebar_settings_snapshot(),
        cx,
    );
}

fn copy_too_large() -> gpui::SharedString {
    ghostex_i18n::tr("That copy is too large to share").into()
}

/// How a window ends the lease it started without disconnecting other viewers.
#[derive(Clone, Default)]
struct Ending {
    closed: std::rc::Rc<std::cell::Cell<bool>>,
    /// This window started the stream, so it ends its own lease (or stops an older server).
    started: std::rc::Rc<std::cell::Cell<bool>>,
    lease_id: std::rc::Rc<std::cell::RefCell<Option<String>>>,
}

impl Ending {
    fn window_closed(&self, server: &ScreenServer, cx: &mut gpui::App) {
        self.closed.set(true);
        if self.started.replace(false) {
            let server = server.clone();
            let lease_id = self.lease_id.borrow_mut().take();
            cx.background_executor()
                .spawn(async move { server.leave(lease_id.as_deref()) })
                .detach();
        }
    }
}

/// Opens the window with its waiting card. Closing it stops the stream there, once this window
/// started one. `name` is the computer's, for the top bar, and `bounds` the middle of the screen it
/// was opened from.
fn open_window(
    title: String,
    name: String,
    server: ScreenServer,
    ending: Ending,
    (bounds, display_id): (Bounds<Pixels>, Option<gpui::DisplayId>),
    cx: &mut gpui::App,
) -> Option<gpui::WindowHandle<RemoteScreenWindowRoot>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some(title.clone().into()),
            // The top bar is the title bar (top_bar.rs): the Mac's traffic lights sit in it,
            // Windows hides its own caption, and Linux asks for no frame, as the app's other
            // windows do.
            appears_transparent: true,
            traffic_light_position: cfg!(target_os = "macos")
                .then(|| point(px(TRAFFIC_LIGHTS.0), px(TRAFFIC_LIGHTS.1))),
        }),
        #[cfg(target_os = "linux")]
        window_decorations: Some(gpui::WindowDecorations::Client),
        // The bar moves the window itself, so a drag on the volume does not (window_drag_region).
        #[cfg(target_os = "macos")]
        app_owns_titlebar_drag: true,
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        // GPUI holds a window that is not focused to 30 frames a second. This one is watched while
        // the person works in another.
        inactive_frame_interval: None,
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
        window.on_window_should_close(cx, {
            let (server, ending) = (server.clone(), ending.clone());
            move |_, cx| {
                ending.window_closed(&server, cx);
                true
            }
        });
        cx.new(|cx| {
            #[cfg(target_os = "linux")]
            crate::app::helpers::follow_window_minimize_place(window, cx);
            let bar = cx.new(|cx| ScreenBar::new(name, cx));
            let bar_events = cx.subscribe_in(
                &bar,
                window,
                |root: &mut RemoteScreenWindowRoot, _, event, window, cx| {
                    root.bar_event(event, window, cx)
                },
            );
            RemoteScreenWindowRoot {
                bar,
                files: None,
                files_open: false,
                link: None,
                server,
                #[cfg(target_os = "linux")]
                ending,
                bar_over_screen: false,
                mouse_at_bar: false,
                #[cfg(not(target_os = "linux"))]
                inset: 0.0,
                _bar_events: bar_events,
                #[cfg(target_os = "linux")]
                _viewer_events: None,
                waiting: true,
                status_key,
                #[cfg(not(target_os = "linux"))]
                web_view: None,
                #[cfg(not(target_os = "linux"))]
                clipboard: PageClipboard::default(),
                #[cfg(target_os = "linux")]
                native_viewer: None,
                own_screen,
                error: None,
                partial: None,
                started_at_ms: None,
                lease_id: None,
                _heartbeat: None,
                copied: false,
                #[cfg(not(target_os = "linux"))]
                viewed: None,
                #[cfg(target_os = "windows")]
                system_keys: (false, None),
                keys_dialog: None,
                status_quality: None,
                #[cfg(target_os = "macos")]
                covered: false,
                #[cfg(target_os = "macos")]
                picture: None,
            }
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
