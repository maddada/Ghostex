//! Fast 64x64 BGRA tile differ for polling-based screen capture fallbacks (such as Windows GDI
//! `BitBlt`). Copies only changed tiles into the previous frame buffer and merges horizontally
//! adjacent dirty tiles so still screens produce zero damage and zero video frames.

const TILE: usize = 64;

/// Compares `src` (packed top-down BGRA, `width * 4` bytes per row) against `dst`, copying only
/// changed tiles into `dst` and returning merged `(x0, y0, x1, y1)` dirty rectangles.
///
/// When `full` is true (first frame after open/reopen), copies the entire image and returns one
/// full-frame rectangle.
#[allow(dead_code)]
pub(crate) fn diff_and_copy_bgra_tiles(
    src: &[u8],
    dst: &mut [u8],
    width: u32,
    height: u32,
    full: bool,
) -> Vec<(u32, u32, u32, u32)> {
    let w = width as usize;
    let h = height as usize;
    let Some(row_bytes) = w.checked_mul(4) else {
        return Vec::new();
    };
    let Some(total) = row_bytes.checked_mul(h) else {
        return Vec::new();
    };
    if w == 0 || h == 0 || src.len() < total || dst.len() < total {
        return Vec::new();
    }
    if full {
        dst[..total].copy_from_slice(&src[..total]);
        return vec![(0, 0, width, height)];
    }

    let mut rects = Vec::new();
    let mut ty = 0usize;
    while ty < h {
        let y1 = (ty + TILE).min(h);
        let mut run_x0: Option<usize> = None;
        let mut run_x1 = 0usize;

        let mut tx = 0usize;
        while tx < w {
            let x1 = (tx + TILE).min(w);
            let bx0 = tx * 4;
            let bx1 = x1 * 4;
            let mut changed = false;
            for y in ty..y1 {
                let off = y * row_bytes;
                if src[off + bx0..off + bx1] != dst[off + bx0..off + bx1] {
                    changed = true;
                    break;
                }
            }
            if changed {
                for y in ty..y1 {
                    let off = y * row_bytes;
                    dst[off + bx0..off + bx1].copy_from_slice(&src[off + bx0..off + bx1]);
                }
                match run_x0 {
                    Some(_) => run_x1 = x1,
                    None => {
                        run_x0 = Some(tx);
                        run_x1 = x1;
                    }
                }
            } else if let Some(rx0) = run_x0.take() {
                rects.push((rx0 as u32, ty as u32, run_x1 as u32, y1 as u32));
            }
            tx = x1;
        }
        if let Some(rx0) = run_x0 {
            rects.push((rx0 as u32, ty as u32, run_x1 as u32, y1 as u32));
        }
        ty = y1;
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_frames_produce_zero_rects() {
        let (w, h) = (192u32, 130u32);
        let src = vec![0x22u8; w as usize * h as usize * 4];
        let mut dst = vec![0u8; src.len()];
        assert_eq!(
            diff_and_copy_bgra_tiles(&src, &mut dst, w, h, true),
            vec![(0, 0, w, h)]
        );
        assert_eq!(dst, src);
        assert!(diff_and_copy_bgra_tiles(&src, &mut dst, w, h, false).is_empty());
    }

    #[test]
    fn merges_adjacent_dirty_tiles_and_copies_only_changed_regions() {
        let (w, h) = (200u32, 130u32);
        let row = w as usize * 4;
        let mut src = vec![0u8; row * h as usize];
        let mut dst = vec![0u8; src.len()];

        // Touch tile (0, 0), tile (1, 0) [adjacent -> merged], and partial corner tile (3, 2).
        src[10 * row + 5 * 4] = 0xaa;
        src[20 * row + 70 * 4] = 0xbb;
        src[129 * row + 199 * 4] = 0xcc;

        let rects = diff_and_copy_bgra_tiles(&src, &mut dst, w, h, false);
        assert_eq!(rects, vec![(0, 0, 128, 64), (192, 128, 200, 130)]);
        assert_eq!(dst, src);
        assert!(diff_and_copy_bgra_tiles(&src, &mut dst, w, h, false).is_empty());
    }
}
