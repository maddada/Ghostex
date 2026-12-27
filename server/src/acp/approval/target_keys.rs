//! Which fields of a tool call name a file, a folder or neither.

use super::*;

/// Execution-context directory keys (`cwd`, `workdir`, `root`): validated to stay inside (or equal
/// to) `writable_roots`, but NOT treated as mutation targets themselves (so `cwd: "<project_root>"`
/// does not fail strict `resolved != root`).
pub(super) fn is_context_dir_key(norm: &str) -> bool {
    matches!(
        norm,
        "cwd" | "workdir" | "workingdirectory" | "root" | "rootdir"
    )
}

/// Directory keys that act as execution context on `kind == "edit"` when another target path is
/// present, but stay strict mutation targets on `delete`/`move` (or when alone).
pub(super) fn is_edit_context_dir_key(norm: &str) -> bool {
    matches!(
        norm,
        "directory" | "dir" | "dirpath" | "folder" | "folderpath"
    )
}

/// Allowlisted single-target path keys for file mutation tools.
pub(super) fn is_single_path_key(norm: &str) -> bool {
    matches!(
        norm,
        "path"
            | "filepath"
            | "notebookpath"
            | "targetpath"
            | "targetfile"
            | "target"
            | "absolutepath"
            | "source"
            | "sourcepath"
            | "src"
            | "srcpath"
            | "sourcefile"
            | "destination"
            | "destinationpath"
            | "destinationfile"
            | "dest"
            | "destpath"
            | "destfile"
            | "dst"
            | "dstpath"
            | "dstfile"
            | "from"
            | "frompath"
            | "fromfile"
            | "to"
            | "topath"
            | "tofile"
            | "oldpath"
            | "newpath"
            | "movepath"
            | "movefile"
            | "oldfile"
            | "newfile"
            | "oldfilepath"
            | "newfilepath"
            | "output"
            | "outputpath"
            | "outputfile"
            | "file"
            | "filename"
            | "uri"
            | "fileuri"
            | "targeturi"
            | "sourceuri"
            | "desturi"
            | "directory"
            | "dir"
            | "dirpath"
            | "folder"
            | "folderpath"
            | "location"
    )
}

/// True when `"target"` in `obj` is the old-text snippet of an edit tool (e.g. Antigravity CLI's
/// `edit_file({ Path, Target, Replacement })`) rather than a destination path.
pub(super) fn target_key_is_edit_snippet(obj: &Map<String, Value>, is_edit_kind: bool) -> bool {
    if !is_edit_kind {
        return false;
    }
    let mut has_explicit_path = false;
    let mut has_replacement_body = false;
    let mut has_source_key = false;
    for key in obj.keys() {
        let norm = canonical_key(key);
        if matches!(
            norm.as_str(),
            "path"
                | "filepath"
                | "notebookpath"
                | "targetfile"
                | "targetpath"
                | "absolutepath"
                | "file"
                | "filename"
                | "uri"
                | "fileuri"
        ) {
            has_explicit_path = true;
        }
        if matches!(
            norm.as_str(),
            "replacement"
                | "replacementcontent"
                | "newstring"
                | "newtext"
                | "newcontent"
                | "newstr"
                | "replace"
                | "after"
                | "newsnippet"
        ) {
            has_replacement_body = true;
        }
        if matches!(
            norm.as_str(),
            "source"
                | "sourcepath"
                | "src"
                | "srcpath"
                | "sourcefile"
                | "from"
                | "frompath"
                | "oldpath"
                | "oldfile"
        ) {
            has_source_key = true;
        }
    }
    has_explicit_path && has_replacement_body && !has_source_key
}

/// True when `obj` (or already-collected locations) provides an explicit file target path besides
/// `directory`/`dir`/`folder`.
pub(super) fn has_explicit_file_target(obj: &Map<String, Value>, has_location_paths: bool) -> bool {
    if has_location_paths {
        return true;
    }
    obj.keys().any(|key| {
        let norm = canonical_key(key);
        is_single_path_key(&norm) && !is_edit_context_dir_key(&norm) && norm != "target"
    })
}

/// Allowlisted path-list, edit-chunk, or path-keyed-map keys.
pub(super) fn is_path_list_or_map_key(norm: &str) -> bool {
    matches!(
        norm,
        "paths"
            | "files"
            | "filepaths"
            | "targets"
            | "edits"
            | "changes"
            | "operations"
            | "ops"
            | "moves"
            | "renames"
            | "deletes"
            | "deletions"
            | "patches"
            | "diffs"
            | "entries"
            | "items"
            | "uris"
            | "replacementchunks"
            | "chunks"
            | "hunks"
    )
}

pub(super) fn is_patch_key(norm: &str) -> bool {
    matches!(
        norm,
        "patch" | "patchtext" | "diff" | "difftext" | "unifieddiff" | "input" | "rawpatch"
    )
}

/// Allowlisted non-path keys (file bodies, replacement text, edit metadata, tool flags).
pub(super) fn is_known_non_path_key(norm: &str) -> bool {
    is_file_body_key(norm)
        || matches!(
            norm,
            "encoding"
                | "overwrite"
                | "append"
                | "create"
                | "createfile"
                | "isnewfile"
                | "createmissing"
                | "createdirs"
                | "recursive"
                | "force"
                | "replaceall"
                | "allowmultiple"
                | "emptyfile"
                | "startline"
                | "endline"
                | "line"
                | "targetline"
                | "targetposition"
                | "column"
                | "offset"
                | "limit"
                | "instruction"
                | "description"
                | "summary"
                | "reason"
                | "explanation"
                | "complexity"
                | "isartifact"
                | "artifactmetadata"
                | "yieldms"
                | "timeout"
                | "mode"
                | "permissions"
                | "showdiff"
                | "type"
                | "kind"
                | "id"
                | "name"
                | "title"
                | "language"
                | "format"
                | "mimetype"
                | "waitforprevious"
                | "resource"
                | "cellid"
                | "cellnumber"
                | "celltype"
                | "editmode"
                | "expectedreplacements"
                | "occurrence"
                | "tool"
        )
}
