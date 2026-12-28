//! The part of `auth/cloud-box-logins.json` that belongs to the user's computers: what this one
//! does with a Claude account's one-year token, which others may use it, and what each was last
//! told. A token another computer sent is kept here too (`from`). agent_logins.rs owns the file and
//! the token itself, which boxes and computers share; what is sent, and when, is
//! accounts/long_token/.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
use ghostex_gx_protocol::year_sign_in::TokenUse;
use serde::{Deserialize, Serialize};

pub(crate) use super::agent_logins::Asks;
use super::agent_logins::{
    accept, began, cancel_run_for, made, make_token, read_store, run_for, update_store, Run, Store,
    Token, Uses,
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
    /// As [`Token::sure`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) sure: bool,
    /// It may take over on this computer when the sign-in ends (accounts/long_token/night_cover.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    night_cover: bool,
    /// How this computer uses it when the wizard set it up. Without it the token only covers for
    /// chats that no other account can take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    here: Option<TokenUse>,
    /// The time of the pick `here` comes from, so that hearing it twice changes nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    picked_at: String,
    /// The user picked that it takes the place of the normal sign-in here
    /// (night_cover/change_over.rs), and that hasn't happened yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    changes: bool,
    /// The computer that made it and tells the others; none for one made or pasted here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) from: Option<TokenFrom>,
    /// By server id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    computers: BTreeMap<String, TokenComputer>,
}

impl LongToken {
    fn pick(&mut self, uses: TokenUse, picked_at: String) {
        if self.picked_at != picked_at {
            self.changes = uses == TokenUse::Now;
            self.picked_at = picked_at;
        }
        self.here = Some(uses);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TokenFrom {
    pub(crate) server_id: String,
    pub(crate) name: String,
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
    /// The day the token was made that was sent last. It names the token once it is taken back,
    /// when nothing else of it is left here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sent_made_at: Option<String>,
    /// Its last answer.
    pub(crate) state: ComputerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) detail: Option<String>,
    /// What it does with the token; see [`TokenUse`].
    #[serde(rename = "use")]
    pub(crate) uses: TokenUse,
    /// When the user picked that; the computer follows each pick once.
    pub(crate) picked_at: String,
    /// Its earlier normal sign-in is locked away there and works until then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kept_until: Option<String>,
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
    /// Its chats run on the token.
    Ready,
    /// It has the token, which takes the normal sign-in's place once the chats there are idle.
    Changing,
    /// It has the token and a normal sign-in, which runs until it ends.
    StandsBy,
    /// Claude no longer takes the token there.
    Refused,
    /// What Ghostex 14.3.0 answers when it has a normal sign-in: it then keeps no token.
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
        uses: TokenUse,
        picked_at: String,
    },
    Drop,
}

impl Errand {
    /// Which token, and which pick of the user.
    fn about(&self) -> Option<(&str, &str)> {
        match self {
            Errand::Send {
                made_at, picked_at, ..
            } => Some((made_at, picked_at)),
            Errand::Drop => None,
        }
    }
}

fn errand(store: &Store, account_id: &str, server_id: &str) -> Option<Errand> {
    let long = store.long_tokens.get(account_id)?;
    let computer = long.computers.get(server_id)?;
    if !computer.allowed {
        return Some(Errand::Drop);
    }
    // The computer that made the newest one tells the others.
    if long.from.is_some() {
        return None;
    }
    let token = store.token(account_id).filter(|token| !token.ended())?;
    let settled = computer.answered_for.as_deref() == Some(token.made_at.as_str())
        && matches!(
            computer.state,
            ComputerState::Ready
                | ComputerState::Changing
                | ComputerState::StandsBy
                | ComputerState::Refused
                | ComputerState::Gone
        );
    (!settled).then(|| Errand::Send {
        ends_at: token.ends_at(),
        made_at: token.made_at,
        sealed: token.sealed,
        uses: computer.uses.clone(),
        picked_at: computer.picked_at.clone(),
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
            if let Errand::Send { made_at, .. } = errand {
                computer.sent_made_at = Some(made_at.clone());
            }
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
            // The user chose something else while it was told: that is still to be told.
            if errand
                .about()
                .is_none_or(|(_, picked_at)| picked_at == computer.picked_at)
            {
                computer.answered_for = errand.about().map(|(made_at, _)| made_at.to_string());
            }
            computer.state = state;
            computer.detail = detail;
        }
    })
}

