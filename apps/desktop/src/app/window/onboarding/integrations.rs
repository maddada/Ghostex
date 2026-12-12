//! Integrations & Permissions: two cards (Ghostex for agents, and macOS's permissions with how
//! many are granted), How agents ask as one row under them, and the Manage permissions sheet with
//! Grant… per permission, the drag of Ghostex into System Settings, Granted, and a pointer at the
//! Notifications banner.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (steps 3 to 7, all "keep"; "I want the EXACT same flow Even down to asking for permissions with a drag thingy"): setup now asks for macOS's permissions itself instead of leaving Screen Recording to pop up the first time an agent takes a screenshot. Grant… asks macOS first where it has a request (Screen Recording, Notifications), opens the Privacy pane, and moves the setup window beside System Settings with a banner "Drag the icon above into the list in System Settings"; the Ghostex icon on the sheet is the drag source (Ghostex.app: session daemons run from a clone of it, so agents' file and screen access counts against its grant). Each row turns into a green Granted pill once macOS reports it (checked every 1.5 s while the sheet is open). Notifications dims the window and points at macOS's banner with "Click Options → Allow". Accessibility stays in Settings > Computer Use. How agents ask stays one pick, as a compact row, with its Skip permissions notice (permissions_step.rs). On Linux and Windows the permissions card is not shown.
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
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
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
        MacPermission::FullDiskAccess,
        MacPermission::ScreenRecording,
        MacPermission::Notifications,
    ];

    fn index(self) -> usize {
        match self {
            MacPermission::FullDiskAccess => 0,
            MacPermission::ScreenRecording => 1,
            MacPermission::Notifications => 2,
        }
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

    /// Granted in System Settings by dragging Ghostex into the pane's list.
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
    /// Grant… opened this permission's pane: the window sits beside System Settings and the banner
    /// asks for the drag.
    docked: Option<MacPermission>,
    /// The window's frame before it moved beside System Settings.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    undocked_frame: Option<Bounds<Pixels>>,
    /// macOS's Notifications request is showing: the window dims and points at its banner.
    asking_notifications: bool,
    next_read: Option<Instant>,
    /// Ghostex for agents' Install is running.
    installing: bool,
}

impl IntegrationsState {
    pub(crate) fn waiting(&self) -> bool {
        self.sheet_open || self.docked.is_some()
    }

    fn granted(&self) -> usize {
        self.states
            .iter()
            .filter(|state| **state == MacPermissionState::Granted)
            .count()
    }
}

impl GpuiOnboardingWindow {
    pub(super) fn enter_integrations(&mut self, cx: &mut Context<Self>) {
        if self.macos_permissions {
            self.send(OnboardingCommand::ReadMacPermissions, cx);
        }
    }

