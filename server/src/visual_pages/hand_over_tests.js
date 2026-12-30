// A browser small enough for the page API (theme.rs `PAGE_API`), with a clock of its own, and an app
// that shows the page. hand_over_tests.rs reads `outcome()` after `run(...)`.
(() => {
  const g = globalThis;
  let now = 1_000_000;
  let timers = [];
  let nextTimer = 1;
  const heard = {};
  const got = { app: [], posts: [], beacons: [], resolved: null };
  const nothing = () => {};
  const element = () =>
    new Proxy(nothing, {
      get: (_, key) =>
        key === 'style'
          ? { getPropertyValue: () => '', setProperty: nothing }
          : key === 'querySelectorAll'
            ? () => []
            : ['querySelector', 'getAttribute', 'closest'].includes(key)
              ? () => null
              : ['hasAttribute', 'contains', 'matches'].includes(key)
                ? () => false
                : nothing,
      set: () => true,
    });
  const on = (type, hear) => (heard[type] ??= []).push(hear);
  const off = (type, hear) => (heard[type] = (heard[type] ?? []).filter((known) => known !== hear));
  const tell = (event) => {
    for (const hear of [...(heard[event.type] ?? [])]) hear(event);
    return true;
  };
  g.window = g.top = g.parent = g.self = g;
  g.addEventListener = on;
  g.removeEventListener = off;
  g.dispatchEvent = tell;
  g.document = {
    title: 'A page',
    readyState: 'complete',
    visibilityState: 'visible',
    referrer: '',
    activeElement: null,
    documentElement: element(),
    head: element(),
    body: element(),
    getElementById: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    createElement: element,
    createTextNode: element,
    addEventListener: nothing,
    removeEventListener: nothing,
    dispatchEvent: nothing,
  };
  g.location = { pathname: `/visual/${'a'.repeat(32)}`, hash: '', search: '', href: '', reload: nothing };
  g.history = { replaceState: nothing };
  g.localStorage = { getItem: () => null, setItem: nothing, removeItem: nothing };
  g.performance = { now: () => now };
  Date.now = () => now;
  g.setTimeout = (act, ms = 0) => {
    timers.push({ id: nextTimer, at: now + ms, act });
    return nextTimer++;
  };
  g.clearTimeout = (id) => {
    timers = timers.filter((timer) => timer.id !== id);
  };
  g.setInterval = () => 0;
  g.clearInterval = nothing;
  g.requestAnimationFrame = (act) => setTimeout(act, 0);
  g.matchMedia = () => ({ matches: false, addEventListener: nothing });
  g.MutationObserver = class {
    observe() {}
  };
  g.Event = class {
    constructor(type) {
      this.type = type;
    }
  };
  g.CustomEvent = class extends g.Event {
    constructor(type, { detail } = {}) {
      super(type);
      this.detail = detail;
    }
  };
  g.Blob = class {
    constructor(parts) {
      this.size = parts.join('').length;
    }
  };
  g.crypto = { getRandomValues: (bytes) => bytes.fill(7) };
  g.navigator = {
    sendBeacon: (url, body) => {
      if (url.endsWith('/answers')) got.beacons.push(body);
      return true;
    },
  };
  g.close = nothing;
  // gxserver, `away` until then.
  let backAt = 0;
  g.fetch = (url, { body } = {}) => {
    if (now < backAt) return Promise.reject(new TypeError('Failed to fetch'));
    if (url.endsWith('/answers')) got.posts.push(body);
    const answer = { ok: true, answeredAt: 'now' };
    return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(answer) });
  };
  // The app: `takes` true or false is its word, null none at all.
  g.appShowsPage = (takes) => {
    g.__ghostexPageBridge = (raw) => {
      const said = JSON.parse(raw);
      if (said.type !== 'submit') return;
      got.app.push(said);
      if (takes === null) return;
      setTimeout(() => {
        dispatchEvent(new CustomEvent('ghostexHostTook', { detail: { reply: said.reply, took: takes } }));
      }, 20);
    };
  };
  const settle = async () => {
    for (let turn = 0; turn < 20; turn++) await null;
  };
  g.run = async ({ hash = '', awayFor = 0, leavesAfter = null }) => {
    location.hash = hash;
    backAt = now + awayFor;
    ghostex.__state({ draft: {}, draftEditedAt: 0 });
    ghostex.__press();
    if (leavesAfter !== null) setTimeout(() => dispatchEvent(new Event('pagehide')), leavesAfter);
    ghostex.submit({ logo: 'B' }).then(
      ({ handedOff }) => (got.resolved = handedOff ? 'app' : 'page'),
      (error) => (got.resolved = String(error)),
    );
    await settle();
    const end = now + 10 * 60_000;
    for (;;) {
      timers.sort((a, b) => a.at - b.at || a.id - b.id);
      if (!timers.length || timers[0].at > end) break;
      const timer = timers.shift();
      now = Math.max(now, timer.at);
      timer.act();
      await settle();
    }
    const answers = (sent) => sent.map((body) => JSON.parse(body).answers);
    return JSON.stringify({
      app: answers(got.app.map((said) => said.body)),
      page: answers([...got.posts, ...got.beacons]),
      resolved: got.resolved,
    });
  };
})();
