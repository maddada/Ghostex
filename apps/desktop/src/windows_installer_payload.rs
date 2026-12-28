//! The end of the Windows installer: the compressed Velopack Setup.exe, this marker, then the payload's length.
//! Written by src/bin/ghostex_windows_installer_pack.rs at release time, read by src/bin/ghostex_windows_installer.rs.
//!
//! CDXC:Release 2026-12-26 WHY:
//! Windows ARM64 installers carry a single-stream XZ payload (ARM64 BCJ + LZMA2 384 MiB dict).
//! Windows x64 installers carry a `GXBCJ2` multi-stream payload: a safe-Rust implementation of
//! Igor Pavlov's Public Domain BCJ2 filter splits Setup.exe into four streams (`main`, `call`,
//! `jump`, `range`), compressing `main` with XZ/LZMA2 (384 MiB dict) and `call`/`jump` with
//! XZ/LZMA2 (4 MiB dict, lc=0, lp=2, pb=2) through the existing `liblzma` crate, while storing
//! the range-coded decision stream raw. On v14.2.0 x64 this cuts the compressed payload from
//! 99.61 MB (x86 BCJ XZ) to 87.01 MB (-12.59 MB, beating 7-Zip's 87.80 MB), unpacks in ~4.9s
//! using ~396 MiB peak RAM via four streaming file handles, adds ~15 KB to the installer binary,
//! and requires zero new third-party dependencies or external packaging tools.

use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Marks a compressed payload (single-stream XZ or `GXBCJ2` multi-stream XZ). Installers before
/// 2026-10-23 carried the Setup.exe uncompressed behind `GXSETUP1TRAILER!`.
pub(crate) const MAGIC: &[u8; 16] = b"GXSETUP2TRAILER!";
/// The compressed payload's length, a little-endian u64 after the marker.
pub(crate) const LENGTH_LEN: usize = 8;
/// The 32 bytes after the package offset and length (two little-endian u64s) in Velopack's Setup.exe (`BUNDLE_PLACEHOLDER` in velopack's src/bins/src/setup.rs).
pub(crate) const VELOPACK_BUNDLE_SIGNATURE: [u8; 32] = [
    0x94, 0xf0, 0xb1, 0x7b, 0x68, 0x93, 0xe0, 0x29, 0x37, 0xeb, 0x34, 0xef, 0x53, 0xaa, 0xe7, 0xd4,
    0x2b, 0x54, 0xf5, 0x70, 0x7e, 0xf5, 0xd6, 0xf5, 0x78, 0x54, 0x98, 0x3e, 0x5e, 0x94, 0xed, 0x7d,
];

/// Header prefix for a 4-stream BCJ2 + XZ payload inside `GXSETUP2TRAILER!`.
/// Distinct from the XZ stream magic (`\xFD7zXZ\x00`), so the installer detects the format automatically.
#[allow(dead_code)]
pub(crate) const BCJ2_MAGIC: &[u8; 8] = b"GXBCJ2\x00\x01";
/// Fixed header size: 8-byte magic + 5 little-endian u64 lengths + 32-byte SHA-256 of Setup.exe.
#[allow(dead_code)]
pub(crate) const BCJ2_HEADER_LEN: usize = 80;
/// Signed displacement window (+/-256 MiB) for converting x86-64 CALL/JMP/Jcc targets: spans the
/// full `.text` of `ghostex-gpui-runtime.exe` (262 MB) and `gxserver.exe` (206 MB) while rejecting
/// cross-binary false positives in data sections (measured on 14.2.0 x64: 87.01 MB vs 87.24 MB
/// unlimited, 88.70 MB at 128 MiB, 93.50 MB at 64 MiB).
#[allow(dead_code)]
pub(crate) const BCJ2_RELAT_LIMIT: u32 = 256 << 20;
/// Dictionary size for the BCJ2 `call` and `jump` XZ sub-streams (4 MiB with lc=0, lp=2, pb=2).
#[allow(dead_code)]
pub(crate) const BCJ2_SUBSTREAM_DICT: u32 = 4 << 20;

