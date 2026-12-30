//! A sidebar extension's `web` blocks on the desktop: each is a CEF page from the extension's own
//! folder (`/ext/<id>/<path>`, served by gxserver), in its own exact frame inside the block, never
//! an overlay over the sidebar.
//!
//! A page is made only once its block is fully on screen, shows only while it is (GPUI cannot clip
//! a native child view, so a block scrolled half out of the list shows its placeholder instead),
//! and is closed by Auto Sleep once it has been hidden for the Project Auto Sleep time (the sweep in
//! app/web_page_sleep.rs). Which blocks are on screen is learned every frame: the root's first
//! child clears the set ([`GhostexGpuiApp::extension_web_blocks_frame_start`]), each block's marker
//! adds itself when painted whole, and the root's last child hides every page that was not
//! ([`GhostexGpuiApp::extension_web_blocks_frame_end`]).
//!
//! The page talks through the extension bridge (cef/sidebar_bridge_manifest.rs): `page.session`
//! hands it the token its extension's pages call `/api/ext/v1` with, so `ghostex.sidebar.*`,
//! `ghostex.projects()`, `ghostex.sessions()` and `ghostex.on(…)` are the extension API's own calls
//! with the permissions the user granted.
//!
//! CDXC:Extensions 2026-11-14 DECISION:
//! Q23 (native blocks plus a web block), phase 4's brief: "On the desktop it's a CEF page from the extension's own files. It's created only while it's on screen and closed by Auto Sleep, with no CEF page alive while it's hidden", and the page is "its own exact frame, not a transparent overlay over the sidebar". The phone and the GPUI web build show an Open on computer row in its place.
//! SEE-ALSO: native_sidebar/extension_panel/web.rs (the block), server/src/extensions/sidebar.rs (`sidebar_page_file`, `sidebar_page_token`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::app::core::*;
use crate::app::element::cef_surface::*;
use crate::app::extensions::page_context::SidebarPagePlace;
use crate::app::extensions::page_look::SidebarPageLook;
use crate::app::extensions::types::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::web_runtime;
use crate::cef;
use crate::prelude::*;

/// Which page a block shows: one per block of each extension's surface (and session).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WebBlockKey {
    pub(crate) extension_id: String,
    pub(crate) surface: &'static str,
    pub(crate) session: Option<String>,
    pub(crate) block_id: String,
}

impl WebBlockKey {
    fn live_key(&self) -> (String, &'static str, String) {
        (
            self.extension_id.clone(),
            self.surface,
            self.block_id.clone(),
        )
    }

    fn is_sidebar_page(&self) -> bool {
        self.block_id == CUSTOM_SIDEBAR_PAGE_BLOCK_ID
    }
}

/// Reserved `block_id` for a full-height custom sidebar HTML page (`sidebar.page`).
pub(crate) const CUSTOM_SIDEBAR_PAGE_BLOCK_ID: &str = "__sidebar_page__";

/// If a custom sidebar page fails to draw/load or stops answering pings within this window,
/// Ghostex automatically switches back to its own sidebar with a short notice.
const CUSTOM_SIDEBAR_HANG_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

struct WebBlockPage {
    surface: Entity<CefSurface>,
    url: String,
    full_sidebar: bool,
    /// The context a full-height page was last told, so it hears of nothing it may not see.
    told: Option<serde_json::Value>,
}

#[derive(Default)]
struct CustomSidebarHealth {
    load_ended: bool,
    ready: bool,
    next_ping_id: u64,
    pending_ping_id: Option<u64>,
    watchdog_generation: u64,
}

/// What this frame painted: the blocks fully on screen, and the ones among them with no page yet.
#[derive(Default)]
struct WebBlockFrame {
    window: Option<gpui::AnyWindowHandle>,
    painted: HashSet<WebBlockKey>,
    wanted: Vec<(WebBlockKey, String, bool)>,
    resumed_sidebars: Vec<String>,
    /// The pages shown now.
    shown: HashSet<WebBlockKey>,
    /// The sidebar's look when it last drew a full-height page, and whether that one is news.
    look: Option<SidebarPageLook>,
    look_changed: bool,
    /// What the full-height pages' context was last about.
    place: Option<SidebarPagePlace>,
}

