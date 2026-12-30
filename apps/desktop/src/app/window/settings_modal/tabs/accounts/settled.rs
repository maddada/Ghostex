//! What stands where on Accounts once it is drawn. Settled when the page opens (also from one of its
//! panes) and when the user changes an account, so an answer that comes later never moves a row that
//! is there: an account keeps its place and says how it stands in its row, a notice that comes late
//! stands at the end of the page.
//!
//! CDXC:Settings 2026-12-29 DECISION:
//! User, on Settings > Agents: "only thing for this one and other pages pls make sure if loading finishes stuff doesn't shift".
use super::data::{Account, AccountsState, PROVIDERS, USAGE_PROVIDERS};
use std::collections::HashSet;

/// What can stand above the lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Notice {
    /// The agent's Claude Swap or Codex Swap is missing.
    Setup(&'static str),
    /// A first sign-in for the agent is still open in the browser.
    Waiting(&'static str),
    /// The card about one-year sign-ins above the Claude accounts.
    Year,
}

#[derive(Default)]
pub(crate) struct Settled(Option<Places>);

struct Places {
    /// The accounts by id, in the order of their lists.
    order: Vec<String>,
    needs_you: HashSet<String>,
    on_top: HashSet<Notice>,
}

impl Settled {
    /// The next drawing settles it again.
    pub(super) fn forget(&mut self) {
        self.0 = None;
    }

    /// Keeps where everything stands unless that is settled already.
    pub(super) fn settle(
        &mut self,
        data: &AccountsState,
        notices: impl IntoIterator<Item = Notice>,
    ) {
        if self.0.is_some() {
            return;
        }
        let accounts: Vec<Account> = PROVIDERS
            .iter()
            .chain(USAGE_PROVIDERS.iter())
            .flat_map(|provider| data.listed(provider))
            .collect();
        self.0 = Some(Places {
            order: accounts.iter().map(Account::id).collect(),
            needs_you: accounts
                .iter()
                .filter(|account| account.asks_for_sign_in())
                .map(Account::id)
                .collect(),
            on_top: notices.into_iter().collect(),
        });
    }

    /// Whether the account stands in Needs you.
    pub(super) fn in_needs_you(&self, account: &Account) -> bool {
        match &self.0 {
            Some(places) => places.needs_you.contains(&account.id()),
            None => account.asks_for_sign_in(),
        }
    }

    /// `accounts` in their settled order, those that came since at the end.
    pub(super) fn in_order(&self, mut accounts: Vec<Account>) -> Vec<Account> {
        if let Some(places) = &self.0 {
            accounts.sort_by_key(|account| {
                let id = account.id();
                places
                    .order
                    .iter()
                    .position(|known| *known == id)
                    .unwrap_or(usize::MAX)
            });
        }
        accounts
    }

    /// Whether the notice stands above the lists, or came too late for that.
    pub(super) fn on_top(&self, notice: Notice) -> bool {
        self.0
            .as_ref()
            .is_none_or(|places| places.on_top.contains(&notice))
    }
}
