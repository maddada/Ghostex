//! Accounts before its first answer. What the app knows by itself stands from the first frame: the
//! headings, the rules' names, More, and the accounts the sidebar shows. The rest is a skeleton in
//! the size of the real thing (CDXC:Settings 2026-12-30 in fields/steady.rs), with as many rows as
//! each list had the last time.
use super::super::super::fields::{settings_list_item, settings_section, skeleton_row};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, CHAT_PROVIDERS};
use super::year_state::year_card;
use super::{AccountsTab, Pane};
use ghostex_gx_protocol::year_sign_in::YearAccountState;
use gpui::{AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::v_flex;
use serde_json::Value;

/// The read that says how long the lists are before the page was ever opened: the form of the
/// page's own answer, counted from what gxserver knows already, without names.
pub(crate) const SHAPE: &str = "/api/readAccountShape";

/// Every list [`shape`] counts.
pub(crate) const LISTS: &[&str] = &[
    NEEDS_YOU,
    OTHERS,
    HUBS,
    YEAR_CARD,
    CLAUDE,
    CLAUDE_SAVED,
    CODEX,
    CODEX_SAVED,
    GROK,
    GROK_SAVED,
];

const NEEDS_YOU: &str = "accounts/needs-you";
const OTHERS: &str = "accounts/others";
/// The hubs and the accounts each has.
pub(super) const HUBS: &str = "accounts/hubs";
/// The card about one-year sign-ins: [`NO_CARD`], [`OFFER`] or [`STANDS`].
pub(super) const YEAR_CARD: &str = "accounts/year-card";
pub(super) const NO_CARD: usize = 0;
pub(super) const OFFER: usize = 1;
/// It says how they stand, in a shorter line than the offer's.
pub(super) const STANDS: usize = 2;

const CLAUDE: &str = "accounts/claude";
const CODEX: &str = "accounts/codex";
const GROK: &str = "accounts/grok";
const CLAUDE_SAVED: &str = "accounts/claude-saved";
const CODEX_SAVED: &str = "accounts/codex-saved";
/// The Grok Build accounts that run chats; none on a computer with one sign-in.
pub(super) const GROK_SAVED: &str = "accounts/grok-saved";

/// Its saved accounts, those in Needs you too.
fn saved_of(provider: &str) -> &'static str {
    match provider {
        "codex" => CODEX_SAVED,
        "grok" => GROK_SAVED,
        _ => CLAUDE_SAVED,
    }
}

fn list_of(provider: &str) -> &'static str {
    match provider {
        "codex" => CODEX,
        "grok" => GROK,
        _ => CLAUDE,
    }
}

/// How many rows the answer adds to each list, after the accounts that are known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ToCome {
    pub(super) needs_you: usize,
    claude: usize,
    codex: usize,
    grok: usize,
    pub(super) others: usize,
    hubs: usize,
    /// Whether the agent has a saved account at all.
    claude_saved: bool,
    codex_saved: bool,
    grok_saved: bool,
}

impl ToCome {
    pub(super) fn saved(&self, provider: &str) -> bool {
        match provider {
            "codex" => self.codex_saved,
            "grok" => self.grok_saved,
            _ => self.claude_saved,
        }
    }

    pub(super) fn of(&self, provider: &str) -> usize {
        match provider {
            "codex" => self.codex,
            "grok" => self.grok,
            _ => self.claude,
        }
    }

