//! The pieces every library view is drawn from, in the Connectors page's shape (one scrolling
//! page, sections of hairline cards, rows that open the next view, "‹ <previous>" to go back)
//! with the Hub's own tokens.
use super::super::native_modal_kit::{hsla, rgba_of, ui_focus_ring_inset};
use super::palette::HubPalette;
use super::widgets::{ICON_CHEVRON_RIGHT, agent_logo, icon};
use super::window::GpuiAgentsHubModalWindow;
use crate::app::element::on_screen;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::{h_flex, v_flex};

pub(crate) const ICON_HOME: &str = "titlebar/home.svg";
pub(crate) const ICON_BACK: &str = "modals/settings/chevron-left.svg";
pub(crate) const ICON_BOLT: &str = "modals/settings/bolt.svg";
pub(crate) const ICON_ROBOT: &str = "modals/settings/robot.svg";
pub(crate) const ICON_SETTINGS: &str = "modals/settings/settings.svg";
pub(crate) const ICON_PLUG: &str = "modals/settings/plug-connected.svg";
pub(crate) const ICON_TRASH: &str = "modals/settings/trash.svg";
pub(crate) const ICON_PENCIL: &str = "modals/settings/pencil.svg";

/// The widest the library column grows; wider windows centre it.
pub(crate) const PAGE_MAX_WIDTH: f32 = 860.0;
pub(crate) const PAGE_SIDE: f32 = 28.0;
const ROW_MIN_HEIGHT: f32 = 52.0;

/// A masked copy of text that can hold paths, account names or file contents (Broadcast mode).
pub(crate) fn masked(text: impl Into<String>) -> String {
    crate::app::screenshot_mode::masked_string(text)
}

/// The page column every view draws into.
pub(crate) fn page_column() -> gpui::Div {
    v_flex()
        .w_full()
        .max_w(px(PAGE_MAX_WIDTH))
        .mx_auto()
        .px(px(PAGE_SIDE))
        .pt(px(22.0))
        .pb(px(36.0))
        .gap(px(8.0))
}

/// Home's header: the title and one line under it, the actions on the right.
pub(crate) fn page_header(
    hp: &HubPalette,
    title: &str,
    subtitle: &str,
    actions: Vec<AnyElement>,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(16.0))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(22.0))
                        .line_height(px(28.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(hp.foreground))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(hp.muted))
                        .child(subtitle.to_string()),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.0))
                .children(actions),
        )
        .into_any_element()
}

/// "‹ <previous view>", which pops the view stack.
pub(crate) fn back_link(
    hp: &HubPalette,
    label: String,
    cx: &mut Context<GpuiAgentsHubModalWindow>,
) -> AnyElement {
    let muted = hsla(hp.muted);
    let foreground = hsla(hp.foreground);
    h_flex()
        .id("agents-hub-back")
        .gap(px(4.0))
        .items_center()
        .cursor_pointer()
        .text_size(px(13.0))
        .text_color(muted)
        .hover(move |style| style.text_color(foreground))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.go_back(window, cx)))
        .child(icon(ICON_BACK, 16.0, hp.muted))
        .child(masked(label))
        .into_any_element()
}

/// A drill-in view's head: its icon, name and one line under it, and its actions.
pub(crate) fn detail_head(
    hp: &HubPalette,
    lead: Option<AnyElement>,
    title: &str,
    subtitle: &str,
    actions: Vec<AnyElement>,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(14.0))
        .pt(px(10.0))
        .children(lead.map(|lead| div().flex_shrink_0().pt(px(4.0)).child(lead)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .line_height(px(26.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(hp.foreground))
                        .child(masked(title)),
                )
                // A skill's description can run to a paragraph: three lines of it say enough.
                .when_some_text(subtitle, |subtitle| {
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(hp.muted))
                        .overflow_hidden()
                        .line_clamp(3)
                        .text_ellipsis()
                        .child(masked(subtitle))
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.0))
                .children(actions),
        )
        .into_any_element()
}

