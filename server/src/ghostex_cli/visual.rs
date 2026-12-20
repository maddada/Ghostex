//! `ghostex visual`: draw a ```visual block to a PNG so an agent can look at it before replying
//! (`check`), write a Live page from a short spec (`build`, visual_page_build.rs), write a page as
//! an exported page (`export`, visual_export.rs), and print the guide (`guide`, visual_guide.rs).
//!
//! CDXC:SessionChat 2026-10-06 SEE-ALSO:
//! The block is laid out by packages/gx-visual, the same crate every chat client draws with (apps/desktop/src/app/native_chat/visual.rs, apps/mobile/app/src/chat/native/transcript/VisualBlock.tsx), so the check shows what the reader will see. server/src/ghostex_cli/visual_guide.md tells agents to run it.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::Read,
    path::PathBuf,
    sync::Arc,
};

use ghostex_gx_visual::{render, scene_to_svg, Theme, Visual, MAX_SOURCE_BYTES};

use crate::ghostex_cli::rpc::{CliError, CliResult};
use crate::ghostex_cli::{skills, usage, visual_page_check};

const DEFAULT_WIDTH: f32 = 640.0;
/// The families the PNG's text is set in; the chat draws with its own font, so these only need to
/// be ones every machine has.
const FONT_FAMILY: &str = "Segoe UI, Helvetica Neue, Helvetica, Arial, DejaVu Sans, sans-serif";
/// Margin around the drawing in the PNG, in scene units.
const MARGIN: f32 = 16.0;
const PIXEL_RATIO: f32 = 2.0;

pub fn visual_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("help");
    let rest = args.get(1..).unwrap_or_default();
    match subcommand {
        "help" | "-h" | "--help" => {
            println!("{}", usage::visuals_usage());
            Ok(())
        }
        "check" => check_command(rest),
        "build" => crate::ghostex_cli::visual_page_build::build_command(rest),
        "export" => crate::ghostex_cli::visual_export::export_command(rest),
        "install-skill" => skills::install_visuals_skill_command(rest),
        "guide" => crate::ghostex_cli::visual_guide::guide_command(rest),
        "boosts" | "boost" => crate::ghostex_cli::visual_guide::boosts_command(rest),
        other => Err(CliError::Other(format!(
            "Unknown visual command: {other}\n\n{}",
            usage::visuals_usage()
        ))),
    }
}

struct CheckOptions {
    file: String,
    /// `None` when `--width` was not given: a block is drawn at [`DEFAULT_WIDTH`], a page is
    /// checked at a phone's width and a computer's.
    width: Option<f32>,
    /// `--text-scale P` (a percent): a page's text drawn larger, the way a phone's font size
    /// setting does. Pages only.
    text_scale: Option<f64>,
    light: bool,
    out: Option<PathBuf>,
    approved_folder: Option<String>,
    /// `--screens`: also check every named screen of the page's working example. Pages only.
    screens: bool,
}

fn parse_check(args: &[String]) -> CliResult<Option<CheckOptions>> {
    let mut file: Option<String> = None;
    let mut width = None;
    let mut text_scale = None;
    let mut light = false;
    let mut screens = false;
    let mut out = None;
    let mut approved_folder = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let value = |index: usize| {
            args.get(index + 1)
                .cloned()
                .ok_or_else(|| CliError::Other(format!("{arg} needs a value.")))
        };
        match arg {
            "-h" | "--help" => return Ok(None),
            "--light" => light = true,
            "--screens" => screens = true,
            "--dark" => light = false,
            "--width" => {
                let text = value(index)?;
                width = text
                    .parse::<f32>()
                    .ok()
                    .filter(|width| width.is_finite() && *width > 0.0)
                    .ok_or_else(|| {
                        CliError::Other(format!("--width takes a number, not {text:?}."))
                    })
                    .map(Some)?;
                index += 1;
            }
            "--text-scale" => {
                let text = value(index)?;
                text_scale = text
                    .trim_end_matches('%')
                    .parse::<f64>()
                    .ok()
                    .filter(|percent| percent.is_finite() && (50.0..=300.0).contains(percent))
                    .ok_or_else(|| {
                        CliError::Other(format!(
                            "--text-scale takes a percent from 50 to 300 (130 for large text), not {text:?}."
                        ))
                    })
                    .map(|percent| Some(percent / 100.0))?;
                index += 1;
            }
            // Appended by gxserver only for a folder-scoped approval. Older CLIs
            // reject the unknown flag before writing anything.
            "--new-png-in" => {
                approved_folder = Some(value(index)?);
                index += 1;
            }
            "--out" => {
                out = Some(PathBuf::from(value(index)?));
                index += 1;
            }
            flag if flag.starts_with("--") => {
                return Err(CliError::Other(format!("Unknown option {flag}.")));
            }
            path => {
                if file.replace(path.to_string()).is_some() {
                    return Err(CliError::Other(
                        "visual check takes one file (or - for stdin).".to_string(),
                    ));
                }
            }
        }
        index += 1;
    }
    let file = file.ok_or_else(|| {
        CliError::Other(
            "visual check needs the block's JSON or a page: ghostex visual check <file.json|-|page.html> [--width N] [--text-scale P] [--light] [--out file.png]"
                .to_string(),
        )
    })?;
    Ok(Some(CheckOptions {
        file,
        width,
        text_scale,
        light,
        out,
        approved_folder,
        screens,
    }))
}

