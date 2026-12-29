# Connecting your apps

Connectors let your agents read and act in the apps you use (Slack, Gmail,
GitHub, Linear and more). Ghostex is the hub: a service connected in Settings ›
Connectors reaches every agent in that workspace (Claude and Codex chats and
terminals, and Antigravity, Grok Build and OpenCode in Native chats). Each
workspace has its own connections, so work apps stay in Work, and in Ghostex Flow
(beta) a Space can leave some of them out: right-click its button, **Accounts and
connectors**. Connectors is
in beta: it is on when Settings › Extensions › Beta › Connectors
is on (`ghostex settings set connectorsHidden false`; ask the user first).

An agent can set a connection up for you, but the sign-in itself is always
yours: it happens on the service's own page in your browser. No agent ever
asks for your password or types it.

## Where to start

Settings › Connectors opens on what your agents can use. **Needs attention**
lists anything broken. **Shared with all agents** lists the apps Ghostex shares;
open one to see which agents can use it and how it's shared. **Built into your
agents** lists each agent that brings connectors of its own (a Claude login's
claude.ai connectors, the servers in an agent's own settings); they keep working
next to the shared ones. **Connect app** recommends a connection for each app.
Gmail is an app, while Composio is the service that connects it to Ghostex. The
Composio account, Executor and the gh and gws sign-ins are under **Sign-ins**, at
the bottom of the page.

## The ways to connect

- **The service's own server** (Linear, Notion, Atlassian, Sentry, Supabase,
  Stripe): one browser sign-in on this computer, every agent in the workspace
  gets it. The sign-in stays sealed on this computer and calls go straight to
  the service. The best way when the service offers it.
- **Composio** (cloud): sign the workspace in to Composio once, then connect
  each app. It covers hundreds of apps, including ones with no server of their
  own (Gmail, Google Calendar, Google Drive, Figma, Vercel, Discord). Composio
  holds those app sign-ins in its cloud.
- **GitHub CLI and Google Workspace CLI** (`gh`, `gws`): a workspace's own
  sign-in that every agent's terminal uses.
- **Executor** (optional): the Executor CLI on this computer, signed in to
  executor.sh (cloud) or run as a Local Executor on this computer with no
  sign-in. Good when you already keep your tools in Executor; you add apps in
  Executor itself.
- **Each agent's own connectors**: a Claude login's claude.ai connectors, or
  the MCP servers in an agent's own settings. They reach only that agent (or
  that Claude login), so you set them up once per agent.

The Connectors Hub is the right pick when you use more than one agent or more
than one Claude login: one setup for all of them. Each agent's own connector
is fine when you only ever use that one agent, or when only that agent's way
is allowed (see Slack).

## Which way for each service

| Service | Best way | Notes |
|---|---|---|
| Linear, Notion, Sentry, Supabase, Stripe | Its own server | Notion's admin may limit which apps connect |
| Jira and Confluence | Atlassian's own server | Your Atlassian admin may have to allow it |
| GitHub | GitHub CLI sign-in | Enter the code GitHub shows; Composio's GitHub also works |
| Gmail, Google Calendar, Google Drive | Composio | See Google below |
| Slack | On your Claude accounts, or Composio | See Slack below |
| Figma, Vercel | Composio | They only let approved apps use their own server |
| Anything else | Composio, if it has the app | Or the service's own server, added by you by its address |

## Slack

Three ways:

- **On your Claude accounts** (Settings › Connectors › Connect app › Slack): sign
  each Claude account in to the workspace's Slack, once per computer. Claude talks
  to Slack directly, so it also works for an account on a one-year token. It uses
  Claude's app in Slack: if your company's Slack already allows that app, your
  admin usually has nothing to approve. Each workspace has its own Slack, so chats
  in Work never see your personal one, even on the same Claude account. New chats
  get it; restart open ones. Claude's own approvals decide when it posts, not the
  Ask / Allow / Never rules here.
- **Composio, once for every agent**: your Slack admin must approve Composio's
  Slack app (or you are the admin). Pick it for Codex, Antigravity and the rest.
- **An agent's own Slack connector** (claude.ai › Customize › Connectors › Slack;
  Codex and Antigravity: their own connector settings). It keeps working beside
  the others. claude.ai's connectors need a normal Claude sign-in, not a token.

Signing a Claude account in or out of Slack is yours, in Settings. When you sign in
from another computer's browser, the page after Allow doesn't load: copy its
address into the field under the account and press Finish.

## Google: Gmail, Calendar and Drive

Google has no server of its own for agents, so connect each app through
Composio (one connection each: gmail, googlecalendar, googledrive). A Google
Workspace admin can block outside apps; then ask them to allow Composio, or
use a Claude login's own Google connectors on claude.ai. For agents that work
in the terminal, the workspace's `gws` sign-in also reaches Google; it needs a
Google Cloud OAuth client of your own (`ghostex connectors gws client`).

## When a Claude login already has it

A Claude login keeps its own claude.ai connectors, and the hub's copy loads next
to them: a chat on that login gets both, so one keeps working if the other
breaks. The same goes for a server in any agent's own settings. To add a service
to your other Claude logins, open the app in Settings › Connectors and choose Add
on claude.ai.

