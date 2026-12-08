//! The Permissions step: one pick of how agents ask before acting (Ask for everything, Ask for
//! risky things, Skip permissions), with Ask for risky things picked for new users, and the
//! one-time responsibility notice when someone picks Skip permissions.
//!
//! CDXC:Onboarding 2026-12-06 DECISION:
//! User: "in the onboarding ux i want people to pick which mode to run agents in and i want to have a mode literally called skip permissinos which allows everything through but we show a notice that it's the users responsiblity to run agents in sandbox, backup their data, etc." The Permissions design page: one step right after Agents with the three levels (Q708), Ask for risky things already picked (Q709) so Continue takes one click, and the notice only when Skip permissions is picked; confirming it asks once for Touch ID, Windows Hello or the computer password. Supersedes the 2026-10-11 decision that put a two-way Agent approvals toggle on the Preferences step and saved it at once without a notice.
//! SEE-ALSO: packages/settings-catalog/src/permission_level.rs (the levels and what each sets), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the same pick in Settings).

use super::GpuiOnboardingWindow;
use super::interact;
use super::primitives::*;
use super::stage::*;
use ghostex_settings_catalog::permission_level::PermissionLevel;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div,
};
use std::time::Instant;

const LIST_LEFT: f32 = 486.0;
const LIST_TOP: f32 = 268.0;
const LIST_WIDTH: f32 = 700.0;

/// The step's own state: the level picked on it, and the notice.
#[derive(Default)]
pub(crate) struct PermissionsStepState {
    /// The level picked here; `None` until the step is first shown.
    pub(crate) picked: Option<PermissionLevel>,
    /// When Skip permissions' notice was confirmed here (and the system's prompt passed).
    pub(crate) confirmed_at: Option<String>,
    /// The responsibility notice is open.
    pub(crate) notice_open: bool,
    /// The system's prompt is showing.
    pub(crate) asking: bool,
    /// Why the system's prompt did not pass, shown under the notice.
    pub(crate) error: Option<String>,
    /// The pick shown was saved since the step mounted.
    pub(crate) saved: bool,
}

impl GpuiOnboardingWindow {
    /// Mounts the step: a new user starts on Ask for risky things (Q709), a reopen on their level.
    pub(super) fn mount_permissions_step(&mut self) {
        let state = &mut self.permissions_step;
        state.notice_open = false;
        state.asking = false;
        state.error = None;
        state.saved = false;
        if state.picked.is_none() {
            state.picked = Some(if self.first_run {
                PermissionLevel::AskRisky
            } else {
                self.settings.permission_level
            });
        }
    }

    fn pick_permission_level(&mut self, level: PermissionLevel, cx: &mut Context<Self>) {
        let already_confirmed = self.permissions_step.confirmed_at.is_some()
            || (self.settings.permission_level == PermissionLevel::SkipPermissions);
        if level == PermissionLevel::SkipPermissions && !already_confirmed {
            self.permissions_step.notice_open = true;
            self.permissions_step.error = None;
        } else {
            self.permissions_step.picked = Some(level);
            self.permissions_step.saved = false;
        }
        cx.notify();
    }

    /// The preview's `permissions-notice` state: the step with the notice open.
    pub(crate) fn preview_open_skip_notice(&mut self, cx: &mut Context<Self>) {
        self.permissions_step.notice_open = true;
        cx.notify();
    }

