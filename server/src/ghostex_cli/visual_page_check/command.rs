//! `ghostex visual check`.

use super::*;

/// Whether `ghostex visual check` was given a page rather than a block's JSON.
pub fn is_page_file(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

/// `ghostex visual check <page.html> [--width N] [--text-scale P] [--light] [--screens] [--out file.png]`.
/// Ends with an error when anything overflows or overlaps, so a script can rely on it.
pub fn check_page_command(
    file: &str,
    width: Option<u32>,
    text_scale: Option<f64>,
    light: bool,
    out: Option<PathBuf>,
    screens: bool,
    approved_folder: Option<&str>,
) -> CliResult<()> {
    let path = absolute(file);
    let runs: Vec<(u32, f64)> = match (width, text_scale) {
        (Some(width), scale) => vec![(width, scale.unwrap_or(1.0))],
        (None, Some(scale)) => [
            PHONE_WIDTH,
            SMALL_TABLET_WIDTH,
            FOLDABLE_WIDTH,
            DESKTOP_WIDTH,
        ]
        .into_iter()
        .map(|width| (width, scale))
        .collect(),
        (None, None) => DEFAULT_CHECKS.to_vec(),
    };
    let source = super::named_files::read_to_string(&path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    // First, since every other finding would be about both copies.
    if let Some(refusal) = crate::visual_pages::doubled_page_refusal(&source) {
        return Err(CliError::Other(refusal));
    }
    let base_dir = path.parent().unwrap_or(Path::new("/"));
    let named_screens = if screens {
        let names = example_screens(&source);
        if names.is_empty() {
            return Err(CliError::Other(
                "--screens checks the named screens of a working example, and this page has none: add `<gx-example screens=\"First, Second\">` around the example (or `\"screens\"` in a `ghostex visual build` example)."
                    .to_string(),
            ));
        }
        names
    } else {
        Vec::new()
    };
    let several = runs.len() > 1 || !named_screens.is_empty();
    let mut checks = Vec::new();
    for screen in std::iter::once(None).chain(named_screens.iter().map(Some)) {
        for &(width, text_scale) in &runs {
            let shot = screenshot_path(&path, out.as_deref(), width, text_scale, several);
            checks.push(PageCheck {
                width,
                text_scale,
                light,
                screenshot: Some(match screen {
                    Some(name) => with_screen(&shot, name),
                    None => shot,
                }),
                screen: screen.cloned(),
            });
        }
    }
    // Prepared once (its videos are converted and downloaded here), then opened once per width.
    let prepared = match crate::visual_pages::prepare_page(&source, base_dir) {
        Ok(prepared) => prepared,
        Err(error) => {
            for line in crate::visual_pages::size_report(&source, base_dir, None).lines() {
                println!("{line}");
            }
            return Err(CliError::Other(error));
        }
    };
    let title_refusal = prepared
        .title
        .as_deref()
        .and_then(crate::visual_pages::generic_title_refusal);
    let placement_refusal = crate::visual_pages::question_placement_refusal(&source);
    let run = request::check_from_cli(&prepared.html, &checks, &Flags::default(), approved_folder);
    if run.results.is_empty() {
        if let Some(error) = run.error {
            return Err(error);
        }
    }
    let results = run.results;
    let broken = write_width_results(&mut std::io::stdout(), &results, light);
    // The Pick buttons do not depend on the width, so they are said once.
    let mut repeated = 0;
    let mut cards = 0;
    let mut unpicked = 0;
    if let Some(result) = results.first() {
        let picks = pick_findings(&result.report);
        unpicked = picks.len();
        if !picks.is_empty() {
            println!("Pick buttons:");
            for finding in picks {
                println!("  - {finding}");
            }
        }
        let unpickable = card_findings(&result.report);
        cards = unpickable.len();
        if !unpickable.is_empty() {
            println!("Nothing to pick:");
            for finding in unpickable {
                println!("  - {finding}");
            }
        }
        let lists = repeated_findings(&result.report);
        repeated = lists.len();
        if !lists.is_empty() {
            println!("Repeated lists:");
            for finding in lists {
                println!("  - {finding}");
            }
        }
    }
    let mixed = super::visual_choice_mix::page_warnings(&path);
    if !mixed.is_empty() {
        println!("Choices:");
        for warning in mixed {
            println!("  - {warning}");
        }
    }
    if let Some(hint) = still_example(&source) {
        println!("Example (hint):\n  - {hint}");
    }
    let videos = super::show::video_lines(&prepared.media);
    let media = super::visual_page_media::media_warnings(&prepared.html);
    if !videos.is_empty() || !media.is_empty() {
        println!("Video and audio:");
        for line in videos.iter().chain(&media) {
            println!("  - {line}");
        }
    }
    let fill = super::visual_page_fill::findings_across(&results);
    if !fill.is_empty() {
        println!("Page colour:");
        for warning in fill {
            println!("  - {warning}");
        }
    }
    let adrift = adrift_findings(&results);
    if !adrift.is_empty() {
        println!("Out of line:");
        for warning in adrift {
            println!("  - {warning}");
        }
    }
    let overlap_hints = overlap_hint_findings(&results);
    if !overlap_hints.is_empty() {
        println!("Covered text (hint):");
        for hint in overlap_hints {
            println!("  - {hint}");
        }
    }
    if results
        .first()
        .is_some_and(|result| auto_column(&result.report))
    {
        println!(
            "Layout: no <gx-page> or <gx-questions>; Ghostex gave this page its 720px column automatically (wrap the page in <gx-page> or <gx-questions> next time)."
        );
    }
    if let Some(refusal) = &title_refusal {
        println!("Title:\n  - {refusal}");
    }
    if let Some(refusal) = &placement_refusal {
        println!("Question placement:\n  - {refusal}");
    }
    for line in
        crate::visual_pages::size_report(&source, base_dir, Some(prepared.html.len())).lines()
    {
        println!("{line}");
    }
    println!("`ghostex show` runs this check itself before it publishes. Look at the screenshots when you want to judge the look.");
    if let Some(error) = run.error {
        return Err(error);
    }
    if let Some(refusal) = title_refusal {
        return Err(CliError::Other(refusal));
    }
    if let Some(refusal) = placement_refusal {
        return Err(CliError::Other(refusal));
    }
    if cards > 0 {
        return Err(CliError::Other(format!(
            "{cards} question{} or option card{} on this page cannot be picked; fix what is listed under \"Nothing to pick\" and check again.",
            if cards == 1 { "" } else { "s" },
            if cards == 1 { "" } else { "s" },
        )));
    }
    if unpicked > 0 {
        return Err(CliError::Other(format!(
            "{unpicked} question{} {} under pictures with no Pick button; fix what is listed under \"Pick buttons\" (or build the page with `ghostex visual build`) and check again.",
            if unpicked == 1 { "" } else { "s" },
            if unpicked == 1 { "sits" } else { "sit" },
        )));
    }
    if repeated > 0 {
        return Err(CliError::Other(format!(
            "{repeated} question{} {} the items listed above {}; put the picks on the rows and check again.",
            if repeated == 1 { "" } else { "s" },
            if repeated == 1 { "repeats" } else { "repeat" },
            if repeated == 1 { "it" } else { "them" },
        )));
    }
    if broken > 0 {
        return Err(CliError::Other(format!(
            "The page overflows or overlaps (or a screen did not open) in {broken} of {} checks; fix what is listed above and check again.",
            results.len()
        )));
    }
    Ok(())
}

pub(super) fn write_width_results(
    out: &mut impl std::io::Write,
    results: &[PageCheckResult],
    light: bool,
) -> usize {
    let mut broken = 0;
    for result in results {
        let shot = if result.screenshots.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                result
                    .screenshots
                    .iter()
                    .map(|shot| shot.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let screen = result
            .screen
            .as_ref()
            .map(|name| format!(", screen \"{name}\""))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{} ({} theme{screen}){shot}",
            screen_label(result.width, result.text_scale),
            if light { "light" } else { "dark" }
        );
        if result.screen.is_some()
            && result.report.get("screenShown").and_then(Value::as_bool) == Some(false)
        {
            let _ = writeln!(
                out,
                "  - Nothing answered this screen: the page's script needs `ghostex.example.onScreen(name => …)` to open it."
            );
            broken += 1;
        }
        let problems = problem_findings(&result.report);
        let findings = page_findings(result.width, &result.report);
        let notes = kit_notes(&result.report);
        if problems.is_empty() && findings.is_empty() {
            let _ = writeln!(
                out,
                "  Fits: nothing overflows or overlaps, and the kit had nothing to fix."
            );
        }
        if !problems.is_empty() || !overflow_findings(result.width, &result.report).is_empty() {
            broken += 1;
        }
        for finding in problems
            .iter()
            .chain(findings.iter())
            .chain(notes.iter())
            .chain(result.screenshot_cut.iter())
        {
            let _ = writeln!(out, "  - {finding}");
        }
    }
    broken
}
