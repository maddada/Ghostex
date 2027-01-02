use super::account_readings::{borrows_readings, meter_reading, readable};
use super::account_tile::{
    TileFill, TileWord, blocked_lines, reset_worth_showing, tile_fill, tile_percent,
};
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::titlebar_mode::*;
use crate::app::window::titlebar_panels::*;
#[cfg(target_os = "windows")]
use crate::cef;
use crate::prelude::*;
use crate::shared_settings;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement as _;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::div;
use gpui::img;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::v_flex;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::Duration,
};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// One entry per account across every machine, this computer's copy first.
///
/// CDXC:AgentProviders 2026-10-30 WHY:
/// User: "why do i see accounts doubled up here in the sidebar". A provider login signed in on
/// this computer and on a connected machine comes back from both gxservers under the same account
/// id (the id is derived from the login, not the machine) with the same limits, but each machine's
/// copy carries its own `titlebarKey`, so the sidebar drew it twice. The limits belong to the
/// provider account, so it shows once: this computer's copy when it has one, else the first
/// machine's in the published order. An account only another machine has still shows.
///
/// CDXC:AgentProviders 2026-11-19 DECISION:
/// A CLIProxyAPI hub account (`hub: true`, server/src/accounts/hub/sidebar.rs) whose login is also
/// a Claude Swap or Codex Swap account on any computer shows once, as the Swap copy, which has the
/// account's actions (the coordinator's interim answer while the user's own is pending: "assume
/// 'once, the Swap copy' for now and keep it easy to flip"). [`HUB_COPY_YIELDS_TO_SWAP`] flips it.
fn distinct_accounts(accounts: &[Value]) -> Vec<&Value> {
    distinct_account_copies(accounts)
        .into_iter()
        .map(|copies| copies[0])
        .collect()
}

/// [`distinct_accounts`] with every computer's copy of each account: the shown copy first, then
/// the other computers' copies in the published order.
///
/// CDXC:AgentProviders 2026-11-19 DECISION:
/// User (Q4198 A, the signed-out accounts page): the card and its popup have to know every
/// computer's copy, not only the one it shows. Since 2026-12-23 a card is only marked when the
/// account is signed out everywhere (app/titlebar/account_tile.rs).
pub(crate) fn distinct_account_copies(accounts: &[Value]) -> Vec<Vec<&Value>> {
    let saved = swap_logins();
    let swap_login = |hub: &Value| {
        HUB_COPY_YIELDS_TO_SWAP
            && hub["hub"] == true
            && (saved.iter().any(|login| same_login(login, hub))
                // A computer whose gxserver sends no `swapLogins` yet: its shown Swap rows.
                || accounts
                    .iter()
                    .any(|other| other["hub"] != true && same_login(other, hub)))
    };
    let mut shown: Vec<Vec<&Value>> = Vec::with_capacity(accounts.len());
    for account in accounts
        .iter()
        .filter(|account| !paused(account) && !swap_login(account))
    {
        let same = shown.iter().position(|copies| {
            let seen = copies[0];
            text(seen, "provider") == text(account, "provider")
                && !text(account, "id").is_empty()
                && text(seen, "id") == text(account, "id")
        });
        match same {
            None => shown.push(vec![account]),
            Some(index)
                if text(account, "titlebarMachine") == "local"
                    && text(shown[index][0], "titlebarMachine") != "local" =>
            {
                shown[index].insert(0, account);
            }
            Some(index) => shown[index].push(account),
        }
    }
    shown
}

/// Whether this copy of an account needs a sign-in on its computer: its saved login is dead or a
/// session on it reported "Login expired" (`loginRequired`, server/src/accounts/login_expired.rs),
/// the login now belongs to someone else (`identityChanged`), its login is missing there
/// (`unavailable`, server/src/accounts/endpoint_state.rs), or its reading says to reconnect it (a
/// Codex login stays `ready` when its read is refused). A copy whose computer's connection was
/// stopped (`connectionStopped`, [`flag_stopped_machine_accounts`]) does not: its state is from
/// before the connection ended, so it reads as a computer that can't be reached.
fn signed_out(account: &Value) -> bool {
    needs_sign_in(account) && account["signInIgnored"] != true
}

/// [`signed_out`] before the user's "Don't use on <computer>" (`signInIgnored`, gxserver's
/// `SavedAccount::sign_in_ignored`): a copy that needs a sign-in the user said it won't get.
fn needs_sign_in(account: &Value) -> bool {
    if account["connectionStopped"] == true || account["hub"] == true {
        return false;
    }
    if shows_only_usage(account) {
        // `unavailable` is only a failed read there (server/src/accounts/usage_only/mod.rs).
        return text(account, "status") == "loginRequired";
    }
    ghostex_gx_chat_core::menus::native_accounts::account_problem(account, now_ms() as i64)
        .is_some_and(|problem| problem.action.as_deref() == Some("Reconnect"))
}

/// A computer's accounts whose connection was stopped: they stay (an account only that computer
/// has keeps its card), but faded and never amber, until the computer answers again and its rows
/// are replaced (`refresh_titlebar_accounts`).
pub(crate) fn flag_stopped_machine_accounts(accounts: &mut [Value], machine: &str) {
    for account in accounts
        .iter_mut()
        .filter(|account| text(account, "titlebarMachine") == machine)
    {
        account["connectionStopped"] = json!(true);
        account["machineUnreachable"] = json!(true);
    }
}

/// How long a computer's reads may keep failing before its cards fade, even if only one failed.
const UNREACHABLE_FADE_AFTER_MS: f64 = 90_000.0;

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

/// Marks a computer's copy after a read of it failed. `counted` is whether this failure counts:
/// one per refresh, and none when that refresh's cached read already answered (a slow full read
/// is not a computer that can't be reached). The card fades only after two counted failures in a
/// row, or once failures have gone on for [`UNREACHABLE_FADE_AFTER_MS`], so one dropped read
/// doesn't flicker it.
fn note_failed_read(account: &mut Value, counted: bool, now: f64) {
    if counted {
        // Capped at 2, where the card fades: a computer that keeps failing changes nothing more,
        // so the sidebar doesn't redraw for it on every 30-second poll.
        let reads = (account["unreachableReads"].as_u64().unwrap_or(0) + 1).min(2);
        account["unreachableReads"] = json!(reads);
        if !account["unreachableSince"].is_number() {
            account["unreachableSince"] = json!(now);
        }
    }
    let reads = account["unreachableReads"].as_u64().unwrap_or(0);
    let long = account["unreachableSince"]
        .as_f64()
        .is_some_and(|since| now - since >= UNREACHABLE_FADE_AFTER_MS);
    if reads >= 2 || long {
        account["machineUnreachable"] = json!(true);
    }
}

/// A computer's name as the user saved it in Settings > Devices, or this computer's own name.
pub(crate) fn machine_label(machine: &str) -> String {
    if matches!(machine, "" | "local") {
        return crate::host_name::local_computer_name();
    }
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .and_then(|machines| machines.iter().find(|entry| text(entry, "id") == machine))
        .map(|entry| text(entry, "name").trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Another computer".to_string())
}

pub(crate) fn provider_label(provider: &str) -> &'static str {
    match provider {
        "codex" => "Codex",
        "cursor" => "Cursor",
        "antigravity" => "Antigravity",
        "copilot" => "Copilot",
        "grok" => "Grok Build",
        _ => "Claude",
    }
}

/// Whether no computer can use the account: every copy needs a sign-in.
fn signed_out_everywhere(copies: &[&Value]) -> bool {
    copies.iter().all(|copy| needs_sign_in(copy))
}

/// The tooltip of a card that has something to explain: signed out everywhere, or a reading whose
/// computer could not be reached. It lists every computer's copy.
///
/// CDXC:AgentProviders 2026-12-23 DECISION:
/// User: "Just about not being signed in on some computers, that's fine. It's not an issue if I'm
/// not signed on all of the accounts". A card signed out on some computers only has no mark and no
/// tooltip; its popup still lists the computers. A card without a problem keeps no tooltip (the
/// 2026-09-21 "please don't show tooltips for the account usage cards"). Supersedes the 2026-11-19
/// tooltip (Q4198 A) for a card signed out on another computer.
fn computers_tooltip(label: &str, copies: &[&Value], reading: &Value) -> Option<String> {
    let unreachable = |account: &Value| account["machineUnreachable"] == true;
    let everywhere = signed_out_everywhere(copies);
    if !everywhere && !unreachable(reading) {
        return None;
    }
    let mut lines = vec![format!(
        "{label} · {}",
        provider_label(text(copies[0], "provider"))
    )];
    for copy in copies {
        let state = if signed_out(copy) {
            "signed out"
        } else if needs_sign_in(copy) {
            "signed out, not used there"
        } else if unreachable(copy) && std::ptr::eq(*copy, reading) && readable(copy) {
            "can't reach it, showing its last reading"
        } else if unreachable(copy) {
            "can't reach it"
        } else {
            "signed in"
        };
        lines.push(format!(
            "{}: {state}",
            machine_label(text(copy, "titlebarMachine"))
        ));
    }
    if everywhere {
        lines.push("Click to sign in again.".into());
    }
    Some(lines.join("\n"))
}

