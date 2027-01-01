# The mesh: connect a computer to any of yours and it reaches all the others

"Mesh" and "hub" are words for the code only. On every screen it is "your computers" and "your main computer" (user decision 2026-12-25).

Read this before changing `packages/pair-route/src/mesh.rs`, `server/src/connected_computers/mesh/` or the "Your computers" list on the Devices page (`apps/desktop/src/app/native_sidebar/device_checks/mesh*.rs`). It builds on the approved pairs of PR #1949: same listener, same TLS 1.3 link, same allowlist of agent calls.

## What it is

A set of small signed records, one per click: start a mesh, add a computer, remove one, turn a switch on or off, choose the hub. Records have no order. Every copy keeps every addition and removal and works out the same answer from them: who is in, whose Agent access is on, which one is the hub.

A computer's place in the mesh (`MemberId`) is a hash of everything about it: server id, name, Tailscale address, the link certificate it made for this approval, and the public key of its own Ghostex app. So no record can change another computer's key or certificate, and a computer that is let in again gets a new place. Every two computers have a link of their own, which both work out from the records (`Mesh::link`). Nothing is approved or sent per pair.

## Who decides

- **A record counts** when the app key of a computer in the mesh signed it. gxserver holds no such key, so a program that takes over one gxserver can't add a computer.
- **The app trusts gxserver with nothing** (`device_checks/mesh.rs`, `owner_security/mesh_sign.rs`). It opens and checks the records itself, draws only those, writes the record for the user's click and signs it. gxserver adds how each computer is doing (online, direct or through the hub). The app keeps with its keys which mesh is the user's, so one it didn't start is not changed until the user has looked at its computers and chosen **Yes, all mine** (or clicked Connect on the card below, which lists them), and which computers they added while those were away.
- **Joining** also needs the owner session on the computer that joins, and the nonce of that approval.

## How a computer comes in

The user's decision (2026-12-25): "i pick main machine. and all my machines being connected to that main machine can connect and access each other please". It replaces "Nothing joins until it is clicked" of 2026-12-22.

