//! The floating window a chat page card opens: an agent's published HTML page (`ghostex show`)
//! over the chat, hidden by a click away (unless its Keep open pin is on, `keep_open`) or its Hide button, closed by Escape or its close button. The page's own script
//! (`page.rs`) opens its pictures in a viewer inside the page and remembers where the reader left
//! it, and a refresh button appears when the page's file changed on disk (`source.rs`).
//!
//! CDXC:SessionChat 2026-10-23 DECISION:
//! User: "fam when i click on a html inline page to open it it takes ages to show the window. please make it show the window instantly from first time (even if content inside it needs a second, but we should react to the click instantly)". The window opens on the click with its header and a loading state, and its page is created afterwards: on the window's next frame, or, on the first page of an app run, once the web runtime that click starts is up (`web_runtime_changed`). Before, the window waited for both: the runtime's start, and creating the page's browser, which blocks until Chromium has made it. `open_timing.rs` logs where an open's time goes.
//!
//! CDXC:SessionChat 2026-10-09 DECISION:
//! User: an agent's HTML page marked to open floating opens "in a pop up above the chat basically that when i click away goes away". A card whose block carries `"open": "popup"` opens its page here instead of in the browser.
//! CDXC:SessionChat 2026-10-22 DECISION:
//! User: the page window is harder to lose: clicking outside it no longer closes it on the first click, "have to click twice". The first click away arms it for `CLICK_AWAY_ARMED_FOR` (2 seconds, while the header says "Click outside again to close") and a second click away within that time closes it; Escape and the close button still close it at once. This supersedes the single click away of the 2026-10-09 decision above.
//! CDXC:SessionChat 2026-11-11 DECISION:
//! User's picks on the hide-page mockup (page-links/hide-page.html): a page hides instead of closing (option C of "When the page hides") when a link in it opens in the app's browser, from the Hide button beside its close x, and on any click outside it, which replaces the two clicks that closed it above; the x, Escape and sending its answers still close it for good. A hidden page is kept running (option A of "Bringing it back"): its window is only ordered out, so its pill in the chat's pills bar (app/visual_page_hidden.rs) brings it back at once in the same place and size, scrolled where it was, with every pick and note as it was. Hidden, it has no keyboard and takes no clicks.
//! CDXC:SessionChat 2026-10-09 WHY:
//! The page is loaded with `#gx-theme=light|dark`, which the bootstrap every published page starts with (server/src/visual_pages/theme.rs) reads before first paint, so the page wears the app's appearance rather than the system's. Links the page opens go to the reader's browser, so the window only ever shows the page itself.
//! CDXC:SessionChat 2026-11-04 DECISION:
//! User picked "A. No header" on Q1215 (issues-1027/page-window-glass/header-options.html): the page runs to the top edge, round glass buttons (Refresh, Open in browser, Close) float in its top-right corner, the page's own title is the only title, and the window is dragged from its top. The window has no header any more: a 42px band (`PAGE_BAND_HEIGHT`; 36px until the page's send bar moved into it on 2026-12-23) paints the page's own backdrop (`glass.rs`), so it reads as the page's top edge, holds the round controls at its right and the loading spinner or the "Click outside again to close" note at its left, and moves the window everywhere else (a double click: `window_fit.rs`). A floating page drops the template's top padding by as much (server/src/visual_pages/theme.rs), so its content starts where it would at the top of a browser tab and never sits under the controls. Supersedes the title and file line of the 2026-10-09 header.
//! CDXC:SessionChat 2026-11-04 WHY:
//! The controls can't float over the page itself: the page is a windowed CEF browser, a native view nothing drawn in the window can sit above, and a press the page passed back through the page bridge would arrive after its mouse-down, too late to start a window move (`start_window_move` drags with the event being handled). So the band is the window's own, and the page starts under it.
//! SEE-ALSO: apps/desktop/src/app/visual_page_modal_lifecycle.rs (open and close), apps/desktop/src/app/native_chat/visual.rs (the card), packages/gx-visual (the `open` mark).
mod bar_group;
mod busy_screen;
pub(crate) mod frame;
mod glass;
pub(crate) mod kept_draft;
mod live_backdrop;
mod more_menu;
mod more_menu_panel;
pub(crate) mod open_timing;
mod page;
mod page_submit;
mod place;
mod question_steps;
mod send_bar;
mod sender;
use sender::PageSender;
mod snooze_popover;
mod source;
pub(crate) mod window_fit;

pub(crate) use glass::{
    GLASS_LOOK_AGAIN, InWindowGlass, PAGE_TOP_DARK, PAGE_TOP_LIGHT, in_window_glass,
    in_window_look_script, in_window_picture_script, page_zoom_factor, warm_page_glass_picture,
};
pub(crate) use more_menu_panel::page_theme_row;
pub(crate) use page::{
    NEW_ANSWERS_FRAGMENT, READ_PAGE_THEME, page_id, page_shown, set_page_theme_script,
    switchable_theme, to_new_answers, with_theme_menu_query,
};
pub(crate) use page_submit::PAGE_SUBMIT_SCRIPT;
#[cfg(not(ghostex_web))]
pub(crate) use send_bar::{ItemKind, SendBar};

use super::native_modal_kit::*;
use crate::app::helpers::menu_letters::menu_letter_reader;
use crate::app::helpers::web_runtime::{
    WebRuntimeState, web_runtime_download_failure, web_runtime_download_failure_line,
    web_runtime_download_failure_title, web_runtime_loading, web_runtime_loading_message,
    web_runtime_state, web_runtime_try_again_label,
};
use crate::app::helpers::*;
use crate::app::native_chat::minimized_pages::PageOwnerChat;
use crate::app::render::web_runtime_prompt::web_runtime_details_button_label;
use crate::app::screenshot_mode::masked_string;
use crate::*;
use ghostex_gx_chat_core::PageStep;
use gpui::{
    App, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, StyledImage as _,
    Subscription, Task, Window, div, point, px, size,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{h_flex, v_flex};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

pub(crate) use super::page_band_geometry::PAGE_BAND_HEIGHT;

/// How far the page stops short of the window's left, right and bottom edges, which resize the
/// window there (`page_resize_edge` says where that is needed).
///
/// CDXC:SessionChat 2026-11-26 WHY:
/// Windows asks the window under the pointer where its resize edges are, and over the page that is the page's own browser window, which answers "inside": the page window could be resized only from its top band. The page now stops this far short of the window's left, right and bottom edges, so those strips belong to the window itself and resize it (gpui_windows' hit test for pop-ups), as a real frame rather than a hit-test override on the browser. macOS resizes a window from its border over any child view, so there the page runs to the edges.
/// CDXC:SessionChat 2026-12-28 WHY:
/// On Linux the edges of the page window did nothing on GNOME (#3034): the window asks for no frame (`child_window_decorations`), and a window manager that respects that gives it no edges to grab either. There the page stops short too, and the window's own strips lie in the gap (`render/linux_window_edges.rs`), as the main window's frame does. Hyprland resizes a window without a frame itself, over the page too, and ignores a window that asks for it, so there the page runs to the edges.
const RESIZE_EDGE: f32 = 6.0;

/// `RESIZE_EDGE` where the page has to leave room for the window's edges, else 0. A page beside the
/// chat has no window of its own.
fn page_resize_edge(beside: bool) -> f32 {
    #[cfg(all(target_os = "windows", not(ghostex_web)))]
    let needed = {
        let _ = beside;
        true
    };
    #[cfg(all(target_os = "linux", not(ghostex_web)))]
    let needed = !beside && !crate::linux_hyprland::running_on_hyprland();
    #[cfg(any(target_os = "macos", ghostex_web))]
    let needed = {
        let _ = beside;
        false
    };
    if needed { RESIZE_EDGE } else { 0.0 }
}

/// How wide the strips are that the window draws along its own edges: on Linux, where
/// `page_resize_edge` leaves room for them. Windows answers for its edges itself.
fn drawn_edge(beside: bool) -> f32 {
    if cfg!(target_os = "linux") {
        page_resize_edge(beside)
    } else {
        0.0
    }
}
use super::page_band_geometry::{CONTROL_INSET, CONTROL_SIZE};
use super::page_controls::{ControlGlass, control_button, keep_open_button};
use place::close_more_menu_on_press_beside;
pub(crate) use place::{PageArea, PagePlace};
/// The Refresh pill at its widest ("Refreshing…") with its gap.
const REFRESH_ROOM: f32 = 104.0;
/// Previous, Next and "100 of 100" with their gaps.
const STEP_ROOM: f32 = 2.0 * CONTROL_SIZE + 90.0;
/// The page a press of Previous or Next asks for has opened by then, or it won't.
const STEP_OPENS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);
const ICON_CLOSE: &str = "titlebar/x.svg";
const ICON_MORE: &str = "titlebar/dots.svg";
const ICON_SHARE: &str = crate::app::window::share_link_popover::view::ICON_SHARE;
const ICON_REFRESH: &str = "titlebar/refresh.svg";
const ICON_PREVIOUS: &str = "titlebar/chevron-left.svg";
const ICON_NEXT: &str = "titlebar/chevron-right.svg";
const ICON_HIDE: &str = "titlebar/window-minimize.svg";
/// The pin pair the app's other pins use (session popup, links list, account usage).
/// A focus loss this soon after a press in another window is that press, already counted.
const SAME_CLICK: Duration = Duration::from_millis(400);
/// Its own browser profile, so a page's storage never mixes with the Browser's or an
/// extension's.
pub(crate) const VISUAL_PAGE_CEF_PROFILE_ID: &str = "visual-pages";
/// Saves what the reader typed and where they scrolled synchronously before quit or reload
/// (`__flush` in server/src/visual_pages/theme.rs, `__ghostexPageScroll.flush` in page_script.js).
pub(crate) const FLUSH_DRAFT: &str = "try{window.ghostex&&ghostex.__flush&&ghostex.__flush();}finally{window.__ghostexPageScroll&&__ghostexPageScroll.flush&&__ghostexPageScroll.flush();}";
/// Asks the page to read its draft from its computer again (server/src/visual_pages/theme.rs
/// `__refresh`): typing done on the phone or another computer while this window was put aside
/// shows when it comes back, and a page replaced meanwhile shows its Replaced banner.
const REFRESH_DRAFT: &str = "window.ghostex&&ghostex.__refresh&&ghostex.__refresh();";
/// How long the app's quit waits for the page's flush, inside GPUI's 200 ms `SHUTDOWN_TIMEOUT`.
pub(crate) const FLUSH_ON_QUIT_WAIT: Duration = Duration::from_millis(150);

