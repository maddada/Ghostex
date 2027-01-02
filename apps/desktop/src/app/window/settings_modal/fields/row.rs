//! `SettingsSection`, `SettingRow`, `SettingsListItem` and the row's label actions (the modified
//! asterisk, the advanced arrow, the info tooltip) from fields.tsx, with the grouped-list geometry
//! of `.settings-list-*` in packages/core-ui/styles.css (deleted 2026-11-06).
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::super::store::SettingsValues;
use super::controls::RowControl;
use super::steady::{
    Off, RoomSide, locked_cover, room_for, skeleton, unseen, waiting_bar, waiting_name,
    waiting_words,
};
use super::{SettingsPage, icon};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// `.settings-list-row { min-height: 3.25rem; padding: 0.625rem 1.25rem; gap: 1.5rem }`.
pub(crate) const ROW_MIN_HEIGHT: f32 = 52.0;
pub(crate) const ROW_PADDING_X: f32 = 20.0;
pub(crate) const ROW_PADDING_Y: f32 = 10.0;
pub(crate) const ROW_GAP: f32 = 24.0;
/// The least gap between a [`setting_row`]'s label and a control so wide that they meet.
const CONTROL_GAP: f32 = 8.0;
/// The least room the label of a [`setting_row`] keeps beside its control (a short label only what
/// it needs); with less, the control takes a line of its own.
const LABEL_ROOM: f32 = 120.0;
/// [`LABEL_ROOM`] for this label. It never breaks inside a word ("Testbenachrichtigungen"): 24px are
/// the info icon and its gap.
fn label_room(label: &str) -> f32 {
    let room = |letters: usize| letters as f32 * 8.0 + 24.0;
    let longest = label.split_whitespace().map(|word| word.chars().count());
    LABEL_ROOM
        .max(room(longest.max().unwrap_or_default()))
        .min(room(label.chars().count()))
}

/// The same for the text of a [`settings_list_item`], whose detail stays on one line, and of a
/// section's heading.
const LIST_ITEM_TEXT_ROOM: f32 = 150.0;
/// `--settings-control-height`.
pub(crate) const CONTROL_HEIGHT: f32 = 32.0;
/// `--settings-select-width`.
pub(crate) const SELECT_WIDTH: f32 = 192.0;
/// `.settings-control-lane` and `.settings-slider-number`: `width: 17rem`.
pub(crate) const CONTROL_LANE_WIDTH: f32 = 272.0;
/// The same in the narrow Themes pop-up, so a slider keeps the line of its label
/// (`SettingsPalette::narrow`), and a row's side padding and least height there.
const NARROW_LANE_WIDTH: f32 = 190.0;
const NARROW_ROW_PADDING_X: f32 = 14.0;
const NARROW_ROW_MIN_HEIGHT: f32 = 44.0;
/// `TooltipProvider delayDuration={300}`.
pub(crate) const TOOLTIP_DELAY: Duration = Duration::from_millis(300);
/// `MODIFIED_SETTING_TOOLTIP`.
pub(crate) const MODIFIED_SETTING_TOOLTIP: &str = "Modified Setting.\n \nClick to Reset to Default";

/// A click handler on a page.
pub(crate) type PageAction<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;

/// What a `SettingRow` shows around its control.
#[derive(Clone, Default)]
pub(crate) struct RowSpec {
    pub(crate) label: SharedString,
    /// See [`RowSpec::named`].
    named: bool,
    pub(crate) description: Option<SharedString>,
    pub(crate) subtitle: Option<SharedString>,
    pub(crate) experimental: bool,
    pub(crate) disabled_reason: Option<SharedString>,
    /// CDXC:Settings 2026-09-12 DECISION:
    /// User: settings that cascade from a setting above them start their name with four spaces and the ↳ glyph.
    /// A setting that only applies while the one above is on: `    ↳ ` before the label.
    pub(crate) dependent: bool,
    /// The control takes its own full-width line under the label.
    pub(crate) wide: bool,
    pub(crate) badge: Option<SharedString>,
    /// Set by [`setting_row`]: the row isn't changed where the page's title says.
    pub(crate) elsewhere: Option<super::super::computer_title::Elsewhere>,
    /// Muted text after the label (`labelAddon`: the Theme colour row's colour name).
    pub(crate) readout: Option<SharedString>,
    /// The setting differs from its default: the asterisk shows and resets it.
    pub(crate) modified: bool,
    /// Side padding when the row sits directly in a list whose neighbours use a narrower inset
    /// than `ROW_PADDING_X` (the Accounts list: its rows and expanded panel use 16px).
    pub(crate) inset_x: Option<f32>,
    /// An icon tile in front of the label (the Theme page's rows; CDXC:Theming 2026-10-16 in
    /// tabs/theme/mod.rs). No other page sets it.
    pub(crate) icon: Option<&'static str>,
    /// The modified asterisk sits right after the label instead of hanging in the gutter to its
    /// left, where an icon tile would crowd it (the Theme page's rows and their sub-rows).
    pub(crate) marker_after_label: bool,
    /// A short muted line under the label about the setting's state on this computer: a switched-off
    /// Quick tasks model (CDXC:SessionTitles 2026-12-08 in tabs/agents/config.rs), what Use
    /// VS Code settings linked (CDXC:CodeEditor 2026-12-08 in tabs/general/chat_tools.rs). Unlike
    /// `subtitle`, it shows on the row, not in the tooltip.
    pub(crate) hint: Option<SharedString>,
    /// `hint` is only the likely one.
    hint_coming: bool,
    /// When true, the info circle icon stays subtly visible without requiring a row hover first.
    pub(crate) always_show_info: bool,
    /// A problem with the setting on this computer: a yellow info circle just left of the control,
    /// with this text behind it (Use VS Code settings when VS Code isn't found, CDXC:CodeEditor
    /// 2026-12-08 in tabs/general/chat_tools.rs). Show each thing once: a row with an issue doesn't
    /// repeat it as its `hint`.
    pub(crate) issue: Option<SharedString>,
    /// A click on the issue's yellow i: reopens the warning card it was dismissed from
    /// (fields/row_card.rs).
    pub(crate) issue_press: Option<BoundPress>,
    /// What of the row an answer still brings.
    coming: Option<Coming>,
    /// See [`RowSpec::in_parts`].
    in_parts: bool,
    /// Whether its control is off ([`RowSpec::held`]).
    held: Off,
    /// See [`RowSpec::opens`].
    opens: Option<BoundPress>,
    /// See [`RowSpec::notes`].
    notes: Vec<SharedString>,
    /// See [`RowSpec::here`].
    here: Option<Here>,
    /// See [`RowSpec::quiet`].
    quiet: bool,
}

/// What a row of one coordinator's Control panel says about the same row in Settings.
#[derive(Clone)]
pub(crate) enum Here {
    /// Settings doesn't have it.
    Only,
    /// It differs; the press goes back to what Settings says, which stands beside it when it fits
    /// in a few words.
    Changed(BoundPress, Option<SharedString>),
}

/// What a row waits for ([`RowSpec::coming`], [`RowSpec::coming_row`], [`RowSpec::coming_name`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Coming {
    Control,
    /// Its name too; the number is the row's place in its list.
    Row(usize),
    /// Its name; the control has skeletons of its own where it needs them.
    Name(usize),
}

