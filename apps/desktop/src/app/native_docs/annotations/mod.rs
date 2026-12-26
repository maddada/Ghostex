//! Docs annotations as pure logic: the note model, the sidecar file, finding quotes in a document,
//! and the feedback text sent to agents.

pub(crate) use ghostex_desktop_base::app::native_docs::annotations::anchoring;
pub(crate) use ghostex_desktop_base::app::native_docs::annotations::feedback;
pub(crate) use ghostex_desktop_base::app::native_docs::annotations::model;
pub(crate) use ghostex_desktop_base::app::native_docs::annotations::sidecar;

pub(crate) use anchoring::{
    DocsAnnotationRange, annotation_range_at, capture_selection_quote, collect_annotation_ranges,
};
pub(crate) use feedback::{
    DocsFeedbackDocument, DocsFeedbackDocumentNames, DocsFeedbackScope, format_annotation_feedback,
};
pub(crate) use model::{
    DocsAnnotation, DocsAnnotationImage, DocsAnnotationType, DocsNewAnnotation, DocsQuickLabelId,
    annotation_id, annotation_review_counts, now_ms, random_hex_suffix,
};
pub(crate) use sidecar::{
    DOCS_ANNOTATIONS_SAVE_DELAY_MS, DOCS_ANNOTATIONS_SIDECAR_PATH, DocsAnnotationsByPath,
    parse_docs_annotations_sidecar, serialize_docs_annotations_sidecar_at,
};