## When connectors take a lot of memory

Many connectors are programs on this computer, and every chat starts its own copy
(Resources lists them with the memory they take). **Settings > Connectors > Start
connectors only when used** (`connectorsStartWhenUsed`, on by default) starts each
one the first time an agent uses it and stops it after 10 minutes without use. The
agents still see all their tools from the start. It is for Claude and Codex chats on
this computer, from the next time each chat starts. Set a connector to **With every
chat** there when it has to be ready before it is used, or keeps something open that
nobody uses for a while, such as a browser window. The first chat in a folder starts
each connector once to learn its tools. GBot chats start them as before, and so do a
project's connectors that are not approved or whose folder is not trusted yet, a
connector an installed Claude plugin has too, an agent whose command chooses its own
settings or connectors, and an agent whose connectors an administrator manages.

## Several computers

With more than one computer, one of them holds every connector sign-in (the
main computer for connectors, under Sign-ins › Main computer); the others send
their agents' calls there. Sign in once, on any computer.

## What agents do, and what stays yours

Agents may add a service Ghostex knows, connect a Composio app, start a sign-in
(Composio, a service's server, gh, gws, executor.sh), sign a connection in
again, pick the main computer and check what works. Each sign-in they start
shows above their chat as a to-do with the link; you sign in on the service's
own page. When an agent needs a connection whose sign-in has ended, that to-do has a
**Sign in** button, on the computer and on the phone: it opens the service's own
page in the browser of the computer the chat runs on, and the chat goes on by
itself once you signed in.

These stay yours, in Settings › Connectors (an agent opens it for you with
`ghostex connectors open <section>` and says what to click):

- Adding a server by its address (Connect app › Custom MCP server).
- The Ask / Allow / Never rules for what agents may change, and the list of allowed
  apps and tools (Approvals and sign-ins › Allowed apps and tools).
- Removing a connection, disconnecting an app or signing out.
- Adding a service to a Claude login (open the app), and claude.ai's own pages.
- A self-hosted Executor, This computer and installing Executor directly.

## When a tool asks

A call that only reads never asks. Any other call shows a card in the chat:

- **Allow**: this once.
- **Always allow**: this one tool, in this workspace.
- **Always allow everything in this app**: every tool of the app, in this
  workspace. Tools that delete, share, send, post or cost money still ask,
  unless you allow them one by one. A card for such a tool has no app button.
- **Deny**: don't run it.

See, change and take back what you allowed, app by app, in Settings ›
Connectors › Approvals and sign-ins › Allowed apps and tools, or on the app's
own page there. **Ask for all again** clears an app.

## Long answers

When a connector returns more than 30,000 characters, Ghostex saves the full
answer (up to 10 MiB per answer) to a private file for that chat and gives the
agent the first 10,000 characters, the full length and the path to read the
rest. Only that chat's agent may read its saved answers without asking; saved
files are removed when the chat is deleted or after 7 days.

### Local or hosted Executor from chat

Use a chat running on the intended computer, even when viewing that chat on a
Mac or phone. Run `ghostex connectors main` there first. Check the name,
`serverId` and `thisComputer: true`. A different hub is refused. Never change the
hub or sign out just to set this up.

- For local apps, use `ghostex connectors executor setup --server-id <id> --local`.
  The owner sees the name and ID on a one-time request. Approval selects that
  computer's local Executor for every Ghostex workspace. It can start its
  background service and fetch dependencies. It keeps any hosted sign-in.
  No executor.sh login or hosted approval mode is needed.
- If Executor 2 is missing, ask separately with
  `ghostex connectors executor setup --server-id <id>` for installation only,
  then repeat the local request. Never bypass a refusal.
- Only if the user wants hosted executor.sh, use `--hosted`. Match the code
  above chat and choose Model on executor.sh. If Local is pinned, only the
  owner can stop local use. Never replace a failed local request with login.

Keep the command running. Approve in the Ghostex app on an owner computer or a
paired phone, using the device lock. Deny declines.
Requests expire after ten minutes. To withdraw, use
`ghostex connectors executor setup --server-id <id> --cancel <request-id>`.

Check `ghostex connectors executor status` for `local`, `usable` and `appsError`.
Local apps and their provider accounts are separate from hosted ones. The
dashboard at `127.0.0.1:4312` belongs to the hub. Opening that address on a
different computer reaches the wrong machine. Do not expose or forward it.

Send the user to Settings › Connectors instead of setting things up when they
want to see everything at once, when a step above is theirs, or when a
command answers that only the user can change it.

## Commands for agents

```bash
ghostex connectors how <service>       # where it stands and the best way here
ghostex connectors setup <service>     # do it; --wait waits for the sign-in
ghostex connectors check [<service>]   # what works, and the fix for what doesn't
ghostex connectors open [map|services|composio|executor|cli|rules]
ghostex connectors map                 # which agent reaches what, and how
```

`setup` connects in the agent's own workspace (`--workspace <name>` picks
another), takes `--via server|composio|gh` to choose a way, and for Slack puts
the two ways above the chat for the user to pick. When the user is done
signing in, run `check`.
