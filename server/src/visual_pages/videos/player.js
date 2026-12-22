// CDXC:SessionChat 2026-12-12 DECISION: Q11–13, Q15. Play in place. Only the
// reader's explicit choice may leave the page or download an entire copy.
(() => {
  if (window.__gxPageVideos) return;
  window.__gxPageVideos = true;
  const players = new Map();
  const host = () => window.__gxVideoHost || (window.__gxPhoneVideo ? 3 : 0);
  const shared = () => !!window.__gxShared;
  const desktop = () => !shared() && (host() === 1 || host() === 2);
  let native = null;
  const tag = (name, text, cls) => {
    const el = document.createElement(name);
    if (text) el.textContent = text;
    if (cls) el.className = cls;
    return el;
  };
  function button(label, run, cls, action) {
    const b = tag('button', label, cls);
    b.type = 'button';
    if (action) b.dataset.gxWatch = action;
    b.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.isTrusted) run();
    });
    return b;
  }
  function absolute(src) {
    try {
      const u = new URL(src, location.href);
      return /^https?:$/.test(u.protocol) && !u.username && !u.password ? u : null;
    } catch {
      return null;
    }
  }
  function duration(n) {
    const s = Math.round(Number(n));
    return s > 0 ? ' · ' + Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0') : '';
  }
  function size(n) {
    if (!(n > 0)) return '';
    const [base, unit] = n >= 1e9 ? [1e9, 'GB'] : n >= 1e6 ? [1e6, 'MB'] : [1e3, 'KB'];
    const precision = n / base >= 10 ? 1 : 10;
    return ' ' + Math.max(0.1, Math.round((n / base) * precision) / precision) + '\u00a0' + unit;
  }
  function attach(video) {
    if (video.closest('[data-gx-player]') || !video.isConnected || video.srcObject) return;
    const src = video.getAttribute('src') || video.querySelector('source[src]')?.getAttribute('src');
    if (!src) return;
    const url = absolute(src);
    const id = players.size + 1;
    const frame = tag('div');
    frame.dataset.gxPlayer = id;
    frame.id = 'watch-' + id;
    frame.style.width = video.style.width || (video.width ? video.width + 'px' : '100%');
    frame.style.maxWidth = video.style.maxWidth || '100%';
    frame.style.aspectRatio =
      video.dataset.gxRatio ||
      video.style.aspectRatio ||
      (video.width && video.height ? video.width + '/' + video.height : '16/9');
    video.replaceWith(frame);
    video.removeAttribute('title');
    video.setAttribute('aria-label', 'Video');
    video.playsInline = true;
    video.controls = true;
    video.preload = 'none';
    video.controlsList?.add('nodownload');
    video.style.cssText += ';width:100%;height:100%;max-width:100%;margin:0;object-fit:contain';
    const overlay = tag('div', '', 'gx-v-overlay');
    const more = button('•••', () => choices(true), 'gx-v-more');
    more.setAttribute('aria-label', 'More ways to watch');
    frame.append(video, overlay, more);
    let last = 0,
      state = '',
      current = 0,
      rect = '',
      pulse = 0;
    // Every copy of the recording this viewer can try, best first. A phone starts with H.264, which
    // it decodes in hardware; VP9 at 1440p60 is software on many phones.
    const phone = host() === 3 || /Android|iPhone|iPad/.test(navigator.userAgent);
    const copies = [];
    const add = (address) => address && !copies.includes(address) && copies.push(address);
    const noAvc = !video.canPlayType('video/mp4; codecs="avc1.42E01E, mp4a.40.2"');
    if (noAvc) add(video.dataset.gxWebm);
    else if (phone) add(video.dataset.gxH264);
    if (video.getAttribute('src')) add(src);
    else
      for (const source of video.querySelectorAll('source[src]'))
        if (!source.type || video.canPlayType(source.type)) add(source.getAttribute('src'));
    add(video.dataset.gxWebm);
    add(video.dataset.gxH264);
    add(src);
    let copy = 0;
    const isLocal = url && url.origin === new URL(location.href).origin;
    function send(action, extra) {
      const data = { type: 'liveVideo', path: location.pathname, id, action, url: url?.href, ...extra };
      if (host() === 3 && copies.length) data.url = absolute(copies[0])?.href;
      if (desktop()) window.__gxVideoSend(JSON.stringify(data));
      else if (!shared() && host() === 3) window.__gxPhoneVideo(data);
    }
    function stop() {
      if (native === api) {
        native = null;
        send('stop');
        frame.classList.remove('gx-v-native');
      }
      if (!video.paused) video.pause();
    }
    function show(next, title, actions = [], light = false) {
      if (next !== 'playing') stop();
      if ((state === 'checking' || state === 'confirm') && next === 'options') send('cancel');
      state = next;
      video.controls = next === 'playing';
      video.tabIndex = video.controls ? 0 : -1;
      overlay.replaceChildren();
      overlay.hidden = next === 'playing';
      overlay.classList.toggle('gx-v-ready', light);
      more.hidden = (!desktop() && host() !== 3) || !(light || next === 'playing');
      if (title) overlay.append(tag('strong', title));
      if (actions.length) {
        const row = tag('div', '', 'gx-v-actions');
        row.append(...actions);
        overlay.append(row);
      }
    }
    function ready() {
      const play = button(
        '▶  ' + (current > 0 ? 'Resume' : 'Play') + duration(video.dataset.gxDuration || video.duration),
        start,
        '',
        'start'
      );
      show('ready', '', [play], true);
      if (url && !isLocal) overlay.append(tag('span', url.hostname));
    }
    function mediaFailure() {
      if (state !== 'playing') return;
      if (video.error?.code === 2 || !navigator.onLine) {
        show('offline', 'Connection lost', [
          button('Retry' + (current ? ' at ' + duration(current).slice(3) : ''), start, '', 'start'),
          button('More ways to watch', () => choices(true)),
        ]);
      } else if (copy + 1 < copies.length) {
        copy += 1;
        start();
      } else {
        copy = 0;
        choices(false);
      }
    }
    function choices(fromMenu) {
      if (!url || shared() || !host()) {
        show('unsupported', 'Can’t play this video', [button('Try again', start, '', 'start')]);
        if (shared()) overlay.append(tag('span', 'Try another browser or ask the owner for a compatible copy.'));
        return;
      }
      const browser = button('Open in browser ↗', () => send('browser'), '', 'browser');
      browser.setAttribute('aria-label', 'Open in browser (full Live page)');
      browser.title = 'Open the full Live page in your browser';
      const player = button(
        'Open in video player ↗',
        () => {
          if (host() === 3) return send('player');
          show('checking', 'Checking video size…', [button('Cancel', () => choices(false))]);
          send('size');
        },
        '',
        'size'
      );
      show('options', fromMenu ? 'More ways to watch' : 'Can’t play here', [browser, player]);
      if (fromMenu) overlay.append(button('Back to video', ready, 'gx-v-back'));
      // A link that was down when the video was asked for reads as a video that can't play.
      else if (host() === 3) overlay.append(button('Try again', start, 'gx-v-back', 'start'));
    }
    function confirm(bytes) {
      if (state !== 'checking') return;
      show('confirm', 'Download' + size(bytes) + ' to watch?', [
        button(
          'Download and open',
          () => {
            show('saving', 'Downloading video…', [
              button('Cancel', () => {
                send('cancel');
                choices(false);
              }),
            ]);
            send('download');
          },
          '',
          'download'
        ),
        button('Cancel', () => choices(false)),
      ]);
    }
    function place(first) {
      if (native !== api) return;
      if (!frame.isConnected || document.hidden) return ready();
      const now = performance.now();
      const b = frame.getBoundingClientRect();
      const bounds = [b.x, b.y + 38, b.width, Math.max(0, b.height - 38), innerWidth, innerHeight];
      const next = bounds.join(',');
      const tick = now - pulse > 600;
      if (first || tick || next !== rect) {
        if (tick) pulse = now;
        rect = next;
        send(first ? 'start' : 'frame', { rect: bounds, time: current, tick });
      }
      requestAnimationFrame(() => place(false));
    }
    function systemVideo() {
      if (native && native !== api) native.ready();
      native = api;
      frame.classList.add('gx-v-native');
      place(true);
    }
    function start() {
      if (native && native !== api) native.ready();
      show('playing');
      if (
        host() === 2 &&
        !shared() &&
        url &&
        noAvc &&
        !video.dataset.gxWebm &&
        (video.dataset.gxAvc || video.dataset.gxNative || /\.(mp4|mov|m4v)$/i.test(url.pathname))
      ) {
        return systemVideo();
      }
      if (video.getAttribute('src') !== copies[copy]) video.src = copies[copy];
      else if (video.error) video.load();
      if (current) video.currentTime = current;
      const attempt = ++last;
      video.play().catch((e) => {
        if (state !== 'playing' || last !== attempt || e.name === 'AbortError') return;
        if (e.name === 'NotAllowedError') ready();
        else mediaFailure();
      });
    }
    const api = {
      ready,
      reply(event, n) {
        if (event === 'time') current = n;
        if (event === 'unavailable' && state === 'checking')
          show('offline', 'Video unavailable', [button('Try again', () => choices(false))]);
        if (event === 'ended' || event === 'opened') ready();
        if (event === 'size') confirm(n);
        if (event === 'failed' && state !== 'ready') choices(false);
      },
    };
    players.set(id, api);
    video.addEventListener('timeupdate', () => {
      if (native !== api) current = video.currentTime || 0;
    });
    video.addEventListener('ended', () => {
      current = 0;
      ready();
    });
    video.addEventListener('loadedmetadata', () => {
      if (video.videoWidth && video.videoHeight) frame.style.aspectRatio = video.videoWidth + '/' + video.videoHeight;
    });
    const failed = () => {
      const attempt = last;
      setTimeout(() => {
        if (attempt === last && native !== api && (video.error || video.networkState === 3)) mediaFailure();
      }, 50);
    };
    video.addEventListener('error', failed, true);
    video.addEventListener('play', () => {
      if (!video.paused) show('playing');
    });
    ready();
    if (location.hash === '#watch-' + id) requestAnimationFrame(() => frame.scrollIntoView({ block: 'center' }));
  }
  window.__gxVideoReply = (id, event, n) => {
    if (event === 'reset') players.forEach((p) => p.ready());
    else players.get(id)?.reply(event, n);
  };
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) native?.ready();
  });
  addEventListener('pagehide', () => native?.ready());
  function init() {
    // Upgrade existing long-video posters without fetching them, including pages already sent.
    for (const a of document.querySelectorAll('a[data-gx-video-tile]')) {
      if (a.hash === '#gx-browser') {
        a.setAttribute('aria-label', 'Open in browser');
        a.removeAttribute('title');
        a.replaceChildren(tag('span', 'Open in browser ↗'));
        continue;
      }
      const v = tag('video');
      v.style.cssText = a.style.cssText;
      v.preload = 'none';
      v.src = a.href;
      const poster = a.querySelector('img');
      if (poster) v.poster = poster.src;
      const stamp = a.textContent.match(/(\d+):(\d\d)/);
      if (stamp) v.dataset.gxDuration = String(Number(stamp[1]) * 60 + Number(stamp[2]));
      a.replaceWith(v);
    }
    document.querySelectorAll('video').forEach(attach);
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init, { once: true });
  else init();
})();