/// Whether the page's view stays off screen until the page has loaded, with the window's opening
/// message showing in its place.
///
/// CDXC:SessionChat 2026-12-07 WHY:
/// User, on the Linux desktop while gxserver was overloaded: "wtf is this status page? it's completely blank". Linux cannot hold the page's view see-through until the page paints (cef/shell/page_first_paint.rs), so the view went on screen at once, filled with the top colour of the page's own dusk or dawn, and stayed that way for as long as gxserver took to send the page: a window that looked exactly like a page with nothing on it, with only a small spinner in its band. There the view now stays off screen until the page's HTML is in (`html_arrived`, since 2026-12-08; before that until the whole load ended) or it has loaded (an unmapped X host window keeps loading, `set_native_view_visible` in cef/linux_x11.rs), and the window says "Opening the page…", then why it waits (`busy_screen.rs`). On macOS and Windows the view is see-through until the page paints, so the same message shows through it.
/// A windowless page (Windowless web views on) is never drawn before its first paint
/// (`hold_until_first_paint`) on any OS, Linux included, so it needs no wait.
fn view_waits_for_load() -> bool {
    cfg!(target_os = "linux") && !crate::cef::windowless_pages()
}
/// How long the band keeps a notice on screen.
const NOTICE_TIME: Duration = Duration::from_secs(8);
/// How long a page may take to arrive before the window says why it waits and offers a way out.
const SLOW_OPEN_AFTER: Duration = Duration::from_secs(4);
/// The waits between asking for a page that has not arrived again, the last one repeating. They
/// grow so a page a busy gxserver is still preparing is not cancelled over and over.
const RETRY_AFTER: [Duration; 4] = [
    Duration::from_secs(6),
    Duration::from_secs(10),
    Duration::from_secs(15),
    Duration::from_secs(20),
];

pub(crate) enum VisualPageModalCommand {
    /// Escape, the close button, or the page closing itself once its answers were sent.
    Close,
    /// A click away or the Hide button: the window is put aside, still running
    /// (app/visual_page_hidden.rs).
    Hide,
    /// Previous or Next page: the chat `owner` opens the page before or after `from` in its
    /// Chat Resources list, in this one's place.
    Step {
        owner: PageOwnerChat,
        from: String,
        back: bool,
    },
    /// The button that moves the page beside the chat, or back into a popup.
    MovePlace,
    /// The Keep open pin was turned on or off: the app saves it for every page window after this
    /// one (`chatPageKeepOpen`, `keep_open`).
    KeepOpen {
        on: bool,
    },
    /// The page was zoomed: the app saves the level for every page window after this one
    /// (`chatPageZoomLevel`, `page_zoom_level`).
    Zoomed {
        level: f64,
    },
    /// What its pill shows while it is hidden changed: whether a question is unanswered and how
    /// many are answered (`source.rs`), or the page's own title arrived for a page opened without
    /// one.
    TabChanged,
    /// The Settings hotkey pressed while the page had the keyboard: Settings opens over it, which
    /// puts the page aside as any other app window does.
    OpenSettings,
    /// The Try again link the window shows while the browser component's download has failed
    /// (CDXC:CefRuntime 2026-12-03 in app/web_runtime_install.rs): a download starts now.
    TryWebRuntimeDownloadAgain,
    RetryWebRuntime,
    /// Closes the window and opens the page in the reader's browser.
    OpenInBrowser {
        url: String,
    },
    /// Who sent it was pressed in the bar: the page is put aside and that chat opens where it was
    /// sent (`at`, epoch ms), in a pane of its own with Option or Alt (`beside`).
    OpenSender {
        project_id: String,
        session_id: String,
        open: serde_json::Value,
        beside: bool,
    },
    /// Prints the page `surface` shows to a PDF (app/visual_page_pdf.rs), and keeps the window open.
    ExportPdf {
        surface: Option<Entity<CefSurface>>,
    },
    /// A link the page opened (a new window or `target=_blank`), for the app to route by the
    /// machine the page came from. `outside`: its menu's Open link in default browser.
    OpenLink {
        url: String,
        outside: bool,
    },
    /// Publishing the page's changed file again failed (`source.rs`); the app says why.
    RefreshFailed {
        message: String,
    },
    /// A right-click on the page: the app opens its rows in the shared context menu over this
    /// window, at `position` in its coordinates (CDXC:ContextMenus 2026-11-16).
    ContextMenu {
        menu: cef::BrowserPageContextMenu,
        window: gpui::AnyWindowHandle,
        position: gpui::Point<gpui::Pixels>,
    },
    /// Close the right-click menu `ContextMenu` opened over this window, if it is still open: a
    /// press in the page or the window's band, Escape, the window losing focus or hiding.
    DismissContextMenu {
        window: gpui::AnyWindowHandle,
    },
    /// A notice for the app to show: how Import answers went (`more_menu.rs`).
    Notice {
        level: &'static str,
        title: String,
        message: String,
    },
    /// The page finished loading: ask the main app's hidden capturer to refresh its card picture
    /// if missing or stale (never flashing, scroll-locking, or baking wallpaper into the picture).
    PictureStalePage {
        url: String,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
    },
}

pub(crate) type VisualPageModalHost = Rc<dyn Fn(VisualPageModalCommand, &mut App)>;

pub(crate) struct GpuiVisualPageModalWindow {
    host: VisualPageModalHost,
    place: PagePlace,
    /// Which page window this is, for the app to tell a hidden one's commands from the shown one's.
    key: u64,
    /// The chat whose card opened the page, whose pills bar shows its pill while it is hidden
    /// (CDXC:SessionChat 2026-12-05 in app/native_chat/minimized_pages.rs).
    owner_chat: Option<PageOwnerChat>,
    /// Its place in the Chat Resources list it was opened from, for Previous and Next.
    step: Option<PageStep>,
    /// When one of them was last pressed: the page that opens takes this one's place, so this one
    /// closes instead of leaving a pill (`close_stepped_visual_pages`).
    stepped_at: Option<Instant>,
    /// gxserver says a question on the page has no answer yet (`source.rs`).
    questions_left: bool,
    /// Who sent the page: the agent, the chat's name and when (`sender` and `createdAtMs` of
    /// `readVisualPageSource`; an older gxserver leaves them out).
    sender: Option<PageSender>,
    /// When the page's count came in (`bar_group.rs`).
    bar_group: bar_group::BarGroup,
    /// gxserver says the user can ask the agent for changes to this page (`source.rs`).
    can_ask_for_changes: bool,
    /// gxserver says the user can withdraw this page (`source.rs`).
    can_withdraw: bool,
    /// Whether gxserver last said the page was answered (`answered`, from 2026-11-26 on), so a
    /// hidden page answered on another device closes (`source.rs` `note_answered`).
    page_answered: Option<bool>,
    /// Where the reader's answer is, for the menu's Take back answer (`source.rs`).
    page_answer: ghostex_gx_chat_core::extras::page_menu::PageAnswer,
    /// How many of the page's questions are answered, and how many it asks (`source.rs`).
    question_counts: Option<(u64, u64)>,
    /// The window is put aside (`set_hidden`).
    hidden: bool,
    /// The Keep open pin is on: clicks in Ghostex leave the window up (`keep_open`).
    keep_open: bool,
    /// When the window was last shown; presses elsewhere from before do not count.
    shown_at: Instant,
    /// Broadcast mode as the page was last loaded under; a flip reloads it (`render`).
    broadcast_loaded: bool,
    palette: ModalPalette,
    url: String,
    /// The page's title, for screen readers and its pill while hidden: the page shows its own.
    title: String,
    /// `title` came with the open (a page card); a page opened from a plain link to its address
    /// has none, so it takes the page's own title once the page reports it.
    title_known: bool,
    /// The title the page itself last reported.
    page_title: Option<String>,
    /// What the page is loaded from: `url` with the app's theme and `gx-floating=1`.
    page_url: String,
    surface: Option<Entity<CefSurface>>,
    /// The microphone the page's text boxes dictate with (app/page_dictation.rs).
    dictation: Option<crate::app::page_dictation::PageDictation>,
    /// Reads the page's bridge, for Dictate and for Send and Archive (`page_submit.rs`).
    _page_bridge: Option<Task<()>>,
    /// The page has loaded once; until then the header shows a spinner and the page's area says
    /// it is opening (`opening_message`).
    loaded: bool,
    /// The page has taken `SLOW_OPEN_AFTER` without arriving, so the window says why it waits.
    slow_open: bool,
    /// What the band says for a moment (`show_notice`).
    notice: Option<SharedString>,
    _notice_timer: Option<gpui::Task<()>>,
    /// The page's HTML has arrived and been read (`htmlReady` from `page_submit.js`), so the page
    /// is shown while its pictures still load; before it, a wait is gxserver's.
    html_ready: bool,
    /// Turns `slow_open` on after `SLOW_OPEN_AFTER`, then asks for the page again until it arrives.
    _slow_open_timer: Option<Task<()>>,
    error: Option<String>,
    /// Whether the Details button under a failed web runtime's notice has the exact reason open.
    runtime_details_shown: bool,
    focus_handle: FocusHandle,
    /// The page's id on the gxserver that serves it, for Refresh.
    page_id: Option<String>,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    /// The page's file changed on disk since it was published (`source.rs`).
    source_changed: bool,
    refreshing: bool,
    /// The open ⋯ menu (`more_menu.rs`), and where its button was last drawn.
    more_menu: Option<more_menu::OpenMoreMenu>,
    /// The page's send bar, drawn in the window's row (`send_bar.rs`).
    send_bar: send_bar::SendBar,
    /// The Snooze lengths' Custom… picker (`snooze_popover.rs`).
    snooze_popover: Option<gpui::AnyWindowHandle>,
    more_button: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The project and session that published the page, as gxserver names them
    /// (`readVisualPageSource`, `source.rs`), for the menu's Snooze.
    page_session: Option<(String, String)>,
    /// Whether the page is starred in that session's chat (`readVisualPageSource`'s `starred`, a
    /// gxserver from 2026-11-16 on), for the menu's Star page; `None` until it says.
    page_starred: Option<bool>,
    /// The page's theme while the reader may switch it, as the page last said (`more_menu.rs`
    /// reads it when the menu opens), for the menu's Dark theme or Light theme row; `None` hides it.
    page_theme: Option<&'static str>,
    /// The press in another window counted last, so the same press is never counted twice.
    counted_press: Option<Instant>,
    /// The page's right-click menu, while it may still be open (`open_page_context_menu`).
    page_context_menu: Option<PageContextMenu>,
    /// The Escape pressed in the page just now closed that menu, so it closes nothing else.
    escape_closed_menu: bool,
    /// This window, which the app's right-click menu names as the window it opened over.
    window_handle: gpui::AnyWindowHandle,
    _source_watch: Option<Task<()>>,
    /// What the page was last handed of the app's glass and theme (`glass.rs`).
    glass: glass::PageGlass,
    _glass_watch: Option<Task<()>>,
    /// Moves and resizes of the window, which move the page's picture with it (`glass.rs`).
    _glass_bounds: Option<Subscription>,
    /// Moves and resizes of the window, kept for the next page window (`frame.rs`).
    _frame_watch: Subscription,
    _frame_save: Option<Task<()>>,
    /// The size button and the band's double click (`window_fit.rs`).
    window_fit: window_fit::WindowFit,
    _click_away: Vec<Subscription>,
    /// The page's draft is flushed when the app quits and when the window goes away.
    _flush_draft: [Subscription; 2],
    /// What the page typed that its computer does not have yet, kept on disk (`kept_draft.rs`).
    kept: kept_draft::KeptDraft,
    _open: crate::app::visual_page_quit::OpenPageWindow,
    /// Find in the page, Cmd+F (app/page_find_bar.rs).
    find: crate::app::page_find_bar::PageFind,
    /// The page's "Ask for changes" box, under it (app/page_change_box.rs).
    change_box: crate::app::page_change_box::ChangeBoxSlot,
    /// The reader closed that box, which had the keyboard: this window takes it at the next draw,
    /// so that Escape is heard again.
    keys_back: bool,
}

