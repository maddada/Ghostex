//! `useExtensionsBrowserState` (packages/core-ui/extensions-modal/index.tsx (deleted 2026-10-01)): the installed list and
//! the catalog read from gxserver, the extension being shown on the detail page, the one waiting
//! for install consent, the operations in flight, the README and changelog of a Store entry, and
//! the extension icons (`extensionStaticAssetUrl`).
use super::super::super::fields::{Off, Wait, keep_answer, last_answer};
use super::super::super::store::{store_gxserver_rpc, store_http_get};
use super::ExtensionsTab;
use super::data::{
    CatalogEntry, InstalledExtension, catalog_asset_url, extension_static_asset_path,
    replace_installed, sort_installed,
};
use gpui::{App, Context, Image, ImageFormat};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// `fetch` has no time limit of its own; a download or an install can take a while.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
const STORE_CONTENT_TIMEOUT: Duration = Duration::from_secs(120);

/// `CatalogSnapshot`: the catalog and the URL its relative paths resolve against.
#[derive(Clone)]
pub(crate) struct CatalogSnapshot {
    pub(crate) entries: Vec<CatalogEntry>,
    pub(crate) url: String,
}

/// An extension icon: loading (with what an earlier visit settled — SVG bytes or no icon —
/// which stays until this read answers), the SVG bytes to mask with the icon colour, or nothing
/// to draw.
#[derive(Clone)]
pub(crate) enum IconSlot {
    Loading {
        known: bool,
        last: Option<Arc<[u8]>>,
    },
    Ready(Arc<[u8]>),
    Missing,
}

impl IconSlot {
    fn last_settled(key: &str) -> Option<Option<Arc<[u8]>>> {
        last_answer::<Option<Arc<[u8]>>>("extensions", None, &format!("icon:{key}"))
    }

    fn loading(key: &str) -> Self {
        match Self::last_settled(key) {
            Some(last) => Self::Loading { known: true, last },
            None => Self::Loading {
                known: false,
                last: None,
            },
        }
    }

    /// What reading the icon `key` brought. A failed read says nothing about it, so the last one
    /// stays.
    fn read(key: &str, answer: Result<Option<Vec<u8>>, String>) -> Self {
        let bytes: Option<Arc<[u8]>> = match answer {
            Ok(bytes) => {
                let bytes = bytes
                    .filter(|bytes| looks_like_svg(bytes))
                    .map(Arc::<[u8]>::from);
                keep_answer("extensions", None, &format!("icon:{key}"), bytes.clone());
                bytes
            }
            Err(_) => Self::last_settled(key).flatten(),
        };
        bytes.map_or(Self::Missing, Self::Ready)
    }

    /// What there is to draw now.
    fn drawn(&self) -> Option<Arc<[u8]>> {
        match self {
            Self::Ready(bytes) => Some(bytes.clone()),
            Self::Loading { last, .. } => last.clone(),
            Self::Missing => None,
        }
    }
}

/// A Store screenshot: its decoded image and size.
#[derive(Clone)]
pub(crate) enum ScreenshotSlot {
    Loading,
    Ready(Arc<Image>, f32, f32),
    Missing,
}

#[derive(Default)]
pub(crate) struct BrowserState {
    pub(crate) installed: Vec<InstalledExtension>,
    pub(crate) catalog: Option<CatalogSnapshot>,
    pub(crate) selected_installed: Option<String>,
    pub(crate) selected_store: Option<String>,
    /// The catalog entry waiting for install consent.
    pub(crate) consent: Option<String>,
    /// The consent card's "install its agent skill too" box is ticked.
    pub(crate) consent_skill: bool,
    /// A folder's extension waiting for install consent (Install from folder…).
    pub(crate) folder_install: Option<super::folder_install::FolderInstall>,
    pub(crate) pending: HashSet<String>,
    /// One of the two lists is on its way.
    pub(crate) loading: bool,
    pub(super) list_loading: bool,
    /// Why the installed list and the catalog couldn't be read; each stays until it was.
    list_error: Option<String>,
    catalog_error: Option<String>,
    catalog_loading: bool,
    /// `installed` is this visit's own answer: a form may be filled from it.
    pub(crate) fresh: bool,
    /// Since when this visit waits for it.
    wait: Wait,
    /// What went wrong with something that was pressed here.
    pub(crate) error: Option<String>,
    /// An install whose payload download failed, shown as a card with why and Try again
    /// (download_failure.rs).
    pub(crate) download_failure: Option<super::download_failure::DownloadFailure>,
    pub(crate) readme: Option<String>,
    pub(crate) changelog: Option<String>,
    pub(crate) loading_content: bool,
    content_generation: u64,
    load_generation: u64,
    pub(crate) icons: HashMap<String, IconSlot>,
    pub(crate) screenshots: HashMap<String, ScreenshotSlot>,
    /// The screenshots strip's sideways scroll and the axis its current swipe is locked to.
    pub(crate) screenshots_scroll: gpui::ScrollHandle,
    pub(crate) screenshots_wheel: super::super::super::super::native_modal_kit::StripWheelLock,
}

