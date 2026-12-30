//! Drawings: the canvas for an agent's own markup, a drawing to try on both screens, a flow, a chat
//! and a working example.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3767): a mockup that is wider than the screen "should open as real size but i want toggle button somewhere to shrink it", on phones and computers. Q3790: in a bar on top, "just a toggle button like the one in C" (one round button).
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! A canvas is a sandboxed frame: whatever an agent draws in it can neither leave its borders nor change the page around it, and it tells the page how much room it needs (look/canvas_inside.html). Drawings of a Try it share one state, kept outside of them, so a press on the phone also shows on the computer.

use serde_json::{json, Value};

use super::{
    attr, esc, field, field_lines, flag, line, list, need, pictures::banded, script_json, Draw,
    Drawn, Part, THUMB_CSS, THUMB_JS,
};

const CANVAS_CSS: &str = include_str!("look/canvas.css");
const CANVAS_JS: &str = include_str!("look/canvas.js");
const TRY_CSS: &str = include_str!("look/tryit.css");
const TRY_JS: &str = include_str!("look/tryit.js");
/// What every drawing has inside its frame: its size told to the page, and presses without a script.
const INSIDE: &str = concat!(
    include_str!("look/canvas_inside.html"),
    include_str!("look/states_inside.html")
);

pub(super) const PARTS: &[Part] = &[
    Part {
        name: "canvas",
        group: "Drawings",
        what: "Your own drawing: a mockup, a diagram, a graph of a special kind. It can't break the page, and a wide one scrolls or shrinks.",
        fields: "\"html\" (your markup with its own <style> and, if you need one, <script>; or the path of an .html or .svg file), \"name\" (shown above it), \"wide\" (true: wider than the text), \"min\" (the width in pixels it needs at least), \"phone\" (true: it has a phone version, such as a website, so \"min\" isn't used on a phone), \"height\" (pixels: a taller drawing scrolls inside then, such as a whole website), \"theme\" (\"dark\" or \"light\" whatever the page is, or \"both\": one below the other) and \"switches\" (as in \"try\": the reader's switches above it).\nDraw it at its real size and don't scale it yourself. The page's colours are there by name, right in dark and light: --gx-fg, --gx-muted, --gx-surface, --gx-raised, --gx-line, --gx-accent, --gx-good, --gx-warn, --gx-bad and --chart-1 to --chart-6. In it, data-show=\"step=asked\" shows an element only then, data-go=\"step=asked\" sets it on a press, data-on=\"step=asked\" makes a button look pressed then, data-after=\"5 step=ready\" sets it after 5 seconds.",
        example: r#"{"name": "The new list", "html": "<style>.row{padding:10px 14px;border:1px solid #8886;border-radius:10px;width:420px}</style><div class=\"row\">Fix the login bug</div>"}"#,
        css: &[CANVAS_CSS, THUMB_CSS],
        js: &[THUMB_JS, CANVAS_JS, TRY_JS],
        draw: canvas,
    },
    Part {
        name: "try",
        group: "Drawings",
        what: "One card or drawing to try out, on a computer and a phone side by side, with switches that change both.",
        fields: "\"switches\" (a list of {\"name\", \"values\", \"clears\"}: the reader's switches above it; \"clears\" lists what goes back to nothing when one is pressed) and \"parts\" (or \"html\", as in \"canvas\"). \"screens\": [\"phone\"] or [\"computer\"] shows only one.\nA part here can have \"when\" beside it: {\"text\": \"Hallo\", \"when\": \"Language=Deutsch\"}. An \"item\" can have \"buttons\", \"says\" and \"fold\" here (`ghostex visual parts item`). A question in it is only shown, never sent: ask below it.",
        example: r#"{"switches": [{"name": "Language", "values": ["English", "Deutsch"]}], "parts": [{"text": "The page is ready.", "when": "Language=English"}, {"text": "Die Seite ist fertig.", "when": "Language=Deutsch"}]}"#,
        css: &[CANVAS_CSS, THUMB_CSS, TRY_CSS],
        js: &[THUMB_JS, CANVAS_JS, TRY_JS],
        draw: try_it,
    },
    Part {
        name: "flow",
        group: "Drawings",
        what: "Steps in boxes with arrows between them. On a phone it scrolls sideways.",
        fields: "A list of [name, text], two to eight. For branches draw your own in a \"canvas\".",
        example: r#"[["Turn", "The phone turns"], ["Keep", "The text is saved"], ["Show", "The text is back"]]"#,
        css: &[include_str!("look/flow.css"), THUMB_CSS],
        js: &[THUMB_JS],
        draw: flow,
    },
    Part {
        name: "chat",
        group: "Drawings",
        what: "What somebody wrote, as bubbles: how an agent talks, what a reporter said.",
        fields: "A list of {\"from\", \"text\"}; \"me\": true puts a bubble on the right.",
        example: r#"[{"from": "Lena", "text": "My note is gone after I turned the phone."}, {"text": "Found it. The repair is in the next version.", "me": true}]"#,
        css: &[include_str!("look/chat.css")],
        js: &[],
        draw: chat,
    },
    Part {
        name: "example",
        group: "Drawings",
        what: "A working example that follows the answers on the page (`ghostex visual guide forms`).",
        fields: "\"html\", \"script\" (code, or the path of a .js file) and \"screens\" (names of its screens). Its Restart button shows once the script has `ghostex.example.onRestart(…)`, its screens once it has `onScreen`. For a drawing that only shows something use \"canvas\" or \"try\".",
        example: r#"{"html": "<p id=\"said\">Nothing pressed yet</p>", "script": "document.getElementById('said').textContent='Ready';"}"#,
        css: &[],
        js: &[],
        draw: example,
    },
];

