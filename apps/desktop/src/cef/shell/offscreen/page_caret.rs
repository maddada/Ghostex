//! Where a windowless page's text caret is, for the input method's suggestion list.
//!
//! CDXC:Browser 2026-12-25 WHY:
//! Chromium tells a windowless page's host where the text is only while the host itself composes (`on_ime_composition_range_changed`). On Linux the input method usually composes in its own window and hands over finished text only (fcitx5's X input method, unless its "on the spot" style is turned on), so nothing was ever composed in the page and the list of Chinese, Japanese or Korean words opened in the window's top-left corner. The page is asked where its caret is after what can move it; the answer is only a rectangle, and nothing is added to the page. macOS and Windows compose in the page, so they never ask.
//! SEE-ALSO: app/element/page_frame.rs (`bounds_for_range`, and when it asks), gpui_linux x11/client.rs (`update_xim_spot`, which reads the caret before each key goes to the input method).
use super::*;
use cef::{
    DevToolsMessageObserver, ImplDevToolsMessageObserver, WrapDevToolsMessageObserver,
    wrap_dev_tools_message_observer,
};
use std::sync::atomic::AtomicI32;

/// `[x, y, width, height, innerWidth]` of the caret in CSS pixels, or null outside a text field.
/// Inputs and textareas have no caret geometry of their own, so their text is measured.
const CARET_SCRIPT: &str = r#"(() => {
  const inField = (el, box) => {
    const style = getComputedStyle(el);
    const px = (value) => parseFloat(value) || 0;
    const line = px(style.lineHeight) || px(style.fontSize) * 1.25 || 16;
    let end = null;
    // The caret is at the moving end: the start of a selection made backwards.
    try { end = el.selectionDirection === 'backward' ? el.selectionStart : el.selectionEnd; } catch {}
    const before = el.value.slice(0, end ?? el.value.length);
    const pen = document.createElement('canvas').getContext('2d');
    pen.font = style.font;
    const room = Math.max(1, el.clientWidth - px(style.paddingLeft) - px(style.paddingRight));
    const left = box.x + el.clientLeft + px(style.paddingLeft) - el.scrollLeft;
    if (el.tagName === 'INPUT') return [left + pen.measureText(before).width, box.y, 1, box.height];
    const lines = before.split('\n');
    const last = pen.measureText(lines.pop()).width;
    if (el.wrap === 'off') {
      return [left + last, box.y + el.clientTop + px(style.paddingTop) - el.scrollTop + lines.length * line, 1, line];
    }
    const wrapped = (width) => Math.floor(width / room);
    const rows = before.length < 20000
      ? lines.reduce((sum, text) => sum + 1 + wrapped(pen.measureText(text).width), 0)
      : lines.length;
    const top = box.y + el.clientTop + px(style.paddingTop) - el.scrollTop;
    return [left + (last % room), top + (rows + wrapped(last)) * line, 1, line];
  };
  const find = (root, x, y) => {
    let el = root.activeElement;
    while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
    if (!el) return null;
    const box = el.getBoundingClientRect();
    let caret = null;
    if (el.tagName === 'IFRAME') {
      try { caret = find(el.contentDocument, box.x, box.y); } catch {}
      caret ??= [box.x, box.y, 1, Math.min(box.height, 20)];
    } else if (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && typeof el.value === 'string')) {
      caret = inField(el, box);
    } else if (el.isContentEditable) {
      const selection = el.ownerDocument.getSelection();
      if (selection?.rangeCount) {
        const range = el.ownerDocument.createRange();
        range.setStart(selection.focusNode, selection.focusOffset);
        const node = range.endContainer;
        const near = range.getClientRects()[0] ?? (node.nodeType === 1 ? node : node.parentElement).getBoundingClientRect();
        caret = [near.x, near.y, 1, Math.min(near.height, 40)];
      }
    }
    if (!caret) return null;
    caret[0] = Math.min(Math.max(caret[0], box.x), box.right);
    caret[1] = Math.min(Math.max(caret[1], box.y), Math.max(box.y, box.bottom - caret[3]));
    return [caret[0] + x, caret[1] + y, caret[2], caret[3]];
  };
  const caret = find(document, 0, 0);
  return caret && [...caret, innerWidth];
})()"#;

