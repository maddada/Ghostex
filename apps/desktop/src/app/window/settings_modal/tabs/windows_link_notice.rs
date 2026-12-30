//! The Windows Developer Mode notice at the top of Settings > Agents and Settings > Integrations,
//! shown only while the machine those pages install onto runs Windows (the picked remote machine,
//! or this computer when Ghostex runs on Windows) and its gxserver has answered without saying it
//! can already create symbolic links (`can_create_symlinks`). Its X hides it for good for that
//! machine, on both pages (`windowsLinkNoticeHiddenMachines` in `settingsModalNavigation`,
//! SettingsStore, keyed by `machine_key`).
//!
//! CDXC:RemoteMachines 2026-12-01 DECISION:
//! User, asked what the notice's X should do (Q233): "Hide it completely on that computer". The X hides the notice and leaves no icon behind, remembered per machine (this computer, or the picked remote machine) across restarts and for both pages, while other Windows machines still show theirs. Supersedes the 2026-10-27 decision's "can be collapsed to an icon" (one fold shared by every machine; an old saved `windowsLinkNoticeCollapsed` hides nothing). The notice itself comes from the user's 2026-10-27 request "please add a notice about this for windows ... on the integrations/agents page (when the machine we're installing integrations on is windows)", after a Windows tester's hooks stopped linking to their agents until they turned on Developer Mode: without it Windows lets only administrators create symbolic links, and Ghostex links hooks and skills into each agent with them (packages/agent-sync/src/fsx.rs, server/src/agent_skills.rs). This computer's notice also opens `ms-settings:developers`; a remote machine's can only say where the switch is. Since the user's "Fall back to a junction, restore on failure" (Q614, CDXC:AgentSync 2026-10-27 in fsx.rs) links work without it too, so the notice recommends Developer Mode instead of saying links fail, and since #976 it hides by itself when that machine's gxserver says it can already create symbolic links.
use super::super::super::native_modal_kit::*;
use super::super::fields::{ButtonVariant, settings_button, settings_icon, settings_icon_button};
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, post_store_message};
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, div, px, rgb,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

const ICON_ALERT: &str = "modals/settings/alert-triangle.svg";
const ICON_HIDE: &str = "modals/settings/x.svg";
const AMBER_500: u32 = 0xf59e0b;
const AMBER_TEXT_DARK: u32 = 0xfbbf24;
const AMBER_TEXT_LIGHT: u32 = 0x92400e;

/// The notice's two lines: a title, then why and where the switch is. `remote_name` names a remote
/// Windows machine; `None` is this computer.
pub(crate) fn notice_lines(remote_name: Option<&str>) -> (String, String) {
    let title = match remote_name {
        Some(name) => ghostex_i18n::tr_args(
            "Windows Developer Mode is recommended on {name}",
            &[("name", &name)],
        ),
        None => "Windows Developer Mode is recommended".to_string(),
    };
    let place = if remote_name.is_some() { "there " } else { "" };
    (
        title,
        ghostex_i18n::tr(if remote_name.is_some() { "Without it Windows blocks symbolic links, so Ghostex links hooks and skills with junctions and file copies instead. Turn it on there in Windows Settings > System > For developers > Developer Mode." } else { "Without it Windows blocks symbolic links, so Ghostex links hooks and skills with junctions and file copies instead. Turn it on in Windows Settings > System > For developers > Developer Mode." }).to_string(),
    )
}

/// Whether a gxserver's `platform` (`windows`, `macos`, `linux`) is Windows.
pub(crate) fn is_windows(platform: Option<&str>) -> bool {
    platform.is_some_and(|platform| platform.eq_ignore_ascii_case("windows"))
}

