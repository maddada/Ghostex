use super::*;
use cef::ImplDownloadItem as _;

/// Opens the page's DevTools as a window of its own.
///
/// CDXC:Browser 2026-12-10 DECISION:
/// User picked "Separate window everywhere" (Q1209) after Inspect / Toggle DevTools quit the app in
/// 12.14.0 and 12.15.0 (#1507, #1540); supersedes the 2026-12-08 "DevTools beside the page" decision
/// in docked_devtools.rs. CEF 158 builds every DevTools through Chrome's DevTools window
/// (chrome_browser_delegate.cc), which refuses a parent view or a windowless page ("Parent window
/// handle not supported for this DevTools window") and on macOS then fails a CHECK, so DevTools
/// never docks; do not pass it a child or windowless `WindowInfo` again.
pub(crate) fn show_browser_dev_tools(
    browser: Option<&mut cef::Browser>,
    inspect_element_at: Option<&cef::Point>,
) -> bool {
    let Some(browser) = browser else {
        return false;
    };
    show_browser_dev_tools_window(browser, inspect_element_at)
}

/// DevTools as a window of its own, as it always opened before it docked beside the page.
fn show_browser_dev_tools_window(
    browser: &cef::Browser,
    inspect_element_at: Option<&cef::Point>,
) -> bool {
    let Some(host) = browser.host() else {
        return false;
    };
    let window_info = cef::WindowInfo {
        window_name: cef::CefString::from("Chromium DevTools"),
        ..Default::default()
    };
    let browser_settings = cef::BrowserSettings::default();
    let mut devtools_client = Some(GhostexGpuiCefClient::new(
        Some(GhostexGpuiLifeSpanHandler::new(
            None,
            None,
            None,
            true,
            false,
            StdRc::new(Cell::new(false)),
        )),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(GhostexGpuiCefFocusHandler::new()),
        None,
        None,
        None,
        StdRc::new(Cell::new(false)),
        None,
        None,
    ));
    host.show_dev_tools(
        Some(&window_info),
        devtools_client.as_mut(),
        Some(&browser_settings),
        inspect_element_at,
    );
    true
}

wrap_task! {
    pub(crate) struct GhostexRegisterDevToolsNativeView {
        browser: cef::Browser,
    }

    impl Task {
        fn execute(&self) {
            let Some(host) = self.browser.host() else {
                return;
            };
            let native_view = platform::native_view_ptr(host.window_handle());
            platform::prepare_native_view_for_focus(native_view);
            register_native_view_browser(native_view, &self.browser, false, false);
            /*
            CDXC:FocusRouting 2026-07-15:
            OnAfterCreated precedes native DevTools window attachment on macOS,
            so its host handle can still be null. A CEF UI task runs after that
            creation callback, at which point the final native root can be
            registered before the explicit OS/Chromium focus grant. This keeps
            Copy/Paste on DevTools' real responder chain without broad routing.
            */
            #[cfg(target_os = "macos")]
            platform::activate_native_view_window(native_view);
            let explicit_focus_granted = platform::focus_native_view(native_view);
            if explicit_focus_granted {
                host.set_focus(1);
            }
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.nativeViewBrowserRegistered",
                serde_json::json!({
                    "browserId": self.browser.identifier(),
                    "isPopup": self.browser.is_popup() != 0,
                    "nativeViewWasNull": native_view.is_null(),
                    "explicitFocusGranted": explicit_focus_granted,
                }),
            );
        }
    }
}

fn context_menu_link_url(params: &ContextMenuParams) -> Option<String> {
    let unfiltered = params.unfiltered_link_url();
    let mut url = CefString::from(&unfiltered).to_string();
    if url.trim().is_empty() {
        let filtered = params.link_url();
        url = CefString::from(&filtered).to_string();
    }
    let url = url.trim();
    (!url.is_empty()).then(|| url.to_string())
}

fn context_menu_image_url(params: &ContextMenuParams) -> Option<String> {
    if params.media_type() != ContextMenuMediaType::IMAGE {
        return None;
    }
    let source = params.source_url();
    let url = CefString::from(&source).to_string();
    let url = url.trim();
    (!url.is_empty()).then(|| url.to_string())
}

/*
CDXC:ContextMenus 2026-10-05 WHY:
Alloy-style CEF (the only style a child-view browser can use) builds a page menu of Back, Forward, Print and View page source, with no link or image entries, so Browser pages get the Chrome link/image commands here. They go at the top in Chrome's order and only on Browser pages (the surfaces with a page metadata handler), which also own the clipboard route and the download handler that Save needs.
*/
fn insert_browser_page_context_menu_items(
    params: &ContextMenuParams,
    model: &MenuModel,
    can_open_tabs: bool,
) {
    let mut items: Vec<Option<(c_int, &str)>> = Vec::new();
    if let Some(link_url) = context_menu_link_url(params) {
        if crate::app::slack_links::page_menu_offers(&link_url) {
            items.push(Some((
                CEF_CONTEXT_MENU_OPEN_LINK_SLACK_COMMAND_ID,
                crate::app::slack_links::open_in_slack_row(),
            )));
        }
        if can_open_tabs {
            items.push(Some((
                CEF_CONTEXT_MENU_APP_OPEN_LINK_NEW_TAB_COMMAND_ID,
                "Open link in new tab",
            )));
        }
        if crate::app::link_menu::link_opens_in_default_browser(&link_url) {
            items.push(Some((
                CEF_CONTEXT_MENU_OPEN_LINK_DEFAULT_BROWSER_COMMAND_ID,
                crate::app::link_menu::OPEN_LINK_IN_DEFAULT_BROWSER,
            )));
        }
        items.push(Some((
            CEF_CONTEXT_MENU_SAVE_LINK_AS_COMMAND_ID,
            "Save link as...",
        )));
        items.push(Some((
            CEF_CONTEXT_MENU_COPY_LINK_ADDRESS_COMMAND_ID,
            "Copy link address",
        )));
    }
    if context_menu_image_url(params).is_some() {
        if !items.is_empty() {
            items.push(None);
        }
        if can_open_tabs {
            items.push(Some((
                CEF_CONTEXT_MENU_OPEN_IMAGE_NEW_TAB_COMMAND_ID,
                "Open image in new tab",
            )));
        }
        items.push(Some((
            CEF_CONTEXT_MENU_SAVE_IMAGE_AS_COMMAND_ID,
            "Save image as...",
        )));
        items.push(Some((CEF_CONTEXT_MENU_COPY_IMAGE_COMMAND_ID, "Copy image")));
        items.push(Some((
            CEF_CONTEXT_MENU_COPY_IMAGE_ADDRESS_COMMAND_ID,
            "Copy image address",
        )));
    }
    if items.is_empty() {
        return;
    }
    let had_default_items = model.count() > 0;
    for (index, item) in items.iter().enumerate() {
        match item {
            Some((command_id, label)) => {
                model.insert_item_at(index, *command_id, Some(&CefString::from(*label)));
            }
            None => {
                model.insert_separator_at(index);
            }
        }
    }
    if had_default_items {
        model.insert_separator_at(items.len());
    }
}

