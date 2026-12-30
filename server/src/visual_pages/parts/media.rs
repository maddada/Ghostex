//! The pictures and recordings of a page's parts. They stay outside the page, on the computer that
//! made it, and a reader's page loads each one when it is needed (videos/files.rs).
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3767): a gallery's pictures "aren't built into the live page but when u open this live page we download those images from the machine that has them", and when a page is kept online "these images have to go up on the github with the live page". The same for a video.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! - Ghostex keeps a copy under the picture's own hash, as it does for recordings: an agent's folder is often gone minutes after it published.
//! - A picture's bytes are never changed. Only the small preview is Ghostex's, and that one is inside the page, so a gallery shows something before the first download.
//! - A small picture stays inside the page, and so does an SVG: a file of our own address may hold a script, a picture in the page may not run one.
//! SEE-ALSO: page.rs (the `media` list a stored page keeps), server/src/visual_pages/shared.rs `page_media_links` (sharing, carrying to another computer).

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Map, Value};

use super::{attr, Drawn};
use crate::{
    agents::KeptOut,
    visual_pages::{
        prepare::{
            inline_local_images, is_absolute_path_start, load_image, relative_file_path,
            sniff_image_mime, IMAGE_MAX_BYTES,
        },
        videos::{self, files::is_video_route, inside::local_film, scan::media_elements},
    },
};

/// In front of the number a stored page names a picture or a recording by.
pub(super) const KEPT: &str = "gx-media:";
/// The attribute that finds a recording's finished player again (page.rs `settle`).
pub(super) const KEPT_ATTRIBUTE: &str = "data-gx-media";
/// Up to this many bytes a picture is part of the page.
const INSIDE_BYTES: usize = 24 * 1024;
/// A see-through dot, for a picture whose preview can't be made.
const NOTHING: &str = "data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA=";
/// A picture up to this size is written out as it is in a drawing that needs it in the page; a
/// larger one is made lighter first, because a page may weigh 8 MiB and holds it twice.
const WRITTEN_OUT_BYTES: usize = 300 * 1024;
const WRITTEN_OUT_SIDE: u32 = 1600;
/// The longer side of a small preview.
const SMALL_SIDE: u32 = 240;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Picture {
    pub(super) src: String,
    /// A small preview, inside the page.
    pub(super) small: Option<String>,
    pub(super) size: Option<(u32, u32)>,
    /// `jpg`, for a picture kept beside the page.
    pub(super) kind: Option<String>,
}

impl Picture {
    /// The `<img>` of a gallery: its preview, and the address the gallery fetches it from when the
    /// reader comes near it (look/gallery.js).
    pub(super) fn waiting(&self, alt: &str) -> String {
        if is_video_route(&self.src) {
            let preview = self.small.as_deref().unwrap_or(NOTHING);
            self.written(
                preview,
                &format!(" data-gx-full=\"{}\"", attr(&self.src)),
                alt,
            )
        } else {
            self.img(alt)
        }
    }

    pub(super) fn img(&self, alt: &str) -> String {
        self.written(&self.src, "", alt)
    }

    /// With its size, so nothing moves when it arrives.
    fn written(&self, src: &str, full: &str, alt: &str) -> String {
        let size = self
            .size
            .map(|(width, height)| format!(" width=\"{width}\" height=\"{height}\""))
            .unwrap_or_default();
        // Asked for this way, so the app's picture viewer may copy it (videos/files.rs answers it).
        let own = if is_video_route(&self.src) {
            // The kind is what the phone names a saved picture by; the address says nothing of it.
            let kind = self.kind.as_deref().unwrap_or("png");
            format!(" crossorigin=\"anonymous\" data-gx-kind=\"{}\"", attr(kind))
        } else {
            String::new()
        };
        format!(
            "<img src=\"{}\"{full} alt=\"{}\"{size}{own} loading=\"lazy\" decoding=\"async\">",
            attr(src),
            attr(alt)
        )
    }
}

