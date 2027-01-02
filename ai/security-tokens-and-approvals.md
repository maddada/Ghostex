# Security: the door, plain approvals, tokens (GitHub #495, option B since 10 Nov)

Read this before you touch a route that lets someone in from outside, or build on pairing, Collab
or the security log. The user's decisions are in `~/.local/share/agent-work/Ghostex/issue-495/decisions.md`
(11.0.1) and the option B brief `~/.local/share/agent-work/Ghostex/security-b/brief.md`; this file
is the contract in code.

Code:

- gxserver: `server/src/security/` (principals and capabilities in `capability.rs`, the one rule of
  what asks in `policy.rs`, the request store, keys, session and owner tokens, persistence),
  `server/src/server/security_http.rs` (the approval API, `require_owner_presence`, the live
  events), `server/src/server/security_gates.rs` (where a route asks or refuses before its
  handler), the `ghostex` CLI's wait-and-retry (`ghostex_cli/rpc.rs`).
- Shared: `packages/gx-protocol/src/approval.rs` (wire types; the signed payloads stay for older
  apps), the `approvalRequestsChanged` event frame in `event.rs`.
- Desktop: `apps/desktop/src/app/owner_security/` (`plain.rs` for a gxserver that approves plainly,
  `mod.rs` for an older one, `ui.rs` for the card), `packages/owner-keys` (the keys and the system
  prompt).
- Phone (phone repo): `src/security/approvals.ts`, `src/screens/ApprovalsScreen.tsx`,
  `src/machines/sshPairing.ts`.

## The rule (option B, 10 Nov)

The user (Q2140 = B): "thinking of removing all these dumb blocks because they're adding friction
and a lot of bugs … i dont know why we want to ban agents from doing everything with ghostex", and
"add a toggle to require touch id/pin etc for access but disabled by default, add it to security".

1. **The door stays.** Nothing from the network gets in without a token it got from pairing; an
   empty Easy Connect allow-list lets nobody in; a Collab link needs its code and, in Approve mode,
   each guest message waits for your click.
2. **Only what lets someone new in asks**, with one plain Approve / Deny card: no Touch ID, no
   signature, no owner or approver key.
3. **Everything else just works** for you, your devices and your agents: settings, connected
   computers, GBots, Autopilot, Cloud Boxes, teams, extensions, secret providers, full access and
   steering other sessions never ask and are never refused because the caller is an agent.
4. **One switch, off by default:** Settings > Agent Permissions, "Require Touch ID or your password to
   approve" (`approvalsRequirePresence`, per platform; the phone's "Require Face ID to approve" on
   the computer's page under Machines). It is a check the approving device makes itself before it
   sends the same plain approval; gxserver keeps it per computer and reports it as
   `requirePresence` in `/api/securityStatus`, so every device approving for that computer follows it.

## Who is calling: `Principal`

The auth gate (`route_http/dispatch.rs`) settles one `Principal` per request and hands it to
every route as `RouteHttpRequest::caller`.

| Principal | Token | Notes |
| --- | --- | --- |
| `Owner { device_id }` | `gxo_…`, in the desktop app's memory only | Opened with the owner key (`/api/openOwnerSession`). gxserver keeps only its hash (newest four per device), so it survives a gxserver restart. Since the owner-only door (below), the app opens it on its own computer's gxserver and sends it only with pairing codes and Approve (`owner_security::door_token`); its other calls use the token file. |
| `Device { device_id }` | `gxd_…`, bound to the phone's device key | A paired phone; `device_id` is its row in Paired devices (pairing v2, see below). |
| `Session { project_id, session_id, role }` | `gxs_…`, in the file `GHOSTEX_SESSION_TOKEN_FILE` names (`GHOSTEX_SESSION_TOKEN` holds `gxs_in-file`; see "Session keys" below) | Issued when an agent or terminal starts (zmx and wmx), a new one when its terminal really starts again with nothing of it running, revoked when the session is deleted (and by a 5-minute sweep for sessions deleted another way). `role` from the coordinator markers: `agent`, `coordinator`, `thread`; `head` is never stored (see "Chief's head role" below). The `ghostex` CLI inside a session sends it. |
| `LocalAgent` | the token file `gxserver/auth/token` | You: the desktop app (for every call but pairing codes and Approve), the GPUI web build, the CLI in your own terminal, a phone on its SSH login, and another computer's app through its SSH tunnel. Hooks, plugins and older sessions use it too, and any agent can read it, so once the computer has an owner device it no longer keeps the door (below). |
| `Peer { server_id, name }` | a connected computer's grant | Keeps `PEER_ALLOWED_ENDPOINTS`. |
| `Guest { share_id }` | `gxshare_…` | Keeps `GUEST_ENDPOINTS`. |
| `Extension { extension_id }` | an extension's API token | Keeps the extension registry's scope. |
| `Anonymous` | none | Public routes only. |

The sockets (`/api/events`, `/api/terminal`, `/api/voice`, `/api/browserTcp`, the CEF DevTools
host and pages) don't go through that gate: they take the token file, a phone's `gxd_` and the
desktop's `gxo_` owner session (`auth::is_authorized_client_token`). The desktop sends `gxo_` on
every call once it is open, its sidebar store's `/api/events` socket included, so a socket that
refused it would empty the sidebar of this computer's projects and sessions. A live `gxs_`
session token opens only `/api/voice` and the DevTools pages (`/api/cefDevtools/json`,
`/api/cefDevtools/page/<id>`, `auth::is_authorized_session_client_token`): the `ghostex` CLI in a
session sends it for `ghostex voice` and `ghostex browser mcp`. No client in a session uses the
others, so they keep refusing it. A cloud box attach (`ghostex_cli/cloud_attach.rs`) sends the
box's own token file, peers and extensions open no socket. Test:
`server/src/server/tests/socket_tokens.rs`.

## Session keys: files, not environment variables (29 Dec 2026)

A session has two keys: its `gxs_` token, and in a Native chat the `gxacp_` secret with which its host
(`ghostex acp-host`) opens `/api/agentChatChannel`. Neither may be in an environment or on a command
line, because a process listing with environments puts them into chats and logs. **This stops accidents
only.** Any program of the same user can still open a 0600 file: the same-user limit of #495 stands.