thread_local! {
    static ROWS_ARE_COMING: Cell<bool> = const { Cell::new(false) };
}

/// Every row that `draw` makes is still to come ([`RowSpec::coming`]), and what its readout says as
/// well. So the functions that draw a part of a page also draw its skeleton, from a likely answer:
/// each row is exactly as high as it will be. A row whose name only the answer brings asks
/// [`rows_are_coming`] and is a [`RowSpec::coming_row`] then; one that is partly known is drawn
/// [`RowSpec::in_parts`].
pub(crate) fn coming_rows<R>(draw: impl FnOnce() -> R) -> R {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            ROWS_ARE_COMING.set(self.0);
        }
    }
    let _before = Before(ROWS_ARE_COMING.replace(true));
    draw()
}

/// Whether [`coming_rows`] draws now, from an answer that is only the likely one.
pub(crate) fn rows_are_coming() -> bool {
    ROWS_ARE_COMING.get()
}

/// `part` of a row that is drawn [`RowSpec::in_parts`]: its skeleton while [`rows_are_coming`].
pub(crate) fn row_part(p: &SettingsPalette, part: impl IntoElement) -> AnyElement {
    if rows_are_coming() {
        skeleton(p, part).into_any_element()
    } else {
        part.into_any_element()
    }
}

impl RowSpec {
    pub(crate) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// A row that carries a name (a computer, a project, a connector): it stays as it is in every
    /// language, also when it is one of Ghostex's own words ("Work"). Words of ours beside the name
    /// come translated.
    pub(crate) fn named(name: impl Into<SharedString>) -> Self {
        Self {
            label: name.into(),
            named: true,
            ..Self::default()
        }
    }

    /// The label as the row shows it in `language`.
    fn label_in(&self, language: ghostex_i18n::Language) -> SharedString {
        let words = match self.named || language == ghostex_i18n::Language::English {
            true => None,
            false => ghostex_i18n::lookup(language, &self.label),
        };
        words.map_or_else(|| self.label.clone(), SharedString::new_static)
    }

    pub(crate) fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub(crate) fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub(crate) fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The hint is still to come: `likely` gives its skeleton the size and is never drawn.
    pub(crate) fn hint_coming(mut self, likely: impl Into<SharedString>) -> Self {
        self.hint_coming = true;
        self.hint(likely)
    }

    pub(crate) fn issue(mut self, issue: impl Into<SharedString>) -> Self {
        self.issue = Some(issue.into());
        self
    }

    /// The yellow i of a warning card that was dismissed into it: `issue` behind it, and a click
    /// that brings the card back (fields/row_card.rs `RowCardSlot`).
    pub(crate) fn issue_opens(mut self, issue: impl Into<SharedString>, press: BoundPress) -> Self {
        self.issue = Some(issue.into());
        self.issue_press = Some(press);
        self
    }

    /// The `↳` label of a row that shows only while the row it sits under is on or set that way.
    ///
    /// CDXC:Settings 2026-12-10 DECISION:
    /// User (Q1147, the cascade-arrows page): "make the slider which cascades based on the one above it show an arrow like we do for other places we have cascading settings", then picked groups A to E: the Sidebar page's Project and Unified rows, Chat box matches transcript width and Ignored ports, Terminal width and WSL distribution, Transparency's rows and the per-area zooms, and the Accounts, Voice Agent and Dictation follow-on rows. A row whose parent sits on another page or is a page-wide switch keeps no arrow, and a row drawn in the Power User Flags fold away from its parent drops it. The Chat Status Line text size has none (Q1148), and Open files show as lost a stray one (Q1149).
    pub(crate) fn dependent(mut self) -> Self {
        self.dependent = true;
        self
    }

    /// While `coming`, the control given to the row is only its likely one: a skeleton of its size
    /// stands in its place (fields/steady.rs), nothing can be pressed, and the info icon keeps its
    /// room, because its text may tell what is chosen.
    pub(crate) fn coming(mut self, coming: bool) -> Self {
        self.coming = coming.then_some(Coming::Control);
        self
    }

    /// The row at `index` of a list that an answer brings: its name is still to come as well.
    pub(crate) fn coming_row(index: usize) -> Self {
        Self {
            coming: Some(Coming::Row(index)),
            ..Self::default()
        }
    }

    /// [`Self::coming_row`] for a row whose control draws its own skeletons: a wide one of several
    /// parts.
    pub(crate) fn coming_name(index: usize) -> Self {
        Self {
            coming: Some(Coming::Name(index)),
            ..Self::default()
        }
    }

    /// Also while [`rows_are_coming`] the row stands as it is, for one that is partly known: its
    /// control makes a [`row_part`] of what an answer brings.
    pub(crate) fn in_parts(mut self) -> Self {
        self.in_parts = true;
        self
    }

    /// The control shows what an earlier visit knew and waits for this visit's own answer: nothing
    /// on the row changes the setting. The page refuses the change too, for one made with the keys.
    pub(crate) fn held(mut self, held: Off) -> Self {
        self.held = held;
        self
    }

    /// The label is a button that opens the row's own dialog; a pencil shows beside it.
    pub(crate) fn opens(mut self, press: BoundPress) -> Self {
        self.opens = Some(press);
        self
    }

    /// Short muted lines under the label about how the row is set, in the user's language.
    pub(crate) fn notes(mut self, notes: Vec<SharedString>) -> Self {
        self.notes = notes;
        self
    }

    /// The line of a Control panel row that isn't as in Settings.
    pub(crate) fn here(mut self, here: Option<Here>) -> Self {
        self.here = here;
        self
    }

    /// Greyed: it is there, but not used.
    pub(crate) fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    pub(crate) fn readout(mut self, readout: impl Into<SharedString>) -> Self {
        self.readout = Some(readout.into());
        self
    }

    pub(crate) fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// `wide` when `stacked`: a row that puts its control under the label only when the page is
    /// too narrow for both side by side.
    pub(crate) fn stacked(self, stacked: bool) -> Self {
        if stacked { self.wide() } else { self }
    }

    pub(crate) fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self.marker_after_label = true;
        self
    }

    pub(crate) fn marker_after_label(mut self) -> Self {
        self.marker_after_label = true;
        self
    }

    pub(crate) fn inset_x(mut self, inset: f32) -> Self {
        self.inset_x = Some(inset);
        self
    }

    pub(crate) fn experimental(mut self) -> Self {
        self.experimental = true;
        self
    }

    pub(crate) fn always_show_info(mut self) -> Self {
        self.always_show_info = true;
        self
    }

    pub(crate) fn disabled_reason(mut self, reason: Option<SharedString>) -> Self {
        self.disabled_reason = reason;
        self
    }

    pub(crate) fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    /// `getSettingModificationProps(key)`: the modified asterisk and the "Not recommended" label
    /// of a setting. (The advanced arrow marker is gone: CDXC:Settings 2026-10-29 in search.rs.)
    pub(crate) fn keyed(mut self, values: &SettingsValues, key: &str) -> Self {
        let catalog = super::super::catalog::settings_catalog();
        if catalog.is_not_recommended(key) {
            self.badge = Some("Not recommended".into());
        }
        let modified = values.is_modified(key);
        self.modified(modified)
    }

    /// `[description, subtitle].filter(Boolean).join('\n\n')`.
    fn tooltip_text(&self) -> Option<SharedString> {
        let parts: Vec<&str> = [self.description.as_ref(), self.subtitle.as_ref()]
            .into_iter()
            .flatten()
            .map(|text| ghostex_i18n::tr(text.as_ref()))
            .filter(|text| !text.is_empty())
            .collect();
        (!parts.is_empty()).then(|| {
            SharedString::from(crate::hotkey_label::text_with_key_icons(
                &parts.join("\n\n"),
            ))
        })
    }
}

