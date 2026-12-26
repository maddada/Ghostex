//! `ghostex cloud run`, `look` and what goes with them: one command of a project on a cloud box while
//! the agent stays here. gxserver does the work (server/src/cloud_boxes/runs/); this prints the
//! command's output as it comes, ends with its exit code and puts the files it brought back in place.

use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::cloud_box::CLOUD_BOXES_ROUTE;
use serde_json::{json, Value};

use super::args::{parse_args, Flags};
use super::output::print_json;
use super::rpc::{self, call_gxserver_rpc, shell_quote, CliError, CliResult};
use super::set_exit_code;

pub(super) const HELP: &str =
    "Run one heavy command of this project on a cloud box; you keep working here.

USAGE
  ghostex cloud run [--get <path>[=<to>]]… [--box <name>] [--on <service>] [--save]
                    [--max <minutes>] [--no-wait] [--with-uncommitted] -- <command>
  ghostex cloud run --follow <run> | --stop <run>
  ghostex cloud look [--url <address>] [--size 1600x1000] [--box <name>] [--on <service>]
                     [--open-within <seconds>] [--with-uncommitted] [steps]
                     [-- <command that opens the app>]
  ghostex cloud runs [--json]
  ghostex cloud drop [--box <name>]
  ghostex cloud keep-here [--off]
  ghostex cloud limit [<dollars>] [--why \"<reason>\"] [--no-wait] [--json]
  ghostex cloud projects [allow | remove] [--json]
  ghostex cloud guide

  run copies the project as it is now (files git ignores, .env files and keys stay here), runs the
  command in the folder you are in and ends with its exit code; 75 means there is no result: it
  could not run there, was stopped, or the box ran out of time, memory or disk.
  --on picks the service: instabox, agent37, boat, or agentbox for a free box in Docker on this
  computer (agentbox:<server> for one on a server the user added to AgentBox).
  look opens an app or a page on the box's own screen, does the steps and brings pictures back.
  Steps, in order: --click x,y --double-click x,y --right-click x,y --move x,y --drag x,y,x,y
  --scroll x,y,lines --type <text> --key <key> --wait <seconds> --shot <name>
  Use your own git worktree. In the project's main folder an agent's run is refused while files
  there aren't committed; --with-uncommitted sends them too.
  keep-here marks the folder you are in: nothing of it is ever sent to a box, whoever asks. Each
  worktree has its own mark and starts without one. Only the user can turn it off (--off).
  The first run in a project asks the user once. `ghostex cloud guide` has the rest.
  limit shows the daily limit and what today cost. More dollars than that shows the user a card with
  your reason; they allow it for today or from now on. After a no, nobody can ask for an hour.

EXAMPLES
  ghostex cloud run -- cargo test --workspace
  ghostex cloud run --get dist -- 'npm ci && npm run build'
  ghostex cloud look --url http://localhost:3000 --shot home -- npm run dev
";

/// The command never ran, or its result was lost.
const NOT_RUN: i32 = 75;
const TAIL_BYTES: u64 = 8 * 1024;

pub(super) fn is_verb(verb: &str) -> bool {
    matches!(
        verb,
        "run" | "look" | "runs" | "drop" | "keep-here" | "limit" | "projects" | "guide" | "purpose"
    )
}

pub(super) fn run(args: &[String]) -> CliResult<()> {
    let own: Vec<&String> = args.iter().take_while(|arg| *arg != "--").collect();
    if own
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        print!("{HELP}");
        return Ok(());
    }
    match args[0].as_str() {
        "run" => run_command(&args[1..]),
        "look" => look(&args[1..]),
        "keep-here" => keep_here(&args[1..]),
        verb => other(verb, &args[1..]),
    }
}

fn call(action: &str, mut params: Value) -> CliResult<Value> {
    params["action"] = json!(action);
    let mut flags = Flags::default();
    flags.insert_text("timeout", "120000");
    call_gxserver_rpc(CLOUD_BOXES_ROUTE, &params, &flags)
}

fn here() -> CliResult<PathBuf> {
    std::env::current_dir().map_err(|_| CliError::Other("This folder is gone.".to_string()))
}

fn wrong(message: impl Into<String>) -> CliError {
    CliError::Other(message.into())
}

