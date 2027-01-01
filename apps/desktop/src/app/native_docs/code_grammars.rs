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
//!
//! CDXC:Highlighting 2026-12-26 DECISION:
//! User (the app size plan, "all the above sound good to me"): the other 28 languages leave the app
//! too and download on first use, as the ten above did. They are a second library with the same
//! table, the first-use part `code-grammars-common` (tooling/code-grammars-common; the shared
//! download is app/first_use.rs), so nobody downloads the ten heavy ones for a Python file. Once it
//! is here it is loaded right after the first frame, so a chat's code is not drawn plain first at
//! every launch. Only JSON is still built in: gpui-component always has it.
//!
//! CDXC:Docs 2026-10-17 DECISION:
//! User (Q221): "mapping and top grammars": files that showed without colours get the closest
//! grammar the editor already has (`.env` and ignore files as shell, `.ini`/`.cfg`/`.conf` as TOML,
//! `.jsonl`/`.ndjson`/`.ipynb` as JSON; `editor_language` in state.rs), and Dockerfile, PowerShell
//! and Terraform/HCL get real grammars. Dart, R, Haskell and Nix stay plain.

use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui::{App, AsyncApp};
use gpui_component::highlighter::{LanguageConfig, LanguageRegistry, prepare_language};

/// The on-demand component's name in the sealed manifest.
pub(crate) const COMPONENT: &str = "code-grammars";

/// The pack table layout this build reads (`GRAMMAR_PACK_ABI` in tooling/code-grammars/src/lib.rs).
const GRAMMAR_PACK_ABI: u32 = 1;

/// One library of languages.
struct Pack {
    /// Its name in the sealed manifest, and the folder a local build carries it in.
    component: &'static str,
    /// Its languages by highlighter name, with the other names gpui-component resolved to them
    /// while it built them in (`Language::from_name`), so a ```kt fence still finds Kotlin.
    languages: &'static [(&'static str, &'static [&'static str])],
    state: AtomicU8,
}

static HEAVY: Pack = Pack {
    component: COMPONENT,
    languages: HEAVY_LANGUAGES,
    state: AtomicU8::new(IDLE),
};
static COMMON: Pack = Pack {
    component: crate::app::first_use::COMMON_GRAMMARS,
    languages: COMMON_LANGUAGES,
    state: AtomicU8::new(IDLE),
};

const HEAVY_LANGUAGES: &[(&str, &[&str])] = &[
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

const COMMON_LANGUAGES: &[(&str, &[&str])] = &[
    ("astro", &[]),
    ("bash", &["sh"]),
    ("c", &[]),
    ("cmake", &[]),
    ("css", &["scss"]),
    ("diff", &[]),
    ("dockerfile", &[]),
    ("ejs", &[]),
    ("erb", &[]),
    ("go", &[]),
    ("graphql", &[]),
    ("hcl", &[]),
    ("html", &[]),
    ("java", &[]),
    ("javascript", &["js"]),
    ("jsdoc", &[]),
    ("lua", &[]),
    ("make", &["makefile"]),
    ("markdown", &["md", "mdx"]),
    ("markdown_inline", &["markdown-inline"]),
    ("proto", &["protobuf"]),
    ("python", &["py"]),
    ("rust", &["rs"]),
    ("svelte", &[]),
    ("toml", &[]),
    ("tsx", &[]),
    ("typescript", &["ts"]),
    ("yaml", &["yml"]),
    ("zig", &[]),
];

impl Pack {
    fn has(&self, name: &str) -> bool {
        self.languages
            .iter()
            .any(|(canonical, aliases)| *canonical == name || aliases.contains(&name))
    }
}

/// The pack that holds `name`, by any of its names.
fn pack_of(name: &str) -> Option<&'static Pack> {
    [&HEAVY, &COMMON].into_iter().find(|pack| pack.has(name))
}

/// Whether `name` comes from one of the packs.
pub(crate) fn is_pack_language(name: &str) -> bool {
    pack_of(name).is_some()
}

const IDLE: u8 = 0;
const LOADING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

