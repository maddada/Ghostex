//! Frosted Share link popover for Live pages and detected localhost ports.
//!
//! Opened from:
//! - The floating Live page window's `⋯` menu (`window/visual_page_modal/more_menu.rs`).
//! - The chat Live page card (`native_chat/page_card.rs`).
//! - The Dev servers dropdown (`window/remote_sites.rs`).
//!
//! CDXC:Sharing 2026-11-24 DECISION:
//! User chose built-in Share links (OpenTunnel default) with a frosted popover carrying:
//! - Privacy note ("Anyone with the link can see this page and answer its questions" / port access).
//! - Expiry chips (1h / 24h / 7d / Until stopped; default 24h).
//! - Optional 6-digit passcode toggle (off by default).
//! - Copy link, optional Copy passcode, and Stop sharing.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::Duration,
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px, size, svg,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

mod online_copy;

use self::online_copy::{OnlineAccount, copy_note, leaving_note};
use super::native_modal_kit::*;
use crate::app::gx_store::gx_rpc;
use crate::app::helpers::*;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

const POPOVER_WIDTH: f32 = 396.0;
const POPOVER_INITIAL_HEIGHT: f32 = 360.0;

const EXPIRY_ITEMS: [ModalSegmentedItem; 4] = [
    ModalSegmentedItem {
        icon: None,
        label: "1h",
    },
    ModalSegmentedItem {
        icon: None,
        label: "24h",
    },
    ModalSegmentedItem {
        icon: None,
        label: "7d",
    },
    ModalSegmentedItem {
        icon: None,
        label: "Until stopped",
    },
];

const EXPIRY_VALUES: [&str; 4] = ["1h", "24h", "7d", "untilStopped"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShareLinkTarget {
    Page { page_id: String, title: String },
    Port { port: u16, title: String },
}

impl ShareLinkTarget {
    /// The id of the pending action that makes a link to this on `machine_id`'s computer.
    fn action_id(&self, machine_id: Option<&str>) -> String {
        let key = match self {
            Self::Page { page_id, .. } => format!("page:{page_id}"),
            Self::Port { port, .. } => format!("port:{port}"),
        };
        format!("share\u{1f}{}\u{1f}{key}", machine_id.unwrap_or("local"))
    }
}

thread_local! {
    /// The Share link popover's window, open or closed since.
    static OPEN: Cell<Option<AnyWindowHandle>> = const { Cell::new(None) };
    /// The popover that asked for each link since Ghostex started, by its pending action's id. It
    /// hears how that went (`share_link_created`, `share_link_failed`) while it is still open.
    static ASKED_BY: RefCell<HashMap<String, WeakEntity<ShareLinkPopoverWindow>>> =
        RefCell::default();
}

/// How long the popover says "Link copied" after it copied a new link by itself.
pub(crate) const NEW_LINK_COPIED_FOR: Duration = Duration::from_secs(4);
/// The same after a press on a Copy button.
const COPIED_FOR: Duration = Duration::from_secs(2);

#[derive(Default)]
struct ActiveSharesCache {
    pages: HashSet<String>,
    ports: HashSet<u16>,
    refreshing: bool,
}

static ACTIVE_SHARES: LazyLock<Mutex<ActiveSharesCache>> =
    LazyLock::new(|| Mutex::new(ActiveSharesCache::new()));

impl ActiveSharesCache {
    fn new() -> Self {
        Self::default()
    }
}

pub(crate) fn update_active_shares_from_state(state: &Value) {
    let Some(shares) = state["shares"].as_array() else {
        return;
    };
    let mut cache = ACTIVE_SHARES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.pages.clear();
    cache.ports.clear();
    for share in shares {
        if share["kind"].as_str() == Some("page") {
            if let Some(page_id) = share["pageId"].as_str() {
                cache.pages.insert(page_id.to_string());
            }
        } else if share["kind"].as_str() == Some("port") {
            if let Some(port) = share["port"].as_u64().and_then(|p| u16::try_from(p).ok()) {
                cache.ports.insert(port);
            }
        }
    }
}

pub(crate) fn is_page_shared(page_id: &str) -> bool {
    ACTIVE_SHARES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .pages
        .contains(page_id)
}

pub(crate) fn is_port_shared(port: u16) -> bool {
    ACTIVE_SHARES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .ports
        .contains(&port)
}

/// This computer's ports that have a Share Link right now, `None` when its gxserver doesn't say.
pub(crate) async fn ports_with_share_links() -> Option<HashSet<u16>> {
    let state = gx_rpc(None, "/api/sharing", json!({ "op": "read" })).await;
    let ports = state.ok()?["shares"]
        .as_array()?
        .iter()
        .filter_map(|share| u16::try_from(share["port"].as_u64()?).ok())
        .collect();
    Some(ports)
}

/// Refreshes the in-memory active shares cache from local gxserver in the background.
pub(crate) fn refresh_active_shares_cache(cx: &mut App) {
    {
        let mut cache = ACTIVE_SHARES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if cache.refreshing {
            return;
        }
        cache.refreshing = true;
    }
    cx.spawn(async move |_cx| {
        let result = gx_rpc(None, "/api/sharing", json!({ "op": "read" })).await;
        if let Ok(state) = result {
            update_active_shares_from_state(&state);
        }
        let mut cache = ACTIVE_SHARES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.refreshing = false;
    })
    .detach();
}

/// Mirrors `server/src/sharing/blocklist.rs` so UI can mark protected ports clearly before click.
pub(crate) fn is_port_share_blocked(port: u16, process: Option<&str>) -> Option<&'static str> {
    if (58744..=58760).contains(&port) {
        return Some("Ghostex internal port");
    }
    match port {
        22 | 2222 => return Some("SSH port"),
        5432 | 5433 | 3306 | 33060 | 27017 | 27018 | 6379 | 6380 | 11211 | 9200 | 9300 | 9042
        | 1433 | 1521 | 5984 | 8529 | 26257 => return Some("database port"),
        2375 | 2376 | 5900 | 3389 | 445 | 139 | 25 | 465 | 587 | 143 | 993 | 110 | 995 => {
            return Some("system service port");
        }
        _ => {}
    }
    if let Some(proc_name) = process {
        let lower = proc_name.to_ascii_lowercase();
        if [
            "gxserver",
            "sshd",
            "postgres",
            "mysqld",
            "mariadbd",
            "mongod",
            "redis-server",
            "valkey-server",
            "memcached",
            "dockerd",
        ]
        .iter()
        .any(|name| lower.contains(name))
        {
            return Some("protected local service");
        }
    }
    None
}

