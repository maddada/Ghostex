//! "Always allow everything in this app": what a workspace's rule for a whole app covers. It lets
//! the app's tools run without a card, except the ones that delete, share, send, post or cost
//! money, which keep asking until the user allows them one by one.
//!
//! CDXC:Connectors 2026-12-26 DECISION:
//! User (Q3017, "Allow drawing, add an app button", after an app with 91 tools asked for each one): the approval card has "Always allow everything in this app", with a plain line on what it covers; tools that delete, share, send, post or cost money still ask unless the user allows them one by one, and it can be taken back in Settings > Connectors.

use serde::{Deserialize, Serialize};

use super::super::composio;

/// An app as a rule names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppRef {
    /// `executor:<app id>`, `mcp:<connection id>` or `composio:<TOOLKIT>`.
    ///
    /// CDXC:Connectors 2026-12-26 WHY:
    /// An Executor app goes by its id, not its address as single-tool rules do: two apps can take an address in turn, and a rule for everything must never pass to the second one.
    pub(crate) key: String,
    pub(crate) name: String,
    /// What the keys of its tools start with, such as `executor:doop.`.
    pub(crate) prefix: String,
}

/// What Ghostex knows of a tool an agent's call names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ToolFacts {
    pub(crate) key: String,
    /// Its app or server says it only reads.
    pub(crate) read_only: bool,
    /// Its app, when a rule for the whole app covers this tool.
    pub(crate) app: Option<AppRef>,
}

impl ToolFacts {
    /// A tool nothing is known of, so only its own rule and the workspace's apply.
    pub(crate) fn unknown(key: String) -> Self {
        Self {
            key,
            ..Self::default()
        }
    }
}

/// Words in a tool's name that say it deletes, shares, sends, posts or costs money, or that it
/// runs whatever it is given (`execute_sql`), which can do any of those.
const NAME_WORDS: &[&str] = &[
    // Deletes.
    "delete",
    "deletes",
    "remove",
    "removes",
    "destroy",
    "drop",
    "purge",
    "erase",
    "wipe",
    "clear",
    "trash",
    "discard",
    "truncate",
    "terminate",
    "uninstall",
    "revoke",
    "cancel",
    "empty",
    // Shares.
    "share",
    "shares",
    "shared",
    "sharing",
    "unshare",
    "public",
    "publish",
    "unpublish",
    "invite",
    "invitation",
    "grant",
    "permission",
    "permissions",
    "collaborator",
    "collaborators",
    "member",
    "members",
    "visibility",
    "access",
    "export",
    "upload",
    "deploy",
    "release",
    "transfer",
    // Sends and posts.
    "send",
    "sends",
    "resend",
    "post",
    "posts",
    "repost",
    "reply",
    "respond",
    "comment",
    "comments",
    "message",
    "messages",
    "mail",
    "email",
    "emails",
    "sms",
    "dm",
    "dms",
    "chat",
    "notify",
    "notification",
    "notifications",
    "announce",
    "announcement",
    "broadcast",
    "tweet",
    "forward",
    "submit",
    "webhook",
    "webhooks",
    "report",
    // Costs money.
    "pay",
    "payment",
    "payments",
    "payout",
    "purchase",
    "buy",
    "order",
    "orders",
    "checkout",
    "charge",
    "charges",
    "refund",
    "invoice",
    "invoices",
    "subscribe",
    "subscription",
    "subscriptions",
    "billing",
    "credits",
    "donate",
    "bid",
    "trade",
    "book",
    "booking",
    "reserve",
    "generate",
    // Runs whatever it is given.
    "execute",
    "exec",
    "run",
    "eval",
    "sql",
    "query",
    "graphql",
    "proxy",
    "request",
    "script",
    "shell",
    "command",
    "bash",
    "workbench",
    "invoke",
];

