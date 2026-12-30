// The gxserver half of the app-modal hydrate, held between opens so an open does not wait on gxserver.

use crate::app::core::*;
use crate::app::helpers::sidebar::settings_messages_and_width::*;
use crate::shared_settings;

impl GhostexGpuiApp {
    /// CDXC:AppModal 2026-09-26 WHY:
    /// Every app-modal open used to read projects, agents, actions, Recent Projects, pinned prompts and session tags from gxserver synchronously on the UI thread before its window existed. That was about 60 ms on macOS, but on Windows gxserver usually runs inside WSL, so each fresh connection crossed WSL's localhost relay while the app, CEF's message pump included, stood still.
    /// Even the first open uses local settings and receives server rows in the background.
    ///
    /// CDXC:Settings 2026-12-30 WHY: nothing was read before that first open, and the rows read for another project were left out, so Settings > Agents and the projects opened empty and jumped when they came (CDXC:Settings 2026-12-30 DECISION in window/settings_modal/fields/steady.rs). They are read ahead at the app's start now ([`Self::read_app_modal_hydrate_ahead`]), and only the actions wait for the project in front.
    pub(crate) fn gpui_app_modal_sidebar_state_message_from_held_hydrate(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> serde_json::Value {
        let active_project_id = self.gpui_app_modal_active_project_id();
        let held = self
            .app_modal_gxserver_hydrate
            .as_ref()
            .map(|hydrate| hydrate.for_project(active_project_id.clone()));
        let fallback = GpuiAppModalGxserverHydrate::waiting(active_project_id);
        let hydrate = held.as_ref().unwrap_or(&fallback);
        let message = self.gpui_app_modal_sidebar_state_message_for_hydrate(hydrate);
        let stale = matches!(
            &self.app_modal_gxserver_hydrate_resend,
            GpuiAppModalHydrateResend::Waiting { stale: true, .. }
        );
        self.app_modal_gxserver_hydrate_resend =
            GpuiAppModalHydrateResend::Waiting { sent: held, stale };
        self.refresh_gpui_app_modal_gxserver_hydrate(cx);
        message
    }

    pub(crate) fn gpui_app_modal_sidebar_state_message_for_hydrate(
        &self,
        hydrate: &GpuiAppModalGxserverHydrate,
    ) -> serde_json::Value {
        self.with_gpui_command_pane_sidebar_indicators(
            gpui_app_modal_sidebar_state_message_from_gxserver_hydrate(
                &shared_settings::shared_sidebar_settings_snapshot(),
                hydrate,
            ),
        )
    }

    /// CDXC:Settings 2026-10-23 DECISION:
    /// User (Q35, "Should saving a setting stop freezing the window while it asks gxserver for fresh data?"): "Yes, read in the background". A settings change used to read this hydrate from gxserver synchronously on the main thread, up to five reads with a 2 s timeout each, in every open window. The open Settings and Git Commit windows now get the new settings at once with the gxserver data held from the last read, and that data again when the background read lands if it moved, so their agent or Actions lists can lag a save until then.
    pub(crate) fn refresh_open_gpui_app_modals_after_settings_change(
        &mut self,
        settings_snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
        cx: &mut gpui::Context<Self>,
    ) {
        // The open Settings window repaints in a new theme or appearance at once; its palette
        // needs no gxserver data.
        self.refresh_native_settings_modal_palette(cx);
        self.refresh_gpui_onboarding_palette(cx);
        let active_project_id = self.gpui_app_modal_active_project_id();
        let held = self
            .app_modal_gxserver_hydrate
            .as_ref()
            .filter(|hydrate| hydrate.active_project_id == active_project_id)
            .cloned();
        if let Some(hydrate) = &held {
            let message = self.with_gpui_command_pane_sidebar_indicators(
                gpui_app_modal_sidebar_state_message_from_gxserver_hydrate(
                    settings_snapshot,
                    hydrate,
                ),
            );
            self.send_gpui_app_modal_sidebar_state(message, cx);
        }
        self.app_modal_gxserver_hydrate_resend = GpuiAppModalHydrateResend::Waiting {
            sent: held,
            stale: self.app_modal_gxserver_hydrate_refreshing,
        };
        self.refresh_gpui_app_modal_gxserver_hydrate(cx);
    }

    fn send_gpui_app_modal_sidebar_state(
        &mut self,
        message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.refresh_open_gpui_app_modal_sidebar_state(message, cx);
    }

    /// Reads it before a window needs it, unless one did already.
    pub(crate) fn read_app_modal_hydrate_ahead(&mut self, cx: &mut gpui::Context<Self>) {
        if self.app_modal_gxserver_hydrate.is_none() {
            self.refresh_gpui_app_modal_gxserver_hydrate(cx);
        }
    }

    pub(crate) fn refresh_gpui_app_modal_gxserver_hydrate(&mut self, cx: &mut gpui::Context<Self>) {
        if self.app_modal_gxserver_hydrate_refreshing {
            return;
        }
        self.app_modal_gxserver_hydrate_refreshing = true;
        let active_project_id = self.gpui_app_modal_active_project_id();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let hydrate = background
                .spawn(async move {
                    gpui_fetch_app_modal_gxserver_hydrate(active_project_id.as_deref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.receive_gpui_app_modal_gxserver_hydrate(hydrate, cx);
            });
        })
        .detach();
    }

    fn receive_gpui_app_modal_gxserver_hydrate(
        &mut self,
        hydrate: GpuiAppModalGxserverHydrate,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_modal_gxserver_hydrate_refreshing = false;
        if hydrate.active_project_id != self.gpui_app_modal_active_project_id() {
            self.refresh_gpui_app_modal_gxserver_hydrate(cx);
            return;
        }
        // One gxserver didn't answer isn't kept: what was read before stays, and with nothing read
        // before, the next that needs it reads again.
        let hydrate = if hydrate.answered {
            self.app_modal_gxserver_hydrate = Some(hydrate.clone());
            hydrate
        } else if let Some(held) = &self.app_modal_gxserver_hydrate {
            held.for_project(hydrate.active_project_id)
        } else {
            hydrate
        };
        match std::mem::take(&mut self.app_modal_gxserver_hydrate_resend) {
            GpuiAppModalHydrateResend::Idle => {}
            GpuiAppModalHydrateResend::Waiting { sent, stale: true } => {
                self.app_modal_gxserver_hydrate_resend =
                    GpuiAppModalHydrateResend::Waiting { sent, stale: false };
                self.refresh_gpui_app_modal_gxserver_hydrate(cx);
            }
            GpuiAppModalHydrateResend::Waiting { sent, stale: false } => {
                // The settings are read again here: a later save may have landed since the change.
                if sent.as_ref() != Some(&hydrate)
                    && hydrate.active_project_id == self.gpui_app_modal_active_project_id()
                {
                    let message = self.gpui_app_modal_sidebar_state_message_for_hydrate(&hydrate);
                    self.send_gpui_app_modal_sidebar_state(message, cx);
                }
            }
        }
    }
}
