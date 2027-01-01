//! `ghostex-mcp connectors mcp`, `ghostex-mcp connectors relay …` and `ghostex-mcp tools mcp
//! --cli <ghostex>`: the arguments `ghostex` takes for the same servers. A `ghostex` of another
//! version may start this program while an update replaces them, so these arguments stay accepted.

use std::path::PathBuf;
use std::process::ExitCode;

use ghostex_agent_tools::relay;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["connectors", "mcp"] => ghostex_agent_tools::connectors::run(),
        ["tools", "mcp", "--cli", cli] => ghostex_agent_tools::tools::run(PathBuf::from(cli)),
        ["connectors", "relay", ..] if relay::Options::parse(&args[2..]).is_some() => {
            let served = relay::Options::parse(&args[2..]).is_some_and(relay::run);
            return ExitCode::from(u8::from(!served));
        }
        _ => {
            eprintln!(
                "ghostex-mcp is started by Ghostex for each chat; it has no commands of its own."
            );
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
