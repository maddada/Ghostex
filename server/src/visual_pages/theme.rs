//! Theme tokens, page bootstrap and `window.ghostex` page API injected into every Live page.
//! Whenever you change `THEME_STYLE`, `PAGE_BOOTSTRAP` or `PAGE_API`, bump `KIT_REV` in
//! `server/src/visual_pages/builtin.rs` so relayed pages from older connected computers pick up
//! the change even within the same release version.

/// CDXC:SessionChat 2026-12-24 WHY:
/// The page's frame in the web app has no origin of its own, so the app can't put the picture in the page's style as the desktop does (apps/desktop/src/app/window/visual_page_modal/glass.rs). It posts `ghostexHostGlass` instead: the picture (a JPEG data URL, sent again only when it changes), its size and place in the page's pixels and the tint over it; or `flat`, one colour, when the theme has no picture. Only the frame's own parent is heard, and every value is checked before it reaches the page's style.
/// SEE-ALSO: apps/gpui-web/www/src/catch-up-page.js (`postGlass`).
macro_rules! host_glass {
    () => {
        concat!(
            "if(window.parent!==window)addEventListener(\"message\",function(e){var g=e.data,s=d.style;",
            "if(e.source!==window.parent||!g||g.type!==\"ghostexHostGlass\")return;",
            "function n(v){return typeof v===\"number\"&&isFinite(v)?v+\"px\":\"0px\";}",
            "function c(v){return typeof v===\"string\"&&/^rgba?\\([\\d., ]+\\)$/.test(v)?v:\"\";}",
            "if(typeof g.picture===\"string\"){if(/^data:image\\/jpeg;base64,[A-Za-z0-9+\\/=]+$/.test(g.picture)){",
            "s.setProperty(\"--gx-glass-picture\",\"url(\\\"\"+g.picture+\"\\\")\");d.setAttribute(\"data-gx-glass\",\"\");}",
            "else{s.removeProperty(\"--gx-glass-picture\");d.removeAttribute(\"data-gx-glass\");}}",
            "s.setProperty(\"--gx-glass-size\",n(g.w)+\" \"+n(g.h));s.setProperty(\"--gx-glass-position\",n(g.x)+\" \"+n(g.y));",
            "var t=c(g.tint),f=c(g.flat),m=g.theme===\"light\"?\"light\":\"dark\",h=window.__gxHostLook;",
            "if(!h){h=window.__gxHostLook=new CSSStyleSheet();document.adoptedStyleSheets=document.adoptedStyleSheets.concat(h);}",
            "h.replaceSync(\"html[data-gx-theme=\"+m+\"]{\"+(t?\"--gx-glass-dim:\"+t:f?\"--gx-backdrop:none;--background:\"+f:\"\")+\"}\");",
            "if(d.hasAttribute(\"data-gx-theme-from\")||d.getAttribute(\"data-gx-theme\")===m)return;d.setAttribute(\"data-gx-theme\",m);",
            "Array.prototype.forEach.call(document.querySelectorAll(\".gx-theme-switch [data-gx-set-theme]\"),function(b){",
            "b.setAttribute(\"aria-pressed\",b.getAttribute(\"data-gx-set-theme\")===m?\"true\":\"false\");});});",
        )
    };
}

/// The light theme's tokens, the same in the media query and under `data-gx-theme=light`.
macro_rules! light_tokens {
    () => {
        concat!(
            "color-scheme:light;",
            "--background:#f0f0f0;--foreground:#262626;",
            "--muted:#f1f1f1;--muted-foreground:#626262;",
            "--card:#ffffff;--card-foreground:#262626;",
            "--border:rgba(0,0,0,0.14);--input:rgba(0,0,0,0.16);--ring:#737373;",
            "--primary:#2563eb;--primary-foreground:#ffffff;",
            "--accent:#e9e9e9;--accent-foreground:#262626;",
            "--destructive:#b91c1c;--warning:#ca8a04;--success:#047857;--info:#0369a1;",
            "--code-background:#f6f8fa;--code-foreground:#1f2328;",
            "--chart-1:#2563eb;--chart-2:#d97706;--chart-3:#059669;",
            "--chart-4:#db2777;--chart-5:#7c3aed;--chart-6:#0891b2;",
            "--gx-bg:#f0f0f0;--gx-surface:rgba(255,255,255,0.55);--gx-raised:rgba(255,255,255,0.78);",
            "--gx-line:rgba(51,51,51,0.09);--gx-line-strong:rgba(51,51,51,0.15);",
            "--gx-fg:#18181b;--gx-text:#3f3f46;--gx-muted:#71717b;",
            "--gx-accent:#2563eb;--gx-warn:#eab308;--gx-good:#047857;--gx-bad:#b91c1c;--gx-code-bg:rgba(255,255,255,0.62);--gx-pick:#262626;",
            "--gx-card:rgba(255,255,255,0.62);--gx-footer:rgba(255,255,255,0.68);--gx-option:rgba(255,255,255,0.5);",
            "--gx-card-border:rgba(67,67,67,0.13);--gx-option-border:rgba(67,67,67,0.1);",
            "--gx-glass-shadow:0 14px 36px rgba(89,89,89,0.12);--gx-glass-dim:var(--gx-glass-tint-light,rgba(247,247,247,0.7));",
            "--gx-backdrop:radial-gradient(60% 50% at 85% 100%,rgba(185,185,185,0.28),transparent 70%),radial-gradient(55% 45% at 5% 0%,rgba(165,165,165,0.3),transparent 70%),radial-gradient(40% 35% at 100% 0%,rgba(163,163,163,0.16),transparent 70%),linear-gradient(180deg,#f0f0f0 0%,#eeeeee 45%,#eeeeee 100%);--gx-backdrop-top:#f0f0f0;",
            "--gx-card-muted:#71717b;--gx-control:#18181b;",
            "--gx-q-muted:#5b5b62;--gx-piece:rgba(24,24,24,0.075);--gx-piece-line:rgba(24,24,24,0.5);",
            "--gx-tick:url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23fff' stroke-width='2.1' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M3.9 8.4l2.7 2.7 5.5-6.1'/%3E%3C/svg%3E\");",
            "--gx-tip-bg:rgba(252,252,252,0.78);--gx-tip-fg:#292929;--gx-tip-border:rgba(67,67,67,0.14);--gx-tip-shadow:0 10px 28px rgba(89,89,89,0.18)"
        )
    };
}

