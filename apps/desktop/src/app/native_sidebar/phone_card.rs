//! The sidebar's phone cards, docked at its bottom above the usage meters like the star card: one at
//! a time, in this order.
//!
//! 1. **Update Ghostex on your phone**: a phone that connected runs an app too old for current
//!    over-the-air updates (`updates_reach_since`), whichever of the user's phones it is. Get the
//!    update opens the App Store (iPhone) or the Android download; Dismiss keeps quiet about that
//!    version.
//! 2. **Follow this on your phone**: an agent needed the user while they were in another app, and
//!    no phone is paired. Connect a Phone opens the Connect a Phone window; Not now hides it. After
//!    two answers it never comes back on this computer.
//! 3. **Connect a Phone**: a slim entry while no phone is paired, so pairing is never only a ☰
//!    menu row or Settings > Devices. Its × hides it for good (the ☰ menu keeps its row).
//!
//! CDXC:RemotePairing 2026-12-06 DECISION:
//! User (approved Q5 `phone_pairing_push`): bring Connect a Phone back somewhere visible while no
//! phone is paired, give a second chance when an agent waits on the user while they are away, and
//! tell the owner of a phone app that can no longer get over-the-air updates to update it from the
//! store. The cards are drawn inside the sidebar (never a window of their own) and follow the card
//! wording rule. The star card (github_star.rs) shares the spot: the update and away cards come
//! before it, the slim entry after it, so only one card shows.
//!
//! CDXC:RemotePairing 2026-12-24 DECISION:
//! User (Q2573, "Every phone that can't get fixes"): the update card follows the oldest app that
//! still gets fixes, and an old phone is not hidden by a newer one. Supersedes the fixed 12.5.0 of
//! 2026-12-06, which stayed behind when later releases changed what an update can reach.
//!
//! The answers are per computer: one small file in Ghostex's state folder. The web build reads
//! nothing of this computer and never shows them.
//! SEE-ALSO: server/src/remote_access/phone_apps.rs (`phoneApps` in `/api/pairedDevices`), apps/desktop/src/app/os_integration/first_run_onboarding.rs (`open_queued_connect_device_after_reply`, which notes an attention while away), packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ Connect a Phone row).

use super::appearance::SidebarAppearance;
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// The first iPhone and Android app that current over-the-air updates reach: the release whose apps
/// have the runtime main publishes to. The release after one with a new phone runtime moves it (the
/// release skill, "Move the phone update card").
const IPHONE_UPDATES_SINCE: (u64, u64, u64) = (14, 1, 0);
const ANDROID_UPDATES_SINCE: (u64, u64, u64) = (14, 1, 0);

fn updates_reach_since(os: &str) -> (u64, u64, u64) {
    if os == "ios" {
        IPHONE_UPDATES_SINCE
    } else {
        ANDROID_UPDATES_SINCE
    }
}
/// How many times the "Follow this on your phone" card may be answered on one computer.
const AWAY_CARD_LIMIT: u32 = 2;
/// How long the card trusts its last `/api/pairedDevices` answer.
const PAIRED_FRESH: std::time::Duration = std::time::Duration::from_secs(60);

/// How long a failed ask (gxserver still starting) waits before the next one.
#[cfg(not(ghostex_web))]
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PhoneCardAnswers {
    /// The × on the Connect a Phone entry.
    connect_hidden: bool,
    /// How many times the away card was answered (Connect a Phone or Not now).
    away_shown: u32,
    /// Per phone OS, the app versions whose update card was dismissed.
    update_dismissed_versions: BTreeMap<String, BTreeSet<String>>,
    /// What Ghostex up to 14.1.0 saved: only the last version dismissed per phone OS.
    update_dismissed: BTreeMap<String, String>,
}

#[derive(Default)]
struct CardState {
    /// `None` until read; then the answers, or `None` inside when the file can't be kept.
    answers: Option<Option<PhoneCardAnswers>>,
    /// The last `/api/pairedDevices` answer.
    paired: Option<Value>,
    asked_at: Option<std::time::Instant>,
    asking: bool,
    /// An agent needed the user while they were away and the away card may show.
    away_pending: bool,
}

