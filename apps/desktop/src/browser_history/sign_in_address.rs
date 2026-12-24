//! An address as Browser History keeps it: without the one-time codes and tokens a sign-in leaves
//! in it. Everything else in the address stays byte for byte.
//!
//! CDXC:Browser 2026-12-24 DECISION:
//! User (Q2609, picked "Sign-in codes stay out of Browser history"): History saves no one-time codes or access tokens that sign-in pages leave in the address, and tabs still reopen at their full address (CDXC:Browser 2026-09-09 in app/model/browser_tabs/tab_and_history.rs).
//!
//! CDXC:Browser 2026-12-24 WHY:
//! What goes is decided by what the address is, never by a list of sites: a name that only ever carries a secret always goes, and an everyday name (`code`, `state`, `token`) only in a sign-in's return, which a random `state` beside it shows, or a sign-in's path together with a value that looks made up. So `?code=print`, `/auth/errors?code=print` and `?code=90210&state=CA` stay and open the same page from History. The idea is opencode's (anomalyco/opencode, crates/browser-pane/src/history/page.rs, MIT), which drops the everyday names everywhere. Visits saved before this stay as they are.
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// Names that only ever carry a secret.
const ALWAYS_SECRET: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "session_token",
    "oauth_token",
    "oauth_token_secret",
    "oauth_verifier",
    "code_verifier",
    "client_secret",
    "samlresponse",
    "samlart",
    "oobcode",
    "jwt",
];

/// Everyday names that are the secret itself in a sign-in's return.
const RETURNED_SECRET: &[&str] = &["code", "token", "ticket", "otp"];

/// What goes with them there.
const RETURNED_BESIDE: &[&str] = &["state", "session_state", "relaystate", "nonce"];

/// Words in a path that make it part of a sign-in.
const SIGN_IN_WORDS: &[&str] = &[
    "auth",
    "oauth",
    "oauth2",
    "oidc",
    "saml",
    "sso",
    "acs",
    "cas",
    "callback",
    "login",
    "logon",
    "signin",
    "magic",
    "magiclink",
    "verify",
    "confirm",
    "reset",
    "invite",
];

/// A `state` this long is a random value; shorter ones are words and US states.
const RANDOM_LENGTH: usize = 8;

/// A code or token without a digit is a word unless it is this long.
const WORD_LENGTH: usize = 20;

/// The shortest code worth looking for in a title.
const SHORTEST_CODE: usize = 4;

/// How deep an address inside an address (`?next=https%3A%2F%2F…`) is looked into.
const MAX_DEPTH: u8 = 3;

/// The address without its secrets, and the secrets it lost, decoded.
pub(super) struct CleanAddress {
    pub(super) url: String,
    secrets: Vec<String>,
}

impl CleanAddress {
    /// Whether `text` repeats a secret: a page without a title is titled by its address, where an
    /// address inside it is encoded once more for each level.
    pub(super) fn repeats_secret(&self, text: &str) -> bool {
        let mut text = text.to_string();
        (0..=MAX_DEPTH + 1).any(|_| {
            let found = self
                .secrets
                .iter()
                .any(|secret| secret.len() >= SHORTEST_CODE && text.contains(secret.as_str()));
            text = decoded(&text);
            found
        })
    }
}

pub(super) fn without_sign_in_secrets(url: &str) -> CleanAddress {
    let mut secrets = Vec::new();
    let url = clean(url, 0, &mut secrets);
    CleanAddress { url, secrets }
}

fn decoded(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

/// Each parameter's name, decoded and in lower case, and its value as written.
fn named_values(parameters: &str) -> impl Iterator<Item = (String, &str)> {
    parameters
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (decoded(name).to_ascii_lowercase(), value))
}

/// `otp` names nothing else; `code`, `token` and `ticket` also carry words.
fn looks_made_up(name: &str, value: &str) -> bool {
    let value = decoded(value);
    (name == "otp" && !value.is_empty())
        || value.len() >= WORD_LENGTH
        || value.contains(|c: char| c.is_ascii_digit())
}