/// The account the usage popup `key` opens on, with every computer's copy of it listed in
/// `signInComputers`: `{machine, name, here, shown, state}`, `state` being `signedOut`,
/// `ignored` (signed out, and the user said it isn't used there), `unreachable` or `signedIn`,
/// the card's first.
///
/// CDXC:AgentProviders 2026-11-20 DECISION:
/// User, of an amber card whose popup said nothing about it: "I see it's yellow so it's not
/// connected, but when I open it it doesn't say anything about this so I can fix it with 1 click".
/// The popup opens on the card's copy, so it has to be told how the account stands on every
/// computer to say where it is signed out, offer the sign-in there, and say where it is fine.
pub(crate) fn usage_popup_account(accounts: &[Value], key: &str) -> Option<Value> {
    let is_key = |account: &&Value| text(account, "titlebarKey") == key;
    let shown = accounts.iter().find(is_key)?;
    let copies = distinct_account_copies(accounts)
        .into_iter()
        .find(|copies| copies.iter().any(is_key))?;
    let computers: Vec<Value> = copies
        .iter()
        .map(|copy| {
            let machine = match text(copy, "titlebarMachine") {
                "" => "local",
                machine => machine,
            };
            let state = if signed_out(copy) {
                "signedOut"
            } else if needs_sign_in(copy) {
                "ignored"
            } else if copy["machineUnreachable"] == true {
                "unreachable"
            } else {
                "signedIn"
            };
            json!({
                "machine": machine,
                "name": machine_label(machine),
                "here": machine == "local",
                "shown": is_key(copy),
                "state": state,
            })
        })
        .collect();
    let mut account = shown.clone();
    let source = meter_reading(shown, &copies);
    if borrows_readings(source) && readable(source) {
        for field in ["usage", "usageUpdatedAt", "usageStale"] {
            account[field] = source[field].clone();
        }
        // Reconnect notices belong to the shown login, even when the reading changes.
        let machine = text(source, "titlebarMachine");
        // An account on a one-year token shows what another computer or a chat here read.
        if let Some(computer) = source["usageFrom"]["computer"].as_str() {
            account["readingFrom"] = json!(computer);
        } else if !matches!(machine, "" | "local") {
            account["readingFrom"] = json!(machine_label(machine));
        }
        account["readingKey"] = source["titlebarKey"].clone();
        account["signedOutHere"] = json!(
            copies
                .iter()
                .any(|copy| text(copy, "titlebarMachine") == "local" && signed_out(copy))
        );
        // A failed local poll must not describe a newer remote reading as old.
        if !std::ptr::eq(shown, source) && !needs_sign_in(shown) {
            account["usageError"] = source["usageError"].clone();
        }
        if source["machineUnreachable"] == true {
            account["readingOffline"] = json!(true);
            account["usageStale"] = json!(true);
        }
    }
    account["signInComputers"] = if on_hub(shown) {
        json!([])
    } else {
        json!(computers)
    };
    Some(account)
}

/// Whether new sessions of this copy's agent start on a CLIProxyAPI hub on its computer.
///
/// CDXC:AgentProviders 2026-12-14 DECISION:
/// User: "if we have hub configured and user is using it for connections please don't show this area at the top of usage since we login just once for all machines there in cliproxyapi hub". An agent whose new sessions start on a hub leaves out the pop-up's Computers card, and its card says nothing of another computer's signed-out copy (no card does since 2026-12-23).
fn on_hub(copy: &Value) -> bool {
    copy["providerOnHub"] == true
}

/// Whether a hub account's meter gives way to the Swap account of the same login (see
/// [`distinct_accounts`]); `false` shows both.
const HUB_COPY_YIELDS_TO_SWAP: bool = true;

/// Each computer's saved Claude Swap and Codex Swap logins that aren't turned off (`swapLogins`
/// of its accounts answer), shown in the sidebar or not: hiding a Swap account's meter must not
/// bring its hub twin's meter up instead.
fn swap_logins_by_machine()
-> &'static std::sync::Mutex<std::collections::BTreeMap<String, Vec<Value>>> {
    static LOGINS: OnceLock<std::sync::Mutex<std::collections::BTreeMap<String, Vec<Value>>>> =
        OnceLock::new();
    LOGINS.get_or_init(Default::default)
}

fn swap_logins() -> Vec<Value> {
    swap_logins_by_machine()
        .lock()
        .map(|logins| logins.values().flatten().cloned().collect())
        .unwrap_or_default()
}

/// Keeps `machine`'s Swap logins; whether they changed.
fn remember_swap_logins(machine: &str, logins: Vec<Value>) -> bool {
    let Ok(mut all) = swap_logins_by_machine().lock() else {
        return false;
    };
    all.insert(machine.to_string(), logins.clone()) != Some(logins)
}

/// A Swap login and a hub account are one login: same provider and email, and the same Codex
/// workspace when both name one.
pub(crate) fn same_login(login: &Value, hub: &Value) -> bool {
    let email = text(hub, "email");
    let (left, right) = (text(login, "workspace"), text(hub, "workspace"));
    !email.is_empty()
        && text(login, "provider") == text(hub, "provider")
        && text(login, "email").eq_ignore_ascii_case(email)
        && (left.is_empty() || right.is_empty() || left == right)
}

fn paused(account: &Value) -> bool {
    account["userDisabled"] == true || account["status"] == "disabled"
}

fn visible_meter(account: &Value) -> bool {
    account["registered"] == true && account["showInTitlebar"] == true && !paused(account)
}

fn titlebar_entry(account: &Value, machine: &str) -> Value {
    let mut account = account.clone();
    let key = machine
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    account["titlebarKey"] = json!(format!("account-{key}-{}", text(&account, "id")));
    account["titlebarMachine"] = json!(machine);
    account
}

/// The account logo the titlebar entry and the Account Usage popup draw, embedded once for both:
/// Codex's own artwork, and for Claude the agent logo (the same bytes the sidebar draws).
///
/// CDXC:AgentProviders 2026-09-09 WHY:
/// The Codex artwork matches the shared chat SVG; the old 100px SVG had internal padding that made its titlebar icon visibly smaller than Claude.
pub(crate) fn account_logo_svg(codex: bool) -> &'static str {
    if codex {
        include_str!("../../../assets/account-usage/codex.svg")
    } else {
        ghostex_gx_core::agent_logo_svg("claude").expect("the Claude agent logo")
    }
}

/// Whether the account only shows usage. A Grok Build one runs chats once a computer has several.
fn shows_only_usage(account: &Value) -> bool {
    let provider = text(account, "provider");
    usage_only_provider(provider) && (provider != "grok" || account["usageOnly"] == true)
}

/// The Cursor, Antigravity, Copilot and Grok Build accounts, whose tile lists each window
/// (server/src/accounts/usage_only/).
fn usage_only_provider(provider: &str) -> bool {
    matches!(provider, "cursor" | "antigravity" | "copilot" | "grok")
}

/// A usage-only provider's agent logo, in the chrome's ink where the artwork is plain white.
pub(crate) fn usage_only_icon(provider: &str) -> Arc<gpui::Image> {
    static ICONS: OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, bool), Arc<gpui::Image>>>,
    > = OnceLock::new();
    let light = CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
    let mut icons = ICONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    icons
        .entry((provider.to_string(), light))
        .or_insert_with(|| {
            let key = match provider {
                "cursor" => "cursor-cli",
                "antigravity" => "antigravity-cli",
                "grok" => "grok-build",
                other => other,
            };
            // Antigravity's logo keeps its brand blue, as in Settings > Accounts.
            let ink = match (key, light) {
                ("antigravity-cli", _) => "#749bff",
                (_, true) => "#333333",
                _ => "#edecec",
            };
            let svg = ghostex_gx_core::agent_logo_svg(key)
                .unwrap_or_default()
                .replace("currentColor", ink)
                .replace("fill=\"#fff\"", &format!("fill=\"{ink}\""));
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                svg.into_bytes(),
            ))
        })
        .clone()
}