#[allow(dead_code)]
const NUM_BIT_MODEL_TOTAL_BITS: u32 = 11;
#[allow(dead_code)]
const BIT_MODEL_TOTAL: u32 = 1 << NUM_BIT_MODEL_TOTAL_BITS;
#[allow(dead_code)]
const NUM_MOVE_BITS: u32 = 5;
#[allow(dead_code)]
const TOP_VALUE: u32 = 1 << 24;
#[allow(dead_code)]
const STREAM_BUF_LEN: usize = 64 * 1024;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bcj2Header {
    pub(crate) uncompressed_len: u64,
    pub(crate) main_len: u64,
    pub(crate) call_len: u64,
    pub(crate) jump_len: u64,
    pub(crate) range_len: u64,
    pub(crate) sha256: [u8; 32],
}

#[allow(dead_code)]
impl Bcj2Header {
    pub(crate) fn to_bytes(self) -> [u8; BCJ2_HEADER_LEN] {
        let mut out = [0u8; BCJ2_HEADER_LEN];
        out[0..8].copy_from_slice(BCJ2_MAGIC);
        out[8..16].copy_from_slice(&self.uncompressed_len.to_le_bytes());
        out[16..24].copy_from_slice(&self.main_len.to_le_bytes());
        out[24..32].copy_from_slice(&self.call_len.to_le_bytes());
        out[32..40].copy_from_slice(&self.jump_len.to_le_bytes());
        out[40..48].copy_from_slice(&self.range_len.to_le_bytes());
        out[48..80].copy_from_slice(&self.sha256);
        out
    }

    pub(crate) fn parse(bytes: &[u8; BCJ2_HEADER_LEN]) -> io::Result<Self> {
        if &bytes[0..8] != BCJ2_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid BCJ2 payload header magic",
            ));
        }
        let uncompressed_len = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let main_len = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
        let call_len = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
        let jump_len = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
        let range_len = u64::from_le_bytes(bytes[40..48].try_into().unwrap());
        if range_len < 5 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "BCJ2 range stream is shorter than its 5-byte header",
            ));
        }
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&bytes[48..80]);
        Ok(Self {
            uncompressed_len,
            main_len,
            call_len,
            jump_len,
            range_len,
            sha256,
        })
    }

    pub(crate) fn total_payload_len(&self) -> io::Result<u64> {
        (BCJ2_HEADER_LEN as u64)
            .checked_add(self.main_len)
            .and_then(|v| v.checked_add(self.call_len))
            .and_then(|v| v.checked_add(self.jump_len))
            .and_then(|v| v.checked_add(self.range_len))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "BCJ2 payload length overflowed")
            })
    }
}

#[allow(dead_code)]
pub(crate) struct Bcj2Streams {
    pub(crate) main: Vec<u8>,
    pub(crate) call: Vec<u8>,
    pub(crate) jump: Vec<u8>,
    pub(crate) range: Vec<u8>,
}

#[allow(dead_code)]
#[inline(always)]
fn is_jcc(prev: u8, byte: u8) -> bool {
    prev == 0x0F && (byte & 0xF0) == 0x80
}

#[allow(dead_code)]
#[inline(always)]
fn prob_index(prev: u8, byte: u8) -> usize {
    if byte == 0xE8 {
        2 + usize::from(prev)
    } else if byte == 0xE9 {
        0
    } else {
        1
    }
}

#[allow(dead_code)]
struct RangeEncoder {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    out: Vec<u8>,
}

#[allow(dead_code)]
impl RangeEncoder {
    fn new() -> Self {
        Self {
            low: 0,
            range: 0xFFFF_FFFF,
            cache: 0,
            cache_size: 1,
            out: Vec::with_capacity(512 * 1024),
        }
    }

