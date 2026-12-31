//! The view panel with no view in it: a card per view the project could open, grouped built-ins,
//! then your views and extensions.

use std::cell::Cell;
use std::rc::Rc;

use gpui::AnyElement;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::StatefulInteractiveElement as _;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::img;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::v_flex;

use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
#[cfg(not(ghostex_web))]
use crate::app::window::settings_modal::tabs::extensions::ViewOrder;
use crate::*;

/// Where one picker's cards are, and what the keyboard and an x marked among them
/// (render/view_cards.rs).
#[derive(Default)]
pub(crate) struct ViewPickerCards {
    pub(crate) scroll: gpui::ScrollHandle,
    /// The card the arrow keys are on, and whether it still has to come into view.
    pub(crate) chosen: Cell<Option<TitlebarMode>>,
    pub(crate) reveal: Cell<bool>,
    /// The card whose x is red, and since when.
    pub(crate) armed: Cell<Option<(TitlebarMode, web_time::Instant)>>,
    /// The card in the hand, and the place in its group it would get.
    pub(crate) dragged: Cell<Option<(TitlebarMode, usize)>>,
    /// How high the list was drawn last, and the least it stays, so that the cards don't move down
    /// by half a row each time one of them is turned off.
    pub(crate) height: Cell<gpui::Pixels>,
    pub(crate) least_height: Cell<gpui::Pixels>,
}

/// Which of the picker's two groups a view belongs to. Ruling 13: the picker lists everything, so
/// the groups are only how it is read, never what it leaves out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewPickerGroup {
    BuiltIn,
    /// Websites, custom views and those of extensions.
    Added,
}

impl ViewPickerGroup {
    pub(super) fn of(mode: TitlebarMode) -> Self {
        match mode {
            mode if mode.is_added_view() => Self::Added,
            _ => Self::BuiltIn,
        }
    }

    /// The label above the group, or nothing for the built-ins, which open the list.
    fn label(self) -> Option<&'static str> {
        match self {
            Self::BuiltIn => None,
            Self::Added => Some("YOUR VIEWS AND EXTENSIONS"),
        }
    }
}

/// What a card says under a view's name: the line it shows, and the whole text its hover shows
/// when that line is only part of it. Built-ins say what the view is for in the product's own
/// words; a website view shows the first sentence of its catalog description; a custom view says
/// which address it opens. An installed extension's line comes from its manifest instead (see
/// `render_view_picker_card`).
///
/// CDXC:Workarea 2026-09-24 DECISION:
/// User: no card shows more than one line of description; hover shows the full text. Built-ins keep sentences short enough to fit, Linear, Jira, and GitHub keep their shortened sentences, and custom views read "Opens ticktick.com/tasks/..." without the `http(s)://` or `www.` prefix. Supersedes the 2026-09-23 rule that lines never end in an ellipsis.
fn view_picker_description(mode: TitlebarMode) -> (gpui::SharedString, Option<gpui::SharedString>) {
    if let Some(provider) = mode.website_provider() {
        let line = match provider.id.as_str() {
            "linear" => "Your team's issues and projects.",
            "jira" => "The team board beside your work.",
            "github" => "Opens from the project's origin.",
            _ => provider
                .description
                .split_inclusive(". ")
                .next()
                .unwrap_or_default()
                .trim(),
        };
        return (line.into(), Some(provider.description.clone().into()));
    }
    let line = match mode {
        mode if mode.is_storybook() => "Annotate your project’s components.",
        mode if mode.is_canvas() => "Sketches and diagrams on a board.",
        TitlebarMode::Source => "Edit and search project files.",
        TitlebarMode::Browser => "Open a local app or any website.",
        TitlebarMode::Kanban => "See what's ready, who's on what and what's blocked.",
        TitlebarMode::Automate => "Run repeatable project routines.",
        TitlebarMode::Terminal => "Shell commands beside your agents.",
        TitlebarMode::Manage => "Notes, plans and reference files.",
        TitlebarMode::Changes => "Review the diff, comment for the agent and commit.",
        TitlebarMode::BotFeed => "Every Hermes cron run, one channel per job.",
        TitlebarMode::Work => "Your tickets, issues and PRs.",
        TitlebarMode::SideChat => "Ask about a session without interrupting it.",
        TitlebarMode::Extension(id) => {
            let Some(view) = gpui_custom_view(id).filter(|view| !view.url.is_empty()) else {
                return ("".into(), None);
            };
            let url = view.url.as_str();
            let url = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .unwrap_or(url);
            let url = url
                .strip_prefix("www.")
                .unwrap_or(url)
                .trim_end_matches('/');
            let text = gpui::SharedString::from(format!("Opens {url}"));
            return (text.clone(), Some(text));
        }
        TitlebarMode::Agents => "Start an agent in this project.",
    };
    (line.into(), None)
}