pub(super) trait Media {
    /// `inside`: for a drawing that is put together from a list in the page (Try it). Nothing that
    /// sends a page's pictures along or fetches them (sharing, an export, another computer) finds
    /// one there, so it is written out.
    fn picture(&mut self, written: &str, inside: bool) -> Result<Picture, String>;
    /// The `<video>` element of a recording.
    fn video(&mut self, written: &str) -> Drawn;
    /// An agent's own markup, which may name local pictures.
    fn markup(&mut self, written: &str) -> Drawn;
    /// An agent's own code, or what its `.js` file holds.
    fn script(&mut self, written: &str) -> Drawn;
}

/// A web address or a picture written out: nothing to take in.
fn is_elsewhere(written: &str) -> bool {
    written.starts_with("https://") || written.starts_with("data:image/")
}

/// Files an agent names, for a page that is being written or published.
pub(super) struct Taking<'a> {
    folder: &'a Path,
    kept_out: KeptOut,
    /// Whether pictures move out of the page now (publishing), or only get their full path (writing the file).
    publishing: bool,
    /// What the page keeps already: a copy of a stored page that is published again.
    pub(super) kept: Map<String, Value>,
    /// What to write in the list of parts instead of what the agent wrote.
    pub(super) instead: HashMap<String, String>,
}

impl<'a> Taking<'a> {
    pub(super) fn new(folder: &'a Path, publishing: bool, kept: Map<String, Value>) -> Self {
        Self {
            folder,
            kept_out: KeptOut::for_page_in(folder),
            publishing,
            kept,
            instead: HashMap::new(),
        }
    }

    fn path(&self, written: &str) -> Option<PathBuf> {
        if is_absolute_path_start(written.as_bytes()) {
            Some(PathBuf::from(written))
        } else {
            relative_file_path(written).map(|path| self.folder.join(path))
        }
    }

    fn next(&self) -> String {
        (1..)
            .map(|number| number.to_string())
            .find(|number| !self.kept.contains_key(number))
            .unwrap_or_default()
    }

    fn keep(&mut self, written: &str, value: Value) -> String {
        let number = self.next();
        self.kept.insert(number.clone(), value);
        self.instead
            .insert(written.to_string(), format!("{KEPT}{number}"));
        number
    }

    fn take_in(&self, path: &Path) -> Result<Picture, String> {
        let (mime, bytes) = load_image(&path.to_string_lossy(), &self.kept_out)?;
        let decoded = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.decode().ok());
        let size = decoded
            .as_ref()
            .map(|picture| (picture.width(), picture.height()));
        let outside = matches!(
            mime,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/avif"
        );
        if bytes.len() <= INSIDE_BYTES || !outside {
            return Ok(Picture {
                src: data_uri(mime, &bytes),
                size,
                ..Picture::default()
            });
        }
        Ok(Picture {
            src: videos::keep_picture(&bytes)?,
            small: decoded
                .as_ref()
                .and_then(|picture| smaller(picture, SMALL_SIDE)),
            size,
            kind: Some(mime.trim_start_matches("image/").replace("jpeg", "jpg")),
        })
    }
}

/// A picture as a page can hold it.
pub(in crate::visual_pages) fn as_data_uri(bytes: &[u8]) -> String {
    data_uri(sniff_image_mime(bytes).unwrap_or("image/png"), bytes)
}

/// The same picture, no side longer than `side`, inside the page.
pub(in crate::visual_pages) fn scaled(bytes: &[u8], side: u32) -> Option<String> {
    let picture = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    if picture.width() <= side && picture.height() <= side {
        return Some(as_data_uri(bytes));
    }
    smaller(&picture, side)
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", STANDARD.encode(bytes))
}

/// The picture encoded anew with no side longer than `side`, also when it is not that large.
fn lighter(bytes: &[u8], side: u32) -> Option<String> {
    let picture = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    smaller(&picture, side.min(picture.width().max(picture.height())))
}

/// JPEG for a photo or a screenshot; WebP keeps what is see-through.
fn smaller(picture: &image::DynamicImage, side: u32) -> Option<String> {
    let small = picture.thumbnail(side, side);
    let mut bytes = Cursor::new(Vec::new());
    let see_through =
        small.color().has_alpha() && small.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255);
    if see_through {
        small
            .to_rgba8()
            .write_with_encoder(image::codecs::webp::WebPEncoder::new_lossless(&mut bytes))
            .ok()?;
        return Some(data_uri("image/webp", &bytes.into_inner()));
    }
    small
        .to_rgb8()
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut bytes, 80,
        ))
        .ok()?;
    Some(data_uri("image/jpeg", &bytes.into_inner()))
}

