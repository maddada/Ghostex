//! Broadcast mode's cover for web pages: while it is on, every web view (Browser tabs and their
//! own windows, the Code tab, Claude and the other built-in sites, Claude cloud panes, the Work
//! view, extension views) shows a native card instead of its page until the user allows that one
//! tab. The page's CEF view is hidden, never drawn over (ai/ui-rules.md "Native layout and hit-testing
//! discipline"): the card is laid out in the page's place, as the sleeping card is.
//!
//! CDXC:ScreenshotMode 2026-12-16 DECISION:
//! OrcDev, on the Broadcast mode plan: "Web views (Browser, built-in sites, Work): Covered until you allow that tab; localhost shown." A page on this computer (localhost, 127.0.0.1, [::1]) in a Browser tab, or a website view the user pointed at one, is the user's own dev app and stays streamable; Ghostex's own pages on localhost (Work, extension pages, Code) are covered like any other.
//! "Code tab: Cover the tab until allowed (covers its terminal and search too). No Code extension for now." One Show this tab uncovers the Code tab and its extra windows together.
//! Show this tab is the one way to see a covered page, for that tab only, and every allowance is forgotten when Broadcast mode turns off (the "Seeing a hidden value" DECISION in app/screenshot_mode.rs).
//! SEE-ALSO: apps/desktop/src/app/screenshot_mode.rs (the switch), terminal_sync/cef_and_command_terminal_focus.rs (`update_active_mode_cef_child_visibility`, where covered pages are hidden), workarea/runtime_surfaces.rs (`project_workarea_view_may_show_page`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::v_flex;

use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::sleeping_card::{view_card_button, view_card_frame};
use crate::*;

/// A page Broadcast mode covers, as the user allows it: one tab or view.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CoverKey {
    /// By the tab's `notification_target`: a tab id is one project's own, so allowing tab 3 of one
    /// project uncovered tab 3 of every other.
    BrowserTab(uuid::Uuid),
    /// The Code tab and all its windows.
    Code,
    Work,
    Extension(ExtensionId),
    ClaudeCloudChat(String),
    WebBlock(String),
    /// A file whose name says it holds secrets (`.env`, a key), by its path: the Files view and
    /// the Agents Hub editor.
    File(String),
}

#[derive(Default)]
struct CoverState {
    /// Broadcast mode as the last frame saw it.
    on: bool,
    allowed: HashSet<CoverKey>,
    /// Bumped whenever what is covered changes (on, off, or a tab allowed), so each app entity
    /// (the main window's, and each popped-out side panel's) re-runs its own visibility pass once.
    generation: u64,
}

thread_local! {
    static COVER: RefCell<CoverState> = RefCell::new(CoverState::default());
    /// The generation each app entity last applied.
    static APPLIED: RefCell<HashMap<gpui::EntityId, u64>> = RefCell::new(HashMap::new());
}

/// Brings the cover state in line with the setting and returns the generation.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: the state was only brought up to date in the main window's
/// frame, so a window of its own (an extension popup or modal, the Agents Hub) drawn before that
/// frame, or while the main window was hidden, read Broadcast mode as still off and showed its
/// page. Every reader now checks the setting itself.
fn synced_generation() -> u64 {
    let on = crate::app::screenshot_mode::screenshot_mode_on();
    COVER.with(|state| {
        let mut state = state.borrow_mut();
        if state.on != on {
            state.on = on;
            if !on {
                state.allowed.clear();
            }
            state.generation += 1;
        }
        state.generation
    })
}

/// Whether Broadcast mode covers `key` now (on, and the user has not allowed it).
pub(crate) fn broadcast_covers(key: &CoverKey) -> bool {
    synced_generation();
    COVER.with(|state| {
        let state = state.borrow();
        state.on && !state.allowed.contains(key)
    })
}

/// Allows `key` without re-running the visibility pass: for pages whose visibility every frame
/// decides anyway (extension web blocks).
pub(crate) fn allow_broadcast_cover_key(key: CoverKey) {
    COVER.with(|state| {
        let mut state = state.borrow_mut();
        if state.allowed.insert(key) {
            state.generation += 1;
        }
    });
}

/// Whether Broadcast mode is on.
pub(crate) fn broadcast_cover_on() -> bool {
    synced_generation();
    COVER.with(|state| state.borrow().on)
}

/// A page served from this computer: `localhost`, `127.x.x.x` or `[::1]`, with any scheme and port.
pub(crate) fn url_is_this_computer(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or_default()
    } else {
        host_port.split(':').next().unwrap_or_default()
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host == "::1"
        || host == "0.0.0.0"
}

