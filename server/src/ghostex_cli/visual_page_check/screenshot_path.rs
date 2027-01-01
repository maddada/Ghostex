//! Where screenshots are saved.

use super::*;

/// Where a size's screenshot goes: `--out` as given for one size, with `-<width>` (and
/// `-text<percent>` for large text) before the extension for several, else inside a per-page
/// folder under `<temp>/ghostex-visuals/` keyed by a short hash of the page's full path (GitHub
/// #3286, Q3649) so two pages with the same file name never overwrite each other.
pub(crate) fn screenshot_path(
    page: &Path,
    out: Option<&Path>,
    width: u32,
    text_scale: f64,
    several: bool,
) -> PathBuf {
    let size = if is_large_text(text_scale) {
        format!("{width}-text{:.0}", text_scale * 100.0)
    } else {
        width.to_string()
    };
    match out {
        Some(out) if !several => out.to_path_buf(),
        Some(out) => {
            let stem = out
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            out.with_file_name(format!("{stem}-{size}.png"))
        }
        None => {
            let stem = page
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            crate::storage_cleanup::visual_checks_dir()
                .join(page_folder(page))
                .join(format!("{stem}-{size}.png"))
        }
    }
}

/// Short deterministic folder name from the page's full path so two pages with the same file name
/// write into separate folders under `ghostex-visuals/`.
pub(super) fn page_folder(page: &Path) -> String {
    let clean = crate::coordinators::clean_path(page);
    let key = crate::visual_pages::source_key_of(&clean.to_string_lossy());
    key[..12].to_string()
}

/// The file for part `n` (from 1) of a long screenshot: the path itself for the first part,
/// `-part<n>` before the extension for the rest.
pub(super) fn part_path(out: &Path, n: usize) -> PathBuf {
    if n == 1 {
        return out.to_path_buf();
    }
    let stem = out
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    out.with_file_name(format!("{stem}-part{n}.png"))
}

pub(super) fn absolute(file: &str) -> PathBuf {
    let path = PathBuf::from(file);
    let joined = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    };
    crate::coordinators::clean_path(&joined)
}
