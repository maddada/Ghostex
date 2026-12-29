// A Live page in the Inbox's Catch up: Catch up draws the page's Ask for changes, Submit and count
// in its own two rows (page_bar.rs). The page's kit (server/src/visual_pages/kit/send_bar.js) keeps
// the real buttons and hands over what they say, as JSON, whenever it changes. `sends`: there is a
// place for the two buttons too, which the page floats itself in an older server's kit. Every new
// document starts without a bar.
//
// The page's window has the pointer to itself, so the page also says when it comes to the top edge,
// where Full page shows the top row (full_page.rs), and when it has drawn itself at a new size, which
// Full page waits for behind a picture of it.
(() => {
  if (window.top !== window || window.__ghostexHostBar) return;
  const post = (message) => {
    try {
      if (typeof window.__ghostexPageBridge === 'function') window.__ghostexPageBridge(JSON.stringify(message));
    } catch (_) {}
  };
  post({ type: 'sendBar', state: null });
  Object.defineProperty(window, '__ghostexHostBar', {
    value: Object.assign((state) => post({ type: 'sendBar', state: JSON.parse(state) }), { sends: true }),
  });
  let sized = 0;
  addEventListener('resize', () => {
    cancelAnimationFrame(sized);
    // The second frame starts once the first one was drawn.
    sized = requestAnimationFrame(() => {
      sized = requestAnimationFrame(() => post({ type: 'resized' }));
    });
  });
  let said = 0;
  addEventListener(
    'mousemove',
    (event) => {
      if (event.clientY > 6 || event.buttons || Date.now() - said < 250) return;
      said = Date.now();
      post({ type: 'topEdge' });
    },
    { capture: true, passive: true },
  );
})();