/// What the computer said about the tokens it got (accounts/long_token/about.rs). True when that is
/// new.
pub(crate) fn note_about(
    paths: &GxserverPaths,
    server_id: &str,
    accounts: &BTreeMap<String, Said>,
) -> bool {
    let store = read_store(paths);
    let news: Vec<(String, Said)> = store
        .long_tokens
        .iter()
        .filter_map(|(id, long)| {
            let computer = long.computers.get(server_id)?;
            // One that is still to be told something says nothing about it yet.
            if errand(&store, id, server_id).is_some() || long.from.is_some() {
                return None;
            }
            let says = accounts.get(id).cloned().unwrap_or(Said {
                state: ComputerState::Gone,
                kept_until: None,
            });
            (computer.state != says.state || computer.kept_until != says.kept_until)
                .then(|| (id.clone(), says))
        })
        .collect();
    if news.is_empty() {
        return false;
    }
    update_store(paths, |store| {
        for (id, says) in news {
            if let Some(computer) =
                computer_mut(store, &id, server_id).filter(|computer| computer.allowed)
            {
                computer.state = says.state;
                computer.kept_until = says.kept_until;
                computer.detail = None;
            }
        }
    })
    .is_ok()
}

/// What a computer said about one account.
#[derive(Clone)]
pub(crate) struct Said {
    pub(crate) state: ComputerState,
    pub(crate) kept_until: Option<String>,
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

/// Makes the account's token the computers' too, unless it is already: false without one that still
/// works. One from another computer never goes over this computer's own token for boxes.
fn for_computers(store: &mut Store, account_id: &str) -> bool {
    let Some(token) = store.token(account_id).filter(|token| !token.ended()) else {
        return false;
    };
    let is_theirs = store
        .long_tokens
        .get(account_id)
        .is_some_and(|long| long.sealed_token.as_deref() == Some(token.sealed.as_str()));
    if !is_theirs {
        store.put_token(account_id, &token, Uses::COMPUTERS);
    }
    true
}

/// Whether Claude said that the token is this account's.
pub(crate) fn is_sure(paths: &GxserverPaths, account_id: &str) -> bool {
    read_store(paths)
        .token(account_id)
        .is_some_and(|token| token.sure)
}

/// Claude said that the token `sealed` is this account's.
pub(crate) fn note_sure(
    paths: &GxserverPaths,
    account_id: &str,
    sealed: &str,
) -> Result<(), String> {
    update_store(paths, |store| {
        if store
            .token(account_id)
            .is_none_or(|token| token.sealed != sealed)
            || !for_computers(store, account_id)
        {
            return;
        }
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.sure = true;
        }
    })
}

/// Ticks a computer, which then does `uses` with the token, or unticks it with `None`. An error is
/// a sentence for the user.
pub(crate) fn allow(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
    name: &str,
    uses: Option<TokenUse>,
) -> Result<(), String> {
    let mut missing = false;
    update_store(paths, |store| {
        let Some(uses) = uses else {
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
        };
        // From here on the token is the computers' too, so removing it from boxes keeps it.
        if !for_computers(store, account_id) {
            missing = true;
            return;
        }
        let Some(long) = store.long_tokens.get_mut(account_id) else {
            return;
        };
        let computer = long.computers.entry(server_id.to_string()).or_default();
        if !name.is_empty() {
            computer.name = name.to_string();
        }
        computer.allowed = true;
        computer.uses = uses;
        computer.picked_at = Utc::now().to_rfc3339();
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
        if allowed && !for_computers(store, account_id) {
            missing = true;
            return;
        }
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.night_cover = allowed;
            if !allowed {
                long.here = None;
                long.changes = false;
            }
        }
    })?;
    if missing {
        return Err("Make a token for this account first.".to_string());
    }
    Ok(())
}

/// What this computer does with the account's token from now on. An error is a sentence for the
/// user.
pub(crate) fn use_here(
    paths: &GxserverPaths,
    account_id: &str,
    uses: TokenUse,
) -> Result<(), String> {
    allow_night_cover(paths, account_id, true)?;
    update_store(paths, |store| {
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.pick(uses, Utc::now().to_rfc3339());
        }
    })
}

