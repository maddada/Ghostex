// C4 light split: CefBrowser creation/teardown, page-appearance
// application, profile/cache-path resolution (including the app-UI profile
// cache-path persistence logic), the native-view<->browser registry, and the
// browser-level DevTools/ContextMenu/Find/LifeSpan/Display/Permission
// handler impls. Pure move out of `cef/shell.rs`. See
// docs/2026-08-22/repo-restructure/SPLITS.md C4.
use super::*;

pub(crate) fn apply_browser_page_appearance(browser: &cef::Browser) {
    apply_page_color_scheme(browser, browser_page_appearance());
}

pub(crate) fn next_page_appearance_devtools_message_id() -> c_int {
    PAGE_APPEARANCE_DEVTOOLS_MESSAGE_ID.with(|message_id| {
        let next = message_id.get().checked_add(1).unwrap_or(1);
        message_id.set(next);
        next
    })
}

thread_local! {
    /// Set while `create_without_activating_window` runs.
    static CREATING_WITHOUT_ACTIVATION: Cell<bool> = const { Cell::new(false) };
    /// Set while a `CreatingDrawn` lives.
    static CREATING_DRAWN: Cell<bool> = const { Cell::new(false) };
    static NEW_PAGE_FRAME: Cell<Option<NewPageFrame>> = const { Cell::new(None) };
    /// Set while `create_with_cpu_frames` runs.
    static CREATING_WITH_CPU_FRAMES: Cell<bool> = const { Cell::new(false) };
}

/// While it lives, every page made is drawn by GPUI, whatever Windowless web views says: a view open
/// in an island, like the island's own pages (CDXC:CefRuntime 2026-12-17 DECISION in
/// cef/windowless_pages.rs).
///
/// CDXC:CefRuntime 2026-12-25 WHY:
/// The page is made at the size its pane has (`NewPageFrame`), not at 1x1 to be resized a moment later. A page resized while Chromium still owed it its first frame sometimes never got another one: it stayed 1x1 and black for good (3 of 11 relaunches with VS Code in view, Canvas nearly every time). Telling it its size again, or a real resize, did not wake it.
pub struct CreatingDrawn(bool, Option<NewPageFrame>);

/// Where a page is in its window, and the window's scale.
pub type NewPageFrame = (Bounds<Pixels>, f32);

impl CreatingDrawn {
    pub fn start(frame: Option<NewPageFrame>) -> Self {
        Self(
            CREATING_DRAWN.with(|flag| flag.replace(true)),
            NEW_PAGE_FRAME.with(|now| now.replace(frame)),
        )
    }
}

impl Drop for CreatingDrawn {
    fn drop(&mut self) {
        CREATING_DRAWN.with(|flag| flag.set(self.0));
        NEW_PAGE_FRAME.with(|now| now.set(self.1));
    }
}

/// Whether a page made now is drawn by GPUI instead of being a child view.
pub fn new_page_is_drawn() -> bool {
    CREATING_DRAWN.with(Cell::get) || crate::cef::windowless_pages()
}

/// Runs `create` with every windowless page it makes on CPU frames: for a page whose GPU frames
/// never showed (app/element/blank_page.rs). CEF fixes the kind of frames when a page is made.
pub fn create_with_cpu_frames<R>(create: impl FnOnce() -> R) -> R {
    let was = CREATING_WITH_CPU_FRAMES.with(|flag| flag.replace(true));
    let result = create();
    CREATING_WITH_CPU_FRAMES.with(|flag| flag.set(was));
    result
}

pub(super) fn creating_with_cpu_frames() -> bool {
    CREATING_WITH_CPU_FRAMES.with(Cell::get)
}

/// Runs `create` with every browser it creates made without activating the window it is put in.
/// For a browser nobody sees or types into (the hidden one that takes a Live page's card picture),
/// made while the user works in another Ghostex window.
///
/// CDXC:FocusRouting 2026-12-16 WHY:
/// User, on Windows: "opening a live page often closes now". Opening a Live page whose card picture is missing or stale makes a hidden browser in the main window to take that picture (`picture_stale_opened_page`). On Windows CEF creates a windowed browser active, so the main window came forward about 0.3s after the Live page window opened; the page window's click-away rule (`close_app_modal_on_click_in_ghostex`) read that as a click in Ghostex and hid the page (logs: the page hidden 120ms after the main window became the foreground window, with no press). `WS_EX_NOACTIVATE` makes CEF create the browser without activating anything. Only background browsers get it: a page the user clicks into must still activate its window.
///
/// CDXC:FocusRouting 2026-12-28 WHY:
/// A page in Catch up is made this way too. Its window took the keyboard while it was made, so Catch up's own keys (Escape, the arrows) went nowhere until a click. CEF takes the style off again once the window shows, so a click in the page still gives it the keyboard.
pub fn create_without_activating_window<R>(create: impl FnOnce() -> R) -> R {
    let was = CREATING_WITHOUT_ACTIVATION.with(|flag| flag.replace(true));
    let result = create();
    CREATING_WITHOUT_ACTIVATION.with(|flag| flag.set(was));
    result
}

pub struct CefBrowser {
    pub(crate) browser: RefCell<cef::Browser>,
    pub(crate) _client: Option<cef::Client>,
    pub(crate) _request_context: cef::RequestContext,
    pub(crate) last_bounds: RefCell<Option<(f32, f32, f32, f32, f32)>>,
    pub(crate) last_visible: Cell<Option<bool>>,
    pub(crate) last_keep_awake: Cell<bool>,
    pub(crate) motion_hidden: Cell<bool>,
    /// The view is see-through until the page paints (`hold_until_first_paint`).
    pub(crate) first_paint_held: Cell<bool>,
    /// Something GPUI draws covers the page (`set_covered`).
    covered: Cell<bool>,
    /// The corner radii the native view was last clipped to (`set_corner_radii`).
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    corner_radii: Cell<([f32; 4], f32)>,
    pub(crate) uses_system_page_appearance: bool,
    pub(crate) extension_bridge_installed: bool,
    /// The surface the bridge was installed for, so outbound messages can check that the main
    /// frame still shows that extension's page.
    extension_bridge_surface: Option<ExtensionBridgeSurfaceSpec>,
    /// CDXC:Browser 2026-09-23 WHY:
    /// Remote reconnect disposes CEF surfaces while retaining their tabs. Mark app-owned disposal before releasing the native view so synchronous or deferred DoClose callbacks cannot turn that teardown into a user-requested tab close.
    app_initiated_close: StdRc<Cell<bool>>,
    /// CEF's child view, with this browser's own reference to it (`platform::retain_native_view`),
    /// so it cannot go with a window the surface is no longer in (CDXC:CefRuntime 2026-11-13 WHY
    /// in native/macos/GpuiCefAppKitHooks.m). `Drop` takes it out and gives it back once.
    #[cfg(target_os = "macos")]
    retained_native_view: Cell<*mut c_void>,
    /// DevTools, docked beside the page while open (`docked_devtools.rs`).
    docked_dev_tools: StdRc<DockedDevTools>,
    /// The page renders windowless and GPUI draws its frames (Windowless web views on,
    /// cef/windowless_pages.rs, or it is an island's); otherwise it is a windowed child view.
    windowless: bool,
    /// The window's content origin on screen (`set_screen_origin`), for a windowless page.
    screen_origin: Cell<(i32, i32)>,
    /// The window and its monitor (`set_host_display`), for a windowless page.
    host_display: Cell<Option<HostDisplay>>,
    /// The page has not taken its place in `last_bounds` yet, or its monitor changed since
    /// (`OffscreenView::place`).
    place_waits: Cell<bool>,
    /// What a windowless page shares with the element that draws it: size, frames, cursor, IME
    /// boxes and drags (offscreen/render_handler.rs). Unused by a windowed page.
    view: Arc<OffscreenView>,
    /// A trackpad pinch reaches the page (CDXC:CefRuntime 2026-10-01 in `new`).
    pinch_zoom: bool,
    /// Find for a page without a page metadata handler (`set_find_callbacks`).
    find_sink: BrowserFindSink,
    page_sound: Option<StdRc<page_sound::PageSound>>,
}

/// The Files embed page (`manage.html?embed=1&path=…`) showing an Excalidraw drawing.
fn files_embed_shows_drawing(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        url.query_pairs()
            .any(|(key, value)| key == "embed" && value == "1")
            && url.query_pairs().any(|(key, value)| {
                key == "path" && value.to_ascii_lowercase().ends_with(".excalidraw")
            })
    })
}

