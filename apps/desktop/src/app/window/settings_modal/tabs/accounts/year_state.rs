//! What gxserver says about one-year Claude sign-ins (`longTokenWizard…` of `/api/agentAccounts`),
//! how the page asks for it, and what the user picked but hasn't started yet. The screens are in
//! `year_sign_in.rs`.
use super::super::super::fields::{Off, Wait, keep_answer, last_answer};
use super::super::super::store::store_machine_gxserver_rpc;
use super::AccountsTab;
use super::client::PAGE;
use super::to_come::{NO_CARD, OFFER, STANDS};
use ghostex_gx_protocol::year_sign_in::{
    YearAccount, YearAccountState, YearCheck, YearComputer, YearReach, YearSignInResult, YearUse,
    YearUseState,
};
use gpui::{App, Context};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use web_time::Instant;

const READ_AGAIN_AFTER: Duration = Duration::from_secs(20);
/// While the browser, Claude or another computer is awaited.
const WATCH_EVERY: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(60);
const YEAR: &str = "year";
/// Whether that was answered at all, also with a reason why it can't be.
const YEAR_ANSWERED: &str = "year-answered";
/// No computer goes on with normal sign-ins (server/src/accounts/long_token/wizard.rs).
pub(super) const KEEP_NONE: &str = "none";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Step {
    #[default]
    Choose,
    Approve,
    Done,
    GoBack,
    Lost,
}

#[derive(Default)]
pub(crate) struct YearSignIn {
    pub(super) step: Step,
    pub(super) answer: Option<YearSignInResult>,
    /// gxserver answered, or said why it can't.
    answered: bool,
    /// This visit has read it itself: what an earlier one read is only drawn.
    read: bool,
    /// Since when it waits for that.
    wait: Wait,
    read_at: Option<Instant>,
    /// Computers are asked in the background, so what they said is only in the second answer.
    reads: u32,
    /// Newest request; an older one's answer is dropped.
    asked: u64,
    pub(super) changing: bool,
    watching: bool,
    /// Why the last press didn't work.
    pub(super) failed: Option<String>,
    /// The accounts and computers the user ticked or unticked on the open screen.
    pub(super) accounts: HashMap<String, bool>,
    pub(super) computers: HashMap<String, bool>,
    /// Accounts that are approved already and are to be approved again.
    pub(super) again: HashSet<String>,
    pub(super) keep: Option<String>,
    pub(super) lost: Option<String>,
    /// The computers taken out on [`Step::Lost`].
    pub(super) taken_out: HashSet<String>,
    /// The account whose computers are open on [`Step::Done`].
    pub(super) open: Option<String>,
}

impl YearSignIn {
    /// Starts with how it stood the last time.
    pub(super) fn remembered() -> Self {
        Self {
            answer: last_answer(PAGE, None, YEAR),
            answered: last_answer(PAGE, None, YEAR_ANSWERED).unwrap_or_default(),
            ..Self::default()
        }
    }

    /// The page opened again. An answer that isn't read again so soon still counts.
    pub(super) fn visit(&mut self, cx: &Context<AccountsTab>) {
        self.read &= self.just_read();
        self.wait = Wait::begin(cx);
    }

    fn just_read(&self) -> bool {
        self.read_at
            .is_some_and(|at| at.elapsed() < READ_AGAIN_AFTER)
    }

    /// Nothing can be pressed: a change is being saved, or this visit hasn't read it yet.
    pub(super) fn held(&self, cx: &App) -> Off {
        let unread = self.wait.off(self.read, self.failed.is_some(), cx);
        unread.or(self.changing)
    }

    /// Why this visit could not read it, for the places that still show an earlier answer.
    pub(super) fn unread_reason(&self) -> Option<String> {
        self.failed.clone().filter(|_| !self.read)
    }

    /// Forgets the ticks of the screen that was open.
    pub(super) fn show(&mut self, step: Step) {
        self.step = step;
        self.failed = None;
        self.accounts.clear();
        self.computers.clear();
        self.again.clear();
        self.keep = None;
        self.open = None;
    }

    pub(super) fn account(&self, id: &str) -> Option<&YearAccount> {
        self.answer
            .as_ref()?
            .accounts
            .iter()
            .find(|account| account.account_id == id)
    }

    pub(super) fn state(&self, id: &str) -> YearAccountState {
        self.account(id)
            .map(|account| account.state.clone())
            .unwrap_or_default()
    }

    pub(super) fn known_computers(&self) -> Vec<YearComputer> {
        self.answer
            .as_ref()
            .map(|answer| answer.computers.clone())
            .unwrap_or_default()
    }

    pub(super) fn this_computer(&self) -> Option<&YearComputer> {
        self.answer
            .as_ref()?
            .computers
            .iter()
            .find(|computer| computer.this)
    }

    pub(super) fn computer_ticked(&self, computer: &YearComputer) -> bool {
        self.computers
            .get(&computer.server_id)
            .copied()
            .unwrap_or(computer.chosen)
    }

    pub(super) fn kept(&self) -> String {
        self.keep
            .clone()
            .or_else(|| self.answer.as_ref().map(|answer| answer.keep.clone()))
            .unwrap_or_default()
    }

