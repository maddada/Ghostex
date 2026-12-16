//! `ghostex image peek`: create a sharp, token-budgeted copy of a local screenshot or image
//! (plus optional local OCR and source metadata) so coordinators and agents can inspect and route
//! screenshots without loading multi-megabyte full-Retina pixels into long-lived context.
//!
//! CDXC:Coordinators 2026-12-16 DECISION (W544, Q1704/Q1705):
//! User picked Approach B ("Small-image tool + guide change") and noted that the 768 px preview
//! was unreadable ("make the image you showed in B double or more the size pls. it's really
//! unreadable now. we need to know the best size to send so coordinator can still read the image.
//! i thin 4.5 k for full retirnae image isn't bad btw").
//! Empirical benchmark across real user screenshots (3456x2084 Retina, 2626x1968 window,
//! 2080x1042 UI, 1670x1616 modal, 800x1425 phone) showed:
//! - 768 px: 0% OCR recall on full Retina (unreadable)
//! - 1024 px: 17.6% OCR recall on full Retina (still muddy)
//! - 1568 px (56 x 28 Claude patches): 80-100% OCR recall, ~1,480-2,350 Claude tokens (50-60%
//!   below the 4,784-token Retina cap), crisp on windows, panels, phones and crops
//! - 1904 px (68 x 28 Claude patches): 92%+ OCR recall on full 3456x2084 Retina (~2,850 Claude
//!   tokens, ~40% below cap) where tiny 10-11 px sidebar/badge text still reads cleanly
//! Default `--size auto` therefore targets 1904 px for wide high-DPI full-screen captures
//! (>= 2800 px long edge, aspect >= 1.45), 1568 px for windows/panels/phones/crops, and 1120 px
//! for sparse non-text photos, with `--region` / `--crop` zooming from the full original.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::rpc::{CliError, CliResult};
use super::usage;

const MAX_INPUT_BYTES: u64 = 50 * 1024 * 1024;
const JPEG_QUALITY: u8 = 88;
const MAX_LOSSLESS_WEBP_BYTES: usize = 1_500_000;
const OCR_MAX_CHARS: usize = 1_200;
const CACHE_SCHEMA_VERSION: &str = "v1";
const CACHE_MAX_ENTRIES: usize = 200;
const CACHE_MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;

// Patch-aligned long-edge presets (multiples of Claude's 28x28 visual patch grid).
const EDGE_SMALL: u32 = 1120; // 40 * 28
const EDGE_MEDIUM: u32 = 1568; // 56 * 28 (also Claude standard-tier ceiling)
const EDGE_WIDE_RETINA: u32 = 1904; // 68 * 28
const EDGE_LARGE: u32 = 2044; // 73 * 28
const EDGE_NATIVE_CAP: u32 = 2576; // 92 * 28 (Claude high-res ceiling)

const MIN_MAX_EDGE: u32 = 128;
const MAX_MAX_EDGE: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizePreset {
    Auto,
    Small,
    Medium,
    Large,
    Native,
}