    /// "Use Skip permissions": the system's own prompt, then the pick.
    fn confirm_skip_permissions(&mut self, cx: &mut Context<Self>) {
        if self.permissions_step.asking {
            return;
        }
        self.permissions_step.asking = true;
        self.permissions_step.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    ghostex_owner_keys::confirm_presence(
                        "turn on Skip permissions for agents in Ghostex",
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.permissions_step;
                state.asking = false;
                match result {
                    Ok(_) => {
                        state.picked = Some(PermissionLevel::SkipPermissions);
                        state.saved = false;
                        state.confirmed_at = Some(chrono::Utc::now().to_rfc3339());
                        state.notice_open = false;
                    }
                    Err(error) => {
                        state.error = Some(format!("Skip permissions wasn't turned on: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Continue: saves the picked level with the switches it sets, then goes on.
    fn continue_from_permissions(&mut self, cx: &mut Context<Self>) {
        self.save_shown_permission_level(cx);
        self.go(super::stage::PREFERENCES_PANEL, cx);
    }

    /// Saves the level the step shows when it is left (by Continue, Back or the step dots): on
    /// the first run always, since a new user's switches start from the level; on a reopen only
    /// when the pick differs from the saved level, so a Custom mix is kept unless a card was
    /// picked.
    pub(super) fn save_shown_permission_level(&mut self, cx: &mut Context<Self>) {
        let state = &self.permissions_step;
        let Some(level) = state.picked else {
            return;
        };
        if state.saved || (!self.first_run && level == self.settings.permission_level) {
            return;
        }
        let confirmed_at = state
            .confirmed_at
            .clone()
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        let mut patch = level.preset_patch(&confirmed_at);
        if level == PermissionLevel::SkipPermissions && state.confirmed_at.is_none() {
            // Already on Skip permissions from before: keep its confirmation.
            patch.remove(
                ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_CONFIRMED_SETTING,
            );
        }
        self.permissions_step.saved = true;
        self.update_settings(patch, cx);
    }

    pub(super) fn render_permissions_step(
        &mut self,
        s: S,
        _now: Instant,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let step = self.step_number(PERMISSIONS_PANEL);
        out.push(
            eyebrow(
                s,
                LIST_LEFT,
                108.0,
                Some(LIST_WIDTH),
                &format!("Step {step} \u{b7} Permissions"),
            )
            .into_any_element(),
        );
        out.push(
            heading(
                s,
                336.0,
                138.0,
                1000.0,
                46.0,
                "How should agents ask before acting?",
                None,
                true,
            )
            .into_any_element(),
        );
        out.push(
            sub(s, 336.0, 200.0, 1000.0, 16.0, true)
                .child(
                    "One setting for every agent on this computer. You can change it anytime in Settings > Permissions.",
                )
                .into_any_element(),
        );
        let picked = self
            .permissions_step
            .picked
            .unwrap_or(PermissionLevel::AskRisky);
        let rows = PermissionLevel::ALL.into_iter().map(|level| {
            let selected = level == picked;
            let key = SharedString::from(format!("onboarding-permission-{}", level.as_str()));
            // A picked card is a fill on the resting hairline, never an outline; hover adds the
            // one wash (CDXC:DesignSystem 2026-12-09 on `ModalPalette::card_picked_fill`).
            let border = white(0.08);
            let fill = if selected {
                white(0.10)
            } else if interact::hovered(&key) {
                white(0.06)
            } else {
                white(0.02)
            };
            let row = div()
                .id(key.clone())
                .relative()
                .flex()
                .items_start()
                .gap(s.px(14.0))
                .px(s.px(16.0))
                .py(s.px(14.0))
                .rounded(s.px(ONBOARDING_RADIUS_PANEL))
                .border_1()
                .border_color(border)
                .bg(fill)
                .cursor_pointer()
                .child(radio(s, selected))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(s.px(8.0))
                                .child(nm(s, 16.0, 600.0).child(level.label()))
                                .when(level == PermissionLevel::AskRisky, |this| {
                                    this.child(
                                        div()
                                            .px(s.px(8.0))
                                            .py(s.px(1.0))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(white(0.10))
                                            .bg(white(0.06))
                                            .child(ss(s, 12.0).child("Recommended")),
                                    )
                                }),
                        )
                        .child(ss(s, 13.5).mt(s.px(4.0)).child(level.description())),
                );
            self.control(
                s,
                row,
                key,
                interact::Ring::new(12.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| this.pick_permission_level(level, cx),
            )
            .into_any_element()
        });
        out.push(
            abs(s, LIST_LEFT, LIST_TOP, Some(LIST_WIDTH), None)
                .flex()
                .flex_col()
                .gap(s.px(10.0))
                .children(rows.collect::<Vec<_>>())
                .child(
                    ss(s, 13.0)
                        .mt(s.px(6.0))
                        .child("Pairing and Collab approvals always ask."),
                )
                .into_any_element(),
        );
        let foot = foot_actions(s, PERMISSIONS_PANEL).child(self.control(
            s,
            cta(
                s,
                "onboarding-permissions-continue",
                "Continue",
                true,
                true,
                false,
                CtaSize::Foot,
            ),
            "onboarding-permissions-continue",
            interact::Ring::new(10.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| this.continue_from_permissions(cx),
        ));
        out.push(foot.into_any_element());
        if self.permissions_step.notice_open {
            out.push(self.render_skip_notice(s, cx));
        }
        out
    }

    /// The one-time responsibility notice for Skip permissions, drawn over the step.
    fn render_skip_notice(&mut self, s: S, cx: &mut Context<Self>) -> AnyElement {
        let asking = self.permissions_step.asking;
        let line = |bold: &'static str, rest: &'static str| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(s.px(2.0))
                .child(nm(s, 13.5, 600.0).child(bold))
                .child(ss(s, 13.5).w_full().child(rest))
        };
        let cancel = self.control(
            s,
            cta(
                s,
                "onboarding-skip-cancel",
                "Cancel",
                false,
                false,
                asking,
                CtaSize::Small,
            ),
            "onboarding-skip-cancel",
            interact::Ring::new(10.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                this.permissions_step.notice_open = false;
                this.permissions_step.error = None;
                cx.notify();
            },
        );
        let confirm = self.control(
            s,
            cta(
                s,
                "onboarding-skip-confirm",
                if asking {
                    "Waiting for your computer..."
                } else {
                    "Use Skip permissions"
                },
                false,
                false,
                asking,
                CtaSize::Small,
            ),
            "onboarding-skip-confirm",
            interact::Ring::new(10.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| this.confirm_skip_permissions(cx),
        );
        // Solid, so the step's own text never shows through the notice (AGENTS.md: floating pieces
        // without artwork take their solid colour).
        let dialog = glass(s)
            .bg(gpui::rgb(0x15_18_21))
            .w(s.px(520.0))
            .p(s.px(22.0))
            .flex()
            .flex_col()
            .gap(s.px(10.0))
            .child(nm(s, 18.0, 600.0).child("Turn on Skip permissions?"))
            .child(ss(s, 14.0).child(
                "Agents will edit and copy files, trust your project folders, leave plan mode, and run commands without asking you first.",
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(s.px(10.0))
                    .p(s.px(12.0))
                    .rounded(s.px(10.0))
                    .border_1()
                    .border_color(white(0.08))
                    .bg(white(0.03))
                    .child(line(
                        "Your responsibility",
                        "Back up your data and run agents in a sandbox or Cloud Box when working with untrusted code.",
                    ))
                    .child(line(
                        "Still checked",
                        "Delete commands go to the supervisor model first. Removing your home, system, or project folder is always blocked.",
                    ))
                    .child(line(
                        "Still asks you",
                        "Pairing a phone or computer, Easy Connect, Collab shares, and private secret cards.",
                    )),
            )
            .child(ss(s, 12.5).child(
                "Turning this on asks for Touch ID, Windows Hello, or your password once.",
            ))
            .when_some(self.permissions_step.error.clone(), |this, error| {
                this.child(ss(s, 13.0).child(error))
            })
            .child(
                div()
                    .mt(s.px(6.0))
                    .flex()
                    .justify_end()
                    .gap(s.px(10.0))
                    .child(cancel)
                    .child(confirm),
            );
        abs(s, 0.0, 0.0, Some(STAGE_WIDTH), Some(STAGE_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x0000_0066))
            .child(dialog)
            .into_any_element()
    }
}

/// A round radio mark.
fn radio(s: S, selected: bool) -> gpui::Div {
    div()
        .mt(s.px(3.0))
        .size(s.px(16.0))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(if selected { white(0.9) } else { white(0.4) })
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |this| {
            this.child(div().size(s.px(8.0)).rounded_full().bg(white(0.92)))
        })
}
