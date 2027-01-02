//! Device-only playback for the page window. The untrusted page never chooses
//! a file path, an executable, an external page to open, or the download name.
use super::CefSurface;
use crate::app::window::visual_page_modal::page_id;
use crate::app::{
    browser_system_player,
    helpers::{gpui_open_external_http_url, gpui_open_path},
};
use gpui::{Context, Window};
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Playback {
    native: Option<(u64, Box<platform::Player>)>,
    transfer: Option<(u64, Arc<AtomicBool>)>,
    offered: Option<(u64, String, Option<u64>)>,
    checking: Option<(u64, uuid::Uuid)>,
}
impl Drop for Playback {
    fn drop(&mut self) {
        if let Some((_, token)) = self.transfer.take() {
            token.store(true, Ordering::Release)
        }
    }
}

fn source(page: &str, text: &str) -> Option<String> {
    let url = url::Url::parse(text).ok()?;
    let page = url::Url::parse(page).ok()?;
    if !url.username().is_empty() || url.password().is_some() || text.len() > 8192 {
        return None;
    }
    if url.origin() == page.origin() {
        let (token, name) = url.path().strip_prefix("/visual/video/")?.split_once('/')?;
        if token.len() != 32
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
            || name.contains('/')
            || name.is_empty()
        {
            return None;
        }
    } else if url.scheme() != "https" || url.host_str().is_none() {
        return None;
    }
    Some(url.to_string())
}

