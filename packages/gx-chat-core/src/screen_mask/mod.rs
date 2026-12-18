//! Broadcast mode's screen mask: finds what should not show on a stream (keys, emails, IPs, JWTs,
//! `NAME=value` secrets, secret link parameters, and values Ghostex knows are private) and draws a
//! masked copy of the text. Display only: what agents receive, the clipboard, files and logs keep
//! the real text.

mod detect;
mod known;
mod markup;
mod piece;
mod render;
mod shell;
mod span;

pub use detect::{screen_spans, screen_spans_with};
pub use known::{known_values, known_values_generation, set_known_values, KnownKind, KnownValue};
pub use markup::{command_spans, draft_spans, markdown_spans};
pub use piece::mask_piece;
pub use render::{apply_spans, mask_text, mask_text_cells, mask_text_with, MaskStyle};
pub use span::{MaskKind, MaskSpan};
