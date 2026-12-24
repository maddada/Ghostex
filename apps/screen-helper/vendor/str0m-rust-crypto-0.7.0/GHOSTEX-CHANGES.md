# Ghostex changes to str0m-rust-crypto 0.7.0

The encryption under the screen helper's direct route (`../voxl-server-0.4.0/src/direct/mod.rs`),
through str0m. From crates.io, MIT or Apache-2.0.

- `Cargo.toml`: without dimpl's `rcgen`, which links aws-lc (a second whole crypto library, in C,
  about 4 MB) only to make one certificate.
- `src/dtls.rs`: so `generate_certificate` makes none; the helper makes it with the rcgen and ring it
  has for its own HTTPS.