impl CefBrowser {
    /// `windowless` is what `cef::windowless_pages()` says, but for a page in an island.
    pub fn new(
        parent_native_view: *mut c_void,
        url: &str,
        profile: &str,
        background_color: u32,
        uses_system_page_appearance: bool,
        trusted_clipboard_origin: Option<String>,
        popup_open_handler: Option<BrowserPopupOpenHandler>,
        code_window_popup_handler: Option<BrowserPopupOpenHandler>,
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        media_access_handler: Option<BrowserMediaAccessHandler>,
        project_workarea_bridge_event_handler: Option<ProjectWorkareaBridgeEventHandler>,
        manage_docs_resource_scope: Option<ManageDocsResourceScope>,
        extension_bridge_surface: Option<ExtensionBridgeSurfaceSpec>,
        extension_bridge_event_handler: Option<ExtensionBridgeEventHandler>,
        page_load_end_handler: Option<PageLoadEndHandler>,
        mobile_user_agent: Option<BrowserMobileUserAgent>,
        initial_frame: Option<(Bounds<Pixels>, f32)>,
        windowless: bool,
    ) -> Result<Self, String> {
        let _profile = crate::profiling::span(crate::profiling::Metric::CefCreate);
        /*
        CDXC:CefRuntime 2026-09-04 WHY:
        Every CefBrowser goes through here, so this is the one place that
        refuses to touch libcef before the runtime exists. Packaged macOS
        builds do not bundle Chromium; the first launch (and every launch
        after a CEF component version bump) opens the main window and then
        downloads the component while the app is already running. The
        gxserver bootstrap resolves during that download, and the ensure-style
        surface reconcile used to reach CefString::from with the library not
        loaded yet: cef-rs resolves libcef functions lazily, so the call went
        through a null pointer and the process died on every launch (2026-09-04,
        8.8.0). context_initialized() implies the framework is loaded and
        CEF finished initializing; before that, creation is reported as the
        same fallible "not yet" that callers already retry on their next pass.
        */
        if !context_initialized() {
            if init_permanently_failed() {
                return Err("CEF runtime failed to initialize".into());
            }
            request_runtime();
            return Err("CEF runtime is not initialized yet".into());
        }
        let keyboard_zoom_enabled =
            page_metadata_handler.is_some() || project_workarea_bridge_event_handler.is_some();
        // The page the project bridge belongs to; the Code view (the one surface with a trusted
        // clipboard origin and a Code window route) gets none (CDXC:CefRuntime 2026-11-14 in
        // GhostexGpuiProjectWorkareaBridgeLoadHandler).
        let project_workarea_bridge_page = project_workarea_bridge_event_handler
            .as_ref()
            .filter(|_| trusted_clipboard_origin.is_none() && code_window_popup_handler.is_none())
            .map(|_| first_party_page_entry_identity(url));
        /*
        CDXC:CefRuntime 2026-10-01 DECISION:
        User: disable two-finger zoom in every built-in CEF view and modal, including Code, but preserve it in browser pages and custom views (2026-09-09); and "please allow me to pinch zoom in/out in Excalidraw" (2026-10-01). The Files embed showing a drawing lets the pinch reach the page, which cancels the browser's page zoom and leaves the pinch to Excalidraw's own canvas zoom (apps/desktop/views/manage/embed.tsx). Browser pages and custom views use system page appearance; extension payloads also keep their own gesture behavior.
        */
        // CDXC:CefRuntime 2026-12-10 DECISION: User: "in live page on macos i really want to be
        // able to pinch to zoom". Live pages (the `visual-pages` profile: the Live page window,
        // the chat's Live page and published pages) keep the trackpad pinch, as a Windows
        // touchpad already gives them.
        let pinch_zoom_disabled = !uses_system_page_appearance
            && profile != crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID
            && extension_bridge_surface.is_none()
            && !(manage_docs_resource_scope.is_some() && files_embed_shows_drawing(url));
        /*
        CDXC:CefRuntime 2026-07-11:
        CreateBrowserSync returns null when the per-profile request context's
        asynchronous initialization has not completed yet (the same race the
        app-ui profiles dodge via the pre-initialized global context — see
        CDXC:CefRuntime 2026-07-09). This used to be an `.expect`
        that hard-crashed the whole app (five "failed to create cef-rs child
        browser" aborts on 2026-07-10, all from fresh browser
        profile contexts). Creation is now fallible; ensure-style callers skip
        the surface for this pass and naturally create it on their next
        reconcile once the context finishes initializing.
        */
        /*
        CDXC:SessionChat 2026-11-11 WHY:
        User: "after i open a inline html (ghsotex page) i see it show as collpased to the top left for a split second then return to normal size". A browser made at 1x1 and resized afterwards can hand Chromium a frame from before its real size, which Chromium draws in the view's top-left corner until the next one. A caller that knows where the page goes (the floating page window) passes that frame with the window's scale (`initial_frame`), so Chromium's view starts at its real size; `set_bounds` below then places it exactly, as a paint would. The frame is in points on macOS and in physical pixels on Windows and Linux, as each adapter's `set_native_view_frame` takes it.
        */
        let initial_frame = initial_frame.or_else(|| NEW_PAGE_FRAME.with(Cell::get));
        let initial_bounds = initial_frame.map_or(
            cef::Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            |(bounds, scale_factor)| {
                let scale = if cfg!(target_os = "macos") {
                    crate::app::app_zoom::app_zoom()
                } else {
                    scale_factor.max(1.0)
                };
                cef::Rect {
                    x: (bounds.origin.x.as_f32() * scale).round() as i32,
                    y: (bounds.origin.y.as_f32() * scale).round() as i32,
                    width: ((bounds.size.width.as_f32() * scale).round() as i32).max(1),
                    height: ((bounds.size.height.as_f32() * scale).round() as i32).max(1),
                }
            },
        );
        // A windowless page starts at its real size: the element draws no frame until one matches
        // its size (app/element/page_frame.rs).
        let (view_width, view_height, view_scale) =
            initial_frame.map_or((1, 1, 1.0), |(bounds, scale_factor)| {
                let (page, scale) = crate::app::app_zoom::page_place(bounds, scale_factor);
                (
                    (page.size.width.round() as i32).max(1),
                    (page.size.height.round() as i32).max(1),
                    scale.max(0.5),
                )
            });
        let view = OffscreenView::new(view_width, view_height, view_scale, windowless);
        if windowless && background_color == 0 && !uses_system_page_appearance {
            view.set_transparent(true);
        }
        let window_info = if windowless {
            windowless_window_info(platform::parent_window_handle(parent_native_view), &view)
        } else {
            #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
            let mut window_info = platform::child_window_info(parent_native_view, &initial_bounds);
            #[cfg(target_os = "windows")]
            if CREATING_WITHOUT_ACTIVATION.with(Cell::get) {
                platform::never_activate_on_creation(&mut window_info);
            }
            window_info
        };
        #[cfg(target_os = "linux")]
        struct PendingEmbedHostGuard;
        #[cfg(target_os = "linux")]
        impl Drop for PendingEmbedHostGuard {
            fn drop(&mut self) {
                platform::discard_pending_embed_host();
            }
        }
        #[cfg(target_os = "linux")]
        let _pending_embed_host_guard = (!windowless).then_some(PendingEmbedHostGuard);
        /*
        macOS `createBrowserIfNeeded` trusted-clipboard parity: only surfaces
        constructed with a trusted clipboard origin (the code-server editor)
        enable JavaScript clipboard access, pre-grant Chromium's clipboard
        read/write content setting for that exact origin, and install the
        permission-prompt handler. Ordinary Browser panes keep CEF defaults.
        */
        let trusted_clipboard_origin = trusted_clipboard_origin
            .as_deref()
            .and_then(cef_normalized_origin);
        let mut browser_settings = cef::BrowserSettings::default();
        if trusted_clipboard_origin.is_some() {
            browser_settings.javascript_access_clipboard = State::ENABLED;
            browser_settings.javascript_dom_paste = State::ENABLED;
        }
        let requested_url = url.to_string();
        /*
        CDXC:Extensions 2026-08-28:
        A `server.url` extension's surface is pinned to a third-party HTTPS
        origin with `bridge_enabled` false. Drop its bridge event handler here
        rather than at each caller, so the browser process is the single place
        that decides a remote page gets no bridge: no install message, no
        `ghostexExtensionHost`, no inbound handler, and no outbound dispatch.
        */
        let extension_bridge_installed = extension_bridge_surface
            .as_ref()
            .is_some_and(|surface| surface.bridge_enabled);
        let extension_bridge_event_handler = extension_bridge_installed
            .then_some(extension_bridge_event_handler)
            .flatten();
        if let Some(surface) = extension_bridge_surface.as_ref()
            && (!surface.matches_url(&requested_url)
                || (extension_bridge_installed && extension_bridge_event_handler.is_none()))
        {
            return Err("extension CEF surface does not match its registered origin".into());
        }
        let creation_url = if uses_system_page_appearance {
            "about:blank"
        } else {
            requested_url.as_str()
        };
        let creation_url = cef::CefString::from(creation_url);
        // The colour a tab shows before its first page draws (browser_page_colours.rs).
        browser_settings.background_color = if uses_system_page_appearance {
            browser_page_background_color()
        } else {
            background_color
        };
        /*
        CDXC:Browser 2026-10-03:
        The permission handler serves independent decisions: the code-server
        clipboard grant (trusted origin only), Browser-pane microphone/camera
        prompts, and the Local Network Access prompt every page can raise
        (CDXC:Browser 2026-10-03 in site_requests.rs), which is why every
        browser gets one now. Keep the decisions independent inside it.
        */
        let permission_handler = Some(GhostexGpuiPermissionHandler::new(
            trusted_clipboard_origin.clone(),
            media_access_handler,
            profile.to_string(),
        ));
        // Where the page's own requests for a new tab or window go: a Browser pane's tab model, or
        // a Code page's window route. Only the sign-in exception in `on_before_popup` asks for the
        // Browser pane's handler alone (browser_handlers.rs).
        let new_browser_route = popup_open_handler
            .clone()
            .or_else(|| code_window_popup_handler.clone());
        let context_menu_handler = GhostexGpuiContextMenuHandler::new(
            new_browser_route.clone(),
            page_metadata_handler.clone(),
            profile == crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID,
        );
        let sandboxed_extension = extension_bridge_surface
            .as_ref()
            .is_some_and(|surface| surface.sandbox_allowed_hosts.is_some());
        // A Browser pane shows the web, where a site may start a download a moment after the press.
        // The Live page window reports its page too, but is not one.
        let browser_pane = page_metadata_handler.is_some()
            && profile != crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID;
        // An extension in its locked box saves nothing: without a handler Alloy cancels each download.
        let download_handler =
            (!sandboxed_extension).then(|| GhostexGpuiDownloadHandler::new(browser_pane));
        let app_initiated_close = StdRc::new(Cell::new(false));
        let page_sound = page_metadata_handler
            .clone()
            .map(page_sound::PageSound::new);
        let mut extra_info = (page_sound.is_some() || sandboxed_extension)
            .then(cef::dictionary_value_create)
            .flatten();
        if let Some(extra_info) = &mut extra_info {
            if page_sound.is_some() {
                let key = crate::cef::page_sound_bridge::PAGE_SOUND_EXTRA_INFO_KEY;
                extra_info.set_bool(Some(&CefString::from(key)), 1);
            }
            if sandboxed_extension {
                let key = crate::cef::extension_sandbox_bridge::EXTENSION_SANDBOX_EXTRA_INFO_KEY;
                extra_info.set_bool(Some(&CefString::from(key)), 1);
            }
        }
        // A windowless page always has one, for its cursor.
        let display_handler = (windowless || page_metadata_handler.is_some()).then(|| {
            GhostexGpuiDisplayHandler::new(
                page_metadata_handler.clone(),
                Cell::new(uses_system_page_appearance),
                app_initiated_close.clone(),
                windowless.then(|| view.clone()),
            )
        });
        let find_sink = BrowserFindSink::default();
        let find_handler = Some(GhostexGpuiFindHandler::new(
            page_metadata_handler.clone(),
            find_sink.clone(),
        ));
        let manage_docs_resource_base_url = manage_docs_resource_scope
            .as_ref()
            .map(|scope| scope.base_url().to_string());
        let request_handler = manage_docs_resource_scope
            .as_ref()
            .map(|scope| {
                scope.request_handler(
                    &requested_url,
                    project_workarea_bridge_event_handler.clone(),
                )
            })
            .or_else(|| {
                extension_bridge_surface
                    .as_ref()
                    .filter(|surface| surface.sandbox_allowed_hosts.is_some())
                    .map(|surface| GhostexExtensionSandboxRequestHandler::new(surface.clone()))
            })
            .or_else(|| {
                // Browser panes, project website views and Code pages use the same route for
                // middle-click and Cmd/Ctrl-click links as for their popups.
                new_browser_route.clone().map(|new_browser_route| {
                    GhostexGpuiBrowserRequestHandler::new(
                        new_browser_route,
                        page_metadata_handler.clone(),
                    )
                })
            })
            // Every other page still hands app links to the OS (site_requests.rs).
            .or_else(|| Some(GhostexGpuiExternalAppRequestHandler::new()));
        // The page Ghostex lets read the clipboard (the Code view) binds Cmd+V itself, so it gets
        // the clipboard keys first (CDXC:Clipboard 2026-12-21 in GpuiCefAppKitHooks.m).
        let keyboard_handler = surface_keyboard_handler(
            keyboard_zoom_enabled,
            page_metadata_handler.clone(),
            windowless,
            Some(find_sink.clone()),
            trusted_clipboard_origin.is_some(),
        );
        let browser_lifecycle_handler = page_metadata_handler.clone();
        let load_handler = if let Some(surface) = extension_bridge_surface
            .clone()
            .filter(|_| extension_bridge_installed)
        {
            Some(GhostexGpuiExtensionBridgeLoadHandler::new(
                surface,
                page_load_end_handler,
                app_initiated_close.clone(),
            ))
        } else if project_workarea_bridge_event_handler.is_some() {
            Some(GhostexGpuiProjectWorkareaBridgeLoadHandler::new(
                manage_docs_resource_base_url,
                project_workarea_bridge_page.clone(),
                page_load_end_handler,
                app_initiated_close.clone(),
            ))
        } else if page_metadata_handler.is_some() || trusted_clipboard_origin.is_some() {
            Some(GhostexGpuiBrowserPageLoadHandler::new(
                page_metadata_handler,
                trusted_clipboard_origin.clone(),
                page_load_end_handler,
                app_initiated_close.clone(),
                page_sound.clone(),
            ))
        } else {
            /*
            CDXC:Onboarding 2026-08-18:
            The handler for a surface with no bridge of its own (the tutorial
            video modal). Every bridged surface above reports the same edge
            from inside its own handler, because the client has one LoadHandler
            slot and a second handler would displace the bridge install.
            */
            page_load_end_handler
                .map(|handler| {
                    GhostexGpuiPageLoadEndHandler::new(handler, app_initiated_close.clone())
                })
                .or_else(|| {
                    cfg!(target_os = "macos")
                        .then(|| GhostexGpuiClosingLoadHandler::new(app_initiated_close.clone()))
                })
        };
        let jsdialog_handler = cfg!(target_os = "macos")
            .then(|| GhostexGpuiClosingJSDialogHandler::new(app_initiated_close.clone()));
        // Every GPUI CEF browser needs the client's life-span handler so
        // DoClose is always handled and CEF can never close the host GPUI
        // window when a browser is dropped.
        let mut client = Some(GhostexGpuiCefClient::new(
            Some(GhostexGpuiLifeSpanHandler::new(
                popup_open_handler,
                code_window_popup_handler,
                browser_lifecycle_handler,
                false,
                sandboxed_extension,
                app_initiated_close.clone(),
            )),
            Some(context_menu_handler),
            display_handler,
            find_handler,
            load_handler,
            project_workarea_bridge_event_handler,
            project_workarea_bridge_page,
            extension_bridge_surface.clone(),
            extension_bridge_event_handler,
            request_handler,
            permission_handler,
            Some(GhostexGpuiCefFocusHandler::new()),
            keyboard_handler,
            download_handler,
            jsdialog_handler,
            app_initiated_close.clone(),
            windowless.then(|| view.render_handler()),
            page_sound.clone(),
        ));
        let mut request_context = cef_request_context_for_profile(profile)
            .map_err(|error| format!("failed to create GPUI CEF request context: {error}"))?;
        if sandboxed_extension {
            browser_password_manager::disable_non_proxied_udp_webrtc(&request_context);
        }
        if let Some(origin) = trusted_clipboard_origin.as_deref() {
            let origin = CefString::from(origin);
            request_context.set_content_setting(
                Some(&origin),
                Some(&origin),
                ContentSettingTypes::CLIPBOARD_READ_WRITE,
                ContentSettingValues::ALLOW,
            );
        }
        let browser = cef::browser_host_create_browser_sync(
            Some(&window_info),
            client.as_mut(),
            Some(&creation_url),
            Some(&browser_settings),
            extra_info.as_mut(),
            Some(&mut request_context),
        )
        .ok_or_else(|| {
            "cef-rs child browser creation returned null (request context still initializing)"
                .to_string()
        })?;
        #[cfg(target_os = "macos")]
        let mut retained_native_view = std::ptr::null_mut();
        if let Some(host) = browser.host() {
            let native_view = host_view_key(&host);
            if windowless {
                host.set_windowless_frame_rate(OFFSCREEN_FRAME_RATE);
                view.frame_rate().note_load_activity(&browser);
                if view.frame_rate().external_begin_frame() {
                    note_page_asked_for_frames(browser.identifier());
                }
            } else {
                #[cfg(target_os = "macos")]
                {
                    retained_native_view = platform::retain_native_view(native_view);
                }
                platform::prepare_native_view_for_focus(native_view);
                #[cfg(target_os = "macos")]
                platform::set_native_view_pinch_zoom_disabled(native_view, pinch_zoom_disabled);
                #[cfg(target_os = "windows")]
                platform::set_native_view_background_color(
                    native_view,
                    browser_settings.background_color,
                );
            }
            register_native_view_browser(
                native_view,
                &browser,
                uses_system_page_appearance,
                keyboard_zoom_enabled,
            );
            if let Some(appearance) = app_page_appearance(profile)
                && !native_view.is_null()
            {
                APP_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
                    views.borrow_mut().insert(native_view as usize, appearance);
                });
                apply_page_color_scheme(&browser, appearance);
            }
        }
        install_page_input_tracker(&browser);
        if uses_system_page_appearance {
            apply_browser_page_appearance(&browser);
            // Set before the first load so the server's first answer is already the mobile page.
            if mobile_user_agent.is_some() {
                apply_browser_mobile_user_agent(&browser, mobile_user_agent);
            }
            note_app_load(&browser, &requested_url);
            if let Some(frame) = browser.main_frame() {
                frame.load_url(Some(&CefString::from(requested_url.as_str())));
            }
        }

        let docked_dev_tools =
            DockedDevTools::new(browser.identifier(), parent_native_view, windowless);
        let created = Self {
            browser: RefCell::new(browser),
            _client: client,
            _request_context: request_context,
            last_bounds: RefCell::new(None),
            last_visible: Cell::new(None),
            last_keep_awake: Cell::new(false),
            motion_hidden: Cell::new(false),
            first_paint_held: Cell::new(false),
            covered: Cell::new(false),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            corner_radii: Cell::new(([0.0; 4], 0.0)),
            uses_system_page_appearance,
            extension_bridge_installed,
            extension_bridge_surface: extension_bridge_surface
                .filter(|_| extension_bridge_installed),
            app_initiated_close,
            #[cfg(target_os = "macos")]
            retained_native_view: Cell::new(retained_native_view),
            docked_dev_tools,
            windowless,
            screen_origin: Cell::new((0, 0)),
            host_display: Cell::new(None),
            place_waits: Cell::new(false),
            view,
            pinch_zoom: !pinch_zoom_disabled,
            find_sink,
            page_sound,
        };
        if let Some((bounds, scale_factor)) = initial_frame {
            created.set_bounds(bounds, scale_factor);
        }
        Ok(created)
    }

    /// The page renders windowless and GPUI draws it.
    pub fn is_windowless(&self) -> bool {
        self.windowless
    }

    /// The view is on screen (`set_visible(true)` was its last change).
    pub fn is_shown(&self) -> bool {
        self.last_visible.get() == Some(true)
    }

    pub fn extension_bridge_installed(&self) -> bool {
        self.extension_bridge_installed
    }

    /// Whether the main frame still shows the extension page the bridge was installed for.
    ///
    /// CDXC:Extensions 2026-10-25 WHY:
    /// Inbound bridge messages and the bridge install already check the frame URL, but outbound context broadcasts and call answers were sent to whatever document the surface had navigated to, where a third-party page could define `__ghostexExtensionBridgeReceive` and read them (security audit 2026-10-25). Outbound dispatch now requires the same match.
    pub fn extension_bridge_main_frame_matches(&self) -> bool {
        let Some(surface) = self.extension_bridge_surface.as_ref() else {
            return false;
        };
        let browser = self.browser.borrow();
        browser.main_frame().is_some_and(|frame| {
            surface.matches_url(&cef::CefString::from(&frame.url()).to_string())
        })
    }

    pub fn identifier(&self) -> i32 {
        self.browser.borrow().identifier()
    }

    pub fn set_bounds(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        /*
        `scale_factor` is the GPUI window's logical-to-physical ratio at the
        call site. AppKit children are positioned in points and Win32 queries
        per-window DPI itself, but X11 has no per-window scale query at all,
        so the only correct source for the Linux adapter is the value GPUI
        already computed for the parent window.
        */
        let x = bounds.origin.x.as_f32();
        let y = bounds.origin.y.as_f32();
        let width = bounds.size.width.as_f32().max(0.0);
        let height = bounds.size.height.as_f32().max(0.0);
        let raw_bounds = (x, y, width, height, scale_factor);
        self.docked_dev_tools.note_page_frame(bounds, scale_factor);
        {
            let mut last_bounds = self.last_bounds.borrow_mut();
            if last_bounds.as_ref() == Some(&raw_bounds) && !self.place_waits.get() {
                return;
            }
            *last_bounds = Some(raw_bounds);
        }
        if self.windowless {
            // The element's frame in the window (GPUI logical pixels) and the window's scale: the
            // page lays out at that size and paints at that scale. `screen_origin` places what CEF
            // shows outside the page (its own menus, the input method's window).
            let screen = self.screen_origin.get();
            let (page, page_scale) = crate::app::app_zoom::page_place(bounds, scale_factor);
            let taken = self.view.place(
                &self.browser.borrow(),
                PagePlace {
                    size: (
                        page.size.width.round() as i32,
                        page.size.height.round() as i32,
                    ),
                    scale: page_scale,
                    screen: (
                        screen.0 + page.origin.x.round() as i32,
                        screen.1 + page.origin.y.round() as i32,
                    ),
                    display: self.host_display.get(),
                },
            );
            self.place_waits.set(!taken);
            return;
        }

        let rect = cef::Rect {
            x: x.round() as i32,
            y: y.round() as i32,
            width: width.round() as i32,
            height: height.round() as i32,
        };

        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        let native_view = platform::native_view_ptr(host.window_handle());
        /*
        CDXC:CefRuntime 2026-06-14-15:25:
        Match Tauri's CEF child-view model: cef-rs owns the browser host while a thin platform adapter positions the native child view inside the GPUI-owned parent. The adapter respects the parent's coordinate/scale conventions (flipped NSView points on macOS, DPI-scaled physical pixels on Windows) so CEF never overlaps GPUI chrome or sibling surfaces.

        GPUI layout can place a surface on a half logical pixel. Preserve that
        raw rectangle through the platform seam: AppKit can position child
        views in fractional points, while the Windows and X11 adapters round
        only after converting to physical pixels. Rounding here shifted a
        half-point Browser origin by one backing pixel on Retina displays and
        exposed the surface background as a vertical seam.
        */
        let started_at = Instant::now();
        platform::set_native_view_frame(
            native_view,
            x as f64 + agent_wake_offset(browser.identifier()),
            y as f64,
            width as f64,
            height as f64,
            scale_factor,
        );
        let frame_elapsed = started_at.elapsed();
        let resize_started_at = Instant::now();
        host.was_resized();
        let resize_elapsed = resize_started_at.elapsed();
        if cef_resize_diagnostics_enabled() {
            platform::log_resize_diagnostic(
                browser.identifier(),
                rect.width,
                rect.height,
                frame_elapsed.as_micros() as u64,
                resize_elapsed.as_micros() as u64,
                started_at.elapsed().as_micros() as u64,
            );
        }
    }

    /// The page's windowed child view; none for a windowless page.
    pub fn native_view(&self) -> Option<*mut c_void> {
        if self.windowless {
            return None;
        }
        let browser = self.browser.borrow();
        browser
            .host()
            .map(|host| platform::native_view_ptr(host.window_handle()))
    }

    /// The window and its monitor, for the page's `window.screen` (windowless pages only). The
    /// page hears of it with its size, in the `set_bounds` that follows.
    pub fn set_host_display(&self, display: HostDisplay) {
        if self.windowless && self.host_display.replace(Some(display)) != Some(display) {
            self.place_waits.set(true);
        }
    }

    /// Where the window's content starts on screen, in logical pixels (`set_bounds`; windowless).
    pub fn set_screen_origin(&self, origin: gpui::Point<Pixels>) {
        let dips =
            |length: Pixels| crate::app::app_zoom::system_points(length.as_f32()).round() as i32;
        let origin = (dips(origin.x), dips(origin.y));
        if self.screen_origin.replace(origin) != origin {
            *self.last_bounds.borrow_mut() = None;
        }
    }

    /// What the element that draws a windowless page reads: its frames, cursor, IME boxes and
    /// drags.
    pub fn offscreen_view(&self) -> &Arc<OffscreenView> {
        &self.view
    }

    pub fn is_loading(&self) -> bool {
        self.browser.borrow().is_loading() != 0
    }

    /// Asks a windowless page to draw all of itself again.
    pub fn draw_again(&self) {
        let browser = self.browser.borrow();
        if let Some(host) = browser.host() {
            host.invalidate(cef::PaintElementType::VIEW);
            self.view.frame_rate().note_load_activity(&browser);
        }
    }

    /// Whether this windowless page (or its docked DevTools) retains CPU/GPU frame buffers.
    pub fn has_retained_offscreen_frames(&self) -> bool {
        if !self.windowless {
            return false;
        }
        self.view.frames().has_retained_frame()
            || self
                .docked_dev_tools
                .page()
                .is_some_and(|(_, view)| view.frames().has_retained_frame())
    }

    /// Drops retained offscreen CPU/GPU frame buffers for a hidden windowless page (and its docked
    /// DevTools if open). Returns true if anything was released.
    pub fn evict_offscreen_frames(&self) -> bool {
        if !self.windowless {
            return false;
        }
        let mut evicted = self.view.frames().evict();
        if let Some((_, view)) = self.docked_dev_tools.page() {
            evicted |= view.frames().evict();
        }
        evicted
    }

    /// Marks any pending offscreen frame wake as seen on this windowless page (and its docked
    /// DevTools if open) so a subsequent late frame or post-show repaint always wakes the surface.
    pub fn clear_offscreen_woken(&self) {
        if !self.windowless {
            return;
        }
        self.view.frames().woken_seen();
        if let Some((_, view)) = self.docked_dev_tools.page() {
            view.frames().woken_seen();
        }
    }

    /// The page's CEF browser, for the element's input.
    pub fn cef_browser(&self) -> cef::Browser {
        self.browser.borrow().clone()
    }

    /// Runs `waker` (from any thread) when a windowless page has something new to draw.
    pub fn set_frame_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        self.view.frames().set_waker(waker.clone());
        self.docked_dev_tools.set_waker(waker);
    }

    /// Whether a trackpad pinch reaches the page (CDXC:CefRuntime 2026-10-01 in `new`).
    pub fn pinch_zoom(&self) -> bool {
        self.pinch_zoom
    }

    /// The key this page is registered under in the registries kept by native view (a windowless
    /// page has no view of its own; `host_view_key`).
    pub fn view_key(&self) -> Option<*mut c_void> {
        let browser = self.browser.borrow();
        browser.host().map(|host| host_view_key(&host))
    }

    /// Whether a windowless page is on screen (`set_visible`) and its frames may be drawn: not
    /// before its first paint while held (`hold_until_first_paint`).
    pub fn frames_shown(&self) -> bool {
        self.last_visible.get() == Some(true) && !self.first_paint_held.get()
    }

    /// The top-left corner of the page's view in the window, where GPUI last placed it.
    pub fn view_origin(&self) -> Option<gpui::Point<Pixels>> {
        self.last_bounds
            .borrow()
            .map(|(x, y, ..)| gpui::point(gpui::px(x), gpui::px(y)))
    }

    /// Whether `bounds` differs from the frame the native view last took.
    pub fn bounds_differ(&self, bounds: Bounds<Pixels>, scale_factor: f32) -> bool {
        let raw_bounds = (
            bounds.origin.x.as_f32(),
            bounds.origin.y.as_f32(),
            bounds.size.width.as_f32().max(0.0),
            bounds.size.height.as_f32().max(0.0),
            scale_factor,
        );
        self.last_bounds.borrow().as_ref() != Some(&raw_bounds)
    }

    /// Rounds the native view's corners: `radii` is top-left, top-right, bottom-right, bottom-left in
    /// GPUI logical pixels (0 keeps a corner square), `scale_factor` the window's, as `set_bounds`
    /// takes it. The platform adapter keeps the shape across later frame changes.
    /// SEE-ALSO: app/element/work_area_frame.rs (`clip_native_view_to_work_area_frame`), which asks
    /// for the card's inner corners.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub fn set_corner_radii(&self, radii: [f32; 4], scale_factor: f32) {
        if self.windowless {
            return;
        }
        let (last_radii, last_scale) = self.corner_radii.get();
        let square = |radii: [f32; 4]| radii.iter().all(|radius| *radius <= 0.0);
        if last_radii == radii && (last_scale == scale_factor || square(radii)) {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        self.corner_radii.set((radii, scale_factor));
        platform::set_native_view_corner_radii(
            platform::native_view_ptr(host.window_handle()),
            radii,
            scale_factor,
        );
    }

    /// Makes the page transparent for the frames a panel slides (app/panel_motion.rs), keeping its
    /// last frame. Unlike `set_visible(false)` this neither blurs the page nor hides its view, which
    /// would hand the window's keyboard focus elsewhere. Coming back, the page fades in over
    /// `fade_in` (macOS), so it arrives the way the panel's other content does.
    pub fn set_motion_hidden(&self, hidden: bool, fade_in: std::time::Duration) {
        // DevTools beside the page slides with it; a covered page keeps it off screen anyway.
        if cfg!(target_os = "macos") || hidden || !self.covered.get() {
            self.docked_dev_tools.set_motion_hidden(hidden, fade_in);
        }
        // A windowless page is drawn in GPUI's paint order and clipped like anything else.
        if self.windowless || self.motion_hidden.get() == hidden {
            return;
        }
        self.motion_hidden.set(hidden);
        // macOS holds an unpainted page with the same opacity (`hold_until_first_paint`), which
        // the slide's end must not lift.
        if cfg!(target_os = "macos") && self.first_paint_held.get() {
            return;
        }
        // Outside macOS the slide's end would show a view that something still covers.
        if cfg!(not(target_os = "macos")) && !hidden && self.covered.get() {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        platform::set_native_view_motion_hidden(
            platform::native_view_ptr(host.window_handle()),
            hidden,
            fade_in.as_secs_f64(),
        );
    }

    /// Whether the page's view is off screen for a cover (`set_covered`).
    pub fn is_covered(&self) -> bool {
        self.covered.get()
    }

    /// Takes the page's view off screen while something GPUI draws covers it, and puts it back
    /// after (`app/element/page_cover.rs`; the picture standing in for it is GPUI's). Unlike
    /// `set_visible(false)` the page is neither blurred nor counted as hidden: it stays the page
    /// on screen, only out of the way.
    pub fn set_covered(&self, covered: bool) {
        // GPUI draws over a windowless page like over anything else.
        if self.windowless || self.covered.get() == covered {
            return;
        }
        self.covered.set(covered);
        note_page_view_on_screen(
            self.identifier(),
            !covered && self.last_visible.get() == Some(true),
        );
        self.sync_dev_tools_shown();
        // Off screen anyway: `set_visible(true)` shows it unless it is still covered.
        if self.last_visible.get() != Some(true) {
            return;
        }
        // Outside macOS a panel slide hides the view itself (`set_motion_hidden`) and shows it
        // when the slide settles.
        if cfg!(not(target_os = "macos")) && self.motion_hidden.get() {
            return;
        }
        let Some(native_view) = self.native_view() else {
            return;
        };
        platform::set_native_view_visible(native_view, !covered);
    }

    pub fn set_visible(&self, visible: bool) {
        self.set_visible_with_keep_awake(visible, false);
    }

    /// Shows or hides the page. When `keep_awake` is true while `visible` is false (the page is on
    /// screen behind its loading skeleton), Chromium stays un-throttled (`was_hidden(0)` on
    /// windowless pages and awake on X11) so initial load and first workbench paint run at full
    /// foreground speed instead of background-tab throttling.
    pub fn set_visible_with_keep_awake(&self, visible: bool, keep_awake: bool) {
        let effective_awake = visible || keep_awake;
        if self.last_visible.get() == Some(visible) && self.last_keep_awake.get() == keep_awake {
            return;
        }
        // CDXC:Diagnostics 2026-08-24: hiding a CEF surface
        // blurs its document (relatedTarget null in the page) without any
        // first-responder transition, so this is the only place a
        // visibility-driven focus loss can be observed. Real transitions
        // only — the unchanged case returned above.
        if self.last_visible.get() != Some(visible) {
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.surfaceVisibilityChanged",
                serde_json::json!({
                    "browserId": self.identifier(),
                    "visible": visible,
                }),
            );
        }
        if !visible {
            self.blur();
        }
        // An agent has the page awake out of sight (agent_page_wake.rs): its view goes back to its
        // place first, and the next paint places it anew.
        if end_agent_page_wake(self.identifier()) {
            *self.last_bounds.borrow_mut() = None;
        }

        let browser = self.browser.borrow();
        if visible && self.uses_system_page_appearance {
            apply_browser_page_appearance(&browser);
        }
        let Some(host) = browser.host() else {
            return;
        };
        if self.windowless {
            let view_key = host_view_key(&host);
            set_cef_native_view_hidden(view_key, !visible);
            if !visible {
                self.view.frames().set_popup(None);
            }
            /*
            CDXC:CefRuntime 2026-12-09 WHY:
            A hidden windowless page is only marked hidden (`was_hidden`), which stops its painting the way a background tab's stops; its frame rate stays 60. A page off screen used to drop to one frame a second, and Chromium kept that slow tick after the page came back, so a page opened while its project was off screen stayed blank for about two seconds after the switch and its first dropdown click opened nothing until a later frame. Coming back it is told it is shown, then asked for a fresh frame at once.
            */
            host.was_hidden(c_int::from(!effective_awake));
            if visible {
                host.invalidate(cef::PaintElementType::VIEW);
                self.view.frame_rate().note_load_activity(&browser);
                // One given the keyboard while it was still hidden (an island that slides back in)
                // did not take it.
                if windowless_page_has_focus(self.identifier()) {
                    host.set_focus(1);
                }
            }
            self.last_visible.set(Some(visible));
            self.last_keep_awake.set(keep_awake);
            note_page_view_on_screen(self.identifier(), visible);
            if visible && !self.is_waiting() {
                release_held_download(view_key);
            }
            drop(browser);
            self.sync_dev_tools_shown();
            return;
        }
        let native_view = platform::native_view_ptr(host.window_handle());
        set_cef_native_view_hidden(native_view, !visible);
        #[cfg(target_os = "linux")]
        platform::set_native_view_asleep(native_view, !effective_awake);
        platform::set_native_view_visible(native_view, visible && !self.covered.get());
        self.last_visible.set(Some(visible));
        self.last_keep_awake.set(keep_awake);
        note_page_view_on_screen(self.identifier(), visible && !self.covered.get());
        if visible && !self.is_waiting() {
            release_held_download(native_view);
        }
        drop(browser);
        self.sync_dev_tools_shown();
    }

    /// DevTools beside the page is on screen exactly while the page is, and not covered.
    pub(crate) fn sync_dev_tools_shown(&self) {
        self.docked_dev_tools
            .set_shown(self.last_visible.get() == Some(true) && !self.covered.get());
    }

    /// Whether DevTools is open beside the page.
    pub fn dev_tools_docked(&self) -> bool {
        self.docked_dev_tools.is_open()
    }

    /// Where GPUI last placed DevTools beside the page, while it is open.
    pub fn dev_tools_bounds(&self) -> Option<Bounds<Pixels>> {
        self.docked_dev_tools.bounds()
    }

    /// Places DevTools beside the page, in window coordinates (`set_bounds`'s).
    pub fn place_dev_tools(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        self.docked_dev_tools.place(bounds, scale_factor);
        self.sync_dev_tools_shown();
    }

    pub fn dev_tools_bounds_differ(&self, bounds: Bounds<Pixels>, scale_factor: f32) -> bool {
        self.docked_dev_tools.bounds_differ(bounds, scale_factor)
    }

    pub fn set_dev_tools_motion_hidden(&self, hidden: bool, fade_in: std::time::Duration) {
        self.docked_dev_tools.set_motion_hidden(hidden, fade_in);
    }

    /// DevTools' own view, while it is open beside the page.
    pub fn dev_tools_native_view(&self) -> Option<*mut c_void> {
        self.docked_dev_tools.native_view()
    }

    /// DevTools' own windowless page, while it is open beside a windowless page.
    pub fn dev_tools_page(&self) -> Option<(cef::Browser, Arc<OffscreenView>)> {
        self.docked_dev_tools.page()
    }

    /// See `set_corner_radii`, for DevTools beside the page.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub fn set_dev_tools_corner_radii(&self, radii: [f32; 4], scale_factor: f32) {
        self.docked_dev_tools.set_corner_radii(radii, scale_factor);
    }

    /// Runs `handler` when DevTools opens or closes beside the page, on the main thread.
    pub fn on_dev_tools_change(&self, handler: StdRc<dyn Fn()>) {
        self.docked_dev_tools.on_change(handler);
    }

    pub(crate) fn reparent_native_view(&self, parent: *mut c_void, from: *mut c_void) {
        self.docked_dev_tools.set_parent(parent, from);
        if self
            .native_view()
            .is_some_and(|view| platform::reparent_pane_native_view(view, parent, from))
        {
            *self.last_bounds.borrow_mut() = None;
        }
    }

    pub fn order_front(&self) {
        /*
        CDXC:Titlebar 2026-07-09:
        Native child views stack in creation order, and terminal host views
        keep being appended as sessions mount. Reused overlay CEF surfaces
        (titlebar dropdown panels) must re-assert their top sibling position
        when shown, or they reappear underneath newer terminal views. Only
        intentional overlay surfaces may call this; normal laid-out surfaces
        rely on non-overlapping frames instead of z-order.
        */
        // A windowless page is drawn in GPUI's paint order: there is no view to raise.
        if self.windowless {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        platform::order_native_view_front(platform::native_view_ptr(host.window_handle()));
        self.docked_dev_tools.order_front();
    }

    /// What the page's view shows right now, as an identity that changes when its compositor hands
    /// it a new surface; 0 when it shows nothing or the platform cannot tell.
    pub fn content_identity(&self) -> u64 {
        // A windowless page: changes each time it has a new frame.
        if self.windowless {
            return self.view.frames().generation();
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return 0;
        };
        platform::native_view_content_identity(platform::native_view_ptr(host.window_handle()))
    }

    pub fn focus(&self) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        /*
        CDXC:FocusRouting 2026-06-14-16:31:
        Web-page text fields inside CEF must regain both native focus ownership (AppKit first responder / Win32 keyboard focus) and Chromium browser focus after GPUI chrome has been focused. Without this handoff, command shortcuts such as Cmd+A can stay routed to GPUI instead of selecting text in the active page input.
        */
        if self.windowless {
            // The element that draws it has GPUI focus (app/element/cef_surface.rs).
            let view_key = host_view_key(&host);
            set_active_cef_native_view(view_key as usize);
            note_windowless_page_focus(browser.identifier(), true);
            host.set_focus(1);
            return;
        }
        if platform::focus_native_view(platform::native_view_ptr(host.window_handle())) {
            host.set_focus(1);
        }
    }

    pub fn blur(&self) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        /*
        CDXC:Browser 2026-06-23-11:32:
        Hiding a GPUI Browser CEF child view for sleep, mode switch, or tab drag must also release Chromium focus and runtime active-view bookkeeping so hidden pages cannot keep command-dispatch ownership. This is a narrow native-view boundary blur; it does not destroy the CEF browser, change layout, persist data, log content, or synthesize native hit routing.
        */
        note_windowless_page_focus(browser.identifier(), false);
        host.set_focus(0);
        clear_active_native_view_if_matching(host_view_key(&host));
    }

    #[allow(dead_code)] // no caller: Select All goes through select_all_in_browser; kept to mirror cef/unsupported.rs
    pub fn select_all(&self) {
        self.focus();
        let browser = self.browser.borrow();
        select_all_in_browser(&browser);
    }

    /// Lightweight idle BeginFrame probe for visible windowless pages (`frame_rate.rs`). A page kept
    /// awake behind its loading skeleton is asked more often: nothing else makes it draw, and it has
    /// to have drawn before the skeleton lifts.
    pub fn idle_probe(&self) {
        if !self.windowless {
            return;
        }
        if self.last_visible.get() == Some(true) {
            let browser = self.browser.borrow();
            self.view.frame_rate().idle_probe(&browser);
        } else if self.last_keep_awake.get() {
            let browser = self.browser.borrow();
            self.view.frame_rate().loading_probe(&browser);
        }
        self.docked_dev_tools.idle_probe();
    }

    pub fn load_url(&self, url: &str) {
        let browser = self.browser.borrow();
        note_app_load(&browser, url);
        if let Some(frame) = browser.main_frame() {
            frame.load_url(Some(&cef::CefString::from(url)));
        }
        if self.windowless {
            self.view.frame_rate().note_load_activity(&browser);
        }
    }

    /// The address its main frame shows, as Chromium has it: a page cannot make this up.
    pub fn main_frame_address(&self) -> Option<String> {
        let frame = self.browser.borrow().main_frame()?;
        Some(cef::CefString::from(&frame.url()).to_string())
    }

    /// How long an extension's page has been without its server.
    pub fn extension_server_gone_for(&self) -> Option<std::time::Duration> {
        extension_server_gone_for(self.identifier())
    }

    /// Whether any extension's page lost its server in the last `time`.
    pub fn extension_server_gone_within(time: std::time::Duration) -> bool {
        extension_server_gone_within(time)
    }

    /// Whether it shows Chromium's error page instead of the page.
    pub fn page_load_failed(&self) -> bool {
        page_load_failed(self.identifier())
    }

    pub fn execute_java_script_in_main_frame(&self, script: &str) -> bool {
        let browser = self.browser.borrow();
        let Some(frame) = browser.main_frame() else {
            return false;
        };
        /*
        CDXC:Browser 2026-06-23-11:04:
        GPUI Browser feedback tools now use CEF's normal main-frame JavaScript execution path for app-owned injection scripts. Pass a synthetic script URL and return only main-frame availability so this backend does not log page URLs, titles, script bodies, user content, JS errors, cookies, tokens, paths, command text, or terminal content.

        CDXC:FocusRouting 2026-07-15:
        App-owned renderer notifications are sideband state delivery, not an
        input-focus action. Executing one must preserve the current GPUI,
        terminal, or CEF responder; callers that represent an explicit user
        focus action invoke `focus` separately. Focusing here caused sidebar
        attention/session-selection notifications to steal keyboard ownership
        synchronously during terminal mouse-down handling.
        */
        frame.execute_java_script(
            Some(&cef::CefString::from(script)),
            Some(&cef::CefString::from(BROWSER_APP_OWNED_SCRIPT_URL)),
            1,
        );
        true
    }

    pub fn can_go_back(&self) -> bool {
        self.browser.borrow().can_go_back() != 0
    }

    pub fn go_back(&self) {
        if !self.can_go_back() {
            return;
        }
        self.focus();
        self.browser.borrow().go_back();
    }

    pub fn can_go_forward(&self) -> bool {
        self.browser.borrow().can_go_forward() != 0
    }

    pub fn go_forward(&self) {
        if !self.can_go_forward() {
            return;
        }
        self.focus();
        self.browser.borrow().go_forward();
    }

    /// The page plays on without a sound. Only a Browser page is still muted after it loads another
    /// document (`PageSound::mute_new_document`).
    /// The page was opened before the reader gets to it: until then it can ask nothing of the app
    /// (`page_is_waiting`).
    pub fn set_waiting(&self, waiting: bool) {
        note_page_waiting(self.identifier(), waiting);
        if !waiting
            && self.last_visible.get() == Some(true)
            && let Some(host) = self.browser.borrow().host()
        {
            release_held_download(host_view_key(&host));
        }
    }

    pub fn is_waiting(&self) -> bool {
        page_is_waiting(self.identifier())
    }

    pub fn set_muted(&self, muted: bool) {
        let browser = self.browser.borrow();
        if let Some(sound) = &self.page_sound {
            sound.set_muted(&browser, muted);
        } else if let Some(host) = browser.host() {
            host.set_audio_muted(c_int::from(muted));
        }
    }

    pub fn reload(&self) {
        self.focus();
        let browser = self.browser.borrow();
        browser.reload();
        if self.windowless {
            self.view.frame_rate().note_load_activity(&browser);
        }
    }

    /// Switches the page's user agent and reloads it so the site serves the matching layout.
    pub fn set_mobile_user_agent(&self, agent: Option<BrowserMobileUserAgent>) {
        apply_browser_mobile_user_agent(&self.browser.borrow(), agent);
        self.browser.borrow().reload();
    }

    pub fn stop_load(&self) {
        self.focus();
        self.browser.borrow().stop_load();
    }

    pub fn find_text(&self, search_text: &str, forward: bool, find_next: bool) {
        let search_text = search_text.trim();
        if search_text.is_empty() {
            self.stop_finding(true);
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        host.find(
            Some(&CefString::from(search_text)),
            forward as c_int,
            0,
            find_next as c_int,
        );
    }

    /// The address of the page's main frame, empty while it has none.
    pub fn page_url(&self) -> String {
        let frame = self.browser.borrow().main_frame();
        frame.map_or_else(String::new, |frame| {
            CefString::from(&frame.url()).to_string()
        })
    }

    /// Where Ctrl+F in the page and the find counts go for a page made without a page metadata
    /// handler (`BrowserFindCallbacks`); a page with one reports them through it.
    pub fn set_find_callbacks(&self, callbacks: Option<BrowserFindCallbacks>) {
        *self.find_sink.borrow_mut() = callbacks;
    }

    pub fn stop_finding(&self, clear_selection: bool) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        host.stop_finding(clear_selection as c_int);
    }

    pub fn zoom_level(&self) -> f64 {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return 0.0;
        };
        host.zoom_level()
    }

    pub fn zoom_in(&self) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        host.zoom(ZoomCommand::IN);
    }

    pub fn zoom_out(&self) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        host.zoom(ZoomCommand::OUT);
    }

    pub fn set_zoom_level(&self, level: f64) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        host.set_zoom_level(level);
    }

    pub fn reset_zoom(&self) {
        let browser = self.browser.borrow();
        let Some(host) = browser.host() else {
            return;
        };
        /*
        CDXC:Browser 2026-06-22-11:59:
        Zoom reset in the GPUI browser toolbar must use Chromium's browser-host zoom level, matching native CEF behavior and avoiding CSS, JavaScript, overlay, or fallback scaling.
        */
        host.zoom(ZoomCommand::RESET);
    }

    pub fn toggle_dev_tools(&self) {
        /*
        CDXC:Browser 2026-06-22-11:50:
        Browser toolbar DevTools is a real CEF host action in GPUI. Toggle the browser's associated DevTools surface through CEF itself so the toolbar action is not a silent placeholder and no GPUI overlay, hidden hit region, or synthetic coordinate routing is introduced.

        CDXC:Browser 2026-12-08: DevTools opens beside the page in its pane (docked_devtools.rs);
        the same toggle closes it, or the window it fell back to.
        */
        if self.docked_dev_tools.is_open() {
            self.docked_dev_tools.close();
            return;
        }
        {
            let mut browser = self.browser.borrow_mut();
            let Some(host) = browser.host() else {
                return;
            };
            if host.has_dev_tools() != 0 {
                host.close_dev_tools();
                return;
            }
            show_browser_dev_tools(Some(&mut browser), None);
        }
        self.sync_dev_tools_shown();
    }
}