- **The token** is in a 0600 file (`server/src/security/session_token_files.rs`), whose path is in
  `GHOSTEX_SESSION_TOKEN_FILE`. The path stays the same as long as the session exists; a renewed token
  replaces the content, and the file goes when the session is deleted. Files are in
  `auth/session-keys/` (0700). Those of GBot API chats are in `session-keys-api/` beside the auth
  folder, which can be passed through but not listed (0300): their sandbox closes the auth folder. A
  fork keeps the sandbox but no mark of it, so the start also looks at the command. On Windows theirs
  are with the others. `GHOSTEX_SESSION_TOKEN` is also set to the fixed value `gxs_in-file` (never
  a token of its own), which keeps running sessions working with an older `ghostex`.
- **Read it only through `ghostex_agent_tools::session_token`.** A named file that can't be read means
  the session has ended (`Held::Ended`): refuse, never fall back to `auth/token` and never take it for
  "no session" (`Held::None`), or what an ended session left running would act as the user.
- **The channel secret** is in a one-shot 0600 file in `auth/acp-secrets/`, named by
  `GHOSTEX_ACP_CHANNEL_SECRET_FILE` when a terminal starts and by `--channel-secret-file` when a host
  is typed into a running shell. The host deletes it as it reads it. The secret is made from the
  session's token, so it is renewed with it.
- **Renewing both** for one session: close or sleep it until nothing of it runs, then start it again.
  gxserver never renews the keys of a running session, because a running host keeps its own in memory;
  when it can't tell whether something still runs, it doesn't renew either (`zmx/launch.rs` `nothing_runs`).
- **Sessions an older gxserver started** have the values themselves in `GHOSTEX_SESSION_TOKEN` and
  `GHOSTEX_ACP_CHANNEL_SECRET`, and outlive the update. Both are still read, and the older channel
  secret (made from ids only) still counts, until the session's terminal starts again. That code can go
  once no session can still run that was started before the first release with the files.
- **Going back a version** with sessions running: `ghostex` in a running session keeps working with
  `GHOSTEX_SESSION_TOKEN=gxs_in-file`; an older gxserver refuses the new channel secret, and an
  older Claude SessionStart hook or a Native host started inside that shell sends `gxs_in-file` as
  it is, so running Native chats must be put to sleep and woken.

## The owner-only door (W524, 16 Nov)

The user: only the Ghostex app on this computer or a paired phone makes pairing codes and approves
new devices; agents running as the user must not (CDXC:Security 2026-11-16 in
`server/src/security/policy.rs`). `SecurityState::keeps_door(caller)`: the owner session and paired
phones always; the token file only while the computer has no owner device (`has_owner_device`: an
owner key is enrolled, or a phone paired with its own token, remembered for good as `ownerDevice` in
`rememberedApprovals`). Once it has one, the token file:

- gets the code from `/api/remotePairingCode` with `openTunnel` at once, with no card (Q3723,
  17 Nov: a code lets nothing in by itself; every device that uses it waits for "Let <it> connect
  to <this computer>?"). Session tokens (agents in Ghostex sessions) and other computers' agents
  still get no code; a program that reads the token file itself does (the reviewer's note at
  `pairing_code_gate`). Each code opens a ten-minute window (`TOKEN_FILE_CODE_WINDOW_MS`). While
  this computer's only owner is its own app (`only_own_app_owns`: only `appOwnerKeys`, never a
  phone), the token file may approve (`terminal_may_approve`, Q-4B and the review of 8abb0a8db):
  - a computer (never a phone) joining with a code a terminal was shown in that window, as many
    as the user lets in (no once-only limit, the user's Q3). Any program holding the token file,
    an agent too, can do this, so such a join is **tunnel only**: approved by the token file while
    this computer has an owner device (`decided_by` `localAgent`, read from the stored request in
    `pairing_status`, so a restart in between changes nothing), it gets the Easy Connect
    allow-list entry and never an SSH key line (`tunnelOnly`, `sshKeyInstalled: false`), and the
    joining app signs in with the user's own SSH login there (the Connect a Computer window's
    password step). An agent's made-up computer reaches sshd and nothing more;
  - then, within ten minutes of that join, one door-only ask to manage this computer that the
    joined computer **proved**: the finished pairing hands it a one-time secret (`handover` in its
    signed `/api/pairingStatus` answer, passed to its app by `/api/computerPairingStatus`; only
    that computer gets it, once), its app asks to manage this computer through its tunnel as
    before (`enrollOwnerKey`, door scope), then runs `computer-code --prove-handover=<ask id>`
    through its SSH login here with the secret on stdin (`owner_security/handover.rs`).
    `/api/proveOwnerHandover` (token file only, loopback listener only) traces the calling process
    in the kernel's socket table (`remote_access/ssh_login_trace.rs`: `lsof` and `ps` on macOS,
    `/proc` on Linux, refused elsewhere) up to a root `sshd-session`/`sshd` within three steps,
    every process below it this user's, and only then ties the ask to the join and spends the
    secret (`prove_terminal_handover`: a waiting door-only ask made after the join; the scope is
    read from the key kept with the request, never the summary). `/api/securityStatus` lists the
    proven asks to the token file (`terminalHandovers`), which is all `computer-code` offers. That
    ask is the one request its asker may approve (`approve_plain_as`'s `own_ok`): the joined app
    reaches gxserver with this computer's token file too. Any other ask in the window, an agent's
    included, stays unapprovable here.

  gxserver logs each step ("ownership.terminalJoin", "ownership.handoverProven",
  "ownership.handoverRefused", "ownership.handover"), and once the proven key is in, this
  computer has another owner and the terminal approves nothing more (every join's secret is void,
  `clear_terminal_joins`). Joins and secrets are kept in memory: after a gxserver restart the
  joined computer gets a new secret only by joining again. Same-user limits: a program that can
  already sign in here over SSH (the user's key in `authorized_keys` and a private key it can
  read), or inject code into a process in the user's SSH login, passes the trace; either could
  already add its own SSH key without gxserver. Otherwise the terminal never approves here, even on a
  headless computer (the user, 17 Nov, Q-3A); instead `/api/securityStatus` names who can
  (`approvesHere`: each owner app by its computer's name, `thisApp` for this computer's own, each
  paired phone and computer), and `ghostex computer-code` and the CLI's approval wait say "Approve it
  in Ghostex on <them>", this computer's own app last. Each owner app connected to this computer
  shows both asks (the code, then "Is this your computer?") as cards: live from the event, through
  the one entry that can approve when the same computer is added twice, and from the once-a-minute
  renewal when the event was missed (`owner_security_show_missed_requests`);
- can't approve `pairingApproveDevice`, `pairingShowCode` or `addApproverKey` requests
  (`opens_door`; `/api/approveApprovalRequest` answers `forbidden`); it still lists and denies;
- adds a new owner key (`/api/enrollOwnerKey`) only with an approved `addApproverKey` (the desktop
  waits on it and repeats with `approvalId`; `askOwner: false` answers `ownerApprovalNeeded`). The
  first key on a computer with no owner key and no paired phone goes in at once only with the
  one-time value the app hands gxserver as it starts it (`auth/first-key-handoff`, written by the
  app just before the launch, read and deleted by gxserver first thing, never in an environment;
  `firstKeySecret` on the enroll). Without it no key is added there, so on a computer where the
  app never starts gxserver the token file keeps the door until a phone pairs. Known same-user
  limit: whoever starts gxserver picks that value. Any program running as the user can write the
  file and start gxserver itself, then add the first key; on a computer without the app and
  without a phone, that leaves the user locked out until the reset below. It could also read the
  file in the moment before gxserver deletes it. The app deletes a handoff gxserver didn't take
  (a failed launch, or a gxserver already running). A computer upgraded
  with a phone but without the app's key asks the phone once.

`/api/securityStatus` says `mayApproveDevices` for the caller. Everything else the token file does is
unchanged.

Door sessions (review M2): the app opens its owner session with `scope: "door"` on
`/api/openOwnerSession` (and enrolls its keys with `scope: "door"`, kept in `doorOnlyKeys`, which then
open nothing else). Since 17 Nov every owner session is a door session, whatever `scope` says and
whenever its key was enrolled, because the scope isn't signed (CDXC:Security 2026-11-17 in
`security/owner.rs`); an app from before 16 Nov falls back to the token file for its other calls. Such a session is kept apart from the owner sessions (`doorSessions` in
`security.json`), lapses after 12 hours (`DOOR_SESSION_TTL_MS`, the app opens another), and is
known only on `DOOR_SESSION_ENDPOINTS` (pairing codes, approvals, paired devices, the connect-back
signature, `securityStatus`, and what only the user may click, such as `/api/sharing` for a page's
link on GitHub or claude.ai and `/api/sendPageToClaude`); every other route, socket and relay answers 401. The "act as you"
card ends with a PIN (four words for an app older than 13.7.0, which has no PIN) from SHA-256 of the request's own nonce (made by gxserver for that
request) and the key id (`approval::owner_key_words_input`); the asking app gets the request back
and shows the same one. The card says what the key may do (door only, or everything for an
older app's key without a scope). It names the computer and its server id, and the asking app names the
computer and id it means. A request carrying this start's one-time value (this computer's app) is
never capped or pushed out; past three waiting (`OWNER_KEY_REQUESTS_WAITING`) a new request pushes
out the oldest one that isn't the app's (as replaced, so its asker may ask again), and the token
file makes at most 12 new ones an hour (`OWNER_KEY_REQUESTS_PER_HOUR`); past that it is refused
with plain words the asking app shows, and the security log notes `ownerKey.flood` once an hour. Each connected computer gets its own owner key in the
app (`load_or_create_scoped_owner_key`), so its signature opens nothing on another computer (review
B1). The key, the cached session and the server-id pin are named after the app's own id for
that machine (its settings) mixed with a salt kept in the key store, never after anything the
machine hands over; the pins are saved in `owner-session-pins.json` in Ghostex's state folder, and a
server id pinned to one machine is refused for another.

