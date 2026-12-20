//! macOS and Windows: one tray icon through `tray-icon` on a `tao` event loop. On macOS the flower
//! is a template image (the menu bar tints it) with the count beside it as the item's title; on
//! Windows the count is a badge drawn into the icon, in ink that suits the taskbar.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
};
use tray_icon::{
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
    Icon, TrayIcon, TrayIconBuilder,
};

use crate::{
    actions,
    client::{self, Hello},
    icon,
    model::{self, Action, Entry, Snapshot},
};

const POLL: Duration = Duration::from_millis(2500);
/// How often a change that arrived while the menu was open checks whether it has closed.
const MENU_RECHECK: Duration = Duration::from_millis(250);

enum UserEvent {
    Snapshot(Snapshot),
    Menu(String),
    Quit,
}

/// One row of the native menu; muda keeps the item alive only while something holds it.
enum Row {
    Item(MenuItem),
    Check(CheckMenuItem),
    Submenu(Submenu),
    Separator(PredefinedMenuItem),
}

impl Row {
    fn item(&self) -> &dyn IsMenuItem {
        match self {
            Row::Item(item) => item,
            Row::Check(item) => item,
            Row::Submenu(item) => item,
            Row::Separator(item) => item,
        }
    }
}

fn rows(entries: &[Entry], next_label: &mut usize) -> Vec<Row> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Separator => Row::Separator(PredefinedMenuItem::separator()),
            Entry::Label { text, .. } => {
                *next_label += 1;
                Row::Item(MenuItem::with_id(
                    format!("label:{next_label}"),
                    text,
                    false,
                    None,
                ))
            }
            Entry::Item { text, action, .. } => {
                Row::Item(MenuItem::with_id(action.as_str(), text, true, None))
            }
            Entry::Check {
                text,
                checked,
                action,
            } => Row::Check(CheckMenuItem::with_id(
                action.as_str(),
                text,
                true,
                *checked,
                None,
            )),
            Entry::Submenu { text, entries, .. } => {
                let submenu = Submenu::new(text, true);
                for row in rows(entries, next_label) {
                    let _ = submenu.append(row.item());
                }
                Row::Submenu(submenu)
            }
        })
        .collect()
}

fn build_menu(snapshot: &Snapshot) -> Menu {
    let menu = Menu::new();
    let mut next_label = 0;
    for row in rows(&model::menu(snapshot), &mut next_label) {
        let _ = menu.append(row.item());
    }
    menu
}

fn tray_image(rgba: icon::Rgba) -> Option<Icon> {
    Icon::from_rgba(rgba.pixels, rgba.width, rgba.height).ok()
}

/// The flower as a template image: macOS draws it in the menu bar's own colour.
#[cfg(target_os = "macos")]
fn icon_for(_snapshot: &Snapshot) -> Option<Icon> {
    tray_image(icon::flower(36, [0, 0, 0]))
}

/// The number beside the flower, in the menu bar's text (the user's pick for macOS).
#[cfg(target_os = "macos")]
fn title_for(snapshot: &Snapshot) -> Option<String> {
    // The icon is a template image in the menu bar's colour, so Broadcast mode shows as a dot in
    // the title beside it.
    match (snapshot.broadcast_mode, snapshot.working) {
        (false, 0) => None,
        (false, working) => Some(working.to_string()),
        (true, 0) => Some("●".to_string()),
        (true, working) => Some(format!("● {working}")),
    }
}

/// The badge on the flower (the user's pick for Windows), drawn at the taskbar's icon size.
#[cfg(target_os = "windows")]
fn icon_for(snapshot: &Snapshot) -> Option<Icon> {
    let flower = icon::flower_with_badge(windows::icon_size(), windows::ink(), snapshot.working);
    tray_image(if snapshot.broadcast_mode {
        icon::with_broadcast_dot(flower)
    } else {
        flower
    })
}

/// CDXC:Tray 2026-12-06 WHY: the user saw the Windows menu close by itself while they read it.
/// Windows shows it with TrackPopupMenu, whose own message loop still runs this event loop, and
/// `apply` swapping in a new menu destroyed the one on screen, so every session change closed it.
/// A change that arrives while the menu is open waits until it closes. macOS keeps the menu it
/// shows alive until it closes (tray-icon retains it around `performClick`), so it never waits.
#[cfg(target_os = "windows")]
fn menu_is_open() -> bool {
    windows::menu_is_open()
}

#[cfg(not(target_os = "windows"))]
fn menu_is_open() -> bool {
    false
}

fn apply(tray: &TrayIcon, snapshot: &Snapshot) {
    #[cfg(target_os = "macos")]
    {
        let _ = tray.set_icon_templated(icon_for(snapshot));
        tray.set_title(title_for(snapshot));
    }
    #[cfg(target_os = "windows")]
    {
        let _ = tray.set_icon(icon_for(snapshot));
        windows::follow_taskbar_theme();
    }
    let _ = tray.set_tooltip(Some(model::tooltip(snapshot)));
    tray.set_menu(Some(Box::new(build_menu(snapshot))));
}