fn finish_browser_close(
    browser: cef::Browser,
    client: Option<cef::Client>,
    request_context: cef::RequestContext,
    windowless: bool,
    view_key: Option<*mut c_void>,
    #[cfg(target_os = "macos")] retained_native_view: *mut c_void,
) {
    if windowless {
        if let Some(view_key) = view_key {
            unregister_native_view_browser(view_key);
        }
        // On macOS, defer close_browser(1) until a cross-host blank navigation closes any
        // Chromium web-modal dialog while AlloyWebContentsDialogHelper is still alive (GitHub
        // #1357, `macos_deferred_close.rs`). A windowless page has no view to hold on to.
        #[cfg(target_os = "macos")]
        {
            begin_macos_deferred_close(browser, client, request_context, std::ptr::null_mut());
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (&client, &request_context);
            if let Some(host) = browser.host() {
                host.close_browser(1);
                // Queued only: the pump runs the close soon (CDXC:CefRuntime 2026-07-11 in `drop`).
                platform::schedule_message_pump_work(0);
            }
        }
        return;
    }
    // The view this browser holds (macOS), never one read back from CEF now: CEF's handle is
    // a plain pointer that outlived its view before the browser held one.
    // On macOS, defer releasing the view and calling close_browser(1) until a cross-host blank
    // navigation closes any Chromium web-modal dialog while AlloyWebContentsDialogHelper is
    // still alive (GitHub #1357, `macos_deferred_close.rs`).
    #[cfg(target_os = "macos")]
    {
        if !retained_native_view.is_null() {
            unregister_native_view_browser(retained_native_view);
            begin_macos_deferred_close(browser, client, request_context, retained_native_view);
            return;
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(host) = browser.host() {
        let native_view = platform::native_view_ptr(host.window_handle());
        unregister_native_view_browser(native_view);
        platform::release_native_view(native_view);
        begin_linux_deferred_close(browser, client, request_context, native_view);
        return;
    }
    #[cfg(not(target_os = "linux"))]
    if let Some(host) = browser.host() {
        let _ = (&client, &request_context);
        #[cfg(not(target_os = "macos"))]
        {
            let native_view = platform::native_view_ptr(host.window_handle());
            unregister_native_view_browser(native_view);
            platform::release_native_view(native_view);
        }
        host.close_browser(1);
        /*
        CDXC:CefRuntime 2026-07-11:
        CefBrowser drops happen inside gpui entity updates while the
        AppCell is borrowed. Pumping cef::do_message_loop_work() inline
        here ran arbitrary Chromium tasks and CEF handler callbacks
        synchronously in that borrowed context (a handler touching the
        app re-borrows the AppCell and panics), could nest CEF's message
        loop work if the drop itself ran from a scheduled pump step
        (which CEF forbids, and the ObjC-side re-entrancy guard cannot
        see direct calls), and added unbounded main-thread latency to
        the update. Nothing requires the close to complete within drop:
        close_browser(1) only queues the teardown, so ask the external
        message pump (the same scheduling entry
        BrowserProcessHandler::on_schedule_message_pump_work uses) to
        run soon and let CEF process the close on later runloop turns.

        CDXC:CefRuntime 2026-08-24:
        release_native_view above destroys the CEF child view/window
        (removeFromSuperview on macOS, DestroyWindow on Windows), which can complete the whole browser close
        synchronously before close_browser(1) even runs — in that case CEF
        skips DoClose and close_browser is a no-op backstop. Callbacks that
        can fire synchronously in that window (on_before_close) touch only
        thread-local registries, never the gpui App.
        On Linux `begin_linux_deferred_close` above tears down Aura's child
        window first and then lets CEF close `CefWindowX11` before
        on_before_close removes the embed host.
        */
        platform::schedule_message_pump_work(0);
    }
}

impl Drop for CefBrowser {
    fn drop(&mut self) {
        let browser_id = self.identifier();
        self.app_initiated_close.set(true);
        self.docked_dev_tools.page_closing();
        forget_page_keep_awake_probe(browser_id);
        forget_page_load_failed(browser_id);
        forget_extension_server_gone(browser_id);
        forget_claude_cloud_page_probe(browser_id);
        forget_first_paint_hold(browser_id);
        forget_page_bridge_wait(browser_id);
        site_prompts_browser_closed(browser_id);
        #[cfg(target_os = "macos")]
        if let Some(view) = self.native_view() {
            platform::dispose_sidebar_hover_reveal(view);
        }
        let windowless = self.windowless;
        let view_key = windowless.then(|| self.view_key()).flatten();
        if windowless {
            self.view.frames().clear();
        }
        let browser = self.browser.borrow().clone();
        let client = self._client.take();
        let request_context = self._request_context.clone();
        #[cfg(target_os = "macos")]
        let retained_native_view = self.retained_native_view.replace(std::ptr::null_mut());

        if browser_has_pending_download_dialog(browser_id) {
            // Hide the closed tab immediately while keeping `WebContents` alive until CEF's
            // in-flight `ChooseDownloadPath` reaches `on_file_dialog` (download_close_guard.rs).
            if windowless {
                if let Some(key) = view_key {
                    forget_held_download(key);
                    set_cef_native_view_hidden(key, true);
                }
                if let Some(host) = browser.host() {
                    host.was_hidden(1);
                }
            } else {
                #[cfg(target_os = "macos")]
                if !retained_native_view.is_null() {
                    forget_held_download(retained_native_view);
                    set_cef_native_view_hidden(retained_native_view, true);
                    platform::set_native_view_visible(retained_native_view, false);
                }
                #[cfg(not(target_os = "macos"))]
                if let Some(host) = browser.host() {
                    let native_view = platform::native_view_ptr(host.window_handle());
                    forget_held_download(native_view);
                    set_cef_native_view_hidden(native_view, true);
                    platform::set_native_view_visible(native_view, false);
                }
            }
            defer_close_for_pending_download(
                browser_id,
                Box::new(move || {
                    finish_browser_close(
                        browser,
                        client,
                        request_context,
                        windowless,
                        view_key,
                        #[cfg(target_os = "macos")]
                        retained_native_view,
                    );
                }),
            );
            return;
        }
        finish_browser_close(
            browser,
            client,
            request_context,
            windowless,
            view_key,
            #[cfg(target_os = "macos")]
            retained_native_view,
        );
    }
}

pub(crate) fn cef_root_cache_path() -> Result<PathBuf> {
    let path = cef_root_cache_dir();
    std::fs::create_dir_all(&path).context("failed to create GPUI CEF root cache directory")?;
    Ok(path)
}

/// Chromium's cache and profile folder (`cef_root_cache_path`), without creating it: Uninstall
/// removes it with the runtime (app/helpers/web_runtime_removed.rs).
pub(crate) fn cef_root_cache_dir() -> PathBuf {
    /*
    CDXC:Telemetry 2026-06-23-13:18:
    The explicit CEF root cache path prevents Chromium from falling back to its platform default user-data folder. The built-in Default Browser profile and first-party app-UI surfaces use the durable global context, while generated Browser profiles remain memory-backed.
    */
    let os_default_root = Some(crate::shared_settings::ghostex_storage_paths().cef_cache_dir());
    std::env::var_os("GHOSTEX_GPUI_CEF_CACHE_DIR")
        .map(PathBuf::from)
        .or(os_default_root)
        .unwrap_or_else(|| std::env::temp_dir().join("ghostex-gpui/cef"))
}

pub(crate) fn cef_request_context_for_profile(profile: &str) -> Result<cef::RequestContext> {
    if !context_initialized() {
        anyhow::bail!("CEF runtime is not initialized");
    }
    if profile.starts_with("remote-") {
        return super::remote_browser::remote_browser_request_context(profile);
    }
    if cef_profile_is_workspace(profile) {
        return super::workspace_browser::workspace_browser_request_context(profile);
    }
    /*
    CDXC:Browser 2026-07-16:
    Browser profile ids are app-global rather than project- or tab-scoped. The
    built-in Default profile uses CEF's pre-initialized durable global context,
    so ordinary logins survive app restarts and are visible from every
    Default-profile tab/project. Generated profiles remain separate and
    memory-backed. Workspace profiles (`workspace-<id>`) are disk-backed and
    only reach here after their context reported itself initialized
    (workspace_browser.rs).

    CDXC:CefRuntime 2026-07-09-03:40:
    First-party app-UI surfaces (sidebar, app modal, titlebar panels, project workareas) need durable localStorage for UI state (collapse state, Show more/less, project order), matching how the macOS sidebar WKWebViews use the persistent default WKWebsiteDataStore. They and the built-in Default Browser profile use CEF's global persistent request context, which is initialized with the runtime before synchronous browser creation. Creating a new disk-backed request context here races its asynchronous initialization and causes CreateBrowserSync to return null during app startup. Generated Browser profiles stay memory-backed.
    */
    let profile_segment = cef_profile_cache_segment(profile)
        .unwrap_or("default")
        .to_string();
    if cef_profile_is_app_ui(&profile_segment) || profile_segment == "default" {
        return CEF_GLOBAL_REQUEST_CONTEXT.with(|cached| {
            if let Some(context) = cached.borrow().as_ref() {
                return Ok(context.clone());
            }
            let context = cef::request_context_get_global_context()
                .context("failed to access GPUI CEF global persistent request context")?;
            *cached.borrow_mut() = Some(context.clone());
            Ok(context)
        });
    }
    CEF_REQUEST_CONTEXTS_BY_PROFILE.with(|contexts| {
        if let Some(context) = contexts.borrow().get(&profile_segment) {
            return Ok(context.clone());
        }

        let settings = cef::RequestContextSettings {
            persist_session_cookies: 0,
            ..Default::default()
        };
        let context = cef::request_context_create_context(Some(&settings), None)
            .context("failed to create GPUI CEF profile request context")?;
        contexts
            .borrow_mut()
            .insert(profile_segment, context.clone());
        Ok(context)
    })
}

/// Clears a generated Browser profile ("Profile N", memory-backed) as it is deleted: its cookies
/// and sign-ins, saved HTTP logins, cache and open connections, and drops its context, so its
/// history and site answers go with it and a later page never reuses them. Its pages must be
/// closed or moved first. Default, workspace, remote and app-UI profiles are left alone.
pub(crate) fn clear_memory_browser_profile(profile: &str) {
    if cef_profile_is_workspace(profile) || profile.starts_with("remote-") {
        return;
    }
    let Some(segment) = cef_profile_cache_segment(profile) else {
        return;
    };
    if segment == "default" || cef_profile_is_app_ui(segment) {
        return;
    }
    let Some(context) =
        CEF_REQUEST_CONTEXTS_BY_PROFILE.with(|contexts| contexts.borrow_mut().remove(segment))
    else {
        return;
    };
    use cef::{ImplCookieManager as _, ImplRequestContext as _};
    if let Some(cookies) = context.cookie_manager(None) {
        cookies.delete_cookies(None, None, None);
    }
    context.clear_http_auth_credentials(None);
    context.clear_http_cache(None);
    context.close_all_connections(None);
}

pub(crate) fn cef_profile_is_app_ui(profile_segment: &str) -> bool {
    matches!(
        profile_segment,
        "gpui-sidebar" | "app-modal" | "session-chat"
    ) || profile_segment.starts_with("titlebar-")
        || profile_segment.starts_with("project-workarea-")
}

pub(crate) fn cef_profile_cache_segment(profile: &str) -> Option<&str> {
    let profile = profile.trim();
    if profile.is_empty() || profile.len() > 64 {
        return None;
    }
    if !profile
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        || !profile
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    profile
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        .then_some(profile)
}

/// CEF's DevTools port, or 0 for none.
///
/// CDXC:Browser 2026-10-25 DECISION:
/// User (security audit, Q11): the port was always open on 127.0.0.1, so any local program could drive every Ghostex page; the browser skill now goes through gxserver (cef/shell/devtools_relay.rs). The port opens only for development: when a port variable names one (tooling and `cargo xtask` side-by-side runs set them), or when Settings > Debugging > Show debug UI controls was on at launch (then on 9334, inside the tooling's 9333-9343 scan range, or on a portable copy's own port from its port table). The GPUI-specific variable stays a more specific override so side-by-side runs can split ports.
pub(crate) fn remote_debugging_port() -> i32 {
    [
        "GHOSTEX_GPUI_CEF_REMOTE_DEBUGGING_PORT",
        "GHOSTEX_CEF_REMOTE_DEBUGGING_PORT",
    ]
    .iter()
    .find_map(|name| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|port| *port > 0)
    })
    // A portable copy's port table only says which port to use; like any install, it opens one
    // only in debugging mode (review 2026-11-05: portable copies always opened it, with no token).
    .or_else(|| {
        crate::shared_settings::shared_sidebar_settings_snapshot()
            .debugging_mode()
            .then(|| {
                ghostex_paths::portable::ports()
                    .map_or(9334, |ports| i32::from(ports.cef_remote_debugging))
            })
    })
    .unwrap_or(0)
}

