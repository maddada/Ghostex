//! Which frames of a Browser page play media that can be heard: the renderer half. The helper
//! binary (`bin/ghostex_gpui_cef_helper.rs`) includes this file with `#[path]`, as it does
//! `offscreen_slot_bridge.rs`. shell/page_sound.rs is the browser half.
#![allow(dead_code)]

use cef::rc::Rc as _;
use cef::{
    CefString, DictionaryValue, Frame, ImplBrowser as _, ImplDictionaryValue as _, ImplFrame as _,
    ImplListValue as _, ImplProcessMessage as _, ImplV8Context as _, ImplV8Handler,
    ImplV8Value as _, ProcessId, V8Handler, V8Value, WrapV8Handler, wrap_v8_handler,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::os::raw::c_int;

/// `extra_info` key that marks a Browser page (a bool).
pub(crate) const PAGE_SOUND_EXTRA_INFO_KEY: &str = "ghostexPageSound";
/// Renderer to browser: one bool, whether the frame plays media that is not muted.
pub(crate) const PAGE_SOUND_MESSAGE_NAME: &str = "ghostex.gpui.page.sound";

/// Media events do not bubble and stay inside a shadow root, and a player made in script may never
/// be in the document, so an element is also listened to once its `play` was called.
const WATCH: &str = r#"(report) => {
  const Media = HTMLMediaElement, apply = Reflect.apply;
  const events = ['play', 'playing', 'pause', 'ended', 'volumechange', 'emptied'];
  const playing = new Set(), watched = new WeakSet();
  let last = false;
  const say = (now) => { if (now !== last) { last = now; report(now); } };
  const look = () => {
    let heard = false;
    for (const media of playing) {
      if (media.paused || media.ended) playing.delete(media);
      else if (!media.muted && media.volume > 0) heard = true;
    }
    say(heard);
  };
  const seen = (event) => {
    const media = event.target;
    if (!(media instanceof Media)) return;
    if (!media.paused && !media.ended) playing.add(media);
    look();
  };
  for (const event of events) addEventListener(event, seen, true);
  addEventListener('pagehide', () => say(false));
  addEventListener('pageshow', look);
  Media.prototype.play = new Proxy(Media.prototype.play, {
    apply(play, media, given) {
      if (media instanceof Media && !watched.has(media)) {
        watched.add(media);
        for (const event of events) media.addEventListener(event, seen);
      }
      return apply(play, media, given);
    },
  });
}"#;

thread_local! {
    static PAGES: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
}

/// `RenderProcessHandler::on_browser_created`.
pub(crate) fn sound_browser_created(
    browser: Option<&mut cef::Browser>,
    extra_info: Option<&mut DictionaryValue>,
) {
    let (Some(browser), Some(extra_info)) = (browser, extra_info) else {
        return;
    };
    if extra_info.bool(Some(&CefString::from(PAGE_SOUND_EXTRA_INFO_KEY))) != 0 {
        PAGES.with(|pages| pages.borrow_mut().insert(browser.identifier()));
    }
}

/// `RenderProcessHandler::on_browser_destroyed`.
pub(crate) fn sound_browser_destroyed(browser: Option<&mut cef::Browser>) {
    if let Some(browser) = browser {
        PAGES.with(|pages| pages.borrow_mut().remove(&browser.identifier()));
    }
}

/// `RenderProcessHandler::on_context_created`: before the frame's first script runs.
pub(crate) fn sound_context_created(
    browser: Option<&mut cef::Browser>,
    context: Option<&mut cef::V8Context>,
) {
    let (Some(browser), Some(context)) = (browser, context) else {
        return;
    };
    if !PAGES.with(|pages| pages.borrow().contains(&browser.identifier())) {
        return;
    }
    let mut watch = None;
    let mut exception = None;
    let evaluated = context.eval(
        Some(&CefString::from(WATCH)),
        None,
        1,
        Some(&mut watch),
        Some(&mut exception),
    );
    let mut handler = PageSoundV8Handler::new();
    let report =
        cef::v8_value_create_function(Some(&CefString::from("report")), Some(&mut handler));
    if evaluated != 0
        && let Some(watch) = watch.filter(|watch| watch.is_function() != 0)
    {
        watch.execute_function(None, Some(&[report]));
    }
}

wrap_v8_handler! {
    struct PageSoundV8Handler;

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> c_int {
            let heard = arguments
                .and_then(|arguments| arguments.first())
                .and_then(Option::as_ref)
                .is_some_and(|heard| heard.bool_value() != 0);
            send(heard);
            1
        }
    }
}

fn send(heard: bool) -> Option<()> {
    let frame: Frame = cef::v8_context_get_current_context()?.frame()?;
    let mut message = cef::process_message_create(Some(&CefString::from(PAGE_SOUND_MESSAGE_NAME)))?;
    let arguments = message.argument_list()?;
    arguments.set_size(1);
    arguments.set_bool(0, c_int::from(heard));
    frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
    Some(())
}