/// Whether a gxserver answer says that machine can already create symbolic links (Developer Mode
/// on, or gxserver running as administrator; `canCreateSymlinks`, server/src/platform/symlinks.rs),
/// so the notice has nothing to recommend. An older gxserver leaves the field out and keeps it.
pub(crate) fn can_create_symlinks(answer: &serde_json::Value) -> bool {
    answer
        .get("canCreateSymlinks")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

/// The key a machine's hidden notice is remembered under: the picked remote machine's id, or the
/// machine picker's value for this computer.
pub(crate) fn machine_key(machine_id: Option<&str>) -> &str {
    machine_id.unwrap_or(super::machine_picker::THIS_COMPUTER)
}

/// The X's words: what it hides, and where.
fn hide_label(remote_name: Option<&str>) -> String {
    match remote_name {
        Some(name) => ghostex_i18n::tr_args("Hide on {name}", &[("name", &name)]),
        None => "Hide on this computer".to_string(),
    }
}

/// The notice for `machine_id` (`None`: this computer), or `None` once its X hid it there. Callers
/// show it only for a Windows machine.
pub(crate) fn render_windows_link_notice<V: 'static>(
    p: &SettingsPalette,
    store: &Entity<SettingsStore>,
    machine_id: Option<&str>,
    remote_name: Option<&str>,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let key = machine_key(machine_id).to_string();
    if store.read(cx).windows_link_notice_hidden(&key) {
        return None;
    }
    let amber = rgb(AMBER_500);
    let amber_text = rgb(if p.light {
        AMBER_TEXT_LIGHT
    } else {
        AMBER_TEXT_DARK
    });
    let (title, body) = notice_lines(remote_name);
    let hide_store = store.clone();
    let hide = move |_: &mut V, _: &mut gpui::Window, cx: &mut Context<V>| {
        hide_store.update(cx, |store, cx| store.hide_windows_link_notice(&key, cx));
    };
    let mut actions = h_flex().flex_shrink_0().items_center().gap(px(6.0));
    // Only Ghostex on this Windows computer can open its Settings app.
    if remote_name.is_none() && cfg!(target_os = "windows") {
        let open_store = store.clone();
        actions = actions.child(settings_button(
            p,
            "windows-link-notice-settings",
            "Open Windows settings",
            None,
            ButtonVariant::Outline,
            false,
            None,
            move |_: &mut V, _window, cx| {
                post_store_message(
                    &open_store,
                    json!({ "type": "openWindowsDeveloperSettings" }),
                    cx,
                );
            },
            cx,
        ));
    }
    actions = actions.child(settings_icon_button(
        p,
        "windows-link-notice-hide",
        ICON_HIDE,
        14.0,
        28.0,
        ButtonVariant::Ghost,
        Some(hide_label(remote_name).into()),
        false,
        hide,
        cx,
    ));
    let notice = h_flex()
        .id("windows-link-notice")
        .w_full()
        .items_start()
        .gap(px(10.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(css_fade(amber, 0.4)))
        .bg(hsla(css_fade(amber, 0.08)))
        .child(
            div()
                .mt(px(2.0))
                .flex_shrink_0()
                .child(settings_icon(ICON_ALERT, 16.0, amber_text)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(title),
                )
                .child(div().text_color(hsla(p.muted)).child(body)),
        )
        .child(actions)
        .into_any_element();
    Some(notice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_says_why_and_where_the_switch_is() {
        let (title, body) = notice_lines(None);
        assert_eq!(title, "Windows Developer Mode is recommended");
        assert_eq!(
            body,
            "Without it Windows blocks symbolic links, so Ghostex links hooks and skills with junctions and file copies instead. Turn it on in Windows Settings > System > For developers > Developer Mode."
        );
        let (title, body) = notice_lines(Some("Windows"));
        assert_eq!(title, "Windows Developer Mode is recommended on Windows");
        assert!(body.contains("Turn it on there in Windows Settings > System > For developers"));
        // The X hides it for the machine it is about.
        assert_eq!(hide_label(None), "Hide on this computer");
        assert_eq!(hide_label(Some("Windows")), "Hide on Windows");
        assert_eq!(machine_key(None), "this-computer");
        assert_eq!(machine_key(Some("remote-1")), "remote-1");
    }

    #[test]
    fn only_a_windows_platform_shows_it() {
        assert!(is_windows(Some("windows")));
        assert!(!is_windows(Some("macos")));
        assert!(!is_windows(Some("linux")));
        assert!(!is_windows(None));
        // A machine that can already make symbolic links (Developer Mode on) hides it; an older
        // gxserver that does not say keeps it.
        assert!(can_create_symlinks(&json!({ "canCreateSymlinks": true })));
        assert!(!can_create_symlinks(&json!({ "canCreateSymlinks": false })));
        assert!(!can_create_symlinks(&json!({ "platform": "windows" })));
    }
}