    /// Something is under way that ends by itself.
    fn pending(&self) -> bool {
        let Some(answer) = &self.answer else {
            return false;
        };
        let sends = |account: &YearAccount| {
            account.computers.iter().any(|with| {
                matches!(with.state, YearUseState::Waiting | YearUseState::Removing)
                    && answer.computers.iter().any(|computer| {
                        computer.server_id == with.server_id && computer.reach == YearReach::On
                    })
            })
        };
        self.reads < 2
            || answer.running
            || answer.accounts.iter().any(|account| {
                matches!(
                    account.state,
                    YearAccountState::Approving | YearAccountState::Checking
                ) || account.check == Some(YearCheck::Asking)
                    || sends(account)
            })
    }
}

/// What a computer does with an account's one-year sign-in.
pub(super) fn year_use<'a>(account: &'a YearAccount, server_id: &str) -> Option<&'a YearUse> {
    account
        .computers
        .iter()
        .find(|with| with.server_id == server_id)
}

/// Whether the account is set for a year now.
pub(super) fn is_ready(state: &YearAccountState) -> bool {
    *state == YearAccountState::Ready
}

/// Which card stands above the Claude accounts: [`NO_CARD`], the [`OFFER`], or how they stand
/// ([`STANDS`]). `started` while the user is on the way through them, `hidden` when they closed the
/// offer; `states` of every account that can have one.
pub(super) fn year_card(started: bool, hidden: bool, states: &[YearAccountState]) -> usize {
    let has_one = |state: &YearAccountState| is_ready(state) || *state == YearAccountState::Ended;
    if states.is_empty() {
        NO_CARD
    } else if started || states.iter().any(has_one) {
        STANDS
    } else if hidden {
        NO_CARD
    } else {
        OFFER
    }
}

impl AccountsTab {
    /// Whether the card above the Claude accounts still waits for its first answer. It goes on
    /// waiting when that failed.
    pub(super) fn waits_for_year(&self) -> bool {
        self.year.answer.is_none() && (!self.year.answered || self.year.failed.is_some())
    }

    /// Why the card, which has its place, still waits.
    pub(super) fn year_unread(&self) -> Option<String> {
        let waits = self.waits_for_year() && self.settled.year_placed();
        self.year.failed.clone().filter(|_| waits)
    }

    /// Reads how it stands unless that was just done. Only this computer's accounts can be set up
    /// here: Claude's page opens in the browser of the computer whose accounts these are.
    pub(super) fn read_year(&mut self, cx: &mut Context<Self>) {
        if self.year.just_read() || self.year.changing || self.client.read(cx).machine().is_some() {
            return;
        }
        self.ask_year(json!({ "operation": "longTokenWizard" }), cx);
    }

    pub(super) fn ask_year(&mut self, params: Value, cx: &mut Context<Self>) {
        let operation = params["operation"].as_str().unwrap_or_default().to_string();
        let change = operation != "longTokenWizard";
        let state = &mut self.year;
        state.asked += 1;
        state.read_at = Some(Instant::now());
        state.changing |= change;
        if change {
            state.failed = None;
        }
        let asked = state.asked;
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            None,
            "/api/agentAccounts",
            params,
            TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if change {
                        page.year.changing = false;
                    }
                    if page.year.asked == asked {
                        page.year.answered = true;
                        keep_answer(PAGE, None, YEAR_ANSWERED, true);
                        page.take_year_answer(&operation, result, cx);
                    }
                    page.watch_year(cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    fn take_year_answer(
        &mut self,
        operation: &str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let answer = match result {
            Ok(value) => match serde_json::from_value::<YearSignInResult>(value) {
                Ok(answer) => answer,
                Err(_) => return,
            },
            Err(error) => {
                // Once this visit has read it, the next read says why one failed.
                if operation != "longTokenWizard" || !self.year.read {
                    self.year.failed = Some(error);
                }
                return;
            }
        };
        let ready = |answer: &YearSignInResult| {
            answer
                .accounts
                .iter()
                .filter(|account| is_ready(&account.state))
                .count()
        };
        let changed = self
            .year
            .answer
            .as_ref()
            .is_some_and(|before| ready(before) != ready(&answer));
        let waits = answer.current.is_some();
        self.year.reads = self.year.reads.saturating_add(1);
        let mut kept = answer.clone();
        for account in &mut kept.accounts {
            account.auth_url = None;
        }
        keep_answer(PAGE, None, YEAR, kept);
        self.year.answer = Some(answer);
        if !self.year.read {
            self.year.read = true;
            self.year.failed = None;
        }
        match operation {
            "longTokenWizardStart" | "longTokenWizardAgain" => {
                self.year
                    .show(if waits { Step::Approve } else { Step::Done })
            }
            "longTokenBack" => {
                self.year.show(Step::Done);
                self.leave_focused(cx);
            }
            _ if self.year.step == Step::Approve && !waits => self.year.show(Step::Done),
            _ => {}
        }
        // The accounts' own rows say until when they are signed in.
        if changed {
            self.client
                .update(cx, |client, cx| client.refresh_on_focus(cx));
        }
    }

    fn watch_year(&mut self, cx: &mut Context<Self>) {
        if !self.year.pending() || self.year.watching {
            return;
        }
        self.year.watching = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WATCH_EVERY).await;
            let _ = this.update(cx, |page, cx| {
                page.year.watching = false;
                // A closed page stops; opening it reads again.
                if !page.client.read(cx).is_active() {
                    return;
                }
                if page.year.changing {
                    page.watch_year(cx);
                } else {
                    page.ask_year(json!({ "operation": "longTokenWizard" }), cx);
                }
            });
        })
        .detach();
    }
}
