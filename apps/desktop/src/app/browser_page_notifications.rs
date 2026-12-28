//! A Browser page's own notifications (`new Notification(…)`, a service worker's
//! `showNotification`) as real system notifications once the site is allowed to show them.
//!
//! CDXC:Browser 2026-10-23 WHY:
//! Alloy-style CEF has no notification display, so a site the user allowed to notify (claude.ai, after its "Enable notifications") still showed nothing. Each Browser tab's pages get a small script that keeps the page's own Notification API and also hands every notification shown while permission is granted to the app over the page bridge (cef/shell/page_bridge.rs), which posts it with Ghostex's own notification path; clicking it brings the page back.
//! SEE-ALSO: cef/shell/site_permissions.rs (the Allow or Block that grants the permission).

use crate::BrowserRuntimeOwner;
use crate::app::core::*;
use crate::app::element::cef_surface::*;
use crate::app::helpers::os_cli::attention_and_menu_bar::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::prelude::*;
use crate::support_logs;
use serde_json::Value;

/// What a notification click carries: this prefix, then its tab's `notification_target`
/// (`show_browser_tab_of_notification`).
pub(crate) const BROWSER_PAGE_NOTIFICATION_PREFIX: &str = "browser-page:";

/// Wraps the page's Notification API; only shown notifications are reported, only while the
/// site's permission is granted, at most ten a minute.
const PAGE_NOTIFICATION_SCRIPT: &str = r#"(() => {
  const Native = window.Notification;
  if (!Native || Native.__ghostexRelay) return;
  const sent = [];
  const relay = (title, options) => {
    try {
      if (Native.permission !== 'granted') return;
      const now = Date.now();
      while (sent.length && now - sent[0] > 60000) sent.shift();
      if (sent.length >= 10) return;
      sent.push(now);
      window.__ghostexPageBridge(JSON.stringify({
        type: 'notification',
        title: String(title || '').slice(0, 200),
        body: String((options && options.body) || '').slice(0, 500),
        url: location.href,
      }));
    } catch (_) {}
  };
  function GhostexNotification(title, options) {
    relay(title, options);
    return new Native(title, options);
  }
  GhostexNotification.prototype = Native.prototype;
  Object.defineProperty(GhostexNotification, 'permission', { get: () => Native.permission });
  Object.defineProperty(GhostexNotification, 'maxActions', { get: () => Native.maxActions });
  GhostexNotification.requestPermission = (...args) => Native.requestPermission(...args);
  GhostexNotification.__ghostexRelay = true;
  window.Notification = GhostexNotification;
  const registration = window.ServiceWorkerRegistration && ServiceWorkerRegistration.prototype;
  if (registration && registration.showNotification) {
    const show = registration.showNotification;
    registration.showNotification = function (title, options) {
      relay(title, options);
      return show.call(this, title, options).catch(() => {});
    };
  }
})();"#;

