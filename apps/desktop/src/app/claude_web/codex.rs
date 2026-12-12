//! The Codex Web view's accounts: which saved Codex account's chatgpt.com sign-in the page shows,
//! the account bar above the page, and switching.
//!
//! CDXC:Extensions 2026-12-11 DECISION:
//! User: Codex Web needs "an account switcher at the top left, like the Claude embed has", a full-screen work-area takeover like Claude and Grok, and lives in Settings > Extensions > Built-in, off by default. The accounts are the saved Codex accounts of Settings > Accounts (only their id, name and email; never their Codex CLI credentials), each on a disk-backed browser profile of its own (`workspace-codex-<hash>`), so one account's chatgpt.com sign-in never reaches another's. With no saved Codex account the page uses one shared profile (`CODEX_WEB_PROFILE`). The bar is Claude's: the picker on the left (name, email), Reload on the right; its menu adds Sign out of ChatGPT and Manage accounts…. The pick is remembered in `codex-web-account.json`. Unlike claude.ai, the page is not read, so the bar shows no signed-in dot.
//! SEE-ALSO: claude_web/accounts.rs (Claude's bar, which this mirrors), claude_web/place.rs.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{Action, SharedString};
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;
use serde_json::{Value, json};

use super::place::WebPlace;
use super::view::{CODEX_WEB_PROFILE, CODEX_WEB_URL};
use crate::app::context_menu::GpuiContextMenu;
use crate::app::helpers::*;
use crate::app::titlebar::account_usage::account_display_text;
use crate::*;

const SELECTION_FILE: &str = "codex-web-account.json";
/// The sites whose cookies hold a ChatGPT sign-in.
const SIGN_IN_SITES: &[&str] = &[
    "https://chatgpt.com",
    "https://auth.openai.com",
    "https://openai.com",
];

#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SelectCodexWebAccount {
    pub(crate) account_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SignOutCodexWebAccount;

/// A saved Codex account the Codex Web view can show.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CodexWebAccount {
    pub(crate) id: String,
    pub(crate) name: String,
    /// Lowercased; empty when the account's login did not report one.
    pub(crate) email: String,
}

struct CodexAccountList {
    accounts: Vec<CodexWebAccount>,
    default_id: Option<String>,
}

thread_local! {
    /// The saved Codex accounts, read when the view first opens and again whenever the bar's menu
    /// opens.
    static ACCOUNTS: RefCell<Option<CodexAccountList>> = const { RefCell::new(None) };
    static ACCOUNTS_LOADING: Cell<bool> = const { Cell::new(false) };
    /// The picked account id (`codex-web-account.json`); `Some(None)` once read and empty.
    static SELECTION: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
    /// The profile the open page was opened on, to notice when the pick changes under it.
    static OPENED_ON: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The disk-backed browser profile of one saved Codex account (a `workspace-` id, so its own
/// cookie store: cef/shell/workspace_browser.rs).
pub(crate) fn codex_account_browser_profile(account_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = hex::encode(Sha256::digest(account_id.trim().as_bytes()));
    format!("workspace-codex-{}", &digest[..24])
}

fn selection_file() -> std::path::PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .state_dir
        .join(SELECTION_FILE)
}

fn picked_account() -> Option<String> {
    SELECTION.with(|selection| {
        selection
            .borrow_mut()
            .get_or_insert_with(|| {
                std::fs::read_to_string(selection_file())
                    .ok()
                    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                    .and_then(|value| value["accountId"].as_str().map(str::to_string))
            })
            .clone()
    })
}

fn save_picked_account(account_id: &str) {
    SELECTION.with(|selection| *selection.borrow_mut() = Some(Some(account_id.to_string())));
    let path = selection_file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, json!({ "accountId": account_id }).to_string());
}

fn parse_codex_accounts(state: &Value) -> CodexAccountList {
    let accounts = state["accounts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|account| {
            account["provider"].as_str() == Some("codex")
                && account["registered"].as_bool() == Some(true)
                && account["userDisabled"].as_bool() != Some(true)
        })
        .filter_map(|account| {
            let email = account["email"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let name = account["name"]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| email.clone());
            Some(CodexWebAccount {
                id: account["id"].as_str()?.to_string(),
                name,
                email,
            })
        })
        .collect();
    CodexAccountList {
        accounts,
        // A CLIProxyAPI hub can't sign in to chatgpt.com: the account Auto would pick instead.
        default_id: state["defaultAccounts"]["codex"]
            .as_str()
            .filter(|id| !id.starts_with("cliproxy:"))
            .or_else(|| state["hubFallbackAccounts"]["codex"].as_str())
            .map(str::to_string),
    }
}

/// Which sign-in the Codex Web page opens on.
#[derive(Debug, PartialEq)]
enum AccountChoice {
    /// The account list is still loading and nothing was picked before.
    Waiting,
    /// No saved Codex account: the page uses the view's own profile, one shared sign-in.
    NoAccounts,
    Account(CodexWebAccount),
}

