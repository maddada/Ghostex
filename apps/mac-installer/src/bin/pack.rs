//! Packs a signed Ghostex.app for the Mac installer: `ghostex-mac-installer-pack <Ghostex.app> <Ghostex.tar.xz>`.
//! Unpacks the result with the installer's own code, compares every file, and prints `unpacked-bytes <n>` for the installer's Info.plist.
use ghostex_mac_installer::payload::{self, Progress};
use liblzma::{
    stream::{Check, Filters, LzmaOptions, Stream, PRESET_EXTREME},
    write::XzEncoder,
};
use std::{
    env,
    error::Error,
    fs::{self, File, Metadata},
    io::{self, BufReader, BufWriter, Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::ExitCode,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MIB: u64 = 1 << 20;
/// CDXC:Release 2026-12-26 WHY:
/// The two programs that make up almost all of the app share a lot of code, and only a window that reaches from one into the other stores it once: 62 MB for both on 14.2.0 against 88 MB in today's disk image, which packs 4 MB pieces on their own. Unpacking needs this much memory for a few seconds and packing about ten times as much, so the window is no wider than the programs and never above this.
const WIDEST_WINDOW: u64 = 384 * MIB;
/// LZMA2 stores a window as one of these sizes, times a power of two.
const WINDOW_STEPS: [u64; 6] = [64, 96, 128, 192, 256, 384];
/// Smaller programs would not gain from the filter's stream and sort better with the other files.
const SMALLEST_PROGRAM: u64 = 64 * 1024;

fn main() -> ExitCode {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [app, output] = arguments.as_slice() else {
        eprintln!("Usage: ghostex-mac-installer-pack <Ghostex.app> <Ghostex.tar.xz>");
        return ExitCode::from(2);
    };
    match pack(app, output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Packing {} failed: {error}", app.display());
            ExitCode::FAILURE
        }
    }
}

struct Entry {
    /// From the app's parent folder, so it starts with `Ghostex.app/`.
    name: PathBuf,
    path: PathBuf,
    metadata: Metadata,
}

fn pack(app: &Path, output: &Path) -> Result<()> {
    let parent = app
        .parent()
        .ok_or("the app has no parent folder")?
        .to_path_buf();
    let mut entries = Vec::new();
    collect(&parent, app, &mut entries)?;

    let (mut programs, mut others, mut folders) = (Vec::new(), Vec::new(), Vec::new());
    for entry in entries {
        if entry.metadata.is_dir() {
            folders.push(entry);
        } else if is_program(&entry)? {
            programs.push(entry);
        } else {
            others.push(entry);
        }
    }
    // Files of one kind side by side pack tighter.
    others.sort_by(|a, b| (a.name.extension(), &a.name).cmp(&(b.name.extension(), &b.name)));

    let program_bytes: u64 = programs.iter().map(|entry| entry.metadata.len()).sum();
    let window = window_for(program_bytes);
    eprintln!(
        "Packing {} programs ({} MiB, {} MiB window) and {} other files",
        programs.len(),
        program_bytes / MIB,
        window / MIB,
        others.len()
    );

    let file = BufWriter::new(File::create(output)?);
    let mut archive = tar::Builder::new(TwoStreams::new(file, program_stream(window)?));
    for entry in folders.iter().chain(&programs) {
        append(&mut archive, entry)?;
    }
    archive.get_mut().start_second(other_stream()?)?;
    for entry in &others {
        append(&mut archive, entry)?;
    }
    let streams = archive.into_inner()?;
    let unpacked_bytes = streams.written;
    streams.finish()?;

    let everything: Vec<&Entry> = folders.iter().chain(&programs).chain(&others).collect();
    compare_with_unpacked(output, &everything, unpacked_bytes)?;
    eprintln!(
        "Packed {} bytes into {} bytes; every file came back the same",
        unpacked_bytes,
        fs::metadata(output)?.len()
    );
    println!("unpacked-bytes {unpacked_bytes}");
    Ok(())
}

fn collect(parent: &Path, path: &Path, entries: &mut Vec<Entry>) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    let kind = metadata.file_type();
    if !(kind.is_dir() || kind.is_file() || kind.is_symlink()) {
        return Err(format!("{} is not a file, folder or link", path.display()).into());
    }
    entries.push(Entry {
        name: path.strip_prefix(parent)?.to_path_buf(),
        path: path.to_path_buf(),
        metadata,
    });
    if kind.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(path)?
            .map(|child| child.map(|child| child.path()))
            .collect::<io::Result<_>>()?;
        children.sort();
        for child in children {
            collect(parent, &child, entries)?;
        }
    }
    Ok(())
}

/// A Mach-O program or library, for one processor or several.
fn is_program(entry: &Entry) -> Result<bool> {
    if !entry.metadata.is_file() || entry.metadata.len() < SMALLEST_PROGRAM {
        return Ok(false);
    }
    let mut magic = [0_u8; 4];
    File::open(&entry.path)?.read_exact(&mut magic)?;
    Ok(matches!(
        magic,
        [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe]
    ))
}

