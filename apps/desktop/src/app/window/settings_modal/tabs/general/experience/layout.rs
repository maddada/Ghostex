// CDXC:Experience 2026-12-20 DECISION:
// Q2050, B. Keep the preview on the left and stack the level cards on the
// right. Small windows keep a short preview above the scrolling rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Left,
    Top,
}

impl Layout {
    pub(super) fn for_window(width: f32, height: f32) -> Self {
        // Allow for the rail and gutters, two columns and their gap. A short
        // window also needs space for the search results and the action bar.
        if width >= 1080.0 && height >= 780.0 {
            Self::Left
        } else {
            Self::Top
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn screenshot_window_uses_side_by_side_columns() {
        assert_eq!(Layout::for_window(1188.0, 876.0), Layout::Left);
    }

    #[test]
    fn either_dimension_can_require_the_short_preview() {
        assert_eq!(Layout::for_window(940.0, 740.0), Layout::Top);
        assert_eq!(Layout::for_window(940.0, 876.0), Layout::Top);
        assert_eq!(Layout::for_window(1188.0, 740.0), Layout::Top);
    }
}
