//! Windows' own shortcuts (the Windows key with anything, Alt+Tab, Alt+Esc, Ctrl+Esc) for the
//! viewed computer while its screen fills this one.
//!
//! CDXC:RemoteScreen 2026-12-27 DECISION: asked when the system's own keys should go over, the
//! user picked "fullscreen": only while the viewer is in full screen. In a window they stay with
//! this computer, and the Keys menu sends them.
//!
//! CDXC:RemoteScreen 2026-12-27 WHY: Windows acts on these keys before any window hears of them,
//! so only a low-level keyboard hook can take them. It has a thread of its own: Windows waits for
//! the hook before every key press in any program, and Ghostex's window can be busy drawing. The
//! viewer page then gets them as if they had been pressed in it (`systemKey` in the vendored
//! page's web/src/client/host.ts), so the person's key choices hold for them too.
//! SEE-ALSO: native/macos/GpuiRemoteScreenWebView.m and native_keys.rs, the same on a Mac and on
//! Linux.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_UP, MSG,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
};

/// What the hook knows; there is one keyboard, and one window in front.
static TAKING: Mutex<Option<Taking>> = Mutex::new(None);

struct Taking {
    tell: UnboundedSender<Value>,
    /// The keys that went over and are still down.
    held: Vec<u32>,
}

pub(super) struct SystemKeys {
    thread: u32,
    ended: std::sync::Arc<AtomicBool>,
}

impl SystemKeys {
    /// Takes them until it is dropped. What comes out are commands for the viewer page.
    pub(super) fn take() -> Option<(Self, UnboundedReceiver<Value>)> {
        let (tell, keys) = unbounded();
        *TAKING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Taking {
            tell,
            held: Vec::new(),
        });
        let ended = std::sync::Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        let (started, thread) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("remote-screen-system-keys".into())
            .spawn(move || unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), std::ptr::null_mut(), 0);
                let _ = started.send((!hook.is_null()).then(|| GetCurrentThreadId()));
                if hook.is_null() {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while !stop.load(Ordering::Relaxed)
                    && GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0
                {}
                UnhookWindowsHookEx(hook);
            })
            .ok()?;
        let thread = thread.recv().ok().flatten()?;
        Some((Self { thread, ended }, keys))
    }
}

impl Drop for SystemKeys {
    fn drop(&mut self) {
        *TAKING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.ended.store(true, Ordering::Relaxed);
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}

unsafe extern "system" fn key(code: i32, message: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && event != 0 {
        // Windows' own record of the key, which outlives the call.
        let event = unsafe { &*(event as *const KBDLLHOOKSTRUCT) };
        if let Some(taking) = TAKING.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
            && taking.key(event)
        {
            return 1;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, message, event) }
}

impl Taking {
    /// Whether the key went over, and Windows is not to have it.
    fn key(&mut self, event: &KBDLLHOOKSTRUCT) -> bool {
        const LEFT_WINDOWS: u32 = VK_LWIN as u32;
        const RIGHT_WINDOWS: u32 = VK_RWIN as u32;
        const TAB: u32 = VK_TAB as u32;
        const ESCAPE: u32 = VK_ESCAPE as u32;
        // Shift, Control and Alt reach the page the normal way: generic, then left and right.
        const MODIFIERS: [std::ops::RangeInclusive<u32>; 2] = [0x10..=0x12, 0xa0..=0xa5];

        let down = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
        let vk = event.vkCode;
        let released = event.flags & LLKHF_UP != 0;
        let held = self.held.iter().position(|held| *held == vk);
        if released {
            let Some(held) = held else { return false };
            self.held.remove(held);
        } else {
            // Windows never hears of a Windows key that went over, so only this list knows it.
            let windows = self
                .held
                .iter()
                .any(|held| matches!(*held, LEFT_WINDOWS | RIGHT_WINDOWS));
            let alt = event.flags & LLKHF_ALTDOWN != 0;
            let takes = match vk {
                LEFT_WINDOWS | RIGHT_WINDOWS => true,
                _ if MODIFIERS.iter().any(|keys| keys.contains(&vk)) => false,
                TAB => windows || alt,
                ESCAPE => windows || alt || down(VK_CONTROL),
                _ => windows,
            };
            if !takes {
                return false;
            }
            if held.is_none() {
                self.held.push(vk);
            }
        }
        let windows = self
            .held
            .iter()
            .any(|held| matches!(*held, LEFT_WINDOWS | RIGHT_WINDOWS));
        let (key, code) = named(vk);
        let _ = self.tell.unbounded_send(json!({
            "t": "systemKey",
            "down": !released,
            "repeat": held.is_some() && !released,
            "key": key,
            "code": code,
            "meta": windows,
            "ctrl": down(VK_CONTROL),
            "alt": down(VK_MENU),
            "shift": down(VK_SHIFT),
        }));
        true
    }
}

/// A key as web pages name it, and where it is.
fn named(vk: u32) -> (String, String) {
    let same = |name: &str| (name.to_string(), name.to_string());
    match vk {
        0x5b => ("Meta".into(), "MetaLeft".into()),
        0x5c => ("Meta".into(), "MetaRight".into()),
        0x08 => same("Backspace"),
        0x09 => same("Tab"),
        0x0d => same("Enter"),
        0x1b => same("Escape"),
        0x20 => (" ".into(), "Space".into()),
        0x21 => same("PageUp"),
        0x22 => same("PageDown"),
        0x23 => same("End"),
        0x24 => same("Home"),
        0x25 => same("ArrowLeft"),
        0x26 => same("ArrowUp"),
        0x27 => same("ArrowRight"),
        0x28 => same("ArrowDown"),
        0x2c => same("PrintScreen"),
        0x2d => same("Insert"),
        0x2e => same("Delete"),
        0x70..=0x87 => same(&format!("F{}", vk - 0x6f)),
        _ => {
            // What the key types on the person's keyboard; the high bit marks a dead key.
            let typed = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0xffff;
            let key = char::from_u32(typed)
                .filter(|typed| !typed.is_control())
                .map(|typed| typed.to_lowercase().to_string())
                .unwrap_or_default();
            (key, format!("Windows{vk}"))
        }
    }
}
