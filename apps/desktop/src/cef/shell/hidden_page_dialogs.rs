//! Native panels a page may not raise: the Open panel of a file chooser that a page not on screen
//! asked for, or that an agent's own input opened, is cancelled, and the Save panel of a download a
//! hidden page started waits until the page is shown.
//!
//! CDXC:Browser 2026-11-26 DECISION:
//! Coordinator, on the user's behalf (security review of #762, findings B4 and B12): a page the user cannot see (an agent's background page, a tab behind another, a parked project's Browser) must not bring a native panel up in front of them, because a file they pick in an Open panel goes to that page, and a Save panel they did not ask for reads as their own download. So a hidden page's file chooser is cancelled (the page gets the same answer as a person pressing Cancel; an agent fills upload fields with `ghostex_set_input_files` instead), and its download is held, without a panel, until the page is shown, when the Save panel opens as usual. One download waits per page; another one while it waits is cancelled. A sign-in popup from a hidden page opens as a background tab instead of its own window (browser_handlers.rs).
//! Coordinator, on the user's behalf (#762 follow-up, replacing the DevTools interception that cancelled every chooser while an agent was attached): on a page on screen, a file chooser opens normally when a person opened it, and is cancelled when the agent's own input did. The page cannot tell them apart (DevTools input is trusted and gives the page user activation), so the app compares when a DevTools session last acted on the page (devtools_relay.rs) with when a real person last pressed a key or mouse button on that same page's view. The agent's input being the newer one, within the 10 seconds a page's activation can last, cancels the chooser, and the agent's tools are told (`Ghostex.fileChooserCancelled`).
//! Coordinator, on the user's behalf (re-check of #762, N3): the agent's time is when the page answered its command, not only when it was sent, and counts as now while the command waits, so a page kept busy until a queued press lands cannot let that press open a chooser; every command that can run page script counts (input, scripts, DOM changes, navigations). A real press counts only on the page's own view, never anywhere else on the computer: macOS reports mouse-downs from the page's view and key-downs from the app's `sendEvent:` observer for the view holding focus, Windows from input hooks on the thread that owns Chromium's windows (mouse moves do not count), and Linux from the XI2 presses on Chromium's window (mouse only; a chooser opened with the keyboard soon after an agent's input is cancelled, as on Wayland, where no press is seen).
//! Coordinator, on the user's behalf (re-check 2 of #762, R2): hanging up while a press is still queued does not end the agent's time. Its unanswered acting commands stay pending after the session ends, and their answers re-stamp; until they come, a chooser on that page is the agent's unless a real press on that page came after the hang-up.
//! SEE-ALSO: apps/desktop/src/cef/shell/devtools_relay.rs (when an agent's DevTools session last acted on each page), apps/desktop/src/cef/shell/browser.rs (`set_visible`, which marks a page hidden and lets its held download go).

use super::*;
use cef::{
    DialogHandler, FileDialogCallback, FileDialogMode, ImplDialogHandler,
    ImplFileDialogCallback as _, ImplRunFileDialogCallback, RunFileDialogCallback,
    WrapDialogHandler, WrapRunFileDialogCallback, wrap_dialog_handler,
    wrap_run_file_dialog_callback,
};

/// How long after an agent's input a file chooser can still be its doing: a page's user
/// activation lasts about five seconds, so this leaves room.
const AGENT_GESTURE_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

thread_local! {
    /// When a real person last pressed a key or mouse button on each page, by the page's native
    /// view: the presses the app's own views receive, which DevTools input never reaches.
    static REAL_PRESSES: RefCell<HashMap<usize, Instant>> = RefCell::new(HashMap::new());
    /// The latest of them, on whichever page.
    static LAST_REAL_PRESS: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };

    /// The press on each page that a download already came from, as in `REAL_PRESSES`.
    static DOWNLOAD_PRESSES: RefCell<HashMap<usize, Instant>> = RefCell::new(HashMap::new());
}

