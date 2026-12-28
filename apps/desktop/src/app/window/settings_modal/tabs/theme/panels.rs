//! Panel sizes (the sidebar's width on double-click) and Panels (Animations, Close side panel with
//! its last tab) in General's Power User Flags (general_page.rs), the Commands pane's side and height for
//! Settings > Terminal (CDXC:Settings 2026-12-27 in the settings catalog's general/terminal.rs), and
//! Pop-ups in Themes' own Power User Flags.
use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::{
    PageAction, RowSpec, SliderBinding, number_box_field, reset_key, segmented_field, select_field,
    settings_section, slider_number_field, toggle_field,
};
use super::{ThemeCx, ThemeTab};
use gpui::{AnyElement, Context, IntoElement, Window};
use serde_json::{Map, json};
use std::rc::Rc;

const SIDEBAR_WIDTH_KEY: &str = "sidebarDefaultWidthPx";
const COMMANDS_HEIGHT_KEY: &str = "commandsPanelDefaultHeightPx";
const ANIMATION_KEY: &str = "panelAnimationSpeed";
const FOLD_SPEED_KEY: &str = "sidebarCollapseAnimationDurationMs";
const CLOSE_SIDE_PANEL_KEY: &str = "closeSidePanelWithLastTab";
const KEEP_PAGE_OPEN_KEY: &str = "keepPageOpenWhenOpenedOutside";
const POP_UP_SECONDS_KEY: &str = "popUpSeconds";
const COMMANDS_SIDE_KEY: &str = "commandsPanelSide";
pub(super) const SCROLLBARS_KEY: &str = "scrollbars";

fn number(name: &str) -> f64 {
    settings_catalog().number(module::SETTINGS, name)
}