/// The one-year sign-in took the normal one's place here, or the user signed in normally since, so
/// that pick is over.
pub(crate) fn change_is_over(paths: &GxserverPaths, account_id: &str) {
    if !here(account_id).is_some_and(|here| here.changes) {
        return;
    }
    let _ = update_store(paths, |store| {
        if let Some(long) = store.long_tokens.get_mut(account_id) {
            long.changes = false;
        }
    });
}

/// A token another computer made: kept like one made here, but that computer tells the others.
/// True when it is a new one.
pub(crate) fn keep_sent(
    paths: &GxserverPaths,
    account_id: &str,
    from: TokenFrom,
    token: SentToken,
    uses: TokenUse,
) -> Result<bool, String> {
    let sealed = crate::vault::seal(paths, token.value)?;
    // Its year began a year before it ends; "" says that nobody knows the day.
    let made_on = token
        .ends_at
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| began(at.with_timezone(&Utc)).to_rfc3339())
        .unwrap_or_default();
    let mut new = false;
    let picked_at = token.picked_at.to_string();
    update_store(paths, |store| {
        let token = Token {
            made_at: token.made_at.to_string(),
            made_on: Some(made_on),
            sealed,
            sure: token.sure,
        };
        new = keep_in(store, account_id, from, token, uses, picked_at);
    })?;
    Ok(new)
}

fn keep_in(
    store: &mut Store,
    account_id: &str,
    from: TokenFrom,
    token: Token,
    uses: TokenUse,
    picked_at: String,
) -> bool {
    // One approved here or on a third computer since is newer, and that one is told to the others.
    if store.long_tokens.get(account_id).is_some_and(|long| {
        long.sealed_token.is_some() && made(&long.made_at) > made(&token.made_at)
    }) {
        return false;
    }
    let new = store.long_tokens.get(account_id).is_none_or(|long| {
        long.from.as_ref().map(|from| &from.server_id) != Some(&from.server_id)
            || long.made_at != token.made_at
            || long.sealed_token.is_none()
    });
    let long = store.long_tokens.entry(account_id.to_string()).or_default();
    // Not `put_token`: this computer's own token for boxes stays, also when that computer takes
    // this one back.
    if new {
        long.made_at = token.made_at;
        long.made_on = token.made_on;
        long.sealed_token = Some(token.sealed);
        long.sure = token.sure;
    }
    long.from = Some(from);
    long.night_cover = true;
    long.pick(uses, picked_at);
    new
}

pub(crate) struct SentToken<'a> {
    pub(crate) value: &'a str,
    /// Tells it apart from the account's token before it.
    pub(crate) made_at: &'a str,
    /// RFC3339, when anybody knows it.
    pub(crate) ends_at: Option<&'a str>,
    pub(crate) picked_at: &'a str,
    /// Claude told the other computer that it is this account's.
    pub(crate) sure: bool,
}

/// What this computer knows of an account's token, for the readers that run for every row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Here {
    pub(crate) uses: Option<TokenUse>,
    /// It still has to take the normal sign-in's place.
    pub(crate) changes: bool,
    pub(crate) from: Option<TokenFrom>,
    pub(crate) ends_at: Option<DateTime<Utc>>,
    has_token: bool,
}

/// As of the last read or write of the file.
static HERE: RwLock<BTreeMap<String, Here>> = RwLock::new(BTreeMap::new());

pub(super) fn remember(store: &Store) {
    let here = store
        .long_tokens
        .iter()
        .map(|(id, long)| {
            let token = store.token(id);
            (
                id.clone(),
                Here {
                    uses: long.here.clone().filter(|_| long.night_cover),
                    changes: long.changes && long.night_cover,
                    from: long.from.clone(),
                    ends_at: token.as_ref().and_then(Token::ends_at),
                    has_token: token.is_some_and(|token| !token.ended()),
                },
            )
        })
        .collect();
    *HERE.write().unwrap_or_else(|e| e.into_inner()) = here;
}

/// Reads the file once, before anything asks [`here`].
pub(crate) fn load(paths: &GxserverPaths) {
    remember(&read_store(paths));
}

/// The account's token that this computer uses or may use, while it hasn't ended.
pub(crate) fn here(account_id: &str) -> Option<Here> {
    HERE.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(account_id)
        .filter(|here| here.has_token)
        .cloned()
}

/// Every account the wizard set up on this computer.
pub(crate) fn uses_here() -> Vec<String> {
    HERE.read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, here)| here.has_token && here.uses.is_some())
        .map(|(id, _)| id.clone())
        .collect()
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

