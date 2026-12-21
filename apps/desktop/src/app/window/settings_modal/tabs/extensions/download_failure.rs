//! An extension install whose download failed: a card on the Extensions page saying why (offline,
//! blocked, server error, checksum, in gxserver's words) with Try again, and the raw error behind
//! Details (CDXC:Languages 2026-12-10 in packages/gx-protocol/src/download_failure.rs).
//!
//! gxserver writes such a failure as plain words, then the raw error after
//! `DOWNLOAD_FAILURE_DETAILS_MARK`; any other install error stays the page's error banner.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{RowCardTone, row_card};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use ghostex_gx_protocol::download_failure::split_download_failure;
use gpui::{AnyElement, Context};
use serde_json::Value;

const CARD_KEY: &str = "extensions-download-failed";

pub(crate) struct DownloadFailure {
    id: String,
    /// The install's own params, sent again by Try again (the same approval).
    params: Value,
    plain: String,
    details: Option<String>,
}

impl DownloadFailure {
    /// The failure `error` describes, when it is an install's failed download.
    pub(crate) fn read(id: &str, path: &str, params: &Value, error: &str) -> Option<Self> {
        if path != "/api/installExtension" {
            return None;
        }
        let (plain, details) = split_download_failure(error);
        details?;
        Some(Self {
            id: id.to_string(),
            params: params.clone(),
            plain: plain.to_string(),
            details: details.map(str::to_string),
        })
    }
}

impl ExtensionsTab {
    /// The card, while an install's download has failed.
    pub(crate) fn render_download_failure(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let failure = self.browser.download_failure.as_ref()?;
        let id = failure.id.clone();
        let params = failure.params.clone();
        Some(
            row_card(CARD_KEY, RowCardTone::Error, "Extension download failed")
                .body(failure.plain.clone())
                .action(NoticeAction::primary(
                    "Try again",
                    bind_press(cx, move |page: &mut ExtensionsTab, _window, cx| {
                        page.send_install(id.clone(), params.clone(), cx);
                    }),
                ))
                .folded_detail(&self.store, CARD_KEY, failure.details.clone(), cx)
                .render(p),
        )
    }
}