/// Fades the page window out and closes it: the page's own close request, and its Send or Archive
/// handed to the app (`page_submit.rs`).
pub(super) async fn fade_out_and_close(
    modal: gpui::WeakEntity<GpuiVisualPageModalWindow>,
    own_window: gpui::AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
) {
    let beside = modal
        .read_with(cx, |modal, _| modal.beside())
        .unwrap_or(false);
    let wait = (!beside)
        .then(|| {
            own_window.update(cx, |_, window, cx| {
                crate::app::window::popup_frame::fade_out_popup_window(window, cx.reduce_motion())
            })
        })
        .and_then(|faded| faded.ok().flatten());
    if let Some(wait) = wait {
        cx.background_executor().timer(wait).await;
    }
    let _ = modal.update(cx, |this, cx| {
        (this.host)(VisualPageModalCommand::Close, cx)
    });
    // A window the close left standing (it was put aside meanwhile) shows again when it comes
    // back.
    if wait.is_some() {
        let _ = own_window.update(cx, |_, window, _| {
            crate::app::window::popup_frame::fade_in_popup_window(window, true)
        });
    }
}

/// "Opening the page…" while a page is on its way.
fn opening_message() -> impl IntoElement {
    v_flex()
        .items_center()
        .px(px(28.0))
        .text_center()
        .child(ghostex_i18n::tr("Opening the page…"))
}

/// Which side of the floating window's top band holds its controls, as the page's
/// `data-gx-controls` attribute (`server/src/visual_pages/kit.rs`).
pub(super) fn controls_side_attr(on_left: bool) -> &'static str {
    if on_left { "left" } else { "right" }
}

