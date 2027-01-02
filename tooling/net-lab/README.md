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
- **message with the agent**: the way there alone, by the clock of the computer's agent; the rest of "accepted" is the way back.
- **first new dial**: from the break to the app's first new connection attempt. The old connection may go on beside the new one, so its end does not say when the app began to help itself.
- **drop noticed**: the app says that its connection ended; left out when the connection held or another was ready before it ended.
- **longest gap** (1w, 7w, 8w): the title and a line of the chat change about every second for 25 s; the longest time one of them stood still.
- **round trips one after another**: cases 1 and 7 (2 and 7e) differ only in distance, so the time between them says how often the phone waited for an answer before it went on.

Every message must reach the agent exactly once and in order; a run where one did not says so under the table, also when the app put the text back into the chat box (nobody sends it again there).
A paused message (22a to 22d) must never reach the agent while it is paused, must stand in the queue once, and must arrive once after Resume.

Two versions can only be compared where both start at the same moment. In 18r and 18q the network is back when the app says "Not sent" (90 s at the most), so a version that says it later starts later; 18f25, 18f60 and 18f100 give it back after a fixed time.

## What the app runs on

The app's script runs under bun, but finds in `globalThis` what it finds on Android (React Native 0.88, Expo 58, Hermes 260318099.0.4). `phone/environment.ts` and `phone/system.ts` put it there before anything of the app loads. `phone/hermes/` holds two files of Hermes, unchanged (tag `hermes-v260318099.0.4`); after an update of React Native take those of its new version (`apps/mobile/app/node_modules/hermes-compiler/package.json`).

| What the app uses                                                       | On the phone                                                                                                                                                           | In the lab                                                                                                            |
| ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `Promise`                                                               | Hermes' own, `lib/InternalJavaScript/01-Promise.js`; React Native keeps it (`polyfillPromise.js`)                                                                      | that file (`phone/hermes/Promise.js`). Its `finally(undefined)` fails, and its steps come in another order than bun's |
| `async` functions                                                       | generators under Hermes' `spawnAsync`, `02-AsyncFn.js`                                                                                                                 | the same: `phone/bundle.ts` translates them, `phone/hermes/AsyncFn.js` runs them                                      |
| `setTimeout`, `setInterval`, `requestAnimationFrame`                    | Android's (`JavaTimerManager.kt`): with the next frame after they are due, also at 0 ms, each in a turn of its own; none while the app is in the background            | the same rules, 60 frames a second                                                                                    |
| `setImmediate`, `queueMicrotask`                                        | before the current turn ends (`immediateShim.js`)                                                                                                                      | React Native's file; bun's `queueMicrotask`                                                                           |
| `fetch`, `Response`                                                     | Expo's (`expo/src/winter/fetch`) over OkHttp: at most five requests to 127.0.0.1 wait for an answer at once, and an answer cut off in the middle ends without an error | Expo's files; the native half is `phone/requests.ts`, on bun's `fetch`                                                |
| `Headers`, `Request`                                                    | `whatwg-fetch`                                                                                                                                                         | the same package                                                                                                      |
| `AbortController`, `AbortSignal`                                        | React Native's                                                                                                                                                         | its files                                                                                                             |
| `URL`, `URLSearchParams`, `DOMException`                                | Expo's                                                                                                                                                                 | its files                                                                                                             |
| `WebSocket`, `TextDecoder`, `ReadableStream`, `structuredClone`, `Blob` | React Native's, Expo's or Hermes'                                                                                                                                      | **bun's own**                                                                                                         |
| Answers and events of native modules, storage too                       | each in a turn of its own                                                                                                                                              | the same                                                                                                              |
| React's scheduler                                                       | a native one                                                                                                                                                           | the package's own, on bun's clock                                                                                     |

The chat core's page is a WebView on the phone, with Chrome's engine and standard promises; here it runs on bun's own.

## What differs from a phone

- Nothing is drawn, and this computer is faster than a phone: only waiting is measured well, not computing. Android's time before the app's first line is left out.
- The SSH code is warmed up before the clock starts, as an installed app has it compiled ahead of time.
- Tailscale is a WireGuard link of the kernel: a direct path that follows the phone's address. Its own sign-in, relays and path search are not there. After a change of network it follows one second later; that second is assumed, not measured, and case 5s takes two.
- All routers, the mobile carrier's too, let two sides find a direct path. Many real carriers don't; there Easy Connect stays on the relay.
- The Easy Connect bridge is built for Linux with Tailscale's Android files (`bridge/gen`), so it hears of a network change as late as on Android.
- The phone's own approval key is a file, and the approved pairing is written to the computer directly (`computer/pair.py`), as nobody is there to click.
- Unsend is off, which else keeps each message back for 5 seconds.
- Live updates go over bun's WebSocket instead of Android's OkHttp, with the same headers.
- The app hears of a network change at the moment it happens, except in 5el, where mobile data is up 1.5 s after Wi-Fi is lost (assumed). A real phone may say it later.
- The phone has this computer's kernel. Since Linux 6.5 a lost connection request is repeated every second at first; most phones have an older one and repeat it after 1, 3 and 7 s. Only 5v and 5sv do it the older way.
- In 18r, 18q and 18f only the way back to the phone is silent; what the phone sends still arrives.
- After each run the lab asks Java whether threads of the native side wait for each other for good (`threads.txt` in the phone's folder); such a run is a fault. A thread that waits for an answer that never comes isn't named there. 5z looks for that: it asks the native side something small all the time and keeps the threads of the moment in which no answer comes (`threads-stuck.txt`). 5y looks for the other kind: the old connection is broken off with `ss -K` in the moment the new one takes its place. That moment is well under a millisecond, so a run without a fault proves nothing by itself; to prove the fault or its fix, build a copy of the app whose listener for a connection's end waits 300 ms first.
- With `NETLAB_HELPER_PORTS=22` before the command, Easy Connect's helper on the computer serves only these ports. A real server always serves its own port too, so this shows what an app does with a computer that one day no longer does.
- "Carries nothing" (6, 18) and "no network" (6n, 18d, 24a to 24f) are two things: in the first the phone has a Wi-Fi that loses every packet, so a dial goes into silence; in the second a dial fails at once, over the relay too. Tailscale's own device is taken to stay on the phone, so a dial through it goes into silence in both; no record of a real phone shows that yet.
- After "no network" the old connection carries again where the phone keeps its address, as over Tailscale (6n, 24a, 24b), and stays dead where it comes back with another (18d, 24c to 24f). There the wait depends on chance, on where in the app's checks the return falls: each run takes another length, the same ones for every version, and the longest counts as much as the median.
- "A Mac" in 9um is the lab's Linux computer that says it is one.
- Hours away are a few real seconds with the app's clocks set ahead. What the computer does during those hours is not simulated.