/// A section's heading: its name, a count, an optional note on the right, and an optional line
/// under it saying what the section is.
pub(crate) fn section(
    hp: &HubPalette,
    title: &str,
    count: Option<usize>,
    right: Option<String>,
    description: Option<&str>,
) -> AnyElement {
    v_flex()
        .w_full()
        .pt(px(18.0))
        .pb(px(2.0))
        .gap(px(3.0))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(hp.foreground))
                        .child(title.to_string()),
                )
                .children(count.map(|count| {
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(hp.muted))
                        .child(count.to_string())
                }))
                .child(div().flex_1())
                .children(right.map(|right| {
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(hp.muted))
                        .child(masked(right))
                })),
        )
        .children(description.map(|description| {
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(hp.muted))
                .child(description.to_string())
        }))
        .into_any_element()
}

/// A hairline card holding `rows`, a hairline between each.
pub(crate) fn card(hp: &HubPalette, rows: Vec<AnyElement>) -> AnyElement {
    let count = rows.len();
    v_flex()
        .w_full()
        .rounded(px(10.0))
        .border_1()
        .border_color(hsla(hp.line))
        .bg(hsla(hp.raised))
        .overflow_hidden()
        .children(
            rows.into_iter()
                .enumerate()
                .map(|(index, row)| div().w_full().when_last(index + 1 == count, hp).child(row)),
        )
        .into_any_element()
}

/// What a row shows: a lead (icon or logo), a title with tags after it, a line under it, and
/// muted values or controls on the right.
pub(crate) struct RowParts {
    pub(crate) lead: Option<AnyElement>,
    pub(crate) title: String,
    pub(crate) tags: Vec<AnyElement>,
    pub(crate) sub: Option<String>,
    pub(crate) right: Vec<AnyElement>,
}

impl RowParts {
    pub(crate) fn new(title: impl Into<String>) -> Self {
        Self {
            lead: None,
            title: title.into(),
            tags: Vec::new(),
            sub: None,
            right: Vec::new(),
        }
    }

    pub(crate) fn lead(mut self, lead: AnyElement) -> Self {
        self.lead = Some(lead);
        self
    }

    pub(crate) fn tag(mut self, tag: AnyElement) -> Self {
        self.tags.push(tag);
        self
    }

    pub(crate) fn sub(mut self, sub: impl Into<String>) -> Self {
        let sub = sub.into();
        if !sub.is_empty() {
            self.sub = Some(sub);
        }
        self
    }

    pub(crate) fn right(mut self, right: AnyElement) -> Self {
        self.right.push(right);
        self
    }
}

fn row_body(hp: &HubPalette, parts: RowParts) -> gpui::Div {
    h_flex()
        .w_full()
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(14.0))
        .py(px(10.0))
        .gap(px(12.0))
        .items_center()
        .children(parts.lead.map(|lead| {
            div()
                .flex_shrink_0()
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .child(lead)
        }))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(14.0))
                                .line_height(px(19.0))
                                .text_color(hsla(hp.foreground))
                                .child(masked(parts.title)),
                        )
                        .children(parts.tags),
                )
                .children(parts.sub.map(|sub| {
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(hp.muted))
                        .child(masked(sub))
                })),
        )
        .children(parts.right)
}

/// A row that shows something and does nothing on a click.
pub(crate) fn plain_row(hp: &HubPalette, parts: RowParts) -> AnyElement {
    row_body(hp, parts).into_any_element()
}

impl GpuiAgentsHubModalWindow {
    /// A row that opens another view: the whole row is the button, with a chevron at its end.
    ///
    /// Tab reaches every row and brings it into view; Enter and Space open it. The Hub keeps each
    /// row's focus handle, so Back puts the keyboard on the row that was opened, by mouse too.
    pub(crate) fn nav_row(
        &self,
        id: impl Into<SharedString>,
        parts: RowParts,
        open: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let id = id.into();
        let focus = self
            .row_focus
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let hover = hsla(hp.raised_hover);
        let ring = ui_focus_ring_inset(hp.modal.focus_border);
        // What `row_body` comes to: one line, or a title over a line.
        let height = px(if parts.sub.is_some() {
            60.0
        } else {
            ROW_MIN_HEIGHT
        });
        let parts = parts.right(icon(ICON_CHEVRON_RIGHT, 16.0, hp.muted));
        let row = div()
            .id(id)
            .w_full()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .track_focus(&focus)
            .focus_visible(move |row| row.shadow(ring))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                focus.focus(window, cx);
                open(this, window, cx)
            }))
            .child(row_body(&hp, parts))
            .into_any_element();
        let row = on_screen(height, move |_, _| row).always(true);
        // A dialog's rows aren't in the page.
        if self.dialog.is_some() {
            return row.into_any_element();
        }
        row.follows_focus(&self.page_scroll, &self.follows_focus)
            .into_any_element()
    }
}