/// The lists an earlier visit read, for the first frame of the next one (fields/steady.rs).
type KnownLists = (Vec<InstalledExtension>, Option<CatalogSnapshot>);

/// The two answers of one read, which come in any order.
#[derive(Default)]
struct ListAnswers {
    list: Option<Result<Value, String>>,
    catalog: Option<Result<Value, String>>,
}

/// Keeps what the app asked at its start (`/api/listExtensions` and the cached
/// `/api/extensionsCatalog`), so the first visit begins with the real cards too: an installed one
/// can be higher than the room that waits for it. Without both, or when a visit read them since,
/// nothing changes.
pub(crate) fn know_extensions(list: Option<Value>, catalog: Option<Value>) {
    let (Some(list), Some(catalog)) = (list, catalog) else {
        return;
    };
    if last_answer::<KnownLists>("extensions", None, "lists").is_none() {
        // Kept as a visit keeps it, so nothing private stays.
        BrowserState::default().receive(&mut ListAnswers {
            list: Some(Ok(list)),
            catalog: Some(Ok(catalog)),
        });
    }
}

impl BrowserState {
    /// What an earlier visit read, until this one's read answers.
    pub(crate) fn last_known() -> Self {
        let (installed, catalog): KnownLists =
            last_answer("extensions", None, "lists").unwrap_or_default();
        Self {
            installed,
            catalog,
            ..Default::default()
        }
    }

    fn keep_lists(&self) {
        let installed = self.installed.iter();
        let installed = installed.map(InstalledExtension::without_private).collect();
        let lists: KnownLists = (installed, self.catalog.clone());
        keep_answer("extensions", None, "lists", lists);
    }

    /// Takes over what came of a read. The first time both lists show together; after that the
    /// installed one doesn't wait for the catalog, which comes over the network.
    fn receive(&mut self, answers: &mut ListAnswers) {
        let first = self.catalog.is_none();
        if first && (answers.list.is_none() || answers.catalog.is_none()) {
            return;
        }
        let failed = |error: String| {
            if error.trim().is_empty() {
                "Extensions could not be loaded.".to_string()
            } else {
                error
            }
        };
        if let Some(list) = answers.list.take() {
            self.list_loading = false;
            match list {
                Ok(list) => {
                    self.installed = (list["extensions"].as_array().into_iter().flatten())
                        .map(|raw| InstalledExtension { raw: raw.clone() })
                        .collect();
                    sort_installed(&mut self.installed);
                    self.fresh = true;
                    self.list_error = None;
                }
                Err(error) => {
                    self.list_error = Some(failed(error));
                    if first {
                        // On its own the catalog would offer what is installed.
                        answers.catalog = None;
                        self.catalog_loading = false;
                    }
                }
            }
        }
        if let Some(catalog) = answers.catalog.take() {
            self.catalog_loading = false;
            match catalog {
                Ok(catalog) => {
                    let entries = catalog["catalog"]["extensions"].as_array();
                    self.catalog = Some(CatalogSnapshot {
                        entries: (entries.into_iter().flatten())
                            .map(|raw| CatalogEntry { raw: raw.clone() })
                            .collect(),
                        url: catalog["url"].as_str().unwrap_or_default().to_string(),
                    });
                    self.catalog_error = None;
                }
                Err(error) => self.catalog_error = Some(failed(error)),
            }
        }
        self.loading = self.list_loading || self.catalog_loading;
        self.keep_lists();
    }

    /// gxserver didn't answer, so what the page shows is from an earlier visit.
    pub(crate) fn outdated(&self) -> bool {
        !self.fresh && self.list_error.is_some()
    }

    /// The page was opened: what it shows until its read answers is from an earlier visit.
    pub(crate) fn begin_visit(&mut self, cx: &Context<ExtensionsTab>) {
        self.wait = Wait::begin(cx);
        self.start_over();
    }