/// How long after a press the download it asked for can start: the server may take a moment.
const DOWNLOAD_PRESS_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a download `browser`'s page starts now answers a real press on that page. A press
/// allows one download, so a page can't save many files after one click. An agent's DevTools
/// input is no press.
pub(crate) fn press_allows_download(browser: &cef::Browser) -> bool {
    let Some(host) = browser.host() else {
        return false;
    };
    let key = host_view_key(&host) as usize;
    let Some(press) = REAL_PRESSES.with(|presses| presses.borrow().get(&key).copied()) else {
        return false;
    };
    press.elapsed() < DOWNLOAD_PRESS_WINDOW
        && DOWNLOAD_PRESSES.with(|used| used.borrow_mut().insert(key, press)) != Some(press)
}

/// The addresses (host and port) that served a page an agent made since the app started. Written
/// on Chromium's IO thread, read on its UI thread.
static GHOSTEX_PAGE_HOSTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn host_and_port(url: &url::Url) -> String {
    format!(
        "{}:{}",
        url.host_str().unwrap_or_default(),
        url.port_or_known_default().unwrap_or_default()
    )
}

/// Ghostex's own server answered `url` with a page an agent made.
pub(crate) fn note_ghostex_page_host(url: &str) {
    let Ok(url) = url::Url::parse(url) else {
        return;
    };
    let host = host_and_port(&url);
    let mut hosts = GHOSTEX_PAGE_HOSTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !hosts.contains(&host) {
        hosts.push(host);
    }
}

/// Whether a download in a Browser pane needs a press: always, except on an ordinary web page.
///
/// CDXC:Browser 2026-12-29 WHY:
/// A page an agent made can leave its own address without losing what it may do: it can move to a `blob:`, `data:` or `about:` page of its own, or rename its address on the same host. So the address alone can't tell that it is an ordinary web page. Only `http` and `https` pages count as one, and none on a host that served such a page.
pub(crate) fn pane_download_needs_press(browser: &cef::Browser) -> bool {
    let Some(frame) = browser.main_frame() else {
        return true;
    };
    let hosts = GHOSTEX_PAGE_HOSTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    address_needs_press(&CefString::from(&frame.url()).to_string(), &hosts)
}

fn address_needs_press(address: &str, ghostex_hosts: &[String]) -> bool {
    let Ok(url) = url::Url::parse(address) else {
        return true;
    };
    !matches!(url.scheme(), "http" | "https") || ghostex_hosts.contains(&host_and_port(&url))
}

#[cfg(test)]
mod download_press_tests {
    use super::*;

    #[test]
    fn only_an_ordinary_web_page_downloads_without_a_press() {
        let hosts = ["127.0.0.1:58744".to_string()];
        for page in [
            "https://example.com/files",
            "http://example.com/",
            "http://127.0.0.1:3000/",
            // A project of the user's own, on a path Ghostex uses too.
            "http://localhost:4000/app/1",
        ] {
            assert!(!address_needs_press(page, &hosts), "{page}");
        }
        for page in [
            "",
            "about:blank",
            "blob:null/0b1c",
            "blob:https://example.com/0b1c",
            "data:text/html,hi",
            "file:///tmp/page.html",
            "http://127.0.0.1:58744/visual/1",
            "http://127.0.0.1:58744/renamed",
        ] {
            assert!(address_needs_press(page, &hosts), "{page}");
        }
    }
}

/// The path of an address on this computer that serves a page an agent made.
pub(crate) fn ghostex_page_path(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let local = url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    let path = url.path();
    (local
        && ["/visual/", "/linked/", "/app/", "/open-file/"]
            .iter()
            .any(|prefix| path.starts_with(prefix)))
    .then(|| path.to_string())
}

/// Whether a real person pressed a key or mouse button on any page after `then`.
pub(crate) fn page_pressed_since(then: Instant) -> bool {
    LAST_REAL_PRESS.with(|last| last.get().is_some_and(|at| at > then))
}

/// A real person pressed a key or mouse button on `native_view` (macOS: native_view.rs and the
/// app's `sendEvent:` observer; Windows: the thread's input hooks in cef/windows.rs; Linux: the XI2
/// presses in linux_x11_pointer_focus.rs). Views that are not a page are ignored, so a caller may
/// report every view from the one pressed up to its window.
pub(crate) fn note_real_user_press(native_view: *mut c_void) {
    if native_view.is_null() {
        return;
    }
    let key = native_view as usize;
    if !CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| browsers.borrow().contains_key(&key)) {
        return;
    }
    let now = Instant::now();
    REAL_PRESSES.with(|presses| presses.borrow_mut().insert(key, now));
    LAST_REAL_PRESS.with(|last| last.set(Some(now)));
}