impl CefSurface {
    pub(crate) fn video_bridge() -> (String, String) {
        let permit = uuid::Uuid::new_v4().to_string();
        let video = include_str!("video_bridge.js")
            .replace("__GX_PERMIT__", &permit)
            .replace(
                "__GX_HOST__",
                if cfg!(any(target_os = "macos", target_os = "windows")) {
                    "2"
                } else {
                    "1"
                },
            );
        (permit, video)
    }
    fn video_reply(&mut self, id: u64, event: &str, n: f64) {
        let js = format!("window.__gxVideoReply?.({id},'{event}',{n})");
        self.execute_app_owned_script(&js);
    }
    pub(crate) fn stop_page_video(&mut self) {
        if self.video.native.is_some()
            || self.video.transfer.is_some()
            || self.video.checking.is_some()
            || self.video.offered.is_some()
        {
            self.video = Playback::default();
            self.video_reply(0, "reset", 0.);
        }
    }
    pub(crate) fn video_message(
        &mut self,
        page_url: &str,
        m: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(expected) = page_id(page_url) else {
            return;
        };
        if !self.is_visible() || m["path"].as_str().and_then(page_id).as_ref() != Some(&expected) {
            return;
        }
        let Some(id) = m["id"].as_u64() else { return };
        let op = m["action"].as_str().unwrap_or_default();
        if op == "stop" {
            if self
                .video
                .native
                .as_ref()
                .is_some_and(|(key, _)| *key == id)
            {
                self.video.native = None
            }
            return;
        }
        if op == "cancel" {
            if self.video.checking.is_some_and(|(key, _)| key == id) {
                self.video.checking = None
            }
            if self
                .video
                .offered
                .as_ref()
                .is_some_and(|(key, _, _)| *key == id)
            {
                self.video.offered = None
            }
            if self
                .video
                .transfer
                .as_ref()
                .is_some_and(|(key, _)| *key == id)
            {
                if let Some((_, token)) = self.video.transfer.take() {
                    token.store(true, Ordering::Release)
                }
            }
            return;
        }
        if op == "browser" {
            let raw = page_url.split('#').next().unwrap_or_default();
            if gpui_open_external_http_url(&format!("{raw}#watch-{id}")).is_err() {
                self.video_reply(id, "failed", 0.)
            }
            return;
        }
        let Some(url) = m["url"].as_str().and_then(|s| source(page_url, s)) else {
            self.video_reply(id, "failed", 0.);
            return;
        };
        match op {
            "size" if self.video.transfer.is_none() => {
                self.video.offered = None;
                let request = (id, uuid::Uuid::new_v4());
                if let Some((previous, _)) = self.video.checking.replace(request) {
                    self.video_reply(previous, "failed", 0.);
                }
                let worker = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let (url, bytes) = worker
                        .spawn(async move {
                            let n = browser_system_player::video_size(&url);
                            (url, n)
                        })
                        .await;
                    let _ = this.update(cx, |this, _| {
                        if !this.is_visible() || this.video.checking != Some(request) {
                            return;
                        }
                        this.video.checking = None;
                        let Ok(bytes) = bytes else {
                            this.video_reply(id, "unavailable", 0.);
                            return;
                        };
                        this.video.offered = Some((id, url, bytes));
                        this.video_reply(id, "size", bytes.unwrap_or(0) as f64);
                    });
                })
                .detach()
            }
            "download"
                if self.video.transfer.is_none()
                    && self
                        .video
                        .offered
                        .as_ref()
                        .is_some_and(|(key, src, _)| *key == id && src == &url) =>
            {
                let expected = self.video.offered.take().and_then(|(_, _, n)| n);
                let token = Arc::new(AtomicBool::new(false));
                self.video.transfer = Some((id, token.clone()));
                let worker = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let active = token.clone();
                    let result = worker
                        .spawn(async move {
                            browser_system_player::transfer(&url, None, &active, expected)
                        })
                        .await;
                    if token.load(Ordering::Acquire) {
                        if let Ok(path) = result {
                            let _ = std::fs::remove_file(&path);
                            if let Some(dir) = path.parent() {
                                let _ = std::fs::remove_dir(dir);
                            }
                        }
                        return;
                    }
                    let _ = this.update(cx, |this, _| {
                        this.video.transfer = None;
                        let ok = result.is_ok_and(|path| gpui_open_path(&path).is_ok());
                        this.video_reply(id, if ok { "opened" } else { "failed" }, 0.);
                    });
                })
                .detach()
            }
            "start" | "frame" => {
                let Some([x, y, w, h, vw, vh]) =
                    serde_json::from_value::<[f64; 6]>(m["rect"].clone())
                        .ok()
                        .filter(|v| {
                            v.iter().all(|n| n.is_finite() && n.abs() < 1e6)
                                && v[4] > 0.
                                && v[5] > 0.
                        })
                else {
                    return;
                };
                let Some((_, bounds)) = self.video_bounds.get() else {
                    return;
                };
                let edge = crate::app::app_zoom::system_points(f32::from(bounds.origin.x));
                let top = crate::app::app_zoom::system_points(f32::from(bounds.origin.y));
                let right =
                    edge + crate::app::app_zoom::system_points(f32::from(bounds.size.width));
                let bottom =
                    top + crate::app::app_zoom::system_points(f32::from(bounds.size.height));
                let sx = (right - edge) / vw;
                let sy = (bottom - top) / vh;
                if op == "start" {
                    if let Some((old, _)) = self.video.native.take() {
                        self.video_reply(old, "ended", 0.)
                    }
                    let t = m["time"].as_f64().unwrap_or(0.).clamp(0., 86400.);
                    self.video.native =
                        platform::Player::new(window, &url, t).map(|p| (id, Box::new(p)));
                    if self.video.native.is_none() {
                        self.video_reply(id, "failed", 0.);
                        return;
                    }
                }
                if let Some((_, p)) = self.video.native.as_ref().filter(|(key, _)| *key == id) {
                    let time = p.place([
                        edge + x * sx,
                        top + y * sy,
                        (w * sx).clamp(0., 16384.),
                        (h * sy).clamp(0., 16384.),
                        edge,
                        top,
                        right,
                        bottom,
                    ]);
                    if time < 0. {
                        self.video.native = None;
                        self.video_reply(id, "failed", 0.)
                    } else if m["tick"] == true {
                        self.video_reply(id, "time", time)
                    }
                }
            }
            _ => self.video_reply(id, "failed", 0.),
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{CString, c_char, c_void};
    unsafe extern "C" {
        fn GXLiveVideoCreate(parent: *mut c_void, url: *const c_char, t: f64) -> *mut c_void;
        fn GXLiveVideoFrame(
            ptr: *mut c_void,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
            l: f64,
            t: f64,
            r: f64,
            b: f64,
        ) -> f64;
        fn GXLiveVideoDestroy(ptr: *mut c_void);
    }
    pub(super) struct Player(*mut c_void);
    impl Player {
        pub(super) fn new(window: &gpui::Window, url: &str, t: f64) -> Option<Self> {
            let parent = crate::app::helpers::cef_parent_native_view(window).ok()?;
            let url = CString::new(url).ok()?;
            let ptr = unsafe { GXLiveVideoCreate(parent, url.as_ptr(), t) };
            (!ptr.is_null()).then(|| Self(ptr))
        }
        pub(super) fn place(&self, [x, y, w, h, l, t, r, b]: [f64; 8]) -> f64 {
            unsafe { GXLiveVideoFrame(self.0, x, y, w, h, l, t, r, b) }
        }
    }
    impl Drop for Player {
        fn drop(&mut self) {
            unsafe { GXLiveVideoDestroy(self.0) }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    pub(super) struct Player(wry::WebView, Arc<AtomicU64>, wry::WebContext);
    impl Player {
        pub(super) fn new(window: &gpui::Window, url: &str, t: f64) -> Option<Self> {
            let mut context = wry::WebContext::new(Some(
                ghostex_paths::GhostexPaths::resolve()
                    .cache_dir
                    .join("live-video"),
            ));
            let time = Arc::new(AtomicU64::new(t.to_bits()));
            let last = time.clone();
            let src = url
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;");
            let html = format!(
                r#"<body style="margin:0;background:black"><video style="width:100%;height:100%" controls autoplay playsinline onerror="ipc.postMessage('-1')" ontimeupdate="ipc.postMessage(String(this.currentTime))" src="{src}#t={t}"></video>"#
            );
            let view = wry::WebViewBuilder::new_with_web_context(&mut context)
                .with_html(html)
                .with_autoplay(true)
                .with_visible(false)
                .with_focused(false)
                .with_navigation_handler(|url| {
                    url == "about:blank" || url.starts_with("data:text/html")
                })
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_ipc_handler(move |m| {
                    if let Ok(n) = m.body().parse::<f64>() {
                        last.store(n.to_bits(), Ordering::Relaxed)
                    }
                })
                .build_as_child(window)
                .ok()?;
            Some(Self(view, time, context))
        }
        pub(super) fn place(&self, [x, y, w, h, l, t, r, b]: [f64; 8]) -> f64 {
            let width = (x + w).min(r) - x.max(l);
            let height = (y + h).min(b) - y.max(t);
            let _ = self.0.set_visible(width > 0. && height > 0.);
            if width > 0. && height > 0. {
                let _ = self.0.set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(x.max(l), y.max(t)).into(),
                    size: wry::dpi::LogicalSize::new(width, height).into(),
                });
            }
            f64::from_bits(self.1.load(Ordering::Relaxed))
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub(super) struct Player;
    impl Player {
        pub(super) fn new(_: &gpui::Window, _: &str, _: f64) -> Option<Self> {
            None
        }
        pub(super) fn place(&self, _: [f64; 8]) -> f64 {
            -1.
        }
    }
}