/// The reset handler of a keyed row: back to `DEFAULT_ghostex_SETTINGS[key]`.
pub(crate) fn reset_key<V: SettingsPage>(key: &'static str) -> PageAction<V> {
    Rc::new(move |page: &mut V, _window, cx| {
        let store = page.settings_store().clone();
        store.update(cx, |store, cx| store.reset_setting(key, cx));
    })
}

pub(crate) fn settings_icon(path: &'static str, size: f32, color: gpui::Rgba) -> gpui::Svg {
    modal_icon(path, size, color)
}

/// The most lines a setting's explanation runs in its tooltip: it is written help shown nowhere
/// else, and the longest take twelve.
const HELP_MAX_LINES: usize = 16;

/// Settings' tooltip: the app's plain tooltip bubble (`titlebar_tooltip`, CDXC:Tooltips 2026-10-29
/// DECISION in helpers/titlebar/tooltips_and_popup_geometry.rs), replacing the near-black React
/// `TooltipContent` port. `center` centres its text, `max_width` caps its width, and the
/// placement's offset (`sideOffset`) is the bubble's margin toward its trigger.
fn settings_tooltip_bubble(
    text: SharedString,
    placement: Option<(ManagedTooltipPlacement, f32)>,
    max_width: Option<f32>,
    center: bool,
    window: &mut Window,
    cx: &mut gpui::App,
) -> gpui::AnyView {
    crate::app::screenshot_mode::tooltip(text)
        .max_lines(HELP_MAX_LINES)
        .when_some(max_width, |this, width| this.max_w(px(width)))
        .when(center, |this| this.text_center())
        .when_some(placement, |this, (placement, offset)| match placement {
            ManagedTooltipPlacement::Right | ManagedTooltipPlacement::Left => this.mx(px(offset)),
            _ => this.my(px(offset)),
        })
        .build(window, cx)
}

/// A Settings tooltip (the React `Tooltip` / `AppTooltip` surface) for `.tooltip(..)`.
pub(crate) fn tooltip_text(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text: SharedString = tr_text(text);
    move |window, cx| settings_tooltip_bubble(text.clone(), None, None, false, window, cx)
}

/// The widest a wrapped description tooltip gets, and the room it leaves at the window's edge.
const WRAPPED_TOOLTIP_MAX_WIDTH: f32 = 320.0;
const WRAPPED_TOOLTIP_WINDOW_MARGIN: f32 = 24.0;
/// How far below the pointer a wrapped tooltip starts, past the pointer's arrow (the same drop as
/// `list_row_tooltip`).
const WRAPPED_TOOLTIP_DROP: f32 = 20.0;

/// The Settings tooltip for text cut off with an ellipsis (a card's description): the full text
/// wrapped at a readable width, never wider than the window, dropped below the pointer.
///
/// CDXC:Tooltips 2026-10-10 DECISION:
/// User, of a truncated extension card description: "i can't read the rest of the text here, make hovering over it show tooltip that wraps at sensible spot (not too wide!) with full text". A description cut off by an ellipsis shows its full text on hover, wrapped at about 320px.
pub(crate) fn wrapped_tooltip_text(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text: SharedString = tr_text(text);
    move |window, cx| {
        let room = f32::from(window.viewport_size().width) - WRAPPED_TOOLTIP_WINDOW_MARGIN;
        settings_tooltip_bubble(
            text.clone(),
            Some((ManagedTooltipPlacement::Below, WRAPPED_TOOLTIP_DROP)),
            Some(WRAPPED_TOOLTIP_MAX_WIDTH.min(room.max(0.0))),
            false,
            window,
            cx,
        )
    }
}

/// A Settings tooltip placed like its React `TooltipContent` (`side`, `sideOffset`), after the
/// provider's 300ms delay. `stays_on_press` for a trigger whose press does nothing (an info icon).
///
/// CDXC:Tooltips 2026-12-12 DECISION:
/// User, of the Coordinator line's (i) in the chat box: "make clicking on this do nothing (right now it hides the tooltip if it's shown). do this for all similar tooltips please. I dont want clicking on them to hide the tooltip". Every info icon whose press does nothing keeps its tooltip open when clicked: GPUI tooltips take `.tooltip_stays_on_press()` (zed fork, gpui div.rs) and managed ones `managed_tooltip_staying_on_press` (gpui-component fork, tooltip.rs). Triggers whose press does something (open, expand, reset) still hide their tooltip on press.
/// SEE-ALSO: `rg tooltip_stays_on_press` / `rg managed_tooltip_staying_on_press` in apps/desktop/src lists every such icon.
fn placed_tooltip(
    element: Stateful<Div>,
    text: SharedString,
    placement: ManagedTooltipPlacement,
    offset: f32,
    max_width: Option<f32>,
    center: bool,
    stays_on_press: bool,
) -> Stateful<Div> {
    let build = move |window: &mut Window, cx: &mut gpui::App| {
        settings_tooltip_bubble(
            text.clone(),
            Some((placement, offset)),
            max_width,
            center,
            window,
            cx,
        )
    };
    if stays_on_press {
        element.managed_tooltip_staying_on_press(placement, Some(TOOLTIP_DELAY), None, build)
    } else {
        element.managed_discrete_tooltip_with_placement(placement, TOOLTIP_DELAY, build)
    }
}

/// `ModifiedSettingResetButton`: a 14px asterisk hung 3px left of the label.
fn modified_reset_button(
    p: &SettingsPalette,
    id: ElementId,
    after_label: bool,
    on_reset: BoundPress,
) -> AnyElement {
    let color = p.modified_marker();
    let hover = p.foreground;
    // `right: calc(100% + 0.1875rem)`: 14px wide, 3px left of the label line.
    let button = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(tr_text("Reset to default"))
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .text_color(hsla(color))
        .hover(move |this| this.text_color(hsla(hover)))
        .on_bound_press(stopping_press(on_reset))
        .child(settings_icon(icon::ASTERISK, 10.0, color));
    // `<TooltipContent className='whitespace-pre-line text-center' sideOffset={6}>` (below).
    let button = placed_tooltip(
        button,
        tr_text(MODIFIED_SETTING_TOOLTIP),
        ManagedTooltipPlacement::Below,
        6.0,
        None,
        true,
        false,
    );
    if after_label {
        return div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(button)
            .into_any_element();
    }
    div()
        .absolute()
        .left(px(-17.0))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(button)
        .into_any_element()
}

