# Ghostex changes to sctp-proto 0.10.9

The data channel under the screen helper's direct route (`../voxl-server-0.4.0/src/direct/mod.rs`),
through str0m. From crates.io, MIT or Apache-2.0.

- `src/association/mod.rs`: the congestion window never goes below `MIN_CWND`; the comment there
  says why.
- `src/association/mod.rs` `handle_sack`: a FORWARD TSN goes out once for each point, not on every
  SACK, which became an endless exchange on a connection that keeps losing packets.
- Its own tests are left out.
