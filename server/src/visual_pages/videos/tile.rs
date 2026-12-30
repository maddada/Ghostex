//! The thumbnail that stands in for a video that can't play inside Ghostex: one frame of it (or
//! the page's own poster) with a "Play · 3:12 ↗" pill in its bottom-left corner, as a link that
//! opens the video where it plays.

/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1413 "thumb-pill", look D): a video that can't play inside Ghostex (longer than 2 minutes, too large, behind a sign-in, or no converter on the computer) shows a thumbnail with a white "Play · 3:12 ↗" pill in its bottom-left corner, the whole frame visible and no bar over it. The thumbnail is one frame about a second in, grabbed when the page is published, or the page's own `poster`; with no frame it is a plain tile with the file name. Clicking plays an MP4 link in the Browser from the version whose browser has H.264 (W1275, 2026-12-27) and opens any other video file in the computer's video player (app/browser_system_player.rs) and a page that needs a sign-in in the reader's web browser.
/// SEE-ALSO: apps/desktop/src/cef/shell/site_requests.rs (`system_player_media_url` skips links marked `#gx-browser`).
pub(super) struct Tile {
    /// Where a click goes: a web address, or the page server's route to a file on this computer, as
    /// HTML attribute text.
    pub(super) href: String,
    /// A `data:` picture or a web address, or none for a plain tile.
    pub(super) picture: Option<String>,
    pub(super) seconds: Option<f64>,
    pub(super) width: u32,
    pub(super) height: u32,
    /// The file's name, shown on a plain tile and read by screen readers.
    pub(super) name: String,
}

/// What links that need a sign-in carry, so the desktop opens them in the browser rather than
/// downloading them for its video player.
pub(super) const BROWSER_MARK: &str = "#gx-browser";

/// The tile's markup. `id`, `class` and `style` come from the `<video>` it replaces, so the page's
/// own layout still applies; `width` too, as the tile's widest size.
pub(super) fn tile_html(tile: &Tile, carried: &[(String, String)]) -> String {
    let (width, height) = if tile.width > 0 && tile.height > 0 {
        (tile.width, tile.height)
    } else {
        (16, 9)
    };
    let mut attributes = String::new();
    let mut page_style = String::new();
    let mut max_width = None;
    for (name, value) in carried {
        match name.as_str() {
            // `data-gx-media`: a page made of parts finds its tile again by it (parts/page.rs).
            "id" | "class" | "title" | "data-gx-media" => {
                attributes.push_str(&format!(" {name}=\"{}\"", raw_attribute(value)));
            }
            "style" => page_style = value.clone(),
            "width" => max_width = value.trim().trim_end_matches("px").parse::<u32>().ok(),
            _ => {}
        }
    }
    let max_width = max_width.unwrap_or_else(|| tile.width.clamp(1, 960).max(320));
    let label = match tile.seconds {
        Some(seconds) => format!("Play · {} ↗", duration(seconds)),
        None => "Play ↗".to_string(),
    };
    let background = if tile.picture.is_some() {
        "#111"
    } else {
        "repeating-linear-gradient(45deg,#2a2a2a 0 12px,#323232 12px 24px)"
    };
    let mut html = format!(
        "<a href=\"{href}\" target=\"_blank\" rel=\"noopener\" data-gx-video-tile=\"\"{attributes} aria-label=\"{aria}\" style=\"position:relative;display:block;box-sizing:border-box;width:100%;max-width:{max_width}px;aspect-ratio:{width}/{height};border-radius:10px;overflow:hidden;background:{background};text-decoration:none;color:inherit;{page_style}\">",
        href = raw_attribute(&tile.href),
        aria = escape(&format!("{label} {}", tile.name)),
        page_style = raw_attribute(&page_style),
    );
    match &tile.picture {
        Some(picture) => html.push_str(&format!(
            "<img src=\"{}\" alt=\"\" data-gx-no-viewer=\"\" style=\"display:block;width:100%;height:100%;object-fit:contain;margin:0;border:0;border-radius:0\">",
            raw_attribute(picture)
        )),
        None => html.push_str(&format!(
            "<span style=\"position:absolute;left:12px;top:10px;right:12px;color:#ddd;font:13px/1.3 system-ui,sans-serif;overflow:hidden;text-overflow:ellipsis;white-space:nowrap\">{}</span>",
            escape(&tile.name)
        )),
    }
    html.push_str(&format!(
        "<span style=\"position:absolute;left:10px;bottom:10px;display:flex;align-items:center;gap:7px;padding:6px 12px 6px 10px;border-radius:999px;background:rgba(255,255,255,.94);color:#111;font:600 13px/1 system-ui,sans-serif;white-space:nowrap;box-shadow:0 4px 16px rgba(0,0,0,.4)\"><span style=\"display:block;width:0;height:0;border-style:solid;border-width:5px 0 5px 8px;border-color:transparent transparent transparent #111\"></span>{}</span></a>",
        escape(&label)
    ));
    html
}

/// `3:12`, or `1:02:03` past an hour.
pub(super) fn duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// An attribute value as the page wrote it (entities still encoded), safe inside double quotes.
pub(super) fn raw_attribute(text: &str) -> String {
    text.replace('"', "&quot;")
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
