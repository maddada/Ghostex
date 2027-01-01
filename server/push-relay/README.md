# ghostex-push-relay

Ghostex's push relay, at `https://share.ghostex.dev/live-activity/` and `https://share.ghostex.dev/push/`. It holds
the Apple push key (`.p8`); a user's computer (gxserver) asks it to send a push, and the relay sends it to Apple.
The `/push/` routes also hold, in memory only, a mailbox for a Live Activity's update token and one widget
snapshot per id. It lives beside `server/share-relay` (same box, relay-eu.ghostex.dev, same Caddy), builds into
one static binary (`build-linux.sh`) and is its own crate (own `Cargo.lock`), so gxserver's build never compiles
it. This README states what the relay does; what Apple, iOS or WidgetKit then do is in Apple's documentation.

## Push routes

| Route | Body (JSON) | Goes to Apple as |
| --- | --- | --- |
| `POST /live-activity/v1/send` | ≤ 8 KB: `token`, `event`, `environment`, `timestamp`, `contentState`, `staleDate`, `dismissalDate`, `priority` | type `liveactivity`, topic `com.maddada.ghostex.ios.push-type.liveactivity`, `priority` (default 10), expiry now + 1 h |
| `POST /push/v1/alert` | ≤ 16 KB: `token`, `environment`, `kind`, `timestamp`, `envelope`, `threadId`, `data`, `sound` | type `alert`, topic `com.maddada.ghostex.ios`, priority 10, expiry `timestamp` + 1 h, `aps.content-available` 1 |
| `POST /push/v1/alert`, `kind: "background"` | `token`, `environment`, `kind`, `timestamp` only | type `background`, same topic, priority 5, expiry `timestamp` + 10 min, `{"aps":{"content-available":1}}` |
| `POST /push/v1/widgets` | `token`, `environment` only | type `widgets`, topic `com.maddada.ghostex.ios.push-type.widgets`, priority 5, expiry now + 1 h, `{"aps":{"content-changed":true}}` |

A Live Activity update (the times are examples; the relay checks them against its clock on arrival):

```json
{ "token": "<the activity's push token; hex>", "event": "update", "environment": "production",
  "timestamp": 1794355519, "staleDate": 1794356419, "priority": 10,
  "contentState": { "updatedAt": "…", "counts": { "working": 1, "waiting": 0 }, "agents": [], "moreCount": 0 } }
```

