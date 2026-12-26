//! Release packaging for the Windows installer, run by tooling/release-gpui/windows.ps1.
//!
//! `store <Setup.exe>` rewrites the package Velopack embeds in its unsigned Setup.exe with uncompressed entries.
//! `bundle <launcher.exe> <Setup.exe> <installer.exe>` appends that Setup.exe, LZMA-compressed, to the Ghostex installer launcher (src/bin/ghostex_windows_installer.rs).
//!
//! CDXC:Release 2026-10-23 DECISION:
//! The user chose LZMA compression for the Windows installer: it was the largest download on the release page because Velopack packs every file with zip's Deflate, which left the 179 MB app executable at 53 MB, while LZMA (as in the macOS DMG) holds the whole app in about 54 MB instead of 87. Velopack's updater and Setup read only Deflate or uncompressed zip entries, so its Setup.exe carries the package uncompressed and the installer launcher carries that Setup.exe as one xz stream, unpacking it before it runs. The update packages (.nupkg) stay Deflate. Velopack copies the installed package into its packages folder, so a fresh install keeps the uncompressed package (about 250 MB) there until its first update replaces it.
//! SEE-ALSO: src/windows_installer_payload.rs (the trailer), src/bin/ghostex_windows_installer.rs (unpacking), tooling/release-gpui/windows.ps1 (pack and bundle phases).
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

#[path = "../windows_installer_payload.rs"]
mod windows_installer_payload;

