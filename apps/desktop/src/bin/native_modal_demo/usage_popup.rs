//! Preview of an account usage pop-up, drawn from the app's own files (app/window/account_usage/
//! and app/window/resources_style.rs): Claude account SP, signed out on M7-Desktop and macbook 14,
//! signed in on this computer, with m7-old marked Not used. `GHOSTEX_NATIVE_MODAL_DEMO_STATE`:
//! `signed-out` (the default: m7-old is Not used, so the pop-up says nothing about it; click the
//! Computers bar to open its menu), `signed-in` (every computer signed in: the bar is quiet), `hub`
//! (new Claude sessions start on a CLIProxyAPI hub, so there is no Computers bar) or `codex` (a
//! Codex account signed out on one other computer) or `resets` (every computer signed in, the
//! week used up, and a Fable-only reset beside an all-usage one, GitHub #1656: click "2 available"
//! for the list), `one-year` or `one-year-old` (this computer runs on a one-year token and another
//! one read the usage, now or 3 hours ago). Clicks print what the app would run.
use gpui::{AppContext as _, Entity};
use serde_json::{Value, json};

#[path = "../../app/window/account_usage/mod.rs"]
pub(crate) mod account_usage;
#[path = "../../app/window/resources_style.rs"]
#[allow(dead_code)]
mod resources_style;
pub(crate) use crate::native_modal_kit;

/// What `crate::*` gives the pop-up's files in the app.
pub(crate) mod prelude {
    pub(crate) use crate::app::helpers::{
        chrome_color, chrome_ink, chrome_uses_light_appearance, titlebar_popup_menu_border_color,
        titlebar_svg_icon,
    };
    pub(crate) use gpui::prelude::FluentBuilder;
    pub(crate) use gpui::{
        AnyElement, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
        ScrollHandle, StatefulInteractiveElement, Window, div, rgb,
    };
    pub(crate) use gpui_component::{h_flex, v_flex};

    pub(crate) const TITLEBAR_POPUP_READING_HEADER_HEIGHT: f32 = 34.0;
    pub(crate) const TITLEBAR_POPUP_READING_HEADER_BUTTON_TEXT_SIZE: f32 = 12.0;
    pub(crate) const TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE: f32 = 16.0;
    pub(crate) const TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH: f32 = 5.0;

    pub(crate) fn window_glass_active() -> bool {
        false
    }

    /// The sidebar's flat base (helpers/titlebar/chrome_colors.rs) in the preview's dark theme.
    pub(crate) fn titlebar_background() -> gpui::Rgba {
        chrome_color(0x161618, 0xf3f3f4)
    }

    pub(crate) fn popup_window_panel_surface(base: gpui::Rgba) -> gpui::Rgba {
        base
    }

    pub(crate) fn gpui_open_external_http_url(url: &str) -> Result<(), String> {
        eprintln!("open {url}");
        Ok(())
    }

    /// app/model/titlebar_mode.rs's id: the preview has one pop-up.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) struct ExtensionId(pub(crate) &'static str);

    impl ExtensionId {
        pub(crate) fn as_str(self) -> &'static str {
            self.0
        }
    }

    thread_local! {
        pub(crate) static WINDOW: std::cell::RefCell<Option<gpui::AnyWindowHandle>> =
            const { std::cell::RefCell::new(None) };
    }

    /// The main window the pop-up asks for its size, sign-ins and the "Not used" flag.
    pub(crate) struct GhostexGpuiApp;

    impl GhostexGpuiApp {
        /// The app fits the pop-up's window to its measured content; so does the preview.
        pub(crate) fn fit_account_usage_popup(
            &mut self,
            _id: ExtensionId,
            height: f32,
            cx: &mut gpui::Context<Self>,
        ) {
            let Some(handle) = WINDOW.with(|window| *window.borrow()) else {
                return;
            };
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| {
                    window.resize(gpui::size(gpui::px(400.0), gpui::px(height)))
                });
            });
        }

        pub(crate) fn reveal_account_usage_popup(
            &mut self,
            _id: ExtensionId,
            _cx: &mut gpui::Context<Self>,
        ) {
        }

        pub(crate) fn open_accounts_from_usage_popup(
            &mut self,
            _id: ExtensionId,
            account: Option<String>,
            machine: Option<String>,
            _cx: &mut gpui::Context<Self>,
        ) {
            eprintln!("sign in {account:?} on {machine:?}");
        }

        pub(crate) fn open_account_from_usage_popup(
            &mut self,
            _id: ExtensionId,
            account: String,
            machine: Option<String>,
            _cx: &mut gpui::Context<Self>,
        ) {
            eprintln!("open {account} on {machine:?} in Settings");
        }

        pub(crate) fn refresh_account_usage_now(
            &mut self,
            _key: &str,
            _cx: &mut gpui::Context<Self>,
            _done: impl FnOnce(Result<(), String>, &mut gpui::AsyncApp) + 'static,
        ) {
        }

        pub(crate) fn update_ghostex_from_usage_popup(
            &mut self,
            _id: ExtensionId,
            machine: &str,
            _cx: &mut gpui::Context<Self>,
        ) {
            eprintln!("update Ghostex on {machine}");
        }

        pub(crate) fn redeem_account_reset(
            &mut self,
            _key: &str,
            _credit: String,
            _request: String,
            _panel: gpui::WeakEntity<super::account_usage::AccountUsagePanel>,
            _cx: &mut gpui::Context<Self>,
        ) {
        }
    }
}

