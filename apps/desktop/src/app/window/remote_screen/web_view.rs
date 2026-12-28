//! The system web view that shows a computer's screen in the remote screen window: WKWebView
//! through native/macos/GpuiRemoteScreenWebView.m, WebView2 through wry on Windows. It is a child
//! view of the window placed at the bounds the window lays out, and it is removed when this value
//! drops. Linux draws the screen itself (native_viewer.rs).
//!
//! The page has no toolbar here: the window's top bar tells it what to do through `tell`, and it
//! answers through `heard` (the vendored page's web/src/client/host.ts).
//!
//! CDXC:RemoteScreen 2026-11-27 WHY: not CEF. The viewer decodes H.264 with WebCodecs and
//! Ghostex's CEF has no H.264 (VideoDecoder.isConfigSupported false for every avc1 profile in a
//! test copy, 2026-11-27; it has since 2026-12-27, not yet tried here); WKWebView and WebView2 both
//! decode it in hardware. The view stays on the
//! viewer's own address and opens no other windows.
use gpui::{Bounds, Pixels, Window};
use std::cell::Cell;

pub(crate) struct RemoteScreenWebView {
    backend: backend::Backend,
    /// And the app's zoom it was given at.
    frame: Cell<Option<(Bounds<Pixels>, f32)>>,
}

/// A page from before `clipboardHost` writes what was copied there on this computer's clipboard, and
/// sends a paste, by itself. While this computer shares nothing, both are taken from it.
const OLDER_PAGE_CLIPBOARD: &str = r#"shared => {
    const w = window;
    w.ghostexClipboardShared = shared;
    if (w.ghostexClipboardHeld) return;
    w.ghostexClipboardHeld = true;
    const clipboard = navigator.clipboard;
    for (const name of clipboard ? ["writeText", "write"] : []) {
        const write = clipboard[name].bind(clipboard);
        clipboard[name] = (...copy) =>
            w.ghostexClipboardShared ? write(...copy) : Promise.resolve();
    }
    w.addEventListener("paste", event => {
        if (w.ghostexClipboardShared) return;
        event.stopImmediatePropagation();
        event.preventDefault();
    }, true);
}"#;

impl RemoteScreenWebView {
    pub(crate) const SUPPORTED: bool = backend::SUPPORTED;

    /// Starts loading `url` (gxserver's viewer address), hidden until the first `place`. `heard`
    /// gets each message the page posts, on the main thread.
    pub(crate) fn new(
        window: &Window,
        url: &str,
        heard: Box<dyn Fn(String)>,
    ) -> Result<Self, String> {
        Ok(Self {
            backend: backend::Backend::new(window, url, heard)?,
            frame: Cell::new(None),
        })
    }

    /// Gives the page a command. One whose computer has an older page ignores it.
    pub(crate) fn tell(&self, command: &serde_json::Value) {
        if let Some(shared) = command["olderPageClipboard"].as_bool() {
            self.backend
                .evaluate(&format!("({OLDER_PAGE_CLIPBOARD})({shared})"));
            return;
        }
        self.backend
            .evaluate(&format!("window.voxlHost&&window.voxlHost({command})"));
    }

    /// The keyboard goes to the page.
    pub(crate) fn focus(&self) {
        self.backend.focus();
    }

    /// A picture of what the page shows now, for the window to draw while the page steps aside for
    /// a menu (none when WebKit could not take one). `done` runs once, on the main thread.
    #[cfg(target_os = "macos")]
    pub(crate) fn take_picture(
        &self,
        done: impl FnOnce(Option<std::sync::Arc<gpui::RenderImage>>) + 'static,
    ) {
        self.backend.take_picture(Box::new(done));
    }

    /// The left Option key is a modifier on the viewed computer: keys pressed with it go to the
    /// page as the plain ones, not as the character Option makes of them (macOS).
    #[cfg(target_os = "macos")]
    pub(crate) fn set_plain_left_option(&self, plain: bool) {
        self.backend.set_plain_left_option(plain);
    }

