//! `code-grammars-check <library>`: loads a built `code-grammars` library the way the desktop does
//! (apps/desktop/src/app/native_docs/code_grammars.rs), with the desktop's tree-sitter, and checks that every
//! grammar's language ABI is one that runtime accepts, that its highlight, injection and locals
//! queries compile, and that a small sample parses. Run by tooling/code-grammars/build.sh on the
//! platforms that can load what they built; a failure stops the pack from being published.

use std::{ffi::c_void, process::ExitCode};

#[repr(C)]
struct PackStr {
    ptr: *const u8,
    len: usize,
}

#[repr(C)]
struct Grammar {
    name: PackStr,
    language: unsafe extern "C" fn() -> *const c_void,
    highlights: PackStr,
    injections: PackStr,
    locals: PackStr,
    injection_languages: PackStr,
}

#[repr(C)]
struct GrammarPack {
    abi: u32,
    count: usize,
    grammars: *const Grammar,
}

const GRAMMAR_PACK_ABI: u32 = 1;

fn text(value: &PackStr) -> &'static str {
    // SAFETY: the library keeps its strings for as long as it stays loaded (never unloaded here).
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    std::str::from_utf8(bytes).expect("pack strings are UTF-8")
}

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: code-grammars-check <library>");
        return ExitCode::from(2);
    };
    // SAFETY: loading the library under test is the point; it runs no initialisers of its own.
    let library = match unsafe { libloading::Library::new(&path) } {
        Ok(library) => Box::leak(Box::new(library)),
        Err(error) => {
            eprintln!("could not load {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    // SAFETY: the symbol's signature is the library's `ghostex_code_grammars`.
    let pack = unsafe {
        let entry = library
            .get::<unsafe extern "C" fn() -> *const GrammarPack>(b"ghostex_code_grammars\0")
            .expect("ghostex_code_grammars is exported");
        &*entry()
    };
    if pack.abi != GRAMMAR_PACK_ABI {
        eprintln!("pack ABI {} is not {GRAMMAR_PACK_ABI}", pack.abi);
        return ExitCode::FAILURE;
    }
    // SAFETY: `grammars` points at `count` entries owned by the library.
    let grammars = unsafe { std::slice::from_raw_parts(pack.grammars, pack.count) };
    let mut failed = false;
    for grammar in grammars {
        let name = text(&grammar.name);
        // SAFETY: the entry point is the parser's `tree_sitter_<lang>`, returning its TSLanguage.
        let language = tree_sitter::Language::new(unsafe {
            tree_sitter_language::LanguageFn::from_raw(std::mem::transmute::<
                unsafe extern "C" fn() -> *const c_void,
                unsafe extern "C" fn() -> *const (),
            >(grammar.language))
        });
        let abi = language.abi_version();
        if !(tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
            .contains(&abi)
        {
            eprintln!("{name}: language ABI {abi} is outside what tree-sitter accepts");
            failed = true;
            continue;
        }
        let query = format!(
            "{}{}{}",
            text(&grammar.injections),
            text(&grammar.locals),
            text(&grammar.highlights)
        );
        let patterns = match tree_sitter::Query::new(&language, &query) {
            Ok(query) => query.pattern_count(),
            Err(error) => {
                eprintln!("{name}: queries do not compile: {error}");
                failed = true;
                continue;
            }
        };
        let mut parser = tree_sitter::Parser::new();
        if let Err(error) = parser.set_language(&language) {
            eprintln!("{name}: {error}");
            failed = true;
            continue;
        }
        let tree = parser.parse("x", None).expect("a parse with no timeout returns a tree");
        println!(
            "{name}: ABI {abi}, {patterns} query patterns, sample root {}, injects [{}]",
            tree.root_node().kind(),
            text(&grammar.injection_languages)
        );
    }
    if failed {
        ExitCode::FAILURE
    } else {
        println!("{} grammars OK", grammars.len());
        ExitCode::SUCCESS
    }
}
