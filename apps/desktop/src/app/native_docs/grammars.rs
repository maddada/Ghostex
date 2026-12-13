//! Grammars the Files code editor colours with on top of the ones gpui-component bundles.
//!
//! CDXC:Docs 2026-10-17 DECISION:
//! User (Q221): "mapping and top grammars": files that showed without colours get the closest grammar the editor already has (`.env` and ignore files as shell, `.ini`/`.cfg`/`.conf` as TOML, `.jsonl`/`.ndjson`/`.ipynb` as JSON; `editor_language` in state.rs), and Dockerfile, PowerShell and Terraform/HCL get real grammars, registered here. Dart, R, Haskell and Nix stay plain.
//! PowerShell moved to the downloaded grammars on 2026-12-03 (Q5947, code_grammars.rs).

use gpui_component::highlighter::{LanguageConfig, LanguageRegistry};

/// Adds the Dockerfile and HCL grammars to the editor's highlighter once per process,
/// so a ```dockerfile fence in chat or a Docs/Agents Hub editor colours seamlessly.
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
    });
}
