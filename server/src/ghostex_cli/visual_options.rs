use super::rpc::{CliError, CliResult};
use std::path::PathBuf;

pub struct CheckOptions {
    pub file: String,
    /// `None` when `--width` was not given: a block is drawn at the default width, a page is
    /// checked at a phone's width and a computer's.
    pub width: Option<f32>,
    /// `--text-scale P` (a percent): a page's text drawn larger, the way a phone's font size
    /// setting does. Pages only.
    pub text_scale: Option<f64>,
    pub light: bool,
    pub out: Option<PathBuf>,
    pub approved_folder: Option<String>,
    /// `--screens`: also check every named screen of the page's working example. Pages only.
    pub screens: bool,
}

pub fn parse_check(args: &[String]) -> CliResult<Option<CheckOptions>> {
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