fn start_browser_download(browser: Option<&mut cef::Browser>, url: &str) -> c_int {
    let Some(host) = browser.and_then(|browser| browser.host()) else {
        return 0;
    };
    host.start_download(Some(&CefString::from(url)));
    1
}

wrap_download_image_callback! {
    pub(crate) struct GhostexGpuiCopyImageCallback {
        page_metadata_handler: BrowserPageMetadataHandler,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _image_url: Option<&CefString>,
            _http_status_code: c_int,
            image: Option<&mut cef::Image>,
        ) {
            /*
            CDXC:ContextMenus 2026-12-05 WHY:
            Copy image never put anything on the clipboard (user, in a Live page window: "click on copy image that doesn't work tried a lot and always fails"). CEF's C API refuses `get_as_png` when its pixel width and height outputs are missing and returns nothing, so asking with `None` for them made every downloaded picture look unreadable, and the copy then gave up without a word. The outputs are passed now, and a picture that cannot be had says so where "Copied!" would show.
            */
            let (mut pixel_width, mut pixel_height) = (0, 0);
            let png = image.and_then(|image| {
                image.as_png(1.0, 1, Some(&mut pixel_width), Some(&mut pixel_height))
            });
            let bytes = png.and_then(|png| {
                let mut bytes = vec![0; png.size()];
                (!bytes.is_empty() && png.data(Some(&mut bytes), 0) == bytes.len())
                    .then_some(bytes)
            });
            let Some(bytes) = bytes else {
                (self.page_metadata_handler)(BrowserPageMetadataEvent::CopyFailed(
                    "Couldn't copy the image",
                ));
                return;
            };
            (self.page_metadata_handler)(BrowserPageMetadataEvent::CopyToClipboard(
                gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    bytes,
                )),
            ));
        }
    }
}