/// Shared by every window, so whatever changes it redraws them all (`refresh_windows`).
static STATE: Mutex<Option<CardState>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
enum PhoneCard {
    Update { os: String, version: String },
    Away,
    Connect,
}

fn with_state<R>(change: impl FnOnce(&mut CardState) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(CardState::default))
}

#[cfg(not(ghostex_web))]
fn answers_path() -> std::path::PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join("phone-cards.json")
}

#[cfg(not(ghostex_web))]
fn read_answers() -> Option<PhoneCardAnswers> {
    match std::fs::read(answers_path()) {
        Ok(bytes) => Some(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(PhoneCardAnswers::default())
        }
        Err(error) => {
            log::warn!("Could not read the phone cards' answers: {error}");
            None
        }
    }
}

#[cfg(ghostex_web)]
fn read_answers() -> Option<PhoneCardAnswers> {
    None
}

#[cfg(not(ghostex_web))]
fn write_answers(answers: &PhoneCardAnswers) -> bool {
    let path = answers_path();
    let written = serde_json::to_vec_pretty(answers)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, bytes))
        });
    if let Err(error) = written {
        log::warn!("Could not save the phone cards' answers: {error}");
        return false;
    }
    true
}

#[cfg(ghostex_web)]
fn write_answers(_answers: &PhoneCardAnswers) -> bool {
    false
}

/// Runs `change` on the saved answers (when this computer can keep them) and saves them.
fn change_answers(change: impl FnOnce(&mut PhoneCardAnswers)) {
    with_state(|state| {
        let slot = state.answers.get_or_insert_with(read_answers);
        if let Some(answers) = slot.as_mut() {
            change(answers);
            if !write_answers(answers) {
                *slot = None;
            }
        }
    });
}

/// `12.4.0` → `(12, 4, 0)`; a missing part reads as 0.
fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().split('.').map(str::parse::<u64>);
    let major = parts.next()?.ok()?;
    let minor = parts.next().unwrap_or(Ok(0)).ok()?;
    let patch = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

fn is_phone(device: &Value) -> bool {
    device["status"] == "paired"
        && matches!(
            device["platform"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("ios" | "android")
        )
}

/// Which card shows for this `/api/pairedDevices` answer and these saved answers.
fn pick_card(paired: &Value, answers: &PhoneCardAnswers, away_pending: bool) -> Option<PhoneCard> {
    let outdated = paired["phoneApps"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|app| {
            let os = app["os"].as_str()?;
            let version = app["appVersion"].as_str()?;
            let old = parse_version(version)? < updates_reach_since(os);
            let dismissed = answers.update_dismissed.get(os).map(String::as_str) == Some(version)
                || answers
                    .update_dismissed_versions
                    .get(os)
                    .is_some_and(|versions| versions.contains(version));
            (old && !dismissed).then(|| PhoneCard::Update {
                os: os.to_string(),
                version: version.to_string(),
            })
        });
    if outdated.is_some() {
        return outdated;
    }
    let has_phone = paired["devices"]
        .as_array()
        .is_some_and(|devices| devices.iter().any(is_phone));
    if has_phone {
        return None;
    }
    if away_pending && answers.away_shown < AWAY_CARD_LIMIT {
        return Some(PhoneCard::Away);
    }
    (!answers.connect_hidden).then_some(PhoneCard::Connect)
}

/// An agent session went into attention: while Ghostex was not in front, the away card may show
/// when the user comes back (if no phone is paired; `pick_card` checks).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn note_attention(user_away: bool) {
    if !user_away || cfg!(ghostex_web) {
        return;
    }
    with_state(|state| {
        let shown = state
            .answers
            .get_or_insert_with(read_answers)
            .as_ref()
            .map_or(AWAY_CARD_LIMIT, |answers| answers.away_shown);
        if shown < AWAY_CARD_LIMIT && !state.away_pending {
            state.away_pending = true;
        }
    });
}

