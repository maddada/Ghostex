//! Files the reader picks, pastes or drops in the browser, for a chat box.
//!
//! CDXC:Clipboard 2026-12-24 WHY:
//! A browser hands over a file's contents, never a path, so the web build's chat boxes took pictures by paste and nothing else, while a Live page's own "Ask for changes" box could attach from disk; the chat box could not take that box's place without taking this away. The page keeps the file under a name of its own (`browser-file:<number>/<file name>`), which travels wherever the desktop has a path, so tiles, stand-ins, the retry and a send that does not wait are the desktop's code (native_chat/composer_attach.rs), and only the upload asks the browser for the bytes.
//! A pasted picture alone still arrives through GPUI's own paste.

use std::cell::{Cell, RefCell};

use gpui::{
    AnyWindowHandle, App, AsyncApp, ExternalPaths, FileDropEvent, MouseMoveEvent, PlatformInput,
};
use gpui::{WeakEntity, Window, point, px};
use wasm_bindgen::prelude::*;

use crate::app::native_chat::state::NativeChatView;

#[wasm_bindgen(inline_js = r#"
const held = new Map();
let last = 0;
const hold = (files) => Array.from(files, (file) => {
  last += 1;
  held.set(last, file);
  return `browser-file:${last}/${(file.name || 'file').replaceAll('/', '-')}`;
});
const numberOf = (name) => Number(/^browser-file:(\d+)\//.exec(name)?.[1]);
export function browser_files_pick(picked) {
  const input = document.createElement('input');
  input.type = 'file';
  input.multiple = true;
  input.addEventListener('change', () => picked(hold(input.files ?? [])), { once: true });
  input.click();
}
export async function browser_files_read(name, limit) {
  const file = held.get(numberOf(name));
  if (!file) throw 'The browser no longer has this file';
  if (file.size > limit) throw `Files can be up to ${Math.floor(limit / 1048576)} MB`;
  try {
    return new Uint8Array(await file.arrayBuffer());
  } catch {
    throw 'The browser could not read this. Folders can only be attached in the Ghostex app';
  }
}
export function browser_files_forget(name) {
  held.delete(numberOf(name));
}
export function browser_files_listen(wantsPaste, pasted, dropped) {
  document.addEventListener('paste', (event) => {
    const files = event.clipboardData?.files ?? [];
    if (!Array.from(files).some((file) => !file.type.startsWith('image/')) || !wantsPaste()) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    pasted(hold(files));
  }, true);
  document.addEventListener('drop', (event) => {
    const files = event.dataTransfer?.files ?? [];
    if (!files.length || !(event.target instanceof HTMLCanvasElement)) return;
    const { left, top } = event.target.getBoundingClientRect();
    dropped(left, top, event.clientX - left, event.clientY - top, hold(files));
  }, true);
}
"#)]
extern "C" {
    fn browser_files_pick(picked: &JsValue);
    #[wasm_bindgen(catch)]
    async fn browser_files_read(name: &str, limit: f64) -> Result<JsValue, JsValue>;
    fn browser_files_forget(name: &str);
    fn browser_files_listen(wants_paste: &JsValue, pasted: &JsValue, dropped: &JsValue);
}

/// The most gxserver takes of one file (`SESSION_CHAT_ATTACHMENT_MAX_BYTES`).
const MAX_BYTES: usize = 32 * 1024 * 1024;

struct Chat {
    view: WeakEntity<NativeChatView>,
    window: AnyWindowHandle,
}

thread_local! {
    static LISTENING: Cell<bool> = const { Cell::new(false) };
    /// The chats drawn on the page, for finding the one a paste or a drop is for.
    static CHATS: RefCell<Vec<Chat>> = const { RefCell::new(Vec::new()) };
}

/// Notes a chat as drawn in `window`, and starts listening for the page's files.
pub(crate) fn note_chat(view: WeakEntity<NativeChatView>, window: &Window, cx: &App) {
    let window = window.window_handle();
    CHATS.with(|chats| {
        let mut chats = chats.borrow_mut();
        if chats
            .iter()
            .any(|chat| chat.view == view && chat.window == window)
        {
            return;
        }
        chats.retain(|chat| chat.view != view && chat.view.upgrade().is_some());
        chats.push(Chat { view, window });
    });
    if LISTENING.with(|listening| listening.replace(true)) {
        return;
    }
    let app = cx.to_async();
    let wants_paste = {
        let app = app.clone();
        Closure::<dyn Fn() -> bool>::new(move || chat_with_keyboard(&app).is_some())
    };
    let pasted = {
        let app = app.clone();
        Closure::<dyn Fn(Vec<String>)>::new(move |names: Vec<String>| {
            if let Some(view) = chat_with_keyboard(&app) {
                attach(&view, names, &app);
            }
        })
    };
    let dropped = Closure::<dyn Fn(f32, f32, f32, f32, Vec<String>)>::new(
        move |left: f32, top: f32, x: f32, y: f32, names: Vec<String>| {
            drop_files((left, top), (x, y), names, &app);
        },
    );
    browser_files_listen(wants_paste.as_ref(), pasted.as_ref(), dropped.as_ref());
    wants_paste.forget();
    pasted.forget();
    dropped.forget();
}

/// The browser's file picker; what is picked goes into `view`'s chat box.
pub(crate) fn pick(view: WeakEntity<NativeChatView>, cx: &App) {
    let app = cx.to_async();
    let picked = Closure::once_into_js(move |names: Vec<String>| attach(&view, names, &app));
    browser_files_pick(&picked);
}

/// A held file's contents.
pub(crate) async fn read(name: &str) -> Result<Vec<u8>, String> {
    let (sender, receiver) = futures::channel::oneshot::channel();
    let name = name.to_owned();
    // A promise is not `Send`, and an upload runs as a background task (native_chat/rpc.rs).
    wasm_bindgen_futures::spawn_local(async move {
        let read = browser_files_read(&name, MAX_BYTES as f64).await;
        let _ = sender.send(
            read.map(|bytes| js_sys::Uint8Array::from(bytes).to_vec())
                .map_err(|error| error.as_string().unwrap_or_default()),
        );
    });
    receiver.await.unwrap_or_else(|_| Err(String::new()))
}

/// The file is on the session's computer: the page lets go of it.
pub(crate) fn forget(name: &str) {
    browser_files_forget(name);
}

fn attach(view: &WeakEntity<NativeChatView>, names: Vec<String>, app: &AsyncApp) {
    if names.is_empty() {
        return;
    }
    let _ = view.update(&mut app.clone(), |view, cx| {
        view.attach_picked_paths(names, cx);
    });
}

fn chat_with_keyboard(app: &AsyncApp) -> Option<WeakEntity<NativeChatView>> {
    let chats: Vec<_> = CHATS.with(|chats| {
        chats
            .borrow()
            .iter()
            .map(|chat| (chat.view.clone(), chat.window))
            .collect()
    });
    chats.into_iter().find_map(|(view, window)| {
        let entity = view.upgrade()?;
        window
            .update(&mut app.clone(), |_, window, cx| {
                window.is_window_active() && entity.read(cx).composer_has_keyboard(window, cx)
            })
            .ok()?
            .then_some(view)
    })
}

/// Hands a drop to GPUI as the desktop's platforms do, so whatever is under the pointer takes it.
/// Only a window with a chat in it hears of it: nothing else on the page can use such a name.
fn drop_files((left, top): (f32, f32), (x, y): (f32, f32), names: Vec<String>, app: &AsyncApp) {
    let mut windows: Vec<AnyWindowHandle> = CHATS.with(|chats| {
        chats
            .borrow()
            .iter()
            .filter(|chat| chat.view.upgrade().is_some())
            .map(|chat| chat.window)
            .collect()
    });
    windows.dedup();
    let position = point(px(x), px(y));
    for handle in windows {
        let taken = handle.update(&mut app.clone(), |_, window, cx| {
            let origin = window.bounds().origin;
            if (f32::from(origin.x) - left).abs() > 1.0 || (f32::from(origin.y) - top).abs() > 1.0 {
                return false;
            }
            // GPUI counts nothing as under the pointer after a key press until the mouse moves, and
            // a page gets no mouse moves while a file is dragged over it.
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
            let paths = ExternalPaths(names.iter().map(std::path::PathBuf::from).collect());
            for event in [
                FileDropEvent::Entered { position, paths },
                FileDropEvent::Submit { position },
            ] {
                window.dispatch_event(PlatformInput::FileDrop(event), cx);
            }
            true
        });
        if taken.unwrap_or(false) {
            return;
        }
    }
}