/// Opens the frosted Share link popover window for a Live page or localhost port, in the middle of
/// the screen `over` is on (the main screen when that one is gone). There is one at a time.
pub(crate) fn open_share_link_popover(
    target: ShareLinkTarget,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    over: Option<gpui::AnyWindowHandle>,
    cx: &mut App,
) {
    close_share_link_popover(cx);
    // Deferred, because a window can't be asked for its place during its own click.
    cx.defer(move |cx| open_centered(target, remote, over, cx));
}

fn open_centered(
    target: ShareLinkTarget,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    over: Option<gpui::AnyWindowHandle>,
    cx: &mut App,
) {
    let (bounds, display_id) = super::opener_screen::centered_over(
        over,
        size(px(POPOVER_WIDTH), px(POPOVER_INITIAL_HEIGHT)),
        cx,
    );
    let glass = window_glass_active();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: true,
        is_resizable: false,
        window_background: if glass {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        // CDXC:Sharing 2026-11-26 WHY: Windows draws a pop-up window square, so the card's 8px
        // corners showed the window's square fill behind them ("this modal ... is not rounded").
        // DWM rounds the window at the card's own radius and the card keeps its border; macOS and
        // Linux already show the card's corners.
        #[cfg(all(target_os = "windows", not(ghostex_web)))]
        super::popup_frame::round_popup_window(window, px(popup_menu_frame().radius), true);
        crate::app::helpers::glass_behind_window(window);
        cx.new(|cx| ShareLinkPopoverWindow::new(target, remote, window, cx))
    });
    OPEN.set(opened.ok().map(Into::into));
}

/// Whether the Share link popover is open.
pub(crate) fn share_link_popover_is_open(cx: &App) -> bool {
    OPEN.get().is_some_and(|open| cx.windows().contains(&open))
}

/// Closes the Share link popover if it is open, and says whether it was.
pub(crate) fn close_share_link_popover(cx: &mut App) -> bool {
    let Some(open) = OPEN.get().filter(|_| share_link_popover_is_open(cx)) else {
        return false;
    };
    // Deferred, so a page window under it still sees it open on the press that closes it, and
    // stays (`GpuiVisualPageModalWindow::click_away`).
    cx.defer(move |cx| {
        let _ = open.update(cx, |_, window, _| window.remove_window());
    });
    true
}

