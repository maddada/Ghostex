// Catch up's Live page, in a chat (src/app/native_chat/catch_up_page.rs) and in the Inbox
// (native_inbox/run/live_page_web.rs), both through src/app/web_page.rs: the canvas cannot hold a
// page, so the card leaves room for it and every paint hands that place here, where one frame shows
// the page over the canvas. `ghostexCatchUpPage(null, owner)` takes down that owner's page only.
//
// CDXC:Coordinators 2026-12-08 SEE-ALSO: apps/desktop/src/app/native_chat/catch_up_page.rs (the
// desktop's browser view in the same place).

let frame = null;
// Whose page it shows: 'chat' or 'inbox'.
let frameOwner = null;
let inFlightPageId = null;
// The page the frame shows holds the only copy of a change request that failed: it is parked again,
// never removed, when Catch up moves on or closes.
let failedPageId = null;
// What the frame paints behind itself (`ghostexHostGlass` in server/src/visual_pages/theme.rs): the
// app's softened picture as a data URL, and where it lies, as last sent.
let picture = '';
let backdrop = null;
let sentBackdrop = '';
// The address whose page has loaded, so its card may grow and the frame shows.
let loadedUrl = null;
// Iframes retired while their `/answers` or `/request-changes` fetch is still in flight, keyed by
// pageId: parked off-screen so Catch up can advance or close immediately without aborting the request
// or losing `settled`/`failed`. One whose change request failed stays parked with the reader's words
// in its open box, and comes back when Catch up shows that page again.
const retiring = new Map();
const RETIRING_GC_MS = 10 * 60 * 1000;
// Over the app's canvas and under its popups' (z-index 1000, gpui_web's window.rs), so the Reply
// box, a menu or a tooltip opened beside the page is drawn over it, as on the desktop.
const FRAME_LAYER = 900;
const FRAME_STYLE = `position:fixed;border:0;background:transparent;z-index:${FRAME_LAYER};color-scheme:normal;`;
// The corners of the card a page fills (inbox_catch_up/look.rs), less the page's own margin in it.
const CARD_CORNER = 12;

// The page an address loads: only the theme follows its `#`, which the frame is told instead.
const pageOf = (url) => (url || '').split('#')[0];

function isKnownFrameSource(source) {
  if (!source) return false;
  if (frame && source === frame.contentWindow) return true;
  for (const entry of retiring.values()) {
    if (source === entry.frame.contentWindow) return true;
  }
  return false;
}

function cleanupRetiring(pageId) {
  const entry = retiring.get(pageId);
  if (!entry) return;
  clearTimeout(entry.timer);
  entry.frame.remove();
  retiring.delete(pageId);
}

function retireActiveFrame() {
  if (!frame) return;
  const active = frame;
  const pageId = inFlightPageId || failedPageId;
  const failed = !inFlightPageId && Boolean(failedPageId);
  frame = null;
  frameOwner = null;
  inFlightPageId = null;
  failedPageId = null;
  if (pageId) {
    cleanupRetiring(pageId);
    active.style.cssText =
      'position:fixed;left:-9999px;top:-9999px;width:1px;height:1px;border:0;visibility:hidden;pointer-events:none;';
    const timer = failed ? 0 : setTimeout(() => cleanupRetiring(pageId), RETIRING_GC_MS);
    retiring.set(pageId, { frame: active, timer, failed });
  } else {
    active.remove();
  }
}

// Whoever's page is on screen hears its words.
function tellOwner(words) {
  const hears =
    frameOwner === 'inbox' ? globalThis.ghostexInboxPageChangeBox : globalThis.ghostexCatchUpPageChangeBox;
  hears?.(words);
}

window.addEventListener('message', (event) => {
  if (!isKnownFrameSource(event.source)) return;
  const data = event.data;
  // "Ask for changes" opens the app's own chat box under the page (page_change_box.rs), for the page
  // on screen only.
  if (data && data.type === 'ghostexPageChangeBox') {
    if (frame && event.source === frame.contentWindow && typeof data.message === 'string') {
      tellOwner(data.message);
    }
    return;
  }
  if (!data || (data.type !== 'ghostexPageSubmit' && data.type !== 'ghostexPageChange')) return;
  const pageId = typeof data.pageId === 'string' ? data.pageId : '';
  if (data.phase === 'pending') {
    if (pageId && frame && event.source === frame.contentWindow) {
      inFlightPageId = pageId;
      failedPageId = null;
      // The page moved on to its newer version in here: the one its card was opened on is done too.
      const opened = /\/visual\/([0-9a-f]{32})/.exec(frame.dataset.url || '')?.[1];
      if (opened && opened !== pageId && typeof globalThis.ghostexPageSaid === 'function') {
        globalThis.ghostexPageSaid(JSON.stringify({ phase: 'settled', pageId: opened }));
      }
    }
  } else if (data.phase === 'settled' || data.phase === 'failed') {
    if (pageId && inFlightPageId === pageId && frame && event.source === frame.contentWindow) {
      inFlightPageId = null;
      if (data.type === 'ghostexPageChange' && data.phase === 'failed') failedPageId = pageId;
    }
    const parked = pageId ? retiring.get(pageId) : null;
    if (parked && data.type === 'ghostexPageChange' && data.phase === 'failed') {
      clearTimeout(parked.timer);
      parked.failed = true;
    } else if (pageId) {
      cleanupRetiring(pageId);
    }
  }
  globalThis.ghostexPageSaidHere(data);
});

