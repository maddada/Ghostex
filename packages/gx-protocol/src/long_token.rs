//! A Claude account's one-year token (`claude setup-token`) for the user's computers without a
//! screen: the `longToken…` operations of `/api/agentAccounts` and what they answer. The token
//! itself never appears here.
//! SEE-ALSO: packages/shared/agent-accounts.ts (the same shapes), server/src/accounts/long_token/.

use serde::{Deserialize, Serialize};

open_string_enum! {
    /// Where one account's token stands.
    LongTokenState {
        /// The user made none.
        None => "none",
        /// `claude setup-token` waits for the browser approval (`authUrl`).
        Waiting => "waiting",
        Ready => "ready",
        /// Its year is over.
        Ended => "ended",
        /// The last try to make one failed; `detail` says why.
        Error => "error",
    }
}

impl Default for LongTokenState {
    fn default() -> Self {
        Self::None
    }
}

open_string_enum! {
    /// Where one computer stands with an account's token.
    LongTokenComputerState {
        /// Not ticked.
        Off => "off",
        /// Ticked; it gets the token once it can be reached.
        Waiting => "waiting",
        /// Its chats can run on this account without a sign-in.
        Ready => "ready",
        /// It has a normal sign-in for this account, which stays as it is.
        SignedInThere => "signedInThere",
        /// Its Ghostex is too old.
        Older => "older",
        /// It said no; `detail` says why.
        Error => "error",
        /// Unticked; it drops the token once it can be reached and no chat there runs on it.
        Removing => "removing",
    }
}

impl Default for LongTokenComputerState {
    fn default() -> Self {
        Self::Off
    }
}

/// The account's chats on this computer run on the token because its sign-in ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongTokenCover {
    /// RFC3339: since when.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub since: String,
    /// RFC3339.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub sign_in_ended_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongTokenComputer {
    pub server_id: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub name: String,
    /// The user ticked it.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub allowed: bool,
    /// It can be reached now.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub connected: bool,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub state: LongTokenComputerState,
    /// A sentence a user reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One saved Claude account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongToken {
    pub account_id: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub state: LongTokenState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// RFC3339. Missing for a pasted token whose day the user didn't know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_at: Option<String>,
    /// RFC3339: when the user pasted it (`longTokenPaste`); missing for a token Ghostex made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
    /// RFC3339: a year after it was made. Missing while that day isn't known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
    /// `endsAt` is within a month.
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub ends_soon: bool,
    /// The computer it was made on, when that is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Cloud boxes use it too (Settings › Cloud Boxes).
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub boxes: bool,
    /// It may take over on this computer when the account's sign-in ends (`longTokenNightCover`).
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub night_cover: bool,
    /// Set while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<LongTokenCover>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub computers: Vec<LongTokenComputer>,
}

/// The answer of every `longToken…` operation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongTokensResult {
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub long_tokens: Vec<LongToken>,
}