fn icon(codex: bool) -> Arc<gpui::Image> {
    static CODEX: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    static CLAUDE: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    static CODEX_LIGHT: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    static CLAUDE_LIGHT: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    let light = CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
    let (slot, svg) = if codex {
        (
            if light { &CODEX_LIGHT } else { &CODEX },
            account_logo_svg(true),
        )
    } else {
        (
            if light { &CLAUDE_LIGHT } else { &CLAUDE },
            account_logo_svg(false),
        )
    };
    slot.get_or_init(|| {
        let svg = if light {
            if codex {
                svg.replace("#ffffff", "#285b8c")
            } else {
                svg.replace("#d97757", "#9c4328")
            }
        } else {
            svg.to_string()
        };
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Svg,
            svg.into_bytes(),
        ))
    })
    .clone()
}

/// The account's name as the user wants it shown: masked when Settings hides
/// account emails. Shared by the titlebar account popup and the New Thread picker.
pub(crate) fn account_display_name(account: &Value) -> String {
    // Screenshot mode names no account, only its slot (CDXC:ScreenshotMode 2026-12-16 in
    // app/screenshot_mode.rs).
    if crate::app::screenshot_mode::screenshot_mode_on() {
        return match text(account, "selector") {
            "" => "Account".to_string(),
            selector => format!("Account {selector}"),
        };
    }
    let name = text(account, "name");
    let effective = if matches!(text(account, "provider"), "antigravity" | "grok")
        && (name.trim().is_empty()
            || name.trim().eq_ignore_ascii_case("antigravity")
            || name.trim().eq_ignore_ascii_case("grok build"))
    {
        let email = text(account, "email").trim();
        if !email.is_empty() {
            email
        } else {
            "Signed in on this computer"
        }
    } else {
        name
    };
    account_display_text(effective)
}

/// CDXC:AgentProviders 2026-09-10 WHY: Account errors can include email addresses too; mask each address while preserving the surrounding explanation in native pickers and usage popups.
pub(crate) fn account_display_text(value: &str) -> String {
    let hidden = crate::app::screenshot_mode::account_emails_hidden();
    if !hidden {
        return value.to_string();
    }
    // Broadcast mode also hides keys, hosts and the other private values an account error can
    // hold (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
    if crate::app::screenshot_mode::screenshot_mode_on() {
        return crate::app::screenshot_mode::masked_string(value);
    }
    value
        .split_inclusive(char::is_whitespace)
        .map(|part| {
            let token = part.trim_end_matches(char::is_whitespace);
            let whitespace = &part[token.len()..];
            match token.split_once('@') {
                Some((local, domain)) if !local.is_empty() && !domain.is_empty() => {
                    let mut characters = local.chars();
                    let first = characters.next().unwrap();
                    let last = characters.last().map(|c| c.to_string()).unwrap_or_default();
                    format!("{first}•••{last}@•••••.•••{whitespace}")
                }
                _ => part.to_string(),
            }
        })
        .collect()
}

pub(crate) fn popup_account(account: &Value) -> Value {
    let mut account = account.clone();
    account["displayName"] = json!(account_display_name(&account));
    if let Some(error) = account["usageError"].as_str() {
        account["usageError"] = json!(account_display_text(error));
    }
    account
}