/// The page of `native_view` closed: its press record goes with it.
pub(crate) fn forget_real_user_presses(native_view: *mut c_void) {
    REAL_PRESSES.with(|presses| presses.borrow_mut().remove(&(native_view as usize)));
    DOWNLOAD_PRESSES.with(|used| used.borrow_mut().remove(&(native_view as usize)));
}

/// How long ago a real person last pressed a key or mouse button on `browser`'s own page.
fn since_real_press_on(browser: &cef::Browser) -> Option<std::time::Duration> {
    let native_view = host_view_key(&browser.host()?);
    REAL_PRESSES.with(|presses| {
        presses
            .borrow()
            .get(&(native_view as usize))
            .map(Instant::elapsed)
    })
}

/// Whether a file chooser `browser` asks for now came from an agent's input rather than a
/// person's: an agent's live DevTools session still waits for the page to answer an acting
/// command; or a session acted on the page within `AGENT_GESTURE_WINDOW` and no real press on this
/// page came after it; or the page's last session hung up with acting commands still unanswered
/// and no real press on this page came after the hang-up.
fn opened_by_agent_input(browser: &cef::Browser) -> bool {
    agent_owns_chooser(
        cef_devtools_relay_agent_input(browser.identifier()),
        since_real_press_on(browser),
    )
}

/// `opened_by_agent_input` given what the sessions did and how long ago a real press on the page
/// came (`pressed`).
fn agent_owns_chooser(agent: AgentInput, pressed: Option<std::time::Duration>) -> bool {
    if agent.waiting {
        return true;
    }
    let no_press_since = |age: std::time::Duration| !pressed.is_some_and(|since| since < age);
    agent
        .last
        .is_some_and(|last| last < AGENT_GESTURE_WINDOW && no_press_since(last))
        || agent.orphaned.is_some_and(no_press_since)
}

#[cfg(test)]
mod chooser_rule_tests {
    use super::*;
    use std::time::Duration;

    const fn secs(value: u64) -> Option<Duration> {
        Some(Duration::from_secs(value))
    }

    #[test]
    fn a_person_s_chooser_opens_and_an_agent_s_does_not() {
        let acted = |last| AgentInput {
            last,
            ..AgentInput::default()
        };
        // No agent, or an agent long ago: the person's.
        assert!(!agent_owns_chooser(AgentInput::default(), None));
        assert!(!agent_owns_chooser(acted(secs(30)), None));
        // The agent just acted and nobody pressed since: the agent's.
        assert!(agent_owns_chooser(acted(secs(2)), None));
        assert!(agent_owns_chooser(acted(secs(2)), secs(5)));
        // A real press on the page came after it: the person's.
        assert!(!agent_owns_chooser(acted(secs(2)), secs(1)));
        // A live session's command still waits: the agent's, whatever was pressed.
        let waiting = AgentInput {
            waiting: true,
            ..AgentInput::default()
        };
        assert!(agent_owns_chooser(waiting, Some(Duration::ZERO)));
    }

    #[test]
    fn a_hang_up_with_a_queued_press_stays_the_agent_s_until_a_real_press() {
        // R2: the session hung up 15 s ago with a press still queued, past the 10 s window.
        let orphaned = AgentInput {
            last: secs(15),
            orphaned: secs(15),
            waiting: false,
        };
        assert!(agent_owns_chooser(orphaned, None));
        assert!(agent_owns_chooser(orphaned, secs(20)));
        // The person pressed on the page after the hang-up: theirs.
        assert!(!agent_owns_chooser(orphaned, secs(3)));
        // The queued press was answered just now (re-stamped), after the person's press: the agent's.
        let answered = AgentInput {
            last: secs(0),
            orphaned: None,
            waiting: false,
        };
        assert!(agent_owns_chooser(answered, secs(3)));
    }
}

