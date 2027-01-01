// CDXC:SessionChat 2026-12-12 DECISION: Q11–13, Q15. Play in place. Only the
// reader's explicit choice may leave the page or download an entire copy.
(() => {
  if (window.__gxPageVideos) return;
  window.__gxPageVideos = true;
  const players = new Map();
  const host = () => window.__gxVideoHost || (window.__gxPhoneVideo ? 3 : 0);
  const shared = () => !!window.__gxShared;
  const desktop = () => !shared() && (host() === 1 || host() === 2);
  // A copy to keep (saves.js), where the page is shown in a way that can save one.
  const canSave = () => !!window.__gxSave?.can();
  const watchElsewhere = () => !shared() && !!host();
  let native = null;
  let looking = Promise.resolve();
  // Only Apple's video hardware is known to stop on such a recording (convert.rs
  // `breaks_mac_decoder`). Elsewhere Play starts at once, also while the copy is being made.
  const waitsForCopy = /Mac|iPhone|iPad/.test(navigator.platform);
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
    if (video.title) video.dataset.gxTitle = video.title;
    video.removeAttribute('title');
    video.setAttribute('aria-label', 'Video');
    video.playsInline = true;
    video.controls = true;
    video.preload = 'none';
    video.controlsList?.add('nodownload');
    video.style.cssText += ';width:100%;height:100%;max-width:100%;margin:0;object-fit:contain';
    const overlay = tag('div', '', 'gx-v-overlay');
    const more = button('•••', () => choices(true), 'gx-v-more');
    more.setAttribute('aria-label', watchElsewhere() ? 'More ways to watch' : 'More');
    frame.append(video, overlay, more);
    let last = 0,
      state = '',
      current = 0,
      tries = 0,
      confirmed = 0,
      failedAt = 0,
      moved = 0,
      watch = 0,
      broken = false,
      coming = false,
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
    // The addresses the page names. A copy that took a film's place (reach) can go away again.
    const films = copies.slice();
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
      more.hidden = (!desktop() && host() !== 3 && !canSave()) || !(light || next === 'playing');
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
    function connectionLost() {
      show('offline', 'Connection lost', [
        button('Retry' + (current >= 0.5 ? ' at ' + duration(current).slice(3) : ''), start, '', 'start'),
        button('More ways to watch', () => choices(true)),
      ]);
    }
    // Asks for the copy before Play, so the film never starts with a file this viewer may stop on.
    // One film after the other: a browser opens few connections to one computer.
    async function ahead() {
      if (!isLocal || shared() || location.protocol === 'file:') return;
      const root = location.pathname.slice(0, location.pathname.indexOf('/visual/'));
      const look = async () => {
        try {
          const r = await fetch(location.pathname.replace(/\/$/, '') + '/video-check', {
            method: 'POST',
            body: JSON.stringify({ video: absolute(films[0]).pathname.slice(root.length), ahead: 'look' }),
          });
          return r.ok ? await r.json() : {};
        } catch {
          return {};
        }
      };
      for (let asked = 0; asked < 200 && frame.isConnected; asked++) {
        const a = await (looking = looking.then(look));
        coming = !!a.preparing;
        if (a.video && copies[0] === films[0]) copies[0] = root + a.video;
        if (!coming) return;
        await new Promise((done) => setTimeout(done, 3000));
      }
      coming = false;
    }
    function inView() {
      const b = frame.getBoundingClientRect();
      return !document.hidden && b.bottom > 0 && b.top < innerHeight;
    }
    function gone(answer) {
      copy = 0;
      show('offline', 'Video unavailable', [button('Try again', start, '', 'start')]);
      overlay.append(
        tag(
          'span',
          answer === 'ended'
            ? 'This page is no longer shared.'
            : shared()
              ? 'The sender’s computer no longer has this video.'
              : 'The video file was moved, changed or deleted.'
        )
      );
    }
    // Whether the video's server answers: 'ok', 'gone' (it no longer has the file), 'preparing'
    // (it is making a copy this browser can decode), 'repaired' (that copy took this one's place)
    // or 'down'; for a visitor also 'ended' (the page is no longer shared).
    // `before`: nothing failed yet, the reader pressed Play while the copy is still being made.
    async function reach(code, before) {
      const slot = copy;
      const at = absolute(copies[slot]);
      if (!at || location.protocol === 'file:') return 'ok';
      const limit = new AbortController();
      const timer = setTimeout(() => limit.abort(), 8000);
      try {
        const signal = limit.signal;
        if (at.origin !== new URL(location.href).origin) {
          await fetch(at.href, { method: 'HEAD', mode: 'no-cors', cache: 'no-store', signal });
          return 'ok';
        }
        if (shared()) {
          // MediaError.MEDIA_ERR_DECODE: ask for a copy too (sharing/proxy.rs).
          const r = await fetch(at.href + (code === 3 ? '/check' : ''), {
            method: code === 3 ? 'GET' : 'HEAD',
            cache: 'no-store',
            signal,
          });
          if (!r.ok) return r.status === 404 ? 'gone' : r.status === 410 ? 'ended' : 'down';
          if (code !== 3) return 'ok';
          const a = await r.json();
          if (a.video) {
            copies[slot] = a.video;
            return 'repaired';
          }
          return a.preparing ? 'preparing' : 'ok';
        }
        // A page read through a connected computer has its addresses under /linked/<computer>.
        const root = location.pathname.slice(0, location.pathname.indexOf('/visual/'));
        const r = await fetch(location.pathname.replace(/\/$/, '') + '/video-check', {
          method: 'POST',
          signal,
          body: JSON.stringify({
            video: at.pathname.slice(root.length),
            code,
            message: video.error?.message || '',
            seconds: current,
            attempt: tries,
            ...(before && { ahead: 'play' }),
          }),
        });
        if (r.status === 404) return 'gone';
        if (!r.ok) return 'down';
        const a = await r.json();
        if (a.video) {
          copies[slot] = root + a.video;
          return 'repaired';
        }
        return !a.found ? 'gone' : a.preparing ? 'preparing' : 'ok';
      } catch {
        return 'down';
      } finally {
        clearTimeout(timer);
      }
    }
    // CDXC:SessionChat 2026-12-24 WHY: a dropped or refused request ends in the same error code
    // as a format the browser cannot play, so the code alone never decides. Load again at the
    // same spot while the server is away; only a video whose every copy fails twice more while
    // its server answers cannot play here.
    async function recover(code, before) {
      broken = true;
      const attempt = ++last;
      const stale = () => {
        if ((state !== 'playing' && state !== 'preparing') || last !== attempt) return true;
        // Code 0 is a stall: the reader may press pause meanwhile. An error pauses by itself.
        if (code || !video.paused) return false;
        broken = false;
        return true;
      };
      let answer = 'preparing';
      if (!before) {
        // About half a minute in all: a server that restarts is back by then.
        const wait = [300, 700, 1500, 3000, 4000, 4000, 4000, 4000, 4000, 4000][tries++];
        if (current > failedAt + 1) confirmed = 0;
        failedAt = current;
        if (wait === undefined) return connectionLost();
        await new Promise((done) => setTimeout(done, wait));
        if (stale()) return;
        answer = await reach(code);
        if (stale()) return;
      }
      if (answer === 'preparing') {
        show('preparing', 'Getting this video ready…');
        overlay.append(
          tag('span', 'It plays by itself once it is ready. A long video can take a few minutes.'),
          button('Cancel', ready, 'gx-v-back')
        );
        // The server ends a copy that takes too long, so this wait ends too.
        for (let missed = 0; answer === 'preparing' || (answer === 'down' && ++missed < 4); ) {
          if (answer === 'preparing') missed = 0;
          await new Promise((done) => setTimeout(done, 1000));
          if (stale()) return;
          answer = await reach(code, before);
          if (stale()) return;
        }
        coming = false;
        if (answer === 'down') return connectionLost();
        // Never start with sound where the reader isn't looking.
        if (answer !== 'gone' && !inView()) return ready();
        show('playing');
      }
      // Nothing failed yet: it starts with the copy, or as it is when none could be made.
      if (before && (answer === 'ok' || answer === 'repaired')) return load();
      if (answer === 'gone' && copies[copy] !== films[copy]) {
        copies[copy] = films[copy];
        return load();
      }
      if ((answer === 'gone' || (answer === 'ok' && code > 2)) && copy + 1 < copies.length) {
        copy += 1;
        tries--;
        return load();
      }
      if (answer === 'gone' || answer === 'ended') return gone(answer);
      if (answer === 'ok' && code > 2) {
        copy = 0;
        if (++confirmed > 2) return choices(false);
      }
      load();
    }
    function choices(fromMenu) {
      const save = [];
      if (fromMenu && url && canSave())
        save.push(
          button('Download', () => {
            ready();
            window.__gxSave.media(video);
          })
        );
      if (save.length && !watchElsewhere()) {
        show('options', 'More', save);
        overlay.append(button('Back to video', ready, 'gx-v-back'));
        return;
      }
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
      show('options', fromMenu ? 'More ways to watch' : 'Can’t play here', [browser, player, ...save]);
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
      tries = confirmed = failedAt = 0;
      if (waitsForCopy && coming && copies[copy] === films[copy]) {
        // Some browsers let a video start later only if this press started it once.
        video.play().catch(() => {});
        video.pause();
        return recover(3, true);
      }
      load(!video.error);
    }
    function load(keep) {
      broken = false;
      if (video.getAttribute('src') !== copies[copy]) video.src = copies[copy];
      else if (!keep) video.load();
      if (current) video.currentTime = current;
      moved = performance.now();
      clearInterval(watch);
      watch = setInterval(stalled, 1000);
      const attempt = ++last;
      video.play().catch((e) => {
        if (state !== 'playing' || last !== attempt || e.name === 'AbortError') return;
        // Refused without a press: that is no broken video, and a new address has no source yet.
        if (e.name === 'NotAllowedError') return ready();
        if (video.error || video.networkState === 3) broke();
        else ready(); // The browser wants another press.
      });
    }
    function broke() {
      if (state !== 'playing' || native === api || broken) return;
      if (video.error || video.networkState === 3) recover(video.error?.code || 4);
    }
    // A request that is never answered raises no error at all.
    function stalled() {
      if (state !== 'playing' || native === api) return clearInterval(watch);
      if (video.paused || broken || video.readyState > 2) moved = performance.now();
      else if (performance.now() - moved > 8000) recover(0);
    }
    const api = {
      ready,
      reply(event, n) {
        if (event === 'time') current = n;
        if (event === 'unavailable' && state === 'checking') {
          const attempt = last;
          reach(0).then((answer) => {
            if (state !== 'checking' || last !== attempt) return;
            if (answer === 'gone') return gone();
            show('offline', 'Couldn’t reach this video', [button('Try again', () => choices(false))]);
          });
        }
        if (event === 'ended' || event === 'opened') ready();
        if (event === 'size') confirm(n);
        if (event === 'failed' && state !== 'ready') {
          // The system player starts only on a press, so it can't load again by itself.
          if (native !== api) return choices(false);
          const attempt = ++last;
          reach(4).then((answer) => {
            if (state !== 'playing' || last !== attempt) return;
            if (answer === 'ok' && current < 0.5) choices(false);
            else connectionLost();
          });
        }
      },
    };
    players.set(id, api);
    video.addEventListener('timeupdate', () => {
      if (native === api || video.error || !video.readyState) return;
      current = video.currentTime || 0;
      moved = performance.now();
      // It plays on: a later break gets its own tries.
      if (current > failedAt + 1) tries = 0;
    });
    // A jump counts at once: a break before the new part is there goes on from it, not from the old one.
    video.addEventListener('seeking', () => {
      if (native !== api && !video.error && video.readyState) current = video.currentTime;
    });
    video.addEventListener('progress', () => {
      moved = performance.now();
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
      setTimeout(() => attempt === last && broke(), 50);
    };
    video.addEventListener('error', failed, true);
    video.addEventListener('play', () => {
      if (!video.paused) show('playing');
    });
    ready();
    ahead();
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
