//! The end of the Windows installer: the LZMA-compressed Velopack Setup.exe, this marker, then the payload's length.
//! Written by src/bin/ghostex_windows_installer_pack.rs at release time, read by src/bin/ghostex_windows_installer.rs.

/// Marks an xz (LZMA) payload. Installers before 2026-10-23 carried the Setup.exe uncompressed behind `GXSETUP1TRAILER!`.
pub(crate) const MAGIC: &[u8; 16] = b"GXSETUP2TRAILER!";
/// The compressed payload's length, a little-endian u64 after the marker.
pub(crate) const LENGTH_LEN: usize = 8;
/// The 32 bytes after the package offset and length (two little-endian u64s) in Velopack's Setup.exe (`BUNDLE_PLACEHOLDER` in velopack's src/bins/src/setup.rs).
pub(crate) const VELOPACK_BUNDLE_SIGNATURE: [u8; 32] = [
    0x94, 0xf0, 0xb1, 0x7b, 0x68, 0x93, 0xe0, 0x29, 0x37, 0xeb, 0x34, 0xef, 0x53, 0xaa, 0xe7, 0xd4,
    0x2b, 0x54, 0xf5, 0x70, 0x7e, 0xf5, 0xd6, 0xf5, 0x78, 0x54, 0x98, 0x3e, 0x5e, 0x94, 0xed, 0x7d,
];