wrap_download_handler! {
    pub(crate) struct GhostexGpuiDownloadHandler {
        browser_pane: bool,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut cef::Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> c_int {
            1
        }

        fn on_before_download(
            &self,
            browser: Option<&mut cef::Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> c_int {
            let Some(callback) = callback else {
                return 0;
            };
            /*
            CDXC:Browser 2026-10-05 WHY:
            Alloy-style CEF cancels every download when the client has no download handler, so Save image/link as... and page downloads never reached disk. Every download asks where to save, starting in the user's Downloads folder with the page's suggested name.

            CDXC:Browser 2026-12-29 WHY:
            Only Browser panes had this handler, so Download on a sound or video in Files (the browser's own player) did nothing and said nothing. Every page has it now. A page an agent made could then open save dialogs by itself, so outside a Browser pane, and for all but ordinary web pages inside one (`pane_download_needs_press`), a download needs a real press on that page, and each press gives one (`press_allows_download`, both in hidden_page_dialogs.rs). A tab that shows no page yet: tab_downloads.rs.
            */
            let suggested_name = suggested_name
                .map(|name| name.to_string())
                .unwrap_or_default();
            let suggested_name =
                crate::app::helpers::download_names::safe_file_name(&suggested_name);
            let download_path = std::env::home_dir()
                .map(|home| home.join("Downloads").join(&suggested_name))
                .unwrap_or_else(|| PathBuf::from(&suggested_name));
            // A page that is not on screen asks where to save once it is shown
            // (hidden_page_dialogs.rs).
            let download_id = download_item.as_ref().map(|item| item.id()).unwrap_or(0);
            if let Some(browser) = browser {
                if browser_is_closing_for_download(browser.identifier()) {
                    return 0;
                }
                let address = download_item
                    .map(|item| CefString::from(&item.original_url()).to_string())
                    .unwrap_or_default();
                let needs_press = !self.browser_pane
                    || (!app_load_allows_download(browser, &address)
                        && pane_download_needs_press(browser));
                if needs_press && !press_allows_download(browser) {
                    return 0;
                }
                match hold_hidden_page_download(browser, download_id, callback, &download_path) {
                    HeldDownload::NotHidden => {}
                    HeldDownload::Held => return 1,
                    HeldDownload::Refused => return 0,
                }
                continue_download_with_dialog(
                    browser.identifier(),
                    download_id,
                    callback,
                    &download_path,
                );
                return 1;
            }
            callback.cont(
                Some(&CefString::from(download_path.to_string_lossy().as_ref())),
                1,
            );
            1
        }

        fn on_download_updated(
            &self,
            browser: Option<&mut cef::Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let (Some(browser), Some(item)) = (browser, download_item) else {
                return;
            };
            if note_download_updated(
                browser.identifier(),
                item.id(),
                item.is_in_progress() != 0,
            ) && let Some(callback) = callback
            {
                callback.cancel();
            }
        }
    }
}

/// What a page context-menu command needs from the right-click, copied out of CEF's params
/// (which may not be kept past the callback).
#[derive(Clone, Default)]
struct BrowserContextMenuTarget {
    link_url: Option<String>,
    image_url: Option<String>,
    x: c_int,
    y: c_int,
    misspelled_word: String,
}

impl BrowserContextMenuTarget {
    fn from_params(params: &ContextMenuParams) -> Self {
        Self {
            link_url: context_menu_link_url(params),
            image_url: context_menu_image_url(params),
            x: params.xcoord(),
            y: params.ycoord(),
            misspelled_word: CefString::from(&params.misspelled_word()).to_string(),
        }
    }
}

// CEF's built-in command ids (cef_menu_id_t) that Ghostex's page menu keeps.
const MENU_ID_BACK: c_int = crate::app::helpers::web_bridge_types::PAGE_MENU_BACK_COMMAND_ID;
const MENU_ID_FORWARD: c_int = crate::app::helpers::web_bridge_types::PAGE_MENU_FORWARD_COMMAND_ID;
const MENU_ID_RELOAD: c_int = 102;
const MENU_ID_UNDO: c_int = 110;
const MENU_ID_REDO: c_int = 111;
const MENU_ID_CUT: c_int = 112;
const MENU_ID_COPY: c_int = 113;
const MENU_ID_PASTE: c_int = 114;
const MENU_ID_SELECT_ALL: c_int = 117;
const MENU_ID_SPELLCHECK_SUGGESTION_0: c_int = 200;
const MENU_ID_SPELLCHECK_SUGGESTION_LAST: c_int = 204;
const MENU_ID_ADD_TO_DICTIONARY: c_int = 206;

/// The label Ghostex's menu shows for a row of CEF's model, or `None` to leave the row out
/// (Print, View page source, Delete, Paste and match style, No spelling suggestions).
fn browser_context_menu_label(command_id: c_int, cef_label: &str) -> Option<String> {
    let fixed = match command_id {
        MENU_ID_BACK => "Back",
        MENU_ID_FORWARD => "Forward",
        MENU_ID_RELOAD => "Reload",
        MENU_ID_UNDO => "Undo",
        MENU_ID_REDO => "Redo",
        MENU_ID_CUT => "Cut",
        MENU_ID_COPY => "Copy",
        MENU_ID_PASTE => "Paste",
        MENU_ID_SELECT_ALL => "Select all",
        MENU_ID_ADD_TO_DICTIONARY => "Add to dictionary",
        MENU_ID_SPELLCHECK_SUGGESTION_0..=MENU_ID_SPELLCHECK_SUGGESTION_LAST
        | CEF_CONTEXT_MENU_INSPECT_ELEMENT_COMMAND_ID
        | CEF_CONTEXT_MENU_APP_OPEN_LINK_NEW_TAB_COMMAND_ID
        | CEF_CONTEXT_MENU_OPEN_LINK_DEFAULT_BROWSER_COMMAND_ID
        | CEF_CONTEXT_MENU_OPEN_LINK_SLACK_COMMAND_ID
        | CEF_CONTEXT_MENU_SAVE_LINK_AS_COMMAND_ID
        | CEF_CONTEXT_MENU_COPY_LINK_ADDRESS_COMMAND_ID
        | CEF_CONTEXT_MENU_OPEN_IMAGE_NEW_TAB_COMMAND_ID
        | CEF_CONTEXT_MENU_SAVE_IMAGE_AS_COMMAND_ID
        | CEF_CONTEXT_MENU_COPY_IMAGE_COMMAND_ID
        | CEF_CONTEXT_MENU_COPY_IMAGE_ADDRESS_COMMAND_ID => {
            let label = cef_label.replace('&', "");
            return (!label.trim().is_empty()).then_some(label);
        }
        _ => return None,
    };
    Some(fixed.to_string())
}

/// The rows of CEF's finished model that Ghostex's menu shows, with Reload added after Forward
/// (Alloy's page menu has none).
fn browser_context_menu_entries(model: &MenuModel) -> Vec<BrowserPageContextMenuEntry> {
    let mut entries = Vec::new();
    for index in 0..model.count() {
        let item_type = model.type_at(index);
        if item_type == cef::MenuItemType::SEPARATOR {
            entries.push(BrowserPageContextMenuEntry::Separator);
            continue;
        }
        if item_type != cef::MenuItemType::COMMAND || model.is_visible_at(index) == 0 {
            continue;
        }
        let command_id = model.command_id_at(index);
        let cef_label = CefString::from(&model.label_at(index)).to_string();
        let Some(label) = browser_context_menu_label(command_id, &cef_label) else {
            continue;
        };
        entries.push(BrowserPageContextMenuEntry::Item {
            command_id,
            label,
            enabled: model.is_enabled_at(index) != 0,
        });
        if command_id == MENU_ID_FORWARD {
            entries.push(BrowserPageContextMenuEntry::Item {
                command_id: MENU_ID_RELOAD,
                label: "Reload".to_string(),
                enabled: true,
            });
        }
    }
    entries
}

/// Leaves only what acts on the text, link or picture clicked in a Live page's menu, wherever the
/// page shows. An emptied model shows no menu.
///
/// CDXC:ContextMenus 2026-12-26 DECISION:
/// User: "can we please remove the inspect element and reload from live pages basically / we can have reload under more under the 3 dots at the top but inspect element kind of useless". Both are gone also with Show debug UI controls on; a developer opens the page with Open in browser and inspects it there. Reload is in More (gx-chat-core `extras/page_menu.rs`). Browser panes keep both. Supersedes the 2026-12-15 decision, whose check was in the Live page window only: the Inbox, a chat's Catch up and the Files view show CEF's own menu over a page and kept Inspect Element.
fn trim_live_page_menu(model: &MenuModel) {
    for index in (0..model.count()).rev() {
        let kind = model.type_at(index);
        let command_id = model.command_id_at(index);
        // Back and Forward would only ever show disabled: a Live page never navigates.
        let acts_on_page = matches!(command_id, MENU_ID_BACK | MENU_ID_FORWARD | MENU_ID_RELOAD);
        let label = CefString::from(&model.label_at(index)).to_string();
        let dropped = kind == cef::MenuItemType::COMMAND
            && (acts_on_page || browser_context_menu_label(command_id, &label).is_none());
        // A separator stays only between two rows; what is below it is done by now.
        let loose = kind == cef::MenuItemType::SEPARATOR
            && (index + 1 == model.count()
                || index == 0
                || model.type_at(index + 1) == cef::MenuItemType::SEPARATOR);
        if dropped || loose {
            model.remove_at(index);
        }
    }
    if model.count() > 0 && model.type_at(0) == cef::MenuItemType::SEPARATOR {
        model.remove_at(0);
    }
}

/// Runs one page context-menu command on `browser`; returns whether it was handled.
fn run_browser_context_menu_command(
    browser: &cef::Browser,
    frame: Option<&Frame>,
    target: &BrowserContextMenuTarget,
    command_id: c_int,
    label: &str,
    popup_open_handler: Option<&BrowserPopupOpenHandler>,
    page_metadata_handler: Option<&BrowserPageMetadataHandler>,
) -> bool {
    let copy_text = |text: String| -> bool {
        let Some(handler) = page_metadata_handler else {
            return false;
        };
        handler(BrowserPageMetadataEvent::CopyToClipboard(
            gpui::ClipboardItem::new_string(text),
        ));
        true
    };
    // Editing and navigation act on the page, which gave its keyboard to the menu.
    let focus_page = || {
        if let Some(host) = browser.host() {
            let view = host_view_key(&host);
            if is_windowless_view_key(view) || platform::focus_native_view(view) {
                host.set_focus(1);
            }
        }
    };
    let edit = |command: fn(&Frame)| -> bool {
        let Some(frame) = frame else {
            return false;
        };
        focus_page();
        command(frame);
        true
    };
    match command_id {
        CEF_CONTEXT_MENU_INSPECT_ELEMENT_COMMAND_ID => {
            let point = cef::Point {
                x: target.x,
                y: target.y,
            };
            show_browser_dev_tools(Some(&mut browser.clone()), Some(&point))
        }
        MENU_ID_BACK => {
            focus_page();
            browser.go_back();
            true
        }
        MENU_ID_FORWARD => {
            focus_page();
            browser.go_forward();
            true
        }
        MENU_ID_RELOAD => {
            focus_page();
            browser.reload();
            true
        }
        MENU_ID_UNDO => edit(|frame| frame.undo()),
        MENU_ID_REDO => edit(|frame| frame.redo()),
        MENU_ID_CUT => edit(|frame| frame.cut()),
        MENU_ID_COPY => edit(|frame| frame.copy()),
        MENU_ID_PASTE => edit(|frame| frame.paste()),
        MENU_ID_SELECT_ALL => edit(|frame| frame.select_all()),
        MENU_ID_SPELLCHECK_SUGGESTION_0..=MENU_ID_SPELLCHECK_SUGGESTION_LAST => {
            let Some(host) = browser.host() else {
                return false;
            };
            focus_page();
            host.replace_misspelling(Some(&CefString::from(label)));
            true
        }
        MENU_ID_ADD_TO_DICTIONARY => {
            let Some(host) = browser.host() else {
                return false;
            };
            host.add_word_to_dictionary(Some(&CefString::from(target.misspelled_word.as_str())));
            true
        }
        CEF_CONTEXT_MENU_OPEN_LINK_NEW_TAB_COMMAND_ID
        | CEF_CONTEXT_MENU_OPEN_LINK_NEW_WINDOW_COMMAND_ID
        | CEF_CONTEXT_MENU_APP_OPEN_LINK_NEW_TAB_COMMAND_ID
        | CEF_CONTEXT_MENU_OPEN_IMAGE_NEW_TAB_COMMAND_ID => {
            let url = if command_id == CEF_CONTEXT_MENU_OPEN_IMAGE_NEW_TAB_COMMAND_ID {
                target.image_url.clone()
            } else {
                target.link_url.clone()
            };
            let (Some(popup_open_handler), Some(url)) = (popup_open_handler, url) else {
                return false;
            };
            popup_open_handler(url, BrowserPopupPlacement::Selected);
            true
        }
        CEF_CONTEXT_MENU_OPEN_LINK_SLACK_COMMAND_ID => target
            .link_url
            .as_deref()
            .is_some_and(crate::app::slack_links::open_from_page_menu),
        CEF_CONTEXT_MENU_OPEN_LINK_DEFAULT_BROWSER_COMMAND_ID => {
            match (popup_open_handler, target.link_url.clone()) {
                (Some(open), Some(url))
                    if crate::app::helpers::gpui_terminal_link_is_web_url(&url) =>
                {
                    open(url, BrowserPopupPlacement::DefaultBrowser);
                    true
                }
                (_, Some(url)) => crate::app::link_menu::open_link_in_default_browser(&url),
                (_, None) => false,
            }
        }
        CEF_CONTEXT_MENU_SAVE_LINK_AS_COMMAND_ID | CEF_CONTEXT_MENU_SAVE_IMAGE_AS_COMMAND_ID => {
            let url = if command_id == CEF_CONTEXT_MENU_SAVE_LINK_AS_COMMAND_ID {
                target.link_url.as_deref()
            } else {
                target.image_url.as_deref()
            };
            let Some(url) = url else {
                return false;
            };
            // The choice in the menu is the press, however long the menu was open.
            if let Some(host) = browser.host() {
                note_real_user_press(host_view_key(&host));
            }
            start_browser_download(Some(&mut browser.clone()), url) != 0
        }
        CEF_CONTEXT_MENU_COPY_LINK_ADDRESS_COMMAND_ID => {
            target.link_url.clone().is_some_and(copy_text)
        }
        CEF_CONTEXT_MENU_COPY_IMAGE_ADDRESS_COMMAND_ID => {
            target.image_url.clone().is_some_and(copy_text)
        }
        CEF_CONTEXT_MENU_COPY_IMAGE_COMMAND_ID => {
            let (Some(url), Some(handler), Some(host)) = (
                target.image_url.as_deref(),
                page_metadata_handler.cloned(),
                browser.host(),
            ) else {
                return false;
            };
            let mut callback = GhostexGpuiCopyImageCallback::new(handler);
            host.download_image(Some(&CefString::from(url)), 0, 0, 0, Some(&mut callback));
            true
        }
        _ => false,
    }
}

wrap_context_menu_handler! {
    pub(crate) struct GhostexGpuiContextMenuHandler {
        popup_open_handler: Option<BrowserPopupOpenHandler>,
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        live_page: bool,
    }

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            browser: Option<&mut cef::Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            let Some(model) = model else {
                return;
            };
            if self.page_metadata_handler.is_some()
                && let Some(params) = params.as_deref()
            {
                insert_browser_page_context_menu_items(
                    params,
                    model,
                    self.popup_open_handler.is_some(),
                );
            }
            /*
            CDXC:ContextMenus 2026-07-10:
            Match the production macOS CEF browser menu by preserving CEF's
            normal page/edit/link commands and appending one real Inspect
            Element command. Surfaces other than Browser pages keep this as
            Chromium-owned menu UI; Browser pages show these rows in Ghostex's
            own menu (below). A Live page has no Inspect Element
            (`trim_live_page_menu`).
            */
            if self.live_page {
                trim_live_page_menu(model);
            } else {
                if model.count() > 0 {
                    model.add_separator();
                }
                model.add_item(
                    CEF_CONTEXT_MENU_INSPECT_ELEMENT_COMMAND_ID,
                    Some(&CefString::from("Inspect Element")),
                );
            }
            /*
            CDXC:ContextMenus 2026-11-16 DECISION:
            User: right-clicking a browser pane should open "a regular small context menu, not this dumb huge white one". On Linux CEF's own menu is an X11 window that Hyprland managed like any new window (1100x760, white, away from the click), so Browser pages (the surfaces with a page metadata handler) show the rows of CEF's model in Ghostex's own GPUI context menu at the click instead, on every platform so the menu matches the app's other right-click menus. Clearing the model is CEF's documented way to show no menu of its own, and it leaves no CEF menu waiting on a callback; the chosen row runs through CEF's browser, frame and host calls (`run_browser_context_menu_command`). Other CEF surfaces keep CEF's menu.
            */
            let (Some(handler), Some(browser), Some(params)) =
                (self.page_metadata_handler.as_ref(), browser, params.as_deref())
            else {
                return;
            };
            let entries = browser_context_menu_entries(model);
            model.clear();
            if entries.is_empty() {
                return;
            }
            let target = BrowserContextMenuTarget::from_params(params);
            let browser = browser.clone();
            let frame = frame.map(|frame| frame.clone());
            let labels = entries
                .iter()
                .filter_map(|entry| match entry {
                    BrowserPageContextMenuEntry::Item {
                        command_id, label, ..
                    } => Some((*command_id, label.clone())),
                    BrowserPageContextMenuEntry::Separator => None,
                })
                .collect::<HashMap<_, _>>();
            let popup_open_handler = self.popup_open_handler.clone();
            let page_metadata_handler = self.page_metadata_handler.clone();
            let (x, y) = (target.x as f32, target.y as f32);
            handler(BrowserPageMetadataEvent::ContextMenuRequested(
                BrowserPageContextMenu {
                    x,
                    y,
                    entries,
                    run: StdRc::new(move |command_id| {
                        run_browser_context_menu_command(
                            &browser,
                            frame.as_ref(),
                            &target,
                            command_id,
                            labels.get(&command_id).map_or("", String::as_str),
                            popup_open_handler.as_ref(),
                            page_metadata_handler.as_ref(),
                        );
                    }),
                },
            ));
        }

        fn on_context_menu_command(
            &self,
            browser: Option<&mut cef::Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            command_id: c_int,
            _event_flags: EventFlags,
        ) -> c_int {
            // Only surfaces that keep CEF's own menu get here; Browser pages run their commands
            // from Ghostex's menu. CEF's built-in ids keep CEF's default handling.
            if command_id < CEF_CONTEXT_MENU_INSPECT_ELEMENT_COMMAND_ID {
                return 0;
            }
            let (Some(browser), Some(params)) = (browser, params.as_deref()) else {
                return 0;
            };
            run_browser_context_menu_command(
                browser,
                frame.as_deref(),
                &BrowserContextMenuTarget::from_params(params),
                command_id,
                "",
                self.popup_open_handler.as_ref(),
                self.page_metadata_handler.as_ref(),
            ) as c_int
        }
    }
}

