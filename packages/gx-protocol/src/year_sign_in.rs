//! "Sign in to Claude once a year" (Settings > Accounts): what the `longTokenWizard…`,
//! `longTokenBack`, `longTokenLost` and `longTokenCheck` operations of `/api/agentAccounts` answer.
//! A one-year sign-in is the account's long-lasting token (`long_token.rs`), which never appears
//! here.
//! SEE-ALSO: server/src/accounts/long_token/wizard.rs, apps/desktop/src/app/window/settings_modal/tabs/accounts/year_sign_in.rs.

use serde::{Deserialize, Serialize};

open_string_enum! {
    /// What a computer does with an account's one-year sign-in.
    TokenUse {
        /// It takes the place of the normal sign-in, once the account's chats there are idle.
        Now => "now",
        /// A normal sign-in there goes on until it ends, then the one-year one takes over silently.
        AtTheEnd => "atTheEnd",
        /// The same, but the user goes on signing in there: they are reminded before the normal
        /// sign-in ends, and told when the one-year one took over.
        Keep => "keep",
    }
}

impl Default for TokenUse {
    fn default() -> Self {
        Self::AtTheEnd
    }
}

open_string_enum! {
    /// Where one account stands.
    YearAccountState {
        /// It has no one-year sign-in.
        None => "none",
        /// Chosen in the wizard; its turn comes.
        Next => "next",
        /// Claude's page is open (`authUrl`).
        Approving => "approving",
        /// Approved; Ghostex tries it with one short message.
        Checking => "checking",
        /// The browser approved another account (`other`).
        WrongAccount => "wrongAccount",
        /// Claude can't tell Ghostex which account it was, so the user says it.
        Confirm => "confirm",
        /// It didn't work; `detail` says why.
        Failed => "failed",
        Ready => "ready",
        /// Its year is over, or Claude no longer accepts it (`detail`).
        Ended => "ended",
    }
}

impl Default for YearAccountState {
    fn default() -> Self {
        Self::None
    }
}

open_string_enum! {
    /// What one computer has of an account's one-year sign-in.
    YearUseState {
        /// Not chosen, or it no longer has it.
        Off => "off",
        /// It is told once it can be reached.
        Waiting => "waiting",
        /// The account runs on it there.
        OneYear => "oneYear",
        /// It has it, and changes over once the account's chats there are idle.
        Changing => "changing",
        /// It has it, and its normal sign-in runs until it ends.
        StandsBy => "standsBy",
        /// Its Ghostex is too old.
        Older => "older",
        Error => "error",
        /// Told to give it back.
        Removing => "removing",
    }
}

impl Default for YearUseState {
    fn default() -> Self {
        Self::Off
    }
}

open_string_enum! {
    /// Whether a computer can take one-year sign-ins now.
    YearReach {
        On => "on",
        Off => "off",
        /// Its Ghostex needs an update first.
        Older => "older",
        /// The user doesn't let the two computers' agents reach each other; `detail` says where.
        NoAccess => "noAccess",
    }
}

impl Default for YearReach {
    fn default() -> Self {
        Self::Off
    }
}

open_string_enum! {
    /// "A computer is lost or sold": whether Claude still takes an account's saved one-year sign-in
    /// (`longTokenCheck`).
    YearCheck {
        Asking => "asking",
        Works => "works",
        /// It was deleted at Claude, or ended.
        Stopped => "stopped",
        /// Claude couldn't be reached.
        Unknown => "unknown",
    }
}

/// The account a browser approved by mistake.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearOther {
    /// Missing for an account Ghostex doesn't know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearUse {
    pub server_id: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub state: YearUseState,
    /// Its earlier normal sign-in is locked away there and works until this day (RFC3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_until: Option<String>,
    /// A sentence a user reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One saved Claude account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearAccount {
    pub account_id: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub state: YearAccountState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<YearOther>,
    /// RFC3339. Missing for a pasted one whose day the user didn't know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
    /// A month or less is left.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub ends_soon: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<YearCheck>,
    /// The computer it was approved on, when that is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// This computer first.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub computers: Vec<YearUse>,
}

/// One of the user's computers, this one included.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearComputer {
    pub server_id: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub this: bool,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub reach: YearReach,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The user ticked it in the wizard, or never opened it.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub chosen: bool,
}

/// The answer of every operation above.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearSignInResult {
    /// The user hid the offer.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub hidden: bool,
    /// Approvals follow one another now.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub running: bool,
    /// The account whose turn it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The accounts of this round, in order, done ones included.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub round: Vec<String>,
    /// Where normal sign-ins stay: "none", or a computer's server id.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub keep: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub accounts: Vec<YearAccount>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub computers: Vec<YearComputer>,
}