/// The block's text, and whether it came fenced as ```questions.
fn read_source(file: &str) -> CliResult<(String, bool)> {
    let mut bytes = Vec::new();
    let limit = MAX_SOURCE_BYTES as u64 + 1;
    if file == "-" {
        std::io::stdin()
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::Other(format!("Could not read stdin: {error}")))?;
    } else {
        super::named_files::open(std::path::Path::new(file))
            .and_then(|handle| handle.take(limit).read_to_end(&mut bytes))
            .map_err(|error| CliError::Other(format!("Could not read {file}: {error}")))?;
    }
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(CliError::Other(format!(
            "The block is over {} KiB; inline fewer rows.",
            MAX_SOURCE_BYTES / 1024
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| CliError::Other("The block is not UTF-8 text.".to_string()))?;
    let questions = text
        .trim_start()
        .lines()
        .next()
        .and_then(|line| {
            line.trim()
                .strip_prefix("```")
                .or(line.trim().strip_prefix("~~~"))
        })
        .is_some_and(|language| {
            ghostex_gx_visual::questions::is_questions_language(
                language.trim_start_matches(['`', '~']),
            )
        });
    Ok((strip_fence(&text), questions))
}

/// The block's JSON, accepting the whole fenced block as an agent would paste it into a reply.
fn strip_fence(text: &str) -> String {
    let trimmed = text.trim();
    if !trimmed.starts_with("```") && !trimmed.starts_with("~~~") {
        return trimmed.to_string();
    }
    let mut lines = trimmed.lines().collect::<Vec<_>>();
    lines.remove(0);
    if lines.last().is_some_and(|line| {
        line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")
    }) {
        lines.pop();
    }
    lines.join("\n")
}

fn fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    let mut db = resvg::usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
}

/// The SVG painted over the theme's background with a margin, at twice its size.
fn rasterize(svg: &str, width: f32, height: f32, theme: &Theme) -> CliResult<Vec<u8>> {
    let options = resvg::usvg::Options {
        fontdb: fontdb(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options)
        .map_err(|error| CliError::Other(format!("The drawing could not be read back: {error}")))?;
    let device_width = ((width + MARGIN * 2.0) * PIXEL_RATIO).ceil().max(1.0) as u32;
    let device_height = ((height + MARGIN * 2.0) * PIXEL_RATIO).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(device_width, device_height)
        .ok_or_else(|| CliError::Other("The drawing is too large to paint.".to_string()))?;
    let background = theme.background;
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(
        background.r,
        background.g,
        background.b,
        255,
    ));
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(PIXEL_RATIO, PIXEL_RATIO)
            .pre_translate(MARGIN, MARGIN),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| CliError::Other(format!("The PNG could not be written: {error}")))
}

fn default_out(source: &str, options: &CheckOptions) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    options.width.map(f32::to_bits).hash(&mut hasher);
    options.light.hash(&mut hasher);
    let _ = crate::storage_cleanup::prune_visual_checks(std::time::SystemTime::now());
    crate::storage_cleanup::visual_checks_dir().join(format!("check-{:016x}.png", hasher.finish()))
}

/// The form a ```questions block describes, with the near-misses the chat read past, when the
/// source is one: fenced as ```questions, or JSON shaped like one
/// (`ghostex_gx_visual::questions::looks_like_questions`), so a list of questions or a lone
/// question gets what the chat shows for it rather than a visual's error.
fn question_form(
    source: &str,
    fenced_as_questions: bool,
) -> Option<(ghostex_gx_visual::questions::QuestionForm, Vec<String>)> {
    (fenced_as_questions || ghostex_gx_visual::questions::looks_like_questions(source))
        .then(|| ghostex_gx_visual::questions::check_form(source))
}