    /// Nothing is read yet. What waited too long already stays dimmed.
    fn start_over(&mut self) {
        self.fresh = false;
        self.list_error = None;
        self.catalog_error = None;
    }

    /// Whether a form filled from the installed list is off, until this visit's own list.
    pub(crate) fn waits(&self, cx: &App) -> Off {
        self.wait.off(self.fresh, self.outdated(), cx)
    }

    /// What couldn't be read is on its way again. The installed list doesn't wait for a slow
    /// catalog.
    pub(crate) fn reading_again(&self) -> bool {
        self.list_loading || (self.catalog_loading && self.list_error.is_none())
    }

    /// Why the lists couldn't be read.
    pub(crate) fn read_error(&self) -> Option<&String> {
        self.list_error.as_ref().or(self.catalog_error.as_ref())
    }

    /// Nothing can be changed on `id` now.
    pub(crate) fn locked(&self, id: &str) -> bool {
        self.pending.contains(id) || self.outdated()
    }

    /// Neither list was ever read: they are on their way, or they can't be read.
    pub(crate) fn unread(&self) -> bool {
        self.catalog.is_none() && (self.loading || self.read_error().is_some())
    }

    pub(crate) fn catalog_entries(&self) -> &[CatalogEntry] {
        self.catalog
            .as_ref()
            .map(|catalog| catalog.entries.as_slice())
            .unwrap_or(&[])
    }

    pub(crate) fn catalog_entry(&self, name: &str) -> Option<&CatalogEntry> {
        self.catalog_entries()
            .iter()
            .find(|entry| entry.name() == name)
    }

    pub(crate) fn installed_extension(&self, id: &str) -> Option<&InstalledExtension> {
        self.installed.iter().find(|extension| extension.id() == id)
    }

    /// `selectedInstalled`.
    pub(crate) fn selected_installed(&self) -> Option<&InstalledExtension> {
        self.selected_installed
            .as_deref()
            .and_then(|id| self.installed_extension(id))
    }

    /// `selectedStore`.
    pub(crate) fn selected_store(&self) -> Option<&CatalogEntry> {
        self.selected_store
            .as_deref()
            .and_then(|name| self.catalog_entry(name))
    }

    /// `detailOpen`.
    pub(crate) fn detail_open(&self) -> bool {
        self.selected_installed().is_some() || self.selected_store().is_some()
    }

    pub(crate) fn consent_entry(&self) -> Option<&CatalogEntry> {
        self.consent
            .as_deref()
            .and_then(|name| self.catalog_entry(name))
    }
}

/// The page's notice when an install left the extension's skill out (a name clash, skills.rs).
pub(crate) fn skill_left_out_message(reason: String) -> String {
    ghostex_i18n::tr_args(
        "Skill not installed. {reason} Ghostex left that one alone.",
        &[("reason", &ghostex_i18n::tr_sent(&reason))],
    )
}

fn rpc_error(error: String) -> String {
    if error.trim().is_empty() {
        "The extension operation failed.".to_string()
    } else {
        error
    }
}

impl ExtensionsTab {
    /// Whether this host can reach gxserver (`createExtensionsModalTransport()` returned one).
    pub(crate) fn has_transport(&self, cx: &gpui::App) -> bool {
        self.settings_store_ref(cx).request().gxserver_rpc_available
    }

    /// `load()`: the installed registry and the catalog, together.
    pub(crate) fn load_browser(&mut self, cx: &mut Context<Self>) {
        self.browser.error = None;
        self.read_lists(cx);
    }

    /// Reads again after the list couldn't be read. The page stays as it is, locked and with what
    /// went wrong, until the answer comes.
    pub(crate) fn try_again(&mut self, cx: &mut Context<Self>) {
        if self.browser.reading_again() {
            return;
        }
        self.read_lists(cx);
    }

    /// Says once over the window that the cards are locked, where the page has no line that could
    /// say so (`render_unread_line`).
    fn say_unread(&self, cx: &mut Context<Self>) {
        let on_staff_picks = self.page_tab(cx) == super::page_tabs::PageTab::StaffPicks
            && !self.store.read(cx).is_searching()
            && !self.browser.detail_open()
            && self.shown_machine.is_none();
        if !on_staff_picks || self.browser.catalog.is_none() {
            return;
        }
        let Some(error) = self.browser.read_error().cloned() else {
            return;
        };
        let title = "Extensions could not be loaded.";
        let detail = if error == title { "" } else { error.as_str() };
        self.store
            .update(cx, |store, cx| store.toast("error", title, detail, cx));
    }