/// Closes the popover on Escape in any Ghostex window, and on Linux on a press in another one.
///
/// CDXC:Sharing 2026-12-28 WHY:
/// On Linux only its X closed the popover: over a Live page's window Escape closed the page and left the popover, and a press beside it did nothing. X11 never gives an override-redirect window without an owner the keyboard (gpui_linux `focus_on_map`), and it stays that way on purpose: the popover has nothing to type in, and with an owner it took the keyboard and a plain Hyprland gave it to no window once the popover closed. So Escape closes it wherever the keyboard is. A page that has the keyboard reports its Escape to its own window, which asks here first (`close_window_over`).
fn close_on_escape_and_press_beside(
    window: &mut Window,
    cx: &mut Context<ShareLinkPopoverWindow>,
) -> Vec<Subscription> {
    vec![
        cx.intercept_keystrokes(|event, _, cx| {
            let key = &event.keystroke;
            if key.key == "escape" && !key.modifiers.modified() && close_share_link_popover(cx) {
                cx.stop_propagation();
            }
        }),
        super::popup_dismissal::observe_main_window_press(window, cx, |_, _, cx| {
            close_share_link_popover(cx);
        }),
    ]
}

fn format_remaining(expires_at_ms: Option<i64>) -> String {
    let Some(at) = expires_at_ms else {
        return "Until stopped".to_string();
    };
    let mins = (at - chrono::Utc::now().timestamp_millis()).max(0) / 60_000;
    match mins {
        0 => "Expires in <1 min".to_string(),
        1..=59 => format!("Expires in {mins} min"),
        60..=1439 => format!("Expires in {} h", (mins + 30) / 60),
        _ => format!("Expires in {} d", (mins + 720) / 1440),
    }
}

pub(crate) struct ShareLinkPopoverWindow {
    target: ShareLinkTarget,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    state: Option<Value>,
    loading: bool,
    busy: bool,
    error: Option<String>,
    expiry_index: usize,
    passcode_on: bool,
    online_on: bool,
    online_account: OnlineAccount,
    watching_copy: bool,
    expiry_initialized: bool,
    copied: Option<&'static str>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _close: Vec<Subscription>,
}

impl ShareLinkPopoverWindow {
    fn new(
        target: ShareLinkTarget,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut popover = Self {
            target,
            remote,
            state: None,
            loading: true,
            busy: false,
            error: None,
            expiry_index: 1, // 24h default
            passcode_on: false,
            online_on: false,
            online_account: OnlineAccount::default(),
            watching_copy: false,
            expiry_initialized: false,
            copied: None,
            fit: ModalFit::new(),
            focus_handle,
            _close: close_on_escape_and_press_beside(window, cx),
        };
        // Opened again while its link is still being made: it says so, and hears how it goes.
        let id = popover.action_id();
        if crate::app::pending_actions::is_on_its_way(&id, cx) {
            popover.busy = true;
            popover.hear_of(id, cx);
        }
        popover.reload(cx);
        popover.ask_online_account(cx);
        popover
    }