/// The name of what a new pane can be: `Agents` is a chat there.
pub(crate) fn pane_choice_label(mode: TitlebarMode) -> gpui::SharedString {
    match mode {
        TitlebarMode::Agents => "Chat".into(),
        mode => mode.tab_label().into(),
    }
}

pub(crate) fn pane_choice_icon(mode: TitlebarMode) -> &'static str {
    match mode {
        TitlebarMode::Agents => "titlebar/message-circle.svg",
        mode => mode.tab_icon(),
    }
}

impl GhostexGpuiApp {
    /// CDXC:Workarea 2026-09-20 DECISION:
    /// User (screen 02, ruling 13): with the panel open and nothing selected, it shows a picker of
    /// every view this project can open — built-ins, then your views and extensions — with single-letter shortcuts while it has focus and a link to the Settings
    /// scope editor at the bottom. Only views the project's own scope hides are missing from it.
    pub(crate) fn render_view_picker(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let cards = self.view_picker_cards.clone();
        self.render_view_picker_inner(None, &cards, cx)
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn render_island_view_picker(
        &mut self,
        content: ghostex_islands_core::ContentId,
        cards: &Rc<ViewPickerCards>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        // What a project offers is asked for the strip's.
        self.in_view_scope(Some(&Default::default()), |app| {
            app.render_view_picker_inner(Some(content.0), cards, cx)
        })
    }

    fn render_view_picker_inner(
        &mut self,
        island_content: Option<u64>,
        cards: &Rc<ViewPickerCards>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut groups = self.view_picker_groups(island_content.is_some());
        // Dropped beside the list, a card goes back.
        if !cx.has_active_drag() {
            cards.dragged.set(None);
        }
        #[cfg(not(ghostex_web))]
        if let Some(dragged) = cards.dragged.get() {
            for (_, items) in &mut groups {
                super::view_card_drag::with_dragged_card(items, dragged);
            }
        }
        let subtitle = if island_content.is_some() {
            "Pick what to open in this pane."
        } else if groups.is_empty() {
            "Every view is turned off. Click Views to turn one on."
        } else {
            "Views belong to this project, so they stay put when you switch sessions."
        };
        let mut body = v_flex()
            .w_full()
            .flex_shrink_0()
            .min_h(cards.least_height.get())
            .max_w(px(VIEW_PICKER_CONTENT_WIDTH))
            .items_center()
            .on_prepaint({
                let cards = cards.clone();
                move |bounds, _, _| cards.height.set(bounds.size.height)
            })
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(titlebar_active_text_color())
                    .child("Open a view"),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .mb(px(14.0))
                    .text_size(px(12.5))
                    .text_color(titlebar_inactive_text_color())
                    .child(subtitle),
            );
        let keys = view_picker_keys(&groups);
        for (group, items) in groups {
            if let Some(label) = group.label() {
                body = body.child(
                    div()
                        .w_full()
                        .mt(px(12.0))
                        .mb(px(6.0))
                        .text_size(px(11.0))
                        .text_color(titlebar_disabled_text_color())
                        .child(label),
                );
            }
            for (at, pair) in items.chunks(2).enumerate() {
                let mut row = h_flex()
                    .w_full()
                    .mb(px(VIEW_PICKER_CARD_GAP))
                    .items_stretch()
                    .gap(px(VIEW_PICKER_CARD_GAP));
                for (column, item) in pair.iter().enumerate() {
                    let key = keys.iter().find(|(_, of)| of.mode == item.mode);
                    let key = key.map(|(key, _)| *key);
                    let place = at * 2 + column;
                    let card = self.render_view_picker_card(
                        *item,
                        (key, place),
                        island_content,
                        cards,
                        cx,
                    );
                    row = row.child(card);
                }
                if pair.len() == 1 {
                    // The odd card keeps its column instead of stretching across both. The spacer
                    // carries the card's own padding and border, or the card would be that much
                    // wider than its column and wrap its text differently from how it was measured.
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(14.0))
                            .border_1()
                            .border_color(gpui::transparent_black()),
                    );
                }
                body = body.child(row);
            }
        }
        let cards_id = match island_content {
            Some(id) => format!("ghostex-gpui-island-view-picker-cards-{id}"),
            None => "ghostex-gpui-view-picker-cards".to_string(),
        };
        let picker_id = match island_content {
            Some(id) => format!("ghostex-gpui-island-view-picker-{id}"),
            None => "ghostex-gpui-view-picker".to_string(),
        };
        // The cards scroll in their own region so the manage link stays pinned to the panel's
        // bottom edge instead of trailing the last card.
        let list = v_flex()
            .id(cards_id)
            .w_full()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .overflow_y_scroll()
            .track_scroll(&cards.scroll)
            .child(body);
        #[cfg(not(ghostex_web))]
        let list = self.view_card_list(list, island_content, cards, cx);
        v_flex()
            .id(picker_id)
            .size_full()
            .min_w_0()
            .min_h_0()
            .items_center()
            .p(px(24.0))
            .bg(pane_ground(project_editor_shell_background_color()))
            .font_family(crate::ui_fonts::UI_FONT)
            .text_color(titlebar_text_color())
            .when(island_content.is_none(), |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                        this.focus_view_picker(cx);
                    }),
                )
            })
            .child(list)
            .child(self.render_view_picker_manage_link(cx))
            .into_any_element()
    }

    /// What the picker of a pane in Ghostex Flow (`in_flow`) or of Classic's panel lists, by group.
    ///
    /// The groups are read by kind, not by position, so the label only ever opens the added views.
    fn view_picker_groups(
        &self,
        in_flow: bool,
    ) -> Vec<(ViewPickerGroup, Vec<TitlebarModeSwitcherItem>)> {
        let entries = match in_flow {
            #[cfg(not(ghostex_web))]
            true => self.pane_choices(),
            _ => self.view_picker_entries(),
        };
        let groups = [ViewPickerGroup::BuiltIn, ViewPickerGroup::Added];
        let groups = groups.into_iter().map(|group| {
            let items = entries.iter().copied();
            let items = items.filter(|item| ViewPickerGroup::of(item.mode) == group);
            (group, items.collect::<Vec<_>>())
        });
        groups.filter(|(_, items)| !items.is_empty()).collect()
    }

    /// The cards as they are drawn, row by row.
    #[cfg(not(ghostex_web))]
    pub(crate) fn view_picker_rows(&self, in_flow: bool) -> Vec<Vec<TitlebarModeSwitcherItem>> {
        let groups = self.view_picker_groups(in_flow);
        let rows = groups.iter().flat_map(|(_, items)| items.chunks(2));
        rows.map(<[_]>::to_vec).collect()
    }

    /// Every view the picker offers: the scoped list, minus `Agents`, which is the panel being
    /// closed rather than a view, and minus Claude, which is the sidebar's Claude button.
    ///
    /// CDXC:Extensions 2026-11-04 DECISION:
    /// User, of the picker's "YOUR VIEWS AND EXTENSIONS" section showing only "Claude / Opens claude.ai": "remove this, it's not needed". Claude is turned on and off from its button in the sidebar's bottom bar (native_sidebar/navigation.rs), so the picker no longer offers it, and its section heading goes with it when nothing else is in that group.
    pub(crate) fn view_picker_entries(&self) -> Vec<TitlebarModeSwitcherItem> {
        // Grok, like Claude, is its own sidebar button (claude_web/place.rs).
        self.titlebar_mode_switcher_items()
            .into_iter()
            .filter(|item| item.mode != TitlebarMode::Agents && !item.mode.is_web_place())
            .collect()
    }

    /// CDXC:Workarea 2026-12-28 DECISION:
    /// User: "i dont get why some are shown under more views and some aren't". More views held what was on without anyone having turned it on (Terminal and Issues, Canvas and Storybook where an install had them); with an x on every view it is gone, here, in New pane's menu and in the `+` menu of Classic's panel, and everything that is on is in one list. Supersedes More views in the 2026-12-27 decision on `titlebar_mode_hidden_by_default`.
    ///
    /// What a new pane of Ghostex Flow can be: a chat (`Agents`), a terminal and a web page, which
    /// are a new one each time, then Ghostex's other views, and last the views they added,
    /// each in the order the user dragged them to (view_card_drag.rs).
    ///
    /// CDXC:Islands 2026-12-27 DECISION:
    /// User, of the menu of New pane: "why is browser and stuff missing from this but shown in empty view?" An empty pane and that menu (islands/new_pane_menu.rs) both take this list, so they always offer the same: chat, terminal, Browser and all views. Supersedes the menu of 2026-12-26, which left Browser and Terminal to New session's menu.
    #[cfg(not(ghostex_web))]
    pub(crate) fn pane_choices(&self) -> Vec<TitlebarModeSwitcherItem> {
        let chat = TitlebarModeSwitcherItem {
            mode: TitlebarMode::Agents,
            is_available: true,
            disabled_reason: None,
        };
        let mut choices = self.view_picker_entries();
        choices.insert(0, chat);
        let order = ViewOrder::saved();
        choices.sort_by_cached_key(|choice| order.rank(&choice.mode.element_slug()));
        choices
    }

    fn render_view_picker_card(
        &self,
        item: TitlebarModeSwitcherItem,
        (key, place): (Option<char>, usize),
        island_content: Option<u64>,
        cards: &Rc<ViewPickerCards>,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let mode = item.mode;
        let available = item.is_available;
        let chosen = cards.chosen.get() == Some(mode);
        // CDXC:Extensions 2026-09-23 DECISION:
        // User: each extension card in the view picker shows the extension's own icon and manifest description, kept to one line; hovering the card shows the whole description.
        let extension = match mode {
            TitlebarMode::Extension(id) if mode.is_addon_view() => self
                .extensions_snapshot
                .installed
                .get(id.as_str())
                .filter(|extension| extension.enabled),
            _ => None,
        };
        let extension_description = extension
            .map(|extension| gpui::SharedString::from(extension.description.clone()))
            .filter(|description| !description.is_empty());
        let (description, full_description) = match extension_description {
            Some(description) => (description.clone(), Some(description)),
            None => view_picker_description(mode),
        };
        let icon = match extension {
            Some(extension) => img(extension.icon_image.clone())
                .size(px(15.0))
                .flex_shrink_0()
                .into_any_element(),
            None => titlebar_svg_icon(pane_choice_icon(mode), 15.0, titlebar_icon_color())
                .into_any_element(),
        };
        let dashed = mode.is_addon_view();
        let (_, _, hover) = view_picker_card_colors();
        // A card that can't open says why where its description was, at full strength: only its
        // icon, name and fill dim, so the reason stays readable over an artwork.
        let description = match item.disabled_reason {
            Some(reason) if !available => reason.into(),
            _ => description,
        };
        let dim = if available { 1.0 } else { 0.5 };
        let card_id = match island_content {
            Some(id) => format!(
                "ghostex-gpui-island-view-picker-card-{id}-{}",
                mode.element_slug()
            ),
            None => format!("ghostex-gpui-view-picker-card-{}", mode.element_slug()),
        };
        // The x that turns the view off shows in the place of the card's letter.
        #[cfg(not(ghostex_web))]
        let off = self.view_card_x(&card_id, mode, island_content.is_some(), cards, cx);
        #[cfg(ghostex_web)]
        let off: Option<AnyElement> = None;
        // Only a pane of Ghostex Flow has the bar it pins to.
        #[cfg(not(ghostex_web))]
        let pin = island_content.map(|_| self.view_card_pin(&card_id, mode, cards, cx));
        #[cfg(ghostex_web)]
        let pin: Option<AnyElement> = None;
        #[cfg(not(ghostex_web))]
        let image = extension.map(|extension| extension.icon_image.clone());
        #[cfg(ghostex_web)]
        let _ = place;
        let group = card_id.clone();
        let look = PickerCard {
            scale: 1.0,
            dashed,
            dim,
            corner: if pin.is_some() { 44.0 } else { 20.0 },
        };
        picker_card(card_id, icon, pane_choice_label(mode), description, look)
            .role(gpui::Role::Button)
            .aria_label(pane_choice_label(mode))
            .group(group.clone())
            .when(chosen, |this| {
                this.border_color(titlebar_inactive_text_color()).bg(hover)
            })
            .on_prepaint({
                let cards = cards.clone();
                move |bounds, window, _| {
                    if chosen && cards.reveal.take() {
                        let view = cards.scroll.bounds();
                        let mut offset = cards.scroll.offset();
                        offset.y += (view.top() - bounds.top()).max(px(0.0));
                        offset.y -= (bounds.bottom() - view.bottom()).max(px(0.0));
                        if offset != cards.scroll.offset() {
                            cards.scroll.set_offset(offset);
                            window.refresh();
                        }
                    }
                }
            })
            .when_some(full_description, |this, description| {
                this.tooltip(move |window, cx| titlebar_tooltip(description.clone(), window, cx))
            })
            .when(available, |this| {
                this.hover(move |this| this.bg(hover)).on_click(cx.listener(
                    move |this, _: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_view_card(island_content, mode, window, cx);
                    },
                ))
            })
            // It opens as it is let go, for a press can also begin a drag.
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            // Its key does nothing while the view can't open.
            .when_some(key.filter(|_| available), |this, key| {
                this.child(
                    div()
                        .when(off.is_some(), |letter| {
                            letter
                                .when(chosen, |letter| letter.opacity(0.0))
                                .group_hover(group, |letter| letter.opacity(0.0))
                        })
                        .absolute()
                        .top(px(12.0))
                        .right(px(12.0))
                        .text_size(px(11.0))
                        .font_family(ACCOUNT_INDICATOR_FONT_FAMILY)
                        .text_color(titlebar_disabled_text_color())
                        .child(crate::hotkey_label::key_cap_label(&key.to_string())),
                )
            })
            .children(pin)
            .children(off)
            .map(|card| {
                #[cfg(not(ghostex_web))]
                let card = {
                    let card = self.draggable_view_card(
                        card,
                        mode,
                        place,
                        island_content,
                        image,
                        cards,
                        cx,
                    );
                    let cards = cards.clone();
                    // Its red x stands down as the pointer leaves.
                    card.on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                        if !*hovered {
                            app.stand_view_card_down(&cards, cx);
                        }
                    }))
                };
                card
            })
    }

    /// Opens the view of a card: in the pane of Ghostex Flow the picker is in, else in the panel.
    pub(crate) fn open_view_card(
        &mut self,
        island_content: Option<u64>,
        mode: TitlebarMode,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match island_content {
            #[cfg(not(ghostex_web))]
            Some(id) => {
                let id = ghostex_islands_core::ContentId(id);
                self.island_view_pick_mode(id, mode, window, cx);
            }
            #[cfg(ghostex_web)]
            Some(_) => {}
            None => {
                self.open_view_tab(mode, window, cx);
            }
        }
    }

    /// The place where views are turned on again. The rail's ⋯ ends in Extensions the same way.
    fn render_view_picker_manage_link(&self, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("ghostex-gpui-view-picker-manage")
            .flex_shrink_0()
            .mt(px(14.0))
            .text_size(px(12.0))
            .text_color(titlebar_inactive_text_color())
            .cursor_default()
            .hover(|this| this.text_color(titlebar_active_text_color()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_gpui_settings_views(Some(window), cx);
                }),
            )
            .child(ghostex_i18n::tr("Views"))
    }

    /// CDXC:Hotkeys 2026-09-20 DECISION:
    /// User (screen 02): single-letter shortcuts open a view while the picker has focus. They are
    /// only live there, so they cannot collide with anything typed in a terminal, a chat or a page.
    pub(crate) fn open_view_from_view_picker_keystroke(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.view_picker_open()
            || self.shell_focus != ShellFocusTarget::ProjectEditorSurface(TitlebarMode::Agents)
        {
            return false;
        }
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return false;
        }
        #[cfg(not(ghostex_web))]
        if self.view_picker_key(None, &keystroke.key, window, cx) {
            return true;
        }
        match self.view_picker_mode_for_key(false, &keystroke.key) {
            Some(mode) => self.open_view_tab(mode, window, cx),
            None => false,
        }
    }

    /// The view that can be opened with `key` in a picker.
    pub(crate) fn view_picker_mode_for_key(
        &self,
        in_flow: bool,
        key: &str,
    ) -> Option<TitlebarMode> {
        let mut letters = key.chars();
        let key = letters.next().filter(|_| letters.next().is_none())?;
        let key = key.to_ascii_uppercase();
        let keys = view_picker_keys(&self.view_picker_groups(in_flow));
        let mut keys = keys.into_iter();
        let (_, item) = keys.find(|(of, item)| *of == key && item.is_available)?;
        Some(item.mode)
    }
}

