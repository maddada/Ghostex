//! The new user's import card: under Add Project in an empty sidebar, or under the list while the
//! user has fewer than three chats, it says which apps on this computer have chats and how many,
//! with Import Chats and Dismiss.
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6001 A "Compact import card"): the card shows the found apps' logos and chat
//! counts, only when Claude Code (the CLI or the desktop app) or T3 Code has chats here, and goes
//! away for good after an import, after Dismiss, or once the user has 3 or more chats. Dismiss is
//! kept per computer in one small file in Ghostex's state folder, as the star card's answer is
//! (github_star.rs); an import is known from gxserver itself (`hasImported`). The web build reads
//! no folders of this computer and never shows it.

use super::appearance::SidebarAppearance;
use super::model::NativeSidebarSnapshot;
use crate::GhostexGpuiApp;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;
use std::sync::Mutex;

/// Fewer chats than this and the user is still new.
const NEW_USER_CHATS: usize = 3;

/// How long the card trusts its last count before asking again.
const SCAN_FRESH: std::time::Duration = std::time::Duration::from_secs(60);

/// The list and the sidebar's bottom are drawn in the same frame or a few apart.
const DRAWN_FRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a failed ask (gxserver still starting) waits before the next one.
#[cfg(not(ghostex_web))]
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Default)]
struct CardState {
    /// gxserver's count with the import screen's defaults (`scanImportableChats`).
    scan: Option<Value>,
    /// When `scan` was read: it is read again after `SCAN_FRESH`, so an import from the phone or
    /// `ghostex import-chats`, or Read chats from outside Ghostex turned on, reaches the card.
    scanned_at: Option<std::time::Instant>,
    asking: bool,
    /// When a list last drew the card.
    drawn_at: Option<std::time::Instant>,
    /// Dismiss, or an import from the window: never again.
    done: Option<bool>,
}

/// Shared by every window, so whatever changes it redraws them all (`refresh_windows`).
static STATE: Mutex<Option<CardState>> = Mutex::new(None);

#[cfg(not(ghostex_web))]
fn done_path() -> std::path::PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join("chat-import-card.json")
}

fn with_state<R>(change: impl FnOnce(&mut CardState) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(CardState::default))
}

/// Whether the card was dismissed or used on this computer.
fn is_done(state: &mut CardState) -> bool {
    #[cfg(not(ghostex_web))]
    if state.done.is_none() {
        state.done = Some(
            std::fs::read(done_path())
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|value| value["done"] == true),
        );
    }
    #[cfg(ghostex_web)]
    {
        state.done = Some(true);
    }
    state.done == Some(true)
}

fn mark_done() {
    with_state(|state| state.done = Some(true));
    #[cfg(not(ghostex_web))]
    {
        let path = done_path();
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, br#"{"done":true}"#));
        if let Err(error) = written {
            log::warn!("Could not save the import card's dismissal: {error}");
        }
    }
}

/// Whether an empty list shows the import card, so the sidebar's bottom keeps its own away (one card
/// at a time, CDXC:Sidebar 2026-12-27 in usage.rs).
pub(super) fn showing() -> bool {
    !cfg!(ghostex_web)
        && with_state(|state| {
            state.drawn_at.is_some_and(|at| at.elapsed() < DRAWN_FRESH) && !is_done(state)
        })
}

/// The Import Chats window imported something: the card's job is done.
pub(crate) fn note_imported() {
    mark_done();
}

