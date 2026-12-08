// What the floating page window adds so a page's Send and Archive close the window on the click
// (page_submit.rs puts this into every document the window loads, after the page bridge's queue).
// The page API (server/src/visual_pages/theme.rs `submit`) calls `window.__ghostexHostSubmit` with
// `{path, body, title}` as JSON; a true answer means the app took the answers into its pending
// actions and closes the window, so the page posts nothing itself. Answers larger than gxserver
// takes (1 MiB) stay with the page, which posts them and shows gxserver's refusal.
(() => {
  if (window.top !== window || window.__ghostexHostSubmit) return;
  const LIMIT = 1024 * 1024;
  Object.defineProperty(window, '__ghostexHostSubmit', {
    value: (message) => {
      try {
        if (typeof message !== 'string' || typeof window.__ghostexPageBridge !== 'function') return false;
        const parsed = JSON.parse(message);
        if (!parsed || typeof parsed.body !== 'string' || new Blob([parsed.body]).size > LIMIT) return false;
        window.__ghostexPageBridge(JSON.stringify({ type: 'submit', path: parsed.path, body: parsed.body, title: parsed.title }));
        return true;
      } catch (_) {
        return false;
      }
    },
  });
})();

// Tells the window the page's HTML is in and read (DOMContentLoaded), so the window shows the page
// while its pictures still load instead of waiting for the whole load (page_submit.rs `htmlReady`).
(() => {
  if (window.top !== window) return;
  const tell = () => {
    try {
      if (typeof window.__ghostexPageBridge === 'function') {
        window.__ghostexPageBridge(JSON.stringify({ type: 'htmlReady', path: location.pathname }));
      }
    } catch (_) {}
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', tell, { once: true });
  else tell();
})();