impl SizePreset {
    fn parse(raw: &str) -> CliResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "small" | "sm" => Ok(Self::Small),
            "medium" | "med" | "default" => Ok(Self::Medium),
            "large" | "lg" => Ok(Self::Large),
            "native" | "full" => Ok(Self::Native),
            other => Err(CliError::Other(format!(
                "Unknown --size {other:?}. Use auto, small, medium, large, or native."
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Native => "native",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputFormatArg {
    Auto,
    Webp,
    Jpeg,
    Png,
}

impl OutputFormatArg {
    fn parse(raw: &str) -> CliResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "webp" => Ok(Self::Webp),
            "jpeg" | "jpg" => Ok(Self::Jpeg),
            "png" => Ok(Self::Png),
            other => Err(CliError::Other(format!(
                "Unknown --format {other:?}. Use auto, webp, jpeg, or png."
            ))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResolvedFormat {
    Webp,
    Jpeg,
    Png,
}

impl ResolvedFormat {
    fn ext(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpeg => "jpeg",
            Self::Png => "png",
        }
    }
}

#[derive(Clone, Debug)]
enum CropSpec {
    Region(String),
    Box {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fractional: bool,
    },
}

impl CropSpec {
    fn cache_key(&self) -> String {
        match self {
            Self::Region(name) => format!("region:{name}"),
            Self::Box {
                x,
                y,
                w,
                h,
                fractional,
            } => format!("box:{x:.4},{y:.4},{w:.4},{h:.4}:{}", u8::from(*fractional)),
        }
    }
}

#[derive(Debug)]
struct PeekOptions {
    path: String,
    size: SizePreset,
    max_edge: Option<u32>,
    crop: Option<CropSpec>,
    trim: bool,
    text_only: bool,
    run_ocr: bool,
    format: OutputFormatArg,
    agent: Option<String>,
    json: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedPeekMeta {
    schema: String,
    peek_file: String,
    format: String,
    orig_width: u32,
    orig_height: u32,
    copy_width: u32,
    copy_height: u32,
    copy_bytes: u64,
    trimmed: bool,
    crop_rect: Option<[u32; 4]>,
    size_reason: String,
    source: String,
    ocr_available: Option<bool>,
    ocr_text: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenBreakdown {
    claude_high_res: u32,
    claude_standard: u32,
    codex: u32,
    gemini: u32,
}

pub fn image_command(args: &[String]) -> CliResult<()> {
    let Some(sub) = args.first().map(String::as_str) else {
        println!("{}", usage::image_usage());
        return Ok(());
    };
    if matches!(sub, "-h" | "--help" | "help") {
        println!("{}", usage::image_usage());
        return Ok(());
    }
    match sub {
        "peek" => {
            let rest = &args[1..];
            if rest.is_empty() || rest.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
                println!("{}", usage::image_usage());
                return Ok(());
            }
            let opts = parse_peek_args(rest)?;
            run_peek(opts)
        }
        other => Err(CliError::Other(format!(
            "Unknown `ghostex image` subcommand {other:?}. Run `ghostex image --help`."
        ))),
    }
}

fn parse_peek_args(args: &[String]) -> CliResult<PeekOptions> {
    let mut path: Option<String> = None;
    let mut size = SizePreset::Auto;
    let mut max_edge: Option<u32> = None;
    let mut crop: Option<CropSpec> = None;
    let mut trim = true;
    let mut text_only = false;
    let mut run_ocr = true;
    let mut format = OutputFormatArg::Auto;
    let mut agent: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let next_val = |flag: &str, idx: &mut usize| -> CliResult<String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| CliError::Other(format!("{flag} requires a value.")))
        };
        if let Some(v) = arg.strip_prefix("--size=") {
            size = SizePreset::parse(v)?;
        } else if arg == "--size" {
            size = SizePreset::parse(&next_val("--size", &mut i)?)?;
        } else if let Some(v) = arg.strip_prefix("--max-edge=") {
            max_edge = Some(parse_max_edge(v)?);
        } else if arg == "--max-edge" {
            max_edge = Some(parse_max_edge(&next_val("--max-edge", &mut i)?)?);
        } else if let Some(v) = arg.strip_prefix("--region=") {
            if crop.is_some() {
                return Err(CliError::Other(
                    "Use either --region or --crop, not both.".to_string(),
                ));
            }
            crop = Some(parse_region(v)?);
        } else if arg == "--region" {
            if crop.is_some() {
                return Err(CliError::Other(
                    "Use either --region or --crop, not both.".to_string(),
                ));
            }
            crop = Some(parse_region(&next_val("--region", &mut i)?)?);
        } else if let Some(v) = arg.strip_prefix("--crop=") {
            if crop.is_some() {
                return Err(CliError::Other(
                    "Use either --region or --crop, not both.".to_string(),
                ));
            }
            crop = Some(parse_crop_box(v)?);
        } else if arg == "--crop" {
            if crop.is_some() {
                return Err(CliError::Other(
                    "Use either --region or --crop, not both.".to_string(),
                ));
            }
            crop = Some(parse_crop_box(&next_val("--crop", &mut i)?)?);
        } else if arg == "--no-trim" {
            trim = false;
        } else if arg == "--text-only" {
            text_only = true;
        } else if arg == "--no-ocr" {
            run_ocr = false;
        } else if let Some(v) = arg.strip_prefix("--format=") {
            format = OutputFormatArg::parse(v)?;
        } else if arg == "--format" {
            format = OutputFormatArg::parse(&next_val("--format", &mut i)?)?;
        } else if let Some(v) = arg.strip_prefix("--agent=") {
            agent = Some(normalize_agent(v));
        } else if arg == "--agent" {
            agent = Some(normalize_agent(&next_val("--agent", &mut i)?));
        } else if arg == "--json" {
            json = true;
        } else if arg.starts_with('-') {
            return Err(CliError::Other(format!(
                "Unknown option {arg:?} for `ghostex image peek`. Run `ghostex image --help`."
            )));
        } else if path.is_none() {
            path = Some(arg.to_string());
        } else {
            return Err(CliError::Other(format!(
                "Unexpected extra argument {arg:?}. Pass a single image path."
            )));
        }
        i += 1;
    }

    let path = path.ok_or_else(|| {
        CliError::Other("Missing image path. Usage: ghostex image peek <path>".to_string())
    })?;
    if text_only && !run_ocr {
        return Err(CliError::Other(
            "--text-only cannot be combined with --no-ocr.".to_string(),
        ));
    }

    Ok(PeekOptions {
        path,
        size,
        max_edge,
        crop,
        trim,
        text_only,
        run_ocr,
        format,
        agent,
        json,
    })
}

fn parse_max_edge(raw: &str) -> CliResult<u32> {
    let val: u32 = raw.trim().parse().map_err(|_| {
        CliError::Other(format!(
            "Invalid --max-edge {raw:?}: expected an integer between {MIN_MAX_EDGE} and {MAX_MAX_EDGE}."
        ))
    })?;
    if !(MIN_MAX_EDGE..=MAX_MAX_EDGE).contains(&val) {
        return Err(CliError::Other(format!(
            "--max-edge must be between {MIN_MAX_EDGE} and {MAX_MAX_EDGE} px."
        )));
    }
    Ok(val)
}

fn parse_region(raw: &str) -> CliResult<CropSpec> {
    let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
    let valid = matches!(
        norm.as_str(),
        "top-left"
            | "top-right"
            | "bottom-left"
            | "bottom-right"
            | "top"
            | "bottom"
            | "left"
            | "right"
            | "center"
            | "sidebar"
    );
    if !valid {
        return Err(CliError::Other(format!(
            "Unknown --region {raw:?}. Use top-left, top-right, bottom-left, bottom-right, top, bottom, left, right, center, or sidebar."
        )));
    }
    Ok(CropSpec::Region(norm))
}

fn parse_crop_box(raw: &str) -> CliResult<CropSpec> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(CliError::Other(format!(
            "Invalid --crop {raw:?}: expected x,y,w,h (pixels or 0..1 fractions)."
        )));
    }
    let mut vals = [0.0_f64; 4];
    let mut has_dot = false;
    for (idx, part) in parts.iter().enumerate() {
        if part.contains('.') {
            has_dot = true;
        }
        let v: f64 = part.parse().map_err(|_| {
            CliError::Other(format!(
                "Invalid number {part:?} in --crop {raw:?}: expected x,y,w,h."
            ))
        })?;
        if !v.is_finite() || v < 0.0 {
            return Err(CliError::Other(format!(
                "Invalid negative or non-finite value in --crop {raw:?}."
            )));
        }
        vals[idx] = v;
    }
    if vals[2] <= 0.0 || vals[3] <= 0.0 {
        return Err(CliError::Other(
            "--crop width and height must be greater than zero.".to_string(),
        ));
    }
    let all_unit = vals.iter().all(|v| *v <= 1.0);
    let fractional = all_unit && (has_dot || vals[2] < 1.0 || vals[3] < 1.0);
    Ok(CropSpec::Box {
        x: vals[0],
        y: vals[1],
        w: vals[2],
        h: vals[3],
        fractional,
    })
}

fn normalize_agent(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("claude") {
        "claude".to_string()
    } else if lower.contains("codex") || lower.contains("openai") || lower.contains("gpt") {
        "codex".to_string()
    } else if lower.contains("antigravity") {
        "antigravity".to_string()
    } else if lower.contains("gemini") {
        "gemini".to_string()
    } else if lower.contains("opencode") {
        "opencode".to_string()
    } else if lower.is_empty() || lower == "auto" {
        "unknown".to_string()
    } else {
        lower
    }
}

fn detect_caller_agent(explicit: Option<&str>) -> String {
    if let Some(agent) = explicit {
        if agent != "unknown" {
            return agent.to_string();
        }
    }
    // Fast local environment signals first (0 ms, works offline and in tests).
    if std::env::var_os("CLAUDECODE").is_some()
        || std::env::var_os("CLAUDE_CODE_ENTRYPOINT").is_some()
        || std::env::var_os("CLAUDE_CONFIG_DIR").is_some()
    {
        return "claude".to_string();
    }
    if std::env::var_os("CODEX_THREAD_ID").is_some()
        || std::env::var_os("CODEX_CI").is_some()
        || std::env::var_os("CODEX_SANDBOX").is_some()
    {
        return "codex".to_string();
    }
    if std::env::var_os("ANTIGRAVITY_AGENT").is_some()
        || std::env::var_os("ANTIGRAVITY_CLI").is_some()
    {
        return "antigravity".to_string();
    }
    if std::env::var_os("GEMINI_CLI").is_some() {
        return "gemini".to_string();
    }
    if std::env::var_os("OPENCODE").is_some() {
        return "opencode".to_string();
    }
    // Best-effort session lookup only when inside a live Ghostex session.
    if std::env::var_os("GHOSTEX_GLOBAL_SESSION_REF").is_some() {
        if let Ok(session) = super::agents::identity::caller() {
            let id = super::agents::identity::text(&session, "agentId");
            if !id.is_empty() {
                return normalize_agent(id);
            }
        }
    }
    "unknown".to_string()
}

fn resolve_format(arg: OutputFormatArg, agent: &str) -> ResolvedFormat {
    match arg {
        OutputFormatArg::Webp => ResolvedFormat::Webp,
        OutputFormatArg::Jpeg => ResolvedFormat::Jpeg,
        OutputFormatArg::Png => ResolvedFormat::Png,
        OutputFormatArg::Auto => match agent {
            // Claude and Gemini/Antigravity support WebP cleanly; lossless WebP keeps 1 px colored
            // UI text sharp without JPEG 4:2:0 chroma blur (encode falls back to JPEG above 1.5 MiB).
            "claude" | "gemini" | "antigravity" => ResolvedFormat::Webp,
            // Codex documents PNG and JPEG; unknown agents also default to safe JPEG.
            _ => ResolvedFormat::Jpeg,
        },
    }
}

fn expand_input_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return ghostex_paths::GhostexPaths::resolve().home_dir.join(rest);
    }
    PathBuf::from(trimmed)
}