/// The words before `--` one by one, and the command after it as shell text.
struct Words {
    before: std::vec::IntoIter<String>,
    command: String,
}

impl Words {
    fn of(args: &[String]) -> Self {
        let cut = args.iter().position(|arg| arg == "--");
        let after = cut.map_or(&[][..], |cut| &args[cut + 1..]);
        Self {
            before: args[..cut.unwrap_or(args.len())].to_vec().into_iter(),
            // One word is shell text (`-- 'a && b'`), several are a command and its arguments.
            command: match after {
                [text] => text.clone(),
                words => words
                    .iter()
                    .map(|word| shell_quote(word))
                    .collect::<Vec<_>>()
                    .join(" "),
            },
        }
    }

    /// The next flag, with the value of `--flag=value`.
    fn flag(&mut self) -> Option<(String, Option<String>)> {
        let word = self.before.next()?;
        Some(match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (word, None),
        })
    }

    fn value(&mut self, flag: &str, given: Option<String>) -> CliResult<String> {
        given
            .or_else(|| self.before.next())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| wrong(format!("{flag} needs a value.\n\n{HELP}")))
    }
}

/// A `--get`: what comes back, and where it goes when not to the same place.
struct Get {
    path: String,
    to: Option<PathBuf>,
}

fn run_command(args: &[String]) -> CliResult<()> {
    let mut words = Words::of(args);
    let (mut get, mut wait) = (Vec::<Get>::new(), true);
    let (mut follow, mut stop) = (None, None);
    let mut params = json!({});
    while let Some((flag, given)) = words.flag() {
        match flag.as_str() {
            "--get" => {
                let value = match given {
                    // `--get=dist=/tmp/dist` and `--get dist=/tmp/dist`.
                    Some(value) => value,
                    None => words.value("--get", None)?,
                };
                let (path, to) = match value.split_once('=') {
                    Some((path, to)) => (path, Some(PathBuf::from(to))),
                    None => (value.as_str(), None),
                };
                let path = path.trim_start_matches("./").trim_end_matches('/');
                get.push(Get {
                    path: path.to_string(),
                    to,
                });
            }
            "--box" => params["boxName"] = json!(words.value("--box", given)?),
            "--on" => params["provider"] = json!(words.value("--on", given)?),
            "--with-uncommitted" => params["withUncommitted"] = json!(true),
            "--save" => params["save"] = json!(true),
            "--no-wait" => wait = false,
            "--max" => params["maxMinutes"] = json!(number("--max", &words.value("--max", given)?)?),
            "--follow" => follow = Some(words.value("--follow", given)?),
            "--stop" => stop = Some(words.value("--stop", given)?),
            other => {
                return Err(wrong(format!(
                    "`ghostex cloud run` has no {other}. Put the command after `--`: ghostex cloud run -- <command>"
                )))
            }
        }
    }
    if let Some(run_id) = stop {
        call("runStop", json!({ "runId": run_id }))?;
        eprintln!("Stopped {run_id}.");
        return Ok(());
    }
    if let Some(run_id) = follow {
        return watch(&run_id, true, &get);
    }
    if words.command.trim().is_empty() {
        return Err(wrong(format!(
            "Put the command after `--`: ghostex cloud run -- <command>\n\n{HELP}"
        )));
    }
    // `-- --help` asks about this command: no program's name begins with a dash.
    if words.command.trim_start().starts_with('-') {
        return Err(wrong(format!(
            "Nothing was sent: {} is a flag, not a command.\n\n{HELP}",
            words.command.trim()
        )));
    }
    params["cwd"] = json!(here()?);
    params["command"] = json!(words.command);
    params["get"] = json!(get.iter().map(|one| &one.path).collect::<Vec<_>>());
    begin(params, wait, &get)
}

fn number(flag: &str, value: &str) -> CliResult<u64> {
    value
        .parse()
        .map_err(|_| wrong(format!("{flag} takes a whole number.")))
}

