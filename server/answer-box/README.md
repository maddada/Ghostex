# ghostex-answer-box

Keeps the answers of a shared Live page while the computer they are for is off, at
`https://share.ghostex.dev/answers/`. A page's copy on GitHub Pages opens without that computer, but GitHub takes
no answers; the visitor's browser leaves them here, and the computer collects them when it is back
(`server/src/sharing/answer_box.rs`). It is a program of its own beside `server/share-relay` and
`server/push-relay` on the same box, so neither is touched when this one is installed, restarted or flooded.

## What it can see

- Answers come in locked: P-256 ECDH with a one-time key, HKDF-SHA256, AES-256-GCM. Only the computer the page came from can open them; the public half of its key is inside the page, which is itself locked.
- The answers carry a key from inside the page. The computer throws away anything without it, so neither this program nor a stranger can make up an answer.
- It does see when an answer came, how big it is and from which address, as any web server does. It writes none of that down but the time and the size, which the file itself has. Caddy's own access log, if it is on, is a different matter.
- A box is named by the SHA-256 of a secret only the computer has. A visitor knows the name and can put something in; reading and deleting need the secret (`Authorization: Bearer`).

## Routes

| Route | Who | What |
| --- | --- | --- |
| `PUT /answers/v1/<box>` `{"until": <ms or null>}` | computer | Makes the box; it takes answers until then |
| `POST /answers/v1/<box>/<answer id>` | visitor | Leaves locked answers. The same id again changes nothing |
| `GET /answers/v1/<box>` | computer | Lists what waits |
| `GET`, `DELETE /answers/v1/<box>/<answer id>` | computer | Collects one, then deletes it |
| `DELETE /answers/v1/<box>` | computer | Sharing ended: deletes the box with everything in it |
| `GET /answers/healthz` | anyone | Counts of boxes, answers and bytes |

## Limits

- An answer: 1 MiB. A box: 50 waiting answers, 20 MiB. All boxes: 20,000 and `--max-total-mb` (1024). Room is counted as the disk gives it: at least 4 KB an answer and 8 KB a box.
- An answer is deleted once it is collected, when sharing ends, or after 30 days. A box no computer asked about for 30 days is deleted too.
- One address (an IPv6 /64 counts as one): 240 requests at once and 7,200 an hour, 30 new boxes an hour, 20 MiB of answers at once and 4 MiB an hour. A whole IPv6 /48 gets twice the boxes and bytes, and 4 answers coming in and 4 going out at once.
- No new box is made once three quarters of the room are taken; the rest is for the boxes that are there.
- In memory at once: 24 answers coming in and 16 going out, each for at most 30 seconds. That stays well under the 128 MB the service may use.
- What this does not stop: somebody with many addresses in different networks can still fill the room for up to 30 days. Nothing is lost then, but answers wait in the browsers until it is cleaned: stop the program, delete the biggest folders in `/var/lib/ghostex-answer-box`, start it.
- Over a limit the visitor's browser keeps the answers and tries again, as it does when this program is down.

## Try it here

```bash
cd server/answer-box && cargo run -- --dir /tmp/answer-box
```

A debug gxserver started with `GHOSTEX_ANSWER_BOX_URL=http://127.0.0.1:58820/answers/v1` uses it. A visitor's page
is on `https:`, so its browser needs an `https:` address in front.

## Install (one Linux box, beside Caddy)

1. `df -h /var/lib`: `--max-total-mb` must leave the other relays plenty of room.
2. `server/answer-box/build-linux.sh [x64|arm64]`, then unpack the binary to `/opt/ghostex-answer-box/`.
3. `sudo cp ghostex-answer-box.service /etc/systemd/system/ && sudo systemctl daemon-reload && sudo systemctl enable --now ghostex-answer-box`.
4. `curl -s http://127.0.0.1:58820/answers/healthz` answers `{"ok":true,…}`.
5. Keep a copy of `/etc/caddy/Caddyfile`, add the block from `deploy/Caddyfile`, `sudo caddy validate --config /etc/caddy/Caddyfile`, then `sudo systemctl reload caddy` (a reload, not a restart).
6. Check `https://share.ghostex.dev/healthz`, `/push/healthz` and `/answers/healthz`.

Way back: put the kept Caddyfile in place, `sudo systemctl reload caddy`, then
`sudo systemctl disable --now ghostex-answer-box`. Answers wait in the visitors' browsers again.
