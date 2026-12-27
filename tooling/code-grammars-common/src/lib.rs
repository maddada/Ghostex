//! The `code-grammars-common` first-use part: the grammars the desktop used to build in, except JSON
//! (gpui-component always has that one), behind the same C table as the `code-grammars` component
//! (tooling/code-grammars/src/lib.rs, which says what may cross the boundary). The desktop loads
//! both through apps/desktop/src/app/native_docs/code_grammars.rs.
//!
//! The queries and injection languages are the ones gpui-component used when it built these in
//! (.dependencies/gpui-component/crates/component/src/highlighter/languages.rs), so the colours
//! do not change. Dockerfile and HCL are the two the Files view added itself; CMake, GraphQL and
//! Protocol Buffers had a parser there but no colours, and ERB coloured its Ruby as JavaScript, so
//! those four have queries of their own.

use std::ffi::c_void;

/// `GRAMMAR_PACK_ABI` of tooling/code-grammars/src/lib.rs: both packs share one table layout.
pub const GRAMMAR_PACK_ABI: u32 = 1;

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

#[repr(C)]
pub struct Grammar {
    pub name: PackStr,
    pub language: unsafe extern "C" fn() -> *const c_void,
    pub highlights: PackStr,
    pub injections: PackStr,
    pub locals: PackStr,
    pub injection_languages: PackStr,
}

#[repr(C)]
pub struct GrammarPack {
    pub abi: u32,
    pub count: usize,
    pub grammars: *const Grammar,
}

// SAFETY: every pointer in the table points at immutable `'static` data in this library.
unsafe impl Sync for GrammarPack {}
unsafe impl Sync for Grammar {}

/// name, parser, highlights, injections, locals, the languages its injections may name.
macro_rules! grammar {
    ($name:expr, $language:expr, $highlights:expr, $injections:expr, $locals:expr, $injects:expr) => {
        Grammar {
            name: PackStr::new($name),
            // SAFETY: `LanguageFn::into_raw` returns the parser's `extern "C"` entry point unchanged.
            language: unsafe {
                std::mem::transmute::<
                    unsafe extern "C" fn() -> *const (),
                    unsafe extern "C" fn() -> *const c_void,
                >($language.into_raw())
            },
            highlights: PackStr::new($highlights),
            injections: PackStr::new($injections),
            locals: PackStr::new($locals),
            injection_languages: PackStr::new($injects),
        }
    };
}