wrap_find_handler! {
    pub(crate) struct GhostexGpuiFindHandler {
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        find_sink: BrowserFindSink,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            _browser: Option<&mut cef::Browser>,
            _identifier: c_int,
            match_count: c_int,
            _selection_rect: Option<&cef::Rect>,
            active_match_ordinal: c_int,
            final_update: c_int,
        ) {
            if let Some(handler) = &self.page_metadata_handler {
                handler(BrowserPageMetadataEvent::FindResult {
                    match_count,
                    active_match_ordinal,
                    final_update: final_update != 0,
                });
                return;
            }
            let callbacks = self.find_sink.borrow().clone();
            if let Some(callbacks) = callbacks {
                (callbacks.result)(match_count, active_match_ordinal, final_update != 0);
            }
        }
    }
}

wrap_life_span_handler! {
    pub(crate) struct GhostexGpuiLifeSpanHandler {
        popup_open_handler: Option<BrowserPopupOpenHandler>,
        // A Code page's window route (app/workarea/code_windows.rs): every popup goes to it and
        // none ever opens natively, sign-in style or not.
        code_window_popup_handler: Option<BrowserPopupOpenHandler>,
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        register_created_native_view: bool,
        // Sandboxed extension pages (`sidebar.page`, `web` blocks): refuse every popup, sign-in
        // popup, and external-app scheme launch (`mailto:`, `slack://`, etc.) unconditionally.
        sandboxed: bool,
        app_initiated_close: StdRc<Cell<bool>>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut cef::Browser>) {
            if !self.register_created_native_view {
                return;
            }
            let Some(browser) = browser else {
                return;
            };
            let mut task = GhostexRegisterDevToolsNativeView::new(browser.clone());
            post_task(ThreadId::UI, Some(&mut task));
        }

        fn do_close(&self, browser: Option<&mut cef::Browser>) -> c_int {
            if browser
                .as_ref()
                .is_some_and(|browser| browser_is_closing_for_download(browser.identifier()))
            {
                return 1;
            }
            /*
            CDXC:CefRuntime 2026-12-09 WHY:
            A windowless page has no window for CEF to close: returning 0 lets the close finish (the renderer exits), which is what `CefBrowser::drop` asks for. A close the page or DevTools asks for itself goes to the tab model first and is held (1), as below; the tab model then drops the page, which closes it for real.
            */
            let windowless = browser
                .as_ref()
                .and_then(|browser| browser.host())
                .is_some_and(|host| host.is_window_rendering_disabled() != 0);
            if windowless {
                if self.app_initiated_close.get() {
                    return 0;
                }
                if let Some(handler) = self.page_metadata_handler.as_ref() {
                    handler(BrowserPageMetadataEvent::CloseRequested);
                }
                return 1;
            }
            /*
            CDXC:Resources 2026-07-09:
            All GPUI CEF browsers are child NSViews inside app-owned GPUI
            windows. CEF's default DoClose flow (returning 0) sends a native
            close to the browser's top-level host window, so dropping any
            short-lived browser (e.g. the fresh-per-open titlebar Resources
            panel) closed the MAIN window and the quit-on-last-window hook
            then terminated the whole app. Return handled: browser teardown
            is fully owned by `CefBrowser::drop`, and the host GPUI window
            must never receive a close from CEF.

            CDXC:CefRuntime 2026-08-24:
            Returning handled here does NOT end the close on its own — per
            cef_life_span_handler.h the app must still complete it by
            proceeding with window/view-hierarchy tear-down, or the browser is
            left partially closed and its renderer process never exits. That
            step on macOS/Windows is `CefBrowser::drop` calling
            `platform::release_native_view`. Linux instead lets CEF close its
            own X11 child before releasing the embed host in on_before_close.

            CDXC:Browser 2026-08-21:
            DevTools Target.closeTarget and /json/close enter through this
            same CEF close request. Browser panes must hand that request back
            to the GPUI tab model before returning handled; otherwise CEF
            accepts the request but the app-owned pane remains. App-owned
            surface disposal is identified before native teardown and does
            not request a model close.
            */
            if !self.app_initiated_close.get()
                && let Some(handler) = self.page_metadata_handler.as_ref()
            {
                handler(BrowserPageMetadataEvent::CloseRequested);
            }
            // CEF's Linux CloseHostWindow sends WM_DELETE_WINDOW to its own
            // CefWindowX11, not the GPUI ancestor. Hold DoClose while phase 1 of
            // `linux_deferred_close` is still closing Aura's child window so a
            // duplicate close cannot trigger CefWindowX11::Close() early and
            // destroy the GLX drawable out from under the GPU process.
            #[cfg(target_os = "linux")]
            if (self.app_initiated_close.get()
                && !is_linux_deferred_close_pending(
                    browser.as_ref().map(|browser| browser.identifier()),
                ))
                || self.register_created_native_view
            {
                return 0;
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut cef::Browser>) {
            /*
            CDXC:CefRuntime 2026-07-11:
            The main-thread native-view registries (CEF_BROWSERS_BY_NATIVE_VIEW,
            HIDDEN_CEF_NATIVE_VIEWS, ACTIVE_CEF_NATIVE_VIEW) were cleaned up
            only by `CefBrowser::drop`, so a browser torn down by CEF itself
            (renderer crash, Chromium-destroyed window) left dangling entries.
            ACTIVE_CEF_NATIVE_VIEW is set on every mouseDown and later
            dereferenced as an NSView pointer by
            select_all_for_active_native_view, so a stale entry is a
            use-after-free. on_before_close is CEF's last callback before the
            browser window is destroyed and runs on the CEF UI thread, which
            is the main thread under the external message pump — the same
            thread that owns these thread_local registries.
            unregister_native_view_browser is idempotent, so the Drop path
            may run it again for app-initiated closes.
            */
            let Some(browser) = browser else {
                return;
            };
            site_prompts_browser_closed(browser.identifier());
            forget_app_load(browser.identifier());
            forget_download_close_guard(browser.identifier());
            #[cfg(target_os = "linux")]
            forget_linux_deferred_close(browser.identifier());
            let Some(host) = browser.host() else {
                return;
            };
            let native_view = host_view_key(&host);
            unregister_native_view_browser(native_view);
            #[cfg(target_os = "linux")]
            if !is_windowless_view_key(native_view) {
                platform::browser_native_close_finished(native_view);
            }
        }

        fn on_before_popup(
            &self,
            browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: c_int,
            popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            no_javascript_access: Option<&mut c_int>,
        ) -> c_int {
            /*
            CDXC:Browser 2026-06-22-07:14:
            Browser-mode target=_blank and window.open requests must stay inside the GPUI Browser workspace. Intercept CEF popup creation through cef-rs LifeSpanHandler, forward only the requested target URL to the shell tab model, and return handled so Chromium does not create a separate native CEF window.

            CDXC:Browser 2026-06-23-11:43:
            Match native macOS CEF popup policy: empty target URLs are handled here without dispatching a shell popup callback because there is no transferable URL/content and no fallback transfer path. Non-empty targets remain shell-owned Browser tab requests.

            CDXC:Browser 2026-10-23 SEE-ALSO: sign-in popups are the one exception, opened as their own native window so the page keeps its opener (sign_in_popup.rs).

            CDXC:CodeEditor 2026-10-25 WHY:
            A Code page's window route used to be passed as its popup handler, and having one is what lets the sign-in exception below open a native window: an external page opened with popup features, or a `display=popup` URL, escaped the rule that only the Code view's own origin becomes a window tab. A Code page carries no popup handler now, only `code_window_popup_handler`, so the exception never applies to it, and every request, `_blank` or NEW_POPUP, is decided by the Code route. Middle-click and Cmd/Ctrl-click on a link come through the request handler's `on_open_urlfrom_tab` instead, which `CefBrowser::new` gives the same Code route: without it CEF navigated the editor page itself to the link, own origin or not.
            */
            // A closing browser being navigated to `about:blank` during deferred close must never
            // open a popup or tab from `unload`/`pagehide` handlers (GitHub #1357).
            if self.app_initiated_close.get() {
                return 1;
            }
            // Sandboxed extension pages (Q1862) open no windows and no other apps.
            if self.sandboxed {
                if let Some(no_javascript_access) = no_javascript_access {
                    *no_javascript_access = 1;
                }
                return 1;
            }
            // A sign-in popup (OAuth, Google sign-in) opens as its own native window with its
            // opener intact (sign_in_popup.rs); only a Browser pane hands out popups.
            // A page that is not on screen gets no window of its own and nothing in front: its
            // popups, sign-in ones too, open as background tabs (hidden_page_dialogs.rs).
            let off_screen = browser
                .as_deref()
                .is_some_and(browser_is_off_screen);
            if self.popup_open_handler.is_some()
                && !off_screen
                && is_sign_in_popup(target_disposition, target_url)
                && let (Some(window_info), Some(client)) = (window_info, client)
            {
                return if prepare_sign_in_popup(window_info, client, popup_features) {
                    0
                } else {
                    1
                };
            }
            if let Some(no_javascript_access) = no_javascript_access {
                *no_javascript_access = 1;
            }
            let opener = browser.as_deref().cloned();
            if dispatch_external_app_popup(browser, target_url) {
                return 1;
            }

            if let (Some(popup_open_handler), Some(requested_url)) = (
                self.popup_open_handler
                    .as_ref()
                    .or(self.code_window_popup_handler.as_ref()),
                browser_popup_target_url_for_shell(target_url),
            ) {
                let placement = if off_screen {
                    BrowserPopupPlacement::Background
                } else {
                    BrowserPopupPlacement::Selected
                };
                note_tab_opened_by_page(opener.as_ref(), &requested_url);
                (popup_open_handler)(requested_url, placement);
            }
            1
        }
    }
}

