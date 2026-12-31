// CDXC:SessionChat 2026-12-29 WHY: a Live page may not download by itself (its sandbox has no
// `allow-downloads`), so Download on a sound and every download link on a page did nothing in a
// browser. Letting the page download would let its script drop files on a reader or on a visitor of
// a shared page. So the page leaves for a page of Ghostex's own that saves one file and comes
// back. Only the reader's press makes that page save at once: the browser says so itself
// (`Sec-Fetch-User`), which no page script can.
// SEE-ALSO: saves.rs, which serves that page. In the app the browser's own download runs instead,
// behind the app's own check of the press (hidden_page_dialogs.rs `press_allows_download`).
(() => {
  // An exported file has no sandbox: the browser's own Download works there.
  if (window.top !== window || window.__gxExported || window.__gxSave) return;
  const inApp = () => !!window.__gxAppPage;
  const shared = !!window.__gxShared;
  // An older app and the phone show pages without a way to save from them.
  const canSave = () => inApp() || !(window.__gxVideoHost || window.__gxPhoneVideo);
  const base = location.pathname.replace(/\/+$/, '');
  const blobs = new Map();
  const { createObjectURL, revokeObjectURL } = URL;
  URL.createObjectURL = function (object) {
    const url = createObjectURL.call(URL, object);
    if (object instanceof Blob && !inApp()) blobs.set(url, object);
    return url;
  };
  URL.revokeObjectURL = function (url) {
    blobs.delete(String(url));
    return revokeObjectURL.call(URL, url);
  };

  const ENDINGS = {
    'audio/mpeg': 'mp3',
    'audio/mp4': 'm4a',
    'audio/ogg': 'ogg',
    'audio/wav': 'wav',
    'audio/webm': 'webm',
    'audio/flac': 'flac',
    'video/webm': 'webm',
    'video/quicktime': 'mov',
    'video/ogg': 'ogv',
  };
  function dataBlob(url) {
    const comma = url.indexOf(',');
    const head = url.slice(5, comma);
    const body = url.slice(comma + 1);
    const type = head.split(';')[0];
    if (!/;base64$/i.test(head)) return new Blob([decodeURIComponent(body)], { type });
    const text = atob(decodeURIComponent(body));
    const bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
    return new Blob([bytes], { type });
  }
  // What `address` holds: a Blob, a web address, or nothing that can be saved.
  function content(address) {
    try {
      if (/^data:/i.test(address)) return dataBlob(address);
      if (/^blob:/i.test(address)) return blobs.get(address);
      const url = new URL(address, location.href);
      const own = url.origin === new URL(location.href).origin;
      return url.protocol === 'https:' || own ? url.href : undefined;
    } catch {
      return undefined;
    }
  }
  function keep(item) {
    return new Promise((done, failed) => {
      const open = indexedDB.open('gx-save', 1);
      open.onupgradeneeded = () => open.result.createObjectStore('save');
      open.onerror = () => failed(open.error);
      open.onsuccess = () => {
        const change = open.result.transaction('save', 'readwrite');
        change.objectStore('save').put(item, 'next');
        change.oncomplete = () => done(open.result.close());
        change.onerror = () => failed(change.error);
      };
    });
  }
  let saving = false;
  async function save(address, name) {
    if (saving || (navigator.userActivation && !navigator.userActivation.isActive)) return;
    const what = content(address);
    if (!what) return;
    saving = true;
    try {
      if (shared) {
        await keep(typeof what === 'string' ? { name, address: what } : { name, blob: what });
        location.href = '/__gx_share/save';
        return;
      }
      const query = '?name=' + encodeURIComponent(name);
      const link = typeof what === 'string';
      const answer = await fetch(base + '/save' + query + (link ? '&address=' + encodeURIComponent(what) : ''), {
        method: 'POST',
        // No type: with one, the browser would first ask whether it may send it.
        body: link ? '' : new Blob([what]),
      });
      const { ticket } = await answer.json();
      if (ticket) location.href = base + '/save/' + ticket;
    } catch {
      // The page stays as it is.
    } finally {
      saving = false;
    }
  }

  function source(media) {
    return media.getAttribute('src') || media.querySelector('source[src]')?.getAttribute('src') || '';
  }
  function nameOf(media) {
    // A shared copy keeps only the ending (saves.rs `without_media_names`).
    const given = media.dataset.gxName || '';
    if (given && !given.startsWith('.')) return given;
    const src = source(media);
    const type = (/^data:([^;,]+)/i.exec(src)?.[1] || media.querySelector('source')?.type || '').toLowerCase();
    const ending = given.slice(1) || ENDINGS[type] || (media.tagName === 'VIDEO' ? 'mp4' : 'mp3');
    return (media.dataset.gxTitle || media.title || document.title || 'Live page').trim() + '.' + ending;
  }
  function saveMedia(media) {
    const name = nameOf(media);
    if (!inApp()) return save(source(media), name);
    const url = new URL(source(media), location.href);
    // Named by the server: a page's `download` name is ignored for an address outside its sandbox.
    if (/^http/.test(url.protocol)) url.searchParams.set('download', name);
    const link = document.createElement('a');
    link.href = url.href;
    link.download = name;
    link.click();
  }
  Object.defineProperty(window, '__gxSave', { value: { can: canSave, media: saveMedia } });

  function fit(media) {
    if (media.dataset.gxSaveSeen) return;
    media.dataset.gxSaveSeen = '1';
    if (inApp()) {
      // The browser's own Download names the file by the title. Held only for the press, so it
      // shows no hover text.
      if (media.title) return;
      media.addEventListener('pointerdown', () => (media.title = nameOf(media)));
      media.addEventListener('pointerleave', () => media.removeAttribute('title'));
      return;
    }
    media.controlsList?.add('nodownload');
    if (!canSave() || !media.controls || !content(source(media))) return;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'gx-save';
    button.textContent = 'Download';
    button.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      saveMedia(media);
    });
    media.after(button);
  }

  // A file on the web opens in a new tab that has this page's sandbox, where a browser neither
  // saves it nor shows a PDF.
  const WEB_FILE = /^https:\/\/[^?#]+\.(pdf|zip|gz|tgz|7z|rar|dmg|pkg|exe|msi|apk|deb|rpm|csv|docx?|xlsx?|pptx?|epub|mp3|m4a|wav|flac|ogg|mp4|mov|webm|mkv)([?#]|$)/i;
  const wanted = (link) =>
    link instanceof HTMLAnchorElement &&
    (link.hasAttribute('download') || WEB_FILE.test(link.href)) &&
    !inApp() &&
    canSave();
  const nameOfLink = (link) =>
    link.getAttribute('download') || (/^(data|blob):/i.test(link.href) ? '' : link.pathname.split('/').pop()) || 'download';
  window.addEventListener('click', (event) => {
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement);
    if (!link || event.defaultPrevented || event.metaKey || event.ctrlKey || event.shiftKey || !wanted(link) || !content(link.href)) return;
    event.preventDefault();
    save(link.href, nameOfLink(link));
  });
  // A page's own "Export" button makes a link it never puts on the page, then presses it.
  const link = HTMLAnchorElement.prototype;
  const { click } = link;
  link.click = function () {
    if (!this.isConnected && wanted(this) && content(this.href)) save(this.href, nameOfLink(this));
    else click.call(this);
  };
  link.dispatchEvent = function (event) {
    if (event?.type !== 'click' || this.isConnected || !wanted(this) || !content(this.href))
      return EventTarget.prototype.dispatchEvent.call(this, event);
    save(this.href, nameOfLink(this));
    return true;
  };

  function init() {
    document.querySelectorAll('audio').forEach(fit);
    new MutationObserver((changes) => {
      for (const change of changes)
        for (const node of change.addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.tagName === 'AUDIO') fit(node);
          else node.querySelectorAll?.('audio').forEach(fit);
        }
    }).observe(document.documentElement, { childList: true, subtree: true });
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init, { once: true });
  else init();
})();
