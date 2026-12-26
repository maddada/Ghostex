//! Export as PDF in a Live page's ⋯ menu: the page on screen printed by its own browser.
//!
//! CDXC:LivePages 2026-12-26 WHY:
//! Only a page that is on screen has it (`PageOffers::reload`): the PDF holds what the reader picked and wrote, and the theme they read it in, which is only in the browser that shows it. What it leaves out is the page's own print rules (server/src/visual_pages/kit/print.css).

use std::path::PathBuf;

use gpui::{Context, Entity};

use crate::GhostexGpuiApp;
use crate::app::element::CefSurface;
use crate::app::helpers::download_names::safe_file_name;

/// The folder a save dialog for an exported page opens in: Downloads, or the home folder without
/// one.
pub(crate) fn page_export_folder() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map(|home| {
            let downloads = home.join("Downloads");
            if downloads.is_dir() { downloads } else { home }
        })
        .unwrap_or_else(std::env::temp_dir)
}

impl GhostexGpuiApp {
    /// Asks where to save the page `surface` shows, prints it there and says so.
    pub(crate) fn export_page_as_pdf(
        &mut self,
        surface: Entity<CefSurface>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let asked = surface.update(cx, |surface, _| {
                surface.evaluate_page_script("document.title")
            });
            let title = match asked {
                Some(mut asked) => (&mut asked.settled).await.ok().flatten(),
                None => None,
            };
            let title = title.filter(|title| !title.trim().is_empty());
            let title: String =
                (title.as_deref().unwrap_or("Live page").chars().take(80)).collect();
            let name = format!("{}.pdf", safe_file_name(&title));
            let folder = page_export_folder();
            let picked = cx.update(|cx| cx.prompt_for_new_path(&folder, Some(name.as_str())));
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let printing =
                surface.update(cx, |surface, _| surface.browser().print_page_to_pdf(&path));
            let printed = match printing {
                Some(printing) => printing.await.unwrap_or(false),
                None => false,
            };
            let _ = this.update(cx, |this, cx| match printed {
                true => this.dispatch_gpui_app_modal_toast(
                    "success",
                    "Page exported",
                    &format!("Saved to {}", path.display()),
                    cx,
                ),
                false => this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "The page could not be saved",
                    "Keep the page open and try again, or pick another folder.",
                    cx,
                ),
            });
        })
        .detach();
    }
}
