//! How an account stands on each computer: one row each on the page its Sign-ins line opens
//! (Settings > Accounts > the account > Manage, sign_ins.rs), the "Not used" ones folded into one.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION:
//! User, of the usage pop-up's "Not used on <computer> · Undo" rows: "i hate how these stay here all the time". Built the recommended answer from the design page (Q1482 E): a "Not used" computer leaves the pop-up once it closes, and its Undo lives here, as "Use here again" on that computer's row. The page reads the account on every connected computer (each computer keeps its own "Not used" flag, `SavedAccount::sign_in_ignored`), and the shown computer's from the page's own read.
//! 2026-12-14: the pop-up's "Don't use" x was removed at the user's word (CDXC:AgentProviders 2026-12-14 in the pop-up's computers.rs), so "Don't use there" lives here too, in a signed-out computer's ⋯ menu.
//! 2027-01-01 (Q4166, "One line until something needs you"): a "Not used" computer's row offers "Sign in there", which also takes the flag off; "Use there again" where its sign-in still works. Replaces "Use here again".
//! SEE-ALSO: apps/desktop/src/app/window/account_usage/computers.rs (the pop-up's Computers card).
use super::super::super::super::native_modal_kit::{hsla, tr_text};
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, keep_answer, last_answer, settings_icon,
    settings_sized_button, settings_small_icon_item,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{store_host_message, store_machine_gxserver_rpc};
use super::super::machine_picker::store_choices;
use super::AccountsTab;
use super::client::{LIST, PAGE};
use super::data::{Account, AccountsState};
use super::menus::MenuRow;
use super::widgets::fold_row;
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::h_flex;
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
pub(super) enum Standing {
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
            Standing::NotUsed => "Not used",
            Standing::TurnedOff => "Paused",
            Standing::CantReach => "Can't reach it right now",
            Standing::Reading => "Reading…",
            Standing::NotAdded => "Not added",
        }
    }
}

/// One computer the account is saved on.
#[derive(Clone)]
pub(super) struct OnComputer {
    /// `None` is this computer.
    pub(super) machine: Option<String>,
    /// "This computer", or its saved name.
    pub(super) name: String,
    /// The one the page shows.
    pub(super) here: bool,
    pub(super) standing: Standing,
    /// The account as that computer answered.
    pub(super) account: Option<Account>,
    icon: &'static str,
}

impl OnComputer {
    /// Its name inside a sentence: "Signed out on this computer".
    pub(super) fn place(&self) -> String {
        match &self.machine {
            None => tr("this computer").to_string(),
            Some(_) => self.name.clone(),
        }
    }