impl ThemeTab {
    /// Panel sizes.
    pub(super) fn panel_sizes_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let mut rows = Vec::new();
        if t.visible(SIDEBAR_WIDTH_KEY) {
            rows.push(slider_number_field(
                self,
                &p,
                t.spec(
                    SIDEBAR_WIDTH_KEY,
                    "Sidebar width on double-click",
                    "The sidebar's width when you double-click its resize handle. Ghostex still opens with the width you last dragged it to.",
                ),
                Some(reset_key::<Self>(SIDEBAR_WIDTH_KEY)),
                SliderBinding {
                    key: SIDEBAR_WIDTH_KEY,
                    min: number("MIN_SIDEBAR_DEFAULT_WIDTH_PX"),
                    max: number("MAX_SIDEBAR_DEFAULT_WIDTH_PX"),
                    step: 1.0,
                },
                t.values.f64(SIDEBAR_WIDTH_KEY),
                window,
                cx,
            ));
        }
        settings_section(&p, "Panel sizes", None, None, rows).map(IntoElement::into_any_element)
    }

    /// Scrollbars: System, Always or While scrolling (CDXC:DesignSystem 2026-12-05
    /// in native_modal_kit/app_scrollbar.rs). The Window frame section draws it.
    pub(super) fn scrollbars_row(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> AnyElement {
        let options = settings_catalog().options(module::SETTINGS, "SCROLLBARS_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        segmented_field(
            &t.p,
            SCROLLBARS_KEY,
            RowSpec::new("Scrollbars")
                .subtitle("System does what your computer's settings ask; otherwise they show always, or only while you scroll or point at them.")
                .keyed(&t.values, SCROLLBARS_KEY),
            Some(reset_key::<Self>(SCROLLBARS_KEY)),
            &options,
            Some(t.values.choice(SCROLLBARS_KEY, &allowed).as_str()),
            None,
            |page: &mut Self, next, _window, cx| page.save(SCROLLBARS_KEY, json!(next), cx),
            cx,
        )
    }

    /// Panels.
    pub(super) fn panels_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let values = &t.values;
        let mut rows = Vec::new();
        // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): one Animations row sets the panel slide
        // speed and the sidebar fold speed together (Off 0 ms, Slow 600, Normal 400, Fast 200).
        // CDXC:Settings 2026-11-27: the fold speed on its own ("Animations: fold speed") is a Power
        // User Flag, the Fold speed row below; Animations still sets both.
        if t.visible(ANIMATION_KEY) {
            let spec = t
                .spec(
                    ANIMATION_KEY,
                    "Animations",
                    "How fast the sidebar, the side panel, the Agents Panel and the bottom or right panel slide open and closed, and how fast sidebar sections, groups and projects fold. Off also stops the sliding in Ghostex Flow. Reduce Motion in your computer settings always turns them off.",
                )
                .modified(values.is_modified(ANIMATION_KEY));
            let options =
                settings_catalog().options(module::SETTINGS, "PANEL_ANIMATION_SPEED_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            let value = values.choice(ANIMATION_KEY, &allowed);
            let reset: PageAction<Self> = Rc::new(|page: &mut Self, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.reset_setting(ANIMATION_KEY, cx);
                    store.reset_setting(FOLD_SPEED_KEY, cx);
                });
            });
            rows.push(segmented_field(
                &p,
                ANIMATION_KEY,
                spec,
                Some(reset),
                &options,
                Some(value.as_str()),
                None,
                |page: &mut Self, next, _window, cx| {
                    let fold_ms = match next.as_str() {
                        "off" => 0,
                        "slow" => 600,
                        "fast" => 200,
                        _ => 400,
                    };
                    let mut patch = Map::new();
                    patch.insert(ANIMATION_KEY.to_string(), json!(next));
                    patch.insert(FOLD_SPEED_KEY.to_string(), json!(fold_ms));
                    page.save_patch(patch, cx);
                },
                cx,
            ));
        }
        if t.visible(FOLD_SPEED_KEY) {
            rows.push(slider_number_field(
                self,
                &p,
                t.spec(
                    FOLD_SPEED_KEY,
                    "Fold speed",
                    "How many milliseconds sidebar sections, groups and projects take to fold open and closed. 0 turns it off. Animations sets it too.",
                ),
                Some(reset_key::<Self>(FOLD_SPEED_KEY)),
                SliderBinding {
                    key: FOLD_SPEED_KEY,
                    min: number("MIN_SIDEBAR_COLLAPSE_ANIMATION_DURATION_MS"),
                    max: number("MAX_SIDEBAR_COLLAPSE_ANIMATION_DURATION_MS"),
                    step: number("SIDEBAR_COLLAPSE_ANIMATION_DURATION_STEP_MS"),
                },
                values.f64(FOLD_SPEED_KEY),
                window,
                cx,
            ));
        }
        if t.visible(CLOSE_SIDE_PANEL_KEY) {
            rows.push(toggle_field(
                self,
                &p,
                CLOSE_SIDE_PANEL_KEY,
                t.spec(
                    CLOSE_SIDE_PANEL_KEY,
                    "Close side panel with its last tab",
                    "Close the side panel when you close its last tab, instead of showing the Open a view picker.",
                ),
                values.bool(CLOSE_SIDE_PANEL_KEY),
                cx,
            ));
        }
        if t.visible(KEEP_PAGE_OPEN_KEY) {
            rows.push(toggle_field(
                self,
                &p,
                KEEP_PAGE_OPEN_KEY,
                t.spec(
                    KEEP_PAGE_OPEN_KEY,
                    "Keep the page open in Ghostex too",
                    "When you open a page or document outside Ghostex, leave it open here as well. Off closes it here.",
                ),
                values.bool(KEEP_PAGE_OPEN_KEY),
                cx,
            ));
        }
        settings_section(&p, "Panels", None, None, rows).map(IntoElement::into_any_element)
    }

    /// Pop-ups: how long a plain one stays. The last of Themes' Power User Flags
    /// (CDXC:Settings 2026-12-28 in the settings catalog's general/theme.rs).
    pub(super) fn pop_ups_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let mut rows = Vec::new();
        if t.visible(POP_UP_SECONDS_KEY) {
            rows.push(number_box_field(
                self,
                &p,
                t.spec(
                    POP_UP_SECONDS_KEY,
                    "Pop-ups stay for",
                    "How many seconds a pop-up message stays before it goes away, from 1 to 60. It stays longer while you point at it. Pop-ups with Undo keep their own time.",
                ),
                Some(reset_key::<Self>(POP_UP_SECONDS_KEY)),
                SliderBinding {
                    key: POP_UP_SECONDS_KEY,
                    min: ghostex_settings_catalog::MIN_POP_UP_SECONDS,
                    max: ghostex_settings_catalog::MAX_POP_UP_SECONDS,
                    step: 1.0,
                },
                t.values.f64(POP_UP_SECONDS_KEY),
                "seconds",
                window,
                cx,
            ));
        }
        settings_section(&p, "Pop-ups", None, None, rows).map(IntoElement::into_any_element)
    }

    /// Settings > Terminal's Commands pane: where it docks and how tall it opens.
    pub(super) fn commands_pane_look_rows(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = t.p;
        let values = &t.values;
        let mut rows = Vec::new();
        if t.visible(COMMANDS_SIDE_KEY) {
            let options =
                settings_catalog().options(module::SETTINGS, "COMMANDS_PANEL_SIDE_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            rows.push(select_field(
                self,
                &p,
                COMMANDS_SIDE_KEY,
                t.spec(
                    COMMANDS_SIDE_KEY,
                    "Commands pane side",
                    "Where terminal Actions and F12 open the Commands pane: below the workspace or as a column to its right.",
                ),
                Some(reset_key::<Self>(COMMANDS_SIDE_KEY)),
                &options,
                &values.choice(COMMANDS_SIDE_KEY, &allowed),
                None,
                |page: &mut Self, next, _window, cx| page.save(COMMANDS_SIDE_KEY, json!(next), cx),
                window,
                cx,
            ));
        }
        if t.visible(COMMANDS_HEIGHT_KEY) {
            rows.push(slider_number_field(
                self,
                &p,
                t.spec(
                    COMMANDS_HEIGHT_KEY,
                    "Commands pane height on double-click",
                    "The Commands pane's height when it opens (F12 or the sidebar) and when you double-click its top resize rail.",
                ),
                Some(reset_key::<Self>(COMMANDS_HEIGHT_KEY)),
                SliderBinding {
                    key: COMMANDS_HEIGHT_KEY,
                    min: number("MIN_COMMANDS_PANEL_DEFAULT_HEIGHT_PX"),
                    max: number("MAX_COMMANDS_PANEL_DEFAULT_HEIGHT_PX"),
                    step: 1.0,
                },
                values.f64(COMMANDS_HEIGHT_KEY),
                window,
                cx,
            ));
        }
        rows
    }
}
