//! The Browser view's own tabs, drawn in the view panel's tab strip beside the view tabs.

use gpui::AnyElement;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseUpEvent;
use gpui::ParentElement as _;
use gpui::SharedString;
use gpui::StatefulInteractiveElement as _;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;

use crate::app::browser_tab_sound::{sound_icon, title_tooltip};
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::view_instance_tabs::ViewInstanceRow;
use crate::app::render::view_tab_strip::{VIEW_TAB_BESIDE_LABEL, VIEW_TAB_STRIP, ViewStripTabSlot};
use crate::*;

const VIEW_STRIP_BROWSER_TAB_GROUP: &str = "ghostex-gpui-view-strip-browser-tab";

/// One browser tab as the strip lists it, with the pane that owns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewStripBrowserTab {
    pub(crate) pane_id: BrowserPaneId,
    pub(crate) tab_id: BrowserTabId,
}

/// See `browser_page_tab_parts`. The title is shared by the tab's label, tooltip and drag.
pub(crate) struct BrowserPageTabParts {
    pub(crate) title: SharedString,
    pub(crate) icon: AnyElement,
    pub(crate) asleep: bool,
    pub(crate) drag: DraggedBrowserTab,
}

/// A page tab's drag, from the strip or from the Browser's own row: the pages make way for the
/// panes' drop zones, and a copy of the tab follows the pointer.
pub(crate) fn start_browser_page_drag(
    view: &gpui::Entity<GhostexGpuiApp>,
    dragged: &DraggedBrowserTab,
    cx: &mut gpui::App,
) -> gpui::Entity<BrowserTabDragPreview> {
    view.update(cx, |this, cx| this.begin_browser_tab_drag(cx));
    let app = view.read(cx);
    let strip = match app.browser_pages_in_view_row {
        true => ViewInstanceRow::BrowserPages.element_id(),
        false => VIEW_TAB_STRIP,
    };
    let width = app.tab_strips.get(strip).drawn_width();
    let profile_icon = view
        .read(cx)
        .browser_profiles
        .icon_glyph(dragged.profile_id);
    cx.new(|_| BrowserTabDragPreview {
        profile_id: dragged.profile_id,
        profile_icon,
        title: dragged.title.clone(),
        runtime_favicon_image: dragged.runtime_favicon_image.clone(),
        runtime_favicon_fetch: dragged.runtime_favicon_fetch.clone(),
        state: dragged.state,
        chrome_status: dragged.chrome_status,
        width,
    })
}

impl GhostexGpuiApp {
    /// CDXC:Browser 2026-09-20 DECISION:
    /// User: browser tabs are no longer sidebar rows. They live at the top of the view panel, in
    /// the same strip as the view tabs (since 2026-09-21 in one order with them, draggable anywhere
    /// in the row, with the `+` after every tab), so a browser tab reads as a peer of the
    /// Browser, Code and Docs tabs rather than as a session. They stay listed while another view is
    /// on screen, and clicking one brings the Browser view back with that tab selected. Docs is
    /// meant to list its open files the same way later, which is why the strip takes a second group
    /// rather than the Browser view owning a tab bar of its own. With `browserPagesInViewRow` on
    /// (off by default) these pages are drawn in the shared row under the strip instead
    /// (`browser_page_tabs.rs`, which draws this same list).
    /// SEE-ALSO: apps/desktop/src/app/render/view_tab_strip.rs (the strip these join),
    /// apps/desktop/src/app/gx_store/sidebar_list_inputs.rs (the sidebar projection that stopped
    /// listing them).
    pub(crate) fn view_strip_browser_tabs(&self) -> Vec<ViewStripBrowserTab> {
        if !self.open_view_tabs().contains(&TitlebarMode::Browser) {
            return Vec::new();
        }
        // A tab earns its place in the strip once it has a page, which is the rule the sidebar rows
        // followed. The address-only "New Tab" placeholder is the exception every project carries
        // even when it has never opened the Browser, so it is listed only while the Browser view is
        // the one on screen and the user is looking at it.
        let browser_is_open_view = self.active_mode == TitlebarMode::Browser;
        let mut tabs = Vec::new();
        for pane_id in self.browser_tabs.rendered_leaf_order() {
            let Some(leaf) = self.browser_tabs.find_leaf(pane_id) else {
                continue;
            };
            for pane_tab in &leaf.tab_group.tabs {
                let Some(tab) = self.browser_tabs.tab(pane_tab.tab_id) else {
                    continue;
                };
                // A tab popped out on its own is listed in its window, not here.
                if self.browser_tab_popped_out(tab.id) {
                    continue;
                }
                if browser_is_open_view || tab.state == BrowserTabState::Loaded {
                    tabs.push(ViewStripBrowserTab {
                        pane_id,
                        tab_id: tab.id,
                    });
                }
            }
        }
        tabs
    }

