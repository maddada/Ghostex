//! The cover of a Live page read outside the app: a picture behind the title, fading into a page in
//! the picture's own colour.
//!
//! CDXC:LivePages 2027-01-02 DECISION:
//! User, of the fixed grey behind a shared page: "the one that appears when i share the app with people it's pretty bad". They picked "Cover on top" (Q4176) from four drawn looks. It first took the artwork of the reader's theme; on seeing that: "people might have personal wall paper (something not professional for example) and want to send to others so i guess we should just have specific wallpaper for light and dark that looks good and that's it (can't change it)". They picked Aurora Fjord for dark (Q4314) and Morning Tide for light (Q4315). So every page has these two, no setting changes them, and nothing of the user's theme or wallpaper is read here.
//! It goes on every copy that leaves the app: a shared link, its copy online, an exported file and a page opened in a browser. The app and the phone hand the page their own picture (`data-gx-glass`) and never get a cover. Pages without the v2 marker, slide decks and Ghostex Apps keep their own background.
//! The two pictures (40 KB) are built in, so a page has its cover at once and without a connection. Each is cut from the theme artwork of that name (`polar-night` and `morning-tide` in packages/settings-catalog/src/data/themes.rs) around its subject, at 1800 by 630 pixels.
//! SEE-ALSO: server/src/visual_pages/theme.rs (the grey backdrop this replaces).

use std::sync::LazyLock;

use base64::{engine::general_purpose::STANDARD, Engine as _};

/// Who reads the page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reader {
    /// A browser at the page's own address. A page inside another page has that one's background.
    Browser,
    /// Someone with a copy: a shared link, its copy online (which lies in a frame) or a file.
    Copy,
}

struct Look {
    theme: &'static str,
    picture: &'static [u8],
    /// The page under the picture: the picture's own hue, nearly black or nearly white.
    page: &'static str,
    /// Small grey text, which also stands on the fading picture.
    muted: &'static str,
    /// What a narrow screen keeps in sight, in percent from the picture's left.
    left: u8,
}

const LOOKS: [Look; 2] = [
    Look {
        theme: "dark",
        picture: include_bytes!("../../assets/live-page-cover/dark.webp"),
        page: "#060c11",
        muted: "#9da3ac",
        left: 40,
    },
    Look {
        theme: "light",
        picture: include_bytes!("../../assets/live-page-cover/light.webp"),
        page: "#f6f7f7",
        muted: "#62626b",
        left: 30,
    },
];

/// A page that shows its cover.
const PAGE: &str = "html[data-gx-cover]:has(meta[name=ghostex-page i][content~=v2 i]):not([data-gx-floating],[data-gx-app],[data-gx-thumbnail],[data-gx-glass],[data-gx-read-paint])";

static STYLE: LazyLock<String> = LazyLock::new(|| {
    let mut looks = String::new();
    for Look {
        theme,
        picture,
        page,
        muted,
        left,
    } in LOOKS
    {
        let picture = STANDARD.encode(picture);
        let this = format!("{PAGE}[data-gx-theme={theme}]");
        looks.push_str(&format!(
            "{this}{{--gx-backdrop:none;--gx-backdrop-top:{page};--background:{page};--gx-bg:{page};--gx-muted:{muted};box-sizing:border-box;padding-top:calc(var(--gx-cover-height)*.4)}}\
{this}::before{{content:\"\";position:absolute;z-index:-1;top:0;left:0;right:0;height:var(--gx-cover-height);pointer-events:none;background:url(data:image/webp;base64,{picture}) {left}% 50%/cover no-repeat;\
-webkit-mask-image:var(--gx-cover-fade);mask-image:var(--gx-cover-fade)}}\
{this}[data-gx-bar=top] body>.gx-send{{background:none!important}}\
{this}[data-gx-bar=top]:not([data-gx-scrolled]) body>.gx-send>.gx-send-count{{background:color-mix(in srgb,{page} 78%,transparent)}}\
{this}[data-gx-bar=top][data-gx-scrolled] body>.gx-send{{background:color-mix(in srgb,{page} 62%,transparent)!important;-webkit-backdrop-filter:blur(16px);backdrop-filter:blur(16px)}}"
        ));
    }
    format!(
        "<style>@media screen{{html[data-gx-cover]{{--gx-cover-height:clamp(270px,30vw,430px);--gx-cover-fade:linear-gradient(#000 38%,rgba(0,0,0,.42) 54%,rgba(0,0,0,.14) 72%,transparent 96%)}}{looks}}}</style>"
    )
});

/// `html` with its cover, for `reader`.
pub(super) fn with_cover(html: String, reader: Reader) -> String {
    let when = match reader {
        Reader::Browser => "if(top===self)",
        Reader::Copy => "",
    };
    super::serve::in_head(
        html,
        &format!(
            "<script>{when}document.documentElement.setAttribute(\"data-gx-cover\",\"\")</script>{}",
            *STYLE
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_gets_both_pictures_of_its_own() {
        let html = with_cover(
            "<html><head></head><body>Hello</body></html>".to_string(),
            Reader::Copy,
        );
        assert_eq!(html.matches("url(data:image/webp;base64,").count(), 2);
        assert!(html.contains("[data-gx-theme=dark]") && html.contains("[data-gx-theme=light]"));
        assert!(html.ends_with("<body>Hello</body></html>"));
        for look in LOOKS {
            let picture = image::load_from_memory(look.picture).expect("a picture");
            assert_eq!((picture.width(), picture.height()), (1800, 630));
        }
    }
}
