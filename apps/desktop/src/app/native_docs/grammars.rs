//! Grammars the Files code editor colours with on top of the ones gpui-component bundles.
//!
//! CDXC:Docs 2026-10-17 DECISION:
//! User (Q221): "mapping and top grammars": files that showed without colours get the closest grammar the editor already has (`.env` and ignore files as shell, `.ini`/`.cfg`/`.conf` as TOML, `.jsonl`/`.ndjson`/`.ipynb` as JSON; `editor_language` in state.rs), and Dockerfile, PowerShell and Terraform/HCL get real grammars, registered here. Dart, R, Haskell and Nix stay plain.
//! PowerShell moved to the downloaded grammars on 2026-12-03 (Q5947, code_grammars.rs).

use gpui_component::highlighter::{LanguageConfig, LanguageRegistry};

/// Injection query for ERB templates: HTML outside tags and Ruby inside tags (gpui-component
/// wired `Language::Erb` to `INJECTIONS_EJS_QUERY`, which injected JavaScript instead of Ruby).
const ERB_INJECTIONS: &str = r#"((content) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))

((code) @injection.content
 (#set! injection.language "ruby")
 (#set! injection.combined))
"#;

/// Replaces the highlight query of a language gpui-component already registered with a grammar
/// (CMake, GraphQL and Protobuf ship their parsers in gpui-component with empty highlight queries).
fn attach_highlights(registry: &LanguageRegistry, name: &str, highlights: &str) {
    if let Some(config) = registry.language(name)
        && let Some(language) = config.language
    {
        registry.register(
            name,
            &LanguageConfig::new(
                name,
                language,
                config.injection_languages,
                highlights,
                &config.injections,
                &config.locals,
            ),
        );
    }
}

/// Adds the Dockerfile and HCL grammars and fills in the missing highlight/injection queries for
/// CMake, GraphQL, Protobuf and ERB once per process, so chat fences and Files/Agents Hub editors
/// colour them seamlessly.
/// Thread-safe and idempotent so startup can warm it off the main thread after `firstFrame`
/// while any view opening earlier can call it synchronously on demand.
pub(crate) fn register() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        let registry = LanguageRegistry::singleton();
        registry.register(
            "dockerfile",
            &LanguageConfig::new(
                "dockerfile",
                tree_sitter::Language::new(tree_sitter_containerfile::LANGUAGE),
                // A RUN line's shell and a heredoc's JSON, YAML or TOML.
                vec!["bash".into(), "json".into(), "yaml".into(), "toml".into()],
                tree_sitter_containerfile::HIGHLIGHTS_QUERY,
                tree_sitter_containerfile::INJECTIONS_QUERY,
                "",
            ),
        );
        // The HCL crate ships no highlight query; this one is nvim-treesitter's (Apache-2.0).
        registry.register(
            "hcl",
            &LanguageConfig::new(
                "hcl",
                tree_sitter::Language::new(tree_sitter_hcl::LANGUAGE),
                Vec::new(),
                include_str!("grammars/hcl-highlights.scm"),
                "",
                "",
            ),
        );
        attach_highlights(
            registry,
            "cmake",
            include_str!("grammars/cmake-highlights.scm"),
        );
        attach_highlights(
            registry,
            "graphql",
            include_str!("grammars/graphql-highlights.scm"),
        );
        attach_highlights(
            registry,
            "proto",
            include_str!("grammars/proto-highlights.scm"),
        );
        if let Some(config) = registry.language("erb")
            && let Some(language) = config.language
        {
            registry.register(
                "erb",
                &LanguageConfig::new(
                    "erb",
                    language,
                    vec!["html".into(), "ruby".into()],
                    &config.highlights,
                    ERB_INJECTIONS,
                    &config.locals,
                ),
            );
        }
    });
}
