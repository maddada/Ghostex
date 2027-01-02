//! The built-in block every published page carries at the start of its `<head>`: the content
//! policy, the theme, the bootstrap, the page API with its state marker and the question kit.
//! `prepare` writes it between [`BUILTIN_START`] and [`BUILTIN_END`]; `serve` swaps whatever block
//! a stored page was published with for today's.

use super::{
    fit::{FIT_SCRIPT, FIT_STYLE},
    kit::{KIT_REFERENCE_VISUAL, KIT_SCRIPT, KIT_STYLE},
    media::MEDIA_SCRIPT,
    prepare::{read_prologue, PAGE_CONTENT_SECURITY_POLICY},
    theme::{PAGE_API, PAGE_BOOTSTRAP, PAGE_STATE_MARKER, THEME_STYLE},
    version::{is_current_layout, uses_standard_layout, PAGE_VERSION_META_TAG},
};

/// Where the built-in block starts and ends in a page published since 2026-10-26.
pub(super) const BUILTIN_START: &str = "<!--gx-builtin-->";
pub(super) const BUILTIN_END: &str = "<!--/gx-builtin-->";
/// Revision of the built-in page kit within the current Ghostex release, stamped beside
/// `GHOSTEX_BUILD_MARKETING_VERSION` inside [`BUILTIN_START`] as `<!--gx-kit:<version>:<rev>-->`.
/// Used when a computer relays a Live page from an older connected computer (`computer.rs`,
/// `serve.rs upgrade_relayed_page`): any newer Ghostex release upgrades older peers automatically
/// without a manual bump, and bumping `KIT_REV` upgrades dev builds within the same version
/// without ever downgrading a newer peer's block.
pub(super) const KIT_REV: u32 = 11;
const KIT_REV_PREFIX: &str = "<!--gx-kit:";
const KIT_REV_SUFFIX: &str = "-->";
const MARKETING_VERSION: &str = env!("GHOSTEX_BUILD_MARKETING_VERSION");

/// The tags `prepare` adds before the block when the page has none of its own; they never change,
/// so a stored page keeps the ones it has.
const CHARSET_META: &str = "<meta charset=\"utf-8\">";
const VIEWPORT_META: &str =
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">";
const POLICY_META_START: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"";

/// Today's built-in block as a page is published with it, marked so it can be swapped exactly.
pub(super) fn current_block() -> String {
    block_with_policy(PAGE_CONTENT_SECURITY_POLICY)
}

/// Today's built-in block with `policy` in its policy tag: the published one, or the one `serve`
/// names the page's own address in (serve.rs `served_policy`).
fn block_with_policy(policy: &str) -> String {
    let mut block = String::with_capacity(block_len_hint(policy));
    push_block(&mut block, policy, PAGE_STATE_MARKER);
    block
}

/// About how long today's block is with `policy` in it, to size a buffer it goes into.
pub(super) fn block_len_hint(policy: &str) -> usize {
    THEME_STYLE.len()
        + PAGE_BOOTSTRAP.len()
        + PAGE_API.len()
        + KIT_STYLE.len()
        + KIT_SCRIPT.len()
        + KIT_REFERENCE_VISUAL.len()
        + FIT_STYLE.len()
        + FIT_SCRIPT.len()
        + MEDIA_SCRIPT.len()
        + include_str!("saves.js").len()
        + policy.len()
        + 4096
}

/// Writes today's block with `policy` into `out`, with `at_state` where the page API's state
/// marker goes: the marker itself for a stored copy, or the served page's state script (serve.rs
/// `render`), which takes the marker's place in one pass.
pub(super) fn push_block(out: &mut String, policy: &str, at_state: &str) {
    out.push_str(BUILTIN_START);
    out.push_str(KIT_REV_PREFIX);
    out.push_str(MARKETING_VERSION);
    out.push(':');
    out.push_str(&KIT_REV.to_string());
    out.push_str(KIT_REV_SUFFIX);
    out.push_str(POLICY_META_START);
    out.push_str(policy);
    out.push_str("\">");
    out.push_str(THEME_STYLE);
    out.push_str(PAGE_BOOTSTRAP);
    out.push_str(&clock_script());
    out.push_str(MEDIA_SCRIPT);
    out.push_str(concat!(
        "<style>",
        include_str!("videos/player.css"),
        "</style><script>",
        include_str!("videos/player.js"),
        "</script><style>",
        include_str!("saves.css"),
        "</style><script>",
        include_str!("saves.js"),
        "</script>"
    ));
    out.push_str(PAGE_API);
    out.push_str(at_state);
    out.push_str(KIT_STYLE);
    out.push_str(&KIT_REFERENCE_VISUAL);
    out.push_str(KIT_SCRIPT);
    out.push_str(FIT_STYLE);
    out.push_str(FIT_SCRIPT);
    out.push_str(BUILTIN_END);
}

