//! Settings › Secrets: the 1Password accounts Ghostex reads keys and tokens from
//! (`/api/readSecretProviders`, `/api/saveSecretProvider`, `/api/removeSecretProvider`), a check
//! that a reference can be read (`/api/checkSecretReference`, which answers only whether it
//! worked), and a note on how agents ask for secrets privately. The rows are the catalog's
//! (`packages/settings-catalog/src/pages/secrets.rs`); gxserver keeps the list and checks every
//! write.
//!
//! CDXC:Secrets 2026-11-02 WHY:
//! Secrets is a Setup page beside Accounts, not an extension: agents' private secret requests work without it, and the keys other pages keep (the voice agent's) can point at it. A provider entry holds only a name and a 1Password account, so the page shows both; it never shows or asks for a secret's value.
//!
//! CDXC:Secrets 2026-12-19 WHY:
//! With another computer picked at the top (machine_picker.rs, issue #1814) the page lists that computer's 1Password accounts read only, from its `/api/readSecretProviders` (names, accounts and whether each is signed in; never a value). Adding, removing and checking run `op` there, which may ask to unlock 1Password on that computer, so they stay in Settings on that computer.
//! SEE-ALSO: server/src/secret_providers/ (the store and the `op` reads), server/src/ghostex_cli/secret.rs (`ghostex secret providers`).
#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests;

use super::super::super::native_modal_kit::*;
use super::super::catalog::settings_catalog;
use super::super::fields::notice::settings_notice_colors;
use super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, Off, RowSpec, SettingsPage, Wait, card_inset,
    explained, keep_answer, last_answer, say_unread, setting_row, settings_button,
    settings_icon_button, settings_list_item, settings_note_row, settings_section,
    settings_section_heading, settings_text_input, skeleton, unread_line, waiting_bar,
    waiting_card, waiting_name,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{
    SettingsStore, post_store_message, store_gxserver_rpc, store_machine_gxserver_rpc,
};
use super::machine_picker;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

/// `.settings-page-width grid gap-6 px-5 py-5`: 20px above the first section on top of its own 12px.
const PAGE_TOP_PADDING: f32 = 20.0;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// A check reads through 1Password, which may wait for the user to unlock it.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);

const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_PLUS: &str = "modals/settings/plus.svg";
const PROVIDERS: &str = "secretProviders";
/// Where 1Password explains installing its CLI and turning on its app integration.
const ONE_PASSWORD_CLI_URL: &str = "https://developer.1password.com/docs/cli/get-started/";
/// The 1Password group's subtitle (Q2974): shorter than the catalog row, which keeps its full
/// wording for Settings search and Help.
const ONE_PASSWORD_SUBTITLE: &str = "Paste an op:// reference instead of a key. Needs the 1Password CLI with \"Integrate with 1Password CLI\" on. Ghostex keeps only the account name.";
const CHECK: &str = "secretReferenceCheck";
const REQUESTS: &str = "secretRequests";

/// The 1Password accounts, and the notice under them, as the last visit had them
/// (`SettingsStore::skeleton_rows`).
pub(crate) const ACCOUNT_ROWS: &str = "secrets/accounts";
pub(crate) const NOTICE: &str = "secrets/notice";
const NO_NOTICE: usize = 0;
const NO_ACCOUNT: usize = 1;
const NO_CLI: usize = 2;

/// What decides the rows, before the page was ever opened: the page's own read starts 1Password's
/// CLI, and a Mac may ask about that. A gxserver that doesn't know this one yet refuses.
pub(crate) const SHAPE: &str = "/api/readSecretShape";

