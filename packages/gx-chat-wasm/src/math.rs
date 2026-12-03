//! Maths formulas for the phone's chat (`typesetMath` on the core page): one LaTeX formula typeset
//! by RaTeX, the engine the desktop chat and Docs use (apps/desktop/src/app/native_chat/math_render.rs),
//! as an SVG whose glyphs are outline paths, so the phone draws it with react-native-svg and needs no
//! maths fonts (apps/mobile/app/src/chat/native/transcript/markdown/MathFormula.tsx).
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! The user picked maths on the phone too (Q5876, "both"), formulas inside sentences and on their own line (Q5873, "both"). The phone's chat runs this core already, so formulas are typeset here and ride the over-the-air update with it, rather than in a new phone library.

use serde_json::{json, Value};

/// Logical pixels of air around a formula, so italic overhangs are not clipped.
const PAD: f64 = 2.0;

/// `{"latex", "display", "fontSize", "color": "#rrggbb"}` in; `{"ok": {"svg", "width", "height",
/// "baseline"}}` out (logical pixels, `baseline` measured from the top), or `{"error": {"message"}}`
/// when the formula cannot be read, which the phone shows as written.
pub fn typeset(arguments: &str) -> String {
    match typeset_value(arguments) {
        Ok(answer) => json!({ "ok": answer }).to_string(),
        Err(message) => json!({ "error": { "message": message } }).to_string(),
    }
}

fn typeset_value(arguments: &str) -> Result<Value, String> {
    let arguments: Value = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
    let latex = arguments["latex"].as_str().unwrap_or_default().trim();
    if latex.is_empty() {
        return Err("empty formula".to_owned());
    }
    let display = arguments["display"].as_bool().unwrap_or(false);
    let font_size = arguments["fontSize"]
        .as_f64()
        .unwrap_or(16.0)
        .clamp(4.0, 200.0);
    // A formula inside a sentence is set in text style (smaller fractions and limits), one on its
    // own line in display style, as the desktop does.
    let source = if display {
        latex.to_owned()
    } else {
        format!("\\textstyle {latex}")
    };
    let nodes = ratex_parser::parse(&source).map_err(|error| format!("{error:?}"))?;
    let options = ratex_layout::LayoutOptions {
        color: color(arguments["color"].as_str().unwrap_or("#000000")),
        ..Default::default()
    };
    let laid_out = ratex_layout::layout(&nodes, &options);
    let list = ratex_layout::to_display_list(&laid_out);
    let svg = ratex_svg::render_to_svg(
        &list,
        &ratex_svg::SvgOptions {
            font_size,
            padding: PAD,
            embed_glyphs: true,
            ..Default::default()
        },
    );
    let (width, height) = view_box(&svg).ok_or("no size")?;
    Ok(json!({
        "svg": svg,
        "width": width,
        "height": height,
        "baseline": PAD + laid_out.height * font_size,
    }))
}

/// `#rrggbb` as a RaTeX colour; black for anything else.
fn color(hex: &str) -> ratex_types::Color {
    let channel = |range: std::ops::Range<usize>| {
        hex.get(range)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .map(|value| f32::from(value) / 255.0)
    };
    match (
        hex.len() == 7 && hex.starts_with('#'),
        channel(1..3),
        channel(3..5),
        channel(5..7),
    ) {
        (true, Some(r), Some(g), Some(b)) => ratex_types::Color::rgb(r, g, b),
        _ => ratex_types::Color::BLACK,
    }
}

/// The width and height `ratex_svg` wrote on the SVG's `viewBox="0 0 w h"`.
fn view_box(svg: &str) -> Option<(f64, f64)> {
    let start = svg.find("viewBox=\"0 0 ")? + "viewBox=\"0 0 ".len();
    let end = start + svg[start..].find('"')?;
    let mut numbers = svg[start..end].split_whitespace().map(str::parse::<f64>);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

#[cfg(test)]
mod tests {
    use super::{color, view_box};

    #[test]
    fn reads_the_view_box() {
        assert_eq!(
            view_box(r#"<svg xmlns="x" viewBox="0 0 12.5 30" width="12.5pt">"#),
            Some((12.5, 30.0))
        );
    }

    #[test]
    fn reads_hex_colours() {
        assert_eq!(color("#ff0000").r, 1.0);
        assert_eq!(color("red").r, 0.0);
    }
}
