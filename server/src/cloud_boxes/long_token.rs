//! The part of `auth/cloud-box-logins.json` that belongs to the user's other computers: which of
//! them may use a Claude account's one-year token, and what each was last told. agent_logins.rs
//! owns the file and the token itself, which boxes and computers share; what is sent, and when, is
//! accounts/long_token/.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::agent_logins::{
    cancel_run_for, make_token, read_store, run_for, update_store, Run, Store, Token, Uses,
};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LongToken {
    #[serde(default)]
    pub(super) made_at: String,
    /// As [`Token::made_on`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) made_on: Option<String>,
    /// Gone once the user ended the token, while a computer still has to drop it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sealed_token: Option<String>,
    /// It may take over on this computer when the sign-in ends (accounts/long_token/night_cover.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    night_cover: bool,
    /// By server id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    computers: BTreeMap<String, TokenComputer>,
}

/// One computer the user ticked, or unticked and that still has to drop the token.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct TokenComputer {
    pub(crate) name: String,
    pub(crate) allowed: bool,
    /// The token may have reached it, so unticking has to tell it.
    pub(crate) tried: bool,
    /// The day the token was made that its answer was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) answered_for: Option<String>,
    /// Its last answer.
    pub(crate) state: ComputerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) detail: Option<String>,
}

impl TokenComputer {
    fn untick(&mut self) {
        self.allowed = false;
        self.state = ComputerState::Waiting;
        self.detail = None;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ComputerState {
    /// Its chats can run on the token.
    Ready,
    /// It has a normal sign-in for this account.
    SignedInThere,
    /// Its Ghostex is too old.
    Older,
    /// It said no; `detail` says why.
    Error,
    /// It held the token and no longer does (the account was removed or signed in there). Not sent
    /// again until the user ticks it again.
    Gone,
    /// Nothing answered yet: it is told when it can be reached.
    #[default]
    #[serde(other)]
    Waiting,
}

/// What a computer has to be told now.
pub(crate) enum Errand {
    Send {
        made_at: String,
        sealed: String,
        ends_at: Option<DateTime<Utc>>,
    },
    Drop,
}

impl Errand {
    fn about(&self) -> Option<&str> {
        match self {
            Errand::Send { made_at, .. } => Some(made_at),
            Errand::Drop => None,
        }
    }
}

fn errand(store: &Store, account_id: &str, server_id: &str) -> Option<Errand> {
    let computer = store
        .long_tokens
        .get(account_id)?
        .computers
        .get(server_id)?;
    if !computer.allowed {
        return Some(Errand::Drop);
    }
    let token = store.token(account_id).filter(|token| !token.ended())?;
    let settled = computer.answered_for.as_deref() == Some(token.made_at.as_str())
        && matches!(
            computer.state,
            ComputerState::Ready | ComputerState::SignedInThere | ComputerState::Gone
        );
    (!settled).then(|| Errand::Send {
        ends_at: token.ends_at(),
        made_at: token.made_at,
        sealed: token.sealed,
    })
}

/// Every computer that still has to be told something, as (account id, server id).
pub(crate) fn errands(paths: &GxserverPaths) -> Vec<(String, String)> {
    let store = read_store(paths);
    store
        .long_tokens
        .iter()
        .flat_map(|(account_id, long)| {
            long.computers
                .keys()
                .map(move |server_id| (account_id.clone(), server_id.clone()))
        })
        .filter(|(account_id, server_id)| errand(&store, account_id, server_id).is_some())
        .collect()
}

pub(crate) fn errand_for(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
) -> Option<Errand> {
    errand(&read_store(paths), account_id, server_id)
}

/// The computers whose chats run on a token, as (account id, server id): they get usage readings.
pub(crate) fn computers_on_tokens(paths: &GxserverPaths) -> Vec<(String, String)> {
    read_store(paths)
        .long_tokens
        .iter()
        .flat_map(|(account_id, long)| {
            long.computers
                .iter()
                .filter(|(_, computer)| computer.allowed && computer.state == ComputerState::Ready)
                .map(move |(server_id, _)| (account_id.clone(), server_id.clone()))
        })
        .collect()
}

/// Notes that the computer is about to be told, and answers whether it may have the token already.
/// `None` when the user changed their mind since `errand` was read.
pub(crate) fn note_trying(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
    errand: &Errand,
) -> Result<Option<bool>, String> {
    let mut had = None;
    update_store(paths, |store| {
        let still_wanted = self::errand(store, account_id, server_id)
            .is_some_and(|now| now.about() == errand.about());
        if let Some(computer) = computer_mut(store, account_id, server_id).filter(|_| still_wanted)
        {
            had = Some(std::mem::replace(&mut computer.tried, true));
        }
    })?;
    Ok(had)
}

/// The computer's Ghostex is too old to take a token, so it never got one: unticking it is enough.
pub(crate) fn note_never_had(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
) -> Result<(), String> {
    update_store(paths, |store| {
        if let Some(computer) = computer_mut(store, account_id, server_id) {
            computer.tried = false;
        }
    })
}

/// Keeps what the computer answered to `errand`, or why it couldn't be told.
pub(crate) fn note_answer(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
    errand: &Errand,
    state: ComputerState,
    detail: Option<String>,
) -> Result<(), String> {
    update_store(paths, |store| {
        if let Some(computer) = computer_mut(store, account_id, server_id) {
            computer.answered_for = errand.about().map(str::to_string);
            computer.state = state;
            computer.detail = detail;
        }
    })
}

/// A usage reading was refused: the computer no longer holds the token it got.
pub(crate) fn note_gone(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
) -> Result<(), String> {
    update_store(paths, |store| {
        if let Some(computer) = computer_mut(store, account_id, server_id)
            .filter(|computer| computer.allowed && computer.state == ComputerState::Ready)
        {
            computer.state = ComputerState::Gone;
            computer.detail = None;
        }
    })
}

/// The computer no longer holds the token.
pub(crate) fn note_dropped(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
) -> Result<(), String> {
    update_store(paths, |store| {
        let Some(long) = store.long_tokens.get_mut(account_id) else {
            return;
        };
        match long.computers.get_mut(server_id) {
            // Ticked again meanwhile: it gets the token anew.
            Some(computer) if computer.allowed => {
                computer.answered_for = None;
                computer.state = ComputerState::Waiting;
                computer.detail = None;
            }
            _ => {
                long.computers.remove(server_id);
            }
        }
        forget_if_over(store, account_id);
    })
}

fn computer_mut<'a>(
    store: &'a mut Store,
    account_id: &str,
    server_id: &str,
) -> Option<&'a mut TokenComputer> {
    store
        .long_tokens
        .get_mut(account_id)?
        .computers
        .get_mut(server_id)
}

