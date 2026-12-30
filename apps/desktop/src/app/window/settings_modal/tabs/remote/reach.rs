//! Settings > Devices > Ways to connect: Easy Connect with its switches, Tailscale, this computer's
//! SSH sign-in, and the Power User Flags. Who gets in is the list on Your devices.
//!
//! CDXC:RemotePairing 2026-11-08 DECISION:
//! User (GitHub #495 security decision): an empty Easy Connect allow-list means closed, replacing the 2026-10-25 on/off switch (its "off" emptied the list, which let in anyone with the code). "Only paired devices can connect" is always so: since 2026-11-10 the switch's line says it ("Only the devices in the list below get in") instead of a box of its own. Every paired phone's key goes on the list when its pairing is approved; phones paired before 11.0.1 must pair again (the Pair again line above). New phones still get in while the Connect a phone window shows its code (CDXC:RemotePairing in server/src/tailcat/supervisor.rs).
use super::super::super::super::easy_fallback::{EASY_FALLBACK, EASY_FALLBACK_INFO};
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    RowSpec, card_inset, editor_switch_row, push_power_user_flags, settings_icon, skeleton,
    switch_control,
};
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::model::TailcatStatus;
use super::style::*;
use super::your_devices::{Answer, EasyFallback};
use super::{CURRENT_MACHINE_SSH, RemoteTab, search_page_sections};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The card's line under its title: whether Easy Connect is on, and what that means.
fn reach_line(tab: &RemoteTab) -> &'static str {
    let Some(status) = shown_status(tab) else {
        // Only its size counts then.
        return WORKS_FROM_ANYWHERE;
    };
    if status.installing || tab.install_pending {
        "Installing the Easy Connect helper…"
    } else if !status.binary_found {
        "The Easy Connect helper isn't installed yet."
    } else if status.enabled {
        WORKS_FROM_ANYWHERE
    } else {
        "Phones on Tailscale or your own network can still connect."
    }
}

const WORKS_FROM_ANYWHERE: &str =
    "Works from anywhere, with nothing to set up. Only the devices on your list get in.";
/// What only some computers have on this page, for its skeletons (`SettingsStore::skeleton_rows`):
/// the helper isn't installed, and several computers fall back to Easy Connect.
pub(super) const NO_HELPER: &str = "ways to connect/no helper";
pub(super) const FALLS_BACK: &str = "ways to connect/falls back";

const ICON_HELPER: &str = "modals/settings/plug-connected.svg";

/*
CDXC:RemotePairing 2026-11-11 DECISION:
GitHub #559: with the helper missing, this card said "Part of Easy Connect is missing on this computer. Reinstall Ghostex to get it back." and its switch was greyed out, and a reinstall can't bring the helper back (the Mac app doesn't carry it). The card now says the helper isn't installed yet, with Install, the install's step while it runs, a plain error with Try again when it fails, and what works meanwhile. Easy Connect starts by itself once the helper is in when it is turned on.
*/
/// The Easy Connect helper isn't installed: what it is and Install; while it installs, its step;
/// after a failed install, why and Try again. `None` once the helper is in. While that isn't known
/// it is a skeleton where the helper was missing the last time.
fn helper_missing_block(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let Some(status) = shown_status(tab) else {
        let missing = tab.store.read(cx).skeleton_rows(NO_HELPER, 0) > 0;
        return missing.then(|| {
            let block = helper_missing(tab, t, rpc, &TailcatStatus::default(), cx);
            skeleton(&t.p, block).into_any_element()
        });
    };
    (!status.binary_found).then(|| helper_missing(tab, t, rpc, status, cx))
}