fn look(args: &[String]) -> CliResult<()> {
    let mut words = Words::of(args);
    let mut params = json!({});
    let mut look = json!({});
    let mut steps = Vec::new();
    while let Some((flag, given)) = words.flag() {
        match flag.as_str() {
            "--url" => look["url"] = json!(words.value("--url", given)?),
            "--size" => look["size"] = json!(words.value("--size", given)?),
            "--open-within" => {
                look["waitSeconds"] = json!(number(
                    "--open-within",
                    &words.value("--open-within", given)?
                )?)
            }
            "--box" => params["boxName"] = json!(words.value("--box", given)?),
            "--on" => params["provider"] = json!(words.value("--on", given)?),
            "--with-uncommitted" => params["withUncommitted"] = json!(true),
            "--click" | "--double-click" | "--right-click" | "--move" | "--drag" | "--scroll"
            | "--type" | "--key" | "--wait" | "--shot" => {
                let value = words.value(&flag, given)?;
                steps.push(format!("{}:{value}", &flag[2..]));
            }
            other => {
                return Err(wrong(format!(
                    "`ghostex cloud look` has no {other}.\n\n{HELP}"
                )))
            }
        }
    }
    let command = words.command.trim_start();
    if command.starts_with('-') || (command.is_empty() && steps.is_empty() && look["url"].is_null())
    {
        return Err(wrong(format!(
            "Say what to look at: a command that opens an app after `--`, --url, or a step such as --shot.\n\n{HELP}"
        )));
    }
    look["steps"] = json!(steps);
    params["look"] = look;
    params["cwd"] = json!(here()?);
    params["command"] = json!(words.command);
    begin(params, true, &[])
}

fn keep_here(args: &[String]) -> CliResult<()> {
    let on = match args {
        [] => true,
        [flag] if flag == "--off" => false,
        _ => {
            return Err(wrong(
                "`ghostex cloud keep-here` marks the folder you are in and takes only --off.",
            ))
        }
    };
    let result = call("runKeepHere", json!({ "cwd": here()?, "on": on }))?;
    let folder = result["folder"].as_str().unwrap_or("This folder");
    if on {
        println!("{folder} is never sent to a Cloud Box from now on, nor any folder in it. Other worktrees of the project have their own mark.");
    } else if let Some(around) = result["keptBy"].as_str() {
        println!(
            "The mark of {folder} is off, but {around} around it has one, so it still stays here."
        );
    } else {
        println!("{folder} may go to a Cloud Box again.");
    }
    if on
        && result["boxes"]
            .as_array()
            .is_some_and(|boxes| !boxes.is_empty())
    {
        println!("A box still has files of it from before. `ghostex cloud drop` deletes that box.");
    }
    Ok(())
}

fn begin(params: Value, wait: bool, get: &[Get]) -> CliResult<()> {
    let started = match call("runStart", params) {
        Ok(started) => started,
        Err(error) => return not_run(&error),
    };
    let run_id = started["runId"].as_str().unwrap_or_default().to_string();
    if !wait {
        println!("Run {run_id} started. It goes on by itself; its output and result: ghostex cloud run --follow {run_id}");
        return Ok(());
    }
    eprintln!("Run {run_id}. If this command ends first, the run goes on: ghostex cloud run --follow {run_id}");
    watch(&run_id, false, get)
}

/// The caller tells a command that failed from one that never ran by the exit code.
fn not_run(error: &CliError) -> CliResult<()> {
    eprintln!("cloud: {error}");
    set_exit_code(NOT_RUN);
    Ok(())
}