    #[inline(always)]
    fn shift_low(&mut self) {
        let low_hi = (self.low >> 32) as u32;
        if low_hi != 0 || (self.low as u32) < 0xFF00_0000 {
            let mut temp = self.cache;
            loop {
                self.out.push(temp.wrapping_add(low_hi as u8));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low as u32) >> 24) as u8;
        }
        self.cache_size += 1;
        self.low = u64::from((self.low as u32) << 8);
    }

    #[inline(always)]
    fn encode_bit(&mut self, prob: &mut u16, bit: bool) {
        let p = u32::from(*prob);
        let bound = (self.range >> NUM_BIT_MODEL_TOTAL_BITS) * p;
        if !bit {
            self.range = bound;
            *prob = (p + ((BIT_MODEL_TOTAL - p) >> NUM_MOVE_BITS)) as u16;
        } else {
            self.low += u64::from(bound);
            self.range -= bound;
            *prob = (p - (p >> NUM_MOVE_BITS)) as u16;
        }
        if self.range < TOP_VALUE {
            self.range <<= 8;
            self.shift_low();
        }
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

/// Splits an x86-64 binary stream into BCJ2's four streams (`main`, `call`, `jump`, `range`).
#[allow(dead_code)]
pub(crate) fn bcj2_encode(src: &[u8], relat_limit: u32) -> Bcj2Streams {
    let mut main = Vec::with_capacity(src.len());
    let mut call = Vec::with_capacity(src.len() / 16);
    let mut jump = Vec::with_capacity(src.len() / 32);
    let mut rc = RangeEncoder::new();
    let mut probs = [(BIT_MODEL_TOTAL / 2) as u16; 258];

    let file_size: u32 = u32::try_from(src.len()).unwrap_or(0);
    let mut prev: u8 = 0;
    let mut index: usize = 0;
    let len = src.len();

    while index < len {
        let byte = src[index];
        main.push(byte);
        let remaining = len - index - 1;
        if remaining >= 4 && (byte == 0xE8 || byte == 0xE9 || is_jcc(prev, byte)) {
            let rel = u32::from_le_bytes([
                src[index + 1],
                src[index + 2],
                src[index + 3],
                src[index + 4],
            ]);
            let ip_after = (index as u32).wrapping_add(5);
            let dest = ip_after.wrapping_add(rel);
            let ok_file = file_size == 0 || dest < file_size;
            let ok_rel =
                relat_limit == 0 || rel.wrapping_add(relat_limit) < relat_limit.wrapping_shl(1);
            let convert = ok_file && ok_rel;
            let pidx = prob_index(prev, byte);
            rc.encode_bit(&mut probs[pidx], convert);
            if convert {
                let be = dest.to_be_bytes();
                if byte == 0xE8 {
                    call.extend_from_slice(&be);
                } else {
                    jump.extend_from_slice(&be);
                }
                prev = src[index + 4];
                index += 5;
                continue;
            }
        }
        prev = byte;
        index += 1;
    }

    Bcj2Streams {
        main,
        call,
        jump,
        range: rc.finish(),
    }
}

#[allow(dead_code)]
struct FastReader<R: Read> {
    reader: R,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
}

#[allow(dead_code)]
impl<R: Read> FastReader<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buf: vec![0u8; STREAM_BUF_LEN],
            pos: 0,
            len: 0,
        }
    }

    fn refill(&mut self) -> io::Result<bool> {
        self.pos = 0;
        self.len = self.reader.read(&mut self.buf)?;
        Ok(self.len > 0)
    }

    #[inline(always)]
    fn read_u8(&mut self) -> io::Result<u8> {
        if self.pos == self.len && !self.refill()? {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Unexpected end of BCJ2 sub-stream",
            ));
        }
        let byte = self.buf[self.pos];
        self.pos += 1;
        Ok(byte)
    }

    #[inline(always)]
    fn read_be_u32(&mut self) -> io::Result<u32> {
        if self.pos + 4 <= self.len {
            let pos = self.pos;
            self.pos += 4;
            Ok(u32::from_be_bytes([
                self.buf[pos],
                self.buf[pos + 1],
                self.buf[pos + 2],
                self.buf[pos + 3],
            ]))
        } else {
            let b0 = self.read_u8()?;
            let b1 = self.read_u8()?;
            let b2 = self.read_u8()?;
            let b3 = self.read_u8()?;
            Ok(u32::from_be_bytes([b0, b1, b2, b3]))
        }
    }

    fn ensure_eof(&mut self) -> io::Result<()> {
        if self.pos < self.len || self.refill()? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unexpected trailing bytes in BCJ2 sub-stream",
            ));
        }
        Ok(())
    }
}