fn helper_missing(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    status: &TailcatStatus,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let installing = status.installing || tab.install_pending;
    if installing {
        let step = status
            .install_progress
            .clone()
            .unwrap_or_else(|| "Starting…".to_string());
        let step = ghostex_i18n::tr_sent(&step);
        return v_flex()
            .w_full()
            .gap(px(4.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .child(spinner("remote-helper-install-spinner", 14.0, t.muted, 900))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .line_height(px(18.57))
                            .text_color(hsla(t.foreground))
                            .child(step),
                    ),
            )
            .child(detail(
                t,
                "This takes a few minutes and keeps going if you close Settings.",
                true,
            ))
            .into_any_element();
    }
    let failure = tab
        .install_request_error
        .clone()
        .or_else(|| status.install_error.clone());
    let failed = failure.is_some();
    let message = if failed {
        "The Easy Connect helper didn't install."
    } else {
        "The Easy Connect helper isn't installed yet. Phones reach this computer through it from anywhere; Ghostex builds it here once, in a few minutes."
    };
    v_flex()
        .w_full()
        .gap(px(6.0))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(8.0))
                .child(settings_icon(
                    if failed { ICON_ALERT } else { ICON_HELPER },
                    14.0,
                    if failed { t.failed } else { t.foreground },
                ))
                .child(div().flex_1().min_w_0().child(detail(t, message, true)))
                .child(compact_button(
                    &t.p,
                    "remote-helper-install",
                    if failed { "Try again" } else { "Install" },
                    None,
                    Look::Filled,
                    28.0,
                    14.0,
                    None,
                    tab.waits_for_easy_connect(cx).or(!rpc),
                    None,
                    |tab: &mut RemoteTab, _window, cx| tab.install_easy_connect_helper(cx),
                    cx,
                )),
        )
        .children(failure.map(|message| error_line(t, message)))
        .child(detail(
            t,
            "Meanwhile, phones on Tailscale or on your own network can still connect.",
            true,
        ))
        .into_any_element()
}

/// SSH access is off: a warning line with Turn on, since phones and computers sign in over SSH.
pub(super) fn ssh_off_line(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    if tab.access.as_ref()?.ssh.enabled {
        return None;
    }
    let enabling = tab.enabling_ssh;
    let failed = tab
        .ssh_attempt
        .as_ref()
        .and_then(|attempt| attempt.message.as_deref().map(ghostex_i18n::tr_sent));
    let run_in_terminal = tab
        .ssh_attempt
        .as_ref()
        .and_then(|attempt| attempt.run_in_terminal.clone())
        .filter(|_| !enabling)
        .map(|command_id| {
            compact_button(
                &t.p,
                "remote-reach-ssh-run-in-terminal",
                "Run in terminal",
                None,
                Look::Filled,
                28.0,
                14.0,
                None,
                false,
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    tab.open_ssh_command_terminal(command_id.clone(), cx)
                },
                cx,
            )
        });
    Some(
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .child(settings_icon(ICON_ALERT, 14.0, t.warn))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(detail(
                                t,
                                "SSH access is off, so your phone and other computers can't sign in to this machine.",
                                true,
                            )),
                    )
                    .child(compact_button(
                        &t.p,
                        "remote-reach-ssh-on",
                        if enabling { "Turning on…" } else { "Turn on" },
                        enabling.then(|| spinner("remote-reach-ssh-spinner", 14.0, t.muted, 900)),
                        Look::Filled,
                        28.0,
                        14.0,
                        None,
                        tab.waits_for(Answer::Access, cx).or(!rpc || enabling),
                        None,
                        |tab: &mut RemoteTab, _window, cx| tab.enable_ssh_access(cx),
                        cx,
                    ))
                    .children(run_in_terminal),
            )
            .children(failed.map(|message| error_line(t, message)))
            .into_any_element(),
    )
}

/// Easy Connect as it answered, or as the last opening knew it until then.
pub(super) fn shown_status(tab: &RemoteTab) -> Option<&TailcatStatus> {
    tab.easy_connect.as_ref().or(tab.easy_before.as_ref())
}