/// Each app that has chats here: its logo's source id, its name, and its new chats.
fn found(scan: &Value) -> Vec<(&'static str, &'static str, u64)> {
    if scan["allowed"] != true || scan["hasImported"] == true {
        return Vec::new();
    }
    let new = |id: &str| {
        scan["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|source| source["id"] == id)
            .and_then(|source| source["new"].as_u64())
            .unwrap_or(0)
    };
    // The CLI and the desktop app are one Claude Code here, as the page names them.
    let claude = new("claudeCode") + new("claudeDesktop");
    let t3 = new("t3Code");
    let codex = new("codex");
    let mut found = Vec::new();
    if claude > 0 {
        found.push(("claudeCode", "Claude Code", claude));
    }
    if t3 > 0 {
        found.push(("t3Code", "T3 Code", t3));
    }
    if codex > 0 {
        found.push(("codex", "ChatGPT and Codex", codex));
    }
    found
}

impl GhostexGpuiApp {
    /// The card, when this user is new and an app here has chats to bring over; `None` otherwise.
    pub(crate) fn render_native_sidebar_import_card(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if snapshot.selected_machine_id != ghostex_gx_core::LOCAL_MACHINE_ID {
            return None;
        }
        let chats: usize = snapshot
            .groups
            .iter()
            .map(|group| group.sessions.len())
            .sum();
        self.render_native_sidebar_import_card_for(chats, appearance, cx)
    }

    /// [`Self::render_native_sidebar_import_card`] for a user with `chats` chats (the Unified
    /// sidebar's empty list, which has no projects).
    pub(crate) fn render_native_sidebar_import_card_for(
        &self,
        chats: usize,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if cfg!(ghostex_web) || chats >= NEW_USER_CHATS {
            return None;
        }
        // One card at a time (CDXC:Sidebar 2026-12-27 in usage.rs): these three come first.
        if super::agents_in_terminal_card::pending()
            || super::unsend_card::asking()
            || self.phone_notice_due(cx)
        {
            return None;
        }
        // And the card that suggests Spaces, which comes only twice.
        #[cfg(not(ghostex_web))]
        if self.space_suggestion_shown(cx) {
            return None;
        }
        let scan = with_state(|state| {
            if is_done(state) {
                return None;
            }
            let stale = state
                .scanned_at
                .is_none_or(|scanned| scanned.elapsed() > SCAN_FRESH);
            if stale && !state.asking {
                state.asking = true;
                self.ask_for_import_card(cx);
            }
            state.scan.clone()
        })?;
        let found = found(&scan);
        if found.is_empty() {
            return None;
        }
        with_state(|state| state.drawn_at = Some(std::time::Instant::now()));
        Some(self.import_card(&found, appearance, cx))
    }

    #[cfg(not(ghostex_web))]
    fn ask_for_import_card(&self, cx: &mut gpui::Context<Self>) {
        // CDXC:ChatImport 2026-12-03 WHY: the card's counts are what Import Chats brings in with
        // its defaults (last 30 days, active folders, new chats only); counting every date showed
        // "5 chats" on the card where the window then listed 4.
        let params = serde_json::json!({});
        cx.spawn(async move |this, cx| {
            // A failed ask is asked again from here: a still window draws nothing that would.
            let scan = loop {
                let asked =
                    crate::app::gx_store::gx_rpc(None, "/api/scanImportableChats", params.clone());
                if let Ok(scan) = asked.await {
                    break scan;
                }
                cx.background_executor().timer(RETRY_AFTER).await;
                // Another window may ask instead, or the card is done for good.
                if this.upgrade().is_none() || with_state(|state| is_done(state)) {
                    with_state(|state| state.asking = false);
                    return;
                }
            };
            // The same card as before redraws nothing.
            let changed = with_state(|state| {
                state.asking = false;
                let changed = state.scan.as_ref().map(found).unwrap_or_default() != found(&scan);
                state.scan = Some(scan);
                state.scanned_at = Some(std::time::Instant::now());
                changed
            });
            if changed {
                let _ = this.update(cx, |_, cx| cx.refresh_windows());
            }
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn ask_for_import_card(&self, _cx: &mut gpui::Context<Self>) {}

    fn import_card(
        &self,
        found: &[(&'static str, &'static str, u64)],
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let names = match found.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!(
                "{} and {}",
                rest.iter()
                    .map(|(_, name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", "),
                last.1
            ),
            _ => found
                .first()
                .map(|(_, name, _)| name.to_string())
                .unwrap_or_default(),
        };
        let logos = found.iter().map(|(source, _, count)| {
            h_flex()
                .gap(px(5.0 * scale))
                .items_center()
                .child(source_logo(source, appearance))
                .child(
                    div()
                        .text_color(appearance.foreground)
                        .child(if *count == 1 {
                            "1 chat".to_string()
                        } else {
                            format!("{count} chats")
                        }),
                )
        });
        v_flex()
            .id("native-sidebar-import-card")
            .flex_shrink_0()
            .w_full()
            .mt(px(14.0 * scale))
            .px(px(10.0 * scale))
            .pt(px(8.0 * scale))
            .pb(px(9.0 * scale))
            .rounded(px(9.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .bg(super::github_star::card_fill(appearance))
            .text_size(px(12.0 * scale))
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .text_size(px(12.5 * scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(appearance.foreground)
                    .child("Bring your chats over"),
            )
            .child(
                div()
                    .mt(px(3.0 * scale))
                    .text_color(appearance.muted)
                    .child(format!("Found chats in {names} on this computer.")),
            )
            .child(
                h_flex()
                    .mt(px(7.0 * scale))
                    .gap(px(12.0 * scale))
                    .flex_wrap()
                    .children(logos),
            )
            .child(
                h_flex()
                    .mt(px(8.0 * scale))
                    .gap(px(6.0 * scale))
                    .flex_wrap()
                    .child(
                        super::github_star::card_button(
                            "native-sidebar-import-card-open",
                            "Import Chats",
                            Some("titlebar/download.svg"),
                            true,
                            appearance,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.dispatch_native_sidebar_ui(
                                serde_json::json!({
                                    "type": "sidebarAction",
                                    "action": "importChats",
                                }),
                                cx,
                            );
                        })),
                    )
                    .child(
                        super::github_star::card_button(
                            "native-sidebar-import-card-dismiss",
                            "Dismiss",
                            None,
                            false,
                            appearance,
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                            mark_done();
                            cx.refresh_windows();
                        })),
                    ),
            )
            .into_any_element()
    }
}

/// A source's logo at the card's size: Claude's mark in its orange, T3 Code's letters on a tile.
fn source_logo(source: &str, appearance: &SidebarAppearance) -> AnyElement {
    let scale = appearance.scale;
    if source == "t3Code" {
        return div()
            .size(px(14.0 * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.2))
            .child(
                gpui::svg()
                    .path("modals/import-chats/t3-code.svg")
                    .size(px(11.0 * scale))
                    .text_color(appearance.foreground),
            )
            .into_any_element();
    }
    if source == "codex" {
        return gpui::svg()
            .path("agent-icons/codex.svg")
            .size(px(14.0 * scale))
            .text_color(appearance.foreground)
            .into_any_element();
    }
    gpui::svg()
        .path("agent-icons/claude.svg")
        .size(px(14.0 * scale))
        .text_color(gpui::rgb(0xd97757))
        .into_any_element()
}
