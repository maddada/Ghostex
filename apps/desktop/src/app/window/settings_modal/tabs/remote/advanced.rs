//! The Advanced collapsible at the bottom of Settings > Devices (remote-advanced.tsx (deleted 2026-10-01)).
//!
//! (Since 2026-11-10 it sits behind the page's Advanced row, with the Relay picker moved in from
//! the Easy Connect card; see CDXC:RemotePairing 2026-11-10 in mod.rs.)
//!
//! CDXC:RemotePairing 2026-09-03:
//! One collapsible for the controls a regular user never needs: the ports Easy Connect serves, the raw allowed client key list (Paired devices above is its friendly face), the bare pairing address for pasting by hand, the binary, the local gxserver endpoint, and the raw sidecar status for bug reports.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, RowCardTone, RowSpec, editor_row, full_value_tooltip, row_card, settings_textarea,
    short_id, short_path, short_version, waiting_bar, with_row_card,
};
use super::RemoteTab;
use super::model::*;
use super::reach::shown_status;
use super::style::*;
use super::tailscale::copy_icon_button;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

#[derive(Default)]
pub(crate) struct AdvancedState {
    pub(super) raw_open: bool,
    keys_open: bool,
    /// The ports text while it differs from the status (`portsDraft`).
    ports_draft: Option<String>,
    ports_error: Option<String>,
    /// The key list text while it is being edited (`allowedKeysDraft`).
    keys_draft: Option<String>,
    keys_blur_subscribed: bool,
    ports_input: Option<Entity<InputState>>,
    subscriptions: Vec<Subscription>,
}

impl AdvancedState {
    /// The ports or allowed keys text is being edited and not saved yet.
    pub(super) fn has_draft(&self) -> bool {
        self.ports_draft.is_some() || self.keys_draft.is_some()
    }
}

/// `commitPorts`: parse, report a bad list, or save a changed one.
fn commit_ports(tab: &mut RemoteTab, cx: &mut Context<RemoteTab>) {
    let Some(draft) = tab.advanced.ports_draft.clone() else {
        return;
    };
    let Some(ports) = parse_easy_connect_ports_input(&draft) else {
        tab.advanced.ports_error = Some(format!(
            "Ports must be numbers between {EASY_CONNECT_MIN_PORT} and {EASY_CONNECT_MAX_PORT}, separated by commas."
        ));
        cx.notify();
        return;
    };
    tab.advanced.ports_error = None;
    tab.advanced.ports_draft = None;
    if let Some(status) = &tab.easy_connect
        && format_easy_connect_ports(&status.ports) == format_easy_connect_ports(&ports)
    {
        cx.notify();
        return;
    }
    tab.set_easy_connect_state(json!({ "kind": "setPorts", "ports": ports }), cx);
}

/// `commitAllowedClientKeys` on blur.
fn commit_allowed_keys(tab: &mut RemoteTab, cx: &mut Context<RemoteTab>) {
    let Some(draft) = tab.advanced.keys_draft.take() else {
        return;
    };
    let keys = parse_easy_connect_allowed_client_keys(&draft);
    if let Some(status) = &tab.easy_connect
        && status.allowed_client_keys.join("\n") == keys.join("\n")
    {
        cx.notify();
        return;
    }
    tab.set_easy_connect_state(
        json!({ "allowedClientKeys": keys, "kind": "setAllowedClientKeys" }),
        cx,
    );
}

fn ports_input(
    tab: &mut RemoteTab,
    value: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> Entity<InputState> {
    if let Some(input) = tab.advanced.ports_input.clone() {
        if tab.advanced.ports_draft.is_none() && input.read(cx).value().as_ref() != value {
            let value = value.to_string();
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        return input;
    }
    let placeholder = placeholder.to_string();
    let initial = value.to_string();
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(initial)
    });
    let subscription = cx.subscribe_in(
        &input,
        window,
        |tab: &mut RemoteTab, input, event: &InputEvent, _window, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                let shown = shown_status(tab)
                    .map(|status| format_easy_connect_ports(&status.ports))
                    .unwrap_or_default();
                if tab.advanced.ports_draft.is_some() || text != shown {
                    tab.advanced.ports_draft = Some(text);
                    tab.advanced.ports_error = None;
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => commit_ports(tab, cx),
            _ => {}
        },
    );
    tab.advanced.subscriptions.push(subscription);
    tab.advanced.ports_input = Some(input.clone());
    input
}

/// `.settings-remote-row-value`: the right side, 13px muted, at most 60% wide.
fn row_value(t: &RemoteTokens, mono: bool) -> gpui::Div {
    h_flex()
        .flex_shrink_0()
        .max_w(px(360.0))
        .min_w_0()
        .items_center()
        .gap(px(6.0))
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(t.muted))
        .when(mono, |this| this.font_family(MODAL_MONO_FONT))
}