/// `.settings-row-info-button`: 18px, revealed with the row.
fn label_action_button(
    p: &SettingsPalette,
    id: ElementId,
    group: SharedString,
    icon_path: &'static str,
    color: gpui::Rgba,
    tooltip: SharedString,
    always_visible: bool,
) -> AnyElement {
    let _ = p;
    let button = div()
        .id(id)
        .flex_shrink_0()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .opacity(if always_visible { 0.75 } else { 0.0 })
        .group_hover(group, |this| this.opacity(1.0))
        .child(settings_icon(icon_path, 15.0, color));
    // `SettingDescriptionTooltip`: `side='right' sideOffset={8}`, at most 350px wide.
    let tip = placed_tooltip(
        button,
        tooltip,
        ManagedTooltipPlacement::Right,
        8.0,
        Some(350.0),
        false,
        true,
    );
    if always_visible {
        click_shield(tip)
    } else {
        tip.into_any_element()
    }
}

/// `SettingDescriptionTooltip` for a row built outside `setting_row` (a management list item):
/// the info icon that appears while the row's `group` is hovered, with `tooltip` behind it.
pub(crate) fn description_info_button(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    group: SharedString,
    tooltip: impl Into<SharedString>,
) -> AnyElement {
    label_action_button(
        p,
        id.into(),
        group,
        icon::INFO_CIRCLE,
        p.muted,
        tr_text(tooltip),
        false,
    )
}

/// The widest [`info_button`]'s text gets.
const INFO_WIDTH: f32 = 380.0;

/// An info icon that always shows, for something the reader is meant to find: `lines` open one below
/// the other while the pointer is on it, or while Tab has brought the focus to it. They open below
/// it: beside it, a narrow window pushes them over the name they explain.
pub(crate) fn info_button(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    lines: Vec<SharedString>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let id = id.into();
    let lines: Vec<SharedString> = lines.into_iter().map(tr_text).collect();
    let focus = window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone();
    let shown = focus.is_focused(window) && window.last_input_was_keyboard();
    let ring = ui_focus_ring_inset(p.ring);
    let button = div()
        .id(id)
        .track_focus(&focus)
        .role(gpui::Role::Button)
        .aria_label(label)
        .aria_description(lines.join(" "))
        .flex_shrink_0()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .opacity(0.75)
        .hover(|this| this.opacity(1.0))
        .focus_visible(move |this| this.opacity(1.0).shadow(ring))
        .child(settings_icon(icon::INFO_CIRCLE, 15.0, p.muted));
    let bubble = move |window: &mut Window, cx: &mut gpui::App| {
        let lines = lines.clone();
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            v_flex().gap(px(6.0)).children(lines.iter().cloned())
        })
        .max_w(px(INFO_WIDTH))
        .my(px(6.0))
        .build(window, cx)
    };
    let tip = shown.then(|| bubble(window, cx));
    // Its press does nothing: see `placed_tooltip`'s decision.
    let button = button.managed_tooltip_staying_on_press(
        ManagedTooltipPlacement::Below,
        Some(TOOLTIP_DELAY),
        None,
        bubble,
    );
    div()
        .flex_shrink_0()
        .flex()
        .child(button)
        .children(tip.map(|tip| {
            gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::TopCenter)
                    .offset(gpui::point(px(-9.0), px(18.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(tip),
            )
            .with_priority(2)
        }))
        .into_any_element()
}

/// CDXC:Settings 2026-09-09 DECISION:
/// User: rows show no subtitle text. The description (and any subtitle) lives only in the tooltip behind the hover-revealed info icon next to the label.
/// The small outlined label beside a title ("Beta", "Not recommended"): a Settings row's badge,
/// also drawn beside a page's title and its search result.
pub(crate) fn title_badge(badge: impl Into<SharedString>, p: &SettingsPalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .text_size(px(11.0))
        .line_height(px(14.0))
        .text_color(hsla(p.muted))
        .child(tr_text(badge.into()))
}

/// `SettingRow`: the label line on the left (asterisk, `↳` prefix, label, badge and info icon) and the control on the right, or under the label for a wide row.
///
/// CDXC:Release 2026-10-22 WHY: the body lives in the non-generic `setting_row_bound`; generic over the page it was copied into the release binary once per page and id type (14 copies, about 0.15 MB).
pub(crate) fn setting_row<V: SettingsPage>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    on_reset: Option<PageAction<V>>,
    control: impl Into<RowControl>,
    cx: &mut Context<V>,
) -> AnyElement {
    setting_row_with_aside(p, id, spec, on_reset, None, control, cx)
}

/// [`setting_row`] for a wide row that also has a control at the right end of its label line (the
/// button that adds to the list below).
pub(crate) fn setting_row_with_aside<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    on_reset: Option<PageAction<V>>,
    aside: Option<AnyElement>,
    control: impl Into<RowControl>,
    cx: &mut Context<V>,
) -> AnyElement {
    let on_reset = on_reset
        .filter(|_| spec.modified)
        .map(|on_reset| bind_press_rc(cx, on_reset));
    let control = control.into();
    let id = id.into();
    let from_primary = super::primary_line::followed_marker(&id, cx);
    let mut spec = spec;
    if from_primary.is_none() {
        spec.elsewhere = super::super::computer_title::row_elsewhere(&id, cx);
    }
    setting_row_bound(
        p,
        id,
        spec,
        on_reset,
        aside,
        control.element,
        control.toggle,
        from_primary,
    )
}

/// For a private editor with no global setting, reset action or command binding.
pub(crate) fn editor_row(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    control: AnyElement,
) -> AnyElement {
    setting_row_bound(p, id.into(), spec, None, None, control, None, None)
}

/// For a private editor switch row that toggles from a click anywhere on the row.
pub(crate) fn editor_switch_row(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    control: impl Into<RowControl>,
) -> AnyElement {
    let control = control.into();
    setting_row_bound(
        p,
        id.into(),
        spec,
        None,
        None,
        control.element,
        control.toggle,
        None,
    )
}

/// A small icon beside a row's label that explains itself in its tooltip.
fn label_marker(
    p: &SettingsPalette,
    id: String,
    icon: &'static str,
    tooltip: SharedString,
) -> AnyElement {
    placed_tooltip(
        div()
            .id(ElementId::Name(id.into()))
            .flex_shrink_0()
            .ml(px(2.0))
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .child(settings_icon(icon, 13.0, p.muted)),
        tr_text(tooltip),
        ManagedTooltipPlacement::Below,
        6.0,
        None,
        false,
        true,
    )
    .into_any_element()
}

/// A slider row's control lane: [`CONTROL_LANE_WIDTH`], less in the narrow Themes pop-up.
pub(crate) fn control_lane_width(p: &SettingsPalette) -> f32 {
    if p.narrow {
        NARROW_LANE_WIDTH
    } else {
        CONTROL_LANE_WIDTH
    }
}