/// The page's groups. A search keeps the ones it finds.
pub(super) fn ways_to_connect(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    blocks: &mut Vec<PageBlock>,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) {
    let rpc = tab.rpc_available(cx);
    if !rpc {
        blocks.push(PageBlock::section("easyConnect", super::no_server_line(t)));
        return;
    }
    let found = search_page_sections(tab.store.read(cx));
    let shows = |section: &str| found.as_ref().is_none_or(|found| found.contains(&section));
    if shows("easyConnect") {
        let rows = easy_connect_rows(tab, t, rpc, cx);
        let section = devices_section(t, "", None, None, rows);
        blocks.extend(section.map(|section| PageBlock::section("easyConnect", section)));
    }
    if shows("tailscale") {
        let sections = super::tailscale::tailscale_sections(tab, t, cx);
        blocks.extend(
            sections
                .into_iter()
                .map(|section| PageBlock::section("tailscale", section)),
        );
    }
    if found.is_none() || super::ssh_row_found(tab.store.read(cx)) {
        let row = super::current_machine::ssh_row(tab, t, window, cx);
        let section = devices_section(t, "With a password or key", None, None, vec![row]);
        blocks.extend(section.map(|section| PageBlock::section(CURRENT_MACHINE_SSH, section)));
    }
    if shows("remoteAdvanced") {
        let rows = super::advanced::advanced_rows(tab, t, window, cx);
        let flags: Vec<PageBlock> = devices_section(t, "", None, None, rows)
            .map(|section| PageBlock::section("remoteAdvanced", section))
            .into_iter()
            .collect();
        if found.is_some() {
            blocks.extend(flags);
        } else {
            let store = tab.store.clone();
            let page = SettingsTabId::DevicesPairing;
            push_power_user_flags(&store, &t.p, page, blocks, flags, cx);
        }
    }
}

/// Easy Connect's switch with what is wrong with it, then whether the computers fall back to it.
fn easy_connect_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let status = shown_status(tab).cloned();
    let is_on = status.as_ref().is_some_and(|status| status.enabled);
    let binary_found = status.as_ref().is_some_and(|status| status.binary_found);
    let switch = switch_control(
        &t.p,
        "remote-easy-connect-switch",
        "Easy Connect",
        is_on,
        // A switch left on without the helper can still be turned off.
        tab.waits_for_easy_connect(cx)
            .or(!rpc || (!binary_found && !is_on)),
        None,
        |tab: &mut RemoteTab, checked, _window, cx| {
            tab.set_easy_connect_state(json!({ "enabled": checked, "kind": "setEnabled" }), cx);
        },
        cx,
    );
    let spec = RowSpec::new("Easy Connect");
    let spec = match status {
        Some(_) => spec.hint(reach_line(tab)),
        None => spec.hint_coming(reach_line(tab)).coming(true),
    };
    let mut rows = vec![editor_switch_row(&t.p, "easyConnectEnabled", spec, switch)];
    rows.extend(helper_missing_block(tab, t, rpc, cx).map(card_inset));
    // Without the helper, the block above says what is wrong and what to do.
    let error = status
        .filter(|status| status.binary_found)
        .and_then(|status| status.last_error);
    rows.extend(error.map(|error| card_inset(error_line(t, error))));
    rows.extend(fallback_row(tab, t, cx));
    rows
}

/// "Fall back to Easy Connect" for all of the user's computers; none while there is one. Until the
/// app has read which computers belong together, the saved ones count.
fn fallback_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let coming = tab.from_app.waits;
    let fallback = if coming {
        let saved = usize::from(!tab.remote_machines(cx).is_empty());
        let several = tab.store.read(cx).skeleton_rows(FALLS_BACK, saved) > 0;
        several.then(|| EasyFallback {
            on: false,
            locked: true,
            error: String::new(),
        })
    } else {
        tab.from_app.fallback.clone()
    }?;
    let set = tab.from_app.set_fallback.clone();
    let switch = switch_control(
        &t.p,
        "remote-easy-fallback-switch",
        EASY_FALLBACK,
        fallback.on,
        fallback.locked || set.is_none(),
        None,
        move |_: &mut RemoteTab, checked, _window, cx| {
            if let Some(set) = &set {
                set(checked, cx);
            }
        },
        cx,
    );
    let hint = if fallback.on {
        "Your computers then reach each other through Easy Connect."
    } else {
        "While this is off, your computers need Tailscale to reach each other."
    };
    let spec = RowSpec::new(EASY_FALLBACK).description(EASY_FALLBACK_INFO);
    let spec = if coming {
        spec.hint_coming(hint).coming(true)
    } else {
        spec.hint(hint)
    };
    let row = editor_switch_row(&t.p, "easyConnectFallback", spec, switch);
    if fallback.error.is_empty() {
        return Some(row);
    }
    Some(
        v_flex()
            .w_full()
            .child(row)
            .child(card_inset(error_line(t, fallback.error)))
            .into_any_element(),
    )
}
