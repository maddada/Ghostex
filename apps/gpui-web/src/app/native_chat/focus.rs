/// CDXC:FocusRouting 2026-12-24 WHY:
/// The desktop hands native keyboard focus back from its Chromium child views here. In a browser a Live page's frame keeps the keyboard in the same way: focusing the chat box in GPUI alone leaves what is typed in the page. It moves once the running update is over, because the window hears of it through an event that needs the app.
pub(super) fn reclaim_keyboard_focus(window: &gpui::Window) {
    use wasm_bindgen::JsCast as _;
    let Some(browser) = web_sys::window() else {
        return;
    };
    let frame_has_it = browser
        .document()
        .and_then(|document| document.active_element())
        .is_some_and(|element| element.tag_name().eq_ignore_ascii_case("iframe"));
    if !frame_has_it {
        return;
    }
    let id = window.window_handle().window_id().as_u64();
    let focus = wasm_bindgen::closure::Closure::once_into_js(move || {
        crate::app::web_host::modals::focus_window_id_keyboard(id);
    });
    let _ = browser.set_timeout_with_callback(focus.unchecked_ref());
}