/// Stop server asks in a small window first (the user's pick), with buttons that read "Stop server"
/// and "Cancel" (macOS answers with the button's name).
#[cfg(target_os = "macos")]
fn confirm_stop(working: u32) -> bool {
    let (title, detail) = actions::stop_question(working);
    let confirm = "Stop server".to_string();
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(title)
        .set_description(detail)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            confirm.clone(),
            "Cancel".to_string(),
        ))
        .show();
    matches!(answer, rfd::MessageDialogResult::Ok)
        || answer == rfd::MessageDialogResult::Custom(confirm)
}

/// Windows asks in a task dialog of its own rather than rfd's, which always makes its first button
/// the default: here Cancel is, so Enter or a stray click on the menu's Stop server row never stops
/// the server.
#[cfg(target_os = "windows")]
fn confirm_stop(working: u32) -> bool {
    let (title, detail) = actions::stop_question(working);
    windows::confirm_stop(title, &detail)
}

fn poll(hello: Hello, proxy: EventLoopProxy<UserEvent>) {
    let mut last: Option<(Snapshot, [u8; 3])> = None;
    loop {
        let snapshot = client::fetch(&hello);
        #[cfg(target_os = "windows")]
        let ink = windows::ink();
        #[cfg(not(target_os = "windows"))]
        let ink = [0, 0, 0];
        let current = (snapshot, ink);
        if last.as_ref() != Some(&current) {
            if proxy
                .send_event(UserEvent::Snapshot(current.0.clone()))
                .is_err()
            {
                return;
            }
            last = Some(current);
        }
        std::thread::sleep(POLL);
    }
}

pub fn run(hello: Hello, quit: mpsc::Receiver<()>) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS as _};
        // A menu bar item only: no Dock icon, no app menu.
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
        // CDXC:Tray 2026-12-10 WHY: tao activates an app ignoring other apps when it launches by default, so the helper gxserver starts on a fresh install took the foreground from the Ghostex window the user had just opened; Ghostex then held first-run onboarding "until the user comes back" and setup never appeared until they clicked the window (2nd-MacBook fresh-install smoke). A menu bar item never needs to be the active app.
        event_loop.set_activate_ignoring_other_apps(false);
    }

    let menu_proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event.id().0.clone()));
    })));
    let quit_proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = quit.recv();
        let _ = quit_proxy.send_event(UserEvent::Quit);
    });

    let mut snapshot = Snapshot::default();
    let mut tray: Option<TrayIcon> = None;
    let poll_proxy = event_loop.create_proxy();
    let poll_hello = hello.clone();
    let mut poll_proxy = Some(poll_proxy);
    // True while the tray shows an older snapshot than `snapshot` (it changed while the menu was open).
    let mut stale = false;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                // The icon is made once the loop runs: macOS needs its application running first.
                let built = TrayIconBuilder::new()
                    .with_id("ghostex-tray")
                    .with_tooltip(model::tooltip(&snapshot))
                    .with_menu(Box::new(build_menu(&snapshot)))
                    .with_menu_on_left_click(true)
                    .build();
                match built {
                    Ok(icon) => {
                        apply(&icon, &snapshot);
                        tray = Some(icon);
                    }
                    Err(error) => {
                        eprintln!("[tray] no tray to show the icon in: {error}");
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                }
                if let Some(proxy) = poll_proxy.take() {
                    let hello = poll_hello.clone();
                    std::thread::spawn(move || poll(hello, proxy));
                }
            }
            Event::UserEvent(UserEvent::Snapshot(next)) => {
                snapshot = next;
                stale = true;
            }
            Event::UserEvent(UserEvent::Menu(id)) => {
                let Some(action) = Action::from_id(&id) else {
                    return;
                };
                if action == Action::Stop {
                    if confirm_stop(snapshot.working) {
                        actions::spawn(&hello, action);
                    }
                } else {
                    actions::spawn(&hello, action);
                }
            }
            Event::UserEvent(UserEvent::Quit) => {
                tray.take();
                *control_flow = ControlFlow::Exit;
                return;
            }
            _ => {}
        }
        if stale {
            if let Some(icon) = tray.as_ref() {
                if menu_is_open() {
                    *control_flow = ControlFlow::WaitUntil(Instant::now() + MENU_RECHECK);
                } else {
                    apply(icon, &snapshot);
                    stale = false;
                }
            }
        }
    })
}

