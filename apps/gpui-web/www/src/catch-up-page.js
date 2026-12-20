// Catch up's Live page (src/app/native_chat/catch_up_page.rs): the canvas cannot hold a page, so
// the card leaves room for it and every paint hands that place here, where one frame shows the
// page over the canvas. `ghostexCatchUpPage(null)` takes it down.
//
// CDXC:Coordinators 2026-12-08 SEE-ALSO: apps/desktop/src/app/native_chat/catch_up_page.rs (the
// desktop's browser view in the same place).

let frame = null;

window.addEventListener('message', (event) => {
  if (!frame || event.source !== frame.contentWindow) return;
  const data = event.data;
  if (!data || data.type !== 'ghostexPageSubmit') return;
  if (typeof globalThis.ghostexCatchUpPageSubmit === 'function') {
    globalThis.ghostexCatchUpPageSubmit(data);
  }
});

function canvasOrigin() {
  const canvas = document.querySelector('canvas');
  const rect = canvas ? canvas.getBoundingClientRect() : { left: 0, top: 0 };
  return { left: rect.left, top: rect.top };
}

globalThis.ghostexCatchUpPage = (request) => {
  if (!request) {
    frame?.remove();
    frame = null;
    return;
  }
  if (!frame) {
    frame = document.createElement('iframe');
    frame.title = 'Live page';
    frame.style.cssText = 'position:fixed;border:0;border-radius:8px;background:transparent;z-index:2147482000;color-scheme:normal;';
    document.body.appendChild(frame);
  }
  if (frame.dataset.url !== request.url) {
    frame.dataset.url = request.url;
    frame.src = request.url;
  }
  const origin = canvasOrigin();
  frame.style.left = `${origin.left + request.x}px`;
  frame.style.top = `${origin.top + request.y}px`;
  frame.style.width = `${Math.max(0, request.w)}px`;
  frame.style.height = `${Math.max(0, request.h)}px`;
};