/// `window.__gxClock(date)`, which writes a time of day in the page's own parts: `1:30 PM`, or
/// `13:30` with that picked in Settings > General. A page opened through its share link comes from
/// this server too, so its visitors see it as its owner does.
fn clock_script() -> String {
    format!(
        "<script>window.__gxClock=function(d){{var h=d.getHours(),m=(\"0\"+d.getMinutes()).slice(-2);return {}?(\"0\"+h).slice(-2)+\":\"+m:(h%12||12)+\":\"+m+(h<12?\" AM\":\" PM\");}};</script>",
        crate::clock_text::hour24()
    )
}

/// The stored page with today's built-in block in place of the one it was published with.
///
/// CDXC:SessionChat 2026-10-26 DECISION:
/// User, asked whether pages that are already published should get Ghostex's newest built-in page script whenever they're opened instead of the one they were published with: "Yes, always use the newest script". A page published before a fix (the phone's Send that said "Failed to fetch" and the drafts that stopped landing, theme.rs) kept the broken script because `prepare` writes the block into the stored file, so the block is swapped here on every serve and the stored file is never rewritten.
/// CDXC:SessionChat 2026-10-26 WHY:
/// Only the block `prepare` wrote is replaced, found where `prepare` put it (right after the document's prologue, past the charset and viewport tags it may have added) and never by a search through the page, so the page's own content and scripts are left as they are. A page published since this change has the block between `BUILTIN_START` and `BUILTIN_END`. Older pages have one of four layouts, each a prefix of today's (policy and theme; then the bootstrap; then the page API and its state marker; then the kit's style and script), recognised part by part by openings that never changed: the policy tag, `<style id="ghostex-theme">`, the bootstrap's `var d=document.documentElement;`, the page API's `var st=null` followed by the state marker, `<style id="ghostex-kit">` followed by the kit's script. A built-in style or script never holds `</style>` or `</script>`, so each part ends at the first one. The policy tag is swapped too, for the `policy` the caller serves the page under: pages published before 2026-10-11 allow fetches to https: only, so nothing today's script could post its drafts and answers through, and pages published since say `'self'` there, which names no address in WebKit (serve.rs `served_policy`). A page whose start matches none of this is served as it was stored.
pub(super) fn with_current_block(html: String, policy: &str) -> String {
    let Some(range) = published_block(&html) else {
        return html;
    };
    let mut out = String::with_capacity(html.len() + 64 * 1024);
    out.push_str(&html[..range.start]);
    out.push_str(&block_with_policy(policy));
    // A page laid out with the template's containers that forgot the v2 marker is served as a v2
    // page (CDXC:SessionChat 2026-12-06 DECISION in version.rs): the theme's CSS and the kit read
    // the marker from the document, so it goes in with the block.
    if !is_current_layout(&html) && uses_standard_layout(&html) {
        out.push_str(PAGE_VERSION_META_TAG);
    }
    out.push_str(&html[range.end..]);
    out
}

/// A Ghostex App's version with an app's built-in block in place of the page block `prepare` wrote:
/// the policy tag with `policy`, the theme, `app_api` (which must come before the bootstrap, since
/// the bootstrap drops the `#gx-…` fragment the app API reads its launch token from), the bootstrap,
/// the media guard (media.rs: video and audio play only when the reader starts them), the kit's
/// look and the narrow-screen fit. No page API and no question kit: an app has no
/// questions or answers, it has `window.ghostex.app` (server/src/ghostex_apps/serve.rs).
pub(crate) fn with_app_block(html: String, policy: &str, app_api: &str) -> String {
    let Some(range) = published_block(&html) else {
        return html;
    };
    let mut out = String::with_capacity(html.len() + 64 * 1024);
    out.push_str(&html[..range.start]);
    out.push_str(BUILTIN_START);
    out.push_str(POLICY_META_START);
    out.push_str(policy);
    out.push_str("\">");
    out.push_str(THEME_STYLE);
    out.push_str(app_api);
    out.push_str(PAGE_BOOTSTRAP);
    out.push_str(MEDIA_SCRIPT);
    out.push_str(KIT_STYLE);
    out.push_str(FIT_STYLE);
    out.push_str(FIT_SCRIPT);
    out.push_str(BUILTIN_END);
    out.push_str(&html[range.end..]);
    out
}

