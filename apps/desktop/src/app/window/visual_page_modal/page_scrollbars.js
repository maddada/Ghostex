// The floating page window's scrollbars on every desktop (page.rs adds this script to every
// document the window loads, CDXC:SessionChat 2026-12-08 there). Only the chat transcript's
// hairline thumb (native_modal_kit/app_scrollbar.rs), never a track, rail or arrow buttons: 3px at
// rest, 8px while the pointer is on its 12px strip or drags it, 2px from the edge, white at 40%
// (60% near) on a dark page and black at 32% (50%) on a light one, at least 32px long.
//
// The page's own scroller (the window, or `<body>` when `<html>` clips and body scrolls) gets a
// thumb drawn over the page that shows like the chat's: it fades in (300ms) when the reader
// scrolls, stays while the pointer is on its strip or drags it, and fades out (500ms) 2s after the
// scrolling stops; `ALWAYS` (the app's Scrollbars setting, filled in by page.rs) keeps it up. A
// scroll the reader did not make (the page restoring its place, a script) does not bring it up,
// as in the chat. A scrollbar that takes room would leave a strip of the page's background colour
// beside the window's glass picture (the kit paints the picture with `background-attachment:
// fixed`, which stops short of the scrollbar), so the real one is zero wide; Chromium takes the
// window's scrollbar style from `<body>` whenever body has one, so body's must match the root's.
// Boxes inside the page that scroll get the same hairline from `::-webkit-scrollbar` rules,
// always shown: Chromium does not repaint a box's scrollbar when only the box's hover changes, so
// a thumb shown on `:hover` stayed hidden.
//
// A page that styles its own scrollbars keeps them: the rules sit in a cascade layer, which any
// rule the page writes wins over, `scrollbar-width` or `scrollbar-color` on an element turns the
// `::-webkit-scrollbar` rules off for it, and the drawn thumb stays away while the page's own
// scrollbar takes room or the page sets either property on `<html>`.
(() => {
  if (window.top !== window || window.__ghostexPageScrollbars) return;
  Object.defineProperty(window, '__ghostexPageScrollbars', { value: true });

  /** The app's Scrollbars setting says always shown (page.rs replaces the value). */
  const ALWAYS = /*GX_SCROLLBARS_ALWAYS*/ false;
  /** app_scrollbar_colors: at rest and near, dark and light. */
  const DARK = 'rgba(255, 255, 255, 0.40)';
  const DARK_NEAR = 'rgba(255, 255, 255, 0.60)';
  const LIGHT = 'rgba(0, 0, 0, 0.32)';
  const LIGHT_NEAR = 'rgba(0, 0, 0, 0.50)';
  /** The strip, the thumb at rest and near, its gap from the edge and its shortest length. */
  const STRIP = 12;
  const REST = 3;
  const NEAR = 8;
  const GAP = 2;
  const MIN_LENGTH = 32;
  /** gpui-component's scrollbar motion: fade in, hold after scrolling, fade out, widen. */
  const ENTER_MS = 300;
  const IDLE_MS = 2000;
  const EXIT_MS = 500;
  const EXPAND_MS = 300;
  /** A scroll this soon after the reader's wheel, keys, touch or press counts as theirs. */
  const INPUT_MS = 800;

  const RULES = `@layer gx-page-scrollbars {
    :root { --gx-page-scrollbar-thumb: ${DARK}; --gx-page-scrollbar-thumb-near: ${DARK_NEAR}; }
    :root[data-gx-theme='light'] { --gx-page-scrollbar-thumb: ${LIGHT}; --gx-page-scrollbar-thumb-near: ${LIGHT_NEAR}; }
    @media (prefers-color-scheme: light) { :root:not([data-gx-theme]) { --gx-page-scrollbar-thumb: ${LIGHT}; --gx-page-scrollbar-thumb-near: ${LIGHT_NEAR}; } }
    :not(body)::-webkit-scrollbar { width: ${STRIP}px; height: ${STRIP}px; background: transparent; }
    :root::-webkit-scrollbar, body::-webkit-scrollbar { width: 0; height: 0; }
    :not(body)::-webkit-scrollbar-track, :not(body)::-webkit-scrollbar-track-piece, :not(body)::-webkit-scrollbar-corner { background: transparent; border: 0; box-shadow: none; }
    :not(body)::-webkit-scrollbar-button { display: none; width: 0; height: 0; }
    :not(body)::-webkit-scrollbar-thumb { min-width: ${MIN_LENGTH}px; min-height: ${MIN_LENGTH}px; border: 0 solid transparent; border-radius: 999px; background: var(--gx-page-scrollbar-thumb) padding-box; }
    :not(body)::-webkit-scrollbar-thumb:vertical { border-width: ${GAP}px ${GAP}px ${GAP}px ${STRIP - GAP - REST}px; }
    :not(body)::-webkit-scrollbar-thumb:horizontal { border-width: ${STRIP - GAP - REST}px ${GAP}px ${GAP}px ${GAP}px; }
    :not(body)::-webkit-scrollbar-thumb:vertical:hover, :not(body)::-webkit-scrollbar-thumb:vertical:active { border-left-width: ${STRIP - GAP - NEAR}px; background-color: var(--gx-page-scrollbar-thumb-near); }
    :not(body)::-webkit-scrollbar-thumb:horizontal:hover, :not(body)::-webkit-scrollbar-thumb:horizontal:active { border-top-width: ${STRIP - GAP - NEAR}px; background-color: var(--gx-page-scrollbar-thumb-near); }
  }`;
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(RULES);
    // An adopted sheet needs no `<head>`, which does not exist yet when this runs.
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  } catch (_) {
    return;
  }

  const STYLE = `
    :host { all: initial; position: fixed; inset: 0; z-index: 2147483646; pointer-events: none;
      --thumb: ${DARK}; --thumb-near: ${DARK_NEAR}; }
    :host(.light) { --thumb: ${LIGHT}; --thumb-near: ${LIGHT_NEAR}; }
    .strip { position: absolute; box-sizing: border-box; opacity: 0;
      transition: opacity ${EXIT_MS}ms ease-in; touch-action: none; }
    .strip.shown { opacity: 1; pointer-events: auto; transition: opacity ${ENTER_MS}ms ease-out; }
    .thumb { position: absolute; border-radius: 999px; background: var(--thumb);
      transition: width ${EXPAND_MS}ms ease-out, height ${EXPAND_MS}ms ease-out, background-color ${EXPAND_MS}ms ease-out; }
    .strip.near .thumb { background: var(--thumb-near); }
    .y { width: ${STRIP}px; }
    .y .thumb { right: ${GAP}px; width: ${REST}px; }
    .y.near .thumb { width: ${NEAR}px; }
    .x { height: ${STRIP}px; }
    .x .thumb { bottom: ${GAP}px; height: ${REST}px; }
    .x.near .thumb { height: ${NEAR}px; }
  `;

  const start = () => {
    const html = document.documentElement;
    const host = document.createElement('div');
    host.setAttribute('data-gx-page-scrollbar', '');
    const root = host.attachShadow({ mode: 'open' });
    root.innerHTML = `<style>${STYLE}</style>`;
    let dragging = null;
    let pointer = null;
    let scrolledAt = -Infinity;
    let inputAt = -Infinity;
    let idleTimer = 0;

    const axis = (vertical) => {
      const strip = document.createElement('div');
      strip.className = 'strip ' + (vertical ? 'y' : 'x');
      const thumb = document.createElement('div');
      thumb.className = 'thumb';
      strip.append(thumb);
      root.append(strip);
      // The page's size and how far it scrolls on this axis; the strip runs along the part of the
      // scroller's box that is on screen.
      const measure = (f) => {
        const view = vertical ? f.viewHeight : f.viewWidth;
        const total = vertical ? f.el.scrollHeight : f.el.scrollWidth;
        const track = (vertical ? f.height : f.width) - 2 * GAP;
        const length = Math.min(track, Math.max(MIN_LENGTH, Math.round((track * view) / Math.max(total, 1))));
        return { view, total, track, length, range: Math.max(total - view, 0) };
      };
      // Whether the pointer is on this axis's strip of the scroller's box.
      const onStrip = (f) => {
        if (!pointer) return false;
        if (vertical) {
          return pointer.x >= f.left + f.width - STRIP && pointer.x <= f.left + f.width && pointer.y >= f.top && pointer.y <= f.top + f.height;
        }
        return pointer.y >= f.top + f.height - STRIP && pointer.y <= f.top + f.height && pointer.x >= f.left && pointer.x <= f.left + f.width;
      };
      const place = (now) => {
        const f = scrollerBox(vertical);
        const m = measure(f);
        if (m.range <= 1 || !allowed(vertical, f)) {
          strip.classList.remove('shown', 'near');
          return false;
        }
        const position = vertical ? f.el.scrollTop : f.el.scrollLeft;
        const offset = GAP + Math.round(((m.track - m.length) * Math.min(position, m.range)) / m.range);
        if (vertical) {
          strip.style.left = f.left + f.width - STRIP + 'px';
          strip.style.top = f.top + 'px';
          strip.style.height = f.height + 'px';
          thumb.style.top = offset + 'px';
          thumb.style.height = m.length + 'px';
        } else {
          strip.style.top = f.top + f.height - STRIP + 'px';
          strip.style.left = f.left + 'px';
          strip.style.width = f.width + 'px';
          thumb.style.left = offset + 'px';
          thumb.style.width = m.length + 'px';
        }
        const near = onStrip(f) || dragging === strip;
        const shown = ALWAYS || near || now - scrolledAt < IDLE_MS;
        strip.classList.toggle('near', near && shown);
        strip.classList.toggle('shown', shown);
        return shown && !ALWAYS && !near;
      };
      // Pressing the thumb drags it; pressing the strip beside it moves the thumb there first.
      strip.addEventListener('pointerdown', (event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        strip.setPointerCapture(event.pointerId);
        const f = scrollerBox(vertical);
        const m = measure(f);
        const ratio = m.range / Math.max(m.track - m.length, 1);
        const box = thumb.getBoundingClientRect();
        const at = vertical ? event.clientY : event.clientX;
        const thumbStart = vertical ? box.top : box.left;
        if (at < thumbStart || at > thumbStart + m.length) {
          const to = (at - (vertical ? f.top : f.left) - GAP - m.length / 2) * ratio;
          f.el.scrollTo(vertical ? { top: to, behavior: 'instant' } : { left: to, behavior: 'instant' });
        }
        dragging = strip;
        strip.drag = { id: event.pointerId, el: f.el, from: at, at: vertical ? f.el.scrollTop : f.el.scrollLeft, ratio };
        refresh();
      });
      strip.addEventListener('pointermove', (event) => {
        const drag = strip.drag;
        if (!drag || drag.id !== event.pointerId) return;
        const moved = (vertical ? event.clientY : event.clientX) - drag.from;
        const to = drag.at + moved * drag.ratio;
        drag.el.scrollTo(vertical ? { top: to, behavior: 'instant' } : { left: to, behavior: 'instant' });
      });
      const release = (event) => {
        if (!strip.drag || strip.drag.id !== event.pointerId) return;
        strip.drag = null;
        dragging = null;
        scrolledAt = performance.now();
        refresh();
      };
      strip.addEventListener('pointerup', release);
      strip.addEventListener('pointercancel', release);
      return place;
    };

    // What scrolls the page on this axis: `<body>` when `<html>` clips and body scrolls itself
    // (html{overflow:hidden} with body{overflow:auto}), otherwise the window.
    const scrollerBox = (vertical) => {
      const body = document.body;
      const key = vertical ? 'overflowY' : 'overflowX';
      if (body && document.scrollingElement !== body && getComputedStyle(html)[key] !== 'visible') {
        const used = getComputedStyle(body)[key];
        const range = vertical ? body.scrollHeight - body.clientHeight : body.scrollWidth - body.clientWidth;
        if ((used === 'auto' || used === 'scroll') && range > 1) {
          // `<html>` clips body, so only the part of body inside the window is on screen.
          const box = body.getBoundingClientRect();
          const x = box.left + body.clientLeft;
          const y = box.top + body.clientTop;
          const left = Math.max(x, 0);
          const top = Math.max(y, 0);
          const right = Math.min(x + body.clientWidth, innerWidth);
          const bottom = Math.min(y + body.clientHeight, innerHeight);
          return { el: body, body: true, left, top, width: right - left, height: bottom - top, viewWidth: body.clientWidth, viewHeight: body.clientHeight };
        }
      }
      const width = html.clientWidth;
      const height = html.clientHeight;
      return { el: document.scrollingElement || html, body: false, left: 0, top: 0, width, height, viewWidth: width, viewHeight: height };
    };

    // The page draws its own scrollbar: it set the standard properties, or a scrollbar of its own
    // takes room beside the page.
    const allowed = (vertical, f) => {
      if (f.body) {
        const body = document.body;
        const style = getComputedStyle(body);
        if (style.scrollbarWidth !== 'auto' || style.scrollbarColor !== 'auto') return false;
        const room = vertical
          ? body.offsetWidth - body.clientWidth - parseFloat(style.borderLeftWidth) - parseFloat(style.borderRightWidth)
          : body.offsetHeight - body.clientHeight - parseFloat(style.borderTopWidth) - parseFloat(style.borderBottomWidth);
        return room < 1;
      }
      const style = getComputedStyle(html);
      if (style.scrollbarWidth !== 'auto' || style.scrollbarColor !== 'auto') return false;
      const room = vertical ? innerWidth - html.clientWidth : innerHeight - html.clientHeight;
      if (room > 0) return false;
      const body = document.body;
      const own = vertical ? style.overflowY : style.overflowX;
      const used = own === 'visible' && body ? getComputedStyle(body)[vertical ? 'overflowY' : 'overflowX'] : own;
      return used !== 'hidden' && used !== 'clip';
    };

    const places = [axis(true), axis(false)];
    let frame = 0;
    const refresh = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        const theme = html.getAttribute('data-gx-theme');
        const light = theme ? theme === 'light' : matchMedia('(prefers-color-scheme: light)').matches;
        host.classList.toggle('light', light);
        if (!host.isConnected) html.append(host);
        const now = performance.now();
        // A bar shown only because of a scroll hides once the hold runs out.
        const holding = places.map((place) => place(now)).some(Boolean);
        clearTimeout(idleTimer);
        if (holding) idleTimer = setTimeout(refresh, Math.max(IDLE_MS - (now - scrolledAt), 0) + 16);
      });
    };

    const noteInput = () => {
      inputAt = performance.now();
    };
    addEventListener('wheel', noteInput, { capture: true, passive: true });
    addEventListener('touchmove', noteInput, { capture: true, passive: true });
    addEventListener('keydown', noteInput, true);
    addEventListener('pointerdown', noteInput, true);
    // Capture: a scrolling `<body>` fires its scroll events on body, which do not bubble.
    addEventListener('scroll', () => {
      const now = performance.now();
      if (dragging || now - inputAt < INPUT_MS) scrolledAt = now;
      refresh();
    }, { capture: true, passive: true });
    addEventListener('resize', refresh);
    document.addEventListener('pointermove', (event) => {
      pointer = { x: event.clientX, y: event.clientY };
      refresh();
    }, { capture: true, passive: true });
    document.addEventListener('mouseout', (event) => {
      if (!event.relatedTarget && pointer && !dragging) {
        pointer = null;
        refresh();
      }
    }, true);
    const sizes = new ResizeObserver(refresh);
    sizes.observe(html);
    // A `<body>` that scrolls keeps its size while its content grows, so its children are watched too.
    const watchBody = () => {
      const body = document.body;
      if (!body) return;
      sizes.observe(body);
      for (const child of body.children) sizes.observe(child);
    };
    watchBody();
    new MutationObserver(refresh).observe(html, { attributes: true, attributeFilter: ['data-gx-theme', 'class', 'style'] });
    if (document.body) {
      new MutationObserver(() => {
        watchBody();
        refresh();
      }).observe(document.body, { childList: true, attributes: true, attributeFilter: ['class', 'style'] });
    }
    html.append(host);
    refresh();
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
  else start();
})();