/// Prints the run's output until it ends, then its result, and takes over its exit code.
fn watch(run_id: &str, tail: bool, get: &[Get]) -> CliResult<()> {
    let mut params = json!({ "runId": run_id, "offset": 0, "steps": 0, "waitMs": 15_000 });
    if tail {
        params["tailBytes"] = json!(TAIL_BYTES);
    }
    let mut lost: Option<Instant> = None;
    let run = loop {
        let news = match call("runRead", params.clone()) {
            Ok(news) => news,
            // Ghostex restarts in seconds, and the run goes on meanwhile.
            Err(CliError::Connection(_) | CliError::Timeout { .. })
                if lost.is_none_or(|since| since.elapsed() < Duration::from_secs(120)) =>
            {
                lost.get_or_insert_with(Instant::now);
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(error) => return not_run(&error),
        };
        lost = None;
        for step in news["steps"].as_array().into_iter().flatten() {
            eprintln!("cloud: {}", step.as_str().unwrap_or_default());
        }
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(news["text"].as_str().unwrap_or_default().as_bytes());
        let _ = out.flush();
        params["offset"] = news["offset"].clone();
        params["steps"] = news["stepCount"].clone();
        if let Some(params) = params.as_object_mut() {
            params.remove("tailBytes");
        }
        if news["done"] == true {
            break news;
        }
    };
    finish(run_id, &run, get)
}

fn finish(run_id: &str, run: &Value, get: &[Get]) -> CliResult<()> {
    let why = run["why"].as_str();
    let box_label = run["box"].as_str().unwrap_or("the box");
    let code = run["exitCode"].as_i64();
    if let (None, Some(why)) = (code, why.filter(|why| why.contains(' '))) {
        eprintln!("cloud: {run_id} has no result. {why}");
        set_exit_code(NOT_RUN);
        return Ok(());
    }
    let ended = match (code, why) {
        (Some(code), None) => format!("exit code {code}"),
        (Some(_), Some("memory")) => {
            "the box ran out of memory and ended it. This says nothing about the code; run it with fewer parallel jobs".to_string()
        }
        (Some(_), Some("disk")) => {
            "the box's disk is full. This says nothing about the code; `ghostex cloud drop` gives the next run a fresh box".to_string()
        }
        (Some(_), Some("late")) => "it ran past its time limit (--max <minutes>)".to_string(),
        (_, Some("limit")) => "the daily limit was reached, so Ghostex stopped it".to_string(),
        (_, Some("stopped")) => "it was stopped".to_string(),
        (_, Some(why)) => why.to_string(),
        (None, None) => "it ended without a result".to_string(),
    };
    let ran = code.is_some() && why.is_none();
    let mut brought = 0;
    if run["look"] == true {
        for file in run["files"].as_array().into_iter().flatten() {
            println!("Picture: {}", file.as_str().unwrap_or_default());
        }
    } else {
        brought = put_files(run, get)?;
    }
    let usd = run["runUsd"].as_f64().unwrap_or(0.0);
    let today = format!(
        "(today ${:.2} of ${:.2})",
        run["todayUsd"].as_f64().unwrap_or(0.0),
        run["limitUsd"].as_f64().unwrap_or(0.0)
    );
    let cost = match run["price"].as_str() {
        // AgentBox: free here, unknown on a server of the user's.
        Some(price) => price.to_string(),
        None if usd < 0.01 => format!("less than $0.01 {today}"),
        None => format!("about ${usd:.2} {today}"),
    };
    let mut line = format!(
        "cloud: {run_id} on {box_label}: {ended}, {}, {cost}.",
        duration(run["seconds"].as_i64().unwrap_or(0)),
    );
    if brought > 0 {
        let files = if brought == 1 { "file" } else { "files" };
        line.push_str(&format!(" {brought} {files} came back."));
    }
    line.push_str(&format!(
        " {}: {}",
        if run["logCut"] == true {
            "Its output, not all of it"
        } else {
            "Whole output"
        },
        run["logPath"].as_str().unwrap_or("-")
    ));
    eprintln!("{line}");
    set_exit_code(if ran {
        code.and_then(|code| i32::try_from(code).ok()).unwrap_or(1)
    } else {
        NOT_RUN
    });
    Ok(())
}

fn duration(seconds: i64) -> String {
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

/// Copies what came back from Ghostex's folder to where the caller wants it. This process does it,
/// not gxserver, so nothing is written that the caller itself may not write.
fn put_files(run: &Value, get: &[Get]) -> CliResult<usize> {
    let from = PathBuf::from(run["filesDir"].as_str().unwrap_or_default());
    let worktree = PathBuf::from(run["worktree"].as_str().unwrap_or_default());
    let home = worktree.join(run["folder"].as_str().unwrap_or_default());
    let mut count = 0;
    for file in run["files"].as_array().into_iter().flatten() {
        let file = file.as_str().unwrap_or_default();
        let plain = |part| matches!(part, Component::Normal(_));
        if file.is_empty()
            || !file.split('/').all(|part| !part.is_empty())
            || !Path::new(file).components().all(plain)
        {
            return Err(wrong(format!(
                "The box sent a file with the name {file:?}, which can't be put here."
            )));
        }
        let wanted = get.iter().find_map(|one| {
            let to = one.to.as_ref()?;
            let rest = file.strip_prefix(one.path.as_str())?;
            match rest.strip_prefix('/') {
                Some(rest) => Some(to.join(rest)),
                None if !rest.is_empty() => None,
                // One file: into the folder that is there, as `cp` does.
                None if to.is_dir() => Some(to.join(Path::new(file).file_name()?)),
                None => Some(to.clone()),
            }
        });
        let to = match wanted {
            Some(to) => to,
            None => {
                let to = home.join(file);
                // A link among the project's own folders may lead out of it.
                if !stays_in(&to, &worktree) {
                    return Err(wrong(format!(
                        "{file} would land outside the project, through a link. The files are in {}. Say where one goes with --get {file}=<to>.",
                        from.display()
                    )));
                }
                to
            }
        };
        let put = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| replace(&from.join(file), &to));
        put.map_err(|error| {
            wrong(format!(
                "Couldn't write {}: {error}. The files are in {}.",
                to.display(),
                from.display()
            ))
        })?;
        count += 1;
    }
    Ok(count)
}

/// Whether the nearest folder above `to` that is there lies in `folder`, links followed.
fn stays_in(to: &Path, folder: &Path) -> bool {
    let above = to.ancestors().skip(1);
    let there = above.filter_map(|path| path.canonicalize().ok()).next();
    matches!((there, folder.canonicalize()), (Some(there), Ok(folder)) if there.starts_with(&folder))
}

/// Puts a copy of `from` in the place of `to`, which stays as it was until the whole copy is there. A
/// program that runs can't be written over, only replaced.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".ghostex-{}", std::process::id()));
    let beside = to.with_file_name(name);
    let put = std::fs::copy(from, &beside).and_then(|_| std::fs::rename(&beside, to));
    if put.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    put
}

