//! The remote screen window's top bar: the computer's name and how fast it answers, then every
//! control of the screen. It is a row above the screen on every system, and the window's title bar
//! on macOS and Windows, where the system's own is hidden. The window (window.rs) carries out what
//! it says: in the native viewer on Linux, in the viewer page elsewhere.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked to "move the audio somehow so it doesn't
//! cover the screen" and picked the window's top bar for it, with the displays, files and full
//! screen buttons that floated over the screen moved there too. From a page of ideas for the bar
//! they then picked the connection's delay, a screenshot, view only, a keys menu and actual size.
//! In full screen the bar hides, and comes back over the screen while the mouse is at the top edge.
//!
//! CDXC:RemoteScreen 2026-12-18 DECISION: the user, of the Keys menu with a notice strip shown:
//! "this dropdown appears far from the button when we have the notice shown there pls fix". The
//! page drew the menus at its own top, under the strips. On Linux and macOS the bar draws them
//! itself, hanging from their button over the strips and the screen; on macOS the screen steps
//! aside for them behind a picture of itself (window.rs, the house rule for anything drawn over a
//! web view). Windows still has the page draw them until WebView2's picture is built and tested
//! there.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

#[cfg(not(target_os = "windows"))]
use gpui::{Anchor, anchored, deferred};
use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, EventEmitter, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgb, rgba, svg,
};
use serde_json::{Value, json};

use super::screen_keys::key_rows;
use super::screen_link::ScreenLink;
use super::sound_control::SoundControl;
use crate::app::render::window_drag_region::window_drag_region;

pub(super) const TOP_BAR_HEIGHT: f32 = 36.0;
pub(super) const ICON: u32 = 0xe6e6e6;
const MUTED: u32 = 0x9a9da6;
pub(super) const BAR_PADDING: f32 = 8.0;
/// Room for the Mac's traffic lights, which sit where `TRAFFIC_LIGHTS` puts them.
const LIGHTS_ROOM: f32 = 78.0;
pub(super) const TRAFFIC_LIGHTS: (f32, f32) = (12.0, 11.0);
const DELAY_EVERY: Duration = Duration::from_secs(3);
/// A delay people notice in what they type and drag.
const SLOW: Duration = Duration::from_millis(150);
const NOTICE_FOR: Duration = Duration::from_secs(3);

/// What the open screen offers, as its viewer reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ScreenInfo {
    pub(super) connected: bool,
    /// `linux`, `macos` or `windows`.
    pub(super) os: String,
    /// Currently non-controlling (either user toggled View only, another viewer holds control, or
    /// the host granted View only).
    pub(super) read_only: bool,
    /// That computer's grant lets this viewer only watch (never able to acquire control).
    pub(super) granted_read_only: bool,
    /// Clipboard sync allowed for this lease (`true` by default for older servers).
    pub(super) clipboard: bool,
    pub(super) displays: Vec<(u64, String)>,
    pub(super) display: u64,
    pub(super) download: bool,
    pub(super) upload: bool,
    /// The shared folder the files open in.
    pub(super) files_folder: String,
    pub(super) sound: bool,
    pub(super) sound_on: bool,
    pub(super) volume: u32,
}

