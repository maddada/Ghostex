(function () {
  "use strict";
  if (window.ghostex) return;
  // The slot page bridge gxserver puts first in every slot page's <head> (script/routes.rs).
  // Page -> host: one JSON string {ghostexSlot: 1, type: "send" | "resize" | "ready", ...}, over the
  // first transport the host gave the page: the desktop's window.ghostexSlotHost.postMessage, the
  // phone's WebView (ReactNativeWebView.postMessage), CEF's window.cefQuery, and last
  // a console line "ghostex-slot:<json>" a windowless browser reads in its console handler.
  // Host -> page: window.__ghostexSlotHostReceive (alias __ghostexSlotReceive) with
  // {type: "reply", id, response} | {type: "theme", theme}, as an object or a JSON string.
  // The first theme: ghostexSlotHost.theme (a JSON string, the desktop), window.__ghostexInitialTheme
  // (the phone's injected script), ?theme= in the page's address, then the system's light or dark.
  // Transport contract: "Desktop transport" in docs/2026-12-09/chat-extensions/CONTRACT.md.
  var pending = {};
  var nextId = 1;
  var themeListeners = [];
  var theme = null;
  try {
    var hostTheme = window.ghostexSlotHost && window.ghostexSlotHost.theme;
    if (hostTheme) theme = typeof hostTheme === "string" ? JSON.parse(hostTheme) : hostTheme;
  } catch (_) {}
  if (!theme && window.__ghostexInitialTheme) theme = window.__ghostexInitialTheme;
  try {
    var query = new URLSearchParams(window.location.search).get("theme");
    if (!theme && query) theme = JSON.parse(query);
  } catch (_) {}
  if (!theme) {
    var dark = !window.matchMedia || window.matchMedia("(prefers-color-scheme: dark)").matches;
    theme = dark
      ? { dark: true, accent: "#7aa2f7", background: "transparent", foreground: "#e8e8e8", muted: "#8a8a8a", border: "#333333", font: "system-ui, sans-serif" }
      : { dark: false, accent: "#2f6feb", background: "transparent", foreground: "#1f1f1f", muted: "#6b6b6b", border: "#d9d9d9", font: "system-ui, sans-serif" };
  }

  function post(message) {
    message.ghostexSlot = 1;
    var text = JSON.stringify(message);
    if (window.ghostexSlotHost && typeof window.ghostexSlotHost.postMessage === "function") {
      window.ghostexSlotHost.postMessage(text);
    } else if (window.ReactNativeWebView && typeof window.ReactNativeWebView.postMessage === "function") {
      window.ReactNativeWebView.postMessage(text);
    } else if (typeof window.cefQuery === "function") {
      window.cefQuery({
        request: text,
        persistent: false,
        onSuccess: function (answer) {
          if (answer) receive(answer);
        },
        onFailure: function (_code, error) {
          if (message.id) receive({ type: "reply", id: message.id, response: { ok: false, effects: [], message: error } });
        },
      });
    } else {
      console.debug("ghostex-slot:" + text);
    }
  }

  function receive(message) {
    if (typeof message === "string") {
      try {
        message = JSON.parse(message);
      } catch (_) {
        return;
      }
    }
    if (!message || typeof message !== "object") return;
    if (message.type === "reply") {
      var entry = pending[message.id];
      if (!entry) return;
      delete pending[message.id];
      entry(message.response || { ok: false, effects: [], message: "No answer." });
    } else if (message.type === "theme" && message.theme) {
      theme = message.theme;
      themeListeners.forEach(function (listener) {
        try {
          listener(theme);
        } catch (error) {
          console.error(error);
        }
      });
    }
  }

  function send(data) {
    var id = nextId++;
    return new Promise(function (resolve) {
      pending[id] = resolve;
      post({ type: "send", id: id, data: data === undefined ? null : data });
    });
  }

  Object.defineProperty(window, "__ghostexSlotHostReceive", { value: receive, writable: false, configurable: false });
  Object.defineProperty(window, "__ghostexSlotReceive", { value: receive, writable: false, configurable: false });
  Object.defineProperty(window, "ghostex", {
    configurable: false,
    enumerable: true,
    value: Object.freeze({
      send: send,
      setDraft: function (text) {
        return send({ type: "__setDraft", text: String(text) });
      },
      get theme() {
        return theme;
      },
      onTheme: function (listener) {
        if (typeof listener === "function") themeListeners.push(listener);
      },
      resize: function (height) {
        var value = Math.max(24, Math.min(320, Math.round(Number(height) || 0)));
        post({ type: "resize", height: value });
      },
    }),
  });
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", function () {
      post({ type: "ready" });
    });
  } else {
    post({ type: "ready" });
  }
})();