    /// Something was changed on the page. A list still on its way may be from before that and
    /// would take the change back, so it is asked for again.
    pub(crate) fn installed_changed(&mut self, cx: &mut Context<Self>) {
        self.browser.keep_lists();
        if self.browser.list_loading {
            self.read_lists(cx);
        }
    }

    fn read_lists(&mut self, cx: &mut Context<Self>) {
        if !self.has_transport(cx) {
            return;
        }
        self.browser.loading = true;
        self.browser.list_loading = true;
        self.browser.catalog_loading = true;
        self.browser.load_generation += 1;
        let generation = self.browser.load_generation;
        let answers = Rc::new(RefCell::new(ListAnswers::default()));
        let this = cx.weak_entity();
        let finish = {
            let answers = answers.clone();
            move |cx: &mut gpui::App| {
                let _ = this.update(cx, |page, cx| {
                    if page.browser.load_generation == generation {
                        let knew = page.browser.outdated();
                        page.browser.receive(&mut answers.borrow_mut());
                        page.remember_cards(cx);
                        if !knew && page.browser.outdated() {
                            page.say_unread(cx);
                        }
                        cx.notify();
                    }
                });
            }
        };
        let store = self.store.clone();
        let finish = Rc::new(finish);
        {
            let answers = answers.clone();
            let finish = finish.clone();
            store_gxserver_rpc(
                &store,
                "/api/listExtensions",
                json!({}),
                LIST_TIMEOUT,
                move |result, cx| {
                    answers.borrow_mut().list = Some(result);
                    finish(cx);
                },
                cx,
            );
        }
        store_gxserver_rpc(
            &store,
            "/api/extensionsCatalog",
            json!({}),
            LIST_TIMEOUT,
            move |result, cx| {
                answers.borrow_mut().catalog = Some(result);
                finish(cx);
            },
            cx,
        );
        cx.notify();
    }