fn tile_numbers(account: &Value) -> Vec<String> {
    let windows = account["usage"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if usage_only_provider(text(account, "provider")) {
        // CDXC:AgentProviders 2026-11-07 DECISION:
        // User, with a screenshot of the sidebar's usage meters (Claude and Codex stacked "74%" over "0%", Gemini packed as "0/0%"): "pls make the gemini one 2 lines like the others". A usage-only provider draws one stacked "N%" line per window, in the order gxserver lists them (Gemini's 5h then 7d); Cursor's and Copilot's single Mo window stays one line. The tile has no tooltip (2026-09-21), so the window labels stay in the usage popup.
        // CDXC:AgentProviders 2026-11-08 DECISION:
        // CDXC:AgentProviders 2026-12-31 DECISION:
        // User (W1692, supersedes the 2026-11-08 rule that put the most used window of each length across every group on the tile): "I thought i didn't have any usage for antigravity but i actually had usage there (opus and sonnet)". One group's full limit hid the other's room. When the entry also lists model-scoped windows (Antigravity's Claude/GPT group, read from agy in server/src/accounts/usage_only/antigravity.rs), the tile shows two lines like Claude's and Codex's: the most used Gemini window on top, the most used Claude/GPT window below, so a used-up Gemini over a Claude/GPT with room reads at a glance. Without model windows each main window keeps its own line (2026-11-07). The usage popup still lists every window with its label and reset time.
        let (main, scoped): (Vec<&Value>, Vec<&Value>) =
            windows.iter().partition(|w| w["model"].is_null());
        let numbers = |group: &[&Value]| -> Vec<f64> {
            group
                .iter()
                .filter_map(|w| w["usedPercent"].as_f64())
                .collect()
        };
        if scoped.is_empty() {
            return numbers(&main).into_iter().map(tile_percent).collect();
        }
        let most_used = |group: &[&Value]| {
            numbers(group)
                .into_iter()
                .reduce(f64::max)
                .map(tile_percent)
        };
        return [most_used(&main), most_used(&scoped)]
            .into_iter()
            .flatten()
            .collect();
    }
    if text(account, "provider") == "codex" {
        let main: Vec<_> = windows.iter().filter(|w| w["model"].is_null()).collect();
        let session = main
            .iter()
            .find(|w| w["limitWindowSeconds"].as_i64() == Some(18000));
        let weekly = main.iter().find(|w| {
            w["limitWindowSeconds"]
                .as_i64()
                .is_some_and(|s| s >= 604800)
        });
        [session, weekly]
            .into_iter()
            .flatten()
            .filter_map(|w| w["usedPercent"].as_f64().map(tile_percent))
            .collect()
    } else {
        super::account_readings::limit_rows(windows, false)
            .into_iter()
            .take(2)
            .filter_map(|(row, _)| row)
            .filter_map(|w| w["usedPercent"].as_f64().map(tile_percent))
            .collect()
    }
}

/// One account's meter: the provider's logo with the account's letters on it and its two headline
/// numbers on the right, without any of the chrome its host puts around it.
pub(crate) struct GpuiAccountUsageMeter {
    pub(crate) id: ExtensionId,
    pub(crate) codex: bool,
    /// `claude`, `codex`, or a usage-only provider (`cursor`, `antigravity`, `copilot`).
    pub(crate) provider: String,
    pub(crate) indicator: Option<String>,
    pub(crate) fill: TileFill,
    /// A saved reset worth using now (`reset_worth_showing`).
    pub(crate) has_reset: bool,
    pub(crate) accessible_label: String,
    /// Only on a card with something to explain ([`computers_tooltip`]).
    pub(crate) tooltip: Option<String>,
}

/// A meter's letters and numbers.
pub(crate) const ACCOUNT_USAGE_BADGE_TEXT_SIZE: f32 =
    crate::app::window::native_modal_kit::UI_TEXT_MARK;

/// A meter's logo under the account's letters, the logo of an account without any (centred in the
/// same box, so the tiles line up), and the space between the box and what is on the right.
pub(crate) const ACCOUNT_USAGE_LOGO_SIZE: f32 =
    crate::app::window::native_modal_kit::LETTERED_MARK_SIZE;
const ACCOUNT_USAGE_PLAIN_LOGO_SIZE: f32 = 14.0;
pub(crate) const ACCOUNT_USAGE_GAP: f32 = 2.7;

/// The chrome the hosting surface wants around a meter. The meter renderer takes this
/// rather than reading the titlebar constants, so one implementation serves every host.
pub(crate) struct GpuiAccountUsageMeterHost {
    pub(crate) element_id_prefix: &'static str,
    pub(crate) anchor_key_prefix: &'static str,
    pub(crate) height: f32,
    pub(crate) padding_x: f32,
    pub(crate) corner_radius: f32,
    /// The meter's resting fill. Hosts that want the meters to read as cards pass a
    /// visible one; a transparent value leaves the meter on the host's own background.
    pub(crate) background: gpui::Hsla,
    pub(crate) hover_background: gpui::Hsla,
    /// The fill for the meter whose usage popup is open. It must stay distinct from the
    /// host's own hovered background rather than being swallowed by it.
    pub(crate) open_background: gpui::Hsla,
    /// The width of the cell the meter fills: a word too long for it is drawn as its icon.
    pub(crate) cell_width: f32,
    pub(crate) scale: f32,
    /// Set when the meters are drawn in a window other than the one their popup and menu belong
    /// to (the sidebar's frosted usage strip): presses are handed to that window.
    pub(crate) route: Option<GpuiAccountUsageMeterRoute>,
    /// The host's tooltip delay, for a card that has a tooltip.
    pub(crate) tooltip_delay: Duration,
}

/// Where a meter drawn in a frosted host window sends its presses: the window the account's usage
/// popup and menu belong to, and where the drawing window's content origin sits in it.
#[derive(Clone, Copy)]
pub(crate) struct GpuiAccountUsageMeterRoute {
    pub(crate) window: gpui::AnyWindowHandle,
    pub(crate) offset: gpui::Point<Pixels>,
}

impl GhostexGpuiApp {
    /// Re-places the open usage popup for its panel's measured `height`: above its tile, as tall
    /// as the content or the room there (CDXC:AgentProviders 2026-10-30 on
    /// `account_usage_popup_frame`). Moved where the platform can move a window, else resized.
    /// CDXC:AgentProviders 2026-12-13 WHY:
    /// The panel asks for its fit while its own popup window is being drawn (a deferred callback,
    /// or its render while the resets list folds), so reading or resizing that window failed
    /// silently: on Linux the popup kept its first estimate, 17px short on opening and unchanged
    /// when "More model limits" opened. The fit runs from a task, once the popup window is free.
    pub(crate) fn fit_account_usage_popup(
        &mut self,
        id: ExtensionId,
        height: f32,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |app, cx| {
                app.fit_account_usage_popup_now(id, height, cx)
            });
        })
        .detach();
    }

    fn fit_account_usage_popup_now(
        &mut self,
        id: ExtensionId,
        height: f32,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = GpuiTitlebarPopupKind::AccountUsage(id);
        let (Some(state), Some(main)) = (
            self.titlebar_popup_menu
                .as_ref()
                .filter(|state| state.kind == kind),
            self.main_window_handle,
        ) else {
            return;
        };
        let trigger = state.trigger_bounds;
        let Ok((frame, parent)) = cx.update_window(main, |_, window, _| {
            let screen = titlebar_popup_window_bounds_for_trigger_bounds(
                kind,
                trigger,
                height,
                titlebar_popup_menu_width(kind),
                window,
            );
            let origin = window.bounds().origin;
            (
                Bounds::new(screen.origin - origin, screen.size),
                crate::app::native_chat::child_window::window_native_view(window),
            )
        }) else {
            return;
        };
        // Drawn inside the main window, it takes that frame there (titlebar/in_window_popup.rs).
        if self.place_titlebar_popup_in_window(kind, frame, cx) {
            return;
        }
        let Some(popup) = self.titlebar_popup_window else {
            return;
        };
        let popup = gpui::AnyWindowHandle::from(popup);
        let current = popup.update(cx, |_, window, _| window.bounds().size).ok();
        if current == Some(frame.size) {
            return;
        }
        // Linux has no native parent view (`window_native_view` is None) but places the popup
        // relative to its owner by itself, so it moves as well as resizes and stays above the tile.
        let parent = parent
            .or(cfg!(all(target_os = "linux", not(ghostex_web))).then_some(std::ptr::null_mut()));
        let moved = parent.is_some_and(|parent| {
            crate::app::native_chat::child_window::move_child_window(popup, parent, frame, cx)
        });
        if !moved {
            let _ = popup.update(cx, |_, window, _| window.resize(frame.size));
        }
    }

    /// Shows the usage popup `id` once it has fitted itself: its glass and fade, on the next frame
    /// of the popup's own window.
    pub(crate) fn reveal_account_usage_popup(
        &mut self,
        id: ExtensionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.reveal_titlebar_popup(GpuiTitlebarPopupKind::AccountUsage(id), cx);
    }

    /// A usage notice's button: the popup closes and Settings > Accounts opens, on `reconnect`'s
    /// sign-in when it names an account, on `machine` (a remote computer's id) when it names one.
    pub(crate) fn open_accounts_from_usage_popup(
        &mut self,
        id: ExtensionId,
        reconnect: Option<String>,
        machine: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let popup = self.titlebar_popup_window.map(gpui::AnyWindowHandle::from);
        self.clear_gpui_titlebar_popup_from_window(GpuiTitlebarPopupKind::AccountUsage(id), cx);
        if let Some(popup) = popup {
            let _ = popup.update(cx, |_, window, _| window.remove_window());
        }
        self.open_gpui_settings_accounts_reconnect(
            reconnect.as_deref(),
            machine.as_deref(),
            None,
            cx,
        );
    }

    /// A computer row's settings button: the popup closes and Settings > Accounts opens on
    /// `account`'s page on `machine` (a remote computer's id), with no sign-in started.
    pub(crate) fn open_account_from_usage_popup(
        &mut self,
        id: ExtensionId,
        account: String,
        machine: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let popup = self.titlebar_popup_window.map(gpui::AnyWindowHandle::from);
        self.clear_gpui_titlebar_popup_from_window(GpuiTitlebarPopupKind::AccountUsage(id), cx);
        if let Some(popup) = popup {
            let _ = popup.update(cx, |_, window, _| window.remove_window());
        }
        self.open_gpui_settings_accounts_on(Some(&account), machine.as_deref(), false, None, cx);
    }

    /// The usage popup's Update Ghostex card: the popup closes, then this computer runs its own
    /// update check, or Settings > Updates opens on `machine` (another computer's id).
    pub(crate) fn update_ghostex_from_usage_popup(
        &mut self,
        id: ExtensionId,
        machine: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let popup = self.titlebar_popup_window.map(gpui::AnyWindowHandle::from);
        self.clear_gpui_titlebar_popup_from_window(GpuiTitlebarPopupKind::AccountUsage(id), cx);
        if let Some(popup) = popup {
            let _ = popup.update(cx, |_, window, _| window.remove_window());
        }
        if machine.is_empty() || machine == "local" {
            self.run_app_lifecycle_action("checkForUpdates", cx);
            return;
        }
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let open_message = json!({
            "initialTab": "updates",
            "initialMachineId": machine,
            "modal": modal.modal_id(),
            "type": "open",
            "latestSidebarStateMessage": sidebar_state_message.clone(),
        });
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, None, cx);
    }

    pub(crate) fn sync_titlebar_account_privacy(&self, cx: &mut gpui::Context<Self>) {
        let Some(GpuiTitlebarPopupKind::AccountUsage(id)) =
            self.titlebar_popup_menu.as_ref().map(|state| state.kind)
        else {
            return;
        };
        let Some(account) = usage_popup_account(&self.titlebar_accounts, id.as_str()) else {
            return;
        };
        let account = popup_account(&account);
        if let Some(view) = self.in_window_popup_view() {
            view.update(cx, |popup, cx| popup.update_account_usage(account, cx));
        } else if let Some(popup) = self.titlebar_popup_window {
            let _ = popup.update(cx, |popup, _, cx| popup.update_account_usage(account, cx));
        }
    }

    fn reconcile_usage_popup(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if let Some(GpuiTitlebarPopupKind::AccountUsage(id)) =
            self.titlebar_popup_menu.as_ref().map(|state| state.kind)
        {
            if usage_popup_account(&self.titlebar_accounts, id.as_str()).is_some() {
                self.sync_titlebar_account_privacy(cx);
            } else {
                self.close_gpui_titlebar_popup(None, window, cx);
            }
        }
    }

    /// An account's sidebar meter changed in Settings: shown, hidden, or (`added`) just added.
    ///
    /// CDXC:Sidebar 2026-11-05 DECISION:
    /// User: "we should show the account usage pinned when a new account is added to it so ppl know where th account got aded". An account added in Settings > Accounts pins the sidebar's account usage strip, even after the user unpinned it; the pin is saved as usual, so unpinning again is remembered until the next account is added.
    pub(crate) fn update_titlebar_account_from_ui(
        &mut self,
        message: &Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = text(message, "machineId");
        let account = &message["account"];
        if machine != "local" && !self.remote_gxserver_connections.contains_key(machine) {
            return;
        }
        if !matches!(
            text(account, "provider"),
            "claude" | "codex" | "cursor" | "antigravity" | "copilot" | "grok"
        ) || account["registered"] != true
        {
            return;
        }
        let account = titlebar_entry(account, machine);
        let Some(id) = ExtensionId::new(text(&account, "titlebarKey")) else {
            return;
        };
        self.titlebar_accounts_revision = self.titlebar_accounts_revision.wrapping_add(1);
        self.titlebar_accounts
            .retain(|a| text(a, "titlebarKey") != id.as_str());
        if visible_meter(&account) {
            self.titlebar_accounts.push(account);
            if message["added"] == true && !self.sidebar_usage_visible {
                self.sidebar_usage_visible = true;
                self.persist_shell_layout_state();
            }
        }
        self.reconcile_usage_popup(window, cx);
        self.refresh_titlebar_accounts(cx);
        cx.notify();
    }

    /// CDXC:AgentProviders 2026-10-23 WHY:
    /// The meters are only seen in a shown window, so a minimized or covered window skips the 30-second refresh (two gxserver reads per machine) and refreshes once as soon as it is shown again.
    pub(crate) fn start_titlebar_account_polling(&mut self, cx: &mut gpui::Context<Self>) {
        self.refresh_titlebar_accounts(cx);
        let skipped = Rc::new(Cell::new(false));
        if let Some(main) = self.main_window_handle {
            let app = cx.weak_entity();
            let skipped = skipped.clone();
            // Deferred: the window is still being opened while the app is built.
            gpui::App::defer(cx, move |cx| {
                let _ = main.update(cx, |_, window, _| {
                    window
                        .observe_window_visibility(move |visibility, _, cx| {
                            if visibility.is_visible() && skipped.replace(false) {
                                let _ = app.update(cx, |app, cx| app.refresh_titlebar_accounts(cx));
                            }
                        })
                        .detach();
                });
            });
        }
        cx.spawn(async move |this, cx| {
            let mut last_poll = now_ms() as i64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let Ok(main) = this.read_with(cx, |this, _| this.main_window_handle) else {
                    break;
                };
                let hidden = main
                    .and_then(|main| {
                        cx.update_window(main, |_, window, _| !window.is_visible())
                            .ok()
                    })
                    .unwrap_or(false);
                if hidden {
                    skipped.set(true);
                    continue;
                }
                if this
                    .update(cx, |this, cx| {
                        // A cached reading can stay identical for hours. Advance the countdown
                        // on the existing visible-window poll, including the tick past reset.
                        let now = now_ms() as i64;
                        if this.titlebar_accounts.iter().any(|account| {
                            blocked_lines(account, last_poll) != blocked_lines(account, now)
                        }) {
                            this.notify_native_sidebar(cx);
                        }
                        last_poll = now;
                        this.refresh_titlebar_accounts(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// CDXC:AgentProviders 2026-09-09 WHY:
    /// Show saved identities before polling usage, and publish each machine independently so a slow helper or offline remote cannot hide local accounts at startup.
    /// Usage still comes from gxserver's shared discovery cache.
    pub(crate) fn refresh_titlebar_accounts(&mut self, cx: &mut gpui::Context<Self>) {
        self.poll_titlebar_accounts(false, cx);
    }

    // CDXC:AgentProviders 2026-12-21 DECISION: Opening Claude usage asks every connected
    // computer for its latest reading. Use the server's throttled refresh, not readUsageNow,
    // which launches a Claude terminal. A poll started before opening must not win the race.
    pub(super) fn refresh_opened_claude_usage(&mut self, cx: &mut gpui::Context<Self>) {
        self.titlebar_accounts_revision = self.titlebar_accounts_revision.wrapping_add(1);
        self.poll_titlebar_accounts(true, cx);
    }

    fn poll_titlebar_accounts(&mut self, refresh: bool, cx: &mut gpui::Context<Self>) {
        let revision = self.titlebar_accounts_revision;
        let mut targets = vec![("local".to_string(), None)];
        targets.extend(
            self.remote_gxserver_connections
                .iter()
                .map(|(id, connection)| (id.clone(), Some(connection.request_target()))),
        );
        for (machine, target) in targets {
            // A slow poll from before Pause must neither delay nor overwrite the saved
            // change. Only the latest reader owns this computer's in-flight marker.
            if self
                .titlebar_accounts_refresh_in_flight
                .insert(machine.clone(), revision)
                == Some(revision)
            {
                continue;
            }
            cx.spawn(async move |this, cx| {
                // The fade's debounce (`note_failed_read`): whether this refresh's cached read
                // answered, and whether one of its failures was counted already.
                let mut cached_answered = false;
                let mut failure_counted = false;
                for &cached_only in if refresh { &[false][..] } else { &[true, false][..] } {
                    if !cached_only && !this.read_with(cx, |this, _| this.titlebar_accounts_revision == revision).unwrap_or(false) {
                        break;
                    }
                    let target = target.clone();
                    let result = cx.background_executor().spawn(async move {
                        let params = json!({"operation":"titlebar", "cachedOnly":cached_only, "refresh":refresh});
                        match target {
                            Some(target) => gpui_remote_gxserver_rpc_result(&target, "/api/agentAccounts", &params, Duration::from_secs(60)),
                            None => gpui_gxserver_rpc_result("/api/agentAccounts", &params, Duration::from_secs(60)),
                        }
                    }).await;
                    let count_failure = result.is_err() && !cached_answered && !failure_counted;
                    failure_counted |= count_failure;
                    cached_answered |= cached_only && result.is_ok();
                    if this.update_in(cx, |this, window, cx| {
                        if this.titlebar_accounts_revision != revision {
                            return;
                        }
                        // Most refreshes return what is already shown; only a change redraws the window.
                        let previous_accounts = this.titlebar_accounts.clone();
                        let mut logins_changed = false;
                        match result {
                            // A computer whose connection stopped while this read was out: its
                                // rows stay flagged (`flag_stopped_machine_accounts`).
                                Ok(_) if machine != "local" && !this.remote_gxserver_connections.contains_key(&machine) => return,
                            Ok(result) => {
                                // The Limits cards' saved order is this computer's (limits_order.rs).
                                if machine == "local" {
                                    this.flow_space_look_for_added(cx);
                                    let order = result["limitsOrder"].as_array().map(|keys| {
                                        keys.iter().filter_map(|key| key.as_str().map(str::to_string)).collect::<Vec<_>>()
                                    });
                                    if order != this.titlebar_limits_order {
                                        this.titlebar_limits_order = order;
                                        cx.notify();
                                    }
                                }
                                logins_changed = remember_swap_logins(
                                    &machine,
                                    result["swapLogins"].as_array().cloned().unwrap_or_default(),
                                );
                                this.titlebar_accounts.retain(|a| text(a, "titlebarMachine") != machine);
                                // The usage-only accounts (Antigravity, Cursor, Copilot) and the CLIProxyAPI hub
                                // accounts (server/src/accounts/hub/sidebar.rs) come under their own keys. A
                                // retired one an older computer still sends (Gemini) is not shown.
                                for account in ["accounts", "usageAccounts", "hubAccounts"].into_iter()
                                    .flat_map(|key| result[key].as_array().into_iter().flatten())
                                    .filter(|a| visible_meter(a))
                                    .filter(|a| a["usageOnly"] != true || usage_only_provider(text(a, "provider"))) {
                                    let mut entry = titlebar_entry(account, &machine);
                                    // A hub account's usage history is the hub's, which Ghostex doesn't keep.
                                    entry["usageHistory"] = result.get("usageHistory")
                                        .filter(|_| account["hub"] != true)
                                        .map(|history| history[text(account, "provider")].clone())
                                        .unwrap_or_else(|| json!({"status":"unavailable"}));
                                    entry["providerAccountCount"] = result["accountCounts"][text(account, "provider")].clone();
                                    // New sessions of this agent start on a CLIProxyAPI hub there, which signs in
                                    // once for every computer: the pop-up's Computers card leaves it out.
                                    entry["providerOnHub"] = json!(result["hubProviders"].as_array().is_some_and(|providers| {
                                        providers.iter().any(|provider| provider.as_str() == Some(text(account, "provider")))
                                    }));
                                    this.titlebar_accounts.push(entry);
                                }
                            }
                            Err(_) => {
                                let now = now_ms();
                                for account in this.titlebar_accounts.iter_mut().filter(|a| text(a, "titlebarMachine") == machine) {
                                    account["usageError"] = json!("Could not refresh account usage. Showing the last received snapshot.");
                                    account["usageStale"] = json!(true);
                                    note_failed_read(account, count_failure, now);
                                }
                            }
                        }
                        this.titlebar_accounts.sort_by(|a, b| text(a,"titlebarMachine").cmp(text(b,"titlebarMachine"))
                            .then(text(a,"provider").cmp(text(b,"provider")))
                            .then((a["hub"] == true).cmp(&(b["hub"] == true)))
                            .then(text(a,"selector").parse::<u64>().unwrap_or(0).cmp(&text(b,"selector").parse::<u64>().unwrap_or(0))));
                        if this.titlebar_accounts == previous_accounts && !logins_changed {
                            return;
                        }
                        this.reconcile_usage_popup(window, cx);
                        cx.notify();
                    }).is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |this, _| {
                    if this.titlebar_accounts_refresh_in_flight.get(&machine) == Some(&revision) {
                        this.titlebar_accounts_refresh_in_flight.remove(&machine);
                    }
                });
            }).detach();
        }
    }

    /// Whether there is an account whose usage the sidebar shows. Screenshot mode hides the tiles
    /// and changes nothing here.
    pub(crate) fn has_account_usage(&self) -> bool {
        !self.titlebar_accounts.is_empty()
    }

    /// Every account the user asked to see, in the order gxserver publishes them, once each; none
    /// in screenshot mode, which hides the account tiles (CDXC:ScreenshotMode 2026-12-16 in
    /// app/screenshot_mode.rs).
    pub(crate) fn account_usage_meters(&self) -> Vec<GpuiAccountUsageMeter> {
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return Vec::new();
        }
        distinct_account_copies(&self.titlebar_accounts)
            .into_iter()
            .filter_map(|copies| {
                let account = copies[0];
                let id = ExtensionId::new(text(account, "titlebarKey"))?;
                let provider = text(account, "provider");
                let codex = provider == "codex";
                let indicator = match text(account, "indicator") {
                    "" => text(account, "selector"),
                    value => value,
                };
                let indicator =
                    (!indicator.is_empty() && indicator != "-").then(|| indicator.to_string());
                let label = indicator
                    .clone()
                    .unwrap_or_else(|| account_display_name(account));
                let reading = meter_reading(account, &copies);
                let mut tooltip = computers_tooltip(&label, &copies, reading);
                let now = now_ms() as i64;
                let outdated = reading["usageStale"] == true
                    || (provider == "claude" && super::account_readings::overdue(reading, now));
                let fill = tile_fill(
                    signed_out_everywhere(&copies),
                    blocked_lines(reading, now)
                        .map(Vec::from)
                        .unwrap_or_else(|| tile_numbers(reading)),
                    reading["machineUnreachable"] == true,
                    outdated,
                    text(reading, "status") == "loading",
                );
                let mut explain = |line: String| {
                    let message = tooltip
                        .get_or_insert_with(|| format!("{label} · {}", provider_label(provider)));
                    message.push('\n');
                    message.push_str(&line);
                };
                match &fill {
                    TileFill::Numbers { .. } if outdated => {
                        explain("Showing older usage. Open to refresh.".into())
                    }
                    TileFill::Word(TileWord::NoUsage) => {
                        explain(match text(reading, "usageError") {
                            "" => "No usage to show for this account.".into(),
                            error => account_display_text(error),
                        })
                    }
                    _ => {}
                }
                let has_reset = reset_worth_showing(account, reading, &fill, now);
                if has_reset {
                    explain("A limit reset is saved. Click to use it.".into());
                }
                let mut accessible_label = tooltip
                    .clone()
                    .unwrap_or_else(|| format!("{label} · {}", provider_label(provider)));
                match &fill {
                    TileFill::Numbers { lines, .. } => {
                        for line in lines {
                            accessible_label.push_str(", ");
                            accessible_label.push_str(line);
                        }
                    }
                    TileFill::Loading => accessible_label.push_str(", loading usage"),
                    TileFill::Word(word) => {
                        accessible_label.push_str(", ");
                        accessible_label.push_str(&word.label());
                    }
                }
                Some(GpuiAccountUsageMeter {
                    id,
                    codex,
                    provider: provider.to_string(),
                    indicator,
                    fill,
                    has_reset,
                    accessible_label,
                    tooltip,
                })
            })
            .collect()
    }

    /// CDXC:AgentProviders 2026-09-20 DECISION:
    /// User: the account usage meters live at the bottom of the sidebar, not in the titlebar; this supersedes the 2026-09-13 rule that placed them before the extension buttons in the titlebar strip.
    /// A meter still opens its account's usage popup.
    /// CDXC:AgentProviders 2026-12-24 DECISION:
    /// User: "we moved the number/letters outside of the icon and it's not nice. same in the bottom of sidebar". The account's letters are centred on a 19.2px logo faded to 30%, and the numbers line up on the tile's right edge (Q2389 A), so an account without numbers lines up too. Letters and numbers share the chat indicator's monospace font; Claude keeps its label color, Codex uses #7db8fb. Labels accept up to two letters or digits; - hides the label and an empty setting uses the slot number. Supersedes the small logo with the letters beside it of 2026-12-23.
    /// SEE-ALSO: apps/desktop/src/app/native_chat/option_pills.rs, settings_modal/tabs/accounts/widgets.rs `account_mark`, the phone's src/chat/native/composer/OptionPills.tsx.
    /// The host owns the geometry so the meter has one implementation wherever it is drawn.
    pub(crate) fn render_account_usage_meter(
        &self,
        meter: &GpuiAccountUsageMeter,
        host: &GpuiAccountUsageMeterHost,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        let account_id = meter.id;
        let open = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::AccountUsage(account_id));
        let anchor_state = window.use_keyed_state(
            format!("{}-{}", host.anchor_key_prefix, account_id.as_str()),
            cx,
            |_, _| GpuiTitlebarPopupAnchorState::default(),
        );
        let anchor_bounds = anchor_state.read(cx).bounds;
        let trigger_bounds = anchor_state
            .read(cx)
            .trigger_bounds_captured
            .then_some(anchor_bounds);
        let scale = host.scale;
        let icon_image = if usage_only_provider(&meter.provider) {
            usage_only_icon(&meter.provider)
        } else {
            icon(meter.codex)
        };
        let indicator = meter.indicator.clone();
        let indicator_color = if meter.codex {
            chrome_color(0x7db8fb, 0x285b8c)
        } else {
            chrome_color(0xa4a8af, 0x9c4328)
        };
        let badge_color = chrome_color(0xb9b9b9, 0x404040);
        let base = crate::app::helpers::titlebar_background();
        let ring = base.blend(if open {
            host.open_background
        } else {
            host.background
        });
        let hover_ring = base.blend(if open {
            host.open_background
        } else {
            host.hover_background
        });
        let card_group = format!("{}-{}", host.element_id_prefix, account_id.as_str());
        let tooltip = meter.tooltip.clone();
        let tooltip_delay = host.tooltip_delay;
        let hover_background = host.hover_background;
        let open_background = host.open_background;
        let route = host.route;

        let logo = match indicator {
            Some(letters) => crate::app::window::native_modal_kit::lettered_mark(
                img(icon_image).size(px(ACCOUNT_USAGE_LOGO_SIZE * scale)),
                letters,
                indicator_color.into(),
                ACCOUNT_INDICATOR_FONT_FAMILY,
                scale,
            ),
            None => div()
                .relative()
                .flex_shrink_0()
                .size(px(ACCOUNT_USAGE_LOGO_SIZE * scale))
                .flex()
                .items_center()
                .justify_center()
                .child(img(icon_image).size(px(ACCOUNT_USAGE_PLAIN_LOGO_SIZE * scale))),
        }
        .when(meter.has_reset, |logo| {
            // Far enough into the corner that its disc clears the second letter.
            logo.child(
                div()
                    .absolute()
                    .right(px(-5.0 * scale))
                    .bottom(px(-3.4 * scale))
                    .rounded_full()
                    .bg(ring)
                    .group_hover(card_group.clone(), move |badge| badge.bg(hover_ring))
                    .child(
                        svg()
                            .path("titlebar/rotate-clockwise.svg")
                            .size(px(9.5 * scale))
                            .text_color(badge_color),
                    ),
            )
        });
        let text_size = px(ACCOUNT_USAGE_BADGE_TEXT_SIZE * scale);
        let room = host.cell_width
            - 2.0 * host.padding_x
            - (ACCOUNT_USAGE_LOGO_SIZE + ACCOUNT_USAGE_GAP) * scale;
        let fill = match &meter.fill {
            TileFill::Numbers { lines, faded } => v_flex()
                .items_end()
                .line_height(text_size)
                .whitespace_nowrap()
                .when(*faded, |this| this.opacity(0.45))
                .children(lines.iter().take(2).map(|line| {
                    let space = room - if meter.has_reset { 5.0 * scale } else { 0.0 };
                    let shown = super::account_tile::fit_tile_line(line, |value| {
                        crate::app::native_chat::fonts::label_width(
                            value,
                            ACCOUNT_INDICATOR_FONT_FAMILY,
                            FontWeight::SEMIBOLD,
                            ACCOUNT_USAGE_BADGE_TEXT_SIZE * scale,
                            cx,
                        ) <= space
                    });
                    div().child(shown)
                }))
                .into_any_element(),
            TileFill::Loading => v_flex()
                .items_end()
                .gap(px(4.5 * scale))
                .children((0..2).map(|_| {
                    div()
                        .w(px(22.0 * scale))
                        .h(px(4.5 * scale))
                        .rounded_full()
                        .bg(chrome_ink().opacity(0.13))
                }))
                .into_any_element(),
            TileFill::Word(word) => {
                let label = word.label();
                let style = window.text_style();
                let width = window
                    .text_system()
                    .shape_line(
                        label.clone(),
                        text_size,
                        &[gpui::TextRun {
                            len: label.len(),
                            font: gpui::Font {
                                weight: FontWeight::MEDIUM,
                                ..style.font()
                            },
                            color: style.color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                        None,
                    )
                    .width;
                if f32::from(width) <= room {
                    div()
                        .whitespace_nowrap()
                        .font_family(style.font_family)
                        .font_weight(FontWeight::MEDIUM)
                        .child(label)
                        .into_any_element()
                } else {
                    svg()
                        .path(word.icon())
                        .size(px(14.0 * scale))
                        .text_color(badge_color)
                        .into_any_element()
                }
            }
        };

        div()
            .id(format!(
                "{}-{}",
                host.element_id_prefix,
                account_id.as_str()
            ))
            .role(gpui::Role::Button)
            .aria_label(meter.accessible_label.clone())
            .group(card_group)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .relative()
            .flex()
            .h(px(host.height))
            .px(px(host.padding_x))
            .rounded(px(host.corner_radius))
            .items_center()
            .gap(px(ACCOUNT_USAGE_GAP * scale))
            .text_size(text_size)
            .font_family(ACCOUNT_INDICATOR_FONT_FAMILY)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(badge_color)
            .cursor_default()
            .bg(host.background)
            .when(open, |this| this.bg(open_background))
            .hover(move |this| {
                if open {
                    this.bg(open_background)
                } else {
                    this.bg(hover_background)
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    let Some(trigger_bounds) = trigger_bounds else {
                        window.request_animation_frame();
                        return;
                    };
                    if let Some(route) = route {
                        let app = cx.entity();
                        let bounds =
                            Bounds::new(trigger_bounds.origin + route.offset, trigger_bounds.size);
                        cx.defer(move |cx| {
                            let _ = route.window.update(cx, |_, window, cx| {
                                app.update(cx, |app, cx| {
                                    app.open_titlebar_account_usage(account_id, bounds, window, cx)
                                })
                            });
                        });
                        return;
                    }
                    this.open_titlebar_account_usage(account_id, trigger_bounds, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if let Some(route) = route {
                        let app = cx.entity();
                        let position = event.position + route.offset;
                        cx.defer(move |cx| {
                            let _ = route.window.update(cx, |_, window, cx| {
                                app.update(cx, |app, cx| {
                                    app.show_gpui_titlebar_account_menu(position, window, cx)
                                })
                            });
                        });
                        return;
                    }
                    this.show_gpui_titlebar_account_menu(event.position, window, cx);
                }),
            )
            /*
            CDXC:AgentProviders 2026-09-20 WHY:
            A press that lands on a meter opens that account's usage popup and then
            swallows its click, so the sidebar's double-click-to-create-session cannot
            fire on a meter. The mouse-down still bubbles, so the sidebar menu closes as
            it does for every other sidebar click.
            */
            .on_click(cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.stop_propagation()))
            // CDXC:AgentProviders 2026-09-21 DECISION: "please don't show tooltips for the account usage cards at the bottom of the gpui sidebar". A press opens the account's usage popup, which says everything the tooltip did.
            // A card with something to explain has one (`computers_tooltip`): an account signed out everywhere, a computer it can't reach, why it has no numbers.
            .when_some(tooltip, |this, tooltip| {
                this.managed_discrete_tooltip_with_placement(
                    ManagedTooltipPlacement::Auto,
                    tooltip_delay,
                    move |window, cx| {
                        crate::app::native_sidebar::tooltips::compact_card_tooltip(
                            tooltip.clone(),
                            260.0,
                            window,
                            cx,
                        )
                    },
                )
            })
            .on_prepaint({
                let anchor_state = anchor_state.clone();
                move |bounds, window, cx| {
                    let request_frame = anchor_state.update(cx, |state, _| {
                        let changed = !state.trigger_bounds_captured || state.bounds != bounds;
                        state.bounds = bounds;
                        state.trigger_bounds_captured = true;
                        changed
                    });
                    if request_frame {
                        window.request_animation_frame();
                    }
                }
            })
            .child(logo)
            .child(div().ml_auto().flex_shrink_0().child(fill))
            .into_any_element()
    }

    /// CDXC:Titlebar 2026-09-12 DECISION:
    /// User: clicking an open usage button again closes its dropdown; clicking away, including in Session Chat, dismisses Usage and Tips.
    pub(crate) fn open_titlebar_account_usage(
        &mut self,
        id: ExtensionId,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = GpuiTitlebarPopupKind::AccountUsage(id);
        if !self
            .titlebar_accounts
            .iter()
            .any(|account| text(account, "titlebarKey") == id.as_str())
        {
            return;
        }
        let opening = !self.titlebar_popup_menu_open(kind);
        let previous_focus = window.focused(cx);
        self.set_gpui_titlebar_popup_open(kind, opening, Some(trigger_bounds), window, cx);
        if opening {
            // Drawn inside the window the panel keeps the focus it took (titlebar/in_window_popup.rs);
            // the root's handle only forwards keys to a popup in a window of its own.
            if self.titlebar_popup_in_window.is_none() {
                self.titlebar_dropdown_previous_focus_handle = previous_focus;
                self.titlebar_dropdown_focus_handle.focus(window, cx);
            }
            #[cfg(target_os = "macos")]
            {
                self.begin_programmatic_focus();
                unsafe extern "C" {
                    fn GhostexGpuiBeginUsageKeyboardFocus(view: *mut std::ffi::c_void);
                }
                unsafe { GhostexGpuiBeginUsageKeyboardFocus(self.parent_ns_view) };
                // CDXC:FocusRouting 2026-09-12 WHY:
                // Leaving this guard active suppresses later real CEF clicks, preventing chat clicks from dismissing Usage and Tips.
                self.end_programmatic_focus();
            }
            #[cfg(target_os = "windows")]
            cef::focus_gpui_root_view(self.parent_ns_view);
        }
    }

    /// CDXC:FocusRouting 2026-09-14 WHY:
    /// Restoring chat focus when Usage closes queues a responder event that can arrive after another dropdown opens and dismiss it as an outside click. Mark only the restoration as programmatic so real outside clicks still dismiss dropdowns.
    pub(crate) fn restore_account_usage_keyboard_focus(&mut self) {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn GhostexGpuiEndUsageKeyboardFocus(view: *mut std::ffi::c_void);
            }
            self.begin_programmatic_focus();
            unsafe { GhostexGpuiEndUsageKeyboardFocus(self.parent_ns_view) };
            self.end_programmatic_focus();
        }
    }

    /// CDXC:AgentProviders 2026-09-12 WHY:
    /// Native titlebar panels keep the main window active; route usage keyboard controls to their owning popup so Tab and Space cannot operate the underlying chat.
    ///
    /// CDXC:Titlebar 2026-12-11 WHY:
    /// Issue #1570: the key was handed to the popup through its typed handle while the app was still handling it, which holds the popup's root and the app. The popup's own key actions (Escape's cancel, its rows) then updated the root again ("cannot update GpuiTitlebarPopupWindow while it is already being updated") and its panel read the app back. The key now reaches the popup once the app's update has ended, through the window handle, which does not hold the root.
    pub(crate) fn forward_account_usage_key(
        &self,
        event: &gpui::KeyDownEvent,
        cx: &mut gpui::Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform
            || modifiers.control
            || modifiers.alt
            || !matches!(
                event.keystroke.key.as_str(),
                "tab" | "enter" | "space" | "up" | "down" | "pageup" | "pagedown" | "home" | "end"
            )
        {
            return;
        }
        if let Some(popup) = self.titlebar_popup_window {
            let popup = gpui::AnyWindowHandle::from(popup);
            let event = event.clone();
            cx.defer(move |cx| {
                let _ = popup.update(cx, |_, window, cx| {
                    window.dispatch_event(gpui::PlatformInput::KeyDown(event), cx);
                });
            });
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(machine: &str, provider: &str, id: &str, name: &str) -> Value {
        titlebar_entry(
            &json!({"provider": provider, "id": id, "name": name, "registered": true, "showInTitlebar": true}),
            machine,
        )
    }

    fn shown(accounts: &[Value]) -> Vec<(String, String)> {
        distinct_accounts(accounts)
            .into_iter()
            .map(|account| {
                (
                    text(account, "titlebarMachine").to_string(),
                    text(account, "name").to_string(),
                )
            })
            .collect()
    }

    /// W1692: a used-up Gemini must not hide the Claude/GPT room left on the same Antigravity tile.
    #[test]
    fn an_antigravity_tile_shows_gemini_over_claude() {
        let both = with(
            account("local", "antigravity", "antigravity", "A"),
            "usage",
            json!([
                {"id": "fiveHour", "usedPercent": 40, "limitWindowSeconds": 18000},
                {"id": "sevenDay", "usedPercent": 100, "limitWindowSeconds": 604800},
                {"id": "3p-5h", "model": "Claude/GPT", "usedPercent": 12, "limitWindowSeconds": 18000},
                {"id": "3p-weekly", "model": "Claude/GPT", "usedPercent": 30, "limitWindowSeconds": 604800},
            ]),
        );
        assert_eq!(tile_numbers(&both), ["100%", "30%"]);
        let gemini_only = with(
            account("local", "antigravity", "antigravity", "A"),
            "usage",
            json!([
                {"id": "fiveHour", "usedPercent": 40, "limitWindowSeconds": 18000},
                {"id": "sevenDay", "usedPercent": 100, "limitWindowSeconds": 604800},
            ]),
        );
        assert_eq!(tile_numbers(&gemini_only), ["40%", "100%"]);
    }

    /// The user's sidebar on 2026-10-30: MS and ST are signed in here and on the Windows machine.
    #[test]
    fn an_account_signed_in_on_two_machines_shows_once() {
        let windows = "remote-mvb5laq3-4aol2";
        let accounts = vec![
            account("local", "claude", "claude-sp", "SP"),
            account("local", "claude", "claude-ms", "MS"),
            account("local", "claude", "claude-st", "ST"),
            account("local", "codex", "codex-sp", "SP"),
            account(windows, "claude", "claude-ms", "MS"),
            account(windows, "claude", "claude-st", "ST"),
            account(windows, "claude", "claude-other", "OT"),
        ];
        assert_eq!(
            shown(&accounts),
            [
                ("local", "SP"),
                ("local", "MS"),
                ("local", "ST"),
                ("local", "SP"),
                (windows, "OT"),
            ]
            .map(|(machine, name)| (machine.to_string(), name.to_string()))
        );
    }

    fn with(mut account: Value, key: &str, value: Value) -> Value {
        account[key] = value;
        account
    }

    fn tooltip(accounts: &[Value]) -> Option<String> {
        let copies = distinct_account_copies(accounts).remove(0);
        computers_tooltip("ST", &copies, meter_reading(copies[0], &copies))
    }

    fn everywhere(accounts: &[Value]) -> bool {
        signed_out_everywhere(&distinct_account_copies(accounts).remove(0))
    }

    #[test]
    fn an_account_signed_out_on_its_only_computer_asks_to_sign_in() {
        let here = account("local", "claude", "claude-st", "ST");
        for (key, value) in [
            ("status", json!("loginRequired")),
            // Its saved login is missing here, synced or not.
            ("status", json!("unavailable")),
        ] {
            let here = with(here.clone(), key, value);
            assert!(everywhere(&[here.clone()]));
            assert_eq!(
                tooltip(&[here]),
                Some(format!(
                    "ST · Claude\n{}: signed out\nClick to sign in again.",
                    crate::host_name::local_computer_name()
                ))
            );
        }
        // A failed read of a usage-only account is not a sign-out.
        let cursor = with(
            account("local", "cursor", "cursor-1", "G"),
            "status",
            json!("unavailable"),
        );
        assert!(!everywhere(&[cursor]));
    }

    /// Signed out on one computer, fine on the other: nothing to say, whichever is shown.
    #[test]
    fn signed_out_on_some_computers_is_not_a_problem() {
        for (here, there) in [("ready", "loginRequired"), ("unavailable", "ready")] {
            let accounts = vec![
                with(
                    account("remote-a", "codex", "codex-st", "ST"),
                    "status",
                    json!(there),
                ),
                with(
                    account("local", "codex", "codex-st", "ST"),
                    "status",
                    json!(here),
                ),
            ];
            assert!(!everywhere(&accounts));
            assert_eq!(tooltip(&accounts), None);
        }
    }

    #[test]
    fn a_codex_tile_borrows_another_computers_reading() {
        let there = with(
            with(
                account("remote-a", "codex", "codex-st", "ST"),
                "usage",
                json!([{"usedPercent": 91, "limitWindowSeconds": 604800}]),
            ),
            "usageUpdatedAt",
            json!("2026-12-23T13:29:54Z"),
        );
        let here = with(
            account("local", "codex", "codex-st", "ST"),
            "status",
            json!("unavailable"),
        );
        let accounts = [here, there];
        let copies = distinct_account_copies(&accounts).remove(0);
        let reading = meter_reading(copies[0], &copies);
        assert_eq!(tile_numbers(reading), ["91%"]);
        let popup = usage_popup_account(&accounts, text(copies[0], "titlebarKey")).unwrap();
        assert_eq!(popup["usage"][0]["usedPercent"], 91);
        assert_eq!(popup["signInComputers"][0]["state"], "signedOut");
    }

    #[test]
    fn a_computer_that_did_not_answer_explains_its_last_reading() {
        let stale = with(
            with(
                account("local", "cursor", "cursor-1", "G"),
                "machineUnreachable",
                json!(true),
            ),
            "usage",
            json!([{"usedPercent": 5}]),
        );
        assert_eq!(
            tooltip(&[stale]),
            Some(format!(
                "ST · Cursor\n{}: can't reach it, showing its last reading",
                crate::host_name::local_computer_name()
            ))
        );
    }

    /// Another computer that didn't answer leaves a signed-in card as it is: no tooltip.
    #[test]
    fn another_computer_not_answering_leaves_the_card_alone() {
        let accounts = vec![
            account("local", "claude", "claude-ms", "MS"),
            with(
                account("remote-a", "claude", "claude-ms", "MS"),
                "machineUnreachable",
                json!(true),
            ),
        ];
        assert_eq!(tooltip(&accounts), None);
    }

    /// A stopped computer's stale "signed out" is not a sign-out: it can't be reached.
    #[test]
    fn a_stopped_computers_copy_is_unreachable_not_signed_out() {
        let mut accounts = vec![with(
            account("remote-a", "claude", "claude-only", "OT"),
            "status",
            json!("loginRequired"),
        )];
        flag_stopped_machine_accounts(&mut accounts, "remote-a");
        assert!(!everywhere(&accounts));
        assert!(tooltip(&accounts).unwrap().contains("can't reach it"));
    }

    /// One failed read doesn't fade a card; two counted ones in a row, or 90 seconds, do. A failure
    /// that isn't counted (the refresh's cached read answered) adds nothing.
    #[test]
    fn the_fade_waits_for_a_second_failed_read() {
        let mut row = account("remote-a", "claude", "claude-ms", "MS");
        note_failed_read(&mut row, false, 1_000.0);
        assert!(row["machineUnreachable"].is_null() && row["unreachableReads"].is_null());
        note_failed_read(&mut row, true, 1_000.0);
        assert!(row["machineUnreachable"].is_null());
        note_failed_read(&mut row, true, 31_000.0);
        assert_eq!(row["machineUnreachable"], true);
        let mut row = account("remote-a", "claude", "claude-ms", "MS");
        note_failed_read(&mut row, true, 1_000.0);
        note_failed_read(&mut row, false, 1_000.0 + UNREACHABLE_FADE_AFTER_MS);
        assert_eq!(row["machineUnreachable"], true);
    }

    /// A card without a problem keeps no tooltip (2026-09-21).
    #[test]
    fn the_usage_popup_learns_every_computers_state() {
        let accounts = vec![
            account("local", "claude", "claude-a", "SP"),
            with(
                with(
                    account("remote-1", "claude", "claude-a", "SP"),
                    "status",
                    json!("loginRequired"),
                ),
                "titlebarKey",
                json!("remote-1:claude-a"),
            ),
            with(
                account("remote-2", "claude", "claude-a", "SP"),
                "machineUnreachable",
                json!(true),
            ),
        ];
        let key = text(&accounts[0], "titlebarKey").to_string();
        let popup = usage_popup_account(&accounts, &key).unwrap();
        let states: Vec<(&str, bool, bool, &str)> = popup["signInComputers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    text(c, "machine"),
                    c["here"] == true,
                    c["shown"] == true,
                    text(c, "state"),
                )
            })
            .collect();
        assert_eq!(
            states,
            vec![
                ("local", true, true, "signedIn"),
                ("remote-1", false, false, "signedOut"),
                ("remote-2", false, false, "unreachable"),
            ]
        );
        assert_eq!(usage_popup_account(&accounts, "nope"), None);
    }

    #[test]
    fn a_signed_in_account_has_no_tooltip() {
        let accounts = vec![
            account("local", "claude", "claude-ms", "MS"),
            account("remote-a", "claude", "claude-ms", "MS"),
        ];
        assert_eq!(tooltip(&accounts), None);
    }

    #[test]
    fn this_computers_copy_wins_whatever_the_order() {
        let accounts = vec![
            account("a-machine", "claude", "claude-ms", "MS remote"),
            account("local", "claude", "claude-ms", "MS"),
        ];
        assert_eq!(shown(&accounts), [("local".to_string(), "MS".to_string())]);
    }
}