thread_local! {
    /// The download a hidden page asked for, by the page's native view: where it would be saved,
    /// its browser and download ids, and the callback that opens its Save panel.
    static HELD_DOWNLOADS: RefCell<HashMap<usize, (BeforeDownloadCallback, PathBuf, i32, u32)>> =
        RefCell::new(HashMap::new());
}

thread_local! {
    /// The pages that were opened before the reader gets to them, by browser id
    /// (`CefBrowser::set_waiting`).
    static WAITING_PAGES: RefCell<HashSet<i32>> = RefCell::new(HashSet::new());
}

/// CDXC:Inbox 2026-12-26 WHY:
/// The Inbox opens the next Live pages before the reader gets to them, and such a page is laid out, so not hidden, for a moment. Whatever its script asks of the app then (a link, another app, the system's player, a dialog, a question) is not the reader's, so all of it is refused until the page is reached.
pub(crate) fn page_is_waiting(browser_id: i32) -> bool {
    WAITING_PAGES.with(|pages| pages.borrow().contains(&browser_id))
}

pub(crate) fn note_page_waiting(browser_id: i32, waiting: bool) {
    WAITING_PAGES.with(|pages| {
        let mut pages = pages.borrow_mut();
        if waiting {
            pages.insert(browser_id);
        } else {
            pages.remove(&browser_id);
        }
    });
}

/// Whether `browser`'s page is not on screen: its view is hidden, or the reader has not got to it.
pub(crate) fn browser_is_off_screen(browser: &cef::Browser) -> bool {
    page_is_waiting(browser.identifier())
        || browser
            .host()
            .is_some_and(|host| cef_native_view_is_hidden(host_view_key(&host)))
}

/// CDXC:Browser 2027-01-02 WHY:
/// In #3725 and #1836 CEF 158 crashed in ChooseDownloadPath. Asking the download to show its own Save dialog makes CEF look up the originating WebContents after a worker round trip. Even with the tab kept alive, Chromium returns null once the primary page changes. Ask the live browser for the same native dialog first, then continue only with the path the person chose. This still goes through GhostexHiddenPageDialogHandler.
pub(crate) fn continue_download_with_dialog(
    browser_id: i32,
    download_id: u32,
    callback: &BeforeDownloadCallback,
    download_path: &std::path::Path,
) {
    // A held download can be released during layout. Open the chooser outside that borrow.
    let mut task = GhostexShowDownloadDialog::new(
        browser_id,
        download_id,
        callback.clone(),
        download_path.to_path_buf(),
    );
    note_download_dialog_started(browser_id, download_id);
    if post_task(ThreadId::UI, Some(&mut task)) == 0 {
        note_download_dialog_reached(browser_id, download_id);
    } else {
        platform::schedule_message_pump_work(0);
    }
}

wrap_task! {
    struct GhostexShowDownloadDialog {
        browser_id: i32,
        download_id: u32,
        callback: BeforeDownloadCallback,
        download_path: PathBuf,
    }

    impl Task {
        fn execute(&self) {
            if note_download_dialog_reached(self.browser_id, self.download_id) {
                return;
            }
            let Some(browser) = cef::browser_host_get_browser_by_identifier(self.browser_id) else {
                return;
            };
            if browser.is_valid() == 0 {
                return;
            }
            let Some(host) = browser.host() else {
                return;
            };
            let mut filters = cef::CefStringList::new();
            if let Some(extension) = self.download_path.extension().and_then(|ext| ext.to_str())
                && !extension.is_empty()
            {
                filters.append(&format!(".{extension}"));
            }
            let mut response = GhostexDownloadDestination::new(self.callback.clone());
            host.run_file_dialog(
                FileDialogMode::SAVE,
                None,
                Some(&CefString::from(self.download_path.to_string_lossy().as_ref())),
                Some(&mut filters),
                Some(&mut response),
            );
        }
    }
}

