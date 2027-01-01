//! What the sign-in card of a chat on a saved account says (session_chat_account_sign_in.rs), and
//! which account it says it is for.
//!
//! CDXC:AgentProviders 2027-01-01 DECISION: User, of a sign-in that named only the computer: "Didn't even say which account I'm logging into". Every step names the account as Settings > Accounts does, its address, its number and the computer, and the browser step says which account to pick there. Hide account emails masks the address, and Broadcast mode leaves only the number (`card_account_name`).

use crate::session_chat_notice::card_account_name_with;

/// What the card may not show.
#[derive(Clone, Copy, Default)]
pub(crate) struct Hidden {
    /// Hide account emails, or Broadcast mode.
    pub emails: bool,
    pub broadcast: bool,
}

impl Hidden {
    pub(crate) fn now() -> Self {
        Self {
            emails: crate::session_chat_notice::account_emails_hidden(),
            broadcast: crate::session_chat_notice::screenshot_mode_on(),
        }
    }
}

/// Where the account's sign-in stands.
pub(crate) enum Step<'a> {
    SignedOut,
    /// Its page is open in the browser of the computer that keeps the account.
    InBrowser,
    Failed(&'a str),
}

/// The account a sign-in is for.
pub(crate) struct Which<'a> {
    pub agent: &'a str,
    /// Its number on the computer, or "" for an account that has none there.
    pub selector: &'a str,
    pub name: &'a str,
    pub email: Option<&'a str>,
    pub computer: &'a str,
}

/// The card's title and detail.
pub(crate) fn sign_in_words(which: &Which<'_>, step: Step<'_>, hidden: Hidden) -> (String, String) {
    let Which {
        agent,
        selector,
        name,
        email,
        computer,
    } = *which;
    let shown = |name: Option<&str>, email: Option<&str>| {
        card_account_name_with(selector, name, email, hidden.emails, hidden.broadcast)
    };
    let label = shown(Some(name), email);
    let address = email
        .filter(|_| !hidden.broadcast)
        .map(|email| shown(None, Some(email)));
    let number = Some(selector.trim()).filter(|number| !number.is_empty());
    let numbered = match number {
        Some(number) => format!("{agent} account {number}"),
        None => agent.to_string(),
    };
    match step {
        Step::SignedOut => {
            let account = match (number, &address) {
                (Some(number), Some(address)) => format!("account {number} ({address})"),
                (Some(number), None) => format!("account {number}"),
                (None, Some(address)) => address.clone(),
                (None, None) => "this account".to_string(),
            };
            (
                format!("{label} is signed out"),
                format!("{agent}'s login for {account} on {computer} expired. Sign in again, or switch this chat to another account. Queued messages wait until then."),
            )
        }
        Step::InBrowser => {
            let pick = address.unwrap_or(label);
            (
                "Finish signing in".to_string(),
                format!("Pick {pick} in the browser on {computer}. This signs in {numbered}, and the chat continues as soon as you're done."),
            )
        }
        Step::Failed(error) => {
            // An account named by its number alone (Broadcast mode) isn't said twice.
            let whole = if label == format!("Account {selector}") {
                format!("{numbered} on {computer}")
            } else {
                format!("{label} ({numbered} on {computer})")
            };
            (
                "Sign-in didn't finish".to_string(),
                format!(
                    "{whole} is still signed out. {error} Try again, or switch to another account."
                ),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMAIL: &str = "work@example.com";

    fn cards(hidden: Hidden) -> [(String, String); 3] {
        let which = Which {
            agent: "Claude Code",
            selector: "3",
            name: "Work",
            email: Some(EMAIL),
            computer: "studio",
        };
        [
            Step::SignedOut,
            Step::InBrowser,
            Step::Failed("It stopped."),
        ]
        .map(|step| sign_in_words(&which, step, hidden))
    }

    #[test]
    fn every_step_says_which_account_and_computer() {
        let [signed_out, browser, failed] = cards(Hidden::default());
        assert_eq!(signed_out.0, "Work is signed out");
        assert!(signed_out.1.starts_with(
            "Claude Code's login for account 3 (work@example.com) on studio expired."
        ));
        assert!(browser.1.starts_with(
            "Pick work@example.com in the browser on studio. This signs in Claude Code account 3,"
        ));
        assert!(failed
            .1
            .starts_with("Work (Claude Code account 3 on studio) is still signed out."));
    }

    #[test]
    fn hide_emails_masks_the_address_on_every_step() {
        let hidden = Hidden {
            emails: true,
            broadcast: false,
        };
        let cards = cards(hidden);
        for (title, detail) in &cards {
            assert!(
                !format!("{title} {detail}").contains(EMAIL),
                "{title} {detail}"
            );
            assert!(detail.contains("account 3"), "{detail}");
        }
        assert_eq!(cards[0].0, "Work is signed out");
    }

    #[test]
    fn broadcast_mode_leaves_only_the_number() {
        let hidden = Hidden {
            emails: true,
            broadcast: true,
        };
        let cards = cards(hidden);
        for (title, detail) in &cards {
            let card = format!("{title} {detail}");
            assert!(!card.contains("Work") && !card.contains('@'), "{card}");
            assert!(detail.contains("ccount 3"), "{detail}");
        }
        assert_eq!(cards[0].0, "Account 3 is signed out");
        assert!(cards[2]
            .1
            .starts_with("Claude Code account 3 on studio is still signed out."));
    }
}