/// notification_feed/mod.rs's ISO reader, for "Updated 45s ago".
pub(crate) mod notification_feed {
    pub(crate) fn parse_iso_epoch_secs(text: &str) -> Option<i64> {
        chrono::DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|time| time.timestamp())
    }
}

fn computer(machine: &str, name: &str, state: &str) -> Value {
    json!({"machine": machine, "name": name, "here": machine == "local", "shown": machine == "local", "state": state})
}

fn account(state: &str) -> Value {
    let base = state.strip_suffix("-in-window").unwrap_or(state);
    let updated = chrono::Utc::now() - chrono::Duration::seconds(45);
    let codex = base == "codex";
    let antigravity = base == "antigravity";
    let computers = if codex {
        vec![
            computer("local", "m7-arch", "signedIn"),
            computer("remote-2", "macbook 14", "signedOut"),
        ]
    } else if base == "signed-in" || antigravity {
        vec![
            computer("local", "m7-arch", "signedIn"),
            computer("remote-1", "M7-Desktop", "signedIn"),
            computer("remote-2", "macbook 14", "signedIn"),
            computer("remote-4", "Mac Studio", "signedIn"),
        ]
    } else {
        vec![
            computer("local", "m7-arch", "signedIn"),
            computer(
                "remote-1",
                "M7-Desktop",
                if base.starts_with("resets") {
                    "signedIn"
                } else {
                    "signedOut"
                },
            ),
            computer(
                "remote-2",
                "macbook 14",
                if base.starts_with("resets") {
                    "signedIn"
                } else {
                    "signedOut"
                },
            ),
            computer("remote-3", "m7-old", "ignored"),
        ]
    };
    if antigravity {
        return json!({
            "id": "antigravity-local",
            "provider": "antigravity",
            "indicator": "AG", "name": "Antigravity", "displayName": "Antigravity", "status": "ready",
            "registered": true, "titlebarMachine": "local", "titlebarKey": "account-ag",
            "usageUpdatedAt": updated.to_rfc3339(),
            "plan": "Google AI Ultra",
            "usage": [
                {"id": "fiveHour", "model": "Claude/GPT", "usedPercent": 24, "limitWindowSeconds": 18000, "resetsAt": (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339()},
                {"id": "sevenDay", "model": "Gemini", "usedPercent": 12, "limitWindowSeconds": 604800, "resetsAt": (chrono::Utc::now() + chrono::Duration::hours(72)).to_rfc3339()},
            ],
            "signInComputers": computers,
        });
    }
    json!({
        "id": if codex { "codex-sp" } else { "claude-sp" },
        "provider": if codex { "codex" } else { "claude" },
        "indicator": "SP", "name": "SP", "displayName": "SP", "status": "ready",
        "registered": true, "titlebarMachine": "local", "titlebarKey": "account-sp",
        "usageUpdatedAt": updated.to_rfc3339(),
        "resetCredits": 2,
        "usage": [
            {"id": "fiveHour", "usedPercent": 0, "limitWindowSeconds": 18000},
            {"id": "sevenDay", "usedPercent": 0, "limitWindowSeconds": 604800, "resetsAt": (chrono::Utc::now() + chrono::Duration::hours(134)).to_rfc3339()},
            {"id": "sevenDayFable", "model": "Fable", "usedPercent": 0, "resetsAt": (chrono::Utc::now() + chrono::Duration::hours(134)).to_rfc3339()},
            {"id": "spend", "usedPercent": null},
        ],
        "usageHistory": {"status": "complete", "hasData": true, "days": []},
        // `usage_popup_account` sends no computers for an agent that starts on a hub.
        "signInComputers": if base == "hub" { vec![] } else { computers },
    })
}

struct InWindowHost {
    panel: Entity<account_usage::AccountUsagePanel>,
}

impl gpui::Render for InWindowHost {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _, deferred, div};
        let piece = div()
            .id("ghostex-titlebar-popup-in-window")
            .absolute()
            .inset_0()
            .occlude()
            .bg(prelude::titlebar_background())
            .child(div().absolute().inset_0().child(self.panel.clone()));
        div()
            .size_full()
            .child(crate::menu_press::watch_presses())
            .child(
                deferred(piece)
                    .with_priority(crate::app::titlebar::in_window_popup::IN_WINDOW_POPUP_PRIORITY),
            )
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut gpui::App) {
    let state = if demo.state.is_empty() {
        "signed-out".to_string()
    } else {
        demo.state.clone()
    };
    let in_window = state.ends_with("-in-window");
    let mut account = account(&state);
    let resets = state.starts_with("resets");
    if resets {
        let at =
            |days: i64| (chrono::Utc::now() + chrono::Duration::hours(days * 24 + 4)).to_rfc3339();
        account["usage"][1]["usedPercent"] = json!(100);
        account["resetCreditDetails"] = json!([
            {"id": "grant_fable", "expiresAt": at(2), "clears": ["seven_day_overage_included"], "scope": "Fable"},
            {"id": "grant_all", "expiresAt": at(5), "clears": ["five_hour", "seven_day", "seven_day_overage_included"]},
        ]);
        // Two that only reset Fable, which has room.
        if state.starts_with("resets-fable") {
            account["resetCreditDetails"][1] = account["resetCreditDetails"][0].clone();
        }
    }
    if state.starts_with("one-year") {
        let old = state == "one-year-old";
        let read_at = chrono::Utc::now() - chrono::Duration::minutes(if old { 180 } else { 2 });
        account["longToken"] = json!({ "endsAt": null, "endsSoon": false, "from": null });
        account["readingFrom"] = json!("MacBook Pro 16");
        account["usageUpdatedAt"] = json!(read_at.to_rfc3339());
        account["usageStale"] = json!(old);
        for (window, used) in [42, 61, 12].into_iter().enumerate() {
            account["usage"][window]["usedPercent"] = json!(used);
        }
        account["signInComputers"] = json!([]);
        account["resetCredits"] = Value::Null;
    }
    let height = account_usage::estimated_height(&account);
    let window = if in_window {
        super::open_modal_window(
            400.0,
            height,
            move |_window, cx| -> Entity<InWindowHost> {
                let app = cx.new(|_| prelude::GhostexGpuiApp);
                std::mem::forget(app.clone());
                let panel = cx.new(|cx| {
                    account_usage::AccountUsagePanel::new(
                        app.downgrade(),
                        prelude::ExtensionId("account-sp"),
                        account,
                        std::time::Duration::ZERO,
                        cx,
                    )
                });
                cx.new(|_| InWindowHost { panel })
            },
            cx,
        )
        .0
    } else {
        super::open_modal_window(
            400.0,
            height,
            move |_window, cx| -> Entity<account_usage::AccountUsagePanel> {
                let app = cx.new(|_| prelude::GhostexGpuiApp);
                // The pop-up holds the app weakly: keep it alive so its buttons reach the stub.
                std::mem::forget(app.clone());
                cx.new(|cx| {
                    account_usage::AccountUsagePanel::new(
                        app.downgrade(),
                        prelude::ExtensionId("account-sp"),
                        account,
                        std::time::Duration::ZERO,
                        cx,
                    )
                })
            },
            cx,
        )
        .0
    };
    prelude::WINDOW.with(|slot| *slot.borrow_mut() = Some(window.into()));
}