/// Whether this computer's input method can need the caret (the module comment).
fn input_method_needs_caret() -> bool {
    static NEEDED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEEDED.get_or_init(|| {
        cfg!(target_os = "linux")
            && std::env::var("XMODIFIERS")
                .ok()
                .and_then(|modifiers| {
                    modifiers
                        .split_once("@im=")
                        .map(|(_, name)| !name.is_empty() && name != "none")
                })
                .unwrap_or(false)
    })
}

/// One page's caret requests.
#[derive(Default)]
pub(crate) struct PageCaret {
    /// The request on its way; 0 for none.
    asked: Arc<AtomicI32>,
    observing: Mutex<Option<cef::Registration>>,
}

impl PageCaret {
    /// Asks `browser`'s page where its caret is now; the answer lands in `view`
    /// (`OffscreenView::caret`). A newer request replaces one that has not been answered.
    pub(crate) fn ask(&self, browser: &cef::Browser, view: &Arc<OffscreenView>) {
        if !input_method_needs_caret() {
            return;
        }
        let Some(host) = browser.host() else {
            return;
        };
        {
            let mut observing = self
                .observing
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if observing.is_none() {
                let mut observer = PageCaretObserver::new(self.asked.clone(), Arc::downgrade(view));
                *observing = host.add_dev_tools_message_observer(Some(&mut observer));
            }
        }
        let Some(mut params) = cef::dictionary_value_create() else {
            return;
        };
        params.set_string(
            Some(&CefString::from("expression")),
            Some(&CefString::from(CARET_SCRIPT)),
        );
        params.set_bool(Some(&CefString::from("returnByValue")), 1);
        params.set_bool(Some(&CefString::from("silent")), 1);
        let message_id = next_page_appearance_devtools_message_id();
        // Set before the call: CEF may answer while it executes.
        self.asked.store(message_id, Ordering::Release);
        host.execute_dev_tools_method(
            message_id,
            Some(&CefString::from("Runtime.evaluate")),
            Some(&mut params),
        );
    }
}

/// The caret in the page's DIPs from the script's answer, kept inside a `width` x `height` page.
fn caret_rect(result: &[u8], width: i32, height: i32) -> Option<Rect> {
    let answer: serde_json::Value = serde_json::from_slice(result).ok()?;
    let numbers: Vec<f64> = answer
        .get("result")?
        .get("value")?
        .as_array()?
        .iter()
        .map(serde_json::Value::as_f64)
        .collect::<Option<_>>()?;
    let &[x, y, w, h, inner_width] = numbers.as_slice() else {
        return None;
    };
    // The page counts CSS pixels, which its zoom scales.
    let zoom = (inner_width > 0.0).then(|| f64::from(width) / inner_width)?;
    let dips = |value: f64, max: i32| ((value * zoom).round() as i32).clamp(0, max.max(1));
    Some(Rect {
        x: dips(x, width),
        y: dips(y, height),
        width: dips(w, width).max(1),
        height: dips(h, height).max(1),
    })
}

wrap_dev_tools_message_observer! {
    struct PageCaretObserver {
        asked: Arc<AtomicI32>,
        view: std::sync::Weak<OffscreenView>,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut cef::Browser>,
            message_id: c_int,
            success: c_int,
            result: Option<&[u8]>,
        ) {
            if self
                .asked
                .compare_exchange(message_id, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return;
            }
            let Some(view) = self.view.upgrade() else {
                return;
            };
            let (width, height, _) = view.size();
            view.set_caret(
                (success != 0)
                    .then_some(result)
                    .flatten()
                    .and_then(|result| caret_rect(result, width, height)),
            );
        }
    }
}