/// Reconstructs the original byte stream from BCJ2's four decoded streams.
#[allow(dead_code)]
pub(crate) fn bcj2_decode<R0: Read, R1: Read, R2: Read, R3: Read, W: Write>(
    main_reader: R0,
    call_reader: R1,
    jump_reader: R2,
    range_reader: R3,
    uncompressed_len: u64,
    mut writer: W,
) -> io::Result<()> {
    let mut main = FastReader::new(main_reader);
    let mut call = FastReader::new(call_reader);
    let mut jump = FastReader::new(jump_reader);
    let mut range_in = FastReader::new(range_reader);

    let first_byte = range_in.read_u8()?;
    if first_byte != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid BCJ2 range coder header byte",
        ));
    }
    let mut code = range_in.read_be_u32()?;
    let mut range: u32 = 0xFFFF_FFFF;
    let mut probs = [(BIT_MODEL_TOTAL / 2) as u16; 258];

    let mut out_buf = Vec::with_capacity(STREAM_BUF_LEN);
    let mut written: u64 = 0;
    let mut prev: u8 = 0;

    while written < uncompressed_len {
        let byte = main.read_u8()?;
        out_buf.push(byte);
        written += 1;
        let remaining = uncompressed_len - written;

        if remaining >= 4 && (byte == 0xE8 || byte == 0xE9 || is_jcc(prev, byte)) {
            let pidx = prob_index(prev, byte);
            let p = u32::from(probs[pidx]);
            let bound = (range >> NUM_BIT_MODEL_TOTAL_BITS) * p;
            let bit = if code < bound {
                range = bound;
                probs[pidx] = (p + ((BIT_MODEL_TOTAL - p) >> NUM_MOVE_BITS)) as u16;
                false
            } else {
                range -= bound;
                code -= bound;
                probs[pidx] = (p - (p >> NUM_MOVE_BITS)) as u16;
                true
            };
            if range < TOP_VALUE {
                range <<= 8;
                code = (code << 8) | u32::from(range_in.read_u8()?);
            }
            if bit {
                let dest = if byte == 0xE8 {
                    call.read_be_u32()?
                } else {
                    jump.read_be_u32()?
                };
                written += 4;
                let rel = dest.wrapping_sub(written as u32);
                let le = rel.to_le_bytes();
                out_buf.extend_from_slice(&le);
                prev = le[3];
            } else {
                prev = byte;
            }
        } else {
            prev = byte;
        }

        if out_buf.len() >= STREAM_BUF_LEN - 4096 {
            writer.write_all(&out_buf)?;
            out_buf.clear();
        }
    }

    if !out_buf.is_empty() {
        writer.write_all(&out_buf)?;
    }
    main.ensure_eof()?;
    call.ensure_eof()?;
    jump.ensure_eof()?;
    range_in.ensure_eof()?;
    Ok(())
}

#[allow(dead_code)]
struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    written: u64,
}

