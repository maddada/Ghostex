//! CDXC:GhostexDocs 2026-12-21 DECISION: Keep the public guide in the config
//! folder for grep. It may describe a newer release than the installed app.
use super::{
    download,
    parse::{DocsSite, SITE},
    Loaded,
};
use std::{collections::HashMap, path::Path};

pub(super) fn notice() -> String {
    format!("Installed Ghostex {}. The online guide may be newer. Check installed help and recommend updating if a feature is missing.",crate::constants::GXSERVER_VERSION)
}

pub(super) fn markdown(docs: &Loaded) -> String {
    use std::fmt::Write;
    let site = &docs.site;
    let mut out = format!("# Ghostex Docs\n\n{}\n\n", notice());
    for (i, page) in site.pages.iter().enumerate() {
        let _ = writeln!(out, "# {}\n\nSource: {}\n", page.title, site.page_url(i));
        for &index in &page.sections {
            let s = &site.sections[index];
            if !s.heading.is_empty() {
                let _ = writeln!(out, "{} {}\n", "#".repeat(s.level as usize), s.heading);
            }
            let _ = writeln!(out, "{}\n", s.text);
        }
    }
    out
}

// Blume emits MDX imports in llms-full.txt and fingerprinted asset names
// in the rendered page. Resolve only simple image names from our own site.
pub(super) fn filename(name: &str) -> bool {
    name.len() < 160
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !name.starts_with('.')
        && (name.ends_with(".png") || name.ends_with(".webp"))
}

pub(super) fn images(body: &str) -> String {
    let mut imports = HashMap::new();
    let mut out = String::new();
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        if let Some((key, path)) = line
            .strip_prefix("import ")
            .and_then(|s| s.split_once(" from \""))
        {
            if let Some(name) = path
                .trim_end_matches("\";")
                .rsplit('/')
                .next()
                .filter(|n| filename(n))
            {
                imports.insert(key, name);
            }
        }
        if line.trim() == "<img" {
            let mut file = None;
            let mut alt = "";
            for attr in lines.by_ref() {
                let attr = attr.trim();
                if attr == "/>" {
                    break;
                }
                if let Some(key) = attr
                    .strip_prefix("src={")
                    .and_then(|s| s.strip_suffix(".src}"))
                {
                    file = imports.get(key);
                }
                if let Some(label) = attr
                    .strip_prefix("alt=\"")
                    .and_then(|s| s.strip_suffix('"'))
                {
                    alt = label;
                }
            }
            if let Some(file) = file {
                out.push_str(&format!("![{alt}](images/{file})\n"));
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub(super) fn save_images(site: &DocsSite, dir: &Path) {
    let mut jobs = HashMap::new();
    for section in &site.sections {
        for line in section.text.lines() {
            if let Some(name) = line
                .strip_prefix("![")
                .and_then(|s| s.split_once("](images/"))
                .and_then(|(_, s)| s.strip_suffix(')'))
                .filter(|n| filename(n))
            {
                jobs.insert(name, site.page_url(section.page));
            }
        }
    }
    let dir = dir.join("images");
    if jobs.is_empty() || std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    std::thread::scope(|scope| {
        for (name, url) in jobs.into_iter().take(32) {
            let path = dir.join(name);
            scope.spawn(move || {
                if let Err(err) = save_image(&url, name, &path) {
                    eprintln!("Docs image {name}: {err}");
                }
            });
        }
    });
}

fn save_image(url: &str, name: &str, path: &Path) -> Result<(), String> {
    let page = download(url.strip_prefix(SITE).unwrap().trim_start_matches('/'))?;
    let (stem, ext) = name.rsplit_once('.').unwrap();
    let asset = page
        .split("src=\"/docs/_astro/")
        .skip(1)
        .filter_map(|s| s.split_once('"').map(|(n, _)| n))
        .find(|n| {
            filename(n) && n.starts_with(&format!("{stem}.")) && n.ends_with(&format!(".{ext}"))
        })
        .ok_or("Missing image")?;
    let stamp = path.with_extension("asset");
    if path.exists() && std::fs::read_to_string(&stamp).as_deref().ok() == Some(asset) {
        return Ok(());
    }
    let bytes = super::download_bytes(&format!("_astro/{asset}"))?;
    if !matches!(
        image::guess_format(&bytes),
        Ok(image::ImageFormat::Png | image::ImageFormat::WebP)
    ) {
        return Err("Invalid image".into());
    }
    super::write_atomic(path, &bytes).map_err(|e| e.to_string())?;
    super::write_atomic(&stamp, asset.as_bytes()).map_err(|e| e.to_string())
}
