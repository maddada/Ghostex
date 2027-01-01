//! The picture of the full set, to share.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User, on the share picture: "i liked the previous picture u had here for it we need that please
//! i loved it but with the new pictures": the gold badge with the month on the left, all 20 on the
//! right. Nothing about the user or their work is in it.

static DRAWING: &str = include_str!("picture.svg");
const SIZE: (u32, u32) = (1200, 630);

/// The PNG, with `earned_at` (an ISO time) as its month.
pub(super) fn png(earned_at: &str) -> Option<Vec<u8>> {
    let month = chrono::DateTime::parse_from_rfc3339(earned_at)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%B %Y")
                .to_string()
        })
        .unwrap_or_default();
    let options = resvg::usvg::Options {
        fontdb: crate::project_icon::system_fonts(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(&DRAWING.replace("{{DATE}}", &month), &options).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(SIZE.0, SIZE.1)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().ok()
}