wrap_display_handler! {
    pub(crate) struct GhostexGpuiDisplayHandler {
        // Browser pages' address, title and icon; other pages have none.
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        suppress_initial_about_blank: Cell<bool>,
        app_initiated_close: StdRc<Cell<bool>>,
        // The windowless page whose cursor the element shows; none for a windowed page, whose
        // view shows CEF's own cursor.
        view: Option<Arc<OffscreenView>>,
    }

    impl DisplayHandler {
        fn on_cursor_change(
            &self,
            _browser: Option<&mut cef::Browser>,
            _cursor: super::offscreen::CefCursorHandle,
            type_: cef::CursorType,
            _custom_cursor_info: Option<&cef::CursorInfo>,
        ) -> c_int {
            let Some(view) = self.view.as_ref() else {
                return 0;
            };
            view.set_cursor(cursor_style_for(type_));
            1
        }

        // A windowed page's view shows its own tooltips; a windowless one's are the element's
        // (app/element/page_tooltip.rs).
        fn on_tooltip(
            &self,
            _browser: Option<&mut cef::Browser>,
            text: Option<&mut CefString>,
        ) -> c_int {
            let Some(view) = self.view.as_ref() else {
                return 0;
            };
            view.set_tooltip(text.map(|text| text.to_string()));
            1
        }

        fn on_address_change(
            &self,
            browser: Option<&mut cef::Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if self.app_initiated_close.get() {
                return;
            }
            /*
            CDXC:Browser 2026-06-22-07:23:
            Browser-tab URL state must be driven by CEF's DisplayHandler rather than synthetic shell guesses. Forward only main-frame address changes to the GPUI tab model, where raw runtime URLs can update the active address field while persistence remains guarded by the existing sanitizer.
            */
            if let Some(frame) = frame
                && frame.is_main() == 0
            {
                return;
            }

            let url = url.map(CefString::to_string).unwrap_or_default();
            if let Some(browser) = browser
                && !url.is_empty()
                && !url.eq_ignore_ascii_case("about:blank")
            {
                forget_app_load(browser.identifier());
            }
            if self.suppress_initial_about_blank.get() {
                if url.eq_ignore_ascii_case("about:blank") {
                    return;
                }
                self.suppress_initial_about_blank.set(false);
            }
            if let Some(handler) = self.page_metadata_handler.as_ref() {
                handler(BrowserPageMetadataEvent::AddressChanged(url));
            }
        }

        fn on_title_change(&self, _browser: Option<&mut cef::Browser>, title: Option<&CefString>) {
            if self.app_initiated_close.get() {
                return;
            }
            /*
            CDXC:Browser 2026-06-22-07:23:
            Page titles may contain user-owned content, so CEF title callbacks may update only runtime tab-strip presentation. The GPUI shell-state writer must continue deriving restored titles from sanitized URLs instead of storing raw page titles.
            */
            let title = title.map(CefString::to_string).unwrap_or_default();
            if let Some(handler) = self.page_metadata_handler.as_ref() {
                handler(BrowserPageMetadataEvent::TitleChanged(title));
            }
        }

        fn on_favicon_urlchange(
            &self,
            _browser: Option<&mut cef::Browser>,
            icon_urls: Option<&mut cef::CefStringList>,
        ) {
            if self.app_initiated_close.get() {
                return;
            }
            /*
            CDXC:Browser 2026-06-22-09:11:
            CEF favicon URL callbacks are runtime browser metadata only. Forward a single representative non-empty URL so GPUI browser chrome and sidebar sessions can show favicon presence, but keep bitmap download/cache and shell-state persistence of favicon URLs out of this slice.
            */
            let representative_url = icon_urls.and_then(|icon_urls| {
                // `CefStringList::clone` changes a mutable borrowed list into a
                // non-iterable immutable wrapper in cef-rs. Move the callback's
                // borrowed wrapper out instead so the URLs CEF supplied remain
                // visible to the iterator for the lifetime of this callback.
                let icon_urls = std::mem::take(icon_urls);
                let urls = icon_urls
                    .into_iter()
                    .map(|url| url.trim().to_string())
                    .filter(|url| !url.is_empty())
                    .collect::<Vec<_>>();
                // The tab icon decodes bitmaps only, so a page that offers both (GitHub lists a
                // PNG beside its SVG) is represented by the one that can be drawn.
                let is_svg = |url: &String| {
                    url.split(['?', '#'])
                        .next()
                        .is_some_and(|path| path.to_ascii_lowercase().ends_with(".svg"))
                };
                urls.iter()
                    .find(|url| !is_svg(url))
                    .or_else(|| urls.first())
                    .cloned()
            });
            if let Some(handler) = self.page_metadata_handler.as_ref() {
                handler(BrowserPageMetadataEvent::FaviconUrlChanged(
                    representative_url,
                ));
            }
        }
    }
}