/// A label that opens its row's dialog ([`RowSpec::opens`]).
fn opening_label(
    p: &SettingsPalette,
    id: &SharedString,
    group: &SharedString,
    label: String,
    name: Div,
    press: BoundPress,
) -> Div {
    let ring = ui_focus_ring_inset(p.ring);
    div().min_w_0().child(
        h_flex()
            .id(ElementId::Name(format!("{id}-open").into()))
            .role(gpui::Role::Button)
            .aria_label(label)
            .tab_index(0)
            .min_w_0()
            .items_center()
            .gap(px(6.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .cursor_pointer()
            .focus_visible(move |this| this.shadow(ring))
            .on_bound_press(press)
            .child(name)
            .child(
                div()
                    .flex_shrink_0()
                    .opacity(0.6)
                    .group_hover(group.clone(), |this| this.opacity(1.0))
                    .child(settings_icon(icon::PENCIL, 13.0, p.muted)),
            ),
    )
}

/// "Changed here" with its way back, or "Only in this coordinator" ([`RowSpec::here`]).
pub(crate) fn here_line(p: &SettingsPalette, id: &SharedString, here: Here) -> Div {
    let words = match here {
        Here::Only => "Only in this coordinator",
        Here::Changed(..) => "Changed here",
    };
    let (muted, text) = (p.muted, p.foreground);
    let (back, settings) = match here {
        Here::Only => (None, None),
        Here::Changed(press, settings) => (Some(press), settings),
    };
    let settings = settings.map(|value| {
        div()
            .text_color(hsla(muted))
            .child(SharedString::from(ghostex_i18n::tr_args(
                "Settings: {value}",
                &[("value", &value)],
            )))
    });
    let back = back.map(|press| {
        h_flex()
            .id(ElementId::Name(format!("{id}-use-settings").into()))
            .role(gpui::Role::Button)
            .aria_label(tr_text("Use Settings"))
            .tab_index(0)
            .items_center()
            .gap(px(4.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .cursor_pointer()
            .text_color(hsla(muted))
            .hover(move |this| this.text_color(hsla(text)))
            .focus_visible(move |this| this.text_color(hsla(text)))
            .on_bound_press(stopping_press(press))
            .child(settings_icon(icon::ARROW_BACK_UP, 13.0, muted))
            .child(tr_text("Use Settings"))
    });
    h_flex()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.0))
        .gap_y(px(2.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(hsla(text))
        .child(
            h_flex()
                .items_center()
                .gap(px(7.0))
                .child(div().size(px(6.0)).rounded_full().bg(hsla(text)))
                .child(tr_text(words)),
        )
        .children(settings)
        .children(back)
}

#[allow(clippy::too_many_arguments)]
fn setting_row_bound(
    p: &SettingsPalette,
    id: SharedString,
    mut spec: RowSpec,
    on_reset: Option<BoundPress>,
    aside: Option<AnyElement>,
    control: AnyElement,
    toggle: Option<super::super::super::native_modal_kit::RowToggle>,
    from_primary: Option<super::primary_line::FollowedMarker>,
) -> AnyElement {
    let (min_height, padding_x) = if p.narrow {
        // No room for the icon tiles there.
        spec.icon = None;
        (NARROW_ROW_MIN_HEIGHT, NARROW_ROW_PADDING_X)
    } else {
        (ROW_MIN_HEIGHT, ROW_PADDING_X)
    };
    if rows_are_coming() && spec.coming.is_none() && !spec.in_parts {
        spec.coming = Some(Coming::Control);
    }
    // Read-only while the main computer is offline: the control is dimmed and the row no longer
    // toggles (fields/primary_line.rs; the store refuses the change too).
    let read_only = from_primary.as_ref().is_some_and(|marker| marker.offline);
    let toggle = toggle.filter(|_| !read_only && spec.coming.is_none() && !spec.held.locked());
    let control = if matches!(spec.coming, Some(Coming::Control | Coming::Row(_))) {
        skeleton(p, control)
            .when(spec.wide, |control| control.w_full())
            .into_any_element()
    } else if read_only {
        div().opacity(0.4).child(control).into_any_element()
    } else {
        control
    };
    let aside = aside.map(|aside| {
        if spec.coming.is_some() {
            skeleton(p, aside).into_any_element()
        } else if read_only {
            div().opacity(0.4).child(aside).into_any_element()
        } else {
            aside
        }
    });
    let group: SharedString = format!("settings-row-{id}").into();
    let tooltip = spec.tooltip_text();
    let words = spec.label_in(ghostex_i18n::language());
    let label = if spec.dependent {
        format!("    \u{21b3} {words}")
    } else {
        words.to_string()
    };
    let mut label_line = h_flex()
        .relative()
        .items_center()
        .gap(px(4.0))
        .min_w_0()
        .max_w_full()
        // A readout goes under a label it leaves no room.
        .when(spec.readout.is_some(), |line| line.flex_wrap())
        .child(match spec.coming {
            Some(Coming::Row(index) | Coming::Name(index)) => waiting_name(p, index, 18.9),
            _ => {
                let name = div()
                    .min_w_0()
                    .text_size(px(14.0))
                    .line_height(px(18.9))
                    .text_color(hsla(p.foreground))
                    .when(spec.quiet, |name| name.opacity(0.5))
                    .whitespace_normal()
                    .child(label.clone());
                match spec.opens.clone() {
                    Some(press) => opening_label(p, &id, &group, label, name, press),
                    None => name,
                }
            }
        });
    if spec.modified
        && let Some(on_reset) = on_reset
    {
        label_line = label_line.child(modified_reset_button(
            p,
            ElementId::Name(format!("{id}-reset").into()),
            spec.marker_after_label,
            on_reset,
        ));
    }
    if let Some(readout) = spec.readout.clone() {
        label_line = label_line.child(if rows_are_coming() {
            waiting_bar(p, 96.0, 18.57).flex_shrink_0().ml(px(8.0))
        } else {
            div()
                .flex_shrink_0()
                .ml(px(8.0))
                .text_size(px(13.0))
                .line_height(px(18.57))
                .text_color(hsla(p.muted))
                .child(readout)
        });
    }
    if let Some(badge) = spec.badge.clone() {
        label_line = label_line.child(title_badge(badge, p));
    }
    if spec.experimental {
        label_line = label_line.child(
            placed_tooltip(
                div()
                    .id(ElementId::Name(format!("{id}-experimental").into()))
                    .flex_shrink_0()
                    .ml(px(2.0))
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(settings_icon(
                        "modals/space-editor/flask-filled.svg",
                        14.0,
                        p.muted,
                    )),
                tr_text("Beta feature"),
                ManagedTooltipPlacement::Below,
                6.0,
                None,
                false,
                true,
            )
            .into_any_element(),
        );
    }
    // Changed somewhere else than the page's title says: an icon too, so it never breaks a label.
    if let Some(elsewhere) = spec.elsewhere {
        label_line = label_line.child(label_marker(
            p,
            format!("{id}-elsewhere"),
            elsewhere.icon,
            elsewhere.tooltip.into(),
        ));
    }
    if let Some(tooltip) = tooltip {
        let info = label_action_button(
            p,
            ElementId::Name(format!("{id}-info").into()),
            group.clone(),
            icon::INFO_CIRCLE,
            p.muted,
            tooltip,
            spec.always_show_info,
        );
        label_line = label_line.child(if spec.coming.is_some() {
            unseen(info)
        } else {
            info
        });
    }
    // CDXC:SettingsSync 2026-12-19 DECISION: User (Live page Q1977, Q1978, "please let's not show the same text 10 times"): a setting that follows the main computer shows a small computer icon beside its label, with "From <main>" in its tooltip, and the page says it once in a banner above (fields/primary_line.rs `followed_banner`). Supersedes the 2026-12-05 decision (Q487) that put a "From <primary>" line under every such row.
    if let Some(marker) = from_primary {
        label_line = label_line.child(label_marker(
            p,
            format!("{id}-from-main"),
            "modals/settings/device-desktop.svg",
            marker.tooltip,
        ));
    }
    // CDXC:Settings 2026-12-08 DECISION: the user picked mockups that show a hint on the row itself
    // (a switched-off title agent; what Use VS Code settings linked), a second exception to the
    // 2026-09-09 rule of no subtitle text.
    let hint = spec.hint.clone().map(|hint| {
        let language = ghostex_i18n::language();
        let translated = (language != ghostex_i18n::Language::English)
            .then(|| ghostex_i18n::lookup(language, &hint))
            .flatten()
            .map(SharedString::new_static)
            .unwrap_or_else(|| SharedString::from(ghostex_i18n::tr_sent(&hint)));
        let line = div()
            .min_w_0()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(p.muted))
            .child(translated);
        if spec.hint_coming {
            waiting_words(p, line, 260.0, 16.0)
        } else {
            line
        }
    });
    let notes = spec.notes.iter().map(|note| {
        div()
            .min_w_0()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(p.muted))
            .child(note.clone())
    });
    let here = spec.here.clone().map(|here| here_line(p, &id, here));
    // Under each other (`wide`) the room is a height, which the text has of itself.
    let label_room = match spec.coming {
        Some(Coming::Row(_) | Coming::Name(_)) => LABEL_ROOM,
        _ => label_room(&words),
    };
    let room = |extra: f32| (!spec.wide).then_some(px(label_room + extra));
    let text = v_flex()
        .flex_1()
        .when(spec.icon.is_none(), |text| {
            text.when_some(room(0.0), |text, room| text.flex_basis(room))
        })
        .min_w_0()
        .gap(px(4.0))
        .child(label_line)
        .children(hint)
        .children(notes)
        .children(here);
    let text = match spec.icon {
        Some(icon) => h_flex()
            .flex_1()
            .when_some(room(ICON_TILE_SIZE + ICON_TILE_GAP), |text, room| {
                text.flex_basis(room)
            })
            .min_w_0()
            .items_center()
            .gap(px(ICON_TILE_GAP))
            .child(icon_tile(p, icon))
            .child(text)
            .into_any_element(),
        None => text.into_any_element(),
    };
    let control_inset = if spec.icon.is_some() {
        ICON_TILE_SIZE + ICON_TILE_GAP
    } else {
        0.0
    };
    let issue = spec
        .issue
        .clone()
        .map(|issue| row_issue_icon(p, &id, issue, spec.issue_press.clone()));
    // On the control's own box, so nothing gets another size by it.
    let held = |control: Div| {
        control
            .when(spec.held.dimmed(), |control| control.opacity(0.5))
            .when(spec.held.locked(), |control| {
                control
                    .relative()
                    // Nor by the keyboard.
                    .capture_key_down(|_, _, cx| cx.stop_propagation())
                    .child(locked_cover())
            })
    };
    let wash = switch_row_wash(p.foreground);
    let toggles = toggle.is_some();
    let row = div()
        .id(ElementId::Name(format!("{id}-row").into()))
        .group(group)
        .w_full()
        .min_h(px(min_height))
        .px(px(spec.inset_x.unwrap_or(padding_x)))
        .py(px(ROW_PADDING_Y))
        .flex()
        // CDXC:SwitchRows 2026-11-06: a row whose control is a switch toggles from a click anywhere
        // on it (see `SwitchControl`).
        .when_some(toggle, |row, press| {
            row.switch_row_press(wash, false, press)
        })
        // CDXC:DesignSystem 2026-12-08: rows with a dropdown, a text field or chips show the same
        // hover wash as switch rows (the UI scale's one hover), so every row lights up alike.
        .when(!toggles && spec.coming.is_none(), |row| {
            row.hover(move |this| this.bg(hsla(wash)))
        });
    if spec.wide {
        let text = match aside {
            Some(aside) => h_flex()
                .w_full()
                .items_center()
                .gap(px(CONTROL_GAP))
                .child(text)
                .child(held(div().flex_shrink_0().child(aside)))
                .into_any_element(),
            None => text,
        };
        row.flex_col()
            .items_stretch()
            .gap(px(10.0))
            .child(text)
            .child(held(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(control_inset))
                    .flex()
                    .child(control),
            ))
            .into_any_element()
    } else {
        row.items_center()
            .justify_between()
            .flex_wrap()
            .gap_x(px(CONTROL_GAP))
            .gap_y(px(8.0))
            .child(text)
            .child(held(
                div()
                    .flex_shrink_0()
                    .max_w_full()
                    .ml_auto()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .children(issue)
                    .child(control),
            ))
            .into_any_element()
    }
}

/// The yellow i a row shows for a problem with its setting, just left of its control: the issue
/// in its tooltip, and with `press`, a click that reopens the warning card it was dismissed from.
/// A click never reaches the row (a switch row doesn't flip).
///
/// CDXC:Settings 2026-12-08 DECISION: User: "please show a yellow i circle icon next to the toggle
/// on the left when there's an issue". Always shown (not only on hover), in Settings' warning
/// yellow; hovering it shows the issue, and a click on it never flips the switch.
pub(crate) fn row_issue_icon(
    p: &SettingsPalette,
    id: &str,
    issue: SharedString,
    press: Option<BoundPress>,
) -> AnyElement {
    let inert = press.is_none();
    let icon = div()
        .id(ElementId::Name(format!("{id}-issue").into()))
        .flex_shrink_0()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .when_some(press, |icon, press| {
            icon.cursor_pointer()
                .on_click(move |_, window, cx| press(window, cx))
        })
        .child(settings_icon(
            icon::INFO_CIRCLE,
            15.0,
            p.agent_flag_warning_yellow(),
        ));
    click_shield(placed_tooltip(
        icon,
        SharedString::from(ghostex_i18n::tr(&issue).to_string()),
        ManagedTooltipPlacement::Left,
        8.0,
        Some(350.0),
        false,
        inert,
    ))
}

/// The icon tile in front of a row's label: 34px, a 9px radius, a hairline and a faint wash.
pub(crate) const ICON_TILE_SIZE: f32 = 34.0;
/// The space between the icon tile and the label.
pub(crate) const ICON_TILE_GAP: f32 = 14.0;

pub(crate) fn icon_tile(p: &SettingsPalette, icon: &'static str) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(ICON_TILE_SIZE))
        .rounded(px(9.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.035)))
        .flex()
        .items_center()
        .justify_center()
        .child(settings_icon(icon, 17.0, p.muted))
        .into_any_element()
}