fn cache_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .cache_dir
        .join("image-peek")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn run_peek(opts: PeekOptions) -> CliResult<()> {
    let input_path = expand_input_path(&opts.path);
    let meta = fs::metadata(&input_path).map_err(|err| {
        CliError::Other(format!("Cannot read image {}: {err}", input_path.display()))
    })?;
    if !meta.is_file() {
        return Err(CliError::Other(format!(
            "Not a regular file: {}",
            input_path.display()
        )));
    }
    if meta.len() == 0 {
        return Err(CliError::Other(format!(
            "Image file is empty: {}",
            input_path.display()
        )));
    }
    if meta.len() > MAX_INPUT_BYTES {
        return Err(CliError::Other(format!(
            "Image file is too large ({} MiB; limit {} MiB): {}",
            meta.len() / (1024 * 1024),
            MAX_INPUT_BYTES / (1024 * 1024),
            input_path.display()
        )));
    }
    let original_bytes = meta.len();
    let canonical_input = fs::canonicalize(&input_path).unwrap_or_else(|_| input_path.clone());
    let raw_bytes = fs::read(&input_path).map_err(|err| {
        CliError::Other(format!("Failed reading {}: {err}", input_path.display()))
    })?;
    let content_hash = sha256_hex(&raw_bytes);

    let agent = detect_caller_agent(opts.agent.as_deref());
    let preferred_format = resolve_format(opts.format, &agent);

    let cache_root = cache_dir();
    let crop_key = opts
        .crop
        .as_ref()
        .map(CropSpec::cache_key)
        .unwrap_or_else(|| "none".to_string());
    let size_key = match opts.max_edge {
        Some(edge) => format!("edge:{edge}"),
        None => format!("preset:{}", opts.size.as_str()),
    };
    let spec_sig = format!(
        "{CACHE_SCHEMA_VERSION}|{content_hash}|{crop_key}|trim:{}|{size_key}|fmt:{}|text_only:{}",
        u8::from(opts.trim && opts.crop.is_none()),
        preferred_format.label(),
        u8::from(opts.text_only)
    );
    let key_hex = &sha256_hex(spec_sig.as_bytes())[..16];
    let meta_path = cache_root.join(format!("meta-{key_hex}.json"));

    if let Some(mut cached) = load_cached_meta(&meta_path, &cache_root, opts.text_only) {
        let mut need_save = false;
        if opts.run_ocr && cached.ocr_available.is_none() {
            let ocr_target = if opts.text_only {
                canonical_input.clone()
            } else {
                cache_root.join(&cached.peek_file)
            };
            let ocr = run_tesseract_ocr(&ocr_target);
            cached.ocr_available = Some(ocr.is_some());
            cached.ocr_text = ocr;
            need_save = true;
        }
        if need_save {
            let _ = save_cached_meta(&meta_path, &cached);
        }
        let peek_path = (!opts.text_only).then(|| cache_root.join(&cached.peek_file));
        return emit_result(
            &opts,
            &agent,
            &canonical_input,
            original_bytes,
            peek_path.as_deref(),
            &cached,
            true,
        );
    }

    // Cache miss: decode from raw bytes so misnamed extensions still work.
    let decoded = image::ImageReader::new(Cursor::new(&raw_bytes))
        .with_guessed_format()
        .map_err(|err| CliError::Other(format!("Failed sniffing image format: {err}")))?
        .decode()
        .map_err(|err| {
            CliError::Other(format!(
                "Failed decoding image {}: {err}",
                canonical_input.display()
            ))
        })?;
    let (orig_width, orig_height) = decoded.dimensions();
    if orig_width == 0 || orig_height == 0 {
        return Err(CliError::Other("Image has zero dimensions.".to_string()));
    }

    // Step 1: explicit crop/region OR conservative border trim.
    let mut working = decoded;
    let mut trimmed = false;
    let mut crop_rect: Option<[u32; 4]> = None;

    if let Some(crop_spec) = &opts.crop {
        let rect = resolve_crop_rect(crop_spec, orig_width, orig_height)?;
        working = working.crop_imm(rect[0], rect[1], rect[2], rect[3]);
        crop_rect = Some(rect);
    } else if opts.trim {
        if let Some(rect) = detect_uniform_border_trim(&working) {
            working = working.crop_imm(rect[0], rect[1], rect[2], rect[3]);
            crop_rect = Some(rect);
            trimmed = true;
        }
    }

    let (work_w, work_h) = working.dimensions();
    let sparse_photo = looks_like_sparse_photo(&working);

    // Step 2: pick readable target long edge (never upscaling).
    let (target_edge, size_reason) = choose_target_long_edge(
        work_w,
        work_h,
        opts.size,
        opts.max_edge,
        opts.crop.is_some(),
        sparse_photo,
    );

    let resized = if work_w.max(work_h) > target_edge {
        let (nw, nh) = scaled_dimensions(work_w, work_h, target_edge);
        working.resize_exact(nw, nh, FilterType::Lanczos3)
    } else {
        working
    };
    let (copy_width, copy_height) = resized.dimensions();

    fs::create_dir_all(&cache_root).map_err(|err| {
        CliError::Other(format!(
            "Failed creating peek cache {}: {err}",
            cache_root.display()
        ))
    })?;

    // Step 3: encode (unless --text-only) and run optional OCR.
    let (peek_file, final_format, copy_bytes, ocr_result) = if opts.text_only {
        // For --text-only, run OCR on a 1904 px capped copy if the original is huge (faster,
        // same 92%+ recall), using a temporary file that is removed right after.
        let ocr = run_ocr_on_image(&resized, &cache_root, key_hex);
        (String::new(), "none".to_string(), 0, ocr)
    } else {
        let (bytes, actual_fmt) = encode_image(&resized, preferred_format, opts.format)?;
        let file_name = format!("peek-{key_hex}.{}", actual_fmt.ext());
        let out_path = cache_root.join(&file_name);
        write_atomic(&out_path, &bytes)?;
        let ocr = if opts.run_ocr {
            run_tesseract_ocr(&out_path)
        } else {
            None
        };
        (
            file_name,
            actual_fmt.label().to_string(),
            bytes.len() as u64,
            ocr,
        )
    };

    let source = guess_source(
        orig_width,
        orig_height,
        &canonical_input,
        ocr_result.as_deref(),
    );

    let cached = CachedPeekMeta {
        schema: CACHE_SCHEMA_VERSION.to_string(),
        peek_file,
        format: final_format,
        orig_width,
        orig_height,
        copy_width,
        copy_height,
        copy_bytes,
        trimmed,
        crop_rect,
        size_reason,
        source,
        ocr_available: opts.run_ocr.then_some(ocr_result.is_some()),
        ocr_text: ocr_result,
    };
    let _ = save_cached_meta(&meta_path, &cached);
    prune_cache(&cache_root);

    let peek_path = (!opts.text_only).then(|| cache_root.join(&cached.peek_file));
    emit_result(
        &opts,
        &agent,
        &canonical_input,
        original_bytes,
        peek_path.as_deref(),
        &cached,
        false,
    )
}

