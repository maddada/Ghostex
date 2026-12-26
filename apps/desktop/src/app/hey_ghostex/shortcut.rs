//! The key that opens Hey Ghostex's card to type in, from any app.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "we need hotkey for hey ghostex. and we need to type when we do it from hotkey (goes into typing right away)", with the microphone off until it is asked for (Q3004), and "cmd + ctrl + d on mac and ctrl + alt + d on window if possible please but let ppl change it as they like" (Q3006).
//!
//! CDXC:HeyGhostex 2026-12-26 WHY: an app can't take a key from the whole desktop on Wayland. Hyprland can be told to send Ghostex an event for one (`linux_hyprland/global_shortcut.rs`); other Wayland desktops are told apart so Settings can say it.
//!
//! SEE-ALSO: the capture tool's fixed keys (ghostex_capture/hotkeys.rs).

use std::sync::Mutex;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// Why the key doesn't work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Refused {
    /// Another app or the desktop has it.
    Taken,
    /// This desktop gives no app a key.
    Desktop,
    /// Not a key that can be asked for.
    Key,
}

impl Refused {
    /// A title and what to do.
    pub(crate) fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Taken => (
                "Shortcut already in use",
                "Something else on this computer has it. Click the keys and pick others.",
            ),
            Self::Desktop => (
                "No shortcut on this desktop",
                "It doesn't let apps have keys of their own. It works on Hyprland and X11.",
            ),
            Self::Key => (
                "These keys can't be used",
                "Other apps need them. Click the keys and pick others.",
            ),
        }
    }
}

/// A chord, as the systems want it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chord {
    pub(crate) command: bool,
    pub(crate) control: bool,
    pub(crate) option: bool,
    pub(crate) shift: bool,
    /// GPUI's name of it: "d", "space", "f5".
    pub(crate) key: String,
}

impl Chord {
    /// From GPUI's way to write it, "ctrl-alt-d".
    pub(crate) fn parse(keystroke: &str) -> Option<Self> {
        let mut chord = Self {
            command: false,
            control: false,
            option: false,
            shift: false,
            key: String::new(),
        };
        let mut rest = keystroke;
        loop {
            // The key itself can be "-".
            let (held, after) = match rest.split_once('-') {
                Some((name, after)) if !after.is_empty() => (name, after),
                _ => break,
            };
            match held {
                "cmd" | "super" | "win" => chord.command = true,
                "ctrl" => chord.control = true,
                "alt" => chord.option = true,
                "shift" => chord.shift = true,
                _ => return None,
            }
            rest = after;
        }
        chord.key = rest.to_lowercase();
        // A plain letter would be gone from every app.
        let held = chord.command || chord.control || chord.option;
        (held && !chord.key.is_empty()).then_some(chord)
    }
}

static REFUSED: Mutex<Option<Refused>> = Mutex::new(None);

pub(super) fn note_refused(refused: Option<Refused>) {
    if let Ok(mut slot) = REFUSED.lock() {
        *slot = refused;
    }
}

/// Why the shortcut the user chose doesn't work, for Settings.
pub(crate) fn refused() -> Option<Refused> {
    REFUSED.lock().ok().and_then(|slot| *slot)
}

/// The keys as a user reads them, "Ctrl+Alt+D", while they work.
pub(crate) fn label() -> Option<String> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let shortcut = settings
        .hey_ghostex_shortcut()
        .filter(|_| refused().is_none())?;
    let keystroke = crate::app::hotkeys::gpui_keystroke_from_shared_hotkey(&shortcut)?;
    Some(crate::terminal_element::terminal_overlay_hotkey_chord_label(&keystroke))
}

static PRESSED: Mutex<Option<UnboundedSender<()>>> = Mutex::new(None);

pub(crate) fn pressed() {
    if let Ok(sender) = PRESSED.lock()
        && let Some(sender) = sender.as_ref()
    {
        let _ = sender.unbounded_send(());
    }
}

/// Takes `keystroke` from the whole desktop. Whatever was taken before is given back.
pub(super) fn register(keystroke: &str) -> Result<UnboundedReceiver<()>, Refused> {
    unregister();
    let chord = Chord::parse(keystroke).ok_or(Refused::Key)?;
    let (sender, receiver) = unbounded();
    if let Ok(mut slot) = PRESSED.lock() {
        *slot = Some(sender);
    }
    let registered = backend::register(&chord);
    if registered.is_err() {
        unregister();
    }
    registered.map(|()| receiver)
}

