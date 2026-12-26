//! Open, on the card or Settings page of an extension that has a page of its own, and the line that
//! says where that page is (CDXC:Extensions 2026-12-27 on gx-core `ExtensionPlace`).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _};
use gpui::{div, px};
use serde_json::{Value, json};

use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{
    SettingsPage, SizedButtonSize, SizedButtonVariant, settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::model::SettingsModalCommand;

/// An installed extension's line: the menu's Extensions lists every one that is on.
pub(crate) const INSTALLED_PLACE_LINE: &str = "Also under Extensions in the rail's ⋯ menu.";

/// The message that opens the page of extension or Settings page `owner`, and where it lives now.
pub(crate) fn extension_place(owner: &str) -> Option<(Value, &'static str)> {
    let place = ghostex_gx_core::sidebar_rail::extension_place(owner)?;
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let line = ghostex_gx_core::sidebar_rail::rail_place_line(settings.object(), place.key);
    Some((
        json!({ "type": "openExtensionPlace", "key": place.key }),
        line,
    ))
}

/// Closes Settings and sends the app `message`, which opens the page.
pub(crate) fn open_place<V: SettingsPage>(page: &V, message: Value, cx: &mut Context<V>) {
    let store = page.settings_store().clone();
    let host = store.read(cx).host();
    store.update(cx, |store, cx| store.close(cx));
    host(SettingsModalCommand::PostMessage(message), cx);
}

pub(crate) fn open_button<V: SettingsPage>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    message: Value,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_sized_button(
        p,
        id.into(),
        "Open",
        None,
        None,
        SizedButtonVariant::Outline,
        SizedButtonSize::Sm,
        false,
        None,
        move |page: &mut V, _window, cx| open_place(page, message.clone(), cx),
        cx,
    )
}

/// The line as a card's second row.
pub(crate) fn place_row(p: &SettingsPalette, line: &'static str) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr(line))
        .into_any_element()
}
