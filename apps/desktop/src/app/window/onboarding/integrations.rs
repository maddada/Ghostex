//! Integrations & Permissions: two cards (Ghostex for agents, and macOS's permissions with how
//! many are granted), How agents ask as one row under them, and the Manage permissions sheet with
//! Grant… per permission, the drag of Ghostex into System Settings, Granted, and a pointer at the
//! Notifications banner.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (steps 3 to 7, all "keep"; "I want the EXACT same flow Even down to asking for permissions with a drag thingy"): setup now asks for macOS's permissions itself instead of leaving Screen Recording to pop up the first time an agent takes a screenshot. Grant… asks macOS first where it has a request (Screen Recording, Notifications), opens the Privacy pane, and now shows an independent floating panel beside System Settings. Its icon is the drag source (Ghostex.app: session daemons run from a clone of it, so agents' file and screen access counts against its grant). Each row turns into a green Granted pill once macOS reports it (checked every 1.5 s while the sheet is open). Notifications dims the window and points at macOS's banner with "Click Options → Allow". Accessibility stays in Settings > Computer Use. How agents ask stays one pick, as a compact row, with its Skip permissions notice (permissions_step.rs). On Linux and Windows the permissions card is not shown.
//! SEE-ALSO: apps/desktop/src/app/onboarding_permissions.rs (the host's reads and requests), apps/desktop/native/macos/GpuiPermissionGuide.m (System Settings' frame and the file drag), apps/desktop/src/app/os_integration/permission_guide/ (the same drag for SpaceO).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalButtonTone, ModalPalette, ModalSegmentedItem, bind_press, css_mix, hsla, modal_icon,
    modal_segmented_control, rgba_of,
};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use ghostex_settings_catalog::permission_level::PermissionLevel;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use std::time::{Duration, Instant};

const READ_EVERY: Duration = Duration::from_millis(1500);

/// The macOS permissions setup offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MacPermission {
    FullDiskAccess,
    ScreenRecording,
    Notifications,
}

impl MacPermission {
    pub(crate) const ALL: [MacPermission; 3] = [
        MacPermission::Notifications,
        MacPermission::FullDiskAccess,
        MacPermission::ScreenRecording,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap()
    }

    fn id(self) -> &'static str {
        match self {
            MacPermission::FullDiskAccess => "full-disk-access",
            MacPermission::ScreenRecording => "screen-recording",
            MacPermission::Notifications => "notifications",
        }
    }

    fn label(self) -> &'static str {
        match self {
            MacPermission::FullDiskAccess => "Full Disk Access",
            MacPermission::ScreenRecording => "Screen & System Audio Recording",
            MacPermission::Notifications => "Notifications",
        }
    }

    fn about(self) -> &'static str {
        match self {
            MacPermission::FullDiskAccess => {
                "Lets your agents open files in Desktop, Documents, Downloads and iCloud without macOS asking each time."
            }
            MacPermission::ScreenRecording => {
                "Lets Ghostex Capture and your agents take screenshots of the screen and windows."
            }
            MacPermission::Notifications => "Tells you when an agent finishes or needs you.",
        }
    }

    #[cfg(target_os = "macos")]
    fn dragged(self) -> bool {
        self != MacPermission::Notifications
    }
}

/// What macOS says about one permission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MacPermissionState {
    /// Not read yet.
    #[default]
    Unknown,
    NotGranted,
    Granted,
    /// Notifications were turned down; only System Settings can turn them on now.
    Denied,
}

#[derive(Default)]
pub(crate) struct IntegrationsState {
    /// The Manage permissions sheet is open.
    pub(crate) sheet_open: bool,
    states: [MacPermissionState; 3],
    active_pane: Option<MacPermission>,
    #[cfg(target_os = "macos")]
    guide: Option<mac::Guide>,
    pub(super) advance_on_grant: bool,
    read_id: Option<u64>,
    /// macOS's Notifications request is showing: the window dims and points at its banner.
    asking_notifications: bool,
    next_read: Option<Instant>,
    /// Ghostex for agents' Install is running.
    installing: bool,
    /// Ghostex for agents was missing on this visit: its card stays once it is installed.
    helper_missing: bool,
}

