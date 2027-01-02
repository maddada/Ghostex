// A Live page's count is drawn by the window, in its row of round buttons (send_bar.rs). The page's
// kit (server/src/visual_pages/kit/send_bar.js) keeps the real one and hands over a copy of what it
// shows, as JSON, whenever it changes; Send stays in the page's own corner. A window that has no
// `__ghostexHostBar` (a browser) gets a row the page draws itself. Every new document starts without a
// bar.
(() => {
  if (window.top !== window || window.__ghostexHostBar) return;
  const post = (message) => {
    try {
      if (typeof window.__ghostexPageBridge === 'function') window.__ghostexPageBridge(JSON.stringify(message));
    } catch (_) {}
  };
  post({ type: 'sendBar', state: null });
  Object.defineProperty(window, '__ghostexHostBar', {
    value: (state) => post({ type: 'sendBar', state: JSON.parse(state) }),
  });
  Object.defineProperty(window, '__ghostexHostButton', {
    // `fit` and `share`: this window has those buttons too.
    value: Object.assign((id) => post({ type: 'windowButton', id: String(id) }), { fit: true, share: true }),
  });
})();