fn window_for(bytes: u64) -> u64 {
    WINDOW_STEPS
        .into_iter()
        .map(|step| step * MIB)
        .find(|window| *window >= bytes)
        .unwrap_or(WIDEST_WINDOW)
}

fn program_stream(window: u64) -> Result<Stream> {
    let mut lzma = LzmaOptions::new_preset(9 | PRESET_EXTREME)?;
    // xz's manual advises these three for ARM64 code, whose instructions are 4 bytes long.
    lzma.literal_context_bits(2)
        .literal_position_bits(2)
        .position_bits(2)
        .dict_size(window as u32);
    let mut filters = Filters::new();
    filters.arm64().lzma2(&lzma);
    Ok(Stream::new_stream_encoder(&filters, Check::Crc64)?)
}

fn other_stream() -> Result<Stream> {
    let lzma = LzmaOptions::new_preset(9 | PRESET_EXTREME)?;
    let mut filters = Filters::new();
    filters.lzma2(&lzma);
    Ok(Stream::new_stream_encoder(&filters, Check::Crc64)?)
}

/// Writes one tar as two xz streams in one file, which every xz reader joins again.
struct TwoStreams<W: Write> {
    encoder: Option<XzEncoder<W>>,
    written: u64,
}

impl<W: Write> TwoStreams<W> {
    fn new(output: W, stream: Stream) -> Self {
        Self {
            encoder: Some(XzEncoder::new_stream(output, stream)),
            written: 0,
        }
    }

    fn start_second(&mut self, stream: Stream) -> io::Result<()> {
        if let Some(encoder) = self.encoder.take() {
            self.encoder = Some(XzEncoder::new_stream(encoder.finish()?, stream));
        }
        Ok(())
    }

    fn finish(self) -> io::Result<()> {
        match self.encoder {
            Some(encoder) => encoder.finish()?.flush(),
            None => Ok(()),
        }
    }
}

impl<W: Write> Write for TwoStreams<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let encoder = self
            .encoder
            .as_mut()
            .ok_or_else(|| io::Error::other("the archive is closed"))?;
        let count = encoder.write(bytes)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn append<W: Write>(archive: &mut tar::Builder<W>, entry: &Entry) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(entry.metadata.permissions().mode() & 0o7777);
    header.set_mtime(entry.metadata.mtime().max(0) as u64);
    header.set_uid(0);
    header.set_gid(0);
    header.set_size(0);
    if entry.metadata.is_dir() {
        header.set_entry_type(tar::EntryType::Directory);
        archive.append_data(&mut header, &entry.name, io::empty())?;
    } else if entry.metadata.is_symlink() {
        header.set_entry_type(tar::EntryType::Symlink);
        archive.append_link(&mut header, &entry.name, fs::read_link(&entry.path)?)?;
    } else {
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(entry.metadata.len());
        archive.append_data(
            &mut header,
            &entry.name,
            BufReader::with_capacity(1 << 20, File::open(&entry.path)?),
        )?;
    }
    Ok(())
}

fn compare_with_unpacked(archive: &Path, entries: &[&Entry], unpacked_bytes: u64) -> Result<()> {
    let folder = archive.with_extension("check");
    if folder.exists() {
        return Err(format!("{} is in the way", folder.display()).into());
    }
    fs::create_dir(&folder)?;
    let result = compare(archive, &folder, entries, unpacked_bytes);
    fs::remove_dir_all(&folder)?;
    result
}

fn compare(archive: &Path, folder: &Path, entries: &[&Entry], unpacked_bytes: u64) -> Result<()> {
    let progress = Progress::default();
    payload::unpack(archive, folder, &progress).map_err(|error| error.to_string())?;
    if progress.unpacked() != unpacked_bytes {
        return Err(format!(
            "{} bytes came back instead of {unpacked_bytes}",
            progress.unpacked()
        )
        .into());
    }
    let mut unpacked = Vec::new();
    collect(folder, &folder.join("Ghostex.app"), &mut unpacked)?;
    if unpacked.len() != entries.len() {
        return Err(format!(
            "{} files came back instead of {}",
            unpacked.len(),
            entries.len()
        )
        .into());
    }
    for entry in entries {
        let copy = folder.join(&entry.name);
        let metadata = fs::symlink_metadata(&copy)?;
        let same = metadata.file_type() == entry.metadata.file_type()
            && if metadata.is_symlink() {
                fs::read_link(&copy)? == fs::read_link(&entry.path)?
            } else {
                metadata.permissions().mode() == entry.metadata.permissions().mode()
                    && metadata.mtime() == entry.metadata.mtime()
                    && (metadata.is_dir() || fs::read(&copy)? == fs::read(&entry.path)?)
            };
        if !same {
            return Err(format!("{} came back different", entry.name.display()).into());
        }
    }
    Ok(())
}