Phones: once the computer has an owner device, `/api/removePairedDevice` removes a paired phone
(a row with its own token) only for the door's keepers (the owner session, a paired phone); an
agent's session token or the token file can still deny a pending one and remove a computer, which
only close doors. This computer's own app removes a phone without an owner session too: it sends
the one-time value it handed gxserver at start (`firstKeySecret`, only on that call, only while it
holds one), which only the app that started this gxserver has (GitHub #1571: a phone paired before
the app's key went in, then uninstalled, left nobody to approve the app or remove the phone). The
first owner key goes by what is here now (`take_first_key`: no owner key and no paired phone),
not by the remembered `ownerDevice`, so once that phone is gone the app's key goes in as the
first; the token file alone still keeps no door. An app that holds no value (gxserver was already
running when it started) says to stop the server and open Ghostex again. Recovery when no owner device is left (the app's key is gone and no phone is
paired): stop gxserver (`gxserver stop`; quitting the app leaves it running), move
`auth/security.json` aside, delete the rows of `remote_paired_devices` in `state.db` and the
`ghostex-paired:` lines in `~/.ssh/authorized_keys`, then open the app: it starts gxserver with its
one-time value and its key is the first again. Help says the same (features.md, Connect a
Computer). Moving only `security.json` aside reopens nothing while a phone row remains: a paired
phone in the database marks the computer as owned at every start.

Connected computers: the desktop reaches another computer through its SSH tunnel with that
computer's token file, so there it is the token file too. Where that computer says
`mayApproveDevices: false`, the app opens its owner session there quietly where its key is already
in, and never asks there on its own (at connect, in the renewal, on restarts). Only the user's own
window or click that needs it (that computer's pairing code, an Approve or a device removal there,
Stop on one of its sessions) asks: one `addApproverKey` card ("Let <computer> (Ghostex app) show the
pairing code of <that computer> …") on that computer's app or a phone paired with it, reused while
it waits (ten minutes; a request stored with a longer wait lapses then too, `OWNER_KEY_ASK_TTL_MS`);
denied, it isn't asked again until the app restarts; lapsed, the user's next such click asks once
more (`owner_security::ask_again_after_lapse`). The key goes in the moment the owner approves, whatever
the asking app does next (`enroll_owner_key_on_approval`: the key kept with the request, checked
against its target and params digest, and the request marked spent); the app, told of the approval,
comes back at once with the id anyway, which a gxserver from before 17 Nov needs within 2 minutes.
Once approved, its owner session there (which survives that gxserver's restarts) goes only with that
computer's codes and Approve (`owner_security::remote_door_token`), and that computer's pairing cards
are approvable here (`answerer_for`); until then they show as "Approve on <computer>". Where that
computer's token file still keeps the door, nothing is enrolled. A computer connected before 16 Nov may list only this app's old shared owner key (apps then enrolled one key everywhere). There the app may use that key once, for its own waiting ask for its new key there (`approve_with_shared_owner_key`, CDXC:Security 2026-11-17), and only on the user's click: the ask there comes only from the user's own click on that computer (its pairing code, an Approve there); after a full connected-computers registration pass the background only checks that waiting ask, never asks itself, then shows one card, "Let this Mac manage <computer> again?", in plain words: the computer by its name in Settings > Devices, the name the computer that answered gives itself, and for SSH the host name when it is a name (never an address or an Easy Connect code); the Touch ID prompt reads "let this Mac manage <computer> again", and prompts for other requests drop the server id and key words from the request summary (`presence_reason`) (`old_key_unlock_offer`, `old_key_unlock_card`); the old key signs only inside that card's Approve, for the server id that card was checked for (`unlock_with_old_key`), so a card clicked after its request lapsed asks again and finishes in the same click, after Touch ID where this Mac's own Settings > Permissions switch asks. Where that computer's `securityStatus` says `approveWithOwnerKey`, the old key signs that one approval (`/api/approveWithOwnerKey`: `ghostex-owner-key-approval-v1`, server id, request id, its nonce, the new key id, `door`); The call also carries the new key exactly as its request sent it; gxserver checks it against its own server id, that request and the request's own parameters (that key, door-only), approves it, enrolls the new key door-only in the same step, and only then retires the old key there (`retiredOwnerKeys`: it opens no session and approves nothing there again, its door sessions end, and `securityStatus` stops listing it, while it still counts as an owner device). A lost answer leaves nothing half done: the app's next `enrollOwnerKey` finds its key there. A key this computer's own app enrolled with the one-time value it hands gxserver at start (`appOwnerKeys`) is never retired, so a Mac cloned from this one (same Keychain key) keeps its own computer. On an older gxserver (LEGACY-SHARED-KEY-SESSION, to delete once all have updated) it opens one door session with the old key and approves with it, and first needs the server id to be the one the app registered for that machine and one this computer's gxserver lists (`recorded_server_id_matches`). Both ways the server id must not be this computer's, pinned to another machine, or (for a machine not pinned yet) reported by another connected machine at its registration (`check_server_id`), and the pin is written only right before the signature. Full owner sessions saved before 17 Nov are dropped when gxserver loads `security.json` (`restore_owner`). A same-user program that rewrites `security.json` or the paired devices database can still
undo this.

## What they may do: `Capability`

`Principal::has(capability)`: the owner session, the token file and a paired phone (`is_owner_device`,
"you") hold every capability. An agent's session token holds every one except the two that keep
the door: `DecideApprovals` (list, approve and deny requests) and `OwnerSecrets` (answer a secret
request, have gxserver read a secret provider reference, the phone's Cloud Box kit). Coordinators
manage only their own threads (`ManageAnyThreads`, for any coordinator's threads, is yours and
the token file's), which is how threads are organised, not a security rule. Peers hold only
`RequestSensitiveAction` and keep `PEER_ALLOWED_ENDPOINTS`; guests, extensions and anonymous
callers hold none and keep their own allow-lists.

Refusals that stay because they keep the door: an agent's session token can't approve or deny,
list requests, answer or read a secret, enroll an owner key, get a pairing code (it gets the
connection details with an empty code), or ask to pair over SSH (`/api/pairOverSsh` takes only the
token file); a request is never approved by the caller that asked (`ApprovalStore::approve_plain`).
A GBot API chat takes input only from you (`api_chat_refused`): its text comes from outside Ghostex.
A thread's approval card relayed to its coordinator's chat is answered only by you
(`relayed_card_refusal`): gxserver refuses a relayed answer (`relayedFrom`) from anyone but your
own computer and phones, and while the card waits, an approval answer to that thread and any typing
or Enter into its terminal from an agent's session token, another computer's agents, extensions or
guests. Escape and Ctrl-C still pass (they cancel; coordinators stop stuck threads that way).

### Chief's head role

Chief (`server/src/chief/`) is one coordinator session per computer that the user lets steer every
other session (CDXC:Chief). No token is stored with `SessionRole::Head`: Chief's token holds
`coordinator` like any coordinator's, and the auth gate makes it `Head` per request
(`chief::settle_principal`) only when its `(project, session)` is the one in gxserver's Chief
record (`metadata.chiefSession`, written only when gxserver itself creates that session). New Chat and
Change Agent therefore take the role away from the old chat on the next request. `/api/chief` `open`, `newChat` and
`setAgent` accept only the owner's devices and the token file.

"Coordinators manage their own threads" is checked by who the session is, not by its token's role
(a session promoted to coordinator keeps the role it started with): `coordinator_refusal` in
`server/src/server/security_gates.rs` refuses a session that links threads to, edits or promotes a
coordinator other than itself.

## How a route declares what it needs

`security::route_access(path) -> RouteAccess`, enforced by `security_gates::gate` for owner,
device, session and token-file callers before any route handler runs:

- `Public`: no token.
- `Needs(Capability)`: the caller must hold it (the default for unlisted routes is
  `ProjectSessions`, which every agent holds).
- `Presence(SensitiveAction)`: the whole call is one sensitive action; the gate asks with the
  call's params.

A route that is only partly sensitive is gated in `security_gates.rs` for that part (Easy Connect), or
from its handler with `require_owner_presence` (pairing and Collab).

Routes answered before the token gate (`route_http/dispatch.rs`), each trusting only its own
check: the Composio sign-in redirect (its OAuth `state`), visual pages, file links, and the GBot
API, `/hooks/gbots/…` (`server/src/gbots/api/inbound.rs`). The GBot API is opened only by that
GBot's own `gxb_` key (32 random bytes, stored as its SHA-256 in `gbots_bot_keys`, one live key per
GBot), which is checked there and accepted nowhere else, so it never passes the gate as another
caller. It answers on the local listener only (127.0.0.1 and `::1`; devices reach it only over an
SSH path they already have), with 10 calls a minute per key, 200 messages and 20 new chats a day,
at most 3 open chats and one new chat a minute. Its chats (`runtimeSettings.gbot.openedBy:
"api:<keyId>"`) start in their own folder (`<app data>/gbots/api/<botId>/`, outside the GBot's
folder) with a brief that leaves out memory and preferences unless the owner shares them, are
always held to the secret folders plus gxserver's own files (`with_api_chat_sandbox`: Codex in a
read-only profile writing only its folder, Claude's deny rules), never write memory, and take input
(answers, typing, messages, queue edits, interrupts) from the owner's devices only
(`api_chat_refused`, checked before every other gate). `/api/updateSession` keeps the `gbot` and
`gbotHome` marks and an API chat's folder as stored (`gbots/markers.rs`).

## What asks: `SecurityState::skips_approval` (`security/policy.rs`)

The list is `ghostex_gx_protocol::approval::STILL_ASKS` (action, when it asks), which `skips_approval`
reads. Settings > Agent Permissions links to the same list in plain words in the docs
(`customize/agent-permissions` in the website's repository): change its line there with the rule.

| Action | Asks when | Who can approve |
| --- | --- | --- |
| `pairingApproveDevice` | a phone or computer asks to pair (a matching PIN) | you |
| `collabApproveGuestMessage` | each guest message in Approve mode | you |
| `easyConnectEnable` | an agent's session token turns Easy Connect on, the first time (remembered for good in `security.json` `rememberedApprovals`; an allow-list that already holds a device counts) | you |
| `easyConnectAllowList` | an agent's session token adds a device to the allow-list (emptying it closes it, so never asks) | you |
| `collabShareChat`, `collabEnableSendMode` | an agent's session token makes a share, asks for its link again, or turns on Send mode | you |
| `meshChange` | a paired phone asks to change the mesh or a computer's Agent access (`/api/meshChangeRequests`, `ai/computer-mesh.md`) | you, only in the Ghostex app on a computer: it signs the change itself, and `/api/approveApprovalRequest` refuses this kind from everybody |
| `outsideAppMessage` | an app outside Ghostex sends to a chat that acts without asking, or where nobody can tell ("Apps outside Ghostex" below) | you: the Ghostex app here or a paired phone |
| every other action | never | |

Your own click in Ghostex is the approval for your own action, so it never makes a card. A
skipped call gets a `PresenceGrant` with `by_policy: true` and a stand-in approval (id `allowed`,
status `consumed`) that names the change and was never a request. Chief's steering of other
sessions is still written to the security log as `allowed`.

Settings: no setting asks or is refused for agents any more. The API and `ghostex settings set`
write the ten formerly owner-only keys (`help::api_may_write`); the committed Help keeps marking
them "not agent-writable" until the release that ships option B empties `USER_ONLY_KEYS` and
regenerates it (`~/.local/share/agent-work/Ghostex/security-b/release-steps.md`). Keys on the
Accounts and Remote pages, and keys holding a secret, stay out of the API as before: they are
account or pairing state, not preferences.

An agent's Default model has one way in from outside: `/api/agentDefaultModelMenu` with
`op: "save"` (`server/src/server/agent_default_model_menu.rs`), for the user's own callers
(`is_users_own_caller`), one agent's model and effort from this computer's own list.
`updateSettingsPatch` refuses `agentDefaultModels` and `agentDefaultEfforts` from every caller. Test:
`server/src/server/tests/agent_default_model_saves.rs`.

## The gate: `require_owner_presence`

In a route handler (`crate::server::require_owner_presence`):

```rust
let action = ActionRequest::new(SensitiveAction::CollabShareChat, "Share “Fix login” through a link")
    .target(session_id.clone())
    .params(Value::Object(params.clone()));      // the call's exact params; approvalId is dropped
let grant = match require_owner_presence(&state, &caller, action, &body_json, &path, &request_id) {
    Ok(grant) => grant,                         // asked nobody (`by_policy`) or spent an approval
    Err(response) => return response,           // 403 approvalRequired / approvalDenied / forbidden
};
// …make the change…
```

- The summary and detail are written by gxserver (or the Collab component), never copied from the
  caller: an agent must not write what you approve. Never put a secret in them.
- The approval is bound to the action, target and the params' digest (SHA-256 of canonical JSON).
- The error body is the usual RPC error plus `approval` (an `ApprovalRequest`), and its message
  names the id. The caller repeats the same call with `params.approvalId` once it is approved; only
  the caller that asked (or you) can spend it, once, within 2 minutes. A pending request lapses
  after 10 minutes; an identical pending request from the same caller is reused, and a newer one
  for the same thing (the same action and target, or for pairing the same device key) replaces
  the caller's older one, which becomes `expired` with `replacedBy` (a Collab guest's messages
  never replace each other).
- Clients: the `ghostex` CLI prints what it waits for on stderr, polls `/api/readApprovalRequest`
  and repeats the call (`--no-wait` returns at once). The desktop and the phone show the card.

## The approval API

| Endpoint | Params | Who | Result |
| --- | --- | --- | --- |
| `/api/listApprovalRequests` | none | you | `{ requests }`, pending, oldest first |
| `/api/readApprovalRequest` | `{ id }` | its requester, you | `{ request, current? }`: `current` is the newest request that replaced this one; an unknown id is `notFound` "This request expired." |
| `/api/approveApprovalRequest` | `{ id }` (older apps add `keyId` and `signature`, accepted and not checked) | you, never the requester | `{ request }` (status `approved`) |
| `/api/denyApprovalRequest` | `{ id }` | you | `{ request }` (`denied`) |
| `/api/securityStatus` | none | any but guests | `{ serverId, caller, plainApprovals: true, approveWithOwnerKey: true, requirePresence, mayApproveDevices, ownerKeys, approverKeys, pendingApprovals }` |
| `/api/listApproverKeys`, `/api/enrollApproverKey`, `/api/removeApproverKey` | as before | you | kept for older apps: an approver key enrolls at once and is listed, but approving checks no signature |
| `/api/approveWithOwnerKey` | `{ id, keyId, signature }` | any caller that may ask, on the loopback listener or its tunnels; the enrolled owner key's signature over that one `addApproverKey` request is the approval | since 17 Nov; `securityStatus` says `approveWithOwnerKey: true` |
| `/api/proveOwnerHandover` | `{ id, secret }` | the token file, on the loopback listener, from a process traced to an SSH login here | `{ proven, name, id }`: ties a joined computer's ask to manage this one to its terminal join (see the owner-only door); since the review of 8abb0a8db |
| `/api/enrollOwnerKey`, `/api/ownerChallenge`, `/api/openOwnerSession` | as before (`askOwner`, `approverKey` accepted) | the token file or an owner session (an agent's session token can't add an owner key) | kept for desktops from before plain approvals: a key enrolls at once, no "act as the owner" card (#532) |

Statuses: `pending`, `approved`, `denied`, `expired`, `consumed` (a replaced request is `expired`
with `replacedBy`; no new status, so older apps read it). Approving or denying a lapsed one answers
`expired` with plain words (`expired_message` in packages/gx-protocol/src/approval.rs: "This request
expired. Ask again from the phone."), a replaced one `replaced`. Requests are saved in
`gxserver/auth/approval-requests.json` (see Persistence), so after a restart they keep their id,
words and expiry. `/api/events` carries
`{ type: "approvalRequestsChanged", change: "requested"|"approved"|"denied"|"expired", request }`;
a replaced request goes out as `expired` with `replacedBy`, so its card closes and the newer
request's card shows. The desktop reads a card's request back before Approve and moves to
`current`, shown to be read (its words may differ), never approved for the user.

## Older apps and older gxservers

- gxserver says `plainApprovals` in `/api/securityStatus` and in `ghostex server endpoint`'s
  capabilities. A desktop (`owner_security/plain.rs`) or phone (`security/approvals.ts`) that sees
  it approves with `{ id }` (the system prompt first only with `requirePresence`); one that doesn't
  (a gxserver from 11.2.2 or earlier) keeps the signed approval, the owner session and the approver
  key. That client code is marked with a dated note: delete it once computers older than this
  release no longer matter.
- Phones and desktops from 11.1.0 to 11.2.2 against a new gxserver: their owner and approver keys
  enroll at once, their signed approvals count as plain ones, their pairing flow is unchanged, and
  calls that used to wait for an approval now just go through. An 11.2.2 desktop still hides a
  request its owner session made by device id; under option B your own devices make no requests,
  so nothing it hides goes unanswered.
- The desktop hides a card only for a request it got back from its own calls
  (`owner_security::plain::note_own_request`), never by device id: two Macs share an owner key
  after Migration Assistant (Gregg's report, 10 Nov).
- The payload an older app signs (`approval_signing_payload`) and the owner session's
  (`owner_session_signing_payload`) are unchanged in `approval.rs`; owner sessions still verify
  their signature, because an owner session is one of your devices.

## Persistence

`gxserver/auth/security.json` (0600, written whole through a rename): `ownerKeys`,
`approverKeys`, `sessionTokens` (whole tokens, so a session that still runs after a gxserver restart keeps the same one; the file
is as readable to a same-user program as the token file), `ownerSessions` (hashes only),
`approvedComputers` (server id → when; read by nothing since option B, kept so the file
round-trips), `rememberedApprovals` (key → when: approvals asked once and kept for good, today
`easyConnectEnable`; older gxservers ignore it), `approvedProjectReach` (`{ caller, target }`: an agent session and a project it may reach). An unreadable file is moved aside and gxserver starts with
none; the desktop then enrolls again on first use.

`gxserver/auth/approval-requests.json` (0600, written whole through a rename on every change):
each request with its asker (`requester`, a `Principal`), `shared`, `replaceKey`, and `resume`:
what the part of gxserver that asked keeps to finish it once approved after a restart (`pairing`:
the waiting phone or computer, restored by `RemotePairingRuntime::restore_waiting`; `collab`: the
call Collab repeats, restored by `collab_shim::http::approvals::start`). Decided requests are kept
30 minutes, so a client hears how its request ended. An unreadable file is moved aside and the
askers ask again. Older gxservers ignore the file.

## The security log (`crate::audit`)

The gate writes to the hash-chained security log: a new request as `pending` (which also sends
the phone a push), a refusal at the gate, a denial at `/api/denyApprovalRequest`, owner and
approver keys added or removed. When the gate spends an approval on a request, it is noted for
that request (`audit::note_approval`): an entry the route's handler records with `Outcome::Done`
carries the approval and reads as `approved`. Routes whose handlers keep no entry of their own
(prompt answers, terminal input, settings, GBots on) get one `approved` entry from the gate. The
log names `gxs_` callers as the session and `gxo_` callers as the owner.

How each request ended is its own entry, against its id (`approval.id`), written by
`note_request_event` (server/src/server/security_http.rs) and never sent to the bell:
`approval.approved` (outcome `approved`, actor the approving caller, reason the kind of device:
the app's owner session, a paired phone, or the token file), `approval.expired` (`expired`:
"Nobody answered within 10 minutes", or "Approved, but the change wasn't made within 2 minutes"),
`approval.replaced` (`replaced`: "Replaced by the newer request apr_…"), `approval.withdrawn`
(`withdrawn`: the session that asked was closed; its waiting requests go with its token). A denial
keeps its entry under the request's own action (`denied`). A phone's `pairing.request` entry
carries its request id. No new field: old log files and old readers stay as they were (an unknown
outcome shows as "Recorded"). Every lapse is announced, whichever call found it
(`ApprovalStore::expire` drains them every 15 seconds).

gxserver.jsonl keeps an info line (`log_record`, written whatever the diagnostics switches say)
for each `approvalRequested`, `approvalApproved`, `approvalDenied`, `approvalEnded { outcome,
replacedBy?, why? }`, `approvalSpent { caller }` (the gate spent it on the call it was made for)
and `approvalRead { answer, caller }` (only when the answer for that id changed): ids, actions,
statuses and caller kinds, no summaries, tokens or keys. A connected computer's renewal makes no
request and writes nothing here.

## Security events (in-process stream)

`state.security.subscribe()` returns a `tokio::sync::broadcast::Receiver<SecurityEvent>`; a slow
subscriber loses the oldest events (`Lagged`) and never blocks gxserver. Events (`type` tag,
camelCase): `approvalRequested`, `approvalApproved { keyId }`, `approvalDenied { by }`,
`approvalExpired` (a replaced request too, with `replacedBy`), `approvalWithdrawn { why }`,
`sensitiveActionAuthorized { action, target, approvalId, caller }` (an approval
was spent; the action is about to run), `sensitiveActionPerformed { action, target, caller, ok }`
(from `record_performed`), `sessionTokenMinted`, `sessionTokenRevoked`, `approverKeyAdded`,
`approverKeyRemoved { by }`. The audit-log thread owns the hash-chained log and the notification
per event.

## The voice agent's tools

The voice agent's tools call gxserver's own routes on the loopback listener
(`voice_agent/loopback.rs`) with the token the attached client opened `/api/voice` with
(`Input::Caller`, the last client to attach wins), not the token file: the desktop's `gxo_`, a
phone's `gxd_`, a session's `gxs_`, or the token file (the web build, `ghostex voice` outside a
session). So a call can do exactly what its client may. The owner's devices answer prompts, type
into sessions and stop turns without asking, as their own clicks do. For any other client a gated
call answers `approvalRequired`: the tool tells the model at once that it waits for the user's
approval on their computer or phone (the request is an agent's, so it shows as a card on both),
`voice_agent/approvals.rs` reads the request every two seconds as that client, and once approved
runs the tool again with the approval (calls that already went through are not repeated) and
announces the result; a denial or a lapse is announced too. Test:
`server/src/server/tests/voice_caller_token.rs`.

## Pairing v2 (devices)

Code: `server/src/remote_access/pair_device.rs`, `packages/gx-protocol/src/pairing.rs`.

- `/api/remotePairingCode` gives a code (the one-time nonce) with `openTunnel: true` (the desktop's
  Show QR sheet is open) to the owner session and paired phones, and to the token file as the
  owner-only door says; everyone else gets the Easy Connect details with empty `payload`/`text` and
  no `secret`. A code lives 5 minutes and is single-use.
- How a new device gets past Easy Connect's allow-list to ask at all (`server/src/tailcat/door.rs`):
  while a code is shown or a device waits as Pending, a third Easy Connect helper (lane `door` in
  `easyConnect.helper` log lines) runs open and the QR carries its address; the two helpers paired
  devices are on are never opened and are not restarted for it. The text code names the first
  helper, where a new key is let in when it knocks (that one helper starts again with it). An
  approved key goes on the allow-list of both helpers at once (they start again once with it), and
  the door stops when the window closes; a removed key still restarts the helpers at once. The
  address list a paired device gets names the addresses of both doors a code can carry (the one
  pinned to the relay and the one on the public relays) last, each flagged `door`, only so a
  phone can tell at its next scan that the door is this computer's (the old phone app compares
  the key inside an address); the doors themselves still answer only while a code is shown.
- The relay check (`server/src/tailcat/relay_check.rs`) has a tailcat client key of its own beside
  each helper's key (`relay-check.private.json`). It is on no allow-list and is never added to
  one: gxserver says hello with it to this computer's own address, the helper logs the hello and
  refuses the key, and that log line is all the check uses. While a pairing code is shown its
  refused hello is not a knock.
- `/api/pairDevice` (public) takes `deviceKey` (P-256, `ecdsaP256Sha256`) and optionally the
  phone's `approverKey`, consumes the code, and answers `{ status: "pending", pendingId, words }`.
  It creates a `pairingApproveDevice` approval request (target: the pending id; the detail names
  the PIN) with `Principal::Anonymous` as requester. Nothing is granted yet.
- PIN: SHA-256 of `ghostex-pairing-pin-v1\n<nonce>\n<deviceKey.publicKey>`, six characters of
  `PAIRING_PIN_ALPHABET` (31, no 0, O, 1, I or L), worked out on both sides. The asker sends
  `supportsPin: true` and `supportsFullPin: true`; from a Ghostex that sends only the first (13.7.0
  until the PIN of six) both sides show its first four. An approval request carries those four as
  `pin`, which older apps read, and all six as `fullPin`. Every screen shows it with
  `native_modal_kit/pairing_code.rs` (desktop, browser), `PairingCode.tsx` (phone) and
  `ghostex_cli/code_boxes.rs` (terminal). Without it (a Ghostex older than 13.7.0) both sides show
  the words below and say to update the older one. Never show a PIN on one side and words on the other.
- Words: SHA-256 of `ghostex-pairing-words-v1\n<nonce>\n<deviceKey.publicKey>`, first three bytes,
  each an index into `PAIRING_WORDS` (256 words). The phone computes them itself.
- `/api/pairingStatus` (public) `{ pendingId, timestampMs, signature }`, signed by the device key
  over `ghostex-pairing-status-v1\n<pendingId>\n<timestampMs>`. The ask that finds the approval
  signed spends it and writes the pairing: the restricted SSH line, the device row with its key, a
  `gxd_` token (30 days) and, if sent, the phone's approver key (enrolled with the same approval).
- `/api/cancelPairing` (public, phones, since 15.0.0) `{ pendingId, timestampMs, signature }` over
  `ghostex-pairing-cancel-v1\n<pendingId>\n<timestampMs>`: Cancel on the phone ends its waiting
  request at once. An older computer doesn't know it, and there the request lapses by itself.
- `/api/renewDeviceToken` (public) `{ deviceId, timestampMs, signature }` over
  `ghostex-device-token-v1\n<deviceId>\n<timestampMs>`: a fresh token, the old one stops working.
- `/api/pairedDevices` lists `pending` (with words) beside `devices` (`status`: `paired` or
  `legacy`). `/api/removePairedDevice` revokes a device (key line, token, push, allow-list entry,
  approver key) or denies a pending one; it never needs approval.
- Phones that sign in over SSH (Tailscale, the local network) pair through that login:
  `/api/pairOverSsh` (token file only, `LocalAgent`; a session token, peer or paired phone is
  refused) takes `/api/pairDevice`'s body without the code, SSH key and tailcat key, and answers
  `{ status: "pending", pendingId, nonce, words }` (words from that fresh nonce and the device key).
  The same `pairingApproveDevice` request (its params carry `overSsh: true`) and `/api/pairingStatus`
  finish it without the SSH line and allow-list entry: the device row, the `gxd_` token and the
  approver key. Such rows answer `overSsh: true` in `/api/pairedDevices`, as do their Pending
  entries. `ghostex server endpoint` lists the `pairOverSsh` capability.
- Computers pair the same way (`kind: "computer"` on `/api/pairDevice`, sent by the connecting
  computer's gxserver from `/api/pairComputer`, `remote_access/computer_pairing.rs`): Pending, three
  words, the signed approval; what it grants is the computer's tailcat client key on the
  allow-list and, when it sent one, its SSH key as a restricted line (since 14 Nov), never a token:
  a computer reaches gxserver through connected-computer grants. A computer the token file
  approved while this computer has an owner gets the allow-list entry only and signs in with the
  user's own SSH login (see the owner-only door). An empty Easy Connect allow-list is closed.
- Rows from before 11.0.1 are `legacy`: no token, SSH line removed at start where no Windows
  administrator prompt is needed. `remote_access::has_active_easy_connect_devices(&db)` and
  `easy_connect_devices_to_pair_again(&db)` are for the one-time re-pair notice.

## Apps outside Ghostex (MCP over the network, W1467)

Claude, ChatGPT, Grok Bot and others can look at your projects and chats, send messages and start
chats. Code: `server/src/outside_apps/` (`store.rs` what is kept, `door.rs` the listener, `oauth.rs`
and `sign_in.rs` the sign-in, `reach.rs` what an app reaches, `send.rs` handing its words to a
chat, `http.rs` the owner's calls), the window in `apps/desktop/src/app/window/connect_app_modal.rs`.

- **A door of its own.** Its listener on 127.0.0.1 serves only MCP, the sign-in and its metadata,
  and never the API. The network reaches it through OpenTunnel or the user's own address. It runs
  only while an app is connected and the switch is on, or while the connect window is open.
- **Who may open it:** only `Principal::Owner` and `Principal::Device` connect an app, switch the
  door on, raise a level or add projects (`may_open`). The token file and agents' session tokens
  never do. Everybody who counts as you may close: Off, Remove, a lower level, fewer projects.
- **Signing in** (OAuth 2.1, PKCE S256) works only while the connect window is open. The page an app
  opens shows six characters, and the user types them into Ghostex. That is the check: nobody
  compares codes, and a stranger who starts a sign-in gets nowhere without a user who types their
  code. No approval card, so an agent has nothing to press.
- **Tokens** are kept as hashes: access 1 hour, refresh 30 unused days and replaced at each use. An
  old refresh token that comes back signs the app out and tells the user.
- **What an app reaches** is read anew at every call: its level (look, send, start), its projects
  and whether it is on. Ghostex AI's home, chats without a project and GBots are out of reach also
  when a list names them, and what is out of reach answers "not found".
- **An app's words are never the user's.** They stand behind Ghostex's label as a quote
  (`label.rs`), settle no ask and approve nothing. Reading a chat gives out what the chat shows, not
  Ghostex's notes.
- **Sending** never uses a chat's queue. gxserver holds the text for at most 10 minutes and hands it
  over in one step with looking at the chat: free, no prompt open, and in a mode that asks. Every
  other chat needs the user's yes for that one message (`outsideAppMessage`): one that skips
  permissions, one Autopilot answers for, a coordinator, and every agent whose live mode Ghostex
  can't read. `may_go_on` in the send path refuses by default, so a new way to send is closed until
  somebody opens it. After a no, nothing of that app goes to that chat for 10 minutes.
- **An app can never** approve anything, answer for the user, merge, change settings, accounts or
  its own level, open a file or a terminal, or close or delete a chat. A chat it writes to can do
  what that chat may do, reading files included, and the window says so before Approve.
- **The check before a yes** (Touch ID, Windows Hello, Face ID or the password): where that switch is
  on, gxserver refuses every call that gives more without `confirmed`, also opening the window when
  it lets apps in again. The approving device makes the check; gxserver can't prove it.
- **Other computers** (`elsewhere.rs`, `visits.rs`): the app's own computer sends the call
  (`/api/outsideAppCall`), never an agent through the relay. The other one takes the sender from the
  connection, runs its own tools under its own rules, never raises a level, shows the app on its
  Apps page and can stop it there. Before a message that waited goes in, it asks the app's computer
  again.
- **Notices to a web address** (`events/webhooks.rs`): https on port 443, public addresses only,
  checked on the address the connection really goes to, no redirects, no proxy, signed, and nothing
  before the address proved itself. The app hears "worked" or "didn't", never why. In memory only.
- **Limit:** a program that runs as the user can edit `outside-apps.json` while gxserver is stopped.

## Bundled skills are signed

gxserver refreshes Ghostex's bundled skills from GitHub between releases
(`server/src/agent_skills_remote.rs`), but installs a downloaded file only when it matches a
statement signed with the component signing key: the `agent-skills` release's
`ghostex-skills.json`, `{ statement, signature }`, where the statement is
`ghostex-skills-v1\n<commit>\n<issuedAtMs>\n<skill>/<path> <sha256> <size> <mode>…` (sorted).
The files are fetched at that commit and checked by SHA-256; a manifest older than the newest one
accepted is refused. `.github/workflows/publish-agent-skills.yml` signs the skills at the
dispatched commit (`tooling/release-gpui/sign-agent-skills.mjs`) and replaces the asset. Without a
manifest that verifies, nothing is downloaded and the app's bundled copy stays the source. Debug
builds may read `GHOSTEX_AGENT_SKILLS_MANIFEST_URL` and `GHOSTEX_AGENT_SKILLS_FILES_URL` (and the
test key in `GHOSTEX_COMPONENT_SIGNING_PUBLIC_KEY`) to test against a local copy.

## Not covered yet

- The macOS approver key is a Keychain key behind Touch ID, not a Secure Enclave key (user
  decision 1A of the follow-up: revisit with a `keychain-access-groups` entitlement later).
- Settings > Agent Permissions lists the security log, not the approver keys or pending requests; pending
  requests show as cards on the desktop and in the phone's Approvals screen.
- `/api/terminal` still opens for the token file, so a token-file caller can attach to any
  session's terminal and type there without the approval `/api/sendSessionText` asks for. This is
  part of the same-user limit, not a separate hole: any program running as the user can already
  type into any session without gxserver, by running `ghostex attach <session>` (it execs the
  session's stored `zmx attach` command, `ghostex_cli/attach.rs`) or by attaching to the zmx
  socket, which is the user's own file. Shutting the token file out of `/api/terminal` alone
  would break its only two clients, both of which hold just a token file today: the GPUI web
  build (`/api/webBootstrap` hands it this computer's token file) and Cloud Box attach
  (`ghostex cloud attach` sends the box's token file). Tighten it together with their own tokens:
  an approval-gated owner session for `ghostex web`, and a token the box gives home at boot that
  agents on the box can't read. The desktop (local and over SSH), the phone and `ghostex attach`
  don't use `/api/terminal`.
- The desktop keeps one ssh sign-in per connected computer ready for the next terminal there (user:
  "Keep one ready", 31 Dec 2026; the limits are in `packages/paths/src/spare_sign_in.rs`). Its
  socket is a file only the user's account can open, and whoever opens it is signed in on that
  computer without a key or a password. That is the same-user limit again: a program running as the
  user can already use the key or the ssh agent. Where every sign-in is confirmed by hand (a key
  that is touched, an agent that asks), a waiting one would get around that, so none is kept. None is
  kept either for a computer behind a jump host or a proxy program (`ProxyJump`, `ProxyCommand`):
  what the sign-in on the way asks for isn't looked at. Nor while the ssh agent has a key: one that
  was added with `ssh-add -c` looks like every other.

Retired after 11.1.2 (user: "let's please stop limiting agents from talking to other projects this
is dumb", and "please let agents manage other sessions like before"): the `reachOtherProject`
question (11.1.1 and 11.1.2: an agent's first message to, or new session in, another project) with
its remembered approvals (`approvedProjectReach` in `security.json` is read and ignored, and the
next save drops it), and the `answerOtherSessionPrompt`, `typeIntoOtherSession` and
`interruptOtherSession` questions, which nobody is asked any more.