#[cfg(target_os = "windows")]
fn main() -> std::process::ExitCode {
    let arguments: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let result = match arguments.as_slice() {
        [command, setup] if command.as_os_str() == "store" => windows::store(setup),
        [command, launcher, setup, installer] if command.as_os_str() == "bundle" => {
            windows::bundle(launcher, setup, installer)
        }
        _ => Err(
            "usage: ghostex-windows-installer-pack store <Setup.exe> | bundle <launcher.exe> <Setup.exe> <installer.exe>"
                .to_string(),
        ),
    };
    match result {
        Ok(message) => {
            println!("{message}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!(
        "ghostex-windows-installer-pack packages the Windows installer and runs on Windows only."
    );
    std::process::exit(2);
}

#[cfg(target_os = "windows")]
mod windows {
    use super::windows_installer_payload::{
        BCJ2_HEADER_LEN, BCJ2_RELAT_LIMIT, BCJ2_SUBSTREAM_DICT, Bcj2Header, LENGTH_LEN, MAGIC,
        VELOPACK_BUNDLE_SIGNATURE as BUNDLE_SIGNATURE, bcj2_encode, decode_payload_from_file,
    };
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, File},
        io::{self, Cursor, Read, Seek, SeekFrom, Write},
        path::Path,
    };

    pub(super) fn store(setup: &Path) -> Result<String, String> {
        let bytes =
            fs::read(setup).map_err(|error| format!("Reading {}: {error}", setup.display()))?;
        let signature = bytes
            .windows(BUNDLE_SIGNATURE.len())
            .position(|window| window == BUNDLE_SIGNATURE)
            .filter(|position| *position >= 16)
            .ok_or("Setup.exe has no Velopack bundle header")?;
        let header = signature - 16;
        let offset = u64::from_le_bytes(bytes[header..header + 8].try_into().unwrap()) as usize;
        let length =
            u64::from_le_bytes(bytes[header + 8..header + 16].try_into().unwrap()) as usize;
        // A signature appended after the package would be broken by the rewrite, so only an unsigned Setup.exe is accepted.
        if offset <= signature || length == 0 || offset.checked_add(length) != Some(bytes.len()) {
            return Err(format!(
                "Setup.exe's package (offset {offset}, length {length}) does not end the unsigned {}-byte file",
                bytes.len()
            ));
        }
        let prefix_pad = (4 - (offset % 4)) % 4;
        let aligned_offset = offset + prefix_pad;
        let mut original = zip::ZipArchive::new(Cursor::new(&bytes[offset..]))
            .map_err(|error| format!("Reading Setup.exe's package: {error}"))?;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..original.len() {
            let mut entry = original
                .by_index(index)
                .map_err(|error| error.to_string())?;
            let mut options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .large_file(entry.size() >= u64::from(u32::MAX));
            if let Some(modified) = entry.last_modified() {
                options = options.last_modified_time(modified);
            }
            // CDXC:Release 2026-12-26 WHY:
            // ARM64 instructions are 4 bytes wide and liblzma's ARM64 BCJ filter scans the XZ
            // stream only at 4-byte offsets from byte 0. Without ZIP data alignment, variable-length
            // local file headers shift stored PE files off 4-byte boundaries (in 14.2.0 ARM64,
            // ghostex-gpui-runtime.exe sat at offset % 4 == 3 and ghostex-screen.exe at % 4 == 2),
            // making the ARM64 filter a no-op for them. APPNOTE 4.6.11 DataStreamAlignment (0xa11e)
            // aligns every stored file's data_start to a multiple of 4 bytes inside Setup.exe (and
            // PE FileAlignment >= 512 keeps .text 4-byte aligned too), cutting the 14.2.0 ARM64
            // payload from 84.79 to 76.55 MB (-8.24 MB, +523 bytes raw). Both zip 8.6 (Velopack)
            // and zip 9.8 read 0xa11e natively, so the installer unpacker needs no padding logic.
            if !entry.is_dir() {
                options = options.with_alignment(4);
            }
            // zip 9: `name()` reports a name that is not valid UTF-8 as an error.
            let name = entry
                .name()
                .map_err(|error| error.to_string())?
                .into_owned();
            if entry.is_dir() {
                writer.add_directory(name.as_str(), options)
            } else {
                writer.start_file(name.as_str(), options)
            }
            .map_err(|error| format!("Writing {name}: {error}"))?;
            if !entry.is_dir() {
                io::copy(&mut entry, &mut writer)
                    .map_err(|error| format!("Copying {name}: {error}"))?;
            }
        }
        let stored = writer
            .finish()
            .map_err(|error| format!("Finishing the package: {error}"))?
            .into_inner();
        // The rewritten package must hold the same entries with the same contents and 4-byte alignment.
        let mut check =
            zip::ZipArchive::new(Cursor::new(&stored)).map_err(|error| error.to_string())?;
        if check.len() != original.len() {
            return Err("The uncompressed package lost entries".to_string());
        }
        for index in 0..original.len() {
            let before = original
                .by_index_raw(index)
                .map_err(|error| error.to_string())?;
            let after = check
                .by_index_raw(index)
                .map_err(|error| error.to_string())?;
            if before.name_raw() != after.name_raw()
                || before.crc32() != after.crc32()
                || before.size() != after.size()
            {
                return Err(format!(
                    "{} changed while being stored",
                    String::from_utf8_lossy(before.name_raw())
                ));
            }
            if !after.is_dir() {
                let data_start = after.data_start().ok_or_else(|| {
                    format!(
                        "{} has no local data offset after storing",
                        String::from_utf8_lossy(after.name_raw())
                    )
                })?;
                let absolute_offset = (aligned_offset as u64)
                    .checked_add(data_start)
                    .ok_or("Aligned package data offset overflowed")?;
                if absolute_offset % 4 != 0 {
                    return Err(format!(
                        "{} is not 4-byte aligned in Setup.exe (offset {absolute_offset})",
                        String::from_utf8_lossy(after.name_raw())
                    ));
                }
            }
        }
        let mut rewritten = bytes[..offset].to_vec();
        rewritten.resize(aligned_offset, 0);
        rewritten[header..header + 8].copy_from_slice(&(aligned_offset as u64).to_le_bytes());
        rewritten[header + 8..header + 16].copy_from_slice(&(stored.len() as u64).to_le_bytes());
        rewritten.extend_from_slice(&stored);
        let temporary = setup.with_extension("stored.tmp");
        fs::write(&temporary, &rewritten)
            .and_then(|()| fs::rename(&temporary, setup))
            .map_err(|error| format!("Writing {}: {error}", setup.display()))?;
        Ok(format!(
            "Stored the {} package entries of {} uncompressed (4-byte aligned, prefix pad {prefix_pad}): {length} -> {} bytes",
            original.len(),
            setup.display(),
            stored.len()
        ))
    }

    struct HashSink {
        hasher: Sha256,
        bytes: u64,
    }

    impl Write for HashSink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.hasher.update(buf);
            self.bytes += buf.len() as u64;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn compress_xz_buffer(
        data: &[u8],
        dict_size: u32,
        lc: u32,
        lp: u32,
        pb: u32,
    ) -> Result<Vec<u8>, String> {
        let mut filters = liblzma::stream::Filters::new();
        let mut lzma2 =
            liblzma::stream::LzmaOptions::new_preset(9 | liblzma::stream::PRESET_EXTREME)
                .map_err(|error| format!("Configuring the LZMA2 options: {error}"))?;
        lzma2
            .dict_size(dict_size)
            .literal_context_bits(lc)
            .literal_position_bits(lp)
            .position_bits(pb);
        filters.lzma2(&lzma2);
        let stream =
            liblzma::stream::Stream::new_stream_encoder(&filters, liblzma::stream::Check::Crc64)
                .map_err(|error| format!("Starting the LZMA encoder: {error}"))?;
        let mut out = Vec::new();
        let mut encoder = liblzma::write::XzEncoder::new_stream(&mut out, stream);
        encoder
            .write_all(data)
            .map_err(|error| format!("Compressing BCJ2 sub-stream: {error}"))?;
        encoder
            .finish()
            .map_err(|error| format!("Finishing BCJ2 sub-stream: {error}"))?;
        Ok(out)
    }

    fn write_bcj2_payload(
        setup: &Path,
        output: &mut File,
        launcher_len: u64,
    ) -> Result<(u64, u64, [u8; 32]), String> {
        let setup_bytes =
            fs::read(setup).map_err(|error| format!("Reading {}: {error}", setup.display()))?;
        let uncompressed_len = setup_bytes.len() as u64;
        let setup_sha: [u8; 32] = Sha256::digest(&setup_bytes).into();
        let streams = bcj2_encode(&setup_bytes, BCJ2_RELAT_LIMIT);
        drop(setup_bytes);
        eprintln!(
            "BCJ2 split {uncompressed_len} bytes -> main {}, call {}, jump {}, range {}",
            streams.main.len(),
            streams.call.len(),
            streams.jump.len(),
            streams.range.len()
        );

        let call_compressed = compress_xz_buffer(&streams.call, BCJ2_SUBSTREAM_DICT, 0, 2, 2)?;
        let jump_compressed = compress_xz_buffer(&streams.jump, BCJ2_SUBSTREAM_DICT, 0, 2, 2)?;
        drop(streams.call);
        drop(streams.jump);
        eprintln!(
            "Compressed BCJ2 call ({} bytes) and jump ({} bytes); compressing main stream...",
            call_compressed.len(),
            jump_compressed.len()
        );

        output
            .write_all(&[0u8; BCJ2_HEADER_LEN])
            .map_err(|error| format!("Writing BCJ2 header placeholder: {error}"))?;
        let main_start = output
            .stream_position()
            .map_err(|error| error.to_string())?;

        let mut filters = liblzma::stream::Filters::new();
        let mut lzma2 =
            liblzma::stream::LzmaOptions::new_preset(9 | liblzma::stream::PRESET_EXTREME)
                .map_err(|error| format!("Configuring the main LZMA2 options: {error}"))?;
        lzma2.dict_size(384 << 20);
        filters.lzma2(&lzma2);
        let stream =
            liblzma::stream::Stream::new_stream_encoder(&filters, liblzma::stream::Check::Crc64)
                .map_err(|error| format!("Starting the main LZMA encoder: {error}"))?;
        let mut encoder = liblzma::write::XzEncoder::new_stream(&mut *output, stream);
        let main_total = streams.main.len();
        let mut next_report = 64 << 20;
        let mut offset = 0usize;
        for chunk in streams.main.chunks(1 << 20) {
            encoder
                .write_all(chunk)
                .map_err(|error| format!("Compressing BCJ2 main stream: {error}"))?;
            offset += chunk.len();
            if offset >= next_report {
                eprintln!(
                    "Compressed {}/{} MiB of BCJ2 main stream",
                    offset >> 20,
                    main_total >> 20
                );
                next_report += 64 << 20;
            }
        }
        encoder
            .finish()
            .map_err(|error| format!("Finishing BCJ2 main stream: {error}"))?;
        drop(streams.main);
        let main_len = output
            .stream_position()
            .map_err(|error| error.to_string())?
            - main_start;

        output
            .write_all(&call_compressed)
            .map_err(|error| format!("Writing BCJ2 call stream: {error}"))?;
        output
            .write_all(&jump_compressed)
            .map_err(|error| format!("Writing BCJ2 jump stream: {error}"))?;
        output
            .write_all(&streams.range)
            .map_err(|error| format!("Writing BCJ2 range stream: {error}"))?;

        let header = Bcj2Header {
            uncompressed_len,
            main_len,
            call_len: call_compressed.len() as u64,
            jump_len: jump_compressed.len() as u64,
            range_len: streams.range.len() as u64,
            sha256: setup_sha,
        };
        let payload_len = header
            .total_payload_len()
            .map_err(|error| error.to_string())?;
        let end_pos = output
            .stream_position()
            .map_err(|error| error.to_string())?;
        if end_pos - launcher_len != payload_len {
            return Err("BCJ2 payload length mismatch after writing streams".to_string());
        }
        output
            .seek(SeekFrom::Start(launcher_len))
            .map_err(|error| error.to_string())?;
        output
            .write_all(&header.to_bytes())
            .map_err(|error| format!("Writing BCJ2 header: {error}"))?;
        output
            .seek(SeekFrom::Start(end_pos))
            .map_err(|error| error.to_string())?;
        Ok((payload_len, uncompressed_len, setup_sha))
    }

    fn write_xz_payload(
        setup: &Path,
        output: &mut File,
        launcher_len: u64,
    ) -> Result<(u64, u64, [u8; 32]), String> {
        let mut filters = liblzma::stream::Filters::new();
        #[cfg(target_arch = "x86_64")]
        filters.x86();
        #[cfg(target_arch = "aarch64")]
        filters.arm64();
        let mut lzma2 =
            liblzma::stream::LzmaOptions::new_preset(9 | liblzma::stream::PRESET_EXTREME)
                .map_err(|error| format!("Configuring the LZMA2 options: {error}"))?;
        lzma2.dict_size(384 << 20);
        filters.lzma2(&lzma2);
        let stream =
            liblzma::stream::Stream::new_stream_encoder(&filters, liblzma::stream::Check::Crc64)
                .map_err(|error| format!("Starting the LZMA encoder: {error}"))?;
        let mut encoder = liblzma::write::XzEncoder::new_stream(&mut *output, stream);
        let mut setup_hash = Sha256::new();
        let mut source =
            File::open(setup).map_err(|error| format!("Opening {}: {error}", setup.display()))?;
        let total_bytes = source.metadata().map_err(|error| error.to_string())?.len();
        let mut buffer = vec![0_u8; 1 << 20];
        let mut written = 0u64;
        let mut next_report = 64u64 << 20;
        loop {
            let count = source
                .read(&mut buffer)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            setup_hash.update(&buffer[..count]);
            encoder
                .write_all(&buffer[..count])
                .map_err(|error| format!("Compressing: {error}"))?;
            written += count as u64;
            if written >= next_report {
                eprintln!(
                    "Compressed {}/{} MiB of XZ payload",
                    written >> 20,
                    total_bytes >> 20
                );
                next_report += 64u64 << 20;
            }
        }
        encoder
            .finish()
            .map_err(|error| format!("Compressing: {error}"))?;
        let payload_len = output
            .stream_position()
            .map_err(|error| error.to_string())?
            - launcher_len;
        Ok((payload_len, written, setup_hash.finalize().into()))
    }

    pub(super) fn bundle(
        launcher: &Path,
        setup: &Path,
        installer: &Path,
    ) -> Result<String, String> {
        let mut output = File::create(installer)
            .map_err(|error| format!("Creating {}: {error}", installer.display()))?;
        let launcher_len = io::copy(
            &mut File::open(launcher)
                .map_err(|error| format!("Opening {}: {error}", launcher.display()))?,
            &mut output,
        )
        .map_err(|error| format!("Copying the launcher: {error}"))?;
        // CDXC:Release 2026-12-26 WHY:
        // MtStreamBuilder split the stored Setup.exe into three independent XZ blocks with a
        // 64 MiB dictionary and no branch/call/jump filter, so LZMA2 could not match shared Rust
        // code across ghostex-gpui-runtime.exe (262 MB x64 / 219 MB arm64) and gxserver.exe
        // (206 MB x64 / 166 MB arm64).
        // - ARM64 uses a single solid XZ stream with the ARM64 BCJ filter and 384 MiB dictionary
        //   over the 4-byte aligned stored ZIP (v14.2.0: 98.30 -> 76.55 MB, -21.75 MB; unpacks in
        //   4.1s using 388 MiB RAM).
        // - x64 uses the GXBCJ2 4-stream container (BCJ2 filter + 384 MiB LZMA2 main + 4 MiB
        //   lc=0/lp=2/pb=2 LZMA2 call/jump + raw range stream; v14.2.0: 112.81 -> 87.01 MB,
        //   -25.80 MB; unpacks in 4.9s using 396 MiB RAM via four streaming handles).
        // Packing peaks at ~4.5 GiB RAM on the 16 GiB CI runners, and ghostex-windows-installer.exe
        // decodes both formats through the shared windows_installer_payload::decode_payload_from_file.
        let (payload_len, setup_len, setup_sha) = if cfg!(target_arch = "x86_64") {
            write_bcj2_payload(setup, &mut output, launcher_len)?
        } else {
            write_xz_payload(setup, &mut output, launcher_len)?
        };
        output.write_all(MAGIC).map_err(|error| error.to_string())?;
        output
            .write_all(&payload_len.to_le_bytes()[..LENGTH_LEN])
            .map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        drop(output);

        // Unpack what was written through the same decoder the launcher runs, and verify every byte.
        let mut sink = HashSink {
            hasher: Sha256::new(),
            bytes: 0,
        };
        let decoded_len = decode_payload_from_file(installer, launcher_len, payload_len, &mut sink)
            .map_err(|error| format!("Unpacking the written payload: {error}"))?;
        let unpacked_sha: [u8; 32] = sink.hasher.finalize().into();
        if decoded_len != setup_len || sink.bytes != setup_len || unpacked_sha != setup_sha {
            return Err("The compressed Setup.exe does not unpack to the original".to_string());
        }
        Ok(format!(
            "Bundled {} into {}: {} bytes of {} payload after the {launcher_len}-byte launcher",
            setup.display(),
            installer.display(),
            payload_len,
            if cfg!(target_arch = "x86_64") {
                "BCJ2+XZ"
            } else {
                "XZ"
            }
        ))
    }
}
