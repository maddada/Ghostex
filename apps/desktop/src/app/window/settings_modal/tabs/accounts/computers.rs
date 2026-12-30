//! How an account stands on each computer, as rows of its Sign-ins (Settings > Accounts > the
//! account, sign_ins.rs): "Use here again" on a computer it was marked "Not used" on, "Don't use
//! there" on one it is signed out on, and Sign in again on the one the page shows.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION:
//! User, of the usage pop-up's "Not used on <computer> · Undo" rows: "i hate how these stay here all the time". Built the recommended answer from the design page (Q1482 E): a "Not used" computer leaves the pop-up once it closes, and its Undo lives here, as "Use here again" on that computer's row. The page reads the account on every connected computer (each computer keeps its own "Not used" flag, `SavedAccount::sign_in_ignored`), and the shown computer's from the page's own read.
//! 2026-12-14: the pop-up's "Don't use" x was removed at the user's word (CDXC:AgentProviders 2026-12-14 in the pop-up's computers.rs), so "Don't use there" lives here too, on a signed-out computer's row.
//! SEE-ALSO: apps/desktop/src/app/window/account_usage/computers.rs (the pop-up's Computers card).
use super::super::super::super::native_modal_kit::tr_text;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, keep_answer, last_answer, settings_list_item,
    settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{store_host_message, store_machine_gxserver_rpc};
use super::super::machine_picker::store_choices;
use super::AccountsTab;
use super::client::{LIST, PAGE};
use super::data::{Account, AccountsState};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, div};
use serde_json::{Value, json};
use std::time::Duration;
use web_time::Instant;

/// Another computer's accounts, as last read for this list.
#[derive(Clone)]
pub(crate) enum ComputerRead {
    Reading,
    Read(AccountsState),
    Failed,
}

/// How often an open list reads the other computers again.
const READ_AGAIN_AFTER: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    SignedIn,
    SignedOut,
    NotUsed,
    TurnedOff,
    CantReach,
    Reading,
    NotAdded,
}

impl Standing {
    fn of(account: &Account) -> Self {
        if account.raw["signInIgnored"] == true {
            Standing::NotUsed
        } else if account.user_disabled() {
            Standing::TurnedOff
        } else if account.needs_sign_in() {
            Standing::SignedOut
        } else {
            Standing::SignedIn
        }
    }

    fn words(self) -> &'static str {
        match self {
            Standing::SignedIn => "Signed in",
            Standing::SignedOut => "Signed out",
            Standing::NotUsed => "Not used, so nothing asks you to sign in",
            Standing::TurnedOff => "Paused",
            Standing::CantReach => "Can't reach it right now",
            Standing::Reading => "Reading…",
            Standing::NotAdded => "Not added",
        }
    }
}

/// A laptop's icon for a name that says so, else a desktop's (as the usage pop-up draws them).
pub(super) fn device_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if ["book", "laptop", "notebook", "thinkpad"]
        .iter()
        .any(|word| name.contains(word))
    {
        "titlebar/computers/device-laptop.svg"
    } else {
        "titlebar/computers/device-desktop.svg"
    }
}