/// The `<style id="ghostex-theme">` every published page starts with: the theme's tokens for dark
/// and light, and a plain base so an unstyled page already reads like the app. It comes first in
/// `<head>`, and every token rule is wrapped in `:where()`, so the page's own CSS always wins.
///
/// One attribute decides the theme: `data-gx-theme` on `<html>`, which `PAGE_BOOTSTRAP` always sets
/// (Ghostex's theme from the page's address, else the system's) and which the kit (kit.rs) may
/// change: the reader's Dark / Light switch, or the page's own painted background ("follow paint").
/// The media query only covers a page whose scripts never ran.
///
/// Text colours come from the app's default theme (`packages/core-ui/styles/theme.css` for dark,
/// `packages/core-ui/styles/modals-light.css` (deleted 2026-11-06) for light); status colors from the chat's status
/// tones (`packages/gx-chat-core/visual/status-tone.json`). The page itself is the glass look
/// below: a painted backdrop (`--gx-backdrop`, a dark dusk in dark, a soft dawn in light) under
/// translucent surfaces that the kit frosts. In the desktop's page window the backdrop is the
/// picture behind the app's glass under the work area's own tint (`--gx-glass-tint-dark` /
/// `-light`, which the page window sets for the app's theme; `--gx-glass-dim` otherwise).
///
/// CDXC:SessionChat 2026-11-02 DECISION:
/// User picked "A. Real glass, your wallpaper" on the page asking how every page should look as good as the screenshot page (issues-1027/showcase), with the note "a and skill adjustments also. i like this one you just gave me a lot for example … i love the glassy selections". Every page now paints a toned-down dusk (dark) or dawn (light) behind frosted question cards, choices, note boxes, send bar and tied option sections, with a warm amber (`--gx-pick`) for picks. This supersedes the 2026-10-11 rule that the question card takes the chat card's own colours. Pages that paint their own background keep it.
/// CDXC:SessionChat 2026-11-02 WHY:
/// The page window's page is a windowed CEF browser, and CEF paints a windowed browser opaque whatever its background colour says (only off-screen browsers can be transparent), so a page can't show the app's own glass through itself. The desktop's page window hands the page the picture behind its glass instead (`data-gx-glass`, CDXC:SessionChat 2026-11-02 DECISION in apps/desktop/src/app/window/visual_page_modal/glass.rs), and every other client paints the dusk or dawn.
///
/// CDXC:SessionChat 2026-10-27 DECISION:
/// User picked the v2 page template from the plan page (issues-1027/page-template): the "Editorial" look, a 720px column with a wide band up to 1120px, Ghostex's theme plus a Dark / Light switch on the page, "follow paint" when a page paints the other theme, and the same template for pages meant for other people. The kit's question cards keep their decided look; only their colours stop depending on `light-dark()` and on the page's `--background`.
/// CDXC:SessionChat 2026-10-27 WHY:
/// The kit's colours used to be `light-dark()`, which follows the CSS `color-scheme` property rather than the colours a page paints: a page that painted itself light while Ghostex was dark got white question titles and a white Send button on white, and a page that wrote its own `color-scheme` got light cards on a dark page. Every colour is now a token per theme, keyed on the one attribute, and nothing is mixed from `--background`.
/// CDXC:SessionChat 2026-11-02 DECISION:
/// User, of a page in dark mode: "make it darker bg on dark mode, it's too light now". The dark dusk, its glows, the page colour and the cards' glass are darker, and over the desktop's picture the page takes the work area's own tint (CDXC:SessionChat 2026-11-02 DECISION in apps/desktop/src/app/window/visual_page_modal/glass.rs).
/// CDXC:SessionChat 2026-11-04 DECISION:
/// User: "can we make the titlebar part of the inline html instead of being a different color? it looks bad now with the black titlebar". The desktop's page window paints the page's backdrop behind its header: the picture and tint the page gets, or without a picture `--gx-backdrop-top`, the colour the dusk (`#131313`) and dawn (`#f0f0f0`) start from. A floating page (`data-gx-floating`) fades its painted backdrop into that colour over its top 56px, so its glows never meet the header in a seam (apps/desktop/src/app/window/visual_page_modal/glass.rs `PAGE_TOP_DARK` / `PAGE_TOP_LIGHT` hold the same colours). A page that paints its own background keeps it.
/// CDXC:SessionChat 2026-11-04 DECISION:
/// User, shown four glass looks for the elements inside pages (issues-1027/page-element-looks, Q1213), picked a mix: "D but i want the tint to not be towards blue/purple like we have now that's all. Should be nutral color for the tint of the glass please but same degree for the glass transparency and color lightness", and "Neutral ink" for picks (Q1214). Every glass, edge, shadow and backdrop colour (the dusk and dawn, their glows, `--gx-card`, `--gx-surface`, the lines and borders, `--gx-bg`) is now a grey of the same luminance and alpha as before, and `--gx-pick` is the app's neutral ink (#e5e5e5 dark, #262626 light) instead of amber. Text, accent and status colours keep the app's own. Supersedes the warm amber of the 2026-11-02 decision above.
/// CDXC:SessionChat 2026-11-05 DECISION:
/// User: "pls make the bg of the actual body of the inline htmls not show this gray when i overscroll on macos". In the desktop's page window, scrolling past the top or bottom pulled the page away and showed a grey band: the browser view's own colour, which can't be the blurred wallpaper. A floating page (`data-gx-floating`) stops at its ends instead (`overscroll-behavior:none`), so nothing but the page's own backdrop ever shows. A page in the reader's own browser keeps the browser's bounce.
/// CDXC:SessionChat 2026-12-04 DECISION:
/// User, after a short page that painted its own `body` (#161616) covered the top of its window and left the blurred artwork below it: "i don't like the one where the artwork isn't showing ... usually i don't want them to set a fill except for areas", then picked "A. Artwork always shows" (Q398). On a v2 page (`<meta name="ghostex-page" content="v2">`) the theme ignores a background the page sets on `html`, `:root` or `body`, so the artwork, wallpaper, dusk or dawn always shows behind the page, short or tall; cards and panels keep their own colours. Ghostex Apps (`data-gx-app`, set by server/src/ghostex_apps/serve.rs `APP_API`), which carry the v2 marker but no kit, and pages not on the v2 style (slide decks, older pages) keep their own page colour as before. A card's thumbnail of a v2 page leaves the page's colour out too, so it matches the window. `ghostex visual check` and `ghostex show` warn a v2 page that colours its whole page, reading it in Chrome with these rules lifted (server/src/ghostex_cli/visual_page_fill.rs).
/// CDXC:SessionChat 2026-12-04 WHY:
/// Plain CSS keyed on the page's own v2 marker (`:has`), with `!important` and a selector stronger than any page's `html`/`body` rule, so it needs no script and nothing that watches the page; a script that read the body's computed colour and marked the page went stale when the page or the theme changed and misread colours such as `color(display-p3 …)`. The kit's "follow paint" still reads the colour the page asked for: it sets `data-gx-read-paint` while it reads, which lifts these rules for that synchronous read only.
/// SEE-ALSO: kit.rs (`KIT_STYLE` uses the `--gx-*` tokens; the switch and "follow paint" are in `KIT_SCRIPT`), server/src/ghostex_cli/visual_guide.md (the tokens agents may use).
pub(super) const THEME_STYLE: &str = concat!(
    "<style id=\"ghostex-theme\">",
    ":where(:root){color-scheme:dark;",
    "--background:#131313;--foreground:#c8cdd5;",
    "--muted:#2a2a2a;--muted-foreground:#747b85;",
    "--card:#252525;--card-foreground:#c8cdd5;",
    "--border:rgba(255,255,255,0.11);--input:rgba(255,255,255,0.15);--ring:#737373;",
    "--primary:#7da4f8;--primary-foreground:#0e0e0e;",
    "--accent:#2a2a2a;--accent-foreground:#e5e7eb;",
    "--destructive:#fb7185;--warning:#facc15;--success:#34d399;--info:#86d3f8;",
    "--code-background:#161616;--code-foreground:#e6edf3;",
    "--chart-1:#60a5fa;--chart-2:#f59e0b;--chart-3:#34d399;",
    "--chart-4:#f472b6;--chart-5:#a78bfa;--chart-6:#22d3ee;",
    "--radius:8px;",
    "--font-sans:-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif;",
    "--font-mono:\"SF Mono\", Menlo, Consolas, \"Liberation Mono\", monospace;",
    // The page template's tokens (kit.rs): widths, surfaces, text and tones.
    "--gx-text-width:720px;--gx-wide-width:1120px;--gx-gutter:24px;",
    "--gx-bg:#131313;--gx-surface:rgba(246,246,246,0.06);--gx-raised:rgba(246,246,246,0.1);",
    "--gx-line:rgba(236,236,236,0.09);--gx-line-strong:rgba(236,236,236,0.17);",
    "--gx-fg:#fcfcfc;--gx-text:#c8cdd5;--gx-muted:#8b919a;",
    "--gx-accent:#7da4f8;--gx-warn:#facc15;--gx-good:#34d399;--gx-bad:#fb7185;--gx-code-bg:rgba(11,11,11,0.42);--gx-pick:#e5e5e5;",
    // The question card's glass and the painted backdrop behind every page (CDXC:SessionChat 2026-11-02 DECISION above).
    "--gx-card:rgba(29,29,29,0.55);--gx-footer:rgba(29,29,29,0.6);--gx-option:rgba(246,246,246,0.035);",
    "--gx-card-border:rgba(233,233,233,0.13);--gx-option-border:rgba(233,233,233,0.09);",
    "--gx-glass-shadow:0 16px 40px rgba(5,5,5,0.32);--gx-glass-dim:var(--gx-glass-tint-dark,rgba(12,12,12,0.68));",
    "--gx-backdrop:radial-gradient(60% 50% at 82% 100%,rgba(160,160,160,0.11),transparent 70%),radial-gradient(55% 45% at 8% 0%,rgba(122,122,122,0.13),transparent 70%),radial-gradient(40% 35% at 100% 0%,rgba(113,113,113,0.08),transparent 70%),linear-gradient(180deg,#131313 0%,#151515 32%,#161616 60%,#181818 84%,#191919 100%);--gx-backdrop-top:#131313;",
    "--gx-card-muted:#b4b8bf;--gx-control:#e5e5e5;",
    // The question card (kit/question_card.css): its small print, the piece under the picked answer with its line, and the check drawn on a pick's mark.
    "--gx-q-muted:#b4b8bf;--gx-piece:rgba(255,255,255,0.09);--gx-piece-line:rgba(255,255,255,0.5);",
    "--gx-tick:url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23141414' stroke-width='2.1' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M3.9 8.4l2.7 2.7 5.5-6.1'/%3E%3C/svg%3E\");",
    // The tooltip bubble: the app's tooltip under window glass, the frosted menus' material (the menu
    // colour #171717 over a blur), on the page's neutral glass (CDXC:SessionChat 2026-11-04 DECISION on KIT_STYLE's `#gx-tip`, kit.rs).
    "--gx-tip-bg:rgba(23,23,23,0.66);--gx-tip-fg:#fcfcfc;--gx-tip-border:rgba(233,233,233,0.14);--gx-tip-shadow:0 10px 28px rgba(5,5,5,0.36)}",
    "@media (prefers-color-scheme: light){:where(:root:not([data-gx-theme=dark])){",
    light_tokens!(),
    "}}",
    ":where(:root[data-gx-theme=light]){",
    light_tokens!(),
    "}",
    // In the desktop's page window the backdrop fades into its top colour at the top edge, which the
    // window's header above the page paints (CDXC:SessionChat 2026-11-04 DECISION below).
    ":where(:root[data-gx-floating]){--gx-backdrop-fade:linear-gradient(var(--gx-backdrop-top),transparent 56px),}",
    "html{background-attachment:fixed;min-height:100%;color:var(--foreground);font-family:var(--font-sans);",
    "font-size:14px;line-height:1.5;-webkit-font-smoothing:antialiased}",
    // Default backdrop for Ghostex-themed pages; omitted while a card thumbnail is captured
    // (`data-gx-thumbnail`) so the stored PNG stays transparent and composites cleanly over the
    // chat card's own glass or theme surface. Wrapped in `:where()` so a page's own background
    // rule always wins, both live and in thumbnails.
    ":where(html:not([data-gx-thumbnail])){background-color:var(--background);background-image:var(--gx-backdrop-fade,) var(--gx-backdrop,none)}",
    // The picture behind the app's glass or art backdrop, when the desktop's page window hands one
    // over (apps/desktop/src/app/window/visual_page_modal/glass.rs), dimmed under the page's cards.
    "html[data-gx-glass]:not([data-gx-thumbnail]){background-image:linear-gradient(var(--gx-glass-dim),var(--gx-glass-dim)),var(--gx-glass-picture);",
    "background-size:auto,var(--gx-glass-size,cover);background-position:0 0,var(--gx-glass-position,center);background-repeat:no-repeat;background-attachment:fixed}",
    // More of the picture shows since 2027-01-01 (`live_page_tint` in apps/desktop/src/app/helpers/floating_glass.rs,
    // which counts on these two), so the small grey text on it is a little stronger.
    "html[data-gx-glass][data-gx-theme=dark]{--gx-muted:#b8bcc4}html[data-gx-glass][data-gx-theme=light]{--gx-muted:#42424b}",
    // A v2 page's own background on `html`, `:root` or `body` is ignored, so the backdrop above
    // always shows behind it (CDXC:SessionChat 2026-12-04 DECISION above).
    "html:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-thumbnail],[data-gx-read-paint],[data-gx-app]){background-color:var(--background)!important;",
    "background-image:var(--gx-backdrop-fade,) var(--gx-backdrop,none)!important;background-size:auto!important;background-position:0 0!important;",
    "background-repeat:repeat!important;background-attachment:fixed!important;background-clip:border-box!important;background-origin:padding-box!important}",
    "html[data-gx-glass]:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-thumbnail],[data-gx-read-paint],[data-gx-app]){",
    "background-image:linear-gradient(var(--gx-glass-dim),var(--gx-glass-dim)),var(--gx-glass-picture)!important;",
    "background-size:auto,var(--gx-glass-size,cover)!important;background-position:0 0,var(--gx-glass-position,center)!important;background-repeat:no-repeat!important}",
    "html:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-read-paint],[data-gx-app])>body{background:none!important}",
    // A card's thumbnail is taken over a clear canvas, so the page's own colour stays off it too.
    "html[data-gx-thumbnail]:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-read-paint],[data-gx-app]){background:none!important}",
    "body{margin:0;padding:16px}",
    // A page laid out by the template's container (kit.rs) has its own gutters.
    ":where(body:has(>gx-page,>gx-questions)){padding:0}",
    // The desktop's page window holds its controls in a band (36px before 2026-12-23) over the page's top edge
    // (apps/desktop/src/app/window/visual_page_modal.rs `PAGE_BAND_HEIGHT`), so a floating page
    // starts that much lower and the template's 56px top padding drops by as much. Thumbnail
    // captures use the same compact top padding so card previews show content instead of a blank top band.
    "html[data-gx-floating] gx-page,html[data-gx-floating] gx-questions{padding-top:20px}",
    "html[data-gx-thumbnail] gx-page,html[data-gx-thumbnail] gx-questions{padding-top:20px}",
    "html[data-gx-floating]:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){padding-top:20px}",
    "html[data-gx-thumbnail]:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){padding-top:20px}",
    // The windows that draw the send bar in that band (kit/send_bar.js) have a 42px one.
    "html[data-gx-band] gx-page,html[data-gx-band] gx-questions:not([data-gx-seen]){padding-top:14px}",
    "html[data-gx-band]:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){padding-top:14px}",
    // macOS pulls a page past its ends with a rubber band, and what that shows is the browser's
    // own solid colour, never the page's picture (CDXC:SessionChat 2026-11-05 DECISION below).
    "html[data-gx-floating]{overscroll-behavior:none}",
    "code,kbd,pre,samp{font-family:var(--font-mono)}",
    // The notice an old-layout page shows above itself (`PAGE_API`).
    "#gx-layout-notice{display:flex;align-items:flex-start;gap:10px;box-sizing:border-box;",
    "width:min(100% - 32px,720px);margin:12px auto;padding:9px 10px 9px 14px;border-radius:10px;",
    "font:400 13px/1.5 var(--font-sans);color:var(--gx-text);",
    "background:color-mix(in srgb,var(--gx-warn) 9%,var(--gx-bg));",
    "border:1px solid color-mix(in srgb,var(--gx-warn) 28%,transparent)}",
    "#gx-layout-notice>span{flex:1;min-width:0}",
    "#gx-layout-notice b{color:var(--gx-fg);font-weight:600}",
    "#gx-layout-notice button{flex:none;width:22px;height:22px;padding:0;border:0;border-radius:6px;",
    "background:transparent;color:var(--gx-muted);font:16px/22px var(--font-sans);cursor:pointer}",
    "#gx-layout-notice button:hover{color:var(--gx-fg);background:color-mix(in srgb,var(--gx-fg) 8%,transparent)}",
    "</style>",
);

