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
}

/// Where `id` stands in `order`; one that isn't in it comes last.
fn place(order: &[String], id: &str) -> usize {
    let at = order.iter().position(|known| known == id);
    at.unwrap_or(usize::MAX)
}

#[derive(Default)]
pub(crate) struct Settled {
    places: Option<Places>,
    /// The accounts drawn before the first answer, from the sidebar.
    before: Vec<String>,
    /// Those of them in Needs you.
    needed_before: HashSet<String>,
    /// What stood above the lists then.
    notices_before: Option<HashSet<Notice>>,
    /// Whether the card about one-year sign-ins has a place above the Claude accounts.
    year: Option<bool>,
}

struct Places {
    /// The accounts by id, in the order of their lists.
    order: Vec<String>,
    needs_you: HashSet<String>,
    on_top: HashSet<Notice>,
}

impl Settled {
    /// The next drawing settles it again.
    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    /// The page is drawn before its first answer, with these above the lists.
    pub(super) fn begin(&mut self, notices: impl IntoIterator<Item = Notice>) {
        self.notices_before
            .get_or_insert_with(|| notices.into_iter().collect());
    }

    /// The accounts drawn before the first answer: they keep their places, and the ones the answer
    /// adds come after them.
    pub(super) fn drew(&mut self, accounts: &[Account]) {
        for account in accounts {
            let id = account.id();
            if !self.before.contains(&id) {
                if account.asks_for_sign_in() {
                    self.needed_before.insert(id.clone());
                }
                self.before.push(id);
            }
        }
    }

    /// Whether the one-year card has a place: `expected` when the list under it is first drawn. A
    /// card that comes without one shows the next time.
    pub(super) fn year_has_place(&mut self, expected: bool) -> bool {
        *self.year.get_or_insert(expected)
    }

    pub(super) fn year_placed(&self) -> bool {
        self.year == Some(true)
    }

    /// Keeps where everything stands unless that is settled already.
    pub(super) fn settle(
        &mut self,
        data: &AccountsState,
        notices: impl IntoIterator<Item = Notice>,
    ) {
        if self.places.is_some() {
            return;
        }
        let accounts: Vec<Account> = PROVIDERS
            .iter()
            .chain(USAGE_PROVIDERS.iter())
            .flat_map(|provider| data.listed(provider))
            .collect();
        let mut order: Vec<String> = accounts.iter().map(Account::id).collect();
        order.sort_by_key(|id| place(&self.before, id));
        self.places = Some(Places {
            order,
            needs_you: accounts
                .iter()
                .filter(|account| {
                    let id = account.id();
                    if self.before.contains(&id) {
                        self.needed_before.contains(&id)
                    } else {
                        account.asks_for_sign_in()
                    }
                })
                .map(Account::id)
                .collect(),
            on_top: (self.notices_before.clone()).unwrap_or_else(|| notices.into_iter().collect()),
        });
    }

    /// Whether the account stands in Needs you.
    pub(super) fn in_needs_you(&self, account: &Account) -> bool {
        match &self.places {
            Some(places) => places.needs_you.contains(&account.id()),
            None => account.asks_for_sign_in(),
        }
    }

    /// `accounts` in their settled order, those that came since at the end.
    pub(super) fn in_order(&self, mut accounts: Vec<Account>) -> Vec<Account> {
        if let Some(places) = &self.places {
            accounts.sort_by_key(|account| place(&places.order, &account.id()));
        }
        accounts
    }

    /// Whether the notice stands above the lists, or came too late for that.
    pub(super) fn on_top(&self, notice: Notice) -> bool {
        let on_top = self.places.as_ref().map(|places| &places.on_top);
        on_top
            .or(self.notices_before.as_ref())
            .is_none_or(|on_top| on_top.contains(&notice))
    }
}