/// Every list whose length the answer of [`SHAPE`] gives, for `SettingsStore::remember_rows`.
pub(crate) fn shape(answer: &Value) -> Option<[(&'static str, usize); 2]> {
    let accounts = usize::try_from(answer["accounts"].as_u64()?).ok()?;
    Some(rows_of(
        accounts,
        answer["onePasswordCliInstalled"].as_bool()?,
    ))
}

/// How many accounts there are and which notice stands under them.
fn rows_of(accounts: usize, cli_installed: bool) -> [(&'static str, usize); 2] {
    let notice = match (cli_installed, accounts) {
        (false, _) => NO_CLI,
        (true, 0) => NO_ACCOUNT,
        (true, _) => NO_NOTICE,
    };
    [(ACCOUNT_ROWS, accounts), (NOTICE, notice)]
}

pub(crate) fn secrets_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| SecretsTab::new(store.clone(), window, cx))
        .into()
}

/// One provider as `/api/readSecretProviders` lists it.
#[derive(Clone)]
struct ProviderRow {
    id: String,
    label: String,
    account: String,
    status: String,
}

fn provider_list(answer: &Value) -> Vec<ProviderRow> {
    answer["providers"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|row| ProviderRow {
            id: text(row, "id"),
            label: text(row, "label"),
            account: text(row, "account"),
            status: text(row, "status"),
        })
        .collect()
}

pub(crate) struct SecretsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// `None` until the first read answered.
    providers: Option<Vec<ProviderRow>>,
    /// `providers` is this visit's own answer; until then their buttons wait.
    own_answer: bool,
    /// Since when that is waited for.
    wait: Wait,
    cli_installed: bool,
    read_error: Option<String>,
    /// A read of the accounts shown is on its way.
    reading: bool,
    add_open: bool,
    name: Entity<InputState>,
    account: Entity<InputState>,
    add_busy: bool,
    add_error: Option<String>,
    reference: Entity<InputState>,
    check_busy: bool,
    /// The last check: whether it read the reference, and what to say.
    check_note: Option<(bool, String)>,
    /// Whether the reference box shows dots for Broadcast mode (`check_row`).
    reference_masked: bool,
    /// The computer shown (`None` is this computer), its name, and its accounts when another.
    machine: Option<String>,
    machine_name: Option<String>,
    remote: Option<Result<Vec<ProviderRow>, String>>,
}

impl SettingsPage for SecretsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl super::HoldsUnsavedInput for SecretsTab {
    /// The Add form is open with something typed into it.
    fn holds_unsaved_input(&self, cx: &App) -> bool {
        self.add_open
            && (!self.name.read(cx).value().trim().is_empty()
                || !self.account.read(cx).value().trim().is_empty())
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl SecretsTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let (providers, cli_installed) = match last_answer("secrets", None, "accounts") {
            Some((providers, cli_installed)) => (Some(providers), cli_installed),
            None => (None, true),
        };
        let mut tab = Self {
            store,
            fields: FieldStates::default(),
            providers,
            own_answer: false,
            wait: Wait::begin(cx),
            cli_installed,
            read_error: None,
            reading: false,
            add_open: false,
            name: input("Name, e.g. Personal", window, cx),
            account: input("1Password account, e.g. my.1password.com", window, cx),
            add_busy: false,
            add_error: None,
            reference: input("op://vault/item/field", window, cx),
            check_busy: false,
            check_note: None,
            reference_masked: false,
            machine: None,
            machine_name: None,
            remote: None,
        };
        tab.read(cx);
        tab
    }

    /// Whether what acts on the accounts is off, while this visit hasn't read them.
    fn unread(&self, cx: &App) -> Off {
        (self.wait).off(self.own_answer, self.read_error.is_some(), cx)
    }

    /// Follows the computer picker; another computer's accounts are read from its Ghostex.
    fn follow_picked_machine(&mut self, cx: &mut Context<Self>) {
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.machine_name = choice.map(|choice| choice.name);
        if machine == self.machine {
            return;
        }
        self.machine = machine;
        self.remote = None;
        self.reading = false;
        if self.machine.is_some() {
            self.read_shown(cx);
        }
    }

