// The question page's send bar is drawn by the window, in its top row (send_bar.rs): count on the
// side, and the unified subtle split Send button (with Ask for changes & Write notes in its menu)
// at the top right. The page's kit (server/src/visual_pages/kit/send_bar.js) keeps the real buttons
// and hands over a copy of what they show, as JSON, whenever it changes; `sends: true` tells it to
// hand Send, Ask for changes and Write notes to this window instead of floating them over the page.
(() => {
  if (window.top !== window || window.__ghostexHostBar) return;
  const post = (message) => {
    try {
      if (typeof window.__ghostexPageBridge === 'function') window.__ghostexPageBridge(JSON.stringify(message));
    } catch (_) {}
  };
  post({ type: 'sendBar', state: null });
  Object.defineProperty(window, '__ghostexHostBar', {
    value: Object.assign((state) => post({ type: 'sendBar', state: JSON.parse(state) }), { sends: true, split: true }),
  });
  Object.defineProperty(window, '__ghostexHostButton', {
    // `fit`: this window has the size button too.
    value: Object.assign((id) => post({ type: 'windowButton', id: String(id) }), { fit: true }),
  });
})();