// What became of a page's answers or change request, from its frame or from the app's own box: the
// chat in Catch up hears it, and so does the Inbox, which lists every chat's pages.
globalThis.ghostexPageSaidHere = (data) => {
  if (typeof globalThis.ghostexCatchUpPageSubmit === 'function') {
    globalThis.ghostexCatchUpPageSubmit(data);
  }
  if (typeof globalThis.ghostexPageSaid === 'function') {
    const { phase, pageId, leftOpen, unchanged } = data;
    globalThis.ghostexPageSaid(JSON.stringify({ phase, pageId, leftOpen, unchanged }));
  }
};

// What had the keyboard before the reader pressed into the page: the canvas's own input.
let keyboardHome = null;
document.addEventListener('focusin', (event) => {
  if (!(event.target instanceof HTMLIFrameElement)) keyboardHome = event.target;
});

globalThis.ghostexTakeKeyboardBack = () => {
  // Asked for while the app draws, which cannot hear of a focus change then.
  setTimeout(() => {
    const now = document.activeElement;
    if (now && now !== document.body && !(now instanceof HTMLIFrameElement)) return;
    if (keyboardHome && keyboardHome.isConnected) keyboardHome.focus({ preventScroll: true });
  }, 0);
};

function canvasOrigin() {
  const canvas = document.querySelector('canvas');
  const rect = canvas ? canvas.getBoundingClientRect() : { left: 0, top: 0 };
  return { left: rect.left, top: rect.top };
}

// What the app draws over the page (a menu, a picture's preview) is on the canvas under this frame, so
// the frame leaves those rectangles out. Ones that overlap become one, or the even-odd rule would
// show the page again where they do.
// `card` is the part of the frame its card shows, [left, top, right, bottom].
function clipAround(holes, card) {
  const merged = [];
  for (let hole of holes) {
    for (let index = 0; index < merged.length; ) {
      const other = merged[index];
      if (hole[0] < other[2] && other[0] < hole[2] && hole[1] < other[3] && other[1] < hole[3]) {
        hole = [
          Math.min(hole[0], other[0]),
          Math.min(hole[1], other[1]),
          Math.max(hole[2], other[2]),
          Math.max(hole[3], other[3]),
        ];
        merged.splice(index, 1);
        index = 0;
      } else {
        index += 1;
      }
    }
    merged.push(hole);
  }
  const box = ([left, top, right, bottom]) => `M${left} ${top}H${right}V${bottom}H${left}Z`;
  const [left, top, right, bottom] = card;
  const round = Math.max(0, Math.min(CARD_CORNER, (right - left) / 2, bottom - top));
  const outer =
    `M${left} ${top}H${right}V${bottom - round}A${round} ${round} 0 0 1 ${right - round} ${bottom}` +
    `H${left + round}A${round} ${round} 0 0 1 ${left} ${bottom - round}Z`;
  // A hole reaches no further than the card: outside it, even-odd would show the page again.
  const inside = merged
    .map((hole) => [
      Math.max(hole[0], left),
      Math.max(hole[1], top),
      Math.min(hole[2], right),
      Math.min(hole[3], bottom),
    ])
    .filter((hole) => hole[2] > hole[0] && hole[3] > hole[1]);
  return `path(evenodd, "${outer}${inside.map(box).join('')}")`;
}

// What the page on screen is told of its box (`ChangeBoxState` in page_change_box.rs). The page's
// frame has no origin of its own, and the words say nothing private.
globalThis.ghostexTellCatchUpPage = (state, pageId) => {
  if (!frame || (pageId && !(frame.dataset.url || '').includes(`/visual/${pageId}`))) return;
  frame.contentWindow?.postMessage({ type: 'ghostexChangeBox', state }, '*');
};

