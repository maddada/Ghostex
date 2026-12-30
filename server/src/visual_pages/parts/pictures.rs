//! Pictures: one, two side by side, a gallery, a recording, numbered marks, frames and colours.

use serde_json::Value;

use super::{
    across, attr, esc, field, flag, line, list, named, need, rows_of, width, Draw, Drawn, Part,
    THUMB_CSS, THUMB_JS,
};

pub(super) const TALL_JS: &str = include_str!("look/tall.js");
const PAIR_CSS: &str = include_str!("look/before_after.css");

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "picture",
        group: "Pictures",
        what: "One picture. For two of the same thing use before_after, for more a gallery.",
        fields: "\"picture\" (a file, or an https address), \"alt\" (what it shows, for a reader who can't see it), \"caption\", \"wide\" (true: wider than the text), \"width\" (pixels, to show it smaller), \"height\" (pixels: a taller picture, such as a whole screen, scrolls inside) and \"at\" (0 to 100: how far down it is opened then, in percent).",
        example: r#"{"picture": "example.png", "alt": "The list with the pin button", "caption": "The pin button in the list"}"#,
        css: &[],
        js: &[TALL_JS],
        draw: picture,
    },
    Part {
        name: "before_after",
        group: "Pictures",
        what: "Two to four pictures side by side, under each other on a phone.",
        fields: "A list of {\"picture\", \"caption\"}.",
        example: r#"[{"picture": "example.png", "caption": "Before"}, {"picture": "example.png", "caption": "After"}]"#,
        css: &[PAIR_CSS],
        js: &[],
        draw: before_after,
    },
    Part {
        name: "gallery",
        group: "Pictures",
        what: "Many pictures (and videos): swipe, arrows, small ones below, all at once. They load when they are looked at.",
        fields: "A list of files, or of {\"picture\" or \"video\", \"name\" (or \"caption\")}. Or {\"pictures\": that list, \"wide\": true, \"shape\": \"9/16\" (width/height of the stage, for phone pictures), \"grid\": true (all of them at once, each with its name below) and \"across\": 1 to 4 in a row of the grid}.\nTo let the reader choose between pictures use \"options\".",
        example: r#"[{"picture": "example.png", "name": "Start screen"}, {"picture": "example.png", "name": "Settings"}, {"picture": "example.png", "name": "Search"}]"#,
        css: &[include_str!("look/gallery.css"), THUMB_CSS],
        js: &[THUMB_JS, include_str!("look/gallery.js")],
        draw: gallery,
    },
    Part {
        name: "video",
        group: "Pictures",
        what: "A recording with Ghostex's player.",
        fields: "\"video\" (an MP4, MOV, WebM or Ogg file), \"caption\", \"wide\" (true) and \"width\" (pixels). Keep a recording short and without sound that matters.",
        example: r#"{"video": "https://example.com/pinning.mp4", "caption": "Pinning a chat"}"#,
        css: &[],
        js: &[],
        draw: video,
    },
    Part {
        name: "marks",
        group: "Pictures",
        what: "Numbers on a picture, and what each one means below it.",
        fields: "\"picture\", \"alt\" and \"marks\" (a list of [across, down, text], both in percent of the picture from its top left).",
        example: r#"{"picture": "example.png", "alt": "The list", "marks": [[30, 62, "The pin button"], [72, 38, "The pinned chat"]]}"#,
        css: &[include_str!("look/marks.css")],
        js: &[],
        draw: marks,
    },
    Part {
        name: "device",
        group: "Pictures",
        what: "A phone or a window drawn round a picture, so everybody sees at once what it is.",
        fields: "\"kind\" (\"phone\" or \"window\"), \"picture\", \"alt\", \"caption\" and \"width\" (pixels: a phone is small without it). Or a list of a window and a phone, which stand together.\nA phone with your own drawing in it: \"try\" with \"html\" and \"screens\": [\"phone\"].",
        example: r#"[{"kind": "window", "picture": "example.png", "alt": "On the computer"}, {"kind": "phone", "picture": "example.png", "alt": "On the phone"}]"#,
        css: &[include_str!("look/device.css")],
        js: &[],
        draw: device,
    },
    Part {
        name: "colours",
        group: "Pictures",
        what: "Colours beside each other with their names and values.",
        fields: "A list of [name, value], the value as #rgb or #rrggbb.",
        example: r##"[["Sea", "#2f6f8f"], ["Sand", "#d9c38f"], ["Cliff", "#9c5b3c"]]"##,
        css: &[include_str!("look/colours.css")],
        js: &[],
        draw: colours,
    },
];