    fn words(&self) -> String {
        match (&self.account, self.standing) {
            (Some(account), Standing::SignedIn) => account.signed_in_words(),
            _ => tr_text(self.standing.words()).to_string(),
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
    /// The shown computer, then each other one the account is saved on. One that hasn't answered yet
    /// is in it too, and one that was drawn stays until the page is opened again, so nothing under
    /// its row moves.
    pub(super) fn on_computers(
        &mut self,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Vec<OnComputer> {
        let id = account.id();
        let shown = self.client.read(cx).machine().map(str::to_string);
        let mut computers: Vec<OnComputer> = Vec::new();
        for choice in store_choices(self.store.read(cx)) {
            let icon = device_icon(&choice.name);
            let name = match &choice.machine_id {
                None => tr("This computer").to_string(),
                Some(_) => choice.name.clone(),
            };
            if choice.machine_id == shown {
                computers.insert(
                    0,
                    OnComputer {
                        machine: choice.machine_id,
                        name,
                        here: true,
                        standing: Standing::of(account),
                        account: Some(account.clone()),
                        icon,
                    },
                );
                continue;
            }
            // Only connected computers, as the page's machine picker lists them (CDXC:RemoteMachines
            // 2026-11-10 in machine_picker.rs): one that isn't can't say how the account stands there.
            if choice.unavailable.is_some() {
                continue;
            }
            let read = self.computer_read(choice.machine_id.as_deref(), cx);
            let there = match &read {
                ComputerRead::Read(state) => state
                    .accounts()
                    .into_iter()
                    .find(|other| other.id() == id && other.registered()),
                _ => None,
            };
            computers.push(OnComputer {
                machine: choice.machine_id,
                name,
                here: false,
                standing: match (&read, &there) {
                    (ComputerRead::Reading, _) => Standing::Reading,
                    (ComputerRead::Failed, _) => Standing::CantReach,
                    (ComputerRead::Read(_), Some(there)) => Standing::of(there),
                    (ComputerRead::Read(_), None) => Standing::NotAdded,
                },
                account: there,
                icon,
            });
        }
        // Whatever the list of computers says, the one shown is in it.
        if !computers.iter().any(|computer| computer.here) {
            let name = self
                .shown_machine_name(cx)
                .unwrap_or_else(|| tr("This computer").to_string());
            computers.insert(
                0,
                OnComputer {
                    icon: device_icon(&name),
                    machine: shown,
                    name,
                    here: true,
                    standing: Standing::of(account),
                    account: Some(account.clone()),
                },
            );
        }
        // A computer whose read failed says nothing unless the account is known on another, and one
        // without the account says nothing at all.
        let saved = computers
            .iter()
            .filter(|computer| {
                !matches!(
                    computer.standing,
                    Standing::CantReach | Standing::Reading | Standing::NotAdded
                )
            })
            .count();
        let not_used = computers
            .iter()
            .any(|computer| computer.standing == Standing::NotUsed);
        let told = saved >= 2 || not_used;
        let drawn =
            |machine: &Option<String>| format!("{id}:{}", machine.as_deref().unwrap_or("local"));
        computers.retain(|computer| {
            computer.here
                || computer.standing == Standing::Reading
                || self.sign_in_rows.contains(&drawn(&computer.machine))
                || (told && computer.standing != Standing::NotAdded)
        });
        self.sign_in_rows
            .extend(computers.iter().map(|computer| drawn(&computer.machine)));
        computers
    }

    /// A row for each computer, then the ones the account isn't used on under one line.
    pub(super) fn computer_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = account.id();
        let (unused, used): (Vec<_>, Vec<_>) = self
            .on_computers(account, cx)
            .into_iter()
            .partition(|computer| computer.standing == Standing::NotUsed);
        let mut rows: Vec<AnyElement> = used
            .iter()
            .map(|computer| self.computer_row(p, account, computer, cx))
            .collect();
        if unused.is_empty() {
            return rows;
        }
        let open = self.editor_draft(account).unused_open;
        let title = match unused.len() {
            1 => tr_args(
                "Not used on {computer}",
                &[("computer", &unused[0].place())],
            ),
            count => tr_args(
                "Not used on {count} computers",
                &[("count", &count.to_string())],
            ),
        };
        let names = (unused.len() > 1 && !open).then(|| {
            let names: Vec<&str> = unused.iter().map(|other| other.name.as_str()).collect();
            names.join(", ")
        });
        let toggled = id.clone();
        rows.push(fold_row(
            p,
            SharedString::from(format!("account-{id}-unused")),
            open,
            title,
            names.or_else(|| Some(tr("Nothing asks you to sign in there.").to_string())),
            move |page: &mut Self, _window, cx| {
                page.update_editor(&toggled, cx, |draft| draft.unused_open = !draft.unused_open)
            },
            cx,
        ));
        if open {
            rows.extend(
                unused
                    .iter()
                    .map(|computer| self.computer_row(p, account, computer, cx)),
            );
        }
        rows
    }

    fn computer_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        computer: &OnComputer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let key = computer.machine.clone().unwrap_or_else(|| "local".into());
        let busy = self.client.read(cx).off(cx);
        let asks = computer.standing == Standing::SignedOut
            || computer
                .account
                .as_ref()
                .is_some_and(Account::sign_in_ends_soon);
        // A computer that needs the user has the button on its row; on one that works, signing in
        // again is in its menu.
        let words = match (computer.standing, computer.here) {
            (Standing::SignedOut, true) => "Sign in",
            (Standing::SignedOut, false) => "Sign in there",
            (_, true) => "Sign in again",
            (_, false) => "Sign in again there",
        };
        let (sign_in_id, there) = (id.clone(), computer.clone());
        let sign_in =
            move |page: &mut Self, cx: &mut Context<Self>| page.sign_in_on(&sign_in_id, &there, cx);
        let end = match computer.standing {
            Standing::SignedIn if !asks => Some(self.render_more_menu(
                p,
                &format!("sign-in-{key}"),
                "More",
                vec![MenuRow::action(words, sign_in).off(busy)],
                cx,
            )),
            Standing::SignedIn | Standing::SignedOut => {
                let button = settings_sized_button(
                    p,
                    SharedString::from(format!("account-{id}-sign-in-{key}")),
                    words,
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Sm,
                    busy,
                    None,
                    move |page: &mut Self, _window, cx| sign_in(page, cx),
                    cx,
                );
                let menu = (computer.standing == Standing::SignedOut).then(|| {
                    let (not_used, machine) = (id.clone(), computer.machine.clone());
                    let words = if computer.machine.is_none() {
                        "Don't use here"
                    } else {
                        "Don't use there"
                    };
                    let rows = vec![
                        MenuRow::action(words, move |page: &mut Self, cx| {
                            page.set_not_used_on(not_used.clone(), machine.clone(), true, cx)
                        })
                        .off(busy),
                    ];
                    self.render_more_menu(p, &format!("sign-in-{key}"), "More", rows, cx)
                });
                Some(
                    h_flex()
                        .gap(px(8.0))
                        .child(button)
                        .children(menu)
                        .into_any_element(),
                )
            }
            Standing::NotUsed => {
                let (id, there) = (id.clone(), computer.clone());
                let signed_out = computer
                    .account
                    .as_ref()
                    .is_some_and(Account::needs_sign_in);
                let words = match (signed_out, computer.here) {
                    (true, true) => "Sign in",
                    (true, false) => "Sign in there",
                    (false, true) => "Use here again",
                    (false, false) => "Use there again",
                };
                Some(settings_sized_button(
                    p,
                    SharedString::from(format!("account-{id}-use-again-{key}")),
                    words,
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    busy,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.set_not_used_on(id.clone(), there.machine.clone(), false, cx);
                        if signed_out {
                            page.sign_in_on(&id, &there, cx);
                        }
                    },
                    cx,
                ))
            }
            Standing::CantReach => Some(self.read_again_button(p, computer.machine.clone(), cx)),
            Standing::TurnedOff | Standing::Reading | Standing::NotAdded => None,
        };
        let words = (computer.standing != Standing::NotUsed).then(|| {
            div()
                .text_size(px(13.0))
                .text_color(hsla(if asks { p.foreground } else { p.muted }))
                .child(computer.words())
        });
        settings_small_icon_item(
            p,
            settings_icon(computer.icon, 16.0, p.muted).into_any_element(),
            computer.name.clone(),
            None,
            Some(
                h_flex()
                    .gap(px(12.0))
                    .items_center()
                    .children(words)
                    .children(end)
                    .into_any_element(),
            ),
        )
    }

    /// Starts the account's sign-in on `computer`: right here, or on its own page, which the whole
    /// of Settings goes to first (each computer signs in by itself).
    pub(super) fn sign_in_on(&mut self, id: &str, computer: &OnComputer, cx: &mut Context<Self>) {
        if computer.here {
            let account = self.client.read(cx).data.as_ref().and_then(|data| {
                data.accounts()
                    .into_iter()
                    .find(|account| account.id() == id)
            });
            if let Some(account) = account {
                self.select_pane(super::Pane::Account(id.to_string()), cx);
                self.start_reconnect(&account, cx);
            }
            return;
        }
        let machine = computer.machine.clone();
        self.sign_in_there = Some((machine.clone(), id.to_string()));
        self.store
            .update(cx, |store, cx| store.set_picked_machine(machine, cx));
        cx.notify();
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

    /// "Sign in there" on a "Not used" computer and "Don't use there": sets the account's "Not used" flag on `machine`,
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
