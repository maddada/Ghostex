# Claude cloud subworkers

A Claude cloud subworker is a Claude session on Claude's computers that works for you. It gets a fresh copy of the repository from GitHub, works on its own branch and pushes it. It shows under you in the sidebar with an orange cloud. Use them only when the user asked for it: your brief says so, a Boost says so, or the user told you.

They use the same Claude plan limits as local work. They save this computer, not usage.

## Which parts qualify

A part goes to the cloud only when all of these are true:

1. Everything it needs is on GitHub, on the default branch, or on a branch you may push. Work that was never pushed stays here.
2. It is worth the handover: more than about 15 minutes of work. Do a small fix yourself.
3. No other part edits the same files at the same time.
4. It needs none of these: passwords or keys, the running app, screenshots, a phone, Windows or a Mac, files outside the repository, anything the user said stays on this computer, or a security problem that isn't public yet.

Good parts: code with its tests, docs, translations, clean-ups, fixing review comments. If no part qualifies, do the task yourself and say so in one line.

## Start one

```
ghostex agents create claude-cloud --title "<3 to 6 words>" --body-file <file>
```

- `--model <sonnet|opus|...>` picks its model; leave it out for the account's default.
- Write the task so it stands alone: the goal, the files, what done looks like, which checks to run. It can't see this chat, this computer or your brief. At most about 11,000 characters.
- At most three at once. Start them together when their parts don't touch.
- Ghostex adds the rules about its branch and its report by itself.

Then do your own parts. When only the cloud is left, end your turn with one line that says you wait for it. Don't poll, sleep or schedule a check: resting is free, and Ghostex wakes you when a subworker finishes, asks, fails, or its pull request was reviewed.

## When it finishes

1. Read what changed on its branch (`git fetch`, `git diff`) against what you asked for. Never trust the report alone.
2. Something is missing: `ghostex agents send <ref> "<what>"`. The same subworker goes on, on the same branch.
3. Good: open a regular pull request, not a draft, from this computer: `gh pr create --head <its branch> --title "<title>" --body-file <file>`. One for each subworker. Say in it what was not tested.
4. End your turn. Ghostex wakes you when the checks and the code reviewer are in.
5. Drop review comments that are wrong. Send the rest in one message to the same subworker. After three rounds, finish the rest yourself.
6. When the review is clean, do what the cloud couldn't: build it, use it, take the pictures. The slow build runs once, here.
7. Report once for the whole task, with every pull request. Never merge without the user's yes.

## When something goes wrong

- It asks something: answer it yourself when you can. Ask the user only when you can't.
- It could not start, or stopped: ask the user with `ghostex needs-you add "<title>" --answer "Try again" --answer "Run it here" --recommended "Run it here"`. Don't choose for them.
- "can't read … on GitHub": Ghostex has given the user a card for connecting it, so don't ask them yourself. "Q<n>: Done" reaches you when it works; send the subworker its task again then. On "Not now", do the part here. Never accept an offer to upload the repository instead.
- `ghostex claude-cloud status <ref>` shows its page, branch and state.
