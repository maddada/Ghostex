// What the floating page window adds so a page's Send, Archive and "Ask for changes" close the window on the click
// (page_submit.rs puts this into every document the window loads, after the page bridge's queue).
// The page API (server/src/visual_pages/theme.rs `submit`) calls `window.__ghostexHostSubmit` with
// `{path, body, title, draft, reply, at}` as JSON; a true answer means the message is on its way to
// the app. `confirms` tells the page to wait for the app's own word: the event `ghostexHostTook`
// with that `reply` and `took` (pending_actions.rs `answer_hand_off`). Taken, the app has the
// answers in its pending actions and closes the window; not taken, or no word within a few seconds,
// and the page posts them itself. Answers larger than gxserver takes (1 MiB) stay with the page,
// which posts them and shows gxserver's refusal.
// `window.__ghostexHostChange` takes a change request the same way (`requestChanges`, theme.rs): its
// body may bring pictures the page had not saved yet, so it has room for a few of them; a larger one
// stays with the page, which closes once gxserver has it.
(() => {
  if (window.top !== window || window.__ghostexHostSubmit) return;
  const MIB = 1024 * 1024;
  const offer = (name, type, limit) => {
    const take = (message) => {
      try {
        if (typeof message !== 'string' || typeof window.__ghostexPageBridge !== 'function') return false;
        const parsed = JSON.parse(message);
        if (!parsed || typeof parsed.body !== 'string' || new Blob([parsed.body]).size > limit) return false;
        const { path, body, title, changeId, reply, at } = parsed;
        const draft = typeof parsed.draft === 'string' && parsed.draft.length <= MIB ? parsed.draft : undefined;
        window.__ghostexPageBridge(JSON.stringify({ type, path, body, title, changeId, draft, reply, at }));
        return true;
      } catch (_) {
        return false;
      }
    };
    take.confirms = true;
    Object.defineProperty(window, name, { value: Object.freeze(take) });
  };
  offer('__ghostexHostSubmit', 'submit', MIB);
  offer('__ghostexHostChange', 'change', 24 * MIB);
  // "Ask for changes" opens the app's own chat box under the page (app/page_change_box.rs). The page
  // says it was asked for and brings the reader's answers so far; it hears nothing of the box.
  Object.defineProperty(window, '__ghostexHostChangeBox', {
    value: (message) => {
      try {
        if (typeof message !== 'string' || message.length > 24 * MIB || typeof window.__ghostexPageBridge !== 'function') return false;
        const { type, path, title, toggle, answers } = JSON.parse(message);
        if (type !== 'askChanges' && type !== 'askChangesAnswers') return false;
        window.__ghostexPageBridge(JSON.stringify({ type, path, title, toggle, answers }));
        return true;
      } catch (_) {
        return false;
      }
    },
  });
  // A page that was set up before this ran hears that the app has a box (visual_pages/kit/setup.js).
  window.dispatchEvent(new Event('ghostexHostChangeBox'));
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