/// The day the account's token was made, which tells it from the one before.
pub(crate) fn made_at(paths: &GxserverPaths, account_id: &str) -> Option<String> {
    Some(read_store(paths).token(account_id)?.made_at)
}

/// [`made_at`] of the token that was last sent to the computer.
pub(crate) fn sent_made_at(
    paths: &GxserverPaths,
    account_id: &str,
    server_id: &str,
) -> Option<String> {
    let store = read_store(paths);
    let computer = store
        .long_tokens
        .get(account_id)?
        .computers
        .get(server_id)?;
    computer
        .sent_made_at
        .clone()
        .or_else(|| computer.answered_for.clone())
}

/// The account's sealed token, ended or not.
pub(crate) fn sealed_token(paths: &GxserverPaths, account_id: &str) -> Option<String> {
    Some(read_store(paths).token(account_id)?.sealed)
}

/// Forgets the account's token here, for boxes too, and has every computer drop it.
pub(crate) fn end(paths: &GxserverPaths, account_id: &str) -> Result<(), String> {
    cancel_run_for(account_id, Uses::COMPUTERS);
    update_store(paths, |store| end_in(store, account_id))
}

fn end_in(store: &mut Store, account_id: &str) {
    // With one from another computer, the boxes' token is this computer's own.
    if store
        .long_tokens
        .get(account_id)
        .is_none_or(|long| long.from.is_none())
    {
        store.logins.remove(account_id);
    }
    if let Some(long) = store.long_tokens.get_mut(account_id) {
        long.sealed_token = None;
        long.sure = false;
        long.night_cover = false;
        long.here = None;
        long.changes = false;
        long.from = None;
        long.computers.retain(|_, computer| computer.tried);
        long.computers.values_mut().for_each(TokenComputer::untick);
    }
    forget_if_over(store, account_id);
}

/// Starts `claude setup-token` for the account.
pub(crate) fn make(state: &Arc<AppState>, account_id: &str) -> Result<(), DomainStateError> {
    make_token(state, account_id, Uses::COMPUTERS)
}

/// Stops the run started by [`make`]; the token before it stays.
pub(crate) fn cancel(account_id: &str) {
    cancel_run_for(account_id, Uses::COMPUTERS);
}

/// The user says which account the token belongs to that `asked_for`'s run made and could not
/// place ([`Asks`]). An error is a sentence for the user.
pub(crate) fn use_for(
    paths: &GxserverPaths,
    asked_for: &str,
    account_id: &str,
) -> Result<(), String> {
    accept(paths, asked_for, account_id)
}

/// Where the account's [`make`] stands.
pub(crate) enum Making {
    Approving { auth_url: Option<String> },
    Checking,
    Asks(Asks),
    Failed(String),
}

pub(crate) fn making(account_id: &str) -> Option<Making> {
    Some(match run_for(account_id, Uses::COMPUTERS)? {
        Run::Waiting { auth_url, .. } => Making::Approving { auth_url },
        Run::Checking { .. } => Making::Checking,
        Run::Asks { asks, .. } => Making::Asks(asks),
        Run::Failed(message, _) => Making::Failed(message),
    })
}

/// Where an account's token stands. Never the token.
#[derive(Default)]
pub(crate) struct TokenView {
    pub(crate) waiting: bool,
    pub(crate) auth_url: Option<String>,
    pub(crate) failed: Option<String>,
    /// There is a token, ended or not.
    pub(crate) has_token: bool,
    /// It is known to be this account's.
    pub(crate) sure: bool,
    /// The day it was made; `None` for a pasted token whose day the user didn't know.
    pub(crate) made_at: Option<String>,
    /// Set for a token that was pasted or came from another computer: when it was added.
    pub(crate) added_at: Option<String>,
    pub(crate) ends_at: Option<DateTime<Utc>>,
    pub(crate) boxes: bool,
    pub(crate) night_cover: bool,
    pub(crate) from: Option<TokenFrom>,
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
        let sure = token.as_ref().is_some_and(|token| token.sure);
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
                sure,
                ends_at,
                made_at,
                added_at,
                boxes: store.logins.contains_key(account_id),
                night_cover: long.is_some_and(|long| long.night_cover),
                from: long.and_then(|long| long.from.clone()),
                computers,
                ..TokenView::default()
            },
        );
    }
    views
}