/// The key of each card that has one: a letter for Ghostex's own views, and 1 to 9 for the first
/// nine the user added, as they are drawn. One that can't open keeps its number.
fn view_picker_keys(
    groups: &[(ViewPickerGroup, Vec<TitlebarModeSwitcherItem>)],
) -> Vec<(char, TitlebarModeSwitcherItem)> {
    let mut keys = Vec::new();
    for (group, items) in groups {
        match group {
            ViewPickerGroup::BuiltIn => keys.extend(
                items
                    .iter()
                    .filter_map(|item| Some((view_picker_letter(item.mode)?, *item))),
            ),
            ViewPickerGroup::Added => keys.extend(('1'..='9').zip(items.iter().copied())),
        }
    }
    keys
}

/// How a card of [`picker_card`] is drawn.
pub(crate) struct PickerCard {
    /// 1 is the picker's own size.
    pub(crate) scale: f32,
    pub(crate) dashed: bool,
    /// How strong its icon, name and fill are.
    pub(crate) dim: f32,
    /// The room its name leaves at the top right.
    pub(crate) corner: f32,
}

/// The card of the picker, and of a project with nothing open in Ghostex Flow
/// (islands/empty_project.rs): an icon and a name, and a line under them unless `line` is empty.
/// What a click, a drag or the pointer over it does is its owner's.
pub(crate) fn picker_card(
    id: impl Into<gpui::ElementId>,
    icon: AnyElement,
    name: gpui::SharedString,
    line: gpui::SharedString,
    PickerCard {
        scale,
        dashed,
        dim,
        corner,
    }: PickerCard,
) -> gpui::Stateful<gpui::Div> {
    let (fill, border, _) = view_picker_card_colors();
    let one_line = || {
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
    };
    div()
        .id(id)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(3.0 * scale))
        .px(px(14.0 * scale))
        .py(px(12.0 * scale))
        .rounded(px(12.0 * scale))
        .border_1()
        .when(dashed, |this| this.border_dashed())
        .border_color(border)
        .bg(fill.opacity(dim))
        .cursor_default()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .pr(px(corner * scale))
                .gap(px(8.0 * scale))
                .opacity(dim)
                .child(icon)
                .child(
                    one_line()
                        .flex_1()
                        .text_size(px(13.0 * scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(titlebar_active_text_color())
                        .child(name),
                ),
        )
        .when(!line.is_empty(), |this| {
            this.child(
                one_line()
                    .text_size(px(12.0 * scale))
                    .line_height(px(16.0 * scale))
                    .text_color(titlebar_inactive_text_color())
                    .child(line),
            )
        })
}

