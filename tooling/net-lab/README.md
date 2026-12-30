# Bad network lab

Measures how long the phone app waits on bad networks, with as much of the real thing as runs on one Linux computer:

- the phone app's own script (`apps/mobile/app`: its screens, stores, connection and chat code, and the chat core page), under bun;
- its real Kotlin module with the real SSH library, on a JVM, and its real Go bridge for Easy Connect, as a process;
- a real `sshd`, a real `gxserver` with its Easy Connect, and relays of the lab's own (Tailscale's `derper`);
- all of it in Linux network namespaces, with `tc netem` for delay, loss and speed, one packet at a time as on a wire (`gso_max_segs 1`; Linux else loses whole bundles). Nothing reaches a real network, home folder, server or relay.

```sh
bun tooling/net-lab/src/main.ts cases
bun tooling/net-lab/src/main.ts run --case 1,2 --runs 20 --server <folder with gxserver, ghostex, zmx, tailcat>
bun tooling/net-lab/src/main.ts compare <checkout or before.json> <checkout or after.json>
```

`sh tooling/net-lab/check.sh` says in a few seconds whether a computer can run it (gVisor boxes can't: they have no `tc netem`).
Another phone app than the checkout's own: `run --app <folder>`, or `compare <checkout>=<server folder>,<phone app folder> …` to run two in turns.
It needs no root, only user namespaces. The first run of a checkout builds its native side (about a minute).

## What is measured

Times start at the app's first line (a cold start), at the moment the app is in front again, or at the moment the network changed.

- **saved list / saved chat**: rows kept from before are on the screen's state.
- **fresh list / fresh chat**: a title and an answer that were added on the computer while the phone was away are there.
- **message accepted**: a written message stands in the conversation the computer has, as the phone shows it.
- **drop noticed**: the app says that its connection ended; left out when the connection held or another was ready before it ended.
- **round trips one after another**: cases 1 and 7 (2 and 7e) differ only in distance, so the time between them says how often the phone waited for an answer before it went on.

Every message must reach the agent exactly once and in order; a run where one did not says so under the table, also when the app put the text back into the chat box (nobody sends it again there).

## What differs from a phone

- Nothing is drawn, and this computer is faster than a phone: only waiting is measured well, not computing. Android's time before the app's first line is left out.
- The SSH code is warmed up before the clock starts, as an installed app has it compiled ahead of time.
- Tailscale is a WireGuard link of the kernel: a direct path that follows the phone's address. Its own sign-in, relays and path search are not there. After a change of network it follows one second later; that second is assumed, not measured, and case 5s takes two.
- All routers, the mobile carrier's too, let two sides find a direct path. Many real carriers don't; there Easy Connect stays on the relay.
- The Easy Connect bridge is built for Linux with Tailscale's Android files (`bridge/gen`), so it hears of a network change as late as on Android.
- The phone's own approval key is a file, and the approved pairing is written to the computer directly (`computer/pair.py`), as nobody is there to click.
- Unsend is off, which else keeps each message back for 5 seconds.
- Live updates go over bun's WebSocket and `fetch` instead of Android's OkHttp, with the same headers.
- Hours away are a few real seconds with the app's clocks set ahead. What the computer does during those hours is not simulated.
