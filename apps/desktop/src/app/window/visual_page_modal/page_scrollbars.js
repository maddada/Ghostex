// The floating page window's scrollbars on Windows and Linux (page.rs adds this script to every
// document the window loads, CDXC:SessionChat 2026-12-05 there). Only a rounded thumb in the app's
// scrollbar colour (packages/components/ui/scrollbar-theme.css), with no track and no arrow buttons,
// 6px wide in a 12px grab column and 8px under the pointer.
//
// The page's own scroller gets a thumb drawn over the page, shown while the pointer is over the
// page, because a scrollbar that takes room leaves a strip of the page's background colour beside
// the window's glass picture (the kit paints the picture with `background-attachment: fixed`,
// which stops short of the scrollbar). Boxes inside the page that scroll get the same thumb from
// `::-webkit-scrollbar` rules, always shown: Chromium does not repaint a box's scrollbar when only
// the box's hover changes, so a thumb shown on `:hover` stayed hidden. `<body>` gets no rules:
// Chromium takes the window's scrollbar style from `<body>` whenever body has one.
//
// A page that styles its own scrollbars keeps them: the rules sit in a cascade layer, which any
// rule the page writes wins over, `scrollbar-width` or `scrollbar-color` on an element turns the
// `::-webkit-scrollbar` rules off for it, and the drawn thumb stays away while the page's own
// scrollbar takes room or the page sets either property on `<html>`.
(() => {
  if (window.top !== window || window.__ghostexPageScrollbars) return;
  Object.defineProperty(window, '__ghostexPageScrollbars', { value: true });

  /** The colours of scrollbar-theme.css, dark and light. */
  const DARK = '#424346';
  const LIGHT = '#bcbcbd';
  /** The grab column, the thumb's width in it, under the pointer, and its shortest length. */
  const COLUMN = 12;
  const THUMB = 6;
  const THUMB_HOVER = 8;
  const MIN_LENGTH = 32;
  /** Room left at both ends of the column. */
  const END_GAP = 2;

  const RULES = `@layer gx-page-scrollbars {
    :root { --gx-page-scrollbar-thumb: ${DARK}; }
    :root[data-gx-theme='light'] { --gx-page-scrollbar-thumb: ${LIGHT}; }
    @media (prefers-color-scheme: light) { :root:not([data-gx-theme]) { --gx-page-scrollbar-thumb: ${LIGHT}; } }
    :not(body)::-webkit-scrollbar { width: ${COLUMN}px; height: ${COLUMN}px; background: transparent; }
    :root::-webkit-scrollbar { width: 0; height: 0; }
    :not(body)::-webkit-scrollbar-track, :not(body)::-webkit-scrollbar-track-piece, :not(body)::-webkit-scrollbar-corner { background: transparent; }
    :not(body)::-webkit-scrollbar-button { display: none; width: 0; height: 0; }
    :not(body)::-webkit-scrollbar-thumb { min-width: ${MIN_LENGTH}px; min-height: ${MIN_LENGTH}px; border: ${(COLUMN - THUMB) / 2}px solid transparent; border-radius: 999px; background: var(--gx-page-scrollbar-thumb) padding-box; }
    :not(body)::-webkit-scrollbar-thumb:hover, :not(body)::-webkit-scrollbar-thumb:active { border-width: ${(COLUMN - THUMB_HOVER) / 2}px; }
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
      --thumb: ${DARK}; }
    :host(.light) { --thumb: ${LIGHT}; }
    .thumb { position: absolute; box-sizing: border-box; opacity: 0; transition: opacity 150ms;
      touch-action: none; }
    .thumb.shown { opacity: 1; pointer-events: auto; }
    .thumb::before { content: ''; position: absolute; border-radius: 999px; background: var(--thumb); }
    .y { right: 0; width: ${COLUMN}px; }
    .y::before { top: 0; bottom: 0; right: ${(COLUMN - THUMB) / 2}px; width: ${THUMB}px; }
    .y:hover::before, .y.dragging::before { right: ${(COLUMN - THUMB_HOVER) / 2}px; width: ${THUMB_HOVER}px; }
    .x { bottom: 0; height: ${COLUMN}px; }
    .x::before { left: 0; right: 0; bottom: ${(COLUMN - THUMB) / 2}px; height: ${THUMB}px; }
    .x:hover::before, .x.dragging::before { bottom: ${(COLUMN - THUMB_HOVER) / 2}px; height: ${THUMB_HOVER}px; }
  `;

  const start = () => {
    const html = document.documentElement;
    const host = document.createElement('div');
    host.setAttribute('data-gx-page-scrollbar', '');
    const root = host.attachShadow({ mode: 'open' });
    root.innerHTML = `<style>${STYLE}</style>`;
    let inside = false;
    let dragging = null;

    const axis = (vertical) => {
      const thumb = document.createElement('div');
      thumb.className = 'thumb ' + (vertical ? 'y' : 'x');
      root.append(thumb);
      const scroller = () => document.scrollingElement || html;
      // The page's size and how far it scrolls on this axis.
      const measure = () => {
        const s = scroller();
        const view = vertical ? html.clientHeight : html.clientWidth;
        const total = vertical ? s.scrollHeight : s.scrollWidth;
        const track = view - 2 * END_GAP;
        const length = Math.max(MIN_LENGTH, Math.round((track * view) / Math.max(total, 1)));
        return { view, total, track, length, range: Math.max(total - view, 0) };
      };
      const place = () => {
        const m = measure();
        if (m.range <= 1 || !allowed(vertical)) {
          thumb.classList.remove('shown');
          return;
        }
        const position = vertical ? scroller().scrollTop : scroller().scrollLeft;
        const offset = END_GAP + Math.round(((m.track - m.length) * Math.min(position, m.range)) / m.range);
        if (vertical) {
          thumb.style.top = offset + 'px';
          thumb.style.height = m.length + 'px';
        } else {
          thumb.style.left = offset + 'px';
          thumb.style.width = m.length + 'px';
        }
        thumb.classList.toggle('shown', inside || dragging === thumb);
      };
      thumb.addEventListener('pointerdown', (event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        thumb.setPointerCapture(event.pointerId);
        const m = measure();
        const s = scroller();
        dragging = thumb;
        thumb.classList.add('dragging');
        thumb.drag = {
          id: event.pointerId,
          from: vertical ? event.clientY : event.clientX,
          at: vertical ? s.scrollTop : s.scrollLeft,
          ratio: m.range / Math.max(m.track - m.length, 1),
        };
      });
      thumb.addEventListener('pointermove', (event) => {
        const drag = thumb.drag;
        if (!drag || drag.id !== event.pointerId) return;
        const moved = (vertical ? event.clientY : event.clientX) - drag.from;
        const to = drag.at + moved * drag.ratio;
        scrollTo(vertical ? { top: to, behavior: 'instant' } : { left: to, behavior: 'instant' });
      });
      const release = (event) => {
        if (!thumb.drag || thumb.drag.id !== event.pointerId) return;
        thumb.drag = null;
        dragging = null;
        thumb.classList.remove('dragging');
        refresh();
      };
      thumb.addEventListener('pointerup', release);
      thumb.addEventListener('pointercancel', release);
      return place;
    };

    // The page draws its own scrollbar: it set the standard properties, or a scrollbar of its own
    // takes room beside the page.
    const allowed = (vertical) => {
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
        places.forEach((place) => place());
      });
    };

    addEventListener('scroll', refresh, { passive: true });
    addEventListener('resize', refresh);
    document.addEventListener('pointerover', () => {
      if (!inside) {
        inside = true;
        refresh();
      }
    }, true);
    document.addEventListener('mouseout', (event) => {
      if (!event.relatedTarget && inside) {
        inside = false;
        refresh();
      }
    }, true);
    const sizes = new ResizeObserver(refresh);
    sizes.observe(html);
    if (document.body) sizes.observe(document.body);
    new MutationObserver(refresh).observe(html, { attributes: true, attributeFilter: ['data-gx-theme', 'class', 'style'] });
    html.append(host);
    refresh();
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
  else start();
})();
