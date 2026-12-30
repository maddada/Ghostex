//! Preview of the What's New window. States: `full` (the changelog open), `fixes` (a release with
//! only fixes), `older` (one step back with the arrow), `offline` (no picture can be loaded),
//! `report` (a computer that can't go back); the default shows the release that is being made, or
//! the one GHOSTEX_NATIVE_MODAL_DEMO_RELEASE names.
use super::release_notice::PictureLoader;
use super::whats_new::*;
use super::whats_new_modal::*;
use gpui::{App, AppContext as _, Image, ImageFormat};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// The release that is being made.
const NEXT: &str = "15.1.0";
const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The releases' own files, without the checksums build.rs puts in.
pub(super) fn releases() -> Vec<ReleaseNews> {
    let read = |name: String| -> Option<ReleaseNews> {
        version(&name)?;
        let path = format!("{REPOSITORY}/whats-new/{name}/whats-new.json");
        let text = std::fs::read_to_string(path).ok()?;
        let mut release: serde_json::Value = serde_json::from_str(&text).ok()?;
        release["version"] = name.into();
        serde_json::from_value(release).ok()
    };
    let folders = std::fs::read_dir(format!("{REPOSITORY}/whats-new"));
    folders
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|folder| read(folder.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// CHANGELOG.md, whose part for the next release is still called Unreleased.
pub(super) fn changelog() -> String {
    std::fs::read_to_string(format!("{REPOSITORY}/CHANGELOG.md"))
        .unwrap_or_default()
        .replacen("\n## Unreleased", &format!("\n## {NEXT}"), 1)
}

pub(super) fn picture_loader(offline: bool) -> PictureLoader {
    Arc::new(move |version, picture| {
        if offline {
            return Err("no internet".to_string());
        }
        let path = PathBuf::from(REPOSITORY)
            .join("whats-new")
            .join(version)
            .join(&picture.file);
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        Ok(Arc::new(Image::from_bytes(ImageFormat::Webp, bytes)))
    })
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let shown = match state.as_str() {
        "fixes" => "15.0.2".to_string(),
        _ => std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_RELEASE").unwrap_or(NEXT.to_string()),
    };
    let to = version(&shown).expect("a version like 15.1.0");
    let (changelog, releases) = (changelog(), releases());
    let mut pages = pages_between(None, to, &changelog, &releases);
    let all = pages.clone();
    pages.truncate(12);
    let load_all: PagesLoader = Arc::new(move || Ok(all.clone()));
    let load = picture_loader(state == "offline");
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
    super::open_modal_window(
        WHATS_NEW_MODAL_WIDTH,
        WHATS_NEW_MODAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                let mut view =
                    WhatsNewModalWindow::new(pages, palette, load, load_all, host, window, cx)
                        .with_downgrade(state != "report");
                if state == "older" {
                    view.go(true, window, cx);
                }
                if let Some(notice) = view.notice().filter(|_| state == "full") {
                    notice.update(cx, |notice, cx| notice.toggle_full(cx));
                }
                view
            })
        },
        cx,
    );
}
