//! Code colouring for the ten heaviest languages, downloaded the first time it is needed.
//!
//! CDXC:Highlighting 2026-12-03 DECISION:
//! User (Q5947, "Do it"): the desktop no longer builds in the tree-sitter grammars of SQL, Kotlin,
//! C#, Swift, Scala, C++, Ruby, PHP, Elixir and PowerShell (about 42 MB of the installed program).
//! They ship as the signed on-demand component `code-grammars` (tooling/code-grammars): one shared
//! library per platform. The first time the highlighter is asked for one of them (a file in Files,
//! a chat fence, a diff), one background download starts through the component store, which checks
//! size, SHA-256 and Ghostex's signature before unpacking; the library is then loaded and each
//! language registered with gpui-component's `LanguageRegistry`, whose generation change re-colours
//! what was drawn plain. Until then, and offline, that text stays plain, as an unknown language
//! does. A failure is logged with no dialog and is tried again at the next launch.
//!
//! The library's table is plain C data (`tooling/code-grammars/src/lib.rs`, same layout as here):
//! each grammar's parser entry point and its queries. macOS loads it only when it carries
//! Ghostex's Developer ID (library validation), which the release workflow signs it with.
//!
//! CDXC:Highlighting 2026-12-03 DECISION:
//! The user's own computers run local `cargo xtask start` builds, which have no sealed record to
//! download from, so the coordinator asked that local builds carry the library themselves, the way
//! they carry the language files (`stage_local_language_files` in build-macos-app.sh). The local
//! branch of every platform's build script stages it in `code-grammars/` (macOS:
//! Contents/Resources/Web/code-grammars, signed with the app by codesign-gpui-app.sh; Linux and
//! Windows: resources/code-grammars beside the executable). It is read only when the app has no
//! sealed record for the component, so a release always downloads; `GHOSTEX_LOCAL_CODE_GRAMMARS=0`
//! leaves it out of a local build (to see the download path).

use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
};

use gpui::{App, AsyncApp};
use gpui_component::highlighter::{LanguageConfig, LanguageRegistry};

/// The on-demand component's name in the sealed manifest.
pub(crate) const COMPONENT: &str = "code-grammars";

/// The pack table layout this build reads (`GRAMMAR_PACK_ABI` in tooling/code-grammars/src/lib.rs).
const GRAMMAR_PACK_ABI: u32 = 1;

/// The pack's languages by highlighter name, with the other names gpui-component resolved to them
/// while it built them in (`Language::from_name`), so a ```kt fence still finds Kotlin.
const LANGUAGES: [(&str, &[&str]); 10] = [
    ("sql", &[]),
    ("kotlin", &["kt", "kts", "ktm"]),
    ("csharp", &["cs"]),
    ("swift", &[]),
    ("scala", &[]),
    ("cpp", &["c++"]),
    ("ruby", &["rb"]),
    ("php", &["php3", "php4", "php5", "phtml"]),
    ("elixir", &["ex"]),
    ("powershell", &[]),
];

/// Whether `name` is one of the pack's languages, by any of its names.
pub(crate) fn is_pack_language(name: &str) -> bool {
    LANGUAGES
        .iter()
        .any(|(canonical, aliases)| *canonical == name || aliases.contains(&name))
}

const IDLE: u8 = 0;
const LOADING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

/// One attempt per launch: a failed download waits for the next start.
static STATE: AtomicU8 = AtomicU8::new(IDLE);

/// Bumped once the pack's languages are registered, so views that cache plain colours (the Files
/// editors) know to colour again. See [`loaded_generation`].
static LOADED: AtomicU64 = AtomicU64::new(0);

/// Changes when the pack's languages have just been registered.
pub(crate) fn loaded_generation() -> u64 {
    LOADED.load(Ordering::Acquire)
}

/// Writes to gpui-host-lifecycle.log whatever the debug switches say. Not `log::warn!`: the
/// support log keeps warnings only from `gpui*` targets, so a failed download would leave no line.
fn log_event(event: &str, details: serde_json::Value) {
    crate::support_logs::append_always(
        crate::support_logs::GpuiSupportLog::HostLifecycle,
        event,
        details,
    );
}