/// An ended token's entry goes once every computer has dropped it.
fn forget_if_over(store: &mut Store, account_id: &str) {
    if store
        .long_tokens
        .get(account_id)
        .is_some_and(|long| long.sealed_token.is_none() && long.computers.is_empty())
    {
        store.long_tokens.remove(account_id);
    }
}

/// Ticks or unticks a computer. An error is a sentence for the user.
pub(crate) fn allow(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
    name: &str,
    allowed: bool,
) -> Result<(), String> {
    let mut missing = false;
    update_store(paths, |store| {
        if !allowed {
            let Some(long) = store.long_tokens.get_mut(account_id) else {
                return;
            };
            match long.computers.get_mut(server_id) {
                Some(computer) if computer.tried => computer.untick(),
                _ => {
                    long.computers.remove(server_id);
                }
            }
            forget_if_over(store, account_id);
            return;
        }
        let Some(token) = store.token(account_id).filter(|token| !token.ended()) else {
            missing = true;
            return;
        };
        // From here on the token is the computers' too, so removing it from boxes keeps it.
        store.put_token(account_id, &token, Uses::COMPUTERS);
        let Some(long) = store.long_tokens.get_mut(account_id) else {
            return;
        };
        let computer = long.computers.entry(server_id.to_string()).or_default();
        if !name.is_empty() {
            computer.name = name.to_string();
        }
        computer.allowed = true;
        // Ticking is also how the user asks for another try.
        computer.answered_for = None;
        computer.state = ComputerState::Waiting;
        computer.detail = None;
    })?;
    if missing {
        return Err("Make a token for this account first.".to_string());
    }
    Ok(())
}

/// Lets the token take over on this computer when the account's sign-in ends, or no longer. An
/// error is a sentence for the user.
pub(crate) fn allow_night_cover(
    paths: &GxserverPaths,
    account_id: &str,
    allowed: bool,
) -> Result<(), String> {
    let mut missing = false;
    update_store(paths, |store| {
        if allowed {
            let Some(token) = store.token(account_id).filter(|token| !token.ended()) else {
                missing = true;
                return;
            };
            // As in `allow`: from here on it is this computer's too, not only the boxes'.
            store.put_token(account_id, &token, Uses::COMPUTERS);
        }
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.night_cover = allowed;
        }
    })?;
    if missing {
        return Err("Make a token for this account first.".to_string());
    }
    Ok(())
}

/// A token that may take over on this computer.
pub(crate) struct CoverToken {
    pub(crate) sealed: String,
    pub(crate) made_at: String,
    pub(crate) ends_at: Option<DateTime<Utc>>,
}