fn caption(value: &Value) -> String {
    field(value, "caption")
        .map(|caption| format!("<figcaption>{}</figcaption>", line(&caption)))
        .unwrap_or_default()
}

/// Puts what `value` asks to be wide into the page's wide band.
pub(super) fn banded(value: &Value, html: String) -> String {
    if flag(value, "wide") {
        format!("<gx-wide>{html}</gx-wide>")
    } else {
        html
    }
}

/// `style` with the width asked for, in the middle of its place.
fn narrow(value: &Value) -> Drawn {
    Ok(width(value)?
        .map(|width| format!(" style=\"max-width:{width}px;margin-inline:auto\""))
        .unwrap_or_default())
}

/// A picture here never becomes a choice of a question below it (`data-gx-no-pick`).
fn picture(draw: &mut Draw, value: &Value) -> Drawn {
    let picture = draw.picture(&named(value, "picture", "the picture's file")?)?;
    let alt = field(value, "alt")
        .or_else(|| field(value, "caption"))
        .unwrap_or_default();
    let mut image = picture.img(&alt);
    if let Some(height) = value.get("height") {
        let height = height
            .as_u64()
            .filter(|height| (80..=4000).contains(height))
            .ok_or("\"height\" is a number of pixels, such as 340.")?;
        let at = match value.get("at") {
            None => 0.0,
            Some(at) => at
                .as_f64()
                .filter(|at| (0.0..=100.0).contains(at))
                .ok_or("\"at\" is a number from 0 to 100.")?,
        };
        draw.style(include_str!("look/tall.css"));
        image = format!(
            "<div class=\"gx-p-tall\" style=\"max-height:{height}px\" data-at=\"{at}\" tabindex=\"0\" role=\"group\" aria-label=\"Picture, scrolls\">{image}</div>"
        );
    }
    Ok(banded(
        value,
        format!(
            "<figure class=\"gx-figure\"{} data-gx-no-pick>{image}{}</figure>",
            narrow(value)?,
            caption(value)
        ),
    ))
}

fn before_after(draw: &mut Draw, value: &Value) -> Drawn {
    let pictures = list(value, "before_after")?;
    if !(2..=4).contains(&pictures.len()) {
        return Err(
            "\"before_after\" holds two to four pictures; use a \"gallery\" for more.".to_string(),
        );
    }
    let mut html = String::new();
    for one in pictures {
        let words = need(one, "caption", "the words under the picture")?;
        let picture = draw.picture(&need(one, "picture", "the picture's file")?)?;
        html.push_str(&format!(
            "<figure>{}{}</figure>",
            picture.img(&words),
            caption(one)
        ));
    }
    Ok(format!(
        "<div class=\"gx-p-pair\" data-gx-no-pick>{html}</div>"
    ))
}

fn gallery(draw: &mut Draw, value: &Value) -> Drawn {
    let pictures = list(value.get("pictures").unwrap_or(value), "gallery")?;
    if flag(value, "grid") {
        return grid(draw, value, pictures);
    }
    if value.get("across").is_some() {
        return Err("\"across\" is for a \"grid\": true.".to_string());
    }
    let shape = match field(value, "shape") {
        None => String::new(),
        Some(shape) => {
            let sides = shape
                .split_once('/')
                .and_then(|(width, height)| {
                    Some((
                        width.trim().parse::<u32>().ok()?,
                        height.trim().parse::<u32>().ok()?,
                    ))
                })
                .filter(|(width, height)| (1..=100).contains(width) && (1..=100).contains(height))
                .ok_or("\"shape\" is a width and a height, such as \"16/9\" or \"9/16\".")?;
            format!(" style=\"--gx-gallery-ratio:{}/{}\"", sides.0, sides.1)
        }
    };
    let mut html = String::new();
    for (at, one) in pictures.iter().enumerate() {
        let name = field(one, "name").or_else(|| field(one, "caption"));
        let alt = name
            .clone()
            .unwrap_or_else(|| format!("Picture {}", at + 1));
        let inside = if let Some(film) = field(one, "video") {
            draw.media.video(&film)?
        } else {
            draw.picture(&named(one, "picture", "the picture's file")?)?
                .waiting(&alt)
        };
        html.push_str(&format!(
            "<figure data-name=\"{}\">{inside}</figure>",
            attr(&name.unwrap_or_default())
        ));
    }
    Ok(banded(
        value,
        format!(
            "<div class=\"gx-gallery\"{shape} data-gx-no-pick><div class=\"gx-gallery-stage\"><div class=\"gx-gallery-track\">{html}</div></div></div>"
        ),
    ))
}

