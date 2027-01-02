use cef::AcceleratedPaintInfo;

/// Where the page is in a view's picture, in pixels.
#[derive(Clone, Copy)]
pub(super) struct PageInPicture {
    /// The rectangle of the picture the page fills; the rest is black.
    origin: (f32, f32),
    size: (f32, f32),
    /// The page's own size.
    pub(super) page: (u32, u32),
}

impl PageInPicture {
    /// CDXC:Browser 2026-12-28 WHY:
    /// While a page changes its size, Chromium hands over pictures still as large as the page was, with the page at its new size squeezed or widened into them between black bars. Drawn as they came, the text of a Live page changed its size for single frames while its window grew. Each is drawn so that the page in it has its own size again.
    pub(super) fn of(info: &AcceleratedPaintInfo) -> Option<Self> {
        let (content, page) = (&info.extra.content_rect, &info.extra.source_size);
        (info.extra.has_source_size != 0
            && content.width > 0
            && content.height > 0
            && page.width > 0
            && page.height > 0
            && (content.width, content.height) != (page.width, page.height))
            .then_some(Self {
                origin: (content.x as f32, content.y as f32),
                size: (content.width as f32, content.height as f32),
                page: (page.width as u32, page.height as u32),
            })
    }

    /// Where a picture of `picture` pixels goes for the page in it to fill `bounds`.
    pub(super) fn picture_bounds(
        &self,
        bounds: gpui::Bounds<gpui::Pixels>,
        picture: (u32, u32),
    ) -> gpui::Bounds<gpui::Pixels> {
        let (x, y) = (
            bounds.size.width / self.size.0,
            bounds.size.height / self.size.1,
        );
        gpui::Bounds::new(
            gpui::point(
                bounds.origin.x - x * self.origin.0,
                bounds.origin.y - y * self.origin.1,
            ),
            gpui::size(x * picture.0 as f32, y * picture.1 as f32),
        )
    }
}