impl GpuiVisualPageModalWindow {
    /// `web_runtime_ready`: the web runtime is up, so the page is created on the window's next
    /// frame; otherwise the app creates it once the runtime it is starting is up
    /// (`web_runtime_changed`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        url: String,
        title: Option<String>,
        palette: ModalPalette,
        host: VisualPageModalHost,
        key: u64,
        owner_chat: Option<PageOwnerChat>,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        web_runtime_ready: bool,
        place: PagePlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let page_id = page::page_id(&url);
        let page_id_for_kept = page_id.clone();
        let remote_machine = remote.as_ref().map(|remote| remote.machine_id.clone());
        let focus_handle = cx.focus_handle();
        // Beside the chat, the keyboard stays with the message being written.
        let beside = place.beside.is_some();
        if !beside {
            focus_handle.focus(window, cx);
        }
        let theme = if palette.light { "light" } else { "dark" };
        let controls = controls_side_attr(super::round_close_button::close_buttons_on_left());
        let page_url = format!(
            "{}#gx-theme={theme}&gx-floating=1&gx-controls={controls}&gx-controls-inset={}{}",
            page::with_theme_menu_query(&url),
            CONTROL_INSET,
            page::to_new_answers(&url),
        );
        // Creating the page's browser holds the app until Chromium has made it, so it waits for
        // the frame after the window's first one: the window is on screen first.
        let modal = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            open_timing::mark("windowShown");
            if web_runtime_ready {
                let _ = modal.update(cx, |this, cx| this.create_surface(window, cx));
            }
        });
        let frame_watch =
            cx.observe_window_bounds(window, |this, window, cx| this.keep_frame(window, cx));
        // Another app taking focus leaves the page up (CDXC:AppModal 2026-11-13 on
        // `close_app_modal_on_click_in_ghostex`); a click in Ghostex still hides it.
        let mut click_away = if beside {
            vec![close_more_menu_on_press_beside(window, cx)]
        } else {
            let mut click_away =
                super::popup_dismissal::close_app_modal_on_click_in_ghostex(window, cx);
            click_away.push(observe_presses_elsewhere(window, cx));
            click_away
        };
        click_away.extend(dismiss_page_context_menu_on_click_away(window, cx));
        // CDXC:SessionChat 2026-11-05 WHY: an app quit (`cargo xtask rebuild` relaunches the app)
        // shuts Chromium down with the page still open, so the page never sees `pagehide` and
        // what the reader typed since its last save was lost (issues-1027/page-draft-loss). The
        // quit observer runs before GPUI drops the windows, and the page's flush is a synchronous
        // request the renderer sends to the network process itself, so it lands while the quit
        // waits. Closing the window also flushes, though `pagehide` saves then too.
        let flush_draft = [
            cx.on_app_quit(|this, cx| {
                this.flush_draft(cx);
                let wait = cx.background_executor().timer(FLUSH_ON_QUIT_WAIT);
                async move {
                    wait.await;
                }
            }),
            cx.on_release(|this, cx| {
                this.flush_draft(cx);
                if !this.loaded {
                    open_timing::finish_page(&this.url, "closedBeforeLoad");
                }
            }),
        ];
        let mut modal = Self {
            host,
            place,
            key,
            owner_chat,
            step: None,
            stepped_at: None,
            questions_left: false,
            sender: None,
            bar_group: bar_group::BarGroup::default(),
            can_ask_for_changes: false,
            change_box: Default::default(),
            keys_back: false,
            can_withdraw: false,
            page_answered: None,
            page_answer: Default::default(),
            question_counts: None,
            hidden: false,
            keep_open: keep_open(),
            shown_at: Instant::now(),
            broadcast_loaded: crate::app::screenshot_mode::screenshot_mode_on(),
            palette,
            url,
            title_known: title.is_some(),
            page_title: None,
            title: title.unwrap_or_else(|| "Live page".to_string()),
            page_url,
            surface: None,
            dictation: None,
            _page_bridge: None,
            loaded: false,
            slow_open: false,
            notice: None,
            _notice_timer: None,
            html_ready: false,
            _slow_open_timer: None,
            error: None,
            runtime_details_shown: false,
            focus_handle,
            page_id,
            remote,
            source_changed: false,
            more_menu: None,
            send_bar: send_bar::SendBar::default(),
            snooze_popover: None,
            page_session: None,
            page_starred: None,
            page_theme: None,
            more_button: Rc::default(),
            refreshing: false,
            counted_press: None,
            page_context_menu: None,
            escape_closed_menu: false,
            window_handle: gpui::Window::window_handle(window),
            _source_watch: None,
            glass: glass::PageGlass::new(palette.light),
            _glass_watch: None,
            _glass_bounds: None,
            _frame_watch: frame_watch,
            _frame_save: None,
            window_fit: Default::default(),
            _click_away: click_away,
            _flush_draft: flush_draft,
            kept: kept_draft::KeptDraft::new(
                page_id_for_kept.as_deref(),
                remote_machine.as_deref(),
            ),
            _open: crate::app::visual_page_quit::OpenPageWindow::new(),
            find: Default::default(),
        };
        modal.send_kept_draft_first(window, cx);
        modal.watch_pending_draft(cx);
        modal.watch_page_source(cx);
        // The window opens on its glass; the page, made on a later frame, appears on it.
        modal.sync_page_glass(false, window, cx);
        if !beside {
            modal.open_with_window_fit(window, cx);
        }
        modal
    }

    /// Asks the page to save its draft now (`FLUSH_DRAFT`).
    pub(crate) fn flush_draft(&self, cx: &mut App) {
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(FLUSH_DRAFT)
            });
        }
    }

    /// The web runtime the window is waiting for changed (`refresh_web_runtime_views`): once it
    /// is up the page is created; when it failed the window says why; while it is still loading
    /// the window keeps saying so (CDXC:CefRuntime 2026-12-03 in app/helpers/web_runtime.rs).
    pub(crate) fn web_runtime_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.surface.is_some() || self.error.is_some() {
            return;
        }
        if cef::context_initialized() {
            open_timing::mark("webRuntimeReady");
            self.create_surface(window, cx);
            return;
        }
        // A failed start is drawn from the runtime's own state (the body's failure notice), so the
        // page is still created if the runtime starts after a Retry elsewhere.
        if web_runtime_state().failed() {
            open_timing::finish("webRuntimeFailed");
        } else {
            self.runtime_details_shown = false;
        }
        cx.notify();
    }

    /// Creates the page's browser under the header.
    fn create_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.surface.is_some() || self.error.is_some() || self.kept.holds_page() {
            return;
        }
        let area = self.page_area(window);
        if area.size.width <= px(0.0) {
            // Beside the chat and not painted yet: `placed` makes it.
            return;
        }
        open_timing::mark("pageCreateStarted");
        let url = self.url.clone();
        let remote = self.remote.clone();
        // A remote machine's page can link to that machine's own localhost, which only the app
        // knows how to reach (`gpui_remote_machine_url`), so every link goes through it.
        let popup_open_handler: cef::BrowserPopupOpenHandler = {
            let modal = cx.weak_entity();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            Rc::new(move |requested_url, placement| {
                let modal = modal.clone();
                let mut async_cx = async_cx.clone();
                // Run on the next turn: this is called from inside CEF's message pump.
                foreground
                    .spawn(async move {
                        let _ = modal.update(&mut async_cx, |this, cx| {
                            (this.host)(
                                VisualPageModalCommand::OpenLink {
                                    url: requested_url,
                                    outside: placement
                                        == cef::BrowserPopupPlacement::DefaultBrowser,
                                },
                                cx,
                            );
                        });
                    })
                    .detach();
            })
        };
        // CDXC:PendingActions 2026-12-07 DECISION: Send and Archive close this window on the click and hand the answers to the app's pending actions (`page_submit.rs`), which supersedes the 2026-10-11 and 2026-11-12 decisions that closed it only after gxserver took the answers and kept it open when the send failed. A page whose host offers no hand-off (a page from an older gxserver) still closes itself once gxserver took its answers, which CEF reports as a close request: this window then fades out (`fade_out_and_close`) and closes.
        let own_window = gpui::Window::window_handle(window);
        let page_closed: cef::BrowserPageMetadataHandler = {
            let modal = cx.weak_entity();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            Rc::new(move |event| {
                let page_title = match event {
                    cef::BrowserPageMetadataEvent::CloseRequested => None,
                    cef::BrowserPageMetadataEvent::TitleChanged(title) => Some(title),
                    // A question key while the page has the keyboard (question_steps.rs).
                    cef::BrowserPageMetadataEvent::QuestionStepRequested(action_id) => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| {
                                    this.run_question_step(action_id, cx)
                                });
                            })
                            .detach();
                        return;
                    }
                    // Ctrl+F while the page has the keyboard on Windows and Linux, and what
                    // Chromium counted for the query (app/page_find_bar.rs).
                    cef::BrowserPageMetadataEvent::FindRequested => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| this.open_find(cx));
                            })
                            .detach();
                        return;
                    }
                    cef::BrowserPageMetadataEvent::FindResult {
                        match_count,
                        active_match_ordinal,
                        final_update,
                    } => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| {
                                    if this.find.take_result(
                                        match_count,
                                        active_match_ordinal,
                                        final_update,
                                    ) {
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        return;
                    }
                    cef::BrowserPageMetadataEvent::SettingsRequested => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| {
                                    (this.host)(VisualPageModalCommand::OpenSettings, cx)
                                });
                            })
                            .detach();
                        return;
                    }
                    // The page's menu never has the keyboard (CDXC:ContextMenus 2026-12-15 in
                    // cef/shell/lifecycle.rs).
                    cef::BrowserPageMetadataEvent::EscapePressed => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| {
                                    this.escape_closed_menu = this.dismiss_page_context_menu(cx);
                                });
                            })
                            .detach();
                        return;
                    }
                    cef::BrowserPageMetadataEvent::ContextMenuRequested(menu) => {
                        let modal = modal.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = modal.update(&mut async_cx, |this, cx| {
                                    let Some(origin) = this
                                        .surface
                                        .as_ref()
                                        .and_then(|surface| surface.read(cx).view_origin())
                                    else {
                                        return;
                                    };
                                    let position = origin + menu.place();
                                    let menu = this.open_page_context_menu(menu);
                                    (this.host)(
                                        VisualPageModalCommand::ContextMenu {
                                            menu,
                                            window: own_window,
                                            position,
                                        },
                                        cx,
                                    );
                                });
                            })
                            .detach();
                        return;
                    }
                    /*
                    CDXC:ContextMenus 2026-12-05 WHY:
                    User: "when i right click on an image inside the live page pop up and click on copy image that doesn't work ... make sure all copy actions in menu work in the live page pop up". The menu's Copy image, Copy link address and Copy image address rows hand what they copy to the page's owner (`run_browser_context_menu_command` in cef/shell/browser_handlers.rs), and this window dropped it, so they did nothing while the picture's own copy button, which copies inside the page, worked. It goes on the clipboard here the way every Browser page's does.
                    */
                    cef::BrowserPageMetadataEvent::CopyToClipboard(item) => {
                        let async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                async_cx.update(|cx| gpui_copy_to_clipboard(item, cx));
                            })
                            .detach();
                        return;
                    }
                    cef::BrowserPageMetadataEvent::CopyFailed(message) => {
                        let async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                async_cx.update(|cx| gpui_copy_failed_feedback(message, cx));
                            })
                            .detach();
                        return;
                    }
                    _ => return,
                };
                let modal = modal.clone();
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let Some(title) = page_title else {
                            fade_out_and_close(modal, own_window, &mut async_cx).await;
                            return;
                        };
                        let _ =
                            modal.update(&mut async_cx, |this, cx| this.take_page_title(title, cx));
                    })
                    .detach();
            })
        };
        // When the page finishes loading, ask the main app's hidden capturer to refresh its card
        // picture if missing or stale (`visual_page_background_pictures.rs`).
        let page_loaded: cef::PageLoadEndHandler = {
            let modal = cx.weak_entity();
            let page = url.clone();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            Rc::new(move || {
                let modal = modal.clone();
                let page = page.clone();
                let remote = remote.clone();
                let mut async_cx = async_cx.clone();
                // Run on the next turn: this is called from inside CEF's message pump.
                foreground
                    .spawn(async move {
                        let _ = modal.update(&mut async_cx, |this, cx| {
                            if !this.loaded {
                                open_timing::mark("pageLoaded");
                                open_timing::finish("loaded");
                                this.loaded = true;
                                this.reveal_page(cx);
                                cx.notify();
                            }
                            this.apply_remembered_zoom(cx);
                            this.send_question_step_keys(cx);
                            // The ⋯ menu shows its theme row only for a page that can switch.
                            this.read_page_theme(cx);
                            (this.host)(
                                VisualPageModalCommand::PictureStalePage { url: page, remote },
                                cx,
                            );
                        });
                    })
                    .detach();
            })
        };
        let page_top = if self.glass.light {
            glass::PAGE_TOP_LIGHT
        } else {
            glass::PAGE_TOP_DARK
        };
        // CDXC:SessionChat 2026-11-11 WHY: the page is made at the area under the band, with the
        // window's scale, instead of 1x1 (cef/shell/browser.rs `initial_frame`), and hidden until a
        // paint has placed it there (element/cef_surface.rs `show_when_placed`), so no frame from
        // before its real size or scale is ever seen: the "collapsed to the top left" flash.
        let edge = page_resize_edge(self.beside());
        let initial_frame = (
            gpui::Bounds::new(
                area.origin + point(px(edge), px(PAGE_BAND_HEIGHT)),
                size(
                    (area.size.width - px(2.0 * edge)).max(px(1.0)),
                    (area.size.height - px(PAGE_BAND_HEIGHT + edge)).max(px(1.0)),
                ),
            ),
            window.scale_factor(),
        );
        let created = cef_parent_native_view(window)
            .map_err(|error| error.to_string())
            .and_then(|parent| {
                CefSurface::try_new(
                    "ghostex-gpui-visual-page".to_string(),
                    parent,
                    self.page_url.clone(),
                    VISUAL_PAGE_CEF_PROFILE_ID.to_string(),
                    // The colour the browser starts from, unseen while the page is held until its
                    // first paint (`hold_until_first_paint` below).
                    0xff00_0000 | page_top,
                    false,
                    // Nothing under the page's view: the window's own backdrop shows there.
                    gpui::transparent_black(),
                    None,
                    false,
                    Some(popup_open_handler),
                    None,
                    Some(page_closed),
                    None,
                    None,
                    None,
                    Some(page_loaded),
                    None,
                    Some(initial_frame),
                    cx,
                )
            });
        open_timing::mark("pageCreated");
        match created {
            Ok(surface) => {
                // CDXC:SessionChat 2026-12-03 WHY:
                // On Windows a Live page window showed a flat grey box over its glass for about half a second before the page (reported 2026-12-03): the browser's view was on screen in its default background colour until the page's first frame, over a surface filled with the same colour. The view is now held see-through until the page has painted (cef/shell/page_first_paint.rs) and the surface fills nothing, so the window's backdrop (`glass.rs`, from its first frame on) shows until the page appears on it.
                CefSurface::hold_until_first_paint(&surface, cx);
                surface.read(cx).add_page_script(page::PAGE_SCRIPT);
                surface
                    .read(cx)
                    .add_page_script(page::PAGE_SCROLLBARS_SCRIPT);
                report_page_presses(&surface, window, cx);
                // Dictate starts only while this window is shown and the active one.
                let shown: crate::app::page_dictation::PageShown = {
                    let modal = cx.weak_entity();
                    let handle = gpui::Window::window_handle(window);
                    Rc::new(move |cx| {
                        cx.active_window().is_some_and(|active| active == handle)
                            && modal
                                .read_with(cx, |modal, _| !modal.hidden)
                                .unwrap_or(false)
                    })
                };
                self.install_page_bridge(&surface, shown, window, cx);
                close_on_page_escape(&surface, window, cx);
                surface.update(cx, |surface, _| {
                    surface.show_when_placed();
                    surface.keep_page_in_middle();
                    if !view_waits_for_load() {
                        surface.set_visible(true);
                    }
                });
                self.surface = Some(surface);
                self.start_slow_open_timer(cx);
                self.follow_page_glass(window, cx);
            }
            Err(error) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::CrashReports,
                    "gpui.cefSurface.createFailed",
                    serde_json::json!({ "surface": "visualPage", "error": error }),
                );
                open_timing::finish("pageCreateFailed");
                self.error = Some("This page could not be opened here.".to_string());
            }
        }
        cx.notify();
    }

    /// The page is on its way, not shown yet: the window's own message shows in its place.
    fn page_pending(&self) -> bool {
        self.surface.is_some() && !self.loaded && !self.html_ready && self.error.is_none()
    }

    /// Shows the busy screen once `SLOW_OPEN_AFTER` passed without the page's HTML, then asks for
    /// the page again after each wait in `RETRY_AFTER` (the last one repeating) until it arrives
    /// (CDXC:SessionChat 2026-12-08 DECISION in busy_screen.rs).
    fn start_slow_open_timer(&mut self, cx: &mut Context<Self>) {
        self._slow_open_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW_OPEN_AFTER).await;
            let shown = this.update(cx, |this, cx| {
                if !this.page_pending() {
                    return false;
                }
                open_timing::mark("slowOpenShown");
                this.slow_open = true;
                cx.notify();
                true
            });
            if !matches!(shown, Ok(true)) {
                return;
            }
            for attempt in 0.. {
                let wait = RETRY_AFTER[attempt.min(RETRY_AFTER.len() - 1)];
                cx.background_executor().timer(wait).await;
                let again = this.update(cx, |this, cx| {
                    if !this.page_pending() {
                        return false;
                    }
                    if let Some(surface) = &this.surface {
                        open_timing::mark("retried");
                        let page_url = this.page_url.clone();
                        surface.update(cx, |surface, _| surface.load_url(&page_url));
                    }
                    true
                });
                if !matches!(again, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Puts the page's view on screen once its HTML is in or it has loaded, where it was held off
    /// screen (`view_waits_for_load`).
    fn reveal_page(&mut self, cx: &mut Context<Self>) {
        self.slow_open = false;
        self._slow_open_timer = None;
        if !view_waits_for_load() {
            return;
        }
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| surface.set_visible(true));
        }
    }

    /// The page's HTML arrived and was read (`htmlReady`, page_submit.js): the page shows now and
    /// its pictures load in it.
    ///
    /// CDXC:SessionChat 2026-12-08 WHY:
    /// Linux held the page off screen until its whole load ended (CDXC:SessionChat 2026-12-07 on `view_waits_for_load`), so a page with large pictures stayed behind "Opening the page…" after its text was already there. The blank window that rule fixed was gxserver not having sent the page yet; once the HTML is read, the page has something to paint, so it shows from then on.
    pub(super) fn html_arrived(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        if self.html_ready || self.loaded {
            return;
        }
        // A message from another document the window loaded (an error page) does not count.
        if self.page_id.is_some() && path.and_then(page::page_id) != self.page_id {
            return;
        }
        open_timing::mark("htmlReady");
        self.html_ready = true;
        self.reveal_page(cx);
        cx.notify();
    }

    /// The busy screen (`busy_screen.rs`) once `SLOW_OPEN_AFTER` passed, before it "Opening the
    /// page…".
    fn busy_screen(&self) -> gpui::AnyElement {
        if !self.slow_open {
            return opening_message().into_any_element();
        }
        let p = self.palette;
        let ink = busy_screen::BusyInk {
            title: hsla(p.foreground),
            text: hsla(p.muted),
        };
        busy_screen::busy_card(ink, self.remote.is_some(), modal_spinner(p.muted))
    }

    /// Keeps where the reader moved the window and the size they gave it for the next page window,
    /// saved once the window has been still for a moment. A drag that ended where the window cannot
    /// stay reachable (another display it cannot be shown on, off the top of the screen) puts it
    /// back first (`frame::settle`, GitHub issue #560).
    ///
    /// CDXC:SessionChat 2026-11-19 WHY:
    /// User: "im not able to close the inline html that's on top of ghostex pls fix". A window hidden while it was still settling (a click away right after a drag or a minimise) was shown again by the move back: Windows' move (`set_window_frame`) shows the window it moves. The app still counted the page as hidden, so its ×, – and ⋯ were ignored (`handle_gpui_visual_page_modal_command` acts only for the shown page) and it stayed over Ghostex until a restart. A hidden window is neither kept nor moved back; only the app shows it again (`show_hidden_visual_page`).
    fn keep_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden || self.beside() {
            return;
        }
        // Windows parks a minimised window far off every screen, which is no move of the reader's.
        if frame::minimized(window) {
            return;
        }
        // The size button's own frame was kept when it was pressed (`window_fit.rs`).
        let fit = self.window_fit_now();
        if self.follow_window_fit(window, cx) {
            return;
        }
        if let Some(fit) = fit {
            self.left_window_fit(fit, window, cx);
        }
        if let Some(save) =
            frame::keep_moved_frame(&frame::PAGE_WINDOW, window, cx, |this: &Self| !this.hidden)
        {
            self._frame_save = Some(save);
        }
    }

    /// A click away hides the window (CDXC:SessionChat 2026-11-11 DECISION above), unless the Keep
    /// open pin is on (`keep_open`).
    fn click_away(&mut self, cx: &mut Context<Self>) {
        if !self.hidden && !self.beside() && !self.keep_open && !self.has_window_over(cx) {
            (self.host)(VisualPageModalCommand::Hide, cx);
        }
    }

    /// The Keep open pin's click: the window takes it at once, and the app saves it for the page
    /// windows after it.
    fn toggle_keep_open(&mut self, cx: &mut Context<Self>) {
        self.keep_open = !self.keep_open;
        (self.host)(VisualPageModalCommand::KeepOpen { on: self.keep_open }, cx);
        cx.notify();
    }

    /// A page opened without a title (a plain link to its address) is named by its own title,
    /// which its window and its pill while hidden show. So is any page once that title changes:
    /// the window shows another page or a newer version of it.
    fn take_page_title(&mut self, title: String, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() || title.starts_with("http") {
            return;
        }
        let before = self.page_title.replace(title.to_string());
        let changed = before.is_some_and(|before| before != title);
        if self.title_known && !changed {
            return;
        }
        if self.title != title {
            self.title = title.to_string();
            (self.host)(VisualPageModalCommand::TabChanged, cx);
            cx.notify();
        }
    }

    /// Says `text` in the band for a while: this window covers the app's own toasts.
    pub(crate) fn show_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self._notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn page_surface(&self) -> Option<&Entity<CefSurface>> {
        self.surface.as_ref()
    }

    pub(crate) fn key(&self) -> u64 {
        self.key
    }

    pub(crate) fn owner_chat(&self) -> Option<&PageOwnerChat> {
        self.owner_chat.as_ref()
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn page_id(&self) -> Option<&str> {
        self.page_id.as_deref()
    }

    pub(crate) fn remote_machine_id(&self) -> Option<&str> {
        self.remote
            .as_ref()
            .map(|remote| remote.machine_id.as_str())
    }

    pub(crate) fn display_title(&self) -> &str {
        self.page_title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(&self.title)
    }

    pub(crate) fn questions_left(&self) -> bool {
        self.questions_left
    }

    pub(crate) fn question_counts(&self) -> Option<(u64, u64)> {
        self.question_counts
    }

    /// The app put the window aside or brought it back. Hiding saves the page's draft at once and
    /// asks gxserver again whether questions are left, so the pill's count counts the last pick.
    pub(crate) fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        if hidden {
            if let Some(surface) = &self.surface {
                surface.update(cx, |view, _| view.stop_page_video());
            }
            self.close_more_menu(cx);
            self.dismiss_page_context_menu(cx);
            if let Some(dictation) = &self.dictation {
                dictation.cancel(cx);
            }
            self.flush_draft(cx);
            self.pause_page_glass();
            if let Some(surface) = &self.surface {
                surface.update(cx, |surface, _| surface.set_visible(false));
            }
            self.check_questions_left_soon(cx);
        } else {
            self.shown_at = Instant::now();
            // A page put aside before the pin was changed in another page window wears the
            // latest pick when it comes back.
            self.keep_open = keep_open();
            if let Some(surface) = &self.surface {
                let show_surface = !view_waits_for_load() || self.loaded || self.html_ready;
                surface.update(cx, |surface, _| {
                    if show_surface {
                        surface.set_visible(true);
                    }
                    surface.execute_app_owned_script(REFRESH_DRAFT);
                });
            }
            self.watch_page_source(cx);
            self.resume_pending_draft_watch(cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if event.keystroke.key == "tab"
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.alt
            && self.more_menu.is_none()
            && self.surface.is_none()
            && self.error.is_none()
            && (matches!(web_runtime_state(), WebRuntimeState::Failed { .. })
                || web_runtime_download_failure().is_some())
        {
            window.prevent_default();
            cx.stop_propagation();
            if modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return;
        }
        if event.keystroke.key == "escape" {
            window.prevent_default();
            cx.stop_propagation();
            // Escape closes the ⋯ menu, the page's right-click menu or a small window over the page
            // first, then the window.
            if self.more_menu.is_some() {
                self.dismiss_more_menu(cx);
                return;
            }
            if self.dismiss_page_context_menu(cx) || self.close_window_over(cx) {
                return;
            }
            self.close_past_preview(cx);
        }
    }

    /// Escape in the page, which left it alone. The first one closes the right-click menu, a small
    /// window over the page or the find bar, or leaves a text field; otherwise it closes the window,
    /// as the window's own does.
    fn page_escaped(&mut self, in_field: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden || std::mem::take(&mut self.escape_closed_menu) || self.close_window_over(cx)
        {
            return;
        }
        if self.find.is_open() {
            let surface = self.surface.clone();
            self.find.close_to_page(surface.as_ref(), window, cx);
            cx.notify();
        } else if in_field {
            if let Ok(root) = cef_parent_native_view(window) {
                cef::focus_gpui_root_view(root);
            }
            self.focus_handle.focus(window, cx);
        } else {
            self.close_past_preview(cx);
        }
    }

    /// The X or Escape: what the page shows large closes first, then the page.
    fn close_past_preview(&mut self, cx: &mut Context<Self>) {
        crate::app::page_preview::close_preview_or(self.surface.clone(), cx, |this, cx| {
            // Put aside meanwhile, it stays as it is.
            if !this.hidden {
                (this.host)(VisualPageModalCommand::Close, cx)
            }
        });
    }

    /// Cmd+F: the find bar over the page, its field given the keyboard on the next draw.
    fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.surface.is_none() || self.hidden {
            return;
        }
        self.find.open();
        cx.notify();
    }

    fn find_command(
        &mut self,
        command: crate::app::page_find_bar::PageFindCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::app::page_find_bar::PageFindCommand;
        let surface = self.surface.clone();
        match command {
            PageFindCommand::Close => self.find.close_to_page(surface.as_ref(), window, cx),
            PageFindCommand::Next => {
                self.find.navigate(true, surface.as_ref(), cx);
            }
            PageFindCommand::Previous => {
                self.find.navigate(false, surface.as_ref(), cx);
            }
        }
        cx.notify();
    }

    /// Puts the page at the last zoom any Live page was left at (`page_zoom_level`).
    fn apply_remembered_zoom(&mut self, cx: &mut Context<Self>) {
        let level = page_zoom_level();
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| {
                if (surface.zoom_level() - level).abs() > f64::EPSILON {
                    surface.set_zoom_level(level);
                }
            });
        }
    }

    /// Zooms the page (the Zoom In, Zoom Out and Reset Zoom hotkeys); the glass follows the new
    /// zoom on its next check (`glass.rs`).
    fn zoom_page(&mut self, zoom: impl FnOnce(&mut CefSurface), cx: &mut Context<Self>) {
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| zoom(surface));
            // Read back on the next turn: CEF applies the zoom asynchronously.
            let surface = surface.downgrade();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let Some(level) = surface
                    .read_with(cx, |surface, _| surface.zoom_level())
                    .ok()
                else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    (this.host)(VisualPageModalCommand::Zoomed { level }, cx);
                });
            })
            .detach();
            cx.notify();
        }
    }
}

