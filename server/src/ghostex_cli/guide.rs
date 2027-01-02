use crate::ghostex_cli::rpc::{CliError, CliResult};
use crate::ghostex_cli::{skills, usage};

/// CDXC:AgentSkills 2026-09-09 WHY:
/// The guide chapters are embedded from `server/src/ghostex_cli/guide/` at
/// build time so `ghostex guide` from an installed binary always prints the
/// docs that match its own CLI and settings catalog, even when the copy of the
/// skill folder in the user's global skills directory is stale.
static GUIDE_CHAPTERS: &[(&str, &str, &str)] = &[
    (
        "overview",
        "Window layout, Settings map, core concepts, and doc entry points",
        include_str!("guide/overview.md"),
    ),
    (
        "features",
        "Compact guide to every user-facing feature, how to enable it, CLI verbs, and gotchas",
        include_str!("guide/features.md"),
    ),
    (
        "settings",
        "Every setting with its key, type, default, and meaning",
        include_str!("guide/settings.md"),
    ),
    (
        "hotkeys",
        "Every hotkey action with its default binding",
        include_str!("guide/hotkeys.md"),
    ),
    (
        "connectors",
        "Connecting Slack, Google, GitHub and other apps: the best way for each",
        super::connectors_setup::CONNECTORS_GUIDE_MD,
    ),
];

pub fn guide_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("overview");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    if subcommand == "help" || subcommand == "-h" || subcommand == "--help" {
        println!("{}", usage::guide_usage());
        return Ok(());
    }
    if args.is_empty() {
        let _ = super::rpc::call_gxserver_rpc(
            "/api/docs",
            &serde_json::json!({"op":"prepare"}),
            &Default::default(),
        );
        let path = super::rpc::storage_paths().config_dir.join("docs/guide.md");
        println!("Ghostex documentation entry points:");
        println!("  ghostex docs             Public ghostex.dev/docs (search, read, export, open; includes For Agents pages)");
        println!("  ghostex guide <chapter>  Installed-release local guide (overview, features, settings, hotkeys, connectors)");
        println!("  ghostex help guide       Ghostex Help prompt (answering user questions and changing settings/themes/hotkeys)");
        println!("  ghostex agent-guide      Compact quickstart for agents running inside Ghostex");
        println!();
        println!("Downloaded public guide: rg -in 'words' {:?}", path);
        println!("Refresh with `ghostex docs search <words>` or `ghostex docs export`. Run `ghostex guide list` for installed chapters.");
        return Ok(());
    }
    match subcommand {
        "install-skill" => skills::install_help_skill_command(&rest),
        "list" | "chapters" => {
            println!("Ghostex guide chapters (ghostex guide <chapter>):");
            for (name, description, _) in GUIDE_CHAPTERS {
                println!("  {name:<10} {description}");
            }
            Ok(())
        }
        chapter => {
            if rest.iter().any(|arg| arg == "-h" || arg == "--help") {
                println!("{}", usage::guide_usage());
                return Ok(());
            }
            let Some((_, _, content)) = GUIDE_CHAPTERS.iter().find(|(name, _, _)| *name == chapter)
            else {
                let names: Vec<&str> = GUIDE_CHAPTERS.iter().map(|(name, _, _)| *name).collect();
                return Err(CliError::Other(format!(
                    "Unknown guide chapter \"{chapter}\". Chapters: {}. Run `ghostex guide list` for descriptions.",
                    names.join(", ")
                )));
            };
            print!("{content}");
            if !content.ends_with('\n') {
                println!();
            }
            Ok(())
        }
    }
}