impl AccountsTab {
    /// A row for the shown computer, then one for each other computer the account is saved on. One
    /// that hasn't answered yet has its row too, and a row that was drawn stays until the page is
    /// opened again, so nothing under it moves.
    pub(super) fn computer_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = account.id();
        let shown = self.client.read(cx).machine().map(str::to_string);
        let mut rows: Vec<(Option<String>, String, Standing)> = Vec::new();
        for choice in store_choices(self.store.read(cx)) {
            let name = match &choice.machine_id {
                None => "This computer".to_string(),
                Some(_) => choice.name.clone(),
            };
            if choice.machine_id == shown {
                rows.insert(0, (choice.machine_id, name, Standing::of(account)));
                continue;
            }
            // Only connected computers, as the page's machine picker lists them (CDXC:RemoteMachines
            // 2026-11-10 in machine_picker.rs): one that isn't can't say how the account stands there.
            if choice.unavailable.is_some() {
                continue;
            }
            let standing = match self.computer_read(choice.machine_id.as_deref(), cx) {
                ComputerRead::Reading => Standing::Reading,
                ComputerRead::Failed => Standing::CantReach,
                ComputerRead::Read(state) => state
                    .accounts()
                    .into_iter()
                    .find(|other| other.id() == id && other.registered())
                    .map_or(Standing::NotAdded, |other| Standing::of(&other)),
            };
            rows.push((choice.machine_id, name, standing));
        }
        // Whatever the list of computers says, the one shown has its row.
        if !rows.iter().any(|(machine, _, _)| *machine == shown) {
            let name = self
                .shown_machine_name(cx)
                .unwrap_or_else(|| "This computer".to_string());
            rows.insert(0, (shown.clone(), name, Standing::of(account)));
        }
        // A computer whose read failed says nothing unless the account is known on another, and one
        // without the account says nothing at all.
        let saved = rows
            .iter()
            .filter(|(_, _, standing)| {
                !matches!(
                    standing,
                    Standing::CantReach | Standing::Reading | Standing::NotAdded
                )
            })
            .count();
        let not_used = rows
            .iter()
            .any(|(_, _, standing)| *standing == Standing::NotUsed);
        let told = saved >= 2 || not_used;
        let drawn =
            |machine: &Option<String>| format!("{id}:{}", machine.as_deref().unwrap_or("local"));
        rows.retain(|(machine, _, standing)| {
            *machine == shown
                || *standing == Standing::Reading
                || self.sign_in_rows.contains(&drawn(machine))
                || (told && *standing != Standing::NotAdded)
        });
        self.sign_in_rows
            .extend(rows.iter().map(|(machine, _, _)| drawn(machine)));
        // Paused, the page says so already.
        if account.user_disabled() && rows.len() == 1 {
            return Vec::new();
        }
        let busy = self.client.read(cx).off(cx);
        rows.into_iter()
            .map(|(machine, name, standing)| {
                let key = machine.clone().unwrap_or_else(|| "local".into());
                let here = machine == shown;
                // "Use here again" on a Not used computer, "Don't use there" on a signed-out one.
                let flag = match standing {
                    Standing::NotUsed => Some(("use-again", "Use here again", false)),
                    Standing::SignedOut if here && machine.is_none() => {
                        Some(("not-used", "Don't use here", true))
                    }
                    Standing::SignedOut => Some(("not-used", "Don't use there", true)),
                    _ => None,
                };
                let words = match account.sign_in_ends().filter(|_| here) {
                    Some(ends) => format!("{}. {ends}.", tr_text(standing.words())),
                    None => tr_text(standing.words()).to_string(),
                };
                let button = flag.map(|(name, words, ignored)| {
                    let (id, machine) = (id.clone(), machine.clone());
                    settings_sized_button(
                        p,
                        SharedString::from(format!("account-{id}-{name}-{key}")),
                        words,
                        None,
                        None,
                        SizedButtonVariant::Outline,
                        SizedButtonSize::Sm,
                        busy,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.set_not_used_on(id.clone(), machine.clone(), ignored, cx)
                        },
                        cx,
                    )
                });
                let button = button.or_else(|| {
                    if here {
                        return self.sign_in_again_button(p, account, cx);
                    }
                    (standing == Standing::CantReach)
                        .then(|| self.read_again_button(p, machine.clone(), cx))
                });
                settings_list_item(
                    p,
                    None,
                    None,
                    name,
                    Some(div().child(words).into_any_element()),
                    button,
                )
            })
            .collect()
    }

    fn read_again_button(
        &self,
        p: &SettingsPalette,
        machine: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = machine.clone().unwrap_or_else(|| "local".into());
        settings_sized_button(
            p,
            SharedString::from(format!("account-read-{key}-again")),
            "Try again",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.computer_reads
                    .insert(key.clone(), (ComputerRead::Reading, Instant::now()));
                page.read_computer(
                    machine.clone(),
                    json!({ "operation": "list", "cachedOnly": true }),
                    cx,
                );
                cx.notify();
            },
            cx,
        )
    }

    /// `machine`'s accounts as last read, starting a read when there is none or it is old.
    fn computer_read(&mut self, machine: Option<&str>, cx: &mut Context<Self>) -> ComputerRead {
        let key = machine.unwrap_or("local").to_string();
        let fresh = self
            .computer_reads
            .get(&key)
            .is_some_and(|(_, at)| at.elapsed() < READ_AGAIN_AFTER);
        if !fresh {
            let previous = self.computer_reads.get(&key).map(|(read, _)| read.clone());
            self.computer_reads.insert(
                key.clone(),
                (
                    previous
                        .or_else(|| {
                            let raw = last_answer(PAGE, machine, LIST)?;
                            Some(ComputerRead::Read(AccountsState { raw }))
                        })
                        .unwrap_or(ComputerRead::Reading),
                    Instant::now(),
                ),
            );
            self.read_computer(
                machine.map(str::to_string),
                json!({ "operation": "list", "cachedOnly": true }),
                cx,
            );
        }
        self.computer_reads
            .get(&key)
            .map(|(read, _)| read.clone())
            .unwrap_or(ComputerRead::Reading)
    }

    /// Runs `params` on `machine`'s accounts and keeps the answer (every accounts call answers
    /// with that computer's accounts).
    fn read_computer(&mut self, machine: Option<String>, params: Value, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let key = machine.clone().unwrap_or_else(|| "local".into());
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/agentAccounts",
            params,
            READ_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let read = match result {
                        Ok(state) => {
                            keep_answer(PAGE, machine.as_deref(), LIST, state.clone());
                            ComputerRead::Read(AccountsState { raw: state })
                        }
                        Err(_) => ComputerRead::Failed,
                    };
                    page.computer_reads.insert(key, (read, Instant::now()));
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// "Use here again" and "Don't use there": sets the account's "Not used" flag on `machine`,
    /// which keeps it, then gives the sidebar's usage card that computer's new answer so the
    /// account's warnings show or stop there at once.
    fn set_not_used_on(
        &mut self,
        id: String,
        machine: Option<String>,
        ignored: bool,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let store = self.store.clone();
        let key = machine.clone().unwrap_or_else(|| "local".into());
        let shown = self.client.read(cx).machine().map(str::to_string) == machine;
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.as_deref(),
            "/api/agentAccounts",
            json!({ "operation": "setSignInIgnored", "id": id, "ignored": ignored }),
            READ_TIMEOUT,
            move |result, cx| {
                let Ok(state) = result else {
                    return;
                };
                let state = AccountsState { raw: state };
                if let Some(account) = state.accounts().into_iter().find(|a| a.id() == id) {
                    store_host_message(
                        &store,
                        json!({
                            "type": "accountTitlebarChanged",
                            "machineId": key,
                            "account": account.raw,
                        }),
                        cx,
                    );
                }
                let _ = this.update(cx, |page, cx| {
                    if shown {
                        page.client.update(cx, |client, cx| {
                            client.request(json!({ "operation": "list" }), None, cx)
                        });
                    }
                    page.computer_reads
                        .insert(key, (ComputerRead::Read(state), Instant::now()));
                    cx.notify();
                });
            },
            cx,
        );
    }
}