impl GpuiVisualPageModalWindow {
    /// Shown while the page's file has changed on disk since the page was published.
    fn refresh_button(
        &self,
        glass: ControlGlass,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = if self.refreshing {
            "Refreshing…"
        } else {
            "Refresh"
        };
        super::page_controls::control_fill(div().id("visual-page-refresh"), glass)
            .role(gpui::Role::Button)
            .aria_label("Refresh the page: its file changed")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(CONTROL_SIZE))
            .px(px(10.0))
            .rounded_full()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(glass.text)
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, |window, cx| {
                crate::app::screenshot_mode::tooltip("The page's file changed. Reload it")
                    .build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.refresh_page(cx)))
            .child(modal_icon(ICON_REFRESH, 13.0, glass.text))
            .child(label)
    }

    /// Shows Previous and Next for a page opened from Chat Resources.
    pub(crate) fn set_step(&mut self, step: Option<PageStep>, cx: &mut Context<Self>) {
        self.step = step;
        cx.notify();
    }

    pub(crate) fn step(&self) -> Option<PageStep> {
        self.step
    }

    /// Whether Previous or Next was just pressed on this page.
    pub(crate) fn stepped_away(&self) -> bool {
        self.stepped_at
            .is_some_and(|at| at.elapsed() < STEP_OPENS_WITHIN)
    }

    /// Previous page, Next page and "14 of 86" for a page opened from Chat Resources.
    fn step_buttons(&self, glass: ControlGlass, cx: &Context<Self>) -> Option<gpui::Div> {
        let step = self.step?;
        let button = |id, icon, label, back: bool, works: bool| {
            let button = control_button(id, icon, label, glass);
            if !works {
                return button.opacity(0.4).cursor_default();
            }
            button.on_click(cx.listener(move |this, _, _, cx| {
                let (Some(owner), Some(from)) = (this.owner_chat.clone(), this.page_id.clone())
                else {
                    return;
                };
                this.close_more_menu(cx);
                this.stepped_at = Some(Instant::now());
                (this.host)(VisualPageModalCommand::Step { owner, from, back }, cx)
            }))
        };
        Some(
            h_flex()
                .flex_none()
                .gap(px(6.0))
                .child(button(
                    "visual-page-previous",
                    ICON_PREVIOUS,
                    "Previous page",
                    true,
                    step.at > 1,
                ))
                .child(button(
                    "visual-page-next",
                    ICON_NEXT,
                    "Next page",
                    false,
                    step.at < step.of,
                ))
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(12.5))
                        .text_color(glass.icon)
                        .child(format!("{} of {}", step.at, step.of)),
                ),
        )
    }

    /// The band over the page's top edge: nothing but the page's own backdrop, the round glass
    /// controls in one corner, the page's send bar across from them (`bar_group.rs`), and the
    /// loading spinner beside them. The rest of the band moves the window.
    fn top_band(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let glass = ControlGlass::for_theme(self.glass.light);
        let light = self.glass.light;
        let on_left = super::round_close_button::close_buttons_on_left();
        let refresh = self.source_changed || self.refreshing;
        let beside = self.beside();
        // The round buttons with their gaps and inset, and the Refresh pill at its widest.
        let buttons = if beside { 2.0 } else { 6.0 } + if self.place.can_move { 1.0 } else { 0.0 };
        let taken = CONTROL_INSET
            + buttons * CONTROL_SIZE
            + (buttons - 1.0) * 6.0
            + if refresh { REFRESH_ROOM } else { 0.0 }
            + if self.step.is_some() { STEP_ROOM } else { 0.0 };
        let steps = self.step_buttons(glass, cx);
        let group = self.bar_group(taken, glass, window, cx);
        let focused = self.send_bar.focused_button.clone();
        let ringed = |name: &str, button: gpui::Stateful<gpui::Div>| {
            let ring = gpui::rgba(if light { 0x71717bff } else { 0x8b919aff });
            button.when(focused == name, |button| {
                button.child(send_bar::focus_ring(ring))
            })
        };
        let strip = drawn_edge(beside);
        // The spinner stands beside the round buttons, where its going moves nothing.
        let spinner = (!self.loaded
            && self.error.is_none()
            && web_runtime_download_failure().is_none()
            && !web_runtime_state().failed())
        .then(|| modal_spinner(glass.icon));
        let notice = self.notice.clone().map(|notice| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
                .text_color(glass.text)
                .child(notice)
        });
        let space = div().flex_1();
        let status = h_flex().size_full().gap(px(8.0));
        // Previous and Next keep the band's outer end, where a longer or shorter send bar on the
        // next page doesn't move them from under the pointer.
        let status = if on_left {
            status
                .pl(px(12.0))
                .pr(px(CONTROL_INSET - strip))
                .children(spinner)
                .children(notice)
                .child(space)
                .children(group)
                .children(steps)
        } else {
            status
                .pl(px(CONTROL_INSET - strip))
                .pr(px(12.0))
                .children(steps)
                .children(group)
                .children(notice)
                .child(space)
                .children(spinner)
        };
        let close = control_button("visual-page-close", ICON_CLOSE, "Close", glass).on_click(
            cx.listener(|this, _, _, cx| {
                this.close_more_menu(cx);
                this.close_past_preview(cx)
            }),
        );
        // Hide sits beside the X (CDXC:SessionChat 2026-11-11 DECISION above): after it in the
        // left corner, before it at the right.
        let hide = control_button("visual-page-hide", ICON_HIDE, "Hide", glass).on_click(
            cx.listener(|this, _, _, cx| {
                this.close_more_menu(cx);
                (this.host)(VisualPageModalCommand::Hide, cx)
            }),
        );
        // Between the two (CDXC:SessionChat 2026-12-27 DECISION in window_fit.rs).
        let fit = self.window_fit_button(glass, cx);
        // CDXC:SessionChat 2026-11-26 DECISION:
        // User: "in live page swap pin with 3 dots button pls". The Keep open pin sits beside Hide and the ⋯ button beyond it: ⋯, pin, Hide, × in the right corner, and the mirror of that in the left corner (×, Hide, pin, ⋯); since 2026-12-27 the size button stands between Hide and the ×. Supersedes the pin beyond the ⋯ button, as it was first built for #778.
        let pin = keep_open_button(
            "visual-page-keep-open",
            self.keep_open,
            "Kept open: clicks in Ghostex don't hide it",
            glass,
            1.0,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.close_more_menu(cx);
            this.toggle_keep_open(cx);
        }));
        // CDXC:LivePages 2027-01-01 DECISION:
        // User: "different share icon, i like the 3 connected dots one, and please move it to be on the right side of the 3 dots" (Q4162). Share stands right of ⋯ in either corner. Beside a chat the bar has no room for it: there it is the menu's first way out.
        let share = control_button("visual-page-share", ICON_SHARE, "Share", glass).on_click(
            cx.listener(|this, _, window, cx| {
                this.close_more_menu(cx);
                let page_window = gpui::Window::window_handle(window);
                this.open_share(Some(page_window), cx);
            }),
        );
        // The ⋯ menu (Copy reference, Open in browser, Star page) is one button among these
        // controls (CDXC:SessionChat 2026-11-13 DECISION in more_menu.rs), beyond the pin; its
        // button's bounds place the menu.
        let more_bounds = self.more_button.clone();
        let more = control_button("visual-page-more", ICON_MORE, "More", glass)
            .relative()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_more_menu(window, cx)))
            .child(
                gpui::canvas(
                    move |bounds, _, _| more_bounds.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let place = self.place_button(glass, cx);
        let (close, fit, hide, pin, more, share) = (
            ringed("close", close),
            (!beside).then(|| ringed("fit", fit)),
            (!beside).then(|| ringed("hide", hide)),
            (!beside).then(|| ringed("pin", pin)),
            ringed("more", more),
            (!beside).then(|| ringed("share", share)),
        );
        let refresh = refresh.then(|| self.refresh_button(glass, cx));
        // The X sits in the band's left corner on macOS, before the status, and ends the right
        // corner's controls elsewhere (CDXC:AppModal 2026-11-10 in window/round_close_button.rs).
        let (leading_close, trailing_close) = if on_left {
            (
                Some(
                    h_flex()
                        .gap(px(6.0))
                        .child(close)
                        .children(fit)
                        .children(hide)
                        .children(pin)
                        .children(place)
                        .child(more)
                        .children(share)
                        .children(refresh),
                ),
                None,
            )
        } else {
            (
                None,
                Some(
                    h_flex()
                        .gap(px(6.0))
                        .children(refresh)
                        .child(more)
                        .children(share)
                        .children(place)
                        .children(pin)
                        .children(hide)
                        .children(fit)
                        .child(close),
                ),
            )
        };
        let leads = leading_close.is_some();
        let trails = trailing_close.is_some();
        let drag_band = div().id("visual-page-drag-band").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| this.close_more_menu(cx)),
        );
        h_flex()
            .flex_shrink_0()
            .h(px(PAGE_BAND_HEIGHT))
            .w_full()
            .items_center()
            .when_some(leading_close, |band, close| {
                band.child(
                    div()
                        .flex_shrink_0()
                        .self_start()
                        .pt(px(CONTROL_INSET))
                        .pl(px(CONTROL_INSET))
                        .child(close),
                )
            })
            .child(
                if beside {
                    crate::app::render::window_drag_region::window_drag_region(drag_band)
                } else {
                    Self::window_fit_band(drag_band, cx)
                }
                .flex_1()
                .min_w_0()
                // Under the window's top edge and beside the side one, which resize it on Linux.
                .self_end()
                .h(px(PAGE_BAND_HEIGHT - strip))
                .pb(px(strip))
                .when(!leads, |drag| drag.ml(px(strip)))
                .when(!trails, |drag| drag.mr(px(strip)))
                .child(status),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .self_start()
                    .pt(px(CONTROL_INSET))
                    .pr(px(CONTROL_INSET))
                    .items_center()
                    .children(trailing_close),
            )
    }
}