/// What Show this tab allows, while Broadcast mode covers the page of `tab`: on, not allowed, and
/// its page is not on this computer.
pub(crate) fn browser_tab_cover(tab: &BrowserTab) -> Option<CoverKey> {
    let key = CoverKey::BrowserTab(tab.notification_target);
    (broadcast_covers(&key) && !url_is_this_computer(&tab.url)).then_some(key)
}

/// Whether Broadcast mode covers tab `tab_id` of `model` (the project on screen's tabs, or a parked
/// project's). A page whose tab isn't there can't be allowed.
pub(crate) fn browser_tab_covered_in(
    model: Option<&BrowserTabModel>,
    tab_id: BrowserTabId,
) -> bool {
    match model.and_then(|model| model.tab(tab_id)) {
        Some(tab) => browser_tab_cover(tab).is_some(),
        None => broadcast_cover_on(),
    }
}

/// Whether a file's name says it holds secrets: `.env` and `.env.*`, `*.pem`, `*.key`, `*.p12`,
/// `*.pfx`, `id_rsa*` / `id_ed25519*` / `id_ecdsa*` / `id_dsa*`, `credentials*`, `secrets.*`,
/// `.npmrc`, `.netrc`, `.pgpass`.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: such a file is covered whole while Broadcast mode is on
/// (Show this file uncovers it) instead of having its values masked, since a secret in it may look
/// like an ordinary word the detector can't tell from text.
pub(crate) fn secret_file_name(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let example = [".example", ".sample", ".template", ".dist"]
        .iter()
        .any(|suffix| name.ends_with(suffix));
    if example {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
            .iter()
            .any(|prefix| name.starts_with(prefix) && !name.ends_with(".pub"))
        || name.starts_with("credentials")
        || name.starts_with("secrets.")
        || matches!(
            name.as_str(),
            ".npmrc" | ".netrc" | ".pgpass" | ".git-credentials"
        )
}

/// The site a covered page is on, for the address bar and the history window: the host only,
/// masked when it is private itself (an IP, a known host).
pub(crate) fn site_of_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    crate::app::screenshot_mode::masked_string(
        authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host),
    )
}

impl GhostexGpuiApp {
    /// Once per frame of each app's window: notices Broadcast mode turning on or off (forgetting
    /// the allowed tabs when it turns off) or a tab allowed elsewhere, and hides or shows this
    /// app's covered pages at once.
    pub(crate) fn sync_broadcast_cover(&mut self, cx: &mut gpui::Context<Self>) {
        let generation = synced_generation();
        // New private values while on reach the masked Browser pages (broadcast_page_mask.rs).
        self.refresh_browser_page_mask_values(cx);
        let entity = cx.entity_id();
        let changed = APPLIED
            .with(|applied| applied.borrow_mut().insert(entity, generation) != Some(generation));
        if changed {
            let app = cx.entity();
            cx.defer(move |cx| app.update(cx, |app, cx| app.refresh_broadcast_covered_pages(cx)));
        }
    }

    /// Hides the pages Broadcast mode now covers and shows the ones it no longer does.
    pub(crate) fn refresh_broadcast_covered_pages(&mut self, cx: &mut gpui::Context<Self>) {
        self.update_active_mode_cef_child_visibility(cx);
        // Browser pages get or lose the in-page mask (app/broadcast_page_mask.rs).
        self.sync_browser_page_masks(cx);
        self.cover_island_pages(cx);
        // Claude cloud chat panes are shown and hidden by the chat reconcile.
        self.reconcile_agents_pane_surfaces(cx);
        // Extension popups and modals draw in windows of their own, which redraw on this.
        cx.refresh_windows();
        cx.notify();
    }

    /// Show this tab: uncovers one page until Broadcast mode turns off.
    pub(crate) fn allow_broadcast_covered_page(
        &mut self,
        key: CoverKey,
        cx: &mut gpui::Context<Self>,
    ) {
        allow_broadcast_cover_key(key);
        self.refresh_broadcast_covered_pages(cx);
    }

    /// Whether a Browser tab's page is covered: Broadcast mode is on, the user has not allowed the
    /// tab, and its page is not on this computer.
    pub(crate) fn browser_tab_broadcast_covered(&self, tab_id: BrowserTabId) -> bool {
        browser_tab_covered_in(Some(&self.browser_tabs), tab_id)
    }

