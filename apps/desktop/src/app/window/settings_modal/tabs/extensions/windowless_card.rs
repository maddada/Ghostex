//! What the Windowless web views card adds on the desktop (CDXC:CefRuntime 2026-12-17 DECISION in
//! cef/windowless_pages.rs): a Restart Now button while the saved choice waits for a restart, and
//! why pages stay windowed on a computer without graphics acceleration. The web build draws pages
//! in the browser, so it adds nothing.
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use gpui::{AnyElement, Context, SharedString};

pub(super) const WINDOWLESS_CARD_ID: &str = "windowlessWebViews";

/// The card's status line and the row under it, for the switch's saved value `saved_on`.
#[cfg(not(ghostex_web))]
pub(super) fn windowless_card_parts(
    p: &SettingsPalette,
    saved_on: bool,
    cx: &mut Context<ExtensionsTab>,
) -> (Option<SharedString>, Option<AnyElement>) {
    use super::super::super::fields::{SizedButtonSize, SizedButtonVariant, settings_sized_button};
    use super::cards::card_option_row;
    let status = (saved_on
        && crate::cef::windowed_reason() == Some(crate::cef::WindowedReason::SoftwareGraphics))
        .then(|| {
            SharedString::from(
                "Not used on this computer: it has no graphics acceleration, so web pages are drawn the older way.",
            )
        });
    let extra = (saved_on != crate::cef::windowless_saved_at_start()).then(|| {
        card_option_row(
            p,
            "Ghostex restarts to switch.",
            settings_sized_button(
                p,
                "windowless-web-views-restart",
                "Restart Now",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Xs,
                false,
                None,
                |_: &mut ExtensionsTab, _window, cx| {
                    cx.dispatch_action(&crate::RestartGhostexGpui);
                },
                cx,
            ),
        )
    });
    (status, extra)
}

#[cfg(ghostex_web)]
pub(super) fn windowless_card_parts(
    _p: &SettingsPalette,
    _saved_on: bool,
    _cx: &mut Context<ExtensionsTab>,
) -> (Option<SharedString>, Option<AnyElement>) {
    (None, None)
}
