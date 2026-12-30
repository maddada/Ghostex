//! Renderer-side lockdown for sandboxed extension web pages (`sidebar.page` and `web` blocks):
//! removes WebRTC constructors (`RTCPeerConnection`, `webkitRTCPeerConnection`, `RTCDataChannel`,
//! etc.) before the document's first script runs so STUN/ICE/UDP cannot bypass CSP or CEF's
//! HTTP/WebSocket request handler (CDXC:Extensions 2026-12-30).
//!
//! The helper binary (`bin/ghostex_gpui_cef_helper.rs`) includes this file with `#[path]`, as it
//! does `page_sound_bridge.rs`.
#![allow(dead_code)]

use cef::{
    CefString, DictionaryValue, ImplBrowser as _, ImplDictionaryValue as _, ImplV8Context as _,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::os::raw::c_int;

/// `extra_info` key that marks a sandboxed extension browser (a bool).
pub(crate) const EXTENSION_SANDBOX_EXTRA_INFO_KEY: &str = "ghostexExtensionSandbox";

const LOCKDOWN_WEBRTC_JS: &str = r#"(() => {
  for (const name of [
    'RTCPeerConnection',
    'webkitRTCPeerConnection',
    'mozRTCPeerConnection',
    'RTCDataChannel',
    'RTCSessionDescription',
    'RTCIceCandidate',
  ]) {
    try {
      Object.defineProperty(globalThis, name, {
        value: undefined,
        writable: false,
        configurable: false,
        enumerable: false,
      });
    } catch {}
  }
})();"#;

thread_local! {
    static SANDBOXED_BROWSERS: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
}

/// `RenderProcessHandler::on_browser_created`.
pub(crate) fn sandbox_browser_created(
    browser: Option<&mut cef::Browser>,
    extra_info: Option<&mut DictionaryValue>,
) {
    let (Some(browser), Some(extra_info)) = (browser, extra_info) else {
        return;
    };
    if extra_info.bool(Some(&CefString::from(EXTENSION_SANDBOX_EXTRA_INFO_KEY))) != 0 {
        SANDBOXED_BROWSERS.with(|browsers| browsers.borrow_mut().insert(browser.identifier()));
    }
}

/// `RenderProcessHandler::on_browser_destroyed`.
pub(crate) fn sandbox_browser_destroyed(browser: Option<&mut cef::Browser>) {
    if let Some(browser) = browser {
        SANDBOXED_BROWSERS.with(|browsers| browsers.borrow_mut().remove(&browser.identifier()));
    }
}

/// `RenderProcessHandler::on_context_created`: runs before any script in the frame executes.
pub(crate) fn sandbox_context_created(
    browser: Option<&mut cef::Browser>,
    context: Option<&mut cef::V8Context>,
) {
    let (Some(browser), Some(context)) = (browser, context) else {
        return;
    };
    if !SANDBOXED_BROWSERS.with(|browsers| browsers.borrow().contains(&browser.identifier())) {
        return;
    }
    let mut retval = None;
    let mut exception = None;
    let _ = context.eval(
        Some(&CefString::from(LOCKDOWN_WEBRTC_JS)),
        None,
        1,
        Some(&mut retval),
        Some(&mut exception),
    );
}