impl IntegrationsState {
    pub(crate) fn waiting(&self) -> bool {
        self.sheet_open
    }

    /// When the open sheet reads what is granted again.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.next_read.filter(|_| self.waiting())
    }

    fn granted(&self) -> usize {
        self.states
            .iter()
            .filter(|state| **state == MacPermissionState::Granted)
            .count()
    }
}

// A partial reply, an unknown grant or a missing check is never sufficient to move on.
fn all_granted(states: &[(MacPermission, MacPermissionState)]) -> bool {
    states.len() == MacPermission::ALL.len()
        && MacPermission::ALL
            .into_iter()
            .all(|p| states.contains(&(p, MacPermissionState::Granted)))
}

impl GpuiOnboardingWindow {
    #[cfg(target_os = "macos")]
    pub(crate) fn on_permissions_screen(&self) -> bool {
        self.screen == Screen::Integrations && self.integrations.sheet_open && !self.closed
    }

    pub(crate) fn enter_integrations(&mut self, cx: &mut Context<Self>) {
        // Continue needs to know whether there are chats to bring.
        self.enter_migrate(cx);
        if self.macos_permissions {
            // Replies can outlive an onboarding window, including a manual reopen.
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            self.integrations.read_id = Some(id);
            self.integrations.next_read = Some(Instant::now() + READ_EVERY);
            self.send(OnboardingCommand::ReadMacPermissions(id), cx);
        }
    }

    pub(super) fn return_to_permissions(&mut self, cx: &mut Context<Self>) {
        // Only a return from a grant or an interrupted permissions sheet may
        // advance. Visiting Integrations via Back is always a deliberate stop.
        if self.integrations.active_pane.is_some() {
            self.integrations.advance_on_grant = true;
        }
        self.enter_integrations(cx);
    }

    pub(crate) fn receive_mac_permissions(
        &mut self,
        id: u64,
        states: Vec<(MacPermission, MacPermissionState)>,
        cx: &mut Context<Self>,
    ) {
        if self.screen != Screen::Integrations
            || self.closed
            || self.integrations.read_id != Some(id)
        {
            return;
        }
        self.integrations.read_id = None;
        let complete = all_granted(&states);
        self.integrations.states.fill(MacPermissionState::Unknown);
        for (permission, state) in states {
            self.integrations.states[permission.index()] = state;
        }
        if complete
            && self.integrations.advance_on_grant
            && self.integrations.sheet_open
            && !self.permissions_step.notice_open
            && !self.permissions_step.asking
        {
            self.go_to_chats(cx);
        }
        cx.notify();
    }

