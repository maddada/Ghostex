//! Which frames of a Browser page play media or Web Audio that can be heard: the renderer half. The helper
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
/// Renderer to browser: one bool, whether the frame plays something that can be heard.
pub(crate) const PAGE_SOUND_MESSAGE_NAME: &str = "ghostex.gpui.page.sound";

/// Media events do not bubble and stay inside a shadow root, and a player made in script may never
/// be in the document, so an element is also listened to once its `play` was called.
///
/// CDXC:Browser 2026-12-28 WHY:
/// Games make their sound with Web Audio, which has no element and no event for silence: a context keeps running while nothing is heard. So what a page connects to a context's output is also connected to a meter, which passes nothing on, and twice a second it is read whether anything was louder than what Chromium itself calls silent. The meters and `report` stay inside this function: the page gets no new name, and its own `connect` and `disconnect` answer as before.
const WATCH: &str = r#"(report) => {
  const Media = HTMLMediaElement, apply = Reflect.apply;
  const events = ['play', 'playing', 'pause', 'ended', 'volumechange', 'emptied'];
  const playing = new Set(), watched = new WeakSet();
  const Live = AudioContext, Output = AudioDestinationNode, Meter = AnalyserNode;
  const { connect, disconnect } = AudioNode.prototype, read = Meter.prototype.getFloatTimeDomainData;
  const wait = setTimeout, size = 32768;
  const meters = new WeakMap(), running = new Set();
  let last = false, listening = false, samples;
  const say = (now) => { if (now !== last) { last = now; report(now); } };
  const look = () => {
    let heard = false;
    for (const media of playing) {
      if (media.paused || media.ended) playing.delete(media);
      else if (!media.muted && media.volume > 0) heard = true;
    }
    for (const meter of running) {
      if (meter.context.state !== 'running') running.delete(meter);
      else if (meter.quiet < 4) heard = true;
    }
    say(heard);
  };
  const loud = (meter) => {
    samples ??= new Float32Array(size);
    apply(read, meter.node, [samples]);
    for (let i = 0; i < size; i++) if (Math.abs(samples[i]) > 0.00025) return true;
    return false;
  };
  const listen = () => {
    listening = false;
    for (const meter of running) {
      // Its first samples can be from before the context was suspended.
      if (meter.old) meter.old = false;
      else meter.quiet = loud(meter) ? 0 : meter.quiet + 1;
    }
    look();
    listenOn();
  };
  const listenOn = () => {
    if (listening || !running.size) return;
    listening = true;
    wait(listen, 500);
  };
  const metered = (context) => {
    let meter = meters.get(context);
    if (!meter) {
      meter = { context, node: new Meter(context, { fftSize: size }) };
      meters.set(context, meter);
      const changed = () => {
        if (context.state === 'running' && !running.has(meter)) {
          meter.old = true;
          meter.quiet = Infinity;
          running.add(meter);
          listenOn();
        }
        look();
      };
      context.addEventListener('statechange', changed);
      changed();
    }
    return meter.node;
  };
  // `also` never stands in the way of what the page asked for.
  const besides = (method, also) => new Proxy(method, {
    apply(method, node, given) {
      const answer = apply(method, node, given);
      try {
        const to = given[0];
        if (to instanceof Output && to.context instanceof Live) also(node, to.context, given[1]);
      } catch {}
      return answer;
    },
  });
  const seen = (event) => {
    const media = event.target;
    if (!(media instanceof Media)) return;
    if (!media.paused && !media.ended) playing.add(media);
    look();
  };
  for (const event of events) addEventListener(event, seen, true);
  addEventListener('pagehide', () => say(false));
  addEventListener('pageshow', look);
  AudioNode.prototype.connect = besides(connect, (node, context, output = 0) => {
    apply(connect, node, [metered(context), output]);
  });
  AudioNode.prototype.disconnect = besides(disconnect, (node, context, output) => {
    apply(disconnect, node, output === undefined ? [metered(context)] : [metered(context), output]);
  });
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