/// Runs first in every published page, before the page's own styles and scripts.
///
/// It reads what a Ghostex window hands the page in its address: the theme (`#gx-theme=light` or
/// `#gx-theme=dark`), so a page opened over the chat follows the app's appearance rather than the
/// system's from its first paint (a theme the desktop's page window already set before this script
/// keeps a reloaded page, whose address no longer has the fragment, on the app's theme; a page
/// opened from a bare link takes the system's; either way
/// `data-gx-theme` is always set, the one attribute `THEME_STYLE` keys every colour on), `gx-floating=1` when the page is in the floating window, which
/// `PAGE_API` closes once answers are sent, `gx-answers=1` when it was opened from the notice about new answers to its share link, which it then goes to, and `gx-controls=left|right` + `gx-controls-inset=<px>` so floating chrome inside the page (such as the outside-responder pill) aligns with the window's own control buttons. It then drops that fragment so the page's own hash
/// routing never sees it. A web link the reader clicks opens in a new window, which the floating
/// window and the browser both send to the reader's browser, so the page itself is never navigated
/// away. The exception is a link written relative to the page's file that names another HTML file
/// (`deck.html`, `clickhouse/deck.html`): the page goes to that file's own page in place, through
/// its `/link` route (linked.rs), carrying its theme, its floating mark and its reader flags along.
///
/// CDXC:RemoteMachines 2026-12-10 WHY:
/// User, on the MacBook, of a link inside a Live page from m7-arch to another of its pages: "this doesn't load from my macbook pls fix http://127.0.0.1:51878/visual/a597dda6…". An agent writes another page's address as its own computer's loopback (`http://127.0.0.1:58744/visual/<id>`), which names this gxserver only on the computer that published it; read through another computer's tunnel, a phone's forward or a browser on another address, that link reached the reader's own gxserver (404) or, from a remote project's Browser, the remote computer's port the tunnel used. A loopback link to a `/visual/<32 hex>` page is now sent to the address that served this page, which is the same gxserver.
/// SEE-ALSO: apps/desktop/src/app/visual_page_modal_lifecycle.rs (`open_linked_visual_page`: the desktop opens such a link as a Live page, not in the Browser).
pub(super) const PAGE_BOOTSTRAP: &str = concat!(
    "<script>(function(){var d=document.documentElement;",
    "try{var h=location.hash,m=/[#&]gx-theme=(light|dark)/.exec(h),c=/[#&]gx-controls=(left|right)/.exec(h),ci=/[#&]gx-controls-inset=(\\d+(?:\\.\\d+)?)/.exec(h);",
    "d.setAttribute(\"data-gx-theme\",m?m[1]:d.getAttribute(\"data-gx-theme\")||(matchMedia(\"(prefers-color-scheme: light)\").matches?\"light\":\"dark\"));",
    "if(/[#&]gx-floating=1/.test(h))d.setAttribute(\"data-gx-floating\",\"\");",
    "if(typeof window.__ghostexHostBar===\"function\")d.setAttribute(\"data-gx-band\",\"42\");",
    "if(/[?&]gx-theme-menu=1(&|$)/.test(location.search))d.setAttribute(\"data-gx-theme-menu\",\"\");",
    "if(c)d.setAttribute(\"data-gx-controls\",c[1]);",
    "if(/[#&]gx-answers=1/.test(h))window.__gxShowNew=true;",
    "if(ci)d.style.setProperty(\"--gx-controls-inset\",ci[1]+\"px\");",
    "if(/[#&]gx-/.test(h))history.replaceState(history.state,\"\",location.pathname+location.search);}catch(e){}",
    // Catch up on the web shows a page in a frame and hands it the picture behind its own window
    // (CDXC:SessionChat 2026-12-24 WHY on `host_glass`).
    host_glass!(),
    "document.addEventListener(\"click\",function(e){var t=e.target,l=t&&t.closest?t.closest(\"a[href]\"):null,u;",
    "if(!l)return;var r=(l.getAttribute(\"href\")||\"\").trim();",
    "if(/^\\/visual\\/[0-9a-f]{32}$/.test(location.pathname)&&/^https?:$/.test(location.protocol)",
    "&&!/^([a-z][a-z0-9+.-]*:|[\\/\\\\#?])/i.test(r)&&/\\.html?$/i.test(r.split(/[?#]/)[0])){",
    "e.preventDefault();var q=location.search.slice(1).split(\"&\").filter(function(s){return s===\"gx-page-script=1\"||s===\"gx-readonly=1\"||s===\"gx-theme-menu=1\"||s===\"gx-bar=1\"||/^gx-surface=[a-z0-9_-]{1,32}$/i.test(s);}),cs=d.getAttribute(\"data-gx-controls\"),cv=parseFloat(d.style.getPropertyValue(\"--gx-controls-inset\"));",
    "q.unshift(\"href=\"+encodeURIComponent(r));",
    "location.href=location.pathname+\"/link?\"+q.join(\"&\")+\"#gx-theme=\"+(d.getAttribute(\"data-gx-theme\")||\"dark\")+(d.hasAttribute(\"data-gx-floating\")?\"&gx-floating=1\":\"\")+(cs===\"left\"||cs===\"right\"?\"&gx-controls=\"+cs:\"\")+(isFinite(cv)&&cv>=0?\"&gx-controls-inset=\"+cv:\"\");return;}",
    "try{u=new URL(r,document.baseURI);}catch(x){return;}",
    "if(/^\\/visual\\//.test(location.pathname)&&/^https?:$/.test(location.protocol)&&u.protocol===\"http:\"&&u.host!==location.host",
    "&&/^(localhost|127(\\.\\d{1,3}){3}|\\[::1\\])$/i.test(u.hostname)&&/^\\/visual\\/[0-9a-f]{32}(\\/|$)/.test(u.pathname)){",
    "u=new URL(u.pathname+u.search+u.hash,location.origin);l.setAttribute(\"href\",u.href);}",
    "if(!/^https?:$/.test(u.protocol)||u.href.split(\"#\")[0]===location.href.split(\"#\")[0])return;",
    "l.setAttribute(\"target\",\"_blank\");l.setAttribute(\"rel\",\"noopener\");},true);})();</script>",
);

/// Where `serve` puts the page's answered state for `PAGE_API` to read.
pub(crate) const PAGE_STATE_MARKER: &str = "<!--gx-page-state-->";