    /// macOS answered the Notifications request (allowed or not).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn notifications_answered(&mut self, cx: &mut Context<Self>) {
        self.integrations.asking_notifications = false;
        cx.notify();
    }

    pub(super) fn tick_integrations(&mut self, now: Instant, cx: &mut Context<Self>) {
        let state = &mut self.integrations;
        if !state.waiting() {
            state.next_read = None;
            return;
        }
        if state.next_read.is_some_and(|at| now < at) {
            return;
        }
        state.next_read = Some(now + READ_EVERY);
        if state.installing
            && self.picked.iter().all(|agent_id| {
                self.agent(agent_id)
                    .is_none_or(|agent| agent.hooks_installed)
            })
        {
            self.integrations.installing = false;
        }
        if self.integrations.read_id.is_none() {
            self.enter_integrations(cx);
        }
    }

    fn open_permissions_sheet(&mut self, cx: &mut Context<Self>) {
        self.integrations.sheet_open = true;
        self.checkpoint();
        self.enter_integrations(cx);
        cx.notify();
    }

    /// Closing the sheet disarms any outstanding automatic advance.
    pub(super) fn reset_permissions_sheet(&mut self) {
        self.integrations.sheet_open = false;
        self.integrations.active_pane = None;
        self.integrations.advance_on_grant = false;
        self.integrations.read_id = None;
        #[cfg(target_os = "macos")]
        {
            self.integrations.guide = None;
        }
        self.integrations.asking_notifications = false;
    }

    fn close_permissions_sheet(&mut self, cx: &mut Context<Self>) {
        self.reset_permissions_sheet();
        self.checkpoint();
        cx.notify();
    }

    /// Escape closes the sheet or popup on top (the video, the permissions sheet).
    pub(super) fn close_top_sheet(&mut self, cx: &mut Context<Self>) -> bool {
        if self.video_open {
            self.close_intro_video(cx);
        } else if self.integrations.sheet_open {
            self.close_permissions_sheet(cx);
        } else {
            return false;
        }
        true
    }

    fn grant(&mut self, permission: MacPermission, _window: &mut Window, cx: &mut Context<Self>) {
        self.checkpoint();
        self.integrations.read_id = None;
        self.integrations.advance_on_grant = false;
        self.integrations.active_pane = Some(permission);
        self.integrations.asking_notifications = permission == MacPermission::Notifications
            && self.integrations.states[permission.index()] != MacPermissionState::Denied;
        #[cfg(target_os = "macos")]
        {
            self.integrations.guide = self
                .integrations
                .active_pane
                .filter(|pane| pane.dragged())
                .and_then(|pane| {
                    mac::Guide::new(
                        _window,
                        pane == MacPermission::ScreenRecording,
                        cx.reduce_motion(),
                    )
                });
        }
        self.send(OnboardingCommand::GrantMacPermission(permission), cx);
        cx.notify();
    }

    fn agents_helper_installed(&self) -> bool {
        !self.agents_loading
            && self.picked.iter().all(|agent_id| {
                self.agent(agent_id)
                    .is_none_or(|agent| agent.hooks_installed)
            })
    }

    fn install_agents_helper(&mut self, cx: &mut Context<Self>) {
        self.integrations.installing = true;
        self.send(
            OnboardingCommand::InstallAgentHooks(self.picked.clone()),
            cx,
        );
        cx.notify();
    }

    #[allow(dead_code)]
    pub(crate) fn preview_granted(&mut self, permission: MacPermission, cx: &mut Context<Self>) {
        self.integrations.states[permission.index()] = MacPermissionState::Granted;
        cx.notify();
    }

    /// Preview states: the sheet, with `granted` permissions granted, and one active row.
    #[allow(dead_code)]
    pub(crate) fn preview_permissions(
        &mut self,
        sheet: bool,
        granted: &[MacPermission],
        active_pane: Option<MacPermission>,
        asking_notifications: bool,
        cx: &mut Context<Self>,
    ) {
        self.macos_permissions = true;
        self.integrations.states = [MacPermissionState::NotGranted; 3];
        for permission in granted {
            self.integrations.states[permission.index()] = MacPermissionState::Granted;
        }
        self.integrations.sheet_open = sheet;
        self.integrations.active_pane = active_pane;
        self.integrations.asking_notifications = asking_notifications;
        cx.notify();
    }

    pub(super) fn render_integrations(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let installed = self.agents_helper_installed();
        let helper_button: AnyElement = if installed {
            status_pill(&p, "Installed", true)
        } else {
            ui::big_button(
                &p,
                "onboarding-helper-install",
                if self.integrations.installing {
                    "Installing…"
                } else {
                    "Install"
                },
                ModalButtonTone::Neutral,
                self.integrations.installing,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.install_agents_helper(cx)),
            )
        };
        let helper = integration_card(
            &p,
            "onboarding-card-helper",
            "modals/settings/sparkles.svg",
            "Ghostex for agents",
            Some("Recommended"),
            "Lets your agents drive Ghostex: chats, Live pages and the board.",
            helper_button,
        );
        if !self.agents_loading {
            self.integrations.helper_missing |= !installed;
        }
        let helper_shown = self.integrations.helper_missing;
        let mut cards = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .when(helper_shown, |cards| cards.child(helper));
        if self.macos_permissions {
            let granted = self.integrations.granted();
            let status: AnyElement = if granted == 3 {
                status_pill(&p, "All granted", true)
            } else {
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(format!("{granted} of 3 granted")))
                    .into_any_element()
            };
            let button = ui::big_button(
                &p,
                "onboarding-permissions-grant",
                if granted == 3 {
                    "Manage…"
                } else {
                    "Grant…"
                },
                ModalButtonTone::Neutral,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.open_permissions_sheet(cx)),
            );
            cards = cards.child(integration_card(
                &p,
                "onboarding-card-permissions",
                "modals/settings/shield-check.svg",
                "System permissions",
                None,
                "Files, screenshots and alerts your agents need from macOS.",
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(status)
                    .child(button)
                    .into_any_element(),
            ));
        }
        let picked = self
            .permissions_step
            .picked
            .unwrap_or(PermissionLevel::AskRisky);
        let levels: Vec<ModalSegmentedItem> = PermissionLevel::ALL
            .iter()
            .map(|level| ModalSegmentedItem {
                icon: None,
                label: level.label(),
            })
            .collect();
        let selected = PermissionLevel::ALL
            .iter()
            .position(|level| *level == picked)
            .unwrap_or(1);
        let ask_row = div()
            .id("onboarding-how-agents-ask")
            .w_full()
            .px(px(18.0))
            .py(px(14.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr_text("How agents ask")),
                    )
                    // CDXC:Onboarding 2026-12-27 DECISION: User, on this row: "pls put i icon next to the how agents ask text". It always shows here, unlike the icons that wait for a hover (ui.rs `info_icon`).
                    .child(ui::info_icon_shown(
                        &p,
                        "onboarding-how-agents-ask-info",
                        format!(
                            "{} Pairing and Collab approvals always ask. You can change this in Settings > Agent Permissions.",
                            picked.description()
                        ),
                    )),
            )
            .child(div().flex_1())
            .child(div().min_w(px(440.0)).child(modal_segmented_control(
                &p,
                "onboarding-how-agents-ask-pick",
                &levels,
                selected,
                |this: &mut Self, index, _, cx| {
                    if let Some(level) = PermissionLevel::ALL.get(index) {
                        this.pick_permission_level(*level, cx);
                    }
                },
                cx,
            )));
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("Permissions"))
            .child(
                ui::subtitle(
                    &p,
                    match (self.macos_permissions, helper_shown) {
                        (true, _) => {
                            "Give Ghostex what it needs from your Mac, and pick how agents ask before acting."
                        }
                        (false, true) => {
                            "Let your agents use Ghostex, and pick how they ask before acting."
                        }
                        (false, false) => "Pick how your agents ask before acting.",
                    },
                )
                .mt(px(6.0)),
            )
            .when(helper_shown || self.macos_permissions, |body| {
                body.child(div().mt(px(26.0)).mb(px(-12.0)).child(cards))
            })
            .child(div().mt(px(26.0)).child(ask_row))
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-integrations-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::continue_button(
            &p,
            "onboarding-integrations-next",
            "Continue",
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go_to_chats(cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }

    /// The Manage permissions sheet, over the step.
    pub(super) fn render_permissions_sheet(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let active_pane = self.integrations.active_pane;
        let mut rows: Vec<AnyElement> = MacPermission::ALL
            .into_iter()
            .enumerate()
            .map(|(index, permission)| {
                let state = self.integrations.states[permission.index()];
                let action: AnyElement = match state {
                    MacPermissionState::Granted => status_pill(&p, "Granted", true),
                    MacPermissionState::Denied => ui::big_button(
                        &p,
                        permission_button_id(permission),
                        "Open Settings…",
                        ModalButtonTone::Neutral,
                        false,
                        false,
                        bind_press(cx, move |this: &mut Self, window, cx| {
                            this.grant(permission, window, cx)
                        }),
                    ),
                    _ => ui::big_button(
                        &p,
                        permission_button_id(permission),
                        "Grant…",
                        ModalButtonTone::Neutral,
                        false,
                        false,
                        bind_press(cx, move |this: &mut Self, window, cx| {
                            this.grant(permission, window, cx)
                        }),
                    ),
                };
                div()
                    .id(SharedString::from(format!(
                        "onboarding-permission-row-{}",
                        permission.id()
                    )))
                    .w_full()
                    .px(px(18.0))
                    .py(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .when(index > 0, |this| {
                        this.border_t_1().border_color(hsla(p.hairline))
                    })
                    .when(active_pane == Some(permission), |this| {
                        this.bg(hsla(css_mix(p.foreground, 0.05, p.panel)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(21.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tr_text(permission.label())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .child(tr_text(permission.about())),
                            ),
                    )
                    .child(action)
                    .into_any_element()
            })
            .collect();
        // CDXC:Onboarding 2026-12-15 DECISION: User (Q1593, fresh-install audit): the tip names
        // only what is still missing, and goes away once both are granted (Unknown counts as
        // missing). It sits above the first missing row.
        let missing = |permission: MacPermission| {
            self.integrations.states[permission.index()] != MacPermissionState::Granted
        };
        let tip = match (
            missing(MacPermission::FullDiskAccess),
            missing(MacPermission::ScreenRecording),
        ) {
            (true, true) => Some((
                "Finish these two together",
                "For Full Disk Access, drag Ghostex from the floating window into Settings. Choose Later if offered. Turn on Screen Recording last, then quit and reopen Ghostex if asked. Setup resumes here.",
                MacPermission::FullDiskAccess,
            )),
            (true, false) => Some((
                "Turn on Full Disk Access",
                "Drag Ghostex from the floating window into Settings. Choose Later if offered. Setup resumes here.",
                MacPermission::FullDiskAccess,
            )),
            (false, true) => Some((
                "Turn on Screen Recording",
                "Turn on Ghostex in Settings, then quit and reopen Ghostex if asked. Setup resumes here.",
                MacPermission::ScreenRecording,
            )),
            (false, false) => None,
        };
        let done = ui::big_button(
            &p,
            "onboarding-permissions-done",
            "Done",
            ModalButtonTone::Primary,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| {
                this.close_permissions_sheet(cx)
            }),
        );
        if let Some((title, line, before)) = tip {
            let guidance = div()
                .w_full()
                .px(px(18.0))
                .py(px(12.0))
                .bg(hsla(css_mix(p.foreground, 0.055, p.panel)))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_text(title)),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(line)),
                );
            rows.insert(before.index(), guidance.into_any_element());
        }
        let sheet = div()
            .id("onboarding-permissions-sheet")
            .w_full()
            .max_w(px(620.0))
            .p(px(24.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .rounded(px(16.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(css_mix(p.foreground, 0.03, p.solid_surface)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(ui::title("Manage permissions"))
            .child(
                div()
                    .w_full()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.panel))
                    .overflow_hidden()
                    .children(rows),
            )
            .child(div().w_full().flex().justify_end().child(done));
        div()
            .id("onboarding-permissions-veil")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.45)))
            .on_click(cx.listener(|this, _, _, cx| this.close_permissions_sheet(cx)))
            .child(sheet)
            .into_any_element()
    }

    /// While macOS's Notifications request shows: the window dims, with an outline where the
    /// banner appears (the screen's top right) and "Click Options → Allow" under it.
    pub(super) fn render_notification_pointer(&self) -> Option<AnyElement> {
        if !self.integrations.asking_notifications || self.screen != Screen::Integrations {
            return None;
        }
        let white = gpui::rgb(0xffffff);
        Some(
            div()
                .id("onboarding-notifications-pointer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.62)))
                .child(
                    div()
                        .absolute()
                        .top(px(14.0))
                        .right(px(14.0))
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(340.0))
                                .h(px(74.0))
                                .rounded(px(18.0))
                                .border_2()
                                .border_color(hsla(white)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(modal_icon("modals/settings/arrow-up.svg", 18.0, white))
                                .child(
                                    div()
                                        .text_size(px(17.0))
                                        .line_height(px(24.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(white))
                                        .child(tr_text("Click Options → Allow")),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn permission_button_id(permission: MacPermission) -> &'static str {
    match permission {
        MacPermission::FullDiskAccess => "onboarding-grant-full-disk-access",
        MacPermission::ScreenRecording => "onboarding-grant-screen-recording",
        MacPermission::Notifications => "onboarding-grant-notifications",
    }
}

/// A row on the step: icon, name (with an optional chip) over one line, and its action at the end.
///
/// CDXC:Onboarding 2026-12-27 DECISION:
/// User, on the Permissions screen: "lets pls put the title and subtitle there next to the shield icon would look better". Every box on the screen is such a row, on macOS, Windows and Linux.
fn integration_card(
    p: &ModalPalette,
    id: &'static str,
    icon: &'static str,
    name: &'static str,
    chip: Option<&'static str>,
    about: &'static str,
    action: AnyElement,
) -> AnyElement {
    div()
        .id(id)
        .w_full()
        .p(px(18.0))
        .flex()
        .items_center()
        .gap(px(14.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.panel))
        .child(
            div()
                .flex_none()
                .size(px(40.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.0))
                .bg(hsla(p.raised))
                .child(modal_icon(icon, 22.0, p.foreground)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .line_height(px(22.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr_text(name)),
                        )
                        .children(chip.map(|chip| {
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(hsla(rgba_of(p.foreground, 0.28)))
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr_text(chip))
                        })),
                )
                .child(
                    div()
                        .mt(px(2.0))
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(about)),
                ),
        )
        .child(div().flex_none().child(action))
        .into_any_element()
}

/// A rounded status pill: green with a check when `done`, quiet otherwise.
fn status_pill(p: &ModalPalette, text: &str, done: bool) -> AnyElement {
    div()
        .flex_none()
        .h(px(30.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded_full()
        .bg(hsla(if done {
            rgba_of(p.success, 0.16)
        } else {
            rgba_of(p.foreground, 0.07)
        }))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(if done { p.success } else { p.muted }))
        .when(done, |this| {
            this.child(modal_icon("modals/settings/check.svg", 14.0, p.success))
        })
        .child(tr_text(text.to_string()))
        .into_any_element()
}

#[cfg(target_os = "macos")]
mod mac {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use std::ptr::NonNull;

    unsafe extern "C" {
        fn GhostexSetupGuideCreate(
            view: *mut c_void,
            recording: bool,
            reduce_motion: bool,
        ) -> *mut c_void;
        fn GhostexSetupGuideDismiss(guide: *mut c_void);
    }

    pub(super) struct Guide(NonNull<c_void>);
    impl Guide {
        pub(super) fn new(
            window: &gpui::Window,
            recording: bool,
            reduce_motion: bool,
        ) -> Option<Self> {
            let RawWindowHandle::AppKit(handle) =
                HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            // SAFETY: AppKit view on GPUI's main thread. The guide holds the owner weakly.
            NonNull::new(unsafe {
                GhostexSetupGuideCreate(handle.ns_view.as_ptr(), recording, reduce_motion)
            })
            .map(Self)
        }
    }

    impl Drop for Guide {
        fn drop(&mut self) {
            // SAFETY: single retained reference from Create, dropped with the GPUI entity.
            unsafe { GhostexSetupGuideDismiss(self.0.as_ptr()) }
        }
    }
}