/// What stands for a value that only Easy Connect's answer tells: a quiet bar until it comes, and
/// that it can't be checked when the read failed. Never "Not found" or "Turn on Easy Connect",
/// which only an answer can say.
fn not_known_yet(tab: &RemoteTab, t: &RemoteTokens, width: f32) -> AnyElement {
    if tab.request_error.is_some() {
        value_text(t, "Can’t check right now").into_any_element()
    } else {
        waiting_bar(&t.p, width, 18.57).into_any_element()
    }
}

/// The page's rows: the Relay picker, then the ports, keys, pairing address, binary, gxserver and
/// raw status. Until Easy Connect answers they show what the last opening knew, and nothing can be
/// changed.
pub(super) fn advanced_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let rpc = tab.rpc_available(cx);
    let status = tab.easy_connect.clone();
    let shown = shown_status(tab).cloned();
    let api_port = tab
        .pairing
        .as_ref()
        .and_then(|pairing| pairing.easy_connect.as_ref())
        .and_then(|code| code.port)
        .unwrap_or(GXSERVER_LOCAL_API_PORT);
    let ports_value = tab.advanced.ports_draft.clone().unwrap_or_else(|| {
        format_easy_connect_ports(
            shown
                .as_ref()
                .map(|status| status.ports.as_slice())
                .unwrap_or(&[]),
        )
    });
    let fields_disabled = !rpc || status.is_none();
    let input = ports_input(tab, &ports_value, &api_port.to_string(), window, cx);
    let mut rows = super::relay::relay_rows(tab, t, rpc, window, cx);
    let ports_row = info_row(
        t,
        "servedPorts",
        "Easy Connect served ports",
        "Comma-separated local ports exposed to paired phones.",
        if shown.is_some() {
            remote_input(
                &t.p,
                &input,
                32.0,
                12.0,
                Some(220.0),
                false,
                fields_disabled,
                window,
                cx,
            )
        } else {
            not_known_yet(tab, t, 120.0)
        },
    );
    let ports_card = tab.advanced.ports_error.clone().map(|error| {
        row_card(
            "remote-advanced-ports-error",
            RowCardTone::Error,
            "Ports aren't valid",
        )
        .body(error)
        .render(&t.p)
    });
    rows.push(with_row_card(ports_row, ports_card));
    let keys_open = tab.advanced.keys_open;
    rows.push(info_row(
        t,
        "allowedClientKeys",
        "Allowed client keys",
        "Empty lets no device in; paired phones are added by themselves and listed on Your devices. Add a computer that connects with Easy Connect here.",
        row_button(
            t,
            "remote-advanced-keys-toggle",
            if keys_open { "Hide list" } else { "Edit list" },
            false,
            // An empty box would say that no device is let in.
            fields_disabled,
            None,
            |tab: &mut RemoteTab, _window, cx| {
                tab.advanced.keys_open = !tab.advanced.keys_open;
                cx.notify();
            },
            cx,
        ),
    ));
    if keys_open {
        let keys_value = tab.advanced.keys_draft.clone().unwrap_or_else(|| {
            status
                .as_ref()
                .map(|status| status.allowed_client_keys.join("\n"))
                .unwrap_or_default()
        });
        let id = SharedString::from("remote-allowed-keys");
        let textarea = FieldStates::textarea_state(
            tab,
            &id,
            &keys_value,
            None,
            (4, 12),
            |tab: &mut RemoteTab, text, _window, _cx| {
                let shown = tab
                    .easy_connect
                    .as_ref()
                    .map(|status| status.allowed_client_keys.join("\n"))
                    .unwrap_or_default();
                if tab.advanced.keys_draft.is_some() || text != shown {
                    tab.advanced.keys_draft = Some(text);
                }
            },
            window,
            cx,
        );
        if !tab.advanced.keys_blur_subscribed {
            tab.advanced.keys_blur_subscribed = true;
            let blur = cx.subscribe(
                &textarea,
                |tab: &mut RemoteTab, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Blur) {
                        commit_allowed_keys(tab, cx);
                    }
                },
            );
            tab.advanced.subscriptions.push(blur);
        }
        rows.push(
            v_flex()
                .w_full()
                .px(px(20.0))
                .py(px(14.0))
                .gap(px(8.0))
                .child(detail(t, "One client key per line.", false))
                // CDXC:ScreenshotMode 2026-12-16 WHY: a text box shows what it holds and cannot
                // draw a masked copy while it edits, so in Broadcast mode the keys box is not shown
                // and a line says why; it comes back when Broadcast mode is off.
                .map(|this| {
                    if crate::app::screenshot_mode::screenshot_mode_on() {
                        this.child(detail(
                            t,
                            "Client keys are hidden while Broadcast mode is on.",
                            true,
                        ))
                    } else {
                        this.child(div().font_family(MODAL_MONO_FONT).child(settings_textarea(
                            &t.p,
                            &textarea,
                            64.0,
                            true,
                            fields_disabled,
                            window,
                            cx,
                        )))
                    }
                })
                .into_any_element(),
        );
    }
    let token = status.as_ref().and_then(|status| status.token.clone());
    let pairing_value = match token {
        // Shown cut to its start; the whole address is on hover and copies (long_value.rs).
        Some(token) => row_value(t, true)
            .child(full_value_tooltip(
                div()
                    .id("remote-pairing-address")
                    .max_w(px(220.0))
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(t.edge(0.72)))
                    .bg(hsla(css_fade(t.background, 0.44)))
                    .text_color(hsla(css_mix(t.foreground, 0.88, t.muted)))
                    .child(if crate::app::screenshot_mode::screenshot_mode_on() {
                        "••••••••".to_string()
                    } else {
                        short_id(&token)
                    }),
                if crate::app::screenshot_mode::screenshot_mode_on() {
                    "••••••••".to_string()
                } else {
                    token.clone()
                },
            ))
            .child(copy_icon_button(
                tab,
                t,
                "remote-copy-pairing-address".into(),
                "Copy the pairing address".to_string(),
                token,
                t.muted,
                cx,
            ))
            .into_any_element(),
        None => match &status {
            Some(status) => row_value(t, false)
                .child(if status.enabled {
                    "Not published yet"
                } else {
                    "Turn on Easy Connect"
                })
                .into_any_element(),
            None => not_known_yet(tab, t, 110.0),
        },
    };
    rows.push(info_row(
        t,
        "pairingAddress",
        "Pairing address",
        "The raw address inside the QR, for pasting into the app by hand.",
        pairing_value,
    ));
    // Its path cut to the last two folders and its version number; both whole on hover.
    let binary = shown
        .as_ref()
        .filter(|status| status.binary_found)
        .and_then(|status| {
            status.binary_path.clone().map(|path| {
                let full = match &status.binary_version {
                    Some(version) => format!("{path} ({version})"),
                    None => path.clone(),
                };
                let version = status.binary_version.as_deref().and_then(short_version);
                let short = match version {
                    Some(version) => format!("{} ({version})", short_path(&path)),
                    None => short_path(&path),
                };
                (short, full)
            })
        });
    let binary_value = match binary {
        Some((short, full)) => row_value(t, true)
            .max_w_full()
            .child(full_value_tooltip(
                div()
                    .id("remote-easy-connect-binary")
                    .child(on_screen(short)),
                on_screen(full).to_string(),
            ))
            .into_any_element(),
        None if shown.is_none() => not_known_yet(tab, t, 140.0),
        None => row_value(t, true)
            .child(ghostex_i18n::tr("Not found"))
            .into_any_element(),
    };
    rows.push(editor_row(
        &t.p,
        "binary",
        RowSpec::new("Easy Connect binary"),
        binary_value,
    ));
    rows.push(info_row(
        t,
        "gxserver",
        "gxserver",
        "Local API the app and phones talk to.",
        if status.is_none() && rpc && tab.request_error.is_none() {
            not_known_yet(tab, t, 160.0)
        } else {
            row_value(t, true)
                .max_w_full()
                .child(format!(
                    "127.0.0.1:{api_port} · {}",
                    if rpc && status.is_some() {
                        "running"
                    } else {
                        "unreachable"
                    }
                ))
                .into_any_element()
        },
    ));
    let raw_open = tab.advanced.raw_open;
    rows.push(editor_row(
        &t.p,
        "rawStatus",
        RowSpec::new("Raw Easy Connect status"),
        row_button(
            t,
            "remote-advanced-raw-toggle",
            if raw_open { "Hide JSON" } else { "Show JSON" },
            false,
            status.is_none(),
            None,
            |tab: &mut RemoteTab, _window, cx| {
                tab.advanced.raw_open = !tab.advanced.raw_open;
                cx.notify();
            },
            cx,
        ),
    ));
    if raw_open && let Some(status) = &status {
        let json = serde_json::to_string_pretty(&status.raw).unwrap_or_default();
        rows.push(
            div()
                .id("remote-advanced-raw-status")
                .w_full()
                .max_h(px(260.0))
                .overflow_y_scroll()
                .px(px(20.0))
                .py(px(14.0))
                .font_family(MODAL_MONO_FONT)
                .text_size(px(13.0))
                .line_height(px(18.57))
                .text_color(hsla(css_mix(t.foreground, 0.88, t.muted)))
                .children(json.lines().map(|line| {
                    div().whitespace_nowrap().child(if line.is_empty() {
                        " ".to_string()
                    } else {
                        on_screen(line.to_string()).to_string()
                    })
                }))
                .into_any_element(),
        );
    }
    rows
}
