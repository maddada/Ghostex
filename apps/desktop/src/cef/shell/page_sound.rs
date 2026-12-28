//! Whether a Browser page can be heard, for the speaker on its tab.
//!
//! CDXC:Browser 2026-12-24 WHY:
//! CEF has no "is this page audible". It asks the audio handler for its parameters each time a page starts to be heard, and an answer of 0 declines the capture, so the sound stays on the speakers (seen in anomalyco/opencode-rune's tab_client.rs, MIT). Nothing says when the sound ends, so the frames say when they play media or Web Audio (cef/page_sound_bridge.rs). Neither is enough alone: a video without sound plays too, and a frame can't tell of every sound, such as a plugin's, so a speaker nobody explains goes after `UNEXPLAINED`.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cef::{AudioHandler, ImplAudioHandler, WrapAudioHandler, wrap_audio_handler};

use super::*;
use crate::cef::page_sound_bridge::PAGE_SOUND_MESSAGE_NAME;

/// How long a page that started to be heard counts as heard while no frame plays anything.
const UNEXPLAINED: Duration = Duration::from_secs(5);
/// Chromium does not ask again for sound that comes back sooner than about this.
const SAME_SOUND: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Heard {
    /// CEF said that the page is heard, and it has not been quiet since.
    started: Option<Instant>,
    /// A frame has played something since then, so the sound ends when that does.
    explained: bool,
    /// The frames that play something.
    playing: HashSet<String>,
    quiet_since: Option<Instant>,
    /// What the tab was told.
    told: bool,
    looks_again: bool,
}

pub(crate) struct PageSound {
    heard: RefCell<Heard>,
    muted: Cell<bool>,
    tell: BrowserPageMetadataHandler,
}

impl PageSound {
    pub(crate) fn new(tell: BrowserPageMetadataHandler) -> StdRc<Self> {
        StdRc::new(Self {
            heard: RefCell::default(),
            muted: Cell::new(false),
            tell,
        })
    }

    pub(crate) fn audio_handler(self: &StdRc<Self>) -> AudioHandler {
        PageSoundAudioHandler::new(self.clone())
    }

    pub(crate) fn set_muted(&self, browser: &cef::Browser, muted: bool) {
        self.muted.set(muted);
        if let Some(host) = browser.host() {
            host.set_audio_muted(c_int::from(muted));
        }
    }

    /// CDXC:Browser 2026-12-24 WHY:
    /// A muted page was heard again after any load, a reload included, while CEF still called it muted. Asking for what it thinks it has does nothing, so it is unmuted first. This runs before the new document plays anything.
    pub(crate) fn mute_new_document(&self, browser: &cef::Browser) {
        if self.muted.get() {
            self.set_muted(browser, false);
            self.set_muted(browser, true);
        }
    }

    fn started(self: &StdRc<Self>, browser: &cef::Browser) {
        {
            let mut heard = self.heard.borrow_mut();
            heard.started = Some(Instant::now());
            heard.explained = !heard.playing.is_empty();
        }
        self.look(browser);
    }

    /// Whether the message was a frame's word on what it plays.
    pub(crate) fn take_message(
        self: &StdRc<Self>,
        browser: Option<&mut cef::Browser>,
        frame: Option<&mut Frame>,
        name: &str,
        message: &ProcessMessage,
    ) -> bool {
        if name != PAGE_SOUND_MESSAGE_NAME {
            return false;
        }
        let (Some(browser), Some(frame), Some(arguments)) =
            (browser, frame, message.argument_list())
        else {
            return true;
        };
        let frame = CefString::from(&frame.identifier()).to_string();
        let plays = arguments.bool(0) != 0;
        {
            let mut heard = self.heard.borrow_mut();
            if plays {
                let long_quiet = heard
                    .quiet_since
                    .is_some_and(|since| since.elapsed() > SAME_SOUND);
                let just_started = heard
                    .started
                    .is_some_and(|started| started.elapsed() < SAME_SOUND);
                if heard.playing.is_empty() && long_quiet && !just_started {
                    heard.started = None;
                }
                heard.playing.insert(frame);
                heard.explained = true;
            } else if heard.playing.remove(&frame) && heard.playing.is_empty() {
                heard.quiet_since = Some(Instant::now());
            }
        }
        self.look(browser);
        true
    }

    /// Tells the tab when it changed, and looks again later while it is heard: a frame that is
    /// taken out of the page says nothing.
    fn look(self: &StdRc<Self>, browser: &cef::Browser) {
        let (told, looks_again) = {
            let mut heard = self.heard.borrow_mut();
            let gone = |frame: &String| {
                browser
                    .frame_by_identifier(Some(&CefString::from(frame.as_str())))
                    .is_none()
            };
            let played = !heard.playing.is_empty();
            heard.playing.retain(|frame| !gone(frame));
            if played && heard.playing.is_empty() {
                heard.quiet_since = Some(Instant::now());
            }
            let now = heard.started.is_some_and(|started| {
                !heard.playing.is_empty() || !heard.explained && started.elapsed() < UNEXPLAINED
            });
            let told = (heard.told != now).then_some(now);
            heard.told = now;
            let looks_again = now && !heard.looks_again;
            heard.looks_again |= looks_again;
            (told, looks_again)
        };
        if let Some(now) = told {
            (self.tell)(BrowserPageMetadataEvent::SoundChanged(now));
        }
        if looks_again {
            let mut task = PageSoundLook::new(self.clone(), browser.clone());
            let wait = UNEXPLAINED.as_millis() as i64 + 100;
            cef::post_delayed_task(ThreadId::UI, Some(&mut task), wait);
        }
    }
}

wrap_audio_handler! {
    struct PageSoundAudioHandler {
        sound: StdRc<PageSound>,
    }

    impl AudioHandler {
        fn audio_parameters(
            &self,
            browser: Option<&mut cef::Browser>,
            _params: Option<&mut cef::AudioParameters>,
        ) -> c_int {
            if let Some(browser) = browser {
                self.sound.started(browser);
            }
            0
        }
    }
}

wrap_task! {
    struct PageSoundLook {
        sound: StdRc<PageSound>,
        browser: cef::Browser,
    }

    impl Task {
        fn execute(&self) {
            self.sound.heard.borrow_mut().looks_again = false;
            if self.browser.is_valid() != 0 {
                self.sound.look(&self.browser);
            }
        }
    }
}
