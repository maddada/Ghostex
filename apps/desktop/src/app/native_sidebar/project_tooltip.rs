//! The project header's tooltip drawn as rows (gx-core `sidebar_view/project_tooltip.rs`, the
//! CDXC:Projects 2026-12-06 decision there): the name with its quiet kind, then label rows in
//! groups split by space, then the computers the project is on.

use ghostex_gx_core::{ProjectTooltip, ProjectTooltipRow, ProjectTooltipTone};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, FontFeatures, FontWeight, HighlightStyle, Hsla, IntoElement, ParentElement,
    SharedString, Styled, StyledText, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::project_status::{project_diff_additions_color, project_diff_deletions_color};
use super::tooltips::{SidebarTooltipSpan, sidebar_rows_tooltip, text_width};

/// A computer on the tooltip's "On" row, with the icon its header chip draws.
#[derive(Clone)]
pub(super) struct TooltipComputer {
    pub(super) name: String,
    pub(super) icon: crate::app::window::native_modal_kit::ComputerGlyph,
    /// The user hid its sessions in this project: it reads dimmer, with "hidden".
    pub(super) hidden: bool,
}

const LABEL_SIZE: f32 = 11.0;
const LINE_HEIGHT: f32 = 15.0;
/// Between a group's rows, and the extra space between two groups.
const ROW_GAP: f32 = 3.0;
const GROUP_GAP: f32 = 11.0;

pub(super) fn project_tooltip(
    tooltip: ProjectTooltip,
    computers: Vec<TooltipComputer>,
    span: SidebarTooltipSpan,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let card_width = (span.right - span.left).max(0.0);
    let labels = tooltip
        .groups
        .iter()
        .flatten()
        .map(|row| row.label.as_str())
        .chain((!computers.is_empty()).then_some("On"));
    let label_width = labels
        .map(|label| text_width(window, label, LABEL_SIZE * scale))
        .fold(0.0_f32, f32::max)
        .ceil()
        + 1.0;
    sidebar_rows_tooltip(
        move |foreground| {
            let ink = Ink {
                value: foreground.opacity(0.82),
                quiet: foreground.opacity(0.42),
                added: Hsla::from(project_diff_additions_color()).opacity(0.85),
                removed: Hsla::from(project_diff_deletions_color()).opacity(0.85),
            };
            let mut groups: Vec<gpui::AnyElement> = tooltip
                .groups
                .iter()
                .filter(|group| !group.is_empty())
                .map(|group| {
                    v_flex()
                        .gap(px(ROW_GAP * scale))
                        .children(
                            group
                                .iter()
                                .map(|row| text_row(row, label_width, scale, ink)),
                        )
                        .into_any_element()
                })
                .collect();
            if !computers.is_empty() {
                groups.push(computers_row(&computers, label_width, scale, ink).into_any_element());
            }
            v_flex()
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .items_baseline()
                        .gap(px(8.0 * scale))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5 * scale))
                                .line_height(px(17.0 * scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(foreground)
                                .child(crate::app::screenshot_mode::masked_string(
                                    tooltip.title.clone(),
                                )),
                        )
                        .children(tooltip.kind.clone().map(|kind| {
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(px(LABEL_SIZE * scale))
                                .line_height(px(LINE_HEIGHT * scale))
                                .text_color(ink.quiet)
                                .font_features(tabular_figures())
                                .child(kind)
                        })),
                )
                .when(!groups.is_empty(), |card| {
                    card.child(
                        v_flex()
                            .pt(px(4.0 * scale))
                            .gap(px(GROUP_GAP * scale))
                            .children(groups),
                    )
                })
        },
        card_width,
        scale,
        window,
        cx,
    )
}

#[derive(Clone, Copy)]
struct Ink {
    value: Hsla,
    quiet: Hsla,
    added: Hsla,
    removed: Hsla,
}

fn tabular_figures() -> FontFeatures {
    FontFeatures(vec![("tnum".into(), 1)].into())
}

/// A label in the left column and its value, cut short (a path in the middle) when it is too long.
fn label_row(
    label: &str,
    value: impl IntoElement,
    label_width: f32,
    scale: f32,
    ink: Ink,
) -> gpui::Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(10.0 * scale))
        .text_size(px(LABEL_SIZE * scale))
        .line_height(px(LINE_HEIGHT * scale))
        .child(
            div()
                .flex_none()
                .w(px(label_width))
                .whitespace_nowrap()
                .text_color(ink.quiet)
                .child(label.to_owned()),
        )
        .child(value)
}

fn text_row(row: &ProjectTooltipRow, label_width: f32, scale: f32, ink: Ink) -> gpui::Div {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for part in &row.parts {
        let (color, gap) = match part.tone {
            ProjectTooltipTone::Value | ProjectTooltipTone::Number => (ink.value, ""),
            ProjectTooltipTone::Quiet => (ink.quiet, ""),
            // The numbers keep a little space from the file count and each other.
            ProjectTooltipTone::Added => (ink.added, "  "),
            ProjectTooltipTone::Removed => (ink.removed, "  "),
        };
        text.push_str(gap);
        let start = text.len();
        text.push_str(&crate::app::screenshot_mode::mask_for_screen(&part.text));
        highlights.push((
            start..text.len(),
            HighlightStyle {
                color: Some(color),
                ..Default::default()
            },
        ));
    }
    let value = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_color(ink.value)
        .font_features(tabular_figures());
    let value = if row.path {
        value.text_ellipsis_middle().child(SharedString::from(text))
    } else {
        value
            .text_ellipsis()
            .child(StyledText::new(text).with_highlights(highlights))
    };
    label_row(&row.label, value, label_width, scale, ink)
}

fn computers_row(
    computers: &[TooltipComputer],
    label_width: f32,
    scale: f32,
    ink: Ink,
) -> gpui::Div {
    // They go on to a second line in a narrow card; with more than four, three and how many others.
    let named = if computers.len() > 4 { 3 } else { 4 };
    let value = h_flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex_wrap()
        .gap_x(px(10.0 * scale))
        .gap_y(px(ROW_GAP * scale))
        .children(computers.iter().take(named).map(|computer| {
            h_flex()
                .max_w_full()
                .items_center()
                .gap(px(4.0 * scale))
                .whitespace_nowrap()
                .text_color(ink.value)
                .when(computer.hidden, |chip| chip.opacity(0.55))
                .child(
                    computer
                        .icon
                        .element(10.0 * scale, scale, ink.value.opacity(0.67)),
                )
                .child(div().min_w_0().truncate().child(computer.name.clone()))
                .when(computer.hidden, |chip| {
                    chip.child(div().text_color(ink.quiet).child("hidden"))
                })
        }))
        .when(computers.len() > named, |row| {
            let more = format!("+{}", computers.len() - named);
            row.child(div().flex_none().text_color(ink.quiet).child(more))
        });
    label_row("On", value, label_width, scale, ink)
}
