use crate::*;

pub(crate) struct GpuiTitlebarExtensionPopupState {
    pub(crate) id: ExtensionId,
    pub(crate) account: bool,
    pub(crate) trigger_bounds: Bounds<Pixels>,
    pub(crate) size: GpuiExtensionPopupSize,
    pub(crate) generation: u64,
    pub(crate) panel: Option<Entity<GpuiTitlebarExtensionPanel>>,
    pub(crate) error: Option<String>,
    /// The page URL while the panel waits for the web runtime to start (or be installed); the
    /// panel is created from it once CEF is ready.
    pub(crate) waiting_for_web_runtime: Option<String>,
}

pub(crate) struct GpuiTitlebarExtensionPanel {
    pub(crate) surface: Entity<CefSurface>,
    extension_id: ExtensionId,
}

impl GpuiTitlebarExtensionPanel {
    pub(crate) fn create_browser(
        parent_ns_view: *mut std::ffi::c_void,
        extension_id: ExtensionId,
        url: &str,
        bridge_surface: Option<cef::ExtensionBridgeSurfaceSpec>,
        bridge_event_handler: Option<cef::ExtensionBridgeEventHandler>,
        popup_handler: Option<cef::BrowserPopupOpenHandler>,
        flow_frame: Option<cef::NewPageFrame>,
    ) -> Result<Rc<CefBrowser>, String> {
        let id = extension_id.as_str();
        let popup_open_handler: cef::BrowserPopupOpenHandler = popup_handler.unwrap_or_else(|| {
            Rc::new(|requested_url, _| {
                let _ = gpui_open_external_http_url(&requested_url);
            })
        });
        // In Flow the page is drawn like Flow's own pages. As a view of its own it would leave the
        // screen for anything drawn in the same place, such as a notice in the sidebar behind it.
        let _drawn = flow_frame.map(|frame| {
            cef::note_flow_page();
            cef::CreatingDrawn::start(Some(frame))
        });
        let windowless = cef::new_page_is_drawn();
        if windowless && cef::gpu_pages_paused() {
            return Err("Web pages come back after a restart".to_string());
        }
        let browser = Rc::new(CefBrowser::new(
            parent_ns_view,
            url,
            &format!("titlebar-extension-{id}"),
            pane_prepaint_background_color(),
            false,
            None,
            Some(popup_open_handler),
            None,
            None,
            None,
            None,
            None,
            bridge_surface,
            bridge_event_handler,
            None,
            None,
            None,
            windowless,
        )?);
        browser.set_visible(false);
        Ok(browser)
    }

    pub(crate) fn paused(
        extension_id: ExtensionId,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) -> Entity<Self> {
        let surface = cx.new(move |cx| {
            CefSurface::paused(
                format!("ghostex-gpui-titlebar-extension-{}", extension_id.as_str()),
                titlebar_popup_menu_background(),
                true,
                true,
                cx,
            )
        });
        cx.new(move |_| Self {
            surface,
            extension_id,
        })
    }

    pub(crate) fn from_browser(
        extension_id: ExtensionId,
        browser: Rc<CefBrowser>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) -> Entity<Self> {
        let surface = cx.new(move |cx| {
            CefSurface::from_browser(
                format!("ghostex-gpui-titlebar-extension-{}", extension_id.as_str()),
                titlebar_popup_menu_background(),
                true,
                browser,
                cx,
            )
        });
        cx.new(move |_| Self {
            surface,
            extension_id,
        })
    }

    fn broadcast_cover_key(&self) -> crate::app::broadcast_cover::CoverKey {
        crate::app::broadcast_cover::CoverKey::Extension(self.extension_id)
    }

    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut gpui::Context<Self>) {
        // Broadcast mode keeps a covered popup's page hidden (app/broadcast_cover.rs).
        let visible =
            visible && !crate::app::broadcast_cover::broadcast_covers(&self.broadcast_cover_key());
        self.surface.update(cx, |surface, _| {
            if visible {
                surface.order_front();
            }
            surface.set_visible(visible);
        });
    }

    pub(crate) fn dispatch_bridge_message(
        &mut self,
        payload: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.surface.update(cx, |surface, _| {
            surface.dispatch_extension_bridge_message(payload);
        });
    }
}

impl Render for GpuiTitlebarExtensionPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let key = self.broadcast_cover_key();
        if crate::app::broadcast_cover::broadcast_covers(&key) {
            // Broadcast mode turned on while the popup was open: its page goes at once.
            if self.surface.read(cx).is_visible() {
                self.surface
                    .update(cx, |surface, _| surface.set_visible(false));
            }
            let panel = cx.entity().downgrade();
            return div()
                .size_full()
                .bg(titlebar_popup_menu_background())
                .child(crate::app::broadcast_cover::broadcast_cover_card(
                    format!("titlebar-extension-cover-{}", self.extension_id.as_str()),
                    move |_, cx| {
                        crate::app::broadcast_cover::allow_broadcast_cover_key(key.clone());
                        let _ = panel.update(cx, |panel, cx| {
                            panel.set_visible(true, cx);
                            cx.notify();
                        });
                    },
                ))
                .into_any_element();
        }
        // A panel is drawn only while its popup is open, so a page Broadcast mode hid comes back
        // once it turns off.
        if !self.surface.read(cx).is_visible() {
            self.set_visible(true, cx);
        }
        div()
            .size_full()
            .overflow_hidden()
            .bg(titlebar_popup_menu_background())
            .child(self.surface.clone())
            .into_any_element()
    }
}