- **What the user connects comes in by itself** (`device_checks/mesh_join.rs`): a code they pasted, SSH details they typed, two computers they linked in Devices, or a computer that connects back after they pressed Approve for it in this app (its pairing key, once, within ten minutes). A computer gxserver only lists never comes in on gxserver's word.
- **One card for the rest** (`device_checks/main_card.rs`, `window/main_computer_modal.rs`): "Pick your main computer" opens by itself once for each computer that is connected here and not in, and its one click brings all ticked ones in and records the main one. Every row is ticked, except a computer that asked to connect by itself and that the user never connected in this app (`mesh_saved.rs`). The card waits while somebody types or views the screen from another device, "Not now" has the focus, and only a click or Ctrl/Cmd+Enter connects.
- **A computer that has others of its own comes over with a click that said so**: its row on the card, or the dialog in Devices, which names whom it leaves behind. Its app signs nothing: this app takes it out of the old group with the owner session it has there (`forget`), then lets it in like a new one. When only one side has others, that side stays and the other one moves by itself (`way`), so two apps never pull at each other.
- **A switch the user turned off stays off.** What the computer that comes over had taken out or switched off is switched off here too (`keep_shut`), and a computer that any connected one took out is not brought in (`mesh_saved.rs`, `Others`).
- **A join that breaks off stays wanted** (`Wanted` beside the app's keys) and is tried again each time that computer connects, without a click. After four tries it waits for one, and it ends after 30 days, on Not now, and when the saved connection is removed.
- One that was removed or switched off before comes back with Agent access off.

## A change asked for on a phone

The user's decision (2026-12-25): "The phone asks, a computer approves". `/api/meshChangeRequests` (`mesh/requests.rs`) lets a paired phone read who is in the mesh and ask for one change: Agent access on or off, remove a computer, or add one this computer is already connected to. The ask is an ordinary approval request of the kind `meshChange` and changes nothing. On Approve, the desktop app does what a click in Devices does (`device_checks/mesh_asked.rs`): the same checks against its own copy, the same presence prompt, a record it signs itself, handed to `/api/computerMesh` with the ask's id. It can also ask to turn Fall back to Easy Connect. gxserver takes that only when it does exactly what the card says.

- Only an app with an owner session answers it. A phone neither sees nor answers one, its own or another phone's; the token file can only decline.
- An ask names the mesh's version and ends when the mesh changes, the phone cancels or isn't paired any more, or ten minutes pass. It is used once.
- One waits per phone, with five asks in ten minutes.
- It isn't on the list of calls that cross a link, so another computer can't ask.
- Taking the asked computer itself out, or turning one back on that turned itself off, stays with that computer's app.

## Taking a computer out

- Additions and removals are never dropped, and a removal counts for good, from anyone who was ever let in, whatever happens to its signer later. Don't "tidy" either: dropping what a removed computer's additions had signed brought other removed computers back (second review, 2026-12-22).
- What the removed computer added goes with it, except the computers the removal names. An on it signed stops counting; an off stays. The app names the ones the user could see, and the question before the click says which computers stay. Anything it added unseen goes with it.
- The switches it had turned on stay as the user saw them: the remover signs them again. A computer that leaves by itself can't do that, since its own signature stops counting, so those switches go off.
- The removed computer gets the signed removals, nothing else, and drops its key. One that never knew the remover can't check that signature: it then shows the others as offline until it is added again or leaves.
- Its older approved links are taken away too (`pairs::forget_pairs`), and its agents stay refused on every link until the owner of a computer allows them again there. Adding it to the mesh again, on any computer in it, is also the owner's word: once its Agent access is switched on, that lifts the refusal on every computer.
- **Only a click made knowing of the removal lifts it.** Records have no order, so an addition that arrives late, from a computer that hadn't heard of the removal, looks like one made to take it back. So a computer that was removed is off in its new place until an on that stands for every removal of it so far (`Mesh::removals_before`); `Mesh::add` with access on signs that on as well. The late addition puts it back in the list, switched off. Two removals by different computers need an on that knew both. The one case that needs no such on is when whoever added it signed all of its removals.
- A computer that leaves, or is removed, keeps the records without its key (`Saved::left`). When a computer that is behind lets it in again, it still knows who was removed and what was off.
- Joining a **different** mesh is a decision of its own: the switches there speak for the computers in it, whatever happened in the earlier mesh.

## Agent access

One switch per computer. Agents pass between two computers only while both are on, and every older veto still counts: the saved entry, server links, an approved pair that is off, a damaged settings or mesh file. Off covers older links to that computer too, in both directions, and stays when one of the two leaves the mesh. A switch nobody touched leaves older links as they were.

A saved computer that is switched off speaks for its own computer only (the user's decision, 2026-12-29). When no server id is recorded for it, `connected_computers/saved_computers.rs` compares what is saved, without connecting: address (also through the SSH config), name, and the Easy Connect key when a server link or another entry here has it. The doors below have keys of their own, so they never match an entry. No match, no veto; a damaged entry is still a veto for all. Mesh and older pairs ask with the same names and addresses (`mesh::known`). Settings › Devices names the entry that blocks (`blockedBy`).

- An off counts until an on that names it by its id, so an on signed without knowing about it can't undo it. The id hangs on a random number, so nobody can name an off before it was made.
- A computer that turned itself off can only be turned on there.
- An app outside Ghostex that the user lets use another computer comes over `/api/outsideAppCall` (`server/src/outside_apps/elsewhere.rs` and `visits.rs`). Only gxserver itself sends that call (`connected_computers/own_call.rs`); the relay refuses it for agents. Agent access off ends it like everything else.
- `NEW_MEMBER_ACCESS_ON` in `mesh.rs` is what a new computer starts with (on; the dialog that connects it from the list shows the switch). Connecting a computer shows no switch, so one that was removed or shut off before comes back with it off.

The calls that may cross an approved or mesh link are a short list (`pairs::allowed`): listing (`readPresentationSnapshot` is what `ghostex sessions --computer` reads), reading, messaging and starting chats. Terminals, stopping a chat and answering its prompts are not on it, and the relay answers those with `notOverMesh`. Adding one is a security change. The session list goes out without the user's notes on chats and without a token in a git address (`link_reply.rs`).

A call goes over one link, once. The hub is only tried when the direct connection never opened; a call that may have arrived is never sent again.

## How it spreads

Each computer asks every other one each minute, and at once after a change (`mesh/sync.rs`). They compare versions first and send the records only when they differ. This runs while Agent access is off, so removals and off switches always get through. When two can't connect directly, the hub passes the encrypted bytes on; it can't read them.

## When Tailscale is off or missing

The user's decision (2026-12-26): Easy Connect takes over by itself, with a switch, **Fall back to Easy Connect**, on by default (`packages/pair-route/src/easy.rs`, `mesh/easy.rs`, `mesh/door.rs`, `server/src/tailcat/group.rs`).

- **One switch for all of them.** A click signs a rule with the app's key. Each computer's last off and last on are kept. An off counts from anyone who was ever let in, and holds until an on names it; an on names the offs its app knew and counts only while the computer that signed it is in. So an off made on a computer that was away wins over an on that didn't know of it, whatever the clocks say. No off means on. A computer keeps asking the ones that didn't confirm the offs, also through their doors, and does nothing else there. The remover signs the on again when the computer that signed it is taken out; one that leaves by itself takes its on along.
- **Each computer has a door**: a tailcat helper of its own, apart from the user's Easy Connect for phones, with its own keys and an allow-list of the other computers' keys. Behind it is a loopback listener that answers mesh links and nothing else, so the same TLS link with the same certificates runs inside. A computer signs its door's address and keys with the certificate of its place, and any computer may pass that on.
- **Rules and doors are not records.** Copies from before this refuse a saved file with a kind they don't know. They travel in a part of the check-in those copies skip, and are saved in `pairing/computer-doors.json`. When that file can't be read the switch is off here until an app says otherwise. While it can't be written, a click says so and the others don't take it as confirmed.
- **Tailscale first.** A call tries Tailscale, half a second later the door beside it, then the main computer the same two ways. Only the connecting is tried twice, never the call. While a door answered in the last minute calls use it first; the round every minute always tries Tailscale first, and alone, so it goes back there. A door that doesn't answer is left alone for a while, longer each time.
- **A computer without Tailscale** has an address in its records that Tailscale never gives out (`stand_in_address`). When it gets Tailscale later, its door says where.
- The app waits for both doors before it brings such a computer in, and says "still being set up" while a helper is downloaded or, on a Mac, built. A computer that had the switch off where it was, also in a group it isn't in any more, comes in with it on only when the user turned it on for that; otherwise the card asks, with the switch off. While the switch is off no helper is set up.
- **In Connect a computer** an off is kept at the click (`MeshNote::easy`), signed when a computer is connected or the window closes, and never runs out. An on counts only with a computer that is connected from there.

## Phones that use all of them

The user's decision (2026-12-26): "i want my phone to access all the machines without needing to pair with each machine. just pairing with one of those in the mesh should be enough", and "Yes, one approval for all" (`packages/pair-route/src/phones.rs`, `mesh/phones.rs`, `mesh/phone_rows.rs`, `mesh/phone_page.rs`, `server/src/remote_access/mesh_phones.rs`, the app's `device_checks/mesh_phones.rs`, the phone's `src/machines/groupComputers.ts`).

- **The phone's card** is signed with its device key: its name, the SSH key it uses on computers it didn't pair with itself, its Easy Connect key and the key it approves with. It shows the card to a computer it is paired with (`/api/computerPhones`).
- **Letting it in** is signed by an owner's app for that very card, never by a gxserver. It travels with the check-ins in a part older copies skip, beside the doors, and is saved in `pairing/computer-phones.json`.
- **One approval.** The card of a new pairing also names the other computers. Right after its Approve the phone asks to use them (`meshChange`, kind `phone`), and the app signs that without a second card for that key and those computers only. In every other case (a phone paired earlier, one approved somewhere else, computers that came in meanwhile) the ask gets a card with a PIN.
- **That PIN** comes from the phone's card, a random value of the phone and one of the app, because the ask passes through a computer that has the card and could make another one to match. The phone sends a hash of its card and value with the ask, the app answers with its own value (`phoneCheck` on `/api/computerMesh`), and only then the phone says its value (`reveal` on `/api/meshChangeRequests`). The app checks the hash, works the PIN out itself and signs that very card (`device_checks/phone_check.rs`, the phone's `src/machines/phoneAsk.ts`; the reason is at `phone_ask_commit_input` in `packages/gx-protocol/src/pairing.rs`). The first app that answers shows the card, and an app in front answers first. The phone names that computer. An ask goes through this once and the app shows one such card at a time; Approve on an Inbox row brings the card up instead of answering, for every change of the mesh.
- **Each computer follows the list** by itself: it makes a pairing with an id that starts with `mesh-`, what an approved pairing writes, and says how the phone gets there (Tailscale address, SSH port, its Easy Connect for phones when that is on). The phone gets its token there with its device key. A computer that joins later does the same.
- **Out is out on all.** Remove on any computer ends it on all of them, also a pairing it had with one of them alone, whatever was off, taken out or connected again, until a person approves the phone anew. Each Remove makes a mark for the phone's device key. Marks are kept apart from the approvals and from who signed them, never expire, and travel with every check-in and with the last words to a computer that is taken out, which follows them before it forgets the others. A computer that is out also asks each of the others for them, for a day, because an older one tells it only that it is out. An approval names the marks its app knew and counts only while there is no other. Marks decide, never times.
- **Still open on.** Each computer signs which marks it has followed, which phones it still has a pairing for and whose SSH key is left. After Remove the app waits up to 5 seconds and names the rest: offline, update Ghostex, or Delete the key there (`mesh/phone_removal.rs`).
- Taking a computer out also takes out the phones it let in, except where they were paired by themselves; the dialog names them.
- A computer that never was in a group makes no marks. One that was keeps them while it is alone, and pairing the phone there again ends the mark.
- A computer whose Agent access is off, or that is out, takes no phone this way. What it paired with itself stays.
- **Windows** may keep the keys behind an administrator prompt. Then the phone waits for one click on that computer, and so does the key of a phone that is out: it can still sign in over SSH until then. A card there and a notification say so. The keys that are left are in `pairing/phone-key-lines.json`, a file of its own.
- Easy Connect for phones stays opt-in on each computer, and the way a phone goes stays the person's choice on the phone. Computers still get no login on each other.

## Offline

- Computers that connect directly carry on while the hub, or any other computer, is off.
- After a start, after more than 15 seconds of sleep and after joining, a computer asks the others for the newest records before it lets agents through (`State::checked_lately`; a missed beat in `mesh/sync.rs` is how it notices sleep). Agents coming in over older links from computers whose Agent access is on wait for that too. Held messages and coordinator calls going out over a saved connection don't. One that reaches nobody goes by its own copy once it has asked.
- A computer that is away when another is removed cuts it off when it next hears from any computer that knows. Until then it still trusts the removed one. The removed computer's row names who hasn't heard.
- When the hub is off, the list offers "Use this one". It never moves by itself.

## What one bad computer can do

A computer in the mesh can add others, remove others (everything fails shut) and turn access on for one that didn't turn itself off. Adding a computer again with access on also lifts what was off on its older links. It can't change another computer's key, keep itself from being removed, take a removal back, or keep anything it added unseen once it is out. With more than 32 computers no agent passes until some are removed, and two computers that claim to be the same one are both refused.

It can fill the history (`MAX_ADDS`, `MAX_REMOVALS`). The mesh is then `full`: every computer is off on every copy, on older links too, and the user starts again on each. That is as much harm as removing everyone, which it could do anyway. Normal use never gets there: after 128 additions Ghostex adds no more computers to that mesh, and what is in it keeps working.

A record has to be written exactly as `Record::body` writes it and holds a limited number of ids, so everything a copy can hold fits in one message and a removal always gets through (`everything_a_copy_can_hold_fits_in_one_message`). That also means a kind of record can never gain a field: older copies would refuse it and never hear of a removal. New data needs a new kind of record, and removals stay as they are.

When it had many made-up computers turn a real one off, those offs stay after it is removed: that computer is then removed and added again to turn it on.

## Checking it

- `cargo test --lib` in `packages/pair-route` (the rules, with an attack for each one above), `cargo test --lib mesh` in `server/`, `cargo test --bin ghostex-gpui device_checks::mesh` in `apps/desktop/`.
- `python3 server/tests/private_mesh.py <lib test executable>` runs four private gxservers over real links on this computer's Tailscale address: joining, the hub, sleep, removal, rejoining.

## Limits to keep in mind

- On Windows and Linux a program of the same user can read the app's key (GitHub #495). A gxserver that is taken over on a computer while it is being added can give its own key as that computer's; removing the computer takes away its place and the ons that key signed. Computers it added that the user could see stay unless they are removed too, and its removals and offs still count, so look through the list after such a removal.
- "Start again" on a damaged mesh file, or deleting the file, also forgets the blocks it held.
- Going back to a Ghostex without the mesh drops its vetoes on older links.
- A computer that was removed keeps the names and Tailscale addresses it knew (`Saved::left`), with no key that opens anything.
- A late addition from a computer that was behind puts a removed computer back in the list, switched off, and it is a member again: whoever holds its app can sign changes from it, also an on for itself. That takes a real add of it on the computer that was behind. Removing it again ends it. Records have no order, so the copies can't tell its place from a wanted one without shutting out computers it rightly added.
- A computer whose switch nobody touched turns off when it is added again after somebody else removed an earlier place of it, or when another entry of it is removed. Its older links then stay shut until it is turned on.
- A changed Tailscale address needs the computer to be added again to be reached over Tailscale. Until then its door is used, while the switch is on.
- Every computer in the group keeps one more helper connected to the relay while the switch is on. A second one, on Tailscale's public relays, runs only while the picked relay doesn't answer one of the computers, and five minutes longer.
