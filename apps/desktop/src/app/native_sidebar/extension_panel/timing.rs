//! Diagnostic timings for native extension panel redraws (GitHub #1344): records when a tap is
//! sent, when `extensionPanelsChanged` arrives from gxserver, and when GPUI renders and finishes
//! painting the updated panel. Nothing is recorded unless the "Extension panels" diagnostic area
//! (`native.extension.panels`) is enabled.

use std::collections::BTreeMap;
use std::time::Duration;

use ghostex_gx_protocol::extension_panel::ExtensionPanels;
use gpui::Window;
use serde_json::json;
use web_time::Instant;

use crate::GhostexGpuiApp;
use crate::support_logs::{self, GpuiDiagnosticScenario, GpuiSupportLog};

/// A tap older than this is no longer attributed to a later background refresh.
const TAP_ATTRIBUTION_MAX_AGE: Duration = Duration::from_secs(30);
/// Cap the changed-surface summary per log line to keep entries bounded.
const MAX_CHANGED_LOG_ITEMS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ExtensionRevisionSnapshot {
    sidebar: Option<u64>,
    side_panel: Option<u64>,
    sessions: BTreeMap<String, u64>,
}

#[derive(Clone, Debug)]
struct PendingSurfaceRedraw {
    seq: u64,
    first_received_at: Instant,
    latest_received_at: Instant,
    tap_at: Option<Instant>,
    updates_coalesced: u32,
}

#[derive(Default)]
pub(crate) struct ExtensionPanelRedrawTiming {
    seq: u64,
    last_revisions: BTreeMap<String, ExtensionRevisionSnapshot>,
    last_tap_at: BTreeMap<String, Instant>,
    /// Pending paint measurements keyed by `(extension_id, surface)`.
    pending: BTreeMap<(String, &'static str), PendingSurfaceRedraw>,
}

fn round_ms(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10_000.0).round() / 10.0
}

fn snapshot_revisions(
    panels: Option<&ExtensionPanels>,
) -> BTreeMap<String, ExtensionRevisionSnapshot> {
    let Some(panels) = panels else {
        return BTreeMap::new();
    };
    panels
        .0
        .iter()
        .map(|(id, entry)| {
            let sidebar = entry.sidebar.as_ref().map(|sidebar| sidebar.revision);
            let (side_panel, sessions) = match &entry.side_panel {
                Some(panel) => (
                    Some(panel.revision),
                    panel
                        .sessions
                        .iter()
                        .map(|(session, doc)| (session.clone(), doc.revision))
                        .collect(),
                ),
                None => (None, BTreeMap::new()),
            };
            (
                id.clone(),
                ExtensionRevisionSnapshot {
                    sidebar,
                    side_panel,
                    sessions,
                },
            )
        })
        .collect()
}

impl ExtensionPanelRedrawTiming {
    fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn recent_tap(&self, extension_id: &str, now: Instant) -> Option<Instant> {
        self.last_tap_at
            .get(extension_id)
            .copied()
            .filter(|tap_at| now.saturating_duration_since(*tap_at) <= TAP_ATTRIBUTION_MAX_AGE)
    }

    pub(crate) fn note_action_sent(
        &mut self,
        extension_id: &str,
        surface: &'static str,
        revision: u64,
        kind: &'static str,
    ) {
        if !support_logs::scenario_enabled(GpuiDiagnosticScenario::ExtensionPanels) {
            return;
        }
        self.last_tap_at
            .insert(extension_id.to_string(), Instant::now());
        support_logs::append(
            GpuiSupportLog::ExtensionPanels,
            "gpui.extensionPanel.actionSent",
            json!({
                "extensionId": extension_id,
                "surface": surface,
                "revision": revision,
                "kind": kind,
            }),
        );
    }