impl Render for GpuiVisualPageModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // CDXC:ScreenshotMode 2026-12-16 WHY: gxserver serves a page masked or not by Broadcast
        // mode when it is loaded (server/src/visual_pages/broadcast_mask.rs), so an open page is
        // loaded again when the switch flips; the reload keeps its draft and scroll (`reload_page`).
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        if broadcast != self.broadcast_loaded {
            self.broadcast_loaded = broadcast;
            self.reload_page(cx);
        }
        if !self.beside() {
            super::window_name::name_window(window, &self.title, cx);
        }
        let p = self.palette;
        let band = self.top_band(window, cx);
        self.find.sync(
            |this: &mut Self| &mut this.find,
            |this: &Self| this.surface.clone(),
            true,
            window,
            cx,
        );
        if std::mem::take(&mut self.keys_back) && !self.find.input_focused(window, cx) {
            self.focus_handle.focus(window, cx);
        }
        let find_bar = self.find.render(
            "visual-page-find",
            None,
            Rc::new(|this: &mut Self, command, window, cx| this.find_command(command, window, cx)),
            cx,
        );
        let beside = self.beside();
        let edge = page_resize_edge(beside);
        let runtime_button = |id: &'static str, label: &'static str| {
            let label = ghostex_i18n::tr(label);
            div()
                .id(id)
                .tab_index(0)
                .role(gpui::Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .underline()
                .hover(|this| this.opacity(0.8))
                .focus_visible(move |this| this.shadow(ui_focus_ring(p.focus_border)))
                .child(label)
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(edge))
            .pb(px(edge))
            .children(self.surface.clone())
            .when(self.surface.is_none() && self.error.is_none(), |this| {
                let this = this
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted));
                match web_runtime_download_failure() {
                    Some(failure) => this.child(
                        v_flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(28.0))
                            .text_center()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.foreground))
                                    .child(ghostex_i18n::tr(web_runtime_download_failure_title(
                                        failure,
                                    ))),
                            )
                            .child(div().text_size(px(12.5)).max_w(px(250.0)).child(
                                ghostex_i18n::tr(web_runtime_download_failure_line(failure)),
                            ))
                            .child(
                                runtime_button(
                                    "visual-page-web-runtime-try-again",
                                    web_runtime_try_again_label(failure),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.focus_handle.focus(window, cx);
                                        (this.host)(
                                            VisualPageModalCommand::TryWebRuntimeDownloadAgain,
                                            cx,
                                        )
                                    },
                                )),
                            ),
                    ),
                    None if web_runtime_loading() => this.child(web_runtime_loading_message()),
                    // The runtime failed to start: its plain notice, and the exact reason only
                    // behind Details (CDXC decision 2026-11-03: raw output only behind Details).
                    None => match web_runtime_state() {
                        WebRuntimeState::Unavailable(notice) => this.child(masked_string(notice)),
                        WebRuntimeState::Failed { reason, details } => {
                            let shown = self.runtime_details_shown;
                            this.child(
                                v_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(28.0))
                                    .text_center()
                                    .child(masked_string(reason.notice()))
                                    .when(reason.can_retry(), |this| {
                                        this.child(
                                            runtime_button(
                                                "visual-page-web-runtime-retry",
                                                "Retry",
                                            )
                                            .on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.focus_handle.focus(window, cx);
                                                    (this.host)(
                                                        VisualPageModalCommand::RetryWebRuntime,
                                                        cx,
                                                    )
                                                }),
                                            ),
                                        )
                                    })
                                    .child(
                                        runtime_button(
                                            "visual-page-web-runtime-details",
                                            web_runtime_details_button_label(shown),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.runtime_details_shown =
                                                    !this.runtime_details_shown;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .when(shown, |this| {
                                        this.child(
                                            div()
                                                .id("visual-page-runtime-error-text")
                                                .max_h(px(160.0))
                                                .overflow_y_scroll()
                                                .text_size(px(12.0))
                                                .child(masked_string(details.as_ref())),
                                        )
                                    }),
                            )
                        }
                        _ => this.child(opening_message()),
                    },
                }
            })
            // Under the page's view until the page's HTML is in: the view is see-through until it
            // paints, or off screen (`view_waits_for_load`). Drawn only, never pressed.
            .when(self.page_pending(), |this| {
                let busy = self.busy_screen();
                this.relative().child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(busy),
                )
            })
            .when_some(self.error.clone(), |this, error| {
                this.flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(crate::app::screenshot_mode::masked_string(error))
            });
        // The page's own backdrop runs under the band (`glass.rs`): its picture and tint, or the
        // top colour of its painted dusk or dawn.
        let page_top = if self.glass.light {
            glass::PAGE_TOP_LIGHT
        } else {
            glass::PAGE_TOP_DARK
        };
        div()
            .id("ghostex-gpui-visual-page-modal")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(gpui::rgb(page_top))
            .child(crate::app::window::menu_press::watch_presses())
            // A press on the page itself reaches them as a page press.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.close_window_over(cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            // The ⋯ menu's own windows never take the keyboard: its letters are read here.
            .when(self.more_menu.is_some(), |root| {
                let page = cx.weak_entity();
                root.child(menu_letter_reader(
                    "visual-page-menu-letters",
                    move |letter, _, cx| {
                        let _ = page.update(cx, |this, cx| this.pick_more_letter(letter, cx));
                    },
                ))
            })
            // The Settings hotkey and the question keys while the window's own band has the
            // keyboard (the page's keys arrive as `SettingsRequested` and
            // `QuestionStepRequested` instead).
            .on_action(cx.listener(
                |this, action: &crate::app::hotkeys::RunConfiguredGhostexHotkey, _, cx| {
                    if this.beside() {
                        // Inside the main window every other hotkey is the app's.
                        if !this.run_question_step(&action.action_id, cx) {
                            cx.propagate();
                        }
                    } else if action.action_id == "openSettings" {
                        (this.host)(VisualPageModalCommand::OpenSettings, cx);
                    } else {
                        // The question keys step this page (question_steps.rs).
                        this.run_question_step(&action.action_id, cx);
                    }
                },
            ))
            // CDXC:Hotkeys 2026-12-10 WHY: User: "in live page on macos i want to be able to do
            // cmd + = and cmd + - and cmd + 0 (like i can on windows) to zoom the ui". The Zoom In,
            // Zoom Out and Reset Zoom hotkeys zoom this window's page with Chromium's page zoom,
            // the same call the Browser pane and the Windows page keyboard handler make
            // (cef/shell/lifecycle.rs), instead of scaling the app's UI. Chromium keeps the level
            // for the page's address, as it does on Windows and Linux.
            // Find (Cmd+F), Find Next and Find Previous in the page (app/page_find_bar.rs): the
            // keys reach this window while the page has the keyboard on macOS, and a windowless
            // page hands them back when it leaves them alone.
            .on_action(cx.listener(
                |this, _: &crate::app::actions::FindInFocusedTerminal, _, cx| {
                    this.open_find(cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::actions::FindNextInFocusedBrowser, window, cx| {
                    if this.find.is_open() {
                        this.find_command(
                            crate::app::page_find_bar::PageFindCommand::Next,
                            window,
                            cx,
                        );
                    } else {
                        this.open_find(cx);
                    }
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::actions::FindPreviousInFocusedBrowser, window, cx| {
                    if this.find.is_open() {
                        this.find_command(
                            crate::app::page_find_bar::PageFindCommand::Previous,
                            window,
                            cx,
                        );
                    } else {
                        this.open_find(cx);
                    }
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::actions::ZoomInFocusedSurface, _, cx| {
                    this.zoom_page(|surface| surface.zoom_in(), cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::actions::ZoomOutFocusedSurface, _, cx| {
                    this.zoom_page(|surface| surface.zoom_out(), cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::actions::ResetFocusedSurfaceZoom, _, cx| {
                    this.zoom_page(|surface| surface.reset_zoom(), cx);
                },
            ))
            // A press anywhere in the window's own band closes the page's right-click menu.
            .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                this.dismiss_page_context_menu(cx);
            }))
            .when_some(self.glass.backdrop.as_ref(), |this, backdrop| {
                this.child(
                    div()
                        .absolute()
                        .left(backdrop.rect.origin.x)
                        .top(backdrop.rect.origin.y)
                        .w(backdrop.rect.size.width)
                        .h(backdrop.rect.size.height)
                        .child(
                            gpui::img(backdrop.image.clone())
                                .size_full()
                                .object_fit(gpui::ObjectFit::Fill),
                        ),
                )
                .child(div().absolute().inset_0().bg(backdrop.tint))
            })
            .aria_label(self.title.clone())
            .child(band)
            // Find in the page, a row of the window's own between its band and the page.
            .children(
                find_bar.map(|bar| div().flex_shrink_0().px(px(drawn_edge(beside))).child(bar)),
            )
            .child(body)
            .map(|page| {
                #[cfg(all(target_os = "linux", not(ghostex_web)))]
                if edge > 0.0 {
                    return page.children(self.edge_strips(edge, window, cx));
                }
                page
            })
            .children(self.change_box.shown())
    }
}

impl Drop for GpuiVisualPageModalWindow {
    /// A window closed right after it was moved or resized still leaves its frame for the next one.
    fn drop(&mut self) {
        if self._frame_save.take().is_some() {
            frame::PAGE_WINDOW.save();
        }
    }
}

/// Presses in the app's other windows after the page window opened, each one a click away. On
/// macOS and Windows the first one also takes focus from the window, which the shared click-away
/// rule reports too; `close_from_corner` drops that report so one press counts once.
fn observe_presses_elsewhere(
    window: &mut Window,
    cx: &mut Context<GpuiVisualPageModalWindow>,
) -> Subscription {
    let own_window = gpui::Window::window_handle(window).window_id();
    cx.observe_global_in::<super::popup_dismissal::MainWindowPointerPress>(
        window,
        move |this, _, cx| {
            let press = *cx.global::<super::popup_dismissal::MainWindowPointerPress>();
            if press.at <= this.shown_at
                || press.window == own_window
                || this.counted_press == Some(press.at)
            {
                return;
            }
            this.counted_press = Some(press.at);
            this.click_away(cx);
        },
    )
}

/// The page's right-click menu the app was asked to open over this window.
///
/// CDXC:ContextMenus 2026-11-18 WHY:
/// User: "when i right click in inline html i can't click outside that context menu to hide that context menu pls fix". The menu is the app's own (CDXC:ContextMenus 2026-11-16 in cef/shell/browser_handlers.rs), drawn in a non-activating popup window, so it closes on the presses GPUI sees and those the main window's pages report. A press in this window's page reached neither: the page is a native CEF view, and only the main window reports its page presses on macOS. The window now closes the menu itself, like every other menu: on a press in its page (`report_page_presses`) or its band, on Escape (which closed the whole window instead), and when the window loses focus or hides.
struct PageContextMenu {
    /// Held by the menu's rows: gone once the menu has closed, however it closed.
    run: std::rc::Weak<dyn Fn(i32)>,
    opened_at: Instant,
}

impl GpuiVisualPageModalWindow {
    /// Remembers `menu` as open from now, and returns it as the window shows it.
    fn open_page_context_menu(
        &mut self,
        menu: cef::BrowserPageContextMenu,
    ) -> cef::BrowserPageContextMenu {
        self.page_context_menu = Some(PageContextMenu {
            run: Rc::downgrade(&menu.run),
            opened_at: Instant::now(),
        });
        menu
    }

    /// Asks the app to close the page's right-click menu if it may still be open; returns whether
    /// it was. Forgets it either way, so a menu that already went away costs at most one Escape.
    fn dismiss_page_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.page_context_menu.take() else {
            return false;
        };
        if menu.run.strong_count() == 0 {
            return false;
        }
        (self.host)(
            VisualPageModalCommand::DismissContextMenu {
                window: self.window_handle,
            },
            cx,
        );
        true
    }
}

/// Once the page has the keyboard, by a click in it, this window hears no Escape of its own
/// (CDXC:FocusRouting 2026-12-28 in cef/shell/lifecycle.rs).
fn close_on_page_escape(
    surface: &Entity<CefSurface>,
    window: &mut Window,
    cx: &mut Context<GpuiVisualPageModalWindow>,
) {
    let modal = cx.weak_entity();
    let own_window = gpui::Window::window_handle(window);
    let async_cx = cx.to_async();
    let foreground = cx.foreground_executor().clone();
    surface
        .read(cx)
        .set_find_callbacks(Some(cef::BrowserFindCallbacks {
            // This window's find goes through its page metadata handler.
            requested: Rc::new(|| {}),
            result: Rc::new(|_, _, _| {}),
            escaped: Rc::new(move |in_field| {
                let modal = modal.clone();
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let _ = own_window.update(&mut async_cx, |_, window, cx| {
                            modal.update(cx, |this, cx| this.page_escaped(in_field, window, cx))
                        });
                    })
                    .detach();
            }),
        }));
}

