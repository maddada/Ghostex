//! Pictures: one, two side by side, a gallery, a recording, numbered marks, frames and colours.

use serde_json::Value;

use super::{attr, esc, field, flag, line, list, need, rows_of, word, Draw, Drawn, Part};

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "picture",
        group: "Pictures",
        what: "One picture. For two of the same thing use before_after, for more a gallery.",
        fields: "\"picture\" (a file, or an https address), \"alt\" (what it shows, for a reader who can't see it), \"caption\" and \"wide\" (true: wider than the text).",
        example: r#"{"picture": "example.png", "alt": "The list with the pin button", "caption": "The pin button in the list"}"#,
        css: &[],
        js: &[],
        draw: picture,
    },
    Part {
        name: "before_after",
        group: "Pictures",
        what: "Two or three pictures side by side, under each other on a phone.",
        fields: "A list of {\"picture\", \"caption\"}.",
        example: r#"[{"picture": "example.png", "caption": "Before"}, {"picture": "example.png", "caption": "After"}]"#,
        css: &[include_str!("look/before_after.css")],
        js: &[],
        draw: before_after,
    },
    Part {
        name: "gallery",
        group: "Pictures",
        what: "Many pictures (and videos): swipe, arrows, small ones below, all at once. They load when they are looked at.",
        fields: "A list of files, or of {\"picture\" or \"video\", \"name\"}. Or {\"pictures\": that list, \"wide\": true, \"shape\": \"9/16\" (width/height of the stage, for phone pictures)}.\nTo let the reader choose between pictures use \"options\".",
        example: r#"[{"picture": "example.png", "name": "Start screen"}, {"picture": "example.png", "name": "Settings"}, {"picture": "example.png", "name": "Search"}]"#,
        css: &[include_str!("look/gallery.css")],
        js: &[include_str!("look/gallery.js")],
        draw: gallery,
    },
    Part {
        name: "video",
        group: "Pictures",
        what: "A recording with Ghostex's player.",
        fields: "\"video\" (an MP4, MOV, WebM or Ogg file) and \"caption\". Keep a recording short and without sound that matters.",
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
        fields: "\"kind\" (\"phone\" or \"window\"), \"picture\", \"alt\" and \"caption\". Or a list of a window and a phone, which stand together.",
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

/// A picture here never becomes a choice of a question below it (`data-gx-no-pick`).
fn picture(draw: &mut Draw, value: &Value) -> Drawn {
    let picture = draw
        .media
        .picture(&need(value, "picture", "the picture's file")?)?;
    let alt = field(value, "alt")
        .or_else(|| field(value, "caption"))
        .unwrap_or_default();
    Ok(banded(
        value,
        format!(
            "<figure class=\"gx-figure\" data-gx-no-pick>{}{}</figure>",
            picture.img(&alt),
            caption(value)
        ),
    ))
}

fn before_after(draw: &mut Draw, value: &Value) -> Drawn {
    let pictures = list(value, "before_after")?;
    if !(2..=3).contains(&pictures.len()) {
        return Err(
            "\"before_after\" holds two or three pictures; use a \"gallery\" for more.".to_string(),
        );
    }
    let mut html = String::new();
    for one in pictures {
        let words = need(one, "caption", "the words under the picture")?;
        let picture = draw
            .media
            .picture(&need(one, "picture", "the picture's file")?)?;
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
        let (inside, small) = if let Some(film) = field(one, "video") {
            (draw.media.video(&film)?, None)
        } else {
            let written =
                word(one).map_or_else(|| need(one, "picture", "the picture's file"), Ok)?;
            let picture = draw.media.picture(&written)?;
            (picture.img(&alt), picture.small)
        };
        let small = small
            .map(|small| format!(" data-small=\"{}\"", attr(&small)))
            .unwrap_or_default();
        html.push_str(&format!(
            "<figure data-name=\"{}\"{small}>{inside}</figure>",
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

fn video(draw: &mut Draw, value: &Value) -> Drawn {
    let film = draw
        .media
        .video(&need(value, "video", "the recording's file")?)?;
    Ok(format!(
        "<figure class=\"gx-figure\" data-gx-no-pick>{film}{}</figure>",
        caption(value)
    ))
}

fn marks(draw: &mut Draw, value: &Value) -> Drawn {
    let picture = draw
        .media
        .picture(&need(value, "picture", "the picture's file")?)?;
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
        let picture = draw
            .media
            .picture(&need(value, "picture", "the picture's file")?)?;
        let alt = field(value, "alt")
            .or_else(|| field(value, "caption"))
            .unwrap_or_default();
        Ok(format!(
            "<div class=\"gx-device\" data-kind=\"{kind}\">{}</div>",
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
