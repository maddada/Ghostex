//! The agents gxserver lets an orchestrator run on: `ghostex orchestrator create` and promote
//! refuse the others, and every client offers New Orchestrator and Make Orchestrator only for these.

/// The agent families a new orchestrator can run on, in the order `ghostex orchestrator create`
/// prefers them when no agent is named.
///
/// CDXC:Coordinators 2026-10-20 WHY:
/// An orchestrator must read a skill, run the `ghostex` CLI and take Ghostex's chat sends (the user's messages and its threads' reports). These are the chat agents that load skills from a folder Ghostex can install into; OpenCode 2 joined once its chat landed (sends go through its server API, it reads `~/.agents/skills` itself). Left out: Empryo (no skill folder Ghostex knows of; its older orchestrators keep the `/agent` profile), Hermes (its replies and queued sends never reach the chat, agent flow tests 2026-10-17), Freebuff (no skill folder), and agents without a chat (Command Code and the rest: no transcript reader and no input-box reading, so the first message and every report would be typed blind and the Threads panel has no chat to live in). Supersedes the 2026-10-17 WHY that left OpenCode out for having no chat.
///
/// CDXC:Coordinators 2026-11-07 WHY:
/// Issue #480: DeepSeek Harness (`dsh`) does all three, so it joined last in the order. It reads `~/.agents/skills` itself (dsh-skill-filesystem's `agentsHome/skills` root), so no per-agent skill link is needed, and chat sends reach it through dsh-tui's inject socket (server/src/session_chat_queue_runtime/dsh_channel_send.rs). Its launch takes no model or effort (gxserver refuses both for a dsh session), so its New Coordinator form shows neither and it starts on its configured model.
/// SEE-ALSO: server/src/coordinators/role.rs (gxserver's checks), packages/gx-core/src/sidebar_menu/session.rs (Make Orchestrator), apps/desktop/src/app/gx_store/create/coordinator.rs (the New Orchestrator dialog), apps/mobile/app/src/sessions/sessionCommands.ts (the phone's copy, which cannot link this crate).
pub const COORDINATOR_AGENT_FAMILIES: [&str; 11] = [
    "claude",
    "codex",
    "zcode",
    "cursor",
    "grok",
    "copilot",
    "antigravity",
    "pi",
    "omp",
    "opencode",
    "dsh",
];

/// True for the agent families a new orchestrator can run on: every agent Ghostex can name.
///
/// CDXC:Coordinators 2026-11-13 DECISION:
/// User (Q2980 "Build it: auto-send + remind on drift"): "Any harness, account and model is allowed: remove every limit on which model or harness a coordinator can use." So gxserver no longer refuses a coordinator, a promotion or Make Coordinator for an agent outside [`COORDINATOR_AGENT_FAMILIES`]; that list now only orders `ghostex coordinator create`'s default, names the agents whose skill folder Ghostex installs the playbook into (the others get the guide line, gx-chat-core `coordinator_skill_line`) and the ones whose launch takes a model. A low-end model gets a note in the model picker instead ([`coordinator_model_may_degrade`]). Supersedes the 2026-10-20 WHY above as a limit.
pub fn coordinator_agent_family_supported(family: &str) -> bool {
    !family.trim().is_empty()
}

/// True for the orchestrator families whose new coordinator takes a chosen model, so a New
/// Coordinator form offers a Model field: every one of them but DeepSeek Harness, whose launch takes
/// no model (issue #480).
///
/// CDXC:Coordinators 2026-11-02 WHY:
/// Issue #395: the forms kept their own list of model-taking agents (Claude, Codex, Pi, ZCode, Antigravity) after gxserver started taking a launch model from Cursor, Grok, Copilot and OMP on 2026-11-01, so those coordinators showed no Model or Effort field. The forms read this rule and gxserver's launch refusals stay the one that decides. OpenCode joined the same day (the user chose to build it): its terminal app has no model flag, so gxserver switches a new OpenCode coordinator to the chosen model and variant through OpenCode's own server before its first message, the way ZCode's model goes as a `/model` line.
/// SEE-ALSO: server/src/agents/launch_plan.rs (`apply_requested_agent_model`, what a launch accepts), server/src/server/coordinator_runtime/start_role.rs (`start_orchestrator_role`, the ZCode and OpenCode `/model` line), server/src/ghostex_cli/coordinator/command.rs (`ghostex coordinator options`, the phone's form), apps/desktop/src/app/gx_store/create/coordinator.rs (the desktop dialog).
pub fn coordinator_launch_takes_model(family: &str) -> bool {
    COORDINATOR_AGENT_FAMILIES.contains(&family) && family != "dsh"
}

/// True for the orchestrator families whose new coordinator takes a chosen effort, so a New
/// Coordinator form offers an Effort field: not Cursor (its effort lives in the model id) or ZCode
/// (no effort choice). OpenCode's effort is the chosen model's variant.
pub fn coordinator_launch_takes_effort(family: &str) -> bool {
    coordinator_launch_takes_model(family) && !matches!(family, "cursor" | "zcode")
}

