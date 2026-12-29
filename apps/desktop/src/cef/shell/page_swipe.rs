//! Whether a page has a use for a swipe to the side that begins over it: what is under the pointer
//! can still scroll that way, or the page handles the wheel itself, as a map does. The page judges
//! by the swipe's own first events, so they have to reach it. Same request and answer path as
//! `page_target_id.rs`.
use super::*;
use cef::{
    DevToolsMessageObserver, ImplDevToolsMessageObserver, WrapDevToolsMessageObserver,
    wrap_dev_tools_message_observer,
};

/// A page that cannot say (a frame of another site is under the pointer) has no use for it.
const QUESTION: &str = r#"new Promise((answer) => {
  const windows = [];
  const add = (win) => {
    try { if (!win.document) return; } catch (_) { return; }
    windows.push(win);
    for (let i = 0; i < win.frames.length; i++) add(win.frames[i]);
  };
  add(window);
  let done = false;
  const say = (uses) => {
    if (done) return;
    done = true;
    for (const win of windows) try { win.removeEventListener('wheel', heard, true); } catch (_) {}
    answer(uses);
  };
  const scrolls = (node, right) => {
    const doc = node.ownerDocument, root = doc.documentElement;
    const most = node.scrollWidth - node.clientWidth;
    if (most < 1) return false;
    const style = (of) => doc.defaultView.getComputedStyle(of);
    const passedOn = style(root).overflowX === 'visible';
    let way = style(node).overflowX;
    if (node === doc.scrollingElement) {
      way = passedOn && doc.body ? style(doc.body).overflowX : style(root).overflowX;
      if (way === 'hidden' || way === 'clip') return false;
    } else if (!(way === 'auto' || way === 'scroll') || (node === doc.body && passedOn)) {
      return false;
    }
    const at = style(node).direction === 'rtl' ? node.scrollLeft + most : node.scrollLeft;
    return right ? at < most - 1 : at > 1;
  };
  const heard = (event) => {
    if (!event.isTrusted || !event.deltaX) return;
    let node = event.composedPath()[0];
    while (node) {
      if (node.nodeType === 1 && scrolls(node, event.deltaX > 0)) return say(true);
      const up = node.assignedSlot || node.parentNode || node.host;
      node = up || (node.defaultView && node.defaultView.frameElement);
    }
    setTimeout(() => say(event.defaultPrevented), 0);
  };
  for (const win of windows) win.addEventListener('wheel', heard, { capture: true, passive: true });
  let over = null;
  for (const win of windows) over = [...win.document.querySelectorAll('iframe:hover')].pop() || over;
  if (over && !over.contentDocument) say(false);
  setTimeout(() => say(false), 1000);
})"#;

/// The question on its way, and then its answer.
type Answer = Arc<Mutex<(c_int, Option<bool>)>>;

/// One swipe's question. Dropping it stops listening.
pub struct PageSwipe {
    answer: Answer,
    _registration: Option<cef::Registration>,
}

impl PageSwipe {
    /// `None` until the page said.
    pub fn uses_it(&self) -> Option<bool> {
        self.answer
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .1
    }
}

wrap_dev_tools_message_observer! {
    struct PageSwipeObserver {
        answer: Answer,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut cef::Browser>,
            message_id: c_int,
            success: c_int,
            result: Option<&[u8]>,
        ) {
            let mut answer = self.answer.lock().unwrap_or_else(|poison| poison.into_inner());
            if answer.0 == message_id {
                let said = result
                    .and_then(|result| serde_json::from_slice::<serde_json::Value>(result).ok())
                    .and_then(|value| value.pointer("/result/value")?.as_bool());
                answer.1 = Some(success != 0 && said == Some(true));
            }
        }
    }
}

struct Page(cef::Browser);

impl OffscreenPageInput for Page {
    fn page_browser(&self) -> Option<cef::Browser> {
        Some(self.0.clone())
    }
}

impl CefBrowser {
    /// Asks as a swipe begins. `None` when the page cannot be asked.
    pub fn ask_about_swipe(&self) -> Option<PageSwipe> {
        let browser = self.browser.borrow().clone();
        let host = browser.host()?;
        let message_id = next_page_appearance_devtools_message_id();
        let answer: Answer = Arc::new(Mutex::new((message_id, None)));
        let mut observer = PageSwipeObserver::new(answer.clone());
        let registration = host.add_dev_tools_message_observer(Some(&mut observer));
        let mut params = cef::dictionary_value_create()?;
        params.set_string(
            Some(&CefString::from("expression")),
            Some(&CefString::from(QUESTION)),
        );
        params.set_bool(Some(&CefString::from("awaitPromise")), 1);
        params.set_bool(Some(&CefString::from("returnByValue")), 1);
        let sent = host.execute_dev_tools_method(
            message_id,
            Some(&CefString::from("Runtime.evaluate")),
            Some(&mut params),
        ) != 0;
        sent.then_some(PageSwipe {
            answer,
            _registration: registration,
        })
    }

    /// The rest of a swipe the page saw the beginning of goes elsewhere, or of its `coasting`.
    pub fn end_swipe(&self, coasting: bool) {
        let (ended, none) = (OffscreenWheelPhase::Ended, OffscreenWheelPhase::None);
        let (phase, momentum_phase) = match coasting {
            true => (none, ended),
            false => (ended, none),
        };
        Page(self.browser.borrow().clone()).mouse_wheel(&OffscreenWheelEvent {
            x: 0.0,
            y: 0.0,
            screen_x: 0.0,
            screen_y: 0.0,
            delta_x: 0.0,
            delta_y: 0.0,
            wheel_ticks_x: 0.0,
            wheel_ticks_y: 0.0,
            modifiers: 0,
            precise: true,
            phase,
            momentum_phase,
        });
    }
}