    /// The host's answer to `ReadMacPermissions` or a Grant….
    pub(crate) fn receive_mac_permissions(
        &mut self,
        states: Vec<(MacPermission, MacPermissionState)>,
        cx: &mut Context<Self>,
    ) {
        for (permission, state) in states {
            self.integrations.states[permission.index()] = state;
            if permission == MacPermission::Notifications && state != MacPermissionState::NotGranted
            {
                self.integrations.asking_notifications = false;
            }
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
        if self.macos_permissions {
            self.send(OnboardingCommand::ReadMacPermissions, cx);
        }
    }

    fn open_permissions_sheet(&mut self, cx: &mut Context<Self>) {
        self.integrations.sheet_open = true;
        self.integrations.next_read = None;
        cx.notify();
    }

    /// Closes the sheet, and brings the window back from beside System Settings.
    pub(super) fn close_permissions_sheet(&mut self, cx: &mut Context<Self>) {
        self.integrations.sheet_open = false;
        self.integrations.docked = None;
        self.integrations.asking_notifications = false;
        cx.notify();
    }

    /// Escape closes the sheet or popup on top (the video, the permissions or phone sheet).
    pub(super) fn close_top_sheet(&mut self, cx: &mut Context<Self>) -> bool {
        if self.video_open {
            self.close_intro_video(cx);
        } else if self.integrations.sheet_open {
            self.close_permissions_sheet(cx);
        } else if self.phone.sheet_open {
            self.phone.sheet_open = false;
            cx.notify();
        } else {
            return false;
        }
        true
    }

    fn grant(&mut self, permission: MacPermission, cx: &mut Context<Self>) {
        if self.integrations.states[permission.index()] == MacPermissionState::Denied {
            self.send(OnboardingCommand::GrantMacPermission(permission), cx);
            return;
        }
        if permission.dragged() {
            self.integrations.docked = Some(permission);
        } else {
            self.integrations.docked = None;
            self.integrations.asking_notifications = true;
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

    /// Preview states: the sheet, with `granted` permissions granted, and one row docked.
    #[allow(dead_code)]
    pub(crate) fn preview_permissions(
        &mut self,
        sheet: bool,
        granted: &[MacPermission],
        docked: Option<MacPermission>,
        asking_notifications: bool,
        cx: &mut Context<Self>,
    ) {
        self.macos_permissions = true;
        self.integrations.states = [MacPermissionState::NotGranted; 3];
        for permission in granted {
            self.integrations.states[permission.index()] = MacPermissionState::Granted;
        }
        self.integrations.sheet_open = sheet;
        self.integrations.docked = docked;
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
        let mut cards = div().w_full().flex().gap(px(14.0)).child(helper);
        if self.macos_permissions {
            let granted = self.integrations.granted();
            let pill = match granted {
                0 => "None granted yet".to_string(),
                3 => "All granted".to_string(),
                count => format!("{count} of 3 granted"),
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
                    .gap(px(10.0))
                    .child(status_pill(&p, &pill, granted == 3))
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
            .group("onboarding-how-agents-ask")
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
                    .child(ui::info_icon(
                        &p,
                        "onboarding-how-agents-ask-info",
                        "onboarding-how-agents-ask",
                        format!(
                            "{} Pairing and Collab approvals always ask. You can change this in Settings > Permissions.",
                            picked.description()
                        ),
                    )),
            )
            .child(div().flex_1())
            .child(div().w(px(440.0)).child(modal_segmented_control(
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
            .child(ui::title("Integrations & Permissions"))
            .child(
                ui::subtitle(
                    &p,
                    if self.macos_permissions {
                        "Let your agents use Ghostex, and give Ghostex what it needs from macOS."
                    } else {
                        "Let your agents use Ghostex, and pick how they ask before acting."
                    },
                )
                .mt(px(6.0)),
            )
            .child(div().mt(px(26.0)).child(cards))
            .child(div().mt(px(14.0)).child(ask_row))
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
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Migrate, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }

    /// The Manage permissions sheet, over the step.
    pub(super) fn render_permissions_sheet(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let docked = self.integrations.docked;
        let rows: Vec<AnyElement> = MacPermission::ALL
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
                        bind_press(cx, move |this: &mut Self, _, cx| this.grant(permission, cx)),
                    ),
                    _ => ui::big_button(
                        &p,
                        permission_button_id(permission),
                        "Grant…",
                        ModalButtonTone::Neutral,
                        false,
                        false,
                        bind_press(cx, move |this: &mut Self, _, cx| this.grant(permission, cx)),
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
                    .when(docked == Some(permission), |this| {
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
        let banner = docked.map(|permission| {
            let granted = self.integrations.states[permission.index()] == MacPermissionState::Granted;
            // CDXC:Onboarding 2026-12-10 WHY: Grant… on Screen Recording asks macOS first, which already puts Ghostex in that list (switched off), so dragging the icon there is not needed; the 2nd-MacBook fresh-install smoke found Ghostex listed and only the switch left to flip. The drag stays as the fallback line: a macOS request box left open from earlier keeps the new request from listing Ghostex (seen on the smoke's re-run).
            let listed_by_request = permission == MacPermission::ScreenRecording;
            div()
                .w_full()
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .bg(hsla(if granted {
                    rgba_of(p.success, 0.14)
                } else {
                    rgba_of(gpui::rgb(0xf59e0b), 0.16)
                }))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_text(if granted {
                            format!("{} is on.", permission.label())
                        } else if listed_by_request {
                            "Switch Ghostex on in the list in System Settings.".to_string()
                        } else {
                            "Drag the icon above into the list in System Settings.".to_string()
                        })),
                )
                .when(!granted, |this| {
                    this.child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(if listed_by_request {
                                "If Ghostex isn't there, drag the icon above into the list. Don't use +."
                            } else {
                                "Don't use +, which adds the wrong part of Ghostex. Then switch Ghostex on."
                            })),
                    )
                })
                .into_any_element()
        });
        let icon = div()
            .id("onboarding-permissions-drag")
            .aria_label(SharedString::from("Ghostex, drag into System Settings"))
            .when(docked.is_some(), |this| this.cursor_grab())
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                begin_app_drag(window);
            })
            .child(ui::app_icon(&p, 72.0, false));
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
            .child(icon)
            .child(ui::title("Manage permissions"))
            .children(banner)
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

    /// Keeps the window beside System Settings while a pane's drag is asked for, and back where
    /// it was once the sheet closes (macOS only).
    pub(super) fn follow_system_settings(&mut self, window: &mut Window) {
        #[cfg(target_os = "macos")]
        {
            let Some(view) = mac::native_view(window) else {
                return;
            };
            match self.integrations.docked {
                Some(_) => {
                    let Some(settings) = mac::system_settings_frame() else {
                        return;
                    };
                    let own = window.bounds();
                    let target = self.integrations.undocked_frame.get_or_insert(own).size;
                    let frame = mac::beside(settings, target);
                    if frame != own {
                        mac::set_frame(view, frame);
                    }
                }
                None => {
                    if let Some(frame) = self.integrations.undocked_frame.take() {
                        mac::set_frame(view, frame);
                    }
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }
}

fn permission_button_id(permission: MacPermission) -> &'static str {
    match permission {
        MacPermission::FullDiskAccess => "onboarding-grant-full-disk-access",
        MacPermission::ScreenRecording => "onboarding-grant-screen-recording",
        MacPermission::Notifications => "onboarding-grant-notifications",
    }
}

/// A card on the step: icon, name (with an optional chip), one line, and its action at the bottom.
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
        .flex_1()
        .min_w_0()
        .h(px(196.0))
        .p(px(18.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.panel))
        .child(
            div()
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
                .mt(px(4.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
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
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(tr_text(about)),
        )
        .child(div().flex_1())
        .child(div().flex().child(action))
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

/// Starts a file drag of Ghostex.app from the sheet's icon (inside its mouse-down, as AppKit
/// needs).
fn begin_app_drag(window: &mut Window) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Some(view) = mac::native_view(window) else {
            return;
        };
        let Some(bundle) = std::env::current_exe().ok().and_then(|exe| {
            exe.ancestors()
                .find(|path| path.extension().is_some_and(|ext| ext == "app"))
                .map(std::path::Path::to_path_buf)
        }) else {
            return;
        };
        let Ok(path) = std::ffi::CString::new(bundle.as_os_str().as_bytes()) else {
            return;
        };
        mac::begin_file_drag(view, &path);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

#[cfg(target_os = "macos")]
mod mac {
    use gpui::{Bounds, Pixels, Size, Window, point, px, size};
    use std::ffi::{CStr, c_void};

    unsafe extern "C" {
        fn GhostexGpuiSystemSettingsWindowFrame(
            x: *mut f64,
            y: *mut f64,
            width: *mut f64,
            height: *mut f64,
        ) -> bool;
        fn GhostexGpuiPermissionGuideScreenFrame(
            x: f64,
            y: f64,
            width: f64,
            height: f64,
            out_x: *mut f64,
            out_y: *mut f64,
            out_width: *mut f64,
            out_height: *mut f64,
        ) -> bool;
        fn GhostexGpuiPermissionGuideBeginFileDrag(
            native_view: *mut c_void,
            path: *const std::ffi::c_char,
        ) -> bool;
        fn GhostexGpuiCaptureSetWindowFrame(
            native_view: *mut c_void,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
        );
    }

    pub(super) fn native_view(window: &Window) -> Option<*mut c_void> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr()),
            _ => None,
        }
    }

    pub(super) fn system_settings_frame() -> Option<Bounds<Pixels>> {
        let [mut x, mut y, mut width, mut height] = [0f64; 4];
        // SAFETY: four writable doubles.
        unsafe { GhostexGpuiSystemSettingsWindowFrame(&mut x, &mut y, &mut width, &mut height) }
            .then(|| {
                Bounds::new(
                    point(px(x as f32), px(y as f32)),
                    size(px(width as f32), px(height as f32)),
                )
            })
    }

    fn screen_frame(settings: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let [mut x, mut y, mut width, mut height] = [0f64; 4];
        // SAFETY: plain values in, four writable doubles out.
        unsafe {
            GhostexGpuiPermissionGuideScreenFrame(
                f32::from(settings.origin.x) as f64,
                f32::from(settings.origin.y) as f64,
                f32::from(settings.size.width) as f64,
                f32::from(settings.size.height) as f64,
                &mut x,
                &mut y,
                &mut width,
                &mut height,
            )
        }
        .then(|| {
            Bounds::new(
                point(px(x as f32), px(y as f32)),
                size(px(width as f32), px(height as f32)),
            )
        })
    }

    /// Left of System Settings when there is room, else right of it; top-aligned with it and
    /// kept on the screen.
    ///
    /// CDXC:Onboarding 2026-12-10 WHY: on a 14-inch screen (1512 points wide) System Settings sits in the middle with about 374 points free on each side, so the 900-point window fitted neither side, fell back to the screen's left edge and System Settings covered the icon the user has to drag (2nd-MacBook fresh-install smoke). When the full width fits neither side the window narrows to the wider free side (never under `MIN_WIDTH`) and the Manage permissions sheet narrows with it; the narrow sheet's rows wrap taller than the 700-point window (the re-run cut the icon off at the top), so a narrowed window also takes System Settings' height.
    pub(super) fn beside(settings: Bounds<Pixels>, own: Size<Pixels>) -> Bounds<Pixels> {
        const GAP: f32 = 12.0;
        const MIN_WIDTH: f32 = 340.0;
        let full_width = f32::from(own.width);
        let height = f32::from(own.height);
        let screen = screen_frame(settings);
        let settings_left = f32::from(settings.origin.x);
        let settings_right = f32::from(settings.origin.x + settings.size.width);
        let (min_x, max_x, min_y, max_y) =
            screen.map_or((f32::MIN, f32::MAX, f32::MIN, f32::MAX), |s| {
                (
                    f32::from(s.origin.x),
                    f32::from(s.origin.x + s.size.width),
                    f32::from(s.origin.y),
                    f32::from(s.origin.y + s.size.height),
                )
            });
        let free_left = settings_left - GAP - min_x;
        let free_right = max_x - settings_right - GAP;
        let (x, width) = if free_left >= full_width {
            (settings_left - GAP - full_width, full_width)
        } else if free_right >= full_width {
            (settings_right + GAP, full_width)
        } else if free_left >= free_right {
            let width = free_left.max(MIN_WIDTH).min(full_width);
            ((settings_left - GAP - width).max(min_x), width)
        } else {
            let width = free_right.max(MIN_WIDTH).min(full_width);
            ((settings_right + GAP).min(max_x - width), width)
        };
        let height = if width < full_width {
            height
                .max(f32::from(settings.size.height))
                .min(max_y - min_y)
        } else {
            height
        };
        let y = f32::from(settings.origin.y).min(max_y - height).max(min_y);
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    pub(super) fn set_frame(view: *mut c_void, frame: Bounds<Pixels>) {
        // SAFETY: the onboarding window's own NSView, alive while it renders.
        unsafe {
            GhostexGpuiCaptureSetWindowFrame(
                view,
                f32::from(frame.origin.x) as f64,
                f32::from(frame.origin.y) as f64,
                f32::from(frame.size.width) as f64,
                f32::from(frame.size.height) as f64,
            )
        };
    }

    pub(super) fn begin_file_drag(view: *mut c_void, path: &CStr) {
        // SAFETY: the window's own NSView and a live C string; called inside its mouse-down.
        unsafe { GhostexGpuiPermissionGuideBeginFileDrag(view, path.as_ptr()) };
    }
}
