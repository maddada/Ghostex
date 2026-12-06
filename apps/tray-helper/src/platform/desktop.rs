//! macOS and Windows: one tray icon through `tray-icon` on a `tao` event loop. On macOS the flower
//! is a template image (the menu bar tints it) with the count beside it as the item's title; on
//! Windows the count is a badge drawn into the icon, in ink that suits the taskbar.

use std::{sync::mpsc, time::Duration};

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
            Entry::Label { text } => {
                *next_label += 1;
                Row::Item(MenuItem::with_id(
                    format!("label:{next_label}"),
                    text,
                    false,
                    None,
                ))
            }
            Entry::Item { text, action } => {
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
            Entry::Submenu { text, entries } => {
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
    (snapshot.working > 0).then(|| snapshot.working.to_string())
}

/// The badge on the flower (the user's pick for Windows), drawn at the taskbar's icon size.
#[cfg(target_os = "windows")]
fn icon_for(snapshot: &Snapshot) -> Option<Icon> {
    tray_image(icon::flower_with_badge(
        windows::icon_size(),
        windows::ink(),
        snapshot.working,
    ))
}

fn apply(tray: &TrayIcon, snapshot: &Snapshot) {
    #[cfg(target_os = "macos")]
    {
        let _ = tray.set_icon_templated(icon_for(snapshot));
        tray.set_title(title_for(snapshot));
    }
    #[cfg(target_os = "windows")]
    let _ = tray.set_icon(icon_for(snapshot));
    let _ = tray.set_tooltip(Some(model::tooltip(snapshot)));
    tray.set_menu(Some(Box::new(build_menu(snapshot))));
}

/// Stop server asks in a small window first (the user's pick), with buttons that read "Stop server"
/// and "Cancel" (on Windows a task dialog, which needs the Common Controls 6 manifest build.rs
/// embeds; macOS answers with the button's name, Windows without the manifest with OK).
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
                if let Some(icon) = tray.as_ref() {
                    apply(icon, &snapshot);
                }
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
            }
            _ => {}
        }
    })
}

#[cfg(target_os = "windows")]
mod windows {
    use windows_sys::Win32::{
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON},
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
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
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("SystemUsesLightTheme");
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: both strings end in a NUL, and `value` has room for the DWORD asked for.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut value as *mut u32).cast(),
                &mut size,
            )
        };
        if status == 0 && value == 1 {
            [28, 28, 28]
        } else {
            [255, 255, 255]
        }
    }
}