impl Taking<'_> {
    /// Takes in the picture an agent named; answers what the page calls it from now on.
    fn picture_name(&mut self, written: &str) -> Result<String, String> {
        if written.starts_with(KEPT) {
            return Ok(written.to_string());
        }
        if let Some(name) = self.instead.get(written) {
            return Ok(name.clone());
        }
        let path = self
            .path(written)
            .ok_or_else(|| format!("\"{written}\" is not a picture file."))?;
        if !self.publishing {
            if !path.is_file() {
                return Err(format!("There is no picture at {}.", path.display()));
            }
            let full = path.to_string_lossy().into_owned();
            self.instead.insert(written.to_string(), full.clone());
            return Ok(full);
        }
        let picture = self.take_in(&path).map_err(|why| {
            format!(
                "The picture {written} can't be used ({why}: {}).",
                path.display()
            )
        })?;
        let number = self.keep(
            written,
            json!({
                "src": picture.src,
                "small": picture.small,
                "width": picture.size.map(|size| size.0),
                "height": picture.size.map(|size| size.1),
                "kind": picture.kind,
            }),
        );
        Ok(format!("{KEPT}{number}"))
    }

    /// Writes out the kept picture `name` for a drawing that needs it in the page.
    fn write_out(&mut self, name: &str) -> Result<(), String> {
        let number = name.trim_start_matches(KEPT);
        let Some(kept) = self.kept.get_mut(number) else {
            return Ok(());
        };
        let Some(address) = kept["src"].as_str().filter(|src| is_video_route(src)) else {
            return Ok(());
        };
        if kept["inside"].is_string() {
            return Ok(());
        }
        let bytes = local_film(address, IMAGE_MAX_BYTES)
            .map_err(|_| "A picture in a \"try\" is no longer there.".to_string())?;
        let whole = if bytes.len() <= WRITTEN_OUT_BYTES {
            None
        } else {
            lighter(&bytes, WRITTEN_OUT_SIDE)
        };
        kept["inside"] = json!(whole.unwrap_or_else(|| as_data_uri(&bytes)));
        Ok(())
    }

    fn file(&self, written: &str, endings: &[&str]) -> Option<Result<PathBuf, String>> {
        let small = written.to_ascii_lowercase();
        let is_file = written.len() < 1024
            && !written.contains(['<', '\n', ';', '('])
            && endings.iter().any(|ending| small.ends_with(ending));
        is_file.then(|| {
            self.path(written)
                .ok_or_else(|| format!("\"{written}\" is not a file."))
        })
    }

    fn read(&self, path: &Path) -> Drawn {
        self.kept_out
            .open(path)
            .and_then(std::io::read_to_string)
            .map_err(|error| format!("Could not read {}: {error}.", path.display()))
    }
}

