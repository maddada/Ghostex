//! How agents ask: one pick of how agents ask before acting (Ask for everything, Ask for risky
//! things, Skip permissions), shown as a row on Integrations & Permissions (integrations.rs), with
//! Ask for risky things picked for new users, and the one-time responsibility notice when someone
//! picks Skip permissions.
//!
//! CDXC:Onboarding 2026-12-06 DECISION:
//! User: "in the onboarding ux i want people to pick which mode to run agents in and i want to have a mode literally called skip permissinos which allows everything through but we show a notice that it's the users responsiblity to run agents in sandbox, backup their data, etc." The Permissions design page: one step with the three levels (Q708; after Sign in since the 2026-12-09 v2 flow, with each level's explanation behind its info icon), Ask for risky things already picked (Q709) so Continue takes one click, and the notice only when Skip permissions is picked; confirming it asks once for Touch ID, Windows Hello or the computer password. Supersedes the 2026-10-11 decision that put a two-way Agent approvals toggle on the Preferences step and saved it at once without a notice.
//! SEE-ALSO: packages/settings-catalog/src/permission_level.rs (the levels and what each sets), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the same pick in Settings).

use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{ModalButtonTone, bind_press, css_mix, hsla, rgba_of};
use super::{GpuiOnboardingWindow, ui};
use ghostex_settings_catalog::permission_level::PermissionLevel;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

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

    pub(super) fn pick_permission_level(&mut self, level: PermissionLevel, cx: &mut Context<Self>) {
        let already_confirmed = self.permissions_step.confirmed_at.is_some()
            || (self.settings.permission_level == PermissionLevel::SkipPermissions);
        if level == PermissionLevel::SkipPermissions && !already_confirmed {
            self.permissions_step.notice_open = true;
            self.permissions_step.error = None;
        } else {
            self.permissions_step.picked = Some(level);
            self.permissions_step.saved = false;
        }
        self.checkpoint();
        cx.notify();
    }

    /// The preview's `permissions-notice` state: the step with the notice open.
    #[allow(dead_code)]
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
                if this.closed
                    || !this.permissions_step.notice_open
                    || !this.permissions_step.asking
                {
                    return;
                }
                let state = &mut this.permissions_step;
                state.asking = false;
                match result {
                    Ok(_) => {
                        state.picked = Some(PermissionLevel::SkipPermissions);
                        state.saved = false;
                        state.confirmed_at = Some(chrono::Utc::now().to_rfc3339());
                        state.notice_open = false;
                        this.save_shown_permission_level(cx);
                        this.checkpoint();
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

    /// The arrows move the pick up and down the list (Skip permissions still opens its notice).
    pub(super) fn move_permission_pick(&mut self, down: bool, cx: &mut Context<Self>) {
        let current = self
            .permissions_step
            .picked
            .unwrap_or(PermissionLevel::AskRisky);
        let index = PermissionLevel::ALL
            .iter()
            .position(|level| *level == current)
            .unwrap_or(1);
        let next = if down {
            (index + 1).min(PermissionLevel::ALL.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        if next != index {
            self.pick_permission_level(PermissionLevel::ALL[next], cx);
        }
    }

    pub(super) fn close_skip_notice(&mut self, cx: &mut Context<Self>) {
        if self.permissions_step.asking {
            return;
        }
        self.permissions_step.notice_open = false;
        self.checkpoint();
        self.permissions_step.error = None;
        cx.notify();
    }

    /// Saves the level the step shows when it is left (by Next or Back): on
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

    /// The one-time responsibility notice for Skip permissions, drawn over the screen. Solid, so
    /// the screen's own text never shows through (AGENTS.md: floating pieces without artwork take
    /// their solid colour).
    ///
    /// CDXC:Onboarding 2026-12-30 DECISION:
    /// User (Q3886, picking Option A "inline-card" after flagging the old info tooltip as massive and covering the buttons): the Skip permissions confirmation drops the (i) tooltip and shows what is still checked in Native chats and what still asks you in an inline panel inside the dialog, matching Settings > Agent Permissions, with the unlock note kept to one line by naming only this OS's prompt.
    pub(super) fn render_skip_notice(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let asking = self.permissions_step.asking;
        let cancel = ui::big_button(
            &p,
            "onboarding-skip-cancel",
            "Cancel",
            ModalButtonTone::Neutral,
            false,
            asking,
            bind_press(cx, |this: &mut Self, _, cx| this.close_skip_notice(cx)),
        );
        let confirm = ui::big_button(
            &p,
            "onboarding-skip-confirm",
            if asking {
                "Waiting for your computer…"
            } else {
                "Use Skip permissions"
            },
            ModalButtonTone::Danger,
            asking,
            false,
            bind_press(cx, |this: &mut Self, _, cx| {
                this.confirm_skip_permissions(cx)
            }),
        );
        let detail_row = |title: &'static str, body: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(p.foreground))
                        .child(tr_text(title)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(body)),
                )
        };
        let details_panel = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .child(detail_row(
                "Still checked in Native chats",
                "Delete commands go to the supervisor model first, and removing your home, system or project folder is always blocked.",
            ))
            .child(div().h(px(1.0)).bg(hsla(p.hairline)))
            .child(detail_row(
                "Still asks you",
                "Pairing a phone or computer, Easy Connect, Collab shares, and private secret cards.",
            ));
        let dialog = div()
            .id("onboarding-skip-notice")
            .group("onboarding-skip-notice")
            .w(px(500.0))
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(css_mix(p.foreground, 0.04, p.solid_surface)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(17.0))
                    .line_height(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_text("Turn on Skip permissions?")),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(
                        "Agents will edit files and run commands without asking. Back up your data, and use a sandbox or Cloud Box for code you don't trust.",
                    )),
            )
            .child(details_panel)
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child(skip_notice_presence_hint()),
            )
            .when_some(self.permissions_step.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.destructive))
                        .child(crate::app::screenshot_mode::masked_string(error)),
                )
            })
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .justify_end()
                    .gap(px(10.0))
                    .child(cancel)
                    .child(confirm),
            );
        div()
            .id("onboarding-skip-veil")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.45)))
            .on_click(cx.listener(|this, _, _, cx| this.close_skip_notice(cx)))
            .child(dialog)
            .into_any_element()
    }
}

/// The one-line note under the Skip permissions confirmation card, naming only this computer's
/// unlock prompt so it stays on one line (Q3886).
fn skip_notice_presence_hint() -> SharedString {
    if cfg!(target_os = "windows") {
        tr_text("Turning this on asks for Windows Hello or your password once.")
    } else if cfg!(target_os = "macos") {
        tr_text("Turning this on asks for Touch ID or your password once.")
    } else {
        tr_text("Turning this on asks for your password once.")
    }
}