#[allow(dead_code)]
impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(buf)?;
        self.hasher.update(&buf[..count]);
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Decodes a `GXBCJ2` payload at `payload_start..payload_start + payload_len` in `path`, opening
/// four streaming file slices so peak memory stays bounded by the LZMA2 dictionaries (~396 MiB)
/// and verifying the full SHA-256 stored in the header.
#[allow(dead_code)]
pub(crate) fn decode_bcj2_payload_with<D, F, W>(
    path: &Path,
    payload_start: u64,
    payload_len: u64,
    make_xz_decoder: F,
    writer: W,
) -> io::Result<u64>
where
    D: Read,
    F: Fn(io::Take<File>) -> D,
    W: Write,
{
    let mut header_file = File::open(path)?;
    header_file.seek(SeekFrom::Start(payload_start))?;
    let mut raw_header = [0u8; BCJ2_HEADER_LEN];
    header_file.read_exact(&mut raw_header)?;
    drop(header_file);

    let header = Bcj2Header::parse(&raw_header)?;
    if header.total_payload_len()? != payload_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "BCJ2 payload header length does not match trailer length",
        ));
    }

    let open_slice = |offset: u64, len: u64| -> io::Result<io::Take<File>> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(file.take(len))
    };

    let main_offset = payload_start
        .checked_add(BCJ2_HEADER_LEN as u64)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "BCJ2 stream offset overflow"))?;
    let call_offset = main_offset
        .checked_add(header.main_len)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "BCJ2 stream offset overflow"))?;
    let jump_offset = call_offset
        .checked_add(header.call_len)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "BCJ2 stream offset overflow"))?;
    let range_offset = jump_offset
        .checked_add(header.jump_len)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "BCJ2 stream offset overflow"))?;

    let main_dec = make_xz_decoder(open_slice(main_offset, header.main_len)?);
    let call_dec = make_xz_decoder(open_slice(call_offset, header.call_len)?);
    let jump_dec = make_xz_decoder(open_slice(jump_offset, header.jump_len)?);
    let range_dec = open_slice(range_offset, header.range_len)?;

    let mut hashed = HashingWriter {
        inner: writer,
        hasher: Sha256::new(),
        written: 0,
    };
    bcj2_decode(
        main_dec,
        call_dec,
        jump_dec,
        range_dec,
        header.uncompressed_len,
        &mut hashed,
    )?;
    hashed.flush()?;
    if hashed.written != header.uncompressed_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Decoded BCJ2 payload length does not match header",
        ));
    }
    let digest: [u8; 32] = hashed.hasher.finalize().into();
    if digest != header.sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Decoded BCJ2 payload failed SHA-256 integrity check",
        ));
    }
    Ok(hashed.written)
}

/// Decodes either a `GXBCJ2` multi-stream payload (Windows x64) or a single-stream XZ payload
/// (Windows ARM64 and earlier 14.x installers) from `path` at `payload_start..payload_start + payload_len`.
#[cfg(target_os = "windows")]
pub(crate) fn decode_payload_from_file<W: Write>(
    path: &Path,
    payload_start: u64,
    payload_len: u64,
    mut writer: W,
) -> io::Result<u64> {
    let mut probe = File::open(path)?;
    probe.seek(SeekFrom::Start(payload_start))?;
    let is_bcj2 = if payload_len >= BCJ2_HEADER_LEN as u64 {
        let mut magic = [0u8; 8];
        probe.read_exact(&mut magic)?;
        &magic == BCJ2_MAGIC
    } else {
        false
    };
    if is_bcj2 {
        drop(probe);
        decode_bcj2_payload_with(
            path,
            payload_start,
            payload_len,
            |slice| {
                liblzma::read::XzDecoder::new(io::BufReader::with_capacity(STREAM_BUF_LEN, slice))
            },
            writer,
        )
    } else {
        probe.seek(SeekFrom::Start(payload_start))?;
        let mut decoder = liblzma::read::XzDecoder::new(io::BufReader::with_capacity(
            STREAM_BUF_LEN,
            probe.take(payload_len),
        ));
        let written = io::copy(&mut decoder, &mut writer)?;
        writer.flush()?;
        Ok(written)
    }
}