// Suppresses JavaScript dialogs (`beforeunload`, `alert`, `confirm`, `prompt`) only while
// a browser is undergoing an app-initiated deferred close (GitHub #1357), so navigating a
// closing page to `about:blank` cannot raise a ghost "Leave site?" alert. Normal pages leave
// every callback unhandled (`0`) and keep CEF's default dialog runner unchanged.
wrap_jsdialog_handler! {
    pub(crate) struct GhostexGpuiClosingJSDialogHandler {
        app_initiated_close: StdRc<Cell<bool>>,
    }

    impl JsdialogHandler {
        fn on_jsdialog(
            &self,
            _browser: Option<&mut cef::Browser>,
            _origin_url: Option<&CefString>,
            _dialog_type: JsdialogType,
            _message_text: Option<&CefString>,
            _default_prompt_text: Option<&CefString>,
            callback: Option<&mut JsdialogCallback>,
            _suppress_message: Option<&mut c_int>,
        ) -> c_int {
            if !self.app_initiated_close.get() {
                return 0;
            }
            if let Some(callback) = callback {
                callback.cont(0, None);
            }
            1
        }

        fn on_before_unload_dialog(
            &self,
            _browser: Option<&mut cef::Browser>,
            _message_text: Option<&CefString>,
            _is_reload: c_int,
            callback: Option<&mut JsdialogCallback>,
        ) -> c_int {
            if !self.app_initiated_close.get() {
                return 0;
            }
            if let Some(callback) = callback {
                callback.cont(1, None);
            }
            1
        }
    }
}