wrap_run_file_dialog_callback! {
    struct GhostexDownloadDestination {
        callback: BeforeDownloadCallback,
    }

    impl RunFileDialogCallback {
        fn on_file_dialog_dismissed(&self, file_paths: Option<&mut cef::CefStringList>) {
            // Dropping the callback cancels. An empty path would save to a temporary file.
            let Some(paths) = file_paths else {
                return;
            };
            let mut paths = std::mem::take(paths).into_iter();
            if let Some(path) = paths.next()
                && paths.next().is_none()
                && std::path::Path::new(&path).is_absolute()
            {
                self.callback.cont(Some(&CefString::from(path.as_str())), 0);
            }
        }
    }
}

/// Holds a hidden page's download until the page is shown. Returns false when the page is on
/// screen (the Save panel may open now) or already has one waiting (this one is cancelled).
pub(crate) fn hold_hidden_page_download(
    browser: &cef::Browser,
    download_id: u32,
    callback: &BeforeDownloadCallback,
    download_path: &std::path::Path,
) -> HeldDownload {
    let Some(host) = browser.host() else {
        return HeldDownload::NotHidden;
    };
    let native_view = host_view_key(&host);
    if !browser_is_off_screen(browser) {
        return HeldDownload::NotHidden;
    }
    HELD_DOWNLOADS.with(|held| {
        let mut held = held.borrow_mut();
        if held.contains_key(&(native_view as usize)) {
            return HeldDownload::Refused;
        }
        held.insert(
            native_view as usize,
            (
                callback.clone(),
                download_path.to_path_buf(),
                browser.identifier(),
                download_id,
            ),
        );
        HeldDownload::Held
    })
}

/// What `hold_hidden_page_download` did with a download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldDownload {
    /// The page is on screen: ask where to save now.
    NotHidden,
    /// It waits for the page to be shown.
    Held,
    /// Another download of the page already waits: this one is cancelled.
    Refused,
}

/// The page of `native_view` is on screen again: its held download asks where to save.
pub(crate) fn release_held_download(native_view: *mut c_void) {
    let Some((callback, download_path, browser_id, download_id)) =
        HELD_DOWNLOADS.with(|held| held.borrow_mut().remove(&(native_view as usize)))
    else {
        return;
    };
    continue_download_with_dialog(browser_id, download_id, &callback, &download_path);
}

/// A download may end while its page is hidden. Do not ask for a destination on return.
/// Release the callback outside the borrow since cancellation can call back into the handler.
pub(crate) fn forget_finished_held_download(browser: &cef::Browser, download_id: u32) {
    let Some(host) = browser.host() else {
        return;
    };
    let key = host_view_key(&host) as usize;
    let browser_id = browser.identifier();
    HELD_DOWNLOADS.with(|held| {
        let mut held = held.borrow_mut();
        if matches!(held.get(&key), Some((_, _, id, item)) if *id == browser_id && *item == download_id) {
            held.remove(&key)
        } else {
            None
        }
    });
}

/// The page of `native_view` closed: its held download goes with it.
pub(crate) fn forget_held_download(native_view: *mut c_void) {
    HELD_DOWNLOADS.with(|held| held.borrow_mut().remove(&(native_view as usize)));
}

wrap_dialog_handler! {
    pub(crate) struct GhostexHiddenPageDialogHandler {}

    impl DialogHandler {
        fn on_file_dialog(
            &self,
            browser: Option<&mut cef::Browser>,
            mode: FileDialogMode,
            _title: Option<&CefString>,
            _default_file_path: Option<&CefString>,
            _accept_filters: Option<&mut cef::CefStringList>,
            _accept_extensions: Option<&mut cef::CefStringList>,
            _accept_descriptions: Option<&mut cef::CefStringList>,
            callback: Option<&mut FileDialogCallback>,
        ) -> c_int {
            let Some(browser) = browser else {
                return 0;
            };
            if mode == FileDialogMode::SAVE && browser_is_closing_for_download(browser.identifier()) {
                if let Some(callback) = callback {
                    callback.cancel();
                }
                return 1;
            }
            let by_agent = opened_by_agent_input(browser);
            if !by_agent && !browser_is_off_screen(browser) {
                // On screen and opened by a person: the usual Open panel.
                return 0;
            }
            if let Some(callback) = callback {
                callback.cancel();
            }
            if by_agent {
                cef_devtools_relay_note_file_chooser_cancelled(browser.identifier());
            }
            1
        }
    }
}