    /// Reads the sharing state and has gxserver get the tunnel ready for Create meanwhile
    /// (`prepare`, CDXC:Sharing 2026-12-07 WHY in server/src/sharing/provider.rs; an older gxserver
    /// ignores it).
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(
                remote,
                "/api/sharing",
                json!({ "op": "read", "prepare": true }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                // The link was made meanwhile and brought a newer state.
                if !std::mem::replace(&mut this.loading, false) {
                    return;
                }
                match result {
                    Ok(state) => {
                        if this.remote.is_none() {
                            update_active_shares_from_state(&state);
                        }
                        if !this.expiry_initialized {
                            if let Some(exp) = state["config"]["defaultExpiry"].as_str() {
                                if let Some(idx) = EXPIRY_VALUES.iter().position(|v| *v == exp) {
                                    this.expiry_index = idx;
                                }
                            }
                            this.passcode_on = state["config"]["defaultPasscode"] == true;
                            this.expiry_initialized = true;
                        }
                        this.state = Some(state);
                        this.error = None;
                        this.fit.refit();
                        this.watch_copy(cx);
                    }
                    Err(error) => {
                        this.error = Some(error.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn action_id(&self) -> String {
        let machine_id = self
            .remote
            .as_ref()
            .map(|remote| remote.machine_id.as_str());
        self.target.action_id(machine_id)
    }

    fn hear_of(&self, id: String, cx: &Context<Self>) {
        ASKED_BY.with_borrow_mut(|asked| asked.insert(id, cx.weak_entity()));
    }

    fn active_share(&self) -> Option<&Value> {
        let shares = self.state.as_ref()?["shares"].as_array()?;
        match &self.target {
            ShareLinkTarget::Page { page_id, .. } => shares.iter().find(|s| {
                s["kind"].as_str() == Some("page") && s["pageId"].as_str() == Some(page_id.as_str())
            }),
            ShareLinkTarget::Port { port, .. } => shares.iter().find(|s| {
                s["kind"].as_str() == Some("port") && s["port"].as_u64() == Some(*port as u64)
            }),
        }
    }

    fn sharing_enabled(&self) -> bool {
        self.state
            .as_ref()
            .and_then(|s| s["config"]["enabled"].as_bool())
            .unwrap_or(true)
    }

    fn enable_sharing(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(
                remote,
                "/api/sharing",
                json!({ "op": "setConfig", "patch": { "enabled": true } }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(state) => {
                        if this.remote.is_none() {
                            update_active_shares_from_state(&state);
                        }
                        this.state = Some(state);
                        this.fit.refit();
                    }
                    Err(error) => this.error = Some(error.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Create: the link is made on the way (a pending action, `app/pending_actions.rs`), so it is
    /// made even if the popover is closed meanwhile. While it is open it waits, then shows the link
    /// it copied or why there is none (CDXC:Sharing 2026-12-28 on `share_link_created`).
    fn create_share(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let expiry = EXPIRY_VALUES[self.expiry_index];
        let passcode = self.passcode_on;
        let (payload, subject) = match &self.target {
            ShareLinkTarget::Page { page_id, title } => (
                json!({
                    "op": "createPage",
                    "pageId": page_id,
                    "expiry": expiry,
                    "requirePasscode": passcode,
                    "online": self.keeps_online(),
                }),
                title.clone(),
            ),
            ShareLinkTarget::Port { port, title } => (
                json!({
                    "op": "createPort",
                    "port": port,
                    "title": title,
                    "expiry": expiry,
                    "requirePasscode": passcode,
                }),
                if title.trim().is_empty() {
                    format!("Port {port}")
                } else {
                    title.clone()
                },
            ),
        };
        let machine_id = self.remote.as_ref().map(|remote| remote.machine_id.clone());
        let id = self.action_id();
        self.busy = true;
        self.error = None;
        self.hear_of(id.clone(), cx);
        crate::app::pending_actions::enqueue(
            ghostex_gx_core::pending_actions::PendingAction {
                id,
                kind: ghostex_gx_core::pending_actions::PendingActionKind::ShareLink,
                subject,
                machine_id,
                url: "/api/sharing".to_string(),
                body: payload.to_string(),
                created_at_ms: chrono::Utc::now().timestamp_millis(),
                attempts: 0,
                failure: None,
                still_tried: false,
                waits: None,
                draft: None,
            },
            cx,
        );
        cx.notify();
    }

    /// The link this popover asked for is there: it shows it, already copied.
    fn link_created(&mut self, status: Option<Value>, url: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = None;
        match status {
            Some(status) => {
                self.loading = false;
                self.state = Some(status);
                self.fit.refit();
                self.watch_copy(cx);
            }
            None => self.reload(cx),
        }
        cx.notify();
        let copied = copy_and_check(url, cx);
        cx.spawn(async move |this, cx| {
            if copied.await {
                let _ = this.update(cx, |this, cx| {
                    this.flash_copied("link", NEW_LINK_COPIED_FOR, cx);
                });
            }
        })
        .detach();
    }

    fn link_failed(&mut self, reason: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(reason);
        self.fit.refit();
        cx.notify();
    }

    fn stop_share(&mut self, share_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(
                remote,
                "/api/sharing",
                json!({ "op": "stop", "shareId": share_id }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(state) => {
                        if this.remote.is_none() {
                            update_active_shares_from_state(&state);
                        }
                        this.state = Some(state);
                        this.error = None;
                        this.fit.refit();
                    }
                    Err(error) => {
                        this.error = Some(error.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn flash_copied(&mut self, which: &'static str, time: Duration, cx: &mut Context<Self>) {
        self.copied = Some(which);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                if this.copied == Some(which) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn palette(&self) -> ModalPalette {
        let light = chrome_uses_light_appearance();
        let base = ModalPalette::resolve(light, None);
        if window_glass_active() {
            let fill = popup_menu_frame().fill;
            base.frosted_dialog(fill.into())
        } else {
            base
        }
    }
}

impl Focusable for ShareLinkPopoverWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ShareLinkPopoverWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let surface = popup_menu_frame();
        let title_label = crate::app::screenshot_mode::masked_string(match &self.target {
            ShareLinkTarget::Page { title, .. } => title.clone(),
            ShareLinkTarget::Port { port, title } => format!("{title} (:{port})"),
        });
        let active = self.active_share().cloned();
        let online = active
            .as_ref()
            .map(|share| share["online"].clone())
            .filter(Value::is_object);
        let going_online = online
            .as_ref()
            .is_some_and(|online| online["state"] == "goingOnline");
        let copy = online.as_ref().map(online_copy::note);
        let privacy_note: SharedString = match (&self.target, copy) {
            (ShareLinkTarget::Page { .. }, Some(note)) => note,
            (ShareLinkTarget::Page { .. }, None) => {
                "Anyone with the link can view this Live page and answer its questions. Outside answers arrive in this chat labeled with their name.".into()
            }
            (ShareLinkTarget::Port { .. }, _) => {
                "Anyone with the link can reach this local port while Ghostex is open on this computer.".into()
            }
        };
        let enabled = self.sharing_enabled();
        let green = if p.light {
            gpui::rgb(0x168049)
        } else {
            gpui::rgb(0x34d399)
        };
        let amber = if p.light {
            gpui::rgb(0xb45309)
        } else {
            gpui::rgb(0xfbbf24)
        };
        let offline = active
            .as_ref()
            .filter(|share| share["offline"].as_bool() == Some(true))
            .map(|share| {
                share["offlineReason"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            });

        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(28.0))
                            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                            .bg(hsla(p.raised))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(if active.is_some() {
                                        "titlebar/world.svg"
                                    } else {
                                        "titlebar/link.svg"
                                    })
                                    .size(px(15.0))
                                    .text_color(if offline.is_some() || going_online {
                                        amber.into()
                                    } else if active.is_some() {
                                        green.into()
                                    } else {
                                        hsla(p.foreground)
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap(px(1.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(hsla(p.foreground))
                                            .child(if active.is_some() {
                                                "Shared link"
                                            } else {
                                                "Share link"
                                            }),
                                    )
                                    .when(active.is_some(), |this| {
                                        let color = if offline.is_some() || going_online {
                                            amber
                                        } else {
                                            green
                                        };
                                        this.child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(gpui::Hsla::from(color).opacity(0.15))
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color)
                                                .child(div().size(px(6.0)).rounded_full().bg(color))
                                                .child(ghostex_i18n::tr(if offline.is_some() {
                                                    "Offline"
                                                } else if going_online {
                                                    "Going online"
                                                } else {
                                                    "Live"
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .text_color(hsla(p.muted))
                                    .child(title_label),
                            ),
                    ),
            )
            .child(
                div()
                    .id("share-popover-close")
                    .role(gpui::Role::Button)
                    .aria_label("Close")
                    .flex_shrink_0()
                    .size(px(26.0))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hsla(p.raised_hover)))
                    .child(
                        svg()
                            .path("titlebar/x.svg")
                            .size(px(14.0))
                            .text_color(hsla(p.muted)),
                    )
                    .on_click(|_, _, cx| {
                        close_share_link_popover(cx);
                    }),
            );

        let mut body = v_flex().w_full().gap(px(12.0));

        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                    .border_1()
                    .border_color(hsla(p.destructive).opacity(0.35))
                    .bg(hsla(p.destructive).opacity(0.10))
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error.clone())),
            );
        }

        if self.loading {
            body = body.child(
                div()
                    .py(px(14.0))
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Checking sharing status…")),
            );
        } else if !enabled && active.is_none() {
            body = body.child(
                NoticeCard::new(
                    "share-popover-sharing-off",
                    "titlebar/world.svg",
                    "Sharing is off",
                )
                .body("Turn it on to make public links from this computer.")
                .action(
                    NoticeAction::primary(
                        "Turn on Sharing",
                        bind_press(cx, |this: &mut Self, _window, cx| this.enable_sharing(cx)),
                    )
                    .busy(self.busy),
                )
                .render(&NoticeColors::modal(&p)),
            );
        } else if let Some(share) = active {
            let share_id = share["shareId"]
                .as_str()
                .or_else(|| share["id"].as_str())
                .unwrap_or_default()
                .to_string();
            let url = share["url"].as_str().unwrap_or_default().to_string();
            let passcode = share["passcode"].as_str().map(str::to_string);
            let remaining = format_remaining(share["expiresAtMs"].as_i64());
            let copy_url = url.clone();
            let link_copied = self.copied == Some("link");

            if let Some(reason) = offline.filter(|reason| !reason.is_empty()) {
                body = body.child(
                    div()
                        .w_full()
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(amber)
                        .child(reason),
                );
            }
            if let Some((note, wrong)) = online.as_ref().and_then(copy_note) {
                body = body.child(
                    div()
                        .w_full()
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(if wrong { amber.into() } else { hsla(p.muted) })
                        .child(crate::app::screenshot_mode::masked_string(note)),
                );
            }
            body = body
                .child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.panel))
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(hsla(p.muted))
                        .child(privacy_note),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(6.0))
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(modal_section_title(&p, "Public URL"))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(hsla(p.muted))
                                        .child(remaining),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(32.0))
                                        .px(px(10.0))
                                        .rounded(px(
                                            crate::app::window::native_modal_kit::UI_RADIUS_SMALL,
                                        ))
                                        .border_1()
                                        .border_color(hsla(p.hairline))
                                        .bg(hsla(p.raised))
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(MODAL_MONO_FONT)
                                                .text_size(px(12.0))
                                                .text_color(hsla(p.foreground))
                                                .child(super::share_popover_view::broadcast_link(
                                                    &url,
                                                )),
                                        ),
                                )
                                .child({
                                    let copy_fills = p.primary_button_fills();
                                    div()
                                        .id("share-popover-copy-link")
                                        .role(gpui::Role::Button)
                                        .aria_label("Copy link")
                                        .flex_shrink_0()
                                        .h(px(32.0))
                                        .px(px(12.0))
                                        .rounded(px(
                                            crate::app::window::native_modal_kit::UI_RADIUS_SMALL,
                                        ))
                                        .bg(hsla(copy_fills.rest))
                                        .text_color(hsla(p.primary_button_text()))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .cursor_pointer()
                                        .hover(move |this| this.bg(hsla(copy_fills.hover)))
                                        .active(move |this| this.bg(hsla(copy_fills.pressed)))
                                        .child(
                                            svg()
                                                .path(if link_copied {
                                                    "titlebar/check.svg"
                                                } else {
                                                    "titlebar/copy.svg"
                                                })
                                                .size(px(13.0))
                                                .text_color(hsla(p.primary_button_text())),
                                        )
                                        .child(if link_copied {
                                            "Link copied"
                                        } else {
                                            "Copy link"
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_url.clone(),
                                            ));
                                            this.flash_copied("link", COPIED_FOR, cx);
                                        }))
                                }),
                        ),
                );

            if let Some(code) = passcode {
                let copy_code = code.clone();
                let code_copied = self.copied == Some("code");
                body = body.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.panel))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    svg()
                                        .path("titlebar/lock.svg")
                                        .size(px(14.0))
                                        .text_color(hsla(p.muted)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(hsla(p.muted))
                                        .child(ghostex_i18n::tr("Passcode")),
                                )
                                .child(
                                    div()
                                        .font_family(MODAL_MONO_FONT)
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(p.foreground))
                                        .child(super::share_popover_view::broadcast_code(&code)),
                                ),
                        )
                        .child(
                            div()
                                .id("share-popover-copy-code")
                                .role(gpui::Role::Button)
                                .aria_label("Copy passcode")
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(hsla(p.raised))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .text_size(px(12.0))
                                .text_color(hsla(p.foreground))
                                .cursor_pointer()
                                .hover(move |style| style.bg(hsla(p.raised_hover)))
                                .child(if code_copied { "Copied" } else { "Copy" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_code.clone(),
                                    ));
                                    this.flash_copied("code", COPIED_FOR, cx);
                                })),
                        ),
                );
            }

            let stop_id = share_id;
            body = body.child(div().pt(px(2.0)).child(modal_action_button(
                &p,
                "share-popover-stop",
                if self.busy {
                    "Stopping…"
                } else {
                    "Stop sharing"
                },
                None,
                ModalButtonTone::Danger,
                self.busy,
                move |this, _window, cx| this.stop_share(stop_id.clone(), cx),
                cx,
            )));
        } else {
            let passcode_on = self.passcode_on;
            let busy = self.busy;
            let online_row = self.online_row(&p, cx);
            let under_online = online_row.is_some();
            let leaving =
                (self.state.as_ref()).and_then(|state| leaving_note(&p, &state["copiesLeaving"]));
            body = body
                .children(leaving)
                .child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.panel))
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(hsla(p.muted))
                        .child(privacy_note),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(6.0))
                        .child(modal_section_title(&p, "Link expires"))
                        .child(modal_segmented_control(
                            &p,
                            "share-popover-expiry",
                            &EXPIRY_ITEMS,
                            self.expiry_index,
                            |this, idx, _window, cx| {
                                if !this.busy {
                                    this.expiry_index = idx;
                                    cx.notify();
                                }
                            },
                            cx,
                        )),
                )
                .child(
                    modal_panel(&p).children(online_row).child(
                        modal_panel_row(
                            &p,
                            "Require passcode",
                            Some("Ask visitors for a 6-digit code before opening."),
                            modal_switch(&p, passcode_on, busy),
                            under_online,
                        )
                        .id("share-popover-passcode-row")
                        .switch_row_press(
                            p.raised_hover,
                            busy,
                            RowToggle {
                                press: bind_press(cx, |this, _window, cx| {
                                    this.passcode_on = !this.passcode_on;
                                    cx.notify();
                                }),
                                switch: Some(RowSwitchA11y {
                                    label: SharedString::from("Require passcode"),
                                    checked: passcode_on,
                                    accessibility_id: Some(SharedString::from(
                                        "share-popover-passcode",
                                    )),
                                }),
                            },
                        ),
                    ),
                )
                .child(modal_action_button(
                    &p,
                    "share-popover-create",
                    if self.busy {
                        "Creating link…"
                    } else {
                        "Create share link"
                    },
                    self.busy.then(|| modal_spinner(p.primary_button_text())),
                    ModalButtonTone::Primary,
                    self.busy,
                    |this, _window, cx| this.create_share(cx),
                    cx,
                ));
        }

        let card = v_flex()
            .id("ghostex-share-link-popover")
            .track_focus(&self.focus_handle)
            .font_family(MODAL_UI_FONT)
            .w_full()
            .p(px(16.0))
            .gap(px(14.0))
            .rounded(px(surface.radius))
            .border_1()
            .border_color(surface.border)
            .bg(surface.fill)
            .text_color(hsla(p.foreground))
            .child(header)
            .child(body);

        let fit_listener = self.fit.listener(0.0);
        div().size_full().child(
            div()
                .w(px(POPOVER_WIDTH))
                .on_children_prepainted(move |bounds, window, cx| {
                    fit_listener(bounds, window, cx);
                })
                .child(card),
        )
    }
}