    pub(super) fn all(&self) -> usize {
        self.needs_you + self.claude + self.codex + self.grok + self.others
    }

    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Beside the accounts in `known`. `last` says how many rows a list had the last time, else what
    /// it is given.
    fn beside(
        known: &AccountsState,
        providers: &[&str],
        last: impl Fn(&str, usize) -> usize,
    ) -> Self {
        // Without a single account in the sidebar nothing is known, and one of each is likely.
        let likely = usize::from(known.accounts().is_empty());
        let (usage_asking, usage) = split(known, known.usage_providers());
        let asking = usage_asking + split(known, providers).0;
        let mut asked = last(NEEDS_YOU, 0).saturating_sub(asking);
        let mut to_come = Self {
            others: last(OTHERS, 0).saturating_sub(usage),
            hubs: last(HUBS, 0),
            ..Self::default()
        };
        let mut hidden: Vec<Option<usize>> = Vec::with_capacity(providers.len());
        let mut unsure = false;
        for &provider in providers {
            let count = known.count_in_sidebar(provider);
            unsure |= count.is_none();
            hidden.push(count.map(|count| count.saturating_sub(known.registered(provider).len())));
        }
        // First give each agent the hidden Needs-you rows it had the last time (`saved - listed`),
        // so one agent doesn't take another's.
        let mut chat_had = 0;
        let mut all_known = true;
        for (&provider, left) in providers.iter().zip(&mut hidden) {
            let saved = last(saved_of(provider), 0);
            all_known &= saved > 0;
            let had = saved.saturating_sub(last(list_of(provider), 0));
            chat_had += had;
            let Some(left) = left else { continue };
            let asks = had
                .saturating_sub(split(known, &[provider]).0)
                .min(*left)
                .min(asked);
            asked -= asks;
            *left -= asks;
            to_come.needs_you += asks;
        }
        // Where an agent's own total wasn't remembered, fall back to its hidden rows.
        for (&provider, left) in providers.iter().zip(&mut hidden) {
            let Some(left) = left else { continue };
            if last(saved_of(provider), 0) > 0 {
                continue;
            }
            let asks = (*left).min(asked);
            asked -= asks;
            *left -= asks;
            to_come.needs_you += asks;
        }
        for (&provider, left) in providers.iter().zip(hidden) {
            let rows = match left {
                Some(rows) => rows,
                None => last(list_of(provider), likely).saturating_sub(split(known, &[provider]).1),
            };
            let saved = !known.registered(provider).is_empty()
                || rows > 0
                || last(saved_of(provider), 0) > 0;
            match provider {
                "codex" => (to_come.codex, to_come.codex_saved) = (rows, saved),
                "grok" => (to_come.grok, to_come.grok_saved) = (rows, saved),
                _ => (to_come.claude, to_come.claude_saved) = (rows, saved),
            }
        }
        if unsure {
            to_come.needs_you += asked;
        } else if all_known {
            // Any Needs-you rows beyond every agent's own came from usage-only accounts.
            let usage_asked = last(NEEDS_YOU, 0)
                .saturating_sub(chat_had)
                .saturating_sub(usage_asking);
            to_come.needs_you += usage_asked.min(asked);
        }
        to_come
    }
}

/// How many of the accounts of `providers` stand in Needs you, and how many in their own lists.
fn split(data: &AccountsState, providers: &[&str]) -> (usize, usize) {
    let accounts = providers.iter().flat_map(|one| data.registered(one));
    let (asking, listed): (Vec<Account>, Vec<Account>) =
        accounts.partition(Account::asks_for_sign_in);
    (asking.len(), listed.len())
}

/// How many rows each list has by an answer. The card about one-year sign-ins has its own.
fn rows_of(data: &AccountsState) -> Vec<(&'static str, usize)> {
    let (asking, usage) = split(data, data.usage_providers());
    let hubs = data.hubs().unwrap_or_default();
    let mut rows = vec![
        (NEEDS_YOU, asking + split(data, data.chat_providers()).0),
        (OTHERS, usage),
        (HUBS, hubs.iter().map(|hub| 1 + hub.accounts().len()).sum()),
    ];
    for provider in CHAT_PROVIDERS {
        // A usage-only Grok Build account is counted among the others.
        let (asking, listed) = match data.chat_providers().contains(&provider) {
            true => split(data, &[provider]),
            false => (0, 0),
        };
        rows.extend([
            (list_of(provider), listed),
            (saved_of(provider), asking + listed),
        ]);
    }
    rows
}

