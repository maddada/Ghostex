//! The `code-grammars` component's library: ten tree-sitter grammars and their queries behind one
//! C entry point, `ghostex_code_grammars`, which the desktop resolves with `libloading` and reads
//! as a [`GrammarPack`] (apps/desktop/src/app/native_docs/code_grammars.rs keeps the same `#[repr(C)]` layout).
//!
//! Only plain C data crosses the boundary: each grammar's `tree_sitter_<lang>` function (the
//! parser's own C entry point, which returns its `TSLanguage`) and UTF-8 strings with their
//! lengths. The library links no tree-sitter runtime; the desktop's runtime parses with the
//! returned language, which carries its own language ABI version, checked there before use.
//!
//! The queries are the ones gpui-component used for these languages when it built them in
//! (.dependencies/gpui-component/crates/component/src/highlighter/languages.rs), except Swift and
//! C#, which it built with no highlight query at all (so they never coloured); they get their
//! crates' own highlight queries.

use std::ffi::c_void;

/// Bumped whenever [`GrammarPack`] or [`Grammar`] changes layout. The desktop refuses a library
/// with another value.
pub const GRAMMAR_PACK_ABI: u32 = 1;

/// A UTF-8 string the library owns for as long as it is loaded.
#[repr(C)]
pub struct PackStr {
    pub ptr: *const u8,
    pub len: usize,
}

impl PackStr {
    const fn new(text: &'static str) -> Self {
        Self {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }
}

/// One language.
#[repr(C)]
pub struct Grammar {
    /// The highlighter's language name (`sql`, `kotlin`, `csharp`, ...).
    pub name: PackStr,
    /// The parser's C entry point: returns its `const TSLanguage *`.
    pub language: unsafe extern "C" fn() -> *const c_void,
    pub highlights: PackStr,
    pub injections: PackStr,
    pub locals: PackStr,
    /// The languages its injections may name, comma-separated.
    pub injection_languages: PackStr,
}

/// What `ghostex_code_grammars` returns.
#[repr(C)]
pub struct GrammarPack {
    pub abi: u32,
    pub count: usize,
    pub grammars: *const Grammar,
}

// SAFETY: every pointer in the table points at immutable `'static` data in this library.
unsafe impl Sync for GrammarPack {}
unsafe impl Sync for Grammar {}

/// The grammar crates expose each parser as a `LanguageFn`; its raw form is the C entry point.
macro_rules! entry {
    ($language:expr) => {
        // SAFETY: `LanguageFn::into_raw` returns the parser's `extern "C"` entry point unchanged.
        unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn() -> *const (),
                unsafe extern "C" fn() -> *const c_void,
            >($language.into_raw())
        }
    };
}

// tree-sitter-cpp's own query covers only C++ additions over C; prepend tree-sitter-c's query
// so comments, `#include`, primitives, strings, numbers, `if`/`return` and plain calls colour too.
const CPP_BASE_HIGHLIGHTS: &[u8] = include_str!("cpp-c-highlights.scm").as_bytes();
const CPP_EXTRA_HIGHLIGHTS: &[u8] = tree_sitter_cpp::HIGHLIGHT_QUERY.as_bytes();
const CPP_HIGHLIGHTS: [u8; CPP_BASE_HIGHLIGHTS.len() + 1 + CPP_EXTRA_HIGHLIGHTS.len()] = {
    let mut out = [0u8; CPP_BASE_HIGHLIGHTS.len() + 1 + CPP_EXTRA_HIGHLIGHTS.len()];
    let mut i = 0;
    while i < CPP_BASE_HIGHLIGHTS.len() {
        out[i] = CPP_BASE_HIGHLIGHTS[i];
        i += 1;
    }
    out[i] = b'\n';
    i += 1;
    let mut j = 0;
    while j < CPP_EXTRA_HIGHLIGHTS.len() {
        out[i + j] = CPP_EXTRA_HIGHLIGHTS[j];
        j += 1;
    }
    out
};

static GRAMMARS: [Grammar; 10] = [
    Grammar {
        name: PackStr::new("sql"),
        language: entry!(tree_sitter_sequel::LANGUAGE),
        highlights: PackStr::new(tree_sitter_sequel::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("kotlin"),
        language: entry!(tree_sitter_kotlin_sg::LANGUAGE),
        highlights: PackStr::new(include_str!(concat!(
            "../../../.dependencies/gpui-component/crates/component/src/highlighter/languages",
            "/kotlin/highlights.scm"
        ))),
        injections: PackStr::new(""),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("csharp"),
        language: entry!(tree_sitter_c_sharp::LANGUAGE),
        highlights: PackStr::new(tree_sitter_c_sharp::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("swift"),
        language: entry!(tree_sitter_swift::LANGUAGE),
        highlights: PackStr::new(tree_sitter_swift::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(tree_sitter_swift::LOCALS_QUERY),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("scala"),
        language: entry!(tree_sitter_scala::LANGUAGE),
        highlights: PackStr::new(tree_sitter_scala::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(tree_sitter_scala::LOCALS_QUERY),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("cpp"),
        language: entry!(tree_sitter_cpp::LANGUAGE),
        highlights: PackStr {
            ptr: CPP_HIGHLIGHTS.as_ptr(),
            len: CPP_HIGHLIGHTS.len(),
        },
        injections: PackStr::new(""),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("ruby"),
        language: entry!(tree_sitter_ruby::LANGUAGE),
        highlights: PackStr::new(tree_sitter_ruby::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(tree_sitter_ruby::LOCALS_QUERY),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("php"),
        language: entry!(tree_sitter_php::LANGUAGE_PHP),
        highlights: PackStr::new(tree_sitter_php::HIGHLIGHTS_QUERY),
        injections: PackStr::new(include_str!(concat!(
            "../../../.dependencies/gpui-component/crates/component/src/highlighter/languages",
            "/php/injections.scm"
        ))),
        locals: PackStr::new(""),
        injection_languages: PackStr::new("php,html,css,javascript,json,jsdoc,graphql"),
    },
    Grammar {
        name: PackStr::new("elixir"),
        language: entry!(tree_sitter_elixir::LANGUAGE),
        highlights: PackStr::new(tree_sitter_elixir::HIGHLIGHTS_QUERY),
        injections: PackStr::new(tree_sitter_elixir::INJECTIONS_QUERY),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
    Grammar {
        name: PackStr::new("powershell"),
        language: entry!(tree_sitter_powershell::LANGUAGE),
        highlights: PackStr::new(tree_sitter_powershell::HIGHLIGHTS_QUERY),
        injections: PackStr::new(""),
        locals: PackStr::new(""),
        injection_languages: PackStr::new(""),
    },
];

static PACK: GrammarPack = GrammarPack {
    abi: GRAMMAR_PACK_ABI,
    count: GRAMMARS.len(),
    grammars: GRAMMARS.as_ptr(),
};

/// The pack's table, valid for as long as the library stays loaded.
#[unsafe(no_mangle)]
pub extern "C" fn ghostex_code_grammars() -> *const GrammarPack {
    &PACK
}