/// A card child that is not a row (a notice, a button strip, an editor form): the row inset.
pub(crate) fn card_inset(content: impl IntoElement) -> AnyElement {
    div()
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(14.0))
        .child(content)
        .into_any_element()
}

/// CDXC:Settings 2026-09-09 DECISION:
/// User: every Settings page and section shares one style, the grouped-list prototype: a plain group heading above a raised card, one setting per row with its label on the left and its control on the right, rows separated by hairlines, no floating title pill and no visible subtitle text.
/// `SettingsSection`: a plain heading (16px, optional 13px description and right-side actions)
/// above a raised card whose children divide with hairlines. `None` when every row is hidden,
/// the `:has(> .settings-list-card:empty)` rule. An empty `title` draws no title line, and with
/// no description or actions either, no heading at all: the card sits where the heading was.
///
/// CDXC:Settings 2026-11-11 DECISION:
/// User, of Settings > Chat showing "Chat" as the page title and again as its first group's heading: "fix this duplication. check all settings pages for same". A page's first or only group that would carry the page's own name (Chat, Terminal, Debugging, Autopilot, Collab, Open In), and an Extensions tab's group named after the tab, passes an empty title. Its catalog section keeps its title, so the Settings search still matches it and the Help still lists it.
pub(crate) fn settings_section(
    p: &SettingsPalette,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    actions: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<Div> {
    settings_section_unread(p, title, description, None, actions, rows)
}

/// [`settings_section`] that carries a name (a workspace, an app), which stays as it is in every
/// language. Words of ours beside the name come translated.
pub(crate) fn settings_section_named(
    p: &SettingsPalette,
    name: impl Into<SharedString>,
    description: Option<SharedString>,
    actions: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<Div> {
    section_card(p, name.into(), description, None, actions, rows)
}

/// [`settings_section`] with something else in the room of its description (fields/steady.rs): an
/// `unread_line` while what its rows show couldn't be read, or a `waiting_bar` while the
/// description is still to come.
pub(crate) fn settings_section_unread(
    p: &SettingsPalette,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    unread: Option<AnyElement>,
    actions: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<Div> {
    section_card(p, tr_text(title), description, unread, actions, rows)
}

/// The section itself; `title` is in the app's language already.
fn section_card(
    p: &SettingsPalette,
    title: SharedString,
    description: Option<SharedString>,
    unread: Option<AnyElement>,
    actions: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<Div> {
    if rows.is_empty() {
        return None;
    }
    let hairline = hsla(p.hairline);
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .w_full()
            .when(index > 0, |this| this.border_t_1().border_color(hairline))
            .child(row)
    });
    let headed =
        !title.is_empty() || description.is_some() || unread.is_some() || actions.is_some();
    let heading = headed.then(|| section_heading(p, title, description, unread, actions));
    Some(
        v_flex().w_full().gap(px(12.0)).children(heading).child(
            v_flex()
                .w_full()
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hairline)
                .bg(hsla(p.raised))
                .overflow_hidden()
                .children(rows),
        ),
    )
}

/// The heading of a `SettingsSection`: the 16px title, its optional 13px description and the
/// right-side actions. Sections that are not a raised card of rows (the theme presets' sideways
/// row) put their own content under it. An empty `title` draws only the description and actions.
pub(crate) fn settings_section_heading(
    p: &SettingsPalette,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    actions: Option<AnyElement>,
) -> Div {
    section_heading(p, tr_text(title), description, None, actions)
}

/// `title` is in the app's language already.
fn section_heading(
    p: &SettingsPalette,
    title: SharedString,
    description: Option<SharedString>,
    unread: Option<AnyElement>,
    actions: Option<AnyElement>,
) -> Div {
    let description = tr_text_opt(description.filter(|_| !p.narrow));
    // The links' element ids: the title, or the description itself when there is no title.
    let link_key = match (&title, &description) {
        (title, Some(description)) if title.is_empty() => description.to_string(),
        (title, _) => title.to_string(),
    };
    let description = description.map(|description| {
        div()
            .text_size(px(13.0))
            .line_height(px(18.85))
            .text_color(hsla(p.muted))
            // A path in the text opens in Files (CDXC:PathLinks 2026-11-08).
            .child(linkified_text(&link_key, &description))
            .into_any_element()
    });
    let line = match (unread, description) {
        (Some(unread), Some(description)) => {
            let room = room_for(RoomSide::Start, Some(unread), vec![description]);
            Some(room.into_any_element())
        }
        (unread, description) => unread.or(description),
    };
    h_flex()
        .w_full()
        .items_end()
        .justify_between()
        .flex_wrap()
        .gap_x(px(16.0))
        .gap_y(px(8.0))
        .px(px(2.0))
        .child(
            v_flex()
                .flex_1()
                .flex_basis(px(LIST_ITEM_TEXT_ROOM))
                .min_w_0()
                .gap(px(4.0))
                .when(!title.is_empty(), |heading| {
                    heading.child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(20.8))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(crate::app::screenshot_mode::masked_string(
                                title.to_string(),
                            )),
                    )
                })
                .children(line),
        )
        .children(actions.map(|actions| {
            h_flex()
                .flex_shrink_0()
                .max_w_full()
                .ml_auto()
                .items_center()
                .gap(px(8.0))
                .child(actions)
        }))
}