/// The rows of [`LISTS`] by the answer of [`SHAPE`]; none when it isn't one.
pub(crate) fn shape(answer: &Value) -> Vec<(&'static str, usize)> {
    let card = &answer["yearCard"];
    let states = serde_json::from_value::<Vec<YearAccountState>>(card["states"].clone());
    let (true, Ok(states)) = (answer["accounts"].is_array(), states) else {
        return Vec::new();
    };
    let data = AccountsState {
        raw: answer.clone(),
    };
    let mut rows = rows_of(&data);
    let (started, hidden) = (card["started"] == true, card["hidden"] == true);
    rows.push((YEAR_CARD, year_card(started, hidden, &states)));
    rows
}

impl AccountsTab {
    /// The accounts were never read, or that failed: what an answer brings is a skeleton.
    pub(super) fn never_read(&self, cx: &App) -> bool {
        let client = self.client.read(cx);
        client.connected(cx) && client.data.is_none()
    }

    /// The accounts the sidebar shows of the computer the page is on.
    pub(super) fn sidebar_accounts(&self, cx: &App) -> AccountsState {
        let machine = self.client.read(cx).machine();
        AccountsState::in_sidebar(
            &self.store.read(cx).request().sidebar_accounts,
            machine.unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID),
        )
    }

    /// The rows `list` had the last time, else `likely`. Another computer's aren't kept.
    pub(super) fn last_rows(&self, list: &str, likely: usize, cx: &App) -> usize {
        match self.client.read(cx).machine() {
            None => self.store.read(cx).skeleton_rows(list, likely),
            Some(_) => likely,
        }
    }

    pub(super) fn rows_to_come(&self, known: &AccountsState, cx: &App) -> ToCome {
        ToCome::beside(known, self.sign_in_providers(cx), |list, likely| {
            self.last_rows(list, likely, cx)
        })
    }

    /// Keeps how many rows each list has by this visit's answer.
    pub(super) fn remember_rows(&self, cx: &mut Context<Self>) {
        let client = self.client.read(cx);
        let Some(data) = client.data.as_ref().filter(|_| client.answered) else {
            return;
        };
        // With Don't allow the answer has no Claude or Codex account, whatever is saved.
        if client.machine().is_some() || self.sign_ins_denied(cx) {
            return;
        }
        let rows = rows_of(data);
        self.store.update(cx, |store, cx| {
            for (list, rows) in rows {
                store.remember_rows(list, rows, cx);
            }
        });
    }
}

/// Whether the pane can be drawn before the first answer: the others need what only that says.
pub(super) fn stands_unread(pane: &Pane) -> bool {
    matches!(
        pane,
        Pane::Account(_)
            | Pane::AddWizard
            | Pane::AddUsage(_)
            | Pane::HubWizard
            | Pane::GrokLogin(_)
    )
}