/// `https://…` or `/…` with parameters, not a sentence that mentions some.
fn is_address(text: &str) -> bool {
    text.split_once(['?', '#']).is_some_and(|(path, rest)| {
        rest.contains('=')
            && (path.starts_with(['/', '.']) || path.contains("://"))
            && !path.contains(char::is_whitespace)
    })
}

fn is_sign_in_path(path: &str) -> bool {
    // The host is no path: `auth.example.com/docs?code=…` says nothing about the page.
    let path = path.split_once("://").map_or(path, |(_, rest)| {
        rest.split_once('/').map_or("", |(_, path)| path)
    });
    path.split('/').any(|segment| {
        let segment = segment.to_ascii_lowercase();
        let joined = segment.replace(['-', '_'], "");
        SIGN_IN_WORDS.contains(&joined.as_str())
            || segment
                .split(['-', '_', '.'])
                .any(|word| SIGN_IN_WORDS.contains(&word))
    })
}

fn clean(address: &str, depth: u8, secrets: &mut Vec<String>) -> String {
    let (main, fragment) = match address.split_once('#') {
        Some((main, fragment)) => (main, Some(fragment)),
        None => (address, None),
    };
    let (path, query) = match main.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (main, None),
    };
    // A fragment is a place on the page, parameters (`#access_token=…`) or an address of its own
    // (`#/callback?code=…`).
    let (fragment_path, fragment_query) = match fragment.map(|text| (text, text.split_once('?'))) {
        None => ("", None),
        Some((_, Some((path, query)))) => (path, Some(query)),
        Some((text, None)) => match (text.find('='), text.find('/')) {
            (Some(equals), slash) if slash.is_none_or(|slash| equals < slash) => ("", Some(text)),
            _ => (text, None),
        },
    };
    let named: Vec<(String, &str)> = query
        .into_iter()
        .chain(fragment_query)
        .flat_map(named_values)
        .collect();
    let has = |wanted: &[&str], length: usize| {
        named
            .iter()
            .any(|(name, value)| wanted.contains(&name.as_str()) && decoded(value).len() >= length)
    };
    let sign_in_return = has(ALWAYS_SECRET, 1)
        || (has(RETURNED_SECRET, 1)
            && (has(RETURNED_BESIDE, RANDOM_LENGTH)
                || ((is_sign_in_path(path) || is_sign_in_path(fragment_path))
                    && named.iter().any(|(name, value)| {
                        RETURNED_SECRET.contains(&name.as_str()) && looks_made_up(name, value)
                    }))));

    let mut parameters = |text: &str| -> String {
        let kept: Vec<String> = text
            .split('&')
            .filter_map(|pair| {
                let Some((name, value)) = pair.split_once('=') else {
                    return Some(pair.to_string());
                };
                let lower = decoded(name).to_ascii_lowercase();
                let lower = lower.as_str();
                if ALWAYS_SECRET.contains(&lower)
                    || (sign_in_return
                        && (RETURNED_SECRET.contains(&lower) || RETURNED_BESIDE.contains(&lower)))
                {
                    secrets.push(decoded(value));
                    return None;
                }
                let inner = decoded(value);
                if depth < MAX_DEPTH && is_address(&inner) {
                    let cleaned = clean(&inner, depth + 1, secrets);
                    if cleaned != inner {
                        let value = utf8_percent_encode(&cleaned, NON_ALPHANUMERIC);
                        return Some(format!("{name}={value}"));
                    }
                }
                Some(pair.to_string())
            })
            .collect();
        kept.join("&")
    };

    let mut result = path.to_string();
    if let Some(query) = query {
        let kept = parameters(query);
        if !kept.is_empty() || query.is_empty() {
            result.push('?');
            result.push_str(&kept);
        }
    }
    if let Some(fragment) = fragment {
        let kept = match fragment_query {
            None => fragment.to_string(),
            Some(query) => {
                let kept = parameters(query);
                if fragment.contains('?') && (!kept.is_empty() || query.is_empty()) {
                    format!("{fragment_path}?{kept}")
                } else {
                    format!("{fragment_path}{kept}")
                }
            }
        };
        if !kept.is_empty() || fragment.is_empty() {
            result.push('#');
            result.push_str(&kept);
        }
    }
    result
}
