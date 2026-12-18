// Added to every ghostex.dev/docs page the Docs window shows (page.rs). The window draws its own
// sections, page list and search box, so the site's header, side menus, breadcrumb and
// announcement are hidden and the page takes the whole width. The section the window asked for
// is lit up for a moment. The page's address is told to the window as it changes, so the page
// list follows links clicked in the page, and a link to another site opens in the browser.
(() => {
  if (window.top !== window || window.__ghostexDocsPage) return;
  window.__ghostexDocsPage = true;
  const dark = window.__ghostexDocsDark === true;
  const style = document.createElement('style');
  style.textContent = `
    [data-blume-header], aside[data-blume-nav-drawer], nav[data-blume-nav-tree],
    aside[aria-label="On this page"], nav[aria-label="Breadcrumb"],
    button[aria-label="Close navigation"], [data-ghostex-docs-hidden] { display: none !important; }
    [data-blume-doc-grid] { grid-template-columns: minmax(0, 1fr) !important; }
    html { scroll-padding-top: 16px !important; }
    body { background: transparent; }
    .ghostex-docs-target { animation: ghostex-docs-target 2.4s ease-out 1; border-radius: 6px; }
    @keyframes ghostex-docs-target {
      0%, 35% { background: color-mix(in srgb, currentColor 12%, transparent); box-shadow: 0 0 0 6px color-mix(in srgb, currentColor 12%, transparent); }
      100% { background: transparent; box-shadow: 0 0 0 6px transparent; }
    }`;
  // The script runs before the page's <html> exists, so the look waits for it; the site's own
  // theme script may set the colour scheme later, so the window's one is put back if it does.
  const dress = () => {
    const root = document.documentElement;
    if (!root) return false;
    if (root.classList.contains('dark') !== dark) root.classList.toggle('dark', dark);
    if (root.style.colorScheme !== (dark ? 'dark' : 'light')) root.style.colorScheme = dark ? 'dark' : 'light';
    if (!style.isConnected) (document.head || root).appendChild(style);
    return true;
  };
  if (!dress()) {
    new MutationObserver((_, observer) => {
      if (dress()) {
        observer.disconnect();
        new MutationObserver(dress).observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
      }
    }).observe(document, { childList: true });
  } else {
    new MutationObserver(dress).observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
  }
  const hideBanner = () => {
    const dismiss = document.querySelector('button[aria-label="Dismiss announcement"]');
    if (dismiss && dismiss.parentElement) dismiss.parentElement.setAttribute('data-ghostex-docs-hidden', '');
    // The site's small-screen page outline (the window lists the sections itself).
    for (const summary of document.querySelectorAll('details > summary')) {
      if (summary.textContent.trim() === 'On this page') summary.parentElement.setAttribute('data-ghostex-docs-hidden', '');
    }
  };
  const tell = (message) => {
    try {
      if (typeof window.__ghostexPageBridge === 'function') window.__ghostexPageBridge(JSON.stringify(message));
    } catch (_) {}
  };
  const light = () => {
    const id = decodeURIComponent(location.hash.slice(1));
    const target = id && document.getElementById(id);
    if (!target) return;
    target.scrollIntoView({ block: 'start' });
    target.classList.remove('ghostex-docs-target');
    void target.offsetWidth;
    target.classList.add('ghostex-docs-target');
  };
  let last = '';
  const follow = () => {
    if (location.href === last) return;
    const hashOnly = last.split('#')[0] === location.href.split('#')[0];
    last = location.href;
    tell({ type: 'docsAt', path: location.pathname, hash: location.hash.slice(1) });
    if (hashOnly) light();
  };
  document.addEventListener(
    'click',
    (event) => {
      const link = event.target && event.target.closest && event.target.closest('a[href]');
      if (!link || event.defaultPrevented) return;
      const url = new URL(link.getAttribute('href'), location.href);
      if (url.protocol !== 'http:' && url.protocol !== 'https:') return;
      const docs = url.hostname === location.hostname && url.pathname.startsWith('/docs');
      if (docs) return;
      event.preventDefault();
      window.open(url.href, '_blank');
    },
    true,
  );
  const ready = () => {
    hideBanner();
    follow();
    light();
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', ready, { once: true });
  else ready();
  window.addEventListener('hashchange', follow);
  window.addEventListener('popstate', follow);
  setInterval(follow, 500);
})();
