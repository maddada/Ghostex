//! Broadcast mode inside Browser tabs: while it is on, every Browser tab's page (one the user
//! allowed, and, behind their cover, the rest) runs the mask script (broadcast_page_mask.js),
//! which masks text on screen and draws private-looking text boxes as dots, and stops it, putting
//! the page's own text back, when Broadcast mode turns off. Pages on this computer are left alone.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! The plan's Phase 3, "Mask text inside allowed Browser tabs". The script is a small subset of the screen detector (emails, IPv4, known key prefixes, JWTs, secret link parameters, `Bearer` tokens and the user name Ghostex passes in), not a second full copy of it; the Rust detector stays the one source for everything Ghostex draws itself. CEF here offers no hook that runs a script before a page's first paint, so the script runs when a page finishes loading or changes address (and at once when Broadcast mode turns on): a freshly loaded page can show unmasked text for the moment before that, which is why every page stays covered until the user allows it (app/broadcast_cover.rs). A text box's value is never changed (a form must send what was typed): it is drawn as dots while its value looks private.
//! SEE-ALSO: app/broadcast_cover.rs, packages/gx-chat-core/src/screen_mask/ (the full detector), packages/gx-chat-core/src/composer/secret_like.rs (`PREFIXES`, which the script's list follows).

use std::cell::RefCell;
use std::collections::HashSet;

use crate::app::broadcast_cover::{broadcast_cover_on, url_is_this_computer};
use crate::app::model::*;
use crate::*;

const SCRIPT: &str = include_str!("broadcast_page_mask.js");
const STOP: &str = "window.__gxBroadcastMask&&window.__gxBroadcastMask.stop();";

thread_local! {
    /// The Browser tabs whose page runs the mask now.
    /// Per app window: each window has its own Browser tabs and keeps only its own here, so one
    /// window's pass never forgets (and never stops) another window's masked pages.
    static MASKED_TABS: RefCell<std::collections::HashMap<gpui::EntityId, HashSet<BrowserTabId>>> =
        RefCell::new(std::collections::HashMap::new());
    /// The private values' generation each app window last gave its masked pages (each window
    /// has its own Browser tabs).
    static MASKED_VALUES: RefCell<std::collections::HashMap<gpui::EntityId, u64>> =
        RefCell::new(std::collections::HashMap::new());
}

/// The values the script masks besides its own rules: every private value Ghostex registered
/// (app/broadcast_known_values.rs: account emails and names, hosts, SSH users, the user name).
/// The home folder is passed as its user name, which also masks it inside the folder's path.
fn known_for_pages() -> Vec<String> {
    use ghostex_gx_chat_core::screen_mask::{KnownKind, known_values};
    known_values()
        .into_iter()
        .filter_map(|value| match value.kind {
            KnownKind::Value => Some(value.text),
            KnownKind::HomeFolder => value
                .text
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .filter(|user| user.chars().count() >= 3)
                .map(str::to_string),
        })
        .collect()
}

/// The script with its config, safe to put in a page's main frame.
fn mask_script() -> String {
    let config = serde_json::json!({ "known": known_for_pages() })
        .to_string()
        .replace('<', "\\u003c");
    SCRIPT.replace("__GX_BROADCAST_CONFIG__", &config)
}

impl GhostexGpuiApp {
    /// Every Browser page (the project on screen's, and parked projects' in their own windows),
    /// with whether its page is on this computer.
    fn broadcast_browser_pages(&self) -> Vec<(BrowserTabId, Entity<CefSurface>, bool)> {
        let local = |model: Option<&BrowserTabModel>, tab_id: BrowserTabId| {
            model
                .and_then(|model| model.tab(tab_id))
                .is_some_and(|tab| url_is_this_computer(&tab.url))
        };
        let mut pages: Vec<_> = self
            .browser_surfaces
            .iter()
            .map(|(tab_id, surface)| {
                (
                    *tab_id,
                    surface.clone(),
                    local(Some(&self.browser_tabs), *tab_id),
                )
            })
            .collect();
        for (project, runtime) in &self.parked_browser_runtimes_by_project {
            let model = self.parked_browser_tabs_by_project.get(project);
            for (tab_id, surface) in &runtime.surfaces {
                pages.push((*tab_id, surface.clone(), local(model, *tab_id)));
            }
        }
        pages
    }

    /// Starts the mask in every Browser page that should have it and stops it where it should
    /// not: run when Broadcast mode turns on or off.
    pub(crate) fn sync_browser_page_masks(&mut self, cx: &mut gpui::Context<Self>) {
        let on = broadcast_cover_on();
        let pages = self.broadcast_browser_pages();
        let script = on.then(mask_script);
        let entity = cx.entity_id();
        MASKED_TABS.with(|masked| {
            let mut all = masked.borrow_mut();
            let masked = all.entry(entity).or_default();
            let live: HashSet<BrowserTabId> = pages.iter().map(|(tab_id, ..)| *tab_id).collect();
            masked.retain(|tab_id| live.contains(tab_id));
            for (tab_id, surface, local) in pages {
                let want = on && !local;
                if want == masked.contains(&tab_id) {
                    continue;
                }
                let run = match (&script, want) {
                    (Some(script), true) => script.as_str(),
                    _ => STOP,
                };
                surface.update(cx, |surface, _| surface.execute_app_owned_script(run));
                if want {
                    masked.insert(tab_id);
                } else {
                    masked.remove(&tab_id);
                }
            }
        });
    }

    /// The private values changed while pages are masked: each masked page gets the new list
    /// (the script's `update`), so a value registered after the page was masked is caught too.
    pub(crate) fn refresh_browser_page_mask_values(&mut self, cx: &mut gpui::Context<Self>) {
        let generation = ghostex_gx_chat_core::screen_mask::known_values_generation();
        let entity = cx.entity_id();
        if MASKED_VALUES.with(|seen| seen.borrow_mut().insert(entity, generation))
            == Some(generation)
        {
            return;
        }
        let masked: HashSet<BrowserTabId> =
            MASKED_TABS.with(|masked| masked.borrow().get(&entity).cloned().unwrap_or_default());
        if masked.is_empty() {
            return;
        }
        let script = mask_script();
        for (tab_id, surface, _) in self.broadcast_browser_pages() {
            if masked.contains(&tab_id) {
                surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
            }
        }
    }

    /// A Browser page finished loading or changed address: while Broadcast mode is on its new
    /// document gets the mask (a new page starts without it).
    pub(crate) fn reapply_browser_page_mask(
        &mut self,
        tab_id: BrowserTabId,
        cx: &mut gpui::Context<Self>,
    ) {
        if !broadcast_cover_on() {
            return;
        }
        let Some((_, surface, local)) = self
            .broadcast_browser_pages()
            .into_iter()
            .find(|(id, ..)| *id == tab_id)
        else {
            return;
        };
        let entity = cx.entity_id();
        MASKED_TABS.with(|masked| {
            let mut all = masked.borrow_mut();
            let masked = all.entry(entity).or_default();
            if local {
                // A page that moved to this computer: its earlier mask (if any) is stopped.
                if masked.remove(&tab_id) {
                    surface.update(cx, |surface, _| surface.execute_app_owned_script(STOP));
                }
                return;
            }
            let script = mask_script();
            surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
            masked.insert(tab_id);
        });
    }
}
