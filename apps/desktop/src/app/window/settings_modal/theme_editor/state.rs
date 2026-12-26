//! The window itself: what it keeps, opening it, and closing it.

use super::*;

pub(super) enum UndoEntry {
    Patch(Map<String, Value>),
    ThemeRpc(String),
}

pub(crate) struct GpuiThemeEditorWindow {
    pub(super) store: Entity<SettingsStore>,
    pub(super) fields: FieldStates,
    pub(super) scroll: ScrollHandle,
    pub(super) focus_handle: FocusHandle,
    pub(super) scheme_dark: bool,
    pub(super) all_themes: bool,
    pub(super) artworks_scroll: ScrollHandle,
    pub(super) artworks_wheel: StripWheelLock,
    pub(super) artworks_revealed: Option<bool>,
    pub(super) artworks_reveal: Rc<Cell<Option<usize>>>,
    pub(super) more_colours_contrast: bool,
    pub(super) split_areas: bool,
    pub(super) more_roles: bool,
    pub(super) more_glass: bool,
    pub(super) busy_theme: Option<String>,
    pub(super) undo_stack: Vec<UndoEntry>,
    pub(super) slider_undo_armed: Rc<RefCell<HashSet<&'static str>>>,
    pub(super) drag_press: Option<Point<Pixels>>,
    pub(super) posters: HashMap<String, Arc<Image>>,
    pub(super) source_images: HashMap<String, Arc<RenderImage>>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsPage for GpuiThemeEditorWindow {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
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
        let values = store.read(cx).values();
        let scheme_dark = !matches!(
            window.appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let sidebar = values.f64("themeSidebarContrast");
        let split_areas = sidebar != values.f64("themeWorkAreaContrast")
            || colourfulness_step_index(&values).is_none();
        let store_sub = cx.observe(&store, |_, _, cx| cx.notify());
        let appearance_sub = cx.observe_window_appearance(window, |editor, window, cx| {
            let next_dark = !matches!(
                window.appearance(),
                WindowAppearance::Light | WindowAppearance::VibrantLight
            );
            if editor.scheme_dark != next_dark {
                editor.scheme_dark = next_dark;
                cx.notify();
            }
        });
        let close_store = store.clone();
        window.on_window_should_close(cx, move |_window, cx| {
            close_store.update(cx, |store, cx| store.close(cx));
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            store,
            fields: FieldStates::default(),
            scroll: ScrollHandle::new(),
            focus_handle,
            scheme_dark,
            all_themes: false,
            artworks_scroll: ScrollHandle::new(),
            artworks_wheel: StripWheelLock::default(),
            artworks_revealed: None,
            artworks_reveal: Rc::new(Cell::new(None)),
            more_colours_contrast: split_areas,
            split_areas,
            more_roles: false,
            more_glass: false,
            busy_theme: None,
            undo_stack: Vec::new(),
            slider_undo_armed: Rc::new(RefCell::new(HashSet::new())),
            drag_press: None,
            posters: HashMap::new(),
            source_images: HashMap::new(),
            _subscriptions: vec![store_sub, appearance_sub],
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

    #[allow(dead_code)]
    pub(crate) fn open_custom_color_picker_for_demo(
        &mut self,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick_custom_colour(dark, window, cx);
    }

    /// Scrolls the editor's column `y` points down (the preview binary, to show the role rows).
    #[allow(dead_code)]
    pub(crate) fn scroll_for_demo(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.0), px(-y)));
    }

    /// Opens Fine-tune colour roles and role `role`'s Pick Color dialog (the preview binary's
    /// `theme-editor-role-picker` state).
    #[allow(dead_code)]
    pub(crate) fn open_role_picker_for_demo(
        &mut self,
        role: &'static str,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let light = !dark;
        self.more_roles = true;
        let values = self.store.read(cx).values();
        let saved_roles = values.value(THEME_ROLES_SETTING);
        let base_rgb = ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
            values.map(),
            light,
        );
        let default = role_default(&saved_roles, role, light);
        let hex = saved_role(&saved_roles, light, role)
            .or(default)
            .map(|val| hex_of(val, light, base_rgb))
            .unwrap_or_else(|| "#808080".to_string());
        self.open_role_picker(role, light, &hex, default, window, cx);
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
            self.close_window(window, cx);
        }
    }
}

impl ModalCornerClose for GpuiThemeEditorWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window(window, cx);
    }

    fn shows_corner_close(&self, _cx: &App) -> bool {
        // The floating Theme Editor draws its own close control in its draggable header.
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