/// Bumped once a pack's languages are registered, so views that cache plain colours (the Files
/// editors) know to colour again. See [`loaded_generation`].
static LOADED: AtomicU64 = AtomicU64::new(0);

/// Changes when a pack's languages have just been registered.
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

/// Starts listening for the packs' languages; idempotent per process, called once
/// `LanguageRegistry` is warmed after `firstFrame` (after `gpui_component::init`).
pub(crate) fn install(cx: &mut App) {
    static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let (loaded, mut loads) = futures::channel::mpsc::unbounded::<()>();
    let handler_loaded = loaded.clone();
    LanguageRegistry::singleton().on_missing_language(Arc::new(move |name| {
        if let Some(pack) = pack_of(name) {
            start_loading(pack, name, &handler_loaded);
        }
    }));
    if bundled_dir(&COMMON).is_some()
        || crate::app::first_use::installed(COMMON.component).is_some()
    {
        start_loading(&COMMON, "", &loaded);
    }
    // Redraw every window once languages are in: chat fences re-colour through the registry's
    // generation, and the Files view re-colours its editors (`render.rs`, `loaded_generation`).
    cx.spawn(async move |cx: &mut AsyncApp| {
        while futures::StreamExt::next(&mut loads).await.is_some() {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Loads `pack` on a thread of its own (the download blocks), once per launch.
fn start_loading(
    pack: &'static Pack,
    asked_for: &str,
    loaded: &futures::channel::mpsc::UnboundedSender<()>,
) {
    if pack
        .state
        .compare_exchange(IDLE, LOADING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    log_event(
        "codeGrammars.loadStarted",
        serde_json::json!({ "pack": pack.component, "language": asked_for }),
    );
    let loaded = loaded.clone();
    let spawned = std::thread::Builder::new()
        .name(pack.component.into())
        .spawn(move || match load(pack) {
            Ok((source, count)) => {
                pack_ready(pack);
                LOADED.fetch_add(1, Ordering::AcqRel);
                log_event(
                    "codeGrammars.loaded",
                    serde_json::json!({ "pack": pack.component, "source": source, "languages": count }),
                );
                let _ = loaded.unbounded_send(());
            }
            Err((stage, error)) => {
                pack.state.store(FAILED, Ordering::Release);
                // The log redacts text that carries paths or URLs, so `stage` is what survives:
                // manifest, install (download, size, SHA-256, signature, unpack), library or
                // register.
                log_event(
                    "codeGrammars.unavailable",
                    serde_json::json!({
                        "pack": pack.component,
                        "stage": stage,
                        "error": error,
                        "effect": "those languages stay plain until the next launch",
                    }),
                );
            }
        });
    if let Err(error) = spawned {
        pack.state.store(FAILED, Ordering::Release);
        log_event(
            "codeGrammars.unavailable",
            serde_json::json!({ "pack": pack.component, "stage": "thread", "error": error.to_string() }),
        );
    }
}

/// Languages a chat has code in whose pack is still to come (see [`prepare`]).
static WANTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Compiles the colouring rules of `names`, so the first code drawn in them does not wait for that
/// (`prepare_code` in gx_chat/platform.rs). A language whose pack is still to come is prepared as
/// soon as the pack is registered: before that there is nothing to compile. Blocks.
pub(crate) fn prepare(names: impl IntoIterator<Item = String>) {
    let ready: Vec<String> = {
        let mut wanted = WANTED.lock().unwrap_or_else(|wanted| wanted.into_inner());
        names
            .into_iter()
            .filter_map(|name| match pack_of(&name) {
                Some(pack) if pack.state.load(Ordering::Acquire) != READY => {
                    wanted.push(name);
                    None
                }
                _ => Some(name),
            })
            .collect()
    };
    for name in ready {
        prepare_language(&name);
    }
}

/// Marks `pack` as registered and prepares what waited for it.
fn pack_ready(pack: &'static Pack) {
    let waiting: Vec<String> = {
        let mut wanted = WANTED.lock().unwrap_or_else(|wanted| wanted.into_inner());
        // Under the lock, so no name is added for this pack after its names were taken.
        pack.state.store(READY, Ordering::Release);
        wanted.extract_if(.., |name| pack.has(name)).collect()
    };
    for name in waiting {
        prepare_language(&name);
    }
}

/// Finds the pack's library (downloading it when it is missing) and registers every language.
/// Blocks. An error names the stage it failed at. Returns where the languages came from
/// (`download` or `bundled`) and how many registered.
fn load(pack: &'static Pack) -> Result<(&'static str, usize), (&'static str, String)> {
    let (source, folder) = if std::ptr::eq(pack, &COMMON) {
        find_common()?
    } else {
        find_heavy()?
    };
    let library = library_name(&folder).map_err(|error| ("library", error))?;
    register_pack(pack, &folder.join(library))
        .map(|count| (source, count))
        .map_err(|error| ("register", error))
}

/// The common pack: a local build's own copy, else the first-use part, waiting for as long as its
/// download takes. While it can't be had (offline) the text stays plain, and the part tries again
/// by itself (packages/first-use).
fn find_common() -> Result<(&'static str, PathBuf), (&'static str, String)> {
    if let Some(folder) = bundled_dir(&COMMON) {
        return Ok(("bundled", folder));
    }
    loop {
        match crate::app::first_use::parts().wait(COMMON.component, Duration::from_secs(600)) {
            Ok(part) => return Ok(("download", part.path)),
            Err(ghostex_first_use::NotReady::NotOffered) => {
                return Err((
                    "manifest",
                    format!(
                        "this build has no sealed {} record and no bundled copy",
                        COMMON.component
                    ),
                ));
            }
            // The part goes on trying; asking again here would hurry it.
            Err(_) => {
                while crate::app::first_use::installed(COMMON.component).is_none() {
                    std::thread::sleep(Duration::from_secs(30));
                }
            }
        }
    }
}

/// The heavy pack: the component when this build sealed one, else a local build's bundled copy.
fn find_heavy() -> Result<(&'static str, PathBuf), (&'static str, String)> {
    let manifest = |error| ("manifest", error);
    let store = crate::app::helpers::source_server::on_demand_component_store()
        .map_err(manifest)?
        .filter(|store| store.component(COMPONENT).is_some());
    let Some(store) = store else {
        // No sealed record: a local build, which carries its own copy (module docs).
        return bundled_dir(&HEAVY)
            .map(|folder| ("bundled", folder))
            .ok_or_else(|| {
                manifest(format!(
                    "this build has no sealed {COMPONENT} record and no bundled copy"
                ))
            });
    };
    let install = |error| ("install", error);
    let installed = store.query_current(COMPONENT).map_err(install)?;
    let installed = if installed.installed {
        installed
    } else {
        store.install(COMPONENT, &mut |_| {}).map_err(install)?
    };
    Ok(("download", installed.path))
}

/// The copy a local build carries (module docs), when this build has one.
fn bundled_dir(pack: &Pack) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let executable_dir = executable.parent()?;
    // macOS: Ghostex.app/Contents/MacOS/<exe> -> Contents/Resources/Web/<pack>.
    #[cfg(target_os = "macos")]
    let dir = executable_dir
        .parent()?
        .join("Resources/Web")
        .join(pack.component);
    // Linux and Windows: resources/ beside the executable, as on-demand-resources.json.
    #[cfg(not(target_os = "macos"))]
    let dir = executable_dir.join("resources").join(pack.component);
    dir.join("code-grammars.json").is_file().then_some(dir)
}

/// The library's file name from the pack's `code-grammars.json`.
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

fn register_pack(pack_info: &Pack, path: &Path) -> Result<usize, String> {
    // SAFETY: the download verified this archive's size, SHA-256 and Ghostex's signature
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
        let Some((_, aliases)) = pack_info
            .languages
            .iter()
            .find(|(canonical, _)| *canonical == name)
        else {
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
                if is_pack_language(language) {
                    editor.update(cx, |editor, cx| editor.set_highlighter(language, cx));
                }
            }
            if let Some(editor) = document.live.as_ref() {
                super::blocks::recolour_code(editor, &self.native_docs.blocks, light, cx);
            }
        }
    }
}