/// Starts listening for the pack's languages; idempotent per process, called once `LanguageRegistry`
/// is warmed after `firstFrame` (after `gpui_component::init`).
pub(crate) fn install(cx: &mut App) {
    static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let (sender, receiver) = futures::channel::oneshot::channel::<()>();
    let sender = std::sync::Mutex::new(Some(sender));
    LanguageRegistry::singleton().on_missing_language(Arc::new(move |name| {
        if !is_pack_language(name)
            || STATE
                .compare_exchange(IDLE, LOADING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        let Some(sender) = sender.lock().ok().and_then(|mut sender| sender.take()) else {
            return;
        };
        log_event(
            "codeGrammars.loadStarted",
            serde_json::json!({ "language": name }),
        );
        let spawned = std::thread::Builder::new()
            .name("code-grammars".into())
            .spawn(move || {
                match load() {
                    Ok((source, count)) => {
                        STATE.store(READY, Ordering::Release);
                        LOADED.fetch_add(1, Ordering::AcqRel);
                        log_event(
                            "codeGrammars.loaded",
                            serde_json::json!({ "source": source, "languages": count }),
                        );
                        let _ = sender.send(());
                    }
                    Err((stage, error)) => {
                        STATE.store(FAILED, Ordering::Release);
                        // The log redacts text that carries paths or URLs, so `stage` is what
                        // survives: manifest, install (download, size, SHA-256, signature,
                        // unpack), library or register.
                        log_event(
                            "codeGrammars.unavailable",
                            serde_json::json!({
                                "stage": stage,
                                "error": error,
                                "effect": "those languages stay plain until the next launch",
                            }),
                        );
                    }
                }
            });
        if let Err(error) = spawned {
            STATE.store(FAILED, Ordering::Release);
            log_event(
                "codeGrammars.unavailable",
                serde_json::json!({ "stage": "thread", "error": error.to_string() }),
            );
        }
    }));
    // Redraw every window once the languages are in: chat fences re-colour through the registry's
    // generation, and the Files view re-colours its editors (`render.rs`, `loaded_generation`).
    cx.spawn(async move |cx: &mut AsyncApp| {
        if receiver.await.is_ok() {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Installs the component when it is missing (or, with no sealed record, takes a local build's
/// bundled copy), loads its library and registers every language.
/// Runs on its own thread: the download blocks. An error names the stage it failed at. Returns
/// where the languages came from (`download` or `bundled`) and how many registered.
fn load() -> Result<(&'static str, usize), (&'static str, String)> {
    let manifest = |error| ("manifest", error);
    let store = crate::app::helpers::source_server::on_demand_component_store()
        .map_err(manifest)?
        .filter(|store| store.component(COMPONENT).is_some());
    let Some(store) = store else {
        // No sealed record: a local build, which carries its own copy (module docs).
        let dir = bundled_dir().ok_or_else(|| {
            manifest(format!(
                "this build has no sealed {COMPONENT} record and no bundled copy"
            ))
        })?;
        let library = library_name(&dir).map_err(|error| ("library", error))?;
        return register_pack(&dir.join(library))
            .map(|count| ("bundled", count))
            .map_err(|error| ("register", error));
    };
    let install = |error| ("install", error);
    let installed = store.query_current(COMPONENT).map_err(install)?;
    let installed = if installed.installed {
        installed
    } else {
        store.install(COMPONENT, &mut |_| {}).map_err(install)?
    };
    let library = library_name(&installed.path).map_err(|error| ("library", error))?;
    register_pack(&installed.path.join(library))
        .map(|count| ("download", count))
        .map_err(|error| ("register", error))
}

/// The copy a local build carries (module docs), when this build has one.
fn bundled_dir() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let executable_dir = executable.parent()?;
    // macOS: Ghostex.app/Contents/MacOS/<exe> -> Contents/Resources/Web/code-grammars.
    #[cfg(target_os = "macos")]
    let dir = executable_dir.parent()?.join("Resources/Web/code-grammars");
    // Linux and Windows: resources/ beside the executable, as on-demand-resources.json.
    #[cfg(not(target_os = "macos"))]
    let dir = executable_dir.join("resources").join("code-grammars");
    dir.join("code-grammars.json").is_file().then_some(dir)
}

/// The library's file name from the component's `code-grammars.json`.
fn library_name(dir: &Path) -> Result<String, String> {
    let path = dir.join("code-grammars.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} is malformed: {error}", path.display()))?;
    if value["packAbi"].as_u64() != Some(u64::from(GRAMMAR_PACK_ABI)) {
        return Err(format!(
            "{} is pack ABI {}, this build reads {GRAMMAR_PACK_ABI}",
            path.display(),
            value["packAbi"]
        ));
    }
    let library = value["library"]
        .as_str()
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && !name.contains(".."))
        .ok_or_else(|| format!("{} names no library", path.display()))?;
    Ok(library.to_string())
}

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

/// The text of a pack string. The library is never unloaded, so its strings live as long as the app.
fn pack_text(value: &PackStr) -> Result<&'static str, String> {
    if value.len == 0 {
        return Ok("");
    }
    // SAFETY: the pack's strings are `'static` UTF-8 data inside the library, which stays loaded.
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    std::str::from_utf8(bytes).map_err(|_| "a pack string is not UTF-8".to_string())
}

fn register_pack(path: &Path) -> Result<usize, String> {
    // SAFETY: the component store verified this archive's size, SHA-256 and Ghostex's signature
    // before unpacking it, and macOS loads only a library signed with Ghostex's Developer ID. The
    // library has no initialisers; it only holds the grammars' parse tables.
    let library = unsafe { libloading::Library::new(path) }
        .map_err(|error| format!("could not load {}: {error}", path.display()))?;
    // Kept loaded for the life of the app: every registered language points into it.
    let library: &'static libloading::Library = Box::leak(Box::new(library));
    // SAFETY: `ghostex_code_grammars` has this signature in every pack with this ABI.
    let pack = unsafe {
        let entry = library
            .get::<unsafe extern "C" fn() -> *const GrammarPack>(b"ghostex_code_grammars\0")
            .map_err(|error| format!("{} has no grammar table: {error}", path.display()))?;
        entry()
            .as_ref()
            .ok_or_else(|| format!("{} returned no grammar table", path.display()))?
    };
    if pack.abi != GRAMMAR_PACK_ABI {
        return Err(format!(
            "{} is pack ABI {}, this build reads {GRAMMAR_PACK_ABI}",
            path.display(),
            pack.abi
        ));
    }
    // SAFETY: `grammars` points at `count` entries owned by the library.
    let grammars = unsafe { std::slice::from_raw_parts(pack.grammars, pack.count) };
    let registry = LanguageRegistry::singleton();
    let mut count = 0;
    for grammar in grammars {
        let name = pack_text(&grammar.name)?;
        let Some((_, aliases)) = LANGUAGES.iter().find(|(canonical, _)| *canonical == name) else {
            log_event(
                "codeGrammars.skipped",
                serde_json::json!({ "language": name, "reason": "not expected by this build" }),
            );
            continue;
        };
        // SAFETY: the entry point is the parser's own `tree_sitter_<lang>`, which returns its
        // `const TSLanguage *`; the function pointer types differ only in their return pointee.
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
            log_event(
                "codeGrammars.skipped",
                serde_json::json!({ "language": name, "reason": format!("language ABI {abi}") }),
            );
            continue;
        }
        let injection_languages = pack_text(&grammar.injection_languages)?
            .split(',')
            .filter(|language| !language.is_empty())
            .map(|language| language.to_string().into())
            .collect();
        let config = LanguageConfig::new(
            name,
            language,
            injection_languages,
            pack_text(&grammar.highlights)?,
            pack_text(&grammar.injections)?,
            pack_text(&grammar.locals)?,
        );
        // Aliases first: registering the canonical name last bumps the generation once all of
        // a language's names resolve.
        for alias in aliases.iter() {
            registry.register(alias, &config);
        }
        registry.register(name, &config);
        count += 1;
    }
    Ok(count)
}

impl crate::GhostexGpuiApp {
    /// Once the downloaded languages arrive, colours the open files that were drawn plain: a code
    /// file in one of them gets its highlighter again (the editor made none while the language had
    /// no grammar), and every Markdown file's code blocks drop the plain colours they cached.
    pub(crate) fn native_docs_adopt_code_grammars(&mut self, cx: &mut gpui::Context<Self>) {
        let generation = loaded_generation();
        if self.native_docs.code_grammars_seen == generation {
            return;
        }
        self.native_docs.code_grammars_seen = generation;
        let light = self
            .native_docs
            .palette
            .as_ref()
            .is_some_and(|palette| palette.light);
        for document in &self.native_docs.documents {
            if let Some(editor) = document.editor.clone() {
                let language = super::state::DocsFileKind::editor_language(&document.path);
                if is_pack_language(language) || language == "erb" {
                    editor.update(cx, |editor, cx| editor.set_highlighter(language, cx));
                }
            }
            if let Some(editor) = document.live.as_ref() {
                super::blocks::recolour_code(editor, &self.native_docs.blocks, light, cx);
            }
        }
    }
}