#[derive(Default)]
pub(crate) struct ExtensionWebBlocks {
    pages: HashMap<WebBlockKey, WebBlockPage>,
    frame: Rc<RefCell<WebBlockFrame>>,
    creating: HashSet<WebBlockKey>,
    failed: HashMap<WebBlockKey, String>,
    sidebar_health: HashMap<String, CustomSidebarHealth>,
}

/// A page's frame may sit this far past the clip and still count as whole.
const CLIP_TOLERANCE: f32 = 0.5;

impl GhostexGpuiApp {
    /// The root's first child: a new frame starts with no block painted.
    pub(crate) fn extension_web_blocks_frame_start(&self) -> impl IntoElement {
        let frame = self.extension_web_blocks.frame.clone();
        gpui::canvas(
            move |_, window, _| {
                let mut frame = frame.borrow_mut();
                frame.window = Some(gpui::Window::window_handle(window));
                frame.painted.clear();
                frame.wanted.clear();
                frame.resumed_sidebars.clear();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// The root's last child: hides every page whose block was not painted whole this frame, and
    /// makes the pages of blocks that came on screen.
    pub(crate) fn extension_web_blocks_frame_end(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let frame = self.extension_web_blocks.frame.clone();
        let surfaces: Vec<(WebBlockKey, Entity<CefSurface>)> = self
            .extension_web_blocks
            .pages
            .iter()
            .map(|(key, page)| (key.clone(), page.surface.clone()))
            .collect();
        let place = surfaces
            .iter()
            .any(|(key, _)| key.is_sidebar_page())
            .then(|| self.sidebar_page_place());
        let app = cx.entity().downgrade();
        gpui::canvas(
            move |_, window, cx| {
                let mut frame = frame.borrow_mut();
                let mut changed = false;
                for (key, surface) in &surfaces {
                    if !frame.painted.contains(key) && frame.shown.remove(key) {
                        surface.update(cx, |surface, _| surface.set_visible(false));
                        changed = true;
                    }
                }
                let wanted = std::mem::take(&mut frame.wanted);
                let resumed = std::mem::take(&mut frame.resumed_sidebars);
                let look_changed = std::mem::take(&mut frame.look_changed);
                let place_changed = place.is_some() && frame.place != place;
                frame.place = place;
                drop(frame);
                if changed {
                    window.refresh();
                }
                if !wanted.is_empty() || !resumed.is_empty() || look_changed || place_changed {
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            if look_changed {
                                app.send_sidebar_page_look(cx);
                            }
                            if place_changed {
                                app.send_context_to_extension_web_blocks(cx);
                            }
                            if !wanted.is_empty() {
                                app.create_extension_web_blocks(wanted, cx);
                            }
                            for extension_id in resumed {
                                app.start_custom_sidebar_watchdog(extension_id, false, cx);
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// A full-height custom sidebar HTML page (`sidebar.page`): fills the entire sidebar below the
    /// top row, always renders windowless with a transparent background so the app's background
    /// shines through, runs inside the locked box, and auto-falls back to Ghostex's own sidebar if
    /// it hangs or stays empty for 5 seconds (CDXC:Extensions 2026-12-30).
    pub(crate) fn render_extension_sidebar_page(
        &self,
        extension_id: String,
        url: String,
        appearance: &crate::app::native_sidebar::appearance::SidebarAppearance,
    ) -> AnyElement {
        let key = WebBlockKey {
            extension_id,
            surface: "sidebar",
            session: None,
            block_id: CUSTOM_SIDEBAR_PAGE_BLOCK_ID.to_string(),
        };
        let cover_key = crate::app::broadcast_cover::CoverKey::WebBlock(format!(
            "{}/sidebar//{}",
            key.extension_id, key.block_id
        ));
        if crate::app::broadcast_cover::broadcast_covers(&cover_key) {
            return render_covered_web_block(cover_key, px(240.0 * appearance.scale), appearance);
        }
        let page = self
            .extension_web_blocks
            .pages
            .get(&key)
            .filter(|page| page.url == url && page.full_sidebar)
            .map(|page| page.surface.clone());
        let failed = self.extension_web_blocks.failed.get(&key).cloned();
        let frame = self.extension_web_blocks.frame.clone();
        let marker_key = key.clone();
        let marker_page = page.clone();
        let marker_url = url.clone();
        let look = SidebarPageLook::of(appearance);
        let marker = gpui::canvas(
            move |bounds, window, cx| {
                let mut frame = frame.borrow_mut();
                if frame.window != Some(gpui::Window::window_handle(window)) {
                    return;
                }
                if frame.look.as_ref() != Some(&look) {
                    frame.look = Some(look.clone());
                    frame.look_changed = true;
                }
                if bounds.size.width <= px(1.0) || bounds.size.height <= px(1.0) {
                    return;
                }
                frame.painted.insert(marker_key.clone());
                match &marker_page {
                    Some(surface) => {
                        if frame.shown.insert(marker_key.clone()) {
                            surface.update(cx, |surface, _| surface.set_visible(true));
                        }
                    }
                    None => frame
                        .wanted
                        .push((marker_key.clone(), marker_url.clone(), true)),
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let scale = appearance.scale;
        div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            // Transparent backdrop: the app's background shows straight through behind the page.
            .child(marker)
            .when_some(page, |frame, surface| {
                frame.child(div().absolute().size_full().child(surface))
            })
            .when_some(failed, |frame, error| {
                frame.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(12.0 * scale))
                        .text_size(px(12.0 * scale))
                        .text_color(appearance.muted)
                        .child(crate::app::screenshot_mode::masked_string(error)),
                )
            })
            .into_any_element()
    }

    /// A web block's frame: its page once made, else a quiet placeholder (with why, when the page
    /// could not be made).
    pub(crate) fn render_extension_web_block(
        &self,
        key: WebBlockKey,
        url: String,
        height: Pixels,
        appearance: &crate::app::native_sidebar::appearance::SidebarAppearance,
    ) -> AnyElement {
        // Broadcast mode covers the block's page until it is allowed: the page is not painted, so
        // the frame's end hides it (app/broadcast_cover.rs).
        let cover_key = crate::app::broadcast_cover::CoverKey::WebBlock(format!(
            "{}/{}/{}/{}",
            key.extension_id,
            key.surface,
            key.session.as_deref().unwrap_or_default(),
            key.block_id
        ));
        if crate::app::broadcast_cover::broadcast_covers(&cover_key) {
            return render_covered_web_block(cover_key, height, appearance);
        }
        let page = self
            .extension_web_blocks
            .pages
            .get(&key)
            .filter(|page| page.url == url)
            .map(|page| page.surface.clone());
        let failed = self.extension_web_blocks.failed.get(&key).cloned();
        let frame = self.extension_web_blocks.frame.clone();
        let marker_key = key.clone();
        let marker_page = page.clone();
        let marker_url = url.clone();
        let marker = gpui::canvas(
            move |bounds, window, cx| {
                let mut frame = frame.borrow_mut();
                // Only the main window holds the pages (their native views live there).
                if frame.window != Some(gpui::Window::window_handle(window)) {
                    return;
                }
                let mask = window.content_mask().bounds;
                let tolerance = px(CLIP_TOLERANCE);
                let whole = bounds.size.width > px(1.0)
                    && bounds.size.height > px(1.0)
                    && bounds.origin.x >= mask.origin.x - tolerance
                    && bounds.origin.y >= mask.origin.y - tolerance
                    && bounds.right() <= mask.right() + tolerance
                    && bounds.bottom() <= mask.bottom() + tolerance;
                if !whole {
                    return;
                }
                frame.painted.insert(marker_key.clone());
                match &marker_page {
                    Some(surface) => {
                        if frame.shown.insert(marker_key.clone()) {
                            surface.update(cx, |surface, _| surface.set_visible(true));
                        }
                    }
                    None => frame
                        .wanted
                        .push((marker_key.clone(), marker_url.clone(), false)),
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let scale = appearance.scale;
        div()
            .relative()
            .w_full()
            .h(height)
            .rounded(px(6.0 * scale))
            .overflow_hidden()
            .bg(appearance.foreground.opacity(0.04))
            // The marker first, so the page's own paint below already knows whether to show.
            .child(marker)
            .when_some(page, |frame, surface| {
                frame.child(div().absolute().size_full().child(surface))
            })
            .when_some(failed, |frame, error| {
                let notice = div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(8.0 * scale))
                    .text_size(px(11.5 * scale))
                    .text_color(appearance.muted);
                // The failed download, its line and the Try again link, in the block's small type
                // (CDXC:CefRuntime 2026-12-03 in app/web_runtime_install.rs).
                let try_again_id = {
                    use std::hash::{Hash as _, Hasher as _};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    key.hash(&mut hasher);
                    hasher.finish()
                };
                frame.child(match web_runtime::web_runtime_download_failure() {
                    Some(failure) => notice.child(
                        gpui_component::v_flex()
                            .items_center()
                            .gap(px(3.0 * scale))
                            .text_center()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(appearance.foreground)
                                    .child(ghostex_i18n::tr(
                                        web_runtime::web_runtime_download_failure_title(failure),
                                    )),
                            )
                            .child(ghostex_i18n::tr(
                                web_runtime::web_runtime_download_failure_line(failure),
                            ))
                            .child(
                                div()
                                    // One per block: many blocks can show it at once.
                                    .id(("extension-web-block-try-again", try_again_id))
                                    .cursor_pointer()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(appearance.foreground)
                                    .underline()
                                    .hover(|this| this.opacity(0.8))
                                    .child(ghostex_i18n::tr(
                                        web_runtime::web_runtime_try_again_label(failure),
                                    ))
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(
                                                crate::app::actions::TryWebRuntimeDownloadAgain,
                                            ),
                                            cx,
                                        );
                                    }),
                            ),
                    ),
                    None => notice.child(crate::app::screenshot_mode::masked_string(error)),
                })
            })
            .into_any_element()
    }

    fn create_extension_web_blocks(
        &mut self,
        wanted: Vec<(WebBlockKey, String, bool)>,
        cx: &mut gpui::Context<Self>,
    ) {
        if !cef::context_initialized() {
            // Made on the first frame after the web runtime is up.
            if crate::app::helpers::web_runtime::web_runtime_available() {
                cef::request_runtime();
            } else {
                let message = match web_runtime::web_runtime_state() {
                    web_runtime::WebRuntimeState::Unavailable(message)
                    | web_runtime::WebRuntimeState::Failed(message) => message,
                    _ => web_runtime::web_runtime_loading_message(),
                };
                for (key, _, _) in wanted {
                    self.extension_web_blocks
                        .failed
                        .insert(key, message.clone());
                }
                cx.notify();
            }
            return;
        }
        for (key, url, full_sidebar) in wanted {
            if self.extension_web_blocks.creating.contains(&key)
                || self
                    .extension_web_blocks
                    .pages
                    .get(&key)
                    .is_some_and(|page| page.url == url && page.full_sidebar == full_sidebar)
            {
                continue;
            }
            let Some(extension) = self
                .extensions_snapshot
                .installed
                .get(&key.extension_id)
                .cloned()
            else {
                // Right after `install-local` or Store install, `extensionPanels` can arrive
                // before `extensions_snapshot` finishes its refresh; fetch immediately instead of
                // leaving "This page can't be shown." on screen until the 30s stale timer.
                self.refresh_extensions_in_background(cx);
                continue;
            };
            let allowed_hosts = self
                .native_extension_panels()
                .and_then(|panels| panels.0.get(&key.extension_id))
                .map(|entry| entry.allowed_hosts.clone())
                .unwrap_or_default();
            let bridge = extension
                .bridge_surface_spec_for_url(&url)
                .map(|spec| spec.with_sandbox_allowed_hosts(allowed_hosts));
            let Some(bridge) = bridge else {
                self.extension_web_blocks
                    .failed
                    .insert(key, "This page can't be shown.".to_string());
                continue;
            };
            let handler = self.extension_web_block_bridge_handler(key.clone(), cx);
            let load_end = full_sidebar.then(|| {
                let app = cx.entity().downgrade();
                let ext_id = key.extension_id.clone();
                let async_cx = cx.to_async();
                let foreground = cx.foreground_executor().clone();
                Rc::new(move || {
                    let app = app.clone();
                    let ext_id = ext_id.clone();
                    let mut async_cx = async_cx.clone();
                    foreground
                        .spawn(async move {
                            let _ = app.update_in(&mut async_cx, |this, _window, _| {
                                this.note_custom_sidebar_load_end(&ext_id);
                            });
                        })
                        .detach();
                }) as cef::PageLoadEndHandler
            });
            let profile = extension_web_profile(&key.extension_id);
            let result = if full_sidebar {
                CefSurface::try_new_windowless_extension(
                    format!("ghostex-gpui-custom-sidebar-{}", key.extension_id),
                    self.parent_ns_view,
                    url.clone(),
                    profile,
                    0,
                    gpui::transparent_black(),
                    false,
                    bridge,
                    handler,
                    load_end,
                    cx,
                )
            } else {
                CefSurface::try_new_extension(
                    format!(
                        "ghostex-gpui-extension-web-{}-{}-{}",
                        key.extension_id, key.surface, key.block_id
                    ),
                    self.parent_ns_view,
                    url.clone(),
                    profile,
                    pane_prepaint_background_color(),
                    false,
                    gpui::transparent_black(),
                    false,
                    bridge,
                    handler,
                    None,
                    cx,
                )
            };
            match result {
                Ok(surface) => {
                    surface.update(cx, |surface, _| surface.show_when_placed());
                    self.extension_web_blocks.failed.remove(&key);
                    self.extension_web_blocks
                        .frame
                        .borrow_mut()
                        .shown
                        .remove(&key);
                    let extension_id = key.extension_id.clone();
                    if let Some(old) = self.extension_web_blocks.pages.insert(
                        key,
                        WebBlockPage {
                            surface,
                            url,
                            full_sidebar,
                            told: None,
                        },
                    ) {
                        old.surface
                            .update(cx, |surface, _| surface.set_visible(false));
                    }
                    if full_sidebar {
                        self.start_custom_sidebar_watchdog(extension_id, true, cx);
                    }
                }
                // A first try can fail while the runtime's profile starts; the next frame retries.
                Err(_) => {}
            }
        }
        cx.notify();
    }

    /// Whether the docked sidebar currently displays any extension web page (`sidebar.page` or a
    /// `web` block). When true, `render_docked_native_sidebar` skips `.cached(...)` so chat
    /// redraws (token streams, focus ticks) never skip the block markers and hide visible pages.
    pub(crate) fn sidebar_has_extension_web_content(&self) -> bool {
        if self
            .extension_web_blocks
            .pages
            .keys()
            .any(|key| key.surface == "sidebar")
        {
            return true;
        }
        if let Some(ext_id) = self.gx_store_sidebar_mode().extension_id()
            && self
                .native_extension_panels()
                .and_then(|panels| panels.0.get(ext_id))
                .and_then(|entry| entry.sidebar.as_ref())
                .is_some_and(|sidebar| {
                    sidebar.page.is_some()
                        || sidebar.document.blocks.iter().any(|block| {
                            matches!(
                                block.body,
                                ghostex_gx_protocol::extension_panel::PanelBlockBody::Web { .. }
                            )
                        })
                })
        {
            return true;
        }
        self.native_extension_panels().is_some_and(|panels| {
            panels.0.values().any(|entry| {
                entry.sidebar.as_ref().is_some_and(|sidebar| {
                    !sidebar.sections.is_empty()
                        && sidebar.document.blocks.iter().any(|block| {
                            matches!(
                                block.body,
                                ghostex_gx_protocol::extension_panel::PanelBlockBody::Web { .. }
                            )
                        })
                })
            })
        })
    }

    pub(crate) fn clear_failed_extension_web_blocks_for_installed(&mut self) {
        self.extension_web_blocks.failed.retain(|key, _| {
            !self
                .extensions_snapshot
                .installed
                .contains_key(&key.extension_id)
        });
    }

    pub(crate) fn send_context_to_extension_web_blocks(&mut self, cx: &mut gpui::Context<Self>) {
        if self.extension_web_blocks.pages.is_empty() {
            return;
        }
        let message = cef::sidebar_bridge_manifest::extension_bridge_context_changed_message(
            self.extension_context_payload(
                &self.extension_surface_context(GpuiExtensionPlacement::View),
            ),
        );
        let sidebar_pages: Vec<(WebBlockKey, serde_json::Value)> = self
            .extension_web_blocks
            .pages
            .keys()
            .filter(|key| key.is_sidebar_page())
            .map(|key| (key.clone(), self.sidebar_page_context(&key.extension_id)))
            .collect();
        let others: Vec<Entity<CefSurface>> = self
            .extension_web_blocks
            .pages
            .iter()
            .filter(|(key, _)| !key.is_sidebar_page())
            .map(|(_, page)| page.surface.clone())
            .collect();
        for surface in others {
            surface.update(cx, |surface, _| {
                surface.dispatch_extension_bridge_message(&message);
            });
        }
        for (key, context) in sidebar_pages {
            let Some(page) = self.extension_web_blocks.pages.get_mut(&key) else {
                continue;
            };
            if page.told.as_ref() == Some(&context) {
                continue;
            }
            let message = cef::sidebar_bridge_manifest::extension_bridge_context_changed_message(
                context.clone(),
            );
            let arrived = page.surface.update(cx, |surface, _| {
                surface.dispatch_extension_bridge_message(&message)
            });
            if arrived {
                page.told = Some(context);
            }
        }
    }

    /// What a full-height sidebar page asks for once it has loaded (`page.look`).
    pub(crate) fn sidebar_page_look(&self) -> serde_json::Value {
        self.extension_web_blocks
            .frame
            .borrow()
            .look
            .as_ref()
            .map_or(serde_json::Value::Null, SidebarPageLook::value)
    }

    /// The theme, the glass or the sidebar's zoom changed: the open sidebar pages follow.
    fn send_sidebar_page_look(&mut self, cx: &mut gpui::Context<Self>) {
        let message = serde_json::json!({
            "event": "lookChanged",
            "value": self.sidebar_page_look(),
        });
        let surfaces: Vec<Entity<CefSurface>> = self
            .extension_web_blocks
            .pages
            .values()
            .filter(|page| page.full_sidebar)
            .map(|page| page.surface.clone())
            .collect();
        for surface in surfaces {
            surface.update(cx, |surface, _| {
                surface.dispatch_extension_bridge_message(&message);
            });
        }
    }

    pub(crate) fn note_custom_sidebar_load_end(&mut self, extension_id: &str) {
        self.extension_web_blocks
            .sidebar_health
            .entry(extension_id.to_string())
            .or_default()
            .load_ended = true;
    }

    pub(crate) fn note_custom_sidebar_ready(&mut self, extension_id: &str) {
        let health = self
            .extension_web_blocks
            .sidebar_health
            .entry(extension_id.to_string())
            .or_default();
        health.ready = true;
        health.load_ended = true;
    }

    pub(crate) fn note_custom_sidebar_pong(&mut self, extension_id: &str, ping_id: Option<u64>) {
        if let Some(health) = self
            .extension_web_blocks
            .sidebar_health
            .get_mut(extension_id)
        {
            if health.pending_ping_id.is_some()
                && (ping_id.is_none() || ping_id == health.pending_ping_id)
            {
                health.pending_ping_id = None;
                health.ready = true;
            }
        }
    }

    /// Watches a full-height custom sidebar page for hangs or blank/stuck loads:
    /// 1) Within 5s of starting, it must paint a real windowless frame and finish loading (or
    ///    report `ghostex.ready()`).
    /// 2) Every 5s while it remains the active sidebar mode, it must answer a `sidebarPing`
    ///    heartbeat from the JS event loop (`sidebar.pong`).
    /// If either fails, Ghostex switches back to its own sidebar, closes the hung surface, and
    /// shows a short notice.
    fn start_custom_sidebar_watchdog(
        &mut self,
        extension_id: String,
        reset_startup: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let generation = {
            let health = self
                .extension_web_blocks
                .sidebar_health
                .entry(extension_id.clone())
                .or_default();
            if reset_startup {
                health.load_ended = false;
                health.ready = false;
            }
            health.pending_ping_id = None;
            health.watchdog_generation = health.watchdog_generation.wrapping_add(1);
            health.watchdog_generation
        };
        let key = WebBlockKey {
            extension_id: extension_id.clone(),
            surface: "sidebar",
            session: None,
            block_id: CUSTOM_SIDEBAR_PAGE_BLOCK_ID.to_string(),
        };
        cx.spawn(async move |app, cx| {
            // Phase 1: startup / empty check (5 seconds).
            cx.background_executor()
                .timer(CUSTOM_SIDEBAR_HANG_TIMEOUT)
                .await;
            let startup_ok = app
                .update(cx, |this, cx| {
                    let Some(health) = this.extension_web_blocks.sidebar_health.get(&extension_id)
                    else {
                        return false;
                    };
                    if health.watchdog_generation != generation {
                        return false;
                    }
                    if this.gx_store_sidebar_mode().extension_id() != Some(extension_id.as_str()) {
                        return false;
                    }
                    let Some(page) = this.extension_web_blocks.pages.get(&key) else {
                        return false;
                    };
                    let drew = page.surface.read(cx).has_drawn_windowless_frame();
                    let alive = drew && (health.load_ended || health.ready);
                    if !alive {
                        this.fallback_hung_custom_sidebar(&extension_id, &key, cx);
                        return false;
                    }
                    true
                })
                .unwrap_or(false);
            if !startup_ok {
                return;
            }
            // Phase 2: ongoing JS event-loop heartbeat every 5s while visible.
            loop {
                let sent = app
                    .update(cx, |this, cx| {
                        if this.gx_store_sidebar_mode().extension_id()
                            != Some(extension_id.as_str())
                        {
                            return false;
                        }
                        let Some(surface) = this
                            .extension_web_blocks
                            .pages
                            .get(&key)
                            .map(|page| page.surface.clone())
                        else {
                            return false;
                        };
                        let Some(health) = this
                            .extension_web_blocks
                            .sidebar_health
                            .get_mut(&extension_id)
                        else {
                            return false;
                        };
                        if health.watchdog_generation != generation {
                            return false;
                        }
                        health.next_ping_id = health.next_ping_id.wrapping_add(1);
                        let ping_id = health.next_ping_id;
                        health.pending_ping_id = Some(ping_id);
                        surface.update(cx, |surface, _| {
                            surface.dispatch_extension_bridge_message(&serde_json::json!({
                                "event": "sidebarPing",
                                "id": ping_id,
                            }));
                        });
                        true
                    })
                    .unwrap_or(false);
                if !sent {
                    return;
                }
                cx.background_executor()
                    .timer(CUSTOM_SIDEBAR_HANG_TIMEOUT)
                    .await;
                let keep_going = app
                    .update(cx, |this, cx| {
                        let Some(health) =
                            this.extension_web_blocks.sidebar_health.get(&extension_id)
                        else {
                            return false;
                        };
                        if health.watchdog_generation != generation {
                            return false;
                        }
                        if this.gx_store_sidebar_mode().extension_id()
                            != Some(extension_id.as_str())
                        {
                            return false;
                        }
                        if health.pending_ping_id.is_some() {
                            this.fallback_hung_custom_sidebar(&extension_id, &key, cx);
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    return;
                }
            }
        })
        .detach();
    }

    fn fallback_hung_custom_sidebar(
        &mut self,
        extension_id: &str,
        key: &WebBlockKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let title = self
            .extensions_snapshot
            .installed
            .get(extension_id)
            .map(|ext| ext.title.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| extension_id.to_string());
        if let Some(page) = self.extension_web_blocks.pages.remove(key) {
            page.surface
                .update(cx, |surface, _| surface.set_visible(false));
        }
        self.extension_web_blocks
            .frame
            .borrow_mut()
            .shown
            .remove(key);
        self.extension_web_blocks
            .sidebar_health
            .remove(extension_id);
        self.dispatch_native_sidebar_ui(
            serde_json::json!({
                "type": "setSidebarMode",
                "mode": ghostex_gx_core::SidebarMode::Projects.as_wire(),
            }),
            cx,
        );
        self.dispatch_gpui_sidebar_toast(
            "warning",
            &ghostex_i18n::tr_args("{name} didn't respond", &[("name", &title)]),
            ghostex_i18n::tr("Ghostex's own sidebar is back."),
            cx,
        );
        cx.notify();
    }

    fn extension_web_block_bridge_handler(
        &self,
        key: WebBlockKey,
        cx: &mut gpui::Context<Self>,
    ) -> cef::ExtensionBridgeEventHandler {
        let app = cx.entity().downgrade();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |event: cef::ExtensionBridgeEvent| {
            let app = app.clone();
            let key = key.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update_in(&mut async_cx, |this, window, cx| {
                        let is_sidebar_page = key.is_sidebar_page();
                        let response_app = cx.entity().downgrade();
                        let response_async_cx = cx.to_async();
                        let response_foreground = cx.foreground_executor().clone();
                        let responder: GpuiExtensionBridgeResponder = Rc::new(move |payload| {
                            let response_app = response_app.clone();
                            let key = key.clone();
                            let mut response_async_cx = response_async_cx.clone();
                            response_foreground
                                .spawn(async move {
                                    let _ = response_app.update_in(
                                        &mut response_async_cx,
                                        |this, _window, cx| {
                                            let Some(surface) = this
                                                .extension_web_blocks
                                                .pages
                                                .get(&key)
                                                .map(|page| page.surface.clone())
                                            else {
                                                return;
                                            };
                                            surface.update(cx, |surface, _| {
                                                surface.dispatch_extension_bridge_message(&payload);
                                            });
                                        },
                                    );
                                })
                                .detach();
                        });
                        this.handle_extension_bridge_event_in_window(
                            event,
                            GpuiExtensionSurfaceContext {
                                is_sidebar_page,
                                ..this.extension_surface_context(GpuiExtensionPlacement::View)
                            },
                            responder,
                            None,
                            window,
                            cx,
                        );
                    });
                })
                .detach();
        })
    }

    /// Auto Sleep for web blocks: closes the pages hidden for `limit`, and those whose block is
    /// gone (the panel changed, the extension was turned off). Whether anything closed.
    pub(crate) fn sleep_hidden_extension_web_blocks(
        &mut self,
        limit: Option<std::time::Duration>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let live = self.extension_web_block_keys();
        let due: Vec<WebBlockKey> = self
            .extension_web_blocks
            .pages
            .iter()
            .filter(|(key, page)| {
                !live.contains(&key.live_key())
                    || limit.is_some_and(|limit| {
                        page.surface
                            .read(cx)
                            .hidden_for()
                            .is_some_and(|hidden| hidden >= limit)
                    })
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in &due {
            if let Some(page) = self.extension_web_blocks.pages.remove(key) {
                page.surface
                    .update(cx, |surface, _| surface.set_visible(false));
            }
            self.extension_web_blocks
                .frame
                .borrow_mut()
                .shown
                .remove(key);
        }
        self.extension_web_blocks
            .failed
            .retain(|key, _| live.contains(&key.live_key()));
        !due.is_empty()
    }

    /// Every web block the panels have now. A per-session side panel shows its template's blocks
    /// for a session with no document of its own, so the session is not part of this.
    fn extension_web_block_keys(&self) -> HashSet<(String, &'static str, String)> {
        use ghostex_gx_protocol::extension_panel::{PanelBlockBody, PanelDocument};
        let mut keys = HashSet::new();
        let Some(panels) = self.native_extension_panels() else {
            return keys;
        };
        let mut add = |id: &str, surface: &'static str, page: bool, document: &PanelDocument| {
            if page {
                let page = CUSTOM_SIDEBAR_PAGE_BLOCK_ID.to_string();
                keys.insert((id.to_string(), surface, page));
            }
            for block in &document.blocks {
                if matches!(block.body, PanelBlockBody::Web { .. }) {
                    keys.insert((id.to_string(), surface, block.id.clone()));
                }
            }
        };
        for (id, entry) in &panels.0 {
            if let Some(sidebar) = &entry.sidebar {
                add(id, "sidebar", sidebar.page.is_some(), &sidebar.document);
            }
            if let Some(side_panel) = &entry.side_panel {
                add(id, "sidePanel", false, &side_panel.document);
                for panel in side_panel.sessions.values() {
                    add(id, "sidePanel", false, &panel.document);
                }
            }
        }
        keys
    }
}

/// Per-extension CEF profile name guaranteed to fit within `cef_profile_cache_segment`'s 64-char
/// limit so every sandboxed extension gets its own isolated non-global `RequestContext` and never
/// falls back to the shared Default Browser profile.
fn extension_web_profile(extension_id: &str) -> String {
    let candidate = format!("sidebar-extension-{extension_id}");
    if candidate.len() <= 64 {
        return candidate;
    }
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    extension_id.hash(&mut hasher);
    format!("sidebar-ext-{:016x}", hasher.finish())
}

/// A web block's place while Broadcast mode covers its page: one line and Show.
fn render_covered_web_block(
    key: crate::app::broadcast_cover::CoverKey,
    height: Pixels,
    appearance: &crate::app::native_sidebar::appearance::SidebarAppearance,
) -> AnyElement {
    let scale = appearance.scale;
    let element_id = {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    };
    div()
        .w_full()
        .h(height)
        .rounded(px(6.0 * scale))
        .bg(appearance.foreground.opacity(0.04))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0 * scale))
        .px(px(8.0 * scale))
        .text_size(px(11.5 * scale))
        .text_color(appearance.muted)
        .child(ghostex_i18n::tr("Hidden while broadcasting"))
        .child(
            div()
                .id(("extension-web-block-broadcast-show", element_id))
                .cursor_pointer()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(appearance.foreground)
                .underline()
                .hover(|this| this.opacity(0.8))
                .child(ghostex_i18n::tr("Show"))
                .on_click(move |_, window, _| {
                    crate::app::broadcast_cover::allow_broadcast_cover_key(key.clone());
                    window.refresh();
                }),
        )
        .into_any_element()
}