/// The account's running or failed [`make`], added to its view.
pub(crate) fn add_run(view: &mut TokenView, account_id: &str) {
    match making(account_id) {
        Some(Making::Approving { auth_url }) => {
            view.waiting = true;
            view.auth_url = auth_url;
        }
        Some(Making::Checking) => view.waiting = true,
        Some(Making::Asks(asks)) => view.failed = Some(asks.sentence()),
        Some(Making::Failed(message)) => view.failed = Some(message),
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
        // The computer that made one reminds; the others only show its day.
        .filter(|id| {
            store
                .long_tokens
                .get(*id)
                .is_none_or(|long| long.from.is_none())
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "claude-mara";

    fn token(made_at: &str) -> Token {
        Token {
            made_at: made_at.to_string(),
            made_on: Some(String::new()),
            sealed: format!("sealed {made_at}"),
            sure: true,
        }
    }

    fn from(server_id: &str) -> TokenFrom {
        TokenFrom {
            server_id: server_id.to_string(),
            name: server_id.to_string(),
        }
    }

    /// Two computers that both approved an account must agree on the newest one, and only the
    /// computer that made it hands it on.
    #[test]
    fn the_newest_sign_in_wins_and_only_its_computer_sends_it() {
        let mut store = Store::default();
        let (old, new) = ("2026-12-01T10:00:00Z", "2026-12-20T10:00:00Z");
        let sent = |store: &mut Store, picked: &str| {
            let picked = picked.to_string();
            keep_in(store, ID, from("pc"), token(old), TokenUse::Now, picked)
        };
        assert!(sent(&mut store, "first"));
        assert!(store.long_tokens[ID].changes);
        // The user signed in normally there since: hearing the same pick again changes nothing.
        store.long_tokens.get_mut(ID).unwrap().changes = false;
        assert!(!sent(&mut store, "first"));
        assert!(!store.long_tokens[ID].changes);
        assert!(!sent(&mut store, "second"));
        let long = store.long_tokens.get_mut(ID).unwrap();
        assert!(long.changes);
        long.computers.insert(
            "macbook".to_string(),
            TokenComputer {
                allowed: true,
                ..TokenComputer::default()
            },
        );
        assert!(errand(&store, ID, "macbook").is_none());

        // Approved here afterwards: this computer's own now, and the older one doesn't come back.
        store.put_token(ID, &token(new), Uses::COMPUTERS);
        assert!(!sent(&mut store, "third"));
        assert_eq!(store.token(ID).unwrap().sealed, format!("sealed {new}"));
        assert!(matches!(
            errand(&store, ID, "macbook"),
            Some(Errand::Send { made_at, .. }) if made_at == new
        ));

        // Taken back: the computer is told, whoever made the newest one.
        let computer = store.long_tokens.get_mut(ID).unwrap();
        computer.computers.get_mut("macbook").unwrap().allowed = false;
        assert!(matches!(errand(&store, ID, "macbook"), Some(Errand::Drop)));
    }

    /// Claude shows a token once, so one that this computer's boxes use must outlive another
    /// computer's.
    #[test]
    fn a_sent_sign_in_leaves_the_boxes_own_one_alone() {
        let mut store = Store::default();
        let (boxes, sent) = ("2026-12-01T10:00:00Z", "2026-12-20T10:00:00Z");
        store.put_token(ID, &token(boxes), Uses::BOXES);
        let pick = "first".to_string();
        assert!(keep_in(
            &mut store,
            ID,
            from("pc"),
            token(sent),
            TokenUse::Keep,
            pick
        ));
        assert_eq!(store.token(ID).unwrap().sealed, format!("sealed {sent}"));
        end_in(&mut store, ID);
        assert_eq!(store.token(ID).unwrap().sealed, format!("sealed {boxes}"));
    }

    /// Nobody compared a token made for boxes with the account, so it must not become the login of
    /// the user's computers.
    #[test]
    fn an_unchecked_token_for_boxes_never_reaches_the_computers() {
        let mut store = Store::default();
        let (checked, unchecked) = ("2026-12-01T10:00:00Z", "2026-12-20T10:00:00Z");
        store.put_token(ID, &token(checked), Uses::COMPUTERS);
        let unsure = Token {
            sure: false,
            ..token(unchecked)
        };
        store.put_token(ID, &unsure, Uses::BOXES);
        let used = store.token(ID).unwrap();
        assert!(used.sure && used.sealed == format!("sealed {checked}"));
    }
}