fn load_cached_meta(
    meta_path: &Path,
    cache_root: &Path,
    text_only: bool,
) -> Option<CachedPeekMeta> {
    let raw = fs::read_to_string(meta_path).ok()?;
    let meta: CachedPeekMeta = serde_json::from_str(&raw).ok()?;
    if meta.schema != CACHE_SCHEMA_VERSION {
        return None;
    }
    if !text_only {
        if meta.peek_file.is_empty() {
            return None;
        }
        let img = cache_root.join(&meta.peek_file);
        if !img.is_file() {
            return None;
        }
    }
    Some(meta)
}

fn save_cached_meta(meta_path: &Path, meta: &CachedPeekMeta) -> CliResult<()> {
    let bytes = serde_json::to_vec(meta)
        .map_err(|err| CliError::Other(format!("Failed serializing peek metadata: {err}")))?;
    write_atomic(meta_path, &bytes)
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> CliResult<()> {
    let pid = std::process::id();
    let tmp = dest.with_extension(format!("tmp-{pid}"));
    fs::write(&tmp, bytes)
        .map_err(|err| CliError::Other(format!("Failed writing {}: {err}", tmp.display())))?;
    fs::rename(&tmp, dest).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        CliError::Other(format!(
            "Failed moving {} to {}: {err}",
            tmp.display(),
            dest.display()
        ))
    })
}