pub(super) fn unregister() {
    backend::unregister();
    if let Ok(mut slot) = PRESSED.lock() {
        *slot = None;
    }
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub extern "C" fn GhostexGpuiHeyHotkeyPressed() {
    pressed();
}

#[cfg(target_os = "macos")]
mod backend {
    use super::{Chord, Refused};

    unsafe extern "C" {
        fn GhostexGpuiHeyRegisterHotkey(key_code: u32, modifiers: u32) -> bool;
        fn GhostexGpuiHeyUnregisterHotkey();
    }

    /// Where the keys are on the keyboard (Carbon's `kVK_…`).
    fn key_code(key: &str) -> Option<u32> {
        const KEYS: &[(&str, u32)] = &[
            ("a", 0),
            ("s", 1),
            ("d", 2),
            ("f", 3),
            ("h", 4),
            ("g", 5),
            ("z", 6),
            ("x", 7),
            ("c", 8),
            ("v", 9),
            ("b", 11),
            ("q", 12),
            ("w", 13),
            ("e", 14),
            ("r", 15),
            ("y", 16),
            ("t", 17),
            ("1", 18),
            ("2", 19),
            ("3", 20),
            ("4", 21),
            ("6", 22),
            ("5", 23),
            ("=", 24),
            ("9", 25),
            ("7", 26),
            ("-", 27),
            ("8", 28),
            ("0", 29),
            ("]", 30),
            ("o", 31),
            ("u", 32),
            ("[", 33),
            ("i", 34),
            ("p", 35),
            ("enter", 36),
            ("l", 37),
            ("j", 38),
            ("'", 39),
            ("k", 40),
            (";", 41),
            ("\\", 42),
            (",", 43),
            ("/", 44),
            ("n", 45),
            ("m", 46),
            (".", 47),
            ("tab", 48),
            ("space", 49),
            ("`", 50),
            ("f5", 96),
            ("f6", 97),
            ("f7", 98),
            ("f3", 99),
            ("f8", 100),
            ("f9", 101),
            ("f11", 103),
            ("f13", 105),
            ("f14", 107),
            ("f10", 109),
            ("f12", 111),
            ("f15", 113),
            ("f4", 118),
            ("f2", 120),
            ("f1", 122),
            ("left", 123),
            ("right", 124),
            ("down", 125),
            ("up", 126),
        ];
        KEYS.iter()
            .find(|(name, _)| *name == key)
            .map(|(_, code)| *code)
    }

    pub(super) fn register(chord: &Chord) -> Result<(), Refused> {
        let code = key_code(&chord.key).ok_or(Refused::Key)?;
        // Carbon's cmdKey, shiftKey, optionKey and controlKey.
        let modifiers = [
            (chord.command, 1 << 8),
            (chord.shift, 1 << 9),
            (chord.option, 1 << 11),
            (chord.control, 1 << 12),
        ];
        let modifiers = modifiers
            .into_iter()
            .filter_map(|(held, bit)| held.then_some(bit))
            .sum();
        // SAFETY: runs on the main thread, where the settings are read.
        match unsafe { GhostexGpuiHeyRegisterHotkey(code, modifiers) } {
            true => Ok(()),
            false => Err(Refused::Taken),
        }
    }

    pub(super) fn unregister() {
        // SAFETY: as above.
        unsafe { GhostexGpuiHeyUnregisterHotkey() };
    }
}

#[cfg(target_os = "windows")]
mod backend {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread::JoinHandle;

    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
        VkKeyScanW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
    };

    use super::{Chord, Refused};

    static THREAD: AtomicU32 = AtomicU32::new(0);
    /// Waited for, so the same key can be asked for again at once.
    static RUNS: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

    fn virtual_key(key: &str) -> Option<u32> {
        let named = match key {
            "space" => 0x20,
            "enter" => 0x0D,
            "tab" => 0x09,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            _ => 0,
        };
        if named != 0 {
            return Some(named);
        }
        let number = key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u32>().ok());
        if let Some(number) = number.filter(|number| (1..=24).contains(number)) {
            return Some(0x6F + number);
        }
        let mut letters = key.encode_utf16();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return None;
        };
        // SAFETY: takes a character and answers where the layout has it, or -1.
        let found = unsafe { VkKeyScanW(letter) };
        (found != -1).then_some((found & 0xFF) as u32)
    }

    /// `RegisterHotKey` belongs to a thread with a message loop, and GPUI's drops thread messages.
    pub(super) fn register(chord: &Chord) -> Result<(), Refused> {
        let key = virtual_key(&chord.key).ok_or(Refused::Key)?;
        let held = [
            (chord.command, MOD_WIN),
            (chord.control, MOD_CONTROL),
            (chord.option, MOD_ALT),
            (chord.shift, MOD_SHIFT),
        ];
        let modifiers = held
            .into_iter()
            .filter_map(|(held, bit)| held.then_some(bit))
            .fold(MOD_NOREPEAT, |all, one| all | one);
        let (ready, answer) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("hey-ghostex-shortcut".into());
        let spawned = thread.spawn(move || {
            // SAFETY: the key belongs to this thread, which gives it back before it ends.
            unsafe {
                let registered = RegisterHotKey(std::ptr::null_mut(), 1, modifiers, key) != 0;
                if registered {
                    THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
                }
                let _ = ready.send(registered);
                if !registered {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        super::pressed();
                    }
                }
                UnregisterHotKey(std::ptr::null_mut(), 1);
            }
        });
        let runs = spawned.map_err(|_| Refused::Taken)?;
        if !answer.recv().unwrap_or(false) {
            return Err(Refused::Taken);
        }
        if let Ok(mut slot) = RUNS.lock() {
            *slot = Some(runs);
        }
        Ok(())
    }

    pub(super) fn unregister() {
        let thread = THREAD.swap(0, Ordering::SeqCst);
        let runs = RUNS.lock().ok().and_then(|mut slot| slot.take());
        // SAFETY: ends that thread's loop; a thread that is gone ignores it.
        if thread != 0
            && unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) } != 0
            && let Some(runs) = runs
        {
            let _ = runs.join();
        }
    }
}