fn account_choice() -> AccountChoice {
    let picked = picked_account();
    ACCOUNTS.with(|accounts| choose_account(picked, accounts.borrow().as_ref()))
}

/// The remembered pick while that account is still saved, else the default Codex account, else the
/// first one. A remembered pick opens at once, before the account list is in.
fn choose_account(picked: Option<String>, list: Option<&CodexAccountList>) -> AccountChoice {
    let Some(list) = list else {
        return match picked {
            Some(id) => AccountChoice::Account(CodexWebAccount {
                id,
                name: String::new(),
                email: String::new(),
            }),
            None => AccountChoice::Waiting,
        };
    };
    let find = |wanted: &str| list.accounts.iter().find(|account| account.id == wanted);
    picked
        .as_deref()
        .and_then(find)
        .or_else(|| list.default_id.as_deref().and_then(find))
        .or_else(|| list.accounts.first())
        .cloned()
        .map_or(AccountChoice::NoAccounts, AccountChoice::Account)
}

fn known_account(id: &str) -> Option<CodexWebAccount> {
    ACCOUNTS.with(|accounts| {
        accounts
            .borrow()
            .as_ref()?
            .accounts
            .iter()
            .find(|account| account.id == id)
            .cloned()
    })
}

fn choice_profile(choice: &AccountChoice) -> Option<String> {
    match choice {
        AccountChoice::Waiting => None,
        AccountChoice::NoAccounts => Some(CODEX_WEB_PROFILE.to_string()),
        AccountChoice::Account(account) => Some(codex_account_browser_profile(&account.id)),
    }
}

impl GhostexGpuiApp {
    /// The CEF profile the Codex Web page opens on: `None` while the account list loads with
    /// nothing picked yet, else the picked account's profile (the shared one with no saved Codex
    /// account).
    pub(crate) fn codex_web_profile(&mut self, cx: &mut gpui::Context<Self>) -> Option<String> {
        if ACCOUNTS.with(|accounts| accounts.borrow().is_none()) {
            self.refresh_codex_web_accounts(cx);
        }
        let profile = choice_profile(&account_choice())?;
        OPENED_ON.with(|opened| *opened.borrow_mut() = Some(profile.clone()));
        Some(profile)
    }