#[cfg(target_os = "windows")]
mod windows {
    use windows_sys::Win32::{
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Registry::{
                RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD,
                RRF_RT_REG_SZ,
            },
            Threading::GetCurrentThreadId,
        },
        UI::{
            Controls::{
                TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON,
                TDF_ALLOW_DIALOG_CANCELLATION, TDF_SIZE_TO_CONTENT, TD_WARNING_ICON,
            },
            WindowsAndMessaging::{
                GetGUIThreadInfo, GetSystemMetrics, GUITHREADINFO, GUI_INMENUMODE,
                GUI_POPUPMENUMODE, SM_CXSMICON,
            },
        },
    };

    const STOP_BUTTON: i32 = 1001;
    const CANCEL_BUTTON: i32 = 1002;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The Stop server window: "Stop server" and "Cancel", with Cancel the default button. Needs
    /// Common Controls 6, which the manifest build.rs embeds asks for. True only for Stop server.
    pub fn confirm_stop(question: &str, detail: &str) -> bool {
        let window_title = wide("Ghostex");
        let question = wide(question);
        let detail = wide(detail);
        let stop = wide("Stop server");
        let cancel = wide("Cancel");
        let buttons = [
            TASKDIALOG_BUTTON {
                nButtonID: STOP_BUTTON,
                pszButtonText: stop.as_ptr(),
            },
            TASKDIALOG_BUTTON {
                nButtonID: CANCEL_BUTTON,
                pszButtonText: cancel.as_ptr(),
            },
        ];
        // SAFETY: an all-zero TASKDIALOGCONFIG is valid (no parent, no callback); every pointer
        // set below points at a NUL-terminated string or the button array, all alive until the
        // dialog returns.
        let mut config: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
        config.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
        config.pszWindowTitle = window_title.as_ptr();
        config.Anonymous1.pszMainIcon = TD_WARNING_ICON;
        config.pszMainInstruction = question.as_ptr();
        config.pszContent = detail.as_ptr();
        config.cButtons = buttons.len() as u32;
        config.pButtons = buttons.as_ptr();
        config.nDefaultButton = CANCEL_BUTTON;
        let mut pressed = 0;
        // SAFETY: see above; the out pointers the dialog does not need are null.
        let result = unsafe {
            TaskDialogIndirect(
                &config,
                &mut pressed,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        result == 0 && pressed == STOP_BUTTON
    }

    fn registry_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
        let key = wide(key);
        let name = wide(name);
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: both strings end in a NUL, and `value` has room for the DWORD asked for.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut value as *mut u32).cast(),
                &mut size,
            )
        };
        (status == 0).then_some(value)
    }

    fn windows_build() -> u32 {
        let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let name = wide("CurrentBuildNumber");
        let mut buffer = [0_u16; 32];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: both strings end in a NUL, and `size` is the buffer's size in bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return 0;
        }
        let len = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
        String::from_utf16_lossy(&buffer[..len])
            .trim()
            .parse()
            .unwrap_or(0)
    }

    fn taskbar_is_light() -> bool {
        registry_dword(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "SystemUsesLightTheme",
        ) == Some(1)
    }

    /// Draws the tray menu dark on a dark taskbar and light on a light one, as Windows' own tray
    /// menus are. Windows has no public switch for a program's popup menus: uxtheme's
    /// SetPreferredAppMode (ordinal 135) and FlushMenuThemes (ordinal 136), there since Windows 10
    /// 1903 (build 18362; ordinal 135 meant something else before), are what File Explorer and
    /// other programs use. Called with every update; it acts only when the taskbar's theme changed.
    pub fn follow_taskbar_theme() {
        const FORCE_DARK: i32 = 2;
        const FORCE_LIGHT: i32 = 3;
        static UXTHEME: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
        let functions = UXTHEME.get_or_init(|| {
            if windows_build() < 18362 {
                return None;
            }
            let library = wide("uxtheme.dll");
            // SAFETY: uxtheme.dll is a system library; the ordinals are looked up, not assumed.
            unsafe {
                let module = LoadLibraryW(library.as_ptr());
                if module.is_null() {
                    return None;
                }
                let set_mode = GetProcAddress(module, 135 as _)?;
                let flush = GetProcAddress(module, 136 as _)?;
                Some((set_mode as usize, flush as usize))
            }
        });
        let Some((set_mode, flush)) = *functions else {
            return;
        };
        let mode = if taskbar_is_light() {
            FORCE_LIGHT
        } else {
            FORCE_DARK
        };
        // Flush only when the theme changed: flushing redraws every menu theme in the process.
        static APPLIED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
        if APPLIED.swap(mode, std::sync::atomic::Ordering::Relaxed) == mode {
            return;
        }
        // SAFETY: on build 18362 and later ordinal 135 is SetPreferredAppMode(int) -> int and
        // ordinal 136 FlushMenuThemes(void).
        unsafe {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set_mode(mode);
            flush();
        }
    }

    /// True while this thread shows a menu: TrackPopupMenu's loop runs the event loop's handler,
    /// and the thread reports popup menu mode until the menu closes.
    pub fn menu_is_open() -> bool {
        // SAFETY: an all-zero GUITHREADINFO with its size set is what GetGUIThreadInfo reads, and
        // GetCurrentThreadId takes nothing.
        unsafe {
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0
                && info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE) != 0
        }
    }

    /// The taskbar's small icon size at this display's scale (16 at 100%, 24 at 150%, 32 at 200%).
    pub fn icon_size() -> u32 {
        // SAFETY: GetSystemMetrics reads a system value and takes no pointers.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
        u32::try_from(size)
            .ok()
            .filter(|size| (12..=64).contains(size))
            .unwrap_or(16)
    }

    /// Near black on a light taskbar, white on a dark one.
    pub fn ink() -> [u8; 3] {
        if taskbar_is_light() {
            [28, 28, 28]
        } else {
            [255, 255, 255]
        }
    }
}