/// What the chat will show for a questions block, or the problem that stops it.
fn report_question_form(
    form: &ghostex_gx_visual::questions::QuestionForm,
    mended: &[String],
) -> CliResult<()> {
    if !form.error.is_empty() {
        return Err(CliError::Other(format!(
            "The questions block can't be shown: {}\nThe shape is {{\"questions\": [{{\"tag\": \"Q1\", \"title\": \"…\", \"choices\": [{{\"label\": \"…\", \"recommended\": true}}, \"…\"]}}]}}; see `ghostex visual --help`.",
            form.error
        )));
    }
    if !mended.is_empty() {
        println!("The chat shows it, but write it the standard way (other Ghostex versions may not read it):");
        for fix in mended {
            println!("- {fix}");
        }
    }
    if !form.withdraw.is_empty() {
        println!(
            "Withdraws {}: they no longer count as unanswered.",
            form.withdraw.join(", ")
        );
    }
    if form.is_withdrawal() {
        return Ok(());
    }
    let mut guard_errors = Vec::new();
    for (index, question) in form.questions.iter().enumerate() {
        if let Some(refusal) =
            crate::coordinators::form_question_refusal(&question.title, &question.detail)
        {
            let label = if question.tag.is_empty() {
                format!("Question {}", index + 1)
            } else {
                question.tag.clone()
            };
            guard_errors.push(format!("{label} (\"{}\"): {refusal}", question.title));
        }
    }
    if !guard_errors.is_empty() {
        return Err(CliError::Other(guard_errors.join("\n\n")));
    }
    println!(
        "A Ghostex form, \"{}\", with {} question{}:",
        form.title,
        form.questions.len(),
        if form.questions.len() == 1 { "" } else { "s" }
    );
    for question in &form.questions {
        let kind = if question.text {
            "a text answer".to_string()
        } else {
            format!(
                "{} {} choice{} (or custom answer)",
                question.choices.len(),
                if question.multiple {
                    "multi-pick"
                } else {
                    "single-pick"
                },
                if question.choices.len() == 1 { "" } else { "s" },
            )
        };
        let tag = if question.tag.is_empty() {
            String::new()
        } else {
            format!("{}: ", question.tag)
        };
        // What the form opens with picked (`FormQuestion::preselected`): Send with no change sends it.
        let opens: Vec<&str> = question
            .preselected()
            .iter()
            .filter_map(|index| question.choices.get(*index as usize))
            .map(|choice| choice.label.as_str())
            .collect();
        let opens = if opens.is_empty() {
            String::new()
        } else {
            format!("; opens with \"{}\" picked", opens.join("\", \""))
        };
        println!(
            "- {tag}{} (answer key \"{}\"): {kind}{opens}",
            question.title, question.key
        );
        let recommended = question
            .choices
            .iter()
            .filter(|choice| choice.recommended)
            .count();
        if !question.multiple && !question.text && recommended > 1 {
            println!(
                "  Warning: this single-pick question marks {recommended} choices recommended and only the first opens picked; mark exactly one."
            );
        }
    }
    if ghostex_gx_visual::questions::takes_notes(form) {
        println!(
            "- then a notes box for anything else (answer key \"{}\", only when filled in)",
            ghostex_gx_visual::questions::notes_key(form)
        );
    }
    println!(
        "A question the reader leaves blank arrives as \"{}\" (skipped: move on, and don't ask it again unless it blocks the work).",
        ghostex_gx_visual::questions::SKIPPED
    );
    Ok(())
}