/// Kept for API compatibility; returns `None` because coordinator model pickers always show
/// concrete model names rather than a generic "default" row.
pub fn coordinator_default_model_label(_family: &str) -> Option<&'static str> {
    None
}

/// A Model row's label in a New Coordinator form: OpenCode's lineup lists the same model under
/// several providers ("GPT-6.1 Terra" from OpenAI and from OpenRouter), so its rows name the provider.
pub fn coordinator_model_label(family: &str, value: &str, label: &str) -> String {
    match value.split_once('/') {
        Some((provider, _)) if family == "opencode" && !provider.is_empty() => {
            format!("{label} ({provider})")
        }
        _ => label.to_string(),
    }
}

/// The name an orchestrator family is called by in messages.
pub fn coordinator_agent_family_name(family: &str) -> &str {
    match family {
        "claude" => "Claude",
        "codex" => "Codex",
        "zcode" => "ZCode",
        "cursor" => "Cursor",
        "grok" => "Grok",
        "copilot" => "Copilot",
        "antigravity" => "Antigravity",
        "pi" => "Pi",
        "omp" => "OMP",
        "opencode" => "OpenCode",
        "dsh" => "DeepSeek Harness",
        other => other,
    }
}

/// "Claude, Codex, … or OpenCode": what gxserver answers when an orchestrator is asked to run on
/// another agent.
pub fn coordinator_agent_families_text() -> String {
    let names: Vec<&str> = COORDINATOR_AGENT_FAMILIES
        .iter()
        .map(|family| coordinator_agent_family_name(family))
        .collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The words a coordinator's model picker, chat pill and agent picker step show when its effort
/// may give the user a degraded experience ([`coordinator_effort_may_degrade`]).
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User, of the coordinator warning: "It must show only when Low effort is actually selected." It
/// had also shown on every Haiku, Sonnet, Flash, Mini, Lite or Nano model at any effort (High, Max,
/// or an effort Ghostex had not read yet) and on Opus, Fable, Astra or Sol at Medium, under the
/// 2026-11-18 GitHub #665 rule this replaces. Now the model plays no part: the user sees "You might
/// get a degraded experience." only while the effort the coordinator runs on is known and is Low or
/// below it (Minimal, None). A default or unknown effort says nothing. #665's other half stays: the
/// coordinator's guide never mentions its model or effort.
/// SEE-ALSO: packages/gx-chat-core/src/menus/picker/projection.rs (the model picker's note), packages/gx-chat-core/src/extras/coordinator_quality.rs (the chat's pill), apps/desktop/src/app/gx_store/create/coordinator.rs (the agent picker's step), apps/mobile/app/src/sessions/coordinatorQuality.ts (the phone's copy of this rule).
pub const COORDINATOR_DEGRADED_TEXT: &str = "You might get a degraded experience.";

/// True when a coordinator at `effort` may give a degraded experience: Low effort or below (`low`,
/// `minimal`, `none`). `None` (an effort not known yet, or an agent without levels) is never one.
pub fn coordinator_effort_may_degrade(effort: Option<&str>) -> bool {
    effort.is_some_and(|effort| {
        matches!(
            effort.trim().to_ascii_lowercase().as_str(),
            "low" | "minimal" | "min" | "none"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deepseek_harness_session_can_be_a_coordinator() {
        assert!(coordinator_agent_family_supported("dsh"));
        assert_eq!(coordinator_agent_family_name("dsh"), "DeepSeek Harness");
        assert!(coordinator_agent_families_text().ends_with("OpenCode or DeepSeek Harness"));
        assert!(coordinator_agent_family_supported("kiro"));
    }

    #[test]
    fn a_deepseek_harness_coordinator_starts_on_its_configured_model() {
        assert!(!coordinator_launch_takes_model("dsh"));
        assert!(!coordinator_launch_takes_effort("dsh"));
        assert!(coordinator_launch_takes_model("opencode"));
        assert!(coordinator_launch_takes_effort("claude"));
    }

    #[test]
    fn only_low_effort_may_degrade_a_coordinator() {
        assert!(coordinator_effort_may_degrade(Some("low")));
        assert!(coordinator_effort_may_degrade(Some("Low")));
        assert!(coordinator_effort_may_degrade(Some("minimal")));
        assert!(coordinator_effort_may_degrade(Some("none")));
        assert!(!coordinator_effort_may_degrade(Some("medium")));
        assert!(!coordinator_effort_may_degrade(Some("high")));
        assert!(!coordinator_effort_may_degrade(Some("xhigh")));
        assert!(!coordinator_effort_may_degrade(Some("max")));
        assert!(!coordinator_effort_may_degrade(Some("")));
        assert!(!coordinator_effort_may_degrade(None));
    }
}