/// Marks the registry keys of windowless pages (`host_view_key`); no real view pointer has them.
const WINDOWLESS_VIEW_KEY_TAG: usize = 0x7EC0_0000_0000_0000;

/// The key a page is registered under in the registries kept by native view: its child view, or,
/// for a windowless page, whose host answers its parent window's handle (shared by every page in
/// that window), a key made from its browser id.
pub(crate) fn host_view_key(host: &cef::BrowserHost) -> *mut c_void {
    if host.is_window_rendering_disabled() != 0 {
        return host.browser().map_or(std::ptr::null_mut(), |browser| {
            (WINDOWLESS_VIEW_KEY_TAG | browser.identifier() as u32 as usize) as *mut c_void
        });
    }
    platform::native_view_ptr(host.window_handle())
}

/// Whether `view` is a windowless page's registry key, never to be handed to the platform.
pub(crate) fn is_windowless_view_key(view: *mut c_void) -> bool {
    (view as usize) & WINDOWLESS_VIEW_KEY_TAG == WINDOWLESS_VIEW_KEY_TAG
}

thread_local! {
    /// Windowless pages whose element has GPUI's keyboard focus, by browser id: the only pages
    /// that may take Chromium's focus (`GhostexGpuiCefFocusHandler`).
    static FOCUSED_WINDOWLESS_PAGES: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
}