fn prune_cache(cache_root: &Path) {
    let Ok(read_dir) = fs::read_dir(cache_root) else {
        return;
    };
    let now = SystemTime::now();
    let max_age = Duration::from_secs(CACHE_MAX_AGE_SECS);
    let mut entries: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if now.duration_since(mtime).unwrap_or_default() > max_age {
            let _ = fs::remove_file(&path);
        } else {
            entries.push((mtime, path));
        }
    }
    // Keep at most CACHE_MAX_ENTRIES * 2 files (each peek has 1 image + 1 meta file).
    let file_limit = CACHE_MAX_ENTRIES * 2;
    if entries.len() > file_limit {
        entries.sort_by_key(|(mtime, _)| *mtime);
        let excess = entries.len() - file_limit;
        for (_, path) in entries.into_iter().take(excess) {
            let _ = fs::remove_file(path);
        }
    }
}

fn resolve_crop_rect(spec: &CropSpec, width: u32, height: u32) -> CliResult<[u32; 4]> {
    let (fx, fy, fw, fh) = match spec {
        CropSpec::Region(name) => match name.as_str() {
            "top-left" => (0.0, 0.0, 0.55, 0.55),
            "top-right" => (0.45, 0.0, 0.55, 0.55),
            "bottom-left" => (0.0, 0.45, 0.55, 0.55),
            "bottom-right" => (0.45, 0.45, 0.55, 0.55),
            "top" => (0.0, 0.0, 1.0, 0.55),
            "bottom" => (0.0, 0.45, 1.0, 0.55),
            "left" => (0.0, 0.0, 0.55, 1.0),
            "right" => (0.45, 0.0, 0.55, 1.0),
            "center" => (0.15, 0.15, 0.70, 0.70),
            "sidebar" => (0.0, 0.0, 0.30, 1.0),
            _ => (0.0, 0.0, 1.0, 1.0),
        },
        CropSpec::Box {
            x,
            y,
            w,
            h,
            fractional: true,
        } => (*x, *y, *w, *h),
        CropSpec::Box {
            x,
            y,
            w,
            h,
            fractional: false,
        } => {
            let rx = (x.round() as u32).min(width.saturating_sub(1));
            let ry = (y.round() as u32).min(height.saturating_sub(1));
            let rw = (w.round() as u32).min(width.saturating_sub(rx));
            let rh = (h.round() as u32).min(height.saturating_sub(ry));
            if rw == 0 || rh == 0 {
                return Err(CliError::Other(format!(
                    "Crop box falls outside image bounds ({width}x{height})."
                )));
            }
            return Ok([rx, ry, rw, rh]);
        }
    };

    let rx = ((fx * width as f64).round() as u32).min(width.saturating_sub(1));
    let ry = ((fy * height as f64).round() as u32).min(height.saturating_sub(1));
    let rw = ((fw * width as f64).round() as u32)
        .max(1)
        .min(width.saturating_sub(rx));
    let rh = ((fh * height as f64).round() as u32)
        .max(1)
        .min(height.saturating_sub(ry));
    if rw == 0 || rh == 0 {
        return Err(CliError::Other(format!(
            "Crop region falls outside image bounds ({width}x{height})."
        )));
    }
    Ok([rx, ry, rw, rh])
}