/// Copies `text` and says whether it is in the clipboard now: Linux and Windows can refuse a copy,
/// for one that comes while another app has the keyboard. A Mac takes every copy, and reading it
/// back there could make macOS ask the user first.
pub(crate) fn copy_and_check(text: String, cx: &mut App) -> Task<bool> {
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    if cfg!(target_os = "macos") {
        return Task::ready(true);
    }
    cx.spawn(async move |cx| {
        // The system tells the app of its own copy a moment later.
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        let now = cx.update(|cx| cx.read_from_clipboard_async()).await;
        matches!(now, Ok(Some(item)) if item.text().as_deref() == Some(text.as_str()))
    })
}

/// The open popover that asked for the link `id` makes, if it is still open.
fn asking_popover(id: &str) -> Option<gpui::Entity<ShareLinkPopoverWindow>> {
    ASKED_BY.with_borrow(|asked| asked.get(id)?.upgrade())
}

/// The link could not be made after every try (`app/pending_actions.rs`), whose row in the sidebar
/// keeps the reason and Retry: the popover that asked for it says so too.
pub(crate) fn share_link_failed(id: &str, reason: &str, cx: &mut App) {
    if let Some(popover) = asking_popover(id) {
        popover.update(cx, |popover, cx| {
            popover.link_failed(reason.to_string(), cx)
        });
    }
}