impl ScreenInfo {
    /// The displays and files of a hello, or of the viewer page's `state` (the same shapes).
    pub(super) fn with_shared(mut self, hello: &Value) -> Self {
        self.os = hello["os"].as_str().unwrap_or_default().to_string();
        self.read_only = hello["readOnly"].as_bool() == Some(true);
        // Distinguish "not allowed to control" (`grantedAccessLevel == "view"`) from "currently
        // not holding control" (`readOnly == true`) so toggling View only can always hand control
        // back. Older servers omit `grantedAccessLevel`.
        self.granted_read_only = match hello["grantedAccessLevel"].as_str() {
            Some("view") => true,
            Some("control") => false,
            _ => self.read_only,
        };
        self.clipboard = hello["clipboard"].as_bool().unwrap_or(true);
        self.display = hello["displays"]["selected"].as_u64().unwrap_or(0);
        self.displays = hello["displays"]["available"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(|display| {
                Some((
                    display["id"].as_u64()?,
                    display["name"].as_str()?.chars().take(60).collect(),
                ))
            })
            .collect();
        let files = &hello["files"];
        self.download = files["download"].as_bool() == Some(true);
        self.upload = files["upload"].as_bool() == Some(true);
        self.files_folder = files["dir"].as_str().unwrap_or_default().to_string();
        self
    }

    /// The viewer page's `state` message.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn from_page(state: &Value) -> Self {
        Self {
            connected: state["connected"].as_bool() == Some(true),
            sound: state["sound"]["offered"].as_bool() == Some(true),
            sound_on: state["sound"]["on"].as_bool() == Some(true),
            volume: state["sound"]["volume"].as_u64().unwrap_or(80).min(100) as u32,
            ..Self::default()
        }
        .with_shared(state)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum ScreenCommand {
    /// `settled`: not in the middle of dragging the volume.
    Sound {
        on: bool,
        volume: u32,
        settled: bool,
    },
    ViewOnly(bool),
    ActualSize(bool),
    Display(u64),
    /// Press these in order and let them go in reverse.
    Keys(&'static [u32]),
}

impl ScreenCommand {
    /// The viewer page's command (the vendored page's web/src/client/host.ts).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub(super) fn for_page(&self) -> Value {
        match self {
            Self::Sound { on, volume, .. } => json!({ "t": "sound", "on": on, "volume": volume }),
            Self::ViewOnly(on) => json!({ "t": "viewOnly", "on": on }),
            Self::ActualSize(on) => json!({ "t": "actualSize", "on": on }),
            Self::Display(id) => json!({ "t": "display", "id": id }),
            Self::Keys(keys) => json!({ "t": "keys", "keys": keys }),
        }
    }
}

pub(super) enum BarEvent {
    Command(ScreenCommand),
    /// Picture while things move was set to this (`remoteScreenQuality` on the viewed computer).
    Quality(&'static str),
    /// The Files panel was opened or closed.
    Files(bool),
    FullScreen,
    /// The bar's own close button, where it draws one that the system does not act on.
    #[cfg(target_os = "linux")]
    Close,
    /// The menu to draw under the bar (none closes it). The web view covers what the app draws
    /// below the bar, so there the viewer page draws the menu.
    #[cfg(target_os = "windows")]
    Menu(Option<Value>),
    /// A menu opened (the screen steps aside behind its picture) or closed.
    #[cfg(target_os = "macos")]
    MenuShown(bool),
    /// A control was used: the keyboard belongs to the viewed computer again.
    Refocus,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuKind {
    Displays,
    Keys,
    Quality,
}

/// What a menu row does.
#[derive(Clone)]
enum MenuPick {
    Command(ScreenCommand),
    Quality(&'static str),
}

struct MenuRow {
    label: SharedString,
    detail: SharedString,
    checked: bool,
    pick: MenuPick,
}

/// The Quality menu: `remoteScreenQuality`'s value, its name and what it does (the Settings row's
/// words, apps/desktop/src/app/window/settings_modal/tabs/remote/remote_screen.rs).
const QUALITIES: [(&str, &str, &str); 3] = [
    ("sharp", "Sharp", "Readable text, up to 15 frames a second"),
    (
        "balanced",
        "Balanced",
        "Up to 60 frames a second, 30 on a slow connection",
    ),
    (
        "smooth",
        "Smooth",
        "Up to 60 frames a second, text can blur",
    ),
];

struct OpenMenu {
    kind: MenuKind,
    rows: Vec<MenuRow>,
}

/// Where a menu's button was last drawn.
type ButtonPlace = Rc<Cell<Bounds<Pixels>>>;

pub(super) struct ScreenBar {
    title: SharedString,
    info: Option<ScreenInfo>,
    link: Option<ScreenLink>,
    /// The last answers' times; the bar shows the middle one.
    delays: Vec<Duration>,
    /// The computer has stopped answering.
    silent: bool,
    pub(super) sound: SoundControl,
    view_only: bool,
    /// Authoritative grant from `/api/remoteScreenStart` and `/api/remoteScreenControl` (None on
    /// older servers that omit `grantedAccessLevel`).
    granted_read_only_override: Option<bool>,
    actual_size: bool,
    files_open: bool,
    taking_screenshot: bool,
    /// What the button under the mouse does, shown in the bar: a tooltip would cover the screen,
    /// or be covered by it.
    hint: Option<&'static str>,
    notice: Option<SharedString>,
    menu: Option<OpenMenu>,
    /// The screen stepped aside for the open menu (macOS), so the menu can show.
    #[cfg(target_os = "macos")]
    menu_covered: bool,
    /// The viewed computer's Picture while things move, once its gxserver says (none from one
    /// without the setting, which gets no Quality menu).
    quality: Option<String>,
    displays_button: ButtonPlace,
    keys_button: ButtonPlace,
    quality_button: ButtonPlace,
    _delay: Option<Task<()>>,
    _notice: Option<Task<()>>,
}

impl EventEmitter<BarEvent> for ScreenBar {}

impl ScreenBar {
    pub(super) fn new(title: String, cx: &mut Context<Self>) -> Self {
        Self {
            title: title.into(),
            info: None,
            link: None,
            delays: Vec::new(),
            silent: false,
            sound: SoundControl::new(cx),
            view_only: false,
            granted_read_only_override: None,
            actual_size: false,
            files_open: false,
            taking_screenshot: false,
            hint: None,
            notice: None,
            menu: None,
            #[cfg(target_os = "macos")]
            menu_covered: false,
            quality: None,
            displays_button: ButtonPlace::default(),
            keys_button: ButtonPlace::default(),
            quality_button: ButtonPlace::default(),
            _delay: None,
            _notice: None,
        }
    }

    /// The screen opened at this address: the bar starts measuring, and offers what needs only it.
    pub(super) fn screen_opened(&mut self, link: ScreenLink, cx: &mut Context<Self>) {
        self.link = Some(link.clone());
        self._delay = Some(cx.spawn(async move |bar, cx| {
            loop {
                let asked = link.clone();
                let delay = cx
                    .background_executor()
                    .spawn(async move { asked.delay() })
                    .await;
                let shown = bar.update(cx, |bar, cx| bar.measured(delay.ok(), cx));
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(DELAY_EVERY).await;
            }
        }));
        cx.notify();
    }

    fn measured(&mut self, delay: Option<Duration>, cx: &mut Context<Self>) {
        self.silent = delay.is_none();
        match delay {
            Some(delay) => {
                self.delays.push(delay);
                if self.delays.len() > 3 {
                    self.delays.remove(0);
                }
            }
            None => self.delays.clear(),
        }
        cx.notify();
    }

    pub(super) fn set_info(
        &mut self,
        info: ScreenInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if info.sound {
            self.sound
                .remembered(info.sound_on, info.volume, window, cx);
        }
        self.info = Some(info);
        cx.notify();
    }

    /// This computer has nowhere to play the sound.
    #[cfg(target_os = "linux")]
    pub(super) fn sound_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sound.failed(window, cx);
        self.show_notice(ghostex_i18n::tr("This computer can't play sound"), cx);
    }

    pub(super) fn info(&self) -> Option<&ScreenInfo> {
        self.info.as_ref()
    }

    pub(super) fn set_files_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.files_open = open;
        cx.notify();
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The screen stepped aside for the open menu: the menu shows.
    #[cfg(target_os = "macos")]
    pub(super) fn menu_covered(&mut self, cx: &mut Context<Self>) {
        if self.menu.is_some() && !self.menu_covered {
            self.menu_covered = true;
            cx.notify();
        }
    }

    /// The viewed computer's Picture while things move, from its status.
    pub(super) fn set_quality(&mut self, quality: Option<String>, cx: &mut Context<Self>) {
        if self.quality != quality {
            self.quality = quality;
            cx.notify();
        }
    }

    /// The Quality change did not reach the computer: the menu shows its own setting again.
    pub(super) fn quality_failed(&mut self, quality: Option<String>, cx: &mut Context<Self>) {
        self.quality = quality;
        self.show_notice(ghostex_i18n::tr("Could not change the picture"), cx);
    }

    /// Syncs View only and granted access level from `/api/remoteScreenStart` or
    /// `/api/remoteScreenControl`, optionally showing a refusal notice in the bar.
    pub(super) fn set_control_state(
        &mut self,
        view_only: bool,
        granted_read_only: Option<bool>,
        notice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.view_only = view_only;
        if let Some(ro) = granted_read_only {
            self.granted_read_only_override = Some(ro);
        }
        if let Some(text) = notice {
            self.show_notice(text, cx);
        } else {
            cx.notify();
        }
    }

    /// Tells the user that pasting was blocked because Clipboard is off on the remote computer.
    pub(super) fn clipboard_refused(&mut self, cx: &mut Context<Self>) {
        self.show_notice(ghostex_i18n::tr("Clipboard is off on this computer"), cx);
    }

    fn is_granted_read_only(&self) -> bool {
        self.granted_read_only_override.unwrap_or_else(|| {
            self.info
                .as_ref()
                .is_some_and(|info| info.granted_read_only)
        })
    }

    /// The menu went away: the page or the screen behind it is told.
    fn menu_gone(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        cx.emit(BarEvent::Menu(None));
        #[cfg(target_os = "macos")]
        {
            self.menu_covered = false;
            cx.emit(BarEvent::MenuShown(false));
        }
        #[cfg(target_os = "linux")]
        let _ = cx;
    }

    /// Closes the menu, and says whether one was open.
    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.menu.take().is_some();
        if open {
            self.menu_gone(cx);
            cx.notify();
        }
        open
    }

    /// A row of the open menu was chosen.
    pub(super) fn pick(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        self.menu_gone(cx);
        match menu.rows.get(row).map(|row| row.pick.clone()) {
            Some(MenuPick::Command(command)) => cx.emit(BarEvent::Command(command)),
            Some(MenuPick::Quality(quality)) => {
                self.quality = Some(quality.to_string());
                cx.emit(BarEvent::Quality(quality));
            }
            None => {}
        }
        cx.emit(BarEvent::Refocus);
        cx.notify();
    }

    fn toggle_menu(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.menu.as_ref().map(|menu| menu.kind);
        if self.close_menu(cx) && open == Some(kind) {
            return;
        }
        let Some(info) = &self.info else { return };
        let rows = match kind {
            MenuKind::Displays => info
                .displays
                .iter()
                .map(|(id, name)| MenuRow {
                    label: name.clone().into(),
                    detail: SharedString::default(),
                    checked: *id == info.display,
                    pick: MenuPick::Command(ScreenCommand::Display(*id)),
                })
                .collect(),
            MenuKind::Keys => key_rows(&info.os)
                .iter()
                .map(|(label, detail, keys)| MenuRow {
                    label: (*label).into(),
                    detail: (*detail).into(),
                    checked: false,
                    pick: MenuPick::Command(ScreenCommand::Keys(keys)),
                })
                .collect(),
            MenuKind::Quality => QUALITIES
                .iter()
                .map(|(value, label, detail)| MenuRow {
                    label: (*label).into(),
                    detail: (*detail).into(),
                    checked: self.quality.as_deref() == Some(*value),
                    pick: MenuPick::Quality(value),
                })
                .collect(),
        };
        let menu = OpenMenu { kind, rows };
        #[cfg(not(target_os = "windows"))]
        let _ = window;
        #[cfg(target_os = "macos")]
        {
            self.menu_covered = false;
            cx.emit(BarEvent::MenuShown(true));
        }
        #[cfg(target_os = "windows")]
        {
            let button = self.button_place(kind).get();
            let right = window.viewport_size().width - button.right();
            let items: Vec<Value> = menu
                .rows
                .iter()
                .enumerate()
                .map(|(id, row)| {
                    json!({
                        "id": id,
                        "label": row.label.as_str(),
                        "detail": row.detail.as_str(),
                        "checked": row.checked,
                    })
                })
                .collect();
            cx.emit(BarEvent::Menu(Some(
                json!({ "t": "menu", "right": f32::from(right), "items": items }),
            )));
        }
        self.menu = Some(menu);
        cx.notify();
    }

    fn button_place(&self, kind: MenuKind) -> &ButtonPlace {
        match kind {
            MenuKind::Displays => &self.displays_button,
            MenuKind::Keys => &self.keys_button,
            MenuKind::Quality => &self.quality_button,
        }
    }

    fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self._notice = Some(cx.spawn(async move |bar, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            let _ = bar.update(cx, |bar, cx| {
                bar.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn take_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone().filter(|_| !self.taking_screenshot) else {
            return;
        };
        self.taking_screenshot = true;
        cx.notify();
        cx.spawn(async move |bar, cx| {
            let taken = cx
                .background_executor()
                .spawn(async move { link.screenshot() })
                .await;
            let _ = bar.update(cx, |bar, cx| {
                bar.taking_screenshot = false;
                match taken {
                    Ok(png) => {
                        let picture = Image::from_bytes(ImageFormat::Png, png);
                        cx.write_to_clipboard(ClipboardItem::new_image(&picture));
                        bar.show_notice(ghostex_i18n::tr("Screenshot copied"), cx);
                    }
                    Err(error) => {
                        log::warn!("remote screen: no screenshot: {error}");
                        bar.show_notice(ghostex_i18n::tr("Could not take a screenshot"), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// An icon button. `hint` is what the bar says while the mouse is on it.
    fn button(
        &self,
        id: &'static str,
        icon: &'static str,
        hint: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(hint))
            .flex_none()
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            // The bar behind it moves the window when dragged.
            .occlude()
            .cursor_pointer()
            .when(on, |this| this.bg(rgba(0xffffff29)))
            .hover(|this| this.bg(rgba(0xffffff1f)))
            .child(svg().path(icon).size(px(16.0)).text_color(rgb(ICON)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(move |bar, over: &bool, _, cx| {
                if *over {
                    bar.hint = Some(hint);
                } else if bar.hint == Some(hint) {
                    bar.hint = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |bar, _, window, cx| {
                press(bar, window, cx);
                cx.emit(BarEvent::Refocus);
                cx.notify();
            }))
    }

    /// A button that opens a menu: where it is drawn is remembered for the menu to hang from.
    fn menu_button(
        &self,
        id: &'static str,
        icon: &'static str,
        hint: &'static str,
        kind: MenuKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.menu.as_ref().is_some_and(|menu| menu.kind == kind);
        let place = self.button_place(kind).clone();
        let button = self
            .button(id, icon, hint, open, cx, move |bar, window, cx| {
                bar.toggle_menu(kind, window, cx)
            })
            .child(
                canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        // macOS: once the screen has stepped aside, or the screen would cover the menu.
        #[cfg(target_os = "macos")]
        let open = open && self.menu_covered;
        #[cfg(not(target_os = "windows"))]
        let button = button.children(open.then(|| self.render_menu(kind, cx)));
        button.into_any_element()
    }

    #[cfg(not(target_os = "windows"))]
    fn render_menu(&self, kind: MenuKind, cx: &mut Context<Self>) -> AnyElement {
        let button = self.button_place(kind).get();
        let rows = self.menu.iter().flat_map(|menu| &menu.rows).enumerate();
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position(gpui::point(button.right(), button.bottom() + px(6.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("remote-screen-menu")
                        .occlude()
                        .min_w(px(180.0))
                        .p(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .rounded(px(10.0))
                        .bg(rgb(0x2a2b2f))
                        .border_1()
                        .border_color(rgba(0xffffff1f))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down_out(cx.listener(
                            move |bar, event: &gpui::MouseDownEvent, _, cx| {
                                // Its own button closes it on the click that follows.
                                if bar.button_place(kind).get().contains(&event.position) {
                                    return;
                                }
                                bar.close_menu(cx);
                                // Closing it is all this press does on the viewed computer, and
                                // the keyboard goes back to it.
                                if event.position.y > px(TOP_BAR_HEIGHT) {
                                    cx.stop_propagation();
                                    cx.emit(BarEvent::Refocus);
                                }
                            },
                        ))
                        .children(rows.map(|(index, row)| {
                            div()
                                .id(("remote-screen-menu-row", index))
                                .role(gpui::Role::MenuItem)
                                .h(px(30.0))
                                .px(px(8.0))
                                .flex()
                                .items_center()
                                .gap(px(20.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(rgb(ICON))
                                .hover(|this| this.bg(rgba(0xffffff1f)))
                                .child(div().flex_1().whitespace_nowrap().child(row.label.clone()))
                                .when(!row.detail.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .text_color(rgb(MUTED))
                                            .child(
                                                ghostex_i18n::tr(row.detail.as_str()).to_string(),
                                            ),
                                    )
                                })
                                .when(row.checked, |this| {
                                    this.child(
                                        svg()
                                            .path("titlebar/check.svg")
                                            .size(px(14.0))
                                            .text_color(rgb(ICON)),
                                    )
                                })
                                .on_click(cx.listener(move |bar, _, _, cx| bar.pick(index, cx)))
                        })),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// A dot and how long the computer takes to answer, or that it does not.
    fn render_delay(&self) -> Option<AnyElement> {
        self.link.as_ref()?;
        let connected = self.info.as_ref().is_none_or(|info| info.connected);
        let mut delays = self.delays.clone();
        delays.sort();
        let (dot, text): (u32, SharedString) = if self.silent || !connected {
            (0xf1_5555, ghostex_i18n::tr("Not connected").into())
        } else {
            let delay = *delays.get(delays.len() / 2)?;
            let dot = if delay > SLOW { 0xe0_a030 } else { 0x3f_b950 };
            let ms = delay.as_millis().max(1);
            (dot, format!("{ms} ms").into())
        };
        Some(
            div()
                .flex_none()
                .ml(px(10.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(7.0)).rounded_full().bg(rgb(dot)))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED))
                        .whitespace_nowrap()
                        .child(text),
                )
                .into_any_element(),
        )
    }

    fn render_controls(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut controls: Vec<AnyElement> = Vec::new();
        if self.link.is_none() {
            return controls;
        }
        controls.push(
            self.button(
                "remote-screen-screenshot",
                "titlebar/camera.svg",
                "Copy a screenshot",
                self.taking_screenshot,
                cx,
                |bar, _, cx| bar.take_screenshot(cx),
            )
            .into_any_element(),
        );
        let info = self.info.as_ref().filter(|info| info.connected);
        if let Some(info) = info {
            let granted_ro = self.is_granted_read_only();
            let watching = self.view_only || info.read_only || granted_ro;
            controls.push(
                self.button(
                    "remote-screen-view-only",
                    "titlebar/eye.svg",
                    if granted_ro {
                        "That computer lets you only watch"
                    } else if watching {
                        "Control the computer again"
                    } else {
                        "View only"
                    },
                    watching,
                    cx,
                    |bar, _, cx| {
                        if bar.is_granted_read_only() {
                            return;
                        }
                        let currently_watching =
                            bar.view_only || bar.info.as_ref().is_some_and(|info| info.read_only);
                        bar.view_only = !currently_watching;
                        bar.hint = None;
                        cx.emit(BarEvent::Command(ScreenCommand::ViewOnly(bar.view_only)));
                    },
                )
                .into_any_element(),
            );
            if !watching {
                controls.push(self.menu_button(
                    "remote-screen-keys",
                    "titlebar/keyboard.svg",
                    "Send keys",
                    MenuKind::Keys,
                    cx,
                ));
            }
            controls.push(
                self.button(
                    "remote-screen-actual-size",
                    "titlebar/zoom-in.svg",
                    if self.actual_size {
                        "Fit the window"
                    } else {
                        "Actual size"
                    },
                    self.actual_size,
                    cx,
                    |bar, _, cx| {
                        bar.actual_size = !bar.actual_size;
                        bar.hint = None;
                        cx.emit(BarEvent::Command(ScreenCommand::ActualSize(
                            bar.actual_size,
                        )));
                    },
                )
                .into_any_element(),
            );
            if self.quality.is_some() {
                controls.push(self.menu_button(
                    "remote-screen-quality",
                    "titlebar/adjustments-horizontal.svg",
                    "Picture while things move",
                    MenuKind::Quality,
                    cx,
                ));
            }
        }
        controls.push(
            div()
                .flex_none()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(6.0))
                .bg(rgba(0xffffff26))
                .into_any_element(),
        );
        if let Some(info) = info {
            if info.displays.len() > 1 && !info.read_only {
                controls.push(self.menu_button(
                    "remote-screen-displays",
                    "titlebar/device-desktop.svg",
                    "Displays",
                    MenuKind::Displays,
                    cx,
                ));
            }
            if info.download || info.upload {
                controls.push(
                    self.button(
                        "remote-screen-files",
                        "titlebar/folder.svg",
                        "Files",
                        self.files_open,
                        cx,
                        |bar, _, cx| {
                            bar.files_open = !bar.files_open;
                            cx.emit(BarEvent::Files(bar.files_open));
                        },
                    )
                    .into_any_element(),
                );
            }
            if info.sound {
                controls.push(
                    self.button(
                        "remote-screen-sound",
                        if self.sound.on {
                            "titlebar/volume.svg"
                        } else {
                            "titlebar/volume-off.svg"
                        },
                        if self.sound.on {
                            "Turn sound off"
                        } else {
                            "Turn sound on"
                        },
                        false,
                        cx,
                        |bar, window, cx| {
                            bar.sound.toggle(window, cx);
                            bar.hint = None;
                        },
                    )
                    .into_any_element(),
                );
                controls.push(self.sound.render_volume(cx).into_any_element());
            }
        }
        let full = window.is_fullscreen();
        controls.push(
            self.button(
                "remote-screen-full-screen",
                if full {
                    "titlebar/minimize.svg"
                } else {
                    "titlebar/maximize.svg"
                },
                if full {
                    "Leave full screen"
                } else {
                    "Full screen"
                },
                false,
                cx,
                |bar, _, cx| {
                    bar.hint = None;
                    cx.emit(BarEvent::FullScreen);
                },
            )
            .into_any_element(),
        );
        controls
    }
}

impl Render for ScreenBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lights = cfg!(target_os = "macos") && !window.is_fullscreen();
        let said = self
            .notice
            .clone()
            .or_else(|| self.hint.map(|hint| ghostex_i18n::tr(hint).into()));
        window_drag_region(
            div()
                .id("remote-screen-top-bar")
                .flex_none()
                .w_full()
                .h(px(TOP_BAR_HEIGHT))
                .pl(px(if lights { LIGHTS_ROOM } else { 12.0 }))
                .pr(px(BAR_PADDING))
                .flex()
                .items_center()
                .gap(px(2.0))
                .bg(rgb(0x1c1c1c))
                .border_b_1()
                .border_color(rgb(0x2e2e2e))
                .text_color(rgb(ICON)),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(crate::app::screenshot_mode::masked_string(
                    self.title.to_string(),
                )),
        )
        .children(self.render_delay())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(10.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_right()
                .text_size(px(12.0))
                .text_color(rgb(MUTED))
                .children(said),
        )
        .children(self.render_controls(window, cx))
        .children(super::caption::caption_buttons(window, cx))
    }
}