/// A picker card's fill, border and hover fill.
///
/// CDXC:Theming 2026-09-23 DECISION:
/// User: "make this also glassy matching the main area glass bg look and same for the cards". Under window glass the picker paints no page fill of its own, so the work area's frosted glass shows through, and its cards are the same flat ink wash as the frosted view cards (sleeping and setup cards) with a faint ink border and a stronger wash on hover. The opaque window keeps its solid menu-toned cards.
pub(crate) fn view_picker_card_colors() -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    if !window_glass_active() {
        return (
            titlebar_popup_menu_background(),
            workspace_pane_border_color().into(),
            titlebar_active_segment_color().into(),
        );
    }
    let ink = gpui::Hsla::from(chrome_ink());
    let light = chrome_uses_light_appearance();
    // Over an ASCII or Dither artwork the same washes lie on the work area's solid colour, so none
    // of its dots show inside a card (CDXC:Theming 2026-12-28 DECISION on `pane_ground`).
    let dotted = art_reading_wash().is_some();
    let on_ground = |wash: gpui::Hsla| match dotted {
        true => workspace_background_color().opacity(1.0).blend(wash),
        false => wash,
    };
    (
        on_ground(ink.opacity(if light { 0.04 } else { 0.06 })),
        ink.opacity(0.08),
        on_ground(ink.opacity(if light { 0.07 } else { 0.10 })),
    )
}