    /// `runForExtension(id, operation)`: marks the extension busy while `path` runs, applies the
    /// result with `apply`, and shows a failure in the page's error banner.
    fn run_for_extension(
        &mut self,
        id: String,
        path: &'static str,
        params: Value,
        timeout: Duration,
        apply: impl FnOnce(&mut ExtensionsTab, Value) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.browser.pending.insert(id.clone());
        self.browser.error = None;
        self.browser.download_failure = None;
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        let params_sent = params.clone();
        store_gxserver_rpc(
            &store,
            path,
            params,
            timeout,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.browser.pending.remove(&id);
                    match result {
                        Ok(value) => {
                            apply(page, value);
                            page.installed_changed(cx);
                        }
                        Err(error) => {
                            match super::download_failure::DownloadFailure::read(
                                &id,
                                path,
                                &params_sent,
                                &error,
                            ) {
                                Some(failure) => page.browser.download_failure = Some(failure),
                                None => page.browser.error = Some(rpc_error(error)),
                            }
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// `setExtensionState(extension, patch)`.
    pub(crate) fn set_extension_state(&mut self, id: String, patch: Value, cx: &mut Context<Self>) {
        if !self.has_transport(cx) {
            return;
        }
        let params = json!({ "id": id, "patch": patch });
        self.run_for_extension(
            id,
            "/api/updateExtensionState",
            params,
            LIST_TIMEOUT,
            |page, value| {
                if value["extension"].is_object() {
                    let extension = InstalledExtension {
                        raw: value["extension"].clone(),
                    };
                    // Turning it on could not put its skill back: say why, as an install does.
                    if let Some(reason) = extension.skill_left_out() {
                        page.browser.error = Some(skill_left_out_message(reason));
                    }
                    replace_installed(&mut page.browser.installed, extension);
                }
            },
            cx,
        );
    }

    /// `uninstallExtension(extension)`.
    pub(crate) fn uninstall_extension(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.has_transport(cx) {
            return;
        }
        let removed = id.clone();
        self.run_for_extension(
            id.clone(),
            "/api/uninstallExtension",
            json!({ "id": id }),
            LIST_TIMEOUT,
            move |page, _| {
                page.browser
                    .installed
                    .retain(|extension| extension.id() != removed);
                if page.browser.selected_installed.as_deref() == Some(removed.as_str()) {
                    page.browser.selected_installed = None;
                }
            },
            cx,
        );
    }

    /// `installExtension(entry)`, with what the consent dialog showed as the approval, so gxserver
    /// grants only the permissions listed there and refuses a payload that asks for more.
    pub(crate) fn install_extension(&mut self, name: String, cx: &mut Context<Self>) {
        if !self.has_transport(cx) {
            return;
        }
        let skill = self.browser.consent_skill;
        let approval = self.browser.consent_entry().map(|entry| {
            json!({
                "version": entry.version(),
                "permissions": entry.permissions(),
                "allowedHosts": entry.allowed_hosts(),
                "backgroundProcess": entry.runs_background_process(),
                "remoteUrl": entry.remote_url(),
                "skill": skill && entry.skill_name().is_some(),
            })
        });
        self.send_install(
            name.clone(),
            json!({ "id": name, "approval": approval }),
            cx,
        );
    }

    /// Sends `/api/installExtension` with `params` (the install, or its Try again after the
    /// download failed, with the same approval).
    pub(crate) fn send_install(&mut self, name: String, params: Value, cx: &mut Context<Self>) {
        if !self.has_transport(cx) {
            return;
        }
        self.run_for_extension(
            name,
            "/api/installExtension",
            params,
            INSTALL_TIMEOUT,
            |page, value| {
                if value["extension"].is_object() {
                    let extension = InstalledExtension {
                        raw: value["extension"].clone(),
                    };
                    page.browser.icons.remove(&extension.id());
                    page.browser.error = extension.skill_left_out().map(skill_left_out_message);
                    replace_installed(&mut page.browser.installed, extension);
                }
                page.browser.consent = None;
            },
            cx,
        );
    }

    /// Opens a Store entry's page and reads its README and changelog.
    ///
    /// CDXC:Extensions 2026-11-14 WHY: gxserver reads both from the entry's hash-verified zip
    /// (`/api/extensionStoreContent`); the catalog's `readme`/`changelog` paths name files in the
    /// extensions repository that the store release never publishes, so fetching them from the
    /// catalog URL failed for every entry, installed or not.
    pub(crate) fn select_store_entry(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.browser.selected_store = name;
        self.browser.content_generation += 1;
        let generation = self.browser.content_generation;
        let Some(id) = self.browser.selected_store().map(|entry| entry.name()) else {
            self.browser.readme = None;
            self.browser.changelog = None;
            self.browser.loading_content = false;
            cx.notify();
            return;
        };
        self.browser.loading_content = true;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/extensionStoreContent",
            json!({ "id": id }),
            STORE_CONTENT_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.browser.content_generation != generation {
                        return;
                    }
                    page.browser.loading_content = false;
                    let text = |value: &Value, key: &str| value[key].as_str().map(str::to_string);
                    match result {
                        Ok(value) => {
                            page.browser.readme = text(&value, "readme");
                            page.browser.changelog = text(&value, "changelog");
                        }
                        Err(_) => {
                            page.browser.readme = None;
                            page.browser.changelog = None;
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// `iconUrlForInstalled` / `iconUrlForCatalogEntry`: the icon of an installed extension, read
    /// once from gxserver's static files. `None` while it loads for the first time or when there is
    /// nothing to draw.
    pub(crate) fn extension_icon(
        &mut self,
        id: &str,
        icon: &str,
        cx: &mut Context<Self>,
    ) -> Option<Arc<[u8]>> {
        if !self.has_transport(cx) || icon.is_empty() {
            return None;
        }
        if let Some(slot) = self.browser.icons.get(id) {
            return slot.drawn();
        }
        let loading = IconSlot::loading(id);
        let last = loading.drawn();
        self.browser.icons.insert(id.to_string(), loading);
        let key = id.to_string();
        let this = cx.weak_entity();
        store_http_get(
            &self.store.clone(),
            extension_static_asset_path(id, icon),
            move |result, cx| {
                let slot = IconSlot::read(&key, result.map(Some));
                let _ = this.update(cx, |page, cx| {
                    page.browser.icons.insert(key, slot);
                    cx.notify();
                });
            },
            cx,
        );
        last
    }

    /// The icon of a Store entry that is not installed, read once from its zip through gxserver
    /// (`/api/extensionStoreContent`): it has no static files to serve the icon from yet.
    /// `None` while it loads for the first time or when there is nothing to draw.
    pub(crate) fn store_icon(
        &mut self,
        id: &str,
        icon: &str,
        cx: &mut Context<Self>,
    ) -> Option<Arc<[u8]>> {
        if !self.has_transport(cx) || icon.is_empty() {
            return None;
        }
        let key = format!("store:{id}");
        if let Some(slot) = self.browser.icons.get(&key) {
            return slot.drawn();
        }
        let loading = IconSlot::loading(&key);
        let last = loading.drawn();
        self.browser.icons.insert(key.clone(), loading);
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/extensionStoreContent",
            json!({ "id": id }),
            STORE_CONTENT_TIMEOUT,
            move |result, cx| {
                let icon =
                    |value: Value| value["icon"].as_str().map(|icon| icon.as_bytes().to_vec());
                let slot = IconSlot::read(&key, result.map(icon));
                let _ = this.update(cx, |page, cx| {
                    page.browser.icons.insert(key, slot);
                    cx.notify();
                });
            },
            cx,
        );
        last
    }

    /// Whether [`Self::store_icon`] is reading this entry's icon for the first time (no earlier
    /// visit settled whether it has one).
    pub(crate) fn store_icon_loading(&self, id: &str) -> bool {
        matches!(
            self.browser.icons.get(&format!("store:{id}")),
            Some(IconSlot::Loading { known: false, .. })
        )
    }

    /// A Store screenshot (`<img src>` from the catalog), decoded once.
    pub(crate) fn screenshot(&mut self, url: &str, cx: &mut Context<Self>) -> ScreenshotSlot {
        if let Some(slot) = self.browser.screenshots.get(url) {
            return slot.clone();
        }
        self.browser
            .screenshots
            .insert(url.to_string(), ScreenshotSlot::Loading);
        let key = url.to_string();
        let this = cx.weak_entity();
        store_http_get(
            &self.store.clone(),
            url.to_string(),
            move |result, cx| {
                let slot = result
                    .ok()
                    .and_then(|bytes| {
                        let format = image::guess_format(&bytes).ok()?;
                        let (width, height) =
                            image::ImageReader::with_format(std::io::Cursor::new(&bytes), format)
                                .into_dimensions()
                                .ok()?;
                        let gpui_format = match format {
                            image::ImageFormat::Png => ImageFormat::Png,
                            image::ImageFormat::Jpeg => ImageFormat::Jpeg,
                            image::ImageFormat::Gif => ImageFormat::Gif,
                            image::ImageFormat::WebP => ImageFormat::Webp,
                            _ => return None,
                        };
                        Some(ScreenshotSlot::Ready(
                            Arc::new(Image::from_bytes(gpui_format, bytes)),
                            width as f32,
                            height as f32,
                        ))
                    })
                    .unwrap_or(ScreenshotSlot::Missing);
                let _ = this.update(cx, |page, cx| {
                    page.browser.screenshots.insert(key, slot);
                    cx.notify();
                });
            },
            cx,
        );
        ScreenshotSlot::Loading
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_lowercase();
    head.contains("<svg") || head.starts_with("<?xml")
}

/// `new URL(path, catalogUrl)` for a Store entry's screenshots.
pub(crate) fn screenshot_urls(browser: &BrowserState, entry: &CatalogEntry) -> Vec<String> {
    let Some(catalog) = browser.catalog.as_ref() else {
        return Vec::new();
    };
    entry
        .screenshots()
        .iter()
        .filter_map(|path| catalog_asset_url(&catalog.url, path))
        .collect()
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

    const LIST: &str = "/api/listExtensions";
    const CATALOG: &str = "/api/extensionsCatalog";

    fn open<'a>(
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<ExtensionsTab>,
        Rc<RefCell<Host>>,
        &'a mut VisualTestContext,
    ) {
        let (store, host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = cx.update(|window, cx| cx.new(|cx| ExtensionsTab::new(store, window, cx)));
        host.borrow_mut().asked.clear();
        page.update(cx, |page, cx| page.load_browser(cx));
        (page, host, cx)
    }

    /// Answers the oldest open request for `path`.
    fn answer(
        host: &Rc<RefCell<Host>>,
        path: &str,
        result: Result<Value, String>,
        cx: &mut VisualTestContext,
    ) {
        let at = (host.borrow().asked.iter()).position(|(asked, _)| asked == path);
        let (_, reply) = (host.borrow_mut().asked).remove(at.expect("the request was sent"));
        cx.update(|_, cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn extension(on: bool) -> Value {
        json!({
            "id": "notes",
            "manifest": {
                "name": "notes",
                "title": "Notes",
                "preferences": [
                    { "name": "token", "title": "Token", "description": "", "type": "password", "required": true },
                    { "name": "team", "title": "Team", "description": "", "type": "textfield", "required": true },
                ],
            },
            "state": {
                "enabled": on,
                "preferences": { "token": "s3cret-token" },
                "storage": { "session": "s3cret-session" },
            },
            "runtime": { "state": "ready", "url": "http://127.0.0.1:1/s3cret-path" },
        })
    }

    fn list(on: bool) -> Result<Value, String> {
        Ok(json!({ "extensions": [extension(on)] }))
    }

    fn catalog() -> Result<Value, String> {
        Ok(json!({ "catalog": { "extensions": [] }, "url": "" }))
    }

    fn is_on(page: &Entity<ExtensionsTab>, cx: &mut VisualTestContext) -> bool {
        page.read_with(cx, |page, _| {
            let notes = page.browser.installed_extension("notes");
            notes.is_some_and(|notes| notes.enabled())
        })
    }

    #[gpui::test]
    fn nothing_private_is_remembered(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        answer(&host, LIST, list(true), cx);
        answer(&host, CATALOG, catalog(), cx);
        assert!(page.read_with(cx, |page, _| page.browser.fresh));

        let kept = BrowserState::last_known();
        assert!(!kept.fresh);
        let notes = kept.installed_extension("notes").expect("it is remembered");
        assert!(notes.enabled());
        assert!(!notes.raw.to_string().contains("s3cret"));
        assert_eq!(notes.missing_preferences(), ["team"]);
    }

    #[gpui::test]
    fn the_first_visit_knows_what_the_app_asked_at_its_start(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        know_extensions(list(true).ok(), None);
        assert!(BrowserState::last_known().catalog.is_none());

        know_extensions(list(true).ok(), catalog().ok());
        let known = BrowserState::last_known();
        let notes = known.installed_extension("notes").expect("it is known");
        assert!(notes.enabled() && !notes.raw.to_string().contains("s3cret"));
        assert!(!known.fresh && known.catalog.is_some());

        // What a visit read since is newer.
        answer(&host, LIST, list(false), cx);
        answer(&host, CATALOG, catalog(), cx);
        know_extensions(list(true).ok(), catalog().ok());
        assert!(!is_on(&page, cx));
        let known = BrowserState::last_known();
        assert!(!known.installed_extension("notes").unwrap().enabled());
    }

    #[gpui::test]
    fn the_installed_ones_do_not_wait_for_the_catalog_again(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        answer(&host, LIST, list(false), cx);
        assert!(!page.read_with(cx, |page, _| page.browser.fresh));
        answer(&host, CATALOG, catalog(), cx);

        page.update(cx, |page, cx| page.load_browser(cx));
        answer(&host, LIST, list(true), cx);
        assert!(is_on(&page, cx));
        answer(&host, CATALOG, Err("no network".to_string()), cx);
        assert!(is_on(&page, cx));
        assert!(page.read_with(cx, |page, _| page.browser.read_error().is_some()));
        assert!(!page.read_with(cx, |page, _| page.browser.locked("notes")));
    }

    #[gpui::test]
    fn a_list_from_before_a_change_does_not_take_it_back(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        answer(&host, LIST, list(false), cx);
        answer(&host, CATALOG, catalog(), cx);

        page.update(cx, |page, cx| {
            page.load_browser(cx);
            page.set_extension_state("notes".to_string(), json!({ "enabled": true }), cx);
        });
        let changed = Ok(json!({ "extension": extension(true) }));
        answer(&host, "/api/updateExtensionState", changed, cx);
        assert!(is_on(&page, cx));
        // The read from before the switch, then the one it asked for.
        answer(&host, LIST, list(false), cx);
        assert!(is_on(&page, cx));
        answer(&host, LIST, list(true), cx);
        assert!(is_on(&page, cx));
        assert!(page.read_with(cx, |page, _| page.browser.fresh));
        assert!(!host.borrow().asked.iter().any(|(path, _)| path == LIST));
    }

    #[gpui::test]
    fn an_uninstalled_one_does_not_come_back(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        answer(&host, LIST, list(true), cx);
        answer(&host, CATALOG, catalog(), cx);

        page.update(cx, |page, cx| {
            page.load_browser(cx);
            page.uninstall_extension("notes".to_string(), cx);
        });
        answer(&host, "/api/uninstallExtension", Ok(json!({})), cx);
        answer(&host, LIST, list(true), cx);
        assert!(page.read_with(cx, |page, _| page.browser.installed.is_empty()));
        assert!(BrowserState::last_known().installed.is_empty());
    }

    #[gpui::test]
    fn what_an_earlier_visit_knew_cannot_be_changed_when_the_read_fails(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        answer(&host, LIST, list(true), cx);
        answer(&host, CATALOG, catalog(), cx);

        page.update(cx, |page, cx| {
            page.browser = BrowserState::last_known();
            page.load_browser(cx);
        });
        assert!(is_on(&page, cx));
        assert!(!page.read_with(cx, |page, _| page.browser.locked("notes")));
        answer(&host, LIST, Err(String::new()), cx);
        assert!(page.read_with(cx, |page, _| page.browser.locked("notes")));
        assert!(page.read_with(cx, |page, _| page.browser.read_error().is_some()));
        // Staff picks has no line that could say so, and says it once.
        assert_eq!(host.borrow().told.len(), 1);

        // The app was started again: the first frame has as many cards as there were.
        page.read_with(cx, |page, cx| {
            let known = page.store.read(cx);
            assert_eq!(known.skeleton_rows("extensions/installed", 7), 1);
            assert_eq!(known.skeleton_rows("extensions/on", 7), 1);
            assert_eq!(known.skeleton_rows("extensions/community", 7), 0);
        });

        // Trying again changes nothing until it worked.
        page.update(cx, |page, cx| page.try_again(cx));
        answer(&host, LIST, Err("still no answer".to_string()), cx);
        assert_eq!(host.borrow().told.len(), 1);
        page.update(cx, |page, cx| page.try_again(cx));
        assert!(page.read_with(cx, |page, _| page.browser.locked("notes")));
        assert!(page.read_with(cx, |page, _| page.browser.read_error().is_some()));
        answer(&host, LIST, list(false), cx);
        assert!(!page.read_with(cx, |page, _| page.browser.locked("notes")));
        assert!(page.read_with(cx, |page, _| page.browser.read_error().is_none()));
        assert!(!is_on(&page, cx));
    }

    #[gpui::test]
    fn an_icon_stays_from_the_last_visit_until_it_is_read_again(cx: &mut TestAppContext) {
        const CONTENT: &str = "/api/extensionStoreContent";
        let (page, host, cx) = open(cx);
        let drawn = |cx: &mut VisualTestContext| {
            let icon = page.update(cx, |page, cx| page.store_icon("notes", "icon.svg", cx));
            let loading = page.read_with(cx, |page, _| page.store_icon_loading("notes"));
            (
                icon.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
                loading,
            )
        };
        let open_again = |cx: &mut VisualTestContext| {
            page.update(cx, |page, _| page.browser = BrowserState::last_known());
        };
        assert_eq!(drawn(cx), (None, true));
        answer(&host, CONTENT, Ok(json!({ "icon": "<svg>1</svg>" })), cx);
        assert_eq!(drawn(cx), (Some("<svg>1</svg>".to_string()), false));

        open_again(cx);
        assert_eq!(drawn(cx), (Some("<svg>1</svg>".to_string()), false));
        answer(&host, CONTENT, Ok(json!({ "icon": "<svg>2</svg>" })), cx);
        assert_eq!(drawn(cx), (Some("<svg>2</svg>".to_string()), false));

        // A read that fails doesn't take it away, one that finds none does — and opening again
        // keeps the puzzle piece instead of blinking to an empty tile while re-reading.
        open_again(cx);
        assert_eq!(drawn(cx), (Some("<svg>2</svg>".to_string()), false));
        answer(&host, CONTENT, Err("no answer".to_string()), cx);
        assert_eq!(drawn(cx), (Some("<svg>2</svg>".to_string()), false));
        open_again(cx);
        assert_eq!(drawn(cx), (Some("<svg>2</svg>".to_string()), false));
        answer(&host, CONTENT, Ok(json!({})), cx);
        assert_eq!(drawn(cx), (None, false));
        open_again(cx);
        assert_eq!(drawn(cx), (None, false));
    }

    #[gpui::test]
    fn a_first_read_that_fails_keeps_its_reason_while_it_is_tried_again(cx: &mut TestAppContext) {
        let (page, host, cx) = open(cx);
        let state = |page: &Entity<ExtensionsTab>, cx: &mut VisualTestContext| {
            page.read_with(cx, |page, _| {
                (page.browser.unread(), page.browser.read_error().is_some())
            })
        };
        assert_eq!(state(&page, cx), (true, false));
        answer(&host, CATALOG, catalog(), cx);
        answer(&host, LIST, Err("no answer".to_string()), cx);
        assert_eq!(state(&page, cx), (true, true));

        page.update(cx, |page, cx| page.try_again(cx));
        assert_eq!(state(&page, cx), (true, true));
        answer(&host, LIST, list(true), cx);
        answer(&host, CATALOG, catalog(), cx);
        assert_eq!(state(&page, cx), (false, false));
    }
}
