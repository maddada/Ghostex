// The question page's send bar is drawn by the window, in its row of round buttons (send_bar.rs).
// The page's kit (server/src/visual_pages/kit/send_bar.js) keeps the real buttons and hands over a
// copy of what they show, as JSON, whenever it changes; a window that has no `__ghostexHostBar`
// (an older app) gets a row the page draws itself. Every new document starts without a bar.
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
    // `fit`: this window has the size button too.
    value: Object.assign((id) => post({ type: 'windowButton', id: String(id) }), { fit: true }),
  });
})();