    /// What a page's tab shows and what its drag carries, in the strip or in the Browser's own row.
    pub(crate) fn browser_page_tab_parts(&self, entry: ViewStripBrowserTab) -> BrowserPageTabParts {
        let ViewStripBrowserTab { pane_id, tab_id } = entry;
        let tab = self.browser_tabs.tab(tab_id);
        let state = tab
            .map(|tab| tab.state)
            .unwrap_or(BrowserTabState::AddressOnly);
        let has_cef_surface = self.browser_surfaces.contains_key(&tab_id);
        let chrome_status = BrowserTabChromeStatus::from_state(state, has_cef_surface);
        // A page's title can name an account ("Inbox - me@…"), so Broadcast mode masks it
        // (app/screenshot_mode.rs).
        let title = tab.map_or_else(
            || SharedString::new_static("New Tab"),
            |tab| {
                SharedString::new(crate::app::screenshot_mode::mask_for_screen(
                    tab.display_title_ref(),
                ))
            },
        );
        let profile_id = tab
            .map(|tab| tab.profile_id)
            .unwrap_or_else(BrowserProfileId::default_profile);
        let runtime_favicon_image = tab.and_then(|tab| tab.runtime_favicon_image.clone());
        let runtime_favicon_fetch = tab.and_then(|tab| tab.runtime_favicon_fetch.clone());
        BrowserPageTabParts {
            icon: self.render_browser_tab_icon(
                profile_id,
                chrome_status,
                runtime_favicon_image.as_ref(),
                runtime_favicon_fetch.as_ref(),
            ),
            // A loaded tab with no page of its own is the dimmed "this is asleep" tab, the same
            // reading a sleeping view tab gets.
            asleep: chrome_status == BrowserTabChromeStatus::RestoredPlaceholder,
            drag: DraggedBrowserTab {
                source_pane_id: pane_id,
                tab_id,
                profile_id,
                title: title.clone(),
                runtime_favicon_image,
                runtime_favicon_fetch,
                state,
                chrome_status,
            },
            title,
        }
    }