impl Media for Taking<'_> {
    fn picture(&mut self, written: &str, inside: bool) -> Result<Picture, String> {
        if is_elsewhere(written) {
            return Ok(Picture {
                src: written.to_string(),
                ..Picture::default()
            });
        }
        let name = self.picture_name(written)?;
        if !name.starts_with(KEPT) {
            return Ok(Picture {
                src: name,
                ..Picture::default()
            });
        }
        if inside {
            self.write_out(&name)?;
        }
        Kept(&self.kept).picture(&name, inside)
    }

    /// The media step of publishing (videos/) finishes the element; page.rs `settle` keeps it.
    fn video(&mut self, written: &str) -> Drawn {
        if written.starts_with(KEPT) {
            return Kept(&self.kept).video(written);
        }
        let src = if written.starts_with("https://") || written.starts_with("data:video/") {
            written.to_string()
        } else {
            let path = self
                .path(written)
                .ok_or_else(|| format!("\"{written}\" is not a video file."))?;
            if !path.is_file() {
                return Err(format!("There is no video at {}.", path.display()));
            }
            path.to_string_lossy().into_owned()
        };
        let mut number = String::new();
        if self.publishing {
            number = format!(" {KEPT_ATTRIBUTE}=\"{}\"", self.keep(written, Value::Null));
        } else {
            self.instead.insert(written.to_string(), src.clone());
        }
        Ok(format!(
            "<video src=\"{}\"{number} controls playsinline preload=\"none\"></video>",
            attr(&src)
        ))
    }

    fn markup(&mut self, written: &str) -> Drawn {
        let (markup, folder) = match self.file(written, &[".html", ".svg"]) {
            Some(path) => {
                let path = path?;
                let folder = path.parent().unwrap_or(self.folder).to_path_buf();
                (self.read(&path)?, folder)
            }
            None => (written.to_string(), self.folder.to_path_buf()),
        };
        let from_the_web = |src: &str| {
            ["https://", "data:", "blob:"]
                .iter()
                .any(|at| src.starts_with(at))
        };
        if media_elements(&markup)
            .iter()
            .flat_map(|element| &element.sources)
            .any(|source| !from_the_web(&source.src))
        {
            return Err(
                "\"html\": a video or sound file can't be in your own markup; use the \"video\" part, which takes the file along.".to_string(),
            );
        }
        let markup = inline_local_images(&markup, &folder)?;
        if markup != written {
            self.instead.insert(written.to_string(), markup.clone());
        }
        Ok(markup)
    }

    fn script(&mut self, written: &str) -> Drawn {
        let Some(path) = self.file(written, &[".js"]) else {
            return Ok(written.to_string());
        };
        let code = self.read(&path?)?;
        self.instead.insert(written.to_string(), code.clone());
        Ok(code)
    }
}

/// What a stored page keeps, for drawing it again.
pub(super) struct Kept<'a>(pub(super) &'a Map<String, Value>);

impl Kept<'_> {
    fn find(&self, written: &str) -> Result<&Value, String> {
        written
            .strip_prefix(KEPT)
            .and_then(|number| self.0.get(number))
            .ok_or_else(|| format!("The page does not keep \"{written}\"."))
    }
}

impl Media for Kept<'_> {
    fn picture(&mut self, written: &str, inside: bool) -> Result<Picture, String> {
        if is_elsewhere(written) {
            return Ok(Picture {
                src: written.to_string(),
                ..Picture::default()
            });
        }
        let kept = self.find(written)?;
        let side = |key: &str| kept[key].as_u64().and_then(|side| u32::try_from(side).ok());
        if let Some(whole) = kept["inside"].as_str().filter(|_| inside) {
            return Ok(Picture {
                src: whole.to_string(),
                size: side("width").zip(side("height")),
                ..Picture::default()
            });
        }
        Ok(Picture {
            src: kept["src"]
                .as_str()
                .ok_or("The page keeps no picture there.")?
                .to_string(),
            small: kept["small"].as_str().map(str::to_string),
            size: side("width").zip(side("height")),
            kind: kept["kind"].as_str().map(str::to_string),
        })
    }

    fn video(&mut self, written: &str) -> Drawn {
        self.find(written)?["video"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "The page keeps no video there.".to_string())
    }

    fn markup(&mut self, written: &str) -> Drawn {
        Ok(written.to_string())
    }

    fn script(&mut self, written: &str) -> Drawn {
        Ok(written.to_string())
    }
}

/// `value` with every picture, recording and drawing named the way the page keeps it.
pub(super) fn renamed(value: &mut Value, instead: &HashMap<String, String>) {
    fn walk(value: &mut Value, names_media: bool, instead: &HashMap<String, String>) {
        match value {
            Value::String(text) if names_media => {
                if let Some(kept) = instead
                    .get(text.trim())
                    .or_else(|| instead.get(text.as_str()))
                {
                    *text = kept.clone();
                }
            }
            Value::Array(list) => list
                .iter_mut()
                .for_each(|value| walk(value, names_media, instead)),
            Value::Object(fields) => {
                for (key, value) in fields {
                    let names_media = matches!(
                        key.as_str(),
                        "picture" | "pictures" | "gallery" | "video" | "face" | "html" | "script"
                    );
                    walk(value, names_media, instead);
                }
            }
            _ => {}
        }
    }
    walk(value, false, instead);
}
