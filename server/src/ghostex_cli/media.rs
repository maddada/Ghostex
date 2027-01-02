//! `ghostex media`: generate images, edit images, and generate video and sound from any agent or
//! terminal using the main computer's configured providers (OpenRouter, Google AI Studio, fal.ai,
//! Antigravity worker, Codex worker).

use std::env;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_args, FlagValue, Flags, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

const GENERATE_TIMEOUT_MS: &str = "960000";

const USAGE: &str = "Usage:
  ghostex media image \"<prompt>\" [--model <provider:model>] [--provider <id>] [--size <WxH|aspect>] [--out <path>] [--ask] [--yes] [--json]
  ghostex media edit \"<prompt>\" --image <path> [--image <path2>...] [--model <provider:model>] [--provider <id>] [--size <WxH|aspect>] [--out <path>] [--ask] [--yes] [--json]
  ghostex media video \"<prompt>\" [--image <path>] [--model <provider:model>] [--provider <id>] [--duration <secs>] [--resolution <480p|720p|1080p>] [--aspect <16:9|9:16|1:1>] [--out <path>] [--ask] [--yes] [--json]
  ghostex media audio \"<text>\" [--type voice|effect|music] [--voice <name>] [--language <code>] [--duration <secs>] [--model <provider:model>] [--provider <id>] [--out <path>] [--ask] [--yes] [--json]
  ghostex media models [--kind image|edit|video|audio] [--provider <id>] [--ready] [--refresh] [--json]
  ghostex media status [--json]
  ghostex media history [--kind image|edit|video|audio] [--search <text>] [--limit <n>] [--json]
  ghostex media defaults [--json]
  ghostex media defaults set --kind image|edit|video|audio --primary <provider:model> [--secondary <provider:model|none>] [--video-ask true|false] [--json]
  ghostex media guide

Notes:
  - Keys, models, limits and everything made are kept on one computer, picked in Settings > Media Gen.
  - If no image, edit or audio model is picked yet, Ghostex asks the user in chat which one comes first and which one if that fails, and remembers it.
  - For video, Ghostex shows real model options & prices across OpenRouter, fal.ai, and Google AI Studio unless --model is explicitly passed (or the user picked a video model in Settings).
  - For audio, the text is what a voice reads aloud, or what an effect or music should sound like. A voice takes as long as its text; --duration is for effects and music (Codex: up to 180 seconds).
  - `ghostex media models --kind audio --json` lists each audio model with its voices, languages, lengths and price. Voices are the model's own; copying a real person's voice is not possible.
  - Ghostex asks the user before one costs more than their limit ($0.25 at first), and before each paid one once the day's limit ($5 at first) is reached. The second model, which steps in when the first fails, is held to the same limits.
  - Antigravity (`agy`) and Codex (`codex`) use the user's own plans and cost nothing extra.";

const GUIDE: &str = "Ghostex Media Gen guide

Any agent (Claude, Codex, Antigravity, OpenCode, etc.) can generate images, image edits, video, and sound through `ghostex media`.

1. Generate an image (uses the user's first model, and their second one if that fails):
   ghostex media image \"minimal dark app icon for a terminal\" --out ./icon.png --json
   - If the user hasn't picked image models yet, Ghostex shows a card in the chat with the ones that are ready, remembers their pick, and generates the image.
   - If a paid second model stepped in, the answer says what it cost (`costNote` with --json). Tell the user.

2. Edit an existing image:
   ghostex media edit \"make the background deep navy\" --image ./icon.png --out ./icon-navy.png --json

3. Generate a video:
   ghostex media video \"slow dolly past a glowing dark desk\" --duration 5 --resolution 720p --out ./clip.mp4 --json
   - Video pricing and quality vary widely across OpenRouter, fal.ai, and Google AI Studio. Omit `--model` (or pass `--ask`) so Ghostex shows the user a clickable model + price picker in chat before spending money.
   - To inspect available models and prices first: `ghostex media models --kind video --ready --json`

4. Make sound: a voice reading a text (the default), a sound effect, or music:
   ghostex media audio \"Your build is finished.\" --voice Sarah --out ./done.mp3 --json
   ghostex media audio \"heavy rain on a tin roof, distant thunder\" --type effect --duration 8 --out ./rain.mp3 --json
   ghostex media audio \"calm piano, slow, no drums\" --type music --duration 30 --out ./intro.mp3 --json
   - The model decides between MP3 and WAV: read the saved file's real name from `path` in the answer.
   - Not every model makes all three, and each has its own voices, languages, longest text and lengths: `ghostex media models --kind audio --ready --json` lists them under `sound`.
   - Never ask for the voice of a real person.

5. Check setup, defaults, and gallery:
   ghostex media status --json
   ghostex media history --limit 10 --json

Notes:
- The user's limits apply to every paid picture, video and sound: Ghostex asks them in the chat when one is above. Never tell them to raise a limit.
- Keys are kept encrypted, or in 1Password, and are never shown to agents.
- Everything made from any computer is kept in Media Gen, and also written to `--out` on this computer.
";

fn flag_str(parsed: &ParsedArgs, key: &str) -> Option<String> {
    parsed.flags.0.get(key).and_then(|v| match v {
        FlagValue::Text(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        FlagValue::Bool(_) => None,
    })
}

fn repeated_flag(args: &[String], flag_name: &str) -> Vec<String> {
    let long = format!("--{flag_name}");
    let prefix = format!("--{flag_name}=");
    let mut out = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = &args[idx];
        if arg == &long {
            if let Some(val) = args.get(idx + 1) {
                if !val.trim().is_empty() {
                    out.push(val.trim().to_string());
                }
                idx += 2;
                continue;
            }
        } else if let Some(val) = arg.strip_prefix(&prefix) {
            if !val.trim().is_empty() {
                out.push(val.trim().to_string());
            }
        }
        idx += 1;
    }
    out
}

fn resolve_abs(raw: &str) -> String {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        raw.to_string()
    } else if let Ok(cwd) = env::current_dir() {
        cwd.join(p).to_string_lossy().into_owned()
    } else {
        raw.to_string()
    }
}

