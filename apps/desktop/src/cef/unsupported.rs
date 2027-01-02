use anyhow::Result;
use gpui::{Bounds, Pixels};
use std::rc::Rc;

/// See cef/shell/docked_devtools.rs.
pub const DEFAULT_DEVTOOLS_FRACTION: f32 = 0.4;

pub fn prepare_application() {}

pub fn initialize(_cx: &gpui::App) -> Result<()> {
    /*
    CDXC:CefRuntime 2026-06-14-12:06:
    GPUI is macOS-first today, but the app structure must make Linux and Windows CEF support a platform backend decision instead of mixing platform checks into UI code. Builds for OSes without a cef platform adapter fail explicitly until their CEF child-window implementations are added.
    */
    anyhow::bail!("GPUI CEF has no platform adapter for this OS")
}

pub fn shutdown() {}

pub fn context_initialized() -> bool {
    false
}

pub fn gpu_pages_paused() -> bool {
    false
}

pub fn gpu_process_starts() -> u32 {
    0
}

pub fn paused_at_gpu_starts() -> u32 {
    0
}

pub fn pause_gpu_pages() {}

pub fn watch_for_repeated_losses(
    _cx: &mut gpui::App,
    _on_repeated: fn(&mut gpui::App),
    _on_later_loss: fn(&mut gpui::App),
) {
}

pub fn runtime_start_error() -> Option<String> {
    None
}

pub fn init_permanently_failed() -> bool {
    false
}

pub fn loaded_library_path() -> Option<std::path::PathBuf> {
    None
}

pub fn library_held_by_process() -> bool {
    false
}

pub fn refused_library_notice() -> Option<String> {
    None
}

pub fn init_failed_process_notified() -> bool {
    false
}

pub fn focus_native_view(_native_view: *mut std::ffi::c_void) -> bool {
    false
}

