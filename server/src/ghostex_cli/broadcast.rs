//! `ghostex broadcast [on|off|status]`: Broadcast mode from the command line, for the user and for
//! agents that check before printing something private.
//!
//! CDXC:ScreenshotMode 2026-12-16 SEE-ALSO: agents may run it both ways (the DECISION is on
//! `AGENT_ALLOWED_ON_DENIED_TABS` in packages/settings-catalog/src/help/mod.rs). `on` and `off`
//! save `screenshotMode` the way `ghostex settings set` does (gxserver's write clears the auto-on
//! marker, server/src/server/zmx_http.rs), and `status` reads the settings file.

use serde_json::{json, Value};

use super::args::parse_args;
use super::output::print_json;
use super::rpc::{CliError, CliResult};
use super::settings::{apply_setting, find_entry, read_settings_file};

const KEY: &str = "screenshotMode";
const AUTO_KEY: &str = "screenshotModeAuto";

pub fn broadcast_command(args: &[String]) -> CliResult<()> {
    super::computers::refuse_other_computer_or_server(args, "ghostex broadcast")?;
    let parsed = parse_args(args);
    match parsed.rest.first().map(String::as_str) {
        Some("on") => apply_setting(find_entry(KEY)?, json!(true), &parsed.flags, "change"),
        Some("off") => apply_setting(find_entry(KEY)?, json!(false), &parsed.flags, "change"),
        None | Some("status") => {
            let file = read_settings_file()?;
            let on = file.get(KEY).and_then(Value::as_bool) == Some(true);
            let auto = file
                .get(AUTO_KEY)
                .and_then(Value::as_str)
                .filter(|source| on && !source.is_empty());
            if parsed.flags.truthy("json") {
                print_json(&json!({ "on": on, "turnedOnBy": auto }));
            } else if !on {
                println!("off");
            } else if let Some(source) = auto {
                println!("on (turned on by itself: {})", describe_source(source));
            } else {
                println!("on");
            }
            Ok(())
        }
        Some(other) => Err(CliError::Other(format!(
            "Unknown broadcast command \"{other}\". Use: ghostex broadcast on | off | status"
        ))),
    }
}

/// What turned it on, in words (`remoteScreen:<serverId>`, `phoneCapture:<phoneId>`).
fn describe_source(source: &str) -> &'static str {
    match source.split_once(':').map(|(kind, _)| kind) {
        Some("remoteScreen") => "Remote screen is shared",
        Some("phoneCapture") => "a phone is recording its screen",
        _ => "screen sharing",
    }
}