/// The letter a view of Ghostex's own answers to in the picker. The views the user added have
/// their numbers instead (`view_picker_keys`).
///
/// CDXC:Hotkeys 2026-12-31 DECISION:
/// User: "pls add hotkeys to press to launch these views when the empty view is focused"; the views that are not built in "need to be with numbers", 1 to 9 in their order. The letters are the first of the name where that is free: Changes has G (git) and Beads K, as C is Chat and B Browser. They replace C for VS Code, D for Files, U for Automate, W for Issues and V for Canvas.
fn view_picker_letter(mode: TitlebarMode) -> Option<char> {
    match mode {
        mode if mode.is_storybook() => Some('S'),
        mode if mode.is_canvas() => Some('D'),
        TitlebarMode::Agents => Some('C'),
        TitlebarMode::Terminal => Some('T'),
        TitlebarMode::Browser => Some('B'),
        TitlebarMode::Source => Some('V'),
        TitlebarMode::Manage => Some('F'),
        TitlebarMode::Changes => Some('G'),
        TitlebarMode::Kanban => Some('K'),
        TitlebarMode::Automate => Some('A'),
        TitlebarMode::Work => Some('I'),
        TitlebarMode::BotFeed => Some('H'),
        TitlebarMode::SideChat | TitlebarMode::Extension(_) => None,
    }
}