    pub(crate) fn note_update_received(&mut self, panels: Option<&ExtensionPanels>) {
        if !support_logs::scenario_enabled(GpuiDiagnosticScenario::ExtensionPanels) {
            self.pending.clear();
            return;
        }
        let now = Instant::now();
        let next = snapshot_revisions(panels);
        let mut changed_surfaces: Vec<(String, &'static str, Option<u64>)> = Vec::new();
        for (id, rev) in &next {
            let previous = self.last_revisions.get(id);
            let sidebar_moved = previous.is_none_or(|prev| prev.sidebar != rev.sidebar);
            let side_panel_moved = previous.is_none_or(|prev| {
                prev.side_panel != rev.side_panel || prev.sessions != rev.sessions
            });
            if sidebar_moved {
                changed_surfaces.push((id.clone(), "sidebar", rev.sidebar));
            }
            if side_panel_moved {
                changed_surfaces.push((id.clone(), "sidePanel", rev.side_panel));
            }
        }
        // A panel can change content at the same revision (for example a permission or title
        // change) or an extension can be removed; still record the update with what is present.
        if changed_surfaces.is_empty() {
            for (id, rev) in &next {
                if rev.sidebar.is_some() {
                    changed_surfaces.push((id.clone(), "sidebar", rev.sidebar));
                }
                if rev.side_panel.is_some() {
                    changed_surfaces.push((id.clone(), "sidePanel", rev.side_panel));
                }
            }
        }
        self.last_revisions = next;
        self.seq = self.seq.saturating_add(1);
        let seq = self.seq;

        let mut summary = Vec::new();
        for (id, surface, revision) in &changed_surfaces {
            let tap_at = self.recent_tap(id, now);
            let entry = self
                .pending
                .entry((id.clone(), *surface))
                .and_modify(|pending| {
                    pending.seq = seq;
                    pending.latest_received_at = now;
                    pending.tap_at = tap_at.or(pending.tap_at);
                    pending.updates_coalesced = pending.updates_coalesced.saturating_add(1);
                })
                .or_insert_with(|| PendingSurfaceRedraw {
                    seq,
                    first_received_at: now,
                    latest_received_at: now,
                    tap_at,
                    updates_coalesced: 1,
                });
            if summary.len() < MAX_CHANGED_LOG_ITEMS {
                let mut item = json!({
                    "extensionId": id,
                    "surface": surface,
                    "revision": revision,
                    "coalesced": entry.updates_coalesced,
                });
                if let Some(tap) = entry.tap_at {
                    item["sinceTapMs"] = json!(round_ms(now.saturating_duration_since(tap)));
                }
                summary.push(item);
            }
        }

        // Drop stale pending entries for surfaces that have not been on screen.
        self.pending.retain(|_, pending| {
            now.saturating_duration_since(pending.latest_received_at) <= TAP_ATTRIBUTION_MAX_AGE
        });

        support_logs::append(
            GpuiSupportLog::ExtensionPanels,
            "gpui.extensionPanel.updateReceived",
            json!({
                "seq": seq,
                "changedCount": changed_surfaces.len(),
                "changed": summary,
            }),
        );
    }

    pub(crate) fn note_rendered(
        &mut self,
        extension_id: &str,
        surface: &'static str,
        revision: u64,
        window: &mut Window,
    ) {
        if !self.has_pending() {
            return;
        }
        let key = (extension_id.to_string(), surface);
        let Some(pending) = self.pending.remove(&key) else {
            return;
        };
        if pending.tap_at.is_some() {
            self.last_tap_at.remove(extension_id);
        }
        let render_now = Instant::now();
        let render_ms = round_ms(render_now.saturating_duration_since(pending.latest_received_at));
        let render_since_first_ms =
            round_ms(render_now.saturating_duration_since(pending.first_received_at));
        let extension_id = extension_id.to_string();
        window.on_next_frame(move |_, _| {
            let paint_now = Instant::now();
            let painted_ms =
                round_ms(paint_now.saturating_duration_since(pending.latest_received_at));
            let painted_since_first_ms =
                round_ms(paint_now.saturating_duration_since(pending.first_received_at));
            let mut details = json!({
                "seq": pending.seq,
                "extensionId": extension_id,
                "surface": surface,
                "revision": revision,
                "updatesCoalesced": pending.updates_coalesced,
                "renderMs": render_ms,
                "paintedMs": painted_ms,
                "renderSinceFirstMs": render_since_first_ms,
                "paintedSinceFirstMs": painted_since_first_ms,
            });
            if let Some(tap_at) = pending.tap_at {
                details["sinceTapMs"] =
                    json!(round_ms(paint_now.saturating_duration_since(tap_at)));
            }
            support_logs::append(
                GpuiSupportLog::ExtensionPanels,
                "gpui.extensionPanel.painted",
                details,
            );
        });
    }
}

impl GhostexGpuiApp {
    /// Records that `extensionPanelsChanged` landed in the store (gx_store/host.rs).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn note_extension_panels_update_received(&mut self) {
        let panels = self.native_extension_panels().cloned();
        self.native_sidebar
            .extension_panel_timing
            .note_update_received(panels.as_ref());
    }

    /// Records that an extension panel surface rendered in `window` and schedules a paint completion
    /// measurement when an update was waiting for it.
    pub(crate) fn note_extension_panel_rendered(
        &mut self,
        extension_id: &str,
        surface: &'static str,
        revision: u64,
        window: &mut Window,
    ) {
        self.native_sidebar.extension_panel_timing.note_rendered(
            extension_id,
            surface,
            revision,
            window,
        );
    }
}