/// Conservatively trims uniform outer padding (e.g. solid margins around a modal or document)
/// only when at least 3 corners share one color, removing >= 8% of area, while keeping an 8 px
/// margin around content.
fn detect_uniform_border_trim(img: &DynamicImage) -> Option<[u32; 4]> {
    let (w, h) = img.dimensions();
    if w < 240 || h < 160 {
        return None;
    }
    let rgba: RgbaImage = img.to_rgba8();
    let corners = [
        rgba.get_pixel(0, 0).0,
        rgba.get_pixel(w - 1, 0).0,
        rgba.get_pixel(0, h - 1).0,
        rgba.get_pixel(w - 1, h - 1).0,
    ];
    let bg = consensus_border_color(&corners)?;
    let matches_bg = |px: [u8; 4]| -> bool {
        px[0].abs_diff(bg[0]) <= 10
            && px[1].abs_diff(bg[1]) <= 10
            && px[2].abs_diff(bg[2]) <= 10
            && px[3].abs_diff(bg[3]) <= 10
    };

    let row_uniform = |y: u32| -> bool {
        let step = (w / 128).max(1);
        let mut total = 0u32;
        let mut matched = 0u32;
        let mut x = 0;
        while x < w {
            total += 1;
            if matches_bg(rgba.get_pixel(x, y).0) {
                matched += 1;
            }
            x += step;
        }
        matched * 100 >= total * 98
    };
    let col_uniform = |x: u32, top: u32, bottom: u32| -> bool {
        let span = bottom.saturating_sub(top).max(1);
        let step = (span / 128).max(1);
        let mut total = 0u32;
        let mut matched = 0u32;
        let mut y = top;
        while y < bottom {
            total += 1;
            if matches_bg(rgba.get_pixel(x, y).0) {
                matched += 1;
            }
            y += step;
        }
        matched * 100 >= total * 98
    };

    let mut top = 0u32;
    while top < h && row_uniform(top) {
        top += 1;
    }
    if top >= h {
        return None;
    }
    let mut bottom = h;
    while bottom > top && row_uniform(bottom - 1) {
        bottom -= 1;
    }
    let mut left = 0u32;
    while left < w && col_uniform(left, top, bottom) {
        left += 1;
    }
    let mut right = w;
    while right > left && col_uniform(right - 1, top, bottom) {
        right -= 1;
    }

    const PAD: u32 = 8;
    let x0 = left.saturating_sub(PAD);
    let y0 = top.saturating_sub(PAD);
    let x1 = (right + PAD).min(w);
    let y1 = (bottom + PAD).min(h);
    let nw = x1.saturating_sub(x0);
    let nh = y1.saturating_sub(y0);
    if nw < 200 || nh < 120 {
        return None;
    }
    let orig_area = u64::from(w) * u64::from(h);
    let new_area = u64::from(nw) * u64::from(nh);
    // Only trim when it meaningfully shrinks pixels (>= 8%).
    if new_area * 100 > orig_area * 92 {
        return None;
    }
    Some([x0, y0, nw, nh])
}

fn consensus_border_color(corners: &[[u8; 4]; 4]) -> Option<[u8; 4]> {
    for &candidate in corners {
        let count = corners
            .iter()
            .filter(|c| {
                c[0].abs_diff(candidate[0]) <= 10
                    && c[1].abs_diff(candidate[1]) <= 10
                    && c[2].abs_diff(candidate[2]) <= 10
                    && c[3].abs_diff(candidate[3]) <= 10
            })
            .count();
        if count >= 3 {
            return Some(candidate);
        }
    }
    None
}

/// Fast sharp-edge density check: UI screenshots with crisp text and 1 px borders have noticeably
/// higher sharp single-pixel luminance transitions than sparse photos or gradients.
fn looks_like_sparse_photo(img: &DynamicImage) -> bool {
    let (w, h) = img.dimensions();
    if w < 32 || h < 32 {
        return false;
    }
    let rgb = img.to_rgb8();
    let step_x = (w / 160).max(1);
    let step_y = (h / 100).max(1);
    let mut samples = 0u32;
    let mut sharp_edges = 0u32;
    let luma = |px: Rgb<u8>| -> i32 {
        (i32::from(px.0[0]) * 299 + i32::from(px.0[1]) * 587 + i32::from(px.0[2]) * 114) / 1000
    };
    let mut y = 0;
    while y + 1 < h {
        let mut x = 0;
        while x + 1 < w {
            let l0 = luma(*rgb.get_pixel(x, y));
            let lx = luma(*rgb.get_pixel(x + 1, y));
            let ly = luma(*rgb.get_pixel(x, y + 1));
            if (l0 - lx).abs() >= 36 || (l0 - ly).abs() >= 36 {
                sharp_edges += 1;
            }
            samples += 1;
            x += step_x;
        }
        y += step_y;
    }
    if samples == 0 {
        return false;
    }
    // Under 1.8% sharp 1 px luminance steps indicates a sparse photo / smooth graphic, not dense UI text.
    sharp_edges * 1000 < samples * 18
}

fn choose_target_long_edge(
    w: u32,
    h: u32,
    preset: SizePreset,
    explicit_max_edge: Option<u32>,
    is_crop: bool,
    sparse_photo: bool,
) -> (u32, String) {
    let long_edge = w.max(h);
    let short_edge = w.min(h).max(1);
    if let Some(edge) = explicit_max_edge {
        let clamped = edge.min(long_edge);
        return (clamped, format!("max-edge/{edge}"));
    }
    match preset {
        SizePreset::Small => (EDGE_SMALL.min(long_edge), format!("small/{EDGE_SMALL}")),
        SizePreset::Medium => (EDGE_MEDIUM.min(long_edge), format!("medium/{EDGE_MEDIUM}")),
        SizePreset::Large => (EDGE_LARGE.min(long_edge), format!("large/{EDGE_LARGE}")),
        SizePreset::Native => (
            EDGE_NATIVE_CAP.min(long_edge),
            format!("native/{EDGE_NATIVE_CAP}"),
        ),
        SizePreset::Auto => {
            if is_crop {
                let edge = EDGE_MEDIUM.min(long_edge);
                return (edge, format!("auto-crop/{edge}"));
            }
            let aspect = long_edge as f64 / short_edge as f64;
            if long_edge >= 2800 && aspect >= 1.45 {
                // Wide high-DPI full-screen capture (e.g. MacBook Pro 16" Retina 3456x2084 or 4K):
                // 1904 px (68 x 28 patches) keeps tiny UI text crisp (92%+ OCR) at ~40% less
                // tokens than Claude's 4,784-token native ceiling.
                (EDGE_WIDE_RETINA, format!("auto-retina/{EDGE_WIDE_RETINA}"))
            } else if sparse_photo && long_edge > EDGE_SMALL && aspect < 1.9 {
                (EDGE_SMALL, format!("auto-sparse/{EDGE_SMALL}"))
            } else if long_edge > EDGE_MEDIUM {
                // Standard windows, panels, and tall phone screenshots: 1568 px (56 x 28 patches)
                // preserves 80-100% text readability at ~50% fewer tokens than native.
                (EDGE_MEDIUM, format!("auto-ui/{EDGE_MEDIUM}"))
            } else {
                (long_edge, "auto-original".to_string())
            }
        }
    }
}