/// `runLimit`. A higher limit waits for the user's card, and gxserver raises it as they click, also
/// when this command has ended by then. The second part of the answer: whether they just allowed it.
fn ask_for_limit(params: Value, no_wait: bool) -> CliResult<(Value, bool)> {
    let mut flags = Flags::default();
    flags.insert_text("timeout", "120000");
    flags.insert_text("no-wait", "true");
    let mut body = params;
    body["action"] = json!("runLimit");
    let target = rpc::resolve_gxserver_server_target(&flags, &body)?;
    match rpc::request_gxserver_rpc(&target, CLOUD_BOXES_ROUTE, &body, &flags) {
        Err(CliError::Rpc { message, response })
            if response["error"] == ghostex_gx_protocol::approval::APPROVAL_REQUIRED_ERROR =>
        {
            if no_wait {
                return Err(wrong(
                    "The user has the card. The limit rises when they allow it; `ghostex cloud limit` shows it.",
                ));
            }
            rpc::wait_for_approval(&target, &message, &response, &flags)?;
            Ok((call("runLimit", json!({}))?, true))
        }
        other => Ok((other?, false)),
    }
}

fn other(verb: &str, args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let first = parsed.rest.first().map(String::as_str);
    let json_output = parsed.flags.contains("json");
    // A mistyped word must not delete a box or change anything.
    let (words, flags): (usize, &[&str]) = match verb {
        "drop" => (0, &["box"]),
        "limit" => (1, &["why", "noWait", "json"]),
        "projects" => (1, &["json"]),
        "purpose" => (2, &[]),
        "runs" => (0, &["json"]),
        _ => (0, &[]),
    };
    super::cloud_cli::check_words(&format!("cloud {verb}"), &parsed, words, flags)?;
    let result = match verb {
        "guide" => {
            let result = call("runGuide", json!({ "cwd": here()? }))?;
            println!("{}", result["text"].as_str().unwrap_or_default().trim_end());
            return Ok(());
        }
        "purpose" => {
            let (Some(provider), Some(words)) = (first, parsed.rest.get(1)) else {
                return Err(wrong(
                    "Say which service and what its key is for: ghostex cloud purpose instabox \"<what for>\"",
                ));
            };
            call(
                "runPurpose",
                json!({ "provider": provider, "purpose": words }),
            )?;
            println!("Saved. Agents see what it is for.");
            return Ok(());
        }
        "limit" => {
            let mut params = json!({});
            if let Some(usd) = first {
                let usd = usd
                    .trim_start_matches('$')
                    .parse::<f64>()
                    .map_err(|_| wrong("Give the daily limit in dollars, such as 20."))?;
                let now = call("runLimit", json!({}))?["limitUsd"].as_f64();
                params["usd"] = json!(usd);
                params["raise"] = json!(now.is_some_and(|now| usd > now));
                params["why"] = json!(parsed.flags.string_value("why"));
            }
            let (result, allowed) = ask_for_limit(params, parsed.flags.contains("noWait"))?;
            if !json_output {
                let usd = |key: &str| result[key].as_f64().unwrap_or(0.0);
                println!(
                    "{}Cloud boxes cost ${:.2} today, of ${:.2} {}.",
                    if allowed { "The user allowed it. " } else { "" },
                    usd("todayUsd"),
                    usd("limitUsd"),
                    if result["keptUsd"] != result["limitUsd"] {
                        format!("for today (${:.2} on other days)", usd("keptUsd"))
                    } else {
                        "a day".to_string()
                    }
                );
                return Ok(());
            }
            result
        }
        "drop" => {
            let result = call(
                "runDrop",
                json!({ "cwd": here()?, "boxName": parsed.flags.string_value("box") }),
            )?;
            let names: Vec<&str> = result["dropped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if names.is_empty() {
                println!("This folder has no box.");
            } else {
                println!("Deleted: {}.", names.join(", "));
            }
            return Ok(());
        }
        "projects" => {
            let mut params = json!({ "cwd": here()? });
            match first {
                Some("allow") => params["allowed"] = json!(true),
                Some("remove") => params["allowed"] = json!(false),
                Some(other) => {
                    return Err(wrong(format!(
                        "`ghostex cloud projects` takes allow or remove, not {other}."
                    )))
                }
                None => {}
            }
            let result = call("runProject", params)?;
            if !json_output {
                let rows = result["projects"].as_array().cloned().unwrap_or_default();
                if rows.is_empty() {
                    println!("No project uses cloud boxes yet.");
                }
                for row in rows {
                    println!(
                        "{}\t{}",
                        row["name"].as_str().unwrap_or("-"),
                        row["folder"].as_str().unwrap_or("-")
                    );
                }
                return Ok(());
            }
            result
        }
        _ => {
            let result = call("runs", json!({}))?;
            if !json_output {
                print_runs(&result);
                return Ok(());
            }
            result
        }
    };
    print_json(&result);
    Ok(())
}