/// Warns about each of the form's tags the calling session's chat (or its coordinator's work items)
/// already used: a tag means one question, and the agent may have lost count (a context
/// compaction). Says nothing outside an agent session or when gxserver cannot be asked.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// Issue #579: a coordinator reused tags it had already asked and the user had answered, `visual check` passed, and the reused questions drew as answered, so neither side knew the work had stopped. The chat now treats a reused tag as a new question (gx-chat-core's `asks_alike`), and the check names the reuse and the next free tag (server/src/session_chat_open_questions.rs `read_question_tags`).
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A form or page tag that a work item's own ask (or a Needs you to-do) already holds is an error,
/// not a warning: its answer would read as the answer to that other question (W1026's Q4846 was
/// settled by a Live page's answer). A thread's check reads its coordinator's tags, where the
/// coordinator shows its forms and pages.
fn warn_reused_tags(form: &ghostex_gx_visual::questions::QuestionForm) -> CliResult<()> {
    let asked: Vec<&str> = form
        .questions
        .iter()
        .map(|question| question.tag.as_str())
        .filter(|tag| !tag.is_empty())
        .collect();
    if asked.is_empty() {
        return Ok(());
    }
    let Ok(Some(caller)) = crate::ghostex_cli::agents::identity::agent_caller() else {
        return Ok(());
    };
    let Ok(flags) = crate::ghostex_cli::agents::inventory_flags(
        &crate::ghostex_cli::args::Flags::default(),
        crate::ghostex_cli::agents::text(&caller, "globalRef"),
    ) else {
        return Ok(());
    };
    let conversation = super::coordinator::asking_conversation(caller, &flags);
    let Ok(used) = crate::ghostex_cli::rpc::call_gxserver_rpc(
        "/api/readSessionChatQuestionTags",
        &serde_json::json!({
            "projectId": conversation["projectId"],
            "sessionId": conversation["sessionId"],
        }),
        &flags,
    ) else {
        return Ok(());
    };
    let entries = used["tags"].as_array().cloned().unwrap_or_default();
    let mut taken: Vec<String> = Vec::new();
    let mut reused: Vec<String> = Vec::new();
    for tag in &asked {
        let Some(entry) = entries.iter().find(|entry| {
            entry["tag"]
                .as_str()
                .is_some_and(|known| known.eq_ignore_ascii_case(tag))
        }) else {
            continue;
        };
        match (entry["where"].as_str(), entry["settled"].as_bool()) {
            (Some("board"), _) => taken.push(format!("{tag} (a work item's own question)")),
            (Some("todo"), _) => taken.push(format!("{tag} (a Needs you to-do)")),
            (_, Some(true)) => reused.push(format!("{tag} (asked and settled)")),
            _ => reused.push(format!("{tag} (asked and still open)")),
        }
    }
    let next = used["next"].as_str().unwrap_or("the next free tag");
    if !taken.is_empty() {
        return Err(CliError::Other(format!(
            "This conversation already gave {} to another question, and an answer here would settle that one. Give each a new tag, starting at {next} (`ghostex coordinator next-tag`).",
            taken.join(", ")
        )));
    }
    if !reused.is_empty() {
        println!(
            "Warning: this conversation already used {}. A tag means one question: give a new question a new tag, starting at {next} (`ghostex coordinator next-tag` in a coordinator). Keep an old tag only to ask that same question again.",
            reused.join(", "),
        );
    }
    Ok(())
}

fn check_command(args: &[String]) -> CliResult<()> {
    let Some(options) = parse_check(args)? else {
        println!("{}", usage::visuals_usage());
        return Ok(());
    };
    if visual_page_check::is_page_file(&options.file) {
        return visual_page_check::check_page_command(
            &options.file,
            options.width.map(|width| width.round().max(1.0) as u32),
            options.text_scale,
            options.light,
            options.out,
            options.screens,
            options.approved_folder.as_deref(),
        );
    }
    let (source, fenced_as_questions) = read_source(&options.file)?;
    let theme = if options.light {
        Theme::light()
    } else {
        Theme::dark()
    };
    if let Some((form, mended)) = question_form(&source, fenced_as_questions) {
        report_question_form(&form, &mended)?;
        for warning in super::visual_choice_mix::form_warnings(&form) {
            println!("Warning: {warning}");
        }
        return warn_reused_tags(&form);
    }
    let visual = render(&source, options.width.unwrap_or(DEFAULT_WIDTH), &theme)
        .map_err(|message| CliError::Other(format!("The block can't be drawn: {message}")))?;
    let scene = match visual {
        Visual::Page(page) => {
            println!(
                "This block is a page card: \"{}\", which opens {}",
                page.title, page.url
            );
            return Ok(());
        }
        Visual::Drawing(scene) => scene,
    };
    let svg = scene_to_svg(&scene, FONT_FAMILY);
    let png = rasterize(&svg, scene.width, scene.height, &theme)?;
    let out = options
        .out
        .clone()
        .unwrap_or_else(|| default_out(&source, &options));
    crate::ghostex_tools::screenshot::write(&out, &png, options.approved_folder.as_deref())
        .map_err(|error| CliError::Other(format!("Could not write {}: {error}", out.display())))?;
    println!(
        "Drew {} at {}×{} ({} hover regions, {} theme): {}",
        scene
            .title
            .as_deref()
            .map_or_else(|| "the block".to_string(), |title| format!("\"{title}\"")),
        scene.width.round(),
        scene.height.round(),
        scene.regions.len(),
        if options.light { "light" } else { "dark" },
        out.display()
    );
    Ok(())
}

#[cfg(unix)]
/// Require one unambiguous output, parsed just as it will be for execution.
pub(crate) fn check_output(args: &[String]) -> Option<usize> {
    let options = parse_check(args).ok()??;
    let mut indices = args.iter().enumerate().filter(|(_, arg)| *arg == "--out");
    let index = indices.next()?.0 + 1;
    (indices.next().is_none()
        && options.approved_folder.is_none()
        && options.out?.to_str()? == args.get(index)?)
    .then_some(index)
}