pub(crate) fn note_windowless_page_focus(browser_id: c_int, focused: bool) {
    FOCUSED_WINDOWLESS_PAGES.with(|pages| {
        if focused {
            pages.borrow_mut().insert(browser_id);
        } else {
            pages.borrow_mut().remove(&browser_id);
        }
    });
}

pub(crate) fn windowless_page_has_focus(browser_id: c_int) -> bool {
    FOCUSED_WINDOWLESS_PAGES.with(|pages| pages.borrow().contains(&browser_id))
}

pub(crate) fn register_native_view_browser(
    native_view: *mut c_void,
    browser: &cef::Browser,
    uses_system_page_appearance: bool,
    keyboard_zoom_enabled: bool,
) {
    if native_view.is_null() {
        return;
    }

    CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
        browsers
            .borrow_mut()
            .insert(native_view as usize, browser.clone());
    });
    if keyboard_zoom_enabled {
        KEYBOARD_ZOOM_CEF_NATIVE_VIEWS.with(|views| {
            views.borrow_mut().insert(native_view as usize);
        });
    }
    if uses_system_page_appearance {
        SYSTEM_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
            views.borrow_mut().insert(native_view as usize);
        });
    }
}

pub(crate) fn unregister_native_view_browser(native_view: *mut c_void) {
    if native_view.is_null() {
        return;
    }
    #[cfg(target_os = "linux")]
    remove_pointer_focus_handler(native_view);
    remove_page_focus_handler(native_view);
    remove_page_pointer_down_handler(native_view);

    let closed = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow_mut().remove(&(native_view as usize)));
    if let Some(closed) = closed {
        note_windowless_page_focus(closed.identifier(), false);
        note_page_waiting(closed.identifier(), false);
        cef_devtools_relay_browser_closed(closed.identifier());
    }
    KEYBOARD_ZOOM_CEF_NATIVE_VIEWS.with(|views| {
        views.borrow_mut().remove(&(native_view as usize));
    });
    SYSTEM_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
        views.borrow_mut().remove(&(native_view as usize));
    });
    APP_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
        views.borrow_mut().remove(&(native_view as usize));
    });
    set_cef_native_view_hidden(native_view, false);
    forget_held_download(native_view);
    forget_real_user_presses(native_view);
    clear_active_native_view_if_matching(native_view);
}

