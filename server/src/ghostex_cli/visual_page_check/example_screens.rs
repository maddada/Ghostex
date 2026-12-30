//! The named screens of a page's working example.

use super::*;

/// Opens a named screen of the page's working example and waits for it to draw; true when the
/// page's script answered (`ghostex.example.onScreen`).
pub(super) const SHOW_SCREEN: &str = r#"function(name){
var shown=!!(window.ghostex&&ghostex.example&&ghostex.example.show(name));
return new Promise(function(done){setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){done(shown);});});},250);});
}"#;

/// The screens a page's working examples name (`<gx-example screens="A, B">`), in order.
pub(crate) fn example_screens(source: &str) -> Vec<String> {
    let lower = source.to_ascii_lowercase();
    let mut names: Vec<String> = Vec::new();
    let mut index = 0;
    while let Some(offset) = lower[index..].find("<gx-example") {
        let at = index + offset;
        let end = lower[at..].find('>').map_or(source.len(), |end| at + end);
        let tag = &source[at..end];
        if let Some(start) = tag.to_ascii_lowercase().find("screens=") {
            let rest = &tag[start + "screens=".len()..];
            let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
            let value = match quote {
                Some(quote) => rest[1..].split(quote).next().unwrap_or_default(),
                None => rest.split_whitespace().next().unwrap_or_default(),
            };
            for name in value
                .replace("&amp;", "&")
                .replace("&quot;", "\"")
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
        index = end.max(at + 1);
    }
    names
}

/// Said about a page whose `<gx-example>` has a script that answers neither Restart nor a screen,
/// or no script at all: often a drawing that only shows something.
pub(super) fn still_example(source: &str) -> Option<&'static str> {
    let example = source.to_ascii_lowercase().contains("<gx-example");
    (example && !source.contains("onRestart") && !source.contains("onScreen")).then_some(
        "A still drawing needs no <gx-example>. Restart shows under a working one once its script has `ghostex.example.onRestart(() => …)`, which puts it back to its start.",
    )
}

/// `page-1280.png` for the screen "Waiting to switch" becomes `page-1280-waiting-to-switch.png`.
pub(super) fn with_screen(shot: &Path, screen: &str) -> PathBuf {
    let slug: String = screen
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let stem = shot
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    shot.with_file_name(format!("{stem}-{slug}.png"))
}