wrap_permission_handler! {
    pub(crate) struct GhostexGpuiPermissionHandler {
        trusted_clipboard_origin: Option<String>,
        media_access_handler: Option<BrowserMediaAccessHandler>,
        // The browser's CEF profile, where a Local Network Access answer is kept.
        profile: String,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> c_int {
            /*
            CDXC:Browser 2026-07-27:
            Only device microphone/camera requests are answered by the shell;
            desktop capture bits keep CEF's default deny so a mixed request can
            never grant screen capture as a side effect of a microphone
            decision. Surfaces without a media handler (sidebar and editor)
            also keep default handling.
            */
            let Some(handler) = self.media_access_handler.clone() else {
                return 0;
            };
            let kinds = BrowserMediaAccessKinds {
                microphone: requested_permissions
                    & MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw() as u32
                    != 0,
                camera: requested_permissions
                    & MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw() as u32
                    != 0,
            };
            if kinds.is_empty() {
                return 0;
            }
            let Some(callback) = callback else {
                return 0;
            };
            handler(BrowserMediaAccessRequest {
                requesting_origin: requesting_origin
                    .map(CefString::to_string)
                    .unwrap_or_default(),
                kinds,
                callback: Some(callback.clone()),
            });
            1
        }

        fn on_show_permission_prompt(
            &self,
            browser: Option<&mut cef::Browser>,
            prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> c_int {
            if (browser.as_deref()).is_some_and(|browser| page_is_waiting(browser.identifier()))
                && let Some(callback) = callback
            {
                callback.cont(PermissionRequestResult::DISMISS);
                return 1;
            }
            let requesting_origin = requesting_origin.map(CefString::to_string).unwrap_or_default();
            // Local Network Access (CDXC:Browser 2026-10-03 in site_requests.rs): asked in the app
            // when the prompt is for nothing else.
            let loopback_network = PermissionRequestTypes::LOOPBACK_NETWORK.get_raw() as u32;
            let local_network_current = PermissionRequestTypes::LOCAL_NETWORK.get_raw() as u32;
            let local_network_deprecated =
                PermissionRequestTypes::LOCAL_NETWORK_ACCESS_DEPRECATED.get_raw() as u32;
            let local_network = local_network_current | local_network_deprecated;
            if requested_permissions != 0
                && requested_permissions & !(loopback_network | local_network) == 0
            {
                let Some(callback) = callback else {
                    return 0;
                };
                let browser_id = browser.map(|browser| browser.identifier()).unwrap_or_default();
                dispatch_browser_site_request(BrowserSiteRequest::LocalNetworkAccess(
                    BrowserLocalNetworkAccessRequest {
                        origin: requesting_origin,
                        local_network: requested_permissions & local_network != 0,
                        profile: self.profile.clone(),
                        content_types: local_network_access_content_types(
                            requested_permissions & loopback_network != 0,
                            requested_permissions & local_network_current != 0,
                            requested_permissions & local_network_deprecated != 0,
                        ),
                        browser_id,
                        callback: Some(callback.clone()),
                        page_watch: SitePromptPageWatch::register(
                            browser_id,
                            Some(prompt_id),
                            None,
                        ),
                    },
                ));
                return 1;
            }
            // The app's own pages list the computer's fonts without a question
            // (CDXC:Browser 2026-10-25 in site_permissions.rs).
            if own_page_local_fonts_request(&self.profile, &requesting_origin, requested_permissions)
            {
                let Some(callback) = callback else {
                    return 0;
                };
                callback.cont(PermissionRequestResult::ACCEPT);
                return 1;
            }
            /*
            macOS `GhostexCEFBrowserClient::OnShowPermissionPrompt` parity: the
            embedded code-server's clipboard prompts are decided here, granted
            only when the request carries no other permission bits and the
            requesting origin matches this surface's trusted code-server origin.
            Embedded VS Code runs in CEF Alloy, whose default permission handling
            ignores clipboard prompts, so without this the code-server clipboard
            silently fails. Every other prompt is asked on the page
            (CDXC:Browser 2026-10-23 in site_permissions.rs).
            */
            let Some(callback) = callback else {
                return 0;
            };
            let clipboard_permission = PermissionRequestTypes::CLIPBOARD.get_raw() as u32;
            let Some(trusted_clipboard_origin) = self
                .trusted_clipboard_origin
                .as_deref()
                .filter(|_| requested_permissions & clipboard_permission != 0)
            else {
                let browser_id = browser.map(|browser| browser.identifier()).unwrap_or_default();
                dispatch_browser_site_request(BrowserSiteRequest::Permission(
                    BrowserSitePermissionRequest {
                        origin: requesting_origin,
                        profile: self.profile.clone(),
                        kinds: site_permission_kinds(requested_permissions),
                        browser_id,
                        callback: Some(callback.clone()),
                        page_watch: SitePromptPageWatch::register(
                            browser_id,
                            Some(prompt_id),
                            None,
                        ),
                    },
                ));
                return 1;
            };
            let unsupported_permissions = requested_permissions & !clipboard_permission;
            let should_accept = unsupported_permissions == 0
                && cef_origins_match(&requesting_origin, trusted_clipboard_origin);
            callback.cont(if should_accept {
                PermissionRequestResult::ACCEPT
            } else {
                PermissionRequestResult::DENY
            });
            1
        }

        fn on_dismiss_permission_prompt(
            &self,
            _browser: Option<&mut cef::Browser>,
            prompt_id: u64,
            _result: PermissionRequestResult,
        ) {
            local_network_prompt_dismissed(prompt_id);
        }
    }
}