pub fn focus_gpui_root_view(_native_view: *mut std::ffi::c_void) {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserPopupPlacement {
    Selected,
    Background,
    DefaultBrowser,
}

pub type BrowserPopupOpenHandler = Rc<dyn Fn(String, BrowserPopupPlacement)>;

pub enum BrowserPageMetadataEvent {
    HistoryRequested,
    FindRequested,
    /// The Annotate hotkey, pressed while the page had the keyboard.
    AnnotateRequested,
    /// The Settings hotkey, pressed while the page had the keyboard.
    SettingsRequested,
    /// One of the question keys (its hotkey id), pressed while the page had the keyboard.
    #[allow(dead_code)]
    QuestionStepRequested(&'static str),
    AddressChanged(String),
    CloseRequested,
    FaviconUrlChanged(Option<String>),
    FindResult {
        match_count: i32,
        active_match_ordinal: i32,
        final_update: bool,
    },
    LoadingStateChanged {
        is_loading: bool,
        can_go_back: bool,
        can_go_forward: bool,
    },
    TitleChanged(String),
    /// The page can be heard now, or no longer.
    #[allow(dead_code)]
    SoundChanged(bool),
    /// The process that runs the page ended by itself; the page is gone until it loads again.
    #[allow(dead_code)]
    Crashed {
        out_of_memory: bool,
    },
    /// A page context-menu copy (link/image address, or the image itself).
    CopyToClipboard(gpui::ClipboardItem),
    /// A page context-menu copy that could not be made, in the words the user sees.
    #[allow(dead_code)]
    CopyFailed(&'static str),
    /// A right-click on the page, shown in Ghostex's own menu instead of CEF's.
    ContextMenuRequested(BrowserPageContextMenu),
}

pub type BrowserPageMetadataHandler = Rc<dyn Fn(BrowserPageMetadataEvent)>;

#[derive(Clone)]
pub struct BrowserFindCallbacks {
    pub requested: Rc<dyn Fn()>,
    pub result: Rc<dyn Fn(i32, i32, bool)>,
    pub escaped: Rc<dyn Fn(bool)>,
}

pub type PageFirstPaintHandler = Rc<dyn Fn()>;

/// Plain Rust shared with the native app; see `app/helpers/web_bridge_types.rs`.
pub use crate::app::helpers::web_bridge_types::{
    BrowserPageContextMenu, BrowserPageContextMenuEntry, PageLoadEndHandler,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrowserMediaAccessKinds {
    pub microphone: bool,
    pub camera: bool,
}

impl BrowserMediaAccessKinds {
    pub fn is_empty(self) -> bool {
        !self.microphone && !self.camera
    }

    pub fn intersection(self, other: Self) -> Self {
        Self {
            microphone: self.microphone && other.microphone,
            camera: self.camera && other.camera,
        }
    }
}

pub struct BrowserMediaAccessRequest {
    requesting_origin: String,
    kinds: BrowserMediaAccessKinds,
}

impl BrowserMediaAccessRequest {
    pub fn requesting_origin(&self) -> &str {
        &self.requesting_origin
    }

    pub fn kinds(&self) -> BrowserMediaAccessKinds {
        self.kinds
    }

    pub fn allow(self, _granted: BrowserMediaAccessKinds) {}

    pub fn deny(self) {}
}

pub type BrowserMediaAccessHandler = Rc<dyn Fn(BrowserMediaAccessRequest)>;

pub enum BrowserSiteRequest {
    OpenExternalApp(BrowserExternalAppRequest),
    LocalNetworkAccess(BrowserLocalNetworkAccessRequest),
    OpenInSystemPlayer(BrowserSystemPlayerRequest),
}

pub struct BrowserSystemPlayerRequest {
    pub url: String,
}

pub struct BrowserExternalAppRequest {
    pub url: String,
    pub scheme: String,
    pub origin: String,
}

impl BrowserExternalAppRequest {
    pub fn browser_id(&self) -> i32 {
        0
    }

    pub fn page_gone(&mut self) -> impl std::future::Future<Output = ()> + 'static {
        std::future::pending()
    }
}

pub struct BrowserLocalNetworkAccessRequest {
    origin: String,
    local_network: bool,
    profile: String,
}

impl BrowserLocalNetworkAccessRequest {
    pub fn browser_id(&self) -> i32 {
        0
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn includes_local_network(&self) -> bool {
        self.local_network
    }

    pub fn page_gone(&mut self) -> impl std::future::Future<Output = ()> + 'static {
        std::future::pending()
    }

    pub fn answer(self, _allow: bool) {}
}

pub fn forget_local_network_access_answer(_profile: &str, _origin: &str) -> bool {
    false
}

pub type BrowserSiteRequestHandler = Rc<dyn Fn(BrowserSiteRequest)>;

pub fn set_browser_site_request_handler(_handler: BrowserSiteRequestHandler) {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectWorkareaBridgeEvent {
    ProjectBeadsRequest(String),
    ProjectBoardRequest(String),
    ProjectBoardImageRequest(String),
    ManageFilesRequest(String),
    /// The page tried to navigate its own main frame somewhere else; the payload is the refused URL.
    RefusedPageNavigation(String),
}

pub type ProjectWorkareaBridgeEventHandler = Rc<dyn Fn(ProjectWorkareaBridgeEvent)>;

/// The Docs resource scope is plain Rust shared with the native Files view; see
/// `app/helpers/manage_docs_resources.rs`.
pub use crate::app::helpers::manage_docs_resources::ManageDocsResourceScope;

/// API mirror of `shell::PageKeepAwake`; without a runtime there is no page to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageKeepAwake {
    Unknown,
    Keep,
    Release,
}

/// A screenshot on its way (`shell/page_screenshot.rs`); never made here.
pub struct PageScreenshot {
    pub picture: futures::channel::oneshot::Receiver<Option<String>>,
}

/// A page's answer to `wait_for_page_settled` on its way (`shell/page_screenshot.rs`); never made
/// here.
pub struct PageSettled {
    pub settled: futures::channel::oneshot::Receiver<Option<String>>,
}

/// API mirror of `shell::PageSwipe`; there is no page to ask.
pub struct PageSwipe;

impl PageSwipe {
    pub fn uses_it(&self) -> Option<bool> {
        Some(false)
    }
}

/// A page's DevTools target id on its way (`shell/page_target_id.rs`); never made here.
pub struct PageTargetId {
    pub target_id: futures::channel::oneshot::Receiver<Option<String>>,
}

/// A page bridge's waiting question (`shell/page_bridge.rs`); never made here.
pub type PageBridgeAnswer = futures::channel::oneshot::Receiver<Option<String>>;

pub struct CefBrowser;

impl CefBrowser {
    pub fn install_page_bridge_script(&self, _script: &str, _reader: uuid::Uuid) -> bool {
        false
    }

    pub fn add_page_script(&self, _script: &str) -> bool {
        false
    }

    pub fn wait_for_page_messages(&self, _reader: uuid::Uuid) -> Option<PageBridgeAnswer> {
        None
    }

    pub fn request_devtools_target_id(&self) -> Option<PageTargetId> {
        None
    }

    pub fn print_page_to_pdf(
        &self,
        _path: &std::path::Path,
    ) -> Option<futures::channel::oneshot::Receiver<bool>> {
        None
    }

    pub fn capture_page_top(
        &self,
        _width: f64,
        _height: f64,
        _scale: f64,
    ) -> Option<PageScreenshot> {
        None
    }

    pub fn capture_viewport(&self) -> Option<PageScreenshot> {
        None
    }

    pub fn wait_for_page_settled(&self, _timeout_ms: u64) -> Option<PageSettled> {
        None
    }

    pub fn evaluate_page_script(&self, _script: &str) -> Option<PageSettled> {
        None
    }

    pub fn set_default_background_transparent(&self, _transparent: bool) -> Option<PageSettled> {
        None
    }

    pub fn new(
        _parent_native_view: *mut std::ffi::c_void,
        _url: &str,
        _profile: &str,
        _background_color: u32,
        _uses_system_page_appearance: bool,
        _trusted_clipboard_origin: Option<String>,
        _popup_open_handler: Option<BrowserPopupOpenHandler>,
        _page_metadata_handler: Option<BrowserPageMetadataHandler>,
        _media_access_handler: Option<BrowserMediaAccessHandler>,
        _project_workarea_bridge_event_handler: Option<ProjectWorkareaBridgeEventHandler>,
        _manage_docs_resource_scope: Option<ManageDocsResourceScope>,
        _page_load_end_handler: Option<PageLoadEndHandler>,
    ) -> Self {
        Self
    }

    pub fn set_bounds(&self, _bounds: Bounds<Pixels>, _scale_factor: f32) {}

    pub fn set_visible(&self, _visible: bool) {}

    pub fn set_visible_with_keep_awake(&self, _visible: bool, _keep_awake: bool) {}

    pub fn view_origin(&self) -> Option<gpui::Point<Pixels>> {
        None
    }

    pub fn bounds_differ(&self, _bounds: Bounds<Pixels>, _scale_factor: f32) -> bool {
        false
    }

    pub fn set_motion_hidden(&self, _hidden: bool, _fade_in: std::time::Duration) {}

    pub fn hold_until_first_paint(&self, _painted: PageFirstPaintHandler) {}

    pub fn end_first_paint_hold(&self) {}

    pub fn set_covered(&self, _covered: bool) {}

    pub fn order_front(&self) {}

    pub(crate) fn reparent_native_view(
        &self,
        _parent: *mut std::ffi::c_void,
        _from: *mut std::ffi::c_void,
    ) {
    }

    pub fn content_identity(&self) -> u64 {
        0
    }

    pub fn identifier(&self) -> i32 {
        0
    }

    pub fn focus(&self) {
        /*
        CDXC:Browser 2026-06-23-12:48:
        Non-macOS CEF is still an explicit unsupported backend, but the stub must keep the same public Browser runtime API as macOS so shared GPUI source can express focus handoff without platform-specific UI branches. This no-op does not create a fallback browser, synthetic focus, logging, persistence, or native hit routing.
        */
    }

    pub fn blur(&self) {}

    pub fn main_frame_address(&self) -> Option<String> {
        None
    }

    pub fn typed_in_frame(&self) -> bool {
        false
    }

    pub fn page_keep_awake(&self) -> PageKeepAwake {
        PageKeepAwake::Release
    }

    pub fn ask_page_keep_awake(&self) {}

    pub fn page_kept_awake_within(&self, _time: std::time::Duration) -> Option<bool> {
        None
    }

    pub fn page_kept_awake_since(&self, _since: std::time::Instant) -> Option<bool> {
        None
    }

    pub fn ask_about_swipe(&self) -> Option<PageSwipe> {
        None
    }

    pub fn end_swipe(&self, _coasting: bool) {}

    pub fn load_url(&self, _url: &str) {}

    pub fn select_all(&self) {}

    pub fn extension_server_gone_for(&self) -> Option<std::time::Duration> {
        None
    }

    pub fn extension_server_gone_within(_time: std::time::Duration) -> bool {
        false
    }

    pub fn page_load_failed(&self) -> bool {
        false
    }

    pub fn execute_java_script_in_main_frame(&self, _script: &str) -> bool {
        false
    }

    pub fn can_go_back(&self) -> bool {
        false
    }

    pub fn go_back(&self) {}

    pub fn can_go_forward(&self) -> bool {
        false
    }

    pub fn go_forward(&self) {}

    pub fn set_waiting(&self, _waiting: bool) {}

    pub fn is_waiting(&self) -> bool {
        false
    }

    pub fn set_muted(&self, _muted: bool) {}

    pub fn reload(&self) {}

    pub fn stop_load(&self) {}

    pub fn find_text(&self, _search_text: &str, _forward: bool, _find_next: bool) {}

    pub fn stop_finding(&self, _clear_selection: bool) {}

    pub fn page_url(&self) -> String {
        String::new()
    }

    pub fn set_find_callbacks(&self, _callbacks: Option<BrowserFindCallbacks>) {}

    pub fn zoom_level(&self) -> f64 {
        0.0
    }

    pub fn zoom_in(&self) {}

    pub fn zoom_out(&self) {}

    pub fn reset_zoom(&self) {}

    pub fn set_zoom_level(&self, _level: f64) {}

    pub fn toggle_dev_tools(&self) {}

    pub fn dev_tools_docked(&self) -> bool {
        false
    }

    pub fn dev_tools_bounds(&self) -> Option<Bounds<Pixels>> {
        None
    }

    pub fn place_dev_tools(&self, _bounds: Bounds<Pixels>, _scale_factor: f32) {}

    pub fn dev_tools_bounds_differ(&self, _bounds: Bounds<Pixels>, _scale_factor: f32) -> bool {
        false
    }

    pub fn set_dev_tools_motion_hidden(&self, _hidden: bool, _fade_in: std::time::Duration) {}

    pub fn dev_tools_native_view(&self) -> Option<*mut std::ffi::c_void> {
        None
    }

    pub fn on_dev_tools_change(&self, _handler: std::rc::Rc<dyn Fn()>) {}
}

pub(crate) fn move_native_views_between_windows(
    _from: *mut std::ffi::c_void,
    _to: *mut std::ffi::c_void,
) {
}

/// No CEF pages here, so no agent holds a page's size (cef/shell/agent_page_size.rs).
pub fn agent_holds_page_size(_browser_id: i32) -> bool {
    false
}
