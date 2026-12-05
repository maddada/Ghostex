//! Usage's grey placeholders while no computer has answered: the total, the agents and the
//! chart skeleton (moved out of render.rs unchanged).

use super::*;

/// A grey block where a figure will be.
fn placeholder(width: gpui::DefiniteLength, height: f32, p: Ink) -> gpui::Div {
    div().w(width).h(px(height)).rounded(px(5.0)).bg(p.raised)
}

/// The total, its line and the Agents list, as grey shapes until a computer answers.
pub(super) fn placeholder_left(p: Ink) -> AnyElement {
    v_flex()
        .gap(px(8.0))
        .child(placeholder(px(130.0).into(), 28.0, p))
        .child(placeholder(px(150.0).into(), 11.0, p))
        .child(
            div()
                .mt(px(10.0))
                .child(placeholder(px(60.0).into(), 9.0, p)),
        )
        .child(card(p).children((0..3).map(|index| {
            h_flex()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(10.0))
                .when(index > 0, |this| this.border_t_1().border_color(p.line))
                .child(placeholder(px(16.0).into(), 16.0, p))
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(6.0))
                        .child(placeholder(relative(0.45), 10.0, p))
                        .child(placeholder(relative(0.8), 8.0, p)),
                )
                .child(placeholder(px(44.0).into(), 12.0, p))
        })))
        .into_any_element()
}

/// The chart until a computer answers: a skeleton laid out as `render_chart` draws it (title and
/// legend, the axis figures, the gridlines, two soft lines over their area and the dates), in the
/// placeholders' grey.
///
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User, of the flat grey box that stood for the chart while Usage loads ("looks good" with one change): it should be a skeleton of the real chart, shaped like the loaded one: faint title and legend dots, the y-axis label stubs and gridlines, a couple of soft placeholder lines and area in the chart body, and the x-axis date stubs, all in the same muted placeholder colour. The phone's chart placeholder (src/usage/CostView.tsx `ChartSkeleton`) matches.
pub(super) fn placeholder_chart(p: Ink) -> AnyElement {
    let (line, grey) = (p.line, p.raised);
    let plot = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            for step in 0..4 {
                let y = y0 + h * step as f32 / 3.0;
                let mut grid = gpui::PathBuilder::stroke(px(1.0));
                grid.move_to(point(px(x0), px(y)));
                grid.line_to(point(px(x0 + w), px(y)));
                if let Ok(path) = grid.build() {
                    window.paint_path(path, line);
                }
            }
            for shape in SKELETON_LINES {
                let at = |i: usize| {
                    point(
                        px(x0 + w * i as f32 / (SKELETON_POINTS - 1) as f32),
                        px(y0 + h * (1.0 - skeleton_height(shape, i))),
                    )
                };
                let mut area = gpui::PathBuilder::fill();
                area.move_to(point(px(x0), px(y0 + h)));
                for i in 0..SKELETON_POINTS {
                    area.line_to(at(i));
                }
                area.line_to(point(px(x0 + w), px(y0 + h)));
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(path, grey);
                }
                let mut stroke = gpui::PathBuilder::stroke(px(2.0));
                stroke.move_to(at(0));
                for i in 1..SKELETON_POINTS {
                    stroke.line_to(at(i));
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, line);
                }
            }
        },
    )
    .size_full();
    card(p)
        .flex_1()
        .min_w_0()
        .px(px(12.0))
        .pt(px(10.0))
        .pb(px(8.0))
        .child(
            h_flex()
                .h(px(17.0))
                .items_center()
                .gap(px(12.0))
                .child(placeholder(px(64.0).into(), 11.0, p))
                .children([40.0, 36.0, 52.0].map(|width| {
                    h_flex()
                        .gap(px(5.0))
                        .child(div().size(px(8.0)).rounded_full().bg(grey))
                        .child(placeholder(px(width).into(), 9.0, p))
                })),
        )
        .child(
            h_flex()
                .mt(px(8.0))
                .flex_1()
                .min_h(px(CHART_HEIGHT))
                .items_stretch()
                .gap(px(8.0))
                .child(
                    v_flex()
                        .h_full()
                        .w(px(44.0))
                        .flex_shrink_0()
                        .justify_between()
                        .items_end()
                        .children((0..4).map(|_| placeholder(px(28.0).into(), 8.0, p))),
                )
                .child(div().flex_1().min_w_0().h_full().child(plot)),
        )
        .child(
            h_flex()
                .mt(px(6.0))
                .ml(px(52.0))
                .justify_between()
                .children((0..3).map(|_| placeholder(px(34.0).into(), 8.0, p))),
        )
        .into_any_element()
}

/// The chart skeleton's two lines: (base height, how far it swings, how fast), each a share of
/// the plot's height across `SKELETON_POINTS` points.
const SKELETON_LINES: [(f32, f32, f32); 2] = [(0.58, 0.12, 0.55), (0.28, 0.07, 0.8)];
const SKELETON_POINTS: usize = 24;

fn skeleton_height((base, swing, pace): (f32, f32, f32), i: usize) -> f32 {
    let x = i as f32;
    base + swing * (x * pace).sin() + swing * 0.5 * (x * pace * 2.3 + 1.0).sin()
}
