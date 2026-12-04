//! Ghostex patch (see `GHOSTEX-PATCH.md`): a panic inside the parser becomes
//! plain text instead of ending the program.
//!
//! The known panics are fixed where they happened; this catches the ones
//! nobody has found yet.
//! [`to_mdast`][crate::to_mdast] then returns the whole document as one
//! paragraph of text, and [`to_html_with_options`][crate::to_html_with_options]
//! returns it as one escaped paragraph, so a chat message, a document view or
//! a page shows what was written instead of the program closing.
//! Where panics cannot unwind (`panic = "abort"`, WebAssembly) this changes
//! nothing.

use crate::mdast::{Node, Paragraph, Root, Text};
use crate::unist::{Point, Position};
use crate::util::encode::encode;
use alloc::{format, string::String, vec};
use core::cell::Cell;

std::thread_local! {
    /// Whether this thread is parsing, for panic hooks.
    static PARSING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is inside the parser right now.
///
/// A panic hook that sees `true` knows the panic will be caught and turned
/// into plain text, so it is not a crash.
pub fn panicking_inside_parse() -> bool {
    PARSING.with(Cell::get)
}

/// Run `parse`, `None` when it panicked.
pub(crate) fn guard<T>(parse: impl FnOnce() -> T) -> Option<T> {
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            PARSING.with(|parsing| parsing.set(self.0));
        }
    }

    let _restore = Restore(PARSING.with(|parsing| parsing.replace(true)));
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(parse)).ok()
}

/// `value` as one paragraph of text, positioned over the whole document.
pub(crate) fn plain_tree(value: &str) -> Node {
    let start = Point::new(1, 1, 0);
    let last_line = value.rfind('\n').map_or(0, |index| index + 1);
    let end = Point::new(
        value.matches('\n').count() + 1,
        value.len() - last_line + 1,
        value.len(),
    );
    let position = Some(Position { start, end });
    let children = if value.is_empty() {
        vec![]
    } else {
        vec![Node::Paragraph(Paragraph {
            children: vec![Node::Text(Text {
                value: value.into(),
                position: position.clone(),
            })],
            position: position.clone(),
        })]
    };

    Node::Root(Root { children, position })
}

/// `value` as one escaped paragraph of HTML.
pub(crate) fn plain_html(value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", encode(value, true))
    }
}