/// Where the block the page was published with lies, when it can be told apart exactly.
pub(super) fn published_block(html: &str) -> Option<std::ops::Range<usize>> {
    let mut at = read_prologue(html).insert_at;
    for optional in [CHARSET_META, VIEWPORT_META] {
        if html[at..].starts_with(optional) {
            at += optional.len();
        }
    }
    let start = at;
    if html[at..].starts_with(BUILTIN_START) {
        let end = html[at..].find(BUILTIN_END)? + at + BUILTIN_END.len();
        return Some(start..end);
    }
    if !html[at..].starts_with(POLICY_META_START) {
        return None;
    }
    at += html[at..].find("\">")? + 2;
    at = element(html, at, "<style id=\"ghostex-theme\">", "</style>")?;
    let Some(after_bootstrap) = element(
        html,
        at,
        "<script>(function(){var d=document.documentElement;",
        "</script>",
    ) else {
        return Some(start..at);
    };
    at = after_bootstrap;
    let Some(after_api) = element(html, at, "<script>(function(){var st=null", "</script>")
        .filter(|end| html[*end..].starts_with(PAGE_STATE_MARKER))
    else {
        return Some(start..at);
    };
    at = after_api + PAGE_STATE_MARKER.len();
    let Some(after_kit_style) = element(html, at, "<style id=\"ghostex-kit\">", "</style>") else {
        return Some(start..at);
    };
    // The kit's style and script were always added together; a style without its script is not a
    // block this knows.
    let after_kit_script = element(html, after_kit_style, "<script>", "</script>")
        .filter(|end| html[after_kit_style..*end].contains("gx-questions"))?;
    Some(start..after_kit_script)
}

/// Where the built-in block lies in a page already served by a peer computer (`serve.rs
/// upgrade_relayed_page`), skipping any server-injected `<head>` markers (`__gxBroadcast`,
/// `__gxReadOnly`, charset/viewport) right before `<!--gx-builtin-->`.
pub(super) fn relayed_block(html: &str) -> Option<std::ops::Range<usize>> {
    let mut at = read_prologue(html).insert_at;
    loop {
        if let Some(next) = [
            CHARSET_META,
            VIEWPORT_META,
            "<script>window.__gxBroadcast=true;</script>",
        ]
        .iter()
        .find_map(|prefix| html[at..].starts_with(prefix).then_some(at + prefix.len()))
        {
            at = next;
            continue;
        }
        if let Some(next) = element(html, at, "<script>window.__gxReadOnly=", "</script>") {
            at = next;
            continue;
        }
        break;
    }
    if !html[at..].starts_with(BUILTIN_START) {
        return None;
    }
    let end = html[at..].find(BUILTIN_END)? + at + BUILTIN_END.len();
    Some(at..end)
}

/// This binary's `(major, minor, patch, kit_rev)` tuple for comparing relayed built-in blocks.
pub(super) fn local_kit_version() -> (u32, u32, u32, u32) {
    parse_version_and_rev(MARKETING_VERSION, KIT_REV)
}

/// The `(major, minor, patch, kit_rev)` tuple stamped inside a served built-in block
/// (`<!--gx-kit:<version>:<rev>-->`), or `(0, 0, 0, 0)` for older Ghostex versions (15.0.0 and
/// earlier) that did not stamp one.
pub(super) fn block_kit_version(block: &str) -> (u32, u32, u32, u32) {
    let Some(after) = block
        .strip_prefix(BUILTIN_START)
        .and_then(|rest| rest.strip_prefix(KIT_REV_PREFIX))
    else {
        return (0, 0, 0, 0);
    };
    let Some(end) = after.find(KIT_REV_SUFFIX) else {
        return (0, 0, 0, 0);
    };
    let stamp = &after[..end];
    if let Some((ver, rev)) = stamp.split_once(':') {
        parse_version_and_rev(ver, rev.parse::<u32>().unwrap_or(0))
    } else {
        (0, 0, 0, stamp.parse::<u32>().unwrap_or(0))
    }
}

fn parse_version_and_rev(version: &str, rev: u32) -> (u32, u32, u32, u32) {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    (major, minor, patch, rev)
}

/// The end of the element at `at` that opens with `opening` and closes at the first `closing`.
fn element(html: &str, at: usize, opening: &str, closing: &str) -> Option<usize> {
    if !html[at..].starts_with(opening) {
        return None;
    }
    let body = at + opening.len();
    Some(body + html[body..].find(closing)? + closing.len())
}
