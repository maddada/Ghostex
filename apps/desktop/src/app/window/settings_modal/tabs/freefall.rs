//! Settings › Freefall, the Freefall built-in extension's own page: whether Freefall is installed
//! (with Install, `/api/installFreefall`), how it starts, its models and how it acts (catalog rows,
//! packages/settings-catalog/src/pages/freefall.rs), and the API keys its models use. A key is
//! pasted, sent once to gxserver (OpenAI's through `/api/setVoiceAgentKey`, since the Voice agent
//! uses the same key; the others through `/api/setFreefallKey`) and never shown again; the page
//! only learns whether each one is saved (`/api/readFreefall`).
//!
//! CDXC:Freefall 2026-12-15 DECISION: User: "i want it to have settings page under extensions for configuring stuff like which model etc". Keys go through gxserver's sealed key store, never into settings. Freefall is by Walid Boulanouar and contributors, MIT license; the Install row says so.
//! SEE-ALSO: server/src/freefall/http.rs, server/src/freefall/keys.rs, app/freefall/mod.rs.
use super::super::super::native_modal_kit::*;
use super::super::catalog::{SettingOption, settings_catalog};
use super::super::fields::{
    ButtonVariant, FieldStates, RowCardTone, RowSpec, SettingsPage, reset_key, row_card,
    select_field, setting_row, settings_button, settings_section, settings_text_input, text_field,
    toggle_field, with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, store_gxserver_rpc};
use ghostex_gx_protocol::freefall::FreefallCuaDriver;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, Global, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

/// The params of Freefall's routes: on Windows the desktop says so, because a gxserver running in
/// WSL is a Linux build (the same rule as `crate::app::freefall::client_params`, which the web
/// build has not).
fn client_params() -> Value {
    if cfg!(all(windows, not(ghostex_web))) {
        json!({ "client": "windows" })
    } else {
        json!({})
    }
}

const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Saving an OpenAI key checks it with OpenAI first, after 1Password unlocks for a reference.
const SAVE_TIMEOUT: Duration = Duration::from_secs(90);
/// How often an install in progress is read again.
const INSTALL_POLL: Duration = Duration::from_millis(1500);
/// gxserver asks the Cua driver for its version and the newest one, which can wait on the network.
const CUA_DRIVER_CHECK_TIMEOUT: Duration = Duration::from_secs(45);
const CUA_DRIVER_ICON: &str = "titlebar/download.svg";

const SECTION: &str = "freefall";
const KEYS_SECTION: &str = "freefallKeys";
const INSTALL: &str = "freefallInstall";
const START_IN: &str = "freefallStartIn";
const LIVE_MODEL: &str = "freefallLiveModel";
const MODEL: &str = "freefallModel";
const CUSTOM_MODEL: &str = "freefallCustomModel";
const DECIDER: &str = "freefallDecider";
const INPUT_MODE: &str = "freefallInputMode";
const ALLOW_DRIVE: &str = "freefallAllowDrive";
const TARGET_APP: &str = "freefallTargetApp";

pub(crate) fn freefall_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| FreefallTab::new(store.clone(), window, cx))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vendor {
    OpenAi,
    Anthropic,
    Gemini,
    OpenRouter,
}

impl Vendor {
    const ALL: [Vendor; 4] = [
        Vendor::OpenAi,
        Vendor::Anthropic,
        Vendor::Gemini,
        Vendor::OpenRouter,
    ];

    fn id(self) -> &'static str {
        match self {
            Vendor::OpenAi => "openai",
            Vendor::Anthropic => "anthropic",
            Vendor::Gemini => "gemini",
            Vendor::OpenRouter => "openrouter",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Vendor::OpenAi => "OpenAI",
            Vendor::Anthropic => "Anthropic",
            Vendor::Gemini => "Gemini",
            Vendor::OpenRouter => "OpenRouter",
        }
    }

    fn row_key(self) -> &'static str {
        match self {
            Vendor::OpenAi => "freefallOpenaiKey",
            Vendor::Anthropic => "freefallAnthropicKey",
            Vendor::Gemini => "freefallGeminiKey",
            Vendor::OpenRouter => "freefallOpenrouterKey",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|vendor| *vendor == self)
            .unwrap_or(0)
    }
}