/// The store page for a phone OS: the App Store for an iPhone, the latest APK for Android.
#[cfg(not(ghostex_web))]
fn open_store(os: &str) {
    let url = if os == "ios" {
        crate::app::window::connect_device_modal::GHOSTEX_IPHONE_INSTALL_URL
    } else {
        crate::app::window::connect_device_modal::GHOSTEX_ANDROID_APK_URL
    };
    if let Err(error) = gpui_open_external_http_url(url) {
        log::warn!("Could not open {url}: {error}");
    }
}

#[cfg(ghostex_web)]
fn open_store(_os: &str) {}

impl GhostexGpuiApp {
    /// The update card or the away card, when one is due: they come before the star card.
    pub(crate) fn render_native_sidebar_phone_notice(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        match self.current_phone_card(cx)? {
            PhoneCard::Connect => None,
            card => Some(self.phone_card(card, appearance, cx)),
        }
    }

    /// Whether [`Self::render_native_sidebar_phone_notice`] has a card to show.
    pub(super) fn phone_notice_due(&self, cx: &mut gpui::Context<Self>) -> bool {
        self.current_phone_card(cx)
            .is_some_and(|card| card != PhoneCard::Connect)
    }

    /// The slim Connect a Phone entry, while no phone is paired: after the star card.
    pub(crate) fn render_native_sidebar_connect_phone_entry(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        (self.current_phone_card(cx)? == PhoneCard::Connect)
            .then(|| self.connect_phone_entry(appearance, cx))
    }

    fn current_phone_card(&self, cx: &mut gpui::Context<Self>) -> Option<PhoneCard> {
        if cfg!(ghostex_web) {
            return None;
        }
        with_state(|state| {
            let stale = state
                .asked_at
                .is_none_or(|asked| asked.elapsed() > PAIRED_FRESH);
            if stale && !state.asking {
                state.asking = true;
                state.asked_at = Some(std::time::Instant::now());
                self.ask_paired_devices(cx);
            }
            let answers = state.answers.get_or_insert_with(read_answers).clone()?;
            pick_card(state.paired.as_ref()?, &answers, state.away_pending)
        })
    }

