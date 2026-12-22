# The mesh: add a computer once and it reaches all the others

Read this before changing `packages/pair-route/src/mesh.rs`, `server/src/connected_computers/mesh/` or the "Your mesh" card on the Devices page (`apps/desktop/src/app/native_sidebar/device_checks/mesh*.rs`). It builds on the approved pairs of PR #1949: same listener, same TLS 1.3 link, same allowlist of agent calls.

## What it is

One signed list of the user's computers. Each entry holds the computer's link certificate (made fresh for every approval), its Tailscale address, the public key of its own Ghostex app, and its Agent access switch. Every two computers on the list have a link of their own, which both work out from the list (`Mesh::link`), so nothing is approved or sent per pair.

## Letting a computer in, and taking it out

- **In:** the user clicks Add to mesh on a computer that is already in. The new computer makes a new identity (`prepare`, owner session needed there), gxserver writes the next list (`draft`), the app checks the list says exactly what was clicked (`check_draft`), signs it with its owner key and applies it on both. The new computer accepts its first list only from its own owner session with the nonce of that approval (`join`).
- **Changes after that** are accepted by signature alone: a list counts when the owner key of a computer on the list before it signed it. gxserver holds no such key, so a program that takes over one gxserver can't add a computer.
- **Out:** a removal is signed on its own, kept for good on every computer, and always wins over any list, however new. It names the lists of the removed computer its signer had seen; whatever else that computer signed, and whatever was built on it, stops counting. The removed computer gets the signed removal and nothing else, and drops its key.
- **Two changes at once:** every copy replays the signed lists in one fixed order (`replay`), so copies end up alike. An addition can be lost that way. A removal or an off switch can't.

## How it spreads

Each computer asks every other one each minute, and at once after a change (`mesh/sync.rs`). They compare versions first and send the lists only when they differ. This runs while Agent access is off, so removals and off switches always get through. When two can't connect directly, the hub passes the encrypted bytes on; it can't read them.

## Offline

- Computers that connect directly carry on while the hub, or any other computer, is off.
- After a start or sleep a computer asks the others for the newest list before it lets agents through (`State::checked_lately`).
- A computer that is away when another is removed cuts it off when it next hears from any computer that knows. Until then it still trusts the removed one. The card names the computers that haven't heard.
- When the hub is off, Ghostex offers "Make this computer the hub". It never moves by itself.

## Agent access

One switch per computer. Agents pass between two computers only while both are on, and every older veto still counts: Saved computers, server links, an approved pair that is off, a damaged settings or mesh file. Off covers older links to that computer too. A switch nobody touched leaves older links as they were. `NEW_MEMBER_ACCESS_ON` in `mesh/mod.rs` is what a new computer starts with.

A call goes over one link, once. The hub is only tried when the direct connection never opened; a call that may have arrived is never sent again.

## Checking it

- `cargo test --lib` in `packages/pair-route` (the list rules) and `cargo test --lib mesh` in `server/`.
- `python3 server/tests/private_mesh.py <lib test executable>` runs four private gxservers over real links on this computer's Tailscale address: joining, the hub, sleep, removal, rejoining.

## Limits to keep in mind

- Any computer in the mesh whose app can sign may add or remove others. On Windows and Linux a program of the same user can read that key (GitHub #495).
- Going back to a Ghostex without the mesh drops its vetoes on older links.
- A changed Tailscale address needs the computer to be added again.