/// `own` is what a drawing asked for by itself: its least width, its height, its look.
fn frame(name: &str, label: &str, own: &str, inside: Option<&str>) -> String {
    let document = inside
        .map(|markup| {
            format!(
                " srcdoc=\"{}\"",
                attr(&format!(
                    "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">{INSIDE}</head><body>{markup}</body></html>"
                ))
            )
        })
        .unwrap_or_default();
    format!(
        "<div class=\"gx-canvas\" data-name=\"{}\"{own} data-gx-no-pick><div class=\"gx-canvas-view\"><iframe title=\"{}\" sandbox=\"allow-scripts\"{document}></iframe></div></div>",
        attr(name),
        attr(label)
    )
}

pub(super) fn canvas(draw: &mut Draw, value: &Value) -> Drawn {
    let markup = draw.media.markup(&need(
        value,
        "html",
        "the markup of your drawing, or its file",
    )?)?;
    let name = field(value, "name").unwrap_or_default();
    let label = if name.is_empty() { "Drawing" } else { &name };
    let mut own = String::new();
    for (key, least, most) in [("min", 1, 8000), ("height", 80, 4000)] {
        if let Some(size) = value.get(key) {
            let size = size
                .as_u64()
                .filter(|size| *size >= least)
                .ok_or_else(|| format!("\"{key}\" is a number of pixels, {least} or more."))?;
            own.push_str(&format!(" data-{key}=\"{}\"", size.min(most)));
        }
    }
    if value.get("phone") == Some(&Value::Bool(true)) {
        own.push_str(" data-phone");
    }
    let looks: &[&str] = match field(value, "theme").as_deref() {
        None => &[""],
        Some("dark") => &[" data-theme=\"dark\""],
        Some("light") => &[" data-theme=\"light\""],
        Some("both") => &[" data-theme=\"dark\"", " data-theme=\"light\""],
        Some(_) => return Err("\"theme\" is \"dark\", \"light\" or \"both\".".to_string()),
    };
    let frames = looks
        .iter()
        .enumerate()
        .map(|(at, look)| {
            let name = if at == 0 { name.as_str() } else { "" };
            frame(name, label, &format!("{own}{look}"), Some(&markup))
        })
        .collect::<String>();
    let switches = switches(value)?;
    // Drawings that share one state, and the switches that change it, stand in one frame (look/tryit.js).
    let html = if looks.len() > 1 || !switches.is_empty() {
        draw.style(TRY_CSS);
        format!(
            "<div class=\"gx-try gx-p-set\" data-switches=\"{}\" data-gx-no-pick>{frames}</div>",
            attr(&Value::Array(switches).to_string())
        )
    } else {
        frames
    };
    Ok(banded(value, html))
}

/// The reader's switches above a drawing.
pub(super) fn switches(value: &Value) -> Result<Vec<Value>, String> {
    let mut switches = Vec::new();
    for switch in value
        .get("switches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let values = field_lines(switch, "values");
        if values.len() < 2 {
            return Err("\"switches\": each one needs at least two \"values\".".to_string());
        }
        switches.push(json!({
            "name": need(switch, "name", "the words beside the switch")?,
            "values": values,
            "clears": field_lines(switch, "clears"),
        }));
    }
    Ok(switches)
}

/// What a row of cards needs for switches above it that change every drawing in them.
pub(super) fn switched(draw: &mut Draw, value: &Value) -> Drawn {
    let switches = switches(value)?;
    if switches.is_empty() {
        return Ok(String::new());
    }
    draw.style(TRY_CSS);
    draw.script(TRY_JS);
    Ok(format!(
        " class=\"gx-try\" data-switches=\"{}\"",
        attr(&Value::Array(switches).to_string())
    ))
}