fn with_long_timeout(flags: &Flags) -> Flags {
    let mut next = flags.clone();
    if !next.0.contains_key("timeout") && !next.0.contains_key("timeoutMs") {
        next.0.insert(
            "timeoutMs".to_string(),
            FlagValue::Text(GENERATE_TIMEOUT_MS.to_string()),
        );
    }
    next
}

pub fn media_command(args: &[String]) -> CliResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("help");
    let rest = args.get(1..).unwrap_or_default();

    if matches!(sub, "help" | "-h" | "--help")
        || rest.iter().any(|a| matches!(a.as_str(), "-h" | "--help"))
    {
        println!("{USAGE}");
        return Ok(());
    }
    if sub == "guide" {
        print!("{GUIDE}");
        return Ok(());
    }

    let parsed = parse_args(rest);
    let as_json = parsed.flags.truthy("json");

    match sub {
        "image" | "edit" | "video" | "audio" => {
            let prompt = parsed.rest.join(" ").trim().to_string();
            let prompt = if prompt.is_empty() {
                flag_str(&parsed, "prompt").unwrap_or_default()
            } else {
                prompt
            };
            if prompt.is_empty() {
                return Err(CliError::Other(format!(
                    "ghostex media {sub} needs a prompt.\n\n{USAGE}"
                )));
            }

            let mut params = Map::new();
            params.insert("kind".into(), json!(sub));
            params.insert("prompt".into(), json!(prompt));

            if let Some(m) = flag_str(&parsed, "model") {
                params.insert("model".into(), json!(m));
            }
            if let Some(p) = flag_str(&parsed, "provider") {
                params.insert("provider".into(), json!(p));
            }
            if sub == "audio" {
                for (flag, field) in [
                    ("type", "soundType"),
                    ("voice", "voice"),
                    ("language", "language"),
                ] {
                    if let Some(value) = flag_str(&parsed, flag) {
                        params.insert(field.into(), json!(value));
                    }
                }
            }
            if let Some(sz) = flag_str(&parsed, "size") {
                params.insert("size".into(), json!(sz));
            }
            if let Some(asp) = flag_str(&parsed, "aspect") {
                params.insert("aspect".into(), json!(asp));
            }
            if let Some(dur) = parsed.flags.number("duration") {
                params.insert("durationSecs".into(), json!(dur.round().max(1.0) as u32));
            }
            if let Some(res) = flag_str(&parsed, "resolution") {
                params.insert("resolution".into(), json!(res));
            }
            if let Some(out) = flag_str(&parsed, "out") {
                params.insert("outPath".into(), json!(resolve_abs(&out)));
            }
            if parsed.flags.truthy("ask") {
                params.insert("ask".into(), json!(true));
            }
            if parsed.flags.truthy("yes") {
                params.insert("spendApproved".into(), json!(true));
            }

            let images: Vec<String> = repeated_flag(rest, "image")
                .into_iter()
                .map(|p| resolve_abs(&p))
                .collect();
            if !images.is_empty() {
                params.insert("inputImages".into(), json!(images));
            }

            // Pass current Ghostex session env when present so interactive cards show in this chat.
            if let (Ok(pid), Ok(sid)) = (
                env::var("GHOSTEX_PROJECT_ID"),
                env::var("GHOSTEX_SESSION_ID"),
            ) {
                if !pid.trim().is_empty() && !sid.trim().is_empty() {
                    params.insert("projectId".into(), json!(pid.trim()));
                    params.insert("sessionId".into(), json!(sid.trim()));
                }
            }

            let rpc_flags = with_long_timeout(&parsed.flags);
            let answer = call_gxserver_rpc(
                crate::media::GENERATE_MEDIA_ENDPOINT,
                &Value::Object(params),
                &rpc_flags,
            )
            .map_err(|error| match error {
                CliError::Rpc { message, response }
                    if response["error"] == "spendApprovalRequired" =>
                {
                    CliError::Rpc {
                        message: format!(
                            "{message}\nTo go ahead, run it again with `--model <provider:model> --yes`. `ghostex media defaults` lists the models the user picked."
                        ),
                        response,
                    }
                }
                other => other,
            })?;

            if as_json {
                print_json(&answer);
                return Ok(());
            }

            let item = &answer["item"];
            let path = answer["path"]
                .as_str()
                .or_else(|| item["filePath"].as_str())
                .unwrap_or("");
            let provider = item["provider"].as_str().unwrap_or("");
            let model = item["model"].as_str().unwrap_or("");
            let included = item["includedInPlan"].as_bool().unwrap_or(false);
            let cost = item["actualCostUsd"]
                .as_f64()
                .or_else(|| item["estCostUsd"].as_f64())
                .unwrap_or(0.0);
            let cost_str = if included {
                "in the user's plan".to_string()
            } else {
                crate::media::dollars(cost)
            };
            println!("Generated {sub}: {path}");
            println!("Model: {provider}:{model} ({cost_str})");
            if let Some(fb) = item["fallbackFrom"].as_str() {
                println!("The first model couldn't make it: {fb}");
            }
            if let Some(note) = answer["costNote"].as_str() {
                println!("Tell the user what it cost: {note}");
            }
            Ok(())
        }
        "status" => {
            let answer = call_gxserver_rpc(
                crate::media::READ_MEDIA_GEN_ENDPOINT,
                &json!({}),
                &parsed.flags,
            )?;
            if as_json {
                print_json(&answer);
                return Ok(());
            }
            let main_name = answer
                .pointer("/mediaMain/name")
                .and_then(Value::as_str)
                .unwrap_or("this computer");
            let main_state = answer
                .pointer("/mediaMain/state")
                .and_then(Value::as_str)
                .unwrap_or("here");
            let today = answer["todaySpendUsd"].as_f64().unwrap_or(0.0);
            let cap = answer
                .pointer("/config/dailyCapUsd")
                .and_then(Value::as_f64)
                .unwrap_or(5.0);
            let confirm = answer
                .pointer("/config/confirmAboveUsd")
                .and_then(Value::as_f64)
                .unwrap_or(0.25);
            println!("Media Gen (Main computer: {main_name} [{main_state}])");
            println!(
                "Spent today: {} of {}. Asks the user before one above {}, and before each paid one after that.",
                crate::media::dollars(today),
                crate::media::dollars(cap),
                crate::media::dollars(confirm)
            );
            println!("\nServices:");
            if let Some(providers) = answer["providers"].as_array() {
                for p in providers {
                    let label = p["label"].as_str().unwrap_or("");
                    let ready = if p["ready"].as_bool() == Some(true) {
                        "ready"
                    } else {
                        "not ready"
                    };
                    let badge = p["costBadge"].as_str().unwrap_or("");
                    let detail = p["detail"].as_str().unwrap_or("");
                    println!("  - {label}: {ready} ({badge}) — {detail}");
                }
            }
            println!("\nModels:");
            for kind in ["image", "edit", "video", "audio"] {
                let prim = format_model_ref(answer.pointer(&format!("/config/{kind}/primary")));
                let sec = format_model_ref(answer.pointer(&format!("/config/{kind}/secondary")));
                println!("  - {kind}: first={prim}, if that fails={sec}");
            }
            if answer
                .pointer("/config/videoAskBeforePick")
                .and_then(Value::as_bool)
                != Some(false)
            {
                println!("  - video: asks the user each time, with prices");
            }
            Ok(())
        }
        "models" => {
            let mut params = Map::new();
            if let Some(k) = flag_str(&parsed, "kind") {
                params.insert("kind".into(), json!(k));
            }
            if let Some(p) = flag_str(&parsed, "provider") {
                params.insert("provider".into(), json!(p));
            }
            if parsed.flags.truthy("ready") {
                params.insert("onlyReady".into(), json!(true));
            }
            if parsed.flags.truthy("refresh") {
                params.insert("refresh".into(), json!(true));
            }
            let answer = call_gxserver_rpc(
                crate::media::LIST_MEDIA_MODELS_ENDPOINT,
                &Value::Object(params),
                &parsed.flags,
            )?;
            if as_json {
                print_json(&answer);
                return Ok(());
            }
            let models = answer["models"].as_array().cloned().unwrap_or_default();
            if models.is_empty() {
                println!("No matching models found.");
                return Ok(());
            }
            for m in models {
                let spec = m["spec"].as_str().unwrap_or("");
                let price = m["priceLabel"].as_str().unwrap_or("");
                let tier = m["qualityTier"].as_str().unwrap_or("");
                println!("{spec}  |  {price}  |  {tier}");
            }
            Ok(())
        }
        "history" => {
            let mut params = Map::new();
            if let Some(k) = flag_str(&parsed, "kind") {
                params.insert("kind".into(), json!(k));
            }
            if let Some(q) = flag_str(&parsed, "search") {
                params.insert("search".into(), json!(q));
            }
            if let Some(lim) = parsed.flags.number("limit") {
                params.insert("limit".into(), json!(lim.round().max(1.0) as u64));
            }
            let answer = call_gxserver_rpc(
                crate::media::LIST_MEDIA_HISTORY_ENDPOINT,
                &Value::Object(params),
                &parsed.flags,
            )?;
            if as_json {
                print_json(&answer);
                return Ok(());
            }
            let items = answer["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("No Media Gen items yet.");
                return Ok(());
            }
            for item in items {
                let id = item["id"].as_str().unwrap_or("");
                let kind = item["kind"].as_str().unwrap_or("");
                let prov = item["provider"].as_str().unwrap_or("");
                let model = item["model"].as_str().unwrap_or("");
                let comp = item["originComputer"].as_str().unwrap_or("");
                let status = item["status"].as_str().unwrap_or("");
                let prompt: String = item["prompt"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect();
                println!("{id} [{kind} · {status}] {prov}:{model} ({comp}) — {prompt}");
            }
            Ok(())
        }
        "defaults" => {
            if parsed.rest.first().map(String::as_str) == Some("set") {
                let mut params = Map::new();
                if let Some(k) = flag_str(&parsed, "kind") {
                    params.insert("kind".into(), json!(k));
                }
                if let Some(p) = flag_str(&parsed, "primary") {
                    params.insert("primary".into(), json!(p));
                }
                if let Some(s) = flag_str(&parsed, "secondary") {
                    if s.eq_ignore_ascii_case("none") {
                        params.insert("secondary".into(), Value::Null);
                    } else {
                        params.insert("secondary".into(), json!(s));
                    }
                }
                if let Some(va) = flag_str(&parsed, "videoAsk") {
                    params.insert(
                        "videoAskBeforePick".into(),
                        json!(va.eq_ignore_ascii_case("true") || va == "1"),
                    );
                }
                let answer = call_gxserver_rpc(
                    crate::media::SET_MEDIA_GEN_CONFIG_ENDPOINT,
                    &Value::Object(params),
                    &parsed.flags,
                )?;
                if as_json {
                    print_json(&answer);
                } else {
                    println!("Saved.");
                }
                return Ok(());
            }
            let answer = call_gxserver_rpc(
                crate::media::READ_MEDIA_GEN_ENDPOINT,
                &json!({}),
                &parsed.flags,
            )?;
            if as_json {
                print_json(&json!({ "config": answer["config"] }));
                return Ok(());
            }
            for kind in ["image", "edit", "video", "audio"] {
                let prim = format_model_ref(answer.pointer(&format!("/config/{kind}/primary")));
                let sec = format_model_ref(answer.pointer(&format!("/config/{kind}/secondary")));
                println!("{kind}: first={prim}, if that fails={sec}");
            }
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown media subcommand `{other}`.\n\n{USAGE}"
        ))),
    }
}

fn format_model_ref(val: Option<&Value>) -> String {
    let Some(obj) = val.and_then(Value::as_object) else {
        return "not picked, asks the user".to_string();
    };
    let prov = obj.get("provider").and_then(Value::as_str).unwrap_or("");
    let model = obj.get("model").and_then(Value::as_str).unwrap_or("");
    if prov.is_empty() || model.is_empty() {
        "not picked, asks the user".to_string()
    } else {
        format!("{prov}:{model}")
    }
}