// Posts a change request as the page does (theme.rs `requestChanges`): a computer that is busy or
// out of reach is tried again for a minute. Resolves to '' once gxserver has it, or to why not.
globalThis.ghostexSendPageChange = async (url, body) => {
  const began = Date.now();
  for (let wait = 1000; ; wait = Math.min(wait * 2, 15000)) {
    let why = "Ghostex can't be reached.";
    try {
      const answer = await fetch(url, { method: 'POST', body, signal: AbortSignal.timeout(30000) });
      const said = await answer.json().catch(() => ({}));
      if (answer.ok && said.ok) return '';
      if (answer.status < 500 && answer.status !== 408 && answer.status !== 429) {
        return said.error || 'Could not send your change request.';
      }
      why = 'Ghostex was busy.';
    } catch {}
    if (Date.now() - began > 60000) return why;
    await new Promise((go) => setTimeout(go, wait));
  }
};

function postGlass(withPicture) {
  if (!frame || !backdrop) return;
  const place = JSON.stringify(backdrop);
  if (!withPicture && place === sentBackdrop) return;
  sentBackdrop = place;
  // The page's frame has no origin of its own, and a blurred wallpaper says nothing private.
  frame.contentWindow?.postMessage(
    { type: 'ghostexHostGlass', ...backdrop, ...(withPicture ? { picture } : {}) },
    '*',
  );
}

globalThis.ghostexCatchUpPicture = (data) => {
  picture = data;
  postGlass(true);
};

function tellLoaded() {
  tellOwner(JSON.stringify({ type: 'ghostexCatchUpPageLoaded' }));
}

function frameLoaded(event) {
  // The empty page a new frame starts with says it has loaded too.
  const loaded = frame;
  if (event.target !== loaded || !loaded.dataset.url) return;
  const page = pageOf(loaded.dataset.url);
  loadedUrl = page;
  postGlass(true);
  // One turn for the page to take its background before it is seen.
  setTimeout(() => {
    if (loaded !== frame || loadedUrl !== page) return;
    loaded.style.visibility = '';
    tellLoaded();
  }, 60);
}

// A card came for the page at `url`: one that already shows in the frame does not load again.
globalThis.ghostexCatchUpPageAsked = (url, owner = 'chat') => {
  if (frame && frameOwner === owner && loadedUrl === pageOf(url)) setTimeout(tellLoaded, 0);
};

globalThis.ghostexCatchUpPage = (request, owner = 'chat') => {
  if (!request) {
    if (frameOwner === owner) retireActiveFrame();
    return;
  }
  const page = pageOf(request.url);
  const other = frameOwner !== owner;
  if (frame && (other || (pageOf(frame.dataset.url) !== page && (inFlightPageId || failedPageId)))) {
    retireActiveFrame();
  }
  frameOwner = owner;
  if (!frame || pageOf(frame.dataset.url) !== page) {
    for (const [pageId, entry] of retiring) {
      if (!entry.failed || pageOf(entry.frame.dataset.url) !== page) continue;
      if (frame) frame.remove();
      frame = entry.frame;
      retiring.delete(pageId);
      failedPageId = pageId;
      frame.style.cssText = FRAME_STYLE;
      loadedUrl = page;
      // The theme may have changed while it was away.
      postGlass(true);
      setTimeout(tellLoaded, 0);
      break;
    }
  }
  if (!frame) {
    frame = document.createElement('iframe');
    frame.title = 'Live page';
    frame.style.cssText = FRAME_STYLE;
    frame.addEventListener('load', frameLoaded);
    document.body.appendChild(frame);
  }
  if (pageOf(frame.dataset.url) !== page) {
    frame.dataset.url = request.url;
    loadedUrl = null;
    frame.style.visibility = 'hidden';
    frame.src = request.url;
  }
  const origin = canvasOrigin();
  frame.style.left = `${origin.left + request.x}px`;
  frame.style.top = `${origin.top + request.y}px`;
  frame.style.width = `${Math.max(0, request.w)}px`;
  frame.style.height = `${Math.max(0, request.h)}px`;
  backdrop = request.backdrop ?? null;
  postGlass(false);
  // Cut to the card while it grows, and to its round lower corners.
  const [top, right, bottom, left] = request.clip ?? [0, 0, 0, 0];
  frame.style.opacity = String(request.shown ?? 1);
  frame.style.clipPath = clipAround(request.holes ?? [], [
    left,
    top,
    Math.max(left, request.w - right),
    Math.max(top, request.h - bottom),
  ]);
};