    /// Hides the page while the window draws over it (a menu or a pop-up), or shows it again.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn set_covered(&self, covered: bool) {
        self.backend.set_covered(covered);
    }

    /// Moves the view onto `bounds` (window coordinates, logical pixels); unchanged bounds cost nothing.
    pub(crate) fn place(&self, bounds: Bounds<Pixels>) {
        let frame = Some((bounds, crate::app::app_zoom::app_zoom()));
        if self.frame.replace(frame) == frame {
            return;
        }
        self.backend.set_frame(
            crate::app::app_zoom::system_points(bounds.origin.x.as_f32()),
            crate::app::app_zoom::system_points(bounds.origin.y.as_f32()),
            crate::app::app_zoom::system_points(bounds.size.width.as_f32()),
            crate::app::app_zoom::system_points(bounds.size.height.as_f32()),
        );
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{CString, c_char, c_void};

    pub(super) const SUPPORTED: bool = true;

    unsafe extern "C" {
        fn GhostexGpuiRemoteScreenWebViewCreate(
            parent_view: *mut c_void,
            url: *const c_char,
            heard: extern "C" fn(*mut c_void, *const c_char),
            context: *mut c_void,
        ) -> *mut c_void;
        fn GhostexGpuiRemoteScreenWebViewEvaluate(handle: *mut c_void, script: *const c_char);
        fn GhostexGpuiRemoteScreenWebViewFocus(handle: *mut c_void);
        fn GhostexGpuiRemoteScreenWebViewSetFrame(
            handle: *mut c_void,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
        );
        fn GhostexGpuiRemoteScreenWebViewDestroy(handle: *mut c_void);
        fn GhostexGpuiRemoteScreenWebViewTakePicture(
            handle: *mut c_void,
            done: extern "C" fn(*mut c_void, *const u8, usize, usize, usize),
            context: *mut c_void,
        );
        fn GhostexGpuiRemoteScreenWebViewSetCovered(handle: *mut c_void, covered: bool);
        fn GhostexGpuiRemoteScreenWebViewSetPlainLeftOption(handle: *mut c_void, plain: bool);
    }

    type Heard = Box<dyn Fn(String)>;
    type PictureDone = Box<dyn FnOnce(Option<std::sync::Arc<gpui::RenderImage>>)>;

    extern "C" fn picture_taken(
        context: *mut c_void,
        bgra: *const u8,
        width: usize,
        height: usize,
        bytes_per_row: usize,
    ) {
        if context.is_null() {
            return;
        }
        // The shim calls this once for each `take_picture`, on the main thread, with the box that
        // call let go of.
        let done = unsafe { Box::from_raw(context.cast::<PictureDone>()) };
        done(picture(bgra, width, height, bytes_per_row));
    }

    /// The shim's BGRA rows as the picture GPUI draws (its atlas takes BGRA too).
    fn picture(
        bgra: *const u8,
        width: usize,
        height: usize,
        bytes_per_row: usize,
    ) -> Option<std::sync::Arc<gpui::RenderImage>> {
        if bgra.is_null() || width == 0 || height == 0 || bytes_per_row < width * 4 {
            return None;
        }
        let rows = unsafe { std::slice::from_raw_parts(bgra, bytes_per_row * height) };
        let mut pixels = Vec::with_capacity(width * height * 4);
        for row in rows.chunks_exact(bytes_per_row) {
            pixels.extend_from_slice(&row[..width * 4]);
        }
        let frame = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        Some(std::sync::Arc::new(gpui::RenderImage::new(vec![
            image::Frame::new(frame),
        ])))
    }

    extern "C" fn page_said(context: *mut c_void, message: *const c_char) {
        if context.is_null() || message.is_null() {
            return;
        }
        // Both outlive the call: the shim calls only between create and destroy, on the main
        // thread, with the box the `Backend` owns.
        let heard = unsafe { &*context.cast::<Heard>() };
        let message = unsafe { std::ffi::CStr::from_ptr(message) };
        heard(message.to_string_lossy().into_owned());
    }

    pub(super) struct Backend {
        handle: *mut c_void,
        heard: *mut Heard,
    }

    impl Backend {
        pub(super) fn new(window: &gpui::Window, url: &str, heard: Heard) -> Result<Self, String> {
            // gpui's own `Window::window_handle` is its app-level handle, so the trait is named.
            let parent = match HasWindowHandle::window_handle(window)
                .map_err(|error| error.to_string())?
                .as_raw()
            {
                RawWindowHandle::AppKit(handle) => handle.ns_view.as_ptr(),
                _ => return Err("the window has no AppKit view".to_string()),
            };
            let url = CString::new(url).map_err(|error| error.to_string())?;
            let heard = Box::into_raw(Box::new(heard));
            let handle = unsafe {
                GhostexGpuiRemoteScreenWebViewCreate(parent, url.as_ptr(), page_said, heard.cast())
            };
            if handle.is_null() {
                drop(unsafe { Box::from_raw(heard) });
                return Err("WKWebView could not be created".to_string());
            }
            Ok(Self { handle, heard })
        }

        pub(super) fn evaluate(&self, script: &str) {
            if let Ok(script) = CString::new(script) {
                unsafe { GhostexGpuiRemoteScreenWebViewEvaluate(self.handle, script.as_ptr()) };
            }
        }

        pub(super) fn focus(&self) {
            unsafe { GhostexGpuiRemoteScreenWebViewFocus(self.handle) };
        }

        pub(super) fn set_frame(&self, x: f64, y: f64, width: f64, height: f64) {
            unsafe { GhostexGpuiRemoteScreenWebViewSetFrame(self.handle, x, y, width, height) };
        }

        pub(super) fn take_picture(&self, done: PictureDone) {
            let context = Box::into_raw(Box::new(done));
            unsafe {
                GhostexGpuiRemoteScreenWebViewTakePicture(
                    self.handle,
                    picture_taken,
                    context.cast(),
                )
            };
        }

        pub(super) fn set_covered(&self, covered: bool) {
            unsafe { GhostexGpuiRemoteScreenWebViewSetCovered(self.handle, covered) };
        }

        pub(super) fn set_plain_left_option(&self, plain: bool) {
            unsafe { GhostexGpuiRemoteScreenWebViewSetPlainLeftOption(self.handle, plain) };
        }
    }

    impl Drop for Backend {
        fn drop(&mut self) {
            unsafe {
                GhostexGpuiRemoteScreenWebViewDestroy(self.handle);
                drop(Box::from_raw(self.heard));
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod backend {
    use wry::dpi::{LogicalPosition, LogicalSize};

    pub(super) const SUPPORTED: bool = true;

    /// WebView2's profile, in Ghostex's cache folder: WebView2's default, next to the executable,
    /// is not writable.
    fn data_directory() -> std::path::PathBuf {
        ghostex_paths::GhostexPaths::resolve()
            .cache_dir
            .join("remote-screen-webview2")
    }

    pub(super) struct Backend {
        web_view: wry::WebView,
        covered: std::cell::Cell<bool>,
        /// Kept for the web view's lifetime; WebView2 reads it while it creates its environment.
        _web_context: wry::WebContext,
    }

    impl Backend {
        pub(super) fn new(
            window: &gpui::Window,
            url: &str,
            heard: Box<dyn Fn(String)>,
        ) -> Result<Self, String> {
            let allowed = url.to_string();
            let mut web_context = wry::WebContext::new(Some(data_directory()));
            let web_view = wry::WebViewBuilder::new_with_web_context(&mut web_context)
                .with_url(url)
                .with_autoplay(true)
                .with_visible(false)
                .with_focused(true)
                .with_background_color((0, 0, 0, 255))
                // The viewer's own address only; nothing opens a window.
                .with_navigation_handler(move |next| next.starts_with(&allowed))
                .with_new_window_req_handler(|_url, _features| wry::NewWindowResponse::Deny)
                .with_ipc_handler(move |message| heard(message.into_body()))
                .build_as_child(window)
                .map_err(|error| error.to_string())?;
            Ok(Self {
                web_view,
                covered: std::cell::Cell::new(false),
                _web_context: web_context,
            })
        }

        pub(super) fn evaluate(&self, script: &str) {
            let _ = self.web_view.evaluate_script(script);
        }

        pub(super) fn focus(&self) {
            let _ = self.web_view.focus();
        }

        pub(super) fn set_covered(&self, covered: bool) {
            self.covered.set(covered);
            let _ = self.web_view.set_visible(!covered);
        }

        pub(super) fn set_frame(&self, x: f64, y: f64, width: f64, height: f64) {
            let _ = self.web_view.set_bounds(wry::Rect {
                position: LogicalPosition::new(x, y).into(),
                size: LogicalSize::new(width.max(0.0), height.max(0.0)).into(),
            });
            if self.covered.get() {
                return;
            }
            let _ = self.web_view.set_visible(true);
            let _ = self.web_view.focus();
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod backend {
    pub(super) const SUPPORTED: bool = false;

    pub(super) struct Backend;

    impl Backend {
        pub(super) fn new(
            _window: &gpui::Window,
            _url: &str,
            _heard: Box<dyn Fn(String)>,
        ) -> Result<Self, String> {
            Err("this platform has no system web view for the remote screen yet".to_string())
        }

        pub(super) fn evaluate(&self, _script: &str) {}

        pub(super) fn focus(&self) {}

        pub(super) fn set_frame(&self, _x: f64, _y: f64, _width: f64, _height: f64) {}
    }
}