/// A press in the page is one GPUI never sees. Linux reports it from Chromium's X11 child and
/// Windows from the page taking focus (popup_dismissal::PagePointerPress); macOS reports it from
/// AppKit's mouse-down on the page, here recorded the same way for this window only.
fn report_page_presses(
    surface: &Entity<CefSurface>,
    window: &mut Window,
    cx: &mut Context<GpuiVisualPageModalWindow>,
) {
    let own_window = gpui::Window::window_handle(window).window_id();
    let async_cx = cx.to_async();
    let foreground = cx.foreground_executor().clone();
    surface.read(cx).on_page_pointer_down(Rc::new(move || {
        let async_cx = async_cx.clone();
        // Inside AppKit's event: record it once the app is free.
        foreground
            .spawn(async move {
                async_cx.update(|cx| {
                    super::popup_dismissal::note_page_focus(own_window, cx);
                });
            })
            .detach();
    }));
}

/// Closes the page's right-click menu on a press in this window's page made after it opened, and
/// when the window loses focus to another window or app (on Linux, once focus left the app: the
/// menu's own popup takes focus there).
fn dismiss_page_context_menu_on_click_away(
    window: &mut Window,
    cx: &mut Context<GpuiVisualPageModalWindow>,
) -> [Subscription; 3] {
    let own_window = gpui::Window::window_handle(window).window_id();
    let modal = cx.entity().downgrade();
    [
        cx.observe_global_in::<super::popup_dismissal::PagePointerPress>(
            window,
            move |this, _, cx| {
                let press = *cx.global::<super::popup_dismissal::PagePointerPress>();
                if !super::popup_dismissal::page_press_closes_popups_in(own_window, press) {
                    return;
                }
                // The ⋯ menu opens from a GPUI click, never from the page, so any page press
                // seen while it is open came after it (user: "allow me to close this pop up in
                // live page by clicking on the live page").
                if this.more_menu.is_some() {
                    this.close_more_menu(cx);
                }
                if this
                    .page_context_menu
                    .as_ref()
                    .is_some_and(|menu| press.at > menu.opened_at)
                {
                    this.dismiss_page_context_menu(cx);
                }
            },
        ),
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() || this.page_context_menu.is_none() {
                return;
            }
            super::popup_dismissal::dismiss_on_focus_loss(this, window, cx, |this, _, cx| {
                this.dismiss_page_context_menu(cx);
            });
        }),
        // Escape closes the menu, which never has the keyboard (CDXC:ContextMenus 2026-12-15 in
        // cef/shell/lifecycle.rs): this window's own keys here, the page's through
        // `EscapePressed`.
        cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if key.key != "escape"
                || key.modifiers.modified()
                || gpui::Window::window_handle(window).window_id() != own_window
            {
                return;
            }
            let dismissed = modal
                .update(cx, |this, cx| this.dismiss_page_context_menu(cx))
                .unwrap_or(false);
            if dismissed {
                cx.stop_propagation();
            }
        }),
    ]
}

