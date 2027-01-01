use super::*;

#[test]
fn format_help_command_pads_to_58_columns_with_min_gap() {
    let line = format_help_command("state | dump-state", "Print sidebar state as JSON");
    assert_eq!(
        line,
        format!(
            "  state | dump-state{}Print sidebar state as JSON",
            " ".repeat(58 - "state | dump-state".len())
        )
    );
    // Signatures longer than the column keep a minimum two-space gap.
    let long = "wait-for-text <selector> <regex> [--timeout-seconds n] [--interval-seconds n] [--lines n] [--json]";
    let long_line = format_help_command(long, "desc");
    assert_eq!(long_line, format!("  {long}  desc"));
}

#[test]
fn usage_contains_expected_sections_and_tab_indented_usage_lines() {
    let text = usage();
    assert!(text.starts_with("Ghostex CLI - manage running Ghostex terminal sessions\n"));
    assert!(text.contains("\n\t  ghostex\n\t  gx\n\t  ghostex <path...>\n"));
    for section in [
        "\nSettings & Features:\n",
        "\nDocs & Guides:\n",
        "\nSessions & Agents:\n",
        "\nCoordinators & Board:\n",
        "\nComputers & Remote:\n",
        "\nVisuals & Browser:\n",
        "\nSelectors:\n",
        "\nGlobal flags:\n",
    ] {
        assert!(text.contains(section), "missing section {section:?}");
    }
    assert!(text.contains("automations --help"));
    assert!(!text.contains("tui"));
    assert!(text.contains("no subcommand launches or activates the Ghostex desktop app"));
    assert!(!text.contains("gx 2"));
    assert!(!text.contains("client-hello"));
    assert!(!text.contains("session-chat-rpc"));
    assert!(!text.contains("hold-sessions-awake"));
    assert!(!text.contains("paired-device-seen"));
    assert!(text.contains("--help --all"));

    let full = usage_all();
    assert!(full.contains("client-hello"));
    assert!(full.contains("session-chat-rpc"));
    assert!(full.contains("hold-sessions-awake"));
    assert!(full.contains("paired-device-seen"));
    assert!(full.contains("automation-mark-run-read --run-id id --path path"));
    assert!(command_usage("client-hello").contains("client-hello --client mobile"));
    assert!(command_usage("hold-sessions-awake").contains("hold-sessions-awake --sessions-json"));
    let projects_help = command_usage("projects");
    assert!(projects_help.contains("projects close <project> [--dry-run]"));
    assert!(projects_help.contains("projects reopen <project> [--dry-run]"));
}

#[test]
fn focused_automation_help_documents_skill_and_definition_contract() {
    let text = automations_usage();
    assert!(!text.contains("install-skill"));
    assert!(text.contains("automation-save --path path --definition-json json"));
    assert!(text.contains("Repeating definition JSON:"));
    assert!(text.contains(r#"{"kind":"timer","delayMs":1800000}"#));
    assert!(text.contains(r#"{"kind":"once","runAt":"2026-08-14T09:30:00.000Z"}"#));
    assert!(text.contains("AUTOMATION_RESULT"));
}

#[test]
fn cli_skill_help_routes_to_specialized_workflows() {
    let text = cli_usage();
    assert!(!text.contains("install-skill"));
    assert!(!text.contains("$ghostex-"));
    assert!(text.contains("ghostex board guide"));
    assert!(text.contains("ghostex browser --help"));
}

#[test]
fn generate_title_usage_keeps_literal_shell_parameter_expansion() {
    assert!(generate_title_usage()
        .contains("ghostex rename-session \"$GHOSTEX_GLOBAL_SESSION_REF\" \"<title>\""));
}