impl GhostexGpuiApp {
    /// Starts relaying a Browser tab page's notifications (called when its page is created in
    /// `profile`, for the tab `target` names), for as long as the page lives. The same bridge
    /// carries Annotate's Send, handed to `receive_page_annotation`.
    pub(crate) fn relay_browser_page_notifications(
        &mut self,
        surface: &Entity<CefSurface>,
        profile: String,
        target: uuid::Uuid,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(mut bridge) =
            CefSurface::install_page_bridge(surface, PAGE_NOTIFICATION_SCRIPT, cx)
        else {
            support_logs::append_for_scenario(
                support_logs::GpuiSupportLog::SidebarRefresh,
                "native.sidebar.refresh",
                "gpui.browserPageNotification.noBridge",
                serde_json::json!({}),
            );
            return;
        };
        cx.spawn(async move |this, cx| {
            while let Some(message) = bridge.next().await {
                let Ok(message) = serde_json::from_str::<Value>(&message) else {
                    continue;
                };
                // Annotate's Send shares this page's bridge (app/page_annotations.rs).
                if message["type"] == "annotate" {
                    let _ = this.update(cx, |this, cx| {
                        let page = this.noted_website(target, cx);
                        this.receive_page_annotation(&message, page, cx)
                    });
                    continue;
                }
                if message["type"] != "notification" {
                    continue;
                }
                let text = |key: &str| message[key].as_str().unwrap_or_default().trim().to_string();
                let (title, body, url) = (text("title"), text("body"), text("url"));
                if title.is_empty() && body.is_empty() {
                    continue;
                }
                // The page could post one itself: only a site the user allowed notifies.
                let allowed = crate::cef::site_may_notify(&profile, &url);
                support_logs::append_for_scenario(
                    support_logs::GpuiSupportLog::SidebarRefresh,
                    "native.sidebar.refresh",
                    "gpui.browserPageNotification.received",
                    serde_json::json!({ "allowed": allowed }),
                );
                if !allowed {
                    continue;
                }
                let muted = this.update(cx, |this, _| this.browser_tab_is_muted(target));
                if muted.unwrap_or(false) {
                    continue;
                }
                let mut candidate = page_notification_candidate(title, body, &url, target);
                // A system banner is out of the screen mask's reach, as a session's is
                // (`deliver_gpui_macos_session_attention_notification`): in Broadcast mode it says
                // only that a page notified, and a click still opens it.
                if crate::app::screenshot_mode::screenshot_mode_on() {
                    candidate.title = "Ghostex".to_string();
                    candidate.subtitle = None;
                    candidate.body = ghostex_i18n::tr("A page sent a notification.").to_string();
                }
                // Linux posts over D-Bus through GPUI so the click comes back like a session
                // banner's (gpui_show_linux_session_attention_notification).
                #[cfg(target_os = "linux")]
                let delivered = cx.update(|cx| {
                    gpui_show_linux_session_attention_notification(candidate, cx);
                    GpuiMacOSNotificationDeliveryResult::Sent
                });
                // Off the main thread, like a session's notification: delivery waits for macOS.
                #[cfg(not(target_os = "linux"))]
                let delivered = cx
                    .background_executor()
                    .spawn(
                        async move { gpui_deliver_macos_session_attention_notification(candidate) },
                    )
                    .await;
                support_logs::append_for_scenario(
                    support_logs::GpuiSupportLog::SidebarRefresh,
                    "native.sidebar.refresh",
                    "gpui.browserPageNotification.delivered",
                    serde_json::json!({ "result": format!("{delivered:?}") }),
                );
                if this.upgrade().is_none() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether the tab is open in a muted project (server/src/inbox_list/mutes.rs).
    fn browser_tab_is_muted(&self, target: uuid::Uuid) -> bool {
        let project = match self.browser_tab_of_notification(target) {
            Some((_, BrowserRuntimeOwner::Live)) => self.browser_tabs_project_id.clone(),
            Some((_, BrowserRuntimeOwner::Parked(project_id))) => Some(project_id),
            None => None,
        };
        project
            .and_then(|id| ghostex_gx_core::ProjectKey::parse_workspace_project_id(&id))
            .is_some_and(|project| {
                (self.gx_store.core.presentation().machine(&project.machine))
                    .is_some_and(|machine| machine.project_is_muted(&project.project_id))
            })
    }

    /// A page notification's click (`BROWSER_PAGE_NOTIFICATION_PREFIX`): the tab whose page posted
    /// it, in the window that holds it (`show_browser_tab_of_notification`).
    pub(crate) fn open_browser_page_from_notification(
        &mut self,
        target: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok(target) = uuid::Uuid::parse_str(target) else {
            return;
        };
        self.run_in_window_holding(
            window,
            cx,
            move |app| app.browser_tab_of_notification(target).is_some(),
            move |app, window, cx| app.show_browser_tab_of_notification(target, window, cx),
        );
    }
}

fn page_notification_candidate(
    title: String,
    body: String,
    url: &str,
    target: uuid::Uuid,
) -> GpuiSessionAttentionNotificationCandidate {
    let site = url
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(rest).to_string())
        .unwrap_or_default();
    let (title, body) = match (title.is_empty(), site.is_empty()) {
        (true, _) => (site.clone(), body),
        (false, true) => (title, body),
        (false, false) => (
            title,
            format!("{site} · {body}")
                .trim_end_matches(" · ")
                .to_string(),
        ),
    };
    GpuiSessionAttentionNotificationCandidate {
        body,
        icon_data_url: None,
        session_id: format!("{BROWSER_PAGE_NOTIFICATION_PREFIX}{}", target.simple()),
        subtitle: None,
        title,
    }
}