/// All pictures at once. Each still opens large.
fn grid(draw: &mut Draw, value: &Value, pictures: &[Value]) -> Drawn {
    draw.style(PAIR_CSS);
    let mut html = String::new();
    for (at, one) in pictures.iter().enumerate() {
        let name = field(one, "name").or_else(|| field(one, "caption"));
        let inside = if let Some(film) = field(one, "video") {
            draw.media.video(&film)?
        } else {
            let alt = name
                .clone()
                .unwrap_or_else(|| format!("Picture {}", at + 1));
            draw.picture(&named(one, "picture", "the picture's file")?)?
                .img(&alt)
        };
        let below = name
            .map(|name| format!("<figcaption>{}</figcaption>", line(&name)))
            .unwrap_or_default();
        html.push_str(&format!("<figure>{inside}{below}</figure>"));
    }
    let least = match across(value)?.unwrap_or(if pictures.len() == 2 { 2 } else { 3 }) {
        1 => 700,
        2 => 260,
        3 => 180,
        _ => 130,
    };
    Ok(banded(
        value,
        format!(
            "<div class=\"gx-p-pair\" style=\"--gx-p-pic:{least}px\" data-gx-no-pick>{html}</div>"
        ),
    ))
}

fn video(draw: &mut Draw, value: &Value) -> Drawn {
    let film = draw
        .media
        .video(&named(value, "video", "the recording's file")?)?;
    Ok(banded(
        value,
        format!(
            "<figure class=\"gx-figure\"{} data-gx-no-pick>{film}{}</figure>",
            narrow(value)?,
            caption(value)
        ),
    ))
}

fn marks(draw: &mut Draw, value: &Value) -> Drawn {
    let picture = draw.picture(&need(value, "picture", "the picture's file")?)?;
    let marks = rows_of::<3>(value.get("marks").unwrap_or(&Value::Null), "marks")?;
    let (mut dots, mut texts) = (String::new(), String::new());
    for (at, [across, down, text]) in marks.iter().enumerate() {
        let percent = |side: &str| {
            side.trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .filter(|side| (0.0..=100.0).contains(side))
                .ok_or("\"marks\": across and down are numbers from 0 to 100, in percent of the picture.")
        };
        dots.push_str(&format!(
            "<i style=\"--x:{}%;--y:{}%\">{}</i>",
            percent(across)?,
            percent(down)?,
            at + 1
        ));
        texts.push_str(&format!("<li>{}</li>", line(text)));
    }
    Ok(format!(
        "<div class=\"gx-marks\" data-gx-no-pick><div>{}{dots}</div><ol>{texts}</ol></div>",
        picture.img(&field(value, "alt").unwrap_or_default())
    ))
}

fn device(draw: &mut Draw, value: &Value) -> Drawn {
    let one = |draw: &mut Draw, value: &Value| -> Drawn {
        let kind = need(value, "kind", "\"phone\" or \"window\"")?;
        if !matches!(kind.as_str(), "phone" | "window") {
            return Err("\"kind\" is \"phone\" or \"window\".".to_string());
        }
        let picture = draw.picture(&need(value, "picture", "the picture's file")?)?;
        let alt = field(value, "alt")
            .or_else(|| field(value, "caption"))
            .unwrap_or_default();
        let size = width(value)?
            .map(|width| format!(" data-own style=\"--gx-device:{width}px\""))
            .unwrap_or_default();
        Ok(format!(
            "<div class=\"gx-device\" data-kind=\"{kind}\"{size}>{}</div>",
            picture.img(&alt)
        ))
    };
    if let Some(both) = value.as_array() {
        let kinds: Vec<_> = both.iter().filter_map(|one| field(one, "kind")).collect();
        if kinds != ["window", "phone"] {
            return Err("\"device\" as a list is a window and then a phone.".to_string());
        }
        let html = both
            .iter()
            .map(|device| one(draw, device))
            .collect::<Result<String, _>>()?;
        return Ok(format!(
            "<div class=\"gx-devices\" data-gx-no-pick>{html}</div>"
        ));
    }
    Ok(format!(
        "<figure class=\"gx-figure\" data-gx-no-pick>{}{}</figure>",
        one(draw, value)?,
        caption(value)
    ))
}

fn colours(_: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    for [name, colour] in rows_of::<2>(value, "colours")? {
        let hex = colour.strip_prefix('#').unwrap_or_default();
        if !matches!(hex.len(), 3 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("\"{colour}\" is not a colour such as #2f6f8f."));
        }
        html.push_str(&format!(
            "<div style=\"--c:{colour}\"><b>{}</b>{colour}</div>",
            esc(&name)
        ));
    }
    Ok(format!("<div class=\"gx-colours\">{html}</div>"))
}
