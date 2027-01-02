//! Reading a component archive, `.tar.gz` or `.tar.xz`, told apart by its first bytes.
//!
//! CDXC:FirstUseParts 2026-12-26 WHY: xz packs these files much smaller, but an archive that is
//! already published keeps its packing (its SHA-256 is its identity, and a new one would make
//! everyone download CEF again for nothing), so both kinds are read for as long as an app can seal
//! either.

use std::fs::File;
use std::io::{self, Read, Seek as _};
use std::path::{Component, Path};

const XZ_MAGIC: [u8; 6] = [0xfd, b'7', b'z', b'X', b'Z', 0x00];
/// More than `xz -9e` needs (64 MiB of dictionary); an archive asking for more is refused.
const XZ_MEMORY_LIMIT: u64 = 160 * 1024 * 1024;

/// The tar stream inside `archive`.
pub fn tar_stream(archive: &Path) -> io::Result<Box<dyn Read>> {
    let mut file = File::open(archive)?;
    let mut magic = [0_u8; 6];
    let read = file.read(&mut magic)?;
    file.rewind()?;
    if read == magic.len() && magic == XZ_MAGIC {
        let stream = liblzma::stream::Stream::new_stream_decoder(XZ_MEMORY_LIMIT, 0)
            .map_err(io::Error::other)?;
        return Ok(Box::new(liblzma::read::XzDecoder::new_stream(file, stream)));
    }
    Ok(Box::new(flate2::read::GzDecoder::new(file)))
}

/// Unpacks a checked archive into a new `staging` folder, in process.
///
/// CDXC:RemotePairing 2026-12-03 WHY: a component archive holds plain folders and files only.
/// Running `tar` from PATH, or letting the archive make links, special files or names outside
/// `staging`, would let what writes the files differ from what the signature checked, so any other
/// entry fails the install.
pub fn unpack_plain(archive: &Path, staging: &Path) -> Result<(), String> {
    std::fs::create_dir(staging).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(tar_stream(archive).map_err(|error| error.to_string())?);
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .path()
            .map_err(|error| error.to_string())?
            .into_owned();
        let plain = name
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !plain {
            return Err(format!(
                "the archive names {} outside its folder",
                name.display()
            ));
        }
        let target = staging.join(&name);
        match entry.header().entry_type() {
            tar::EntryType::Directory => {
                std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            }
            tar::EntryType::Regular => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map_err(|error| format!("{}: {error}", name.display()))?;
                io::copy(&mut entry, &mut output).map_err(|error| error.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let mode = entry.header().mode().unwrap_or(0o644) & 0o755;
                    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode))
                        .map_err(|error| error.to_string())?;
                }
            }
            tar::EntryType::XGlobalHeader | tar::EntryType::XHeader => {}
            other => {
                return Err(format!(
                    "the archive holds {} as {other:?}, which a component never has",
                    name.display()
                ));
            }
        }
    }
    Ok(())
}