    fn refresh_codex_web_accounts(&mut self, cx: &mut gpui::Context<Self>) {
        if ACCOUNTS_LOADING.replace(true) {
            return;
        }
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    gpui_gxserver_rpc_result(
                        "/api/agentAccounts",
                        &json!({ "operation": "list" }),
                        Duration::from_secs(30),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                ACCOUNTS_LOADING.set(false);
                // A failed read leaves the list unread, so the page's next pass asks again.
                let Ok(state) = &result else {
                    return;
                };
                ACCOUNTS.with(|accounts| {
                    *accounts.borrow_mut() = Some(parse_codex_accounts(state));
                });
                this.sync_codex_web_page(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reopens the page when its account changed under it (picked in the bar, or its account was
    /// removed in Settings), and lets a page that waited for the account list open.
    fn sync_codex_web_page(&mut self, cx: &mut gpui::Context<Self>) {
        let slot = ProjectWorkareaCefSurfaceSlotKey::Extension(WebPlace::Codex.view_id());
        let Some(wanted) = choice_profile(&account_choice()) else {
            return;
        };
        let opened = OPENED_ON.with(|opened| opened.borrow().clone());
        if opened.is_some_and(|opened| opened != wanted) {
            self.remove_project_workarea_runtime_cef_surface(slot, cx);
            self.parked_project_workarea_surfaces
                .retain(|parked| parked.slot_key != slot);
            OPENED_ON.with(|opened| *opened.borrow_mut() = None);
        }
        self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
    }

    /// A row of the bar's account menu.
    pub(crate) fn select_codex_web_account(
        &mut self,
        account_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        save_picked_account(account_id);
        self.sync_codex_web_page(cx);
        cx.notify();
    }

    /// The menu's Sign out of ChatGPT: forgets the shown profile's ChatGPT cookies and reloads
    /// Codex, which then asks to sign in.
    pub(crate) fn sign_out_codex_web_account(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(profile) = OPENED_ON.with(|opened| opened.borrow().clone()) else {
            return;
        };
        let slot = ProjectWorkareaCefSurfaceSlotKey::Extension(WebPlace::Codex.view_id());
        let Some(surface) = self
            .project_workarea_runtime_cef_surfaces
            .get(&slot)
            .map(|entry| entry.surface.clone())
        else {
            return;
        };
        if let Err(error) =
            crate::cef::clear_workspace_browser_site_cookies(&profile, SIGN_IN_SITES)
        {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Could not sign out of ChatGPT",
                &error.to_string(),
                cx,
            );
            return;
        }
        surface.update(cx, |surface, _| surface.load_url(CODEX_WEB_URL));
        cx.notify();
    }

    fn show_codex_web_account_menu(
        &mut self,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // The list may have changed in Settings since it was read; the next menu shows that.
        self.refresh_codex_web_accounts(cx);
        let current = match account_choice() {
            AccountChoice::Account(account) => Some(account.id),
            _ => None,
        };
        let accounts = ACCOUNTS.with(|accounts| {
            accounts
                .borrow()
                .as_ref()
                .map(|list| list.accounts.clone())
                .unwrap_or_default()
        });
        let mut menu = GpuiContextMenu::new();
        for account in &accounts {
            menu = menu.menu_with_check(
                account_menu_label(account),
                current.as_deref() == Some(account.id.as_str()),
                Box::new(SelectCodexWebAccount {
                    account_id: account.id.clone(),
                }),
            );
        }
        if !accounts.is_empty() {
            menu = menu.separator();
        }
        menu.menu("Sign out of ChatGPT", Box::new(SignOutCodexWebAccount))
            .menu(
                "Manage accounts…",
                Box::new(super::accounts::ManageClaudeWebAccounts),
            )
            .toggle_below(trigger_bounds, window, cx);
    }

    /// The bar above the Codex Web page: the account picker on the left (logo, name, email) and
    /// Reload on the right.
    pub(crate) fn render_codex_web_account_bar(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let mode = WebPlace::Codex.mode();
        let muted: Hsla = chrome_color(0xb7b7b7, 0x525252).into();
        let choice = account_choice();
        let waiting = choice == AccountChoice::Waiting;
        let (name, email): (String, String) = match choice {
            AccountChoice::Waiting => ("Loading accounts…".into(), String::new()),
            AccountChoice::NoAccounts => (
                "No saved Codex account".into(),
                "Sign in below, or add accounts in Settings > Accounts".into(),
            ),
            AccountChoice::Account(account) => {
                // A pick made before the list loaded has no name yet.
                let account = known_account(&account.id).unwrap_or(account);
                let email = if account.email.is_empty() || account.email == account.name {
                    String::new()
                } else {
                    account_display_text(&account.email)
                };
                let name = if account.name.is_empty() {
                    "Loading account…".to_string()
                } else {
                    account_display_text(&account.name)
                };
                (name, email)
            }
        };
        let trigger_bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let picker = h_flex()
            .id("ghostex-gpui-codex-web-account-picker")
            .role(gpui::Role::Button)
            .aria_label("Switch Codex account")
            .min_w_0()
            .flex_shrink(1.0)
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .px(px(8.0))
            .gap(px(7.0))
            .items_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .cursor_default()
            .hover(|this| this.bg(titlebar_button_hover_color()))
            .on_prepaint({
                let trigger_bounds = trigger_bounds.clone();
                move |bounds, _, _| trigger_bounds.set(Some(bounds))
            })
            .child(titlebar_svg_icon(
                WebPlace::Codex.icon(),
                13.0,
                titlebar_icon_color(),
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(13.0))
                    .text_color(titlebar_active_text_color())
                    .child(name),
            )
            .when(!email.is_empty(), |this| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0))
                        .text_color(muted)
                        .child(email),
                )
            })
            .when(!waiting, |this| {
                this.child(titlebar_svg_icon(TITLEBAR_ICON_CHEVRON_DOWN, 12.0, muted))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if waiting {
                        // The list could not be read yet (gxserver starting): ask again.
                        this.refresh_codex_web_accounts(cx);
                        return;
                    }
                    if let Some(bounds) = trigger_bounds.get() {
                        this.show_codex_web_account_menu(bounds, window, cx);
                    }
                }),
            );
        let reload = div()
            .id("ghostex-gpui-codex-web-reload")
            .role(gpui::Role::Button)
            .aria_label("Reload")
            .flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .w(px(30.0))
            .items_center()
            .justify_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .cursor_default()
            .hover(|this| this.bg(titlebar_button_hover_color()))
            .child(titlebar_svg_icon(
                BROWSER_ICON_RELOAD,
                14.0,
                titlebar_icon_color(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.reload_titlebar_view(mode, window, cx);
                }),
            )
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Auto,
                Duration::from_millis(300),
                |window, cx| titlebar_tooltip(ghostex_i18n::tr("Reload"), window, cx),
            );
        h_flex()
            .id(SharedString::from("ghostex-gpui-codex-web-account-bar"))
            .flex_shrink_0()
            .h(px(BROWSER_TOOLBAR_HEIGHT))
            .w_full()
            .items_center()
            .pl(px(BROWSER_TOOLBAR_LEADING_PADDING))
            .pr(px(WORKAREA_HEADER_EDGE_PADDING + WORKAREA_HEADER_PINNED_GAP))
            .gap(px(6.0))
            .bg(browser_toolbar_background())
            .border_b_1()
            .border_color(chrome_color(0x252525, 0xd4d4d4))
            .child(picker)
            .child(div().flex_1())
            .child(reload)
            .into_any_element()
    }
}

/// "Name · email" in the menu, masked when Settings hides account emails.
fn account_menu_label(account: &CodexWebAccount) -> String {
    if account.email.is_empty() || account.email == account.name {
        account_display_text(&account.name)
    } else {
        account_display_text(&format!("{} · {}", account.name, account.email))
    }
}