    #[cfg(not(ghostex_web))]
    fn ask_paired_devices(&self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            // A failed ask is asked again from here: a still window draws nothing that would.
            let paired = loop {
                let asked =
                    crate::app::gx_store::gx_rpc(None, "/api/pairedDevices", serde_json::json!({}));
                if let Ok(paired) = asked.await {
                    break paired;
                }
                cx.background_executor().timer(RETRY_AFTER).await;
                if this.upgrade().is_none() {
                    // Another window may ask instead.
                    with_state(|state| state.asking = false);
                    return;
                }
            };
            // The same card as before redraws nothing.
            let changed = with_state(|state| {
                state.asking = false;
                let answers = state.answers.clone().flatten();
                let card =
                    |paired: &Value| pick_card(paired, answers.as_ref()?, state.away_pending);
                let changed = state.paired.as_ref().and_then(card) != card(&paired);
                state.paired = Some(paired);
                // The answer may have taken several asks.
                state.asked_at = Some(std::time::Instant::now());
                changed
            });
            if changed {
                let _ = this.update(cx, |_, cx| cx.refresh_windows());
            }
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn ask_paired_devices(&self, _cx: &mut gpui::Context<Self>) {}

    /// Opens the Connect a Phone window, the way the ☰ menu's row does.
    fn open_connect_phone(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_native_sidebar_ui(
            serde_json::json!({ "type": "sidebarAction", "action": "remoteSetup" }),
            cx,
        );
    }

    fn phone_card(
        &self,
        card: PhoneCard,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let (title, detail, primary_label, secondary_label) = match &card {
            PhoneCard::Update { os, .. } if os == "ios" => (
                "Update Ghostex on your iPhone",
                "This version can't get fixes anymore. Install the latest from the App Store.",
                "Get the update",
                "Dismiss",
            ),
            PhoneCard::Update { .. } => (
                "Update Ghostex on your phone",
                "This version can't get fixes anymore. Install the latest Android app.",
                "Get the update",
                "Dismiss",
            ),
            _ => (
                "Follow this on your phone",
                "An agent was waiting for you. Pair your phone to answer from anywhere.",
                "Connect a Phone",
                "Not now",
            ),
        };
        let (icon, primary_icon) = match &card {
            PhoneCard::Update { .. } => ("titlebar/download.svg", Some("titlebar/download.svg")),
            _ => ("modals/settings/device-mobile.svg", None),
        };
        let primary_card = card.clone();
        let secondary_card = card;
        self.native_sidebar_card(
            "native-sidebar-phone-card",
            icon,
            title,
            detail,
            [
                super::github_star::card_button(
                    "native-sidebar-phone-card-open",
                    primary_label,
                    primary_icon,
                    true,
                    appearance,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    match &primary_card {
                        PhoneCard::Update { os, version } => {
                            open_store(os);
                            dismiss_update(os, version);
                        }
                        _ => {
                            finish_away();
                            app.open_connect_phone(cx);
                        }
                    }
                    cx.refresh_windows();
                })),
                super::github_star::card_button(
                    "native-sidebar-phone-card-dismiss",
                    secondary_label,
                    None,
                    false,
                    appearance,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    match &secondary_card {
                        PhoneCard::Update { os, version } => dismiss_update(os, version),
                        _ => finish_away(),
                    }
                    cx.refresh_windows();
                })),
            ],
            appearance,
        )
    }

    /// A card docked at the sidebar's bottom: an icon and title, one or two sentences, two buttons.
    pub(super) fn native_sidebar_card(
        &self,
        id: &'static str,
        icon: &'static str,
        title: &'static str,
        detail: &'static str,
        buttons: [gpui::Stateful<gpui::Div>; 2],
        appearance: &SidebarAppearance,
    ) -> AnyElement {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        v_flex()
            .id(id)
            .flex_shrink_0()
            .ml(px(insets.left))
            .mr(px(insets.right))
            .mt(px(6.0 * scale))
            .mb(px(6.0 * scale))
            .px(px(10.0 * scale))
            .pt(px(8.0 * scale))
            .pb(px(9.0 * scale))
            .rounded(px(9.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .bg(super::github_star::card_fill(appearance))
            .occlude()
            .text_size(px(12.0 * scale))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(7.0 * scale))
                    .child(
                        div()
                            .flex_shrink_0()
                            .pt(px(3.0 * scale))
                            .child(titlebar_svg_icon(icon, 13.0 * scale, appearance.foreground)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5 * scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(appearance.foreground)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .mt(px(3.0 * scale))
                    .pl(px(20.0 * scale))
                    .text_color(appearance.muted)
                    .child(detail),
            )
            .child(
                h_flex()
                    .mt(px(8.0 * scale))
                    .pl(px(20.0 * scale))
                    .gap(px(6.0 * scale))
                    .flex_wrap()
                    .children(buttons),
            )
            .into_any_element()
    }

    fn connect_phone_entry(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        self.native_sidebar_bottom_bar_row(
            "native-sidebar-connect-phone",
            "modals/settings/device-mobile.svg",
            "Connect a Phone",
            4.0,
            true,
            appearance,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            cx.stop_propagation();
            app.open_connect_phone(cx);
        }))
        .child(
            div()
                .id("native-sidebar-connect-phone-hide")
                .size(px(20.0 * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .cursor_pointer()
                .hover(|button| button.bg(appearance.hover))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Hide (still in the ☰ menu)")
                        .build(window, cx)
                })
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    change_answers(|answers| answers.connect_hidden = true);
                    cx.refresh_windows();
                }))
                .child(titlebar_svg_icon(
                    "titlebar/x.svg",
                    11.0 * scale,
                    appearance.muted,
                )),
        )
        .into_any_element()
    }
}

fn dismiss_update(os: &str, version: &str) {
    let (os, version) = (os.to_string(), version.to_string());
    change_answers(move |answers| {
        answers
            .update_dismissed_versions
            .entry(os)
            .or_default()
            .insert(version);
    });
}

/// The away card was answered: it counts as shown once, and waits for the next time.
fn finish_away() {
    with_state(|state| state.away_pending = false);
    change_answers(|answers| answers.away_shown = answers.away_shown.saturating_add(1));
}
