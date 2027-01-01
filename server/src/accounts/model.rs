use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Provider {
    Claude,
    Codex,
    /// Grok Build (grok_homes.rs). Its accounts are chosen and switched like the others', but the
    /// automatic pass (recovery.rs) leaves its chats alone: `launch::provider` does not name it.
    /// Kept in a stored record of its own (store.rs), which an older Ghostex never reads.
    Grok,
}
impl Provider {
    pub(crate) const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Grok];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
        }
    }
    /// The agent's name in messages.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Grok => "Grok",
        }
    }
    pub(crate) fn helper(self) -> &'static str {
        match self {
            Self::Claude => "cswap",
            Self::Codex => "xswap",
            // Grok Build itself: an account is a folder it is started in.
            Self::Grok => "grok",
        }
    }
    /// CDXC:AgentProviders 2026-09-18 DECISION:
    /// User: Claude Swap and Codex Swap must install on Windows too, under both the PowerShell and the WSL terminal backend.
    /// The backend setting picks which gxserver runs — the native Windows build or the Linux build inside the distribution — so the platform this code is compiled for is already the user's choice and no setting is read here.
    /// Codex Swap has no Linux install script, so Linux and WSL keep Homebrew (with the tap-trust step its README requires) and fall back to a source build only where brew is absent, which is the common case inside WSL.
    /// Claude Swap is a Python tool and installs the same way everywhere.
    /// SEE-ALSO: packages/shared/ghostex-settings/types.ts (deleted 2026-10-01) (windowsTerminalBackend), apps/desktop/src/windows_terminal_backend/platform/.
    pub(crate) fn install_command(self, home: &std::path::Path) -> String {
        match self {
            // CDXC:AgentProviders 2026-11-07 DECISION in claude_swap_build.rs: Ghostex's own build for now.
            Self::Claude => super::claude_swap_build::install_command(),
            Self::Codex if cfg!(windows) => {
                "irm https://github.com/maddada/codex-swap/releases/latest/download/install.ps1 | iex"
                    .to_string()
            }
            Self::Codex if super::helpers::executable(home, "brew").is_some() => {
                "brew tap maddada/tap && brew trust --formula maddada/tap/codex-swap && brew install maddada/tap/codex-swap".to_string()
            }
            Self::Codex => {
                "cargo install --git https://github.com/maddada/codex-swap --locked".to_string()
            }
            // Installed like any agent, in Settings > Agents.
            Self::Grok => String::new(),
        }
    }
    pub(crate) fn login_command(self) -> &'static str {
        match self {
            Self::Claude => "ghostex account-login claude",
            Self::Codex => "xswap add --login --share-history",
            Self::Grok => "ghostex account-login grok",
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Policy {
    pub enabled: bool,
    pub at_limit: LimitAction,
    pub priority: Priority,
    pub retry_errors: bool,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LimitAction {
    Wait,
    Switch,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Priority {
    LeastUsed,
    MostUsed,
    SoonestReset,
    LatestReset,
}
/// CDXC:AgentProviders 2026-10-08 DECISION:
/// User: "please turn it on and make it default to on". Continue automatically starts on with At a limit set to Use another account for both providers, so a session moves to another account set to Automatic when its account hits a limit. Supersedes the off-and-wait default from 2026-09-06; a provider whose Settings were already saved keeps its saved choice. SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/accounts/data.rs (`defaults`), packages/shared/agent-accounts.ts (`DEFAULT_ACCOUNT_POLICY`).
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            at_limit: LimitAction::Switch,
            priority: Priority::SoonestReset,
            retry_errors: true,
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedAccount {
    pub id: String,
    pub provider: Provider,
    pub selector: String,
    pub identity: String,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub indicator: String,
    #[serde(default)]
    pub show_in_titlebar: bool,
    pub eligible: bool,
    pub shared_history: bool,
    /// Set when the login stopped working for good (see `disabled.rs`); cleared when the user sets the account back to Automatic or reconnects it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<DisabledAccount>,
    /// The user turned the account off in Settings > Accounts (Enabled switch). Unrelated to
    /// `disabled`, which gxserver sets after a refusal.
    ///
    /// CDXC:AgentProviders 2026-10-14 DECISION:
    /// User: "that account is deaded (not subscribed on it) so i didn't continue the connection. we need an Enable Disable account toggle so i can keep an account there but disable it". An account turned off stays saved but out of use: no rule, default, workspace or automatic switch picks it and a manual switch to it is refused; it is not polled for usage or sign-in state (gxserver reports it as status `disabled` with no usage, so nothing asks to reconnect it); its usage leaves the sidebar; clients leave it out of their switch menus (`userDisabled`). Sessions already on it keep running. Kept apart from the automatic Subscription access disabled state (`disabled`).
    /// SEE-ALSO: helpers.rs (`discover_row` skips it), store.rs (`user_disabled`), default_account.rs, recovery.rs, limit_wait.rs, launch.rs, endpoint.rs (`setEnabled`, `select`), endpoint_state.rs (`state_value`), packages/gx-core/src/sidebar_accounts/data.rs, packages/gx-chat-core/src/menus/native_accounts.rs, apps/desktop/src/app/new_thread_picker_lifecycle.rs, Settings > Accounts (`editor.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_disabled: bool,
    /// Manual (rigid): sessions on it never leave it (`keeps_its_sessions`). Kept with `eligible`
    /// false; an older Ghostex ignores it and reads the account as Only when I pick it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rigid: bool,
    /// When a session on this account last reported that its login expired (login_expired.rs);
    /// cleared when the account signs in again or a session on it answers afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_expired_at: Option<String>,
    /// When the account last signed in through Ghostex or was last seen working after a mark: a
    /// login error from before then never marks it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_confirmed_at: Option<String>,
    /// When the account last signed in through Ghostex, and only that: a refusal (disabled.rs)
    /// from before then never marks it again. Never set from a reply or a usage reading.
    ///
    /// CDXC:AgentProviders 2026-12-19 DECISION:
    /// User picked "Add the saved time" (Q2003, GitHub #1881) over reusing `login_confirmed_at`, which a good usage reading also moves and which could so hide a real refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in_at: Option<String>,
    /// Arrived through settings sync from another computer and not signed in here yet: it has no
    /// slot (`selector` is empty) until the user signs in on this computer (CDXC:SettingsSync
    /// 2026-11-07 in gx-core settings_sync/lists.rs). Cleared by that sign-in (`register`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced: Option<SyncedAccount>,
    /// The user said this account isn't used on this computer while it is signed out here: its
    /// signed-out warning (the sidebar's amber card, the usage popup's line, the phone's) stays
    /// quiet. Kept on this computer only (settings sync never sends it, gx-core
    /// settings_sync/lists.rs `account_sync_value`), so every client reading this computer agrees.
    /// Cleared when the account signs in here again (`register`) or the user undoes it.
    ///
    /// CDXC:AgentProviders 2026-11-20 DECISION:
    /// User, of "Signed out on m7-arch" in an account's usage popup: "I want this account to
    /// actually not be signed in on arch, but I still see the warning. Can we have a button to
    /// dismiss the warning?". Unlike turning the account off (`user_disabled`), the account stays
    /// listed, and its sign-in is still offered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sign_in_ignored: bool,
    /// Its conversations and project memory are its own (apart.rs, which stores it).
    #[serde(skip)]
    pub keep_apart: bool,
}
impl SavedAccount {
    /// The name a user reads for this account in cards, notifications and Needs you lines: the
    /// short name they gave it (ST, 70), else its indicator, else its email.
    ///
    /// CDXC:AgentProviders 2026-12-03 DECISION:
    /// User, of "Claude #2 is at 96% of its week ... # isn't signed in on this computer, # is turned
    /// off here": "I really hate on mobile app that we write #5 for accounts instead of the email
    /// itself or the short name the user gave each account". An account synced from another
    /// computer has no slot here, so "#{selector}" printed a bare "#". Every account card and
    /// notice names an account by this, never by its slot number; masking for Hide account emails
    /// is the caller's.
    pub(crate) fn display_name(&self) -> String {
        let known = |value: &str| {
            let value = value.trim();
            (!value.is_empty() && value != "-").then(|| value.to_string())
        };
        known(&self.name)
            .or_else(|| known(&self.indicator))
            .or_else(|| self.synced.as_ref().and_then(|synced| known(&synced.email)))
            .or_else(|| {
                // A Claude identity is `<email>:<organization>`.
                let email = self
                    .identity
                    .split_once(':')
                    .map_or(self.identity.as_str(), |(email, _)| email);
                email.contains('@').then(|| email.trim().to_string())
            })
            .unwrap_or_else(|| match self.selector.trim() {
                "" => "an account".to_string(),
                selector => format!("account {selector}"),
            })
    }

    /// The account is set to Manual (rigid): Ghostex never moves a session off it by itself. At a
    /// limit the session waits for the reset and says so, and a login that stops working shows its
    /// card instead of switching. Turned off (`user_disabled`) wins.
    ///
    /// CDXC:AgentProviders 2026-12-15 DECISION:
    /// User (W477, Q1575 A, then Q1595 to Q1597 and Q1603): two manual modes. "Manual (flexible)" is the old Only when I pick it: never picked automatically, but a session on it moves to an Automatically account at a limit or when its login stops working. "Manual (rigid)" is also never picked automatically, and a session on it never leaves it: "If #2 genuinely can't be used, the session must say so visibly instead of silently switching". Recovery, the wake, a refused login and an expired login all leave a rigid session on its account; a coordinator on a rigid account starts its threads of the same agent on it (ghostex_cli/coordinator/thread_account.rs). Turning an account off still moves its sessions on their next start (the 2026-10-21 DECISION in wake_account.rs).
    /// SEE-ALSO: launch.rs (`effective_policy` waits at a limit), wake_account.rs, disabled.rs, login_expired.rs, gx-core settings_sync/lists.rs (`pick: rigid`), Settings > Accounts (`editor.rs`).
    pub(crate) fn keeps_its_sessions(&self) -> bool {
        self.keep_apart || self.rigid && !self.user_disabled
    }

    /// Automatic switching and the automatic new-session rules may pick this account.
    pub(crate) fn auto_switchable(&self) -> bool {
        self.eligible
            && !self.user_disabled
            && self.login_expired_at.is_none()
            && !self.selector.is_empty()
    }

    /// Automatic switching may move a chat of another account here. A new chat asks
    /// `auto_switchable`: a workspace's own account takes new ones while kept apart.
    pub(crate) fn takes_chats(&self) -> bool {
        self.auto_switchable() && !self.keep_apart
    }

    /// A person may put a chat on this account: signed in here, on, and not refused.
    pub(super) fn can_be_picked(&self) -> bool {
        !self.user_disabled
            && self.disabled.is_none()
            && self.login_expired_at.is_none()
            && !self.selector.is_empty()
    }
}
/// Where a synced account came from, the number it has there and its email (for the sign-in).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SyncedAccount {
    pub from: String,
    pub number: String,
    pub email: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DisabledAccount {
    pub reason: String,
    pub at: String,
    /// Whether the account was set to Automatic before the refusal set it to Manual, so clearing
    /// the refusal gives it back the rule the user chose (`disabled.rs` `clear_if_working`).
    /// `None` in a record written before 2026-12-15, which goes back to Automatic as it did then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was_eligible: Option<bool>,
}
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Registry {
    #[serde(default)]
    pub accounts: Vec<SavedAccount>,
    #[serde(default)]
    pub defaults: BTreeMap<Provider, Policy>,
    /// CDXC:AgentProviders 2026-09-11 DECISION:
    /// User: the new-session account choice is stored under `newSessionAccounts`, a different key from the pre-9.3 `defaultAccounts`, so every choice saved before the automatic rules existed is dropped on read and those users migrate to Auto. A missing entry means Auto.
    #[serde(default)]
    pub new_session_accounts: BTreeMap<Provider, NewSessionAccount>,
    /// The account of the most recent session launched or switched per provider, kept for the Same as last session rule.
    #[serde(default)]
    pub last_used_accounts: BTreeMap<Provider, String>,
    /// Accounts explicitly removed in Settings > Accounts (or via Settings Sync) while leaving
    /// their `cswap`/`xswap` slot on disk, so discovery does not register them again on its own.
    /// Cleared if the user registers or signs in to that account again (`register`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_accounts: Vec<String>,
    /// The order the user arranged Usage > Limits' cards in (limits_order.rs). An older gxserver
    /// ignores it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits_order: Vec<String>,
    /// What a Grok chat does at its plan's limit when another Grok account has room (grok_limit.rs).
    #[serde(default, skip_serializing_if = "GrokAtLimit::is_default")]
    pub grok_at_limit: GrokAtLimit,
    /// The ids of the accounts kept apart, removed ones included, which `accounts` no longer has.
    /// Filled on every read and never saved here (apart.rs).
    #[serde(skip)]
    pub kept_apart: std::collections::BTreeSet<String>,
}
/// CDXC:AgentProviders 2026-12-30 DECISION:
/// At its limit a Grok chat waits for the reset (`grok_limit::OFFERED`); anything more is the
/// user's decision.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum GrokAtLimit {
    /// The chat waits for the reset, as it does with one account.
    #[default]
    Wait,
    /// The limit card offers the account with the most room.
    Ask,
}
impl GrokAtLimit {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "rule")]
pub(crate) enum NewSessionAccount {
    Auto,
    MostRemaining,
    SoonestReset,
    MostUsed,
    LastUsed,
    Pinned { id: String },
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_window_seconds: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
impl UsageWindow {
    /// A limit that comes back within the day (the 5-hour one), not the week's. Only Codex gives
    /// its windows' lengths.
    pub(crate) fn is_short(&self) -> bool {
        self.id == "fiveHour"
            || self
                .limit_window_seconds
                .is_some_and(|seconds| seconds > 0 && seconds <= 24 * 60 * 60)
    }
}
#[derive(Clone)]
pub(crate) struct DiscoveredAccount {
    pub provider: Provider,
    pub selector: String,
    pub identity: String,
    pub name: String,
    pub email: String,
    pub status: String,
    pub shared_history: bool,
    pub usage: Vec<UsageWindow>,
    pub reset_credits: Option<u64>,
    pub reset_credit_details: Option<Vec<ResetCredit>>,
    pub reset_credits_error: Option<String>,
    pub usage_updated_at: Option<String>,
    pub usage_error: Option<String>,
    /// `usage` is the last reading that refreshed successfully, not a current one; `usage_updated_at` is when that reading was taken.
    pub usage_stale: bool,
    /// The plan the provider reports for this login, as anonymous analytics names it (`max_20x`,
    /// `team`, `plus`, ...; telemetry/settings_snapshot.rs). Only the daily snapshot reads it.
    pub plan: Option<&'static str>,
    /// RFC3339: when this Claude sign-in ends and needs a new one (sign_in_ends.rs); `None` when
    /// Claude Swap does not know, and for Codex.
    pub login_ends_at: Option<String>,
    /// The login is a one-year Claude token (long_token/): it can't read its own usage, and
    /// working or not never shows in a usage reading.
    pub long_token: bool,
}
impl DiscoveredAccount {
    /// The usage windows whose end stops work on this account.
    ///
    /// CDXC:AgentProviders 2026-12-24 WHY:
    /// Extra usage only pays for work past the plan's own windows, so an account whose extra usage is spent still works for as long as those have room. The switch at a limit, the wait for a reset and the early reset check read it as one more window, so an account that had used up its monthly allowance counted as full until the month ended: no chat moved to it, a chat on it never went on after its reset, and any error there read as a usage limit. The picker for new chats already left it out (default_account.rs). An account billed by use alone has no other window, and there it does count.
    pub(super) fn limits(&self) -> impl Iterator<Item = &UsageWindow> {
        let has_plan = self
            .usage
            .iter()
            .any(|window| window.id != "spend" && window.model.is_none());
        self.usage
            .iter()
            .filter(move |window| !has_plan || window.id != "spend")
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResetCredit {
    pub id: String,
    pub expires_at: Option<String>,
    /// Why this reset may not work right now (paused, or only usable at a limit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Anthropic paused the grant: it cannot be claimed now.
    #[serde(skip)]
    pub paused: bool,
    /// The claim succeeds only while the account is at a usage limit.
    #[serde(skip)]
    pub requires_limit: bool,
    /// The limits a Claude grant clears, in Anthropic's names (`five_hour`, `seven_day`, and a
    /// model's weekly limit such as `seven_day_overage_included` for Fable); `None` when the
    /// provider does not say (Codex). Autopilot's limit resets read it (reset_watch.rs `frees`),
    /// and Usage > Limits names them in a reset's "Use this reset now?" (gx-chat-core
    /// `menus/limits_cards.rs`); an older computer leaves it out and the card says less.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clears: Option<Vec<String>>,
    /// The model a reset is limited to ("Fable"), shown beside it in Settings > Accounts, the
    /// usage pop-up, Usage > Limits (desktop and phone), `ghostex accounts` and its confirmation;
    /// `None` for a reset that covers all usage, which shows no label (claude_resets.rs `scope`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}
#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub accounts: Vec<DiscoveredAccount>,
    pub errors: BTreeMap<Provider, String>,
    pub fetched_at: Option<std::time::Instant>,
}
pub(crate) fn color_hex(color: &str) -> Option<&'static str> {
    Some(match color {
        "neutral" => "#dddddd",
        "slate" => "#a8b4c3",
        "coral" => "#db967e",
        "rose" => "#d598b2",
        "lavender" => "#b5a0d6",
        "sky" => "#8db7dc",
        "teal" => "#81b8b2",
        "sage" => "#a6bc91",
        "sand" => "#d1bd8b",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{recovery::trusted_room, wake_account::at_limit};

    /// An account whose extra usage was spent read as full until the month ended, so no chat moved
    /// to it and none went on there after its reset.
    #[test]
    fn spent_extra_usage_does_not_make_an_account_full() {
        let account = |windows: &[(&str, f64)]| DiscoveredAccount {
            provider: Provider::Claude,
            selector: "1".into(),
            identity: "a".into(),
            name: "A".into(),
            email: String::new(),
            status: "ready".into(),
            shared_history: true,
            usage: windows
                .iter()
                .map(|(id, used_percent)| UsageWindow {
                    id: (*id).into(),
                    label: (*id).into(),
                    used_percent: *used_percent,
                    limit_window_seconds: None,
                    resets_at: None,
                    model: None,
                })
                .collect(),
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: Some(chrono::Utc::now().to_rfc3339()),
            usage_error: None,
            usage_stale: false,
            plan: None,
            login_ends_at: None,
            long_token: false,
        };
        for (windows, full) in [
            (&[("5h", 20.), ("7d", 30.), ("spend", 100.)][..], false),
            (&[("5h", 100.), ("7d", 30.), ("spend", 10.)], true),
            // Billed by use alone: there it is the limit.
            (&[("spend", 100.)], true),
        ] {
            let account = account(windows);
            assert_eq!(trusted_room(&account, ""), !full, "{windows:?}");
            assert_eq!(
                at_limit(&account, "", chrono::Utc::now()),
                full,
                "{windows:?}"
            );
        }
    }
}
