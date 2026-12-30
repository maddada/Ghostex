/*
 * Find in a Live page: looks for words in the page, marks every place that has them and scrolls the current one into view. page_find_bar.rs runs it and shows the bar.
 *
 * It only reads the page. The marks are the browser's own highlights, never elements around the words: the page saves the reader's answers from what is in it.
 *
 * SEE-ALSO: the phone app's copy, apps/mobile/app/src/chat/native/cards/pageFindScript.ts. Change both together.
 */
(() => {
  if (window.top !== window || window.__gxFind) return;
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'TEXTAREA', 'INPUT', 'SELECT', 'IFRAME', 'OBJECT', 'AUDIO', 'VIDEO', 'CANVAS']);
  // The page's own row of buttons and what opens from it, none of its words (as kit/print.css leaves them out).
  const ROW = '.gx-send,.gx-float,.gx-bar-panels,.gx-bar-line,.gx-window-keys,.gx-change-drawer,.gx-notes-drawer';
  // What a page changes to show a part or hide it.
  const SHOWS = ['hidden', 'class', 'style', 'open'];
  const ALL = 'gx-find', HERE = 'gx-find-here';
  const drawn = !!(window.CSS && CSS.highlights && window.Highlight && document.adoptedStyleSheets);
  // An iPhone draws no highlight in a button, such as a question's choice: those get the layer's box.
  const iphone = !!(window.CSS && CSS.supports && CSS.supports('-webkit-touch-callout', 'none'));
  const boxed = (hit) => !drawn || (iphone && !!hit.startContainer.parentElement?.closest('button'));
  let covers = false;
  let query = '', needle = '', hits = [], here = -1, open = false, stale = false, timer = 0, tall = 0, sheet = null, layer = null, frame = 0, waiting = null;

  // The part of the page that shows, as places in the page are measured. An iPhone's keyboard covers the page without
  // making the window smaller, and there places count from the top of what shows, whatever its offset says.
  const seen = () => {
    const v = window.visualViewport, wide = document.documentElement.clientWidth;
    if (!v) return { top: 0, left: 0, bottom: innerHeight, right: wide };
    const top = Math.abs(v.pageTop - scrollY - v.offsetTop) < 1 ? v.offsetTop : 0;
    const left = Math.abs(v.pageLeft - scrollX - v.offsetLeft) < 1 ? v.offsetLeft : 0;
    return { top, left, bottom: top + v.height, right: left + Math.min(v.width, wide) };
  };
  // Its height as if the page were not zoomed: a pinch is no keyboard.
  const tallness = () => (window.visualViewport ? visualViewport.height * visualViewport.scale : innerHeight);

  // As it is compared: no capitals, no accents, straight quotes, a Greek word's last sigma as any other.
  const folded = (ch) => {
    if (ch < '\u0080') return ch.toLowerCase();
    if (ch === '\u00ad' || ch === '\u200b' || ch === '\u2060') return '';
    if (ch === '\u2018' || ch === '\u2019') return "'";
    if (ch === '\u201c' || ch === '\u201d') return '"';
    if (ch === '\u2011') return '-';
    return ch.normalize('NFD').replace(/[\u0300-\u036f\u064b-\u0652]/g, '').normalize('NFC').toLowerCase().replace('\u03c2', '\u03c3');
  };
  // What the page hides behind a tab, Show more or a card's line, which a press brings back (visual_pages/kit.rs, kit/send_one.js).
  const foldedAway = (el) =>
    el.matches('gx-tabs>[data-tab],.gx-folded') || !!(el.parentElement && el.parentElement.closest('.gx-one-folded'));

  // The page's words in one string, a line for each block, and where each character of it stands.
  const read = () => {
    const parts = [], nodes = [], places = [];
    let last = '\n';
    const put = (unit, node, place) => { parts.push(unit); nodes.push(node); places.push(place); last = unit; };
    const line = () => { if (last !== '\n') put('\n', null, 0); };
    const words = (node) => {
      let place = 0;
      for (const ch of node.data) {
        if (/\s/.test(ch)) { if (last !== ' ' && last !== '\n') put(' ', node, place); }
        else for (const unit of folded(ch).split('')) put(unit, node, place);
        place += ch.length;
      }
    };
    const visit = (el) => {
      if (SKIP.has(el.nodeName.toUpperCase()) || el.matches(ROW)) return;
      const look = getComputedStyle(el);
      if (look.display === 'none' && !foldedAway(el)) return;
      // Words for screen readers only.
      if (look.position === 'absolute' && look.overflow === 'hidden' && el.offsetWidth <= 1) return;
      const block = look.display !== 'inline' && look.display !== 'contents';
      if (block || el.nodeName === 'BR') line();
      for (const child of (el.shadowRoot || el).childNodes) {
        if (child.nodeType === 1) visit(child);
        else if (child.nodeType === 3 && look.visibility === 'visible') words(child);
      }
      if (block) line();
    };
    if (document.body) visit(document.body);
    return { text: parts.join(''), nodes, places };
  };

  const search = () => {
    stale = false;
    hits = [];
    if (!needle) return;
    const { text, nodes, places } = read();
    for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
      const end = at + needle.length - 1;
      const range = document.createRange();
      range.setStart(nodes[at], places[at]);
      range.setEnd(nodes[end], places[end] + (nodes[end].data.codePointAt(places[end]) > 0xffff ? 2 : 1));
      hits.push(range);
    }
  };

  const paint = () => {
    covers = hits.some(boxed);
    if (covers) cover();
    else if (layer) layer.host.remove();
    if (!drawn) return;
    if (!sheet) {
      sheet = new CSSStyleSheet();
      // Never on paper: Export as PDF prints the page while the bar is open.
      sheet.replaceSync('@media screen{::highlight(' + ALL + '){background-color:#ffe169;color:#1a1a1a}::highlight(' + HERE + '){background-color:#ff9632;color:#000}}');
    }
    if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    const all = new Highlight();
    hits.forEach((hit, index) => { if (index !== here) all.add(hit); });
    CSS.highlights.set(ALL, all);
    CSS.highlights.set(HERE, here < 0 ? new Highlight() : new Highlight(hits[here]));
  };
  // The layer, for a web view without highlights: a see-through box over each match on the screen.
  const cover = () => {
    if (!layer) {
      const host = document.createElement('div');
      host.setAttribute('aria-hidden', 'true');
      // It hangs on the page, not on the window: an iPhone moves the window a moment after a scroll, unannounced.
      host.style.cssText = 'position:absolute;left:0;top:0;width:0;height:0;pointer-events:none;z-index:2147483647';
      const paper = document.createElement('style');
      paper.textContent = '@media print{i{display:none}}';
      layer = { host, paper, root: host.attachShadow({ mode: 'closed' }) };
    }
    if (!layer.host.isConnected) document.documentElement.appendChild(layer.host);
    const boxes = [], low = Math.max(innerHeight, seen().bottom), wide = document.documentElement.clientWidth;
    const from = layer.host.getBoundingClientRect();
    hits.forEach((hit, index) => {
      if (!boxed(hit)) return;
      for (const r of hit.getClientRects()) {
        // Only its part inside the page and the screen, or the page would grow.
        const left = Math.max(r.left, 0), right = Math.min(r.right, wide), bottom = Math.min(r.bottom, low);
        if (r.bottom < 0 || bottom <= r.top || right <= left) continue;
        const box = document.createElement('i');
        box.style.cssText = 'position:absolute;border-radius:2px;left:' + (left - from.left) + 'px;top:' + (r.top - from.top) + 'px;width:' + (right - left) + 'px;height:' + (bottom - r.top) + 'px;background:' + (index === here ? 'rgba(255,130,20,.6)' : 'rgba(255,214,0,.38)');
        boxes.push(box);
      }
    });
    layer.root.replaceChildren(layer.paper, ...boxes);
  };
  const moved = () => {
    if (!covers || !open || frame) return;
    frame = requestAnimationFrame(() => { frame = 0; if (open && covers) cover(); });
  };

  const parentOf = (el) => el.parentElement || (el.getRootNode().host || null);
  const unfold = (hit) => {
    const from = hit.startContainer.parentElement;
    for (let el = from; el; el = parentOf(el)) {
      if (el.nodeName === 'DETAILS' && !el.open) {
        const summary = el.querySelector(':scope>summary');
        if (!summary || !summary.contains(from)) el.open = true;
      } else if (el.getAttribute('hidden') === 'until-found') {
        el.dispatchEvent(new Event('beforematch', { bubbles: true }));
        el.removeAttribute('hidden');
      } else if (el.hidden && el.matches('gx-tabs>[data-tab]')) {
        const panes = Array.from(el.parentElement.children).filter((pane) => pane.hasAttribute('data-tab'));
        const tab = el.parentElement.querySelectorAll(':scope>.gx-seg>button')[panes.indexOf(el)];
        if (tab) tab.click();
      } else if (el.classList.contains('gx-folded')) {
        const more = el.parentElement.querySelector(':scope>.gx-more');
        if (more) more.click();
      } else if (el.classList.contains('gx-one-folded') && !from.closest('.gx-one-line')) {
        const show = el.querySelector(':scope>.gx-one-line>.gx-one-what');
        if (show) show.click();
      }
    }
  };
  const boxOf = (hit) => hit.getClientRects()[0] || hit.getBoundingClientRect();
  // Scrolls each scroller around the match, and the page last, only as far as it is out of view there.
  const bring = (hit) => {
    const root = document.scrollingElement || document.documentElement;
    // The page's own bar floats at the bottom.
    const bar = parseFloat(getComputedStyle(root).getPropertyValue('--gx-bar-bottom')) || 0;
    const settle = (scroller, view, above, below) => {
      const r = boxOf(hit);
      const out = r.top < view.top + above || r.bottom > view.bottom - below;
      // In a very low part the match stands at its top, never cut off there.
      const top = out ? Math.min((r.top + r.bottom - view.top - view.bottom) / 2, r.top - view.top - 8) : 0;
      const left = r.left < view.left + 8 || r.right > view.right - 8 ? (r.left + r.right - view.left - view.right) / 2 : 0;
      if (top || left) scroller.scrollTo({ top: scroller.scrollTop + top, left: scroller.scrollLeft + left, behavior: 'instant' });
    };
    // Of a scroller only what shows counts: its lower part can be behind the keyboard. True where a fixed part ends it.
    const inner = () => {
      for (let el = hit.startContainer.parentElement; el && el !== root && el !== document.body; el = parentOf(el)) {
        const look = getComputedStyle(el);
        const scrolls = /auto|scroll/.test(look.overflowX + look.overflowY) && (el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1);
        if (scrolls) {
          const box = el.getBoundingClientRect(), view = seen();
          const top = Math.max(box.top, view.top), bottom = Math.min(box.bottom, view.bottom - bar);
          settle(el, bottom - top > 40 ? { top, bottom, left: box.left, right: box.right } : box, 4, 4);
        }
        if (look.position === 'fixed') return true;
      }
      return false;
    };
    if (inner()) return;
    const view = seen(), high = view.bottom - view.top;
    // Where little shows, a phone with its keyboard up, the box for changes can cover the lower half.
    const under = Math.max(high * 0.3, bar + 8, Math.min(high * 0.5, 170));
    settle(root, { ...view, bottom: view.bottom - under }, high * 0.12, 0);
    inner();
  };
  const show = (index) => {
    here = index;
    if (here >= 0) {
      unfold(hits[here]);
      // Opening a part can draw it anew, and the match with it.
      if (!hits[here].getClientRects().length) {
        search();
        here = Math.min(here, hits.length - 1);
      }
      if (here >= 0) bring(hits[here]);
    }
    paint();
  };
  // The first match from the current one on, else from the top of the screen on.
  const nearest = (from) => {
    const index = from && from.startContainer.isConnected
      ? hits.findIndex((hit) => hit.startContainer.getRootNode() === from.startContainer.getRootNode() && hit.compareBoundaryPoints(Range.START_TO_START, from) >= 0)
      : hits.findIndex((hit) => { const r = hit.getClientRects()[0]; return !!r && r.bottom > 0; });
    return hits.length ? Math.max(0, index) : -1;
  };

  const count = () => JSON.stringify([query, hits.length, here + 1]);
  // Answers `changed`, once the count is another than the one the bar shows.
  const tell = () => {
    if (!waiting || waiting.known === count()) return;
    waiting.answer(count());
    waiting = null;
  };

  // The page changed under the bar: the same words again, without moving the reader.
  const again = () => {
    timer = 0;
    if (!open || !needle || !stale) return;
    const from = here < 0 ? null : hits[here];
    const at = here;
    search();
    here = !hits.length ? -1 : from && from.startContainer.isConnected ? nearest(from) : Math.max(0, Math.min(at, hits.length - 1));
    paint();
    tell();
  };
  const changes = new MutationObserver(() => {
    stale = true;
    if (!timer) timer = setTimeout(again, 500);
  });
  // The keyboard came up: the match stays above it.
  const resized = () => {
    const now = tallness(), smaller = now < tall;
    // Less than any keyboard: rounding.
    if (Math.abs(now - tall) < 20) return moved();
    tall = now;
    if (smaller && here >= 0) bring(hits[here]);
    moved();
  };

  window.__gxFind = {
    /** The words it looks for, how many places have them and which one is current. */
    found() {
      if (stale) again();
      return count();
    },
    /** The next count other than `known`; nothing once the bar asks again, finds or closes. */
    changed(known) {
      if (waiting) waiting.answer('');
      return new Promise((answer) => { waiting = { known, answer }; tell(); });
    },
    look(words) {
      const wanted = words.trim().split(/\s+/).join(' ');
      if (!open) {
        open = true;
        tall = tallness();
        changes.observe(document.documentElement, { childList: true, characterData: true, subtree: true, attributeFilter: SHOWS });
        addEventListener('resize', resized);
        if (window.visualViewport) visualViewport.addEventListener('resize', resized);
        document.addEventListener('scroll', moved, { capture: true, passive: true });
        // A press on a tab changes what shows without a scroll.
        document.addEventListener('click', moved);
        if (window.visualViewport) visualViewport.addEventListener('scroll', moved);
      }
      const from = here < 0 ? null : hits[here];
      query = words;
      needle = Array.from(wanted, folded).join('');
      search();
      show(nearest(from));
    },
    step(by) {
      if (!open || !needle) return;
      if (stale) again();
      if (hits.length) show((here + by + hits.length) % hits.length);
    },
    close() {
      if (waiting) waiting.answer('');
      waiting = null;
      open = false;
      clearTimeout(timer);
      timer = 0;
      changes.disconnect();
      removeEventListener('resize', resized);
      if (window.visualViewport) {
        visualViewport.removeEventListener('resize', resized);
        visualViewport.removeEventListener('scroll', moved);
      }
      document.removeEventListener('scroll', moved, { capture: true });
      document.removeEventListener('click', moved);
      query = needle = '';
      hits = [];
      here = -1;
      if (layer) layer.host.remove();
      if (!drawn) return;
      CSS.highlights.delete(ALL);
      CSS.highlights.delete(HERE);
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((one) => one !== sheet);
    },
  };
})();
