// Runs before the page. The generic queue is writable by authored page scripts.
// Bind requests which can start playback, network I/O or another app to a real
// button press. Geometry updates may only move the already opened player.
((permit, host) => {
  if (window.top !== window || window.__gxVideoHost) return;
  const post = window.__ghostexPageBridge;
  const parse = JSON.parse,
    defer = setTimeout;
  const closest = Function.call.bind(Element.prototype.closest);
  const attr = Function.call.bind(Element.prototype.getAttribute);
  let press;
  window.addEventListener(
    'click',
    (e) => {
      press = null;
      if (!e.isTrusted || !(e.target instanceof Element)) return;
      const button = closest(e.target, 'button[data-gx-watch]');
      const frame = button && closest(button, '[data-gx-player]');
      if (!frame) return;
      const key = { id: attr(frame, 'data-gx-player'), action: attr(button, 'data-gx-watch') };
      press = key;
      defer(() => {
        if (press === key) press = null;
      }, 0);
    },
    true
  );
  Object.defineProperty(window, '__gxVideoHost', { value: host });
  Object.defineProperty(window, '__gxVideoSend', {
    value: (raw) => {
      if (typeof raw !== 'string') return;
      const message = parse(raw);
      if (message.type !== 'liveVideo' || message.path !== location.pathname) return;
      if (message.action !== 'frame' && message.action !== 'stop' && message.action !== 'cancel') {
        if (!press || press.id !== String(message.id) || press.action !== message.action) return;
        press = null;
      }
      // The data was already parsed. Do not call page-controlled toJSON hooks.
      post('{"permit":"' + permit + '","payload":' + raw + '}');
    },
  });
})('__GX_PERMIT__', __GX_HOST__);
