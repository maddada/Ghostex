//! Which downloads a Browser tab may start without a press on its page: the address the app itself
//! loaded in it, until the tab shows a page.
//!
//! CDXC:Browser 2026-12-29 WHY:
//! A link to a file that opens a new tab, or a file's address typed into one, never shows a page: the tab stays empty and the press was on another page, in the chat or in the address field. So a download of the address the app loaded is what the reader asked for. A page an agent made can also open a tab from its script, and the tab is an ordinary one, so such an address counts only when that page had a press for it (`press_allows_download`, one file for each press).
//! The address is remembered here instead of on the tab, because a link reaches its tab over many routes (Flow, a parked project, another computer) and each keeps the address.
//! SEE-ALSO: hidden_page_dialogs.rs (the press on a page).

use super::*;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

/// How long after its first load an address a page opened by itself stays refused: a tab that
/// stays blank is made again a few seconds later (app/browser_blank_page.rs).
const UNASKED_FOR: std::time::Duration = std::time::Duration::from_secs(60);

thread_local! {
    /// The address the app loaded in each tab that shows no page of it yet, by browser id.
    static LOADED_BY_APP: RefCell<HashMap<i32, u64>> = RefCell::new(HashMap::new());

    static UNASKED: RefCell<UnaskedAddresses> = RefCell::new(UnaskedAddresses::default());
}

/// The addresses pages opened by themselves, with when a tab first loaded each.
#[derive(Default)]
struct UnaskedAddresses(HashMap<u64, Option<Instant>>);

impl UnaskedAddresses {
    fn opened(&mut self, address: &str) {
        self.0.insert(address_key(address), None);
    }

    /// Whether the address a tab loads now was opened by a page itself.
    fn loads(&mut self, address: &str, now: Instant) -> bool {
        self.0
            .retain(|_, loaded| loaded.is_none_or(|at| now.duration_since(at) < UNASKED_FOR));
        let Some(loaded) = self.0.get_mut(&address_key(address)) else {
            return false;
        };
        loaded.get_or_insert(now);
        true
    }
}

/// An address as it is compared here. A link to a computer's own `localhost` can reach its tab
/// under another port (a linked computer's), so only its path and query count.
fn address_key(address: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    match url::Url::parse(address.trim()) {
        Ok(mut url) => {
            url.set_fragment(None);
            if matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
                (url.path(), url.query()).hash(&mut hasher);
            } else {
                url.as_str().hash(&mut hasher);
            }
        }
        Err(_) => address.trim().hash(&mut hasher),
    }
    hasher.finish()
}

/// `opener`'s page asks for a tab with `address`.
pub(crate) fn note_tab_opened_by_page(opener: Option<&cef::Browser>, address: &str) {
    if opener
        .is_some_and(|opener| !pane_download_needs_press(opener) || press_allows_download(opener))
    {
        return;
    }
    UNASKED.with(|unasked| unasked.borrow_mut().opened(address));
}

/// The app loads `address` in `browser`.
pub(crate) fn note_app_load(browser: &cef::Browser, address: &str) {
    let unasked = UNASKED.with(|unasked| unasked.borrow_mut().loads(address, Instant::now()));
    LOADED_BY_APP.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        if unasked {
            loaded.remove(&browser.identifier());
        } else {
            loaded.insert(browser.identifier(), address_key(address));
        }
    });
}

/// `browser` shows a page now (or closed), so a download no longer comes from the app's load.
pub(crate) fn forget_app_load(browser_id: i32) {
    LOADED_BY_APP.with(|loaded| loaded.borrow_mut().remove(&browser_id));
}

/// Whether a download is of the address the app loaded in `browser`. True once for each load.
pub(crate) fn app_load_allows_download(browser: &cef::Browser, original_address: &str) -> bool {
    let id = browser.identifier();
    // A tab without a page has nothing that could start another one.
    let empty = !browser_committed_a_page(browser);
    LOADED_BY_APP.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        let asked = loaded
            .get(&id)
            .is_some_and(|key| empty || *key == address_key(original_address));
        if asked {
            loaded.remove(&id);
        }
        asked
    })
}

#[cfg(test)]
mod tab_download_tests {
    use super::*;

    #[test]
    fn an_address_a_page_opened_by_itself_is_refused_for_a_while() {
        let start = Instant::now();
        let mut unasked = UnaskedAddresses::default();
        assert!(!unasked.loads("https://example.com/a.zip", start));
        unasked.opened("https://example.com/a.zip");
        // A tab behind another loads it much later, and a blank one twice.
        let late = start + UNASKED_FOR * 20;
        assert!(unasked.loads("https://example.com/a.zip", late));
        assert!(unasked.loads("https://example.com/a.zip", late + UNASKED_FOR / 2));
        assert!(!unasked.loads("https://example.com/b.zip", late));
        // Later the reader opens it.
        assert!(!unasked.loads("https://example.com/a.zip", late + UNASKED_FOR));
    }

    #[test]
    fn an_address_is_the_same_over_a_linked_computer_s_port() {
        let key = address_key("http://localhost:3000/a.zip?x=1");
        assert_eq!(key, address_key("http://127.0.0.1:59012/a.zip?x=1#top"));
        assert_ne!(key, address_key("http://localhost:3000/a.zip?x=2"));
        assert_ne!(
            address_key("https://example.com/a.zip"),
            address_key("https://example.org/a.zip")
        );
    }
}