static GRAMMARS: [Grammar; 29] = [
    grammar!(
        "astro",
        tree_sitter_astro_next::LANGUAGE,
        tree_sitter_astro_next::HIGHLIGHTS_QUERY,
        tree_sitter_astro_next::INJECTIONS_QUERY,
        "",
        "html,css,javascript,typescript"
    ),
    grammar!(
        "bash",
        tree_sitter_bash::LANGUAGE,
        tree_sitter_bash::HIGHLIGHT_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "c",
        tree_sitter_c::LANGUAGE,
        tree_sitter_c::HIGHLIGHT_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "cmake",
        tree_sitter_cmake::LANGUAGE,
        include_str!("../queries/cmake/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "css",
        tree_sitter_css::LANGUAGE,
        tree_sitter_css::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "diff",
        tree_sitter_diff::LANGUAGE,
        tree_sitter_diff::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "dockerfile",
        tree_sitter_containerfile::LANGUAGE,
        tree_sitter_containerfile::HIGHLIGHTS_QUERY,
        tree_sitter_containerfile::INJECTIONS_QUERY,
        "",
        "bash,json,yaml,toml"
    ),
    grammar!(
        "ejs",
        tree_sitter_embedded_template::LANGUAGE,
        tree_sitter_embedded_template::HIGHLIGHTS_QUERY,
        tree_sitter_embedded_template::INJECTIONS_EJS_QUERY,
        "",
        ""
    ),
    grammar!(
        "erb",
        tree_sitter_embedded_template::LANGUAGE,
        tree_sitter_embedded_template::HIGHLIGHTS_QUERY,
        include_str!("../queries/erb/injections.scm"),
        "",
        "html,ruby"
    ),
    grammar!(
        "go",
        tree_sitter_go::LANGUAGE,
        include_str!("../queries/go/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "graphql",
        tree_sitter_graphql::LANGUAGE,
        include_str!("../queries/graphql/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "hcl",
        tree_sitter_hcl::LANGUAGE,
        include_str!("../queries/hcl/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "html",
        tree_sitter_html::LANGUAGE,
        include_str!("../queries/html/highlights.scm"),
        include_str!("../queries/html/injections.scm"),
        "",
        "javascript,css"
    ),
    grammar!(
        "java",
        tree_sitter_java::LANGUAGE,
        tree_sitter_java::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "javascript",
        tree_sitter_javascript::LANGUAGE,
        concat!(
            include_str!("../queries/javascript/highlights.scm"),
            "\n",
            include_str!("../queries/javascript/jsx-highlights.scm")
        ),
        include_str!("../queries/javascript/injections.scm"),
        tree_sitter_javascript::LOCALS_QUERY,
        "jsdoc,json,css,html,typescript,javascript,tsx,yaml,graphql"
    ),
    grammar!(
        "jsdoc",
        tree_sitter_jsdoc::LANGUAGE,
        tree_sitter_jsdoc::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "lua",
        tree_sitter_lua::LANGUAGE,
        include_str!("../queries/lua/highlights.scm"),
        tree_sitter_lua::INJECTIONS_QUERY,
        tree_sitter_lua::LOCALS_QUERY,
        ""
    ),
    grammar!(
        "make",
        tree_sitter_make::LANGUAGE,
        tree_sitter_make::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "markdown",
        tree_sitter_md::LANGUAGE,
        include_str!("../queries/markdown/highlights.scm"),
        include_str!("../queries/markdown/injections.scm"),
        "",
        "markdown_inline,html,toml,yaml"
    ),
    grammar!(
        "markdown_inline",
        tree_sitter_md::INLINE_LANGUAGE,
        include_str!("../queries/markdown_inline/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "proto",
        tree_sitter_proto::LANGUAGE,
        include_str!("../queries/proto/highlights.scm"),
        "",
        "",
        ""
    ),
    grammar!(
        "python",
        tree_sitter_python::LANGUAGE,
        tree_sitter_python::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "rust",
        tree_sitter_rust::LANGUAGE,
        include_str!("../queries/rust/highlights.scm"),
        include_str!("../queries/rust/injections.scm"),
        "",
        "rust"
    ),
    grammar!(
        "svelte",
        tree_sitter_svelte_next::LANGUAGE,
        tree_sitter_svelte_next::HIGHLIGHTS_QUERY,
        tree_sitter_svelte_next::INJECTIONS_QUERY,
        tree_sitter_svelte_next::LOCALS_QUERY,
        "svelte,html,css,typescript"
    ),
    grammar!(
        "toml",
        tree_sitter_toml_ng::LANGUAGE,
        tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "tsx",
        tree_sitter_typescript::LANGUAGE_TSX,
        concat!(
            include_str!("../queries/typescript/highlights.scm"),
            "\n",
            include_str!("../queries/javascript/jsx-highlights.scm")
        ),
        include_str!("../queries/javascript/injections.scm"),
        tree_sitter_typescript::LOCALS_QUERY,
        ""
    ),
    grammar!(
        "typescript",
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        include_str!("../queries/typescript/highlights.scm"),
        include_str!("../queries/javascript/injections.scm"),
        tree_sitter_typescript::LOCALS_QUERY,
        "jsdoc,json,css,html,typescript,javascript,tsx,yaml,graphql"
    ),
    grammar!(
        "yaml",
        tree_sitter_yaml::LANGUAGE,
        tree_sitter_yaml::HIGHLIGHTS_QUERY,
        "",
        "",
        ""
    ),
    grammar!(
        "zig",
        tree_sitter_zig::LANGUAGE,
        include_str!("../queries/zig/highlights.scm"),
        include_str!("../queries/zig/injections.scm"),
        "",
        ""
    ),
];

static PACK: GrammarPack = GrammarPack {
    abi: GRAMMAR_PACK_ABI,
    count: GRAMMARS.len(),
    grammars: GRAMMARS.as_ptr(),
};

#[unsafe(no_mangle)]
pub extern "C" fn ghostex_code_grammars() -> *const GrammarPack {
    &PACK
}