/// The status dot and the icon's box of a `SettingsListItem`.
pub(crate) const LIST_ITEM_DOT: f32 = 6.0;
pub(crate) const LIST_ITEM_ICON: f32 = 32.0;

/// The status dot of a `SettingsListItem`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListItemStatus {
    Success,
    Warning,
    Neutral,
}

impl ListItemStatus {
    /// The dot's fill. Neutral follows the theme: a white wash can't be seen on a light card.
    pub(crate) fn dot_color(self, p: &SettingsPalette) -> gpui::Rgba {
        match self {
            Self::Success => modal_rgba(0x34d399, 0.8),
            Self::Warning => modal_rgba(0xfbbf24, 0.85),
            Self::Neutral if p.light => p.foreground_alpha(0.45),
            Self::Neutral => modal_rgba(0xffffff, 0.2),
        }
    }
}

/// `SettingsListItem`: a management row (agents, actions, open targets) on the setting rows'
/// geometry: optional status dot and 32px icon, title and one-line detail, trailing controls,
/// which take a line of their own when the text would get less than [`LIST_ITEM_TEXT_ROOM`].
pub(crate) fn settings_list_item(
    p: &SettingsPalette,
    status: Option<ListItemStatus>,
    icon: Option<AnyElement>,
    title: impl IntoElement + 'static,
    detail: Option<AnyElement>,
    controls: Option<AnyElement>,
) -> AnyElement {
    list_item(p, status, icon, LOGO_ROOM, title, detail, controls, false)
}

/// [`settings_list_item`] whose detail wraps onto as many lines as it needs instead of one
/// ellipsized line: a setting whose explanation sits in the card, not in a tooltip (Settings >
/// Security's approvals switch, CDXC:Security 2026-11-10 in tabs/security.rs).
pub(crate) fn settings_list_item_wrapped(
    p: &SettingsPalette,
    title: impl IntoElement + 'static,
    detail: AnyElement,
    controls: Option<AnyElement>,
) -> AnyElement {
    list_item(
        p,
        None,
        None,
        LOGO_ROOM,
        title,
        Some(detail),
        controls,
        true,
    )
}

/// [`settings_list_item_wrapped`] with a status dot (Settings > Connectors' Executor CLI rows,
/// whose state and next step don't fit one line).
pub(crate) fn settings_list_item_wrapped_with_status(
    p: &SettingsPalette,
    status: ListItemStatus,
    title: impl IntoElement + 'static,
    detail: AnyElement,
    controls: Option<AnyElement>,
) -> AnyElement {
    list_item(
        p,
        Some(status),
        None,
        LOGO_ROOM,
        title,
        Some(detail),
        controls,
        true,
    )
}

/// [`settings_list_item_wrapped`] with a leading icon (Settings > Accounts' Claude Swap and
/// Codex Swap setup rows).
pub(crate) fn settings_list_item_wrapped_with_icon(
    p: &SettingsPalette,
    icon: AnyElement,
    title: impl IntoElement + 'static,
    detail: AnyElement,
    controls: Option<AnyElement>,
) -> AnyElement {
    list_item(
        p,
        None,
        Some(icon),
        LOGO_ROOM,
        title,
        Some(detail),
        controls,
        true,
    )
}