impl ModalCornerClose for GpuiVisualPageModalWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_past_preview(cx);
    }

    /// Only a click outside the window needs the same-click guard and two-step dismissal.
    fn close_on_click_away(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let pressed_just_now = super::popup_dismissal::latest_main_window_press(cx)
            .is_some_and(|press| press.at.elapsed() < SAME_CLICK);
        if !pressed_just_now {
            self.click_away(cx);
        }
    }

    /// It draws its own close button in its header.
    fn shows_corner_close(&self, _cx: &App) -> bool {
        false
    }

    /// The Keep open pin leaves the window up on a click in Ghostex (`keep_open`), and so does a
    /// small window over it that takes the keyboard from this one (`has_window_over`).
    fn keeps_open_on_click_away(&self, _window: &Window, cx: &App) -> bool {
        self.keep_open || self.has_window_over(cx)
    }
}

/// The Keep open pin as last left in any page window, on any project and (synced) any of the
/// user's computers: Settings' `chatPageKeepOpen`.
///
/// CDXC:SessionChat 2026-11-26 DECISION:
/// User picked "Build the Keep open pin" for GitHub issue #778 (triage-1126c, Q5156: on Windows the page window "closes" on a click back in the main window, while they want to read it as they work in other threads), with: "add the pin, and make all live pages remember what the user picked for that pin basically so next time he opens a live page it's pinned/unpinned based on last time (across all projects etc)". A pin among the band's round controls turns Keep open on and off. While it is on, presses in Ghostex's other windows and Ghostex coming back by a click leave the window up and where it was (it stays above the main window, its parent); Hide, ×, Escape, sending its answers, a link opening in the app's Browser and opening another dialog still put it aside or close it as before. The pick is one setting, not per page or project: every page window opens with the last pick, a page put aside comes back with it, and it syncs to the user's other computers whatever Settings > Sync says (gx-core `ALWAYS_SYNCED_KEYS`). Off by default, so the 2026-11-11 click away stays the default.
fn keep_open() -> bool {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatPageKeepOpen")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// The zoom the last Live page was left at, Settings' `chatPageZoomLevel` (Chromium zoom level,
/// 0 is 100%).
///
/// CDXC:SessionChat 2026-12-10 DECISION:
/// GitHub issue #1531 (Live page zoom): the user picked "remember the last zoom and apply it to every Live page opened". Every page window opens at the zoom the last one was left at, across pages, projects and computers' hosts (Chromium's own per-address zoom would differ by page address). Kept on this computer only, like the window's size; Cmd+0 / Ctrl+0 puts it back to 100% for the pages after it too.
fn page_zoom_level() -> f64 {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatPageZoomLevel")
        .and_then(serde_json::Value::as_f64)
        .filter(|level| level.is_finite())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floating_controls_fit_inside_the_band_over_the_page() {
        assert!(CONTROL_INSET + CONTROL_SIZE <= PAGE_BAND_HEIGHT);
    }

    /// A floating page starts under the band, so its template drops the band's height from its
    /// 56px top padding and its content lands where it would at the top of a browser tab.
    #[test]
    fn a_floating_page_drops_the_band_from_its_top_padding() {
        let theme = include_str!("../../../../../server/src/visual_pages/theme.rs");
        let padding = 56.0 - PAGE_BAND_HEIGHT;
        assert!(theme.contains(&format!(
            "html[data-gx-band] gx-page,html[data-gx-band] gx-questions:not([data-gx-seen]){{padding-top:{padding}px}}"
        )));
    }
}
