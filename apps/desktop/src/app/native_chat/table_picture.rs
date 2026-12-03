//! "Copy as picture" on a table in an answer: the table drawn to a PNG for the clipboard.
//!
//! The table is written as an SVG in the transcript's own table look (semibold header, a
//! full-strength rule under it, a lighter rule under every row, no frame or column rules) and
//! drawn by resvg, the renderer the chat's diagrams use. Cells are measured with the same font
//! resvg draws them with, so long cells wrap inside a column instead of running past it.
//!
//! SEE-ALSO: apps/gpui-web/src/app/native_chat/table_picture.rs (the browser build) is the other
//! copy of this file.

use crate::app::helpers::markdown_table_csv::{table_right_aligned, table_rows};
use gpui::{Hsla, Rgba};

/// Whether this host can draw a table as a picture.
pub(super) const HAS_PICTURE: bool = true;

/// Text size, cell padding and widths, in the picture's own pixels before the 2x raster.
const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 21.0;
const CELL_X: f32 = 12.0;
const CELL_Y: f32 = 7.5;
/// The air around the table, so it does not touch the picture's edge.
const MARGIN: f32 = 16.0;
/// The widest a column grows before its cells wrap, and the widest the whole table grows.
const MAX_COLUMN: f32 = 360.0;
const MAX_TABLE: f32 = 1100.0;
const SCALE: f32 = 2.0;

/// The colours the picture is drawn in: the chat's own, as it looks on screen.
#[derive(Clone, Copy)]
pub(super) struct PictureColors {
    pub(super) background: Hsla,
    pub(super) text: Hsla,
    pub(super) head: Hsla,
    pub(super) rule: Hsla,
}

