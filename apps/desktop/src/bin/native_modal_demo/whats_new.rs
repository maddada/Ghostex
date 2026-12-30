//! Preview of the What's New window. States: `full` (the changelog open), `fixes` (a release with
//! only fixes), `offline` (no picture can be loaded), `report` (a computer that can't go back); the default shows the newest folder of
//! whats-new/ in the repository, or the one GHOSTEX_NATIVE_MODAL_DEMO_RELEASE names.
use super::whats_new::*;
use super::whats_new_modal::*;
use gpui::{App, AppContext as _, Image, ImageFormat};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The release's own file, without the checksums build.rs puts in.
fn release() -> Option<ReleaseNews> {
    let folders = std::fs::read_dir(format!("{REPOSITORY}/whats-new")).ok()?;
    let newest = folders
        .flatten()
        .map(|folder| folder.file_name().to_string_lossy().into_owned())
        .filter(|name| version(name).is_some())
        .max_by_key(|name| version(name));
    let named = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_RELEASE").ok();
    let name = named.or(newest)?;
    let text =
        std::fs::read_to_string(format!("{REPOSITORY}/whats-new/{name}/whats-new.json")).ok()?;
    let mut release: serde_json::Value = serde_json::from_str(&text).ok()?;
    release["version"] = name.into();
    for picture in release["pictures"].as_array_mut()? {
        picture["sha256"] = "".into();
    }
    serde_json::from_value(release).ok()
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let fixes = "- **Chats close at once.** Closing a chat with a long history took up to ten seconds.\n- **The Mac's Update button is back** after the computer woke up.\n- **Dropping files works on KDE Plasma.**";
    let release = release().filter(|_| state != "fixes");
    let shown = match &release {
        Some(release) => release.version.clone(),
        None => "15.2.1".to_string(),
    };
    let changelog = match state.as_str() {
        "fixes" => fixes.to_string(),
        _ => std::fs::read_to_string(format!("{REPOSITORY}/CHANGELOG.md"))
            .unwrap_or_default()
            .lines()
            .skip(4)
            .take(120)
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let offline = state == "offline";
    let load: PictureLoader = Arc::new(move |version, picture| {
        if offline {
            return Err("no internet".to_string());
        }
        let path = PathBuf::from(REPOSITORY)
            .join("whats-new")
            .join(version)
            .join(&picture.file);
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        Ok(Arc::new(Image::from_bytes(ImageFormat::Webp, bytes)))
    });
    let host: WhatsNewHost = Rc::new(|command, cx: &mut App| match command {
        WhatsNewCommand::Close => cx.quit(),
        WhatsNewCommand::ShowBig { index, .. } => eprintln!("show picture {index} big"),
        WhatsNewCommand::Downgrade => {
            eprintln!("downgrade");
            cx.quit();
        }
        WhatsNewCommand::Report => {
            eprintln!("report");
            cx.quit();
        }
    });
    let palette = demo.palette;
    let news = News { release, changelog };
    super::open_modal_window(
        WHATS_NEW_MODAL_WIDTH,
        WHATS_NEW_MODAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                let mut view =
                    WhatsNewModalWindow::new(shown, news, palette, load, host, window, cx)
                        .with_downgrade(state != "report");
                if state == "full" {
                    view.toggle_full(cx);
                }
                view
            })
        },
        cx,
    );
}