    /// The cover key of a workarea page slot, or `None` for a slot Broadcast mode leaves alone
    /// (Kanban and Automate draw natively).
    pub(crate) fn workarea_slot_cover_key(
        &self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
    ) -> Option<CoverKey> {
        match slot_key {
            ProjectWorkareaCefSurfaceSlotKey::Source
            | ProjectWorkareaCefSurfaceSlotKey::CodeWindow(_) => Some(CoverKey::Code),
            ProjectWorkareaCefSurfaceSlotKey::Work => Some(CoverKey::Work),
            ProjectWorkareaCefSurfaceSlotKey::Extension(id) => {
                // A website view the user pointed at this computer, or a link opened in the Link
                // view that goes to one, is their own dev app.
                let own_local_site = gpui_custom_view(id).is_some_and(|view| {
                    view.definition.get("source").is_none() && url_is_this_computer(&view.url)
                }) || (crate::app::claude_web::WebPlace::from_mode(
                    TitlebarMode::Extension(id),
                ) == Some(crate::app::claude_web::WebPlace::Link)
                    && self
                        .project_workarea_runtime_url_for_slot(slot_key)
                        .is_some_and(|url| url_is_this_computer(&url.value)));
                (!own_local_site).then_some(CoverKey::Extension(id))
            }
            // The Files view's embed page shows the open file (HTML, a drawing, media).
            ProjectWorkareaCefSurfaceSlotKey::Manage => self.native_docs_embed_cover_key(),
            ProjectWorkareaCefSurfaceSlotKey::Kanban
            | ProjectWorkareaCefSurfaceSlotKey::Automate => None,
        }
    }

    /// Whether Broadcast mode covers a workarea page slot now.
    pub(crate) fn workarea_slot_broadcast_covered(
        &self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
    ) -> bool {
        broadcast_cover_on()
            && self
                .workarea_slot_cover_key(slot_key)
                .is_some_and(|key| broadcast_covers(&key))
    }

    /// The card a covered page shows in its place: what is hidden and why, and Show this tab.
    pub(crate) fn render_broadcast_cover(
        &self,
        key: CoverKey,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let element_id = format!("ghostex-gpui-broadcast-cover-{key:?}");
        let app = cx.entity().downgrade();
        broadcast_cover_card(element_id, move |_, cx| {
            let key = key.clone();
            let _ = app.update(cx, |app, cx| app.allow_broadcast_covered_page(key, cx));
        })
    }
}

/// The cover card, centred in the place of the page it hides: the broadcast mark, what is hidden
/// and why, and Show this tab, which runs `on_show`.
pub(crate) fn broadcast_cover_card(
    element_id: String,
    on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    cover_card(
        element_id,
        "Page hidden while broadcasting",
        "Broadcast mode covers web pages so nothing private shows on stream.",
        "Show this tab",
        on_show,
    )
}

/// The cover card of a file whose name says it holds secrets (`secret_file_name`), with Show
/// this file, which runs `on_show`.
pub(crate) fn broadcast_file_cover_card(
    element_id: String,
    on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    cover_card(
        element_id,
        "File hidden while broadcasting",
        "It may hold keys or passwords, so Broadcast mode keeps it off screen.",
        "Show this file",
        on_show,
    )
}

/// The cover card of a file the Files view shows as a web page (HTML, a drawing, media), with
/// Show this file, which runs `on_show`.
pub(crate) fn broadcast_embed_cover_card(
    element_id: String,
    on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    cover_card(
        element_id,
        "File hidden while broadcasting",
        "Broadcast mode covers pages so nothing private shows on stream.",
        "Show this file",
        on_show,
    )
}

fn cover_card(
    element_id: String,
    title: &'static str,
    message: &'static str,
    button: &'static str,
    on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    page_stand_in_card(
        element_id,
        "titlebar/broadcast.svg",
        ghostex_i18n::tr(title),
        ghostex_i18n::tr(message),
        ghostex_i18n::tr(button),
        on_show,
    )
}

/// The card that stands where a web page would, with one button that brings the page back. Its words
/// are in the user's language already.
pub(crate) fn page_stand_in_card(
    element_id: String,
    icon: &'static str,
    title: &'static str,
    message: &'static str,
    button: &'static str,
    on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let ink = chrome_ink();
    let card = view_card_frame()
        .gap(px(10.0))
        .child(titlebar_svg_icon(icon, 22.0, ink.opacity(0.8).into()))
        .child(
            div()
                .text_center()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.opacity(0.92))
                .child(title),
        )
        .child(
            div()
                .text_center()
                .text_size(px(12.5))
                .text_color(ink.opacity(0.65))
                .child(message),
        )
        .child(
            div()
                .id(format!("{element_id}-show"))
                .pt(px(6.0))
                .child(view_card_button(button))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_show(window, cx);
                }),
        );
    v_flex()
        .id(element_id)
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(16.0))
        .bg(glass_clear(workspace_background_color()))
        // The card owns its body's presses (the page's view is hidden while it shows).
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(card)
        .into_any_element()
}