| Field | Accepted (anything else: 400. A field not listed for the route: 400 too, but `/push/v1/alert` ignores it, also inside `data`, and never passes it on. `null` counts as missing only for `contentState`, `staleDate`, `dismissalDate`, `priority`, `envelope`, `threadId`, `data` (and its `notificationId`, `worker`, `openSessionId`, `inboxItem` and `url`) and `sound`; `environment: null` gets 400, its default applies only when the field is omitted) |
| --- | --- |
| `token` | hex, 64 to 512 characters, whole bytes; sent lowercased. For `start`, the push-to-start token. |
| `environment` | `production` (default, `api.push.apple.com`) or `sandbox` (`api.sandbox.push.apple.com`) |
| `timestamp` | unix seconds, from one hour ago to 5 minutes ahead |
| `event` | `update`, `end` or `start`. A start also gets `input-push-token` 1 (asks Apple for the new activity's update token), `attributes-type` `GhostexActivityAttributes`, empty `attributes` and the alert "Ghostex" / "Your agents are working." |
| `contentState` | a JSON object (its fields are not checked), required for `update` and `start`, optional for `end`; sent as `content-state` |
| `staleDate` | optional, unix seconds from one minute ago to 12 hours ahead |
| `dismissalDate` | `end` only, from one minute ago to 4 hours ahead; on `update` or `start` the relay answers 400 `dismissalDate is for end only.` |
| `priority` | 5 or 10 |
| `kind` | an event of the table below, `background`, or an event this relay does not know yet (1 to 64 printable ASCII characters without spaces): that alert shows "Open Ghostex to see what is new" and is `other` in the log |
| `envelope` | optional; standard base64 with padding, at most 2880 bytes (413 above, checked before its form; for base64 bytes and characters are the same), decoding to the byte `1`, a 12-byte nonce and at least 16 more bytes. Sent unchanged as top-level `envelope`; the relay never decrypts it and cannot tell a ciphertext from other bytes. |
| `threadId` | optional; 1 to 129 printable ASCII characters without spaces, taken whole (gxserver sends `<machineId>:<sessionId>`, and a machine id may hold a `:` itself); sent as `aps.thread-id` |
| `data` | optional; `kind`, `machineId`, `sessionId` (each 1 to 64 printable ASCII characters without spaces), optional `notificationId` (1 to 128 such characters), optional `worker` (`true`/`false`), optional `openSessionId` (1 to 64 such characters; the session a tap opens instead of `sessionId`, as in gxserver's Expo push), optional `inboxItem` (1 to 128 such characters; the line of the Inbox a tap opens), optional `url` (a link starting with `ghostex://`, at most 128 such characters; the app link a tap follows, as in gxserver's Expo push, `server/src/push/message.rs`; for an agent that waits on a window gxserver sends `ghostex://remote-screen?…` with the window's and the screen's number instead of the Expo push's `screenTarget`, `server/src/push/relay_alert.rs`). Any other link fails the request with 400; any other key is left out of the push. `data.kind` is checked only for form. Sent as top-level `data`. |
| `sound` | optional; `default`, or a sound file the phone app bundles: letters, digits, `_` and `-`, then `.caf`, `.wav` or `.aiff`, at most 64 characters in all (the rule of gxserver's `server/src/push/sounds.rs`). Sent as `aps.sound`; without it the alert is silent |

An alert's payload is `{"aps":{"alert":{"title":"Ghostex","body":"<words>"},"mutable-content":1,"content-available":1,"thread-id":…,"sound":…},"envelope":…,"data":…}`
(`thread-id`, `sound`, `envelope` and `data` only when given). The title and words are always the
relay's:

| `kind` | Words | `kind` | Words |
| --- | --- | --- | --- |
| `finished` | Finished | `security` | Check this was you |
| `approval` | Waiting for approval | `stuck` | Not moving: it may be stuck |
| `waiting` | Waiting for you | `blocked` | Blocked: out of usage on every account |
| `question` | Has a question | `threadReport` | Reported to its coordinator |
| `failed` | Ended with an error | `outOfMemory` | Stopped to free memory |
| `usageLow` | Running low: sign in to another account on your computer | `approvalWaiting` | Waiting for your approval: tap to open Approvals |
| `lowDisk` | Under 20 GB free. Storage on your computer shows what fills it. | `computerLoad` | Tap to have an agent free up room |
| `signInEnds` | Renew it before then, or chats using it stop. | any other | Open Ghostex to see what is new |

Answers of the push routes (JSON with `ok`):

| Status | `error` | Meaning |
| --- | --- | --- |
| 200 | | Apple answered 200 (`apnsId`). Whether a phone shows the push is checked on the phone. |
| 400 | `bad-request` | Not JSON, or a field missing or out of range, or unknown on a route other than `/push/v1/alert`, which leaves unknown fields out (`detail` says which). |
| 408 | `too-slow` | The body did not arrive within 10 seconds (see Checks, step 0). |
| 410 | `token-gone` | Apple answered 410, `BadDeviceToken`, `Unregistered` or `DeviceTokenNotForTopic` (`appleStatus`, `appleReason`), or, without those two fields, the relay still remembers such an answer (see Lifetimes). Drop the token. |
| 413 | `too-large` | The payload for Apple over 4096 bytes, or an envelope over 2880 bytes. |
| 413 | (not JSON) | Body over Caddy's `max_size` (8KB / 16KB) or the relay's (8 KiB / 16 KiB), before the route's code. |
| 429 | `rate-limited` | A relay limit or no slot to Apple (see Checks); `retryAfter` seconds and `Retry-After`. |
| 429 | `apple` | Apple answered 429 (`appleStatus`, `appleReason`; Apple's documentation lists the reasons). No `retryAfter`. |
| 502 | `apple` / `apple-unreachable` | Apple answered another status / no answer within 15 seconds, no connection or another request failure. |
| 503 | `not-configured` | The relay has no key. |
| 503 | `bodies-full` | Every place for a body was taken (see Checks, step 0); the relay did not collect the body (bytes sent with the headers may already be in the HTTP server's buffer). No `retryAfter`. |

## Store routes: `/push/v1/mailbox` and `/push/v1/snapshot`

The id goes in `Authorization: Bearer <id>`: 64 hex characters, either case. The relay reads it only from that
header, never from the URL, files the entry under the SHA-256 of the lowercased id and keeps no id. The store
routes need no Apple key.

| Request | Answer |
| --- | --- |
| mailbox `PUT`: a hex token, 64 to 512 characters, whitespace around it trimmed, body ≤ 1024 bytes | 200 `{"ok":true}`; stored lowercased, replaces what the id held, its 10 minutes start again |
| mailbox `GET` | 200 `{"ok":true,"token":"<lowercase hex>"}` with `Cache-Control: no-store`; the entry stays, so the token can be read again until a `PUT` replaces it or its 10 minutes end; 404 `empty` |
| mailbox `HEAD` | 405 with `Allow: GET, PUT`; nothing is read, counted or logged |
| snapshot `PUT`: any bytes, 1 to 8192 | 200 `{"ok":true}`; stored unchanged (never decrypted or checked), replaces what the id held, its 24 hours start again |
| snapshot `GET` | 200 with the bytes as stored, `application/octet-stream`, `Cache-Control: no-store`; it stays. 404 `empty` |

Refusals (JSON, nothing stored): 400 `bad-request` (no valid Bearer id, a mailbox body that is not a token, an
empty snapshot); 404 `empty` (never stored, expired or lost in a restart); 408 `too-slow` (a `PUT` body
not in within 10 seconds); 413 `too-large` (over 1024 / 8192 bytes) or, not JSON, over Caddy's 16KB or the
relay's 16 KiB; 429 `rate-limited` or `too-many-new-ids` with `retryAfter` and `Retry-After`; 503 `store-full`
with `retryAfter` 60, or 503 `bodies-full` (a `PUT` found no place for its body).

## Health

`GET /live-activity/healthz`: `{"ok":true,"configured":…,"sent":N,"refused":N,"rateLimited":N,"appleErrors":N,"goneTokens":N}`.
`GET /push/healthz`: the same for the `/push/` routes plus `stored`, `storeFull`, `mailboxEntries`, `snapshots`,
`storeBytes`. Counts start at zero with the process. `configured` means the key file and `apns.conf` were read
and parsed and the HTTP client was built, not that Apple accepts the key.

## Checks and limits

Rate limits are token buckets: up to *burst* requests, refilled at *refill*; an empty bucket answers 429 with the
wait. The places for bodies (step 0), the slots to Apple (step 7) and the store caps are counts, not buckets. The
checks run in this order; the first refusal ends the request, and a bucket is spent when its step runs.

| Step | Push routes | Store routes |
| --- | --- | --- |
| 0 | every `POST`: a place for its body, 256 relay-wide for both route families and the store `PUT`s together, held until the answer (also while the push waits for a slot to Apple and for Apple's answer); none free → 503 `bodies-full` at once, the body not collected; the body collected within 10 seconds, else → 408 `too-slow` | every `PUT`: the same place and time limit; a `GET` or `HEAD` takes none |
| 1 | caller address: 60, refill 60/min (Live Activity and `/push/` separately) → 429 | caller address: 60, refill 60/min (not the mailbox `HEAD`) → 429 |
| 2 | key loaded → 503 | Bearer id → 400 |
| 3 | body and fields → 400 / 413 | body size and form → 413 / 400 |
| 4 | token remembered as gone → 410 | id the shelf does not hold: new ids per address, 20, refill 20/hour → 429 `too-many-new-ids` |
| 5 | token: Live Activity 10, refill 10/min; push-to-start 2, refill 1 per 10 min; alert 10, refill 10/min; background 3, refill 3/hour; widget 4, refill 6/hour → 429 | new id: store caps (5,000 entries, 5 MiB of values, both shelves; expired entries dropped first) → 503 `store-full` |
| 6 | whole relay: 300, refill 3000/min, one bucket per family → 429 | id: 20, refill 20/min → 429 (a held id's `PUT` takes steps 6 then 5; a `GET` of an id not held answers 404 here, uncharged) |
| 7 | free slot of 64 per family within 5 seconds → 429 `retryAfter` 5 | stored or read |
| 8 | Apple, 15-second timeout; on 403 `ExpiredProviderToken`/`InvalidProviderToken`, one retry with the provider token then held if it differs from the one the push used (a new one when that one is ≥ 20 minutes old, or one another push already made), else Apple's answer | |

So the whole-relay bucket is spent before the slot wait and before Apple answers: well-formed requests with
tokens Apple refuses can empty it, and real pushes then get 429 until it refills. The new-id quota is spent per
attempt, also when the store then answers `store-full`; an id held in the mailbox is new to the snapshot store.
The caller address is the last parsable `X-Forwarded-For` entry with `--behind-proxy` (as the unit runs it), else
the connection's; IPv6 counts by its /64, IPv4-mapped IPv6 as IPv4. Bodies refused at step 0 or for size before
the route's code, and health checks, spend no bucket. Nothing held is pushed out for something new; a smaller
entry can fit where a larger does not, and space an expiry or a smaller replacement frees is free at once (a
mailbox `GET` frees none).
Tables: 200,000 keys each on the Live Activity route, 7,000 for each of the eight per-address, per-token and
per-id `/push/` tables. A new key in a full table makes it drop its idle keys; only if it is still full is the
key unused the longest dropped for it (its bucket starts full again when it comes back).

## Lifetimes

| What | Kind | How long | Ends sooner |
| --- | --- | --- | --- |
| mailbox entry | store lifetime, checked on each access | 10 minutes from its last `PUT` | a `PUT` replaces it (its 10 minutes start again); a restart |
| snapshot | store lifetime, checked on each access | 24 hours from its last `PUT` | a restart |
| token Apple called gone (per environment; on `/push/` also per topic) | kept until the cleanup; a lookup does not check its age | until the cleanup once a minute finds it 24 hours old | when full (100,000 Live Activity, 7,000 `/push/`), expired then oldest go; a restart |
| idle bucket | dropped by the cleanup once a minute, or when its table is full, once idle this long | Live Activity 10 minutes; `/push/` until it would be full again, at least 10 minutes (10 for addresses, alert tokens and ids, 40 for widget tokens, 60 for background tokens and new ids) | when its table is full and a new key comes, the one unused the longest goes; a restart |
| provider token (signed JWT) | reused while younger than this; kept until a push needs a new one | 40 minutes | the 403 renewal in step 8 |

Store entries are removed when accessed after they expired: an expired entry is never handed out, and its memory
is freed then, at the cleanup once a minute, or when a `PUT` needs space. The provider token's age is checked on
each push, and it is replaced after 40 minutes (see the table). Buckets and gone tokens leave only through the
cleanup (or a full table's own pruning), so they can stay a little past the times above. A restart empties
everything above and the health counts; nothing is written to disk.

## Who can call it, and what that allows

The relay does not authenticate its callers.

- Whoever has a device token can make the relay push to it within the limits. The route fixes topic and push
  type; the sender picks a Live Activity's content and event, an alert's event (not its words), envelope,
  `threadId` and `data`, and when background and widget pushes go.
- The mailbox and snapshot store are open within limits: the Bearer id is the only capability, any 64 hex
  characters are taken, and the relay cannot tell a paired phone or computer from anyone else. The shared caps,
  the per-address new-id quota, the address and id quotas and the short lifetimes bound them.
- Whoever holds a mailbox id can read the entry, a token in plain hex (meant to be the activity's update token,
  not encrypted), for up to 10 minutes after each `PUT`, as often as the address and id quotas allow, without the
  phone or the computer noticing (a read does not remove the entry), and then update or end that Live Activity
  through the Live Activity route; or replace it.
- Whoever holds a snapshot id can read and replace it. The relay stores the bytes unchanged and does not check
  that they are encrypted; their confidentiality rests on the computer encrypting them before the upload.
- Strangers can fill the stores up to the caps: new ids then get `store-full` for everyone until space frees.
  Held ids can still be read and replaced by a value that fits, within the address and id quotas (429 with
  `Retry-After` is possible); a larger replacement can get 503 `store-full` at the byte cap and leaves the old
  value stored unchanged. A full limit table refuses nobody: a new key takes the place of the one unused the longest.
- The key is read at start from `AuthKey.p8` and `apns.conf`, which the deploy steps make readable only to root
  and the service's group; no answer or log line carries it or its two ids. Apple receives per push the token
  (in the path), push type, topic, priority, expiry, the signed provider token and the payload; a widget push
  carries no snapshot content.

### Memory

The unit sets `MemoryMax=128M`; the limits are fixed in the code, and the `/push/` caps were sized against a
local macOS measurement with every table and the store full, without HTTP. Request bodies come on top of that: at
most 256 are read or held at once, relay-wide for both route families (step 0), each up to its route's limit
(8 KiB / 16 KiB), so their payload is at most 256 × 16 KiB = 4 MiB. That bounds the payload only, not
connections, HTTP parsing or buffers. A push keeps its place while it waits for a slot to Apple (up to 5 seconds)
and for Apple's answer (15 seconds a try; a second try only after a provider-token renewal, step 8), so slow Apple
answers under enough pushes can take every place too, and then store writes get 503 as well. With all 256 places
taken, every further `POST` and `PUT` gets 503 `bodies-full` until one frees; a body not in within 10 seconds gets
408 `too-slow` and frees its place. So a sender who keeps 256 slow bodies open makes the relay refuse every push and
store write for as long as it keeps doing so: the limits bound payload and waiting time, not availability.

One Linux measurement ([run 46145530387](https://github.com/cagatay-io/Ghostex/actions/runs/46145530387),
2026-11-28) holds for its profile only: the relay alone (no Caddy) on a GitHub-hosted x86-64 Ubuntu runner, a
static musl build made with `musl-gcc` (not `build-linux.sh`'s Zig), in a systemd scope with `MemoryMax=128M` and
`MemorySwapMax=0`, without the unit's `LimitNOFILE` and other hardening, pushing to a stand-in for Apple over
HTTP/2 without TLS on loopback. Filled: the Live Activity address and token tables to 200,000 keys, the
push-to-start table to 199,383 of 200,000, the dropped tokens to 100,000 and 7,000, seven `/push/` tables to
7,000 keys and the snapshot-id table to 5,000 of 7,000, the store to 5,000 entries and 5 MiB. Then 256 slow
bodies held every place (64 more requests got 503, the 256 got 408), and 320 requests with 16 KiB bodies were
sent at once, ten times: each of those 3,200 bodies was read and then refused with 429 because the `/push/`
caller-address table was full, so none was processed further. (Since then a full table drops its oldest key instead, so such requests are processed; the tables hold no more than before.) The scope's peak was 115,806,208 bytes (110.4 MiB
of 128 MiB): 96.7 MiB with the table counts above and the store full and no request open, 108.2 MiB with every
place held by a slow body; the kernel did not kill the relay. Not measured: the production path (Caddy, TLS to
Apple, the box's kernel, architecture and unit), requests that pass every check in parallel, more connections
than these, and longer running time.

If the kernel kills the relay for exceeding `MemoryMax`, the unit restarts it (`Restart=always`, `RestartSec=2`,
within systemd's start limits) and everything under Lifetimes is lost.

## Logs

One line per event on stdout (the journal): at start `configured: the key loaded; target=apple` or
`not configured: <reason>; …` (what is missing or wrong, never a value from the key's files) and
`listening on <address>`; each push Apple answered (`sent` / `push sent`: event or kind, environment, token label,
Apple's status and reason, ms) or did not (`failed` / `push failed`); each refusal in a route's own code
(`reason=` `rate-limited` with `scope=` `address`/`token`/`global`/`id`, `busy`, `not-configured`,
`bad-request`, `too-large`, `token-gone`, `too-many-new-ids`, `store-full`); each body refused at step 0
(`body refused reason=bodies-full` / `reason=too-slow`); each store and each mailbox read. No line for health checks,
snapshot reads, reads of an empty id, the mailbox `HEAD`, bodies refused for size before the route's code or
bodies the client broke off. Once a mailbox or snapshot `PUT` reaches its size check, a body within the route's
limit but over its own cap gets a JSON 413 and a `reason=too-large` line; a request refused earlier (for example
400 for a missing or invalid Bearer id) logs its own reason and no size line. A label is the first 8 hex of the
SHA-256 of the token or lowercased id; no line carries a token, an id, a content state, an envelope, `threadId`,
`data`, a snapshot or anything from the key's files. Whether Caddy's access log keeps the `Authorization` header
depends on its logging configuration.

## Run, build, deploy

Locally: `cd server/push-relay && cargo run -- --listen 127.0.0.1:58810 --key /path/AuthKey.p8 --config /path/apns.conf`;
`--apple-stand-in http://127.0.0.1:<port>` sends to a stand-in for Apple over HTTP/2 without TLS
(`<origin>/production/3/device/<token>` or `/sandbox/…`); any address other than loopback is refused.

Build: `server/push-relay/build-linux.sh [x64|arm64|all]` builds static musl binaries from macOS or Linux (Zig
compiles `ring`'s C code; `ZIG` picks the binary) into `dist/ghostex-push-relay-<version>-linux-<arch>.tar.gz`
(binary, systemd unit, Caddy block, `apns.conf.example`, this README) with a `.sha256` beside it.

Deploy (relay-eu.ghostex.dev, beside the share relay):

1. `useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin ghostex-push-relay`
2. `install -d -o root -g root -m 0755 /opt/ghostex-push-relay`; the binary to `/opt/ghostex-push-relay/ghostex-push-relay` (root, 0755).
3. `install -d -o root -g ghostex-push-relay -m 0750 /etc/ghostex-push-relay`.
4. `cp ghostex-push-relay.service /etc/systemd/system/ && systemctl daemon-reload && systemctl enable --now ghostex-push-relay`
   (the unit runs it on `127.0.0.1:58810` with `--behind-proxy` as `ghostex-push-relay`).
5. Add both `handle` blocks of `Caddyfile` (`/live-activity/*` with `max_size 8KB`, `/push/*` with `max_size 16KB`)
   inside the `share.ghostex.dev` site of `/etc/caddy/Caddyfile`, above its `reverse_proxy` line; run
   `caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile`, then `systemctl reload caddy` while no
   shared chat is connected (`ss -tn state established '( sport = :58800 )'`).
6. `curl -s https://share.ghostex.dev/live-activity/healthz` and `curl -s https://share.ghostex.dev/push/healthz`.

The key: `AuthKey.p8` to `/etc/ghostex-push-relay/AuthKey.p8`, `KEY_ID=` and `TEAM_ID=` to
`/etc/ghostex-push-relay/apns.conf`, both `root:ghostex-push-relay` 0640, then `systemctl restart
ghostex-push-relay`. Without them the relay starts with `"configured":false`, pushes get 503 and the store works.
Check in this order: (1) the journal says `configured: the key loaded; target=apple` and both health checks
`"configured":true` (the files were read); (2) a push through each route and environment shows whether Apple
accepts the key for that topic (200 `apnsId`, or `appleStatus`/`appleReason`); (3) the phone shows it.

Updating: replace the binary (and the unit, then `systemctl daemon-reload`), `systemctl restart
ghostex-push-relay`, check both health routes. Between stop and start the relay accepts no connections, so
requests then fail (Caddy's answer is not checked here); after the start everything under Lifetimes is empty.
To add `/push/` to a Live-Activity-only relay, also add the `handle /push/*` block (step 5) and reload Caddy.

Raising a limit: limits are fixed in the code, not read from a setting: rates and `/push/` caps in
`LimitConfig::default()` (`src/limits.rs`), the Live Activity route's 200,000 keys in `MAX_KEYS` beside it, the
body places and read time in `BODY_READS` and `BODY_READ_TIME` there too, body sizes in `src/lib.rs` and
`src/push_routes.rs` (plus the Caddy `max_size`). Change it there, measure the peak memory again in the profile
the relay is meant to run in (tables, store, body places and pushes waiting on Apple), set `MemoryMax` in
`deploy/ghostex-push-relay.service` above that peak with a reserve you state, rebuild with `build-linux.sh`,
deploy binary and unit (`systemctl daemon-reload`, then restart). A measured peak is what that run observed, not
an upper bound for later runs, and it promises no availability.