fn scaled_dimensions(w: u32, h: u32, max_edge: u32) -> (u32, u32) {
    let long_edge = w.max(h);
    if long_edge <= max_edge {
        return (w, h);
    }
    let scale = max_edge as f64 / long_edge as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    (nw, nh)
}

fn flatten_to_rgb(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, pixel) in rgba.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        let mix = |c: u8| ((u32::from(c) * u32::from(a) + 32 * u32::from(255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, Rgb([mix(r), mix(g), mix(b)]));
    }
    rgb
}

fn encode_jpeg(img: &DynamicImage) -> CliResult<Vec<u8>> {
    let rgb = flatten_to_rgb(img);
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut bytes), JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|err| CliError::Other(format!("JPEG encode failed: {err}")))?;
    Ok(bytes)
}

fn encode_image(
    img: &DynamicImage,
    preferred: ResolvedFormat,
    requested: OutputFormatArg,
) -> CliResult<(Vec<u8>, ResolvedFormat)> {
    match preferred {
        ResolvedFormat::Jpeg => Ok((encode_jpeg(img)?, ResolvedFormat::Jpeg)),
        ResolvedFormat::Png => {
            let mut bytes = Vec::new();
            img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
                .map_err(|err| CliError::Other(format!("PNG encode failed: {err}")))?;
            Ok((bytes, ResolvedFormat::Png))
        }
        ResolvedFormat::Webp => {
            let mut bytes = Vec::new();
            let encoded = img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::WebP);
            match encoded {
                Ok(()) => {
                    if requested == OutputFormatArg::Auto && bytes.len() > MAX_LOSSLESS_WEBP_BYTES {
                        // Busy photos compress far better as JPEG q88 than lossless WebP.
                        return Ok((encode_jpeg(img)?, ResolvedFormat::Jpeg));
                    }
                    Ok((bytes, ResolvedFormat::Webp))
                }
                Err(_) if requested == OutputFormatArg::Auto => {
                    Ok((encode_jpeg(img)?, ResolvedFormat::Jpeg))
                }
                Err(err) => Err(CliError::Other(format!("WebP encode failed: {err}"))),
            }
        }
    }
}

fn run_ocr_on_image(img: &DynamicImage, cache_root: &Path, key_hex: &str) -> Option<String> {
    let tmp = cache_root.join(format!("ocr-tmp-{key_hex}-{}.png", std::process::id()));
    let mut bytes = Vec::new();
    if img
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .is_err()
    {
        return None;
    }
    if fs::write(&tmp, &bytes).is_err() {
        return None;
    }
    let out = run_tesseract_ocr(&tmp);
    let _ = fs::remove_file(&tmp);
    out
}

fn run_tesseract_ocr(path: &Path) -> Option<String> {
    let output = Command::new("tesseract")
        .arg(path)
        .arg("stdout")
        .args(["--psm", "11", "-l", "eng"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    Some(clean_ocr_text(&raw))
}

fn clean_ocr_text(raw: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            continue;
        }
        // Keep lines containing at least one alphanumeric word of length >= 2 (drops stray icon noise).
        let has_word = collapsed
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok.len() >= 2);
        if !has_word {
            continue;
        }
        if lines.last().is_some_and(|prev| prev == &collapsed) {
            continue;
        }
        lines.push(collapsed);
    }
    let joined = lines.join(" | ");
    if joined.chars().count() <= OCR_MAX_CHARS {
        return joined;
    }
    let mut out: String = joined.chars().take(OCR_MAX_CHARS).collect();
    if let Some(pos) = out.rfind(' ') {
        out.truncate(pos);
    }
    out.push_str(" ...");
    out
}

fn estimate_tokens(width: u32, height: u32) -> TokenBreakdown {
    TokenBreakdown {
        claude_high_res: claude_tokens(width, height, EDGE_NATIVE_CAP, 4_784),
        claude_standard: claude_tokens(width, height, EDGE_MEDIUM, 1_568),
        codex: codex_tokens(width, height),
        gemini: 1_120,
    }
}

fn claude_tokens(width: u32, height: u32, max_edge: u32, max_tokens: u32) -> u32 {
    let (mut w, mut h) = scaled_dimensions(width, height, max_edge);
    let patches = |pw: u32, ph: u32| pw.div_ceil(28) * ph.div_ceil(28);
    let current = patches(w, h);
    if current > max_tokens {
        let scale = (max_tokens as f64 / current as f64).sqrt();
        w = ((w as f64 * scale).floor() as u32).max(1);
        h = ((h as f64 * scale).floor() as u32).max(1);
        return patches(w, h).min(max_tokens);
    }
    current
}

fn codex_tokens(width: u32, height: u32) -> u32 {
    let mut w = width as f64;
    let mut h = height as f64;
    let long = w.max(h);
    if long > 2048.0 {
        let s = 2048.0 / long;
        w *= s;
        h *= s;
    }
    let short = w.min(h);
    if short > 768.0 {
        let s = 768.0 / short;
        w *= s;
        h *= s;
    }
    let tiles = (w / 512.0).ceil() as u32 * (h / 512.0).ceil() as u32;
    85 + 170 * tiles.max(1)
}

