# Asking the user for a secret

Ghostex shows the user a private card at the top of the Pings in the chat's
Inbox; what they type goes to an owner-only file that your commands can read. In
a coordinator worker thread, the card also shows in the coordinator's Pings, so
the user can answer it there without switching threads. The value never appears in
the chat, the transcript or your context, as long as you never print it.

## Ask

```bash
ghostex secret request \
  --label "Cloudflare API token" \
  --reason "wrangler needs it to deploy the worker. Create one at dash.cloudflare.com > My Profile > API Tokens with the Edit Workers template." \
  --placeholder "Paste the token"
```

- `--label`: what you need, the card's title.
- `--reason`: one or two sentences on what it is for and where the user gets
  it. Links are fine.
- `--timeout-minutes N`: how long to wait (default 10, at most 60).

The command waits for the answer and prints JSON:

- `{"status":"saved","file":"<path>","keep":"…","next":"…"}`: the value is in
  that file (owner-only). The user picks how long it is kept on the card: no
  expiry (the default), 1 hour, 1 day, 3 days, 1 week or 1 month.
  `keep` and `next` say which.
- `{"status":"replied","reply":"…","id":"…"}` with exit code 1: the user wrote
  back instead ("where do I find this?", "use the old one"). Nothing is saved or
  declined and the card is still open. Act on the reply. If you still need the
  secret, run the same request again with the same `--label` to go on waiting on
  that card, and answer their question in `--reason`: the card then shows the new
  text. If you no longer need it, run `ghostex secret withdraw <id>`.
- `{"status":"declined"|"timedOut"|"cancelled",…}` with exit code 1: the user
  chose not to, did not answer in time, or the request ended. After
  `declined`, do not ask again unless the user says so.

Ask once per secret and reuse the file for the rest of the task. Run the
request in the foreground, or keep the background job running until it
answers; never stop it to run it again. If you do run it again with the same
`--label`, Ghostex waits on the card that is already open instead of showing a
second one, and within an hour of a saved answer (yours, or your
coordinator's in the same project) it returns that file with `"reused":true`
and shows no card. If the saved secret turns out wrong, ask again with
`--ask-again`.

In a coordinator's thread, the coordinator asks once and hands the thread the
file path in its brief; the thread asks only when it was given no file.

## Use the file, never the value

Read the file only inside the command that needs it:

```bash
CLOUDFLARE_API_TOKEN="$(cat '<file>')" wrangler deploy
gh auth login --with-token < '<file>'
PGPASSWORD="$(cat '<file>')" psql -h db.example.com -U app
```

Never `cat`, `echo`, `printf` or log the value on its own, never put it in a
command's arguments where it would be printed, never write it into the
project, a commit, a config file you did not mean to create, or the chat, and
never repeat it in your reply. If a tool prints its credentials back, pipe its
output through something that drops them.

## What a saved secret is for

Ghostex keeps your `--label` and `--reason` with the file for as long as it
exists, so write them for someone who finds the file in a month: name the
service, and say what the user wants it used for, in their words.

- `ghostex secret about '<file>'`: what the secret in a file you were given is
  for, when it was saved and in which chat.
- `ghostex secret list`: all saved secrets. Yours and your coordinator's in
  this project come with their file; for another one, ask with
  `ghostex secret request`.
- `ghostex secret describe '<file>' --label "…" --reason "…"`: names an older
  file that has no name. One saved by a much older Ghostex can't be named and is
  deleted soon: ask for it again with `ghostex secret request`.

None of them shows a value.

## A sudo password

1. Settle the full command first: add its own `-y` (or similar) if it would
   ask to confirm, and give it any input it would read from stdin as a file
   argument, because the password replaces stdin.
2. Run `sudo -n <command>`. If it works, no password is needed: you are done.
3. If it fails for lack of a password, ask with
   `ghostex secret request --label "sudo password" --reason "To run <command> on this computer."`
4. Run exactly that command as `sudo -k -S -p '' <command> < '<file>'`.

Do not tell the user to run it themselves or to set up passwordless sudo
instead of asking. The command runs as root and could read the file anyway;
the recipe keeps the password out of the command line and the chat.

## When `ghostex secret` is unknown

Ghostex before this feature has no `ghostex secret` verb. Then tell the user
the task needs a secret and ask them to update Ghostex, or to put the value in
a file themselves and give you only its path. Never ask for the value in chat.

## 1Password

The user may answer with a 1Password reference (`op://vault/item/field`) when
a 1Password account is set up in Settings > Secrets; Ghostex reads it for them
and you get the same file. `ghostex guide` explains the Settings page.
