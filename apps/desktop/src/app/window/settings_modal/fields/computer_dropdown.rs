//! The one dropdown a computer is picked from, in Settings and on every page outside it: closed it
//! shows the chosen computer's lettered icon and name, open it lists them all.
//!
//! CDXC:RemoteMachines 2026-12-27 DECISION:
//! User, of the Storage page's row of one button per computer: "this machine picker here and almost everywhere in the app must be dropdown cuz some ppl will have lots of machines". A single computer is always picked from this dropdown, never from a row of buttons, tabs or chips. Lists stay only where every computer is shown at once on purpose or several are ticked.
//! SEE-ALSO: apps/mobile/app/src/components/common/ActionSheet.tsx (the phone's list), fields/menu_surface.rs (the surface and when a list gets its search line).
use super::super::super::native_modal_kit::*;
use super::super::palette::{SETTINGS_FONT, SettingsPalette};
use super::row::{CONTROL_HEIGHT, settings_icon};
use super::steady::Off;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnchoredPositionMode, AnyElement, App, Bounds, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement as _, Pixels,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, WeakFocusHandle,
    Window, anchored, deferred, div, point, px,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;

const ROW_HEIGHT: f32 = 32.0;
const LIST_MAX_HEIGHT: f32 = 320.0;
const MENU_MIN_WIDTH: f32 = 260.0;
/// The widest the closed dropdown gets when it takes its name's width.
const TRIGGER_MAX_WIDTH: f32 = 240.0;
const ICON_SIZE: f32 = 16.0;

/// One computer in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputerOption {
    pub(crate) id: String,
    pub(crate) name: String,
    /// `None` for a choice that is no single computer ("Auto", "Any free computer").
    pub(crate) icon: Option<ComputerGlyph>,
    pub(crate) this_computer: bool,
    /// Why it can't be picked ("Not connected"): the row is greyed and says so.
    pub(crate) unavailable: Option<String>,
}

impl ComputerOption {
    /// A choice that is no single computer ("Auto", "No main computer").
    pub(crate) fn choice(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: label.into(),
            icon: None,
            this_computer: false,
            unavailable: None,
        }
    }

    /// What stands after the name, muted.
    fn note(&self) -> Option<String> {
        if let Some(reason) = &self.unavailable {
            return Some(reason.clone());
        }
        (self.this_computer && self.name != "This computer")
            .then(|| ghostex_i18n::tr("This computer").to_string())
    }
}

/// How wide the closed dropdown is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum ComputerDropdownWidth {
    /// The chosen name's width, up to [`TRIGGER_MAX_WIDTH`]; it gives way in a narrow row.
    #[default]
    Name,
    Fixed(f32),
    /// The whole row.
    Fill,
}

/// How a [`computer_dropdown`] is laid out where it stands.
#[derive(Clone, Debug, Default)]
pub(crate) struct ComputerDropdownLook {
    pub(crate) width: ComputerDropdownWidth,
    /// What the closed dropdown says while no listed computer is chosen; "Choose a computer"
    /// without one.
    pub(crate) placeholder: Option<SharedString>,
    /// A quiet line under the list that can't be picked.
    pub(crate) footer: Option<SharedString>,
    pub(crate) disabled: Off,
    /// Opens the list on this render (a deep link, the preview binary's open state).
    pub(crate) open_now: bool,
}

impl ComputerDropdownLook {
    pub(crate) fn fixed(width: f32) -> Self {
        Self {
            width: ComputerDropdownWidth::Fixed(width),
            ..Self::default()
        }
    }

    pub(crate) fn fill() -> Self {
        Self {
            width: ComputerDropdownWidth::Fill,
            ..Self::default()
        }
    }
}

struct DropdownMenu {
    open: bool,
    query: String,
    highlight: Option<usize>,
    focus: FocusHandle,
    /// Where the keyboard was before the list opened; it goes back there.
    before: Option<WeakFocusHandle>,
    trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll: ScrollHandle,
}