    pub(crate) fn render_view_strip_browser_tab(
        &self,
        entry: ViewStripBrowserTab,
        slot: ViewStripTabSlot,
        showing_tab_id: Option<BrowserTabId>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ViewStripTabSlot { pinned, last, .. } = slot;
        let ViewStripBrowserTab { pane_id, tab_id } = entry;
        let is_showing = showing_tab_id == Some(tab_id);
        let BrowserPageTabParts {
            title,
            icon,
            asleep,
            drag,
        } = self.browser_page_tab_parts(entry);
        let sound = self.browser_tab_sound(tab_id);
        // A pinned tab has room for one icon only.
        let icon = match sound.filter(|_| pinned) {
            Some(sound) => sound_icon(sound),
            None => icon,
        };
        let view = cx.entity().clone();
        let beside_speaker = sound.is_some() && !pinned;
        let tooltip_title = title.clone();
        let label_tooltip = title.clone();
        let strip = self.tab_strips.get(VIEW_TAB_STRIP);
        let beside = VIEW_TAB_BESIDE_LABEL
            + if beside_speaker {
                WORKAREA_VIEW_TAB_CLOSE_SIZE + 6.0
            } else {
                0.0
            };
        // The full title on hover only where the tab cuts it.
        let cut = pinned || strip.cuts(&title, WORKAREA_HEADER_TITLE_TEXT_SIZE, beside, cx);
        let tab_frame = Self::view_strip_tab_frame(
            format!(
                "ghostex-gpui-view-strip-browser-tab-{}-{}",
                pane_id.0, tab_id.0
            ),
            VIEW_STRIP_BROWSER_TAB_GROUP,
            &strip,
            slot,
        );
        self.with_view_strip_drop_target(tab_frame, slot.index, cx)
            .when(is_showing, |this| {
                this.bg(titlebar_active_segment_color())
                    .text_color(titlebar_active_text_color())
            })
            .when(!is_showing, |this| {
                this.text_color(titlebar_inactive_text_color())
                    .hover(|this| {
                        this.bg(titlebar_button_hover_color())
                            .text_color(titlebar_active_text_color())
                    })
            })
            .when(asleep && !is_showing, |this| this.opacity(0.72))
            .when(cut && !beside_speaker, |this| {
                title_tooltip(this, tooltip_title)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_browser_tab_from_view_strip(pane_id, tab_id, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.show_browser_tab_context_menu(pane_id, tab_id, event.position, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _event: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.tab_strips.get(VIEW_TAB_STRIP).closing(last);
                    this.close_browser_tab(tab_id, window, cx);
                }),
            )
            .on_drag(drag, move |dragged, _offset, _window, cx| {
                start_browser_page_drag(&view, dragged, cx)
            })
            .child(icon)
            .when(!pinned, |this| {
                this.child(
                    div()
                        .id("label")
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(cut && beside_speaker, |label| {
                            title_tooltip(label, label_tooltip)
                        })
                        .child(title),
                )
            })
            .when_some(sound.filter(|_| !pinned), |this, sound| {
                this.child(self.render_browser_tab_speaker(tab_id, sound, cx))
            })
            // Every tab closes like a view tab, the empty "New Tab" placeholder included: closing
            // the Browser's last tab closes the Browser view and brings back the view picker.
            .when(!pinned, |this| {
                this.child(
                    self.render_view_strip_browser_tab_close_button(tab_id, is_showing, last, cx),
                )
            })
            .into_any_element()
    }

    /// The close control, drawn on the showing tab and on whichever tab the pointer is over, so a
    /// tab never changes width when it is hovered. The same rule the view tabs beside it follow.
    fn render_view_strip_browser_tab_close_button(
        &self,
        tab_id: BrowserTabId,
        is_showing: bool,
        last: bool,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(format!(
                "ghostex-gpui-view-strip-browser-tab-close-{}",
                tab_id.0
            ))
            .flex()
            .flex_shrink_0()
            .size(px(WORKAREA_VIEW_TAB_CLOSE_SIZE))
            .items_center()
            .justify_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
            .cursor_default()
            .when(!is_showing, |this| {
                this.opacity(0.0)
                    .group_hover(VIEW_STRIP_BROWSER_TAB_GROUP, |this| this.opacity(1.0))
            })
            .hover(|this| this.bg(titlebar_button_hover_color()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.tab_strips.get(VIEW_TAB_STRIP).closing(last);
                    this.close_browser_tab(tab_id, window, cx);
                }),
            )
            .child(titlebar_svg_icon(
                TITLEBAR_ICON_X,
                11.0,
                titlebar_icon_color(),
            ))
    }

    /// Clicking a browser tab in the strip. The Browser view comes back first when another view is
    /// on screen, because the tab the user just clicked has to be the thing they end up looking at.
    pub(crate) fn open_browser_tab_from_view_strip(
        &mut self,
        pane_id: BrowserPaneId,
        tab_id: BrowserTabId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            return;
        }
        if self.active_mode != TitlebarMode::Browser {
            // Selected before the Browser comes back, so it comes back on this page instead of first
            // waking the page it was last on.
            self.browser_tabs.select_tab_in_pane(pane_id, tab_id);
            self.open_view_tab(TitlebarMode::Browser, window, cx);
        }
        self.select_browser_tab_in_pane(pane_id, tab_id, window, cx);
    }

    /// The `+` menu's Browser row: always a new tab, never "switch to the Browser".
    ///
    /// A project whose Browser has only its address-only placeholder gets that placeholder opened
    /// rather than a second tab beside it, because opening the Browser view is what turns the
    /// placeholder into the project's first page; adding a tab as well would leave two.
    pub(crate) fn open_new_browser_tab_from_view_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            return;
        }
        let only_placeholder = self.browser_tabs.tabs.len() == 1
            && self.browser_tabs.tabs[0].state == BrowserTabState::AddressOnly;
        if self.active_mode != TitlebarMode::Browser {
            self.open_view_tab(TitlebarMode::Browser, window, cx);
            if only_placeholder {
                return;
            }
        }
        self.add_browser_tab(window, cx);
    }
}