/// A pane's own page while nothing of it is known: what it is about, and its rows.
pub(super) fn pane_to_come(p: &SettingsPalette) -> AnyElement {
    let row = |index: usize| {
        let likely = settings_list_item(
            p,
            None,
            Some(div().into_any_element()),
            "-",
            Some(div().child("-").into_any_element()),
            None,
        );
        skeleton_row(p, index, likely).into_any_element()
    };
    v_flex()
        .w_full()
        .pt(px(4.0))
        .gap(px(24.0))
        .child(row(0))
        .children(settings_section(
            p,
            "",
            None,
            None,
            (1..5).map(row).collect(),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::data::PROVIDERS;
    use super::*;
    use serde_json::json;

    fn account(id: &str, provider: &str, count: usize, extra: Value) -> Value {
        let mut account = json!({
            "titlebarMachine": "local", "id": id, "provider": provider, "registered": true,
            "status": "ready", "providerAccountCount": count,
        });
        for (key, value) in extra.as_object().into_iter().flatten() {
            account[key] = value.clone();
        }
        account
    }

    /// `last`: the remembered rows, by list.
    fn to_come(shown: &[Value], last: &[(&str, usize)]) -> ToCome {
        let known = AccountsState::in_sidebar(shown, "local");
        ToCome::beside(&known, &PROVIDERS, |list, likely| {
            let kept = last.iter().find(|(name, _)| *name == list);
            kept.map_or(likely, |(_, rows)| *rows)
        })
    }

    #[test]
    fn grok_build_gets_its_own_list_with_a_second_account() {
        let one = AccountsState {
            raw: json!({ "accounts": [], "grokAtLimitChoices": ["wait"],
                "usageAccounts": [{ "provider": "grok", "usageOnly": true, "registered": true }] }),
        };
        assert_eq!(one.chat_providers(), PROVIDERS);
        assert!(one.usage_providers().contains(&"grok") && one.adds_grok_account());
        // An older computer keeps only one.
        let mut older = one.clone();
        older.raw["grokAtLimitChoices"] = json!(null);
        assert!(!older.adds_grok_account());

        let several = AccountsState {
            raw: json!({ "accounts": [{ "provider": "grok", "registered": true }] }),
        };
        assert_eq!(several.chat_providers(), CHAT_PROVIDERS);
        assert!(!several.usage_providers().contains(&"grok"));
        // Known from the last visit alone, its rows are drawn at once.
        let none = AccountsState { raw: json!({}) };
        let rows = ToCome::beside(&none, &CHAT_PROVIDERS, |list, _| {
            usize::from(list == "accounts/grok" || list == GROK_SAVED) * 2
        });
        assert_eq!((rows.of("grok"), rows.saved("grok")), (2, true));
        assert_eq!((rows.of("claude"), rows.of("codex")), (0, 0));
    }

    #[test]
    fn the_shape_counts_as_the_page_does() {
        let account = |provider: &str, status: &str| json!({ "provider": provider, "registered": true, "status": status });
        let mut ignored = account("claude", "unavailable");
        ignored["signInIgnored"] = json!(true);
        let mut answer = json!({
            "accounts": [
                account("claude", "ready"),
                ignored,
                account("claude", "token_expired"),
                account("codex", "disabled"),
            ],
            "usageAccounts": [account("cursor", "ready"), account("grok", "unavailable")],
            "cliproxyHubs": [{ "accounts": [{}, {}] }, { "accounts": [] }],
            "yearCard": { "hidden": false, "started": false, "states": ["none", "ready"] },
        });
        let rows = shape(&answer);
        let of = |list: &str| rows.iter().find(|(name, _)| *name == list).unwrap().1;
        assert_eq!((of(NEEDS_YOU), of(OTHERS), of(HUBS)), (2, 1, 4));
        assert_eq!((of(CLAUDE), of(CLAUDE_SAVED)), (2, 3));
        assert_eq!((of(CODEX), of(CODEX_SAVED)), (1, 1));
        assert_eq!((of(GROK), of(GROK_SAVED), of(YEAR_CARD)), (0, 0, STANDS));
        let mut counted: Vec<&str> = rows.iter().map(|(list, _)| *list).collect();
        let mut lists = LISTS.to_vec();
        counted.sort();
        lists.sort();
        assert_eq!(counted, lists);

        answer["yearCard"]["states"] = json!(null);
        assert!(shape(&answer).is_empty(), "half an answer gives nothing");
    }

    #[test]
    fn a_closed_offer_has_no_card_but_a_sign_in_has() {
        use YearAccountState::{Ended, None as Without, Ready};
        assert_eq!(year_card(false, false, &[]), NO_CARD);
        assert_eq!(year_card(false, false, &[Without, Without]), OFFER);
        assert_eq!(year_card(false, true, &[Without]), NO_CARD);
        assert_eq!(year_card(true, true, &[Without]), STANDS);
        assert_eq!(year_card(false, true, &[Without, Ended]), STANDS);
        assert_eq!(year_card(false, false, &[Ready]), STANDS);
    }

    #[test]
    fn the_first_time_ever_one_of_each_is_likely() {
        let first = to_come(&[], &[]);
        assert_eq!((first.of("claude"), first.of("codex")), (1, 1));
        assert_eq!((first.needs_you, first.others), (0, 0));
    }

    #[test]
    fn without_the_sidebar_each_list_is_as_long_as_the_last_time() {
        let last = [
            (NEEDS_YOU, 2),
            ("accounts/claude", 3),
            ("accounts/codex", 0),
            (OTHERS, 1),
        ];
        let rows = to_come(&[], &last);
        assert_eq!((rows.of("claude"), rows.of("codex")), (3, 0));
        assert_eq!((rows.needs_you, rows.others), (2, 1));
        let none = [("accounts/claude", 0), ("accounts/codex", 0)];
        assert!(to_come(&[], &none).is_empty());
        // All of them wait for a sign-in: Claude's rules still get their place.
        let asking = [&none[..], &[(NEEDS_YOU, 1), ("accounts/claude-saved", 1)]].concat();
        let rows = to_come(&[], &asking);
        assert_eq!((rows.needs_you, rows.of("claude")), (1, 0));
        assert!(rows.saved("claude") && !rows.saved("codex"));
    }

    #[test]
    fn only_the_accounts_the_sidebar_hides_are_to_come() {
        let shown = [
            account("a", "claude", 3, json!({})),
            account("b", "claude", 3, json!({ "status": "unavailable" })),
        ];
        // What the last visit counted doesn't matter where the sidebar knows it.
        let last = [("accounts/claude", 9)];
        assert_eq!(to_come(&shown, &last).of("claude"), 1);
        assert_eq!(to_come(&shown, &last).needs_you, 0);
        assert_eq!(to_come(&shown, &last).of("codex"), 0);
        // Two asked for a sign-in the last time and one is shown: the hidden one is the other.
        let asked = to_come(&shown, &[(NEEDS_YOU, 2), ("accounts/codex", 0)]);
        assert_eq!((asked.of("claude"), asked.needs_you), (0, 1));
    }

    #[test]
    fn each_agent_keeps_its_own_needs_you_rows() {
        let shown = [
            account("c1", "claude", 5, json!({})),
            account("x1", "codex", 3, json!({})),
        ];
        // One Claude and one Codex account ask for a sign-in: Claude doesn't take both.
        let both = to_come(
            &shown,
            &[
                (NEEDS_YOU, 2),
                (CLAUDE, 4),
                (CLAUDE_SAVED, 5),
                (CODEX, 2),
                (CODEX_SAVED, 3),
            ],
        );
        assert_eq!(
            (both.needs_you, both.of("claude"), both.of("codex")),
            (2, 3, 1)
        );
        // Only Codex asks for a sign-in: Claude keeps all four hidden rows.
        let only_codex = to_come(
            &shown,
            &[
                (NEEDS_YOU, 1),
                (CLAUDE, 5),
                (CLAUDE_SAVED, 5),
                (CODEX, 2),
                (CODEX_SAVED, 3),
            ],
        );
        assert_eq!(
            (
                only_codex.needs_you,
                only_codex.of("claude"),
                only_codex.of("codex")
            ),
            (1, 4, 1)
        );
        // Only a usage-only account asks for a sign-in: neither Claude nor Codex loses a row.
        let only_usage = to_come(
            &shown,
            &[
                (NEEDS_YOU, 1),
                (CLAUDE, 5),
                (CLAUDE_SAVED, 5),
                (CODEX, 3),
                (CODEX_SAVED, 3),
            ],
        );
        assert_eq!(
            (
                only_usage.needs_you,
                only_usage.of("claude"),
                only_usage.of("codex")
            ),
            (1, 4, 2)
        );
    }

    #[test]
    fn a_hubs_accounts_and_another_computers_are_not_this_ones() {
        let shown = [
            account("hub", "claude", 1, json!({ "hub": true })),
            account("far", "codex", 1, json!({ "titlebarMachine": "m2" })),
        ];
        let known = AccountsState::in_sidebar(&shown, "local");
        assert!(known.accounts().is_empty());
        assert_eq!(
            AccountsState::in_sidebar(&shown, "m2").accounts()[0].id(),
            "far"
        );
    }
}