impl DropdownMenu {
    fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            query: String::new(),
            highlight: None,
            focus: cx.focus_handle().tab_stop(true),
            before: None,
            trigger: Rc::default(),
            scroll: ScrollHandle::new(),
        }
    }

    fn open(
        &mut self,
        options: &[ComputerOption],
        selected: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.open = true;
        self.query.clear();
        self.before = window
            .focused(cx)
            .filter(|focus| *focus != self.focus)
            .map(|focus| focus.downgrade());
        self.focus.focus(window, cx);
        self.highlight = options
            .iter()
            .position(|option| option.id == selected && option.unavailable.is_none())
            .or_else(|| {
                options
                    .iter()
                    .position(|option| option.unavailable.is_none())
            });
        if let Some(row) = self.highlight {
            self.scroll.scroll_to_item(row);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut App) {
        self.open = false;
        self.query.clear();
        if let Some(before) = self.before.take().and_then(|focus| focus.upgrade())
            && self.focus.is_focused(window)
        {
            before.focus(window, cx);
        }
    }

    /// Moves the highlight by `delta` among `shown`, over the rows that can't be picked.
    fn step(&mut self, delta: isize, shown: &[ComputerOption]) {
        let count = shown.len() as isize;
        let start = self
            .highlight
            .map_or(if delta > 0 { -1 } else { count }, |row| row as isize);
        self.highlight = (1..=count)
            .map(|step| (start + delta * step).rem_euclid(count) as usize)
            .find(|row| shown[*row].unavailable.is_none());
        if let Some(row) = self.highlight {
            self.scroll.scroll_to_item(row);
        }
    }

    fn retype(&mut self, query: String, options: &[ComputerOption]) {
        self.query = query;
        self.highlight = matching(options, &self.query)
            .iter()
            .position(|option| option.unavailable.is_none());
        self.scroll.scroll_to_item(self.highlight.unwrap_or(0));
    }
}

fn matching(options: &[ComputerOption], query: &str) -> Vec<ComputerOption> {
    options
        .iter()
        .filter(|option| modal_select_filter_matches(query, &option.name))
        .cloned()
        .collect()
}

/// The dropdown and, while open, its list; `on_pick` runs with the picked computer's id. The caller
/// leaves it out while there is only one computer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn computer_dropdown<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: Vec<ComputerOption>,
    selected: &str,
    look: ComputerDropdownLook,
    on_pick: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let owner = cx.weak_entity();
    let pick: PickComputer = Rc::new(move |computer, window, cx| {
        let _ = owner.update(cx, |this, cx| on_pick(this, computer, window, cx));
    });
    dropdown_element(
        p,
        id.into(),
        options.into(),
        selected,
        look,
        pick,
        window,
        cx,
    )
}

type PickComputer = Rc<dyn Fn(String, &mut Window, &mut App)>;