/// The account's token, while it hasn't ended and the user lets it take over here.
pub(crate) fn cover_token(paths: &GxserverPaths, account_id: &str) -> Option<CoverToken> {
    let store = read_store(paths);
    if !store.long_tokens.get(account_id)?.night_cover {
        return None;
    }
    let token = store.token(account_id).filter(|token| !token.ended())?;
    Some(CoverToken {
        ends_at: token.ends_at(),
        sealed: token.sealed,
        made_at: token.made_at,
    })
}

/// The account's sealed token, ended or not.
pub(crate) fn sealed_token(paths: &GxserverPaths, account_id: &str) -> Option<String> {
    Some(read_store(paths).token(account_id)?.sealed)
}

/// Forgets the account's token here, for boxes too, and has every computer drop it.
pub(crate) fn end(paths: &GxserverPaths, account_id: &str) -> Result<(), String> {
    cancel_run_for(account_id, Uses::COMPUTERS);
    update_store(paths, |store| {
        store.logins.remove(account_id);
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.sealed_token = None;
            long.night_cover = false;
            long.computers.retain(|_, computer| computer.tried);
            long.computers.values_mut().for_each(TokenComputer::untick);
        }
        forget_if_over(store, account_id);
    })
}

/// Starts `claude setup-token` for the account.
pub(crate) fn make(state: &Arc<AppState>, account_id: &str) -> Result<(), DomainStateError> {
    make_token(state, account_id, Uses::COMPUTERS)
}

/// Stops the run started by [`make`]; the token before it stays.
pub(crate) fn cancel(account_id: &str) {
    cancel_run_for(account_id, Uses::COMPUTERS);
}

/// Where an account's token stands. Never the token.
#[derive(Default)]
pub(crate) struct TokenView {
    pub(crate) waiting: bool,
    pub(crate) auth_url: Option<String>,
    pub(crate) failed: Option<String>,
    /// There is a token, ended or not.
    pub(crate) has_token: bool,
    /// The day it was made; `None` for a pasted token whose day the user didn't know.
    pub(crate) made_at: Option<String>,
    /// Set for a pasted token: when it was added.
    pub(crate) added_at: Option<String>,
    pub(crate) ends_at: Option<DateTime<Utc>>,
    pub(crate) boxes: bool,
    pub(crate) night_cover: bool,
    pub(crate) computers: BTreeMap<String, TokenComputer>,
}

/// Every account with a token or one being made or dropped, by account id.
pub(crate) fn views(paths: &GxserverPaths) -> BTreeMap<String, TokenView> {
    let store = read_store(paths);
    let mut views: BTreeMap<String, TokenView> = BTreeMap::new();
    for account_id in store.logins.keys().chain(store.long_tokens.keys()) {
        let token = store.token(account_id);
        let long = store.long_tokens.get(account_id);
        let computers = long.map(|long| long.computers.clone()).unwrap_or_default();
        if token.is_none() && computers.is_empty() {
            continue;
        }
        let has_token = token.is_some();
        let ends_at = token.as_ref().and_then(Token::ends_at);
        let (made_at, added_at) = match token {
            Some(Token {
                made_at,
                made_on: Some(day),
                ..
            }) => (Some(day).filter(|day| !day.is_empty()), Some(made_at)),
            Some(token) => (Some(token.made_at), None),
            None => (None, None),
        };
        views.insert(
            account_id.clone(),
            TokenView {
                has_token,
                ends_at,
                made_at,
                added_at,
                boxes: store.logins.contains_key(account_id),
                night_cover: long.is_some_and(|long| long.night_cover),
                computers,
                ..TokenView::default()
            },
        );
    }
    views
}

/// The account's running or failed [`make`], added to its view.
pub(crate) fn add_run(view: &mut TokenView, account_id: &str) {
    match run_for(account_id, Uses::COMPUTERS) {
        Some(Run::Waiting { auth_url, .. }) => {
            view.waiting = true;
            view.auth_url = auth_url;
        }
        Some(Run::Failed(message, _)) => view.failed = Some(message),
        None => {}
    }
}

/// Every token's account id, the day it ends, and what uses it, for the reminder
/// (accounts/sign_in_ends.rs).
pub(crate) fn tokens_end(paths: &GxserverPaths) -> Vec<TokenEnd> {
    let store = read_store(paths);
    let mut ids: Vec<&String> = store
        .logins
        .keys()
        .chain(store.long_tokens.keys())
        .collect();
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|account_id| {
            Some(TokenEnd {
                ends_at: store.token(account_id)?.ends_at()?,
                account_id: account_id.clone(),
                boxes: store.logins.contains_key(account_id),
                on_computers: store.long_tokens.get(account_id).is_some_and(|long| {
                    long.night_cover || long.computers.values().any(|computer| computer.allowed)
                }),
            })
        })
        .collect()
}

pub(crate) struct TokenEnd {
    pub(crate) account_id: String,
    pub(crate) ends_at: DateTime<Utc>,
    pub(crate) boxes: bool,
    pub(crate) on_computers: bool,
}
