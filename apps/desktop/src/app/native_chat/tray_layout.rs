//! How wide each part of the new chat's bar is drawn (`worktree_tray.rs`): whole while they all fit,
//! else some go down to their icon, and what still does not fit is cut. Widths in, widths out, so it
//! needs no window. The phone follows the same rule in
//! `apps/mobile/app/src/chat/native/composer/trayLayout.ts`.

/// One part's width whole, the least it may be with some of its words, and as its icon alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BarPart {
    pub natural: f32,
    pub min: f32,
    pub icon_only: f32,
}

/// Each part's width in `available` pixels. `icons_first` are the parts that may be their icon
/// alone, in the order they give up their words. `available` of zero or less is a bar not measured
/// yet: every part whole.
pub(super) fn fit_bar(parts: &[BarPart], icons_first: &[usize], available: f32) -> Vec<f32> {
    let mut widths: Vec<f32> = parts.iter().map(|part| part.natural).collect();
    if available <= 0.0 || sum(&widths) <= available {
        return widths;
    }
    let mut mins: Vec<f32> = parts.iter().map(|part| part.min).collect();
    // A part that is all the bar has keeps its words, cut.
    for &index in icons_first.iter().filter(|_| parts.len() > 1) {
        widths[index] = parts[index].icon_only;
        mins[index] = parts[index].icon_only;
        if sum(&widths) <= available {
            return widths;
        }
    }
    shrink(&widths, &mins, available)
}

fn sum(widths: &[f32]) -> f32 {
    widths.iter().sum()
}

/// Cuts the widest down first, to one common level, until they fit in `room`, never below each
/// one's `min` (they overflow at their mins when even those do not fit).
fn shrink(widths: &[f32], mins: &[f32], room: f32) -> Vec<f32> {
    let at = |level: f32| -> Vec<f32> {
        widths
            .iter()
            .zip(mins)
            .map(|(width, min)| width.min(level.max(*min)))
            .collect()
    };
    let (mut low, mut high) = (0.0_f32, widths.iter().copied().fold(0.0, f32::max));
    if sum(&at(low)) > room {
        return at(low);
    }
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if sum(&at(middle)) > room {
            high = middle;
        } else {
            low = middle;
        }
    }
    at(low)
}
