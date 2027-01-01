//! The Keys row of Settings > Devices > Remote screen and the pop-up it opens
//! (app/window/remote_screen/keys_dialog.rs).

use super::super::super::super::remote_screen::key_map;
use super::super::super::super::remote_screen::keys_dialog::{KeysDialog, KeysDialogEvent};
use super::super::super::fields::{RowSpec, reset_key, setting_row};
use super::RemoteTab;
use super::style::*;
use gpui::{AnyElement, AppContext as _, Context, IntoElement as _};

/// Keys: opens the pop-up that says what this computer's modifier keys are there.
pub(super) fn keys_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let help = if cfg!(target_os = "macos") {
        "What \u{2318}, \u{2303} and \u{2325} become on the computer you control."
    } else if cfg!(target_os = "windows") {
        "What Ctrl, Alt and the Windows key become on the computer you control."
    } else {
        "What Ctrl, Alt and Super become on the computer you control."
    };
    let change = row_button(
        t,
        "remote-screen-keys-change",
        "Change\u{2026}",
        false,
        false,
        None,
        |tab: &mut RemoteTab, window, cx| tab.open_screen_keys(window, cx),
        cx,
    );
    setting_row(
        &t.p,
        key_map::SETTING,
        RowSpec::new("Keys")
            .description(help)
            .keyed(&tab.store.read(cx).values(), key_map::SETTING),
        Some(reset_key(key_map::SETTING)),
        change,
        cx,
    )
}

/// The open pop-up, and what it said last.
pub(crate) struct ScreenKeys {
    dialog: gpui::Entity<KeysDialog>,
    _events: gpui::Subscription,
}

impl RemoteTab {
    fn open_screen_keys(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let setting = Some(self.store.read(cx).value(key_map::SETTING));
        let palette = self.store.read(cx).palette().modal;
        let dialog = cx.new(|cx| KeysDialog::new(palette, setting, None, window, cx));
        let events = cx.subscribe(&dialog, |tab: &mut Self, _, event, cx| match event {
            KeysDialogEvent::Changed(setting) => {
                let mut patch = serde_json::Map::new();
                patch.insert(key_map::SETTING.to_string(), setting.clone());
                tab.store.update(cx, |store, cx| {
                    store.apply_patch(patch, "settings:control", cx)
                });
            }
            KeysDialogEvent::Closed => {
                tab.screen_keys = None;
                cx.notify();
            }
        });
        self.screen_keys = Some(ScreenKeys {
            dialog,
            _events: events,
        });
        cx.notify();
    }
}

pub(super) fn screen_keys_dialog(
    tab: &RemoteTab,
    window: &gpui::Window,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let sheet = tab.screen_keys.as_ref()?.dialog.clone();
    Some(dialog_overlay(
        "remote-screen-keys-overlay",
        sheet.into_any_element(),
        |tab: &mut RemoteTab, _, cx| {
            tab.screen_keys = None;
            cx.notify();
        },
        window,
        cx,
    ))
}
