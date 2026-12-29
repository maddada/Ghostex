//! The window itself: what it keeps, opening it, and closing it.

use super::*;

pub(crate) struct GpuiThemeEditorWindow {
    pub(super) store: Entity<SettingsStore>,
    /// The Themes view, as the pop-up's body (tabs/theme/pop_up.rs).
    pub(super) page: Entity<ThemeTab>,
    pub(super) focus_handle: FocusHandle,
    pub(super) drag_press: Option<Point<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl GpuiThemeEditorWindow {
    pub(crate) fn new(
        config: SettingsModalConfig,
        host: SettingsModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let palette = SettingsPalette::resolve(&config.palette);
        let open_forms = OpenFormMemory::from_stored(&config.open_forms);
        let store = new_settings_store(
            host,
            palette,
            config.request,
            config.sidebar_state,
            open_forms,
            cx,
        );
        let page = theme_pop_up_view(&store, window, cx);
        let subscriptions = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            // Undo and the theme Reset goes back to are in the frame.
            cx.observe(&page, |_, _, cx| cx.notify()),
        ];
        let close_store = store.clone();
        window.on_window_should_close(cx, move |_window, cx| {
            close_store.update(cx, |store, cx| store.close(cx));
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            store,
            page,
            focus_handle,
            drag_press: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn receive_sidebar_state(&mut self, message: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_sidebar_state(message, cx));
    }

    pub(crate) fn receive_palette(&mut self, palette: &ModalPalette, cx: &mut Context<Self>) {
        let resolved = SettingsPalette::resolve(palette);
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_palette(resolved, cx));
    }

    pub(crate) fn receive_host_payload(&mut self, payload: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.receive_host_payload(payload, cx));
    }

    /// The Themes view inside, for the preview binary's states.
    #[allow(dead_code)]
    pub(crate) fn page_for_demo(&self) -> Entity<ThemeTab> {
        self.page.clone()
    }

    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        let store = self.store.clone();
        store.update(cx, |store, cx| store.close(cx));
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape"
            && !event.keystroke.modifiers.platform
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
        {
            // First what is open or typed inside: a name, the Submit form, the theme search.
            if self.page.update(cx, |page, cx| page.escape(window, cx)) {
                window.focus(&self.focus_handle, cx);
            } else {
                self.close_window(window, cx);
            }
        }
    }
}

impl ModalCornerClose for GpuiThemeEditorWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window(window, cx);
    }

    fn shows_corner_close(&self, _cx: &App) -> bool {
        // The pop-up draws its own close control in its draggable header.
        false
    }

    fn keeps_open_on_click_away(&self, _window: &Window, _cx: &App) -> bool {
        true
    }
}

impl Focusable for GpuiThemeEditorWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
