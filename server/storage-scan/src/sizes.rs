//! `sizes`: the disk usage and newest write of each path, through the same scanner and cache as
//! `scan`.

use std::fs;
use std::path::Path;

use disktree_core::scan::ScanOptions;
use disktree_core::tree::Tree;
use disktree_scanner::{CachePolicy, Scanner};
use ghostex_gx_protocol::storage_component::{PathSize, SizesRequest, SizesResult};

use crate::scan::open_scanner;
use crate::seconds_to_ms;

pub fn run(request: &SizesRequest) -> Result<SizesResult, String> {
    let scanner = open_scanner(&request.cache_dir)?;
    let sizes = request
        .paths
        .iter()
        .map(|path| {
            let (bytes, modified_ms) = measure(&scanner, Path::new(path))?;
            Ok(PathSize {
                path: path.clone(),
                bytes,
                modified_ms,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(SizesResult { sizes })
}

/// Disk usage and newest write (Unix ms) of `path`. A path that is not there is 0 and 0: a
/// worktree removed since gxserver listed it takes no space.
fn measure(scanner: &Scanner, path: &Path) -> Result<(u64, i64), String> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok((0, 0));
    };
    if !meta.is_dir() {
        return Ok((allocated(&meta), modified_ms(&meta)));
    }
    let options = ScanOptions::default();
    let snapshot = scanner
        .scan_blocking(path, options.to_scanner(), CachePolicy::default(), false)
        .map_err(|error| format!("could not measure {}: {error}", path.display()))?;
    let tree = Tree::from_arena(
        snapshot.arena,
        options.apparent_size,
        options.include_hidden,
        options.dedup_hardlinks,
        options.metric,
    );
    let root = tree.root();
    Ok((root.bytes(), seconds_to_ms(root.modified())))
}

/// What `du` counts for one entry: allocated blocks where the platform reports them.
pub(crate) fn allocated(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        meta.blocks().saturating_mul(512)
    }
    #[cfg(not(unix))]
    {
        meta.len()
    }
}

pub(crate) fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
