//! Linux: a StatusNotifierItem (KDE Plasma, GNOME with its AppIndicator extension, and other
//! bars that show tray icons) with the badge drawn into the icon, or on Omarchy the bar widget
//! (`omarchy.rs`).

use std::{path::Path, process::Command, sync::mpsc, time::Duration};

use ksni::{
    blocking::TrayMethods,
    menu::{CheckmarkItem, StandardItem, SubMenu},
    MenuItem, ToolTip,
};

use crate::{
    actions,
    client::{self, Hello},
    icon,
    model::{self, Action, Entry, Snapshot},
};

const POLL: Duration = Duration::from_millis(2500);

struct GhostexTray {
    hello: Hello,
    snapshot: Snapshot,
    /// The colour the flower is drawn in, for the bar it sits on.
    ink: [u8; 3],
    confirm: Option<ConfirmProgram>,
}

/// The program that shows Stop server's confirm window: zenity on GNOME and most desktops,
/// kdialog on KDE.
#[derive(Clone, Copy)]
enum ConfirmProgram {
    Zenity,
    Kdialog,
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

fn confirm_program() -> Option<ConfirmProgram> {
    let kde = desktop().contains("KDE");
    match (on_path("zenity"), on_path("kdialog")) {
        (_, true) if kde => Some(ConfirmProgram::Kdialog),
        (true, _) => Some(ConfirmProgram::Zenity),
        (false, true) => Some(ConfirmProgram::Kdialog),
        (false, false) => None,
    }
}

fn confirm_stop(program: ConfirmProgram, working: u32) -> bool {
    let (title, detail) = actions::stop_question(working);
    let mut command = match program {
        ConfirmProgram::Zenity => {
            let mut command = Command::new("zenity");
            command.args([
                "--question",
                "--title",
                title,
                "--text",
                &detail,
                "--ok-label",
                "Stop server",
                "--cancel-label",
                "Cancel",
                "--icon",
                "dialog-question",
            ]);
            command
        }
        ConfirmProgram::Kdialog => {
            let mut command = Command::new("kdialog");
            command.args([
                "--title",
                title,
                "--yes-label",
                "Stop server",
                "--no-label",
                "Cancel",
                "--yesno",
                &detail,
            ]);
            command
        }
    };
    command.status().is_ok_and(|status| status.success())
}

fn desktop() -> String {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_uppercase()
}

/// White on a dark bar (GNOME's top bar is always dark), near black on KDE's light colours.
fn ink() -> [u8; 3] {
    const LIGHT_INK: [u8; 3] = [255, 255, 255];
    const DARK_INK: [u8; 3] = [35, 38, 41];
    if desktop().contains("KDE") {
        let home = std::env::var_os("HOME").unwrap_or_default();
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(&home).join(".config"));
        let scheme = std::fs::read_to_string(config.join("kdeglobals"))
            .unwrap_or_default()
            .lines()
            .find_map(|line| line.strip_prefix("ColorScheme=").map(str::to_string))
            .unwrap_or_default();
        if !scheme.to_lowercase().contains("dark") {
            return DARK_INK;
        }
    }
    LIGHT_INK
}

/// ksni reads an underscore as an access key; a title shows its underscores as typed.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

fn argb(icon: &icon::Rgba) -> ksni::Icon {
    let mut data = Vec::with_capacity(icon.pixels.len());
    for pixel in icon.pixels.chunks_exact(4) {
        data.extend_from_slice(&[pixel[3], pixel[0], pixel[1], pixel[2]]);
    }
    ksni::Icon {
        width: icon.width as i32,
        height: icon.height as i32,
        data,
    }
}

fn menu_items(entries: &[Entry], working: u32, confirm: bool) -> Vec<MenuItem<GhostexTray>> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Separator => MenuItem::Separator,
            Entry::Label { text, .. } => StandardItem {
                label: label(text),
                enabled: false,
                ..Default::default()
            }
            .into(),
            Entry::Item { text, action, .. } if action == "stop" && !confirm => {
                // No program here can show a confirm window: the row asks in a submenu instead.
                let (_, detail) = actions::stop_question(working);
                SubMenu {
                    label: label(text),
                    submenu: vec![
                        StandardItem {
                            label: detail,
                            enabled: false,
                            ..Default::default()
                        }
                        .into(),
                        activate_item("Stop server now", Action::Stop, false),
                    ],
                    ..Default::default()
                }
                .into()
            }
            Entry::Item { text, action, .. } => match Action::from_id(action) {
                Some(found) => activate_item(&label(text), found, true),
                None => MenuItem::Separator,
            },
            Entry::Check {
                text,
                checked,
                action,
            } => {
                let action = Action::from_id(action);
                CheckmarkItem {
                    label: label(text),
                    checked: *checked,
                    activate: Box::new(move |tray: &mut GhostexTray| {
                        if let Some(action) = action.clone() {
                            actions::spawn(&tray.hello, action);
                        }
                    }),
                    ..Default::default()
                }
                .into()
            }
            Entry::Submenu { text, entries, .. } => SubMenu {
                label: label(text),
                submenu: menu_items(entries, working, confirm),
                ..Default::default()
            }
            .into(),
        })
        .collect()
}

/// A row that runs `action`; Stop server asks first when `ask` is set.
fn activate_item(text: &str, action: Action, ask: bool) -> MenuItem<GhostexTray> {
    StandardItem {
        label: text.to_string(),
        activate: Box::new(move |tray: &mut GhostexTray| {
            if action == Action::Stop && ask {
                let hello = tray.hello.clone();
                let working = tray.snapshot.working;
                let Some(program) = tray.confirm else {
                    return;
                };
                std::thread::spawn(move || {
                    if confirm_stop(program, working) {
                        actions::run(&hello, &Action::Stop);
                    }
                });
            } else {
                actions::spawn(&tray.hello, action.clone());
            }
        }),
        ..Default::default()
    }
    .into()
}

impl ksni::Tray for GhostexTray {
    /// A click opens the menu, as on macOS and Windows.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "ghostex-tray".into()
    }

    fn title(&self) -> String {
        "Ghostex".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48]
            .into_iter()
            .map(|size| {
                let flower = icon::flower_with_badge(size, self.ink, self.snapshot.working);
                argb(&if self.snapshot.broadcast_mode {
                    icon::with_broadcast_dot(flower)
                } else {
                    flower
                })
            })
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: model::tooltip(&self.snapshot),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        menu_items(
            &model::menu(&self.snapshot),
            self.snapshot.working,
            self.confirm.is_some(),
        )
    }
}

pub fn run(hello: Hello, quit: mpsc::Receiver<()>) -> Result<(), String> {
    if super::omarchy::detected() {
        return super::omarchy::run(hello, quit);
    }
    let mut last_snapshot = client::fetch(&hello);
    let mut last_ink = ink();
    let tray = GhostexTray {
        hello: hello.clone(),
        snapshot: last_snapshot.clone(),
        ink: last_ink,
        confirm: confirm_program(),
    };
    let handle = tray
        .spawn()
        .map_err(|error| format!("no tray to show the icon in: {error}"))?;
    loop {
        match quit.recv_timeout(POLL) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => {
                handle.shutdown().wait();
                return Ok(());
            }
        }
        let snapshot = client::fetch(&hello);
        let current_ink = ink();
        if snapshot != last_snapshot || current_ink != last_ink {
            last_snapshot = snapshot.clone();
            last_ink = current_ink;
            handle.update(|tray| {
                tray.snapshot = snapshot;
                tray.ink = current_ink;
            });
        }
    }
}
