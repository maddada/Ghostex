//! Matching typed words against text, one set of rules for every search: the names a client looks
//! through itself (quick_access/) and the messages gxserver's chat index holds
//! (server/src/chat_search/).

mod fold;
mod matching;

pub use fold::{fold_into, is_unspaced, Folded};
pub use matching::{
    folded_terms, highlights, raw_terms, terms, word_start_highlights, Scorer, INSIDE_A_WORD,
    STARTS_A_WORD,
};