    /// Reads the accounts of the computer shown.
    fn read_shown(&mut self, cx: &mut Context<Self>) {
        let Some(machine) = self.machine.clone() else {
            return self.read(cx);
        };
        self.reading = true;
        let page = cx.entity().downgrade();
        store_machine_gxserver_rpc(
            &self.store,
            Some(machine.clone().as_str()),
            "/api/readSecretProviders",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.machine.as_deref() != Some(machine.as_str()) {
                        return;
                    }
                    page.reading = false;
                    page.remote = Some(result.map(|answer| provider_list(&answer)));
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Another computer's accounts, read only.
    fn remote_blocks(
        &self,
        p: &super::super::palette::SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let name = self.machine_name.clone().unwrap_or_default();
        let mut rows = Vec::new();
        match &self.remote {
            // Its name is to come; most have one account.
            None | Some(Err(_)) => rows.push(setting_row(
                p,
                "secrets-remote-to-come",
                RowSpec::coming_row(0),
                None,
                div().into_any_element(),
                cx,
            )),
            Some(Ok(providers)) if providers.is_empty() => rows.push(settings_note_row(
                p,
                ghostex_i18n::tr_args(
                    "{name} has no 1Password accounts added.",
                    &[("name", &name)],
                ),
            )),
            Some(Ok(providers)) => {
                crate::app::broadcast_known_values::contribute(
                    "onePasswordOtherComputer",
                    crate::app::broadcast_known_values::values(
                        providers.iter().map(|provider| provider.account.as_str()),
                    ),
                );
                for provider in providers {
                    let status = match provider.status.as_str() {
                        "ready" => ghostex_i18n::tr_args("Signed in on {name}", &[("name", &name)]),
                        "" => provider.account.clone(),
                        other => ghostex_i18n::tr_args(
                            "{state} on {name}",
                            &[("state", &other.to_string()), ("name", &name)],
                        ),
                    };
                    rows.push(setting_row(
                        p,
                        SharedString::from(format!("secrets-remote-{}", provider.id)),
                        RowSpec::named(provider.label.clone())
                            .description(format!("{} · {status}", provider.account)),
                        None,
                        div().into_any_element(),
                        cx,
                    ));
                }
            }
        }
        let about = [
            ghostex_i18n::tr(ONE_PASSWORD_SUBTITLE).to_string(),
            ghostex_i18n::tr_args("Add, remove and check accounts in Settings on {name}: 1Password may ask to unlock there. Secret values never leave a computer.", &[("name", &name)]),
        ]
        .join("\n\n");
        settings_section(
            p,
            ghostex_i18n::tr_args("1Password on {name}", &[("name", &name)]),
            Some(about.into()),
            None,
            rows,
        )
        .map(|section| PageBlock::section("providers", section))
        .into_iter()
        .collect()
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/readSecretProviders",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.reading &= page.machine.is_some();
                    match result {
                        Ok(answer) => {
                            page.read_error = None;
                            page.cli_installed = answer["onePasswordCliInstalled"] != false;
                            let providers = provider_list(&answer);
                            keep_answer(
                                "secrets",
                                None,
                                "accounts",
                                (providers.clone(), page.cli_installed),
                            );
                            page.providers = Some(providers);
                            page.own_answer = true;
                            page.remember(cx);
                        }
                        // Accounts known from the last visit stay, held: nothing moves.
                        Err(error) => page.read_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Keeps how many accounts there are and which notice stands under them.
    fn remember(&self, cx: &mut Context<Self>) {
        let accounts = self.providers.as_ref().map_or(0, Vec::len);
        let rows = rows_of(accounts, self.cli_installed);
        self.store.update(cx, |store, cx| {
            for (list, count) in rows {
                store.remember_rows(list, count, cx);
            }
        });
    }

    /// How many accounts are likely, and the notice under them, while nothing is known.
    fn likely(&self, cx: &App) -> (usize, usize) {
        let store = self.store.read(cx);
        (
            store.skeleton_rows(ACCOUNT_ROWS, 1),
            store.skeleton_rows(NOTICE, NO_NOTICE),
        )
    }

    /// Why the accounts couldn't be read, in the room of the line under the page's title.
    fn say_why_unread(&self, p: &super::super::palette::SettingsPalette, cx: &mut Context<Self>) {
        let error = match (&self.machine, &self.remote) {
            (Some(_), Some(Err(error))) => Some(error),
            (Some(_), _) => None,
            (None, _) => self.read_error.as_ref(),
        };
        if let Some(error) = error {
            let line = unread_line(
                p,
                "secrets-unread",
                error,
                self.reading,
                |page: &mut Self, _window, cx| {
                    page.read_shown(cx);
                    cx.notify();
                },
                cx,
            );
            say_unread(line, cx);
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.name.read(cx).value().trim().to_string();
        let account = self.account.read(cx).value().trim().to_string();
        if label.is_empty() || account.is_empty() {
            self.add_error = Some("Enter a name and the 1Password account.".to_string());
            cx.notify();
            return;
        }
        self.add_busy = true;
        self.add_error = None;
        let page = cx.entity().downgrade();
        let window_handle = window.window_handle();
        store_gxserver_rpc(
            &self.store,
            "/api/saveSecretProvider",
            json!({ "kind": "onePassword", "label": label, "account": account }),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.add_busy = false;
                    match result {
                        Ok(_) => {
                            page.add_open = false;
                            let (name, account) = (page.name.clone(), page.account.clone());
                            let _ = window_handle.update(cx, |_, window, cx| {
                                name.update(cx, |input, cx| input.set_value("", window, cx));
                                account.update(cx, |input, cx| input.set_value("", window, cx));
                            });
                            page.read(cx);
                        }
                        Err(error) => page.add_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/removeSecretProvider",
            json!({ "id": id }),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    match result {
                        Ok(_) => page.read(cx),
                        Err(error) => page.read_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn check(&mut self, provider: String, cx: &mut Context<Self>) {
        let reference = self.reference.read(cx).value().trim().to_string();
        if reference.is_empty() {
            self.check_note = Some((false, "Enter a reference first.".to_string()));
            cx.notify();
            return;
        }
        self.check_busy = true;
        self.check_note = None;
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/checkSecretReference",
            json!({ "provider": provider, "reference": reference }),
            CHECK_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.check_busy = false;
                    page.check_note = Some(match result {
                        Ok(answer) if answer["readable"] == true => (
                            true,
                            "1Password read it. Ghostex can use this reference.".to_string(),
                        ),
                        Ok(answer) => (false, text(&answer, "message")),
                        Err(error) => (false, error),
                    });
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    fn catalog_row(key: &str) -> Option<(String, String)> {
        settings_catalog()
            .extra_tab(SettingsTabId::Secrets.id())?
            .sections
            .iter()
            .flat_map(|section| section.settings.iter())
            .find(|row| row.key == key)
            .map(|row| (row.title.clone(), row.subtitle.clone()))
    }

    fn provider_rows(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if self.providers.is_none() {
            let (accounts, _) = self.likely(cx);
            rows.extend((0..accounts).map(|index| self.account_to_come(p, index, cx)));
        }
        let providers = self.providers.clone().unwrap_or_default();
        // The 1Password accounts are registered for Broadcast mode's mask everywhere
        // (app/broadcast_known_values.rs), and masked here (CDXC:ScreenshotMode 2026-12-16 in
        // app/screenshot_mode.rs).
        crate::app::broadcast_known_values::contribute(
            "onePassword",
            crate::app::broadcast_known_values::values(
                providers.iter().map(|provider| provider.account.as_str()),
            ),
        );
        for provider in providers {
            let (status, detail) = match provider.status.as_str() {
                "ready" => (ListItemStatus::Success, "Signed in on this computer"),
                "accountMissing" => (
                    ListItemStatus::Warning,
                    "The 1Password CLI isn't signed in to this account",
                ),
                "cliMissing" => (
                    ListItemStatus::Warning,
                    "The 1Password CLI (op) isn't installed",
                ),
                "unsupported" => (
                    ListItemStatus::Neutral,
                    "Added by a newer Ghostex; this version can't read it",
                ),
                _ => (ListItemStatus::Neutral, ""),
            };
            let account = crate::app::screenshot_mode::masked_string(provider.account.clone());
            let detail = if detail.is_empty() {
                account
            } else {
                format!("{account} · {}", ghostex_i18n::tr(detail))
            };
            let id = provider.id.clone();
            let controls = settings_icon_button(
                p,
                SharedString::from(format!("secret-provider-remove-{}", provider.id)),
                ICON_TRASH,
                14.0,
                24.0,
                ButtonVariant::Ghost,
                Some("Remove".into()),
                self.unread(cx),
                move |page: &mut Self, _window, cx| page.remove(id.clone(), cx),
                cx,
            );
            rows.push(settings_list_item(
                p,
                Some(status),
                None,
                provider.label.clone(),
                Some(div().child(detail).into_any_element()),
                Some(controls),
            ));
        }
        let form = if self.add_open {
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(settings_text_input(p, &self.name, None, false, window, cx))
                .child(settings_text_input(p, &self.account, None, true, window, cx))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("The account is its sign-in address, email or ID; run op account list in a terminal to see them.")),
                )
                .when_some(self.add_error.clone(), |form, error| {
                    form.child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(p.destructive))
                            .child(crate::app::screenshot_mode::masked_string(error)),
                    )
                })
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .justify_end()
                        .child(settings_button(
                            p,
                            "secret-provider-cancel",
                            "Cancel",
                            None,
                            ButtonVariant::Outline,
                            self.add_busy,
                            None,
                            |page: &mut Self, _window, cx| {
                                page.add_open = false;
                                page.add_error = None;
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(settings_button(
                            p,
                            "secret-provider-save",
                            "Add",
                            None,
                            ButtonVariant::Default,
                            self.add_busy,
                            None,
                            |page: &mut Self, window, cx| page.add(window, cx),
                            cx,
                        )),
                )
                .into_any_element()
        } else if self.no_account_notice_shown(cx) {
            // The "No 1Password account yet" card has Add an account.
            return rows;
        } else {
            h_flex()
                .child(settings_button(
                    p,
                    "secret-provider-add",
                    "Add 1Password account",
                    Some(ICON_PLUS),
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, window, cx| page.open_add_form(window, cx),
                    cx,
                ))
                .into_any_element()
        };
        rows.push(card_inset(form));
        rows
    }

    /// An account whose name is still to come: each part a quiet bar or block where the real one is.
    fn account_to_come(
        &self,
        p: &super::super::palette::SettingsPalette,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let remove = settings_icon_button(
            p,
            SharedString::from(format!("secret-provider-to-come-{index}")),
            ICON_TRASH,
            14.0,
            24.0,
            ButtonVariant::Ghost,
            None,
            true,
            |_: &mut Self, _window, _cx| {},
            cx,
        );
        settings_list_item(
            p,
            Some(ListItemStatus::Neutral),
            None,
            waiting_name(p, index, 18.9),
            Some(waiting_bar(p, 232.0, 18.2).into_any_element()),
            Some(skeleton(p, remove).flex_shrink_0().into_any_element()),
        )
    }

    /// No 1Password account is saved and the CLI is there to read one: the card that offers the
    /// Add form (it stands in for the Add 1Password account button while it shows). Before the
    /// first answer it has its place where it stood the last time.
    fn no_account_notice_shown(&self, cx: &App) -> bool {
        let none = match &self.providers {
            Some(providers) => self.cli_installed && providers.is_empty(),
            None => self.likely(cx).1 == NO_ACCOUNT,
        };
        !self.add_open && none
    }

    fn open_add_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_open = true;
        let name = self.name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// The 1Password group's notices, under its card: the CLI is missing, or no account is saved yet.
    /// Before the first answer the likely one is a skeleton in its size.
    fn notice_cards(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = settings_notice_colors(p);
        let mut cards = Vec::new();
        let unread = self.providers.is_none();
        let no_cli = match unread {
            true => self.likely(cx).1 == NO_CLI,
            false => !self.cli_installed,
        };
        if no_cli {
            cards.push(
                NoticeCard::new(
                    "secrets-cli-missing",
                    "titlebar/download.svg",
                    "1Password CLI isn't installed",
                )
                .body("Install it, then turn on \"Integrate with 1Password CLI\" in 1Password's Developer settings.")
                .action(NoticeAction::primary(
                    "Install 1Password CLI",
                    bind_press(cx, |page: &mut Self, _window, cx| {
                        post_store_message(
                            &page.store,
                            json!({ "type": "openExternalUrl", "url": ONE_PASSWORD_CLI_URL }),
                            cx,
                        );
                    }),
                ))
                .action(NoticeAction::secondary(
                    "Check again",
                    bind_press(cx, |page: &mut Self, _window, cx| page.read(cx)),
                ))
                .render(&colors),
            );
        }
        if self.no_account_notice_shown(cx) {
            cards.push(
                NoticeCard::new(
                    "secrets-no-account",
                    "titlebar/key.svg",
                    "No 1Password account yet",
                )
                .body("Add one to use op:// references where Ghostex asks for a key.")
                .action(NoticeAction::primary(
                    "Add an account",
                    bind_press(cx, |page: &mut Self, window, cx| {
                        page.open_add_form(window, cx)
                    }),
                ))
                .render(&colors),
            );
        }
        if unread {
            cards = (cards.into_iter())
                .map(|card| notice_to_come(p, card))
                .collect();
        }
        cards
    }

    fn check_row(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // CDXC:ScreenshotMode 2026-12-16 WHY: an `op://vault/item/field` reference names the
        // user's vault and item, and a text box cannot draw a masked copy, so in Broadcast mode
        // the box shows dots the way a password box does and still takes typing and pasting; the
        // check's note is masked too (in app/screenshot_mode.rs).
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        if self.reference_masked != broadcast {
            self.reference_masked = broadcast;
            self.reference
                .update(cx, |input, cx| input.set_masked(broadcast, window, cx));
        }
        let providers = self.providers.clone().unwrap_or_default();
        let readable: Vec<ProviderRow> = providers
            .into_iter()
            .filter(|provider| provider.status != "unsupported")
            .collect();
        let unread = self.providers.is_none();
        let to_come = if unread { self.likely(cx).0 } else { 0 };
        if readable.is_empty() && to_come == 0 {
            return None;
        }
        let (title, subtitle) = Self::catalog_row(CHECK)?;
        let mut buttons = h_flex().gap(px(8.0)).items_center();
        for index in 0..to_come {
            let label = match to_come {
                1 => "Check".to_string(),
                _ => ghostex_i18n::tr_args("Check with {name}", &[("name", &"1Password")]),
            };
            let button = settings_button(
                p,
                SharedString::from(format!("secret-check-to-come-{index}")),
                label,
                None,
                ButtonVariant::Outline,
                true,
                None,
                |_: &mut Self, _window, _cx| {},
                cx,
            );
            buttons = buttons.child(skeleton(p, button));
        }
        for provider in &readable {
            let id = provider.id.clone();
            let label = if readable.len() == 1 {
                "Check".to_string()
            } else {
                ghostex_i18n::tr_args("Check with {name}", &[("name", &provider.label)])
            };
            buttons = buttons.child(settings_button(
                p,
                SharedString::from(format!("secret-check-{}", provider.id)),
                label,
                None,
                ButtonVariant::Outline,
                self.unread(cx).or(self.check_busy),
                None,
                move |page: &mut Self, _window, cx| page.check(id.clone(), cx),
                cx,
            ));
        }
        let reference = self.reference.read(cx).value().trim().to_string();
        let note = match (&self.check_note, self.check_busy) {
            (_, true) => Some((
                true,
                ghostex_i18n::tr("Reading through 1Password; unlock it if it asks…").to_string(),
            )),
            (Some((ok, note)), false) => Some((*ok, ghostex_i18n::tr_sent(note))),
            (None, false) => None,
        };
        let input = settings_text_input(p, &self.reference, None, true, window, cx);
        let input = match unread {
            true => skeleton(p, input).flex_1().into_any_element(),
            false => input,
        };
        let control = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(input)
                    .child(buttons),
            )
            .when_some(note, |this, (ok, note)| {
                this.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(if ok { p.muted } else { p.destructive }))
                        .child(match reference.as_str() {
                            _ if !broadcast => note,
                            "" => crate::app::screenshot_mode::masked_string(note),
                            reference => crate::app::screenshot_mode::masked_string(
                                note.replace(reference, "••••••••"),
                            ),
                        }),
                )
            })
            .into_any_element();
        Some(setting_row(
            p,
            CHECK,
            RowSpec::new(title).description(subtitle).wide(),
            None,
            control,
            cx,
        ))
    }
}

/// `card`, the likely notice, while it is to come: its frame and size, with quiet bars for its words.
fn notice_to_come(p: &super::super::palette::SettingsPalette, card: AnyElement) -> AnyElement {
    let words = v_flex()
        .absolute()
        .inset_0()
        .px(px(16.0))
        .py(px(14.0))
        .gap(px(4.0))
        .child(waiting_bar(p, 196.0, 18.0))
        .child(waiting_bar(p, 340.0, 17.4));
    div()
        .relative()
        .w_full()
        .child(waiting_card(p, card))
        .child(words)
        .into_any_element()
}

impl Render for SecretsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Secrets),
                matching,
            )
        };
        self.follow_picked_machine(cx);
        self.say_why_unread(&p, cx);
        let mut blocks = Vec::new();
        if self.machine.is_some() {
            blocks.extend(self.remote_blocks(&p, cx));
            return settings_page(&self.store, SettingsTabId::Secrets, &p, blocks, cx);
        }
        // The 1Password group: its accounts, then Check a 1Password reference under them
        // (CDXC:Settings 2026-11-11 DECISION in packages/settings-catalog/src/pages/secrets.rs).
        let show_providers = search.row_visible("providers", PROVIDERS);
        let show_check = search.row_visible("providers", CHECK);
        if (show_providers || show_check) && Self::catalog_row(PROVIDERS).is_some() {
            let mut rows = if show_providers {
                self.provider_rows(&p, window, cx)
            } else {
                Vec::new()
            };
            if show_check {
                rows.extend(self.check_row(&p, window, cx));
            }
            let cards = if show_providers {
                self.notice_cards(&p, cx)
            } else {
                Vec::new()
            };
            // The group's card, else (nothing in it, a notice instead) only its heading; the
            // notices under it.
            let group = settings_section(
                &p,
                "1Password",
                Some(ONE_PASSWORD_SUBTITLE.into()),
                None,
                rows,
            )
            .or_else(|| {
                (!cards.is_empty()).then(|| {
                    settings_section_heading(
                        &p,
                        "1Password",
                        Some(ONE_PASSWORD_SUBTITLE.into()),
                        None,
                    )
                })
            });
            if let Some(group) = group {
                let mut block = PageBlock::section(
                    "providers",
                    v_flex().w_full().gap(px(12.0)).child(group).children(cards),
                );
                if blocks.is_empty() {
                    block.margin_top += PAGE_TOP_PADDING;
                }
                blocks.push(block);
            }
        }
        if search.row_visible("requests", REQUESTS)
            && let Some((title, subtitle)) = Self::catalog_row(REQUESTS)
            && let Some(section) = settings_section(
                &p,
                "",
                None,
                None,
                vec![settings_list_item(
                    &p,
                    None,
                    None,
                    explained(&p, "secret-requests", title, subtitle),
                    None,
                    None,
                )],
            )
        {
            let mut block = PageBlock::section("requests", section);
            if blocks.is_empty() {
                block.margin_top += PAGE_TOP_PADDING;
            }
            blocks.push(block);
        }
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Secrets,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        settings_page(&self.store, SettingsTabId::Secrets, &p, blocks, cx)
    }
}