/// The width a row keeps for its icon, and the gap after it: an account's or a program's logo.
const LOGO_ROOM: (f32, f32) = (LIST_ITEM_ICON, ROW_GAP);
/// The same for a small line icon.
pub(super) const SMALL_ICON_ROOM: (f32, f32) = (24.0, 12.0);

/// [`settings_list_item_wrapped_with_icon`] for a small line icon, which stands where
/// [`super::settings_open_row`] has its own, so both kinds of rows line up in one card.
pub(crate) fn settings_small_icon_item(
    p: &SettingsPalette,
    icon: AnyElement,
    title: impl IntoElement + 'static,
    detail: Option<AnyElement>,
    controls: Option<AnyElement>,
) -> AnyElement {
    list_item(
        p,
        None,
        Some(icon),
        SMALL_ICON_ROOM,
        title,
        detail,
        controls,
        true,
    )
}

/// A title written in the code is Ghostex's own and asks for its translation here. A `String` or a
/// `SharedString` may be a person's or an agent's name, which never changes (words.rs in the modal
/// kit), so its caller translates what is ours in it.
fn list_item_title(title: impl IntoElement + 'static) -> AnyElement {
    match (&title as &dyn std::any::Any).downcast_ref::<&'static str>() {
        Some(own) => tr_text(*own).into_any_element(),
        None => title.into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
fn list_item(
    p: &SettingsPalette,
    status: Option<ListItemStatus>,
    icon: Option<AnyElement>,
    (icon_width, icon_gap): (f32, f32),
    title: impl IntoElement + 'static,
    detail: Option<AnyElement>,
    controls: Option<AnyElement>,
    wrap: bool,
) -> AnyElement {
    let title = list_item_title(title);
    let leading = status.map_or(0.0, |_| LIST_ITEM_DOT + ROW_GAP)
        + icon.as_ref().map_or(0.0, |_| icon_width + icon_gap);
    h_flex()
        .w_full()
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y))
        .flex_wrap()
        .gap_x(px(ROW_GAP))
        .gap_y(px(8.0))
        .items_center()
        .justify_between()
        // Together, so the text never leaves its icon when the controls go under them.
        .child(
            h_flex()
                .flex_1()
                .flex_basis(px(LIST_ITEM_TEXT_ROOM + leading))
                .min_w_0()
                .gap(px(if icon.is_some() { icon_gap } else { ROW_GAP }))
                .items_center()
                .children(status.map(|status| {
                    div()
                        .flex_shrink_0()
                        .size(px(LIST_ITEM_DOT))
                        .rounded_full()
                        .bg(hsla(status.dot_color(p)))
                }))
                .children(icon.map(|icon| {
                    div()
                        .flex_shrink_0()
                        .size(px(icon_width))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(hsla(p.muted))
                        .child(icon)
                }))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(18.9))
                                .text_color(hsla(p.foreground))
                                .child(title),
                        )
                        .children(detail.map(|detail| {
                            div()
                                .min_w_0()
                                .when(!wrap, |line| {
                                    line.overflow_hidden().whitespace_nowrap().text_ellipsis()
                                })
                                .text_size(px(13.0))
                                .line_height(px(18.2))
                                .text_color(hsla(p.muted))
                                .child(detail)
                        })),
                ),
        )
        .children(controls.map(|controls| {
            div()
                .flex_shrink_0()
                .max_w_full()
                .ml_auto()
                .flex()
                .items_center()
                .justify_end()
                .child(controls)
        }))
        .into_any_element()
}

/// A line of quiet text as a row of a section's card: an empty list ("No chat is shared right
/// now."), a note under a list or a message about it, padded like every other row.
///
/// CDXC:Settings 2026-11-10 DECISION:
/// User, of Collab's "No chat is shared right now." and "Nothing yet. Every guest message ..."
/// drawn with no padding inside their section's rounded card, the text touching its edge: "these
/// are so ugly man. please do a check all over settings for anything like this and fix". Every
/// empty list and note inside a card is this row: the row inset ([`card_inset`]) with the plain
/// quiet [`static_note`], the look Secrets' "No 1Password account yet." already had. Never put a
/// bare [`static_note`] in a card (it has no padding), nor a boxed one (a box inside the card).
pub(crate) fn settings_note_row(p: &SettingsPalette, value: impl Into<SharedString>) -> AnyElement {
    card_inset(static_note(p, value, false))
}

/// `StaticNoteField`'s value box.
pub(crate) fn static_note(
    p: &SettingsPalette,
    value: impl Into<SharedString>,
    boxed: bool,
) -> AnyElement {
    if !boxed {
        return div()
            .text_size(px(14.0))
            .text_color(hsla(p.muted))
            .child(crate::app::screenshot_mode::masked_string(
                tr_text(value).to_string(),
            ))
            .into_any_element();
    }
    // A boxed note on the page (an error, a service it can't reach) is a one-row card: the
    // section card's radius, fill and hairline with the row inset ([`card_inset`]), so it reads
    // like the cards around it (CDXC:Settings 2026-11-10 on [`settings_note_row`]).
    div()
        .px(px(ROW_PADDING_X))
        .py(px(14.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
        .text_size(px(14.0))
        .text_color(hsla(p.muted))
        .child(crate::app::screenshot_mode::masked_string(
            tr_text(value).to_string(),
        ))
        .into_any_element()
}

/// A focusable element id helper for rows built from a key.
pub(crate) fn row_id(key: &str) -> SharedString {
    SharedString::from(key.to_string())
}

/// Wraps a stateful element in the settings tooltip, the `AppTooltip` of the React fields.
pub(crate) fn with_tooltip(element: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    element.tooltip(tooltip_text(text))
}

#[cfg(test)]
mod tests {
    use super::{LABEL_ROOM, RowSpec, label_room};
    use ghostex_i18n::{Language, install_table, string_key};

    #[test]
    fn a_computer_called_work_keeps_its_name_in_german() {
        // The two of store.rs's test stand here too: a table replaces the one before it, and the
        // tests run side by side.
        let words = [
            ("Work", "Arbeit"),
            ("Not saved", "Nicht gespeichert"),
            ("Try again.", "Versuchen Sie es erneut."),
        ];
        let lines = words.map(|(english, german)| (string_key(english), german.into()));
        let lines = serde_json::Value::Object(lines.into_iter().collect()).to_string();
        let german = |spec: RowSpec| spec.label_in(Language::German);

        let mut ours = german(RowSpec::new("Work"));
        for _ in 0..100 {
            install_table(Language::German, "names", &lines).expect("a readable file");
            ours = german(RowSpec::new("Work"));
            if ours == "Arbeit" {
                break;
            }
        }
        assert_eq!(ours, "Arbeit");
        assert_eq!(german(RowSpec::named("Work")), "Work");
        assert_eq!(RowSpec::new("Work").label_in(Language::English), "Work");
    }

    #[test]
    fn a_label_keeps_room_for_its_longest_word() {
        assert_eq!(label_room("Copy sound"), 104.0);
        assert_eq!(label_room("What a new chat starts with"), LABEL_ROOM);
        assert_eq!(label_room("Testbenachrichtigungen"), 200.0);
    }
}