/// The page's side of answering: `ghostex.submit(answers)` posts any JSON to the page's own
/// `/answers` route, and `ghostex.answered` / `ghostex.answers` tell a reopened page what was sent.
/// A page that was answered also shows a short note, so a reader who reopens it sees the answers
/// went through even when the page itself ignores the state. The note goes into the page's
/// `[data-gx-answered]` element when it has one, else at the top of the question kit's column
/// (`<gx-questions>`, kit.rs), so it is as wide as the questions, else at the top of the page.
/// In the floating window (`data-gx-floating`, `PAGE_BOOTSTRAP`) the page closes itself once the
/// answers are sent, which the window takes as its cue to close.
///
/// Until then the reader's work is kept on the host: the kit's picks (`__saveDraft("kit", …)`),
/// a page's own `ghostex.saveDraft(value)` (read back as `ghostex.draft`), and the value of every
/// named field outside the kit are posted to the page's `/draft` route 250 ms after the first
/// change not yet saved (typing on never postpones it), and when the page is hidden or closed,
/// and handed back by serve.rs when the page opens again; plain fields are filled back in by
/// themselves. Each draft carries the time of the edit it ends with (`editedAt`), and gxserver
/// never lets an older one replace a newer one (store.rs `store_draft`). `ghostex.__flush()`
/// saves the pending draft synchronously, for the app to call before it takes the page down.
/// A moment after it loads, the page reads the host's draft again (`GET /draft`) and takes it
/// when it is newer than the one it was served and the reader has not changed anything yet
/// (the kit hears this as `gx-draft`).
/// The routes are answers.rs and drafts.rs; serve.rs injects the state.
///
/// CDXC:SessionChat 2026-12-05 DECISION:
/// User, after the long notes typed into a page of 35 questions on a laptop, viewing another computer's session, were gone when Ghostex on the laptop rebuilt and restarted: "we should NEVER lose the notes entered on a live page like this". Supersedes the 2026-11-05 decision ("i typed a lot in the last text area on this one but lost all that text please bring it back for me", issues-1027/page-draft-loss) and keeps all of it: a save goes out at most 250 ms after any change, a refused or failed save (anything but saved, no such page, or already answered) is tried again until it lands, and the desktop page window asks the page to `__flush()` before the app quits and before its Refresh reloads it. Now also: a page's draft and its answers can be as long as a person writes (1 MiB, answers.rs `ANSWERS_BODY_MAX_BYTES`), a save that hangs is given up after 30 s and tried again, and a save gxserver did not keep because another viewer's clock is ahead is sent again as the newest.
/// CDXC:SessionChat 2026-12-05 WHY:
/// The drafts stopped landing long before any limit of gxserver's: Chrome lets a page have at most 64 KiB of `keepalive` requests in flight and counts each one until the page reads its reply, and the page never read it, so once its saves added up to 64 KiB (a few saves of a long page) the browser refused every later one ("Failed to fetch") and the page retried them silently until the app restarted. A save now reads its reply and no longer asks for `keepalive`: the `pagehide` beacon and `__flush()` already cover a page that goes away mid-save, since the draft stays pending until a reply says it was kept. A single draft over 64 KiB was refused by gxserver too (413), and Send of answers that long would have been. A save whose connection hung (a link whose far end went away without closing it) kept `posting` set, so no later save was ever sent. `store_draft` keeps the draft with the later `editedAt`, and the page took its `kept: false` as saved; a reply saying the stored draft was edited later than this page's clock reads now can only come from a clock that runs ahead, so the page saves again after it. `__flush()` does the same synchronously, so a quit right after an edit keeps it too. A save as the page closes goes as a beacon, which Chromium caps at 64 KiB; a larger draft goes as a plain request instead, which a closing browser tab may cut off, so in a browser tab (not the desktop page window, which flushes) the last 250 ms of typing into a draft over 64 KiB can still be lost.
/// CDXC:SessionChat 2026-11-05 WHY:
/// The save used to wait for 300 ms without a keystroke, so steady typing sent nothing, and an app quit (`cargo xtask rebuild` relaunches the app) shuts Chromium down with the page still open: no `pagehide`, no beacon, so everything typed since the last pause was gone, and the reopened page showed the text from before it. A 4xx reply also counted as saved. The page cannot keep a copy of its own: it is sandboxed without `allow-same-origin` (serve.rs), so its origin is opaque and localStorage, sessionStorage and IndexedDB throw. A reload fetches the new document before the old one's `pagehide` beacon lands, so the reloaded page can be served the draft from before the last keystrokes; the read after load picks up the beacon's newer one.
///
/// An exported page (exported.rs, `window.__gxExported = {page, title}`) has no Ghostex behind
/// it: its draft is kept in the browser's own storage instead of posted, it never asks for a newer
/// one, and `ghostex.submit(answers)` (the kit's Send, or a page's own script) shows the answers
/// as JSON with Copy and Download .json instead of sending them (`ghostex.exported` tells a page
/// it is one). The JSON carries the page's id and title, the time, the answers under the keys Send
/// posts, and the kit's per-question detail (`__ghostexKit.describe`, kit/setup.js); import.rs reads it.
///
/// A page written without the v2 marker (version.rs) gets `oldLayout` in that state and shows a
/// one-line notice at the top of the page saying an older visuals guide made it, until the
/// reader closes it; closing posts to the page's `/notice` route (notice.rs), so it stays closed.
///
/// CDXC:SessionChat 2026-10-27 DECISION:
/// User: show the notice "only … when u detect that the opened page is missing something that indicates … v2", and not again for that page once closed. Bundled skills refresh themselves from GitHub main shortly after gxserver starts (agent_skills_remote.rs `spawn_startup_skill_refresh`), so the notice offers nothing to reinstall: it says the agent's next page gets the new look. It is drawn by the page itself, so it shows wherever the page opens (the floating window, the Files view, a browser, the phone).
///
/// CDXC:SessionChat 2026-10-26 WHY:
/// A page on the phone reaches gxserver through the phone's SSH forward, which goes away whenever the link drops and comes back a moment later: the user typed answers into every question on the phone, the drafts stopped landing when the link dropped (their failure was ignored), and Send answered "Failed to fetch" and gave up, so closing the page lost everything typed after the drop. So a draft that does not land stays pending and is posted again until it does, and a send that cannot reach the host (no answer, or a 5xx while gxserver restarts) keeps trying with the answers held, telling the page through `submit`'s second argument; only a refusal from gxserver itself (already sent, no such page, a bad body) ends a send. A retried send that finds the answers already stored (409 after an earlier try whose reply was lost) counts as sent.
/// CDXC:SessionStatus 2026-11-26 DECISION:
/// User: "I wanted it to be gone as soon as I answer." A first send that finds the page already answered (on another device, 409) no longer stays open on "These answers were already sent.": in the floating window and the phone's page sheet it counts as sent and closes them; in a browser tab the page reloads and shows the answers that were sent.
/// SEE-ALSO: apps/mobile/app/modules/ghostex-native/android/src/main/java/expo/modules/ghostexnative/GhostexPortForward.kt (the forward keeps its phone port across reconnects, so the page's address works again once the link is back), apps/mobile/app/src/chat/native/cards/PageSheet.tsx (reads `ghostex.__pending()`, the draft not yet saved, when the sheet closes or the page has to move to a new port, and keeps it until it can be posted: apps/mobile/app/src/chat/native/cards/pageDrafts.ts).
/// CDXC:SessionChat 2026-12-10 DECISION:
/// User approved Q1186 (a page that got answers from its earlier version opens filled in, with a quiet bar to undo), Q1188 (a replaced page says so inside it, with Open newest, and will not send) and Q1189 (a page reads its draft again when it comes back, on focus, on becoming visible, every 30 s while shown and on the app's `__refresh`, so typing done on another device shows). gxserver moves the answers (draft_carry.rs); `notices` and `refresh` here show it.
pub(super) const PAGE_API: &str = r#"<script>(function(){var st=null,leaves=[],draft={},edited=0,servedAt=0,dirty=false,timer=0,posting=false,sending=false,changes=0,pause=0,previewing=false,base=location.pathname.replace(/\/+$/,""),ex=window.__gxExported||null,sh=window.__gxShared||null,exKey=ex?"gx-exported:"+ex.page:sh?"gx-shared:"+sh.page:"",shNameKey="gx-shared-name";
var changing=0,lastChange=null,dropping=null;
/* Whose answers the owner put on a shared page (kit/people.js), told along with theirs (taken.rs). */
var taken=null;
/* CDXC:LivePages 2026-12-24 WHY: a page's own script could call `submit` when it loads, from a timer, or as soon as the reader picks a choice, and the agent got answers the reader never sent. So answers and change requests go out only on a press the browser itself reports (`isTrusted`): a click, or Enter, anywhere but on the kit's own choices and boxes, which only pick. The app's drawn bar and its keys press the kit's buttons from outside the page, and say so with `__press`. A phone app from before `__ghostexHostSubmit` sends a cut-off Send again by calling `submit` itself (pageSheetScript.ts `resendScript`), so there nothing changes. */
var pressedAt=-1e9;
/* The same for every try of one press, so that a Send which leaves cards open goes to the agent once (cards.rs `send_but`). */
function sendId(){try{return Array.prototype.map.call(crypto.getRandomValues(new Uint8Array(16)),function(n){return(n+256).toString(16).slice(1);}).join("");}catch(e){return Date.now().toString(36)+Math.random().toString(36).slice(2);}}
function sawPress(e){
  var t=e.target&&e.target.closest?e.target:null;if(!e.isTrusted)return;
  if(e.type==="keydown"){if(e.key!=="Enter"||e.isComposing)return;if(e.ctrlKey||e.metaKey){pressedAt=performance.now();return;}if(t&&t.closest("textarea,[contenteditable]"))return;}
  if(t&&t.closest("gx-question,.gx-pick,.gx-row,.gx-row-group,[data-question][data-choice]:not([data-gx-solo])")&&!t.closest(".gx-one-foot,.gx-one-line"))return;
  pressedAt=performance.now();
}
addEventListener("click",sawPress,true);addEventListener("keydown",sawPress,true);
function pressed(){return performance.now()-pressedAt<5000||!!window.__ghostexPageSheetScript&&typeof window.__ghostexHostSubmit!=="function";}
var NO_PRESS="Nothing was sent: answers go out only when the reader presses a button.";
/* A request an app took stays on its way for as long as the app tries (gx-core's pending_actions.rs). */
function changeUnderWay(){return!!changing&&Date.now()-changing<240000;}
function changeKey(){try{return Array.prototype.map.call(crypto.getRandomValues(new Uint8Array(16)),function(n){return(n+256).toString(16).slice(1);}).join("");}catch(e){return Date.now().toString(36)+Math.random().toString(36).slice(2);}}
function later(wait){return Math.min(wait?wait*2:1000,10000);}
/* A page's copy online (sharing/online): the computer that takes answers may be off, and GitHub Pages can keep none. */
var WAITS_HERE="Your answers are saved in this browser. The computer they go to can't be reached right now. They are sent when you have this page open while it is on, so open it again later.";
function arrived(why,left){if(!st||!st.waitsHere&&!st.left)return;st.waitsHere=false;st.left=!!left;st.refused=why||"";var old=document.getElementById("gx-answered");if(old)old.remove();document.dispatchEvent(new Event("gx-answers-arrived"));note();}
function note(){if(!st||!st.answered||(st.deliveryFailures&&st.deliveryFailures.owner)||!document.body||document.getElementById("gx-answered"))return;var b=document.createElement("div");b.id="gx-answered";b.setAttribute("role","status");b.setAttribute("style","margin:0 0 12px;padding:8px 12px;border-radius:8px;font:500 12.5px/1.4 var(--font-sans);color:var(--success);background:color-mix(in srgb,var(--success) 12%,transparent);border:1px solid color-mix(in srgb,var(--success) 32%,transparent)");var when="";try{var at=st.answeredAt?new Date(st.answeredAt):null;when=at?" on "+at.toLocaleDateString()+", "+__gxClock(at):"";}catch(e){}if(st.waitsHere||st.refused)b.style.cssText+=";color:var(--gx-fg);background:color-mix(in srgb,var(--warning) 12%,transparent);border-color:color-mix(in srgb,var(--warning) 45%,transparent)";b.textContent=st.waitsHere?WAITS_HERE:st.refused?"Your answers were not taken: "+st.refused:st.unchanged?"Nothing changed, so nothing was sent. The agent has your answers from before.":st.left?"Your answers were sent. The computer they go to can't be reached right now and gets them when it is back. You can close this page.":st.deliveryPending?"Your answers are saved and on their way.":sh&&st.by?"Thanks, "+st.by+"! Your answers were sent"+when+".":st.answers&&st.answers.seen===true?(typeof st.answers.reply==="string"&&st.answers.reply.trim()?"Sent to the agent and marked seen"+when+".":"Marked seen"+when+"."):"Answered"+when+". The agent has your answers.";if(st.waitsHere||st.refused){var own=document.createElement("button");own.type="button";own.textContent="Get my answers as text";own.setAttribute("style","margin-left:8px;padding:2px 10px;border-radius:6px;border:1px solid currentColor;background:transparent;color:inherit;font:inherit;cursor:pointer");own.addEventListener("click",function(){exportAnswers(st.answers);});b.appendChild(own);}var slot=document.querySelector("[data-gx-answered]"),kit=document.querySelector("gx-questions");steady(function(){if(slot)slot.appendChild(b);else if(kit){b.style.margin="0";kit.insertBefore(b,kit.firstChild);}else document.body.insertBefore(b,document.body.firstChild);});}
/* What Ghostex adds above the reader leaves what they read where it is (kit/steady.js, on a page with the kit). */
function steady(work){var kit=window.__ghostexKit;if(kit&&kit.steady)kit.steady(work);else work();}
function mountSharedName(){if(!sh||!sh.answerable||!document.body||document.getElementById("gx-shared-name-wrap"))return;if(!document.getElementById("gx-shared-style")){var css=document.createElement("style");css.id="gx-shared-style";css.textContent="\x23gx-shared-name-wrap{display:flex;flex-wrap:wrap;align-items:center;gap:10px;padding:12px 14px;margin:16px 0 10px;border-radius:12px;background:var(--gx-card);border:1px solid var(--gx-card-border);color:var(--gx-fg);font:13.5px/1.4 var(--font-sans);-webkit-backdrop-filter:blur(18px);backdrop-filter:blur(18px)}\x23gx-shared-name-wrap label{font-weight:600;color:var(--gx-fg);white-space:nowrap}\x23gx-shared-name{flex:1;min-width:180px;height:34px;padding:0 11px;border-radius:8px;border:1px solid var(--gx-line-strong);background:var(--gx-option);color:var(--gx-fg);font:13.5px var(--font-sans);outline:none;box-sizing:border-box}\x23gx-shared-name:focus{border-color:var(--gx-pick)}\x23gx-shared-name-hint{flex-basis:100%;font-size:12px;color:var(--gx-muted)}";document.head.appendChild(css);}var w=document.createElement("div");w.id="gx-shared-name-wrap";w.setAttribute("data-gx-nodraft","1");var lbl=document.createElement("label");lbl.htmlFor="gx-shared-name";lbl.textContent="Your name";var inp=document.createElement("input");inp.id="gx-shared-name";inp.type="text";inp.maxLength=60;inp.required=true;inp.placeholder="Enter your name (required to send)";inp.autocomplete="name";try{var saved=localStorage.getItem(shNameKey);if(saved)inp.value=saved;}catch(e){}inp.addEventListener("input",function(){try{localStorage.setItem(shNameKey,inp.value.trim());}catch(e){}});var hint=document.createElement("div");hint.id="gx-shared-name-hint";hint.textContent="Your answers go back to the person who shared this page, labeled with your name.";w.append(lbl,inp,hint);var sendBar=document.querySelector("gx-questions .gx-send");if(sendBar&&sendBar.parentNode){sendBar.parentNode.insertBefore(w,sendBar);}else{var kit=document.querySelector("gx-questions");if(kit)kit.appendChild(w);else document.body.appendChild(w);}}
function layoutNotice(){if(ex||sh||!st||!st.oldLayout||st.noticeDismissed||!document.body||document.getElementById("gx-layout-notice"))return;var b=document.createElement("div");b.id="gx-layout-notice";b.setAttribute("role","status");var t=document.createElement("span");t.innerHTML="<b>Made with an older Ghostex visuals guide.</b> This page uses the old layout. Agents read the current guide from Ghostex, so the agent&#39;s next page gets the new look.";var x=document.createElement("button");x.type="button";x.textContent="\u00d7";x.setAttribute("aria-label","Close this notice");x.setAttribute("data-gx-tip","Close");x.addEventListener("click",function(){b.remove();st.noticeDismissed=true;fetch(base+"/notice",{method:"POST",body:"{}",keepalive:true}).catch(function(){});});b.append(t,x);document.body.insertBefore(b,document.body.firstChild);}
function body(){return JSON.stringify({draft:draft,editedAt:edited});}
function beaconFits(b){try{return new Blob([b]).size<=65536;}catch(e){return b.length*3<=65536;}}
/* The last edit here came after the answers were sent on another device: Ghostex refused it, so it is nowhere but on this page. */
var late=false;
/* Whether a reload would lose something of the reader's: an edit Ghostex doesn't have, or words in Ask for changes, which no draft keeps. */
function unkept(){var box=document.querySelector(".gx-change-input");return dirty||posting||late||writing()||document.documentElement.hasAttribute("data-gx-asking")||document.documentElement.hasAttribute("data-gx-notes-open")||!!(box&&box.value.trim());}
function settled(status){return status>=200&&status<300||status===404||status===409;}
function due(){timer=0;post();}
function retry(){pause=later(pause);clearTimeout(timer);timer=setTimeout(due,pause);}
function post(leaving){if(previewing||!dirty||(st&&st.answered))return;if(ex||sh){clearTimeout(timer);timer=0;try{localStorage.setItem(exKey,body());}catch(e){}dirty=false;return;}if(leaving){var b=body();if(!(navigator.sendBeacon&&beaconFits(b)&&navigator.sendBeacon(base+"/draft",b)))fetch(base+"/draft",{method:"POST",body:b}).catch(function(){});return;}if(posting)return;clearTimeout(timer);timer=0;posting=true;var at=changes;
reach({method:"POST",body:body()}).then(function(x){posting=false;if(!settled(x.r.status))throw x.r;pause=0;if(x.r.ok&&x.j.kept===false)ahead(at);else if(changes===at||!x.r.ok){dirty=false;late=!x.r.ok;}else post();}).catch(function(){posting=false;retry();});}
function reach(opts){var ctl=window.AbortController?new AbortController():null,hung=setTimeout(function(){if(ctl)ctl.abort();},30000);if(ctl)opts.signal=ctl.signal;return fetch(base+"/draft",opts).then(function(r){return r.json().catch(function(){return{};}).then(function(j){clearTimeout(hung);return{r:r,j:j};});},function(e){clearTimeout(hung);throw e;});}
function ahead(at){posting=true;reach({}).then(function(x){posting=false;if(!settled(x.r.status))throw x.r;if(x.r.ok&&x.j.editedAt>Date.now()){edited=Math.max(edited,x.j.editedAt+1);post();}else if(changes===at||!x.r.ok||x.j.answered){dirty=false;late=!x.r.ok||!!x.j.answered;}else post();}).catch(function(){posting=false;retry();});}
function save(part,value){if(window.__gxReadOnly||previewing||(st&&st.answered))return;if(value==null)delete draft[part];else draft[part]=value;changes++;edited=Math.max(Date.now(),edited+1);dirty=true;if(!timer&&!posting)timer=setTimeout(due,250);}
function sync(method,data){var x=new XMLHttpRequest();x.open(method,base+"/draft",false);x.send(data);var j={};try{j=JSON.parse(x.responseText)||{};}catch(e){}return{status:x.status,j:j};}
function flush(){if(previewing||!dirty||(st&&st.answered))return true;if(ex||sh){post();return true;}clearTimeout(timer);timer=0;try{var x=sync("POST",body());if(x.status===200&&x.j.kept===false){var g=sync("GET",null);if(!settled(g.status))throw g;if(g.status===200&&g.j.editedAt>Date.now()){edited=Math.max(edited,g.j.editedAt+1);x=sync("POST",body());}else x={status:200,j:{}};}if(settled(x.status)&&x.j.kept!==false){dirty=false;late=x.status>=400;pause=0;return true;}}catch(e){}retry();return false;}
/* Whether everything typed so far is with Ghostex, without `flush`'s wait, during which the page stands still. */
function saved(){return new Promise(function(done){var end=Date.now()+8000,tried=false;(function look(){if(!dirty||previewing||(st&&st.answered))return done(true);if(tried&&pause&&!posting||Date.now()>end)return done(false);if(!posting){tried=true;post();}setTimeout(look,40);})();});}
function noticeStyle(){if(document.getElementById("gx-carry-style"))return;var c=document.createElement("style");c.id="gx-carry-style";c.textContent="\x23gx-replaced,\x23gx-carried,\x23gx-taken-back,\x23gx-updating,\x23gx-withdrawn{display:flex;align-items:center;gap:10px;box-sizing:border-box;width:min(100% - 32px,720px);margin:12px auto;padding:8px 8px 8px 14px;border-radius:10px;font:400 13px/1.45 var(--font-sans);color:var(--gx-text);background:var(--gx-card);border:1px solid var(--gx-card-border);-webkit-backdrop-filter:blur(18px);backdrop-filter:blur(18px)}\x23gx-replaced{position:sticky;top:calc(8px + var(--gx-bar-top,0px));z-index:30;background:color-mix(in srgb,var(--gx-warn) 12%,var(--gx-bg));border-color:color-mix(in srgb,var(--gx-warn) 32%,transparent)}\x23gx-updating{border-color:color-mix(in srgb,var(--gx-pick) 38%,transparent)}\x23gx-replaced>span,\x23gx-carried>span,\x23gx-taken-back>span,\x23gx-updating>span,\x23gx-withdrawn>span{flex:1;min-width:0}\x23gx-replaced b,\x23gx-carried b,\x23gx-taken-back b,\x23gx-updating b,\x23gx-withdrawn b{color:var(--gx-fg);font-weight:600}.gx-n-btn{flex:none;height:26px;padding:0 10px;border-radius:7px;border:1px solid var(--gx-line-strong);background:var(--gx-raised);color:var(--gx-fg);font:500 12.5px/24px var(--font-sans);cursor:pointer}.gx-n-btn:hover{background:color-mix(in srgb,var(--gx-fg) 12%,transparent)}.gx-n-x{flex:none;width:24px;height:24px;padding:0;border:0;border-radius:6px;background:transparent;color:var(--gx-muted);font:16px/24px var(--font-sans);cursor:pointer}.gx-n-x:hover{color:var(--gx-fg);background:color-mix(in srgb,var(--gx-fg) 8%,transparent)}";document.head.appendChild(c);}
function gxBar(id,html){var b=document.createElement("div");b.id=id;b.setAttribute("role","status");var t=document.createElement("span");t.innerHTML=html;b.appendChild(t);document.body.insertBefore(b,document.body.firstChild);return b;}
function gxButton(b,label,cls,act){var x=document.createElement("button");x.type="button";x.className=cls;x.textContent=label;x.addEventListener("click",act);b.appendChild(x);return x;}
/* A chat named in the middle of a sentence, as the chat transcript names one: a soft chip with the agent's logo and the title (desktop markdown_links.rs `session_pill_link`).
   CDXC:LivePages 2027-01-01 DECISION: User, of the tooltip "Asks Better place for the queue to explain this card on a Live page.": "name of this agent should be shown different sir, you're just saying it without any indicator here in this tooltip (should have the icon of the agent and look like agent name like we have in chat transcript". Every line of a page that names a chat takes it from here. Only the chat the page belongs to has a known logo; another name is a chip without one. */