#[allow(clippy::too_many_arguments)]
fn dropdown_element(
    p: &SettingsPalette,
    id: SharedString,
    options: Rc<[ComputerOption]>,
    selected: &str,
    look: ComputerDropdownLook,
    pick: PickComputer,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = *p;
    let menu: Entity<DropdownMenu> =
        window.use_keyed_state((id.clone(), 0usize), cx, |_, cx| DropdownMenu::new(cx));
    if look.open_now && !look.disabled.locked() && !menu.read(cx).open {
        menu.update(cx, |menu, cx| menu.open(&options, selected, window, cx));
    }
    let chosen = options.iter().find(|option| option.id == selected).cloned();
    let (open, focus, bounds) = {
        let menu = menu.read(cx);
        (menu.open, menu.focus.clone(), menu.trigger.clone())
    };
    let focused = focus.is_focused(window);
    let name = chosen.as_ref().map(|option| option.name.clone());
    let toggle = {
        let (menu, options, selected) = (menu.clone(), options.clone(), selected.to_string());
        move |window: &mut Window, cx: &mut App| {
            menu.update(cx, |menu, cx| {
                if menu.open {
                    menu.close(window, cx);
                } else {
                    menu.open(&options, &selected, window, cx);
                }
                cx.notify();
            });
        }
    };
    let keys = key_handler(menu.clone(), options.clone(), pick.clone(), toggle.clone());
    let trigger = h_flex()
        .id((id.clone(), 1usize))
        .role(gpui::Role::ComboBox)
        .accessibility_id(id.clone())
        .aria_label(ghostex_i18n::tr("Computer"))
        .aria_value(name.clone().unwrap_or_default())
        .aria_expanded(open)
        .track_focus(&focus)
        .w_full()
        .min_w_0()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if focused || open { p.muted } else { p.hairline }))
        .bg(hsla(p.raised))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .when(look.disabled.dimmed(), |this| this.opacity(0.5))
        .when(!look.disabled.dimmed(), |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(p.raised_hover)))
        })
        .when(!look.disabled.locked(), |this| {
            this
                // Enter and Space are in `keys`: their click on key up would toggle the list again.
                .on_click({
                    let toggle = toggle.clone();
                    move |event: &gpui::ClickEvent, window, cx| {
                        if !matches!(event, gpui::ClickEvent::Keyboard(_)) {
                            toggle(window, cx);
                        }
                    }
                })
                .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
                    toggle(window, cx)
                })
                .on_key_down(keys)
        })
        .children(
            chosen
                .as_ref()
                .and_then(|option| option.icon)
                .map(|icon| icon.element(ICON_SIZE, 1.0, hsla(p.foreground))),
        )
        .child(
            div()
                .when(look.width != ComputerDropdownWidth::Name, |this| {
                    this.flex_1()
                })
                .min_w_0()
                .truncate()
                .when(name.is_none(), |this| this.text_color(hsla(p.muted)))
                .child(match name {
                    Some(name) => crate::app::screenshot_mode::masked_string(name),
                    None => look
                        .placeholder
                        .map(|text| tr_text(text).to_string())
                        .unwrap_or_else(|| ghostex_i18n::tr("Choose a computer").to_string()),
                }),
        )
        .children(
            chosen
                .and_then(|option| option.unavailable)
                .map(|reason| note(reason, &p)),
        )
        .child(settings_icon(super::SELECT_CHEVRON, 16.0, p.muted).flex_shrink_0());
    let wrapper = div()
        .min_w_0()
        .map(|this| match look.width {
            ComputerDropdownWidth::Name => this.flex_shrink_1().max_w(px(TRIGGER_MAX_WIDTH)),
            ComputerDropdownWidth::Fixed(width) => this.flex_shrink_0().w(px(width)).max_w_full(),
            ComputerDropdownWidth::Fill => this.w_full(),
        })
        .on_children_prepainted(capture_child_bounds(bounds.clone(), 0))
        .child(trigger);
    let Some(bounds) = bounds.get().filter(|_| open && !look.disabled.waits()) else {
        return wrapper.into_any_element();
    };
    wrapper
        .child(open_list(
            &p,
            id,
            &menu,
            &options,
            selected,
            bounds,
            look.footer,
            pick,
            window,
            cx,
        ))
        .into_any_element()
}

fn note(text: String, p: &SettingsPalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(px(12.0))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
}