#[cfg(target_os = "linux")]
mod backend {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};

    use super::{Chord, Refused};
    use crate::linux_hyprland::global_shortcut;

    static STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
    const EVERY: Duration = Duration::from_millis(40);

    pub(super) fn register(chord: &Chord) -> Result<(), Refused> {
        if crate::linux_hyprland::running_on_hyprland() {
            return global_shortcut::take(chord);
        }
        if crate::linux_inherited_wayland_display().is_some() {
            return Err(Refused::Desktop);
        }
        grab(chord)
    }

    pub(super) fn unregister() {
        global_shortcut::give_back();
        if let Ok(mut slot) = STOP.lock()
            && let Some(stop) = slot.take()
        {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// What X calls the key.
    fn keysym(key: &str) -> Option<u32> {
        let named = match key {
            "space" => 0x20,
            "enter" => 0xFF0D,
            "tab" => 0xFF09,
            "left" => 0xFF51,
            "up" => 0xFF52,
            "right" => 0xFF53,
            "down" => 0xFF54,
            _ => 0,
        };
        if named != 0 {
            return Some(named);
        }
        let number = key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u32>().ok());
        if let Some(number) = number.filter(|number| (1..=24).contains(number)) {
            return Some(0xFFBD + number);
        }
        let mut letters = key.chars();
        match (letters.next(), letters.next()) {
            // Latin 1 has the number of its letter.
            (Some(letter), None) if (letter as u32) < 0x100 => Some(letter as u32),
            _ => None,
        }
    }

    fn grab(chord: &Chord) -> Result<(), Refused> {
        let symbol = keysym(&chord.key).ok_or(Refused::Key)?;
        let (connection, screen) = x11rb::connect(None).map_err(|_| Refused::Desktop)?;
        let setup = connection.setup();
        let root = setup.roots.get(screen).ok_or(Refused::Desktop)?.root;
        let first = setup.min_keycode;
        let mapping = connection
            .get_keyboard_mapping(first, setup.max_keycode - first + 1)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .ok_or(Refused::Desktop)?;
        let each = usize::from(mapping.keysyms_per_keycode).max(1);
        let code = mapping
            .keysyms
            .chunks(each)
            .position(|symbols| symbols.contains(&symbol))
            .map(|index| first + index as u8)
            .ok_or(Refused::Key)?;
        let held = [
            (chord.command, ModMask::M4),
            (chord.control, ModMask::CONTROL),
            (chord.option, ModMask::M1),
            (chord.shift, ModMask::SHIFT),
        ];
        let base = held
            .into_iter()
            .filter_map(|(held, mask)| held.then_some(mask))
            .fold(ModMask::from(0u16), |all, one| all | one);
        // Caps Lock and Num Lock count as held keys.
        for locks in [
            ModMask::from(0u16),
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
        ] {
            let mode = GrabMode::ASYNC;
            connection
                .grab_key(false, root, base | locks, code, mode, mode)
                .ok()
                .and_then(|asked| asked.check().ok())
                .ok_or(Refused::Taken)?;
        }
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut slot) = STOP.lock() {
            *slot = Some(stop.clone());
        }
        let thread = std::thread::Builder::new().name("hey-ghostex-shortcut".into());
        // The key is given back with the connection.
        let spawned = thread.spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match connection.poll_for_event() {
                    Ok(Some(Event::KeyPress(_))) => super::pressed(),
                    Ok(Some(_)) => {}
                    Ok(None) => std::thread::sleep(EVERY),
                    Err(_) => break,
                }
            }
        });
        spawned.map(|_| ()).map_err(|_| Refused::Desktop)
    }
}