/// `#rrggbb` and its opacity, for an SVG attribute pair.
fn hex(color: Hsla) -> (String, f32) {
    let rgba: Rgba = color.into();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    (
        format!(
            "#{:02x}{:02x}{:02x}",
            channel(rgba.r),
            channel(rgba.g),
            channel(rgba.b)
        ),
        rgba.a.clamp(0.0, 1.0),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The font stack the picture is drawn in: the chat's font when this computer has it installed,
/// then the system's sans-serif faces.
fn font_family(font: &str) -> String {
    let font = font.trim();
    let mut stack = String::new();
    if !font.is_empty() && !font.starts_with('.') {
        stack.push_str(&format!("'{}', ", font.replace('\'', "")));
    }
    stack.push_str("'Helvetica Neue', Helvetica, Arial, sans-serif");
    stack
}

/// The width of every distinct word (and of one space) in `font`, at the header's weight or the
/// body's: one SVG with each as its own text element, laid out by usvg once.
fn measure(
    words: &[String],
    family: &str,
    bold: bool,
) -> Option<std::collections::HashMap<String, f32>> {
    let weight = if bold { 600 } else { 400 };
    let mut svg =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">"#);
    // "x x" minus "xx" is one space, which a text box alone trims away.
    let probes: Vec<&str> = ["x x", "xx"]
        .into_iter()
        .chain(words.iter().map(String::as_str))
        .collect();
    for (index, word) in probes.iter().enumerate() {
        svg.push_str(&format!(
            r#"<text id="w{index}" x="0" y="20" font-family="{}" font-size="{FONT_SIZE}" font-weight="{weight}" xml:space="preserve">{}</text>"#,
            escape(family),
            escape(word)
        ));
    }
    svg.push_str("</svg>");
    let tree = crate::app::native_docs::blocks::svg_tree(&svg)?;
    let width = |index: usize| match tree.node_by_id(&format!("w{index}")) {
        Some(resvg::usvg::Node::Text(text)) => text.bounding_box().width(),
        _ => 0.0,
    };
    let space = (width(0) - width(1)).max(FONT_SIZE * 0.25);
    let mut widths = std::collections::HashMap::new();
    widths.insert(" ".to_string(), space);
    for (index, word) in words.iter().enumerate() {
        widths.insert(word.clone(), width(index + 2));
    }
    Some(widths)
}

/// A cell's words broken into lines no wider than `limit`; a single word wider than that keeps
/// its own line.
fn wrap(cell: &str, limit: f32, widths: &std::collections::HashMap<String, f32>) -> Vec<String> {
    let space = widths.get(" ").copied().unwrap_or(FONT_SIZE * 0.25);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.0;
    for word in cell.split_whitespace() {
        let word_width = widths.get(word).copied().unwrap_or(0.0);
        if !current.is_empty() && current_width + space + word_width > limit {
            lines.push(std::mem::take(&mut current));
            current_width = 0.0;
        }
        if !current.is_empty() {
            current.push(' ');
            current_width += space;
        }
        current.push_str(word);
        current_width += word_width;
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn line_width(line: &str, widths: &std::collections::HashMap<String, f32>) -> f32 {
    let space = widths.get(" ").copied().unwrap_or(FONT_SIZE * 0.25);
    let words: Vec<&str> = line.split_whitespace().collect();
    words
        .iter()
        .map(|word| widths.get(*word).copied().unwrap_or(0.0))
        .sum::<f32>()
        + space * words.len().saturating_sub(1) as f32
}

/// The table at `source` as an SVG, or `None` when it has no rows.
fn table_svg(source: &str, colors: PictureColors, font: &str) -> Option<String> {
    let rows = table_rows(source);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.is_empty() || columns == 0 {
        return None;
    }
    let family = font_family(font);
    let words = |cells: &[Vec<String>]| {
        let mut list: Vec<String> = cells
            .iter()
            .flatten()
            .flat_map(|cell| cell.split_whitespace().map(str::to_owned))
            .collect();
        list.sort();
        list.dedup();
        list
    };
    let head_widths = measure(&words(&rows[..1]), &family, true)?;
    let body_widths = measure(&words(&rows[1..]), &family, false)?;
    let widths_for = |row: usize| if row == 0 { &head_widths } else { &body_widths };

    // Each column as wide as its widest unwrapped cell, capped; then the whole table capped by
    // shrinking the widest columns first.
    let mut column_widths = vec![0.0f32; columns];
    for (row_index, row) in rows.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            let natural = line_width(cell, widths_for(row_index));
            column_widths[column] = column_widths[column].max(natural.min(MAX_COLUMN));
        }
    }
    let total = |widths: &[f32]| widths.iter().map(|width| width + CELL_X * 2.0).sum::<f32>();
    while total(&column_widths) > MAX_TABLE {
        let Some((widest, width)) = column_widths
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            break;
        };
        if width <= 80.0 {
            break;
        }
        column_widths[widest] = (width - (total(&column_widths) - MAX_TABLE)).max(80.0);
    }

    let right = table_right_aligned(source);
    let (background, _) = hex(colors.background);
    let (text, _) = hex(colors.text);
    let (head, _) = hex(colors.head);
    let (rule, rule_alpha) = hex(colors.rule);
    let table_width = total(&column_widths);
    let width = table_width + MARGIN * 2.0;
    let mut body = String::new();
    let mut y = MARGIN;
    for (row_index, row) in rows.iter().enumerate() {
        let widths = widths_for(row_index);
        let wrapped: Vec<Vec<String>> = (0..columns)
            .map(|column| {
                wrap(
                    row.get(column).map(String::as_str).unwrap_or_default(),
                    column_widths[column],
                    widths,
                )
            })
            .collect();
        let lines = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let row_height = lines as f32 * LINE_HEIGHT + CELL_Y * 2.0;
        let mut x = MARGIN;
        for (column, cell_lines) in wrapped.iter().enumerate() {
            let align_right = right.get(column) == Some(&true);
            let (anchor, text_x) = if align_right {
                ("end", x + CELL_X + column_widths[column])
            } else {
                ("start", x + CELL_X)
            };
            for (line_index, line) in cell_lines.iter().enumerate() {
                // The baseline sits where a 21px line puts a 14px face's: about 0.72 of the line.
                let baseline = y + CELL_Y + line_index as f32 * LINE_HEIGHT + LINE_HEIGHT * 0.72;
                body.push_str(&format!(
                    r#"<text x="{text_x:.1}" y="{baseline:.1}" text-anchor="{anchor}" fill="{}" font-weight="{}" xml:space="preserve">{}</text>"#,
                    if row_index == 0 { &head } else { &text },
                    if row_index == 0 { 600 } else { 400 },
                    escape(line)
                ));
            }
            x += column_widths[column] + CELL_X * 2.0;
        }
        y += row_height;
        // A full-strength rule under the header, a lighter one under every body row but the last.
        if row_index == 0 || row_index + 1 < rows.len() {
            let opacity = if row_index == 0 {
                rule_alpha
            } else {
                rule_alpha * 0.6
            };
            body.push_str(&format!(
                r#"<rect x="{MARGIN}" y="{:.1}" width="{table_width:.1}" height="1" fill="{rule}" fill-opacity="{opacity:.3}"/>"#,
                y - 1.0
            ));
        }
    }
    let height = y + MARGIN;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}"><rect width="100%" height="100%" rx="10" fill="{background}"/><g font-family="{}" font-size="{FONT_SIZE}">{body}</g></svg>"#,
        escape(&family)
    ))
}

/// The table at `source` as PNG bytes at twice its size, or `None` when it cannot be drawn.
/// Runs off the UI thread.
pub(super) fn table_png(source: &str, colors: PictureColors, font: &str) -> Option<Vec<u8>> {
    let svg = table_svg(source, colors, font)?;
    let tree = crate::app::native_docs::blocks::svg_tree(&svg)?;
    let size = tree.size();
    let width = (size.width() * SCALE).ceil().max(1.0) as u32;
    let height = (size.height() * SCALE).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(SCALE, SCALE),
        &mut pixmap.as_mut(),
    );
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        rgba.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    let image = image::RgbaImage::from_raw(width, height, rgba)?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}
