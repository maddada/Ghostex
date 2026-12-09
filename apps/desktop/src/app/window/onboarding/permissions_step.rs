//! The Permissions step: one pick of how agents ask before acting (Ask for everything, Ask for
//! risky things, Skip permissions), with Ask for risky things picked for new users, and the
//! one-time responsibility notice when someone picks Skip permissions.
//!
//! CDXC:Onboarding 2026-12-06 DECISION:
//! User: "in the onboarding ux i want people to pick which mode to run agents in and i want to have a mode literally called skip permissinos which allows everything through but we show a notice that it's the users responsiblity to run agents in sandbox, backup their data, etc." The Permissions design page: one step with the three levels (Q708; after Sign in since the 2026-12-09 v2 flow, with each level's explanation behind its info icon), Ask for risky things already picked (Q709) so Continue takes one click, and the notice only when Skip permissions is picked; confirming it asks once for Touch ID, Windows Hello or the computer password. Supersedes the 2026-10-11 decision that put a two-way Agent approvals toggle on the Preferences step and saved it at once without a notice.
//! SEE-ALSO: packages/settings-catalog/src/permission_level.rs (the levels and what each sets), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the same pick in Settings).

use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{ModalButtonTone, bind_press, css_mix, hsla, rgba_of};
use super::{GpuiOnboardingWindow, Screen, footer_row, ui};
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

    pub(super) fn render_permissions(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let picked = self
            .permissions_step
            .picked
            .unwrap_or(PermissionLevel::AskRisky);
        let cards: Vec<AnyElement> = PermissionLevel::ALL
            .into_iter()
            .map(|level| {
                let group = SharedString::from(format!("onboarding-permission-{}", level.as_str()));
                ui::choice_card(
                    &p,
                    group.clone(),
                    group.clone(),
                    level == picked,
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.pick_permission_level(level, cx)
                    }),
                )
                .aria_label(SharedString::from(level.label()))
                .w_full()
                .h(px(64.0))
                .px(px(18.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(ui::radio_mark(&p, level == picked))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(22.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(tr_text(level.label())),
                )
                .when(level == PermissionLevel::AskRisky, |this| {
                    // The Agents Hub's `pill` shape (hairline chip, 11px medium) in the full
                    // foreground: muted text on a wash vanished on the picked card's fill.
                    this.child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(hsla(rgba_of(p.foreground, 0.28)))
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .whitespace_nowrap()
                            .child(tr_text("Recommended")),
                    )
                })
                .child(div().flex_1())
                .child(ui::info_icon(
                    &p,
                    format!("onboarding-permission-info-{}", level.as_str()),
                    group,
                    level_info(level),
                ))
                .into_any_element()
            })
            .collect();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("How should agents ask?"))
            .child(ui::subtitle(&p, "You can change this in Settings > Permissions.").mt(px(6.0)))
            .child(
                div()
                    .mt(px(28.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(cards),
            )
            .into_any_element();
        let back = ui::big_button(
            &p,
            "onboarding-permissions-back",
            "Back",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::big_button(
            &p,
            "onboarding-permissions-next",
            "Next",
            ModalButtonTone::Primary,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Done, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }

    /// The one-time responsibility notice for Skip permissions, drawn over the screen. Solid, so
    /// the screen's own text never shows through (AGENTS.md: floating pieces without artwork take
    /// their solid colour).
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
        let dialog = div()
            .id("onboarding-skip-notice")
            .group("onboarding-skip-notice")
            .w(px(500.0))
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(css_mix(p.foreground, 0.04, p.solid_surface)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .line_height(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_text("Turn on Skip permissions?")),
                    )
                    .child(ui::info_icon_shown(
                        &p,
                        "onboarding-skip-info",
                        "Still checked: delete commands go to the supervisor model first, and removing your home, system or project folder is always blocked. Still asks you: pairing a phone or computer, Easy Connect, Collab shares and private secret cards. Turning this on asks for Touch ID, Windows Hello or your password once.",
                    )),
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
            .when_some(self.permissions_step.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.destructive))
                        .child(error),
                )
            })
            .child(
                div()
                    .mt(px(10.0))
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

/// A level's info icon: what it allows, and what always asks.
fn level_info(level: PermissionLevel) -> String {
    match level {
        PermissionLevel::SkipPermissions => level.description().to_string(),
        _ => format!(
            "{} Pairing and Collab approvals always ask.",
            level.description()
        ),
    }
}