/// The keys of the focused dropdown: it opens on Enter, Space or an arrow; open, the arrows move,
/// Enter picks, Escape closes, and typing filters.
fn key_handler(
    menu: Entity<DropdownMenu>,
    options: Rc<[ComputerOption]>,
    pick: PickComputer,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if !menu.read(cx).open {
            if matches!(key, "enter" | "space" | "down" | "up") {
                cx.stop_propagation();
                toggle(window, cx);
            }
            return;
        }
        let modifiers = keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        cx.stop_propagation();
        let query = menu.read(cx).query.clone();
        let shown = matching(&options, &query);
        let choose = key == "enter" || (key == "space" && query.is_empty());
        let picked = menu.update(cx, |menu, cx| {
            cx.notify();
            if choose {
                let picked = menu
                    .highlight
                    .and_then(|row| shown.get(row))
                    .filter(|option| option.unavailable.is_none())
                    .map(|option| option.id.clone());
                if picked.is_some() {
                    menu.close(window, cx);
                }
                return picked;
            }
            match key {
                "escape" => menu.close(window, cx),
                "tab" => menu.close(window, cx),
                "up" => menu.step(-1, &shown),
                "down" => menu.step(1, &shown),
                "backspace" => {
                    let mut query = query;
                    query.pop();
                    menu.retype(query, &options);
                }
                _ => {
                    if let Some(typed) = keystroke
                        .key_char
                        .as_deref()
                        .filter(|typed| !typed.chars().any(char::is_control))
                    {
                        menu.retype(format!("{query}{typed}"), &options);
                    }
                }
            }
            None
        });
        if let Some(computer) = picked {
            pick(computer, window, cx);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn open_list(
    p: &SettingsPalette,
    id: SharedString,
    menu: &Entity<DropdownMenu>,
    options: &Rc<[ComputerOption]>,
    selected: &str,
    trigger: Bounds<Pixels>,
    footer: Option<SharedString>,
    pick: PickComputer,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let p = *p;
    let (query, highlight, scroll) = {
        let menu = menu.read(cx);
        (menu.query.clone(), menu.highlight, menu.scroll.clone())
    };
    let shown = matching(options, &query);
    let search = !query.is_empty() || super::menu_shows_search(options.len());
    // The list never outgrows the room on the side of the button it opens to.
    let viewport = window.viewport_size();
    let extra = if search { 48.0 } else { 0.0 } + if footer.is_some() { 26.0 } else { 0.0 } + 14.0;
    let wanted = px((options.len() as f32 * ROW_HEIGHT).min(LIST_MAX_HEIGHT) + extra);
    let upward = select_menu_opens_upward(trigger, wanted, window);
    let room = if upward {
        trigger.origin.y - px(12.0)
    } else {
        viewport.height - trigger.origin.y - trigger.size.height - px(12.0)
    };
    let list_height = (room - px(extra))
        .min(px(LIST_MAX_HEIGHT))
        .max(px(ROW_HEIGHT));
    let width = trigger
        .size
        .width
        .max(px(MENU_MIN_WIDTH))
        .min(viewport.width - px(16.0));
    let nothing_found = shown.is_empty();
    let rows = shown.into_iter().enumerate().map(|(row, option)| {
        let chosen = option.id == selected;
        let pickable = option.unavailable.is_none();
        let after = option.note();
        let (menu, pick, computer) = (menu.clone(), pick.clone(), option.id.clone());
        h_flex()
            .id((id.clone(), row + 2))
            .role(gpui::Role::ListBoxOption)
            .aria_label(option.name.clone())
            .aria_selected(chosen)
            .w_full()
            .flex_shrink_0()
            .h(px(ROW_HEIGHT))
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(6.0))
            .text_size(px(14.0))
            .line_height(px(20.0))
            .cursor_default()
            .text_color(hsla(if chosen {
                p.popup_selected_foreground
            } else {
                p.foreground
            }))
            .when(chosen, |this| this.bg(hsla(p.popup_selected)))
            .when(!chosen && highlight == Some(row), |this| {
                this.bg(hsla(p.popup_hover))
            })
            .when(!pickable, |this| this.opacity(0.5))
            .when(pickable, |this| {
                this.when(!chosen, |this| {
                    this.hover(move |this| this.bg(hsla(p.popup_hover)))
                })
                .on_bound_press(Rc::new(move |window, cx| {
                    menu.update(cx, |menu, cx| {
                        menu.close(window, cx);
                        cx.notify();
                    });
                    pick(computer.clone(), window, cx);
                }))
            })
            .children(
                option
                    .icon
                    .map(|icon| icon.element(ICON_SIZE, 1.0, hsla(p.foreground))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(crate::app::screenshot_mode::masked_string(option.name)),
            )
            .children(after.map(|text| note(text, &p)))
    });
    let dismiss = menu.clone();
    let popup = super::settings_menu_panel(&p, v_flex())
        .id(SharedString::from(format!("{id}-popup")))
        .occlude()
        .w(width)
        .overflow_hidden()
        .font_family(SETTINGS_FONT)
        .on_mouse_down_out(move |event: &MouseDownEvent, window, cx| {
            // A press on the button is the button's own toggle.
            if trigger.contains(&event.position) {
                return;
            }
            dismiss.update(cx, |menu, cx| {
                menu.close(window, cx);
                cx.notify();
            });
        })
        .when(search, |this| {
            this.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(7.0))
                    .border_b_1()
                    .border_color(hsla(p.popup_border))
                    .text_size(px(13.0))
                    .child(modal_typed_filter_field(
                        p.light,
                        p.popup_background,
                        &query,
                        &ghostex_i18n::tr("Search computers"),
                        p.foreground,
                        p.muted,
                        16.0,
                        16.0,
                    )),
            )
        })
        .child(
            v_flex()
                .id(SharedString::from(format!("{id}-list")))
                .w_full()
                .max_h(list_height + px(12.0))
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .p(px(6.0))
                .children(rows)
                .when(nothing_found, |this| {
                    this.child(
                        div()
                            .px(px(8.0))
                            .py(px(6.0))
                            .text_size(px(13.0))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr("No computers found.").to_string()),
                    )
                }),
        )
        .children(footer.map(|footer| {
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(14.0))
                .pb(px(8.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(footer)
        }));
    let position = if upward {
        point(trigger.origin.x, trigger.origin.y - px(4.0))
    } else {
        point(
            trigger.origin.x,
            trigger.origin.y + trigger.size.height + px(4.0),
        )
    };
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .when(upward, |this| this.anchor(gpui::Anchor::BottomLeft))
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(popup),
    )
    .with_priority(3)
    .into_any_element()
}