fn primary_tokens(breakdown: TokenBreakdown, agent: &str) -> u32 {
    match agent {
        "codex" => breakdown.codex,
        "gemini" | "antigravity" => breakdown.gemini,
        _ => breakdown.claude_high_res,
    }
}

fn guess_source(width: u32, height: u32, path: &Path, ocr: Option<&str>) -> String {
    let lower_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let lower_ocr = ocr.unwrap_or_default().to_ascii_lowercase();

    if lower_name.contains("iphone")
        || lower_name.contains("android")
        || lower_name.contains("mobile")
        || lower_name.contains("phone")
        || (height > width && height as f64 / width.max(1) as f64 >= 1.65 && width <= 1500)
    {
        return "phone screenshot".to_string();
    }
    if lower_ocr.contains("http://") || lower_ocr.contains("https://") {
        return "browser screenshot".to_string();
    }
    if width >= 2800 && height >= 1600 {
        if width >= 3800 {
            return "4K desktop screenshot".to_string();
        }
        return "Retina desktop screenshot".to_string();
    }
    let aspect = width.max(height) as f64 / width.min(height).max(1) as f64;
    if aspect >= 2.8 {
        return "cropped UI strip".to_string();
    }
    if width >= 1200 && height >= 800 {
        return "desktop window screenshot".to_string();
    }
    if lower_ocr.contains("ghostex") || lower_ocr.contains("settings") {
        return "app UI capture".to_string();
    }
    "image".to_string()
}

fn emit_result(
    opts: &PeekOptions,
    agent: &str,
    original_path: &Path,
    original_bytes: u64,
    peek_path: Option<&Path>,
    meta: &CachedPeekMeta,
    cached: bool,
) -> CliResult<()> {
    let orig_tokens = estimate_tokens(meta.orig_width, meta.orig_height);
    let copy_tokens = estimate_tokens(meta.copy_width, meta.copy_height);
    let ocr_text = if opts.run_ocr {
        meta.ocr_text.as_deref().unwrap_or("")
    } else {
        ""
    };
    let ocr_available = opts.run_ocr && meta.ocr_available.unwrap_or(false);
    let ocr_tokens = if ocr_text.is_empty() {
        0u32
    } else {
        ((ocr_text.chars().count() as u32) + 3) / 4
    };

    let primary_orig = primary_tokens(orig_tokens, agent);
    let primary_peek = if opts.text_only {
        ocr_tokens
    } else {
        primary_tokens(copy_tokens, agent)
    };
    let agent_label = if agent == "unknown" { "claude" } else { agent };

    if opts.json {
        let payload = json!({
            "peekPath": peek_path.map(|p| p.display().to_string()),
            "originalPath": original_path.display().to_string(),
            "agent": agent_label,
            "cached": cached,
            "textOnly": opts.text_only,
            "source": meta.source,
            "trimmed": meta.trimmed,
            "cropRect": meta.crop_rect,
            "sizeReason": meta.size_reason,
            "format": meta.format,
            "original": {
                "width": meta.orig_width,
                "height": meta.orig_height,
                "bytes": original_bytes,
            },
            "copy": if opts.text_only {
                serde_json::Value::Null
            } else {
                json!({
                    "width": meta.copy_width,
                    "height": meta.copy_height,
                    "bytes": meta.copy_bytes,
                })
            },
            "tokens": {
                "agent": agent_label,
                "original": primary_orig,
                "peek": primary_peek,
                "originalByModel": orig_tokens,
                "peekByModel": if opts.text_only { serde_json::Value::Null } else { json!(copy_tokens) },
            },
            "ocr": {
                "available": ocr_available,
                "tokens": ocr_tokens,
                "text": if opts.run_ocr { meta.ocr_text.clone() } else { None },
            },
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliError::Other(format!("JSON encode failed: {err}")))?
        );
        return Ok(());
    }

    if let Some(p) = peek_path {
        println!("Peek: {}", p.display());
    }
    println!(
        "Original: {} ({}x{}, {} KB)",
        original_path.display(),
        meta.orig_width,
        meta.orig_height,
        original_bytes.div_ceil(1024)
    );
    if !opts.text_only {
        let trim_note = if meta.trimmed { ", trimmed" } else { "" };
        println!(
            "Copy: {}x{} {} ({} KB, {}, cached: {}{trim_note})",
            meta.copy_width,
            meta.copy_height,
            meta.format,
            meta.copy_bytes.div_ceil(1024),
            meta.size_reason,
            if cached { "yes" } else { "no" }
        );
    }
    println!("Source: {}", meta.source);
    if opts.text_only {
        println!(
            "Tokens (text-only): ~{ocr_tokens} (image skipped; original ~{primary_orig} for {agent_label})"
        );
    } else {
        println!(
            "Tokens ({agent_label}): ~{primary_peek} (original ~{primary_orig}; claude ~{}, codex ~{}, gemini ~{})",
            copy_tokens.claude_high_res, copy_tokens.codex, copy_tokens.gemini
        );
    }
    if opts.run_ocr {
        if meta.ocr_available == Some(true) {
            if ocr_text.is_empty() {
                println!("OCR: (no readable text found)");
            } else {
                println!("OCR (~{ocr_tokens} tokens): {ocr_text}");
            }
        } else {
            println!("OCR: unavailable (tesseract not installed)");
        }
    }
    if opts.text_only {
        println!("Next: route from OCR if clear, or re-run without --text-only to inspect the peek image; pass Original to the worker.");
    } else {
        println!("Next: route from OCR if clear; otherwise Read the Peek path (never Original) and pass Original to the worker. Zoom with --region <top-left|top-right|bottom-left|bottom-right|center|sidebar> or --crop x,y,w,h.");
    }
    Ok(())
}