/// Words that say the same at the start of a tool's description ("Permanently delete a page").
const LEAD_WORDS: &[&str] = &[
    "delete",
    "deletes",
    "remove",
    "removes",
    "erase",
    "destroy",
    "share",
    "shares",
    "publish",
    "publishes",
    "invite",
    "invites",
    "send",
    "sends",
    "post",
    "posts",
    "email",
    "emails",
    "reply",
    "pay",
    "pays",
    "charge",
    "charges",
    "purchase",
    "purchases",
    "buy",
    "buys",
];
const LEAD_LENGTH: usize = 5;

/// Phrases that say it anywhere in a description.
const PHRASES: &[&str] = &[
    "cannot be undone",
    "can't be undone",
    "irreversible",
    "incur charges",
    "costs money",
    "costs credits",
    "uses credits",
    "will be charged",
];

/// `sendMessage`, `GMAIL_SEND_EMAIL` or `issues.create` in lowercase words.
fn words(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_lower = false;
    for c in text.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && after_lower) {
            words.push(String::new());
        }
        if c.is_alphanumeric() {
            words
                .last_mut()
                .expect("there is always one")
                .extend(c.to_lowercase());
        }
        after_lower = c.is_lowercase() || c.is_numeric();
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether a tool keeps asking under a rule for its whole app. `destructive` is its server's own
/// mark (`destructiveHint`).
pub(crate) fn asks_on_its_own(name: &str, description: &str, destructive: bool) -> bool {
    let has = |list: &[&str], word: &String| list.contains(&word.as_str());
    let lower = description.to_lowercase();
    destructive
        // Sign-ins, identity checks and payments stay the user's (user, Q2992, 26 Dec).
        || crate::server::names_person_step(&name.to_lowercase())
        || words(name).iter().any(|word| has(NAME_WORDS, word))
        || words(description)
            .iter()
            .take(LEAD_LENGTH)
            .any(|word| has(LEAD_WORDS, word))
        || PHRASES.iter().any(|phrase| lower.contains(phrase))
}

/// First words that begin several Composio apps' names (`GOOGLE_PHOTOS_…`), so alone they name
/// none.
const SHARED_FIRST_WORDS: &[&str] = &[
    "COMPOSIO",
    "GOOGLE",
    "MICROSOFT",
    "ZOHO",
    "ONE",
    "SHARE",
    "AMAZON",
    "AWS",
    "ADOBE",
    "META",
    "APPLE",
];

/// The Composio app of a tool, and the rest of the tool's name.
fn composio_app(slug: &str) -> Option<(AppRef, String)> {
    let slug = slug.trim().to_uppercase();
    let toolkit = composio::MULTI_WORD_TOOLKITS
        .iter()
        .find(|toolkit| slug.starts_with(&format!("{toolkit}_")))
        .map(|toolkit| toolkit.to_string())
        .or_else(|| {
            let (first, _) = slug.split_once('_')?;
            (!first.is_empty() && !SHARED_FIRST_WORDS.contains(&first)).then(|| first.to_string())
        })?;
    let rest = slug[toolkit.len() + 1..].to_string();
    Some((
        AppRef {
            key: format!("composio:{toolkit}"),
            name: composio::pretty_name(&toolkit.to_lowercase()),
            prefix: format!("composio:{toolkit}_"),
        },
        rest,
    ))
}

/// The app a Composio rule key belongs to, for Settings.
pub(super) fn composio_app_of(slug: &str) -> Option<AppRef> {
    composio_app(slug).map(|(app, _)| app)
}

/// What Ghostex knows of a Composio tool: its name is all Composio gives, and reads were already
/// let through (composio/read_rule.rs).
pub(super) fn composio_facts(slug: &str) -> ToolFacts {
    ToolFacts {
        key: super::rules::rule_key(slug),
        read_only: false,
        app: composio_app(slug)
            .filter(|(_, action)| !asks_on_its_own(action, "", false))
            .map(|(app, _)| app),
    }
}
