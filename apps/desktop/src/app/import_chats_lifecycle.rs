//! Opening the Import Chats window (window/import_chats_modal.rs) and what its closing tells the
//! sidebar's import card (native_sidebar/import_card.rs).

use crate::app::window::*;
use crate::*;

impl GhostexGpuiApp {
    /// Opens Import Chats, from the More options menu's Import Chats... or the import card.
    pub(crate) fn open_gpui_import_chats_modal(&mut self, cx: &mut gpui::Context<Self>) {
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            ImportChatsCommand::Closed { imported } => {
                app.release_native_app_modal_window(GpuiAppModalKind::ImportChats, cx);
                if imported {
                    crate::app::native_sidebar::import_card::note_imported();
                    cx.refresh_windows();
                }
                cx.notify();
            }
            // The setting-off card's Turn it on: saved like the Accounts page's switch.
            ImportChatsCommand::TurnOnOutsideChats => {
                app.handle_gpui_app_modal_update_settings_patch_message(
                    &serde_json::json!({
                        "patch": { "readChatsOutsideGhostex": true },
                        "source": "importChats",
                        "type": "updateSettingsPatch",
                    }),
                    cx,
                );
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::ImportChats,
            IMPORT_CHATS_MODAL_WIDTH,
            IMPORT_CHATS_MODAL_INITIAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiImportChatsWindow::new(palette, host, window, cx)),
            cx,
        );
    }
}