pub(crate) fn refresh_system_page_appearance_for_native_view(native_view: *mut c_void) -> c_int {
    if !native_view.is_null()
        && let Some(appearance) = APP_PAGE_APPEARANCE_CEF_NATIVE_VIEWS
            .with(|views| views.borrow().get(&(native_view as usize)).copied())
        && let Some(browser) = CEF_BROWSERS_BY_NATIVE_VIEW
            .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned())
    {
        apply_page_color_scheme(&browser, appearance);
        return 1;
    }
    if native_view.is_null()
        || !SYSTEM_PAGE_APPEARANCE_CEF_NATIVE_VIEWS
            .with(|views| views.borrow().contains(&(native_view as usize)))
    {
        return 0;
    }
    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let Some(browser) = browser else {
        return 0;
    };
    apply_browser_page_appearance(&browser);
    1
}

pub(crate) fn clear_active_native_view_if_matching(native_view: *mut c_void) {
    if native_view.is_null() {
        return;
    }

    let _ = ACTIVE_CEF_NATIVE_VIEW.compare_exchange(
        native_view as usize,
        0,
        Ordering::AcqRel,
        Ordering::Acquire,
    );
}

pub(crate) fn clear_active_native_view() {
    ACTIVE_CEF_NATIVE_VIEW.store(0, Ordering::Release);
}

pub(crate) fn select_all_in_browser(browser: &cef::Browser) -> bool {
    if let Some(frame) = browser.focused_frame().or_else(|| browser.main_frame()) {
        frame.select_all();
        true
    } else {
        false
    }
}