function chatChip(name){
  if(!document.getElementById("gx-chat-style")){var c=document.createElement("style");c.id="gx-chat-style";c.textContent=".gx-chat{display:inline-flex;align-items:center;gap:4px;box-sizing:border-box;max-width:min(270px,100%);margin:0 1px;padding:0 5px;border-radius:6px;background:color-mix(in srgb,currentColor 9%,transparent);font-weight:500;line-height:1.35;vertical-align:bottom}.gx-chat>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.gx-chat>i{flex:none;width:12px;height:12px;background:var(--c,currentColor);-webkit-mask:var(--m) center/contain no-repeat;mask:var(--m) center/contain no-repeat}";document.head.append(c);}
  var chip=document.createElement("span"),text=document.createElement("span"),t=st&&st.target,logo=t&&t.title===name?t.logo:null;
  chip.className="gx-chat";text.textContent=name;
  if(logo&&logo.url){var i=document.createElement("i");i.setAttribute("aria-hidden","true");i.style.setProperty("--m",'url("'+logo.url+'")');if(logo.color)i.style.setProperty("--c",logo.color);chip.append(i);}
  chip.append(text);return chip;
}
function gxEsc(t){return String(t==null?"":t).replace(/[&<>"]/g,function(c){return{"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;"}[c];});}
function openNewest(id){var d=document.documentElement,cs=d.getAttribute("data-gx-controls"),cv=parseFloat(d.style.getPropertyValue("--gx-controls-inset"));location.href=base.replace(/[0-9a-f]{32}$/,id)+location.search+"\x23gx-theme="+(d.getAttribute("data-gx-theme")||"dark")+(d.hasAttribute("data-gx-floating")?"&gx-floating=1":"")+(cs==="left"||cs==="right"?"&gx-controls="+cs:"")+(isFinite(cv)&&cv>=0?"&gx-controls-inset="+cv:"")+"&gx-moved=1";}
function carriedSeen(){if(st)delete st.carried;var e=document.getElementById("gx-carried");if(e)e.remove();fetch(base+"/draft",{method:"POST",body:JSON.stringify({carriedSeen:true})}).catch(function(){});}
function undoCarry(){var c=st&&st.carried;if(!c||(st&&st.answered))return;var b=c.before&&typeof c.before==="object"?c.before:{};draft=JSON.parse(JSON.stringify(b));changes++;edited=Math.max(Date.now(),edited+1);dirty=true;post();restoreFields();document.dispatchEvent(new Event("gx-draft"));carriedSeen();}
function notices(){if(!st||ex||sh||previewing||!document.body)return;steady(showNotices);}
function showNotices(){var r=st.replacedBy;if(r&&r.id&&!document.getElementById("gx-replaced")){noticeStyle();var c0=document.getElementById("gx-carried");if(c0)c0.remove();var u0=document.getElementById("gx-updating");if(u0)u0.remove();var b=gxBar("gx-replaced","<b>A newer version replaced this page.</b> "+(st.answered?"":"Your typed answers moved there, so send them from the newest one."));gxButton(b,"Open newest","gx-n-btn",function(){openNewest(r.id);});}var w=st.withdrawn;if(w&&w.by==="user"&&!r&&!document.getElementById("gx-withdrawn")){noticeStyle();var u1=document.getElementById("gx-updating");if(u1)u1.remove();gxBar("gx-withdrawn","<b>Page withdrawn.</b> No answer is needed.");}var cr=st.changeRequest;if(cr&&!r&&!w&&!st.answered&&!document.getElementById("gx-updating")){noticeStyle();var who=cr.targetState==="waiting_computer"&&cr.computerName?"Waiting for "+gxEsc(cr.computerName)+" to reconnect.":cr.targetTitle?"Waiting for "+chatChip(cr.targetTitle).outerHTML+" to publish a new version.":"Waiting for the agent to publish a new version.";gxBar("gx-updating","<b>Changes requested.</b> "+who);}var tb=st.takenBack;if(tb&&!r&&!w&&!st.answered&&!document.getElementById("gx-taken-back")){noticeStyle();gxBar("gx-taken-back",tb.reached===false?"<b>You took your answer back.</b> The agent never got it. Change it and send it.":tb.moved?"<b>You already answered an earlier version.</b> Send again if you want to change something, and the agent is told what changed.":"<b>You took your answer back.</b> The agent wasn't told. Change it and send it again, and the agent is told what changed.");}var c=st.carried;if(c&&!tb&&!window.__gxReadOnly&&!r&&!w&&!st.answered&&(c.count>0||c.cleared>0)&&!document.getElementById("gx-carried")){noticeStyle();var n=[c.count||!c.cleared?c.count===1?"1 answer":c.count+" answers":"",c.cleared?c.cleared===1?"1 cleared pick":c.cleared+" cleared picks":""].filter(Boolean).join(" and ");var k=gxBar("gx-carried","<b>Brought over "+n+"</b> from your earlier draft"+(c.fromTitle?" of “"+gxEsc(c.fromTitle)+"”":"")+".");gxButton(k,"Undo","gx-n-btn",undoCarry);var x=gxButton(k,"×","gx-n-x",carriedSeen);x.setAttribute("aria-label","Close");x.setAttribute("data-gx-tip","Close");}}
/* Someone is typing in a field, or their input method has a word open: a newer draft from another device waits for the next look, or it would change the text under them. */
var typedAt=-1e9,wording=null;function writing(){if(wording&&(document.activeElement!==wording||wording.getAttribute("contenteditable")==="false"))wording=null;return !!wording||performance.now()-typedAt<4000;}
document.addEventListener("input",function(e){if(e.isTrusted)typedAt=performance.now();},true);
document.addEventListener("compositionstart",function(e){wording=e.target;},true);document.addEventListener("compositionend",function(){wording=null;typedAt=performance.now();},true);
var lastRefresh=0;function refresh(){if(previewing||ex||sh||(st&&st.answered)||Date.now()-lastRefresh<1500)return;lastRefresh=Date.now();fetch(base+"/draft").then(function(r){return r.ok?r.json():null;}).then(function(j){if(!j||previewing||(st&&st.answered))return;if(j.answered===true&&!sending){if(!unkept())showStored();return;}if(st){if(j.replacedBy)st.replacedBy=j.replacedBy;if(j.withdrawn)st.withdrawn=j.withdrawn;if(j.changeRequest){st.changeRequest=j.changeRequest;changing=0;}else if(!changeUnderWay()&&st.changeRequest){delete st.changeRequest;var up=document.getElementById("gx-updating");if(up)up.remove();}if(j.changeUnsent){st.changeUnsent=j.changeUnsent;changing=0;}else delete st.changeUnsent;if(j.target)st.target=j.target;if("sentCards" in j)st.sentCards=j.sentCards;if(j.carried&&!st.carried&&!writing()&&j.editedAt>edited)st.carried=j.carried;}if(!dirty&&!posting&&!writing()&&j.editedAt>edited){draft=j.draft&&typeof j.draft==="object"?j.draft:{};edited=servedAt=j.editedAt;restoreFields();document.dispatchEvent(new Event("gx-draft"));}notices();document.dispatchEvent(new Event("gx-page-meta"));}).catch(function(){});} addEventListener("focus",refresh); document.addEventListener("visibilitychange",function(){if(document.visibilityState==="visible")refresh();}); setInterval(function(){if(document.visibilityState==="visible")refresh();},30000);
/* An answered page whose answers are taken back, and one put back, here or on another device, shows it by itself (take_back.rs): it can stand in the Inbox, a Catch up, the phone or a browser tab, and none of those has to know. `stored` is false while answers handed to the app are not at gxserver yet, unless they were taken back since the page went out (`backAt`). */
var stored=false;function reopened(){if(previewing||sending||ex||sh||!st||document.visibilityState!=="visible"||!(st.answered||st.takenBack))return;fetch(base+"/draft").then(function(r){return r.ok?r.json():null;}).then(function(j){if(!j||previewing||sending||!st)return;var now=j.answered===true;if(st.answered?now||!(stored||j.takenBackAt>st.backAt):!now){stored=stored||now;return;}if(!st.answered&&unkept())return;showStored();}).catch(function(){});}
function showStored(){try{flush();if(document.documentElement.hasAttribute("data-gx-floating"))history.replaceState(history.state,"",location.pathname+location.search+"\x23gx-floating=1");}catch(e){}location.reload();}
setInterval(reopened,/[?&]gx-surface=(web_)?catch_up(&|$)/i.test(location.search)?1000:4000);
/* People who answer the page's share link show on the open page by themselves (people.rs; kit/setup.js takes `gx-people`).
   CDXC:Sharing 2026-12-29 DECISION: User: "issue with share link for live page is that when someone answers i have to close and open it to see that answers came". So the open page asks for new answers and takes them in where it stands: never a reload, which would lose the reader's place, a playing film and a half-typed note. It asks often only while it is on screen and shared or already answered by someone.
   WHY asking and not one held request: a browser gives a computer's address six connections, and a few open pages would use them up.
   `unseenSince` is when the first answer came that the user has not seen: the kit marks those (`data-gx-new`), and the notice in the app goes once one of them was on screen while the user was at the page: a pointer, wheel, key or touch after they showed. */
var people={rev:"",asOf:0,told:0,at:0,since:0,timer:0,wait:0,busy:false,off:!!(ex||sh)||!/\/visual\/[0-9a-f]{32}$/.test(base),list:null,known:null,near:false,often:false,show:window.__gxShowNew?performance.now()+8000:0};
function peopleLater(ms){clearTimeout(people.timer);if(!people.off)people.timer=setTimeout(askPeople,ms);}
function askPeople(){
  clearTimeout(people.timer);if(people.off||people.busy||document.visibilityState!=="visible")return;
  people.busy=true;
  var ctl=window.AbortController?new AbortController():null,hung=setTimeout(function(){if(ctl)ctl.abort();},15000);
  fetch(base+"/people?after="+people.rev,ctl?{signal:ctl.signal}:{}).then(function(r){
    if(r.status===404){people.off=true;return null;}
    if(!r.ok)throw r;return r.json();
  }).then(function(j){
    clearTimeout(hung);people.busy=false;people.wait=0;if(!j||!j.ok)return;
    if(people.known===null)people.known=JSON.stringify(st&&st.outsideAnswers||[]);
    var fresh=Array.isArray(j.outsideAnswers)?j.outsideAnswers:null,text=fresh?JSON.stringify(fresh):people.known,since=j.unseenSince||0,news=text!==people.known;
    people.rev=j.rev;people.asOf=j.asOf;people.often=j.shared||text!=="[]";
    if(news||since&&since!==people.since){
      if(!since)since=people.since;
      people.known=text;people.since=since;people.at=performance.now();people.near=false;if(news)people.list=fresh;
      document.dispatchEvent(new CustomEvent("gx-people",{detail:{since:since}}));
    }
    seePeople();peopleLater(people.often?1500:10000);
  }).catch(function(){clearTimeout(hung);people.busy=false;people.wait=later(people.wait);peopleLater(people.wait);});
}
function peopleInView(){
  var marks=document.querySelectorAll("[data-gx-new]");if(!marks.length)return true;
  return Array.prototype.some.call(marks,function(m){var r=m.getBoundingClientRect();return r.height>0&&r.bottom>0&&r.top<innerHeight&&r.right>0&&r.left<innerWidth;});
}
/* Told again only for answers that came later. */
function seePeople(){
  if(people.off||!people.since||people.told>=people.asOf||!people.near||document.visibilityState!=="visible"||!peopleInView())return;
  var upTo=people.asOf;people.told=upTo;
  fetch(base+"/people",{method:"POST",body:JSON.stringify({seenAsOf:upTo})}).then(function(r){if(!r.ok)throw r;people.since=0;document.dispatchEvent(new Event("gx-people-seen"));}).catch(function(){if(people.told===upTo)people.told=0;});
}
["pointermove","pointerdown","wheel","keydown","touchstart"].forEach(function(n){addEventListener(n,function(e){if(!e.isTrusted||performance.now()-people.at<250)return;people.near=true;seePeople();},{capture:true,passive:true});});
addEventListener("scroll",function(){if(people.near)seePeople();},{capture:true,passive:true});
addEventListener("focus",askPeople);document.addEventListener("visibilitychange",function(){people.near=false;if(document.visibilityState==="visible")askPeople();else clearTimeout(people.timer);});
if(!people.off){if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",function(){setTimeout(askPeople,0);});else setTimeout(askPeople,0);}
function newer(){if(previewing||ex||sh||changes||(st&&st.answered))return;fetch(base+"/draft").then(function(r){return r.ok?r.json():null;}).then(function(j){if(!j||previewing||changes||writing()||(st&&st.answered)||!(j.editedAt>servedAt))return;draft=j.draft&&typeof j.draft==="object"?j.draft:{};edited=servedAt=j.editedAt;restoreFields();document.dispatchEvent(new Event("gx-draft"));}).catch(function(){});}
addEventListener("pagehide",function(){post(true);});
document.addEventListener("visibilitychange",function(){if(document.visibilityState==="hidden")post();});
var restoring=false;
function fieldKey(el){if(!el||!el.tagName||(el.closest&&el.closest("gx-questions,[data-gx-nodraft]")))return null;var tag=el.tagName,type=(el.type||"").toLowerCase(),name=el.name||el.id;if(!name||!/^(INPUT|TEXTAREA|SELECT)$/.test(tag)||/^(password|file|hidden|submit|button|reset|image)$/.test(type))return null;if(type==="radio")return"radio:"+name;if(type==="checkbox")return"check:"+name+":"+el.value;return"value:"+name;}
function fieldValue(el){var type=(el.type||"").toLowerCase();if(type==="checkbox")return el.checked;if(type==="radio")return el.checked?el.value:undefined;return el.value;}
function noteField(e){if(restoring)return;var key=fieldKey(e.target);if(!key)return;var value=fieldValue(e.target);if(value===undefined)return;var fields=draft.fields&&typeof draft.fields==="object"?draft.fields:{};fields[key]=value;save("fields",fields);}
document.addEventListener("input",noteField,true);document.addEventListener("change",noteField,true);
function restoreFields(){var fields=draft.fields;if(!fields||typeof fields!=="object"||(st&&st.answered))return;restoring=true;try{Array.prototype.forEach.call(document.querySelectorAll("input,textarea,select"),function(el){var key=fieldKey(el);if(!key||!(key in fields))return;var value=fields[key],type=(el.type||"").toLowerCase();if(type==="checkbox")el.checked=!!value;else if(type==="radio")el.checked=el.value===value;else el.value=value;el.dispatchEvent(new Event("input",{bubbles:true}));el.dispatchEvent(new Event("change",{bubbles:true}));});}finally{restoring=false;}}
function exportAnswers(answers){var kit=window.__ghostexKit,qs=null;try{qs=kit&&kit.describe?kit.describe(answers):null;}catch(e){}
var out={ghostexPageAnswers:1,page:(ex||sh).page,title:(ex||sh).title||document.title||"",exportedAt:new Date().toISOString(),answers:answers&&typeof answers==="object"?answers:{value:answers===undefined?null:answers}};if(qs)out.questions=qs;
var text=JSON.stringify(out,null,2),name=(String((ex||sh).title||"page").toLowerCase().replace(/[^a-z0-9]+/g,"-").replace(/^-+|-+$/g,"").slice(0,60)||"page")+"-answers.json";
if(!document.getElementById("gx-export-style")){var css=document.createElement("style");css.id="gx-export-style";css.textContent="\x23gx-export{position:fixed;inset:0;z-index:2147483646;display:flex;align-items:center;justify-content:center;padding:24px;box-sizing:border-box;background:rgba(0,0,0,.32);-webkit-backdrop-filter:blur(6px);backdrop-filter:blur(6px)}.gx-export-card{width:min(640px,100%);max-height:calc(100vh - 48px);box-sizing:border-box;display:flex;flex-direction:column;gap:12px;padding:20px;border-radius:16px;background:var(--gx-raised);border:1px solid var(--gx-card-border);box-shadow:var(--gx-glass-shadow);color:var(--gx-fg);font:14px/1.45 var(--font-sans);-webkit-backdrop-filter:blur(24px);backdrop-filter:blur(24px)}.gx-export-head{display:flex;align-items:center;gap:8px}.gx-export-title{flex:1;font-weight:600;font-size:16px}.gx-export-x{border:0;background:transparent;color:var(--gx-muted);font-size:20px;line-height:1;cursor:pointer;padding:2px 6px;border-radius:6px}.gx-export-lede{margin:0;color:var(--gx-text)}.gx-export-json{flex:1;min-height:180px;max-height:50vh;resize:vertical;width:100%;box-sizing:border-box;padding:10px 12px;border-radius:10px;border:1px solid var(--gx-line-strong);background:var(--gx-code-bg);color:var(--gx-fg);font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace}.gx-export-bar{display:flex;flex-wrap:wrap;align-items:center;gap:8px;justify-content:flex-end}.gx-export-status{flex:1;min-width:120px;color:var(--gx-muted);font-size:12.5px}.gx-export-bar button{height:32px;padding:0 14px;border-radius:8px;font:500 13px var(--font-sans);cursor:pointer;border:1px solid var(--gx-line-strong);background:var(--gx-option);color:var(--gx-fg)}.gx-export-bar .gx-export-save{background:var(--gx-control);color:var(--background);border-color:transparent}";document.head.appendChild(css);}
var old=document.getElementById("gx-export");if(old)old.remove();var w=document.createElement("div");w.id="gx-export";w.setAttribute("role","dialog");w.setAttribute("aria-modal","true");w.setAttribute("aria-labelledby","gx-export-title");
w.innerHTML='<div class="gx-export-card"><div class="gx-export-head"><div id="gx-export-title" class="gx-export-title">Your answers</div><button type="button" class="gx-export-x" aria-label="Close" data-gx-tip="Close">\u00d7</button></div><p class="gx-export-lede">Send the file, or this text, back to whoever shared the page with you. They import it in Ghostex, and their agent gets your answers.</p><textarea class="gx-export-json" readonly spellcheck="false" aria-label="Your answers as JSON"></textarea><div class="gx-export-bar"><span class="gx-export-status" role="status"></span><button type="button" class="gx-export-copy">Copy</button><button type="button" class="gx-export-save">Download .json</button></div></div>';
var ta=w.querySelector("textarea"),status=w.querySelector(".gx-export-status");ta.value=text;
function close(){w.remove();document.removeEventListener("keydown",esc,true);}function esc(e){if(e.key==="Escape"){e.preventDefault();close();}}
w.addEventListener("click",function(e){if(e.target===w)close();});w.querySelector(".gx-export-x").addEventListener("click",close);document.addEventListener("keydown",esc,true);
w.querySelector(".gx-export-copy").addEventListener("click",function(){function done(){status.textContent="Copied.";}function by(){ta.focus();ta.select();try{if(!document.execCommand("copy"))throw 0;done();}catch(e){status.textContent="Select the text and copy it.";}}if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(text).then(done,by);else by();});
w.querySelector(".gx-export-save").addEventListener("click",function(){var url=URL.createObjectURL(new Blob([text],{type:"application/json"})),a=document.createElement("a");a.href=url;a.download=name;document.body.appendChild(a);a.click();a.remove();setTimeout(function(){URL.revokeObjectURL(url);},4000);status.textContent="Saved as "+name+".";});
document.body.appendChild(w);w.querySelector(".gx-export-save").focus();}
function sharedPost(payload){return fetch("/__gx_share/answers",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(payload)});}
function retryDelivery(id){
  var payload={retryDeliveryId:id};
  var request=sh?sharedPost(payload):fetch(base+"/answers",{method:"POST",body:JSON.stringify(payload)});
  return request.then(function(r){return r.json().then(function(j){
    if(!r.ok||!j.ok)throw new Error(j.error||"Could not send the saved answers again.");
    if(st&&st.deliveryFailures)delete st.deliveryFailures[sh?"owner":id];
    if(st&&(sh||id==="owner")){st.deliveryPending=true;note();}
  });});
}
var coming=false;
function sharedReceipt(){
  if(!sh)return;
  var id;try{id=localStorage.getItem(exKey+":receipt");}catch(e){}
  if(!id)return;
  /* Until this is back nobody knows whether the visitor answered, so nothing says that they did not (kit/question_list.js `waiting`). */
  coming=true;var known=function(){if(!coming)return;coming=false;document.dispatchEvent(new Event("gx-answers-known"));};setTimeout(known,8000);
  sharedPost({checkDeliveryId:id}).then(function(r){return r.ok?r.json():null;}).then(function(j){
    if(!j||!j.ok||(st&&st.answered))return;
    st={answered:true,answers:j.answers,answeredAt:j.answeredAt,by:j.by,deliveryPending:j.deliveryPending,waitsHere:!!j.waitsHere,left:!!j.left,refused:j.refused||"",
      deliveryFailures:j.failure?{owner:j.failure}:{},receipt:id};
    var name=document.getElementById("gx-shared-name");if(name)name.disabled=true;
    note();
    document.dispatchEvent(new Event("gx-answers-restored"));
  }).catch(function(){}).then(known);
}
/* The app a framed page tells what the reader asked for. `ghostex web` runs on a port of its own on this computer, so the page's own origin would never reach it; any other site that frames a page hears nothing, since the message carries the reader's words. */
function frameOrigin(){var o="";try{o=location.ancestorOrigins&&location.ancestorOrigins[0]||new URL(document.referrer).origin;}catch(e){}return /^http:[/][/](127[.]0[.]0[.]1|localhost)(:[0-9]+)?$/.test(o)?o:location.origin;}
/* CDXC:PendingActions 2026-12-30 DECISION: User: "I tried to send it by clicking Submit, or whatever the button at the bottom is. The button went away ... but I still can't submit. The page stays in my view." and "whatever I sent, I have to send it again. It didn't send, which sucks." The page gives what it sends to the app that shows it (`__ghostexHostSubmit`, `__ghostexHostChange`) and shows it as sent only once the app says it has it (the event `ghostexHostTook`, apps/desktop/src/app/pending_actions.rs `answer_hand_off`). Not taken, no word in time, or the page goes away first: the page sends it itself, and gxserver takes one answer per page, so it arrives once. An app from before 2026-12-30 (`confirms` missing) says nothing and drops what comes from another page than its window was opened on, so a page its window moved on to (`gx-moved`, `openNewest` and gone.rs) sends for itself there. False when the page has to send it now. */
var HAND_OFF_WAIT_MS=4000;
function handTo(name,message,route,taken,own){var host=window[name];if(typeof host!=="function")return false;var says=host.confirms===true;if(!says&&/[#&]gx-moved=1(&|$)/.test(location.hash))return false;post(true);
var over=false,late=0,key="";if(says){key=Math.random().toString(36).slice(2)+Date.now();message.reply=key;message.at=Date.now();message.draft=body();}
function end(act){if(over)return;over=true;clearTimeout(late);window.removeEventListener("ghostexHostTook",heard);window.removeEventListener("pagehide",goes);act();}
function heard(e){if(e.detail&&e.detail.reply===key)end(e.detail.took===true?taken:own);}
function goes(){end(function(){var b=message.body;try{if(navigator.sendBeacon&&beaconFits(b)&&navigator.sendBeacon(base+route,b))return;}catch(e){}fetch(base+route,{method:"POST",body:b}).catch(function(){});});}
if(says){window.addEventListener("ghostexHostTook",heard);window.addEventListener("pagehide",goes);}
var handed=false;try{handed=host(JSON.stringify(message))===true;}catch(e){}
if(!handed){end(function(){});return false;}
if(says)late=setTimeout(function(){end(own);},HAND_OFF_WAIT_MS);else end(taken);return true;}
/* Where the reader answers, for the answers log. */
function pageMeta(){var m=/[?&]gx-surface=([a-z0-9_-]{1,32})(&|$)/i.exec(location.search),s=m?m[1].toLowerCase():"";if(s==="catch_up")return{sender:"desktop",surface:"catch_up"};if(s==="web_catch_up")return{sender:"web",surface:"catch_up"};if(s==="files_view")return{sender:"desktop",surface:"files_view"};if(s)return{sender:"desktop",surface:s};if(document.documentElement.hasAttribute("data-gx-floating"))return{sender:"desktop",surface:"visual_page_window"};if(window.parent!==window)return{sender:"web",surface:"web_frame"};return{sender:"browser",surface:"browser_tab"};}
window.ghostex={get exported(){return ex;},get shared(){return sh;},get answered(){return!!(st&&st.answered);},get answersComing(){return coming;},get kept(){return st&&st.waitsHere?"Saved in this browser":st&&st.left?"Your answers were sent":st&&st.refused?"Not taken":"";},get awaitsSeen(){return!!(st&&st.awaitsSeen);},get answers(){return st&&st.answered?st.answers:null;},get outsideAnswers(){return people.list||(st&&Array.isArray(st.outsideAnswers)?st.outsideAnswers:[]);},
/* Opened from the notice about new answers: the kit goes to them (the app calls it, `gx-answers=1` in the address does). */
__showNew:function(){people.show=performance.now()+8000;askPeople();document.dispatchEvent(new CustomEvent("gx-people",{detail:{since:people.since}}));},get __showsNew(){return performance.now()<people.show;},__shownNew:function(){people.show=0;},
get changeRequest(){return st&&st.changeRequest||null;},get changePending(){return changeUnderWay();},get changeUnsent(){return st&&!st.answered&&st.changeUnsent||null;},get withdrawn(){return st&&st.withdrawn||null;},get takenBack(){return st&&!st.answered&&st.takenBack||null;},get target(){return st&&st.target||null;},
/* A change request goes out without holding the page (CDXC:LivePages 2026-12-24 in kit/setup.js): a host that offers `__ghostexHostChange` takes `{path, body, title, changeId, note}` as JSON, posts the body to this page's /request-changes itself and closes the page on the press. It is a hook of its own because an app that knows only `__ghostexHostSubmit` posts what it takes to /answers. Elsewhere the page posts it and closes once gxserver has it, which is before the agent does; a lost connection is tried again for a minute, `waiting` hears why, and the same `changeId` goes along each time so it is sent once. */
requestChanges:function(changeNote,kitDraft,pickedSoFar,pictures,waiting){
  if(ex||sh)return Promise.reject(new Error("Change requests are only available inside Ghostex."));
  if(window.__gxReadOnly)return Promise.reject(new Error(window.__gxReadOnlyWhy||"This page is read-only."));
  if(!pressed())return Promise.reject(new Error(NO_PRESS));
  var text=String(changeNote||"").trim(),payloadDraft=Object.assign({},draft);if(kitDraft&&typeof kitDraft==="object")payloadDraft.kit=kitDraft;
  var ask={note:text,draft:payloadDraft,pickedSoFar:pickedSoFar&&typeof pickedSoFar==="object"?pickedSoFar:undefined,images:pictures&&pictures.length?pictures:undefined};
  var same=JSON.stringify(ask);if(!lastChange||lastChange.same!==same)lastChange={same:same,id:changeKey()};
  var id=lastChange.id,reqBody=JSON.stringify(Object.assign({changeId:id},ask)),began=Date.now(),wait=0;
  function asked(j){changing=0;if(st){delete st.changeUnsent;st.changeRequest={note:text,requestedAtMs:j.requestedAtMs||Date.now(),targetTitle:j.targetTitle||"",targetState:j.targetState||"sent",computerName:j.computerName||null};}notices();}
  function tell(phase,why){try{if(window.parent&&window.parent!==window)window.parent.postMessage({type:"ghostexPageChange",phase:phase,pageId:base.split("/").pop()||"",changeId:id,title:document.title,note:text,error:why||""},frameOrigin());}catch(e){}}
  changing=Date.now();
  return new Promise(function(resolve,reject){
    if(handTo("__ghostexHostChange",{path:location.pathname,body:reqBody,title:document.title,changeId:id,note:text},"/request-changes",function(){dirty=false;clearTimeout(timer);timer=0;resolve({ok:true,handedOff:true});},function(){attempt();}))return;
    function failed(why){changing=0;tell("failed",why);reject(new Error(why));}
    function again(why){if(Date.now()-began>60000){failed(why);return;}if(typeof waiting==="function")try{waiting("Not sent yet: "+why+" Trying again\u2026 What you wrote is kept.");}catch(e){}wait=later(wait);setTimeout(attempt,wait);}
    function attempt(){var ctl=window.AbortController?new AbortController():null,hung=setTimeout(function(){if(ctl)ctl.abort();},30000);
      fetch(base+"/request-changes",{method:"POST",body:reqBody,signal:ctl?ctl.signal:undefined}).then(function(r){return r.json().catch(function(){return{};}).then(function(j){clearTimeout(hung);
        if(r.ok&&j.ok){asked(j);tell("settled");resolve(j);if(window.parent===window)window.close();}
        else if(r.status>=500||r.status===408||r.status===429)again("Ghostex was busy.");
        else failed(j.error||"Could not send your change request.");
      });}).catch(function(){clearTimeout(hung);again("Ghostex can't be reached.");});}
    tell("pending");attempt();
  });
},
/* The reader's answers so far as a change request carries them, and where a framed page's word goes, for the app's own box (kit/setup.js `hostBox`). */
__frameOrigin:frameOrigin,
__draftWith:function(kitDraft){var all=Object.assign({},draft);if(kitDraft&&typeof kitDraft==="object")all.kit=kitDraft;return all;},
/* Cancel on a request that was not sent lets its words go, up to the version this page showed. */
dropUnsentChange:function(){if(!st||!st.changeUnsent)return;var at=st.changeUnsent.at;delete st.changeUnsent;var p=fetch(base+"/request-changes",{method:"POST",body:JSON.stringify(typeof at==="number"?{discard:true,at:at}:{discard:true})}).catch(function(){}).then(function(){if(dropping===p)dropping=null;});dropping=p;},
/* Cards sent on their own (kit/send_one.js, cards.rs): what the page knows of them, a press, a fresh look, and the page being answered once its last card went out. */
get sentCards(){return st?st.sentCards:undefined;},get anyCard(){return!!(st&&st.anyCard);},
/* The Live pages asked for from its cards (kit/card_page.js, card_pages.rs). */
get cardPages(){return st&&!st.answered?st.cardPages||null:null;},
__card:function(ask){
  var ctl=window.AbortController?new AbortController():null,opts={method:"POST",body:JSON.stringify(Object.assign({meta:pageMeta(),taken:taken||undefined},ask))};if(ctl){opts.signal=ctl.signal;setTimeout(function(){ctl.abort();},30000);}
  return fetch(base+"/card",opts).then(function(r){return r.json().catch(function(){return{};}).then(function(j){
    if(r.ok&&j.ok)return j;
    if(j.answered)location.reload();
    var e=new Error(j.error||"The card was not sent. Try again.");e.cards=j.cards;e.cardPages=j.cardPages;throw e;
  });},function(){throw new Error("Not sent: Ghostex can't be reached. Try again.");});
},
__cards:function(){return fetch(base+"/draft").then(function(r){return r.ok?r.json():null;}).catch(function(){return null;});},
__allSent:function(answers){st=Object.assign({},st,{answered:true,answers:answers,answeredAt:new Date().toISOString()});draft={};dirty=false;clearTimeout(timer);note();},
get deliveryPending(){return !!(st&&st.deliveryPending);},
deliveryFailure:function(id){return st&&st.deliveryFailures&&st.deliveryFailures[id]||"";},
retryDelivery:function(id){return retryDelivery(sh&&id==="owner"?st.receipt:id);},
get draft(){return draft.page===undefined?null:draft.page;},saveDraft:function(value){save("page",value===undefined?null:value);},
submit:function(answers,retrying){var body=JSON.stringify({answers:answers===undefined?null:answers,meta:pageMeta(),taken:taken||undefined,open:leaves.length?leaves:undefined,sendId:leaves.length?sendId():undefined}),tries=0,wait=0;return new Promise(function(resolve,reject){if(previewing){reject(new Error("You are previewing someone else's answers. Press Back to return to your page."));return;}if(st&&st.replacedBy&&!ex&&!sh){reject(new Error("A newer version replaced this page, and your answers moved there. Open the newest one to send them."));return;}if(window.__gxReadOnly){reject(new Error(window.__gxReadOnlyWhy||"This page was posted by a Worker, so it is read-only here. Nothing was sent: answer through your coordinator."));return;}
if(!pressed()){reject(new Error(NO_PRESS));return;}
sending=true;var no=reject,yes=resolve;reject=function(e){sending=false;no(e);};resolve=function(v){sending=false;yes(v);};
if(ex){exportAnswers(answers);resolve({exported:true});return;}
if(sh){
  if(!sh.answerable){reject(new Error("This shared page has no open questions to answer."));return;}
  var inp=document.getElementById("gx-shared-name"),name=(inp?inp.value:"").trim();
  if(!name){try{name=(localStorage.getItem(shNameKey)||"").trim();}catch(e){}}
  if(!name){if(inp){inp.focus();inp.scrollIntoView({behavior:"smooth",block:"center"});}reject(new Error("Please enter your name before sending your answers."));return;}
  var id=crypto.randomUUID?crypto.randomUUID():null;
  try{localStorage.setItem(shNameKey,name);if(id)localStorage.setItem(exKey+":receipt",id);}catch(e){}
  var payload={name:name,answers:answers===undefined?null:answers,submissionId:id};
  function sharedAttempt(){
    sharedPost(payload).then(function(r){return r.json().catch(function(){return{};}).then(function(j){
      if(r.ok&&j.ok){if(inp)inp.disabled=true;sent(j);}
      else if(r.status>=500&&id){laterShared();}
      else{reject(new Error(j.error||"Your answers were not sent."));}
    });},function(){if(id)laterShared();else reject(new Error("Could not reach the shared page. Your answers are kept."));});
  }
  function laterShared(){
    if(typeof retrying==="function")try{retrying("The shared page can't be reached. Trying again… Your answers are kept.");}catch(e){}
    wait=later(wait);setTimeout(sharedAttempt,wait);
  }
  sharedAttempt();return;
}

function notifyParent(phase,err,same,open){try{if(!sh&&window.parent&&window.parent!==window){var seenOnly=answers&&answers.seen===true&&Object.keys(answers).every(function(k){return k==="seen"||answers[k]==null||(typeof answers[k]==="string"&&!answers[k].trim());});window.parent.postMessage({type:"ghostexPageSubmit",phase:phase,pageId:base.split("/").pop()||"",seenOnly:!!seenOnly,unchanged:!!same,leftOpen:!!open,error:err||""},frameOrigin());}}catch(e){}}
function noTakenBackBar(){var tk=document.getElementById("gx-taken-back");if(tk)tk.remove();}
/* Cards that wait for their Live page keep the page open (cards.rs `send_but`): where nothing closed it, it shows itself as it is now. */
function sent(j){stored=true;notifyParent("settled","",j.unchanged,j.leftOpen);if(j.leftOpen){draft={};dirty=false;clearTimeout(timer);location.reload();return;}st={answered:true,answers:answers,answeredAt:j.answeredAt,deliveryPending:!!j.deliveryPending,by:j.by,unchanged:!!j.unchanged,waitsHere:!!j.waitsHere,left:!!j.left};draft={};dirty=false;clearTimeout(timer);if(sh)try{localStorage.removeItem(exKey);}catch(e){}note();noTakenBackBar();if(!sh&&!j.unchanged&&document.documentElement.hasAttribute("data-gx-floating"))setTimeout(function(){window.close();},700);resolve(j);}
function again(why){if(typeof retrying==="function")try{retrying("Not sent yet: "+(typeof why==="string"?why:"Ghostex can't be reached.")+" Trying again… Your answers are kept.");}catch(e){}wait=later(wait);setTimeout(attempt,wait);}
function attempt(){tries++;if(tries===1)notifyParent("pending","");fetch(base+"/answers",{method:"POST",body:body}).then(function(r){return r.json().catch(function(){return{};}).then(function(j){if(r.ok&&j.ok)sent(j);else if(r.status===409&&(tries>1||document.documentElement.hasAttribute("data-gx-floating")))sent(j);else if(r.status===409)location.reload();else if(r.status>=500)again(j.waitsFor);else{if(j.unsentChange){document.dispatchEvent(new Event("gx-unsent-change"));lastRefresh=0;refresh();}var msg=j.error||"Your answers were not sent.";notifyParent("failed",msg);reject(new Error(msg));}});},again);}
/* CDXC:PendingActions 2026-12-07 WHY: the page window that offers `__ghostexHostSubmit` (the desktop's, apps/desktop/src/app/window/visual_page_modal/page_submit.js) takes the answers into the app's pending actions and closes the window on the click; the app sends them to this page's /answers and shows a row in the sidebar until they land. Waiting here for gxserver's reply, which a busy gxserver gave after more than 15 seconds, is what kept the window open. The last typing goes as a draft beacon first, so a send that fails for good leaves it on the page. A host without the hook keeps the wait. */
function handOff(){return handTo("__ghostexHostSubmit",{path:location.pathname,body:body,title:document.title},"/answers",function(){st={answered:true,answers:answers,answeredAt:new Date().toISOString(),deliveryPending:true,backAt:st&&st.takenBack&&st.takenBack.atMs||0};draft={};dirty=false;clearTimeout(timer);noTakenBackBar();resolve({ok:true,handedOff:true,deliveryPending:true});},attempt);}
function go(){if(!handOff())attempt();}
if(dropping)dropping.then(go);else go();});},
__chatChip:chatChip,__arrived:arrived,__press:function(){pressedAt=performance.now();},__setTaken:function(who){taken=who;},__leaveOpen:function(keys){leaves=keys||[];},__pressed:pressed,__refresh:function(){lastRefresh=0;refresh();},__draft:function(part){return draft[part]===undefined?null:draft[part];},__saveDraft:save,__pending:function(){return dirty&&!(st&&st.answered)?draft:null;},__pendingAt:function(){return dirty&&!(st&&st.answered)?edited:null;},__flush:flush,__saved:saved,__setPreview:function(on){previewing=!!on;},
__state:function(s){st=s;stored=!!(s&&s.answered);draft=s&&!s.answered&&s.draft&&typeof s.draft==="object"?s.draft:{};edited=servedAt=s&&typeof s.draftEditedAt==="number"?s.draftEditedAt:0;if(ex||sh){try{var kept=JSON.parse(localStorage.getItem(exKey)||"null");if(kept&&kept.draft&&typeof kept.draft==="object"){draft=kept.draft;edited=servedAt=+kept.editedAt||0;}}catch(e){}}var ready=function(){note();restoreFields();layoutNotice();notices();if(sh){mountSharedName();setTimeout(mountSharedName,120);sharedReceipt();}if(!(st&&st.answered))setTimeout(newer,600);};if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",ready);else ready();}};})();</script>"#;

#[cfg(test)]
mod tests {
    use super::{PAGE_API, THEME_STYLE};

    /// builtin.rs finds the page API in a published page by this opening.
    #[test]
    fn the_page_api_keeps_the_opening_builtin_looks_for() {
        assert!(PAGE_API.starts_with("<script>(function(){var st=null"));
    }

    /// Steady typing still saves: a change starts the 250 ms wait only when none is running, and
    /// later changes never push it back.
    #[test]
    fn typing_on_never_postpones_the_save() {
        assert!(PAGE_API.contains("if(!timer&&!posting)timer=setTimeout(due,250);"));
        assert!(!PAGE_API.contains("clearTimeout(timer);timer=setTimeout(post,300)"));
    }

    /// Only saved, no such page and already answered end a save; anything else is tried again.
    #[test]
    fn a_refused_save_is_tried_again() {
        assert!(PAGE_API.contains(
            "function settled(status){return status>=200&&status<300||status===404||status===409;}"
        ));
        assert!(PAGE_API.contains("if(!settled(x.r.status))throw x.r;"));
    }

    /// An open page shows answers sent on another device only while it holds nothing that would be
    /// lost: a save refused after they were sent (409) keeps the page as it stands.
    #[test]
    fn a_page_with_a_refused_edit_is_never_reloaded_for_answers_from_elsewhere() {
        assert!(PAGE_API.contains("if(j.answered===true&&!sending){if(!unkept())showStored();"));
        assert!(PAGE_API.contains("return dirty||posting||late||writing()||"));
        // The same for a page whose answers were taken back and then sent again elsewhere.
        assert!(PAGE_API.contains("if(!st.answered&&unkept())return;showStored();"));
        assert!(PAGE_API.contains("{dirty=false;late=!x.r.ok;}"));
        assert!(PAGE_API.contains("dirty=false;late=x.status>=400;"));
    }

    #[test]
    fn every_save_carries_the_time_of_its_edit_and_the_app_can_flush_it() {
        assert!(PAGE_API.contains("JSON.stringify({draft:draft,editedAt:edited})"));
        assert!(PAGE_API.contains("__flush:flush"));
        assert!(PAGE_API.contains("x.open(method,base+\"/draft\",false)"));
    }

    /// The desktop's page window paints these behind its header (`PAGE_TOP_DARK` /
    /// `PAGE_TOP_LIGHT` in apps/desktop/src/app/window/visual_page_modal/glass.rs).
    #[test]
    fn a_floating_page_never_rubber_bands_past_its_ends() {
        assert!(THEME_STYLE.contains("html[data-gx-floating]{overscroll-behavior:none}"));
    }

    #[test]
    fn a_floating_page_starts_under_its_window_band_where_a_tab_would() {
        // 56px in a browser tab, less the page window's 36px band.
        assert!(THEME_STYLE.contains(
            "html[data-gx-floating] gx-page,html[data-gx-floating] gx-questions{padding-top:20px}"
        ));
    }

    #[test]
    fn a_floating_page_fades_into_the_colour_its_window_header_paints() {
        assert!(THEME_STYLE.contains("--gx-backdrop-top:#131313;"));
        assert_eq!(THEME_STYLE.matches("--gx-backdrop-top:#f0f0f0;").count(), 2);
        assert!(THEME_STYLE.contains(
            ":where(:root[data-gx-floating]){--gx-backdrop-fade:linear-gradient(var(--gx-backdrop-top),transparent 56px),}"
        ));
        assert!(THEME_STYLE.contains(
            ":where(html:not([data-gx-thumbnail])){background-color:var(--background);background-image:var(--gx-backdrop-fade,) var(--gx-backdrop,none)}"
        ));
    }
}