fn print_runs(result: &Value) {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or("-").to_string();
    println!("BOX\tON\tPROJECT\tWORKING ON\tFOLDER");
    for row in result["boxes"].as_array().into_iter().flatten() {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            text(row, "name"),
            text(row, "label"),
            text(row, "project"),
            row["runId"].as_str().unwrap_or("nothing"),
            text(row, "worktree"),
        );
    }
    println!("\nRUN\tRESULT\tTOOK\tPROJECT\tBOX\tCOMMAND");
    for row in result["runs"].as_array().into_iter().flatten() {
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            text(row, "runId"),
            match (
                row["state"].as_str(),
                row["exitCode"].as_i64(),
                row["why"].as_str()
            ) {
                (Some("ended"), Some(code), None) => format!("exit {code}"),
                (
                    Some("ended"),
                    _,
                    Some(why @ ("memory" | "disk" | "late" | "stopped" | "limit")),
                ) => why.to_string(),
                (Some("ended"), ..) => "not run".to_string(),
                _ => "running".to_string(),
            },
            duration(row["seconds"].as_i64().unwrap_or(0)),
            text(row, "project"),
            text(row, "box"),
            text(row, "command"),
        );
    }
    println!(
        "\nToday: ${:.2} of ${:.2}.",
        result["todayUsd"].as_f64().unwrap_or(0.0),
        result["limitUsd"].as_f64().unwrap_or(0.0)
    );
}