struct KeyField {
    input: Entity<InputState>,
    /// `None` until `/api/readFreefall` answered.
    configured: Option<bool>,
    /// The 1Password reference the key is read from.
    reference: Option<String>,
    busy: bool,
    /// The last save or remove: whether it worked and what to say.
    note: Option<(bool, String)>,
}

/// The Cua driver notice the Freefall panel and this page show: this computer's Cua driver is
/// behind, or its update runs or just ended. Whichever of the two asked gxserver last writes it,
/// so an update pressed in one shows in the other.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct CuaDriverNotice(pub(crate) Option<FreefallCuaDriver>);

impl Global for CuaDriverNotice {}

impl CuaDriverNotice {
    pub(crate) fn get(cx: &App) -> Option<&FreefallCuaDriver> {
        cx.try_global::<Self>()?.0.as_ref()
    }

    pub(crate) fn set(notice: Option<FreefallCuaDriver>, cx: &mut App) {
        if Self::get(cx) != notice.as_ref() {
            cx.set_global(Self(notice));
        }
    }
}

pub(crate) struct FreefallTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    keys: Vec<KeyField>,
    /// `install` of `/api/readFreefall`; `None` until read.
    install: Option<Value>,
    supported: bool,
    read_error: Option<String>,
    install_busy: bool,
    install_error: Option<String>,
    _cua_driver: Subscription,
}