/// A muted value on the right of a row.
pub(crate) fn trailing(hp: &HubPalette, value: impl Into<String>) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .text_color(hsla(hp.muted))
        .whitespace_nowrap()
        .child(masked(value))
        .into_any_element()
}

/// A small chip after a row's title ("This project", "Only when typed").
pub(crate) fn tag(hp: &HubPalette, label: impl Into<String>) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(hsla(hp.line))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(hp.muted))
        .whitespace_nowrap()
        .child(label.into())
        .into_any_element()
}

/// A plain glyph in a row's lead slot.
pub(crate) fn lead_icon(hp: &HubPalette, path: &'static str) -> AnyElement {
    icon(path, 18.0, hp.muted)
}

/// An agent's logo in a row's lead slot, or the first letter of its name.
pub(crate) fn lead_logo(hp: &HubPalette, icon_id: &str, name: &str) -> AnyElement {
    agent_logo(icon_id, 18.0, hp).unwrap_or_else(|| {
        div()
            .size(px(18.0))
            .rounded(px(4.0))
            .bg(hsla(hp.raised_hover))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .text_color(hsla(hp.foreground))
            .child(name.chars().next().unwrap_or('?').to_string())
            .into_any_element()
    })
}

/// The small red dot that leads a Needs attention row.
pub(crate) fn attention_dot(hp: &HubPalette) -> AnyElement {
    div()
        .size(px(8.0))
        .rounded_full()
        .bg(hsla(hp.err_dot))
        .into_any_element()
}

/// A muted line of prose between sections (what a choice means, why something is missing).
pub(crate) fn note(hp: &HubPalette, text: impl Into<String>) -> AnyElement {
    div()
        .w_full()
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(hsla(hp.muted))
        .child(masked(text))
        .into_any_element()
}

/// The info strip above an instructions file: who reads it.
pub(crate) fn info_strip(hp: &HubPalette, text: impl Into<String>) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(hp.info_border()))
        .bg(hsla(hp.info_fill()))
        .child(icon(super::widgets::ICON_INFO, 16.0, hp.info))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(hsla(hp.foreground))
                .child(masked(text)),
        )
        .into_any_element()
}

/// A page beside the strip.
pub(crate) fn page_frame() -> gpui::Div {
    v_flex().relative().flex_1().size_full().min_w_0().min_h_0()
}

/// The Hub's panel, or the main window's backdrop.
pub(crate) fn hub_frame(hp: &HubPalette) -> gpui::Div {
    let frame = match hp.backdrop {
        Some(backdrop) => backdrop.panel(12.0),
        None => div()
            .relative()
            .bg(hsla(hp.panel))
            .border_1()
            .border_color(hsla(hp.line))
            .rounded(px(12.0))
            .overflow_hidden(),
    };
    frame
        .flex()
        .flex_col()
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
}

/// A field-sized dim used behind dialogs drawn inside the Hub.
pub(crate) fn scrim_color(hp: &HubPalette) -> gpui::Rgba {
    if hp.modal.glass {
        rgba_of(hp.modal.solid_surface, 0.6)
    } else {
        super::super::native_modal_kit::modal_rgba(0x000000, if hp.light { 0.22 } else { 0.5 })
    }
}

trait CardRowExt {
    fn when_last(self, last: bool, hp: &HubPalette) -> Self;
}

impl CardRowExt for gpui::Div {
    /// Every row but the last draws the hairline under it.
    fn when_last(self, last: bool, hp: &HubPalette) -> Self {
        if last {
            self
        } else {
            self.border_b_1().border_color(hsla(hp.line))
        }
    }
}

trait TextExt {
    fn when_some_text(self, text: &str, make: impl FnOnce(&str) -> gpui::Div) -> Self;
}

impl TextExt for gpui::Div {
    fn when_some_text(self, text: &str, make: impl FnOnce(&str) -> gpui::Div) -> Self {
        if text.is_empty() {
            self
        } else {
            self.child(make(text))
        }
    }
}