/// The drawing itself is put together in the reader's browser (look/tryit.js), from the page's own
/// styles: a copy of them in each frame would make the page several times as large.
fn try_it(draw: &mut Draw, value: &Value) -> Drawn {
    if draw.shown {
        return Err("a \"try\" can't be inside another one.".to_string());
    }
    let switches = switches(value)?;
    let screens = match field_lines(value, "screens") {
        screens if screens.is_empty() => vec!["computer".to_string(), "phone".to_string()],
        screens => screens,
    };
    if screens
        .iter()
        .any(|screen| !matches!(screen.as_str(), "computer" | "phone"))
    {
        return Err("\"screens\" are \"computer\" and \"phone\".".to_string());
    }
    let (html, css, own) = if let Some(markup) = field(value, "html") {
        (draw.media.markup(&markup)?, String::new(), true)
    } else {
        // What only the drawing needs stays out of the page around it.
        let (css, js) = (std::mem::take(&mut draw.css), std::mem::take(&mut draw.js));
        draw.shown = true;
        let html = draw.parts(value.get("parts").unwrap_or(&Value::Null));
        draw.shown = false;
        let inside = std::mem::replace(&mut draw.css, css);
        draw.js = js;
        (html?, inside.join("\n"), false)
    };
    let mut frames = String::new();
    for (screen, name) in [("computer", "Computer"), ("phone", "Phone")] {
        if screens.iter().any(|shown| shown == screen) {
            frames.push_str(&format!(
                "<div class=\"gx-try-{screen}\"><p>{name}</p><div>{}</div></div>",
                frame("", &format!("On a {screen}"), "", None)
            ));
        }
    }
    let only = if screens.len() == 1 { " data-one" } else { "" };
    Ok(format!(
        "<gx-wide><div class=\"gx-try\"{only} data-switches=\"{}\" data-gx-no-pick><script type=\"application/json\">{}</script><div class=\"gx-try-screens\">{frames}</div></div></gx-wide>",
        attr(&Value::Array(switches).to_string()),
        script_json(&json!({ "html": html, "css": css, "own": own, "inside": INSIDE })),
    ))
}

fn flow(_: &mut Draw, value: &Value) -> Drawn {
    let steps = super::rows_of::<2>(value, "flow")?;
    if !(2..=8).contains(&steps.len()) {
        return Err("\"flow\" has two to eight steps.".to_string());
    }
    Ok(format!(
        "<div class=\"gx-flow-wrap\"><div class=\"gx-flow\" data-gx-hair tabindex=\"0\" role=\"group\" aria-label=\"Steps\">{}</div></div>",
        steps
            .iter()
            .map(|[name, text]| format!("<div><b>{}</b>{}</div>", esc(name), line(text)))
            .collect::<String>()
    ))
}

fn chat(_: &mut Draw, value: &Value) -> Drawn {
    let mut html = String::new();
    let mut last = None;
    for bubble in list(value, "chat")? {
        let text = need(bubble, "text", "what they wrote")?;
        let from = field(bubble, "from");
        if from.is_some() && from != last {
            html.push_str(&format!(
                "<small>{}</small>",
                esc(from.as_deref().unwrap_or_default())
            ));
        }
        last = from;
        html.push_str(&format!(
            "<p{}>{}</p>",
            if flag(bubble, "me") { " data-me" } else { "" },
            line(&text)
        ));
    }
    Ok(format!("<div class=\"gx-talk\">{html}</div>"))
}

/// `code` with nothing in it that ends the `<script>` it stands in, however it is written.
fn closed(code: &str) -> String {
    let small = code.to_ascii_lowercase();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    for (end, _) in small.match_indices("</script") {
        out.push_str(&code[at..=end]);
        out.push('\\');
        at = end + 1;
    }
    out.push_str(&code[at..]);
    out
}

fn example(draw: &mut Draw, value: &Value) -> Drawn {
    let markup = draw
        .media
        .markup(&need(value, "html", "the markup of the working example")?)?;
    let screens = field_lines(value, "screens");
    if screens.iter().any(|name| name.contains(',')) {
        return Err("\"screens\": a name can't have a comma.".to_string());
    }
    if let Some(code) = field(value, "script") {
        let code = draw.media.script(&code)?;
        draw.scripts
            .push_str(&format!("<script>\n{}\n</script>\n", closed(&code)));
    }
    let screens = if screens.is_empty() {
        String::new()
    } else {
        format!(" screens=\"{}\"", attr(&screens.join(", ")))
    };
    Ok(format!(
        "<gx-example{screens}><div>{markup}</div></gx-example>"
    ))
}