/// A share link the Share link popover's Create queued has landed (`app/pending_actions.rs`), and
/// the sidebar's row is gone. The popover shows the link; if it was closed, a toast does.
///
/// CDXC:Sharing 2026-12-28 DECISION:
/// User: "when I click on create share link it closes this window and then I have to open it again and then copy please when I click create share link just copy it directly into my clipboard and keep this open okay so I can see that it changed and it like became connected so I can share it". So the popover stays open, says that it is creating the link, then changes in place to the link, which is already copied ("Link copied"). A link that could not be made is said there too. Closed meanwhile, the link is still made and copied, and a toast says "Link copied"; when the copy did not work it says "Share link ready" with Copy link instead.
/// This replaces the part of the 2026-12-07 decision that closed the popover at once and copied nothing by itself. Its reason still counts, User: "creating a link to share it takes like 20 seconds after i click the button wish we can make it faster. OR we can move it to the "optimistic updates" dropdown in the top of the sidebar and have the user get a toast when one with a button to copy the link": gxserver keeps the tunnel up and starts it when the popover opens (server/src/sharing/provider.rs), the sidebar's pending list has a "Creating share link" row, and a failed link turns it into one with the reason and Retry.
pub(crate) fn share_link_created(
    action: &ghostex_gx_core::pending_actions::PendingAction,
    reply: &Value,
    cx: &mut App,
) {
    let status = reply
        .get("status")
        .or_else(|| reply.get("state"))
        .filter(|state| state.is_object());
    if action.machine_id.is_none()
        && let Some(status) = status
    {
        update_active_shares_from_state(status);
    }
    let Some(url) = reply["share"]["url"]
        .as_str()
        .filter(|url| !url.is_empty())
        .map(str::to_string)
    else {
        return;
    };
    if let Some(popover) = asking_popover(&action.id) {
        let status = status.cloned();
        popover.update(cx, |popover, cx| popover.link_created(status, url, cx));
        return;
    }
    // One left from before Ghostex was last closed is not copied over what is in the clipboard now.
    let copied = if ASKED_BY.with_borrow(|asked| asked.contains_key(&action.id)) {
        copy_and_check(url.clone(), cx)
    } else {
        Task::ready(false)
    };
    let (action, reply) = (action.clone(), reply.clone());
    cx.spawn(async move |cx| {
        let copied = copied.await;
        cx.update(|cx| show_link_toast(&action, &reply, url, copied, cx));
    })
    .detach();
}