impl SettingsPage for FreefallTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl FreefallTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let keys = Vendor::ALL
            .into_iter()
            .map(|vendor| KeyField {
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder(ghostex_i18n::tr_args(
                            "Paste your {name} API key or an op:// reference",
                            &[("name", vendor.label())],
                        ))
                }),
                configured: None,
                reference: None,
                busy: false,
                note: None,
            })
            .collect();
        let mut tab = Self {
            store,
            fields: FieldStates::default(),
            keys,
            install: None,
            // Until gxserver's answer: the platforms crate::app::freefall::PLATFORM_SUPPORTED names
            // (the web build has no app::freefall).
            supported: cfg!(target_os = "macos")
                || cfg!(all(target_os = "linux", target_arch = "x86_64"))
                || cfg!(all(windows, target_arch = "x86_64", not(ghostex_web))),
            read_error: None,
            install_busy: false,
            install_error: None,
            _cua_driver: cx.observe_global::<CuaDriverNotice>(|_, cx| cx.notify()),
        };
        tab.read_status(cx);
        tab.send_cua_driver_command("checkCuaDriver", CUA_DRIVER_CHECK_TIMEOUT, cx);
        tab
    }

    fn key(&mut self, vendor: Vendor) -> &mut KeyField {
        &mut self.keys[vendor.index()]
    }

    fn installing(&self) -> bool {
        self.install
            .as_ref()
            .is_some_and(|install| install["state"] == "installing")
    }

    fn read_status(&mut self, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/readFreefall",
            client_params(),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    match result {
                        Ok(status) => page.apply_status(&status, cx),
                        Err(error) => page.read_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn apply_status(&mut self, status: &Value, cx: &mut Context<Self>) {
        self.read_error = None;
        self.supported = status["supported"].as_bool().unwrap_or(self.supported);
        for vendor in Vendor::ALL {
            let key = &status["keys"][vendor.id()];
            let field = self.key(vendor);
            field.configured = key["configured"].as_bool();
            field.reference = key["reference"].as_str().map(str::to_string);
        }
        let was_installing = self.installing();
        self.install = Some(status["install"].clone());
        // An install runs in gxserver; the row follows it until it ends.
        if self.installing() && !was_installing {
            self.poll_install(cx);
        }
    }

    fn poll_install(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor().timer(INSTALL_POLL).await;
                let Ok(installing) = page.update(cx, |page, cx| {
                    if page.installing() {
                        page.read_status_quiet(cx);
                    }
                    page.installing()
                }) else {
                    return;
                };
                if !installing {
                    return;
                }
            }
        })
        .detach();
    }

    /// `read_status` without starting a second poll.
    fn read_status_quiet(&mut self, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/readFreefall",
            client_params(),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if let Ok(status) = result {
                        page.install = Some(status["install"].clone());
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    /// The Cua driver notice's look, Update, Try again, Not now and Done
    /// (server/src/freefall/cua_driver.rs). An update is followed until it ends.
    fn send_cua_driver_command(
        &mut self,
        action: &'static str,
        timeout: Duration,
        cx: &mut Context<Self>,
    ) {
        let mut params = client_params();
        if let Some(params) = params.as_object_mut() {
            params.insert("action".into(), json!(action));
        }
        self.read_cua_driver("/api/freefallCommand", params, timeout, cx);
    }

    fn read_cua_driver(
        &mut self,
        endpoint: &'static str,
        params: Value,
        timeout: Duration,
        cx: &mut Context<Self>,
    ) {
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            endpoint,
            params,
            timeout,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if let Ok(state) = result {
                        CuaDriverNotice::set(FreefallCuaDriver::from_state(&state), cx);
                    }
                    if !CuaDriverNotice::get(cx).is_some_and(FreefallCuaDriver::updating) {
                        return;
                    }
                    cx.spawn(async move |page, cx| {
                        cx.background_executor().timer(INSTALL_POLL).await;
                        let _ = page.update(cx, |page, cx| {
                            page.read_cua_driver(
                                "/api/readFreefall",
                                client_params(),
                                READ_TIMEOUT,
                                cx,
                            )
                        });
                    })
                    .detach();
                });
            },
            cx,
        );
    }

    /// The Cua driver notice, under the Freefall row; `None` when there is nothing to say.
    fn cua_driver_card(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = CuaDriverNotice::get(cx)?.clone();
        let mut card = NoticeCard::new("freefall-cua-driver", CUA_DRIVER_ICON, notice.title())
            .body(notice.body());
        if let Some(label) = notice.update_label() {
            card = card.action(NoticeAction::primary(
                label,
                bind_press(cx, |page: &mut Self, _window, cx| {
                    page.send_cua_driver_command("updateCuaDriver", READ_TIMEOUT, cx)
                }),
            ));
        }
        if let Some(label) = notice.dismiss_label() {
            card = card.action(NoticeAction::secondary(
                label,
                bind_press(cx, |page: &mut Self, _window, cx| {
                    CuaDriverNotice::set(None, cx);
                    page.send_cua_driver_command("dismissCuaDriver", READ_TIMEOUT, cx)
                }),
            ));
        }
        if !notice.lines.is_empty() {
            const DETAILS: &str = "freefall-cua-driver-details";
            let open = self.store.read(cx).row_card_details_open(DETAILS);
            if open {
                card = card.detail(Some(notice.lines.join("\n")));
            }
            card = card.action(NoticeAction::secondary(
                if open { "Hide details" } else { "Details" },
                bind_press(cx, |page: &mut Self, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.toggle_row_card_details(DETAILS, cx);
                    });
                }),
            ));
        }
        Some(card.render(&NoticeColors::new(
            p.light,
            p.row_card_fill(),
            p.hairline,
            p.foreground,
            p.muted,
        )))
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        self.install_busy = true;
        self.install_error = None;
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/installFreefall",
            client_params(),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.install_busy = false;
                    match result {
                        Ok(status) => page.apply_status(&status, cx),
                        Err(error) => page.install_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// Sends the pasted key once (or an empty one to remove it).
    fn save_key(
        &mut self,
        vendor: Vendor,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.key(vendor).input.clone();
        let key = if remove {
            String::new()
        } else {
            input.read(cx).value().trim().to_string()
        };
        if !remove && key.is_empty() {
            self.key(vendor).note = Some((false, "Paste a key first.".to_string()));
            cx.notify();
            return;
        }
        let field = self.key(vendor);
        field.busy = true;
        field.note = None;
        // The key leaves the field as soon as it is sent, so it is never on screen again.
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let typed_reference = key.starts_with("op://").then(|| key.clone());
        // OpenAI's key is the Voice agent's own (one key for both, checked with OpenAI there).
        let (path, params) = if vendor == Vendor::OpenAi {
            (
                "/api/setVoiceAgentKey",
                json!({ "provider": "openai", "apiKey": key }),
            )
        } else {
            (
                "/api/setFreefallKey",
                json!({ "vendor": vendor.id(), "apiKey": key }),
            )
        };
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            path,
            params,
            SAVE_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    let field = page.key(vendor);
                    field.busy = false;
                    match result {
                        Ok(answer) => {
                            let view = if answer["key"].is_object() {
                                &answer["key"]
                            } else {
                                &answer
                            };
                            let configured = view["configured"].as_bool().unwrap_or(!remove);
                            let from_reference =
                                view["reference"].is_string() || view["reference"] == true;
                            field.configured = Some(configured);
                            field.reference = typed_reference.clone().filter(|_| from_reference);
                            field.note = Some((
                                true,
                                if from_reference {
                                    "Saved. It is read from 1Password each time.".to_string()
                                } else if configured {
                                    "Saved on this computer.".to_string()
                                } else {
                                    "Removed from this computer.".to_string()
                                },
                            ));
                        }
                        Err(error) => field.note = Some((false, error)),
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    fn catalog_row(key: &str) -> Option<(String, String, Vec<SettingOption>)> {
        settings_catalog()
            .extra_tab(SettingsTabId::Freefall.id())?
            .sections
            .iter()
            .flat_map(|section| section.settings.iter())
            .find(|row| row.key == key)
            .map(|row| (row.title.clone(), row.subtitle.clone(), row.options.clone()))
    }

    fn select_row(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, mut options) = Self::catalog_row(key)?;
        // Linux has no Background yet; gxserver runs it as Dry run there (server/src/freefall/http.rs).
        let linux_input_mode = cfg!(target_os = "linux") && key == INPUT_MODE;
        if linux_input_mode {
            options.retain(|option| option.value != "background");
        }
        let values = self.store.read(cx).values();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let mut value = values.choice(key, &allowed);
        if linux_input_mode && !allowed.contains(&value) {
            value = "dry-run".to_string();
        }
        Some(select_field(
            self,
            p,
            key,
            RowSpec::new(title)
                .description(subtitle)
                .keyed(&values, key),
            Some(reset_key::<Self>(key)),
            &options,
            &value,
            None,
            move |page: &mut Self, next, _window, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(key, json!(next), cx));
            },
            window,
            cx,
        ))
    }

    fn text_row(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        placeholder: &str,
        dependent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, _) = Self::catalog_row(key)?;
        let values = self.store.read(cx).values();
        let value = values.string(key);
        let spec = RowSpec::new(title)
            .description(subtitle)
            .keyed(&values, key);
        Some(text_field(
            self,
            p,
            key,
            if dependent { spec.dependent() } else { spec },
            Some(reset_key::<Self>(key)),
            &value,
            Some(placeholder),
            None,
            None,
            window,
            cx,
        ))
    }

    fn install_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, subtitle, _) = Self::catalog_row(INSTALL)?;
        let install = self.install.clone().unwrap_or(Value::Null);
        let version = install["version"].as_str().unwrap_or_default().to_string();
        let state = install["state"].as_str().unwrap_or_default();
        let status: String = if !self.supported {
            "Freefall works on a Mac, on Linux (x86_64) and on Windows (x86_64) only.".to_string()
        } else {
            match state {
                "installed" => {
                    ghostex_i18n::tr_args("Installed: {version}.", &[("version", &version)])
                }
                // The step already says what runs ("Installing Freefall", "Downloading Freefall").
                "installing" => {
                    let step = install["step"].as_str().unwrap_or("Getting ready");
                    format!("{}…", ghostex_i18n::tr_sent(step))
                }
                "failed" => ghostex_i18n::tr_sent(
                    install["message"]
                        .as_str()
                        .unwrap_or("The install stopped."),
                ),
                "missing" => ghostex_i18n::tr_args(
                    "Not installed. Install gets Freefall {version}.",
                    &[("version", &version)],
                ),
                _ => String::new(),
            }
        };
        let failed = state == "failed" || self.install_error.is_some();
        let lines: Vec<String> = install["lines"]
            .as_array()
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let show_button = self.supported && state != "installing" && self.install.is_some();
        let label = match state {
            "installed" => "Reinstall",
            "failed" => "Try again",
            _ => "Install",
        };
        let busy = self.install_busy;
        let control = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .text_color(hsla(if failed { p.destructive } else { p.foreground }))
                            .child(match &self.install_error {
                                Some(error) => ghostex_i18n::tr_sent(error),
                                None => ghostex_i18n::tr(&status).to_string(),
                            }),
                    )
                    .when(show_button, |this| {
                        this.child(settings_button(
                            p,
                            "freefall-install",
                            label,
                            None,
                            ButtonVariant::Outline,
                            busy,
                            None,
                            |page: &mut Self, _window, cx| page.install(cx),
                            cx,
                        ))
                    }),
            )
            .when(!lines.is_empty() && state == "failed", |this| {
                this.child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(hsla(p.raised))
                        .font_family(MODAL_MONO_FONT)
                        .text_size(px(11.5))
                        .text_color(hsla(p.muted))
                        .children(lines.into_iter().map(|line| div().child(line))),
                )
            })
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(subtitle),
            )
            .into_any_element();
        Some(setting_row(
            p,
            INSTALL,
            RowSpec::new(title).wide(),
            None,
            control,
            cx,
        ))
    }

    fn key_row(
        &mut self,
        p: &SettingsPalette,
        vendor: Vendor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, _) = Self::catalog_row(vendor.row_key())?;
        let field = self.key(vendor);
        let input = field.input.clone();
        let configured = field.configured;
        let reference = field.reference.clone();
        let busy = field.busy;
        let note = field.note.clone();
        let status: SharedString = match (busy, configured) {
            (true, _) => "Saving…".into(),
            (false, Some(true)) => match &reference {
                Some(reference) => ghostex_i18n::tr_args(
                    "Read from 1Password: {reference}",
                    &[("reference", &reference)],
                )
                .into(),
                None => "A key is saved on this computer.".into(),
            },
            (false, Some(false)) => "No key yet.".into(),
            (false, None) => "".into(),
        };
        let row_key = vendor.row_key();
        let control = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(settings_text_input(p, &input, None, true, window, cx))
                    .child(settings_button(
                        p,
                        SharedString::from(format!("{row_key}-save")),
                        if configured == Some(true) {
                            "Replace"
                        } else {
                            "Save"
                        },
                        None,
                        ButtonVariant::Outline,
                        busy,
                        None,
                        move |page: &mut Self, window, cx| page.save_key(vendor, false, window, cx),
                        cx,
                    ))
                    .when(configured == Some(true), |this| {
                        this.child(settings_button(
                            p,
                            SharedString::from(format!("{row_key}-remove")),
                            "Remove",
                            None,
                            ButtonVariant::Outline,
                            busy,
                            None,
                            move |page: &mut Self, window, cx| {
                                page.save_key(vendor, true, window, cx)
                            },
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(subtitle),
            )
            .when(!status.is_empty() || note.is_some(), |this| {
                this.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(match &note {
                            Some((false, _)) => p.destructive,
                            _ => p.muted,
                        }))
                        .child(match note {
                            Some((_, text)) => SharedString::from(text),
                            None => status,
                        }),
                )
            })
            .into_any_element();
        Some(setting_row(
            p,
            row_key,
            RowSpec::new(title).wide(),
            None,
            control,
            cx,
        ))
    }

    fn blocks(
        &mut self,
        p: &SettingsPalette,
        search: &super::super::search::TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let values = self.store.read(cx).values();
        let mut rows = Vec::new();
        if search.row_visible(SECTION, INSTALL)
            && let Some(row) = self.install_row(p, cx)
        {
            let notice = self.cua_driver_card(p, cx);
            rows.push(with_row_card(row, notice));
        }
        for key in [START_IN, LIVE_MODEL, MODEL] {
            if search.row_visible(SECTION, key)
                && let Some(row) = self.select_row(p, key, window, cx)
            {
                rows.push(row);
            }
        }
        // Only while Model is "Custom" (the rule of rows that depend on another setting).
        if values.string(MODEL) == "custom"
            && search.row_visible(SECTION, CUSTOM_MODEL)
            && let Some(row) =
                self.text_row(p, CUSTOM_MODEL, "openrouter:vendor/model", true, window, cx)
        {
            rows.push(row);
        }
        for key in [DECIDER, INPUT_MODE] {
            if search.row_visible(SECTION, key)
                && let Some(row) = self.select_row(p, key, window, cx)
            {
                rows.push(row);
            }
        }
        if search.row_visible(SECTION, ALLOW_DRIVE)
            && let Some((title, subtitle, _)) = Self::catalog_row(ALLOW_DRIVE)
        {
            let spec = RowSpec::new(title)
                .description(subtitle)
                .keyed(&values, ALLOW_DRIVE);
            rows.push(toggle_field(
                self,
                p,
                ALLOW_DRIVE,
                spec,
                values.bool(ALLOW_DRIVE),
                cx,
            ));
        }
        // Keep to one app needs window-only capture, which the Linux build doesn't have yet.
        let target_app_hint = if cfg!(all(windows, not(ghostex_web))) {
            "Program name, such as notepad"
        } else {
            "App name, such as Safari"
        };
        if !cfg!(target_os = "linux")
            && search.row_visible(SECTION, TARGET_APP)
            && let Some(row) = self.text_row(p, TARGET_APP, target_app_hint, false, window, cx)
        {
            rows.push(row);
        }
        let mut key_rows = Vec::new();
        for vendor in Vendor::ALL {
            if search.row_visible(KEYS_SECTION, vendor.row_key())
                && let Some(row) = self.key_row(p, vendor, window, cx)
            {
                key_rows.push(row);
            }
        }
        if let Some(error) = self.read_error.clone()
            && let Some(first) = key_rows.first_mut()
        {
            let card = row_card(
                "freefall-keys-error",
                RowCardTone::Error,
                "Couldn't read your saved keys",
            )
            .detail(Some(error))
            .action(NoticeAction::primary(
                "Try again",
                bind_press(cx, |page: &mut Self, _window, cx| page.read_status(cx)),
            ))
            .render(p);
            let row = std::mem::replace(first, div().into_any_element());
            *first = with_row_card(row, Some(card));
        }
        let mut blocks = Vec::new();
        if let Some(section) = settings_section(p, "Freefall", None, None, rows) {
            blocks.push(PageBlock::section(SECTION, section));
        }
        if let Some(section) = settings_section(
            p,
            "API keys",
            Some("Each provider bills your account while Freefall works.".into()),
            None,
            key_rows,
        ) {
            blocks.push(PageBlock::section(KEYS_SECTION, section));
        }
        blocks
    }
}

impl Render for FreefallTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = SettingsTabId::Freefall;
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (store.palette(), store.tab_search(page), matching)
        };
        let mut blocks = self.blocks(&p, &search, window, cx);
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                page,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        div()
            .size_full()
            .child(settings_page(&self.store, page, &p, blocks, cx))
    }
}