/// The toast for a link whose popover was closed before it was there.
fn show_link_toast(
    action: &ghostex_gx_core::pending_actions::PendingAction,
    reply: &Value,
    url: String,
    copied: bool,
    cx: &mut App,
) {
    let Some(app) = crate::app::pending_actions::first_app(cx) else {
        return;
    };
    let passcode = reply["share"]["passcode"].as_str().map(str::to_string);
    let toast_id = format!("share-link-ready:{}", action.id);
    // Broadcast mode drops the passcode from the toast (the plan's inventory: the toast read
    // "Passcode 123456"); Copy passcode in the popover still has it.
    let description = match passcode {
        Some(passcode) if !crate::app::screenshot_mode::screenshot_mode_on() => {
            format!("{}. Passcode {passcode}.", action.subject)
        }
        _ => format!("{}.", action.subject),
    };
    if copied {
        let mut toast = link_copied_toast(toast_id);
        // The passcode stays until it was read.
        toast.persistent = reply["share"]["passcode"].is_string();
        toast.duration_ms = super::toast::GPUI_APP_TOAST_DEFAULT_DURATION_MS;
        toast.description = Some(description);
        app.update(cx, |app, cx| app.upsert_gpui_app_toast(toast, cx));
        return;
    }
    // An id of its own: the toast's button removes the ready toast after `run`.
    let copy_toast_id = format!("share-link-copied:{}", action.id);
    let copy_app = app.downgrade();
    let run: std::rc::Rc<dyn Fn(&mut App)> = std::rc::Rc::new(move |cx: &mut App| {
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        let toast_id = copy_toast_id.clone();
        let _ = copy_app.update(cx, |app, cx| {
            app.upsert_gpui_app_toast(link_copied_toast(toast_id), cx);
        });
    });
    app.update(cx, |app, cx| {
        app.upsert_gpui_app_toast(
            super::toast::GpuiAppToast {
                copy_text: None,
                id: toast_id,
                level: super::toast::GpuiAppToastLevel::Success,
                title: "Share link ready".to_string(),
                description: Some(description),
                loading: false,
                persistent: true,
                duration_ms: super::toast::GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: Some(super::toast::GpuiAppToastAction::ChatUndo(Box::new(
                    super::toast::GpuiChatUndoToast {
                        chat: gpui::WeakEntity::new_invalid(),
                        command: json!({ "copyShareLink": action.id }),
                        label: Some("Copy link".to_string()),
                        clock: Default::default(),
                        run: Some(run),
                    },
                ))),
                epoch: 0,
            },
            cx,
        );
    });
}

/// Shown in place of the ready toast once its Copy link was pressed, and for a link that was copied
/// by itself.
fn link_copied_toast(id: String) -> super::toast::GpuiAppToast {
    super::toast::GpuiAppToast {
        copy_text: None,
        id,
        level: super::toast::GpuiAppToastLevel::Success,
        title: "Link copied".to_string(),
        description: None,
        loading: false,
        persistent: false,
        duration_ms: 2_500,
        action: None,
        epoch: 0,
    }
}
