# Changelog

## Unreleased

- **Coordinators and their workers have a compaction size of their own.** Pick it in **Settings > Agents > Claude Code**, right below Compact chats above: 100K to 500K, or Never. It starts at 300K, up from 250K, and counts while they work and while they sit idle. A size you saved in **Compact chats above** no longer counts for Claude coordinators and their workers, only for your other chats.
- **One list for every computer.** The older way with a tab for each computer (**Settings > Sidebar > Computers**, "A tab each") is gone, on the computer and on the phone. If you used it, you now see every computer's projects and Spaces in one list. Click a computer's icon on a project to hide or show its chats there.
- **Windows: what you write in Notepad after Ctrl+G reaches the agent.** The agent took its text back as soon as Notepad opened, so your changes were lost. It now waits until you close Notepad or its tab, and asks you first when your text there isn't saved.
- **Windows: Ctrl+G brings Notepad to the front** when a terminal uses this computer's own editor. It opened behind Ghostex before.
- **Windows: Ctrl+G in a WSL terminal no longer downloads Ghostex's prompt editor,** which can't open there.
- **On Windows, an update leaves your running terminals and agents alone,** as on a Mac and on Linux. This starts with the update after this one: the update that brings it still ends them, and Ghostex says first how many. A portable copy, or a Ghostex installed on another drive than your user folder, still ends them too.
- **See every limit reset you have.** In **Settings > Accounts**, an account's "2 resets left" opens to one line for each: what it clears, when it expires, and its own **Use…**. Under them stands when one was last used and by whom, when that was in Ghostex.
- **An account's sign-ins are one line.** It says until when nothing needs you; when a sign-in ended or is about to, the same line says so and has the button. **Manage** shows each computer with its end date, and **Sign in there** starts a sign-in on another computer. The account's number and Remove moved there too.
- **A tidier Thread models list.** In **Settings > Agents > Coordinators**, each kind of work has a full-width list with **Add model** beside the heading. Hover over a model to reorder or remove it. Models with no room appear in grey, with the reset time when available.
- **Your own kinds of work.** In **Settings > Agents > Coordinators**, choose **Add kind of work**, give it a name and describe when to use it. Pick the models your coordinators should use for that work ([#3686](https://github.com/maddada/Ghostex/issues/3686)).
- **Review by another provider.** For a kind such as Review, turn on **Another provider than the work** to prefer a different provider from the one that did the work.
- **Choose which model starts.** Each kind defaults to **First with room**. Choose **Most left to use** to start with the model that would lose the most unused capacity at its next reset.
- **One Control panel for each coordinator.** Goal, instructions, models, memory and playbook are in one window now, with four pages: **Overview**, **Models**, **Memory** and **Playbook**. Open it with the crown in the coordinator's chat, or right-click the coordinator > **Coordinator** > **Control Panel…**. It takes the place of Goal & Instructions, Memory, View Playbook and Playbook Overrides in that menu. On the computer and the phone.
- **A change in the Control panel counts at once, with Undo.** **Latest changes** shows what you and the coordinator changed, and **Undo** takes back each one, also a model, a rule or a text.
- **See what one coordinator does differently.** What differs from Settings says **Changed here** and what Settings says. **Use Settings** goes back to it, for one row or for everything. You can also add or leave out a kind of work for just this coordinator. Existing cases become kinds of work here.
- **Find a chat by its short ID.** Turn on **Show short session IDs** in **Settings > Sidebar > Power User Flags** to see codes like `G4k2p` on chat rows and search for the full code. On the phone, turn it on separately in **Settings > Sessions > Power User Flags**.
- **Everything about a Space is in one window.** Right-click a Space > **Edit Space**: beside its name, icon and color are now **Accounts**, **Connectors** and **Browser**. Its chats can use all of them until you turn on **Only some Claude accounts**, **Only some Codex accounts** or **Only some connectors** and pick. Home has the same pages under right-click > **Accounts and connectors**.

## 15.2.0 - 2027-01-01

**Ghostex 15.2.0 is out.** See at a glance which chats are open in Flow, bring back a browser tab you closed, queue a message you just sent, and let coordinators and their workers use fewer tokens.

### 🌊 Ghostex Flow and the browser

- **See which chats are open in Ghostex Flow.** A small faded dot stands at the left of every chat in the sidebar that is open as a pane, except the one you're in. Point at a chat to see which pane is its.
- **The sidebar goes along with you in Flow.** Go to another chat or project by a swipe, a scroll, a key or a click, and the list glides to it at the same pace when it is out of sight.
- **Reopen a closed browser tab.** Right-click a browser tab for **Reopen tab** and **Duplicate Tab**, in Flow and in Classic. Ghostex remembers a project's closed tabs until you quit.
- **Flow shows your projects in the sidebar's order,** also when they come from several computers.

### 💬 Chat

- **Queue a message you just sent.** While the agent works, a clock stands beside Unsend: press it and the message waits in the queue until the agent or coordinator has finished its reply, then goes by itself. On the computer Tab does the same while the chat box is empty. On the phone too.
- **Send right away with a shortcut,** without the Unsend wait: `Cmd+Enter` on a Mac, `Ctrl+Shift+Enter` on Windows and Linux. Off by default, in **Settings > Chat**.
- **Slack links open in the Slack app.** Click a link to a message, thread or channel, in a chat, a terminal or a Live page, and the Slack app shows it when you have it. The first time Ghostex may ask for that workspace's address. Right-click a link to open it in a browser instead. On the computer.
- **The Resources list remembers where you were.** Open it again and your search, your place and the page you opened last are still there. Arrows on a Live page take you to the previous and the next page of that list. The same on the phone.
- **A queued message has its buttons in its popup too.** Click a queued message: **Edit**, **Pause** and **Send now** are at the bottom right, and **Delete** at the bottom left.
- **Tab indents by 4 spaces** where you let Tab indent, and it works in an empty chat box too. **Tab indents by** in **Settings > Chat Box** makes it 2.
- **The agent's status is the chat's last line,** and a ring on the scroll-to-bottom button shows it while you read further up.
- **The Maximize button stands beside the three dots** of the chat box and no longer moves the buttons next to it.
- **A chat tells you when its folder can't be reached,** for example because its drive isn't connected. Ghostex names the folder, keeps your message and sends it once the folder is back.
- **OpenCode shows the provider of every model,** and a model you pick stays picked.

### 🪙 Fewer tokens

- **Coordinators and their workers use fewer tokens with Claude.** They compact at about 250K, keep long command output in a file instead of reading all of it, and wait for a long build in one step instead of checking again and again. Your other chats compact as before. A size you saved in **Compact chats above** still decides when a coordinator compacts during a quiet moment.
- **Fewer interruptions for a coordinator.** Workers that finish around the same time reach it in one message. Questions and blocked workers still come through on their own.
- **A lighter model for routine work.** When you allow it, a coordinator can start a routine worker on a lighter model or effort. Your saved default stays.
- **No suggested next message in worker chats,** where nobody reads it. Your own chats and coordinators keep it when **Suggested prompts** is on.

### 🧭 Coordinators and the Inbox

- **Keep a suggestion for later.** The pause button on a suggestion in the Inbox, **Queue & Pause**, puts it at the end of the chat's queue, where it waits until you send it. **Handle it** still queues it to go out by itself, behind what already waits. On the computer and the phone.
- **The Inbox is newest first.** Pings, Blocked, Review and Finished all go by when something arrived, on the computer and on the phone. Secret requests and approvals still stand on top of Pings.
- **A coordinator's chat is easier to follow.** What its threads did stands there as short bubbles beside the thread's icon: hover it for the name, click it to open that chat. The coordinator's own work folds into one line. Also on the phone.
- **Ask how it is going and get a page.** A coordinator answers in a few lines and puts a Live page with the progress into your Inbox: what waits for you, what is being worked on, what is finished and what comes next.
- **Several models for a kind of work.** In **Settings > Agents > Coordinators**, each kind of work can name up to six models, one below the other: **Add another model**, drag to change the order, **Remove**. A new thread starts on the first one with room. Also on the phone ([#3600](https://github.com/maddada/Ghostex/discussions/3600)).
- **A coordinator's thread goes on when its model runs out.** Ghostex first looks for room on another account of the same agent, then goes on with the next model in the list, and the chat says so. Turn off **Go on with the next model** to pick on the thread's card instead.
- **A thread you asked to run on one exact model stays on it.** At its limit it stops, and its card and a notification say why. Such a thread no longer changes from Fable to Opus by itself.
- **Your workers are sorted by what is going on.** Unfold a coordinator: the newest activity comes first, ten at a time.
- **A page with one question reaches you as buttons** in the chat.
- **A coordinator no longer says Finished while its workers are still running.** It tells you once, when everything is done.
- **One alert when a worker stays stuck,** also for a worker on another computer.
- **Catch up always goes on to the next item below the one you handled,** and no longer jumps back up the list. Its background stays while you type.
- **The Inbox's projects menu is quicker.** It has buttons for **Select all**, **Deselect all** and **Invert**, and **Only** on each project when you point at it. Muted projects are folded at its end, and a click on one unmutes it.
- **No more crown on a project's row.** A project with just one coordinator now shows only its name, and a click still opens that coordinator. With several coordinators, unfold the project: the gold crown is on the main one's own row. To change it, right-click another one, or press `⋯` in its chat box, and choose **Coordinator > Make Main Coordinator**.

### 📱 On the phone

- **Mute chats from their menu,** in Chats, Ghostex AI and GBots.
- **The Inbox filter names each project once,** also when it is on several computers.
- **A draft from an extension reaches the new chat's box** on the phone.

### 🎛️ Looks and settings

- **Connecting an app is now step by step.** **Settings > Devices > Apps > Connect an app** asks how Grok Bot, Claude or ChatGPT should reach this computer and walks you through it: Ghostex's tunnel, Tailscale Funnel or your own address. It checks each step and tells you when the app has reached Ghostex. Beta.
- **12 or 24 hours.** Choose how Ghostex shows the time in **Settings > General > Time format**.
- **Calmer looks:** the shape behind an icon in the Spaces row is a square, and the choices of a question have no background until you point at them.
- **Swipe between the pictures in What's New.** Two fingers sideways on the trackpad over a picture go to the next or previous one, one picture per swipe. A sideways mouse wheel works too, and up and down still scrolls the page.
- **Power User Flags** is now also the name of the fold in **Settings > Terminal**.

### 🩹 Fixes and polish

- **Windows: pages and other tool windows snap to the screen's edges,** and Ghostex tries again when the graphics card isn't ready at the start.
- **Windows: when an update can't finish,** Setup names the program that really holds the folder and opens your Ghostex again.
- **Agents can go on using this computer's screen while it is locked,** when you let them use it. Tried on Linux so far.
- **Messages wait reliably while an agent is signed out.** Right after a restart, one could still go to a signed-out agent in a Native chat.
- **A Native chat says at once why its agent closed.**
- **Limit resets are only suggested when they help** with the limit that ran out.
- **Idle chats with open to-dos rest again,** so they use less memory. Their dot stays.
- **A page with open questions stays in your Inbox** until you answer it.
- **Update all computers no longer stays on "Updating"** when the connection is lost on the way.
- **Feedback that waits for a connection is never lost.**
- **Security updates on Linux:** Ghostex takes the fixed versions of zbus, the library it talks to the desktop with.

## 15.1.0 - 2026-12-31

**Ghostex 15.1.0 is out.** Every chat folds the work between replies into one line, the Library shows everything your agents made, What's New opens after an update, and Downgrade takes you back if one doesn't suit you.

### 🧭 Before you update

- **Update all your connected computers together:** some actions between 15.0 and 15.1 ask for the update first.
- **On Windows, updating ends running terminals and agents.** Your chats stay. 15.0.2 says there that agents keep running; that is wrong.
- **Phones say "Bots mode" while computers on 15.0.2 still say "Gx Air".** It is the same thing under its new name.
- **On Linux with several screens, Capture Screen now takes the screen your mouse is on, and a selected area stays within one screen, as on Mac and Windows.** One picture of all screens at once is no longer possible: take them one after the other, and the prompt box collects the pictures.

### 🔄 Updates and going back

- **What's New opens by itself after an update.** It shows pictures and a short summary, with the full changelog one click away, and **Dismiss** closes it. The arrows at the top right go through all versions. Open it again from the sidebar's menu > **Updates**, a new menu that also has **Check for Updates** and **Update Settings**. Classic and Bots mode show a blue button in the top bar instead.
- **See what's new before you update.** The Update button now shows the same pictures and summary of the coming version, starting with the next update.
- **Downgrade when an update doesn't work for you.** Click **Downgrade…** in What's New or in Settings > Updates, say what is broken, and pick one of the last five versions. Your data is copied first, and your chats and projects stay.
- Older versions don't have the fixes that came later, including safety fixes.
- **Automatic updates wait for you.** Ghostex restarts for one only when you are away and no agent is working ([#3258](https://github.com/maddada/Ghostex/issues/3258)).
- **The Update button is in Flow too,** at the top right of the pane you are in.
- **Windows: an update says what it ends.** It names how many terminals and agents are running and asks first. Your chats stay.
- **Updating a Windows computer from another computer asks first,** and says how many terminals and agents end there.

### 🔌 Ghostex in your other apps

- **Beta: use Ghostex from Grok Bot, Claude, ChatGPT and more.** Press **Connect an app** in Settings > Devices > Apps, then choose its projects and whether it may look, send messages or start chats. It is off until you connect the first one, and an app never approves a permission or a merge. You can connect one from your phone too. If your app doesn't connect, tell us with **Send Bug / Feedback**.

### 💬 Chat

- **Every chat folds the work between two replies into one line.** Click it to see the work. The Quiet View switches are gone, because every chat does it; **Expand the last turn** stays.
- **Unsend is on for everyone.** Your message waits 5 seconds before the agent gets it, so you can take it back. After three messages that waited, a small card at the bottom of the sidebar asks once whether to keep it. If you switched Unsend off yourself, it stays off.
- **Delete a chat from its right-click menu.** **Delete** is its last row, under Close, and asks "Are you sure?" in the same place, so it takes a second click. It also says when it stops an agent at work, or when a coordinator's threads stay. A message then shows **Undo** for 10 seconds, which brings the chat back with its place, name and waiting messages. Search's **Delete Chat** for closed chats works the same way now. The agent's own file of the conversation, forks and threads are never deleted ([#3529](https://github.com/maddada/Ghostex/issues/3529)).
- **Fork from here is back under an agent's reply.** On the computer, the ⋯ menu under the last reply of a turn has it again, as on the phone: a new chat opens with everything up to that reply, and the old chat stays as it is ([#3526](https://github.com/maddada/Ghostex/issues/3526)).
- **Bring Back to Parent is now Send to Original Chat, and only in Branches.** Open a fork, then **⋯ > More > Branches**: the last row sends what is new there to the chat it was forked from. It no longer fills the other chat menus, on the computer or the phone. For a fork that is only open as a terminal, use the command `ghostex bring-back-fork`.
- **Drag queued messages up and down in place.** The others make room, and Escape puts the message back.
- **Stash puts a message into the queue, paused.** From three queued messages on, the queue folds into one line.
- **Buttons on a queued message work at once,** and queued messages still go out after a crash or a restart.
- **Effort is a slider** wherever you pick a model: in a chat, in Settings, in a coordinator's Control panel and in Automations. A click or a drag sets it.
- **A thin bar under the account's logo shows its usage** in the chat box.
- **An approval says why it came, and how to stop them.** The card names what set the chat to ask: the chat itself, its agent, its project or the computer. **Stop asking…** opens a list: **In this chat** allows that request and turns on Skip permissions for that one chat, **In all chats** does it for this computer, each after a short notice, and **Configure** opens the setting. If one of your own Claude rules asked, the card opens your rules instead. Works on the phone too.
- **The permission button is back beside the model.** It shows in every chat that still asks you before it acts, on the computer and the phone. Chats on Skip permissions stay without it.
- **Ctrl+G opens Ghostex's prompt editor unless you picked another one** (macOS and Windows). It opened your computer's own editor until you had saved the setting once. To keep that one, pick **Use default from this machine** in Settings > Terminal.
- **Fewer approvals** for commands that only read, and for threads you always allow.
- **Put tapped answers into the chat box.** Tap several, add your own words, and send them together. Turn it on in Settings > Chat > Power User Flags > **Tapping an answer** ([#3179](https://github.com/maddada/Ghostex/issues/3179)).
- **New chats can open in Summary,** and **Always use this view** in a chat's View menu makes its view the one new chats open in ([#3265](https://github.com/maddada/Ghostex/issues/3265)).
- **Save as Boost** in the ⋯ menu of a message you sent turns it into a Boost you can use again.
- **Choose how tall the empty chat box is,** from 1 to 6 lines, in Settings > Chat Box. **Tab indents** is there too, under Power User Flags ([#2261](https://github.com/maddada/Ghostex/issues/2261)).
- **Dev servers run in a terminal you can see.** Agents on Skip permissions start them there, and closing the terminal stops them.
- **Connectors start only when an agent uses them.** Switch it in Settings > Connectors.
- **An answer to you stays in view** when a report from a thread lands in the middle of it, thanks to @suatkocar.

### 📂 The Library, files and pictures

- **The Library shows all of it in the app.** As thumbnails by day or as a list with details, of every project and every connected computer. Filter by project or type, search, open, rename, download, or go to the chat a file came from. Media Gen is part of it now: one click shows what it made and the box to make more.
- **One folder for everything your agents make.** Pictures, videos, sounds, documents and Live pages they show you are kept in **Agents** in your home folder, sorted by project and type. The originals stay where they are, so old chats and links keep working. Nothing is overwritten, and Ghostex never deletes from it by itself. You can pick another folder in Settings > Projects.
- **A Download button on every file.** Pictures, films, sounds, PDFs, documents and archives in a chat, the picture viewers, Files and Media Gen all have one. The file lands in your Downloads folder, wherever it was: copied from this computer, or fetched from the other one. Then Show in Folder takes you to it. Nothing is overwritten: a name that is there already gets a number.
- **Films, PDFs, documents and archives a message links have a card.** It shows the name and the kind; click it to open the file. The phone has the same cards and the same button.
- **Go through pictures without closing them.** With more than one, small pictures stand at the bottom of the large view, and arrows show while you move the mouse. A sideways swipe or drag goes to the next one too. It works the same in chats and Live pages, and in Files with all pictures of the folder.
- **A click anywhere closes a picture you opened large.** The mouse wheel or a pinch zooms to where you point, up to 20 times the picture's real size, and dragging moves it. In a Live page, X and Escape close the picture or film first, and the page stays open with everything you picked and typed.
- **Media Gen shows your pictures first.** The box where you say what to make now stays at the bottom, on the phone too. It has the model with its price, the shape and how many, or the voice, and the button shows the price before you press it. Edits and videos can start from any picture in your gallery ([#3247](https://github.com/maddada/Ghostex/pull/3247)).

### 🧭 Coordinators

- **Every message you type gets an answer.** Your message goes first, and reports from threads wait until the coordinator has answered it.
- **Move a coordinator to another computer.** Right-click it, then **Coordinator > Move Coordinator...**, and pick the computer. The chat, goal, notes, rules and open work go along; its workers stay where they are and keep reporting to it. If the connection breaks on the way, the move goes on by itself later. Both computers need this version ([#1604](https://github.com/maddada/Ghostex/issues/1604)).
- **Take its workers along when you move it.** Tick **Move all workers to the other computer**. Their code comes too, also what isn't committed or pushed yet; private files such as `.env` stay.
- **Coordinators split huge requests between workers.** A long list or a big spec no longer goes to one worker that gets stuck on it. The coordinator splits it at once when the parts are clear, or first sends a worker to look and make a plan. The workers take turns with heavy builds and tests, and a worker whose task turns out too big says so.
- **Coordinators are woken only when it matters.** A worker now writes to its coordinator itself: when it has a question, is stuck, or something else should start. Until now every pause of a worker woke it. If a worker stops without a word, Ghostex asks it first. Every half hour, if something changed, a small helper gives the coordinator a short summary of how the work stands.
- **The chat shows what its threads sent to your Inbox,** where it came in, with a green check once you answered. Questions also reach a coordinator that sleeps.
- **Hand over to a new coordinator** with the goal, rules, notes and open work. The finished work stays in the old chat.
- **One main coordinator per project, also when the project is on several computers.** If a project is on several computers, the gold crown may first be on its oldest coordinator. To move it, right-click the one you want and choose Coordinator > Make Main Coordinator.
- **Workers of a closed coordinator stand under the main one,** so none get lost in the sidebar.
- **A coordinator and its workers close in one step,** no longer one row after the other.
- **Let every chat of a project start leads.** Turn on **Enable leads for this project** in Settings > Projects, on the project's page under Power User Flags. You no longer have to ask for it in each chat. It is off at first, because leads use far more tokens than coordinators, and only you can turn it on ([#1697](https://github.com/maddada/Ghostex/issues/1697)).
- **Claude cloud sessions can help a worker.** Add the Boost **Claude cloud subworkers** to a message, and the worker gives parts of its task to Claude's cloud, checks them and reports once.
- **The Control panel button is off at first.** Turn it on in Settings > Extensions > Beta. Your rules go on working either way.
- **Open questions keep their text and choices** when a coordinator is taken over, thanks to @suatkocar.

### 📥 Inbox and Live pages

- **Merges ask under Pings, and Review is only for looking.** A pull request you may merge has **Merge** and **Not yet**; a finished one has **Seen** ([#3467](https://github.com/maddada/Ghostex/issues/3467)).
- **The Inbox beside your chat stays open while you click in it.** It shows everything, can be resized, and one button moves it above the chat box and back. The Columns view is gone: everyone gets the list.
- **Search in the Inbox.** The magnifier finds open and already answered cards and pages by title.
- **Catch up has four clear buttons:** Snooze, Reply, Open or Discard, and Seen or an arrow that goes on and leaves the item in your Inbox. Dismiss is now called **Discard**, and a suggestion's reply button is now **Add to Chat**, which puts it straight into the chat box.
- **P0 to P3 have their own light colors.** Every rating stands in the same place, right before the time. Point at it to read how high it is; on the phone, hold the row.
- **x2 instead of 2 times.** A suggestion that several agents came across says x2 or x3 left of its rating, and keeps its time.
- **Short times.** How long ago something came is never longer than three characters: 45m, 6h, 1d, 7w.
- **Send stands in the bottom right corner of every Live page.** One button, in the same place in the page's window, beside the chat, in a browser and in Catch up. Its arrow opens Ask for changes and Write notes, whose words go into Anything else? at the end of the page. The page keeps free room under its last line, so the button covers nothing there. On the phone, both are behind the ••• beside Send.
- **What you typed under Ask for changes stays** until you send it or throw it away, thanks to @suatkocar for reporting it ([#3505](https://github.com/maddada/Ghostex/issues/3505)).
- **Jump between the questions of a page** with the arrows, and clear a pick you didn't mean.
- **After a restart, the Live page or card you had open is back** at the same spot, with your answers.
- **Live pages are made of ready-made parts.** Agents put a page together from galleries, videos, graphs, mockups, choices and more, so pages look the same everywhere, fit the phone, and come sooner. When a part gets better, the pages already made with it get better too.
- **Live pages are written for you, not for the code.** Agents say what changes for you and what a choice costs. Details that only some want are folded, also inside a question.
- **A gallery on Live pages.** Swipe through many pictures, or drag them with the mouse, with small ones below. The pictures stay on the computer that has them and come as you swipe, so a big gallery uses little mobile data; a page you keep online takes them along.
- **Wide mockups open in real size.** Scroll them sideways, on the phone too, or press the round button above it to see the whole thing at once.
- **Live pages don't ask again what you already answered,** thanks to @suatkocar.
- **A note beside picked answers goes with them, and a snoozed question always comes back,** thanks to @suatkocar.
- **The end of the Inbox shows whole titles,** in the chat box and in the panel. The last one could stand there cut in half.

### 🌊 Sidebar and Flow

- **Gx Air is now called Bots mode.** Its sidebar has groups: your GBots first, then one for each Space.
- **GBots stand in your Spaces, among the projects.** Drag one to any place, and it is there on every computer and the phone.
- **Spaces come in when you need them.** The sidebar no longer shows an empty Spaces row. At 6 projects, and once more at 10, a card suggests organizing related projects into Spaces, like separate profiles, and swiping between them. Name one and tick its projects right in the sidebar, or choose **New Space** in the sidebar's menu any time before your first. Spaces you already have stay as they are.
- **One button folds or opens all projects.** **Add Project** is now the first row of the sidebar's menu ([#3382](https://github.com/maddada/Ghostex/issues/3382)).
- **Active projects lists only the projects you work on.** Folders that agents work in, Ghostex's own folders and projects without a chat to open no longer show up there, on the computer and on the phone. A folder like that comes back once you send a message from Ghostex's chat in it.
- **Active projects also shows Ghostex AI** while you have a recent chat with it on any of your computers, beside your recent chats without a project and your recent GBots.
- **A folder that only an agent's worker used is no project of its own** in the list.
- **Drag a pane by the handle at the top of it.** In the top row, the rest of the bar moves the window.
- **Flow's overview shows your real chats, terminals and pages** on Windows and Linux too.
- **The overview opens with all its pictures at once** on Windows and Linux.
- **An extension can bring a sidebar of its own.** Its icon in the sidebar's top row shows it, and the same button takes you back ([#3540](https://github.com/maddada/Ghostex/issues/3540)).
- **Plain terminals have a heading of their own** below your chats.
- **A dot on a Space, a computer's tab or a folded project** shows that threads work in it.
- **Undo shows how long you have.** A thin bar along the bottom of the notice empties, and stops while you point at it.
- **Notices stay while you point at them,** and open only when you click.
- **Expanded rail icons close right after you leave the rail.** They stay open while your pointer is on the rail or its overflow column, while you drag an icon, or while a rail menu or attached panel is open, and fold away right after instead of lingering for 8 seconds ([#3458](https://github.com/maddada/Ghostex/pull/3458)).
- **Empty new chats close by themselves after a restart too.** One that was open when you quit stayed under Drafts for good. Now it goes once you go to another project or close its pane, if there is still nothing in it and you never opened it on your phone, on another computer or as a terminal.
- **A recent session alone in its row stands in the middle.** In a project with nothing open, a single card stood on the left while everything around it was centered.
- **Orchid Dusk, the second built-in theme, shows more of its artwork.** If you have it already, your look stays as it is; press Reset to Orchid Dusk in the Themes pop-up to get the new one.
- **Quick swipes keep their speed, and a swipe to another workspace stays there,** thanks to @suatkocar.
- **An extension's view opens right of the chat that called it,** thanks to @haonlabs.
- **The list of all Spaces shows its scrollbar when it opens,** thanks to @TheOrcDev.

### 👤 Accounts and settings

- **Several Grok Build accounts, one per chat.** Add them in Settings > Accounts; each shows its own usage.
- **Mark an account as Personal or Work,** and let one outside Personal keep its chats apart, thanks to @Carloss616 for the idea ([#3352](https://github.com/maddada/Ghostex/issues/3352)).
- **Add Antigravity on a connected computer** from Settings > Accounts.
- **Picking a main computer is done by you in Settings > Sync.** While one is set, turning on Sync is done by you there too. An agent that tries gets a sentence saying so.
- **Settings pages speak your language throughout,** and stand still while they load.

### 📱 On the phone

- **The Library** shows every file your agents made, on all your computers.
- **Queued messages are one line** that opens in the keyboard's place.
- **Write notes on a Live page** in a box that floats over it, and tap a picture to open it large.
- **All your computers are in one list.**
- **Spaces on your phone match your computer:** the same order, Home in place, and Autopilot only where your computer keeps it in view. Active projects also shows Ghostex AI and chats without a project while they are recent.

### 🩹 Fixes

- **Windows: chats keep loading and sending with many terminals open.** With about 50 they could stop, thanks to @gvastethecreator for reporting it ([#3570](https://github.com/maddada/Ghostex/issues/3570)).
- **Usage no longer shows under the wrong account.**
- **A full Claude or Codex chat goes on by itself.** Ghostex compacts it once and continues the task, instead of sending the same message every hour. If that doesn't work it stops and says so, on the chat, in your notification and to the coordinator ([#3474](https://github.com/maddada/Ghostex/issues/3474)).
- **Retries stop when the same request keeps being refused.** After 3 more tries Ghostex stops and says why. A busy service or a lost connection is still retried as before.
- **Autopilot no longer asks you anything in its own chat.** What only you can decide comes from the chat it is about, and Autopilot goes back to the model you picked once that has room.
- **Chats that changed their agent start the right one after a reload,** instead of staying on Starting ([#3522](https://github.com/maddada/Ghostex/issues/3522)).
- **Old questions from Codex no longer stay open in a chat that switched to another agent,** and Skip closes them again ([#3598](https://github.com/maddada/Ghostex/issues/3598)).
- **Chats of another computer no longer stay on Loading while it is slow,** and sending and Stop no longer wait for a computer that doesn't answer.
- **A message right before a move isn't lost.** When a chat moves to another computer while its agent works, a message the agent hadn't confirmed yet comes along. If Ghostex can't tell, it says "Maybe not received", and you send it again or remove it.
- **Words kept aside while tapping answers stay paused when a chat or coordinator moves.** What you paused or set aside no longer sends itself after the move, and ordinary queued messages whose pictures are missing still keep their words. Both computers need this version.
- **The first OpenCode chat after starting Ghostex works on free models.** Its session ID now matches OpenCode's numbering instead of being rejected as over the free limit, thanks to @kamekichimame ([#3521](https://github.com/maddada/Ghostex/issues/3521)).
- **A slow OpenCode no longer holds up messages to coordinators.**
- **Esc takes a waiting message back after a click in the chat too.** It only worked while you were in the chat box.
- **A click in a result or reply no longer selects the text before it.**
- **Web pages pause after repeated graphics crashes,** with a **Restart** button.
- **A chat no longer stays on Thinking** after an update or a restart ended its agent.
- **The maximized chat box is ready to type in as soon as it opens.**
- **A message kept for an agent's next turn isn't lost when sending fails.** This is about `ghostex agents send --with-next`.
- **Agents can click and take pictures in a browser tab that isn't on screen.**
- **Films on Live pages no longer stop while they play.**
- **Your Inbox answers reach a working agent right away,** no longer only when its turn ends, thanks to @gvastethecreator ([#3611](https://github.com/maddada/Ghostex/issues/3611)).
- **Notices such as Branch changed stand above the Inbox,** no longer between it and the chat box.
- **Collab has an icon of its own,** three joined dots, so you can tell it from the workers at a glance.
- **Videos made with OpenRouter arrive, and start from the picture you give them,** thanks to @samuelxiong630 ([#3610](https://github.com/maddada/Ghostex/pull/3610)).
- **Feedback that can't go out now waits and sends itself.** Ghostex keeps the report, says when it goes out, and shows you the link in the bell. **Send Bug / Feedback** lists what waits, and you can cancel it there. An agent that sends feedback for you gets the same answer, so it needs no timer.
- **Linux: windows come back on the right screen, at the right size,** when you use several ([#3243](https://github.com/maddada/Ghostex/issues/3243)).
- **Linux: an update always replaces the AppImage you opened.**
- **Linux on Wayland: Ghostex knows when you are away.**
- **Dropping files into Ghostex works on KDE Plasma.** Files dragged from Dolphin or other file managers now drop onto the chat box and sidebar rows instead of doing nothing ([#3073](https://github.com/maddada/Ghostex/issues/3073)).
- **Mac: Remote Screen no longer crashes or freezes over the clipboard** ([#3206](https://github.com/maddada/Ghostex/issues/3206)).
- **The Mac's local network question says what Ghostex needs it for:** to connect your phone and your other computers, and to open pages on your network.
- **A Mac that may not use the local network says so.** When Ghostex can't reach another computer at home, it now names the setting to check, System Settings > Privacy & Security > Local Network, instead of Tailscale or a VPN.
- **Windows: Update in the tray menu opens its window on the first press.**
- **Windows: web pages no longer stay white after the first start.**
- **Windows: tooltips show their whole text** when Interface scale is above 100%.
- **Windows: the update window and other windows opened from Settings now come up in front of it.**
- **Inbox: Allow goes to the thread you pressed it on,** and a denied thread reads as finished at once, thanks to @suatkocar.
- **A new Claude sign-in also reaches the computer's own login,** thanks to @suatkocar.
- **The SSH reuse message says you can turn the switch off.** When a computer can't connect because **Reuse an existing SSH connection** is on without ControlPath and ControlMaster in your SSH config, the message now says where to turn it off (Settings > Devices, open the computer, then Power User Flags), thanks to @mochadwi for reporting it ([#3514](https://github.com/maddada/Ghostex/issues/3514)).
- **Automate fits a narrow pane.** The tabs get a line of their own, so Refresh and + Automation no longer cover Reminders. Where the list and the details don't fit side by side, click a row to open its details and go back with the arrow.
- **`ghostex agents send` no longer sends a lone /compact or /clear as text.** It names the command that does it, and `ghostex compact-command` now works on a full chat too.
- **Commands for another computer never answer for this one.** `--computer` works with `ghostex version`, `settings get` and `coordinator list`, and is refused where it can't.
- **`--dry-run` on closing or reopening a project changes nothing,** thanks to @gvastethecreator for reporting it ([#3183](https://github.com/maddada/Ghostex/issues/3183)).
- **You can build Ghostex for Intel Macs yourself,** thanks to @azmi2409.
- **Safety fixes.**

## 15.0.2 - 2026-12-29

**Ghostex 15.0.2 is out.** It stops a Claude sign-in check that could repeat over and over, and Live pages can be kept online or sent to Claude with a phone paired.

Coming from 14.3.0 or older? Everything new in 15.0.0 is included: [see what 15.0.0 brought](https://github.com/maddada/Ghostex/releases/tag/v15.0.0).

### 🩹 Fixes

- **The one-year Claude sign-in no longer checks itself over and over.** On a computer that was already signed in to the same Claude account, Ghostex could ask Claude every few seconds whether that sign-in still works. Each check used a little of your Claude usage, and an open chat on that account went to sleep and woke up again each time.
- **Keep a copy online and Send to Claude also work when a phone is paired.** The desktop app refused both.
- **Safety fixes.**

On Windows, the update ends running terminals and what runs in them. Your projects, chats and settings stay, so update when nothing important is running.

## 15.0.1 - 2026-12-29

**Ghostex 15.0.1 is out.** On Hyprland with more than one screen, Live pages and Settings open where you can see them again.

### 🩹 Fixes

- **On Hyprland with more than one screen, a Live page or the Settings window you left on another screen no longer opens out of sight.** It opens on the screen you left it on. If that isn't possible, for example because the screen is gone, it opens over the main window ([#3243](https://github.com/maddada/Ghostex/issues/3243)). A page larger than the screen is made to fit it.

On Windows, the update ends running terminals and what runs in them. Your projects, chats and settings stay, so update when nothing important is running.

## 15.0.0 - 2026-12-29

**Ghostex 15.0.0 is out.** It is a much smaller download, Ghostex Flow is easier to find your way around in, every answer you send from the Inbox has Undo, MP4 videos play in the Browser, Claude needs one sign-in a year on all your computers, and Hey Ghostex sends when you stop talking.

### 🌊 Ghostex Flow

- **New pane opens an empty pane at once.** Pick a chat, a terminal, a web page or a view in it. Right-click New pane for the same list as a menu, where you can also pin a view to the top of the pane.
- **Turn a view off where you see it.** Point at it in Open a view, or in New pane's menu, and click the x twice. Views, at the end of both, turns it on again. More views is gone: everything that is on is in one list.
- **A button for the overview.** All panes, an icon at the top of the rail, shows every open pane of every project at once. Click it again to go back. If you don't want it, right-click it and unpin it.
- **A + for a new tab.** A pane with a web page, a view or a terminal now always shows its tabs, with a + behind them. It opens an empty tab for anything: a chat, a terminal, a web page or a view. Cmd+T (Ctrl+T on Windows and Linux) does the same. A pane with only chats has no +, and there the keys open a web page in a new pane.
- **Web pages: Duplicate, and an address you can see is a field.** Right-click a page's tab to open the same address in a tab behind it. History is in the pane's three dots, no longer in a tab's right-click menu.
- **Links in a chat open as a tab.** They go to the browser pane that is open in that project already, and to a new pane when there is none.
- **Say hello to Ghostex Flow shows how to get around.** Swipe to the next chat or project, open a chat in a new pane with Option-click (Alt on Windows and Linux) or by dragging it out of the sidebar, and open Files, Changes and more with New pane. New users see it once, too.
- **Flow's button on the rail goes both ways,** if you have Classic on the rail. In Ghostex Flow a click on it shows Classic, in Classic it shows Flow.
- **A project can stay empty.** Close its last pane and no new chat opens any more. The project keeps its place when you swipe and in the overview, and shows its 4 last used sessions to open again. Remove from Flow takes it out.
- **An empty new chat stays while its pane is open.** Click another pane, use the sidebar or go to another app, and it is still there. It closes by itself only when nothing is in it and you go to another project, open another chat in its pane or close the pane.
- **A new chat, terminal or web page comes where you picked it.** The empty pane or tab stays, at its size, and says that it starts. Before, it went away and the panes moved. Write at once: what you type goes into the message box as soon as the chat is there. If you go on elsewhere meanwhile, you keep the keyboard.
- **Side chats open in Flow again.** Opening one showed an empty pane. It is now a pane beside its main chat, with its messages and message box, and it is still there after a restart.
- **Panes make room at once.** Hold a pane at the top or the side of another one and the others move right away. Before, there was a short delay, longest at the right side.
- **Wide things scroll before the panes move.** Two fingers sideways over the Beads board, a wide table, a code block or a row of pictures scroll it first. At its edge, the next swipe moves the panes.
- **The window's X no longer looks like a pane's X** (Windows and Linux). The window's buttons have a corner of their own, and the X asks before it closes everything.
- **Put a pane's tabs in the order you like.** Drag a tab along its row, or between two tabs of another pane.
- **A double-click on a tab's X closes one tab,** not two.
- **Clicking a row in a chat's Links list no longer quits Ghostex.**
- **Escape closes a pane's menu,** also when another pane was in front.
- **Attach a file or folder, Save Image and Stash Prompt work in Flow, side chats and popped-out windows.** They no longer do nothing there, picked files land in the chat that asked even if you switch panes meanwhile, and Ghostex says what to do instead if the system file window can't open.
- **What you type right after New session goes to the new chat.** Its pane is there from the click or the key on and keeps your letters until the chat has started, also when an agent is slow, another chat's worktree fails meanwhile, or you press it in a popped-out window. Before, the first letters landed in the chat you came from.
- **The chat moves along with the sidebar.** Open or close the sidebar and the messages glide to their new place, instead of jumping there at once. The lines you are reading keep their height.
- **Swiping leaves the sidebar's projects as they are.** Nothing opens or folds, only the highlight moves along. With the Active projects star on, an old project you swipe to shows as one folded line and goes again when you swipe on.
- **Run in terminal uses a free fish or PowerShell terminal too,** instead of a new one every time. Text you had half typed there no longer gets in the way. On Linux, an Action in a bash terminal says when it is done.

### 💬 Chat

- **A new chat tells you when its agent is slow to start.** After 15 seconds you can press Retry, and Ghostex stops waiting for Claude after 2 minutes. If an agent doesn't start, Try again or Use another agent sends the message you already wrote.
- **A chat or terminal that can't start says why.** A card stands in its place with the reason in plain words, Try again and Close. Before, it was gone after a short notice, and a terminal said nothing.
- **One line while your agent works.** It shows the newest thought and how many steps there were. Click it for all of them. To keep the steps open, turn on Expand the last turn in Quiet View in Settings > Chat.
- **The working part folds when the agent stops,** also when it ends without a word. If you opened it yourself, it stays open.
- **A new chat no longer jumps in front of you.** If you went on elsewhere while it got ready, it waits in the sidebar.
- **Keep writing while a new chat gets its worktree.** Messages you send in the meantime arrive in order, and half a sentence is still in the box.
- **A chat that starts with a text keeps what you typed.** With Ask an agent to shorten it, for example, the text comes first and your own words stay below it. Before, it replaced them in Classic, and landed in the middle of them in Flow.
- **Summary view keeps everything in its place.** Only the agent's older replies fold, each behind a line that opens on a click.
- **Codex says why it refuses a chat's history.** When something in it, such as a recording, isn't accepted, you see the reason and a Rewind button instead of endless new tries.
- **Switching chats stands still.** The Inbox and the messages no longer move after the chat is on screen, and one you left a while ago shows at once.
- **A chat you pop out is ready to type in,** without a click into its box first.
- **New chats open even when an agent's command hangs.** Ghostex asks Claude, Codex, Pi and OpenCode what they can do before it starts them, and a command that never answered held up every new chat. It now waits three seconds at most, remembers the answer, and ends a command that hangs.
- **Sounds play right in the chat.** When an agent makes a sound, or links a sound file, you get a small player with play, position and length, on the computer and on the phone.
- **A Sign in button when an agent needs one.** When a connector needs you to sign in, a button shows above the chat box. Sign in on the service's page and the agent goes on by itself. On the phone, the button opens the sign-in page on your computer.
- **Text you select in the chat box stays highlighted** when you right-click it, and after you close the menu.

### 📥 Inbox, Catch up and the bell

- **You see at once what waits for your yes.** Every row in Pings and Review now ends with how long ago it came, instead of "To check" or "To answer" on each one. Only a row that waits for your yes says so before the time: Merge?, Allow? or Secret. Finished work that waits to be merged stands first in Review and its button says Merge. On the computer and the phone.
- **Old pages stay read.** Live pages you opened weeks ago no longer come back into Review as new.
- **Undo on every answer you send.** An answer, a reply or an approval from the Inbox, Catch up or a Live page now waits as long as Unsend in Settings > Chat before your agent gets it. Undo brings back the card with your words and picks. On the phone too.
- **Suggestions are sorted by how much they count.** The agent rates each one P0 to P3 when it makes it, and the list starts with P0, on your computer and on your phone. Change a rating with Rating in the row's three dots; your choice stays. Suggestions from before are rated once, by themselves.
- **Comment + queue for suggestions.** Write a few words of your own, and the suggestion and your words go to the agent together as one message. On the computer, the button is beside Queue it everywhere, also in the full Inbox.
- **Always how long ago.** Suggestions and statuses above the chat box say "30m" or "1h" now, never a time like "12:01 AM".
- **Every suggestion you queue is a message of its own.** They wait one by one at the chat box and go to the agent one after the other, no longer all in one message after a minute. Your own queued messages and the suggestions go out in the order you queued them. Edit, Pause, Send now and Take back work on every one of them, on your computer and on your phone. The ones you had queued before the update are split up.
- **Go from an Inbox item to the agent that sent it.** Its menu (the three dots, a right-click, or a long press on the phone) starts with Go to and the agent's name, and opens that chat at the right message. Back to Inbox item takes you back.
- **Replies from the Inbox show in the chat the moment you press Send,** also on a slow connection. A reply you send without a connection is no longer lost when you close the app: it goes out when you open the chat again. Wake and Reload in the sidebar say so at once.
- **Ghostex asks once if you want to keep Unsend.** After you send a message, a small card at the bottom of the sidebar asks whether to keep it on or turn it off. One answer counts on all your computers. New users start with Unsend off: turn it on in Settings > Chat, and messages wait 5 seconds. Answers from the Inbox, Catch up and Live pages can be undone for 5 seconds even with Unsend off.
- **Mute a project or a Space.** It is in their right-click menus and in the Inbox. Nothing comes through until you unmute it: no sound, notification, dot or number, on all your computers and the phone. Its chats go on working.
- **The bell's number counts only what stops your work.** Finished chats are in the list without a number, a laptop you closed no longer shows up as unreachable, and replies are in plain words.
- **Recent has a menu.** Right-click a row to reply to the chat that sent it, change your answer, ask again later or open the chat where it was asked.
- **Questions from your agents are easier to answer.** Every answer is a box of its own, and the highlight slides to the one you pick, in chat, Live pages, the Inbox and on the phone.
- **Every card looks the same.** Questions, approvals, sign-ins, limits and passwords open as one floating card.
- **A star marks the recommended answer,** and answers side by side are equally high.
- **Collapse All folds every section of the full Inbox.** Expand Previous opens the ones that were open before.
- **Make a chat's Catch up fill the window.** It has the Live page's size button beside its ×, and a double click on its top edge does the same. Press it again to center it. The next Catch up opens the way you left it.
- **Catch up gives a Live page all the room.** The page fills everything between one row on top and one row below. Press F for Full page: the page gets the whole window, and the next ones open that way too. Undo stands at the bottom of the list on the left.
- **Live pages no longer get stuck in In progress** after they were replaced under a new title, answered, or left behind after Ask for changes. Rows that are stuck already clear themselves after the update. Pages a coordinator held for a day without activity leave your Inbox and remind the coordinator instead.
- **What you open near the bottom scrolls into view,** in the Inbox and in the sidebar.
- **You can type in a Live page in the Inbox's Catch up again.** With Windowless web views on, the text box lost the keyboard as soon as you clicked it. The first Esc in a text box now only leaves the box there too.
- **Esc closes Catch up after you click in its Live page.** It did nothing until you clicked beside the page. While you type in the page, the first Esc only leaves the text box.
- **The open Inbox above a chat box stays inside its pane,** so you can always fold it again.

### 📄 Live pages, Browser and files

- **MP4 videos play** in the Browser, in Files and in Live pages, on Mac, Windows and Linux.
- **Open a page that runs on another computer in your own browser.** It goes through Ghostex's connection to that computer, and keeps working while Ghostex is open and connected. If nothing answers, a notice says so.
- **Download a video from another computer.** Right-click a video or another file that a chat on another computer names and choose Download: it lands in this computer's Downloads folder, and goes on where it stopped if the connection drops. Copy Path now says which computer the path is on, such as "Copy Path on Studio PC". On the phone too.
- **Links open in your default browser when you chose that,** also from another computer's chats.
- **A Live page says which chat sent it,** at the top of its window. Click the name to open that chat where the page was sent.
- **Find any Live page again.** Cmd+K (Ctrl+K on Windows and Linux) now looks through the words on your Live pages, the answers you typed on them and their videos. Live pages in the rail's ⋯ menu lists them all, with filters for project, answered, starred and video. On the phone too.
- **Find in page.** Look for words in an open Live page, on the computer and on the phone, under More in the page's menu or with Cmd+F (Ctrl+F on Windows and Linux). It also finds words in folded parts, tabs and tables.
- **Answers to a page you shared show at once.** When someone answers, the open page shows it and keeps what you were typing. A notice at the bottom of the sidebar says who answered and stays until you have seen it.
- **Create share link copies the new link by itself** and keeps the menu open, so you see that it's live. Create link in a chat's own Share menu does the same and says "Link copied"; the code is never copied by itself. On the phone too.
- **Live pages remember how you left them.** Maximize one and the next opens maximized. Center it and the next opens centered over Ghostex, now a little wider and taller. Drag or resize a page and that is what the next one takes.
- **On a Mac, a Live page grows and centers smoothly.** Its size button and the double click on its top edge now move it the way macOS moves a window that fills the screen.
- **Escape closes a Live page after you click in it.** It did nothing until you clicked the page's top edge. While you type in the page, the first Escape only leaves the text box.
- **The speaker on a tab shows for games too.** Any tab that makes sound this way has it now, so you can mute it there.
- **Code has all its colours again** in C++, CMake, GraphQL, Protobuf and ERB files.
- **The picture editor's handles are on the corners.** You can still pull a picture anywhere along its sides.
- **Notices no longer freeze the web page under them.**
- **Accents, dead keys, Chinese, Japanese and Korean input and dictation work in web pages** with Windowless web views on.
- **A few rare picture kinds no longer open in Files:** DDS, EXR, farbfeld, HDR, QOI and TGA.

### 🎙️ Hey Ghostex

- **It sends when you stop talking.** You no longer have to say "over": after 7 seconds without a word your message is done, and it goes out 5 seconds later unless you say no, wait or another chat's name.
- **Your mouse stays yours while you talk.** Click, scroll and type in any app. Press A for the arrow, or L, R and C for a line, a box and an area. V gives the mouse back.
- **Start it with a click.** The pill has a Start button. Type your message, or click the microphone to talk.
- **It stays on top** of Ghostex and, on a Mac, of apps in full screen.
- **On Hyprland, what you type goes into its card,** not into the window under the mouse.
- **Its name stays out of your message** when you say it after clicking the microphone.

### 🖥️ Computers, accounts and settings

- **Agent Permissions is easier to read.** Settings > Agent Permissions now goes from what agents may do, through what they did, to what always asks you. Each level says with a ✓ or a ? what runs and what asks, and its switches are behind one row, Fine-tune this level. Exceptions lists only the projects, GBots and agents with a level of their own: Add exception gives a project or GBot its own level, and the first choice in its menu takes it off again. An agent's own mode is still changed in Settings > Agents. Nothing about your permissions changes.
- **Five more Settings pages are clearer:** Cloud Boxes, Accounts, Media Gen, Agents and Projects. They are ordered by what you come to do, with broken items and spending limits right at the top, and the phone's pages match.
- **Media Gen makes sounds now:** a voice from your text, sound effects and music, with Codex in your plan or ElevenLabs and Google through your OpenRouter, fal.ai or Google AI Studio key. The price shows first, your spending limits hold for sounds too, and the gallery plays them.
- **Sign in to Claude once a year, on every computer.** Settings > Accounts takes you through it: pick accounts and computers, and approve each account once in the browser. You can go back at any time, and take the sign-in off a computer you lost.
- **Settings can follow your main computer.** Turn on Everything else in Settings > Sync. It first lists what would change, and Go back restores a computer's own settings. What agents may do on a computer never travels.
- **Every Settings page says which computer it changes.** Pick another one right in the title.
- **Slack for each workspace.** Settings > Connectors signs the workspace's Claude accounts in to Slack, and a chat gets only its own workspace's Slack.
- **Resources shows your connectors,** with how many copies run, how much memory they take and which chats use them.
- **Connectors that start only when used.** A new switch in Settings > Connectors, off at first. In Claude and Codex chats, a connector that runs on your computer then starts when the agent first uses it, so open chats take much less memory. You can keep single connectors starting with every chat. On the phone too.
- **Background Claude chats use the connectors and approval cards** of the Ghostex chat they are open in.
- **General is the start page of Settings again.** Language, text and size, and what starts with your computer are there, and the pages that were nearly empty are gone.
- **Agents Hub is easier to get around.** Icons on its left switch between its parts, and you can read the skills built into your agents.
- **Agents Hub says when an agent misses part of your rules.** Codex and Antigravity stop reading a long AGENTS.md partway. A card now names the agent and the first part it never sees, and can start a chat to shorten the file. On the phone too.
- **Coordinators compact at the size Settings shows.** They started at 175K although Compact chats above said 200K. Now they wait for that size, then compact at the next quiet moment. Reports from their threads still wait until it is done.
- **A coordinator you upgrade keeps its model and effort,** and says what happened to its reminders.
- **Shared memory and standing rules across a project's coordinators.** Coordinators in the same project can share memory notes and standing rules, in Control panel > Memory on the computer and the phone. Shared rules that agents suggest still wait for your yes.
- **Quieter coordinators.** They keep their internal chatter folded in the chat, follow running cloud work without made-up due dates, and clean up finished threads by themselves.
- **Installing Ghostex on Windows no longer resets your other computers.** A new Windows app that used a WSL where Ghostex was already set up sent its fresh settings to all your computers. Now their settings stay as they are.
- **Computers reconnect again when several are connected.** On computers with fewer CPU cores, or with several Ghostex windows open, connecting as many computers as CPU cores left notices stuck on screen and stopped dropped computers from reconnecting.
- **A computer that is both saved and linked shows once in the sidebar.** Its chats keep working over the link while its own connection is down, and messages you write while a computer is away also go out once it is back over its link.
- **Screen control turns on by itself on the computers you connect to.** If you turned it off on a computer, it stays off, and phones still ask before their first look.
- **A project on several of your computers is dimmed only while none of them can be reached.** If the computer you last used for it is away, a new chat starts on one that can be reached, and the chat box names it.
- **New users start with fewer views.** Storybook, Jira and Canvas are off on a new install. Turn them on in Settings > Extensions. If you already use Ghostex, nothing changes.
- **Choose how long pop-ups stay.** Type the seconds, from 1 to 60, in **Pop-ups stay for**, the last row under Power User Flags in Settings > Interface. They stay 8 seconds until you change it. Pop-ups with Undo keep their own time.

### 🎨 Sidebar, size and themes

- **The sidebar no longer shows pull request and ticket numbers.** Names get the whole row, and no card opens when you point at one. A session's links are in the Links pill on its chat box and under More > Links in its right-click menu. To bring the numbers back, open Settings > Interface > Sidebar > Power User Flags > Session links in the sidebar. If you picked an option there before, it stays. The phone follows your computer.
- **Session links in the sidebar has a new choice, Badge while open.** The number goes away once everything is merged or closed.
- **Cmd and + makes all of Ghostex bigger** (Ctrl on Windows and Linux): menus, dialogs, Settings and every title too. Cmd and - makes it smaller, Cmd and 0 is the normal size.
- **Spaces are tabs at the top of the sidebar.** The open one has a line under it, and the others are quieter.
- **Many Spaces are easier to handle.** The row keeps the ones you used last, in your own order. The three dots open a list of all of them: type to find one, press Enter to open the first match, or drag one to another place. On the phone too.
- **Active projects leaves out old projects.** A chat that waits for you keeps its project there for 24 hours. After that the project comes back when a chat works in it or you use it. What waits is still in the Inbox and on the project itself.
- **A click on a project opens its coordinator** when that is its only chat, in Ghostex Flow and Classic. The arrow still folds the project, and with the keyboard Left and Right do.
- **A small blue dot instead of a number in a circle.** It is on a chat's icon while the agent doesn't have your message yet, like the dot of an unsent draft. Point at the row to see how many messages wait. The numbers of folders, links and extensions are plain too. In the light look the dot is darker, so you can see it. On the phone too.
- **Toggle sidebar pins the one you opened by pointing at the edge,** right where it stands, and the sidebar no longer shifts while it slides.
- **Every window has its own name** in the taskbar, the Dock, Alt+Tab and Mission Control: a Live page's title, a chat's name.
- **On a Mac, menus, dialogs and Inbox cards show your theme's artwork behind them,** and look the same in screenshots.
- **The same calm background behind every pane** when your theme has dots in its artwork.
- **Moss Garden is a new built-in theme:** dark green, with a flower garden drawn in small dots. Community themes show the same small preview window as the built-in ones, and the Themes pop-up has every theme setting, with Undo and a Reset to the theme's own values.
- **A mistake in a theme file costs only its own line,** not the whole theme, and colours can be written every way Ghostty takes them, names included. `ghostex theme save` works while Ghostex is open.
- **The cursor and selection in the terminal follow your own terminal config** where it says to take the colours of the text under them.
- **Closing the Getting started card shows five tips** to take with you.
- **Terminal shaders are gone** (Mac). They were off unless you turned them on.

### 📱 On the phone

- **A calmer Sessions page.** Every chat is one line, the title switches Spaces, and a computer that can't be reached keeps its last chats, dimmed. Pick the look in Settings > Sessions.
- **Projects stay in place** when you open or close them, every coordinator opens to show its threads, also on another computer, and the page's title shows in full. Pinned, Sessions and Parked no longer have an arrow; tap the word to fold them.
- **A Live page's bottom buttons stay right above the keyboard** while you search in it on an iPhone.
- **The phone asks before it pairs with a computer,** and before the two share settings. Cancel takes the request off the computer at once.
- **Approve connector setup from a paired phone,** with its fingerprint or face check.
- **You keep your place when you scrolled up** and a reply above folds.
- **These changes reach your phone by themselves** once it has the 14.3.0 app.

### 🪶 Smaller and lighter

- **Ghostex is a smaller download on every computer:** 81 MB instead of 104 on a Mac, 76 instead of 122 on Windows, and 88 instead of 118 on Linux (.deb). It takes up less space once it is installed, too.
- **Some parts load the first time you use them:** screen sharing, the prompt editor (Ctrl+G, Mac and Windows), the colours in code, diagrams and maths, the notification sounds that aren't a default, and the Mac's video converter. Each is under 10 MB and comes once. You only see a small spinner. If a part doesn't load, a red i says why when you point at it, and a click tries again.
- **Many open chats take far less memory.** Ghostex's own tools for 30 chats took 300 MB and now take 10.
- **Idle chats give their memory back sooner.** A Native chat without work that isn't open in front of you stops its agent after 2 minutes instead of 10. It starts again while you type.
- **Linux: every open Native chat takes less memory.** There is nothing to turn on.
- **Linux: when memory runs out, the chat says so.** Linux now picks an agent before other programs where it can. Claude, Codex and OpenCode chats carry on by themselves, others with your next message. If it happens again within 10 minutes, the chat waits for you.
- **Terminals handle a lot of output faster,** for example long builds and logs, and use less processor time while they do. Programs that redraw their whole screen, such as coding agents, run at the same speed as before.
- **Long lists and files scroll smoothly:** the Inbox with a thousand rows, long documents, Changes, the Work board, Hotkeys and long chats with code. Dragging in the sidebar is smooth with thousands of chats.
- **Ghostex does less in the background** while your agents work or wait.
- **On a Mac, what you drag stays closer to the pointer.** It shows about a hundredth of a second sooner than before.

### 🪟 Windows and Linux

- **Windows: web pages in Ghostex Flow no longer stay black after a start.**
- **Windows: panes settle as soon as your fingers leave the touchpad.** They could stand between two places for up to two seconds.
- **Windows: Alt+F4 closes the window** also from a terminal or a web page.
- **Windows: keys work in a Live page as soon as it opens.** Esc and Page Down did nothing until you clicked in the page, and Catch up's own keys stopped when it showed one.
- **Windows: unsent text comes along into a new chat in Classic.**
- **Windows: Restart server starts the server again.** It often only stopped it, from the tray and with `ghostex server restart`. On a Mac, the command could do the same.
- **Windows: Remote screen works where the graphics card can't be read,** such as in many virtual machines.
- **Windows: checking a Live page no longer counts as a failed Windows sign-in.** Many checks in a row could lock your account for ten minutes.
- **Windows: a crash report no longer opens terminal windows.**
- **Linux: Ghostex is ready right after it opens.** With many projects and chats, or few processor cores, it could say that it was busy for up to a few minutes, because its own server started late.
- **Linux: copy and paste no longer freeze Ghostex** while another app is slow to answer.
- **Linux: one Codex for all Native chats, as an early try.** A new switch in Settings > Agents > Codex, off at first. With it on, open Codex chats share one program and take much less memory; when that program stops, all of them stop and come back together.
- **Linux: closing or resizing a small window no longer freezes Ghostex** on NVIDIA cards.
- **Linux: diagrams show their labels on every computer.** Where the system's standard font isn't installed, as on a plain Ubuntu, the boxes stayed empty. The same goes for text you put on a screenshot, and for tables copied as a picture.
- **Linux: a Live page's window can be resized by its edges on GNOME.**
- **Linux: Escape and a click beside it close the share menu of a Live page,** and Escape no longer closes the page under it.
- **Linux: no more white flash when a Live page opens.** The page now shows once it is drawn.
- **Ubuntu 24.04: Ghostex can tell again whether a computer is free for work.** It said "low on memory".

### 🩹 Fixes and polish

- **Share link… opens on the screen you are on.** With Ghostex on a second screen its window came up in the middle of the main one. The remote screen window and a web page's sign-in window did the same.
- **A new user gets the new look on a computer that was a server first.** If the Ghostex server had run there before the app, the app took them for someone who updates and kept the old dark look and old views.
- **How Ghostex Works says where your answer goes:** straight to the agent that made the page. It also calls Ghostex AI by the name it has in the sidebar.
- **Text for the chat no longer goes into the terminal at the bottom** after you close Settings in Classic, thanks to @roypadina for reporting it.
- **A web page has the right size after you change your display's scale** or move the window to another monitor, with Windowless web views on.
- **Mac: Ghostex is listed once under Notifications in System Settings.**
- **Mac: a web page that crashes no longer takes Ghostex with it.**
- **Antigravity installed with mise or asdf shows its usage.**
- **Connectors come back by themselves** when a check at the start of a busy computer took too long.
- **Rare crashes are fixed** when you resize a terminal full of links or combined characters.
- **If OpenCode is open during the update,** its screen can open one row too high when it shows a hand or person emoji with a skin tone, such as ✌🏻. Make the window a little wider or narrower once and it is right again; no text is lost.
- **An agent's state no longer gets stuck** when Ghostex was busy saving at that moment.
- **A Codex chat shows its first answer at once** after it slept or moved to another project.
- **Changing the reasoning effort for this session works again** in terminal Codex chats on Codex 0.178 and newer, also after the first turn. When Codex applies a Default model or effort only to that chat, Ghostex says so instead of showing an error.
- **Work board: a card can be dropped on Not being worked on.**
- **Changes: Escape closes its open menu first.**
- **Gx Air opens the chat you were in.** Coming from Ghostex Flow, it opened the chat Classic had last.
- **Report a bug from the search.** Type "send bug", "report a bug" or "feedback" in Cmd+K (Ctrl+K on Windows and Linux), or in the phone's search, to open Send Bug / Feedback with AI. The search no longer shows a line for every computer that is offline.
- **macOS Permissions in Settings is called Permissions.**
- **Anonymous usage analytics count a little more about Achievements and Getting started:** opening Achievements, clicking a badge, sharing the full set, and finishing all the steps. Never any text. Turn analytics off in Settings > About.
- **The Inbox lists the newest first.** Pings, what is blocked, Review and Finished each go by time, on the computer and the phone. Secret requests and approvals still lead Pings.

## 14.3.0 - 2026-12-27

**Ghostex 14.3.0 is out.** Ghostex Flow puts your chats, terminals and pages side by side and is where new users start, one search finds everything on all your computers, the Inbox and Catch up are much quicker to work through, and there are new iPhone and Android apps.

### 🌊 Ghostex Flow

- **New users start in Ghostex Flow.** One window, every project its own strip, and your chats, terminals, web pages and files side by side in it. If you used Ghostex before, nothing changes by itself: you stay in Classic, and a short hello shows you Flow once. Switch any time with Classic and Flow in the rail on the left.
- **Flow has Classic's sidebar.** The lanes are gone. The same projects, groups, menus and dragging are in both windows. Click a chat to open it in its project's strip. A click on a project opens and closes its list, as in Classic. Closing a pane never closes its chat, and hiding a project closes nothing.
- **A click in the sidebar takes the place of your last chat,** so the strip no longer grows with every click. Option-click (Alt on Windows and Linux) opens a chat beside the one you are in, in Classic too. Popout, which that used to do, is in the chat's right-click menu.
- **Drag chats from the sidebar into Flow,** also several at once. Let go beside a pane, between two, or in the middle of one to make it a tab. On a message box it adds a link to the chat instead.
- **Swipe past many panes at once.** A swipe carries on as far as you throw it and settles softly. A short one still brings the next pane.
- **New pane is a small button at the top of every pane,** and its menu has everything Classic offers for the project: Files, Changes, VS Code, Canvas, Linear, Jira, GitHub and your other extensions. They keep running while you swipe past them.
- **The top of a pane matches Classic.** Your pinned controls, the context %, New pane, Fill the window and close are always in the same order, and the three dots hold the rest. Pin or unpin a control in one window and it changes in both. A middle click on a pane's bar closes it.
- **Files, Changes, the Board and Automate follow the chat you are in.** In a worktree's chat they show the worktree, and Commit, Push and Create PR stay in Flow.
- **Your Actions, Run in terminal, Annotate, Delayed Send, Saved Prompts, Dictation and notes work in Flow.** Run in terminal uses a terminal you have open and waiting before it opens a new one, and notes go to the chat beside them.
- **Nothing in Flow sends you to Classic any more.** Agents Hub, Usage, Storage and Media Gen open in its window, and Claude, Grok, Codex, Hermes, your pinned links and Claude cloud chats open beside your chats.
- **Links open as tabs of the same pane in Flow's browser,** right behind the page you are on. Open in default browser is a button right after the address.
- **Flow has its own page in Settings,** under Settings > Interface > Flow, with the keys that move around it. Under Power User Flags you can show Back and Forward buttons that go through every pane you were in.
- **Switching stands still.** A chat you come back to is at once where you left it, Home stays Home when nothing of it is open, another Space opens right after a new chat, and Back goes to the right pane after a restart.

### 🔎 One search for everything

- **Cmd+K (Ctrl+K on Windows and Linux) finds chats by their name or by what was said in them,** and your projects, files, Inbox, commands, settings and saved prompts, on every connected computer. Press Space to preview a chat. It lists your own chats and coordinators, never the workers they start. The phone's search works the same way.
- **The chats list names the computer before you type, too,** when a chat is on another one.
- **Settings search finds more,** with the words people really type, and it opens Storage.

### 📥 Inbox and Catch up

- **Every item in the Inbox is one line.** A request for permission says in a few words what it is about ("Run: git push"), with Allow and Deny on its line. Click the line for its card with all of it and every answer.
- **Allow and Deny work from the Inbox again.** In the full Inbox and on the phone, answering an agent that wanted to run a command said "Your answer didn't go through" in 14.2.0.
- **What finished has its own Catch up.** The main one goes through what needs you: Urgent first, then each project, suggestions last. Then it offers what finished, which you can also start from the play button beside it.
- **The buttons in Catch up stay in one spot,** the same five under every card, so you can press Seen again and again without moving the mouse. The arrow keys always work, and Next never approves or answers anything.
- **Undo stays while you catch up,** goes back step by step, and brings back every card. Done items can be opened again and restored, on every computer and the phone.
- **New items show up while you catch up,** marked New, and the item you are at stays where it is. Catch up goes on from there instead of going back to the top.
- **Clear or snooze whole sections at once.** Two check marks clear what finished, the clock on a heading snoozes everything under it, and Approve all in Review and Dismiss all are in the three dots. Each has Undo.
- **Live pages open at once in the Inbox.** While you read one, the next two get ready out of sight, also from another computer.
- **What Autopilot holds back comes to your Inbox.** The step stands first, under Urgent, for 30 minutes: **Allow it now**, or **Leave it out**. Before, it was refused and you had to find out yourself. Autopilot also no longer trips over words: a drawing or a note that mentions payments or a login goes through.
- **Agents suggest things as they finish, sorted by type:** Save time, Bug, Risk, Save usage, Clean up or Idea. They make no sound, the same thing is one line however often it came up, and one you dismiss doesn't come back. **Queue it** sends what you pick to the coordinator as one message once it isn't busy.
- **Inbox cards say what they ask.** A worker's last lines no longer become cards: its coordinator reads them and asks you only what is still open, in plain words with choices.
- **"After your approval" work starts only on a clear yes.** After No, Skip, "Not yet" or a yes with a condition it waits on one quiet card, **Work waits for your yes**.
- **An agent's request for a password or key comes first in Pings,** and has a Reply that writes back without giving it.
- **The pink dot goes when you answer from the Inbox or Catch up,** and cards you marked read leave it, on the computer and the phone.

### 📄 Live pages

- **Change an answer you already sent.** An answered page has **Take back answer** in its three dots. It opens again with everything you picked and wrote. Send it again and the agent hears what you changed.
- **Use people's answers on a page you shared.** Every question shows a letter for each person who answered. Click one to use that answer, or use all of someone's at once, with Undo.
- **Share links stay up until you end them.** A link comes back by itself at the same address after a restart, an update, sleep or a network change. Settings > Share Links shows when one is offline and why.
- **Export as PDF** is in an open page's three dots, under More. It prints the page with your answers and notes.
- **Sections have numbers,** so you can write "make 2.4 smaller". A new version of a page keeps them.
- **One calmer bar and floating buttons.** Submit and Ask for changes sit in line with the content, a page's row in the Inbox has the same menu as the page, and its theme is one button under More.
- **Opening a page outside closes it in Ghostex.** To keep both, turn on **Keep the page open in Ghostex too** under Power User Flags.
- **Make a Live page large with one click.** The new button between Hide and the X lets the page fill your screen, and a second click centers it over Ghostex. A double click on the page's top edge does the same.

### 💬 Chat

- **A new chat starts calmer and says where it starts.** The bar above its box shows the project, the folder or worktree, the branch and the computer. The starter suggestions are gone and the tip is one line.
- **Your first message stays in view when a chat starts in a new worktree,** and New worktree also counts when you change the project. If the worktree can't be made, your message comes back with the reason.
- **No message gets lost.** One sent while Claude Code or OpenCode was busy could vanish when the agent restarted, some stayed unsent in Claude's own input box, and a new chat could drop yours when the connection dropped. Now they wait and are sent once, or are back in your box.
- **You see every model change in the chat,** whoever made it, with a button to go back. And a model no longer changes by accident: Enter picks only one you reached with the arrow keys or by typing.
- **When Claude is busy, Ghostex tries again within seconds,** says when the next try comes, and all tries are one line. Before, native chats often waited 5 or 10 minutes.
- **A forked chat opens with everything said so far,** and **Fork from here** copies up to the message you picked, with every agent.
- **Moving a chat to another project asks once and has Undo.** Move to Project sits under More now.
- **Text no longer moves sideways.** The dot before a running reply is gone, and a step that ran something has its small arrow behind the words.
- **Replies from an Inbox card show only your words,** with a small chip saying what they answer.
- **The other ways to send open on a right-click of Send,** so the list no longer covers your text.
- **Bold text next to Chinese and Japanese punctuation shows as bold.**
- **A saved prompt no longer goes off line by line** in a terminal that had just been opened again.
- **Switching a new chat to another agent in its first seconds always starts the one you picked.**
- **A chat keeps the record of its earlier agents** whenever its settings change.

### 🎙️ Hey Ghostex and voice

- **Hey Ghostex knows which chat you mean.** Say a project's name, even when it's misheard, and it goes to that project's coordinator. Name nobody, and it goes to the chat your request clearly belongs to, with a countdown and Change. It never sends to a worker.
- **It sends in 5 seconds and gets out of your way,** counted from your last word. It took about 15 before. To get a sent message back, say "Hey Ghostex, undo".
- **Type to Hey Ghostex with a shortcut.** Press Cmd+Ctrl+D (Ctrl+Alt+D on Windows and Linux) in any app, type what you want and press Enter. Turn it on in Settings > Dictation > Hey Ghostex. On Linux it works on Hyprland and X11.
- **Point with arrows, lines, boxes and areas,** on one or several pictures in a message, which show the whole app you pointed at.
- **Pictures from agents stay as they are.** Agents sometimes blurred names in screenshots on their own. Now they leave them alone, also in chats that are already running. To have private things covered, turn on **Agents hide private things in pictures** in Settings > Broadcast Mode.
- **Close its pill, and turn it on again with one click** on the microphone in the rail on the left.
- **Voice calls say what is.** Asked who is waiting, the voice agent names every chat the pink dot counts, and no longer says "nothing is waiting" or "waiting for your approval" when that isn't so.

### 🧭 A calmer Ghostex

- **One question instead of Chill, Regular and Advanced.** "How often do you use agents in the terminal?" Rarely, Sometimes or Daily. With Rarely or Sometimes your agents are chats, and everything about running them in a terminal is out of sight. Terminals for your own commands stay for everyone. Change it in Settings > General.
- **Old terminal chats become chats.** With Rarely or Sometimes, a chat with Claude Code, Codex and the like that still runs in a terminal moves to Ghostex's chat once it is idle, with the whole conversation and what you had typed. Signing in and an agent's questions work there too.
- **Turn features off right from the three dots on the left.** Point at a row, click its x, then click the red x again. Nothing is deleted, and **Extensions** at the end of the menu turns each one on again.
- **Fewer things at once.** The sidebar shows one card at a time, agents show once they are installed, No project shows only when it has something in it, Hotkeys opens with the 25 most used, and the terminal's settings are on one page. Agents Hub is now in the three dots on the left, and Open and Commit are in the three dots above a chat, unless you pinned them. To put one back, point at its row there and press the pin.
- **Getting started, a card at the bottom of the sidebar,** takes you through six steps, from your first coordinator to your first review, and each earns a badge. What you did before is ticked already. The first setup is shorter, too.
- **Achievements: twenty badges for using Ghostex well.** Click one to see how to earn it and how far you are. They are in the three dots on the left under General, and on the phone in the ☰ menu under More. A new one shows for a few seconds, without a sound, and with all twenty you unlock twelve extras. The counts stay on your computers.
- **All Automations is hidden until it is ready.** Each project's own Automate view stays as it is, and what you scheduled keeps running.
- **A new browser page opens your project's GitHub page,** when it has one.
- **New session has a menu.** The arrow at its end lists Terminal, Coordinator, Browser and AI Adds a Project.
- **Project icons look nicer, and you can pick your own.** **Edit Project** in a project's menu changes the name and the icon: a letter, one of 59 icons or your own picture, on every computer and the phone.
- **Ask an agent for a project.** In Add Project, say which one you want, such as "Get the pricing site". It looks on your computers, then on GitHub, and adds it to the sidebar.
- **Menus and tabs behave the same everywhere.** A second click on a menu's button closes it, tabs in a strip all have the same width, a middle click closes any tab, and you can drag several selected chats at once.
- **Gx Air, a much simpler Ghostex, is here to try (beta).** Your projects and their coordinators on the left, one chat on the right, and five short pages of settings. Turn it on under Settings > Extensions > Beta, then pick **Switch to Gx Air** in the ☰ menu. **Switch to Gx Max** brings everything back as you left it. On the phone it is under Settings > General.

### 🖥️ Your computers

- **Pick your main computer, and all your computers can use each other.** Ghostex asks once, with one button for all of them, and a computer you connect later comes in by itself. Settings > Devices > Your computers has Change main computer.
- **Your computers reach each other without Tailscale.** When it is off or missing on one of them, Easy Connect takes over by itself. You can turn that off in Settings > Devices > Your computers. Easy Connect is also back sooner after sleep.
- **Pair your phone once and use all your computers.** Approve it on one, and it can open your chats on the others too. Remove it on any of them and it is out on all.
- **The PIN looks the same everywhere when you connect a computer or phone:** six characters, each in its own box, in the app, the browser, on the phone and in the terminal. If you still see words, it says which side to update.
- **The PIN for "use all your computers" comes from both sides.**
- **Your keys work on the computer you control.** In a remote screen from a Mac to Linux, ⌘ is Ctrl, and from Linux or Windows to a Mac, Ctrl is ⌘. Choose others under **Keys** in Settings > Devices > Remote screen. In full screen, shortcuts such as ⌘Tab and the Windows key go over too.
- **One clipboard for both computers** while a remote screen is open: text with its formatting, and pictures. What a password manager copied stays where it is. Turn off **Share the clipboard** there if you don't want it.
- **Alerts from a connected computer make their sound.** They were silent.
- **A computer is picked from one dropdown everywhere,** and Settings > Devices looks like the rest of Settings.

### 📱 New phone apps

- **Android no longer closes by itself** when a connection to a page on your computer ends.
- **Your chats show at once when you open the app,** and a sleeping chat opens about 2 seconds sooner.
- **On the iPhone, the widgets and the Live Activity show what every chat is doing,** and you can approve or deny a command right there.
- **Automations, reminders and Spaces are on the phone.** Create, edit and delete automations and Spaces, and cancel the reminders agents set.
- **The chat's ••• starts with two rows of tiles:** Rename, Files & Links, Side Chat and Attach, then Files, Changes, New Terminal and Find.
- **Set an agent's default model from the phone,** under Settings > Agents, from the same list as on the computer.
- **Large files from the iPhone survive a dropped connection.** A file over 10 MB to a Mac or Linux computer arrives whole or not at all, and goes on where it stopped.
- **Change Agent access from your phone.** Flip a computer's switch, or add or remove a computer. It waits until you press Approve in Ghostex on one of your computers.
- **Pictures from the Android keyboard paste into a Live page,** and scrolling no longer buzzes or opens a message's menu.
- **Broadcast mode covers the iPhone's Live Activity,** from its next update.

### ☁️ Agents, accounts and cloud boxes

- **Let a cloud box do the heavy work.** Your agent stays on this computer and runs its builds and tests on a box you connected. Turn on the Boost **Heavy work on a box** or pick **Cloud Box** in a new chat. A project's first box asks you, and all boxes together stop at $20 a day until you allow more.
- **Free boxes on your own computer or server,** with AgentBox in Settings > Cloud Boxes. It needs Docker.
- **Know when a Claude sign-in ends.** Settings > Accounts shows the day, and reminds you once, a week before. For computers without a screen, an account can have one long-lasting token, a single approval a year. Paste one you already have, also from the phone, or make a new one. Turn on **Take over when the sign-in ends** and your chats carry on with it when no other account can take them.
- **Sign in again works for threads on your other computers,** also from the Inbox and when you look at the chat from your phone.
- **Several Codex workspaces are several accounts.** Each one shows its own usage.
- **Neon Hub, a new agent.** It runs OpenCode on Neon's AI Gateway, on the computer and the phone. It is off at first: set the gateway up in OpenCode, then turn it on under Settings > Agents > More agents. We haven't tried it with the real gateway yet, so tell us what doesn't work, thanks to @TheOrcDev.
- **New Hermes chats start on the model in Hermes's own settings,** unless you picked one in Ghostex.
- **A model's info says how much it can hold,** where the agent tells.
- **Always allow everything in an app** is one button on a connector's approval card. Tools that delete, share, send, post or cost money still ask.
- **Every new coordinator is a Coordinator v2.** It takes in a finished report quietly, keeps every piece of work as an item, and puts what needs you in your Inbox. The Use Coordinator v2 switch is gone. One you already have keeps working as it is, with its chat, notes and work. To move it, click **Coordinator v2 is out!** above its message box.
- **Coordinators compact in under a second too.** Quick Compact writes their summary before it is needed.
- **Watch skips your own comments on other people's pull requests,** and read-only Codex threads read without asking each time.
- **Close Inactive and Sleep Inactive leave a coordinator alone** while one of its threads works or waits on you, thanks to @cagatay-io.

### 🪟 Windows, Linux and the browser

- **Windows: Ghostex no longer closes when you click while a timer runs out.**
- **Windows: text files stay as they were.** Files keeps a file's line ends and encoding when it saves, and text you type in PowerShell is readable on light themes.
- **Ghostex in the browser fits a narrow window,** runs most hotkeys, and shows Chinese, Japanese, Korean and Hebrew.
- **Linux: a Live page in a chat's Catch up is the page itself again,** to scroll and answer, not a picture of it.
- **Hotkeys on Windows and Linux are easier to read,** with even capitals and clear spacing.
- **Hotkeys with Shift and a number work on Linux,** such as Ctrl+Alt+Shift+1 to 9 for a project and Ctrl+Shift+1 to 5 for your project's actions.
- **A touchpad scrolls evenly on Wayland.** Two fingers counted as a mouse wheel there.

### 🩹 Fixes and polish

- **Ghostex stays light with many agents and thousands of closed chats.** While agents worked, it kept reading every chat again, gigabytes a minute with a few thousand of them. Now it looks only at what changed, which takes less of your processor and disk.
- **Storage works like any other app.** Right-click to pick something, Cmd or Ctrl click to select several. It also shows what Live pages take per project and deletes the ones no longer needed.
- **An open VS Code follows Ghostex's light or dark theme** and keeps your open files and unsaved text.
- **Terminals are readable in the light look,** also with a palette made for the dark one.
- **A new session in a hidden project brings back only that project.**
- **A new session no longer gets the same short ID as one in another project.** When two shared one, closing a session on your phone could end the wrong one, thanks to @cagatay-io.
- **Old chats no longer appear by themselves.** An agent that starts Import Chats has to ask you first.
- **The sidebar gets its width back** after the window was small, and the dots after your Spaces always fit.
- **A tooltip waits until you move the mouse,** so it no longer covers the button you just used.
- **Changes: files with a space in their name can be left out of a commit,** and the Commit row shows its numbers in green and red.
- **New session and Coordinator no longer pick Claude (cloud) for a project that isn't on GitHub.**
- **Opening a site from Dev servers no longer quits Ghostex** when Draw web pages in the window is on.

## 14.2.0 - 2026-12-25

**Ghostex 14.2.0 is out.** Keep one chat when you change its agent, project or computer, take a message back before the agent gets it, and clear what waits for you in every project from one Inbox.

### 📥 Inbox and Catch up

- **One Inbox for every project.** The sidebar has an Inbox row under New session, and the phone has it on a card above the bottom bar. It lists what waits for you and what finished, in every project and on every connected computer, with Urgent on top: what an agent has stopped for. Answer, allow or deny right there, with 5 seconds to undo. Mute a project, or pick which ones show; the pink number counts only what needs you.
- **Catch up on every project at once.** Press Catch up in the Inbox: it says how much waits, and you can leave projects out or pick a part, such as Quick answers. Then it all comes as cards beside the list, Urgent first and then project by project. A Live page grows out of its card and you answer it right there. Snooze and Reply are always in the same place, Undo takes the last step back, and Stop ends it whenever you want. It works on the phone too.
- **Handle everything without leaving Catch up.** Allow or deny a thread's command, snooze any item, reply to a finished page and mark all finished items read. Keys 1 to 4 pick an answer.
- **Your reply to an Inbox card shows in the chat right away.** Before, it took about 5 seconds.
- **Finished workers close by themselves.** Two hours after a coordinator's worker finishes, its chat closes. Anything it still needs from you goes to the Inbox first, and answering there opens the chat again with its history. Pinned chats, open questions, running jobs and work that isn't merged keep a chat open. Workers that had already finished before the update close the same way, a few at a time. Turn it off in Settings > Coordinators > Close finished workers.
- **Old Live pages leave your Inbox by themselves.** When the pull request a page asks about is merged, or its release is out, the page moves to Recent and says why. A page with answers you haven't submitted stays.
- **The same three-dot menu on everything in your Inbox,** also with a right-click, or a long press on the phone. Dismiss takes anything off your list without approving it, Snooze works on finished items too, and Mark as unread brings one back.
- **Questions ring when they should.** The first question after Ghostex starts rings, old ones from your other computers no longer ring again, and a coordinator's pink dot stays until you answer.

### 💬 Chat

- **One chat, whichever agent it's on.** Pick another agent's model and the same chat goes on with it: same row, same title, everything you both said still there. A line shows where it changed, like “Switched from Claude to Codex”. This also works for coordinators and their threads, GBots, Ghostex AI and Cloud Box chats.
- **Move a chat to another project or computer.** Click the pill above the chat box that names the project, then pick the project or the computer. The chat opens there with its history, unsent text, pictures and files. Your code stays where it is, and Ghostex says so when the branches differ.
- **Unsend a message.** Every message you send waits 5 seconds before the agent gets it. Click the arrow beside it, or press Esc or Ctrl+Z (Cmd+Z on a Mac), to get it back in the chat box with its pictures and files. Press Cmd+Enter (Ctrl+Enter on Windows and Linux) in the empty box to send it right away. Change the seconds or turn it off under Settings > Chat > Unsend. Answers to an agent's question still go right away.
- **Your text has the chat box's top line to itself.** The model, its effort and the buttons are always in the row below. The permission mode is now in the model list: click the model, then Mode.
- **A message that could not be sent is kept,** also after you close the chat or Ghostex. A closed chat you bring back still has what you were writing.
- **Chats no longer show the messages Ghostex sends to the agent by itself,** such as a coordinator's first instructions or “carry on” after a restart. Old chats are tidied too, and the agent still gets them.
- **The chat says when and why it was compacted automatically,** and how much smaller it got. Its ⋯ menu turns that off.
- **The chat says when Claude moves it to another model.** One line names both models.
- **When a safety check stops Claude, the chat asks you what to do.** Your message is back in the chat box, and Continue in a new chat goes on with a summary that leaves out the stopped part. It works on the phone too.
- **A sent message's card shows what was really sent,** also for older messages and for chats on your connected computers.
- **Resources counts only what waits for your answer,** so the number matches your Inbox. The newest is on top, and a search field filters the list.
- **Handoff / Export is now Export,** under More in a chat's menu. It saves the chat to a Markdown file.

### 📝 Live pages

- **Submit is always in reach.** On the computer it floats at the bottom right while you scroll. Skip all is gone, on the computer and the phone; a question you leave blank is still sent as skipped.
- **Send one card before the rest.** On a page with five or more questions, every card has Send this one, so the agent can start on it while the page stays open. You have five seconds to press Unsend, and Change lets you send something different later.
- **Ask for changes with the chat box you know.** Tag files, skills and agents, add pictures and files, or dictate. The page closes at once while your note goes out. If it can't be sent, the page comes back with what you wrote.
- **A shorter menu on open pages.** Star page, Export page, Import answers and a Light theme switch are under More.
- **A page's count tells your answers from its suggestions,** like “1 answered · 21 suggested”.
- **Every Live page in your Inbox opens,** also one reached through a link on another page.

### 🖥️ Connected computers

- **Agents know which of your computers are free.** Settings > Devices shows whether each one is in use or away. In Settings > Coordinators, choose for each computer when agents may start work there: Always, Only when I'm away or Never. Until you change it, they start on your other computers only while you're away.
- **Put two letters on a computer's icon.** With two Macs, set 14 on one and 16 on the other in Settings > Devices, and you can tell them apart everywhere.
- **Remote screen on the phone is rebuilt,** thanks to @suatkocar. Taps, right clicks, scrolling and dragging land where you mean them, the keyboard has the computer's own keys, and several devices can use the same screen at once.
- **Talk into your computer from your phone.** Turn on Phone microphone in Settings > Devices > Remote screen. On a Mac you install it once from the same place; Linux needs nothing, and Windows needs a virtual microphone such as VB-CABLE.
- **Use Freefall from your phone.** In an open Remote screen, type or say what you want done, watch each step and answer its questions. Freefall is now 0.3.1 and asks to be installed again once.
- **Lock a computer when you're done with its screen,** and choose under Clipboard on phones whether a phone may copy and paste. A device you allow can now always see and control the screen, so View only is gone.
- **A chat on another computer opens at once** with its saved messages, and catches up from there.
- **Chats on a computer with many projects are listed again** on your other computers.

### 🎙️ Dictation

- **Say “Hey Ghostex” from any app on your Mac.** Talk, circle things on your screen and end with “over”. Your words and a picture of each circle go to the chat or project you name. If it isn't clear who it is for, Ghostex asks and you say a name or click one. You have ten seconds to undo and send it elsewhere. Turn it on in Settings > Dictation; it needs Hex, and only your computer listens.
- **Setting up dictation takes one click.** Press Install Hex on the microphone or in Settings. One dialog downloads it, checks that it's the official one, gets its speech model and lets you try it.

### 🧪 Ghostex Flow (beta)

- **Try a second window beside the one you know, on macOS.** Turn on Ghostex Flow in Settings > Extensions, under Beta. It's off until you do. Two buttons at the top of the rail then switch between Classic, today's window, and Flow, and everything keeps running when you switch.
- **Every project is a lane.** Your chats, terminals and web pages stand side by side in it. Swipe sideways through a lane and up and down between lanes, and pinch out to see them all. Hold Option to do that from anywhere.
- **Every lane has its own colour,** and every chat has its three-dot menu at its top right.
- **Arrange the lanes your way.** Drag one lane onto another to work on both as one, or press New lane and tick the chats that fit. Your projects and groups in Classic stay as they are.
- **Put project views beside your chats.** Click New pane for Files, Changes, Board or Automate, and add more as tabs.
- **Give a Space its own accounts, connected apps and browser sign-ins.** Right-click a Space in Flow and choose Accounts and connectors.

### 🗂️ Sidebar and controls

- **Drag a chat wherever you want it.** Drop it on another project, or between two to give it a place of its own. Only its place changes: it keeps working in its own project, and Undo puts it back.
- **Home is the first Space.** Ghostex AI and chats without a project are there, so your other Spaces hold just your projects.
- **Keep your projects in reach with the sidebar closed.** Go to Settings > Sidebar > When the sidebar is closed and pick Keep a narrow column. It shows a tile for every project, with a dot on the ones that need you.
- **The accounts at the bottom of the sidebar are calmer.** The numbers line up, a used-up limit is red, and an account no computer is signed in to says “Sign in”.
- **Pick from a right-click menu with one key.** Common actions show a letter at the right, such as S for Snooze and R for Rename.
- **Hotkeys are small key icons everywhere,** instead of long names like Ctrl+Alt+Shift+Escape.
- **Go between Spaces without the sidebar.** Hold Cmd+Ctrl+Shift (Ctrl+Alt+Shift on Windows and Linux) and swipe sideways or turn the mouse wheel. Change the keys in Settings > Hotkeys > Swipe and scroll.
- **Many clicks show right away, also for a chat on another computer.** Pin, park, snooze, star or tag a chat, rename or remove a project, send or delete a waiting message, commit, or switch account. If it can't be done, it goes back to how it was and Ghostex says why.
- **A chat's row says what is happening to it:** Moving…, Going to sleep…, Being made… or Opening…
- **The sidebar opens and closes in one smooth motion.**

### ⚙️ Agents and settings

- **Ask an agent to change Ghostex for you.** “Turn on Session notes”, “start new Claude chats on Opus” or “close the projects I have not opened for a month” work in any chat. Bigger changes ask you first. Settings > Agent Permissions > Changes by agents lists every change, with Undo.
- **Broadcast mode and Devices have their own places in Settings.** Broadcast mode is under Interface and lists what it hides.
- **See everything macOS has to allow on one page** in Settings.
- **New Codex chats start on the model set in Codex's own settings,** and Codex from Arch's own package updates through pacman.
- **Ghostex asks what to do with limit resets that are about to expire.**
- **Run a chat on Agent 37.** Click Paste Key beside it in Settings > Cloud Boxes > Providers, then pick it in a new chat's Cloud Box menu.
- **Freefall uses newer models:** Haiku 5.5, and Gemini Live 1 for voice. Models you picked yourself stay.
- **A chat that waits for its limit to reset goes on when it does,** and a chat moved to another account after a limit carries on. More of Claude's and Codex's limit messages are recognized.
- **Antigravity chats follow your saved permission rules** and show a card at a usage limit.
- **New threads start on the account with the most room left.** Keep every account under is gone from Settings > Coordinators.

### 🌐 Browser and Files

- **Mute a Browser tab.** A tab that plays sound shows a speaker. Click it, or right-click the tab.
- **A Browser page that crashes or stays blank recovers.** A blank page is drawn again by itself, and a crashed one shows a card with Reload.
- **Browser history leaves out sign-in codes** that some sites put in the address.
- **On Windows, pages follow your own keyboard layout** with Draw web pages in the window on.
- **Attach files in the web app's chat box,** up to 32 MB each.
- **Add to Session Context is now Reference in Session** in Files, on the computer and the phone.

### 📱 On the phone

- **Settings are tidied up.** This phone holds what only changes the phone, Computer what belongs to a computer you pick once at the top. Rows are short, with an i that explains them, and every agent has its own page.
- **Searching the phone's Settings finds the computer's settings too,** and opens them there.
- **A new chat opens on your tap.** Type while the computer starts it. A message you send early goes out as soon as the chat is ready.
- **Close a project from your phone,** thanks to @cagatay-io. Hold it, choose Close Project and tap again to confirm. Its sessions keep running, and Recent Projects brings it back.
- **See the window a to-do is about.** When an agent on a Mac waits for you in another window, tapping the notification on your iPhone shows only that window, and you can open it live.

### 🩹 Fixes and polish

- **Ghostex no longer closes by itself right after it starts on a Mac.** It could happen when a web page opened at the same moment as the window.
- **An agent you go back to in the same chat remembers what it did before,** also when you pick its model in the list.
- **Switching the account of a Native Codex chat works again.**
- **OpenCode replies no longer freeze or lose text** every 45 seconds.
- **The second message you send to a new chat waits its turn** instead of going into the answer to the first one.
- **The chat keeps following the answer when two fingers only rest on the trackpad.**
- **You can type in a popped-out terminal after clicking it.**
- **History, Reload and Annotate keep working in the Browser after you change a setting.**
- **Show this tab in Broadcast mode uncovers only that tab,** and changing a sent answer sends your real text instead of the dots.
- **A Rovo Dev permission request shows as waiting for you,** thanks to @sraizada42.
- **On a Mac, Ghostex and macOS no longer keep adding and removing the session copy while agents work,** thanks to @suatkocar.
- **Fewer hangs.** Ghostex no longer waits on its server in several places, and a stuck helper no longer holds it up.
- **Your files and settings are safer.** Ghostex never saves over instructions, settings or unread changes it could not read in full, and never deletes a worktree with changes in it.

## 14.1.0 - 2026-12-23

**Ghostex 14.1.0 is out.** Add a computer once and it links up with all your others, write in a shorter chat box that stays put, and see your words while you dictate.

### 🖥️ Connected computers

- **Add a computer once and it reaches all your others.** In Settings > Devices, choose Add to mesh beside a computer, or leave Add it to your mesh on when you connect a new one. You approve it once. Every computer in the mesh needs Tailscale and this version of Ghostex.
- **One Agent access switch for each computer** decides whether its agents can read, message and start chats on the others. It never gives them files, a terminal or the screen. Remove from mesh cuts a computer off from all the others.
- **Download a file from a project on another computer.** Right-click it in Files and choose Download. It’s saved to your Downloads folder, and an existing file is never replaced.
- **A handoff to another computer brings its message along.** The new chat no longer opens empty.
- **Remote screen works on GNOME and KDE.** It asks for permission, then shows the screen instead of failing with “The screen helper failed”.
- **Remote screen is much smoother in 4K.** On a fast connection it shows up to 60 pictures a second. A Linux computer with an NVIDIA card uses the card, so sharing also takes less processor time.
- **Remote screen copes better with a bad connection.** When you watch a Linux computer from far away in a browser, on the phone or in the Mac or Windows app, a lost packet no longer holds up the picture, as long as the two can reach each other directly.
- **Fetch latest models works for a connected computer in Settings** and tells you why when it can’t.

### 💬 Chat

- **A shorter chat box that stays the same size when you scroll.** It’s one row until your message needs more, then grows up to about a third of the chat. While you write a long message, the Inbox above it folds to its bar.
- **Attach a file or folder is now the first row under •••** in the chat box, in place of the paperclip.
- **Agents answer in the chat unless you ask for a Live page**, also when the answer is long. Coordinators still send reports to your Inbox. This applies to chats you start or resume after the update.
- **“Compact before sending?” asks at a size that suits the agent.** For Claude that’s 367K tokens in a 1M chat instead of 200K. The card says why it asks and pauses while your pointer is on it. Change the size under Settings > Agents > Defaults > Offer to compact before sending.
- **Quick Compact is on by default for Claude and Codex.** The summary is written in the background, so compacting takes seconds. Each summary counts toward your plan’s usage. To turn it off, open Settings > Extensions and find Quick Compact.
- **A saved or declined secret leaves one line in the chat**, such as “Secret saved: SSH password”, and its card goes away on all your devices. The line never shows the secret.
- **Auto Sleep leaves a chat awake while it waits for your approval.**

### 🎙️ Dictation

- **See your words while you speak.** With Hex on your computer, they appear above the pill as you talk.
- **The text arrives sooner after you stop** with Hex and Superwhisper, most of all for long recordings.

### ⚙️ Models and agents

- **The reasoning list explains Claude’s levels.** High is marked Recommended, and Ultracode has its own description. In a coordinator, Max, Ultra and Ultracode are dimmed because it can’t use them.
- **Claude’s model list follows a Claude Code update.** Opening the model picker reads the list again, so the names match the version you have.
- **The chat shows the model Claude confirmed.** A typed `/model` changes the name only when Claude accepts it, and the line in the chat reads “Set model to Opus 5.6”.
- **Update an agent that needs your password without a terminal.** A small card asks for it when the agent was installed with pacman, apt or dnf. Ghostex uses it once and never saves it.
- **Background jobs such as chat names and commit messages use far fewer tokens.** Claude and Codex run them without your MCP servers, tools and skills. A long custom background command is no longer cut off.

### 🗂️ Spaces and sidebar

- **Use the first project’s icon for a Space.** Right-click the Space, choose Edit Space and pick First project’s icon under Icon.
- **Paste or drop a picture as a Space’s logo.** Copy an image or a screenshot from anywhere, also from another computer, and paste it in Edit Space with Uploaded logo picked.
- **Hide Space works for Spaces on your connected computers**, and so does moving one to a workspace.
- **A project no longer drops out of its Space after an update** when settings sync between your computers, thanks to @TheOrcDev.
- **Back and Forward remember an agent you open right after using them.**
- **The rail is calmer: six icons stay in view, and an arrow opens the rest.** They close again after you pick one or move away; the pin keeps them open. Right-click an icon and pick Keep in rail or Tuck away to choose what stays.
- **Rail tooltips show while the sidebar is hidden.** They used to appear underneath the sidebar that slides out.
- **Large project lists and bulk changes stay quick**, such as moving many projects or tags at once.

### 📱 On the phone

- **Broadcast mode hides keys, passwords, emails, addresses and home folders while you stream or record**, thanks to @TheOrcDev. It turns on by itself when a screen recording or mirroring starts, and off again when it stops, on iPhone and on Android 15 or later. You can also turn it on under Settings > Privacy & Analytics. It masks what you type in the chat box too.
- **Android shows your words while you dictate**, whichever engine your computer uses. This needs Android 13 or later. If the phone has no language pack yet, get it under Settings > Voice.
- **The terminal on Android is readable in the light theme.** It now uses the app’s terminal colors, so text is no longer white on white.
- **Videos on Live pages play on the phone**, also when the page came from another computer.
- **Ask for changes… opens its reply on iPhone** from an Inbox row’s menu.

### 🩹 Fixes and polish

- **Coordinator answer cards name their subject and quote your question**, so a card makes sense by itself.
- **Old crashes are no longer offered as new.** The crash window names the day it happened.
- **Windows Setup no longer fails with “Access is denied”** when a connection to another computer outlived the app.
- **Script extensions run on a newer JavaScript engine** that fixes security problems found in the old one.

## 14.0.0 - 2026-12-22

**Ghostex 14.0.0 is out.** Connect two computers with an encrypted backup route, queue follow-ups while an agent works and ask for changes to a Live page.

### 🖥️ Connected computers

- **Let two computers connect directly.** On your main computer, open Settings > Devices > Overview, select the two computers and choose Allow both ways. If they can’t reach each other directly, they can use an encrypted connection through the main computer. Agent access starts off on both.
- **Check the link in Devices.** See which route the pair is using and which computer needs attention. If a computer is offline when you remove a pair, Ghostex retries the removal when it reconnects.
- **Phone pairing points you to a computer that can approve the request.** If the approval card doesn’t appear on Linux the first time, Ghostex tries again.

### 💬 Chat and sessions

- **Queue follow-ups automatically while an agent works.** In Advanced experience, turn on Queue while working under Settings > Chat > Power User Flags, or Settings > Advanced > Chat on your phone. Send becomes a clock. Right-click it or hold it on your phone to choose Send now.
- **Project sessions now use Manual order by default.** Your first message moves a new session to the top of its project. It stays where you drag it after that. If you already picked a sort order, Ghostex keeps it.
- **Snooze for an hour, a day or indefinitely.** Choose Custom to set a duration or pick the date and time you want the item back. Snoozed Inbox rows show when they’ll return or say “Indefinitely” beside the buttons.
- **Copy the agent’s own session ID** from the chat or sidebar Copy menu. The menu now names each item, so you can tell the Ghostex session ID from the agent’s ID and the link to the chat.
- **Switch to Terminal-based works before the first message** in a Claude chat and when the agent failed to start. Open Terminal View to see the agent’s terminal.
- **Grok keeps what you’ve typed in the terminal** when a report arrives before you’ve sent your message.

### 🧭 Coordinators and Inbox

- **Answer a thread’s question in the coordinator’s Inbox.** The coordinator sees it straight away. If the thread is still waiting a minute later, you’ll find the question and its choices under Pings.
- **Catch up starts with Pings, then moves to Finished.** On a wide screen, click any item in the list beside the card to jump to it. Expand Done to revisit items you’ve handled.
- **See how long ago work finished** beside each title in Finished. On the phone, long Inbox titles leave room for the time and count.
- **Ask for changes to a Live page** and send a note with the choices you’ve made so far. Chat shows your note and a link to the page. If you withdraw a page, you have 10 seconds to undo it.
- **See your Live page answers as a checklist in Chat.** It starts collapsed. Expand it to see the original questions and the answers you chose or typed. In Quiet View, use the arrow to reopen the page.
- **Coordinator chats hide Links by default** on the computer and phone, including linked work in sidebar rows and menus. To bring them back, choose Advanced in Settings > Experience and turn on Show links on coordinator sessions under Sidebar > Power User Flags.
- **Answer a repeated request for a secret once.** If the same thread asks again, Ghostex reuses the open card or a valid answer saved within the last hour.
- **Send a review from an extension panel.** If you allow Send to a coordinator on click, choose Send review to send the exact text shown to the project’s coordinator. Your draft stays untouched.

### ⚙️ Models and agents

- **New chats follow the latest stable version of your saved model by default.** If your agent offers Opus 5.6 and you saved Opus 5.5, your next chat starts on 5.6. Resumed chats keep their model. To opt out, turn off Follow new model versions under Settings > Agents > Defaults.
- **Claude in Chrome is on by default** in supported local Claude Code chats. The browser tools work when Chrome is running with the extension. To turn them off on this computer, choose Advanced in Settings > Experience and open Settings > Agents > Claude Code.
- **Choose Claude Opus 5.6 or Sonnet 5.6.** When you type `/model sonnet` or another shortcut, the chat box shows the version Claude confirms. You can use Fetch latest models even on short lists, including chats that run through a hub.
- **See which version of Opus or Sonnet a hub uses.** The model list and the chat box show the version when Claude Code supplies it.
- **Open custom ACP agents in Chat.** When two models share a name, their descriptions help you tell them apart.
- **Move an Any ACP draft to another project with its model and effort.** If the move fails, your draft stays in the original project.
- **Shared agent settings save faster** and keep your changes when you pin a project at the same time.
- **Adding Antigravity on Ubuntu waits for the keyring** before telling you that you’re signed out.
- **A long stream of notifications can no longer keep the Rovo Dev hook waiting indefinitely**, thanks to @sraizada42.

### 📱 On the phone

- **Scroll slowly through a chat on Android** without opening the message menu. Hold still on a word to select it.
- **Edit image pills in a multiline draft on Android** without the chat box losing lines or crashing.

### 🪟 Desktop controls and Docs

- **Read Docs with the same summaries, numbered steps, tips and warnings as on ghostex.dev.** The “On this page” list follows you as you scroll. Bold text displays correctly on Linux.
- **Find Undo beside the action you took.** Short notices now appear near the chat or sidebar item they refer to, with a coloured dot and a text button for Undo.
- **Find updates under the down arrow in the top bar.** A dot marks a Ghostex update. The number beside it counts agent and tool updates.
- **Click a rail or sidebar menu button again** to close its menu.
- **Close an empty popped-out side panel** with the × in its title bar.
- **The built-in browser now uses Chromium 158.0.8127.108.**

### 🖱️ Linux and macOS

- **On Linux, the pointer changes size with the display scale** while Ghostex runs on X11 or XWayland.
- **Find Close buttons in Settings search on macOS** at every Experience level. Choose Left or Right to move the window controls.
- **Pasting with Cmd+V in the Code view’s terminal on macOS** no longer inserts the text twice.

## 13.10.1 - 2026-12-21

**Ghostex 13.10.1 is out.** Open Live pages from linked computers, manage skills in one library and search the guide offline.

### 🖥️ Linked computers

- **Open and answer Live pages from a linked computer.** Your answers and queued replies go back to the computer that shared the page.
- **Reply to a coordinator or choose an answer on its card** even when the coordinator runs on another computer.
- **See the project and computer in chat.** The monitor button opens setup, and the sidebar no longer shows a warning just because you’re using a link.
- **Drag a linked chat into another chat** to mention it, or choose Copy Reference from its menu.
- **Mac builds you run from source can install VS Code for Linux projects** on a linked computer.
- **Keep Remote screen available with the Mac lid closed.** Enable Prevent lid-close sleep under Settings > Power & Sleep > Power User Flags and start Keep Awake before closing the lid. Keeping the display awake uses more battery and can delay automatic locking.

### 📚 Skills and apps

- **Find instructions and skills in one Agents Hub library.** Project skills come first. Open a skill to see which agents use it, compare copies or edit its files.
- **Choose Manage skills from chat or the terminal.** Search skills.sh, paste a GitHub link or write a skill of your own. On your phone, open Settings > Agents Hub.
- **Settings > Connectors shows what needs attention first.** Open an app to see which agents can use it, or open an agent to see its built-in and shared apps. Choose Connect app to add one from your computer or phone.
- **Read and search Docs offline** after the first download. The guide opens inside Ghostex and checks for updates in the background.

### 💬 Chat and Inbox

- **Open Claude usage to refresh your limits** across linked computers. The popup shows how much you have left, just like the meter.
- **GPT model names are shorter** in chat and the model picker.
- **Native Codex workers wait for the final answer before reporting back.** A pause after a progress message no longer makes the lead miss a marked report.
- **Ghostex can resume Rovo Dev chats** after you close them, thanks to @sraizada42.
- **Inbox titles have more room.** Status labels stay clear of the title on desktop and web. On the phone, Inbox titles and Connections descriptions use the full card width.
- **Undo stays clear of the chat controls** when you close a session, even with the chat box expanded.

### 📱 On the phone

- **Routine phone updates can install automatically** when you return after at least 30 minutes away. It waits if you have a draft, an open form or a reply in progress. Urgent updates still show an Update button.
- **The bottom bar stays in place** while your phone connects to a computer.
- **Type + to find agents in the current project.** Tap the project name beside Agents to switch projects, or choose All projects to see agents grouped by project.
- **Switch computers in Choose a project** with a compact menu. You can still search projects while a computer is offline.
- **Headers and buttons stay clear of camera cutouts and gesture bars** when you open a panel, preview or dialog.
- **Find settings by section in the Control panel.** Open Thread rules to add, edit or remove a rule.
- **Android keeps Changes visible when you retry a large branch comparison.** Browse large changes in smaller pieces without losing the navigation buttons.

### 📁 Local files

- **Ghostex uses your computer’s standard app folders** for new files such as drawings and saved searches. Existing files stay available without moving an open profile.

## 13.10.0 - 2026-12-21

**Ghostex 13.10.0 is out.** Attach a secret without typing it into a message, start chats on linked computers, and see your latest Claude limits across devices.

### 💬 Chat

- **Attach a secret from the chat box.** On your computer or phone, a private file appears beside your message. Its contents stay out of the draft and chat export.
- **New chats show the model that actually started.** If Ghostex is still checking, the picker waits to show a model name.
- **Answered requests take up less space.** Approvals turn into short rows like other reports, and extra gaps around thoughts are gone.
- **Expanding the chat box keeps older messages above it.** You won’t see or accidentally click a message through the box.
- **Skip permissions now covers Codex tool requests.** You won’t have to approve those calls again when this mode is on.
- **Find Codex startup warnings in Settings > Connectors.** If an MCP server fails to start, you can check it there without a warning interrupting your chat.
- **Screenshot approvals can cover one project folder.** Allow new PNG files there when an agent checks a Live page. Replacing an existing file still needs separate permission.

### 📥 Inbox

- **Long text and code wrap in cards by default.** Your chat wrap setting stays the same.
- **Replies and Live page answers show up right away.** The bell and unread counts update with them. If sending fails, you can recover your draft.

### 🖥️ Linked computers

- **Choose a linked computer in New Session.** Linked computers also appear in the sidebar, and sending a message to a busy computer gives it more time to answer.
- **Set Agent access for each computer.** Open its menu in Devices. If you choose Off, Ghostex remembers it.
- **Claude Swap shows the latest limits from your connected computers.** Check them on your computer or phone without moving your sign-in.
- **Remote screen accepts your answer on the sharing computer.** Requests from an earlier round of sharing expire, thanks to @suatkocar.
- **One window guides you through Mac screen permissions.** Approved viewers can reconnect when the permissions are ready.

### 🎨 Settings and appearance

- **The Experience preview stays beside the controls** and shrinks to fit smaller windows.
- **Settings search puts available options first.** Matches from extensions you don’t have are grouped below them.
- **New Session tips use the same background as the chat box.**

### 📱 On the phone

- **Recent Projects opens with up to 30 entries.** Open the full list to load older projects without slowing down the initial connection.
- **iPhone keeps the connection open longer** while chat finishes reconnecting. We also fixed a crash when the chat layout kept resizing.
- **Open screen points you to the right settings** on your phone or computer and gives you a shortcut back to Connection, thanks to @suatkocar.

### 🛠️ Desktop fixes

- **Mac page previews pause while you’re idle** so the display can sleep.
- **Windows fixes a crash while typing** when Ghostex puts a hidden page to sleep.
- **Antigravity usage works on Linux computers without a desktop.** Switching accounts also clears readings that can’t be matched to the current account.
- **Codex Swap checks that Linux terminals are restored**, thanks to @Yuanpeng-Li.
- **Rovo Dev finds shared skills again.** Agents Hub also lists skills from the older Rovo Dev CLI, thanks to @sraizada42.

## 13.9.0 - 2026-12-20

**Ghostex 13.9.0 is out.** Ghostex tools work again in Native Codex chats on Linux. You can also set how loud notifications sound on your computer.

### 🐧 Codex on Linux

- **Codex can use Ghostex tools again.** If a chat you started before updating still says “Unknown gxserver command”, start a new Native Codex chat.

### 🔊 Notification sounds

- **Set the volume in Settings > Notifications.** Sounds start at 30% on Mac, Windows and Linux. Press Play to hear how loud they’ll be.

### 📂 Project groups

- **Removing a project from a group now syncs correctly when both computers have a copy.** The project stays out of the group after the next sync.

### 👤 Codex accounts and models

- **The Codex Swap dashboard updates when your main login changes.** Separate labels show which account is signed in and which one new chats use by default.
- **Coordinator thread rules list all available Codex models.** You can choose GPT 6.2 Sol even when a newer model is the default.

### 💬 Chat

- **Choose a default agent in Settings > Agents.** New chats on your computer and phone use it unless you picked another agent for that project. Leave it unset to keep using the last agent you picked.
- **The sidebar badge counts only messages you queued.** Automatic messages no longer inflate the count, and the 99+ badge stays clear of the chat icon and title.
- **The model picker opens right away in New Session.** You can choose a model on your computer or phone while the chat loads.
- **The model picker stays in place when you choose reasoning effort.** The list opens on the right by default and switches to the left if opening on the right would move the picker.
- **Interrupting Antigravity clears “Thinking” again.** You can send a follow-up while Antigravity works, stop it, and start a new message without getting stuck.
- **Antigravity on Linux explains when usage is unavailable.** Ghostex tells you when it can’t read usage because Antigravity keeps your login in a file.

### 🖥️ Tray menu

- **The tray menu is shorter on Mac, Linux and Windows.** Chats that need you come first. Open a computer to see its projects, or use the “more” rows to find the rest.
- **Long names end in “…” so the menu stays narrow.** On Omarchy, point at a name to see it in full and scroll to reach the bottom of long menus.

### 🧩 Extensions

- **Right-clicking a row in the right panel opens its menu there.** The menu stays beside the row, even near the edge of the window.

### 🍎 Remote screen on Mac

- **macOS asks to let GhostexScreen record your screen.** When you set up Remote screen, the permission request now names the helper that shares your screen.

### 📱 Android

- **Show only chats that need you in the ongoing notification.** In Settings > Notifications, set Ongoing notification to Needs you only. Your other alerts keep their own settings.

## 13.8.0 - 2026-12-19

**Ghostex 13.8.0 is out.** The new Media Gen makes images and video from one place with the models you choose, the Ghostex docs open in a window with search and Ask Ghostex AI, settings can be set once on your main computer, Native Codex chats use Ghostex through tools, coordinator chats are much quieter, your computer stays awake while Ghostex is open, and Windows no longer freezes every few minutes.

### 🎨 Media Gen

- **Make images, edit them and make video from one place.** Open Media Gen on the left rail to see everything you or your agents made and to make something new, or ask any agent for a picture or a clip in its chat. On the computer and the phone.
- **Use the plans you already pay for, or your own API keys.** Antigravity and Codex make images as part of your plan. OpenRouter, Google AI Studio and fal.ai work with a key you add in Settings > Media Gen, and agents never see your keys.
- **Pick a main model and a second one to fall back on** for images, edits and video. If you haven't picked one yet, Ghostex asks in the chat and remembers your answer. For video it shows the models with their prices each time.
- **Nothing expensive runs by surprise.** Ghostex asks first when one paid call is estimated above $0.25 or the day's total would pass $5. Change both in Settings > Media Gen.
- **One setup and one gallery for all your computers.** Keys, models, spending and the gallery live on your main computer, and your other computers and phone use them.
- **Two new Boosts, Image Gen and Video Gen:** type `*` in the message box and pick one.

### 📖 Docs

- **The Ghostex docs open in a window of their own** from the new Docs button (the book) at the foot of the rail. One box searches them as you type, and Ask Ghostex AI answers your question from the docs and opens the part that explains it.
- **Agents and terminals can read them too** with `ghostex docs`.

### 🖥️ Your computers and settings

- **Set things once on your main computer.** A new install starts with every Sync switch on. On an existing one, Settings > Sync offers Set things once, one time. Autopilot's settings can follow your main computer too.
- **A setting that follows your main computer shows a small computer icon**, with one line at the top of the page naming that computer. While it is offline those settings are read-only. Settings > Sync > Backup > Restore brings back what a computer had before it started following.
- **Change another computer's settings from here:** the Editing settings for picker is now on Coordinators, Background model, Permissions, Secrets, Autopilot, Browser Use and Computer Use as well. You can lower another computer's permission level from here; raising it still happens on that computer or its paired phone.
- **Copy from your main computer** in Settings > Coordinators shows what would change first, then offers Undo. On the computer and the phone.
- **New chats on a project of another computer offer that computer's own agents**, and when one isn't installed there, Install puts it on that computer.

### 🧭 Coordinators and Leads

- **Coordinator chats are much quieter.** Ghostex's own messages to a coordinator and its "ok" replies no longer show in the chat or mark it unread. Decisions, results and questions stay in your Inbox.
- **Type `/skill-name` in a version 2 coordinator's chat** and it starts a thread that runs that skill.
- **The new Lead Boost turns a chat into a hands-on lead:** you keep talking in that chat while it starts other agents with `ghostex lead`, and their results, questions and pages come back to it. Its workers sit folded under it in the sidebar, on the computer and the phone.
- **Codex threads started by a coordinator or a lead stay out of the Codex app's sidebar.** Ghostex still finds them everywhere.
- **Every standing rule gets its confirmation card**, long ones too. A rule stuck on Pending confirm gets its card when you open the Control panel.
- **OpenCode threads run on the model the coordinator picked.**
- **A lead gets a marked report** even when a background task starts another reply right after it.

### 💬 Chat and agents

- **Native Codex chats use Ghostex through tools.** Showing you a page, asking you something or asking for a key runs at once. Messaging or starting another agent shows a card with Approve, Always allow in this project and Deny. A chat on Skip permissions doesn't ask.
- **Codex in a terminal runs a short list of everyday Ghostex commands without asking**, such as showing a page, adding a to-do or reading another agent's chat, and asks before the others.
- **Rovo Dev runs through Atlassian's new Rovo CLI** unless you set your own command, and Ghostex keeps your own Rovo hooks when it adds its own, thanks to @sraizada42.
- **The Codex skills list shows only the skills Codex loads.**
- **Native chats you never picked a permission level for follow the project's or computer's level**, so Skip permissions also covers older Native Antigravity chats from their next start.
- **After an agent update, only chats whose agent is running restart, two at a time.** Before, an update could wake hundreds of old chats at once.
- **A background task that ends while Claude is replying shows as finished** instead of running.
- **`#123` next to another repository's name opens that repository's issue**, not your project's.
- **Dropping a session from the sidebar on a chat box adds it to your message again.**

### 🔑 Accounts and updates

- **A Claude account you reconnect works again right away.** An old refusal in the chat no longer turns it off, and an account Claude does refuse now says so.
- **Threads start on your new Claude login** even while another Claude on the computer still holds the old one.
- **Claude Swap updates again** when the tool that installed it is gone, and Settings > Updates says what to do when Ghostex can't update it.

### 📥 Inbox

- **Keys for Catch up and the Inbox:** O opens the link, R replies, D shows details and S snoozes. Hover a button to see its key, and change them in Settings > Hotkeys.
- **The Inbox stays open until you fold it**, and says All caught up when nothing is left.
- **Each item in an Inbox row's menu says what it does when you point at it.**

### 🧩 Sidebar, rail and extensions

- **Keep an extension's panel below your projects:** right-click its button at the top of the sidebar and choose Show Below Projects. Drag the line to resize it, or click its title to fold it.
- **The rail's ⋯ menu is sorted into sections.** Theme comes first, and Extensions, Dev servers, Resources and Storage are now in it.
- **Experimental is called Beta now**, and Staff picks in Settings > Extensions lists 17 more features that are off until you turn them on. Nothing you turned on or off changes.
- **The Browser's Profile button shows whose sign-ins a tab uses** when the project is on another computer or in another workspace.
- **For extension makers:** a panel can put a badge on its button and hand a task to the project's coordinator, and sessions say how many questions or approvals they wait on.

### 🎥 Broadcast mode

- **More is hidden while you stream:** secrets in commands such as `--password` and `--api-key`, values split by text formatting, and what you type in the chat box, thanks to @TheOrcDev.
- **Choose whether Broadcast mode turns on by itself** in Settings > Accounts > Privacy. Click the red Broadcasting pill to turn it off for now, or to also stop it from turning on by itself.

### 📡 Remote screen

- **Sharper text while you scroll.** Pick Sharp, Balanced or Smooth under Picture while things move, in the screen window's top bar or in Settings > Devices > Remote screen.
- **Mac: the notice about control goes away by itself** a few seconds after you allow Accessibility, on the computer and the phone, and the Keys and Displays menus open at their button.
- **Mac: a permission you just allowed shows right away** in Settings and on your other devices, and the screen then opens without restarting Ghostex.
- **Linux: opening the screen from another device no longer closes other apps' windows** on Hyprland and Sway.

### 🔋 Staying awake

- **Your computer stays awake while Ghostex is open,** even with nothing running, so your phone and other computers can always reach it. The screen still turns off and locks as usual, and closing a laptop's lid still puts it to sleep. A laptop on battery stays awake too. Turn it off in Settings > Power & Sleep > Always keep this computer awake.
- **Keep the screen from locking** is a new switch next to it, off until you turn it on. Both work on macOS, Windows and Linux.

### 🪟 Windows and Linux

- **Windows with WSL: the window no longer freezes for several seconds every 5 minutes.**
- **Windows: menus, lists and hover cards show all their text** on a second monitor with a different scale.
- **Windows: Resources and `ghostex resources` show real CPU use** from the first look.
- **Dictation opens Hex by itself on Windows and Linux**, as it did on the Mac. If Hex isn't ready, the recording waits and is typed in once it is, and Play works in Past recordings.

### 🩹 Fixes and polish

- **Next Session and Previous Session keep moving** when the open chat is hidden under a folded coordinator.
- **Many texts in Settings, menus and Help now name the right place**, after a full check against the docs.
- **Ghostex's anonymous usage statistics now count which built-in Boosts are used.** Boosts you made yourself are never counted.

## 13.7.0 - 2026-12-18

**Ghostex 13.7.0 is out.** Remote screen now works on Linux and Windows and plays the other computer's sound, Settings > Devices is redesigned with 4-character PINs, Resources shows what really uses your memory, long Native chats can compact in the background, and Ghostex AI can move to another agent from its chat.

### 🖥️ Remote screen

- **Linux and Windows computers can share their screen.** The part that shares the screen was missing from every Linux and Windows download, so viewing those computers always failed. It is now in all of them: deb, rpm, AppImage, the tarball, the AUR package and both Windows installers.
- **Hear the computer you view.** Click the speaker in the screen window's top bar and set the volume beside it; on the phone it is at the bottom right. Sound starts off, your choice is remembered on each device, and nothing is captured while nobody listens. To never share sound, turn off Settings > Devices > Remote screen > Sound on that computer.
- **The screen window has a top bar for everything:** how fast the computer answers, copy a screenshot, view only, send keys, actual size, displays, files, sound and full screen. Displays, files and full screen are new on Linux, and files open in a column beside the screen.
- **Sending files over 1 MB to the other computer works.**
- **A screen that can't open says why and what to do on that computer**, and so does one you can see but not control. Copy fix steps copies the steps and details for an agent on that computer or for Send Bug / Feedback.
- **Mac: turning Remote screen on asks for the two permissions it needs.** While one is off, Settings > Devices > Remote screen has a button that opens the right System Settings page, and your other devices show what that Mac still needs.
- **Open a computer's screen from a chat that runs on it:** the monitor button above the chat box, right after the project and branch, on the computer and the phone.

### 🌐 Devices

- **Settings > Devices is redesigned in plain words.** Pick a computer to see its connections with your other computers, each with an On/Off switch and Connect both ways. The technical checks show only when a connection fails.
- **Three ways to connect two computers:** drag one onto the other in the picture, use the switches on a computer's card, or press Connect devices and pick both.
- **Linking two computers you already manage needs no approval on either of them**, and works while the Ghostex app is closed there. Only a computer with an older Ghostex, or a Windows PC added over SSH, asks once first.
- **Pairing uses a 4-character PIN** instead of matching words, when both devices run this version. A code lasts 3 minutes, and after three tries in 15 minutes or three refusals pairing stops for 15 minutes. Older phones and computers keep using words.
- **This computer, Remote screen, Tailscale and Advanced are always open** in Settings > Devices, so there is nothing to unfold.

### 📊 Resources and memory

- **Resources shows real memory use.** Shared memory is counted once, builds are listed apart from the agent that started them, and you can sort by heaviest or by project, for this computer or a connected one.
- **Free memory from the list:** Sleep idle, Sleep one session, Restart a bloated agent, or Ask an agent… in the ⋯ menu. On the Mac and Linux you can also stop a build, and on Linux clean safe files out of /tmp when it lives in memory.
- **Memory warnings are calmer.** With Low memory and disk warnings on (Settings > Extensions > Experimental), short spikes are ignored, the notice stays in the sidebar at first, and the bell and your phone ring only when memory is critical or has been tight for 5 minutes. Click Memory low to open Resources, or snooze it for 2 hours.

### 💬 Chat

- **Background compaction (experimental):** long Native Claude and Codex chats write their summary in the background, so compacting takes seconds instead of a minute or more. Turn it on in Settings > Extensions > Experimental > Background compaction. Each summary counts toward your plan's usage, even one that is never needed.
- **Move Ghostex AI to another agent** from its Change Agent menu, by picking another agent's model in its chat, or with `ghostex chief` in a terminal outside Ghostex. Its memory and threads come along, and when it can't move it says why. On the computer and the phone.
- **When an agent closes again within ten minutes of being restarted, the chat says so and shows Restart.** Your message waits and goes out after the restart.
- **An expired Claude login shows as Sign-in needed**, and a chat that can't start because of it says Claude Code is signed out. Signing in again restarts the chats it had stopped.

### 🧭 Coordinators

- **A worker thread that needs a password or key asks in the coordinator's chat**, so you answer there instead of opening the thread. The thread shows a lock while it waits.
- **Coordinators can read a screenshot you send at a size that costs fewer tokens** to pick the right thread, and the thread still gets your original (`ghostex image peek`).
- **Coordinators still on version 1 are no longer woken** just to read updated instructions.

### 🐧 Linux and Windows

- **Linux: Ghostex no longer crashes when the display server stops** during a keyboard layout change, and it says why when it can't open because the display doesn't answer.
- **Linux: web pages that use WebAssembly no longer crash** when they hit a memory error.
- **Windows: the window no longer skips repaints** while a web page closes or a menu opens.

### 📱 On the phone

- **The app no longer closes by itself on a chat** when the chat box and the messages kept resizing each other (seen on Android since 13.6.0).
- **Computers are no longer marked slow to respond** just because the phone was asleep or had only now reconnected, and the mark goes away once they answer well again.
- **Memory low opens that computer's Resources**, with the same actions and a 2-hour snooze.
- **Remote screen:** the reason and fix steps when a screen doesn't open, what a Mac still has to allow, and the monitor button in the chat.
- **Pairing with a 4-character PIN**, and device checks in plain words.
- **A worker thread waiting for a password or key shows a lock** and opens its card.

### 🩹 Fixes and polish

- **A notification stays unread while nobody is at the computer**, even when its chat is open there, so your phone still shows it.
- **With Draw web pages in the window on, menus and panels open above an open dialog** instead of hidden behind it.
- **With Draw web pages in the window on, sites see your real screen size**, so Cloudflare's "verify you are human" check no longer fails because of it.
- **Restart Now under Draw web pages in the window restarts Ghostex.**
- **The collapsed sidebar stays shut while you use a menu from the rail.**
- **A popped-out side panel or browser tab has the same background as the docked one** instead of a much brighter one.
- **Canvas says why it is off**: it is only for projects on this computer.
- **The card that asks for a GitHub star** shows once, from the second time you open Ghostex, instead of after a few messages.
- **Mac: no more "Google Chrome quit unexpectedly" popups** when a Codex agent makes a page for you, and the page reaches the chat.
- **When two copies of Ghostex use the same port**, the message names the other copy, its version and its process number, so you know what to close.

## 13.6.0 - 2026-12-17

**Ghostex 13.6.0 is out.** Broadcast mode hides what is private on screen while you stream, any two of your computers can be linked from a third, PR Watch can pick the right chat by itself, menus open inside the window with Draw web pages in the window on, the new Storage and Freefall extensions, and a lighter Ghostex again.

### 🎥 Broadcast mode

- **Broadcast mode hides what is private on screen while you stream, record or take screenshots** (it was Screenshot mode). Emails, keys and tokens, IP addresses, hosts, pairing codes, account names and your home folder are masked in chats, terminals, Files, Changes, Settings, Inbox, menus, tooltips and Live pages, and web pages stay covered until you press Show this tab. Agents still get the real text and Copy copies it. Turn it on in Settings > Accounts > Privacy > Broadcast privacy, with Toggle Broadcast Mode in the command palette, the tray, or `ghostex broadcast on`; a red Broadcasting pill in the header turns it off, thanks to @TheOrcDev.
- **It turns on by itself while you share this computer's screen** or your phone records or mirrors its screen, and syncs to your other computers, thanks to @TheOrcDev.
- **Allowed Browser tabs are masked too**: once you show a tab, private text on the page is drawn as dots, and it comes back exactly when Broadcast mode is off, thanks to @TheOrcDev.

### 🌐 Devices and remote computers

- **Link any two of your computers from a third.** In Settings > Devices, Connect to… on one computer and pick another: Link these computers (or Connect both ways) now works for any two computers this app reaches, including computers it reaches over SSH. A computer that has not let this app manage it says where to approve that once.
- **Browser tabs in a remote project stay signed in** across app restarts and dropped connections, and two windows share one connection to that computer.
- **Pick the computer in Settings > Voice Agent**, as in Dictation: its provider, key, voice, speed, language and call settings are read and saved on that computer, so a computer without the app can use the voice agent too. Polish joins the call languages.
- **Remote screen works on Macs installed from the download, Homebrew or an update.** The screen helper was missing from those installs.
- **A chat says Can't reach and the computer's name instead of calling it offline** when this computer can't get there, with Retry and what to check: both computers on and online, and Tailscale or your VPN running on both. A computer whose sign-in or pairing failed says Can't connect instead. On the computer, the web and the phone.
- **Connections over Easy Connect no longer drop every few seconds** when a second Ghostex started by mistake kept its own connection.

### 🔔 Notices and notifications

- **Low memory and disk warnings, off by default:** turn them on for a computer in Settings > Extensions > Experimental > Low memory and disk warnings, and when it runs low it gets a notice at the bottom of the sidebar and a notification on the computer and the phone. Click the notice to start a chat in that computer's No project with a fix message ready to send; × hides it until there is room again.
- **Notification cards drop their Show full text row.** Hover a card that is cut off to read all of it.
- **The Inbox bar no longer shows a count of unread statuses.**

### 🧩 Extensions

- **Storage shows what fills each computer's disk.** Install it in Settings > Extensions > Storage; the Storage button on the rail opens a map of the disk, a list of what Ghostex left behind (old worktrees, build output, test copies, agent temp folders) and a Review step before anything is removed. Its automatic cleanups stay off until you turn them on. Built on disktree by Tobi Lütke.
- **Freefall drives your computer for you**: say or type what you want done, and it looks at the screen, clicks and types, and tells you what it did. Turn it on in Settings > Extensions > Freefall (off by default) for a parachute button on the rail. On the Mac, Linux (Hyprland and sway) and Windows. Freefall is an open-source project by Walid Boulanouar and contributors.

### 🔗 Pull requests

- **Watch pull requests automatically** (Settings > Browser > Links, off by default) picks one chat per open pull request to watch it: the one whose agent opened it, else one on its branch, else one that linked it to review it. With Coordinator, a thread's watch goes to its coordinator. A pull request you switched Watch off for is never watched again by itself.
- **Watch also tells the agent** when a pull request goes from Draft to Ready, someone is asked to review it, or it is assigned.
- **A watched pull request shows an eye** on the Links pill and the sidebar badge, and its row says Watching, when it last told the agent, or why checking fails.
- **A chat is parked for a merged pull request only when it saw that pull request open**, so a new chat on an old branch is no longer parked at its first quiet minute.

### 💬 Chat

- **The first message to a fresh Claude chat sends again.** Claude's grey "Try …" example in an empty input box was read as typed text, so the message failed and the chat restarted.
- **Native Claude chats compact themselves after about 52 minutes idle**, when Claude's auto-compact is on, so the next message after a break starts sooner. `ghostex compact-command <session>` compacts a chat now.
- **Chats you slept stay asleep**: a chat listed asleep that was still running stops when you choose Sleep.
- **Import Chats brings chats in asleep**, so they start only when you open them instead of all at once.
- **A Command Code model change during a reply waits for the reply to end** instead of saying your plan may not offer the model.
- **Codex model changes find models further down a long model list.**
- **File paths with accents, Chinese or other non-English letters, or &, are links in the chat.**
- **Send Bug / Feedback starts your Default Prompt Agent** and shows the agent and model on the card, with a pill to pick another, on the computer and the phone.
- **The chat box hint mentions + for agents.**

### 🧭 Coordinators and Live pages

- **The stopped worker threads card names each thread**, has Continue, and an Automatically continue next time box that keeps threads going after a restart (Settings > Coordinators).
- **A thread working in another project shows that project's name** under its title.
- **ZCode is in Settings > Coordinators > Thread models.**
- **Autopilot no longer interrupts an idle coordinator** that is waiting on threads or answers.
- **Live pages have one floating send bar**, every question page uses the same buttons (Submit, Send to agent once you typed, Answered after), and a card's Pick button sits at the right of its label.
- **A replaced Live page no longer sticks as Kept** after its answers moved to the new page.
- **A Live page's right-click menu closes on Escape and when you scroll,** and Inspect element shows only with Show debug UI controls on.

### ⚡ Faster and lighter

- **Ghostex does less while idle**: it checks git, chats, the tray, chat search and connected computers less often when nothing changes.
- **Chats use less memory**: fewer hidden chats stay loaded and their caches are trimmed while they wait.
- **Linux: gxserver uses less memory.**
- **Ghostex keeps less on disk**: old logs, crash reports, retired Live pages and their pictures, and dictation recordings older than 60 days are cleaned up by themselves.
- **macOS 26.3: agent hooks no longer leak system memory** each time they start.

### 🐧 Linux and Windows

- **Linux: Ghostex follows your display scale while it runs**, when Display scale is Automatic: a new primary screen or a changed scale in GNOME, KDE, COSMIC, Xfce or Hyprland applies at once.
- **Windows: one click on the chat box takes the keyboard back from a web page.**
- **Windows: menus open on Ghostex's own display** when your displays use different scales, and the Changes commit bar's menus are no longer cut off.
- **Windows: a Live page no longer hides itself right after it opens.**

### 📱 On the phone

- **The low disk or memory notice**, when it is turned on for that computer, with dismiss and one fix chat.
- **Watch marks** on the Links pill, the session badge and each link's row.
- **Settings › Voice: provider and API key for the picked computer.**
- **Touch and hold a notification card for its full text.**
- **The stopped worker threads card** and its Continue worker threads switch, and the project name under a thread working in another project.
- **The phone cleans up its old logs, crash reports and caches** by itself.
- **The phone reconnects after it comes back from the background**, a stuck Reconnecting offers Retry, and a chat you scrolled up in keeps your place.

### 🩹 Fixes and polish

- **Draw web pages in the window moved to Settings > Browser > Pages**, with ways back: Page looks wrong? in the Browser's ⋯ menu turns it off, and Ghostex switches back by itself on a computer without graphics acceleration or when pages stop drawing.
- **With Draw web pages in the window on, menus and panels open inside the window**: the header's menus, the Browser's menus, right-click menus, Notifications, Resources, Dev servers, Jobs, Share, an account's usage and a chat's Links list. With it off, nothing changes.
- **macOS: renaming a project, project group or session group in the sidebar takes your typing** instead of beeping.
- **Dragging a project onto a group moves it whenever the drop line shows**, also for a project on another computer.
- **Menus and Catch up stay over web pages** when a view is redrawn from its cache.
- **A new chat in a project the selected Space hides** selects that project's Space so the chat shows in the sidebar.
- **Switch to Terminal-based says why it is refused** by a chat that can't switch, instead of saying the chat is starting.
- **Searching Settings for a Devices setting finds it every time**, also after Escape or clearing the search.
- **Searching chats no longer crashes** on some whitespace characters.
- **Session details and the Settings rail panels look even**: matched card fill, inset and corners, and the Inbox row's ⋯ matches the row's buttons.
- **The sidebar's empty-list notes match the rest of the sidebar text.**

## 13.5.0 - 2026-12-15

**Ghostex 13.5.0 is out.** A faster and lighter Ghostex, projects with several folders, your computers and phones in one Settings > Devices page, Manual accounts that keep their chats, a Background model you pick yourself, and a Catch up that goes through your whole Inbox.

### ⚡ Faster and lighter

- **Ghostex uses less CPU and memory**, starts sooner and does less in the background while idle, most of all with many projects and chats.
- **Chats on connected computers open faster.** They show what you saw last straight away, and links to other computers send less data and answer sooner.
- **Windows: Ghostex starts faster**, and the prompt editor starts only when you use it and stops when idle.
- **Linux: Ghostex uses less memory.**
- **Several Ghostex windows no longer trip over each other's remote connections.**

### 🌐 Devices and remote computers

- **Your computers and phones live in Settings > Devices.** It opens on the map of every connection, with pairing, saved computers, Tailscale and screen sharing in tabs beside it. The rail item is now called Devices and sits in the rail's ⋯ list.
- **A Remote screen button on the sidebar rail** lists the computers whose screen you can open, turns it on for the ones that are off, and has a Configure row. It shows while another computer is saved.
- **Click the computer tile you're on in Remote screen** for its card, with Open screen first.
- **Searching Settings for a Devices setting opens its tab and flashes the row.**
- **A connection's details read as one sentence** with what to do, and Show the 4 checks lists each step only when you want it. Devices checks quietly and shows Check all and the evidence only when a connection fails.
- **Boosts and the `*` picker work in chats on connected computers**, also when the chat opened before the computer answered.

### 👤 Accounts

- **Manual (flexible) and Manual (rigid)** replace Only when I pick it in Settings > Accounts > Use this account. Flexible is never picked by itself and its chats move on at a limit. Rigid keeps its chats: they wait for the reset or show a card, and a coordinator on it starts its threads on it too.
- **Turning an account off stays on that computer.** Settings sync no longer turns it off, or moves chats off it, on your other computers.
- **The usage pop-up's computers area is one dropdown bar** that says where the account is signed out and lists each computer with Sign in and its settings.
- **Claude limit resets that only cover Fable say so**, in Settings > Accounts, the usage pop-up, Usage > Limits and `ghostex accounts`.

### 💬 Chat

- **Pick the Background model on its own page**, Settings > Background model, on the computer and the phone. Choose Automatic, Off, or any agent, model and effort. It names chats and writes commit messages, Catch Me Up and the other small background jobs.
- **A signed-out Claude chat says why your messages wait** ("Not signed in. Sends once you're signed in.") and sends them after you sign in.
- **A failed Codex model change no longer holds your next messages.** They go to the model the agent runs now, and the red dot stays until you pick a model again.
- **A chat you are using is never parked**, and typing to an agent without prompt hooks (like Antigravity) unparks it.
- **No project chats start in a folder you pick.** Set it in Settings > Projects > Global settings > No project, or Settings > Chat on the phone; No project's menu has Configure to get there.
- **Coordinator updates and internal notes stay out of the chat.**
- **The Ghostex AI menu is shorter**, and its New Chat and Change Agent always ask first. New users get one-click setup chips in its first reply.
- **The model picker shows effort and reasoning as one labelled row** that fits whether an agent has one control or two, on the computer and the phone.
- **A Hermes chat waits while Hermes updates itself** and sends your message when it is back, instead of marking it Not sent.
- **Long replies that arrive in one piece show up again** instead of drawing as an empty line.
- **Stopping an agent no longer pauses Autopilot** on that chat.

### 🗂️ Projects and look

- **A project can have several folders.** Add them from Folders in the project's menu or with `ghostex project-folder add`. Agents can work in all of them, Changes and Commit cover each folder's repository, Quick Access searches them, and the project header shows a folder count that unfolds the list.
- **Make new worktrees on another disk** with Settings > Projects > Global Defaults > Worktrees folder. Worktrees you already have keep working.
- **Orchid Dusk is the second theme**, right after Default, with its own artwork and dithered look.
- **Work area panels and the Changes commit bar use the Settings window's backdrop.**
- **The More (⋯) menu shows each Space's own logo.**

### 🧭 Coordinators and Inbox

- **Catch up goes through your whole Inbox**: every ping, question, to-do and Finished status, not only Live pages, with each card's own buttons. On the computer and the phone.
- **An opened Inbox card matches its row**, with the same icon and colour. Its status chip sits by the title, Reply and Details are icons, and its link opens in Ghostex's browser (right-click for your default browser).
- **Live pages look calmer**: smaller titles, outlined chips, Recommended inside its card and a clear Picked state.
- **No more duplicate ping cards or raw page IDs in the Inbox**, and coordinator updates stay short.
- **Your coordinator overrides reach the new coordinators**, from the playbook, the Coordinator details box, the phone and settings sync.

### 📱 On the phone

- **The computers list is called Devices** and points at Settings > Devices.
- **Tap the computer tab you're on for its menu**, with Open screen first.
- **Settings > Background model and the No project folder** are on the phone too.
- **Devices on the phone checks quietly** and shows Check all and the evidence only when a connection fails.

### 🩹 Fixes and polish

- **Scrolling a diff in Changes no longer crashes the app.**
- **Send on a Live page works again** on pages with pick rows, and finished Live page rows keep Open on the right edge with ⋯ after the title.
- **Setting up a fresh install says when you're offline** and lets you set up agents later. A failed setup always offers Continue without it, and the permissions tip names only what is still missing.
- **Updating an agent that needs your password** shows a notice with Go to terminal, and the terminal says the password stays hidden while you type.

## 13.4.0 - 2026-12-14

**Ghostex 13.4.0 is out.** Set up an account hub in a few steps, see every connection in the new Remote view, read a reply preview in notifications and send Live page answers with one press.

### 🔑 Accounts, usage and connectors

- **Set up a hub with a wizard.** Settings > Accounts > Hubs explains what a hub is with a picture. Choose Set up, then create a new hub on this or a connected computer, or add one you already run. From a terminal, run `ghostex accounts hub setup` and `ghostex accounts hub sign-in claude|codex`.
- **Add account is a short wizard.** In Settings > Accounts, pick an agent from six tiles, then sign in. Grok Build, Copilot and Antigravity use their own CLI's sign-in, one account per computer.
- **The usage pop-up shows a Computers card** when an account is signed out on another computer. Each row has a settings button that opens the account in Settings > Accounts on that computer, where Don't use there and Use here again live. Accounts that run through a hub show no Computers card.
- **The usage pop-up fits its content** and resizes as it changes, on Linux too.
- **Paused accounts stay out of usage meters and widgets**, on the computer and the phone.
- **Connectors (Beta): set up Executor on your main computer from Settings**, or let an agent ask for it. You approve each install or switch to Local Executor on your computer.
- **Grok Build usage works with the new unified Grok login**, and keeps its last reading when a check fails.

### 🌐 Remote computers

- **Remote has a view of its own.** Click Remote on the sidebar rail (or Settings > Remote, or Settings > Connection > Remote on the phone) to see every computer on one map. Pairing, saved computers, Tailscale and screen sharing are in tabs beside it.
- **Connect both ways** when you pair with a code, and add the missing direction later from Remote. Check all tests every connection without starting a model.
- **A computer's details dialog is easier to scan.** Its settings are grouped, and you pick the computer's icon from a dropdown.
- **Turn on Remote screen for another of your computers** from its card in Remote or its dialog in Settings > Remote, or with `ghostex screen enable --computer <name>`.
- **Remove a saved computer from Remote**, even while it is offline. Ghostex asks first and leaves the other direction alone.
- **Permission levels for a server without the app (WSL) can be changed from a paired phone**, and same-name Windows and WSL computers are told apart.

### 🧭 Coordinators and Inbox

- **Inbox section headers are cleaner.** The icons are gone and the Pings and Finished counts are coloured. In progress rows open their thread, and Finished shows Mark all as read when you point at it.
- **Copy reference and Reference in chat are on the Live page card menu**, so you can point an agent at a page.
- **Send Live page answers with one press**, Recommended picks included. Picks you never touched still don't send.
- **Click anywhere on a Live page choice card**, its heading or background, to pick it. Tooltips name both shortcuts.
- **Side chats run with their main chat's permissions**, so a coordinator's side chat no longer asks before every `git log`. A coordinator's side chat also knows it is not the coordinator.
- **Standing rules live in a coordinator's Control panel > Memory**, on the computer and the phone. A rule can apply always, after a merge, after a task is done, after you approve something, before a task is done, or when nobody owns a task. A rule an agent suggests waits until you confirm it.
- **Threads and GBots can wait on a long task quietly.** `ghostex wait --for 2h "<what>" -- <command>` pauses idle reminders while the command runs.
- **Hand a coordinator's work to a successor** with `ghostex coordinator handoff`, and review what moved.
- **The Compact first boxes on the "threads stopped when Ghostex closed" card can be clicked again**, thanks to @gvastethecreator for reporting it.

### 💬 Chats and notifications

- **ChatGPT and Codex threads can be archived again while Ghostex has them open.** Ghostex lets go of an idle Codex chat after a minute and no longer brings an archived thread back just to show its history. Thanks to @robinebers for reporting that ChatGPT/Codex threads couldn't be archived.
- **Notifications show a preview of the agent's reply** when it finishes. Point at a clipped field to read it all, or expand a card without opening it, on the phone too.
- **Codex file citations open as file links** instead of raw text.
- **The model picker keeps its controls on one row** and hides Context when an agent can't change it. Codex Plan mode is confirmed directly under the model.
- **Add to prompt and Send reply have their own shortcuts in inline Reply.** Change them in Settings > Hotkeys.
- **Pasted pictures in the Reply card work on the first try**, and holding Enter in Reply no longer sends your quote a second time.
- **Drop files on the chat box** when a chat already has messages.
- **Claude Code 2.1.346 question cards show up without hooks**, thanks to @roypadina. ([#1595](https://github.com/maddada/Ghostex/pull/1595))
- **A custom Claude agent whose command starts your own wrapper script runs that script in Native mode too**, so account switchers work there, thanks to @roypadina. ([#1598](https://github.com/maddada/Ghostex/pull/1598))
- **Hermes Web opens your local Hermes workspace in the sidebar.** Turn it on in Settings > Extensions > Built-in, thanks to @konton-developers. ([#1616](https://github.com/maddada/Ghostex/pull/1616))

### 🩹 Fixes and polish

- **Ghostex uses less memory, CPU and disk while idle.** Its database files stay small and background checks wake less often.
- **A chat that only has background work left shows the grey dot**, not the yellow working dot, in the sidebar, on the phone and in `ghostex sessions`.
- **Sign-ins in the side panel browser are kept after you quit** on Mac, Windows and Linux.
- **Mac: Command-W closes the dialog in front.**
- **Keep Awake's open-ended choice is now called Indefinitely**, and Don't Keep Awake shows a moon.
- **Sort menus show pinned order first** and their values are easier to read.
- **Full Codex GBots can use connector apps** that ask for approval.
- **Dictation in a Live page no longer crashes the app.**

## 13.3.0 - 2026-12-12

**Ghostex 13.3.0 is out.** Manage accounts across computers, check why a computer is unreachable and change how a coordinator works from its chat.

### 🔑 Accounts and connections

- **Codex keeps messages queued when your sign-in expires.** The sign-in prompt stays visible while Ghostex tries to reconnect.
- **Accounts has its own page in Settings.** Add a login, check usage and queue an account switch for when a busy chat is free. Cancel a queued switch from the chat. On your computer, Edit name & badge opens both fields directly below the account name.
- **Finish sign-in from the device you’re using** when the agent runs on another computer. On your phone, open the sign-in page from the code card or choose Sign in another way.
- **Device checks shows when Ghostex last reached each computer** and what to try next. Open it from the sidebar.
- **Connectors groups apps by workspace or agent account.** Check which apps an account can reach and open Add app for setup instructions.
- **Codex Web opens in the sidebar with an account switcher.** Turn it on in Settings > Extensions > Built-in, thanks to @konton-developers. ([#1568](https://github.com/maddada/Ghostex/pull/1568))

### 🧭 Coordinators and Inbox

- **Coordinator chats are quieter.** You see fewer routine acknowledgments and repeated links to Live pages. Use Control panel to customize your coordinator. Older global instructions no longer apply to v2 coordinators.
- **Control panel sits beside Boost in coordinator chats.** Choose how a coordinator starts threads and review changes to its instructions while it works.
- **Inbox keeps a task’s result together with its Live page.** Finished cards say whether a button opens a preview, report, approved design or original request.
- **Mark all as read works by section, with Undo.** On your phone, touch and hold a Work or Inbox title for more actions. Expand the card for requests and child tasks.
- **See what each answer means** by opening the info button beside it. A read-only page explains why you can’t submit answers.

### 💬 Chats and Live pages

- **Disconnecting from a terminal on Mac or Linux no longer runs a command you were still typing.** On desktop, a disconnected local terminal stays selected so you can choose Retry to reconnect.
- **Codex progress updates no longer appear as duplicate replies** when a thread reports back mid-answer.
- **Pause a queued message** to hold it while other messages go through. Resume it when you’re ready.
- **Your saved Boosts follow you across computers.** Type `*` in the message box to use one.
- **Claude Code question cards accept answers from chat again**, thanks to @roypadina. ([#1579](https://github.com/maddada/Ghostex/pull/1579))
- **Answered Live pages collapse into compact previews.** Use Find to search a page, or open its link in your default browser. On a phone, touch and hold the link.
- **Play videos inside Live pages** or choose Open in video player when a clip needs another player.
- **Web terminals open as terminals, including from a link.** Opening one leaves your next agent’s chat view alone.

### 🖥️ Setup and everyday use

- **The Quick tasks model picker explains what to do when no agents are available.** Sign in from the terminal or turn on another agent in Settings > Agents.
- **Setup resumes after a restart.** Your Quick tasks preferences stay intact. When Ghostex can’t check sign-in, setup explains when the agent may ask you to sign in. On Mac, a floating window guides you through permissions. Spaces starts off on fresh installs. Existing profiles keep their choices.
- **Use Grok Build for new chats in place of Cursor CLI.** An open Cursor session keeps running until you close it. Its history stays searchable and exportable.
- **Settings labels have more room.** Choose Customize from the Work header menu to change its buttons. Shortcuts stay visible in tooltips without repeating button text.
- **Look for Update Ghostex in the header.** Agent updates that need a password open in a terminal on the computer running that agent.
- **Find shows saved results while it refreshes.** Large chats and file changes scroll more smoothly. On phones, you can move between chats more quickly, and the message box opens more reliably.

## 13.2.0 - 2026-12-11

**Ghostex 13.2.0 is out.** Side chats with `/side` and for Grok Build and Antigravity, an optional name line on each chat message, file links in chat that open, Antigravity plugin skills in the skill menus, connectors through your main computer, and a faster app all round.

### 💬 Chat

- **Enter sends right after you pick from a `*`, `/`, `@` or `$` list,** instead of needing a second press.
- **`/side` starts a side chat like `/btw`,** and Native Grok Build and Antigravity chats get side chats too. ([#1501](https://github.com/maddada/Ghostex/issues/1501))
- **Show who sent each message:** an optional switch in Settings > Chat Transcript puts the agent's logo, name and model above each reply and "You" above your own messages. On the computer and the phone.
- **File links in chat open the file:** relative links, `../` and `.../` links, links to another drive, and `X:\` paths written in `<>`. On the computer and the phone. ([#1562](https://github.com/maddada/Ghostex/issues/1562))
- **Antigravity's plugin skills show in the chat's skill menus** and in Agents Hub > Skills, which marks skills you can only start by name as Manual only. ([#1491](https://github.com/maddada/Ghostex/issues/1491))

### 🔌 Connectors

- **Connectors run through your main computer:** your other computers send their agents' connector calls there, so you sign in to each app once. Pick it under Settings > Connectors > Sources > Main computer.
- **Apps' own connector servers can be added** in Settings > Connectors > Services (Linear, a custom server by its address, and more), with a browser sign-in, and two connections to one app can sit side by side.
- **Claude logins helper:** Settings > Connectors shows which apps each saved Claude login is missing on claude.ai and opens claude.ai's page in that login's browser to add them; a running Claude chat picks up connector changes on its own.
- **Agents can set up a connection for you** and show any sign-in they need as a to-do above the chat. Connectors is marked Beta, and the phone gets a Connectors page.

### ⚡ Faster

- **Settings, Quick Access, Live pages, Usage, Kanban and Automate open faster,** the sidebar reacts at once when you open or close a session, and closing an unsent new chat is instant.
- **Reconnecting after Ghostex's background service restarts takes about half a second** instead of several seconds, and macOS launches skip a slow shell check.

### 🩹 Fixes and polish

- **MP4 and other video files open in your system's player** instead of a player that never starts. ([#1563](https://github.com/maddada/Ghostex/issues/1563))
- **Autopilot judges a folder access card by its folder,** not as if it were a command. ([#1560](https://github.com/maddada/Ghostex/issues/1560))
- **Faster rendering is removed,** and it is switched off for anyone who had it on; Windows: Live page videos and GIFs keep playing. ([#1564](https://github.com/maddada/Ghostex/issues/1564))
- **Titlebar dropdowns no longer crash the app** when you pick a row or press Escape. ([#1561](https://github.com/maddada/Ghostex/issues/1561))
- **Crash reports name the code lines involved,** so crashes are quicker to fix. ([#1559](https://github.com/maddada/Ghostex/issues/1559))
- **GBot Settings > Computer works from your own app again,** moving GBots to a main computer you just picked works the first time, and computer use is shown only on a Mac.
- **Text fields in dialogs and Settings show a plain outline when focused,** with no blue glow.
- **The feedback switch is now called "Collect details with AI to help the developer".**
- **macOS: the DMG has a new light background.**

## 13.1.0 - 2026-12-11

**Ghostex 13.1.0 is out.** GBots get a main computer, a desk above their chats and memory they keep on their own; automations can start when something happens; GitLab merge requests join pull requests; Catch up gets Reply; Settings gets a Connectors Hub; the Unified sidebar gets one-line cards; and chat scrolls and redraws more smoothly.

### 🤖 GBots

- **One main computer where GBots live:** Settings > Sync's Primary computer is now Main computer, and GBots live and run there. With several computers, the GBots space asks once which one, and GBots on another computer get a Move card that carries their memory, files, routines and keys over.
- **A GBot's desk above each of its chats:** a strip with its face, what it is doing and its next routine run, which opens into its role, open work, routines, recent results, a memory peek and its newest files. On the computer and the phone.
- **GBots remember on their own:** after a piece of work, a GBot saves up to three lasting notes (preferences, decisions, open loops) as undoable auto notes, and recalls the matching ones when new work arrives. Turn it off per bot in its Memory tab, on the computer or the phone.
- **GBots reply in short plain text** instead of long marked handovers.

### ⏰ Automations

- **Automations can start when something happens,** not only on a clock: when a session finishes, when one needs your input, when a pull request changes, or on a signal from `ghostex automation-fire`. Pick Event in the Automate dialog; waiting events fold into one run, with a wait between runs you choose.

### 🔗 Pull requests and merge requests

- **GitLab merge requests work like pull requests:** link a session to one by its URL or `!123`, and its chip, checks, review state, Fix, Resolve, Watch, Merge, Ready and Close work through the `glab` CLI, on gitlab.com or your own GitLab. The phone shows the merge request badge too.

### 📥 Catch up and Inbox

- **Reply next to Done on an ask in Catch up,** opening the same reply box as the Inbox, or the chat box when Reply in the chat is on. The phone matches.
- **Catch up stays open when you come back from another app,** and its header gets a ⋯ menu with Pop out, a Keep open pin and ×.
- **The card you are reading stays in Catch up** when an agent retires or replaces its page, marked Retired or Replaced, until you move on; an agent's task pages no longer land in Needs you.

### 🧭 Coordinators

- **Per-project coordinator checks:** Settings > Coordinators > Power User Flags > Checks per project turns the reply-length check (with its own limits) and coordinator reminders on or off for one project.
- **Resolving a coordinator no longer stops its running threads without a word:** `ghostex coordinator resolve` and Mark Thread Done name the threads still working and ask you to use `--force` to close them anyway.

### 🗂️ Sidebar and Settings

- **One-line cards for the Unified sidebar:** an optional setting under Settings > Sidebar shows each card's agent, title, computer, pull request and status on a single line.
- **Settings dropdowns and menus match the sidebar's menu,** the Projects picker groups worktrees under their project, and Ghostex's own scratch folders no longer turn into projects.
- **Settings search finds every built-in extension,** Experimental switches included.
- **Setup's Look step gets an Artwork switch:** hide the artwork and an art theme applies with its own glass or solid background instead.

### 💬 Chat

- **New session and Ghostex AI's New Chat open at once and take typing straight away,** instead of pausing while the agent starts.
- **Chat scrolls, opens and folds more smoothly,** with less redrawing while you scroll, type or collapse the chat box, and less work while the window sits idle; the Notifications list scrolls smoothly however long it gets.

### 🔌 Connectors

- **Settings > Connectors becomes the Connectors Hub:** a Map shows which apps each agent account reaches and how, and flags apps connected two ways with a Move to hub button; Services, Sources and Rules hold your apps, sign-ins and Ask/Allow/Never rules. The Executor can run on This computer, and claude.ai connector links open the right page.
- **Native Antigravity, Grok Build and OpenCode chats reach your connected apps** while Connectors is on, as Claude and Codex chats already do.

### 🩹 Fixes and polish

- **"Claude in Chrome" and "Full permissions when idle" no longer wait forever on a sleeping chat:** turning either on for a Native chat Ghostex had put to sleep now says it is on at once, and the chat takes it at its next start.
- **`ghostex terminal` starts the terminal and runs its command** again, instead of only adding a row.
- **A queued message with a quote no longer shows three times** under the agent's turn.
- **A one-turn chat's reply no longer sits under a "Previous turn" heading.**
- **Setup repaints in the theme you pick** (Light included), and the Look step highlights the current theme.
- **A Live page's link to another page opens from any computer,** not only the one that made it.
- **Unified sidebar cards follow the Last active time setting.**
- **Native chats on a saved Claude or Codex account no longer show a Custom flags ignored card** for Ghostex's own account command.
- **Antigravity chats on Full permissions stop with an Allow / Deny card when one of your Antigravity hooks asks,** as Claude's do, showing the hook's reason.
- **Linux: the AUR `ghostex-bin` package installs on ARM64 computers** from the ARM64 build.

## 13.0.0 - 2026-12-10

**Ghostex 13.0.0 is out.** A new first-run setup, GBots in a space of their own, extensions in the chat box, a tidier Settings with live previews, an Inbox split into Suggestions and Finished, Coordinator 2.16 to 2.21, and DevTools no longer quits the app.

### 👋 First run

- **A new setup:** a welcome video, then Look (scheme, glass, layout and theme, changing live), Integrations (Ghostex for agents, Full Disk Access, Screen Recording and Notifications, from a sheet docked beside System Settings), Bring your chats, Phone (store QR codes and pairing) and Done with three keys from your keymap. The star on an agent card picks the default agent used for titles, Ghostex AI and your first chats.
- **Bring your chats to Ghostex:** setup imports your Claude Code, Claude desktop app, T3 Code, ChatGPT and Codex chats from every account, with a switch and a count per app and a date range.
- **Setup opens by itself on a fresh install,** and on macOS the permissions window fits beside System Settings on a 14-inch screen, keeping its drag icon in view.

### 🤖 GBots

- **GBots get their own space on the rail:** each bot is one row with its face, last message, time and unread marks; clicking it opens the bot's main chat, its other chats fold under it, and pinned bots stay on top. The phone gets the same GBots list.
- **New GBots say hello:** New GBot asks only for a name, then opens the bot's greeting. GBot Settings > Profile picks its face (a ghost in its colour, an emoji or your own picture), and Memory has a Shared by all GBots section you can edit.
- **New `ghostex gbots` verbs:** face, pin, pause and main, for agents and scripts.

### 🧩 Extensions

- **Extensions in the chat box:** script extensions add actions to a new Extensions pill in the chat box (rewrite or insert into your draft, with Undo) and small panels above it. The old chat-bar placement is retired; older chat-bar extensions open as popups.
- **Each extension says where it belongs:** project extensions (Mobile Emulators, Storybook, Lazygit and the like) launch from the work area header, and app-wide ones can sit on the rail. A view extension you turn on is pinned to the header.
- **Community picks lead the Store:** Staff picks opens with featured community extensions, new ones carry a New pill, and an extension's tab shows its own icon instead of the puzzle piece.
- **Extension views reconnect** after an extension is updated or turned off and on, instead of saying "refused to connect" until a restart.

### ⚙️ Settings

- **Chat Box and Chat Transcript pages,** each beside a live preview: pointing at a row outlines what it changes. The Experience, Chat Box and Chat Transcript previews stay pinned on top while only the rows scroll.
- **Power User Flags replace the Advanced folds:** the rarely changed rows on each page move into its Power User Flags, and rows that only matter while another one is on carry a ↳ arrow.
- **Theme previews drawn from the theme's own colours,** with the same little Ghostex window everywhere; the Theme page's editor is now called the Floating Editor.
- **Grok Bot's start page and logins** move to Settings > Grok Bot Embed.
- **Experimental: Windowless web views** (Settings > Extensions > Experimental, off by default, applies after a restart) draws every web page inside Ghostex's own window, at your display's refresh rate.
- **Connectors:** disconnect one app without signing the whole workspace out, in Settings > Connectors or with `ghostex connectors disconnect <app>`. ([#1509](https://github.com/maddada/Ghostex/issues/1509))

### 🧭 Coordinators and the Inbox

- **Suggestions and Finished:** the Inbox's Statuses split into a Suggestions section and one Finished section, each with its own fold and Mark all read, on the computer and the phone.
- **Done cards you can read:** a finished item's card says what changed in plain words, with a pill saying where it is (ready after the next rebuild, live in your app, shipped in a release, live on your phone), one action and the details folded away. Quiet results go straight to Recent.
- **Coordinator 2.16 to 2.21:** coordinators delegate only to Ghostex threads you can see, questions always come with clickable choices, upgrades reach running coordinators reliably, and a thread's mid-work updates move its In progress line instead of asking for a page.
- **Every report arrives:** a turn followed seconds later by another no longer loses its report, and a lead's report quotes the turn's real last message. ([#1525](https://github.com/maddada/Ghostex/issues/1525), [#1529](https://github.com/maddada/Ghostex/issues/1529))
- **Usage limit cards offer a way out:** switch to Claude or Codex, another account, wait or stop, then Continue. The early usage warning shows once per account window, and putting it away hides it in every chat. ([#1520](https://github.com/maddada/Ghostex/issues/1520))
- **Catch up** is a ▶ button with its count in the Inbox bar, lists items as quiet rows grouped by thread with Done at the bottom, and hides web pages it covers. ([#1518](https://github.com/maddada/Ghostex/issues/1518))
- **Sends wait for open questions:** reports, notes and queued messages hold while a permission prompt or question is open, so they no longer cancel it. ([#1535](https://github.com/maddada/Ghostex/issues/1535))
- **Steadier Inbox headers:** sticky headers stay put, never turn white under window glass, never draw blank after scrolling, and keep Snooze all and Mark all read under a ⋯; Pings shows its count like the others.

### 💬 Chat

- **Your Claude Code commands in the / list:** user and project commands show alongside skills, and plugins are found when an account moves Claude's plugin folder. ([#1516](https://github.com/maddada/Ghostex/issues/1516), [#1515](https://github.com/maddada/Ghostex/pull/1515)), thanks to @roypadina.
- **The status line keeps its colours and styles,** and Chat Status Line text size sets its size, thanks to @roypadina.
- **Forms open as a card:** a Ghostex form in the chat is one line that opens it floating above the chat, so the Inbox no longer squeezes it. ([#1526](https://github.com/maddada/Ghostex/issues/1526))
- **Live pages:** every page opens at the zoom you left the last one at, pinch and Cmd+= / Cmd+- / Cmd+0 zoom them on macOS (Ctrl on Linux), a newer page keeps the answers you typed on the old one, and Reply in chat box names the page. ([#1531](https://github.com/maddada/Ghostex/issues/1531))
- **Ghostex AI New Chat answers at once** instead of after about 13 seconds.
- **Sign in again** on another computer's chat opens that computer's sign-in here, and a signed-out Claude no longer gets your first message twice.
- **A custom Claude agent keeps its own CLAUDE_CONFIG_DIR in Native mode.** ([#1514](https://github.com/maddada/Ghostex/issues/1514))
- **Agent replies in a bubble take the same fill as your messages.**

### 🌿 Git and the work area

- **Self-hosted GitLab says MR:** any GitLab host glab is signed in to is recognized, so the header button, the Git menu and the phone say Merge request and open the right links.
- **Spaces:** the More dropdown keeps the Space you are in, ticked and tinted, thanks to @TheOrcDev.
- **A narrow window** hides the docked sidebar beside an open view instead of cutting the view off, and a single click on the command pane's empty header folds it.
- **Idle parking no longer parks chats you are using** after an update. ([#1544](https://github.com/maddada/Ghostex/issues/1544))

### 📱 On the phone

- **The phone matches the computer:** the Inbox's Suggestions and Finished sections, Pings' count badge, the GBots list and self-hosted GitLab merge request links.
- **The Language card says why a download failed** (offline, blocked, a server error) with Try again, on the phone and in Settings and Extensions on the computer. ([#1538](https://github.com/maddada/Ghostex/issues/1538))

### 🩹 Fixes and polish

- **DevTools opens in its own window on every platform:** Toggle DevTools and Inspect element no longer quit the app on macOS. ([#1540](https://github.com/maddada/Ghostex/issues/1540), [#1507](https://github.com/maddada/Ghostex/issues/1507))
- **Linux:** a second launch hands off to the running Ghostex, thread-start failures no longer crash it, and Hyprland no longer stalls the window. ([#1513](https://github.com/maddada/Ghostex/issues/1513)), thanks to @konton-developers.
- **A Live page stays parked** while AeroSpace or another tiling manager parks Ghostex off screen, instead of flashing. ([#1517](https://github.com/maddada/Ghostex/issues/1517))
- **Settings > Updates** shows a headless server's gxserver version instead of "can't tell its version". ([#1519](https://github.com/maddada/Ghostex/issues/1519))
- **The sidebar usage pill** shows 5h and 7d (or Fable 7d and 7d) instead of swapping between them. ([#1523](https://github.com/maddada/Ghostex/issues/1523))
- **Grok stays on the release channel it was installed from.** ([#1524](https://github.com/maddada/Ghostex/issues/1524))
- **An expired login on a shared-history Claude account** marks the account and moves its chats to a ready one.
- **The Agents Hub** drops its doubled frame and takes the chat's panels.
- **A chat link to a file outside the project** opens in Files.

## 12.15.0 - 2026-12-09

**Ghostex 12.15.0 is out.** Pick several agents in first-run setup, agents set reminders for themselves, automations report where you choose, a steadier Inbox beside the Work panel, Coordinator 2.15 and faster long lists.

### 👋 First run

- **Pick several agents in setup:** the first setup screen keeps Claude Code, Codex, Antigravity and Grok Build up front and adds a More agents card that lists every other agent Ghostex supports (Pi, OpenCode, Copilot, Factory Droid and the rest), each saying whether it is installed. Pick as many as you like: Next installs each one that is missing, turns them all on, makes the first one you picked your default and helps you sign in to each. A line under the title says you can install more in Settings > Agents at any time.
- **More agents knows what's installed:** fx, Muse Code, Freebuff and DeepSeek Harness now say Installed when they are, so Next doesn't install them again, and an agent Ghostex can't install for you yet shows only once it is installed.
- **A livelier How Ghostex works page:** the page that opens after setup shows six real ways to use Ghostex, each with what you'd type ("live page: where is everything?", "show me options") and a picture of what you get back.
- **The first chat starts right after setup:** a Native chat with an agent setup just installed starts it, instead of showing a raw command line; setup and Settings > Agents now agree on whether Codex is installed.

### ⏰ Reminders and automations

- **Agents set reminders for themselves:** an agent runs `ghostex reminder add "<message>" --in 2h` (or `--at "<time>"`) and the message arrives in its own chat at that time: after its reply if it is busy, waking it if it is asleep, reopening it if it was closed. The Automate page has a Reminders tab with who set each one, when it fires and Cancel.
- **Automations report where you choose:** Report to on an automation picks Just me (sidebar), Ghostex AI, the project's coordinator or a specific chat. New automations start on your last pick, an agent's automations report back to the chat or coordinator that made them, and when the chosen chat is gone the report goes one step up with a note. A run with nothing to report stays quiet. ([#1459](https://github.com/maddada/Ghostex/issues/1459))
- **Run now leaves a disabled automation disabled:** it runs once and stays off. ([#1460](https://github.com/maddada/Ghostex/issues/1460))

### 🧭 Coordinators and the Inbox

- **Coordinator 2.14 keeps Live page links in view:** every Live page a thread publishes shows as a card in the coordinator's chat and stays linked to the thread's work item, so its link is never lost.
- **Coordinator 2.15:** a coordinator that puts an item on Later also sets a reminder for when to look again.
- **Answers reach finished threads:** answering a question from a thread that already finished reopens it with your answer. ([#1499](https://github.com/maddada/Ghostex/issues/1499))
- **Coordinator v2 is out!:** a chip above a v1 coordinator's chat box opens Meet Coordinators v2, which now has Migrate to Coordinator v2; the notice no longer opens on its own at start.
- **The Inbox stays beside the docked Work panel:** Catch up, to-dos, Statuses, coming Live pages, Snoozed and Recent stay on the chat box, and Catch up and the Inbox keys skip what the panel already lists.
- **The Inbox holds still under the pointer:** new rows wait behind an "N new" pill while the pointer (or a finger on the phone) is over the list, so a click never lands on a row that just moved. ([#1479](https://github.com/maddada/Ghostex/issues/1479))
- **Dismiss can be undone:** a dismissed question waits in Recent, and Mark as unread brings it back and tells the agent it is open again.
- **Recent follows what you handled:** Seen Live pages sit in Recent by when you marked them, not when they were published.
- **Tidier Inbox rows:** In progress rows keep their title and description to one line each, with the full text on hover, and Catch up's buttons say what they do on hover.
- **Pages stay in Pings:** a thread that pastes its own Live page no longer makes it look withdrawn in the coordinator's Inbox.
- **Messages between agents read like a conversation:** in a coordinator's thread, a message from another agent is a bubble on the left with the sender's icon and name, the thread's own messages sit on the right, and a long one shows five lines with Show more, on the computer and the phone.

### 💬 Chat

- **Live page cards say Answered wherever you answered:** a page answered from the Inbox or another chat shows Answered too, and Star, Share and Export move to a ⋯ menu on the card's window bar, on the computer and the phone.
- **Mention the agent you're talking to:** + in the chat box also lists this chat's own agent, last and marked This chat.
- **Native or Terminal-based, explained:** the (i) beside Switch to Native or Terminal-based says who each one is for, and Settings > Agents > Session mode uses the same words.
- **Questions don't fold away:** a question the agent is still waiting on stays open instead of hiding until you click. ([#1418](https://github.com/maddada/Ghostex/issues/1418))
- **Message to cards find their thread:** a coordinator's message to a thread shows that thread's agent logo and a name that opens it.
- **Boosts show as pills in Live page replies:** a Boost in a page's reply box looks like it does in the chat box.
- **Local pictures show:** a picture linked as a plain `file:///` address now shows in the chat.

### ⚙️ Settings and the app

- **Settings logs open in a popup:** Security's activity log, Shared Chats' guest messages log and Autopilot's log keep one row with a summary and Open log, on the computer and the phone.
- **A Space can be just its colour:** pick Color only at the top of a Space's icon list (Edit Space) to fill its tile with the Space's colour instead of an icon, on the computer and the phone. ([#1351](https://github.com/maddada/Ghostex/issues/1351))
- **Long lists scroll faster:** the Unified sidebar, Quick Access, Browser History, Hotkeys, the Settings logs, Chat Resources and Files & Links draw only the rows on screen.
- **Quieter search boxes:** a focused search box shows a neutral outline instead of a blue glow.
- **Clearer feedback note:** the note under "Collect more data with an agent" shows only while that switch is off.
- **The jobs popover no longer crashes the app:** Retry, Cancel and Dismiss work again. ([#1465](https://github.com/maddada/Ghostex/issues/1465))
- **`ghostex computers` names this computer:** it marks which computer you are on and its server id. ([#1494](https://github.com/maddada/Ghostex/issues/1494))

### 🔗 Connections

- **Windows with WSL connects again:** the Windows app trusts and uses its own WSL server again. ([#1475](https://github.com/maddada/Ghostex/issues/1475), [#1488](https://github.com/maddada/Ghostex/issues/1488))
- **Server links settle faster:** a working server link counts as seen, and each computer says where to approve the link back. ([#1477](https://github.com/maddada/Ghostex/issues/1477))
- **Easy Connect recovers sooner:** when its relay check can't reach the relay it checks again a minute later and restarts itself, instead of staying down for up to 82 minutes. ([#1403](https://github.com/maddada/Ghostex/issues/1403))

## 12.14.0 - 2026-12-09

**Ghostex 12.14.0 is out.** A calmer four-screen first-run setup, a bug and feedback bar in the sidebar, agent replies in a bubble, a new Catch up, Autopilot's own setting for Live pages, Browser Use and Computer Use pages in Settings, faster Live pages and one look for corners, hover and focus across the app.

### 👋 First run

- **A calmer first-run setup:** setup is now four short screens with big buttons: pick Claude Code, Codex, Antigravity or Grok Build (formerly Cursor CLI), sign in, choose how agents should ask, and you're all set. A missing agent is installed for you, the one you pick becomes your default, and Start chatting opens a chat with it.
- **After setup:** Ghostex offers to change how it looks in the Theme Editor, then opens a short "How Ghostex works" page.
- **A missing agent is one click away:** the "<agent> isn't installed" notice has Install <agent>, which installs it and opens the chat, and Pick another agent.
- **Setup explains the macOS background notice:** on a Mac, the first screen says macOS will show that Ghostex can run in the background, that this is Ghostex's server keeping agents running, and that it can be turned off in Login Items.

### 🤖 Autopilot and Live pages

- **Autopilot has its own setting for Live pages:** Settings > Autopilot > When it shows a Live page is separate from normal questions: Wait for me (the default), Right away, or after 5, 10 or 15 minutes it picks each Live page question's recommended choice, and the answer carries an Autopilot badge.
- **Live pages open much faster:** a page opens in one pass without waiting on the sidebar or saved notes, its large pictures load as their own cached files, and while the computer is busy the page shows a spinner and retries on its own.
- **Questions keep what you picked:** Skip all is gone, Ghostex asks before dropping answers you already picked, and typed notes on a page are never cleared.
- **Catch up keeps one size:** Catch up opens in the middle of the window with a list of everything it goes through on the left and the current card on the right, on the Live page's own background. Every question shows inside the card, and a bar at the bottom holds Later, Snooze, Not needed, Pop out and the next step, on the computer, the web and the phone.
- **Catch up works across computers:** it loads Live pages from the computer that holds them, instead of showing a not-found screen.
- **Statuses say Seen:** a Live page's footer in Statuses says Seen instead of Archive.
- **Inbox headers stay in view:** each Inbox section's header sticks to the top while you scroll its cards, on the computer, the web and the phone.
- **Mark as unread from Recent:** a Recent row in the Inbox can go back to Statuses, Pings or Blocked as unread, from its ⋯ menu on the computer or a long press on the phone. Marking one card Seen or Not needed no longer shows a toast.

### 🌐 Browser and computer use

- **Browser Use and Computer Use pages in Settings:** Computer Use holds Fast Computer Use and SpaceO with their install, update and permissions; Browser Use sets up agents in your own Chrome (OpenCode Browse) and Ghostex's Browser.
- **Fast Computer & Browser Use is now Fast Computer Use:** every screen, message and language uses the shorter name, and an info icon beside it explains how to start it with the Computer use Boost and that it uses many more tokens than reading a page.
- **Cua Driver no longer pops up on its own:** installing Fast Computer Use no longer adds Cua Driver to Claude Code, Codex and Cursor as a tool server, so a new chat doesn't open its setup window.
- **Agents' pages open in the background:** a page an agent opens in Ghostex's Browser never switches your view; a toast names the site with Show. Agents can take screenshots at a set size without resizing the page you see.
- **Lend a Browser tab to an agent:** the robot button in the Browser toolbar hands the tab you're looking at to one of the project's agents, which works in it with your logins. A row under the toolbar says who is using it, and Take back ends it.
- **Pages match Ghostex's theme:** a Browser page's Appearance is Match theme (the new default), Light or Dark.
- **DevTools opens beside the page:** Toggle DevTools and Inspect element open DevTools on the right of the page in the same pane; drag the line between them to resize.
- **Browser settings hide while the browser is uninstalled:** with the built-in browser removed, its views and settings stay out of the way until you install it again.

### ⚙️ Settings and agents

- **Warnings sit inside their setting:** a warning or error about one setting shows as a card inside that setting's row instead of a separate row, on the computer and the phone. Dismiss folds it into a yellow i beside the setting.
- **Quick tasks model:** Title Generation Agent is now called Quick tasks model and sits at the top of Settings > Agents. It opens the same picker as a new chat (agent, model and effort), has an Off choice, and reads Unavailable when its agent is switched off.
- **Pick models like a chat model:** an agent's Default model and Settings > Coordinators > Thread models open the same picker as a new chat, with model and effort together, on the computer, the web and the phone.
- **Skills per agent:** each agent in Settings > Agents has a Skills button in its open panel that shows every skill it has and fixes what's missing, and Settings > Integrations shows which agents can see each installed skill. Install CLI and Update CLI are now just Install and Update.
- **Memory notice says why:** the Claude memory and Codex memories warning explains in one line why Ghostex suggests turning memory off, with a Turn off button next to Dismiss.
- **Use VS Code settings says what it linked:** a line under the switch lists what the code view takes from VS Code and that no sign-in is needed; when VS Code isn't found, a yellow i says so. Linux now finds VS Code.
- **Keep Awake is out of Experimental:** Mac users see Keep Awake in Settings > Power & Sleep and the sidebar's menu by default.
- **Settings search finds pages of extensions that are off:** a match shows the extension with a Turn on button, as Settings > Extensions has.
- **Clearer Connectors:** GitHub CLI sign-in says what it is waiting for, with Cancel and Try again, and the Executor and Composio sections say plainly what they are for.
- **Failed installs say why:** a failed setup step or Settings install gives the reason in plain words, with Retry and Copy details, also in first-run setup.

### 💬 Chat

- **Agent replies in a bubble:** turn on Settings > Chat > Agent replies in a bubble to show each finished reply in a grey bubble shaped like yours, while thinking, tool calls and cards stay outside it, on the computer, the web and the phone.
- **Sign in from the chat:** a new Claude Code only asks you to sign in, and every Native agent shows a sign-in card when it needs one (Grok Build signs in right from the card; the others say what to run, with Try again).
- **Auto List:** turn on Settings > Chat > Auto List (a Power User Flag) and Shift+Enter on a numbered or bulleted line starts the next item; on an empty item it ends the list, on the computer, the web and the phone.
- **Mention a whole folder with @:** the @ list offers folders as well as files, on the computer, the web and the phone.
- **Worktrees in the project picker:** the project picker above a new chat lists each project's worktrees under it with their branch, so one click runs the chat in a worktree, on the computer and the phone.
- **Retry on the missing-folder card:** when a project's folder comes back, Retry takes the card off and starts the chat.
- **Fewer false "Couldn't reach" cards:** the card waits until calls have failed for 20 seconds and 3 tries, so a short restart no longer flashes it.
- **Hover explains the chat box:** pointing at Autopilot, Boost, Workers, Resources, Subagents or Background says what each does.
- **Shell startup warnings stay out of titles:** lines like `[oh-my-zsh]` warnings no longer replace a chat's title, on the computer, the web and the phone.

### 🧭 Coordinators

- **One-step upgrade to v2:** Upgrade to v2 (or `ghostex coordinator upgrade`) starts a v2 coordinator in the same project and moves the open work, threads and Live pages over in one go; `ghostex coordinator import` takes over another coordinator's open work.
- **Work item topics are a Power User Flag:** the Topic button and field in the Work items panel show only with Settings > Chat > Work item topics on, on the computer and the phone.
- **Steadier coordinators:** imported page questions are withdrawn when their page is replaced, finished items ignore threads that moved on, and very long coordinator chats no longer slow the computer down.

### 🎨 Look and feel

- **One look across the app:** corners, the hover wash, the focus ring, dialog text sizes and picked or filled cards now match everywhere: the sidebar, tabs, menus, tooltips, Settings, dialogs, the Board, Quick Access and the chat, on the computer, the web and the phone.
- **Calmer colours:** the Boosts hint, the voice panel and Settings > Agents warnings use the app's greys, so red and amber mean something again.
- **One colour for the window's frame lines:** the line round the work area, the floating sidebar and the rail are one solid grey, and on a Mac the window's top, left, right and bottom edges match it.
- **Plain words in toasts:** chat, Git, remote and terminal toasts say what happened and what to do, without internal names, on the computer and the phone. On Linux, toasts sit at the bottom centre of the window.

### ⚡ Speed

- **A lighter, quicker server:** Ghostex's server answers more calls at once, keeps connections open, runs slow requests off its main workers, caches smarter and uses less memory on Linux.

### 🌍 Web

- **The web build looks like the desktop:** it draws the desktop's window layout and opens Settings, and draws the title mark and Pop out label properly.

### 🐞 Bugs and feedback

- **Report a bug from the sidebar:** a slim "Report a bug or send feedback" bar at the bottom of the sidebar opens Send Bug / Feedback; its × hides it for good and points at the same row in the sidebar's menu.
- **Reports with agent details get fixed faster:** Send Bug / Feedback now has "Collect more data with an agent" on from the start, with a note that reports with details an agent gathered get fixed within a day, on the computer and the phone.

### 🩹 Fixes and polish

- **The Ghostex in one minute tour is gone:** the hover hints on the chat box's pills stay.
- **Cursor CLI leaves Settings > Agents:** Cursor CLI is now part of Grok Build, so its row and the one-time note about it are gone. Your old Cursor chats stay where they are.
- **Settings stays still on hover:** nothing in Settings grows or shifts when you point at it.
- **Rail menus open above the hover sidebar,** and a project dragged below the last one shows its drop line.
- **Linear and Jira home page buttons fit:** Cancel and Save share the row in equal halves.

## 12.13.0 - 2026-12-08

**Ghostex 12.13.0 is out.** Coordinators v2 arrives with work that tracks itself under In progress, the Inbox gets Snooze all, Mark all read and suggestion cards you can answer, the phone picks its own sound for approvals, questions and waits, the Mac's window buttons move back into the corner, Settings pages get clearer names, and you can now uninstall the built-in browser.

### 🧭 Coordinators

- **Coordinators v2:** threads a coordinator starts now track their own work: each gets a work item (with its GitHub issue or PR), shows under In progress, posts its own progress and a short Done status when it finishes, and asks you directly, with Blocked asks routed straight back to it. Their Live pages land in your Inbox at once after a dark and light check. Coordinators can also suggest ideas, and you can replace whole sections of their playbook in Settings > Coordinators, on the computer and the phone.
- **Use Coordinator v2 and versions:** Settings > Coordinators has a **Use Coordinator v2** switch (off by default, on the computer and the phone) that picks whether new coordinators start on v1 or v2; coordinators you have keep theirs. Each coordinator shows its version in `ghostex coordinator status`, and gets a short "What changed" message once it is idle when an update brings a newer one. A one-time notice and a numbers page introduce v2.
- **Upgrade to v2 starts blank:** a coordinator moved to v2 no longer asks what to import; its first message says you can ask it to bring back anything from the old coordinator, which stays open as a backup.
- **Coordinator 2.6 keeps replies short:** coordinators answer in a few short lines and leave out what In progress, Statuses and Pings already show, and remember whether an instruction is for this project or all of them.
- **Thread pages take answers everywhere:** Live pages a v2 thread sends (and section pages linked from them) take answers wherever you open them, and the answers go straight back to the thread.
- **Answer a coordinator's suggestion from its card:** a suggestion in the Inbox now has **Not now**, **Reply** and **Do it**, one card per idea with its steps listed inside. Do it tells the coordinator to go ahead, Reply opens the usual reply box, and Not now clears it. On the computer, the web and the phone.
- **Read message opens in a floating panel:** Read message on an In progress row opens the whole message you asked in, pictures included, in the Inbox's floating panel (a sheet on the phone), with **Mention**, **Jump to message** and the History card's ⋯ rows.
- **A one-line Coordinator start card:** a new coordinator's start card takes one line with an info button, and the First message card no longer shows the setup line.
- **A saved Topic shows at once** when you press Enter, instead of after a moment.
- **Coordinators show pictures on a Live page:** coordinators and their threads no longer paste screenshot file paths you can't open; pictures go on a Live page, and `ghostex needs-you` warns when a to-do or status names a picture by its path.
- **"Chrome on when idle" and "Full permissions when idle" finish on coordinators:** a coordinator restarts once it is idle instead of waiting for its threads. When background tasks hold the restart, the Mode pill says how many and the Mode menu offers Restart now. On the computer, the web and the phone.
- **The Low effort warning shows only at Low effort,** whatever the model, and its X folds it to a small "i".
- **Fewer coordinator settings:** "Finished since you looked", the Your coordinators list and the Answers as Live pages switch are gone; finished work already shows under Done in the Inbox, and long reports always go on a Live page.

### 📥 Inbox and Live pages

- **In progress, at a glance:** the Inbox's Being built fold is now called **In progress**. Each row starts with a dot (green while working, pink while it waits on you, grey once stopped), shows a short age and the thread's latest progress, and opens its message when clicked; a Live page on its way carries a Page tag. On the computer, the web and the phone.
- **Snooze all and Mark all read for pings:** pings sit under a Pings header that folds away, with Snooze all (1 hour to 1 week, each with its own Unsnooze) and Mark all read, which also clears the pink ping number and the sidebar dot while the pings stay in the list, dimmed. On the computer, the web and the phone.
- **Answered pings show a check:** an answer you picked shows as a small check (its words when you point at it), and pressing Done on work that needs you takes it out of the Inbox right away.
- **The Inbox bar never runs off the edge:** its counts show only while the Inbox is folded, Catch up moves to the top of the open Inbox and its ⋯ menu, and a narrow chat drops the less important counts first.
- **Reply on status cards:** every unread status has Reply beside Seen, sending your words to the coordinator about that status, and a Done status's ⋯ can copy or insert a reference to its work.
- **Inbox reminders show a clock** instead of a page or question icon, on the computer and the phone.
- **A thread's status stays read** once you open it, on every computer and the phone.
- **At most two options side by side** on a Live page, so option cards stay readable.
- **Old Live pages show the old-layout notice again** until you dismiss it.

### 🍎 On the Mac

- **Window buttons back in the corner:** the red, yellow and green buttons sit in the window's top-left corner on the rail's top row, with Toggle sidebar one row lower. With the sidebar hidden they sit on a small tab of the rail's colour with even room around them, and the sidebar or chat that slides out from the rail steps around it. Full screen, Windows and Linux are unchanged.
- **Cleaner lines at the window's top:** the divider beside the view panel runs in one straight line, no outline is drawn around the window buttons, and the window's top edge line runs on over a floating panel.
- **The pinned sidebar keeps the same room after the window buttons** as the header and the floating sidebar.
- **Chat box keys work like other Mac text fields:** Cmd+Left/Right, Home/End, Shift-selection and Cmd+Backspace stop at the line you see in a wrapped message, and your text replacements from System Settings (such as -- to a dash) apply as you type.

### 🎨 Settings and sidebar

- **Clearer Settings page names:** Sidebar & Sessions is now **Sessions**, Collab is **Shared Chats**, Sharing is **Share Links** and OS Integration is **Default Apps**, on the computer and the phone. Session tooltips and the two dimming switches moved to **Sidebar**. Security is now part of **Permissions**, with the **Activity log** at its bottom, and alerts about sensitive actions say **Check this was you**. Old links to the pages keep working.
- **Uninstall the built-in browser:** Settings > Browser > Web runtime has an Uninstall button that removes the browser and its cache. Links and pages then open in your default browser, and Ghostex stops downloading it until you press Install.
- **Dialogs inside Settings look like Settings,** with its own surface and a plain dim behind them.
- **An empty project's New Session row starts your last agent** instead of a terminal, on the computer and the phone.
- **Design a theme** now says the artwork can be drawn with a Codex account, Gemini through Antigravity, or code.

### 💬 Chat

- **Pasted pictures appear at once:** pasting a picture puts its placeholder at the caret right away (grey while it uploads, red if it fails); keep typing around it, and you can send before it finishes. On the computer and the phone.
- **The answer stays in view:** when a short closing line follows an agent's real answer, the answer is no longer folded into "Worked for".
- **Folds behave better:** fold headers round every corner, the line beside an open fold closes it, and reopening a fold closes the ones inside it. On the computer and the phone.
- **Chat times follow your region and 24-hour clock setting,** on the computer and the phone.
- **Suggested messages skip one- and two-word guesses** such as "ok".
- **A message that couldn't be sent shows its latest reason,** and the Mode menu greys out every mode the agent turned down.

### 📱 On the phone

- **Separate sounds for approvals, questions and waits:** Settings > Notifications picks Sound, Silent or Off for Approvals, Questions and Waiting on their own, with an optional switch for worker questions, and the test notification plays the chosen sound. On iPhone, the system's notification settings for Ghostex open its own Notifications page (needs the new iPhone app), thanks to @cagatay-io.
- **Arrange your Limits cards:** in Usage > Limits, drag a card onto another to move it (hold, then drag on the phone); the order is kept on the computer, so every device shows the same order.

### 📊 Usage

- **Usage counts five more agents:** Cost and Tokens now read local usage from Amp, Cursor, GitHub Copilot in VS Code, Goose and Mux, on the computer and the phone.
- **More accurate Antigravity usage:** its live limits skip turned-off buckets, keep used-up ones, read weekly windows and refresh when a window resets, and Cost and Tokens read the Antigravity IDE's conversations too.
- **Limits opens without a jump,** with the right columns from the first frame.

### 🩹 Fixes and polish

- **Settings no longer crashes** when a settings change arrives from another device while it is open.
- **Generated session titles no longer show terminal codes** from some shells' startup files.
- **Chat no longer crashes on some links with non-English characters,** thanks to @birnayt.
- **The `ghostex` command waits out a busy computer:** commands print "gxserver is busy, retrying" and keep trying for up to five minutes instead of failing after 15 seconds; a change is still applied only once.
- **A to-do snoozed before its first alert never alerts** while snoozed.
- **Inbox row icons line up** with the group chevrons.

## 12.12.0 - 2026-12-07

**Ghostex 12.12.0 is out.** Spaces get their own logo and tint the app in their colour, Live pages close the moment you press Send, share links are ready in a blink, one Permissions page decides how agents ask before acting, a Ghostex icon sits in the menu bar or tray even with the app closed, and the Inbox gathers reports under Statuses.

### 📥 Inbox and Live pages

- **Live pages close the moment you press Send or Archive:** the popup no longer waits for Ghostex to answer, which could take over 15 seconds on a busy computer or never while it was unreachable. Your answers go in the background, a small row at the bottom of the sidebar shows them on their way (kept through a restart), and if they can't be sent it says so, with the reason on hover, Retry and Dismiss. The phone's page closes at once too.
- **Statuses in the Inbox:** Live pages that only report what was done now sit in their own Statuses section under your asks, with a gray icon, the thread that sent them and when they were sent, even when one arrives without its status mark (for example from a computer running an older Ghostex). Opening or reading one moves it to Recent, Mark all read clears them, the section folds away, and they show as a small gray number beside the pink pings, with no sound or notification. **Catch up** in the Inbox header goes through them one card at a time (read with → or a swipe right, keep for later with ← or a swipe left, with Undo), then opens each ask full size until everything is answered. On the computer, the web and the phone.
- **Mark a status Seen in one click, and short statuses without a page:** point at a status in the Inbox and its time turns into a check that marks it Seen (on the phone the check is always at the row's end); statuses no longer have a right-click menu or swipe. An agent can now send a short status without pictures as a to-do style row under Statuses, which opens its details in the to-do's floating card with Seen in place of Done and never pings. On the computer, the web and the phone.
- **Status pages read at a glance:** a report page that asks nothing leads with a title that says the outcome, one line under it, a row of chips (such as Merged, 4 PRs, Nothing needs you), at most four short points in plain words with PRs as links, and at most three under What's left, with no raw report folded under Details (the full report stays in the chat). Agents build one with `ghostex visual build --example status`, and links in a built page's bullets are real links.
- **Long replies become status pages only when they read well:** the page Ghostex makes by itself from a coordinator's or thread's long reply looks the same as a built one, leads with the reply's opening sentence and lists its own points, and goes through the same checks as `ghostex show`. It gets a title only from a heading that says what happened, never just the session's name; when it fails a check or has no such title, no page is made and the reply stays in the chat. `ghostex show` and `ghostex visual check` also refuse a page that shows none of its text.
- **An answered ping leaves the Inbox at once:** picking an answer, Done or Reply on a ping above the chat box now takes it out of the Inbox right away, even while Ghostex is slow to confirm, instead of leaving it there with a check mark. If the answer can't be sent, the ping comes back with a message saying why. Your other computers and the phone drop it as soon as Ghostex confirms it.
- **Archiving a read-only Live page no longer wakes the agent:** pressing Archive with no reply on a status or report page marks it read and clears it from Needs you, the dock and the Inbox without sending a chat message; typing a reply or answering a page with questions still sends as before.
- **Live pages say they're opening instead of looking blank:** the floating Live page window now shows "Opening the page…" until the page has loaded, and after a few seconds adds that Ghostex is busy. On Linux the window used to show an empty page in the page's own colour for as long as a slow load took.
- **Inbox rows stay on one line:** a Recent row whose answer was typed over several lines no longer grows into a tall box; the answer shows as one quiet line cut with an ellipsis, with no box behind it, on the computer, the web and the phone.
- **Dark and Light move into a Live page's ⋯ menu, and agents build pages from a short spec:** the page window, the Files view and the phone have Dark and Light in the page's ⋯ menu instead of its header; `ghostex visual build` makes option and report pages from a short spec, `ghostex visual check` fails a question left without Pick buttons, and a page laid out the standard way no longer shows the "older guide" notice when it forgot its marker.
- **Live pages are checked before they go out, and never go missing:** `ghostex show` repairs small slips, checks the layout at six sizes, the Pick buttons, the title and where questions sit before publishing (pages for other computers too), and refuses a broken page before it reaches the chat. A coordinator's or thread's long reply is turned into a Live page instead of a wall of text (Claude and Codex). Pages that were never pasted into the chat still reach the Inbox and notify, a thread's pages reach its coordinator by themselves, `ghostex coordinator status` and `needs-you list` show open pages with their titles, and viewing another computer's chat clears its fully answered pages from its Inbox right away.

### 🧭 Coordinators

- **See which threads are working and where they run:** under a coordinator in the sidebar, a thread that is working now shows the yellow working dot, and every thread always shows the icon of the computer it runs on (while the sidebar has more than one computer), without hovering. A thread's other dots still show on its coordinator only.
- **Being built opens in place, with the whole message behind each page:** clicking Being built in the Inbox folds it open under its row, like Statuses, Snoozed and Recent, instead of opening a list over the chat. Each page has a Read message button that shows the message you asked for it in, with its full text and the pictures you sent, and a line back to the pages. A page that is simply being built no longer repeats "Being built" with a spinner (Almost ready and Stopped still show). On the computer and the web.
- **Being built clears when its page is shown, and stops staying Almost ready once a thread finishes:** showing a thread's page under a different title, by a relative path, or from a build spec now clears its Being built row reliably, and a finished thread whose page was never shown reads Stopped with Drop instead of staying Almost ready.
- **The "blocked" count opens the Inbox:** clicking "1 blocked" in the Inbox bar above a coordinator's chat box now opens the Inbox instead of the Work panel, and opens the blocked item itself when there is just one; with several, the Inbox opens on the first of them.
- **A thread's Live page shows once, and status pages stay out of Pings:** a page a thread shows reaches the coordinator's Inbox as one row that Archive clears, even after the thread has closed; pages that ask nothing wait under Statuses instead of as pink cards in the Work panel's Pings.
- **Thread models pick any effort:** in Settings > Coordinators > Thread models each kind of work's effort is now a dropdown listing every level its model has (Max included), and the three rows' model and effort pickers line up. Switching to a model without the saved effort picks its closest level.
- **Requests with pictures keep their words:** pictures you paste into a message to a coordinator no longer use up the room kept for your words, so a request with pictures keeps as many words as one without, and every picture is kept whole.
- **Your pictures show as pictures on finished-items pages:** under What you asked, a picture you pasted into a request is now a small thumbnail at the start of the row that opens full size when clicked, instead of its file path. The [x] marks are gone (a request still open says Not done), and a long request is cut at a whole word with Show all to read the rest.
- **One page and one ping for quietly finished work:** `ghostex coordinator item page` builds a Live page with one card per item showing your words, what changed, links and questions; when items finish quietly while other threads work, Ghostex asks the coordinator once threads settle to turn the "Finished since you looked" pile into one page and one ping.
- **One "what can move now" list:** `ghostex coordinator item ready` lists open items with nothing to wait on, no open asks and no running thread.
- **Crashed threads drop their work item to Not being worked on right away:** when a thread's agent exits, its session closes, or self-heal gives up while its item is In progress, the item drops at once instead of staying In progress, and the crash report tells the coordinator which items dropped.
- **Close buttons on the Work panel and Session details, and a clearer Topic:** both side panels have an × at their top right, and the Work panel's columns have List View beside it. "Add a topic" is now a button that opens a Topic heading with a box to type in; a set topic shows under its heading and a click rewrites it. The phone gets the same Topic button and box.
- **Coordinators replace old rules instead of piling them up:** `ghostex coordinator remember --replaces <n>` replaces an older conflicting note in place (and shows related notes when adding), coordinators are steered away from writing side rules files, and after a smoke or test run Ghostex lists any sessions or test servers left open.

### 🔐 Permissions and Autopilot

- **One Permissions page for how agents ask before acting:** pick Ask for everything, Ask for risky things (the new default) or Skip permissions in the setup flow, in the new Settings > Permissions or in a chat's Mode menu. Skip permissions shows a notice about backups and sandboxes, asks for Touch ID, Windows Hello or your password once, and sends every delete command a Native chat runs to Autopilot's supervisor first; removing your home, system or project folder stays blocked. Folder trust, plan-to-edit, project levels and Autopilot's hard limits live on the same page, and Settings > Autopilot is now a plain On/Off switch for when you're away. The phone gets Settings › Permissions too, with a computer picker, and asks for a level once after pairing a computer that has none. Your current Agent approvals setting carries over.
- **Let Autopilot clean up folders you pick:** Settings > Permissions > Protected folders and extra guardrails has Allowed folders under Change files outside the project, shown while that limit or Delete outside the project is on. Add folders outside the project, such as a build tool's scratch folder, and Autopilot may change and delete files in them as if they were inside the project. Keys, logins and settings files stay protected inside them, your home folder and the top folder of the disk can't be added, and only you can add a folder (also with `ghostex autopilot allowed-folders`). On the computer.

### 🔔 Menu bar and notifications

- **A Ghostex icon in the menu bar or tray, even with the app closed:** it shows how many agents are working (beside the flower on macOS, as a badge on Windows and in a Linux tray, as a bar widget on Omarchy), and its menu has the sessions by project (and those of the computers you are connected to), Open Ghostex, Start at login, updates, Restart server and Stop server. On Windows the menu turns dark with a dark taskbar, stays open while agents start and finish, and Stop server asks first with Cancel as the default.
- **Stay quiet while you're looking at a chat:** with Settings > Notifications > Alert me for set to All, a finished reply in a chat you already have open and visible in a focused Ghostex window (desktop or web) no longer plays the completion sound, shows a system notification or lights up the bell's unread badge; replies in other chats, replies while Ghostex is unfocused, and waits that need you (approvals, questions, red dots) still alert ([#1312](https://github.com/maddada/Ghostex/issues/1312)).
- **Quiet the phone while you're at a computer:** phone push notifications now pause automatically while you are typing, clicking or focusing Ghostex (desktop or web) on this or any connected computer, and resume after 2 minutes away with no backfill. Security alerts and the Lock Screen Live Activity still go through; turn it off anytime under Settings > Notifications ("Quiet the phone while I'm at a computer", on by default on computer and phone).
- **No "Finished" notifications from threads or Ghostex's own helpers:** coordinator threads (on this or another computer), Autopilot's supervisor and agent-started `ghostex help ask` helpers no longer leave Finished rows in Notifications, play sounds, show banners, push to the phone or show as Finished in the Live Activity. Their waits that need you, coordinators' own Finished notifications and plain sessions are unchanged.

### 🎨 Sidebar, Spaces and Settings

- **Spaces get a logo, tint the app, and switch with Ctrl+1 to 9 on a Mac:** edit a Space to upload a picture that fills its tile in place of the icon. The logo also shows on the phone and on your other computers. The selected Space's colour now gently tints the sidebar, the top bar and the selected row; turn it off with Settings > Sidebar & Sessions > Spaces > "Tint the app with the Space's colour". On a Mac, Ctrl+1 to 9 goes to Space 1 to 9 (Cmd+Option+Shift+1 to 9 still works). All of them can be changed in Settings > Hotkeys.
- **Windows and Linux switch Spaces with Ctrl+Alt+1 to 9:** Go to Space 1 to 9 and Jump to Project 1 to 9 swap defaults on Windows and Linux, so Ctrl+Alt+1 to 9 switches Spaces and Ctrl+Alt+Shift+1 to 9 jumps to a project. Keys you already changed stay as you set them; macOS keeps Ctrl+1 to 9 for Spaces and Cmd+Ctrl+1 to 9 for projects.
- **A Sidebar page in Settings with a live preview:** Settings > Sidebar gathers every setting that changes how the sidebar looks (Preset, layout, card details, session links and more) beside a made-up sidebar that shows each change as you make it, growing a part in or outlining it before it folds away. Two new switches: hide the wide New session button (Cmd+N still starts one), and always show the new-session button on project and group headers instead of only on hover.
- **Sidebar settings tidy-up:** the rail is the only sidebar layout (Classic and the Sidebar layout setting are gone; a saved Classic choice opens on the rail), the unused Browser favicon setting is gone, and the Sidebar pages moved to Settings' Interface group.
- **Settings > Sidebar holds the sidebar's layout:** its rows now include the layout settings from Sidebar & Sessions (Project or Unified, Computers, grouping, the Moving and Working sections, session order, hiding empty projects and disconnected computers, merging copies of a repository, and the Spaces switch with its star and tint), and its preview shows each of them: grouping by tags, a Moving or Working section and the session order rearrange the made-up sidebar as you change them.
- **Session groups are a Power User Flag:** a session's menu offers Move to New Group and Move to Group only while Allow subproject session groups is on in Settings > Sidebar (off by default, with a preview); sessions already in a group stay there and can still be dragged out or removed from it. The Power User Flags fold at the bottom of a Settings page is now a plain line of text with a chevron.
- **A calmer Themes page:** a Design any theme with AI card at the top makes a theme with the agent you have (Codex, Gemini, or artwork drawn in code); the themes sit under one toolbar with Built-in, Community and Your themes tabs, four cards a page; trying a theme shows a bar with Go back and Keep, and nothing once you settle; a saved theme's actions are in a ⋯ menu on its card; Artwork pages with arrows; the Theme editor sits by the setup's title; and Colours, Window transparency, Chat, Fine-tune and Terminal colours fold into Customize this look. On the computer and the phone.
- **Choose when closing a session asks first:** Settings > Sidebar & Sessions > Power User Flags has Confirm before closing a session: Smart (asks only for a busy session or a coordinator, as before), Always (every session asks, idle ones too, so a stray click on a row's Close never closes one) or Never (no question, and a menu's Close skips its "Are you sure?" too). It covers a row's Close button, a menu's Close, Close Inactive, a tab's close button and the close shortcut. On the computer.
- **A tidier project tooltip:** resting on a project's name in the sidebar shows its name with a quiet "3 repos" or "Worktree" beside it, then short labelled rows: Folder (starting with `~`, shortened in the middle), Sessions and Changes with their numbers lined up, and On, each computer with its own icon. Rows with nothing to say, like Changes when nothing changed, are left out. On the computer and the web.
- **The security log folds open instead of being a switch:** Settings > Security's Log is one "Security log" row that says how many entries there are and whether the log is intact; click it to unfold the log. A changed log's warning shows even while it is folded, and a security row in the bell opens the log unfolded.
- **More removes ask "Are you sure?" in place:** a routine's Remove in GBot Settings > Routines and Remove project in a missing folder's popover now read "Are you sure?" on the first click and act on the second, like the menus. Two quick clicks in a row don't count, and the button goes back after a few seconds instead of waiting forever.
- **Remove and Delete buttons lose their red fill:** buttons that remove or delete something in Settings and the computer's dialogs now use the same fill as the buttons beside them, with only their label in red, like the phone's.
- **The Ghostex AI card no longer gets stuck on screen:** the card that opens when you rest on the Ghostex AI header is now drawn inside the Ghostex window, and it closes when the pointer leaves the sidebar, when you switch to another app, or when the list scrolls, so it can no longer float over other apps. Sidebar tooltips also close when you switch away.
- **Design a theme names every way to draw the artwork:** the line beside the button on Settings > Themes now says the artwork is drawn with what you already have (a Codex account, Gemini through Antigravity, or code) instead of naming only Codex.

### 🌐 Share links and remote screen

- **Share links are ready in a blink:** Ghostex gets the link ready while the Share link popover is open, so a link now takes milliseconds instead of a second or more (and the first link after turning Sharing on no longer waits half a minute for its certificate). Create closes the popover at once, a row in the sidebar shows the link being made, and a notice with Copy link says when it is ready; if it fails, the row says why, with Retry.
- **Pair a phone with a Windows PC in one admin prompt:** on Windows the phone's code no longer waits for Turn on SSH: when SSH is off, the approval card says Approve also sets up OpenSSH Server, and one Windows administrator prompt does all of it. Turn on SSH on Windows now says to click Yes when Windows asks and that the first install can take a few minutes.
- **Remote screen gets its controls, approval prompt and sharing bar (still off by default):** Settings > Remote has a new Remote screen section with its switch, the screen capture permission, File transfers, Allow agents to use this screen and the devices you always allow. A connected computer with Remote screen on shows Open Screen in its sidebar tab menu, its Settings dialog and Quick Access; the computer being viewed asks "Allow screen control?" (Decline, Allow once, Always allow) and shows a "Your screen is shared" bar with Stop sharing. Only the Ghostex app itself can answer that prompt, never an agent or the asking device. The screen window and the phone say when they wait for approval and when that computer is locked, and the phone lets you switch displays.
- **Remote screen transfers files and switches displays:** viewers can send files (not in view-only mode) and switch monitors, and with Allow agents to use this screen on, agents can take screenshots, wait for the screen and send input with `ghostex screen`.
- **Remote screen works on Linux:** computers running Hyprland, Sway, GNOME, KDE Plasma or X11 can share their screen (GNOME and KDE remember the permission so the system asks only once) and open another computer's screen in a window of their own.

### 📊 Usage

- **Usage > Limits shows what is used, every limit lined up:** on the computer and the phone each account's card lists every limit as the same row (name, a bar that fills with what is used, the % used and when it resets), with no big number, "Used up" in bold instead of a warm colour, and the limit resets left at the bottom. Long names such as "Claude/GPT 5 hours" show in full; cards stack in columns with no gaps, and a narrow window or phone puts each name on its own line over its bar. A chevron opens the account's resets, each with when it expires and its own Use, which asks "Use this reset now?" in place, saying what it clears and how many resets are left after it.

### 💬 Chat

- **The compact card picks for you after 10 seconds:** when Ghostex offers to compact a long chat before sending, the card now counts down on one of its buttons ("Compacting in 7s") and then does what you picked last time, or Compact, then send if you never picked. Your pick is remembered for every project and chat; typing, pressing the card or switching chats stops the countdown. On the computer, the web and the phone.
- **The model pill keeps its model when you open a chat again:** going back to a chat, most often one on another computer, no longer shows just "Model" in the chat box until the chat finishes loading, and asks again until it knows the model. On the computer, the web and the phone. A chat on another computer also notices within about 45 seconds when the link to it has gone silent and reconnects, instead of showing "Idle" while the agent works.
- **A message for an agent that won't start stops retrying:** a message held for a sleeping chat whose agent keeps failing to start is marked Not sent with the error and Retry after 5 failed tries, instead of trying again every minute for a day.
- **Type to reply:** select text in a chat message and just start typing: the Reply box opens holding what you type, without clicking Reply first. On by default; turn it off with Type to reply in Settings > Chat. On the computer and the web.
- **A draft that looks like it holds a key stays on the device it was typed on, without a note about it in the chat box, and links are no longer taken for keys:** a URL or its query parameters (such as `?sk=…` or `?token=…`) no longer hold Send or keep a draft off other devices, while a key pasted on its own still does. On the computer, the web and the phone.

### 📱 On the phone

- **The phone's bottom bar floats over your theme:** on the Sessions screen the bar with Voice, Search, Web, Usage and Devices is now a rounded bar floating just above the gesture handle or home indicator, showing your theme's artwork softly blurred (or the theme's own colour without artwork) instead of a black strip, and the artwork runs on to the bottom edge. Computers now reads Devices so every label fits, also with large text.
- **No computer icons on the phone unless a computer has a problem:** the row of computer icons above the tabs on the Sessions screen is gone. While every computer is connected nothing shows there; when one can't connect, turns slow or keeps connecting, one line names it ("Can't reach Work laptop", "2 computers aren't connected") and a tap opens Connections.
- **Tidier phone menus:** a chat's More sheet shows its actions as tiles in Write, Files and code, and Chat groups with Kill Session alone at the bottom; the ☰ menu keeps the everyday rows and puts the rest under More; Move to project picks the computer first; and the Prompt Editor is gone from the phone.
- **A shorter project menu on the phone:** the big New Terminal button at the top of a project's menu is gone, since the project's own terminal button next to the agent picker does the same. The menu starts straight at its rows, and a project's pinned Actions open from an Actions… row.
- **No demo offer once you have a computer:** Devices no longer shows Try demo experience under Add a computer once you have added a computer, connected right now or not. A phone with no computer still offers it.
- **The iPhone's Sessions screen no longer crashes** when an extension panel shows, for example right after reconnecting to a computer ([#1310](https://github.com/maddada/Ghostex/issues/1310)).
- **Copy diagnostics leaves out your computer's details:** on Can't reach, Copy diagnostics now hides the computer's name, address, user name, ports and other private details the same way Logs › Export does, thanks to @cagatay-io.

### 🩹 Fixes and polish

- **Mac Browser tabs no longer crash when closing with a page dialog open:** closing a Browser tab, pane or embedded page on macOS while the page shows a dialog now closes the dialog first instead of crashing Ghostex ([#1357](https://github.com/maddada/Ghostex/issues/1357)).
- **Touchscreen taps and drags work on Linux:** tapping acts as a click and a one-finger drag scrolls across Ghostex on Linux (both X11/XWayland and Wayland), leaving trackpad and mouse input unchanged ([#1301](https://github.com/maddada/Ghostex/issues/1301)).
- **Codex sign-in and CLI-saved accounts work on Windows:** Settings > Accounts > Sign in with browser now runs Ghostex's own bundled CLI instead of a Scoop or PATH shim to the desktop app, so signing in saves and registers the account instead of failing silently, and accounts saved from the command line (`ghostex account-login`, `xswap`, `cswap`) are registered automatically and appear in Settings ([#1311](https://github.com/maddada/Ghostex/issues/1311)).
- **Claude chats on Windows wait for a Claude Swap update instead of failing with "program not found":** a Native Claude chat that starts while Ghostex switches or installs Claude Swap now waits for it to finish.
- **Standing roles reach Claude Code in Native mode:** a chat started with `ghostex agents create claude --role ...` or changed with `ghostex agents role set` now gets its role line at startup, after compaction and after `/clear` ([#1358](https://github.com/maddada/Ghostex/issues/1358)).
- **Apps started from an agent's terminal no longer send as that agent:** `ghostex send-session-chat-message` run from such an app sends as you, and `ghostex agents whoami` says it can't tell who is calling, while real agent chats still prove who they are ([#1356](https://github.com/maddada/Ghostex/issues/1356)).
- **Extension panels redraw right away after taps:** tapping rows or actions in a sidebar or side panel extension (such as Pull Requests) now shows the result at once instead of waiting for something else in the window to change, and Settings > Debugging has an "Extension panels" log area to time it ([#1344](https://github.com/maddada/Ghostex/issues/1344)).
- **Tooltips with two shortcuts show one per line:** a Live page's Send tooltip now shows "Send answers" and "Pick" on rows of their own, each with its keys on the right. The voice call's hold button shows "Hold to talk" with a Space key, and your Hold to Talk hotkey on a "While typing" row below it.
- **Failed mise agent updates show the real error:** when a mise-managed agent update fails, the Updates popover tooltip and CLI output now show mise's actual error lines instead of only its "Run with --verbose" hint.
- **CLI `--no-open` and `--no-wait` work again:** in `ghostex connectors`, approval calls and `ghostex agent-cli`.
- **Short session refs prefer open sessions in the current project:** passing a short session ref (like `G…`) to `ghostex` commands such as `read-session-chat` now picks an open session over a stopped one in another project and prefers the current project first instead of failing with a multiple-match error, and `--request-id` help notes the 24-hour memory window ([#985](https://github.com/maddada/Ghostex/issues/985)).
- **Help names the right default for the computer dot:** asking Ghostex about the small dot under the computer you're on now says it is off until you turn on Mark the computer you're on in Settings > Sidebar, instead of saying it is on.

## 12.11.0 - 2026-12-06

**Ghostex 12.11.0 is out.** A faster first run that ends in a live chat, coordinators get a clearer Work panel and keep track of every ask, menus ask "Are you sure?" right in the row, a chat's pull request can be fixed and merged from its link row, and the Windows installer updates in place and keeps your data.

### 🚀 Getting started

- **A faster first run that ends in a live chat:** setup goes straight from Agents to Preferences to Start chatting, which opens a chat with your default agent and three starter tasks to pick from. The intro video and chat import are still in the sidebar card, the menu and Tips > Setup.
- **Continue without an agent that won't connect:** when an agent fails to connect during setup, you can try again or go on without it and connect it later in Settings > Agents.
- **Your phone, when it helps:** the sidebar shows one card at a time: update the Ghostex app on your phone when it is too old, follow an agent on your phone after one waited for you while you were away, or a slim Connect a Phone entry you can hide.
- **New chats start on an agent you have:** with no agent picked yet, a new chat starts on your default agent, or the first one installed, instead of Codex, so a first chat no longer fails on a computer without Codex.

### 🧭 Coordinators

- **A clearer Work panel:** waiting items show plain pills (Overdue 1d, Due today, Every 7d, Phone update), finished items say where they landed ("In your app after the next rebuild", "On the phone"), and a bar at the top counts what finished since you looked, with Mark seen. An item you asked for before says so, and opening it shows your own words with a checklist per ask. A big item can hold smaller ones and shows "2 of 3 items done".
- **Answers as Live pages:** a new switch in Settings > Coordinators > Playbook (off by default) reminds a coordinator to put a long answer or table on a Live page instead of in the chat.
- **Coordinators keep track of every ask:** each thing you ask a coordinator is kept until it becomes work or is set aside with a reason, so nothing you ask gets lost. Finished items older than two weeks move to a searchable archive instead of being deleted, and work can move to another coordinator.
- **Work is marked done only once it has landed:** a finished item says where it went (on main, in your app, in a release, on the phone), and a coordinator can't finish one while its thread is still working or its pull request is still open.
- **See which Live pages are still coming:** the coordinator's Inbox has a Being built row beside Snoozed and Recent that lists every page you asked for that isn't ready yet, in your own words, with who is making it, when you asked and how far along it is (Stopped ones have Restart and Drop). A page leaves the list when it is shown. On the computer, the web and the phone.
- **Waits you can trust:** a coordinator waits on something real: a question, another item, the next release, phone update or rebuild, or a date. A question left unanswered for a day moves to Needs you, due dates come up on the day, weekly chores come back on their own, and dropped items stay dropped.
- **Live pages always reach Needs you:** a page a coordinator shows lands in Needs you even when it forgets to mention it, and two pages can't use the same question number.
- **Coordinators hear about loose ends on their own:** Ghostex tells a coordinator about work that needs attention as soon as it changes, gives it a short summary of open work after a /clear or a compaction, and finished threads no longer hide under Later.
- **Shorter built-in rules for coordinator threads:** threads start with trimmed reporting and handover rules while keeping every rule.
- **Every enabled OpenCode model shows in Settings > Coordinators:** thread models and the coordinator setup list now include every model you enabled in OpenCode, including ones named Flash and older generations next to newer ones ([#1268](https://github.com/maddada/Ghostex/issues/1268)).

### 🔗 Links and changes

- **Act on a chat's pull request from its link row, and compare Changes with any branch or one commit:** a PR link row now has Fix (puts a task for the failing checks in the chat box), Resolve (the files that conflict with the base), Merge (Ready on a draft) and a menu with Watch this PR and Close PR; a watched PR tells the chat's agent when its checks, reviews or conflicts change. Changes can now show a branch against any branch you pick, or what a single commit changed. On the computer and the phone.

### 💬 Chat

- **/clear waits for your next message, with undo:** in a Claude Code or Codex chat, /clear now puts "Your next message starts a fresh session." on top of the chat box with Keep this session, and your next message clears and sends. A sent /clear shows as a "New session" divider.
- **See a new worktree's setup as it runs:** a new chat moving into a worktree shows its steps (create the worktree, the project's setup command, start the agent), with the setup command's last lines behind a chevron; afterwards a "Worktree ready from main in 27 s" line stays at the top of the chat and shows the steps again when clicked.
- **Show a line of your own in a Claude chat's status line:** turn on Run a status line command in Settings > Agents > Claude Code > Chat (with Experience > Advanced and the Chat Status Line extension on), type the command and press Save, then pin Status command in Customize session details. It runs beside Claude's own status, at most every 5 seconds per chat, and only you can turn it on. Thanks to @roypadina ([#1047](https://github.com/maddada/Ghostex/issues/1047)).
- **Return sends from a hardware keyboard on the phone:** with a keyboard attached to your phone or tablet, the chat box follows the same Settings > Chat > Send with as the computer: Return sends and Shift+Return adds a new line, or Cmd+Return (Ctrl+Return on Android) sends and Return adds a new line. It comes with the next phone app build.

### 📌 Sidebar

- **Autopilot gets its own button on the rail, and computers get short names:** Autopilot's chats leave the Ghostex AI section for a new Autopilot button on the rail (shown while any computer has one, with a dot when one needs you), on the computer and the phone. Ghostex AI and Autopilot rows show a short name for each computer, which you can set in Settings > Remote, with the full name on hover.
- **A warning when your computer is slowing the agents down:** a chip in the sidebar's top row says "Memory low" or "Disk almost full" (under 20 GB free), with the reason on hover; clicking it opens Resources, and it goes away by itself once there is room again.

### 🌐 Browser

- **Rename, give an icon to and delete Browser profiles:** the Browser toolbar's Profile menu has a new Modify... row that opens Settings > Browser Profiles, next to Settings > Browser. There you can rename a profile, pick an icon for it (shown on the Profile button and on its pages' tabs), or delete one you no longer need: Ghostex asks first, names the projects and links still using it, moves their pages to the Default profile and removes the profile's cookies, sign-ins and history. Thanks to @AntonEriksson978 ([#1261](https://github.com/maddada/Ghostex/issues/1261)).

### 🔒 Security

- **Approval cards work from the keyboard:** Tab and Shift+Tab move between Deny and Approve with a visible ring, Enter or Space on Deny denies, and Cmd+Enter (Ctrl+Enter on Windows and Linux) approves, shown as a small "⌘ ↩ to approve" key cap at the left of the buttons; plain Enter or Space never approves.
- **Your phones hear about a device or computer waiting to pair or link:** when a phone or computer asks to pair with a computer, or another computer asks to link its agents with it, that computer's paired phones get a notification ("A device asks to pair with <computer>" or "A computer asks to link with <computer>"); tapping it opens that computer's Approvals, where you compare the words and approve.
- **One approval links two of your computers both ways:** with `ghostex computers add`, when the Ghostex app you approve the first ask in also owns the computer you ran it on, the same Approve links back too; when that computer requires Touch ID or your password to approve, Ghostex asks for it first.

### 🐧 Linux

- **Ghostex no longer crashes on Linux when no X11 display answers:** starting Ghostex with an unreachable `DISPLAY` (such as a stale `:0` after XWayland stopped) now prints a clear message and exits cleanly instead of crashing on startup ([#1246](https://github.com/maddada/Ghostex/issues/1246), [#1262](https://github.com/maddada/Ghostex/issues/1262)).
- **Clients no longer hold port 58744 by connecting to themselves:** while Ghostex's background service is stopped, clients retrying the local port on Linux could be given port 58744 as their own and connect to themselves, blocking the service from starting until a reboot. Every Ghostex client now notices and resets such a connection before retrying, and the background service explains that case plainly if another program holds the port that way ([#1243](https://github.com/maddada/Ghostex/issues/1243)).

### 📊 Usage and accounts

- **Usage's chart fills its column:** in Cost and Tokens the chart now reaches down to the last agent beside it instead of leaving an empty area under it, and "Reading 2 computers…" moved to the top bar after the dates, where hovering it shows each computer's progress without moving anything else.

### 🩹 Fixes and polish

- **The Windows installer updates an existing install again, and keeps your data:** running Ghostex Setup from the website over Ghostex you already had could stop with "The bundled installer exited with code 1" when another program had a file open in Ghostex's folder, and when it worked it deleted the data Ghostex keeps in that folder, such as browser history and installed extensions. Now it updates the app in place and keeps that data, and if something still blocks it the message says what to close and where the log is.
- **Menus ask "Are you sure?" right in the row:** in the computer's right-click and ⋯ menus, a row that closes, deletes or removes something (a session's Close, Close Below, Close Inactive, Close Project, a group's Close, Close All, Delete in the Files list and on a Kanban card, Close Other Tabs, Delete in Quick Access, a department's Remove Department, and Restart, Quit and Quit & BG Service in the sidebar's menu, and more) now changes to "Are you sure?" in the same spot on the first click, with the menu still open, and acts on the second click. Two quick clicks in a row don't count, and the row goes back after a few seconds. This replaces the Close group and Remove Department dialogs; once a department is removed, a message says its GBots stay, in no department. Quick Access's Session: Close, Restart Ghostex, Quit Ghostex and Quit Ghostex & BG Service ask the same way (the row goes back when you move to another row or type), and so does the Remove Department button in GBot Settings.
- **Connecting a computer to a Windows PC running Ghostex in WSL finishes again:** after you approved the code on the PC, the Mac or iPad could wait on "Waiting for you to approve" forever, because WSL's network dropped Easy Connect's larger packets. Easy Connect now uses its relay on such a network, and if the other computer stops answering after approval the dialog says so and offers Use SSH details instead of waiting ([#1271](https://github.com/maddada/Ghostex/issues/1271)).
- **Use SSH details straight from a failed connect:** when connecting a computer was approved but couldn't finish ("Can't reach" or "Lost touch"), the message now has a Use SSH details button that opens the SSH details form directly. On the computer and the phone.
- **Pick how long a secret is kept:** the private secret card now has a Keep menu. Secrets you give an agent are kept with no expiry by default, or for 1 week or 1 month if you pick it, instead of being deleted after 24 hours.
- **Live pages keep the reading column:** a Live page an agent wrote without Ghostex's page layout no longer stretches across the whole window; it gets the same centred column, including pages already sent and on older phone apps.
- **Icon and project dropdowns in Settings open downward, on your current choice:** the Icon list of a Browser profile or an action, and the Projects page's project list, now open below the field whenever they fit there, scrolled to the current icon or project with it highlighted.
- **Rail tooltips read on one line again with the sidebar collapsed beside a web page:** they showed one letter a line; now they open beside the icon over the page.
- **Queued messages show their pictures:** a queued message's row above the chat box says "Image #1" for a pasted picture instead of its whole file path, and opening the message shows each picture as a thumbnail you can click to see full size, on the computer and the phone.
- **No project no longer ends with a New Chat row:** the sidebar's No project list shows only its chats, on the computer and the phone. Start a chat there from its header's New Chat, the New session button or the sidebar menu.
- **Slimmer cards in the chat:** the one-line cards (edited files, tool call groups, messages to other agents, the "Worked for" fold and the like) are as compact as the tool calls inside them, with no background; an opened card's contents sit indented under a thin line. The phone matches.
- **Grok Build updates again when it is signed out:** Updates no longer fails with `unknown channel "unified"` for a Grok Build already on the unified build; it runs `grok update` there, and only switches an older build to the unified channel.
- **A put-aside Live page shows only in its own chat:** a page you put aside left its pill above the chat box of a chat in another project too; now its pill shows only in the chat the page came from.
- **Text for a chat no longer lands in another project's chat:** a chat's starting text, or Files view notes sent to an agent, could end up in a chat of another project if you switched projects at that moment; now it only goes to its own chat.
- **Reference in chat reaches a side chat:** using Reference in chat on a Live page opened from a chat in the side panel now puts the reference in that side chat's box, instead of leaving it waiting for the same chat to open in a tab.
- **Live page answers send without the wait:** Ghostex saves your answers right away and keeps trying in the background. If the answers still cannot reach the chat, Ghostex tells you why and lets you send the saved answers again.
- **Autopilot no longer blocks a connector message for its wording:** a Discord, Slack, email, issue or doc message that mentions "login", "billing", "checkout", "discord" or "slack", or quotes a command like `git push origin main` or `gh pr merge`, is no longer declined as a sign-in, payment, push, merge or public post. Actual sign-ins, payments, pushes, merges and releases still follow your hard limits, and posting through Discord, Slack, email or X still follows your Post publicly switch.

## 12.10.1 - 2026-12-05

**Ghostex 12.10.1 is out.** Ghostex gets past a taken port on Linux, and `/compact` no longer rings as a finished reply.

### 🐧 Linux

- **Ghostex gets past a taken port on Linux:** when its own stuck background service holds the port after login, the next start ends it and takes over, and when another program holds it, the message now names that program and its process number ([#1243](https://github.com/maddada/Ghostex/issues/1243)).

### 🩹 Fixes and polish

- **No "finished" notice after `/compact`:** compacting or clearing a chat, or running a Claude Code command that gets no model reply (such as `/context`), no longer marks it as finished with a dot, sound or notification. Real replies notify as before.

## 12.10.0 - 2026-12-05

**Ghostex 12.10.0 is out.** Import your chats from Claude Code, the Claude desktop app and T3 Code, Usage opens beside your sidebar and adds up cost and tokens for many more agents on the computer and the phone, coordinators show every thread's waits in their own chat, Settings becomes a window you can move with a simpler sidebar, side panels pop out per project, OpenCode gets a default model and effort, chats open at once on their saved copy, and a long round of fixes.

### 📊 Usage and accounts

- **Use a Claude or Codex limit reset from the CLI:** `ghostex accounts use-reset <number|email>` spends one available limit reset (soonest expiring by default, or `--reset <n>`) and prints the outcome and updated usage reading, so an agent can use a reset for you when you ask.
- **Usage opens in the main area, beside your sidebar:** the Usage button in the rail, Open Usage in Commands and its hotkey show it where your chat shows, with the side panel closed and the sidebar left as it was, and the same button, Escape or opening a session takes you back.
- **Limits shows each account once:** an account your other computers also read is one card, with the newest reading any of them has, instead of a card per computer. A computer that couldn't read the limits no longer hides one that could.
- **Limits is easier to read:** each account is a card that shows how much is left of its closest limit as a big number, with the accounts closest to a limit first. Bars now shrink as you use them, a limit with 15% or less left turns warm, an account whose limits couldn't be read has Try again, and Cursor, Copilot and Antigravity show their own logos. The days list and computer choice are hidden while Limits is open.
- **Cost and Tokens on the phone:** a usage pane now has Limits, Cost and Tokens at the top. Cost and Tokens show the same numbers as Usage on your computer, for all your paired computers together; drag on the chart to read a day, and tap a model to see its details or set its price.
- **See each computer while Usage loads:** Cost and Tokens, on the computer and the phone, open with a Computers card that shows each computer as it is read and counted ("1 of 3 computers counted"), with Update for a computer whose Ghostex is too old and Try again for one that didn't answer. It folds away once every computer is counted. While a computer is read again, its figures from last time show with a note that they aren't the latest yet, and a skeleton of the chart shows until the first figures arrive.
- **Usage counts Antigravity too:** Cost and Tokens show Antigravity's cost and tokens next to Claude and Codex, on the computer and the phone, read from the files Antigravity keeps on each computer.
- **Usage counts OpenCode, Grok Build, OpenClaude, Pi and OMP:** Cost and Tokens list every agent a computer has records for, on the computer and the phone, read from the files each agent keeps there. Cost is the public API price; a model without one uses the cost the agent recorded itself, so more models are priced.
- **Usage counts Kimi Code, Command Code, CodeBuddy, DeepSeek Harness, ZCode, Hermes and Empryo:** each shows in Cost and Tokens, on the computer and the phone, once a computer has its records. A local model Empryo runs (LM Studio, Ollama) counts as $0 instead of Unpriced.
- **Switching a Native chat to another account works in one click:** the switch no longer fails with "The new account isn't ready yet" while the agent is already busy on the new account.
- **The "running low" card goes away as soon as a coordinator moves to another account,** or updates when one of its threads still uses the old one.
- **The "running low" card no longer offers an account that is already out on your model:** an account whose last usage reading shows your model's limit full is named as full, and an account whose usage couldn't be read because its sign-in was renewing reads again as soon as it renews.

### 💬 Chat

- **A chat opens on its saved copy right away while Ghostex is busy:** you see its messages and model at once, a small "Updating" line above the chat box shows until Ghostex answers, and after 10 seconds it says the copy may be out of date, with Try now. Long chats now keep their newest messages in that copy, a chat updates as soon as Ghostex answers again instead of up to 15 seconds later, and a chat no longer shows a Terminal card when its terminal is slow to open.
- **The Background chip opens Session details at Background tasks:** the panel keeps the card at its top while the rest of the panel fills in, instead of letting later cards push it out of view, and the card's outline flashes twice so you see where it is.
- **A tidier Background tasks card:** its title row says how many commands are running and has a small Stop all button, every row lines up on one grid of icon, name, time and stop button, and the big red Stop background work row is gone from the card, on the computer and the phone.
- **Your messages and the chat box are see-through with the built-in themes:** the theme's artwork now shows softly through your message bubbles and the chat box, on the computer and the phone, and through the Inbox above the chat box on the computer. A colour you picked yourself keeps its own see-through amount.
- **Import your chats from Claude Code, the Claude desktop app and T3 Code:** Import Chats... in the sidebar's menu (also an onboarding step, a card for new users, Import from computer in the phone's menu, or `ghostex import-chats`) brings them into their project folders as sleeping chats that resume with their own agent, continues a chat whose history is gone right in Ghostex when you send it a message, shows pictures pasted straight into Claude Code as thumbnails like ones pasted in Ghostex, and lists only new chats when you run it again.
- **HTML, SVG and PDF links in chat open in your browser:** a click opens them where web links open (Settings > Browser > Open links in), with the page's scripts, styles and pictures, for a chat on this computer or another one. A new HTML, SVG and PDF row in Settings > File opening picks Files or an app instead. Files a browser shows well also get Open in Embedded Browser and Open in External Browser in their menu, a file too big for Files offers Open in VS Code, and on the phone holding the file offers Open in Browser.
- **Full permissions in Claude chats stops asking about longer commands your ask rules don't match:** each part of a command like `cd app && npm test` is checked against your own Claude ask rules, a card shows only when one really matches, and it names the rule and the part.
- **Never stop for approvals:** a new switch in Settings > Agents > Defaults (and on the phone's page for a computer) lets Native chats in Full permissions run every command and edit right away with no approval cards, at your own risk. Removing a whole home, system or project folder is still refused, and turning it on asks you to confirm and then for Touch ID, Windows Hello, Face ID or your password.
- **The marks on the right of a chat take you to the very bottom:** clicking the last mark now scrolls to the end of the chat instead of to the top of your newest message, and a new mark below it always does.
- **A new OpenCode chat starts on OpenCode's own default model and effort:** the model set in OpenCode's settings and the effort set for that model, instead of the newest model in the list on its middle level. A coordinator on OpenCode no longer loses levels such as High from its effort picker.
- **Choose OpenCode's default model and effort in Settings > Agents:** new OpenCode chats and threads start on the Default model you pick in OpenCode's row, with a Default effort under it listing that model's levels. This also applies to Terminal-based chats started from the board, automations, and worktrees. A model you pick in an OpenCode chat no longer changes OpenCode's own settings file, so OpenCode outside Ghostex keeps its default; Ghostex remembers your last pick for new chats, as it does for Claude and Codex.

### 🧭 Coordinators

- **A coordinator's answer to your question shows as its reply, not "ok":** when Ghostex's own note reached the coordinator together with your question, it answered and then said "ok" to the note, and the chat showed that "ok" with the real answer folded away under Worked for. The "ok" is now hidden there, on the computer and the phone.
- **Answer every thread's wait from the coordinator's chat:** a thread at a usage limit, signed out, asking a question on its screen or stuck on a screen Ghostex can't read now shows its card in the coordinator's chat too, with Use another account, Wait, Stop, Sign in again or the screen's own choices, and your answer goes to the thread. The Needs you row above the chat box shows the card's buttons in place of Open approval, an OMP approval that only shows in its terminal gets Open terminal, and the red Approvals pill is now called Needs you. The same on the phone.
- **Autopilot answers at once and says what it is doing:** no more minute-long wait before it answers a card. The card it is looking at says so, also in the coordinator's chat, with Leave it to keep that one for yourself, what it did shows as one "Autopilot did 3 things" card you can open, the usage-limit switch card says Autopilot made the switch, and When it asks a question adds Right away. On the computer and the phone.
- **A thread on another computer is answered from the coordinator's chat too:** its approvals, usage limits, sign-ins and screen questions show the same cards there, and your answer goes back to that computer. A computer on an older Ghostex still asks you to answer in the thread.
- **Settings > Coordinators:** pick the agent, model and effort threads use for large, focused and simple work, what happens when usage runs low, and which computers threads run on, once for every coordinator. A new coordinator skips the setup questions, and the page shows which coordinators missed a rules change, with Tell it to re-read.
- **Beads can go to the coordinator:** in a project with a coordinator, a card's start button reads Send to coordinator or Start new session, and its arrow picks the other way, which becomes that project's default on the computer, the web page and the phone. The coordinator gets the bead and links the session it starts to the card, which then moves to In Progress. A project with no coordinator keeps a plain Start new session button.
- **Recent remembers a whole day of answers:** the drawer under Needs you keeps everything you answered in the last 24 hours, with the same icon each item had while it waited, in green. It shows the newest five, See all answers opens the rest with a search, and clicking an answer shows it again, read only: the question, its details and what you picked or typed. On the computer and the phone.
- **Closing a coordinator leaves no workers behind:** its Done threads close with it too, also its threads on your other computers, and restoring it brings back only the ones that weren't Done. Threads no longer show in Previous Sessions or in session search, on the computer, the web page and the phone; coordinators still do.

### 🗂️ Chat list and projects

- **Session order in the Project sidebar:** order a project's sessions by recent activity, alphabetically, by when they were created, or by hand (drag them, including sessions on your other computers), in Settings > Sidebar & Sessions or the sidebar's Sort & Filter menu. The phone's project list follows the same order, thanks to @roypadina.
- **Change Session order from the phone:** the phone's Settings > Sidebar & Sessions and its Sort & Filter menu have the same four orders, and a pick there changes it on your computers. A computer with an older Ghostex asks to be updated first.
- **Tag filters have their own submenu:** in the Project sidebar's Sort & Filter menu, the tag rows moved from the end of the page into Show only tagged, its last row, which is ticked while a tag filters the list. The same on the phone, where Clear filter is at the bottom of Show only tagged.
- **The repo count moved into the project's tooltip:** a project that spans several repos no longer shows "12 repos" after its name in the Project sidebar; hover its name to see it.
- **No more "Git: not a repository" for a project made of several repos:** its tooltip leaves that line out, since the repo count already says what it is.

### ⚙️ Settings

- **Settings is a window you can move:** drag it by its top edge anywhere, onto another screen too, and it opens where you left it next time. It stays open while you click in Ghostex, switch apps or open other dialogs, and closes only with its × or Escape.
- **A simpler Settings sidebar:** Updates and Experience sit on their own at the top of the icon rail and About at its bottom, Keys is now called Input, and in Themes the chat's colours (Your messages, Chat box, Cards, Accent) moved under More theme colours, which stays closed until you open it.

### 🔄 Sync

- **Pick a primary computer for your settings:** in Settings > Sync, Use settings from picks one computer whose settings your other computers and phones use, for everything that syncs. The pick holds everywhere, settings that follow it show "From" and its name, a change made on another computer changes it on the primary too, and while it is offline the others keep what they got. Settings that belong to one computer, like the glass picture and zoom, stay on each computer.

### 🪟 Side panel

- **Pop out the side panel from the work area header:** a new button right of the side panel toggle, always shown, puts the project's side panel in its own window, or brings that window to the front when it is already out.
- **A popped-out side panel keeps its project:** switching the main window to another project leaves the window showing its own project's tabs, all of them working, and each project's panel can be out in a window of its own at the same time.

### 🩹 Fixes and polish

- **Settings stays dark over a Picture artwork:** with an artwork's Style set to Picture, Settings no longer turns light grey; it is the same dark blurred glass as with ASCII or Dither, and follows your Dimming.
- **A calmer ⋯ menu at the top right of a chat:** its buttons are listed without the This chat, Project and Agents titles over them, and Customize header buttons at the bottom opens Settings > Extensions where the header buttons are turned on or off.
- **Power User Flags stay hidden on Chill and Regular:** picking Chill or Regular one area at a time in Settings > Experience now hides them too, people who were put on Advanced without ever choosing it go back to Regular, and on Linux and Windows a changed Mac-only setting no longer opens a page's Power User Flags.
- **A Live page window stays where you put it:** a page pushed partly past the edge of your screen, to sit beside the main window, no longer jumps back to the middle of the main window, and the next page opens in the same spot at the same size. Only a spot that is no longer on any screen brings the page back over the main window.
- **Chats and terminals keep opening right after Ghostex starts:** on a Mac or Windows computer short on memory, Ghostex could stop answering for half a minute or more soon after a start, while it began watching your projects' folders for Git changes. That watching now happens on the side, so everything else keeps answering.
- **Session details and branch counts show up within seconds after a start:** on a busy Mac or Windows computer, a session's Changes, its branch and line counts, and Session details could take from 10 seconds to a minute and a half to appear while Ghostex began watching the session's folder. They now show within about 2 seconds.
- **Ghostex is lighter on your Mac's file-watching service:** it now watches each project folder once instead of up to five times, leaves build folders such as `target/` and `node_modules/` out of the watch, and checks a project at your home folder (or a very large folder outside Git) every 30 seconds instead of watching all of it.
- **No more "Terminal took too long to open" when nothing timed out:** a connection to Ghostex's background service that closed before a request went out is now tried again on its own, and when it still fails it says Ghostex isn't responding.
- **People you share a Live page with can send their answers again:** every send from a shared page was refused with "Answers include a field that does not belong to this page's questions", and a page's count of answered questions could be off. Both read the page's questions the way the page shows them now.
- **Notes typed on a Live page survive a dropped connection and a restart:** the computer and the phone keep what the page hasn't saved yet and send it when the connection or the page is back, and quitting the app saves a page from another computer before the connection closes.
- **Scrollbars can stay on screen:** Settings > Interface > Window & Layout > Scrollbars picks System, Always or While scrolling. System, the default, keeps them up when your computer asks for always-visible scrollbars (Windows' Always show scrollbars, macOS's Show scroll bars: Always, GNOME with overlay scrolling off). Scrollbars are now a thin line that widens when the pointer comes near, in the chat, Settings, the sidebar, Quick Access, the Beads view and terminals, thanks to @netclectic.
- **Notices are cards now, with the button that fixes them:** about 30 places on the computer that said "this is off", "nothing here" or "couldn't load" in one grey line now show a small card with a title and a button such as Turn on Sharing, Switch to Advanced, Try again or Update that computer.
- **Copy image works in right-click menus:** in a Live page window, Copy image, Copy link address and Copy image address did nothing, and Copy image did nothing in the Browser either. They now put the picture or the address on your clipboard, and a picture that can't be copied says so.
- **Notes typed into a Live page are no longer lost:** a page stopped saving what you typed after a few seconds of typing, so a restart before you sent it lost your notes. Every change is saved again, a page can hold notes as long as you write, a save over a dropped link is tried again once the link is back, two computers with different clocks no longer drop each other's text, and someone answering a page you shared can send long notes too.
- **A coordinator's row speaks for its threads:** its threads no longer show status dots in the sidebar, and computer tabs, Spaces and folded headers stop counting them. While any of its threads is working, the coordinator's row shows the yellow working dot, even when the coordinator itself is idle. When a thread needs your approval, the coordinator's thread count turns red as before; when it waits on you for something else, such as a sign-in, the coordinator's row gets a red dot. The same on the phone.
- **`ghostex settings open --tab` opens Autopilot, Updates, Sync, Boosts, Sharing and Dictation too:** `autopilot`, `updates`, `sync`, `boosts`, `sharing` and `dictation` were missing from the pages the command accepts.
- **Sessions on screen no longer fall asleep while the command panel is open:** the computer turned down the app's whole list of sessions to keep awake because of the panel's own terminal, about once a minute.
- **Release notes are one click from Settings > Updates,** on the computer and the phone, and the phone's Updates page now leads with the Ghostex version it really runs, so a phone that got the newest version over the air no longer looks out of date.
- **Linux: smaller downloads, and Easy Connect is more secure:** the packages are about 15 MB smaller, with no separate setup program. Ghostex downloads its own checked Easy Connect helper when you first use Easy Connect. If that gives Easy Connect a new address, a one-time notice lists your devices with Reconnect for each.
- **Moving the mouse over a terminal app no longer redraws the terminal when nothing changed,** so apps that track the mouse use less CPU, thanks to @ghulammuzz.
- **Messages to Codex 0.174 arrive again:** Codex's newest version can draw its input box between two lines, and Ghostex now sees it there, so messages from other agents and coordinators, and anything waiting in the queue, go through instead of waiting forever.
- **Typing into a chat that sat idle no longer loses the first letters:** the chat box keeps every key, and the agent starts again when you send.
- **An extension's background helper no longer keeps running after Ghostex restarts:** if Ghostex was closed without stopping it (a crash or a forced quit), Ghostex stops it on its next start, or when the extension is updated, removed or turned off.
- **Windows: hovering the hidden sidebar no longer leaves a stuck grey panel:** clicking something in the sidebar that floats out from the left edge used to leave an empty grey panel on screen until you restarted Ghostex. It now goes away as it should.
- **Ghostex no longer closes on some chat messages:** a message with a code block left open inside a list, a dash-underlined heading followed by `---` lines, or (when read aloud) a `---` at the very top could close the app a few seconds after opening (GitHub #1161). These now show normally, and a message the Markdown reader still can't handle shows as plain text instead of closing Ghostex.
- **Chats start with Atuin's pty-proxy turned on,** in zsh and fish, instead of staying on "starting". If an agent still never comes up within a minute, the chat now says it didn't start, with Try again and Terminal view.
- **Live pages always show your artwork or wallpaper behind them:** a page that colours itself no longer covers the top of its window and leaves the artwork below. Colours stay on its cards and panels, and the page check tells agents.
- **Windows and Linux: a Live page's scrollbar is just the bar you drag:** no track behind it and no arrow buttons when you point at it, in the same colour as Ghostex's other scrollbars. A page that styles its own scrollbar keeps its own.
- **Escape skips the intro video when Ghostex first starts,** thanks to @TheOrcDev.
- **Moving a Session Tag moves only that tag, and the others keep their places,** on the computer and the phone, thanks to @cagatay-io.
- **Claude chats on Ultracode stay on Ultracode when they wake or restart,** instead of coming back on xHigh or Max, so a coordinator's effort picker keeps offering Ultracode too.
- **The Inbox above the chat box opens and closes smoothly:** Snoozed, Recent, Show more, page groups, sources and command output slide open instead of jumping, on the computer and the phone.
- **Your computer's log now says when and why a paired phone lost its link:** cut off, silent for two minutes, or fallen behind, so a report about a phone that keeps disconnecting shows which. A phone that left the network no longer keeps its link open on the computer.
- **The phone reconnects on its own after a connection gets stuck:** it no longer sits on Reconnecting… or keeps a picture spinning until you force-quit the app. It gives up on the stuck try and connects again, and a picture that can't upload is marked failed so Send can retry it.
- **Changing Pinned order re-sorts your pinned sessions right away** in the Project sidebar, instead of waiting until something else in the project changed.
- **Opening a GBot's chat no longer jumps the sidebar to Other:** it stays in the Space that shows Ghostex AI, where the chat is listed.

## 12.9.0 - 2026-12-03

**Ghostex 12.9.0 is out.** Ghostex speaks 10 more languages, Themes gets separate Dark and Light setups, a new Usage window adds up cost and tokens from all your computers, the chat box suggests your next message and mentions models and pull requests, Grok Build usage shows in the sidebar, and a round of chat, terminal and Windows fixes.

### 🌍 Languages

- **Ghostex in 10 more languages:** pick Bahasa Indonesia, Русский, 简体中文, 日本語, Français, Deutsch, Português (Brasil), Español, Polski or Türkçe in Settings > Experience > Language, on the computer, the browser build and the phone. Ghostex starts in English until you pick one; chats and what agents write stay as they are. Only English is built in: a language downloads when you pick it (about 150 to 200 KB), with a status line under the row and Try again if it fails.

### 🎨 Themes

- **Themes has separate Dark and Light setups:** "Ghostex uses" (Dark, Light or Auto) sits at the top of Settings > Themes, and each setup keeps its own themes, colours, transparency and artwork, so a change to one no longer moves the other. With Auto, a sun or moon button switches which setup you edit and shows it live while you do.

### 📊 Usage and accounts

- **A new Usage window shows cost and tokens from all your computers:** what your agents used and what it would cost at API prices, for today, 7, 30 or 90 days, by computer and agent. Open it from the Usage button in the left rail or Open Usage in Commands.
- **Grok Build usage shows in the sidebar meters,** the usage popup and Settings > Accounts > Add account > Grok Build, read from the sign-in the Grok Build CLI already has.
- **Account warnings name each account by its short name and count only the model the chat uses,** and a signed-in account whose usage can't be read right now gets a Switch to it item.

### 💬 Chat

- **Native Claude chats suggest your next message:** after a reply, the empty chat box shows Claude's guess in faint text; Tab puts it in the box to edit or send, and Esc dismisses it. Turn it off with Suggested prompts in Claude Code's settings under Settings > Agents.
- **Type @ to mention a model:** the @ list shows your project's files, then the models of every agent you turned on, and a pick adds a model pill that the agent reads as plain words.
- **Type # to pick a pull request:** the chat box lists the project's open and recently closed pull requests, and the agent gets the pull request's link.
- **Copy a table for chat apps or as a picture, and see maths typeset:** a ... button under a table copies it as lined-up columns for Slack, Discord or Teams, or as a picture, and LaTeX formulas in Native chats are typeset.
- **History shows "Answered" cards for Live pages and question forms:** a message that answered a page reads Answered "Receipt layout" page with the Inbox's page or form icon instead of the raw answers, pressing it opens that page or form again, search finds it by its title, and every other card shows a gray chat bubble.
- **Save as Boost shows only on your own words,** not when you select text in an agent's reply, on the computer and the phone.
- **On the Regular experience, a Native chat no longer offers Switch to Terminal-based;** a Terminal-based chat still offers Switch to Native, on the computer and the phone.
- **Videos and audio on Live pages and in Ghostex Apps never play on their own:** press play to start them.

### 🗂️ Chat list and projects

- **Chat list actions have Undo:** pinning, parking, snoozing or closing a chat shows an Undo toast.
- **Idle chats park themselves:** Settings > Session parking gets Park idle sessions after (Never, 3, 7, 14 or 30 days, 7 by default) and Park a session when its pull request merges. Pinned, snoozed, working and coordinator chats are skipped.
- **Drop files onto a chat in the list:** the row shows a drop ring, and letting go opens that chat with the files in its chat box.
- **Snooze until a date and time you pick.**
- **Session details has a Related card** listing the chats this one was forked from, its side chats and forks, and the chat it was handed over from.
- **Collapsed project rows show overlapping status dots instead of counts,** as coordinator rows do, on the computer and the phone.
- **New worktrees run the setup commands from a repo's Cursor or Conductor file,** after you trust that project once, and Conductor's archive script runs before a worktree is deleted.
- **Code colouring for ten heavier languages downloads on first use:** SQL, Kotlin, C#, Swift, Scala, C++, Ruby, PHP, Elixir and PowerShell download in the background the first time a file, a chat or a diff needs one.

### 🤖 Agents

- **Cursor CLI is no longer offered for new chats,** because Cursor's terminal agent is now part of Grok Build. Open Cursor sessions keep working. It will be removed in the next release.
- **A custom agent that works like OMP runs its own Command (#1091):** in Native mode too, and it starts on the model its command picks instead of the last one picked for OMP.
- **Autopilot never approves changes to any Claude config folder on its own,** including Claude Swap account profiles and a `CLAUDE_CONFIG_DIR`, as it already did for `~/.claude`.
- **A new Native Claude chat shows its reply** instead of a "Not confirmed" card with no answer.

### 🧭 Coordinators

- **Sessions that report to a lead (GitHub #985):** a Native Codex that hides Ghostex's variables can tell which session it is again, the answer a background job brings back after the session said it was waiting now reaches the lead, and `ghostex agents unlink` works on a closed session.
- **Threads that another computer's coordinator starts on this computer sit under that coordinator** in the project list that shows every computer.
- **A finished Grok Build turn no longer reads as "Approval needed"** to its coordinator and in the phone's inbox.

### 🌐 Browser and Live pages

- **The browser component downloads by itself:** when it is missing, Ghostex fetches it in the background at launch, while first-run setup is on screen, on macOS, Windows and Linux.
- **Ghostex says when the browser component could not be downloaded:** the Browser, Live pages and other web views show "Couldn't download the browser component" (or that you're offline) with a Try again link instead of loading forever, and show how far the download is while it runs.
- **Windows: a Live page opened in its pop-up window no longer flashes a grey box** before the page draws.

### 📱 On the phone

- **Dictate on the phone itself:** Settings > Voice > This phone > Dictate on this phone (off by default) uses the phone's own speech recognizer, and when the computer can't transcribe, the microphone offers a dictation app, the phone, or setting up Hex on the computer.

### 🩹 Fixes and polish

- **Paste in terminal types the command at the prompt without running it,** so you can edit it and press Enter yourself, and a terminal's right-click menu has Select All.
- **Windows: clearing a PowerShell prompt line no longer types ^U or presses Escape:** Paste in terminal and messages sent to a plain PowerShell terminal clear the line cleanly first.
- **Typing right after switching chats no longer loses letters:** keys typed while the chat you left still held the keyboard now land in the chat you switched to. Diagnostic logs also note once why they are empty when an area is on but Show debug UI controls is off.
- **Quick Access never cuts off its footer tabs,** and its Sessions search reads "Search sessions and messages...".
- **`ghostex sessions` works inside Codex's sandbox.** It printed "Access is denied" instead of the list when Codex ran it; now it lists the sessions as usual.
- **Main Hub no longer shows another project's Git state:** the Git button in a chat in your home folder showed the branch, changes and behind count of projects inside it, and its Push failed. A home folder that is not a git checkout now shows no Git state ([#1103](https://github.com/maddada/Ghostex/issues/1103)).
- **A project on a network share comes back once the share is mounted (#1130):** its "drive isn't connected" mark used to stay until Ghostex's background service restarted; now it clears within about 15 seconds of the share being mounted.
- **Linux: Update in Settings > Updates finds a pacman-installed Codex** instead of failing with "Could not detect the Codex installation method" when Ghostex was started from inside a session.
- **Linking two computers from the terminal says what to do when one has no owner yet:** `ghostex computers add` says at once that a computer with no Ghostex app or phone yet can't approve a link and how to connect it instead, and `ghostex computers remove` leaves a link that still waits for your approval alone unless you add `--force`, thanks to @TheOrcDev.

### 📊 Usage and accounts

- **Turn CLIProxyAPI and GBots on or off from a terminal:** `ghostex extensions builtin cliproxyapi on` works in your own terminal or over SSH, so a computer with no Ghostex app can run your own hubs, and `--computer <name>` switches them on a computer you connected in Settings > Remote. Agents can read the switches but not change them, thanks to @TheOrcDev.

## 12.8.0 - 2026-12-03

**Ghostex 12.8.0 is out.** The side panel pops out into its own window, Settings gets an icon rail with a page list, hotkeys step through the Session Inbox, Claude Code and Codex get a Memory switch, merged worktrees move into the coordinator's Links pop-out, and a batch of crash, chat and Linux fixes.

### 🪟 Side panel

- **Pop the side panel out into its own window from its Expand button:** pages move without reloading, the window's title bar holds the tabs with Keep on Top and Bring Back, and closing the window brings the panel back. Each project keeps its own window.

### ⚙️ Settings

- **Settings opens with an icon rail and a page list:** eight groups (General, Interface, Working, Keys, Agents, Connect, System, Extensions) sit in a rail beside their pages, so Settings fits without scrolling, and each group remembers its last page and scroll position.

### 🧭 Sidebar and Coordinators

- **Merged worktrees move into the coordinator's Links pop-out:** hover a coordinator to see its merged worktrees with Clean up and Keep, instead of a strip under its threads, on the computer and the phone.
- **Coordinators never block on their own question tool:** a coordinator's question goes to your Needs you with its choices as buttons while the coordinator keeps working, and a decision ping without answer buttons is refused.
- **Inbox rows show Details as an icon button:** a row whose question has details gets the same square button as Reply and Open.
- **Six hotkeys step through the Session Inbox without the mouse:** next waiting page or question, previous question, answer above or below, pick or send, and type a note (Control+Option on macOS, Ctrl+Alt+Shift on Windows and Linux).
- **Left rail buttons show their hotkeys:** hover Search, Commands, Settings or Voice Call in the rail to see its key, following your bindings.

### 💬 Chat

- **Claude chats in fast mode show the bolt in the model pill (#1047):** as Codex chats already did, on the computer, the browser build and the phone, and the phone's Session details shows its areas as two folding sections.
- **The "+" session mention list is one list with the closest match first:** most recent first before you type, and each row ends with its computer icon when sessions come from more than one computer.
- **The "Branch changed" card above the chat box is off by default:** turn it back on in Settings > Chat > Branch changed card.
- **Question forms and pages drop the "Other / none of these" row:** the note box under the choices is always ready for your own answer.

### 🤖 Agents

- **Claude Code and Codex get a Memory switch in Settings > Agents:** one per computer, this one or a connected remote one.

### 🐧 Linux

- **Agents installed with pacman, apt or dnf get a real Update in Settings > Updates:** it asks for your password with the system prompt, then installs the newer package.
- **An idle Browser no longer redraws the window every 2.5 seconds,** which fixes the Browser flickering on Hyprland and XWayland (#1066).

### 📊 Accounts and usage

- **Antigravity usage works on Windows:** Settings > Accounts > Add account offers Antigravity on Windows too, and usage now comes from `agy usage --json` (Antigravity 1.5.22 or newer).

### 🩹 Fixes and polish

- **macOS terminals start without forking the app, which fixes Ghostex quitting as a terminal started (#1043),** and pressing Enter in an agent chat right after switching chats no longer crashes Ghostex (#1065).
- **A sent message shows once and stays until the agent records it (#1049, #1050),** Antigravity sub-agents no longer take over their lead's session (#1048), and Ghostex AI's chat no longer jumps to another project while you type (#1061).
- **Windows opens remote Mac sessions with long or non-Latin titles (#1046),** a terminal that can't start says why, and Settings stays on screen on Hyprland with mixed-scale monitors (#1051).
- **The Updates list shows why an update failed when you point at its icon,** and agents installed by Linux's package manager (such as Omarchy's Claude and Codex) are no longer updated with the wrong command.
- **Git menu: Sync upstream works in a repo with submodules,** pulling a branch that is only behind and bringing moved submodules along, and the menu keeps showing its state while it reads.
- **The Notifications bell is off by default:** Settings > Extensions > Notifications turns it back on, and the app icon's unread count needs it.
- **Hidden voice approvals name only known tools,** thanks to @cagatay-io.

## 12.7.0 - 2026-12-02

**Ghostex 12.7.0 is out.** Kiro CLI, fx, Muse Code, Command Code and any ACP agent now run Native, Settings gets a Built-in and Community themes library, GitLab merge requests and Jira Cloud join the workspace tools, chats can switch branches, fork from any message and insert quote pills, Antigravity usage returns on macOS and Linux, and you can choose what the voice agent reads out and group Unified sessions by status.

### 🤖 Native agents

- **Kiro CLI, fx, Muse Code and any ACP agent now run Native:** Kiro CLI and fx join the model picker with their own models and agent options, you can add any ACP agent from a command and pick its model in the chat, and Muse Code runs Native with its prompts searchable in Find, on the computer and the phone.
- **Command Code runs Native:** start Command Code chats in Ghostex with its transcripts shown in the chat, on the computer and the phone, thanks to @itzmail.
- **Sign in to Claude Code, Codex, Cursor or Antigravity right from the chat:** a signed-out Native chat shows a Sign in card that launches the agent's browser login, with a code box for Antigravity and Claude Code; Antigravity in Settings > Accounts uses the same code box on the computer and the phone.
- **Idle compaction covers Antigravity, OpenCode and Grok Build, with per-agent limits (#892):** Settings > Agents moves the shared Compact chats above setting under Defaults, and Claude Code, Antigravity, OpenCode and Grok Build each have their own size that inherits it and a Compact idle chats switch, on the computer and the phone.
- **Native Codex runs Fast and Plan modes per turn, and Antigravity shows helper cards:** Native Codex chats send Fast and Plan mode per turn, match Codex's own sandbox on Keep default and show dropped notices; Antigravity chats show helper cards when Antigravity runs helpers alongside a turn, on the computer and the phone.

### 💬 Chat

- **Fork from here works for every agent, and Bring back to parent returns a fork's results:** fork from any message on any agent, follow the Forked from line back to the original chat, and send a fork's summary back to its parent chat, on the computer, the browser build and the phone.
- **Switch git branches right from the chat's branch chip (#876):** click or tap the branch name above the chat box to search recent, local and remote branches, create a branch, or check one out in the chat's folder, on the computer and the phone.
- **Quote pills, terminal pills, Capture markup and long-paste files:** Reply and Add to Chat insert draggable quote pills you can preview, expand or jump to, selected terminal text joins the chat box as a pill, attached or viewed pictures open in the Capture editor and save edits in place, and pastes over 32 KB save as a file with a Keep inline choice.
- **Claude Plan cards, match-jumping search, Stop background work and new shortcuts:** Claude's proposed plans stay in the chat as a collapsible Plan card with Copy and Save to Markdown, chat search opens right at the matching message (with `"quoted phrases"`), running background commands can be stopped from the chat header, Settings > Chat adds Send with Enter or Cmd/Ctrl+Enter (computer and browser build), and new hotkeys add Reopen Closed Session plus Pin, Snooze, Park and Copy Link.

### 📋 GitLab, Jira Cloud and Boards

- **GitLab merge requests join GitHub:** create, view and track GitLab merge requests right from Ghostex, with merge request wording on the computer and the phone.
- **Jira Cloud joins as a built-in ticket source, and Beads cards can show status colours (#1021):** sign in to Jira Cloud in Settings > Workspaces to list and link Jira issues alongside Linear and GitHub (custom ticket commands are removed), and choose Off, Dot, Stripe or Tint for Beads board cards in Settings > Files & Links or Card details.

### 🧭 Sidebar, Coordinators and Autopilot

- **Group Unified sessions by status and tags:** turn on Group sessions by tags in Sort & Filter or Settings > Sidebar & Sessions to scan Needs you, Question, Error, Finished, Working and Idle chats across projects and reorder tags in Settings, on the computer and the phone, thanks to @cagatay-io.
- **Mark Unread, app icon unread badges, one No project group and separate Agent needs you sounds:** mark any idle chat unread with an unread badge on the app icon, see every computer's No project chats in one group and each computer's Autopilot supervisor on its own row, and pick a separate Agent needs you sound in Settings > Notifications > Sounds (computer).
- **Swarm and Auto balance Boosts, GBots on every agent, and new Autopilot choices:** two built-in Boosts guide multi-PR coordinator runs, GBots now run on any agent turned on in Settings > Agents, and Settings > Autopilot adds choices for GitHub commands and for removals Claude flags as dangerous, on the computer and the phone.

### 📊 Accounts and usage

- **Antigravity usage is back on macOS and Linux, and Claude and Codex meters update live:** Add account > Antigravity shows your 5-hour and weekly limits from the signed-in Antigravity CLI without starting MCP servers or plugins (not on Windows yet), and Native Claude and Codex usage meters now move during a turn.
- **Settings > Accounts adds a "What Ghostex reads" section:** explains which Claude and Codex sign-ins Ghostex reads with one OK across your computers, and adds a switch for reading chat history from outside Ghostex, on the computer, the browser build and the phone.

### 🎨 Themes

- **Built-in and Community themes library in Settings > Themes:** browse, search and filter Built-in and Community themes by All, Dark or Light, apply with one click or submit your own, on the computer and the phone.

### 🎙️ Voice agent

- **Choose what the voice agent reads out:** Settings > Voice Agent > Read-out lets you set whether questions, diffs, commands, code, file paths and long answers are read in full, summarized or omitted, synced in settings export and only changeable by you, on the computer and the phone, thanks to @cagatay-io.

### 🔒 Security

- **Native Claude chats ask about what Claude itself flags:** in Ask, Auto-edits and Auto, Native Claude asks before reading files outside the project or writing sensitive files such as `.git/config`; in Full permissions, removing a whole home, system or project folder (such as `rm -rf ~` or `rm -rf .`) is refused and your Claude ask rules still ask. `--add-dir` in Settings > Agents now carries into Native chats, excluding `/` and your home folder.
- **Agents can no longer save widening commands or alter saved agent rows:** commands with flags that widen what an agent may do (such as `--add-dir`, `--allowedTools`, `--settings`, `--mcp-config`, non-default permission modes or Kiro's `--trust-all-tools`) can only be saved from your own computer or phone, and saved agent rows keep their program, icon and session folders unless you change them yourself.
- **Tighter checks on approvals, Codex permissions, Autopilot limits and private files:** approval cards highlight hidden characters, shorten long commands from the middle and answer the agent's live request; Codex chats isolate their permission settings per start; Autopilot checks commands by their words and matches terminal cards to their terminal; Copilot, Cursor, Linear and Jira tokens keep a sealed copy; and Ghostex's private files are owner-only on Windows.

### 📱 On the phone

- **One-tap "Use `<computer>`'s look", shared bottom-sheet pickers, always-visible tab close buttons and pinned-chat ordering:** Settings > Themes can match a connected computer's theme with one tap, multi-choice Settings rows open the shared bottom sheet, every chat tab shows its close X, and pinned sessions can move to top, up, down or bottom from the long-press menu.

### 🩹 Fixes and polish

- **The first keys you type after switching chats are no longer lost (#1014),** and Chinese and other non-ASCII text no longer crashes the desktop app (#1002).
- **Sending a message while a Native agent works, or pressing Stop, no longer shows an error, and your new message runs without sending it again (#1016),** a running turn's live message no longer repeats saved text, and Ghostex stops bringing itself forward on its own (#792).
- **Phone pushes follow "Alert me for" and skip routine Autopilot turns (#1022),** remote threads and their coordinator reach each other again (#965), OpenCode's model picker waits for every provider to load (#966), clicking the header's Jobs popover no longer crashes (#972), the same repository no longer splits into two sidebar groups after restarts, and Make Main Coordinator from a long-press menu no longer freezes iOS, thanks to @cagatay-io.
- **Claude's `/compact` shows one Context compacted row,** Settings > Accounts shows the signed-in Antigravity email instead of repeating "Antigravity", and Beads settings get their own Settings > Beads page that only shows while the Beads extension is on.
- **Windows and remote fixes:** Go back to the previous version stops the old version's helpers so its folder can be removed, Agents Hub lists Skills, MDs, Hooks and Configs on Windows again and includes Claude's `.claude.json` and synced skills (#951), a Snipping Tool paste attaches one picture instead of two (#968), the web runtime starts from the new version after an update without quitting first (#889), and remote Code view from a Mac starts cleanly and shows Retry on errors (#927).

## 12.6.0 - 2026-11-29

**Ghostex 12.6.0 is out.** Chats pick up again when a usage limit resets, busy coordinators stop getting woken for nothing, voice answers only the approval it read out, Antigravity, Cursor and Hermes chats show their sub-agents, Send gets one popup, and the themes are reworked with four new light ones.

### 💬 Chat

- **Send has one popup with Send, Queue, Interrupt & Send and Compact & Send.** Point at Send with words in the box and it opens after a moment; right-click keeps it open until you pick. A row that can't run right now is dimmed.
- **Tab to queue can be turned off** in Settings > Chat. Off, Tab never queues a message; the Queue row in the Send popup then says Hold.
- **A message's right-click menu shows only what fits:** the selection rows (Copy, Reply, Add to Chat, Save as Boost) when text is selected, and the message's own rows when nothing is. On the phone the long-press menu does the same.
- **Antigravity, Cursor and Hermes chats show their sub-agents** with the Subagents pill, and a sub-agent's chip on its tool row opens its own chat. OpenCode and Grok chips now open the right sub-agent too.
- **A chat opened in the middle of a turn shows the text being written right now,** not the whole turn run together as one paragraph, and a tool's screenshot stays in its tool row (#791).
- **Recommended choices start picked** in chat forms and Live pages, so Send with no change sends the recommendations.
- **Ask Ghostex AI's chat is now called Ghostex AI** on the computer and the phone. Chats you renamed keep their names.

### 🧭 Coordinators and Autopilot

- **Chats with no saved account pick up again when a usage limit resets** under Autopilot. Ghostex reads the reset time from the agent's own limit message, and a "Do nothing" policy always wins (#812).
- **Busy coordinators are no longer woken by thread turns with nothing new.** Those turns wait and arrive with the thread's next real result; a coordinator over its compaction limit compacts when idle, and thread reports that arrive meanwhile are delivered when it is done. Needs you, questions and Blocked still get through right away (#809, #810).
- **The "Sign in to another account" usage warning stops repeating.** It comes once per step (70%, 85%, 95%) and updates in place (#794).
- **A worktree thread gets its brief** in projects with several repos or submodules; before, it could start without its task.
- **Every Needs you and Blocked item comes with a ping you can answer,** and choices go on the card.

### 🔒 Security

- **Voice answers only the approval it read out to you.** A late or repeated Allow or Deny can no longer land on the next approval, dialog or question card; it needs your reply after the read-out and works once (#806).
- **Agents can no longer change your settings through settings sync,** on this computer or through a paired one. A refused attempt is written to the security log.
- **Codex's network allowlist asks always reach you,** even at Full access and under Autopilot.
- **Antigravity's Allow always warning now shows on the approval card,** so you see what always allowing would let the agent do.
- **A Codex approval that Codex already dropped disappears,** so a later Allow can't answer the wrong request.

### 🤖 Native chats

- **Claude:** thinking rows show their text again, a resumed chat waits for its MCP servers, a slow start gets three minutes instead of failing, the context meter uses the chat's own model, and moving off Ultracode turns it off.
- **Codex:** an archived Codex chat opens again, every model shows in the model picker, a turn Codex keeps retrying ends after 10 minutes instead of working forever, and long chats resume faster.
- **Antigravity:** a project's `.gemini/skills` show in the skill menu, its question forms read like its own questions, pictures it can't take go as file paths, and a signed-out chat shows the sign-in notice. Settings > Agents warns with a yellow dot when an Antigravity command uses `--agent`, which costs about 4x the usual quota.

### 🎨 Themes

- **The 20 preset themes are gone, and four light themes join:** Morning Tide, Sage Hill, Lilac Hour and Rice Paper. Polar Night and Red Earth are reworked, and Glasshouse becomes Conservatory Dusk.
- **Art changes are instant:** changing blur, style or colour keeps the artwork on screen and swaps in the new one, and a blurred Picture uses a quarter of the memory.

### 📱 On the phone

- **The phone's call screen is redesigned** like the computer's voice panel.
- **Ghostex-made dialogs replace the system alerts** on Android and iOS.
- **The chat box is full width and square,** with Expand in More actions and info icons on Dictate, and Dictate types where the caret is.
- **A busy computer reads as busy** instead of telling you to check Ghostex there.

### 🩹 Fixes and polish

- **No more "database is locked" with many Native chats running,** and opening a chat on a busy computer says it was busy and to try again.
- **Ghostex no longer jumps in front of the app you're using** when an agent answers; its popups wait until you come back (#792).
- **Windows: Native Codex chats start with Connectors on,** and follow the Codex binary set in xswap (#825).
- **The phone shows the real WSL error** when `wsl.exe` fails on a Windows computer (#720).
- **GBot Settings and the theme editor are no longer see-through** over an art theme.
- **Delayed Send and Close After Done are now Staff picks,** off unless you turn them on.
- **No project's Files shows your drawings** from `~/.ghostex/drawings`.
- **`ghostex browser open` says when the browser isn't installed** instead of opening the system browser, and a Native Codex chat in No project starts again.
- **The browser build's title bar is readable on light themes.**
- **The one-time Meet the rail pop-up is gone.**

## 12.5.0 - 2026-11-28

**Ghostex 12.5.0 is out.** macOS 15 is now the minimum, the built-in browser moves to Chromium 158 with its security fixes, projects can span several repos, chats without a project get their own home in No project, Canvas is built in, Quick Access finds chats by what was said in them, one Triage Boost covers issues, pull requests and messages, coordinators warn before their accounts run out, and the voice agent knows your sessions from the start.

### ⚠️ macOS 15 is now required

- **Ghostex 12.5.0 needs macOS 15 Sequoia or newer.** Macs on macOS 13 or 14 are not offered this update and keep 12.4.0; upgrade macOS to get 12.5.0 and later.

### 🔒 Security

- **The built-in browser moves to CEF 158 (Chromium 158.0.8127.89)** with Chrome 158's security fixes, a critical sandbox escape among them. Pages that still rely on XSLT stop working, as they do in Chrome 158, thanks to @itzmail.

### 📁 Projects and chats

- **A project can span several repos:** a folder of repos, a repo whose `.code-workspace` lists other folders, or a repo with submodules. Changes groups the files under each repo, one "Commit N repos" commits them all, "Merge every repo" merges each one into its own default branch, and new worktrees, Rename and Delete cover every repo, on the computer and the phone.
- **Chats without a project live in No project,** with a New Chat row that shows even while it is empty; Cmd+N starts there. Move to project in a No project chat's menu moves it into a project: Claude and Codex chats carry on in place, other agents get a handover. `--no-project` does the same from the CLI. On the computer, the browser build and the phone.
- **Main Hub is now Ghostex AI,** with one row per computer named after it and Autopilot folded in its own section. Its header starts no sessions; chats you started there move to No project once.
- **Quick Access finds chats by what was said in them,** not only by their titles, best match first, with the matching words under each chat. The phone's Sessions search does too.

### 🎨 Canvas

- **Canvas is built in:** Open a view > Canvas draws sketches and diagrams on a board, saved as `.excalidraw` files in each project's `.ghostex/drawings` folder (`~/.ghostex/drawings` for No project). The tab's chevron switches, renames, deletes and adds drawings or includes one in git, and Files shows the drawings folder. Boards from the Community Canvas extension move there by themselves and the extension retires. Settings > Extensions > Hide Canvas view turns it off.

### 🚀 Boosts

- **One Triage Boost for issues, pull requests and messages:** a single Live page with a Requests section and a Messages section and a decision per item. It asks which sources to read the first time, remembers them on this computer, and `*Triage github` or `*Triage all except slack` overrides them for one run.
- **Side by side is now Options,** tuned from the Live page Boost, and it can ask more than one question.
- **A Filter Boosts field tops the chat box's Boost menu,** focused as it opens, with Up, Down and Enter to pick one.
- **The Browser use Boost sends website tasks to OpenCode Browse** in your own signed-in browser; Computer use is for desktop apps on Cua Driver.

### 🧭 Coordinators and accounts

- **A coordinator warns before its account runs out when no other account could take over:** at 70%, 85% and 95%, its chat shows a card that says why (for example, #4 and #5 aren't signed in here), with a Needs you item, a notification and a phone push. Not now hides it until the next step.
- **The out-of-usage card says why an account switch failed,** naming the accounts that need to sign in again, and its choices sit in one "Choose what to do" menu that fits a narrow chat and the phone. `ghostex coordinator status` names those accounts too.
- **A coordinator no longer runs twice on busy servers** (#786): Close, Sleep and Wake stop a session's lost background copy, and Ghostex never starts a second one.
- **Calls to another computer say which side was slow,** and a thread start that finishes late still links to its coordinator and gets its brief (#789). A thread whose agent can't start shows the agent's own error.

### 💬 Chat

- **Native Claude gets Chrome tools when Claude Code has Chrome on by default** (#790), a Claude chat's Mode menu has a "Claude in Chrome" switch that restarts Claude once it is idle, and `--chrome` starts a chat with it.
- **Sub-agents' text stays out of the main reply** in Native Codex and Claude chats, Codex sub-agent counts survive a resume, and Claude's background agents show in the chat (#791).
- **Copy on select for chat messages** (Settings > Chat, off by default) copies the text you select, keeping code's indentation, thanks to @roypadina.
- **Native chats no longer sleep:** Ghostex stops an idle Native chat's agent after 10 minutes (longer while you look at it, never while background work runs), and your next message starts it again. Sleep leaves their menus.
- **The context ring leaves the chat box,** and Session Details is always available from the chat header.
- **A Needs you command shows Paste in terminal** beside Copy when you hover it.
- **A one-time tip on the Send button** shows Queue with Tab and Compact & Send with Option+Enter.
- **OMP approval cards answer only the exact request their dialog shows,** and an approval Ghostex can't tie to its request is answered in the terminal, thanks to @cagatay-io.

### 🎙️ Voice agent

- **The greeting is in the call's language** (#787), thanks to @cagatay-io.
- **A call about all sessions knows them from the start,** gives briefer answers and leaves a coordinator's threads out, and the phone's voice screen has a Sessions sheet that moves the call to a session with a tap (#788, ghostex-mobile #71), thanks to @cagatay-io.
- **Waiting music plays in voice calls on the phone** while the agent works, off by default, with its own volume (ghostex-mobile #70), thanks to @cagatay-io.
- **A new call starts fresh;** say "pick up where we left off" to bring back the last conversation.

### 🧩 Extensions and settings

- **Staff picks is the Extensions page's first tab,** grouped by what each extension is for.
- **Session Tags and Cloud Boxes are Staff picks, off by default;** anyone who already uses tags or set up a Cloud Box keeps them on. Catch Me Up moves to Extensions, and the Claude Usage and Codex Usage extensions retire, since signing in to Claude or Codex shows usage without them.
- **Power User Flags:** each Settings page's Advanced fold is now a Power User Flags section, shown when Settings > Experience is Advanced.

### 📱 On the phone

- **Swipe sideways smoothly between a chat's tabs and between Spaces in the sessions list,** without fighting the vertical scroll.

### 🩹 Fixes and polish

- **A Native chat whose agent can't start fails its first message** instead of waiting for good (#782).
- **Ghostex no longer reads Antigravity usage or uses agy for session titles,** since Antigravity offers other apps only ACP; Native Antigravity chats need agy 1.5.1 or newer.
- **The Browser toolbar puts Open Externally right after the address,** a pen for Annotate, and History and Page Size in its ⋯ menu.
- **Escape and Return stay inside a text field's right-click menu,** and the Send menu shows Tab as Queue's key.

## 12.4.0 - 2026-11-27

**Ghostex 12.4.0 is out.** Live pages and question forms close the moment you press Send, the Live page window can stay open, the voice agent speaks the language you pick with its own turn words, Executor runs on your own Executor CLI, every text box gets Ghostex's own right-click menu, Antigravity takes Gemini's place in Accounts, and Ghostex keeps far less on your disk.

### 📄 Live pages and questions

- **Send closes a Live page or a questions form at once,** and the question leaves Needs you, the Inbox and the pink dot on every computer and phone right away, instead of waiting until the agent reads your answers.
- **Answers the agent couldn't be told are kept as a failed message card** with the reason and Retry, so nothing you answered is lost.
- **The Live page window has a Keep open pin,** remembered for every page, so a click elsewhere in Ghostex no longer hides it.
- **Export page in the page window's ⋯ menu saves the page again.**

### 💬 Chat

- **A chat you scrolled up in stays where you are while the agent works,** and your own message still takes you to the bottom (#781).
- **The chat box and every other text box open Ghostex's own right-click menu** with Cut, Copy, Paste and Select All, plus Save as Boost while words are selected in the chat box and the Reply popover.

### 🎙️ Voice agent

- **The voice agent's language is a setting,** English by default or the language of the device that starts the call, and its turn words are set per language, on the computer and the phone. English keeps "reply", "over" and "go ahead". Thanks to @cagatay-io for both the computer (#780) and the phone (ghostex-mobile #68).

### 🔌 Connectors

- **Executor now uses your own Executor CLI with one sign-in for the whole computer,** and Settings > Connectors can install it and start its sign-in for you. Every Executor call follows your Ask, Allow and Never rules, and agents get no Executor tools until you sign in. Apps you added to the old built-in Executor need to be added again in Executor: Settings lists them once by name.

### 👤 Accounts

- **Antigravity takes Gemini's place in Settings > Accounts, the sidebar meter and its popup,** with usage read from the Antigravity CLI on your computer. Native Antigravity needs agy 1.5.1 or newer.

### 🌐 Browser

- **Open Externally takes the DevTools button's place in the Browser toolbar,** and Toggle DevTools moves into its ⋯ menu.

### 🧭 Sidebar and rail

- **The rail's ⋯ menu can remove every separator at once,** and right-click menus on the rail open again on macOS (#775).
- **Quieter dots:** the rail's Ask Ghostex AI button shows none, and the Autopilot supervisor's row shows only red and pink ones.
- **Pinned sessions linked under their lead can be dragged into a new order** (#725).

### 📂 Files

- **Close Others in a file tab's right-click menu** closes every open file but that one (#710).

### 💾 Disk space

- **Ghostex keeps far less on your disk:** the built-in browser's cache, agent event logs, visual check screenshots and old chat copies now have limits and a daily clean-up, and visual checks no longer leave Chrome running or temp folders behind.

### 📱 On the phone

- **Dictate sends your recording while you speak,** so the words come back about a second after Stop.
- **A computer's SSH key can be removed or replaced from Advanced,** saving a computer no longer rewrites its stored key, and the iPhone signs in with the saved password when the computer refuses the key.
- **The project header drops its computer icons,** which move into its ⋯ menu, and Back from a section of a computer's settings returns to that computer.

### 🩹 Fixes and polish

- **Windows: Terminal-based chats no longer ask "Did your message arrive?"** when a message has dashes, arrows or curly quotes (#711), and a WSL gxserver sees the app's settings (#732).
- **A plain mouse wheel scrolls the Themes and Artwork rows in Settings sideways** (#776).
- **Finished OpenCode sessions with a leftover shell read idle** (#721), and cleared linked workers keep reporting to their lead (#755).

## 12.3.0 - 2026-11-26

**Ghostex 12.3.0 is out.** New coordinators greet you and set themselves up with you, Live pages can come with answers already picked, the Gemini API CLI is a one-click tool, extensions can open their views and pin them to the rail, another workspace's Spaces mix right in with yours, Grok Bot pings you only when it matters, and Native chats get their connector tools back.

### 🧭 Coordinators

- **A new coordinator starts with a short welcome that offers its setup as a one-click form,** asking which agents and models it should use for large, focused and simple work. You can copy another coordinator's setup with +, and without one its threads use the coordinator's own agent at High, Medium and Low effort.
- **The setup is saved and becomes your default for the next coordinator,** synced across your computers.
- **"How coordinators work" waits once under Needs you after setup,** and once you mark it Seen the coordinator suggests three features for your project, each as a short Live page. Seen is remembered for every coordinator.
- **The How to use pill is gone from coordinator chats,** and the bell and the Inbox now agree on how many answers a page is waiting for.

### 📄 Live pages

- **Agents can send a Live page with choices already picked,** so you only change what you disagree with.
- **Menu questions can show their options as tiles or segmented buttons,** and the answers card shows what you picked.

### 🧰 Tools

- **Settings > Integrations > Tools has the Gemini API CLI,** installed only when you click Install, from Google's release checked against its published checksums, and kept up to date like the other tools.
- **The (i) beside it explains what it adds** over Antigravity CLI on the Gemini plan, and walks you through setting it up with an API key.

### 🧩 Extensions

- **`ghostex extensions open <id>` opens an extension's view in the side panel,** from your terminal or an agent. An agent's open asks first with a toast, unless agents may open pages without asking.
- **Extensions can open their own view** with the new views.open permission, limited so they can't open it over and over, and their toast never offers Always.
- **Pin view extensions to the rail** from the rail's pin menu. A turned-off extension's pin hides.

### 🗂️ Workspaces

- **With Show Work's Spaces on, the other workspace's Spaces sit right in your Spaces row,** with no switcher or divider, in one order you can drag to arrange. Swipes and Go to Space walk the whole row.

### 💬 Chat

- **The scroll-to-bottom button floats above the Inbox,** so it no longer pushes the pills around as it comes and goes.
- **The Inbox bar keeps its counts on the right** and shows just "Worked for 26s" instead of the turn's summary.
- **Snoozed and Recent rows in the Inbox are the same size as Needs you rows,** with only their titles dimmed.

### 🤖 Grok Bot

- **Grok Bot pings you only for asks and blockers by default,** and notes that arrive together are sent as one message. Settings > Grok Bot > Send to Grok Bot picks Asks only, Asks and blockers, or Everything.

### 🎨 Themes

- **The Theme panel's colour picker has the opacity slider,** so you can make a colour role transparent right there, as in Settings > Themes.

### 🔒 Privacy

- **`ghostex web` has a Privacy & Analytics dialog** (the shield in the header) with the same analytics switch and "what's sent" preview as Settings > About.
- **A phone you remove from paired devices stops getting notifications,** and telemetry and device access are tightened further.

### 📱 On the phone

- **Settings can hide project names in notifications.**
- **The phone gets the new Inbox bar and the floating scroll-to-bottom button too.**

### 🩹 Fixes and polish

- **Native Claude and Codex chats have their workspace's connector tools again,** coordinators and their threads included.
- **Agent browser clicks are hardened further:** they stay real mouse clicks at 125% and 150% display scale and on pages an agent opened in the background, and fall back to a script click whenever the press might land on something else.

## 12.2.0 - 2026-11-26

**Ghostex 12.2.0 is out.** Six more agents run Native, the chat gets a History of everything you sent, big chats stop freezing, the Inbox reply arrow can go straight to the chat box, agents' page toasts get External browser and Always, Settings gains a Browser page and clearer two-choice rows, and Clone a repo lists your own GitHub repositories.

### 🤖 Native chat

- **OpenCode, Pi, OMP, Hermes Agent, Cursor CLI and Grok Build now run Native,** next to Claude Code, Codex and Antigravity, with their own approval settings under Keep default.
- **A Native Claude chat that hits its weekly limit switches to another account** instead of retrying the full one for hours, and its notice names when the limit resets ([#770](https://github.com/maddada/Ghostex/issues/770)).
- **Native chats start reliably when the agent runs a helper that touches the terminal** (an MCP headers script, a password prompt), instead of timing out and restarting ([#767](https://github.com/maddada/Ghostex/pull/767)), thanks to @banozz0.
- **A chat you renamed keeps its name after switching to Terminal-based** ([#763](https://github.com/maddada/Ghostex/issues/763)), and Full permissions and names survive restarts, wakes and account switches ([#750](https://github.com/maddada/Ghostex/issues/750)).

### 💬 Chat

- **A History pill above the chat box shows every message you sent as cards,** with search (or type M3), All / With attachments / Text only, and pictures and files on each card. It opens at once, even on huge chats.
- **Clicking a History card puts that message in the chat box,** on a new line after what you already typed. Jump to message sits between Copy and ⋯, and ⋯ names every action (Copy reference, Put back, Rewind to here, Fork from here).
- **Double-click a Boost pill to expand it into its full text** for this message only; Cmd+Z turns it back into the pill, and right-click offers Expand, Edit Boost and Remove.
- **Copy reference and Reference in chat work for questions, work items and Live pages,** and the agent gets the quoted item with your message.
- **Queued messages show why they wait as a small chip,** and long ones fold to one line with "+N lines".

### ⚡ Speed

- **Big chats open and scroll without freezes:** Quiet View no longer rechecks every row on each update (a chat with 8,000 messages froze for seconds), and the chat engine does less work per turn, so Enter registers faster.
- **Saving the window layout runs off the main thread,** and the rail, the coordinator panels and SSH tunnels use far less CPU on large installs.

### 📥 Inbox and Needs you

- **Settings > Chat > Inbox reply arrow: Open the reply form or Reply in the chat.** With Reply in the chat, the arrow on an Inbox row or Work card puts the row's pill in the chat box and focuses it, with no form ([#771](https://github.com/maddada/Ghostex/issues/771)).
- **Inbox rows have Seen and Not needed in their ⋯ menu, and the Inbox header's ⋯ has Clear Inbox,** each with an Undo toast. Pages you clear show as Seen in Resources.
- **Sending a message with an answering pill settles that to-do,** so it leaves the Inbox.
- **Needs you asks can take several answers:** tick the boxes and press Send.
- **A coordinator's threads always show under it,** with no Park, Pin or Snooze, and a thread shown apart carries a mark naming its coordinator, thanks to @radiumcoders.

### 🌐 Browser

- **An agent's page toast has an External browser switch and Always.** The switch sends the page to your default browser; Always opens it and stops asking for later agent pages.
- **Settings > Browser gathers every browser setting on one page,** led by "Let agents open and switch pages without asking".
- **Agents can open a page in the background** (`ghostex browser open --background`) without taking over your screen.

### ⚙️ Settings

- **Thirteen on/off rows are now two-choice controls that name both behaviours,** such as Close buttons: Left / Right, Interrupt with: One Escape / Two Escapes and Browser pages: Beside the views / In their own row.
- **The Autopilot supervisor can run on any agent, model and effort:** Supervisor model and "When it's at its limit" open the same model picker as a new chat ([#765](https://github.com/maddada/Ghostex/issues/765)).
- **Settings > Workspaces can show another workspace's Spaces in this one's sidebar** (Show Work's Spaces), and opening their sessions stays in this window.

### 🎨 Look

- **Window art can be drawn as ASCII or Dither, in theme colours or Black and white,** and a Floating sidebar layout is a new choice in Settings > Window & Layout, with frosted glass Settings over that art. Your current look stays the default ([#757](https://github.com/maddada/Ghostex/pull/757)), thanks to @radiumcoders.
- **The rail has a Settings gear at its bottom and Theme in ⋯,** which opens the Theme editor beside it, and its menus show with the sidebar hidden.
- **A worktree session shows its branch under its title,** and a merged PR's badge opens Clean up / Keep.
- **The header's git pill is narrower,** with short numbers (7.3k) and arrows for commits to push or pull.

### 📂 Projects and setup

- **Clone a repo lists your own GitHub repositories,** grouped by owner and newest first, signed in through the computer's `gh`. GitHub is the first source.
- **Run in terminal appears beside a failed install, a sign-in or the Linux update command,** opening a terminal with the command typed in for you to run.
- **Settings > Integrations > Repair adds `~/.local/bin` to your shell's PATH itself** when `ghostex` is installed there but not found.

### 📱 On the phone

- **The phone gets History, the new Inbox menus and multi-answer asks too.**
- **The terminal's command pad stays open where it fits just above the keyboard,** thanks to @cagatay-io.
- **iPhone voice calls play the agent's replies from the start again,** thanks to @cagatay-io.

### 🩹 Fixes and polish

- **Pi runs the agent starts itself no longer take over the lead's chat** ([#769](https://github.com/maddada/Ghostex/issues/769)).
- **An OpenCode chat's status follows only its own conversation,** so a finished chat no longer reads as working while a sibling works ([#764](https://github.com/maddada/Ghostex/issues/764)).
- **/compact goes through when Claude Code's command menu opens,** so Terminal-based Claude threads compact instead of showing "Message not sent" ([#768](https://github.com/maddada/Ghostex/issues/768)).
- **A session you put to sleep stays asleep through account recovery** ([#750](https://github.com/maddada/Ghostex/issues/750)).
- **Remote computers over SSH: the Browser waits until ssh is connected before it opens pages,** and computers with OpenSSH older than 8.7 connect.
- **Typing a dead-key accent no longer crashes the Files view** ([#749](https://github.com/maddada/Ghostex/issues/749)).
- **The tool line shimmer only sweeps colour,** so the text keeps its size and weight.
- **Live page and question windows glide when dragged on macOS** ([#761](https://github.com/maddada/Ghostex/pull/761)), thanks to @banozz0.
- **Windows: the window reopens where you closed it** ([#753](https://github.com/maddada/Ghostex/issues/753)), and Live page windows resize from every edge and stay where you leave them.
- **Saved Prompts, Export Transcript, Attach and Scroll to Top or Bottom hotkeys work in Native chats** ([#756](https://github.com/maddada/Ghostex/issues/756)).
- **A session can hold up to 100 open to-dos for you.**

## 12.1.1 - 2026-11-25

**Ghostex 12.1.1 is out.** This patch fixes saving the Auto permission mode and the approval prompts chats kept showing after switching to Native, and makes switching projects in a new session calmer.

### 🔐 Permissions

- **Auto now saves in Settings > Agents > Permission mode on the computer.** 12.1.0 added it, but picking it there failed to save.
- **Chats that 12.0 set to Ask on its own follow Accept all and Full permissions again.** A one-time cleanup removes that automatic Ask from Native chats and coordinator threads, and an Ask you pick in a chat's Mode menu is kept from now on.
- **A skip-permissions flag in the agent's command counts as Full permissions in Native chats,** as it already did in Terminal-based chats (`--dangerously-skip-permissions` for Claude Code, `--dangerously-bypass-approvals-and-sandbox` or `--yolo` for Codex). A level picked in the Mode menu or a Permission mode set for the chat or agent still comes first.

### ✨ New sessions

- **No project and the project you pick stay put until you press Send,** on the computer and the phone, instead of moving the draft while you choose.
- **On Send, the chat moves into its project quickly and smoothly,** and the sidebar stays on the Space you were in.

### 🔒 Privacy and analytics

- **Settings > About has a Privacy & Analytics section with a switch for anonymous usage analytics,** also on the second onboarding step and in the phone's Settings. Turned off, Ghostex stops all usage tracking and sends only one anonymous weekly count of active installs, and only in weeks you use it. Starting Ghostex with `DO_NOT_TRACK=1` or `--no-analytics` stops even that.
- **View what's sent in Settings > About shows the analytics Ghostex sends,** and your choice survives "Reset all settings to defaults".

### 📥 Inbox and Needs you

- **Inbox rows whose item has any detail get the Details button,** on the computer and the phone, so a short detail is no longer hidden.
- **A coordinator's Needs you item carries everything you need to act on in Details,** such as text to paste, a command or a link, and a to-do that asks you to paste, run or open something without including it is refused.

## 12.1.0 - 2026-11-25

**Ghostex 12.1.0 is out.** New sessions start in one click with No project and Coordinator pills, Settings > Agents gains an Auto permission mode, Rewind works in Native chats, Needs you cards get Details and Run it, and chats keep their permission mode when they switch to Native.

### ✨ New sessions

- **New session is one click.** The sidebar's New session row and Cmd+N open a chat draft right away in the active project (or Main Hub), and a draft you never typed in goes away when you leave it.
- **No project and Coordinator pills sit above a new draft's chat box,** so you can start a chat without a project or make it a coordinator before you send. The setup bar's shortcut hints show when you hover.
- **The New Thread picker is gone,** and a project header's terminal and agent buttons now live in one split menu on its chat button.

### 🔐 Permissions

- **Settings > Agents has an Auto permission mode for Claude Code and Codex,** for Native and Terminal-based chats.
- **"Skip permissions", "Bypass permissions", "Full access" and "Always approve" are now all called Full permissions,** on the computer and the phone.
- **Switching a Terminal-based chat to Native keeps its permission mode,** so a Claude chat in Auto, Accept edits or Bypass no longer restarts asking before every edit and command ([#746](https://github.com/maddada/Ghostex/issues/746)).
- **Keep default follows Claude's and Codex's own settings in Native chats** instead of always starting at Ask ([#742](https://github.com/maddada/Ghostex/issues/742)).
- **Accept all turned on for a computer without the app (`ghostex settings set`) now applies everywhere,** coordinator threads included ([#744](https://github.com/maddada/Ghostex/issues/744)).

### 💬 Chat

- **Rewind works in Native Claude Code and Codex chats.** Files stay as they are, as in Terminal-based chats, and a rewind holds even when the chat sleeps or restarts before your next message.
- **The agent's thoughts show in the Working line as single-line cards** with a preview that fades out.
- **"Agent was interrupted" is a divider with a stop sign,** on the computer and the phone.
- **A new chat's empty screen is calmer:** the agent, the headline and the tips card, without starter buttons. Onboarding's last step drops its starter prompts too, and the wrong "Queue your next prompts" tip is gone.
- **The Suggested Boosts row above the chat box is removed.**
- **Expanding a Quiet View line opens its last group.**
- **Native Claude chats offer only the / commands Claude answers there.**

### 📥 Inbox and Needs you

- **Needs you cards have a Details button and keep their answers when folded,** and opening one from a notification shows it.
- **A Needs you card can carry a command with a Run it button** that runs it on the right computer, on the computer and the phone.
- **Inbox rows above the chat box show one line,** the title.
- **Opening an automation run's session marks it read,** so the "N unread" badge clears ([#719](https://github.com/maddada/Ghostex/issues/719)).

### 🧭 Main Hub and coordinators

- **Main Hub folds each computer's rows, and Sessions is now Chats** with a New chat row.
- **Coordinators can set the model and effort of an OpenCode thread** (`start-thread --model --effort`) without changing OpenCode's saved default ([#747](https://github.com/maddada/Ghostex/issues/747)).
- **A thread whose report already reached its coordinator no longer sends a false "its final message could not be read"** ([#748](https://github.com/maddada/Ghostex/issues/748)).
- **A session whose subagents are still writing is no longer flagged "Not moving"** ([#741](https://github.com/maddada/Ghostex/pull/741)), thanks to @cagatay-io.
- **A session waiting on an approval keeps reading as needing you** when its screen readings finish out of order or are dropped by a restart or sign-in ([#740](https://github.com/maddada/Ghostex/pull/740), [#743](https://github.com/maddada/Ghostex/pull/743)), thanks to @cagatay-io.

### 🌐 Remote computers

- **Update gxserver really updates WSL and Linux remotes:** it installs the new package and restarts it, and says so when that computer runs the Ghostex app instead ([#745](https://github.com/maddada/Ghostex/issues/745)).
- **Phone commands work on computers whose login shell is fish,** thanks to @escottalexander.

### 📂 Files

- **Files has Back and Forward** (Cmd+[ and Cmd+]) that return to each file at its scroll position ([#733](https://github.com/maddada/Ghostex/issues/733)).

### 🩹 Fixes and polish

- **Antigravity updates from Settings > Updates with `agy update`,** and Update all skips update methods that have no command instead of doing nothing ([#739](https://github.com/maddada/Ghostex/issues/739)).
- **Usage analytics are more private:** a random install ID only, nothing sent before you finish onboarding, daily summaries only on days you use Ghostex, and custom agent names are never sent.
- **Ghostex Help runs setup commands itself** instead of asking you to copy and paste them.
- **Buttons and the Boost pill use calm neutral fills,** and suggested-link pills no longer show on coordinators.
- **The pill showing who answered a shared Live page lines up with the window's controls.**

## 12.0.0 - 2026-11-24

**Ghostex 12.0 is the Native Chat update.** Chats with Claude Code, Codex and Antigravity now run Native: steadier, smoother streaming, faster, and they recover on their own. New chat users start on Native, more agents are moving to Native, and Terminal-based mode is now legacy.

### 💬 Native chat

- **Native is the new way to chat with Claude Code, Codex and Antigravity.** Ghostex talks to the agent directly instead of reading a terminal, so replies stream smoothly, nothing gets lost in screen scraping, and chats use less CPU.
- **Messages you send while the agent is working go in right away.** The agent keeps going with its current reply, approvals stay open, and your messages are answered in order. A message you queue on purpose says "Delivers when the current reply ends."
- **Native chats heal themselves.** If an agent's host stops mid-reply, Ghostex notices within seconds, clears "working" and picks the same chat back up, and the old agent is always stopped first so only one agent ever writes to a chat.
- **Messaging a sleeping or finished thread wakes it** and delivers the message, with no reload.
- **An expired Claude sign-in retries once with your refreshed login,** then shows a Sign in again / Switch account card instead of a raw error.
- **Codex in Native:** /compact works, model picks it doesn't support are refused, errors show as cards, account switches work, and the / list only offers commands that work.
- **Antigravity in Native** keeps pictures on your messages, shows its own / commands and gets the blue finished dot when a reply ends. Stopping it shows "Agent was interrupted" and leaves the chat ready, like Claude and Codex.
- **Claude's /context, /model and /effort output shows in the chat again,** in Native and Terminal-based chats.
- **Switch any chat to Native** from the pill above the chat box, or switch all your chats at once from the Native announcement. Coordinators switch between turns, and Switch to Terminal-based lives in More actions.
- **New chat users start on Native.** Terminal-based mode is marked legacy with a small dot in Settings > Agents, and it will go away in a future release.

### 🤖 Models

- **The model picker always names the real model,** like Opus 5.5, GPT 6.2 Sol or Gemini 4 Neon, never "Default". With no pick, a chat starts on the newest Opus, Sol or Neon, and the model you pick becomes the default for new chats.
- **Effort shows as dimmed text next to the model name,** the same in Native and Terminal-based chats.
- **Settings > Agents has a Default model for each agent,** and switching between Native and Terminal-based keeps the model, effort and 1M context.

### 🔗 Share links

- **Share a Live page or a localhost port with anyone through a link.** Turn it on in Settings > Sharing. Links expire after 24 hours by default, can have a passcode, and only reach that one page or port.
- **People you share a Live page with can answer it.** They type their name once, their answers come back to your chat as "Answered by" them, and you can open each person's answers on the page.

### 📥 Inbox and notifications

- **The Inbox is redesigned** with Pings, a Snoozed drawer and one Recent drawer for everything handled or done, with clearer icons.
- **Live pages without questions get Done, or Send to agent once you type a comment.**
- **The bell clears its number when you open it,** and rows stay highlighted until you close the popup or mark them read.
- **Errors show above the Inbox,** and the Boosts tip sits inside the chat box.

### 🎨 Look and feel

- **Modals are frosted glass that match your theme,** in every built-in theme, with calm neutral buttons instead of accent colors.
- **The default theme's blue is lighter,** and the "Ask me anything" card on Main Hub matches the cards around it.
- **Live page cards in chat are crisp and see-through,** and fold into compact rows in Summary mode.
- **Status dots overlap when there are several,** and sit at the right of section headers.
- **"Edited N files" in a chat looks like the rows around it,** with a diff for each file.
- **The chat box hint is one line,** and counts read correctly everywhere ("2 need you", "Every minute").

### 🧭 Main Hub and coordinators

- **Main Hub is always on.** You can collapse it, and Autopilot's supervisor now lives inside it instead of showing as separate projects.
- **Session details load section by section,** so the Overview opens right away.
- **Clicking a ping opens it at its final size,** and wait reasons name what a thread waits on in plain words.

### 🧩 Extensions and accounts

- **VS Code, Beads and Automate are now opt-in,** and Boosts and Find are easier to discover.
- **CLIProxyAPI hubs have an Add account button** for Claude and Codex that works for hubs on other computers too, plus an Accounts card and setup guide.
- **Workspaces can carry their own agent instructions and Claude connectors.**

### 🪟 Windows, Linux and macOS

- **Windows: six PowerShell and launch problems are fixed,** and Entra ID accounts pair with the phone.
- **Windows: Claude Code and Codex installed with npm start again with PowerShell 7** in threads, Ghostex Help and restored sessions, in Native and Terminal-based chats, instead of failing with "Invalid JSON provided to --settings".
- **Windows: the extra thin line between the sidebar and the chat is gone** at scaled displays like 175%.
- **Linux uses the system font for chat text,** which fixes Chinese, Japanese and Korean characters, thanks to @bet4it.
- **macOS: removing the menu bar icon sticks** across launches and updates.
- **macOS: Finder's Open With lists Ghostex once,** instead of once for every version you've installed.
- **Linux: dragging a window by its top band works on Hyprland,** and chats no longer flicker on NVIDIA under XWayland.

### 🩹 Fixes and polish

- **Antigravity's sign-in menu shows the Finish signing in card,** and text that only looks like a login menu is no longer mistaken for one, thanks to @cagatay-io.
- **An approval on a session's screen reads as needing you,** and closing one approval card no longer hides the next, thanks to @cagatay-io.
- **The phone's terminal keyboard help matches how it works now,** thanks to @cagatay-io.
- **Interrupted turns are never marked as finished,** and finished or closed threads no longer put a red dot on their coordinator.
- **Typing /compact no longer leaves a Saved draft on your other devices.**
- **Background CPU and memory use is lower** while Ghostex watches your chats.
- **The phone app no longer crashes on an info hint,** and phone screen tracking is fixed.

## 11.15.0 - 2026-11-22

**Ghostex 11.15.0 is out.** Four approval levels for Non-CLI sessions on the chat box's Mode button, top and bottom pin groups with discoverable separators on the rail, a Windows wake-from-sleep crash fix, older open pages and forms kept in the dock and Work panel, a scrollable phone pill row, and blurred art behind Live pages on the phone.

### 💬 Chat and approvals

- **Approval levels for Non-CLI sessions:** pick Ask, Auto-edits, Auto or Full access directly from the chat box's Mode button, taking effect on the next permission request without restarting the session, with approval cards explaining why an action paused for review on desktop, web and phone.
- **Only your own devices can raise approval levels:** agents can lower a session's approval level or turn off Agent approvals: accept all, never raise it or turn accept-all on.
- **Older waiting pages and forms stay in the dock and Work panel:** unanswered Live pages and forms from earlier in a conversation remain in the dock above the chat box and in the Work panel instead of falling out once they scroll past the loaded rows.

### 🧭 Rail

- **Pin anything to the top or bottom of the rail:** drag any pinned icon, link or separator freely between the top and bottom groups, or use Move to top, Move to bottom and Pin to bottom from right-click menus.
- **Discoverable rail separators:** add separators from the rail's ⋯ menu (Add separator, Add separator at bottom) or by right-clicking empty rail space, the ⋯ button, or any rail item, and unpinning from a right-click menu closes cleanly instead of morphing into the ⋯ menu.

### 📱 On the phone

- **Scrollable chat box pill row:** the project pill now sits inline as a normal pill in one horizontally scrollable row, so Boost, Links, Session details and the usage ring stay reachable on narrower screens without clipping.
- **Blurred art behind Live pages:** Live page sheets on the phone now display a blurred backdrop of your theme's artwork, matching desktop.

### 🩹 Fixes and polish

- **Windows wake-from-sleep crash fixed:** Windows no longer crashes on sleep or wake when system power events arrive while a window is closing ([#712](https://github.com/maddada/Ghostex/issues/712)).

## 11.14.0 - 2026-11-22

**Ghostex 11.14.0 is out.** Art themes with Polar Night as the new default look, Animated backgrounds and a matching floating Theme Editor, opt-in Non-CLI session mode, Find across prompts and agent answers, a redesigned Add Project folder picker, live previews in Settings > Experience, refreshed defaults for new installs, the rail's Links menu, phone Automations, and a wide round of stability and Cloud Box fixes.

### 🎨 Themes and look

- **Art themes and on-demand artwork:** six new Art themes (Moonwater, Glasshouse, Red Earth, Deep Current, Night Garden and Nocturne Canyon) join 32 artworks in one Artwork strip, so any artwork or your own image can sit behind any theme. Artworks download on demand instead of bloating the app, the 20 presets set their full palette colours, and every theme tile is a live preview screenshot.
- **Polar Night is the new default look:** new installs start on Polar Night with Polar's ice-blue accent in dark mode and Everforest Light in light mode, on both the computer and the phone. Your current look stays as it is.
- **Animated backgrounds:** Live backgrounds are now called Animated, with controls directly under the previews and brighter defaults.
- **Floating Theme Editor, Your themes and Ask Ghostex AI theming:** the floating Theme Editor matches Settings > Themes (with the Artwork strip, Animated controls and Window transparency), Your themes lets you save, rename, update and delete custom looks with multi-step Undo, onboarding adds a Make it yours step, and "Design a theme with Ask Ghostex AI" can style your workspace and offer custom artwork.
- **Blurred art behind Live pages:** Live page popup windows now display blurred Art and Animated backdrops behind the page.
- **On the phone:** Settings > Themes brings Polar Night and Everforest Light defaults, Polar blue, Art themes, the on-demand Artwork picker, screen art backdrops and Appearance sync.

### 💬 Chat, Find and session modes

- **Opt-in Non-CLI session mode:** pick between Agent CLI (default interactive terminal) and Non-CLI (structured ACP host, starting with Antigravity) per agent in Settings > Agents, with reload survival, image attachments, persisted approvals and a switch-to-Terminal option.
- **Find searches prompts and agent answers:** prompt-history search (`ghostex f` and Desktop Find) now indexes both your prompts and closing agent answers, with an All / Prompts / Answers toggle.
- **Compact and delta handovers:** a Final answers only toggle in Handoff / Export keeps handovers concise, and you can hand over only new turns directly into an existing live session.
- **Chat Status Line and Session details:** Chat Status Line is now an opt-in built-in extension (off by default); Session details shows Overview and Limits as collapsible sections, Customize session details tucks already-visible rows into a folded More group, the branch moves into Changes, and the Background pill jumps straight to Background tasks (desktop, web and phone).
- **Compact before sending and smoother chat box motion:** Ghostex waits for idle compaction before auto-sleeping a Claude session, asks whether to compact on Enter after an idle gap (desktop and phone), and glides smoothly when the chat box collapses or expands.
- **Triple backticks stay visible:** typing triple backticks in the chat box no longer stacks onto one character under fonts whose backtick has zero advance (such as Euclid Circular A).
- **Boost tip cleanup:** the Boost tip shows only before your first message without overlapping or sticking on screen, and the Try a Boost row is removed on desktop and phone.
- **Answering pills and dock polish:** hovering a sent message's answering pill shows what it answers and clicks jump right to it; the dock's "N more" line names how many rows are done versus waiting; dock counts and the working strip match at 13pt (desktop and phone); Quiet View's collapse rail works across every row; boxed tool cards keep square header corners while closing; and settled reasoning rows stay on the Thought card.

### 🧭 Rail, sidebar and projects

- **Links in the rail menu and rail separators:** custom links move to Links in the rail's ⋯ menu and pin straight onto the rail with a searchable icon picker, Edit and Change icon actions, draggable rail separators, a straight drag-drop indicator, and the side panel Browser's full toolbar on link pages. Saved links with matching icons also arrive in the phone's ☰ menu.
- **Computer icons on hover:** computer icons on session rows stay hidden until hover by default so multi-computer lists look calmer.
- **Redesigned Add Project picker:** Add Project is now a column folder browser with a right-hand preview pane, a Suggested grid of unadded Git repositories, and a places sidebar (Home, drives, WSL distros, common roots, Recent, Pinned and Computers), with matching Places and Suggested repos on the phone.
- **Cross-computer project History:** a project's History lists closed sessions across every connected computer while Separate by machine is off.
- **Sidebar polish:** under glass the rail is slightly more solid so Dock and Stage Manager icons stay muted behind it, collapsed-rail tooltips stay one line wide, Collapse All shows inward arrows, and lead sessions fold like coordinators with a crew badge and a Workers pill and popover in lead chats.

### ⚙️ Settings and Experience

- **Live preview in Settings > Experience:** trying a level card or Custom switch highlights what comes in or hides on a live preview of Ghostex before you click Apply (or Cancel to put it back), and the chat box expand button is now called Maximize chat box.
- **Refreshed defaults for new installs and clearer wording:** updated 18 built-in defaults (including Claude as the default prompt and title agent, Spaces on and following the active session, sleeping sessions when parking, board layout for tasks, muted thinking, softer two-tone completion sound and Lux voice; saved settings stay untouched), clarified the Moving section and Active projects labels, aligned Remote page icons, and locked sideways swipes to horizontal Settings strips.

### 👤 Accounts, usage and Autopilot

- **Accounts no-room notice with one-click fixes:** when no account has room, the limit card names accounts turned off here (Turn on), not signed in on this computer (Sign in), or manual-only with room (Use it for this session), on desktop and phone.
- **Usage CLI shows refill times and limit resets:** `ghostex accounts status` and coordinator usage print one compact line per account with remaining limit resets, window reset times and whether agents may switch to it; coordinators never count manual-only or turned-off accounts as room and include the limit-reset option in LOW/OUT hints.
- **Antigravity quota handling and exhausted pool recovery:** Ghostex reads Gemini and Antigravity quota resets, shows quota countdowns and card actions on desktop and phone, sends Grok Bot alerts, and handles exhausted account pools cleanly in Autopilot and coordinators while keeping limit-paused threads out of Needs you.
- **Installed-only agent launches and model picker:** chats never start on an agent CLI that isn't installed (showing a clear notice to install or pick another), setup saves the default it shows, and the model picker lists installed agents with a "+" button to Settings > Agents (desktop and phone).
- **Consistent 5h-over-7d usage display:** compact usage views show the 5h limit above the 7d limit and fix duplicate "resets in resets" wording.

### ✨ Ask Ghostex AI and coordinators

- **Ask Ghostex AI fixes and bug reporting:** Ask Ghostex AI opens straight in Chat so home-folder trust prompts stay hidden, shows its first message once, closes cleanly so the next open starts fresh with its memory intact, adds Earlier Chats (desktop and phone), counts open sessions like the sidebar, and helps troubleshoot Ghostex or file bug reports with a Report a bug chip on its welcome card.
- **Standing role line and leaner coordinator CLI:** ordinary sessions can carry a per-session standing role line ([#678](https://github.com/maddada/Ghostex/issues/678)), `ghostex coordinator status` prints a compact snapshot with focused subcommands (`threads`, `memory`, `usage`, `thread`), `item list --check` prints only items needing attention, work items are named in plain words, send receipts and terminal reads are compact, and `coordinator next-tag` run from a thread reads its coordinator's next tag.

### ☁️ Cloud Boxes, permissions and security

- **Cloud Boxes reliability:** the computer that creates a Cloud Box can open multiple chats and multiple boxes at once without stalling or sharing keys, unpaired devices lose access to running boxes right away, idle attach links close after three minutes, private GitHub repos prompt clearly for a GitHub login without leaking origin tokens, a session error no longer marks a healthy box failed, and Instabox lists only its supported 4x8 size.
- **Clearer OS permission dialogs and bundled updates:** macOS Keep Awake and Remote Login dialogs and helpers carry the Ghostex name and icon, Settings > Security explains each helper, Windows `gxserver.exe` and `wmx.exe` carry Ghostex descriptions, and the Code view updates to VS Code 1.146.0 (code-server 4.146.0) with Node 24.22.3 alongside bundled SQLite 3.54.1 and zip security updates.

### 📱 On the phone

- **Automations screen:** view, pause, resume, triage and run each computer's scheduled automations directly from the phone ([#708](https://github.com/maddada/Ghostex/issues/708)).
- **Android terminal selection crash fix:** switching or detaching a terminal session ends its text selection so Copy on a stale selection bar can no longer crash the app ([#705](https://github.com/maddada/Ghostex/issues/705); ships in the new Android app build).

### 🩹 Fixes and polish

- **Fixed a crash when changing the interval slider in Settings > Autopilot** (or custom colour pickers and disconnected-account replies) ([#709](https://github.com/maddada/Ghostex/issues/709)).
- **Linux: changing the desktop theme on KDE Plasma no longer crashes Ghostex** ([#706](https://github.com/maddada/Ghostex/pull/706)), thanks to @vbasky.
- **Remote project automations now route to the computer that owns the project** instead of failing with "Project not found" ([#707](https://github.com/maddada/Ghostex/issues/707)).
- **Antigravity 1.5.14 Orchestrator statusline parsing** fixes model-change timeouts and held queued messages ([#703](https://github.com/maddada/Ghostex/issues/703)), and queued prompts popped by the play button now submit cleanly.
- **One press always stops Live page dictation,** and cancelling a dictation offers Restore (desktop and phone).
- **Completed work items stay out of Needs you** after post-done asks or Done, and background-only or stale work no longer keeps a chat stuck on Thinking.
- **Stopped Easy Connect runtimes never leave orphaned helpers behind.**

## 11.13.0 - 2026-11-21

**Ghostex 11.13.0 is out.** Ask Ghostex AI greets you with a welcome card and helps you set up, a tidier rail and sidebar, Hide Space, Mark as read in the dock, Fetch latest models, a new default dark look, linked Live pages you can answer, Screenshot mode, Claude limit resets, and a long list of fixes.

### ✨ Ask Ghostex AI

- **Chief of Staff is now Ask Ghostex AI,** everywhere you see it: its sidebar row and Main Hub pin, the rail button, Settings, menus, notifications and Help. A chat you renamed yourself keeps your name; `ghostex chief` still works.
- **Ask Ghostex AI is where Ghostex starts:** Main Hub and Ask Ghostex AI are on by default (unless you turned Main Hub off yourself), and it runs on your default agent's best model at High (newest Opus, GPT Sol or Gemini Neon), unless you picked one by hand.
- **Nothing is spent until you press Start:** its first message waits on the Start card, and its first reply greets you with a getting-started form (projects, theme, settings, phone, computers, Boosts and Autopilot).
- **A welcome card in its empty chat:** a ghost with a clipboard, First steps that tick themselves off as you add a project, sign in an agent, start one and pair a phone, and prompts to try; once you are set up it says "Hi again!" with what is going on. A prompt only fills the chat box, on a new line after what you already typed.
- **Antigravity is a full choice in setup,** beside Claude and Codex: Install, a sign-in check with a Sign in button for its Google sign-in, and the default agent pick. Ask Ghostex AI on Antigravity answers the folder question for its own chat without leaving your home folder trusted for every Antigravity session.
- **On the phone,** the Ask Ghostex AI row starts it on your default agent with "Start here".

### 🧭 Rail and sidebar

- **The rail's top row:** with the rail on, Toggle sidebar is the rail's first button and stays put whether the sidebar is shown or hidden; on macOS the window buttons sit over the sidebar, and the notifications bell sits at the top left of the sidebar's top bar.
- **Rest on the rail to peek:** with the sidebar hidden, resting the pointer on the rail's top half slides the sidebar out, and its bottom half slides out the Agents Panel; a quick click on an icon opens only that icon.
- **A cleaner rail:** no border on its right, a divider line between the rail and the docked sidebar up to the window's top, a plain person or bag icon for the workspace, the app's own flower for Main Hub and Ask Ghostex AI, and outline pins in its ⋯ menu. The rail is for agents and hubs: side panel views and Notifications are off it (pin them from ⋯), and Main Hub steps off while the Unified sidebar shows Ask Ghostex AI.
- **Roomier sidebar spacing:** a 52pt rail with larger buttons, taller session rows, sentence-case headings and clearer gaps between groups.
- **Pointing at the rail's usage button shows your account cards** at the sidebar's foot until the pointer leaves them; a click still pins them.
- **The work area is always framed,** as a card inside the window on every platform; the Frame the work area setting is gone.
- **The project menu follows the session menu:** tiles for Rename Project, Add Worktree, New Terminal and New Tab, then Copy, Organise, Hide and More.
- **Session details opens like the Work panel,** on the chat's right at the same width, docked or floating; opening one while the other is open swaps them in place.
- **Files & Links** is the new name of the session menu tile and the Files card.

### 🗂️ Spaces and workspaces

- **Hide Space:** a Space's menu has Hide Space, which takes it off the Spaces row on every computer and phone; Sort & Filter > Show Hidden draws it dimmed with Unhide Space.
- **Space and computer tiles show their status as a small dot in the top-right corner** instead of a large dot over the bottom edge.
- **Workspaces keep to themselves:** a Space or project another computer files in your Work workspace no longer shows (empty) in Personal.
- **Switching workspace and back returns to the same Space and chat.**

### 💬 Chat

- **Fetch latest models:** a refresh button at the right end of the model picker's search row reads the agent's model list again, on the computer and the phone. The Antigravity tab lists Gemini 4 Neon and both Orchestrator planners.
- **Switch agent before the first message, in place:** picking another agent's model in a session that has no conversation yet (a new thread, a coordinator before Start) switches that same session and keeps your draft, instead of offering a handover. Switch Account does the same.
- **Mark as read in the dock:** a Needs you row leads its buttons with Mark as read (an open envelope), except on a row that asks you a question.
- **Custom Boosts:** a Boost you just made shows in the `*` picker without reopening the chat, and a custom Boost row in the Boost menu has an Edit button on hover.
- **"2 held notes went in with this message"** now shows under a message from another agent too, on the computer and the phone.
- **The question tag pill** is a softer pink.

### 📄 Live pages

- **Linked pages work:** a Live page's links to the HTML files beside it open those pages (they could 404), switch pages inside the phone's page view, and a link to this computer from a remote computer's page stays on the tunnel.
- **Sections you can answer:** a section opened from a page's link answers to the same agent as the page, so its answers and Mark as read reach that agent, and it waits in the dock once opened until you answer it or mark it as read. Retiring a page also retires its sections.
- **A retired page stops waiting everywhere,** in every chat that shows it, Needs you, the dock, the phone and the sidebar, not only in the session that published it.

### 🎨 Looks

- **A new default dark look:** a new install's dark mode is Inkstone, a muted blue-black with paper-white text and a cinnabar accent, instead of pure black. Your current look stays as it is.
- **No theme changes your fonts,** and the other agent-made looks (Firefly Forest, Ember Forge, Synthwave '84, Polar Night, Orchid Dusk) are calmer in the same way as Inkstone.
- **Screenshot mode:** one switch in Settings > Accounts (or Toggle Screenshot Mode in the command palette) masks every email, names accounts "Account 1, 2…", hides the account tiles and the other workspaces' names, and shows an amber chip at the sidebar's foot until you turn it off. It never syncs.

### 👤 Accounts

- **Claude limit resets everywhere:** `ghostex accounts`, Session details, the sidebar tile, the new-session picker and the phone show how many limit resets each Claude account has left.
- **Use a limit reset automatically (Autopilot, off by default):** when a session is stuck at its account's limit and Anthropic confirms it, Autopilot can spend one of that account's resets. Only you can turn it on.
- **An account with an issue shows a small amber dot** on its icon instead of turning its name and numbers amber (sidebar, chat model pill, Settings > Accounts and the phone).

### 🤖 Agents and coordinators

- **Lead links go two levels deep:** a main lead, its sub-leads and their sessions, and a lead always gets the reply its linked session finished with ([#701](https://github.com/maddada/Ghostex/issues/701)).
- **`ghostex agents create` takes `--model` and `--effort`,** and `ghostex clear-command` says "sent, not confirmed yet" when it can't confirm ([#700](https://github.com/maddada/Ghostex/issues/700)).
- **`ghostex agents wait-reply`** waits for an agent's next reply (or one holding given text) and exits with a clear message on timeout.
- **Sending from Grok Bot as you works and is labelled** "Sent via Grok Bot", and a send from outside any session tells you the exact `--as-user` command.
- **More agents know they run in Ghostex:** Antigravity, Grok Build, OMP, Copilot, Kiro, CodeBuddy and Qoder sessions get Ghostex's note, which now also asks every agent to link what it mentions and keep the images it shows in Ghostex's image folder.
- **A coordinator's first message is safer:** it shows once after Start on Antigravity, reaches Codex at Full access, and is never typed after a turn you started yourself in the terminal.
- **`ghostex debug show-modal`** opens a one-time pop-up (like Meet the rail) again for a look, without changing whether it was shown.

### ☁️ Cloud Boxes and extensions

- **Instabox Cloud Boxes boot again** when Easy Connect is off on the guest, and a box whose boot fails is stopped at its provider instead of left running ([#698](https://github.com/maddada/Ghostex/issues/698)).
- **Choosing a Codex account with Tab keeps your Cloud Box choice** ([#699](https://github.com/maddada/Ghostex/issues/699)).
- **Turn Main Hub and GBots on for a connected computer** from Settings > Extensions, so Ask Ghostex AI starts there ([#695](https://github.com/maddada/Ghostex/issues/695)).
- **Installing skills no longer makes folders for agents you don't have** ([#696](https://github.com/maddada/Ghostex/issues/696)).

### 🩹 Fixes and polish

- **Next and Previous Session (Ctrl+Tab) keep working** when the selected session is asleep ([#697](https://github.com/maddada/Ghostex/pull/697)), thanks to @roypadina.
- **The Notifications dropdown always opens under the bell you clicked.**
- **The workspace tile's menu opens with VoiceOver** (VO-Shift-M) and other accessibility tools.
- **A page opened read-only from its file** says that no agent sent it, so nothing was sent.
- **Tooltips in the model picker** stay on one line and fit their text under glass.
- **Reading Antigravity's model list** no longer leaves scratch folders in Antigravity's trusted list.

## 11.12.0 - 2026-11-20

**Ghostex 11.12.0 is out.** A new icon rail beside the sidebar (Classic stays one click away), eighteen Boosts in one menu, a workspace tile with its own icon, one session menu everywhere, message IDs, lead links for any session, `ghostex clear-command`, a fresh default dark look, and a long list of fixes.

### 🧭 The icon rail

- **A slim column of icons at the window's left edge** keeps Search, Notifications, Main Hub, Agents Hub, All Automations, Hermes, Claude and Grok Bot one click away, and stays when the sidebar hides. It is optional: Settings > Sidebar > Sidebar layout switches between Rail and Classic at any time.
- **Pin what you use and drag the icons into your own order:** the rail's ⋯ lists every item with a pin, and a right-click on an icon moves or unpins it. An item you haven't pinned shows under a dashed line while it is open.
- **Agents Hub and All Automations open in the window** from the rail, with the sidebar and side panel stepping aside until you click the icon again or open a session. All Automations shows every project without changing the one you're in.
- **Meet the rail:** on the first start of 11.12.0 your window moves to the rail and a short pop-up shows what it does, with Switch to Classic / Switch to Rail to compare both on the real window and Done to keep the one on screen. It shows once per computer.

### ✨ Boosts

- **Boosts add a ready-made ask to your next message:** pick one from the Boost pill in the chat box, or type `*` at the start of a word for a picker. Live page, Chart it, Side by side, Map it, Ask me in a form, Computer & Browser use, Embedded Browser use, Fix and prove, Second opinion, Plan with workers, Try it in a worktree, Save to Docs, Steps for me, Tell me when done, Ship it, Inbox it!, Schedule it and Triage requests.
- **One Boost menu:** every Boost in one list under Show, Actions, Work and Custom, one line each, with section chips to jump between them and a preview card of what the agent sends back.
- **New Boosts:** Ship it commits on a branch and opens a pull request (never merges), Inbox it! puts the agent's question and its answer on one Needs you card instead of the chat, Schedule it runs a task once later or on repeat, and Fix and prove reproduces a bug, fixes the cause and proves it with the same screenshot or test.
- **Chart it comes back as a Live page** with charts, stat tiles and tables, instead of charts drawn in the chat message.
- **Make your own Boosts:** select words in the chat box or a message and press Save as Boost, or add, edit, order and reset Boosts in Settings > Boosts. Boosts are gold now, and a new chat's Try a Boost row offers a few to start with.

### 📂 Sidebar and workspaces

- **The workspace is the first tile of the Spaces row,** its own icon on a disc of its colour: a click switches workspace, a right-click opens the workspace menu. Pick each workspace's icon in Settings > Workspaces > Icon. With the rail on, the tile sits at the rail's foot. Go to Workspace 1 to 9 hotkeys (Ctrl+Option+number on macOS, Alt+Shift+number on Windows and Linux).
- **Space and computer tiles show one status dot,** the most urgent state's colour (red for an approval or a blocked session, then pink question, blue finished, amber working), and hovering lists the counts. Every stack of dots puts the most urgent one in front.
- **A coordinator's merged worktrees share one banner** ("3 merged worktrees · Clean up all · Keep") that also says what it kept and why (ignored files, unmerged commits, uncommitted changes). Finished threads fold behind "N finished threads". Turn on Clean up merged threads by themselves in Settings to let Ghostex clean up the safe ones and offer Undo; it is off by default.
- **Rename a project** from its sidebar menu or with `ghostex rename-project`, and **move a project's folder on disk** with `ghostex move-project-folder`, which carries its sessions, worktrees and settings along (try `--dry-run` first).
- **A project whose folder is missing wears a slashed mark** instead of pop-ups: click it for what Ghostex found (renamed, a disconnected drive, gone) with Use that folder, Locate Folder…, Ask AI to fix and Remove project.
- **Coordinators start folded** on every launch and when a computer connects, and every sidebar element sits 10pt from both edges.
- **Mark the computer you're on** (a setting) shows a dot under its icon while another computer is connected, and every computer goes by its own icon and name.

### 💬 Chat

- **Message IDs:** every message you write gets an ID in its chat (M1, M2…). Copy message ID and Reference in chat are in its ⋯ menu, and `#M` opens a picker so the agent gets the start of the message you point at.
- **One session menu everywhere:** the sidebar row, the chat box ⋯ and the phone share one list with the same names, a quick row with Rename first and one More submenu. Right-click inside a message opens its ⋯ menu.
- **Pictures agents return show in the chat:** screenshots from cua-driver, Chrome DevTools and Codex's browser, and a picture linked relative to the session's folder, on the computer and the phone ([#680](https://github.com/maddada/Ghostex/issues/680)).
- **Claude's Effort card can turn Ultracode off,** shows the level it is on, and a new session starts at the effort you pick ([#694](https://github.com/maddada/Ghostex/issues/694)).
- **Codex Ultrafast is recognised:** a model pick confirms on it, held form answers go out, and custom Codex agents are followed without hooks, thanks to @suatkocar ([#691](https://github.com/maddada/Ghostex/pull/691), [#692](https://github.com/maddada/Ghostex/pull/692)).
- **OMP and Pi take a message sent while they work as a steer,** as Enter does in their own terminals. Settings > Agents > Messages sent while it works switches it back to After yield.
- **"2 held notes went in with this message"** under a message that carried notes other sessions held for it, and held notes no longer cost Claude Code a turn each ([#677](https://github.com/maddada/Ghostex/issues/677)).
- **A new chat's headline is one line,** and the "+" list offers every agent you can reach, this project's first, then one section per computer.
- **Approvals show their whole command** and the agent's warning, say Always allowed only for a lasting answer, and an approval is a dock row that leaves a few seconds after you answer.
- **The Reply box's Enter sends the reply,** and Option+Enter (Alt+Enter) adds it to the chat box.

### 🤖 Agents and coordinators

- **Lead links:** any session can lead others without being a coordinator. `ghostex agents create … --lead` or `ghostex agents link` links a session, its turns' final messages come back to the lead, and linked sessions nest under their lead in the sidebar and on the phone ([#678](https://github.com/maddada/Ghostex/issues/678)).
- **`ghostex clear-command <session>`** starts a Claude Code or Codex session's conversation over in place, never while it is working, waiting on you or holds unsent text ([#685](https://github.com/maddada/Ghostex/issues/685)).
- **Lean Codex workers:** Ghostex's own background Codex calls skip Codex's plugins and extras, and Settings > Agents > Defaults > Lean Codex workers does the same for the Codex threads a coordinator starts.
- **Every question reaches you with its subject and a description,** and a Needs you row from another chat has Jump to context.
- **Ghostex's agent skills are now one small `ghostex` skill** that points agents at the CLI's own guides, so agents always read help that matches your version.
- **A stopped Claude workflow's agents leave the Subagents panel** instead of staying "running" forever ([#676](https://github.com/maddada/Ghostex/issues/676)).

### 📋 Work and Needs you

- **Needs you rows are calmer:** Details and Reply are square icon buttons, a page or form row shows answered/total ("2/7") at its right end, and the header's Work button drops its count badge.
- **Live pages pick right on the row:** a checkbox (or radio) and a Note on every row of a list, and long Markdown rows fold.
- **Opening the bell reads its finished rows,** so its badge keeps only what still needs you.

### 🎨 Look

- **A new default dark look:** Black, glass tinted 88, a 4 point blur, the Kanagawa Dragon terminal palette and the Ink Live background. If you have used Ghostex before, your dark look stays as it was.
- **Cards over the chat stay readable under glass:** the Dictate card, the recording pill and the subagent viewer are opaque, and lifted bars, dropdowns and notices are lighter.
- **One theme gallery:** agent-made looks join the presets row, with one Describe a look row.

### 🌐 Remote computers and accounts

- **A computer removed and added again keeps your Mac approving there,** a notice the Mac can't answer offers "Let <this Mac> manage <computer>", and the phone shows a live card for a computer's approval request.
- **A signed-out account's usage popup** lists where it is signed out, with Sign in again, and "Don't use on <computer>" stops it turning amber for a computer you don't use it on.
- **A message you send to a chat on another of your computers** carries its quotes of earlier messages there too.

### 📱 On the phone

- **Add Project is back in the ☰ menu,** right above Recent Projects ([#679](https://github.com/maddada/Ghostex/issues/679)).
- **The phone gets the workspace tile, the one session menu, message IDs, lead links, status dots and the new Needs you rows** over the air.

### 🩹 Fixes and polish

- **Send Bug / Feedback asks you to update first** when a newer Ghostex is out.
- **Ctrl+, opens Settings while a page window has the keyboard,** and Quick Access and the sidebar dialogs put an open page aside instead of closing it.
- **`ghostex theme set` applies every look setting again,** on all four Interface pages.
- **Background Claude jobs (titles, commit messages) no longer come back as sidebar sessions.**
- **Collab: an approved guest message is delivered once and never lost,** and a picture a guest pastes and sends at once goes through.
- **Windows reads one name per computer,** and `--computer` matches either apostrophe.

## 11.11.1 - 2026-11-19

**Ghostex 11.11.1 is out.** A calmer chat header, Grok Bot set up from Settings with no terminal and able to pass your answers on to your agents, CLIProxyAPI hubs as the place new sessions start with their usage in the sidebar, signed-out accounts shown in amber, Live pages, click-to-toggle Settings rows, and Workspaces fixes for remote projects.

### 💬 Chat

- **A calmer chat header:** it keeps the chat's and project's own controls (Start, Open, Commit, Work, the context ring and the panel toggles), and a ⋯ menu holds Grok Bot, Claude, Voice, Share and Open in a popup. Pin any of them from its ⋯ row and unpin it with a right-click; a control in use stays in the header while it is.
- **Ghostex pages are now Live pages,** on the page card, in Settings > Chat > Open Live pages in, the Resources list and Help. Only the name changes.
- **Opening a Live page that waits to be seen takes it out of the counts** (the bell, the sidebar dot, Needs you and the dock), and its dock row and Work card stay until you dismiss it or mark it seen.
- **The chat box stays usable while a private secret card is open:** typing goes to the card until you click into the chat box, and text there that looks like a key or token needs a second Send.
- **More commands get Copy and Paste in terminal:** a program Ghostex doesn't know counts when a flag or a path follows it, and a script run from here (`./run.sh build`) counts with any argument. A command too wide for its line is shortened from its start, so its end stays visible.
- **A command in the floating ask panel's title or status line gets Copy and Paste in terminal too,** and Ctrl+Insert on Windows and Linux, or Ctrl+Shift+C on Linux, copies the panel's selection.
- **Busy chats use far less power:** a fold animation whose row scrolled away no longer redraws the window every frame, and with Faster rendering off the Quiet View loader no longer lays out the chat 30 times a second.

### 🤖 Grok Bot

- **Set up Grok Bot from Settings > Grok Bot, with no terminal:** a checklist ticks off each step as Ghostex sees it, from finding the Grok Bot app and adding the published Ghostex bot to pasting its webhook and the test note.
- **Grok Bot can pass your answers on to your agents:** `ghostex agents send --as-user` sends a message as you, and it ends with "Sent via Grok Bot" (or "Sent from the terminal") so you can tell where it came from. A message one agent sends another always names the agent that sent it.
- **The two Grok extensions have clearer names:** Grok Bot Embed shows grok.com in the header, and Grok Bot Integration lets Grok Bot control Ghostex. Integration is on by default with its switch at the top of the Grok Bot page; turned off, your agents' notes wait until you turn it back on.

### 👤 Accounts

- **A CLIProxyAPI hub can be where new sessions start:** pick it in the New sessions start on rule in Settings > Accounts, or with `start-thread --account <hub>`. A session's automatic title, Generate Commit Message and Catch me up run on its hub too.
- **Hub accounts get usage meters at the bottom of the sidebar,** with Show usage in the sidebar in each account's pane. A login that is also a Claude Swap or Codex Swap account shows once, and each account's usage is read at most every 15 minutes.
- **`ghostex accounts hub list|add|update|remove` adds a hub from a terminal,** reading its keys only from a file or standard input.
- **A hub that is down says so:** a session asked to start on it says why and to pick another account, one that only follows New sessions start on starts on the account Auto would pick, and a hub session's error card says Can't reach the hub.
- **Hub fixes:** usage reads no longer fail with 429, a pasted management.html address works, a Claude session on a hub gets its key on Windows, a hub session runs the real `claude` or `codex` even when your shell has a function of that name, parallel launches on one hub no longer break each other, a hub's keys are never sent to a new address (changing it asks for them again), and agents started in your home folder can't read a hub's key files.
- **A signed-out account shows in amber:** its sidebar card's numbers (or its logo for Gemini, Cursor and Copilot), the chat box's account mark and the model pill, with a tooltip naming the computer it's signed out on. A computer that stops answering fades its cards instead, and they clear as soon as it reconnects.

### 📂 Sidebar and workspaces

- **A remote computer's project has Move to workspace too,** so it can move into any workspace and back, and a project added with Add Project on a remote computer joins the workspace of the window you added it from instead of Personal.
- **Folding a coordinator's threads while one of them is the open chat switches the window to the coordinator's chat,** as a click on its row does.
- **Ask Ghostex AI's chats show under Main Hub,** even with the Main Hub extension off, instead of as a project of their own.

### 🧩 Extensions and Settings

- **A click anywhere on a Settings row or card with one switch toggles it,** extension cards included, and Space or Enter toggles a focused row. An installed extension's card opens its page from its name or the Details chevron.
- **Workspaces moves to Settings > Extensions > Experimental.** Its switch keeps its value, and while it's off nothing of Workspaces shows.
- **The Git extension is retired:** the Store no longer offers it and an installed copy is removed. The header's Commit button and its Git popover are Ghostex's own and stay.
- **An extension's dialog can always be closed** with the X on its corner or Escape, so one with no close button of its own no longer stays on screen.
- **The Work items extension (0.3.1) leaves the left sidebar:** its Work list there is gone, and the Work button and Work panel stay.
- **Settings > Extensions lists the catalog even when one entry can't be read,** and an installed extension it can't read is skipped and reported once.

### 🧭 Agents and coordinators

- **`--body-file -` reads a message from standard input** for `ghostex agents send`, `agents create`, the main coordinator's send and `coordinator start-thread`, so text with backticks or `$` can go through a quoted heredoc without the shell running it.

### 🪟 Windows

- **An inline page window shrunk to a strip grows back to a usable size,** and a hidden one stays hidden instead of coming back unclickable.

### 🩹 Fixes and polish

- **Screen readers and automation tools can press the Work button, sidebar menu rows and a Work card's More actions,** and Needs you rows and Work cards are named after their to-do.

## 11.11.0 - 2026-11-19

**Ghostex 11.11.0 is out.** Work items and a Work button for any session, two computers' servers linked with no desktop app, Grok Bot driving your agents, your own update-check times, a focused Interface settings group, and a big round of speed fixes for Windows with many agents.

### 📋 Work items

- **Any session can keep its own work items,** not only coordinators: while Work items is on, a session's to-dos, waits and finished work fill its Work panel, dock rows and cards under a Topic you can rewrite with a click ([#670](https://github.com/maddada/Ghostex/issues/670)).
- **A Work button in the header** opens the Work panel beside the chat, with a count of what waits on you. It shares the spot with Session details, one at a time.
- **Needs you cards look like their dock rows:** the title wraps over as many lines as it needs with the answers under it, and a click on a card opens what it points to. A page opens at once.
- **`ghostex agents send --with-next` holds a note for the other session's next message,** so a note that needs nothing now never starts a turn by itself ([#670](https://github.com/maddada/Ghostex/issues/670)).
- **The Thread brief extension is now Work items (0.3.0):** turn it on in Settings > Extensions for the Work button and a Work list of every session with work items. Your old briefs move into work items once, the objective becoming the Topic, and an extension's skill is in place only while the extension is on.
- **The floating ask panel's text can be selected and copied** with Cmd+C, Edit > Copy or a right-click Copy, and a web address in a to-do's title is a link again.

### 🧭 Coordinators

- **A new coordinator starts on the model and effort you last used for a coordinator with that agent,** so you pick it once; Opus 5.5 High is only the very first default, thanks to @sebastianarena ([#658](https://github.com/maddada/Ghostex/pull/658)).
- **A low-end model asks you to confirm** on the first-message card before Start, on the computer and the phone.
- **Grok Bot can drive your agents:** `ghostex grokbot connect` links a Ghostex bot in xAI's Grok Bot, so you can ask what your agents are doing and hand out work from its chat, and your agents send you notes through it. Ask Ghostex AI "how do I connect Grok Bot?" or run `ghostex grokbot instructions` for the steps.

### 🌐 Remote computers

- **Link two computers' servers with no desktop app:** `ghostex computers add <code>` pairs two gxserver computers so their agents can work across them, with each owner approving on the app or a phone ([#674](https://github.com/maddada/Ghostex/issues/674)).
- **Paired computers in Settings > Remote** lists a computer's server links with an Agent access switch and Remove, which ends the link both ways. A connected computer's Edit dialog and the phone have the same ([#674](https://github.com/maddada/Ghostex/issues/674)).
- **A remote session's merged-PR Clean up and Keep chips answer on its own computer,** and the where pill offers Open folder only for a session on this computer.

### 🪟 Windows

- **Many agents no longer bog Windows down:** far fewer wmx.exe processes (about 20 a minute instead of 47 with six agents), session lists keep working when Windows' session list stops answering, and Git reads, paste checks, status line refreshes and the server's database share the work instead of piling up ([#666](https://github.com/maddada/Ghostex/issues/666)).
- **Fixed a crash when a window closed while other work was queued,** and a Windows crash report now names the panic that started it ([#675](https://github.com/maddada/Ghostex/issues/675)).
- **Restored agent terminals no longer start Windows PowerShell 5.1,** and a restored agent whose exact resume fails runs its saved fallback ([#666](https://github.com/maddada/Ghostex/issues/666)).
- **An inline page's ⋯ menu shows over its page window.**
- **A cua-driver update refreshes the skill your WSL agents read.**

### 💬 Chat

- **A Codex model or effort pick waits for Codex's turn to end,** so the message behind it is never typed into the running turn, and a pick that meets a busy agent backs off instead of retrying over and over ([#666](https://github.com/maddada/Ghostex/issues/666)).
- **Claude rewinds work again on Claude Code 2.1.326 and later,** instead of timing out at the confirmation step.
- **An idle coordinator no longer keeps gxserver busy re-reading its transcript** ([#668](https://github.com/maddada/Ghostex/issues/668)), and renaming or closing a session rebuilds only the chat history that names it.
- **`ghostex` commands find their session from a sandboxed Codex,** so Needs you and private secret cards work there, and saving an automation refuses a model its agent doesn't have ([#669](https://github.com/maddada/Ghostex/issues/669)).
- **A question tag pill opens its page at once,** like the page card's Open.

### ⚙️ Settings

- **Choose how often Ghostex checks for updates:** a Checking for updates fold on Settings > Updates sets Ghostex, Agents, Tools and Extensions to every 15 minutes, 30 minutes, hour (the default) or day, or Only on Check now. Agents you turned off are never probed ([#673](https://github.com/maddada/Ghostex/issues/673)).
- **Interface is four focused pages** under a new Interface group in the Settings sidebar: Themes, Text & Fonts, Size & Zoom, and Window & Layout. Every setting keeps its value.
- **A theme colour row you haven't set shows the colour it paints now,** ready to adjust from there.
- **Read live status from Claude Code and Cursor** is a switch under Settings > Agents > Advanced, on by default, and Use agent hooks moves there too. Claude's status row stays clean, and outside Ghostex the helper only runs your own status line.
- **Floating Capture is an experimental extension:** turn it on in Settings > Extensions > Experimental. If you had the floating button on, it stays on.
- **Ghostex never overwrites an agent's config it can't read,** keeps its links and file permissions, and Uninstall all carries on past one it can't change.

### 📂 Sidebar

- **A sessions group's menu has Ungroup,** which removes the group and keeps its sessions open, and a new group opens its name for renaming.
- **Close Group, Remove GBot, Remove Department and Destroy Box ask in Ghostex's own dialog.**

### 📱 On the phone

- **The Work sheet shows its Topic,** and a tap rewrites it.
- **Paired computers** in a computer's settings, with each server link's Agent access switch and Remove ([#674](https://github.com/maddada/Ghostex/issues/674)).

### 🩹 Fixes and polish

- **Linux: the picture, wallpaper, Live or video behind the glass draws again** on X11 and Wayland ([#667](https://github.com/maddada/Ghostex/issues/667)).
- **Linux: quitting Ghostex with a web page open no longer leaves a "process crashed" notice** from its graphics helper.
- **Live glass shows its default animation** (Aurora in dark mode, Drift in light) when you never picked a style, instead of nothing.
- **Files: Cmd+click or Option+click on a link in a Markdown table cell opens it,** and a plain click still edits the cell ([#671](https://github.com/maddada/Ghostex/issues/671)).
- **Settings and the window stay responsive while Ghostex checks for updates,** and windows redraw only when what the Updates status shows changed.
- **macOS: writes into ignored folders no longer make Ghostex re-read a project's Git state** ([#666](https://github.com/maddada/Ghostex/issues/666)).
- **The dictation waveform follows how loudly you speak,** on the computer and the phone.

## 11.10.0 - 2026-11-18

**Ghostex 11.10.0 is out.** Pick any model and effort before a new coordinator starts, a where pill above the chat box, colour pickers and sliders for every theme colour, popups with tabs in their title bar, a calmer Workers list, and a long list of fixes from your reports.

### 🧭 Coordinators

- **A new coordinator's first message waits for you:** it sits in the chat box as a card with Show all, Edit and Start, so you can change the model and effort in the agent first. Typing a request and pressing Enter starts it with your request queued behind.
- **Any model can run a coordinator,** Antigravity's Orchestrator (Argon) included. The model picker only adds a quiet "You might get a degraded experience." on low-end picks ([#665](https://github.com/maddada/Ghostex/issues/665)).
- **The Workers list reads at a glance:** every worker is two lines, its title and what it's doing (Building, Testing, Editing files) with its tool calls and changed files. Hover a worker to see its work item's latest line.
- **Fewer "ok" replies:** notes that only inform wait for your next message, and a bare "ok" after a thread's report is hidden.
- **Autopilot:** read-only threads never wait on it, a switch lets read-only threads leave plan mode, and the supervisor gets regular check-ups and its own Open supervisor row.
- **Sandboxed Codex sessions can run `ghostex` commands,** with everything else still sandboxed, and the command finds its session even when Codex hides Ghostex's variables ([#655](https://github.com/maddada/Ghostex/issues/655)).
- **Automations can set the model and effort their runs start on,** a run whose prompt never arrives ends on its own instead of blocking every later run, and saving refuses fields it doesn't know ([#656](https://github.com/maddada/Ghostex/issues/656), [#662](https://github.com/maddada/Ghostex/issues/662)).

### 💬 Chat

- **A where pill above the chat box** shows the project, branch and the computer's own icon. Click it for the details: click any row to copy it, or use Copy path and Open folder. The header leaves the project out while the pill shows it.
- **Long messages are sent instead of held forever** when they need more rows than Claude Code's or Codex's input box shows ([#654](https://github.com/maddada/Ghostex/issues/654)).
- **Typing meant for a private secret card can never land in the chat box,** even if you click the chat box or a second card opens while you type ([#648](https://github.com/maddada/Ghostex/issues/648)).
- **The chat no longer misses a turn** the terminal shows, with OMP and with Codex when hooks are off ([#649](https://github.com/maddada/Ghostex/issues/649), [#650](https://github.com/maddada/Ghostex/issues/650)).
- **Switching to Chat while Claude's question is open** no longer hangs and fails ([#661](https://github.com/maddada/Ghostex/issues/661)).
- **The chat jumps back to its end when you send,** thanks to @sebastianarena ([#657](https://github.com/maddada/Ghostex/pull/657)).
- **Dismiss is quiet:** it no longer sends the agent a message, and finished items in the dock and finished-work cards offer Mark as read.
- **Quiet View folds every message to a thread** into its summary line, and its tool call and changed-file counts no longer double up.
- **Answered forms look calmer,** and a picture in a reply box no longer touches its label.
- **Paste in terminal and Run work on the first click** when the Commands panel is closed.

### 🎨 Look and feel

- **Every theme colour has a colour picker and a slider,** and a new Chat colours group leads with your own message bubble, with a See-through slider and a live preview. Links, pill dots and code blocks follow your theme colours, and the page says which colours a gallery theme set.
- **Popup windows have tabs in their title bar,** even with one tab. Drag tabs to combine, split or pull them out, the window has the main window's glass, and expand and shrink take effect right away.
- **Menus are frosted:** the notifications menu blurs what's behind it, and a page's right-click menu closes when you click away or press Escape.
- **A signed-out account shows a calm card** with one sentence and a Reconnect button, instead of a yellow box.

### 📂 Sidebar

- **Drag projects from other computers into any order** in the one list and in Spaces, and the order sticks.
- **Sort sessions by Recent, Alphabetical or Created,** while pinned sessions keep your order, thanks to @sebastianarena ([#660](https://github.com/maddada/Ghostex/pull/660)).
- **The session menu reads Rename, Pin, Popout,** Copy ID tops the Copy menu, and Move to New Group is shorter.
- **Open Folder says why** when a project's drive isn't connected or its folder is gone, instead of doing nothing.
- **A project on one computer shows its machine icon as a label,** and Remove Active projects explains itself in an (i) tooltip.
- **Update all only updates the items it lists.**

### 🌐 Remote computers

- **Connect a Computer no longer waits on SSH,** and Ghostex never turns on SSH or installs OpenSSH by itself. On Linux, Turn on SSH shows your distro's install command with Copy, plus an Install button ([#663](https://github.com/maddada/Ghostex/issues/663)).
- **A session link for another computer opens there,** with no stray "Couldn't open it".
- **CLIProxyAPI hubs** can be added in Settings > Accounts once you turn on the CLIProxyAPI extension: see their accounts' usage and start sessions on the hub.
- **The help explains working across computers:** threads and agents on other computers, and handing a conversation over.

### 👤 Accounts

- **A new session no longer starts on an account that's full only for another model,** and Claude sessions get a name even when Claude doesn't write one ([#664](https://github.com/maddada/Ghostex/issues/664)).
- **Claude's idle compaction settings reach Claude only once you change them in Ghostex,** thanks to @sebastianarena ([#659](https://github.com/maddada/Ghostex/pull/659)).
- **A finished Claude session stays finished** after its idle compaction, with no false "stalled" nudge.

### 📱 On the phone

- **Swipe between Spaces** on the sessions list, and the same where pill, first-message card, two-line Workers rows and Mark as read as the computer.
- **The private secret card keeps the keyboard** while it's open.
- **Autopilot settings** put Advanced above the Log, with the read-only switch and Open supervisor.

### 🩹 Fixes and polish

- **Fixed a crash when changing a setting after Ghostex updated its environment,** and crash reports now carry what was on screen, the last few app events and the exact build ([#653](https://github.com/maddada/Ghostex/issues/653)).
- **Files opens links that point outside the project,** and Option-click opens a linked file in your default app ([#645](https://github.com/maddada/Ghostex/issues/645)).
- **Linux updates show the command to run,** with Copy and the release page.
- **The macOS terminal library is built optimized,** so the terminal is faster and lighter.
- **A Codex effort written with spaces is replaced, not doubled,** thanks to @sebastianarena.

## 11.9.0 - 2026-11-17

**Ghostex 11.9.0 is out.** Go back to the version you had in one click, report a crash in one click, sessions in their own window, plain approval cards, a setup row for Claude Swap and Codex Swap, and every release now passes a smoke test on macOS before it ships.

### 🛟 Safer updates

- **Go back to the version you had:** every update keeps the previous version, and Settings > Updates offers "Go back to <version>" any time something feels off. On deb and rpm installs it gives the one command that installs the older package.
- **If a new version keeps crashing,** Ghostex says so the next time it opens and offers Try again or Go back, and the update window says where to go back.
- **Report a crash in one click:** after a crash, the next open shows what happened, exactly what would be sent (version, system, where it crashed, recent log lines, with private details removed) and one Send report button. The same crash from many people lands on one issue so it gets fixed faster.
- **Every release is now smoke tested on macOS before it ships:** chats and coordinators with Claude and Codex, the terminal, the browser, typing everywhere, model changes and the fixes for recent crashes.

### 🪟 Work area

- **Open a chat or terminal session in its own window** from its right-click menu, the work area header, the split-pane grip, the Pop Out Pane hotkey or Option-click. Pin keeps it on top and closing it brings the session back ([#641](https://github.com/maddada/Ghostex/issues/641)).
- **Page windows keep their frosted glass on macOS** when the desktop picture file is gone, as with some live wallpaper apps.
- **Hidden projects and hidden collections no longer add dots** to their Space or computer tab, unless Show hidden is on.

### 👤 Accounts

- **A setup row at the top of Settings > Accounts** offers to install Claude Swap or Codex Swap when your saved accounts need it, shows the install, and on a failure says why with Try again and Copy details. Accounts that wait for it say "Needs Claude Swap".
- **Disabled accounts sit at the bottom** of the Claude and Codex lists, with the ones you use and the ones that need a sign-in on top.
- **A Claude session whose login expired moves to another ready account by itself,** and that account is marked for sign-in.
- **Codex rate-limit resets work again.**

### 🌐 Remote computers

- **Approval cards ask one plain question,** like "Let Office PC connect to MacBook?", with the words to check in big boxes and just Deny and Approve. Touch ID asks the same question.
- **A computer without a screen pairs from its terminal:** `ghostex computer-code` shows the code right away and says where to approve, and the approval shows as a card in your other Ghostex apps instead of on that computer's screen.
- **Connected computers never ask you for approvals on their own;** only something you do asks, once, and approvals you gave carry over restarts.
- **Connect a computer has Code, Headless server and SSH details tabs,** and says why it can't show a code instead of spinning.
- **A coordinator can start on another computer,** with its project and account picked on the agent step.
- **Windows: Ghostex moves to a free port when Windows reserves its usual one,** and your other computers follow it ([#639](https://github.com/maddada/Ghostex/issues/639)).
- **A plain folder never merges with another computer's project just by its name.**

### 🩹 Fixes and polish

- **A long one-line message reaches Claude Code on a short terminal,** and a message never stays stuck as sending ([#643](https://github.com/maddada/Ghostex/issues/643)).
- **Changing the model or effort no longer leaves stray /model or /effort text in Claude's or Codex's input box.**
- **Update all never installs Hex by itself;** it shows under Not installed with its own Install button ([#644](https://github.com/maddada/Ghostex/issues/644)), thanks to @franklinselva.
- **Links, code and bold text show inside Markdown table cells** in the Files viewer ([#645](https://github.com/maddada/Ghostex/issues/645)).
- **A paste into the terminal that can't be delivered says why** instead of doing nothing.
- **Snoozed questions fold into one Snoozed row** above the chat box.
- **No error dialogs while Ghostex's server starts or restarts,** and a restart sends far fewer updates.
- **The sidebar shows its settled look from the first frame** at launch.
- **Ghostex skills work as slash commands in Claude sessions you start yourself,** and only Ghostex's own sessions use them on their own.
- **Linux (Omarchy): the usage pop-up, header dropdowns and the links card stay open** while you use them.
- **Windows: header dropdowns fit their window** at fractional scales.
- **A home folder project shows a house and a drive shows a drive,** never an app's icon from inside it.
- **Themes recolour the notifications menu and the Settings chat preview.**
- **`ghostex page retire` works again.**

## 11.8.2 - 2026-11-16

**Ghostex 11.8.2 is out.** It fixes the Mac app quitting when a chat shows a one-click answer, including on every launch for some people.

### 🩹 Fixes and polish

- **macOS: Ghostex no longer quits when you open a chat that ends with one-click answer buttons,** which for some people happened on every launch, thanks to @nadzifal, @NexiaMoe and @WangAxerold.
- **Ghostex's notes reach a coordinator as their own message,** and the chat hides them however they arrive, so a coordinator's reply is no longer lost behind one, thanks to @sebastianarena.
- **A coordinator's right-click menu groups its settings under one Coordinator row,** as the phone's long-press menu does.
- **A new chat in an existing worktree on another computer opens in Chat,** not as a terminal or an empty pane.

## 11.8.1 - 2026-11-16

**Ghostex 11.8.1 is out.** It fixes a freeze that could follow an update or restart.

### 🩹 Fixes and polish

- **Fixes Ghostex sometimes freezing right after an update or restart when a coordinator chat was open.**

## 11.8.0 - 2026-11-16

**Ghostex 11.8.0 is out.** Chill, Regular or Advanced in the new Experience settings, to-dos your agents leave you under Needs you, starred pages, a newer page that replaces its older cards, Reply with voice and pictures, switching a folder's branch from the new chat, OpenAI voice with your ChatGPT sign-in, `ghostex computer-code` for a server without the app, the Thread brief extension, the framed work area on Linux and Windows, and Ghostex for iPhone moving from TestFlight to the App Store.

### 🎛️ Experience

- **Chill, Regular or Advanced:** Settings > Experience sets how many buttons and details Ghostex shows, for the whole app or per area (Chat box, Chat, Sessions list), and a row says Custom once you change its settings by hand. Chill keeps the chat box simple and the chat calm: the running turn stays one line that counts its time ("Working · 1m 12s"). On the computer and the phone, each on its own.
- **The welcome asks how much to show:** its Workspace step offers Chill, Regular (picked) or Advanced and says what each shows, and a new phone asks once after pairing.
- **A simpler chat box when you want one:** with the terminal button off the row, ••• turns red and says why when the terminal has a problem, and with the mode picker off new Claude sessions start in Auto (or Bypass permissions while Skip permissions is on).

### ✅ Needs you and Reply

- **Agents leave you to-dos:** any session can leave you a step only you can do (`ghostex needs-you add`). It shows as a row above its chat box with Done, Reply and a chip that copies its command, and counts in the pink dot; a thread's to-do goes to its coordinator's Needs you.
- **Reply takes voice and pictures,** Reply in chat box puts the question in the chat box as a pill by its title, and Mark answered closes a question you answered in the chat ([#627](https://github.com/maddada/Ghostex/issues/627)), thanks to @sebastianarena for raising it.
- **The Reply card keeps one draft per session,** with its words, pictures and dictation, through a click away, another session, a quit or a crash, and dictation that lands after the card closed joins that draft.
- **A Reply names what it answers by its title** ("Reply about ..."), never a list of Q tags. On the computer and the phone.

### 📄 Pages

- **Star a page:** click the star in a page card's window bar or on its Chat Resources row, or pick Star page in its window's ⋯ menu (Star in the ⋯ menus on the phone). Resources' Starred filter lists them, stars belong to the chat, and a star moves to the newest version of the same file.
- **A newer page replaces its older cards:** showing the same file again marks its earlier cards Replaced so they stop waiting, and an agent can take back a page with `ghostex page retire` ([#626](https://github.com/maddada/Ghostex/issues/626)), thanks to @DaveW001 for raising it.
- **Mark all seen in the dock:** once two or more pages wait only to be looked at, one click clears them from the dock, the counts and the sidebar's dot, and their cards read Seen. On the computer and the phone.
- **Pages fit narrow windows and large text:** columns, frames and stat values no longer spill or overlap, and the "N of M answered" pill always shows and never covers the send bar or a control.

### 💬 Chat

- **Bigger, bold headings and a soft blue bubble for your messages,** bold words in the bright ink, "Image is being uploaded" under a message waiting for its picture, and a picture that fails to upload stays in the chat box for Send to retry. On the computer and the phone.
- **"Thinking…" while an agent works:** the playful words are now Settings > Chat > Advanced > Varied thinking words.
- **Calmer cards:** tool call cards, settled approvals and side questions are one-line cards, background tasks that end in a row share one tool call card, and a card holding one call says what it did.
- **One-click answers that don't fit stack one per row,** with long answers wrapping inside their button, on the computer, the web build and the phone, thanks to @sebastianarena.
- **Several page answers in one message** are each read, confirmed and settled, thanks to @suatkocar.
- **Yes on a Claude Code permission prompt** in a named session lands again instead of "Claude's dialog changed".
- **Message cards cut a long name instead of collapsing it,** and a Message to card shows when it went.
- **Approval cards keep Yes and No in reach:** in the Approvals menu a card's header and buttons stay put while a long command scrolls, and several cards scroll as a list. On the computer and the phone.
- **The Commit button shows the folder's changes:** +N -N and the push and pull counts, when the sidebar isn't already showing them for that project.

### 🗂️ Projects and sessions

- **Switch a folder's branch from the new chat:** click This folder's branch in the new chat's bar (or press Option+B) to search Recent, Local and Remote branches or create one. It checks out at once, offers New worktree when another session works on that branch, and asks first when the folder has uncommitted changes. On the computer and the phone.
- **Hide a computer's sessions in a project:** click a computer's icon on a project header to hide or show its sessions there, and Hide sessions and projects from computers that aren't connected keeps the list to what you can reach.
- **A shorter session right-click menu:** a row of Rename, Pin and Copy ID buttons, then Snooze, Park, Note and Tag As, with Sleep under Advanced, as on the phone.
- **Coordinators stand apart without bold,** with their team's status dots shown open or folded; Bold coordinator title brings the bold back.

### 🧭 Coordinators

- **Waits clear themselves:** a work item waiting on a release, a phone update or a rebuild comes back as Delivered once it happens, page and form questions can be waited on, and stale Waiting and Later items are named for a recheck.
- **The stopped-threads card** lists only threads that were working, has a clear Compact first tick per thread, and no longer shows 0K.
- **A coordinator's threads stay under it:** a thread linked from another project, or running on another computer, is listed under its coordinator in the Project list, on the computer and the phone.
- **Ghostex's own notes to a coordinator stay out of the chat,** and the list of open questions is sent only when it changes.
- **New Coordinator's Next opens the agent picker again,** its First message hint no longer runs under the footer, and a keyboard handoff held back by the New Thread picker lands as soon as it closes, thanks to @sebastianarena.

### 🌐 Computers and connections

- **`ghostex computer-code`** prints this computer's pairing code, the one Connect a Computer shows, and approves the computer that pastes it, so a server without the app can be connected to. It stops after 10 idle minutes or the first approved computer.
- **Linux computers wear their distribution's logo:** Manjaro, EndeavourOS, CachyOS, Linux Mint, Pop!_OS, openSUSE and NixOS join Arch, Ubuntu, Debian, Fedora and Red Hat, and an icon you picked no longer goes back to the penguin.
- **`ghostex project status`** shows a project's uncommitted and unpushed work on this computer and on every connected one, and says which computers are offline.
- **Add a computer from the phone with its SSH details** (host, username and password) instead of the code; it shows as "SSH · <address>", and Can't reach skips the Tailscale steps for it.
- **Steadier phone connections:** moving back to Tailscale waits for running commands, a sessions read cut off by the phone's own reconnect is read again quietly, and Send to developer names each computer ([#631](https://github.com/maddada/Ghostex/issues/631), [#632](https://github.com/maddada/Ghostex/issues/632)).

### 🎙️ Voice

- **Use my ChatGPT sign-in for OpenAI voice:** when Codex is signed in with ChatGPT on this computer, the Voice Agent can use that sign-in instead of a pasted OpenAI key, Settings says when it is in use, and a long key now saves and is checked against Realtime ([#629](https://github.com/maddada/Ghostex/issues/629)).

### 🧩 Extensions

- **Thread brief:** turn it on in Settings > Extensions to keep each session's objective, status, next up, done, blocked and parked items in a side panel, kept current by its agent, with a Briefs list in the sidebar's top row. Click the objective to rewrite it, on the computer or the phone ([#593](https://github.com/maddada/Ghostex/issues/593)), thanks to @DaveW001 for the idea.
- **Extensions can tell new agent sessions about themselves** in one short line you allow on the install card (coordinators and their threads never get it), and a panel's text can be editable.

### 🐧 Linux and Windows

- **The framed work area on Linux and Windows:** Frame the work area shows the work area as a card inside the window, with web pages, terminals and panes rounded to the card.
- **Window buttons on Omarchy and Hyprland:** minimize, maximize and close sit in the header's top right, and Minimize shows only on floating workspaces, where Omarchy can minimize. The buttons wear the header's colour, so the chat no longer shows through them.
- **Linux: Settings, Connect a computer and every other dialog get a thin edge.**

### 📱 On the phone

- **iPhone: Ghostex is on the App Store.** This is the last TestFlight build: it asks you once to switch to the App Store version, which gets every update from now on, and its Update button opens the App Store.
- **New session picks the project and type,** the session wall marks coordinators with a crown, and chats run full width on tablets, thanks to @sebastianarena.
- **The chat box no longer flashes or jumps while you type,** matches the desktop's pills, and shows a picture's chip at the caret while it uploads.
- **An open session tab follows its session's new title** after a rename, and a computer that can't be reached keeps its red icon on the home row.

### 🩹 Fixes and polish

- **Claude account switches work with many sessions open:** a switch no longer fails with "Could not inspect the agent" and leaves an empty shell ([#630](https://github.com/maddada/Ghostex/issues/630)).
- **Browser tabs keep their place:** local file:// tabs survive a relaunch, committing an address keeps the tab where it was, and an Advanced Browser switch reloads open pages on launch, thanks to @suatkocar.
- **Antigravity: a message sends again** when the agent's last line ends in a link ([#637](https://github.com/maddada/Ghostex/issues/637)), thanks to @DanOverflow for raising it.
- **Right-clicking a web page in the browser** opens Ghostex's own small menu.
- **Cloud Boxes: a phone reading its kit while Start boxes from your phone is off** is refused cleanly instead of logging a server error, thanks to @cagatay-io.
- **Help describes the updated iPhone crash reports,** thanks to @cagatay-io.

## 11.7.1 - 2026-11-15

**Ghostex 11.7.1 is out.** Sessions no longer wake up and spend your usage on their own after a usage limit or a restart, long chats are compacted before they carry on, workers under a coordinator stop sending you notifications, the project picker and the browser bar show each computer's own logo, sidebar extensions arrive, and Settings search finds only real matches.

### 🔋 Usage after a limit or a restart

- **Sessions stay put after a usage limit:** with Switch accounts and no saved account, a session at its limit stays stopped and nothing is typed into it. After a restart, a limit wait asks "Continue after the limit reset?" with Continue and Not now, and while it waits a card shows the time and a Stop button. A message Ghostex sends by itself now says so (#608).
- **Threads stopped by a restart wait for you:** a coordinator's threads that were cut off when Ghostex closed show a red dot ("Stopped when Ghostex closed"), and the coordinator shows one card with Carry on and Not now. Turn on Resume sessions after a restart to let them carry on by themselves (#608).
- **Compact first, save usage:** the Continue and Carry on cards have a Compact first box, ticked for chats above the size in Settings > Agents > Claude Code > Compact chats above (200K by default), so a long chat is summarised before it re-reads everything after a break. Claude, Codex, Grok and Cursor.
- **Workers are compacted before their coordinator returns:** when a coordinator messages a thread whose prompt cache has expired and whose chat is above that size, Ghostex compacts it first, then delivers the message. Turn it off with Compact workers before a coordinator returns to them.

### 🧭 Coordinators

- **Workers stop notifying you:** a coordinator's thread that finishes, asks a question, gets stuck or ends on an error tells its coordinator instead of you, and only shows its red or pink dot. Approvals and blocked accounts still reach you, and a worker's approval opens on the coordinator. Settings > Notifications > Workers (Off, Silent or Sound) brings them back. On the computer and the phone.
- **A clearer Workers popover:** running work and threads that need you come first, finished ones fold into one line, and each row shows the agent's logo, a two-line preview and its work item.
- **Threads named in the chat look calmer:** a thread's name is text with a faint dotted underline, no frame, with a dot only while it works or needs you, in messages, on Message from and to cards and in the chat box. Clicking a name for another computer's session opens it there.

### 🖥️ Computers

- **Each computer wears its own logo:** pick Apple, Windows, Tux, Ubuntu, Debian, Fedora, Arch or Red Hat as a computer's icon, or let it show its own system's logo; every computer you connect sees the same icon.
- **A new project picker:** each project is one line with its own icon (or its letter on a coloured tile), and its computers sit in columns as their logos, with a computer that isn't connected shown faint. The browser's address bar also shows only the logo of the computer a page loads from, with its name on hover.
- **Remote connections when two computers share an id:** Ghostex now tells this computer apart from a remote that happens to share its short server id, and says why agents can't reach it, thanks to @banozz0.

### 🧩 Extensions

- **Sidebar extensions:** an extension can add its own mode beside Bots, sections above or below the projects, a side panel and its own pages, and can ship an agent skill you choose to install with it.
- **The Store shows more before you install:** each extension's real icon, README and changelog, and a GitHub link for community extensions. Store pages load faster.

### 🐧 Linux and Windows

- **Omarchy and Hyprland:** dragging a Ghostex window follows the pointer without black flashes, Ghostex's own windows can be moved by their top strip, and double-clicking it maximizes and restores the window.
- **Copy and paste in text boxes on Linux** with Ctrl+Shift+C and Ctrl+Shift+V, so Superwhisper and Omarchy's Super+C and Super+V reach the chat box.
- **Windows finds your editors for Open In:** Zed, VS Code, VS Code Insiders, VSCodium, Cursor, Trae, Kiro, Antigravity and JetBrains IDEs installed on Windows now show up and open.

### 🩹 Fixes and polish

- **Terminals open when macOS blocks a copied helper:** source builds that macOS won't let run from Ghostex's session folder fall back to the app's own copy instead of hanging (#619), thanks to @banozz0.
- **Settings search finds only real matches:** searching "spaces" no longer lists every page with "workspaces" or "Monospace" in it. On the computer and the phone.
- **Annotate in Files** keeps its buttons in the file's header instead of a floating toolbar.
- **A new session shows in the sidebar:** opening a session unfolds its collapsed section, group and project so its row is visible.
- **The phone's tab swipe** holds when your finger drifts down, and hovering a pinned coordinator shows the same buttons as any other row.

## 11.7.0 - 2026-11-14

**Ghostex 11.7.0 is out.** Agents can restyle Ghostex with sixteen new theme colours, a memory guard that stops a runaway command before the computer stalls, Claude Code's idle compaction and the 1-hour cache in Settings, settings you can export and import, a clearer Autopilot page, project folders you trust by choice, Easy Connect between two computers (also from the phone), the Beads view on the phone, Ghostex on Omarchy and Hyprland, and Superwhisper dictation on Linux.

### 🎨 Themes

- **Ask an agent to restyle Ghostex:** any agent can change the look with `ghostex theme`: the Interface settings and sixteen new theme colours (borders, dividers, text, grey text, the accent, cards, controls, menus, rows, your messages, the chat box and the status colours), each set apart for dark and light mode, so "the borders are too bright" is one command. The agent's chat shows a Theme changed card with Undo and says when a change makes something hard to read; `ghostex theme undo`, `redo` and `history` keep the last 20 changes.
- **Theme colours in Settings:** Settings > Interface > Theme colours lists the sixteen colours for dark and light mode, with Reset on each and a warning when a colour is hard to read.

### 🧠 Memory guard

- **A memory guard, on by default:** when the computer has been critically short of memory for 10 seconds, Ghostex stops the heaviest command an agent session started (or reloads the agent when it is the heavy part), and stops the whole session if memory is still critical 30 seconds later. That chat shows a card saying what was stopped and you get a notification. Turn it off in Settings > Power & Sleep > Memory. On macOS and Linux.
- **A session the guard stopped shows a red dot** until it runs again, and opens to the guard's card. The guard's switches apply to every computer you use, and the phone reads and changes them in Settings > Connection > Memory.

### 🤖 Agents

- **Claude Code's idle compaction in Settings:** expand Claude Code in Settings > Agents to turn off compacting idle chats before the prompt cache expires, set the smallest chat it compacts (100K to 500K), or ask for the 1-hour prompt cache on an API key, Bedrock, Vertex or Foundry. Session details' Cache card shows the cache length and when an idle chat will be compacted. The phone has the same settings in Settings > Chat > Claude Code.
- **Compact an idle Codex chat before you send:** when a Codex chat's last turn is more than a day old, the chat box shows "Option + Enter to compact then send" ("Alt + Enter" on Windows and Linux), so the next message doesn't re-read the whole conversation uncached. The hint goes once a new turn starts.
- **You choose which project folders agents trust:** project folders are no longer trusted for agents automatically. When an agent asks whether to trust its folder, the chat shows a Trust this folder? card naming the agent and the folder, with Trust folder (Cmd+Enter) and Don't trust (Esc). To trust every project folder again, turn on Settings > Agents > Trust project folders automatically in that computer's own Settings, which asks for Touch ID, Windows Hello or your password. On the computer, in the browser and on the phone.
- **Restart in Bypass when idle:** the Mode menu's greyed Bypass row has a switch that waits until Claude is idle, restarts it on the same conversation in Bypass, and keeps that chat starting in Bypass. Turning it off before then cancels it.
- **The chat asks before turning an agent's hooks back on:** a Claude, Codex or OpenCode session Ghostex can't follow for 90 seconds now shows a "Turn on Claude's hooks?" card instead of installing the hook by itself, and Use agent hooks moved to Settings > Debugging.
- **Codex keeps other tools' hooks trusted** when Ghostex moves its own Codex hooks, and a Codex sitting on a sign-in screen or a dialog no longer looks like a Codex Ghostex can't follow (#604, #610), thanks to @sebastianarena.

### 🛡️ Autopilot

- **A clearer Autopilot page:** pick Off, Careful or Full at the top (Custom when you mix your own), then one row each for questions (Wait for me, or answer after 5, 10 or 15 minutes) and permission (Wait for me, Safe steps, or All but limits). Approval cards now wait a minute for you before Autopilot answers them, hard limits show and count only with All but limits, Every session lists the projects and sessions you left out, and the supervisor and the sweep moved under Advanced. On the computer and the Android app.

### ⚙️ Settings

- **Export and import settings:** Settings > Sync can save your settings to a JSON file and apply it on another computer, showing how many settings change before it saves them. Secrets, sign-ins and settings of one computer (folders, the glass picture, scale and zoom) stay out. Also `ghostex settings export` and `ghostex settings import`.
- **Settings show only what applies:** a row that only matters while its parent switch is on is hidden while that switch is off, and a turned-off agent's panel keeps only its switch, its command line group, Duplicate and Delete. On the computer, in the browser and on the phone.
- **A friendlier first run:** Welcome says Ghostex is the workspace around 20+ coding agents, its Coordinators tab plays a short demo, each agent row says how Ghostex follows it and the button names the agent it connects, and the devices page shows how your phone, other computers and Cloud Boxes connect.
- **Star Ghostex on GitHub:** after a few messages a small sidebar card asks for a GitHub star (Dismiss ends it), and Settings > About has a Star on GitHub row.

### 💬 Chat

- **Mentioned sessions are rich pills:** a session you mention shows in the chat box and the sent message with its agent's logo, title, a state dot and its computer's icon, and hovering it shows the session's card. Message cards and the Workers popover name sessions the same way. On the computer and the phone.
- **Quiet View shows a turn's time once:** an opened line's card is titled by its calls ("3 tool calls"), a line with several turns marks where each turn starts ("Then · 22s"), and a lone tool call gets its own card. On the computer and the phone.
- **The chat follows the end again** after a small scroll up or a scrollbar drag, as on the phone ([#615](https://github.com/maddada/Ghostex/issues/615)), thanks to @sebastianarena for raising it.
- **The usage bar holds steady:** it no longer flips between different sessions' readings, and the 7-day reset row stays (#614), thanks to @sebastianarena.
- **Up moves the caret in typed text:** Up recalls sent messages only when the chat box is empty or shows an unedited recalled message.
- **The Context card in Session details folds again,** starts folded with its usage and Compact context showing, and remembers your choice.
- **The selection bar and a command's Copy bar match the chat's menus** instead of a dark tooltip bubble.

### 🧭 Coordinators

- **An ask in the coordinator dock opens in a floating panel** over the chat, like a Ghostex page, with its description, answers, Reply and the ⋯ menu. It closes by itself with an Answered or Withdrawn toast when the ask is settled elsewhere. On the phone it opens in a sheet.
- **Quiet while threads work:** a coordinator's turn that ends while its threads are still working no longer shows a dot or sends a notification; the turn that ends with none working does.
- **A coordinator's threads stay under it:** a done thread kept open is no longer moved to Parked, Clean up in the Work panel no longer parks threads, and threads parked this way by earlier versions move back under their coordinator. A thread you park yourself stays parked.
- **Commands in an ask get Run in terminal,** as they do in the chat. On the computer and the phone.

### 🌐 Remote computers and Easy Connect

- **Connect two computers in one window:** Connect a Computer shows this computer's code with a box for the other's, one progress list, and Connect both ways when it's done. A computer paired with Easy Connect signs in with its own key, and Connect a Phone and Connect a Computer are separate items in the sidebar menu and Settings > Remote.
- **Connect two computers from the phone:** a paired phone can link two of its computers to each other both ways.
- **Easy Connect only when you ask for it:** nothing is added to Easy Connect while it is off, and the phone asks once whether a Tailscale computer may fall back to Easy Connect, with a Fall back to Easy Connect switch on each computer's page (#605, [#603](https://github.com/maddada/Ghostex/issues/603)), thanks to @sebastianarena.
- **A remote project's browser opens public sites from this computer** and sends only that computer's own and private addresses through it; the route chip says which.
- **Easy Connect is fast on Linux:** a link that goes over a Tailscale path no longer crawls at a few KB/s and drops.
- **Signing in to a Linux computer with its saved password no longer needs netcat,** so Easy Connect from Omarchy or Arch works without installing it.
- **Open pages keep working after a connection to another computer is rebuilt.**
- **Windows computers stay reachable:** commands sent to a Windows computer are no longer blocked by Windows Defender, and a terminal that fails to attach stops after 6 tries and says why. ([#613](https://github.com/maddada/Ghostex/issues/613))

### 🐧 Linux

- **Ghostex fits Omarchy and Hyprland:** menus, the model and Mode menus, More actions, toasts, onboarding and dialogs open in place at their own size instead of as large floating windows, pages open at their window's size, sidebar submenus open beside their menu, and a page's ⋯ menu and Snooze work.
- **Glass follows the desktop:** the window turns solid when the desktop won't blur, and glass comes back with Omarchy's Glassy Windows.
- **Superwhisper dictation on Linux:** Settings > Dictation offers Superwhisper where it's installed, with its own language, tone and vocabulary, and puts the text in the chat box (phone dictations too). A new install with Superwhisper starts on it.

### 📱 On the phone

- **The Beads view on the phone:** a Beads row beside Changes opens the Tree with filters, Show done, the sync pill with Pull and Push, and each bead full screen with its links, also for computers reached over SSH (#606), thanks to @sebastianarena.
- **A stuck iPhone connection is replaced in seconds** instead of being kept for a minute or more, and the computer stops waiting on a request that stopped arriving (#612, ghostex-mobile #43), thanks to @sebastianarena.
- **Logs export as a file** with the details that explain a dropped connection (#607), thanks to @sebastianarena.
- **The first screen offers Scan the code and Use Tailscale side by side,** and the demo is called the demo experience.

### 🩹 Fixes and polish

- **Sessions open through an app update keep access to Documents, Desktop and Downloads** on a Mac, and a terminal that already lost it after an update offers Restart. ([#611](https://github.com/maddada/Ghostex/issues/611))
- **HTML pages in Files and Docs open in their own isolated view,** and a ghostex:// link asks before adding a new project.
- **The Files view always shows its file list** when no file is open, and a list that fails to load says so with Retry.
- **A snoozed page stays hidden until its time.**
- **Dialogs in the browser have the app's rounded corners,** so the Rename dialog no longer looks cut off across the chat (#602), thanks to @sebastianarena for raising it.

## 11.6.1 - 2026-11-13

**Ghostex 11.6.1 is out.** Codex on Windows recovers when it quits, model lists read live from each agent, a coordinator on any agent with a clearer setup, fewer coordinator notifications, a limit card that can continue on Opus, folded sent answers, and many fixes, on the computer and the Android app.

### 🤖 Agents and models

- **Codex recovers when it quits early:** a Codex that quits before its first message shows "Codex isn't running" with Restart, and a message you send then restarts it and goes through. ([#595](https://github.com/maddada/Ghostex/issues/595))
- **Model lists come from each agent:** the model menu for Claude Code, Cursor and Antigravity now matches what the agent itself offers, read from its own model picker, with older versions under Legacy models (GPT-5.6 Terra, Opus 5 and Sonnet 5 are back there), and Antigravity lists Gemini 4 Carbon.
- **Amp picks its model in Amp:** Amp's model pill says "Pick the model in Amp" and opens Terminal view.
- **Gemini CLI is no longer supported:** it leaves Settings > Agents, the New session menu, setup and the Agents Hub. Antigravity CLI runs Google's Gemini models.

### 🔐 Accounts and limits

- **The limit card says why it didn't switch and can continue on Opus:** when no account has room, the card names the model ("No account has room for Fable 5.2"), says in one sentence why each other account is out and when it continues, and offers to continue on another model with room ("Continue with Opus 5.5 on ST"). A Fable session that runs out on every account continues on Opus by itself; turn that off with Settings > Accounts > Claude rules > Continue on Opus when Fable runs out. On the computer and the phone.
- **Usage shows right after a reset is used:** the usage popup, sidebar meters and Settings > Accounts show a Claude account's new limits at once, and clicking "Updated … ago" in a Claude or Codex usage popup reads that account again (Refresh now).

### 🧭 Coordinators

- **Pick a coordinator's agent after the form:** New Coordinator no longer asks for agent, model and effort; Next opens the agent picker, "Pick the coordinator's agent", with every agent you have, on the computer and the phone. Any agent can now run a coordinator.
- **A coordinator on a weaker setup says so:** a coordinator on a model or effort that may make it work worse shows an amber "Coordinator quality may be degraded" pill with why and Hide for this chat, and tells you once. A coordinator that drifts from its playbook is reminded in its next message.
- **Coordinators notify you only for what needs you:** a coordinator finishing a turn no longer notifies; only a turn that adds a question, a Needs you item or a Blocked item does.
- **Codex's own reviewer is no longer an approval for you:** an approval Codex's reviewer decides no longer shows as your approval card, and the Approvals pill is red while a thread's approval waits on you. ([#597](https://github.com/maddada/Ghostex/issues/597))
- **Workers shows each thread's work items:** a second line of item pills (two, then +N), with a hover card for the item's status, steps and asks and the thread's last report; a click shows the item in the Work panel.
- **Idle threads are left alone:** a thread that ended its turn with a background shell still running counts as idle, so it no longer gets "no new output" nudges or stall reports.
- **The How to use note reads in two short lines** under its pill.

### 💬 Chat

- **Your sent answers fold to one line:** the page's or form's name, "3 answered · 1 skipped" and a button that opens the page again; opened, each question shows once by its tag with its answer and note. On the computer and the phone.
- **Select text to reply:** selecting text in the conversation shows a small bar with Copy, Add to Chat and Reply.
- **Up recalls your sent messages:** Up in the chat box steps back through this chat's sent messages like a shell history, and never fails with "The agent already took this message".
- **Pictures and files move with a paste across computers:** a picture or file pill pasted into a chat on another computer gets its file copied there, so the agent can open it.
- **A "could not deliver" notice reaches a busy agent** as soon as its input box is ready, instead of waiting for a turn end that may never come.
- **The ? pill no longer opens an empty popup** for a question a work item also asks.

### 🛡️ Autopilot

- **Autopilot answers approval cards by default:** Answer approval cards is on when Autopilot is on (a choice you made stays), and Autopilot never approves anything for a read-only thread.

### 🩹 Fixes and polish

- **Drag another computer's sessions in the sidebar** between Pinned, Sessions and Parked, and reorder them among the pinned ones.
- **Popovers open at their full height** and fade in, instead of opening small and growing.
- **Every drag shows the same see-through ghost** as a dragged sidebar session.
- **Settings is quieter:** section subtitles that repeated what the switches say are cut or shortened.
- **The Grok logo is as large as Claude's** in the chat header, sidebar, pickers and Settings.
- **A tool call card opened inside a Quiet View card fills its width,** without the line beside its rows. On the computer and the phone.
- **The Beads view's Tree and Board read the same project,** a narrow panel fits a new bead, the search and links, the divider width is kept, links show whole on hover, and failed syncs are logged (#599), thanks to @sebastianarena.
- **An iPhone keeps a busy computer's connection** instead of reconnecting about every minute, a busy computer says what Reset connection does, and the phone's kept logs scrub names as they are written (#596, ghostex-mobile #39), thanks to @sebastianarena.

## 11.6.0 - 2026-11-13

**Ghostex 11.6.0 is out.** Quiet View for every chat and a new Summary view, Session details in Overview and Limits tabs, Ghostex pages you can export and answer anywhere, Snooze for pages and forms, a voice agent that waits for "reply", calmer dictation that opens Hex by itself, accounts of your other computers managed from here, agents that run without Ghostex's hooks, read-only threads for coordinators, long messages that always arrive, Claude on Windows PowerShell 5.1, and a lighter phone app.

### 👁️ Chat views

- **Quiet View is on for every chat:** every chat now reads as the conversation, with the work between two replies folded into one line, and the newest turn opens by itself. An opened line's header says what it holds ("Working", "Worked for 2m 5s", "Previous turn") instead of its counts. Settings > Chat > Advanced still turns it off. On the computer and the phone.
- **Summary view shows your messages and the newest reply:** earlier replies and reports sit behind one "N earlier replies · N reports" line, only pages, charts and questions still waiting on you stay in full, and work that comes after a reply in the same turn (a thread's report, a background task) shows under Active work instead of hiding until the turn ends. On the computer and the phone.
- **Detailed view is Quiet View with every line open,** so switching views only opens or shuts lines and nothing jumps.
- **Agent work Reduced and Quiet, and the Tool call cards preview, are retired:** Quiet View replaces them, and anyone who used one of them starts in Quiet View.

### 📄 Pages and forms

- **Export a Ghostex page and get its answers back:** any page downloads as one HTML file that works in any browser, where its Send becomes Export answers (JSON to copy or download). Drop or paste that JSON into a chat, or use Import answers, and it reaches the agent as the page's own answers. On the computer and the phone.
- **Snooze for pages and forms:** a form card and the page window get Snooze, with 1 hour, 6 hours and 24 hours, which puts the form off For later until then. On the computer and the phone.
- **The page window has a ⋯ menu:** Snooze, Export page, Import answers and Open in browser sit under one ⋯ beside Hide and Close, in a light glass that reads over the page.
- **Popups stay open when you switch apps:** Settings, the page window and the chat's form popup no longer close when you go to another app, so you can paste from a clipboard app.
- **A form popup fades out once its answers are sent,** and stays open on them when the send fails; the page window fades out the same way.
- **Reply and Mention for forms and pages in the work list:** a form's or page's row has Reply beside Open, whose words go to the agent tagged with the questions it still asks, and Mention in chat box in its ⋯ menu. A question form's row is marked with a pink checklist. On the computer and the phone.
- **Copy as Markdown from the work list:** a row's ⋯ menu (now also on a right-click of its title) copies a question with its details and answers, or a form with each question, as Markdown.
- **A Ghostex page no longer shrinks for a moment after it opens:** about a second after an answered or new page opened, it was drawn at about two thirds of its size in the window's corner and then grew back.

### 🧾 Session details

- **Session details has Overview and Limits tabs:** Overview holds Environment (with the agent's version), Changes, Context with Compact context under it, Tasks, Connectors, Skills, Memory files, Background tasks and the agent's other settings; Limits holds your plan limits with their reset times, Cost and time, and Cache. On the computer, in the browser and on the phone.
- **The Context card shows its usage when folded:** it opens folded with its usage line and bar under its title, and unfolds for the breakdown; a card with nothing more to show has no fold.
- **The status line under the phone's chat box follows the computer:** it shows the pins you saved for each agent in the Ghostex app on the chat's computer, and Context details says so.

### 🎙️ Voice and dictation

- **The voice agent waits until you say "reply":** with Settings > Voice Agent > Answer when I say "reply" (on by default for Regular calls), the agent answers a spoken turn only once it ends with "reply", "over" or "go ahead", so a pause to think no longer gets an answer. On the computer and the phone.
- **Dictation opens Hex by itself:** on a Mac, dictating while Hex is closed opens it in the background and transcribes once it is ready, instead of failing.
- **A live waveform while you dictate:** the recording pill shows your voice as it records, with ✕ to cancel on the left (the microphone's Stop finishes), and says "Can't hear you" after 3 seconds of near-silence. While dictation can't transcribe yet, the microphone is greyed and says why. On the computer and the phone.
- **Calm dictation cards:** a problem shows in a small Dictate card that says what to do, and your recording is always safe in Past recordings. A refused microphone, no words heard and nothing waiting are cards too, not toasts. On the computer and the phone.
- **Dictated words go where you were typing:** they replace the selection, or go in at the caret, that the chat box or question form box had when you started recording, even if you clicked elsewhere meanwhile. On the computer and the phone.

### 🔐 Accounts and privacy

- **Manage another computer's accounts from here:** Settings > Accounts has a computer picker that shows a connected computer's saved Claude and Codex accounts and usage. Adding or reconnecting one signs in on that computer while the sign-in page opens on yours, and a remote session's Reconnect opens Accounts on its computer. On the computer and the phone.
- **A Claude login waiting to renew stays ready:** it no longer says "The saved login expired. Reconnect this account." while its access token is only due for renewal.
- **Turn usage analytics off with a launch option:** start Ghostex or its server with `--no-analytics`, or set `GHOSTEX_TELEMETRY_DISABLED=1` or `DO_NOT_TRACK=1`, and no usage analytics are sent; setup no longer points to a Settings switch that did not exist, thanks to @lardissone for raising it.
- **Reset all settings asks first:** one click on Reset all settings to defaults in Settings > About no longer puts every setting and the app icon back with no way back, and a key typed while a Settings confirmation is open stays in it (#589), thanks to @lardissone.

### 🤖 Agents

- **Claude, Codex and OpenCode run without Ghostex's hooks:** Ghostex follows them from their own files on every computer and removes only the hooks it had installed. If an agent goes unseen for 90 seconds, Ghostex installs its hook for that session and says so in the chat; Settings > Agents > Use agent hooks brings the hooks back for good. Without hooks, a Claude question with several questions shows them all in the chat card.
- **Agents install the way their makers say:** first-run setup, Settings > Agents and Install buttons use each agent's official installer (its own install script, PowerShell on Windows, or npm, Homebrew or WinGet where that is how it ships) instead of mise, unless mise already manages it. DeepSeek Harness installs with npm, Pi with its own installer, Claude Code on Windows without Git for Windows, and OpenCode's Homebrew choice installs OpenCode 2.
- **Antigravity's Update says it updates itself,** in Settings > Agents and the Updates list, instead of running an installer that does nothing.

### 🧭 Coordinators

- **Read-only threads:** `ghostex coordinator start-thread --read-only` starts a thread that can look but not change anything (Claude in Plan mode, Codex in its read-only sandbox), and it stays read-only across restarts and wakes. ([#554](https://github.com/maddada/Ghostex/issues/554))
- **Coordinators read their playbook once:** the playbook ships in Ghostex, and `ghostex coordinator guide --changes` shows a coordinator only what changed since it last read it (#580), thanks to @lardissone.
- **Playbook overrides have room to grow:** an override can be up to 100,000 characters (was 20,000), and past 20,000 every save says how long it is. ([#584](https://github.com/maddada/Ghostex/issues/584))
- **The work list reads evenly and moves smoothly:** every text in it is one size, an opened row eases open and shut, scrolls just enough to show its answers when the list is full, and shows its threads as their agents' logos beside the answers.
- **Coordinators mark their replies again by default:** Marked handovers is now one setting with three choices, Off, Coordinators only (the default) and Every session, so coordinators answer in marked sections without you changing anything; threads always mark their reports. Anyone who had it on for every session keeps Every session.

### 💬 Chat

- **Long messages always arrive:** a message over 256 KB (a pasted crash report, for example) now reaches the agent in pieces instead of failing with "The agent's terminal didn't take your message".
- **A held message no longer holds up the queue:** a message Ghostex held for a moment goes out as soon as a working agent's input box is ready, instead of waiting for its whole turn. ([#591](https://github.com/maddada/Ghostex/issues/591))
- **Leaving a session keeps its draft:** a draft another client wrote (for example with `ghostex set-session-chat-draft`) is no longer wiped when you leave the session. ([#587](https://github.com/maddada/Ghostex/issues/587))
- **Drop a session on the chat box to link it:** dragging a session row from the sidebar onto a chat box types its link at the caret, as Copy ID copies it, instead of splitting the pane.
- **A tidier More actions menu:** the chat box's More actions lists the everyday actions first, then Agent (Rename, Sleep, Fork Session, Switch Account and more) and More. On the computer and the phone.
- **A pasted picture whose path has spaces shows as a picture,** on the computer and the phone.
- **Legacy models open under their row:** in the model picker, opening Legacy models lists them below it with no gap. On the computer and the phone.
- **A message that could not be sent says so calmly:** a failed or waiting message gets a small card right under it with its icon, "Not sent" (or "Waiting to send", "Still not sent"), the reason in one sentence, and Retry and Terminal view as buttons, with Fix it, Start fresh, Edit and Remove in its ⋯ menu. Every notice card in the chat is calmer too, with only its icon in colour. On the computer and the phone.

### 📱 On the phone

- **The phone uses far less data:** long tool outputs come cut to what a card shows (the full text loads when you open it), the link to your computer is compressed, the sessions list is pushed as it changes instead of polled every 5 seconds, a chat picks up where it left off after a reconnect, and a hidden terminal tab sends nothing.
- **Tabs switch instantly and can be dragged:** your last 4 chats stay ready, a held tab drags to a new place (the strip scrolls near its end), and on a tablet or an unfolded phone you can drop a tab on the right half to show two sessions side by side.
- **See how each computer connects:** Settings > Connection lists every computer with its status and route (Tailscale, or Easy Connect through Private Relay, Global Relay, Direct or Same network), the Sessions screen stays quiet while everything works, and a computer added over Tailscale also pairs for Easy Connect and switches between the two by itself.
- **Search Settings:** a search box at the top of Settings finds a setting on any page.
- **Send logs to the developer:** Logs has Send to developer, with a review step that says what the report holds.
- **The terminal view has a bottom bar** with the mode button and the chat box's other controls, on iPhone and Android.
- **Spaces are icon tiles like the desktop's,** led by the Active projects star, and the work list shares one bar with the working status above the chat box.
- **Show session names is on by default,** so alerts, the Live Activity and the widgets lead with the session's name.
- **Android: the keyboard comes back** when you tap the chat box after closing it with the back gesture, and the chat box sits right above the keyboard instead of over an empty band.
- **The questions sheet scrolls,** so every question and its buttons are reachable.

### 🪟 Windows

- **Claude starts on PCs that only have Windows PowerShell 5.1.** ([#582](https://github.com/maddada/Ghostex/issues/582))
- **Web pages and the feedback form keep working after an update** when Windows will not let go of an old runtime folder. ([#581](https://github.com/maddada/Ghostex/issues/581))
- **Emoji and characters like Hangul reach Windows apps whole,** long input is no longer cut, and repeated characters stay, thanks to @yossifyahya17-bit.
- **A queued message stuck on an unreadable input box gets a repaint** and goes out, instead of waiting for the agent to reload.
- **Autopilot recognises PowerShell and cmd deletes** (Remove-Item, del, erase, rd) and Windows paths when it checks for deletes outside the project, and an agent's refusal while its approval card is open logs as Waiting for you, not failed. ([#590](https://github.com/maddada/Ghostex/issues/590))

### ⚡ Faster and lighter

- **Less GPU and memory use:** hidden menus, tooltips and popups no longer hold up to 64 MB of GPU memory each, the app gives back graphics memory after a heavy frame, and a chat hidden for five minutes keeps 1 MB of pictures instead of 8 MB.
- **Big coordinators stay light:** a coordinator with over a thousand threads no longer rebuilds its work list and panel every 2 seconds, and Ghostex's server reads running sessions once instead of in every check.

### 🩹 Fixes and polish

- **Closing a page no longer crashes the Mac app** after the window it was last shown in went away.
- **A file link in the chat of a session on another computer always opens:** it opens in Files in the window you clicked it in, or a toast says why it can't, instead of showing "Opening file in Files view" and then nothing.
- **A session's computer icon sits in one column** down the sidebar, with its status and time lined up at the right.
- **Copy ID is its own row** in a session's context menu, above Tag As, and a session from another computer names that computer in Copy ID, Copy Link and a drop on a chat box. On the computer and the phone.
- **A session reference that names the wrong computer says where the session is** instead of saying the chat was closed.
- **Notifications are simpler:** the panel has one ⋯ menu with Mark all read and Clear all (for every row), each notification shows its computer's icon, Next unread is gone (its hotkey stays), and a phone added for Easy Connect without a click can be removed from its row. On the computer and the phone.
- **Ask Ghostex AI, Join Discord and Send Bug / Feedback are in the main menu,** below Keep Awake, instead of a Help submenu.

## 11.5.0 - 2026-11-12

**Ghostex 11.5.0 is out.** Active projects from every Space and computer in one list, an icon for each computer, the whole sidebar arranged the same on all your computers, the Beads view, Fork from here, a crown for coordinators, queued messages that can no longer answer an approval, a phone app that matches the desktop's chat, and a lighter, faster app.

### 🧭 Sidebar

- **Active projects:** a star now leads the Spaces row. Click it to see, in one list, the projects you are working on from every Space and every connected computer (any project with a session working or waiting on you, or used in the last 8 hours), each with all its sessions, in your Spaces' order. Click a session to open it without switching Spaces; in the Unified sidebar the star shows only those projects' sessions. It is on by default: right-click the star to remove it, and turn it back on in Settings > Sidebar & Sessions > Spaces.
- **An icon for each computer:** pick one for each of your computers (a laptop, a desktop, a server, a cloud, a house, a rocket and more) in Settings > Remote, under This computer for this one and in a saved computer's settings for the others. The icon is kept on that computer, so your phone and your other computers show the same one. While more than one computer is in the sidebar, every session shows its computer's icon in place of a short name like "WN", and the computers row beside the Spaces uses the same icons. Until you pick one, a laptop shows a laptop and other computers a desktop.
- **Coordinators wear a crown:** a coordinator's row in both sidebars, its chat pills, its message cards, the `+` list, work chips, the coordinator tips, the Welcome page and the phone show a new outline crown instead of the captain's hat. A project's main coordinator wears it in gold instead of the "Main" tag. Chief of Staff and department leads keep their filled crown.
- **The Unified sidebar shows a coordinator's threads as the Project sidebar does:** its threads hang under it in the same rows and tree lines, and its crown turns into the fold arrow when you point at it, on the computer and the phone, thanks to @sebastianarena.

### 🔄 Sync

- **Sync sidebar organization:** Settings > Sync's Spaces switch is now Sidebar organization, and it keeps the whole sidebar arranged the same on your computers and your phone: the order of your Spaces and the projects in each, project groups, Project or Unified sidebar, Separate by machine, the other settings that arrange the sidebar, and your Session Tags with their order. A change on one computer shows on the others within a minute without a restart, the newest change wins, and a project one computer doesn't have keeps its place until you add it there. Width, animations and card details stay per computer. Computers that had Spaces sync on keep it on.
- **The view you pick for a chat follows you:** Quiet View or Full view, and the level of detail, picked for a chat on one device show on your other computers and your phone within seconds, and a chat opens in the view you picked last anywhere.

### 🧩 Beads

- **The Kanban view is now the Beads view:** it opens in the same place with the same hotkey, and a Tree | Board switch sits in its header. Tree shows every bead under its epic with the epic's progress, beads waiting on you pinned on top, filters for Ready, In progress, Blocked and Deferred, and a details pane to close, defer, reprioritize, comment and go to the agent on it. Board is the board you know, and its Columns dialog can now hide Backlog, Test and Review for every computer and agent on the project. The header shows when the beads last synced, with Pull and Push one click away; Push works with Beads 1.2 too, and in a narrow side panel the header's buttons move to a second line instead of past the edge (#573, #577), thanks to @sebastianarena.

### 💬 Chat

- **Fork from a message:** the ⋯ menu under one of your messages, or under the agent's last reply of a turn, now has Fork from here. It starts a new Claude Code session beside the old one whose conversation ends at that message, named "Fork: <old name>", so you can try another direction from an earlier point while the original keeps going. On the phone it is in the message's long-press menu. Other agents keep Fork Session, which copies the whole conversation. ([#362](https://github.com/maddada/Ghostex/issues/362))
- **A queued message can no longer answer an approval:** when an agent asked for approval (or showed another prompt) at the very moment a message from the chat, its queue, an automation or Generate Name was going out, the message's Return could land in that prompt and approve it without anyone seeing it. Ghostex now reads the agent's screen right before typing the message and right before pressing Return, and does neither while a prompt shows; the message waits, is cleared from the agent's input box, and goes out once the prompt is answered. This covers Claude, OpenClaude, Codex, Grok, Empryo, Pi, Cursor, Copilot, Antigravity, Hermes, OMP and ZCode, the agents whose prompts Ghostex can see on screen. ([#555](https://github.com/maddada/Ghostex/issues/555))
- **Every fold in the chat opens and shuts smoothly:** an opened Quiet View line, the answers it holds, a thought and Agent work Quiet's steps now ease open and shut over 200ms like the tool call cards, and each fold's arrow turns as it opens instead of jumping. The rest of the chat stays still while one moves, and nothing moves when your system asks for reduced motion. On the computer and the phone.
- **Quiet View reads cleaner:** a line that is still working shows only its spinner, a finished line ("1 item updated", "Worked for 19s …") only its own icon, and a message to another agent counts once, as a message sent, not also as a tool call. In an opened line, tool calls sit in a card like the "Message to" card, whose whole header lights up under the pointer, and a click or tap anywhere on the thin line down an opened line folds it. On the computer and the phone.
- **Opened work rows are easier to read and use:** in the work list docked above the chat box and in the Work panel, an opened row uses the whole card's width, leaves the same space between title, description and answers as a question card, and shows one small pill per work item (a dot for its state and its short id, such as #579 or W12; hover or long press for its name, click to open it) in place of the line naming it. Only a click on its title line shuts it, so you can select and copy its text, and a command in a description gets Copy and Paste in terminal buttons. On the computer and the phone.
- **The work list leaves room for the conversation:** on the computer it never takes more than 40% of the window's height; on the phone it never takes more than 45% of the space above the chat box, folds to its one-line bar while you type so the chat box stays in view, and sits between the conversation and the "Working" line.
- **A hidden Ghostex page waits above the chat box:** a page you put aside now shows as a pill in the row above the chat box, with its title and how many of its questions you answered ("3/16"), instead of a tab squeezed into the chat's header; click it to bring the page back. The phone's page sheet has Hide beside Close and shows the same pill.
- **A question that reuses an old tag reaches you and the agent again:** when a coordinator asked a new question under a tag you had already answered, the question showed as answered and your click sent nothing. A tag reused for a different question now shows as a new, open question on the computer and the phone, and your answer reaches the agent; `ghostex coordinator next-tag` prints the next free tag, and `ghostex visual check` warns about a reused one. ([#579](https://github.com/maddada/Ghostex/issues/579))
- **Claude's models are listed Fable, Opus, Sonnet, Haiku:** the model picker on the computer and the phone and the New Coordinator form list Claude's models by family, newest version first. A starred older model (Fable 5.1, for example) stays in Legacy models with its star lit instead of jumping to the top, a model moves into Legacy models on its own when a newer version comes out, and the Legacy models row always sits at the bottom of the list. The default model is still Opus 5.5.
- **Rewind reaches messages above a compaction:** Rewind to here now works on messages from before a compaction Claude Code made while it ran, and says so when a message was compacted before Claude last started, instead of closing silently.
- **Submenus in the chat's menus open on a click:** Snooze in a work row's ⋯ menu and every other submenu in the chat no longer opens on hover; a click opens it and keeps the menu open, and picking an item closes both.
- **The /mcp menu's buttons stay where they are:** stepping through the servers with Previous and Next no longer moves them, on the computer and the phone. ([#576](https://github.com/maddada/Ghostex/issues/576))

### 📱 On the phone

- **The phone's sessions list is organized like your computer's sidebar:** it follows Sidebar organization sync, so Project or Unified, Separate by machine, Merge copies, Spaces, Active projects, Group working sessions, parking, Pinned order, the Moving section, Group by project and its project order, and your Session Tags list change on the phone when you change them on a computer, and its Settings > Sidebar & Sessions (or Sort & Filter in its ⋯ menu) changes them on your computers within seconds. With Separate by machine off, the phone's Project list is one list of every connected computer, a project on several computers is one entry with all their sessions, and the computer tabs show only while Separate by machine is on. Each project has the Working and Snoozed sections, the Tag As menu offers the tags you left on, Sort & Filter can show only sessions with a tag, and a long press on a Unified project group moves it up or down. A computer without Sidebar organization sync keeps what the phone had before.
- **The phone's chat matches the desktop's:** a coordinator's chat opens in Quiet View, the work list above the chat box has the desktop's header, rows and Work sheet, #123 links to the project's GitHub issue or pull request, a hex colour gets its small swatch, and right-to-left text (Arabic, Hebrew) is right-aligned.
- **Session details on the phone:** a ring at the end of the pills above the chat box opens the Session details sheet, with the desktop's Environment, Context, Tasks, Connectors, Skills, Memory files, Changes and Background tasks cards.
- **Swipe between chats:** a quick sideways swipe on the conversation goes to the previous or next tab, and the chat's top bar now shows only the tabs, its ⋯ menu merged into the chat box's More actions.
- **More from the chat box:** it says "Hold ↑ for options", and holding Send opens a menu that starts with Skills and commands, Mention a file and Add an agent.
- **Notifications like the desktop's:** the Notifications screen lists the computer's notifications in Unread and Read, with Open Session, Mark as Read and Clear on each card, and Mark all read and Clear all at the top.
- **The phone's sessions list follows your computers:** Active projects is a star chip first in the Space row (long press it to remove it, and the Unified list's filter offers it too), the computer tabs and sessions show each computer's icon, Sidebar organization sync arranges the list as on your computers, and each project has the desktop's Working and Snoozed sections. A computer running an older Ghostex keeps the cloud icon.
- **Settings > Updates says what runs and what waits:** the app's version and where it came from, the update it runs now, and a newer one downloading or ready to restart into.
- **A connection problem is one line above the search row** ("Can't reach MacBook · list from 2 min ago") instead of floating over the top rows.
- **Android on Chromebooks and x86 emulators:** the Google Play app now carries x86_64 as well, so it runs natively there instead of crashing in the ARM translator.

### ⚡ Faster and lighter

- **The Mac app uses far less memory:** a long chat session no longer grows the app to 1 to 2 GB; the app now holds close to what its chats really need.
- **Busy chats cost less:** an update draws the chat once instead of twice, a chat you are not looking at rebuilds at most once a second, the working spinners no longer redraw the whole chat, and a burst of updates can no longer pile up in the app or drop the connection for a full reload.
- **Ghostex's server does less work with many sessions:** looking a session up, listing projects and sessions, the coordinator checks and the account usage meters read far less each time, and a phone with a chat open re-reads its computer's summary once a minute instead of several times a second.

### 🤖 Agents without hooks

- **Claude without Ghostex's hooks is followed more closely:** a session with background shells still running stays working after a Stop, a queued prompt is caught, and `claude attach` panes are followed on Windows too.
- **OpenCode without Ghostex's plugin gets its cards:** its question and approval cards show, Ghostex follows it to another conversation, and its prompt clears after a draft hand-off.
- **Codex without its hook follows the right conversation,** including the new one after `/new`, and shows when it waits on an approval (Codex 0.163 and later).

### 🩹 Fixes and polish

- **Settings no longer repeats a page's name as its first heading,** and some groups have clearer names: UI Scale (was Interface scale), Session Tags (was Sidebar Tags), Behavior and Scrolling on Terminal, Past recordings on Dictation, Log on Security, Configuration on Accounts and Your agentbox boxes on Cloud Boxes. Searching for an old name still finds its settings.
- **New bot in the Bots list:** a New bot row at the end of the Bots list makes a Hermes bot, on this computer or the connected one the list shows, from a copy of the bot you have open (not its Discord or Telegram tokens) or from blank.
- **Windows: Connect a Device and every other dialog open fully on the screen,** on a small or scaled screen or near a screen edge, and the close button stays its normal size.
- **A Ghostex page opens at its full size,** without flashing shrunk into the top-left corner first.
- **A local chat's Ghostex page opens in its own window again** when a remote project is on screen, instead of in the remote project's Browser.
- **The "N of M answered" counter on a page stays on the screen** on a phone, with room for it below the Send bar.
- **The questions list no longer shows a question as waiting** beside a pill that says 0 unanswered.
- **Tab works from a fresh page in the browser version:** pressing Tab when nothing has the keyboard now moves into the page, as in the desktop app.
- **An idle thread is reported once a round, also across a restart:** a restart of Ghostex's server no longer sends a coordinator the current round's idle report, and the thread's nudge, a second time. ([#554](https://github.com/maddada/Ghostex/issues/554))
- **Phone: the chat loads after an update's restart** instead of staying blank until the app is restarted again, and on Android a tap on a row of the More pills sheet does what the pill does.

## 11.4.0 - 2026-11-11

**Ghostex 11.4.0 is out.** A shorter first-run setup, one main menu and a tidier sidebar, Settings grouped by what its pages do, a coordinator's work items in one collapsible list with Quiet View, a time and a ⋯ menu under every message, messages that always go out once, Connect a Device in one window, sturdier connections, and new phone apps.

### ✨ First run

- **A shorter first-run setup that ends in the app:** setup no longer asks for a project folder and has no "You're set" summary; Open Ghostex goes straight to the app, and Add Project opens when there is no project yet. Welcome shows **Coordinators** with a new picture, the Workspace panel offers Fast Computer & Browser use (off until you turn it on), a Unified sidebar switch, and Spaces on for a new install (Kanban and Automate stay in the view picker and Settings > Extensions), and the Mobile panel explains how your phone and other computers connect through Connect a Device.
- **Setup checks that your agent is signed in, and connects it:** the Agents panel says whether the agent you chose is installed and signed in (a Claude or Codex account saved in Settings > Accounts counts), Sign in opens the agent's own sign-in, and going on always connects Ghostex to your installed agents, so your first message no longer stops on a sign-in card.
- **No more "Do you trust this folder?" in your own projects:** with Trust project folders automatically on (the default), Ghostex answers that question for every session in a project you added, a folder inside it or its worktrees. Your home folder and the folders above it are never trusted this way, and the agent still asks before commands and edits as you set it.
- **The first launch says Ghostex is starting:** the empty sidebar reads "Starting Ghostex…", on a Mac Ghostex checks for its own updates automatically from the first launch (no "Check for updates automatically?" question), and when you ask setup to pair your phone, Connect a Device opens after your first agent reply.
- **Add Project starts with Local folder,** and on a Mac, browsing into Documents, Desktop or Downloads first explains that macOS will ask to let "Ghostex Server" (Ghostex's own service) read the folder.
- **The Mac download shows where to drag Ghostex:** the disk image window has a background with an arrow from Ghostex to the Applications folder and "Drag Ghostex to Applications".

### 🧭 One main menu and a tidier sidebar

- **One main menu, shorter and in order:** the menu behind the three lines at the top of the sidebar now also holds what the three dots above the chat held, and those dots are gone. It lists Sort & Filter and Collapse All; Commands, Agents Hub, All Automations, Connect a Device and Keep Awake; then the Tools (Search by Prompt, Import Sessions, Extensions, Dev servers, Resources), Help (Ask Ghostex, Join Discord, Send Bug / Feedback) and Ghostex (New Window, Check for Updates, Restart and the Quits) submenus; and Settings last. Sessions left the menu, since the Search button opens the same window.
- **The usage meters are the last thing in the sidebar:** the row of buttons under them is gone (Commands and Settings are rows of the main menu and keep their hotkeys). To hide them, point at them and click the small button that shows above them (or right-click one and choose Hide account usage); while they are hidden, move the pointer to the bottom of the sidebar and the usage icon shows at the bottom right: point at it to peek, click it to pin them.
- **A wide New session button under the sidebar's top row:** it leads with a plus, a click starts your last agent, the chevron at its right end opens the list of agents to start, and its shortcut shows while you point at it. Add project moved into the top row, right of Search, and folds into the menu only when the sidebar is very narrow.
- **Computers are icon tiles beside the Spaces:** with Separate by machine on, the row under New session starts with one tile per computer (this computer's monitor, then each remote computer's Windows, Apple or Ubuntu mark), with its status dots and a tooltip that says its name and state; when the row is too narrow they fold into one button.
- **Dim inactive projects (Settings > Sidebar & Sessions):** fades the header of a project with nothing running, working or waiting on you.
- **A Focus Sidebar hotkey** (Cmd+Shift+J, Ctrl+Shift+J on Windows and Linux) moves the keyboard to the sidebar's session list, showing the sidebar if it is hidden: arrows move, Enter opens.
- **Tab and Shift+Tab walk every control of the sidebar,** in both sidebars, and arrows move between session rows (#564), thanks to @sebastianarena.
- **The chat icon at the top of the sidebar is gone:** it folded the Agents Panel and looked like a chat button; Expand side panel (Cmd+Ctrl+E) does the same and is still there.
- **Sessions drag into and out of a sidebar folder from any of its rows or headings,** a pinned session keeps its pin when it moves, and dropping a folder session on its project's Sessions heading takes it out of the folder.

### ⚙️ Settings

- **Settings' sidebar is grouped by what its pages do:** Updates and Interface on top, then Working (Chat, Sidebar & Sessions, Terminal, Files & Links, Projects), Keyboard & voice (Hotkeys, Dictation, Voice Agent), Agents & accounts (Agents, Accounts, Autopilot, Secrets, Integrations), Connections (Remote, Sync, Collab) and System (Notifications, Power & Sleep, Security, About), with Extensions at the bottom. Five settings moved to the page they belong on, keeping their values, and Settings search finds each in its new place.
- **Spaces is a normal setting** in its own section of Settings > Sidebar & Sessions, no longer an extension.
- **Settings > Extensions has an On tab** that lists everything you turned on, from every tab, under the tab it belongs to; something you turn off there stays listed until you leave the tab, so one click puts it back. Every extension is a card of its own row, all the same height, and a card that is off is greyed out.
- **On and off switches read at a glance:** an on switch is a solid light track with its knob at the right in dark themes (grey with a white knob in light ones), the same in every Settings page, dialog, Automate and the chat's account menu.
- **Settings > Projects reads in two parts:** the values every project shares sit in a Global settings fold at the top, and a Project dropdown picks the project the rest of the page is about, with its settings, Issues Workflow (its Linear API key) and Cloud box in their own sections. Every setting keeps its value (#567), thanks to @lardissone.
- **On macOS, the X that closes a dialog, a popup or a toast sits at its top left,** like the window's own buttons; Close buttons on the right (Settings > Interface > Advanced) puts them back.
- **Dialogs inside Settings are drawn on one solid surface,** so the page no longer reads through them, and the Share and Jobs popovers use the header menus' own surface.

### 🧭 Coordinators and work items

- **What needs you is one list above the chat box, with a header that folds it:** the header shows what needs you, what is blocked and what is in progress as marks and counts, with a button that opens the Work panel; a click folds the list to one bar, and it opens by itself when something new needs you. What the agent is doing sits on that bar too, and "Worked for" stays a minute after the turn, then goes back to the turn's own fold. On the computer.
- **A row of that list opens as its own card:** the whole description (as Markdown, with its links), the answers on one line (folding into a Choose an answer dropdown when they don't fit) and Reply last, and a ⋯ menu for Mention, Show in chat, Dismiss and Snooze that takes the row's time on hover. "N more need you" opens the rest in place. A task with no question has a Done answer, and an ask has a short title with its details under it.
- **A Reply you start is kept:** words typed in a Reply and not sent stay with that row (its Reply says Draft) when you click away, press Escape or quit Ghostex, and a Reply sends however long it is.
- **Snooze opens a small menu** (1 hour, 6 hours, 24 hours), and a card's repeated actions are icon buttons with the same filled answer buttons everywhere.
- **A card under a coordinator's reply for each work item it changed:** "Work item updated" (or added, finished, needs you, asked you), its title, the line that changed and its state; a click opens the item in the Work panel. On the computer.
- **"In progress" means someone is on it:** finished or idle work leaves In progress for a folded **Not being worked on** group until the coordinator settles it, so the counts match what is moving, and the Work panel's header no longer repeats them.
- **Coordinators follow Marked handovers again:** with Marked handovers in every session on, a coordinator answers in marked sections with bullets; off, with a few sentences of news.
- **A shorter coordinator playbook:** half as long, each rule said once; threads check their own work and say what they could not check, and coordinators pass those caveats on to you.
- **The coordinator skill is now `/ghostex-coordinator`:** Ghostex moves installs of `ghostex-orchestrator` to it on its first start, and coordinators you have keep working.
- **A coordinator keeps its role after `/clear`** (#570): after a `/clear`, a compaction or a fresh start, Ghostex hands a Claude or Codex coordinator its role again before its next message, so it goes on starting threads instead of doing the work itself.
- **A message you send to a finished thread in its chat reopens it,** and reports that keep failing stop after 10 minutes with one notice instead of retrying forever (#562), thanks to @sebastianarena.
- **Reports reach their coordinator more reliably** (#554): one report that fails no longer holds back the ones after it, a restart no longer resets a thread's stall clock, a turn is not reported twice, and a session made coordinator manages its threads on another computer like one started as a coordinator.
- **New Coordinator's notices read right when another computer answers late or has an older model list,** thanks to @sebastianarena.

### 💬 Chat

- **A message you send goes out once, shows at once, and is never handed back:** it is the chat's last message the moment you press Enter, drawn as it will stay. If Ghostex's service is restarting it waits there, says so, and goes by itself; a message that cannot be sent at all (the session is gone, the text was refused, it is too long) stays in the chat with the reason and Retry, Edit and Remove, and its words go back to the chat box only if you choose Edit. Answers in a coordinator's list and Work panel wait out a restart the same way. On the computer and the web, and on the phone with this release's update.
- **Every message of yours and every final reply shows its time, with a ⋯ for its actions:** point at the message and the ⋯ appears beside the time, with Copy message, Reply by Annotating, Save to Markdown and Read aloud under a reply, and Copy message, Save prompt and Rewind to here (plus Edit and Back to composer while it waits) under yours. On the computer and the web; the phone's long-press menu says Save to Markdown too.
- **Quiet View makes a chat read as the conversation:** your messages, replies, pages, forms, questions and approvals stay in view, and everything between them (reports, messages to threads, tool calls, item updates) folds into one counted line you can open. Coordinator chats open in it; More actions > View turns it on or off for any chat, and Settings > Chat > Advanced sets the defaults. On the computer and the web.
- **Tips on new chats, in place of Tips & Tricks:** a new chat shows a small card of tips under "What should we build with …?", one at a time with Previous, Next and Got it; Settings > Chat > Tips on new chats turns it off, and Show tips again brings back the ones you marked. The Tips & Tricks panel is gone.
- **Compact context compacts again** (#572): Compact context in the context window panel sends `/compact` to the agent, the same as typing it, and says why in the chat box when it can't run, thanks to @KhalidSaifullahFuad for the report.
- **Find starts at the newest match,** nearest the bottom of the chat, and goes up to older ones (loading older messages when needed).
- **A message queued behind an agent that was killed goes out:** once the agent is confirmed gone, its turn, approval or question card no longer holds the queue, and sending starts it again (#555); an agent killed without a Stop hook no longer shows as working, thanks to @sebastianarena.
- **A message that reaches the agent mid-turn no longer cuts the turn,** so its "Worked for" row holds all of the turn's work.
- **A prompt hook that blocks a message says so** in the chat instead of nothing happening (#543).
- **A running tool call shows its time so far,** and its card's total counts up with it.
- **Every waiting question is drawn in the questions pink** (its badge, card, Q-tag chips and highlight), on the computer and the phone.
- **The new chat's base branch list has a search,** with the picked branch first and the default branch next.
- **Panels above the chat box keep their bottom edge:** the Links list, Switch Account and the context ring panel stay against their pill when their content grows or shrinks, instead of drifting up.
- **Copy image works on Windows:** a copied picture pastes into Paint and other Windows apps, every picture is copied as PNG on every computer, and a copy that did not reach the clipboard says so.
- **Long coordinator chats answer quickly again:** an event no longer rebuilds the whole Work panel, sessions that share a title no longer make every open chat rebuild its transcript when the sidebar reorders, and what you do in a chat goes ahead of the updates waiting for it.
- **Codex no longer says "Message not sent" for a message it took while starting,** and Retry on a failed message first checks whether the agent already has it, so nothing is typed twice.
- **A false "Usage limit reached" card no longer shows** when a session's tool output or a message only quotes Claude Code's limit dialog, and it no longer holds that session's queued messages.

### 📄 Ghostex pages

- **A page hides instead of closing:** a click outside it, its Hide button, a link that opens in the app's browser or another page puts it aside, still running, behind a tab you click to bring it back.
- **A page with nothing to answer waits until you mark it seen:** it ends with a "Reply about this page" box and Mark as seen, sits in the list above the chat box as "Page, not seen yet" until you press it, and tells the agent you saw it, with your reply.
- **A page with questions counts your answers** in a small pill at its bottom right ("3 of 10 answered"), green once all are answered. On the computer and the phone.
- **A picture pasted into a page's note shows as an Image #1 pill** where you pasted it, as in the chat box, instead of Markdown text.
- **A link clicked in a page opens where chat links open,** so Open links in embedded browser sends it to the app's Browser.
- **Page answers send from an iPhone** (#566), thanks to @suatkocar.

### 🔗 Connect a Device and your computers

- **Connect a Device is one window:** the sidebar menu's Connect a phone is now Connect a Device, and its window lists three ways at its left (Phone, Computer and Tailscale). The code is small until you click it to scan, Copy the code sits under it, Tailscale shows its checklist with a button to Settings, and Remote at the bottom left opens Settings > Remote.
- **Easy Connect installs its helper when it is missing** (#559): Connect a Device and Settings > Remote say the helper isn't installed yet, with Install, each step of the install and Try again, the code appears in the same window when it is done, and Settings > Updates lists the helper with Update.
- **Pairing a phone again no longer leaves a second, dead entry for the same computer:** the phone recognises the computer and merges the older entry, and an Easy Connect key belongs to one device only, so a pairing can never take over another device's key (a refusal names the device that holds it).
- **An Easy Connect computer that went silent is reachable again in about 20 seconds** (#526): when the path to its relay stops carrying without closing, the computer notices and starts the helper again.
- **Connections come back faster and drop less:** a computer that was away is looked for every 15 seconds for its first ten minutes, a wake gets a second check before a connection is dropped, a phone registering its own key no longer stalls for six seconds, and a keychain prompt can no longer hold a computer on "Connecting".
- **A dropping connection no longer shows "gxserver returned invalid JSON.":** an answer the link cut off is asked again on a fresh connection, and when it still can't arrive it says so in plain words, without sending a change twice.
- **On Windows, Easy Connect's helpers stop when Ghostex does,** as they already did on macOS and Linux.
- **File links in a chat of a session on another computer open in Files,** text and pictures, inside or outside the project, on Mac, Linux and Windows computers; a link to a network share doesn't open, and a link that can't open says why.

### 📱 On the phone

- **New phone apps:** the iPhone app (on the [App Store](https://apps.apple.com/app/id6771707394) once Apple's review passes) and this release's Android app bring everything below that needs a new app; phones on the older apps keep working with this release.
- **The Live Activity says when it was last updated:** past its time it shows "Updated 8:14 PM" in grey instead of a warning. New and optional: Settings > Live Activity > **Keep it updated while locked** (off by default) lets one of your computers keep it up to date through Ghostex's push service while the phone is locked; iOS can still delay those updates. With the new iPhone app and Ghostex 11.4.0 on the computer.
- **Show session names (Settings > Live Activity):** the Live Activity, the widgets and pushes can lead each row with the session's name instead of the agent's, off by default (#544, #545), thanks to @suatkocar.
- **iPhone push notifications arrive:** the iPhone gets its push token again, a registration a computer missed is tried again by itself, and a push never shows a custom agent's internal id.
- **Quiet notifications, your choice for each kind (iPhone):** Settings > Notifications has Sound, Silent or Off for Needs you, Finished and Errors (Sound by default) and Thread reports (Off by default), and your computer sends only what you chose.
- **The phone asks about notifications after you pair your first computer,** with one line saying why, instead of at its first launch.
- **Type to the voice agent on the phone** from a text box under the call's controls, and hold a caption to select or copy it.
- **A restored Android phone pairs again without being refused:** its Easy Connect keys stay out of Android backup. With the new Android app.

### 🎙️ Voice and Dictate

- **Dictate types into the question form box you are writing in,** from the hotkey or the microphone button, on the computer and the phone, thanks to @suatkocar.
- **Type to the voice agent on the computer:** a text box under the voice panel's captions sends your words as your turn (Enter sends, Shift+Enter starts a new line), and the captions can be selected and copied.
- **Mute the agent's voice for a call:** the voice panel's speaker button keeps the captions coming without the voice, next to the microphone's own mute.
- **Changing the call mode switches a running call at once,** both ways, on the computer and the phone.
- **The voice agent finds what you name loosely,** as a project or as a session or coordinator title, and speech that starts while a reply is still being made cancels it.
- **Dictation says what really went wrong:** a refused xAI key says the key was refused, and a recording cut off on the way says it didn't arrive whole (and the phone sends it again).

### 🧰 Command line

- **`ghostex projects` lists your projects with their ids** (`--json`, `--all` for parked ones, `--computer` for a connected computer).
- **`ghostex create-agent --account` starts a Claude or Codex session on a saved account,** thanks to @sebastianarena.

### 🩹 Fixes and polish

- **Terminal pictures stay after Ghostex reconnects to a session** and when the pane is resized (Kitty graphics, #536), for sessions started after the update.
- **Ghostex ends a leftover session terminal only when it can prove it started it,** thanks to @sebastianarena.
- **Beads keeps your repository's own Git hooks:** a worktree no longer takes over the hooks setting, the board shows every issue, `~/.beads` no longer counts as a Beads workspace, and a worktree that needs attention for its Beads hooks says so (#569), thanks to @sebastianarena.
- **One session's title sync failure no longer holds back every other session's** (#556).
- **Arch: the AUR ghostex-bin package now updates within minutes of each release,** pushed by the release itself.
- **The Grok icon is the Grok mark,** not the xAI logo, everywhere it shows.
- **The new session picker fits the window it opens over,** and its project list scrolls inside it.
- **The Context card counts again** when the session's Claude came from a version mise has since removed.
- **Usage popups name their provider:** a Gemini, Cursor or Copilot meter opens that provider's own popup (its logo, limits, plan and a cell for the account in Settings), and account cards read 5 hours and 7 days.
- **Opening a usage popup no longer fades the main window,** and a Ghostex page window's round buttons sit evenly in its corner.
- **The floating sidebar sits 5px in from the window's left border,** and the header's extension, Claude, Grok Bot and Prompt Editor buttons fill rounded on hover like their neighbours.
- **The model picker's Legacy models row works with the arrow keys,** and keeps its full count when a legacy model is starred.
- **A delayed send that is already set can be switched to Specific time on the phone.**

## 11.3.0 - 2026-11-10

**Ghostex 11.3.0 is out.** Ghostex asks for approval only when someone new wants in, pairing a phone takes one window, connections between your computers and phones stay up, coordinators keep work items with what needs you right above the chat box, each project gets a main coordinator, terminals draw pictures, Windows builds are signed, and a new iPhone app is on its way.

### 🔐 Approvals only at the door

- **Ghostex asks only at the door, with one click:** a plain Approve card shows when a new phone or computer asks to pair (compare the three words), when a Collab guest sends a message in Ask me mode, and when an agent turns on Easy Connect, lets a device into it or shares a chat. Approve no longer asks for Touch ID, Windows Hello or a password unless you turn that on.
- **Everything else just works, for you and your agents:** connecting your computers, every setting (including the ones agents were refused), GBots, Autopilot, Cloud Boxes, teams, extensions, secret providers and starting an agent with full access no longer ask or say "only you can do this". Agents still can't approve a card, answer a secret request or read your secrets.
- **New switch: require Touch ID or your password to approve** (Settings > Security; Windows Hello on Windows), off by default; on the phone it's "Require Face ID to approve" on the computer's page under Machines. It applies to every device that approves for that computer.
- **Settings > Security shows what still asks, and holds the security log's switch:** a short list says exactly what asks for an Approve, the Touch ID switch explains itself in its card, and "Show the security log" (moved here from Settings > Extensions > Experimental, same setting) sits beside Open log.
- **Approve any connected computer's cards from the one you're at:** a card from a computer you added under Settings > Remote can be approved right there; the "act as the owner" step on the other computer is gone, agents reach your connected computers as soon as you connect them, and a Mac restored from another Mac's backup no longer hides that Mac's cards.
- **An approval card survives a restart and never dead-ends:** a request still waiting when Ghostex or a computer's gxserver restarts comes back with the same words and time left, so Approve still works. The same phone or agent asking again gets that request back, a different request replaces the waiting one, and a request that ran out of time says so ("This request expired. Ask again from the phone.").
- **The security log says how each approval request ended:** approved (in the Ghostex app, on a paired phone or with the CLI), expired, replaced by a newer request, or withdrawn because the session that asked was closed. gxserver's own log follows each request by its id, and neither log holds a secret or a key.
- **Older apps keep working:** phones and computers on older Ghostex versions keep connecting, and their Face ID or Touch ID approvals count as a plain Approve.

### 🤝 Pairing a phone or a computer

- **Connect a phone in one window:** the sidebar menu's Connect a phone (was Mobile & Remote) opens a window that turns Easy Connect on by itself and shows the code at once, with two plain steps, a line that shows it's waiting for your phone, and Copy the code. It replaces the Remote Setup dialog and the separate Show QR popup, and says you can also use Tailscale or connect another computer from the same window.
- **One question for a phone that asks to pair:** the Connect a phone window, the notice that shows when that window is closed and the row in Settings > Remote all ask "Is this your phone?" (or computer) with its name, the three words side by side in large letters and Not my phone beside Approve; after Approve the window says "<phone> is connected" with Done. The window's "Need the app?" iPhone link opens the App Store.
- **Settings > Remote fits on one screen:** no more tabs. "Phones and computers that can reach this machine" holds Easy Connect's switch, Connect a phone, Connect a computer and every paired or waiting device (a waiting one first, with its three words and Approve, whether Easy Connect is on or off); then "Computers this machine connects to" with Add a computer; then This computer, Tailscale and Advanced (now holding the Relay choice), each opening in place.
- **The phone's first screen says what to do on each device:** three steps with icons (get Ghostex on the computer, click Connect a phone there, scan the code here) and one Scan the code button; Paste a code and Use Tailscale moved into "Other ways to connect", and Try a demo computer is a small link under the button. With the new phone app.
- **The phone's scan screen says where the code is:** two steps with the camera inside the second, Paste a code instead as a full button and "It won't scan" for tips. Android keeps its live camera there and gains a light button; an iPhone opens Apple's scanner from that step. With the new phone app.
- **Pairing a phone says what is happening, and why it failed:** after the scan the phone shows "Check your computer" with the three words and how long it still waits; a failed pairing stays on screen with the real reason ("Nobody approved this phone in time" is no longer "This code has expired") and Scan again, and a pairing that works opens your sessions with "Connected to <computer>" on top. With the new phone app.
- **Phones on Tailscale, your network or SSH need no pairing:** with the new phone app they work, and can approve, from the first sign-in, with no "Approve this phone?" on the computer. An older phone app still asks once, and a phone waiting to pair now shows in Settings > Remote whether Easy Connect is on or off.
- **Showing a pairing code no longer disconnects your connected devices:** the Connect a phone window and the code in Settings > Remote used to restart Easy Connect twice for every code shown, whether anybody paired or not, which cut every connected phone and computer for up to a minute each time. A new phone now reaches the computer through an address of its own, so the others stay connected while the code is on screen and when the window closes. They reconnect once when a new device actually joins: when you approve a phone, or when another computer connects with the text code. Phones on 11.2.1 and later pair as before.

### 🌐 Connections and remote computers

- **A computer you control over Easy Connect comes back in seconds, and working connections are left alone:** when the other computer's Easy Connect starts again (Ghostex updated or restarted there, a device added), this computer now notices in about 12 seconds and reconnects by itself instead of hanging for about a minute, and a network that is gone only for a moment still resumes without a reconnect. Terminals keep running when the sidebar reconnects, a second window no longer cuts the first one's connection, a connection is no longer dropped the fourth time its live updates hiccup, and a crashed Ghostex no longer leaves an Easy Connect helper behind that drops the next connection every few seconds (macOS and Linux).
- **Every drop and return of a computer is written down with its reason:** `ghostex logs --file gpui-remote-gxserver-install-debug.log --grep link` shows them, and `ghostex logs --grep easyConnect.relay` shows an Easy Connect relay that keeps dropping its connections.
- **Computers you control over Easy Connect stay connected to each other:** a computer you already paired gets connection keys of its own for each computer it reaches, by itself, with nothing to approve and no need to pair again, so the app's connection, Ghostex's own connection and a connection to a second computer no longer get in each other's way.
- **A computer you first set up over SSH runs its newest Ghostex** (#533): when that computer also has Ghostex installed (a package, the AppImage or the Mac app), connecting starts whichever Ghostex there is newest instead of always the copy Ghostex installed over SSH, and an older one still running is replaced without closing its sessions.
- **The Machine picker lists only connected computers:** on Settings > Agents, Integrations, Dictation and Updates it shows this computer and the ones connected right now ("Only connected machines shown"), and goes back to this computer when the one you picked disconnects.

### 🧭 Coordinators and work items

- **Coordinators keep work items:** one item per line of work, with where it stands, who has the ball (you, the coordinator or a thread) and one of six statuses: Needs you, Blocked, In progress, Waiting, Later and Finished. Threads, steps, questions for you and what it waits on belong to the item, and a wait on another item or question clears itself once that's done. Coordinators update them with `ghostex coordinator item` (add, now, step, ask, wait, done, drop, list); your board's open items move over once, keeping their numbers, and the older `ghostex coordinator board` commands keep working.
- **Coordinators write news, not status sections:** a coordinator's reply is a couple of sentences of news, and one quiet line under it says what that turn changed ("Release notes started · 1 ask"), which opens the Work panel at that item; for the latest turn it is part of the "Worked for" line. Running coordinators re-read their playbook at their next message, and Marked handovers keeps working for every other session and for a coordinator's threads.
- **What needs you waits right above the chat box, as one compact list:** each question or task is one row with its answer buttons (the recommended one starred) or Done and how long ago, with blocked work and what the latest turn finished below them; at most four rows (three on the phone), then "N more need you". Click a row to open it in place: its full text, its links, Reply (your own words, in the same reply bubble as a message's Reply), Open for a form or page, Mention, Show in chat, Dismiss and Snooze. Its × hides the whole list until something new needs you or you click the Work pill. On the computer, the web and the phone.
- **Snooze or dismiss anything that asks you:** Snooze (1 hour, 6 hours or 24 hours) takes it out of the list and the Needs you count until its time is up, also across a restart; Dismiss withdraws it for good and tells the agent that asked.
- **The Board pill is now Work, and it is the one place for the counts:** it reads "Work · 4 need you · 7 in progress" while the row has room and shows its coloured counts when the row is tight. The panel lists every line of work by who has the ball (Needs you first, then Blocked, In progress, Waiting, Later and Finished today), and a card that needs you opens to the same Reply, Show in chat, Dismiss and Snooze as a row above the chat box. In Columns, a click on a column's header folds it to a strip, Finished today is a column like the others, and the row scrolls sideways when the open columns don't fit.
- **"In progress" instead of "Moving":** wherever you read a work item's status (the Work panel, its Columns, the phone, `ghostex coordinator item list`) it says In progress.
- **GitHub links show their real state:** a PR or issue on a work item shows GitHub's mark and its state in that state's colour (open, merged, closed), whether the coordinator linked it or a thread added it.
- **A question is asked once:** when a coordinator's reply asks a question that a work item also asks, only the ask shows, and answering either settles both. A question or task still open when its work is finished stays under Needs you until you answer it or the coordinator withdraws it. `ghostex coordinator item ask` answers can hold a comma (`--answer` repeated, or `\,` in `--answers`).
- **Each project has a main coordinator on each computer:** the first coordinator you create in a project gets a quiet "Main" tag, and right-click (or long-press on the phone) > Make main coordinator gives it to another one. It is the one agents and Chief of Staff contact about that project: `ghostex agents send --main-coordinator --project-id <id> "…"` (add `--computer <name>` for another computer, and `--if-none create` or `--if-none session` for a project that has none). Closing the main one passes the tag to the oldest coordinator left.
- **Coordinators wear a captain's hat:** a coordinator's row, its chat pills, its message cards, the `+` picker and the phone show a captain's hat instead of the crown. Chief of Staff keeps its crown.
- **A coordinator's threads sit under its card in the Unified sidebar:** folded by default, with the crew count on the card to open and close them; an open card lists the busy and recent threads first and the rest behind one "N older threads" row, and a search or Reveal opens the way to a matching thread. On the computer, the web and the phone, thanks to @sebastianarena.
- **New Coordinator picks where it runs:** for a project that is on more than one computer (or cloned twice), the New Coordinator dialog has a Computer field listing each copy, with that computer's own agents, models and playbook; a computer that is not connected shows greyed. On the phone, a Folder row picks between the clones of one computer, thanks to @sebastianarena.
- **Coordinator in the New thread picker works in the Unified sidebar:** picking it opens the New Coordinator dialog, also for a project merged into another entry, thanks to @sebastianarena.
- **Coordinators can save a rule for every coordinator:** give a lasting rule and the coordinator proposes the wording, then saves it as a playbook override once you confirm. `ghostex coordinator playbook --list-overrides` numbers them, and `--add-override`, `--replace-override <n>` and `--remove-override <n>` change one without touching the others.
- **Make Coordinator sends its first message right away:** turning a session into a coordinator (right-click or `ghostex coordinator promote`) types the message that gives it the role at once instead of queueing it until the agent is idle; a sleeping or closed session is woken and gets it first.
- **A message to a finished thread brings its report back:** a coordinator's follow-up to a thread it marked done reopens it under the coordinator and says "reopened", and a reply the thread finished while it was done is shown instead of being lost (#541), thanks to @sebastianarena.
- **A message to a sleeping, closed or finished agent always says what happened** (#531): `ghostex agents send` and `ghostex coordinator reopen` answer within seconds (sent, or waiting for the agent to start) instead of timing out, a reopened thread's reply always reaches its coordinator, and sending the same message again while the first copy waits no longer delivers it twice.
- **OpenCode threads open on their conversation, also on another computer** (#538): a thread's terminal shows the conversation instead of OpenCode's empty start page, a thread on another computer is no longer listed as Finished while it still works, and its coordinator hears "finished its turn" within seconds instead of 8 minutes later. The terminal part needs Ghostex updated on the computer running OpenCode.

### 💬 Chat

- **Unanswered forms and pages wait above the chat box in every chat:** a form or question page from a reply that still has open questions shows there as a small card (its title, how many questions are open, and Open) until every question is answered, skipped or withdrawn. It is the same list the ? pill counts, so nothing counts twice, and For later questions stay out. On the computer, the web and the phone.
- **Nothing you click scrolls the chat to a question any more:** the ? pill, a Q12 tag in a message, a row of the Resources list and Open on a waiting form open the form in the popup over the chat, a question page opens as the page, and a coordinator's question opens in the Work panel. Show in chat is the one exception, and only when you press it.
- **Quieter Autopilot and Resources pills:** the Autopilot pill's tooltip says just "Autopilot is on" or "Autopilot is off"; the Resources pill says just "Resources", with a number only while a question is unanswered (it used to count every form, page and visual ever made), and its list shows the newest 30 per group with one "Show all N" row for the rest. On the computer, the web and the phone.
- **Chat look follow-ups (Settings > Chat > Advanced):** the `!` command card, picture-only messages and the loading placeholder follow Left aligned, Band and Compact, and Compact also tightens the gaps inside a reply. Agent work Reduced and Quiet fold a subagent's report into the agent's work line, keep questions and pictures in view, and the status line names the running call. A custom Transcript width is now the widest the transcript gets, so a side panel you open takes the empty space beside it first. On the computer, the web and the phone, thanks to @sebastianarena.
- **Chat, phone and web follow-ups:** the chat's status bar names the running call while its sentence is folded, an answered question shows once, a Quiet chat shows its held words when the agent dies without a notice, and the web version follows this computer's Settings as they change, thanks to @sebastianarena.
- **The chat box opens the moment you scroll back to the end:** after scrolling up folds it to one line, reaching the last message (with the wheel or the scrollbar), a click or a keystroke opens it at once, with no empty gap above it. On the computer and the web.
- **The Tasks pill drops tasks the agent no longer has:** after a Claude session restarts, or when Claude answers with an empty TaskList or says a task doesn't exist, the old tasks leave the pill, and a TaskList that names tasks shows exactly those. Once Ghostex is updated on the computer running the session.
- **OpenCode keeps showing that it's working for the whole turn:** the chat box shows Stop and the working word until OpenCode finishes, also when OpenCode's plugin stops reporting partway through a long turn (#529).
- **One question to Chief of Staff, a GBot or Ask Ghostex no longer starts a swarm of Help chats:** Ghostex Help answers from its guide or says the guide doesn't cover it instead of asking itself again, asking again waits for the answer already on its way, and Chief of Staff, a GBot or Ghostex Help starts at most 6 sessions for one request.

### 📱 On the phone

- **New phone apps:** the new iPhone app (through the App Store after Apple's review) brings the full fix for the call microphone, which now starts again in place, and the new iPhone and Android apps connect to each Easy Connect computer with a key of their own, so two Easy Connect computers no longer slow each other down. Phones on the older apps keep working with this release, but get this release's phone changes and later updates only once you install the new app.
- **New session at the top of the phone's Sessions list:** the pencil lists every project on every computer, recent ones first, and starts your remembered agent there in the view the phone's Default agent view picks; the phone also gets its own Hide projects without sessions switch, thanks to @sebastianarena.
- **A computer's page on the phone puts what matters first:** Machines > a computer opens a page that says whether it is connected and how, shows its Approvals and the devices that can reach it, and keeps the rest behind one row each, instead of one long form with a Save button. With the new phone app.
- **The phone's Machines screen is tidier:** a computer's state is coloured once ("Can't reach" instead of "Failed"), a tap opens the computer's page (swipe keeps Remove), and the ways to add a computer are one compact row each. With the new phone app.
- **A busy coordinator chat on the phone stays light:** its live updates now carry only what changed, so watching it costs about 35 KB a minute of mobile data instead of about a megabyte.
- **The iPhone's local network question makes sense:** it says Ghostex uses the local network to reach your computer directly, instead of a developer message about development servers. With the new iPhone app.

### 🎙️ Voice and Dictate

- **Dictate types exactly what the engine heard:** Ghostex no longer polishes dictated text with AI, removes filler words or keeps its own dictionary; set those up in Hex if you want them (OpenAI and xAI will mishear names more often). The speech models Ghostex's old built-in engine downloaded are deleted by themselves.
- **The voice agent's status answer is short:** "What are my sessions doing?" gets the counts and the sessions waiting on you in a couple of sentences, with an offer to go into detail, instead of a half-minute list of every session.
- **A voice call from your phone reaches your other computers:** the voice agent started from the phone reads and acts on the sessions of every computer that computer is connected to, as it does from the desktop. Needs Ghostex updated on the computer the call runs on.

### 🖼️ Terminal, Files and the window

- **Pictures in terminals:** programs that show pictures with the Kitty graphics protocol (agent CLIs that draw diagrams and charts, and TUIs that use Unicode placeholders) now draw them in Ghostex's terminals on the computer, as they do in Ghostty (#536, thanks to @adriancendon). The web terminal doesn't draw pictures yet, and a picture already on screen is gone after Ghostex reattaches to the session.
- **No more stray "23;24;28;32;42c" in an agent's terminal:** with a session also open on a second computer, switching to its terminal no longer types that text into the agent's prompt or shrinks the terminal to the other computer's size. For sessions started after Ghostex is updated on the computer that runs them.
- **Cmd+= and Cmd+- zoom in half the steps:** 5% around 100% instead of 10%, with the larger steps above and below halved too, and half a point for a terminal's own text zoom. 70%, 200% and Cmd+0 are unchanged. On the computer and the web.
- **Grok Bot and Claude buttons moved to the header:** they sit, Grok Bot first, directly left of the "Talk to the voice agent" button (each only while its extension is on), and the Grok extension is now called Grok Bot in its tooltip and Settings.
- **Cmd+D from a session in a sidebar folder keeps the split:** the new session joins that folder and opens beside it, and the other quick creates there do the same (#525), thanks to @roypadina.
- **A project's buttons work on an entry that merges two copies:** Add Worktree, History, Create Agent and the launcher's agents act on the copy they name, and the Unified sidebar's project menu works for a project the Project sidebar hides (#534), thanks to @sebastianarena.
- **The VS Code view and the web runtime stay installed across updates** (#530): when an update brings a new version of either, it updates by itself instead of asking again as if it were a first install, and a download identical to the one you have is kept without downloading it again.
- **`.tsx` and `.jsx` files are coloured in Files** like `.ts` files: imports, strings, comments, keywords, JSX tags and attributes.
- **Arrow keys no longer type a blank into a Ghostex page's text field** (a page's note box, the Code view or another web view) when a key was pressed before the web runtime finished loading.

### 🪟 Windows

- **Ghostex for Windows is signed** (#224): the installers and the app (Ghostex.exe, its runtime and helper, the editor, gxserver, wmx and the updater) carry a Certum code-signing certificate, and Windows names the publisher "Open Source Developer Mohamad Yahia Youssef", so SmartScreen and antivirus warnings about an unknown publisher should fade as the certificate gains reputation.

## 11.2.2 - 2026-11-10

**Ghostex 11.2.2 is out.** Phones and Easy Connect computers stay connected through restarts and slow links, iPhone voice calls work even when the call microphone keeps stopping, Dictate never loses a recording, messages between agents fold into "Worked for", approvals work across your connected computers, and Android gets push notifications.

### 📱 On the phone

- **iPhones on 11.2.1 already have this release's phone fixes:** they arrived over the air, and the last ones come with this release's update. Per-computer Easy Connect keys and the full fix for the iPhone call microphone come with a later iPhone app; Android gets everything in this release's app.
- **The phone is back right away after Ghostex restarts or updates on your computer:** over Easy Connect, the phone reconnects within a few seconds of Ghostex coming back, instead of showing "Reconnecting to …" for half a minute or more.
- **The phone stays connected on a slow connection:** on weak cellular, or when Easy Connect or Tailscale goes the long way round, the phone no longer starts over while a chat, a long reply or a picture you're sending is still coming through, so nothing is lost, and a connection that really drops is still noticed and restored within seconds.
- **A phone with two or more Easy Connect computers keeps them all connected:** once your phone app is updated, it connects to each computer with its own key, so connecting to one no longer stalls another for half a minute. Ghostex on your computers is ready for it now, and phones on the current app keep working as before.
- **A phone on Tailscale or SSH asks each computer to pair once:** reopening the app or reconnecting waits on the same request instead of asking again, and one plain card says where to approve ("Approve this phone?" in Ghostex on that computer) and what waits meanwhile; it stays away for a computer that's asleep or that you hid.
- **Android: push notifications reach the phone:** with this release's Android app, finished, waiting and error notifications arrive as push notifications. iPhones get them with a later iPhone app.

### 🎙️ Voice and Dictate

- **iPhone voice calls work even when the call microphone keeps stopping:** on iPhones where the call's microphone stops right after it starts (iOS 27 with the 11.2.1 app), the call switches to recorded turns: hold Talk, speak and let go to send, and the agent's replies show on screen and are read aloud. Needs Ghostex updated on the computer.
- **A voice call survives Ghostex restarting on your computer:** a phone that reconnects to a call the restart cut off gets a new call with the same settings straight away (the screen says it is a new call), instead of "That conversation already ended", and Ghostex's log says how each call ended and when a microphone stopped sending sound.
- **The phone's voice agent says what's missing and where:** when a computer has no voice key (or can't read it, or has the voice agent off), the phone names that computer and says to add the key in Settings > Voice Agent there; a call about all your sessions uses another computer that has a key, and "The microphone stopped." shows once instead of over and over.
- **Dictate on the phone never loses a recording:** the phone keeps your audio until its words are in the chat box. If your computer can't be reached, it says "Waiting for your computer…" and sends it again on its own once the connection is back; leaving the chat keeps the recording, which waits above the chat box as "Recording not transcribed" with Transcribe, Share (iPhone) and ✕.

### 💬 Chat

- **Messages between agents and your answers fold into "Worked for":** with Tool call cards on (or Agent work set to Reduced), "Message to …", "Message from …" and "You answered …" cards no longer stand on their own; the turn's "Worked for" line counts them ("2 messages", "1 answer") and opening it shows them first, on the computer and the phone.
- **The pills above the chat box no longer scroll or fade away:** when the row does not fit, pills drop their label from the right (icon and count stay, hover shows the name), and only then do the last ones go into one "+N" pill that lists them. On the computer, the web and the phone.
- **Bigger text in the chat box's popovers and pills:** the Context window popover, the pills above the chat box and the lists they open use the same size as the model name (they were 9.5 to 12.5 px), with taller rows and wider menus so nothing clips. On the computer, the web and the phone.
- **Questions with previews show each option's preview in full:** in the "Needs your answer" card a preview shows up to 10 lines, then scrolls with a visible scrollbar, and long lines scroll sideways instead of wrapping, so mockups stay lined up (#524).
- **Press Enter while a pasted picture is still saving and the message goes at once,** with a loading tile where the picture will be; after a moment the Back to composer arrow lets you take it back, and a picture that can't be saved brings the message back with its error.
- **Dialogs over the chat no longer black it out:** Save to Markdown and Rewind keep the conversation in view behind a light dim, and so does the Agents Hub's sync sheet; in Ghostex Web, every dialog laid over the page.
- **Your messages to a coordinator show only what you typed,** with no "your playbook changed" line under them, and View playbook is on a coordinator's right-click menu, its chat's More actions menu, the phone's long-press menu and Settings > Chat > Coordinator playbook.
- **New installs show no status line under the chat box** until you star items in Context details; everyone who already used Ghostex keeps the line they had, and Reset to recommended still pins the suggested setup.
- **Claude Code's Fable 5.2 is in the model menu:** pick it and the pill shows Fable 5.2 instead of falling back to Fable 5.1, which still works too.

### 🌐 Remote computers

- **Remote machines over Easy Connect stay connected** (#526): a computer you control through Easy Connect no longer keeps dropping and reattaching its terminals, because all of its connections now share one link instead of competing with each other.
- **Approve your connected computers' requests from the computer that controls them:** a request shows Approve only where approving it works. A computer with its own Ghostex app asks you once, there, to let this computer answer its requests; after that its cards work from here. Until then a notice says where to approve.
- **Agents see the computers you connected, and say what's missing:** `ghostex computers` and every `--computer` command list a computer that still waits for your "Let the agents on … reach each other" approval and say which computer shows that card, instead of saying none is connected.
- **Settings > Remote shows the Ghostex version a computer is really running,** the same as its About screen; when its background service still runs an older build, the tile says so ("background service 10.45.0") and what to do, and a failed version read is tried again within a minute.
- **A remote computer's session drags onto the work area** to split a pane or show it in the middle, like a local one, pinned or not, in the Separate-by-machine tabs or the Unified sidebar.
- **No more "Git unavailable on Windows" notice at every start:** Git stays quiet for a computer that isn't connected yet (or is asleep) and fills in once it connects; clicking Commit or the Git menu says plainly that it isn't connected, or is connecting.

### 🔒 Pairing and security

- **A phone pairing over Tailscale or SSH no longer opens Easy Connect to any device while it waits.**
- **The "still use the old pairing" count in Settings > Remote counts only devices that really need pairing again:** it skips phones you removed, older or unused pairings, phones that now sign in over Tailscale or SSH and phones waiting for your Approve, and each old pairing that needs nothing has Forget.
- **Settings > Remote's Relay picker fits its labels, and each option has an (i)** that explains Ghostex relay, Public relays only and Custom on hover.
- **Settings > Remote's tab strips and pickers keep their labels off the edges at narrow widths,** shortening them with an ellipsis instead.

### 🧩 Settings, Files and accounts

- **Settings > Accounts: adding a Claude or Codex account you removed earlier no longer gets stuck** ("already saved, use its Reconnect action" or "Login did not complete"): Ghostex repairs the leftover saved entry and saves your sign-in without asking you to sign in again, and a sign-in that still fails says why, with Copy details.
- **Settings > Extensions: click an installed or Community extension's tile to open its page** (details, settings, permissions, version, Update or Uninstall); Back returns to the same tab.
- **Files moves lines with Option+Up and Option+Down** (Alt+Up / Alt+Down on Windows and Linux): the current line, or every line the selection touches, moves by one line, like VS Code, one undo step each.

### 🤖 GBots (beta)

- **Calls with a GBot:** call a GBot from its row or one of its chats through the Voice agent; it answers in its own voice (chosen in GBot Settings), says what it is doing while it works, asks permission prompts out loud (Touch ID approvals stay on the computer or phone), and the call's turns land in its chat.

## 11.2.1 - 2026-11-09

**Ghostex 11.2.1 is out.** GBots come back as Ghostex's own bots (beta, off by default), chats get opt-in looks and one / key for skills, cloning runs in the background, Settings and Extensions get tidier, iPhone voice calls keep the microphone, and Windows and macOS get a round of fixes.

### 🤖 GBots (beta)

- **GBots are now Ghostex's own bots (beta, off by default):** turn on Main Hub, then GBots in Settings > Extensions > Experimental. The previous GBots and its separate download are gone; their bots and chats were not carried over, and their old files are in your Trash as "GBots (previous)". The Bots space shows Hermes bots again.
- **GBots sit in Main Hub under Chief of Staff** on your computer and phone, each with its icon and colour and its chats folding under it; New Chat, GBot Settings and Remove GBot are a right-click (or long press) away, and GBot folders never show as projects.
- **Chief of Staff hands work to your GBots:** it gives a job to the right GBot or asks one a question and gets the answer back in its chat; when no GBot fits it adds one and tells you in a "GBot added" card you can undo (Settings > Agents makes it ask first). `ghostex gbots ask`, `assignments`, `changes` and `undo` are new.
- **GBots remember:** each GBot keeps short dated notes that load into every chat, longer topic notes and a daily log, and the oldest notes move to an archive when memory fills up. The Memory tab shows what loads and lets you edit or undo any change, and `ghostex gbots prefs set` sets preferences every GBot follows.
- **GBot routines:** ask a GBot for something on a schedule and it sets a routine; a free check (new mail, a calendar event, a web page, a folder or a command) runs first so a quiet day costs nothing, each run is a chat of that GBot, and a "Routine set" card has Pause, Edit and Undo.
- **GBot departments** group GBots with shared instructions and a lead who hands the others work; they show as small headings under GBots.
- **GBots tell Chief of Staff when they're stuck:** a GBot chat that can't start, stops, goes quiet for 20 minutes or whose routine fails is reported to Chief of Staff, which restarts it where it stopped or tells you in two lines what only you can fix; it answers approvals only for GBots it added.
- **Keep an eye on my day:** with Gmail or Google Calendar connected, Chief of Staff can set up Day Watcher, which briefs you every morning and warns you about a meeting about to start or important new mail, with a notification on your computer and phone. It only reads; Ghostex refuses anything it tries to send or change.
- **Team files and presets:** export your GBots (or a department, or one GBot as a preset) as a JSON file with secrets removed, and import one with a preview first; routines arrive paused and Undo removes the whole import. New GBot can start from built-in or kept presets.
- **GBot API:** an app or script on your computer can message a GBot and get its reply, or start one of its routines, with a key from GBot Settings > Bot API. It's off until you turn it on with your approval; messages from apps run in their own folder, can't read your secret folders, don't see the GBot's memory unless you allow it, and only you answer what they wait on.
- **A computer per GBot:** in GBot Settings > Computer, a GBot's chats can run on one of your connected computers or a Cloud Box, still reading its instructions and keeping its memory here, optionally using that computer's screen and apps (Touch ID to give it more).
- **GBots and Chief of Staff on Codex can run `ghostex` commands:** a new Codex GBot starts at Full access and Chief of Staff on Codex runs without asking; on macOS and Linux Codex still keeps them out of your secret folders.
- **A GBot asked to start work in a folder adds it as a project** and starts the coordinator, thread or session there (`--path <folder>`), and nothing but a GBot's own chats can land in its hidden folder (#519).
- **GBots hide completely while they are off,** including their chat cards, Quick Access folders and Automate routines, and GBot chats install the GBot playbook skill they are told to read, here and on a connected computer.

### 💬 Chat

- **Chat look settings (Settings > Chat > Advanced, all off by default):** messages that start at the left, your messages on a full-width band, the agent's work as one small line per message (Reduced) or behind a button on each reply (Quiet), the status line as the chat's last line, a chat box as wide as the transcript, and compact spacing; the phone follows the computer, thanks to @sebastianarena.
- **Tool call lines (Settings > Extensions > Experimental, off by default):** each run of an agent's tool calls is one quiet line you open to see its calls, and running calls now shimmer in every look. On the phone the switch is in Settings > Chat.
- **/ is the one key for skills and commands with every agent:** the list shows the agent's skills, then its custom and plugin commands, then its built-in commands, each under a heading, and each agent receives a picked skill in its own spelling. $ still opens the same skills, and a Codex message with two skills no longer shows the text between them as a formula.
- **The skill picker lists a Claude Code plugin's skills and commands as Claude Code loads them** (#513): skills named in its plugin.json, commands in nested folders or named by the manifest, and a picked command reaches Claude as /plugin:name. The prompt editor draws command pills like the chat does.
- **A Claude chat on a Claude Swap account reopens again** (#521): Ghostex finds the conversation in that account's own history, and a chat whose conversation really is gone says so and offers Start fresh, which starts a new conversation in the same session instead of leaving the input box stuck.
- **Right-click an HTML file an agent linked to Open in Browser** in a new Browser tab of the session's project (#515).
- **File and folder paths in Ghostex's own screens open in Files when clicked** (Settings pages and their descriptions, dialogs, chat folders): `~` expands to your home folder, a right-click offers Copy path and Reveal in Finder, and a folder outside the project opens in your file manager.
- **A session's 5h and 7d limits read as reset once the reset time has passed** and take the newest reading from its login, so an idle coordinator no longer keeps its old percentages (#514).
- **Text strength raises an agent's reply from its standard colour,** so the slider works with Show thinking in grey on.
- **The working line above the chat box no longer repeats the running tool call's words** when the transcript already shows them; it shows the agent's status or its working word and time instead.
- **The pills strip fades each pill out at a scrolled edge** instead of painting a dark band over them, so no half-pill stub is left, on the computer and the phone.
- **A click on the coordinator board that jumps into a chat closes the board first,** so the chat is visible.
- **Session Links: an × on the Suggested header removes every suggestion** in two clicks (the first arms it red); they go to Removed and can be restored, on the computer, the web and the phone.

### 🧩 Settings and Extensions

- **The Extensions page is in tabs:** Built-in, Views, Panels & menus, Installed, Community and Experimental, with one search over every tab, a short title on each tile with its description behind an (i), and the page reopens on the tab you had open.
- **Each experimental feature has its own switch in Extensions > Experimental,** replacing Enable Experimental Features; Faster rendering moved there from About.
- **Grok, a new built-in extension (off by default):** a Grok button beside Claude's opens grok.com inside Ghostex, with several Grok logins kept apart (each signed in on its own) and a start page you can set in Settings > Files & Links.
- **Settings > Updates has the machine picker and Update all machines:** pick a machine at the top to see and update only its agents and tools, or update every connected machine at once with a line per machine saying how it went. Not installed pills install on a click and spin while they do.
- **Settings never shows a long build id, hash or path whole:** it shows it short, and pointing at it shows it in full.
- **Settings > Security shows only while Extensions > Experimental > Security logs is on (off by default):** the log is still written, its alerts and `ghostex security log` work as before, and a security alert's link still opens the page.
- **Problems in Settings read plainly:** each one leads with a sentence, raw installer and command output moves under Details with Copy details, pages that can't reach Ghostex's service show one empty state with Try again, and Accounts says "Sign in needed" quietly.
- **The Home folder card is the last on Settings > Agents,** and its folders row starts folded to a count ("25 folders") that opens the editable list.
- **Merge copies of the same repository, a switch in Settings > Sidebar & Sessions:** turn it off to keep two copies of one repository on a computer as two projects; the phone follows it (#518).
- **Settings > Autopilot says when the supervisor wakes,** and a supervisor that can't start or wake is logged and retried less and less often instead of every 10 seconds.
- **When Connectors, Workspaces, Main Hub or Bot automations are off, the terminal hint now names a command that works.**
- **Long text in the Updates popover is cut with an ellipsis inside the popup,** and hovering shows it in full.

### 🌐 Remote computers and projects

- **Cloning a project no longer holds the Add Project dialog open:** it runs in the background behind a progress button in the header, a project on another computer can be cloned onto any connected computer from its right-click menu (Clone on…), and the folder browser lists your home folder's folders again.
- **The machine dialog (Settings > Remote) shows less at first:** each field's explanation is an (i) that appears next to its label when you point at the field, errors still show under the field, and Agent access moved into Advanced as its first row.
- **A failing machine's tile shows two words and a red dot,** and its sheet leads with the problem, Reconnect, Reinstall and Copy details.
- **Threads started with `--computer` get `GHOSTEX_COORDINATOR_ROLE=thread` and `GHOSTEX_COORDINATOR_SESSION` too** (#523), so launch wrappers on that computer can tell them from your own sessions.
- **An approval a connected computer waits on shows there even when its app missed the moment it was asked,** and the asking app no longer shows one only that computer's owner can answer.
- **A phone on Tailscale or SSH no longer brings up the pair-again notice** or its "can't connect" line in Settings > Remote.
- **A command to a connected computer no longer gets lost right after that computer's Ghostex restarted** (#520), and Ghostex's log says when and why an Easy Connect connection ended.

### 📱 On the phone

- **iPhone voice calls keep the microphone** (#500): a call no longer loses it in a loop, "The microphone stopped." shows once, and Unmute or Talk brings it back. This arrives with the new iPhone app.
- **A dropped connection says so on the phone** ("The connection to the computer dropped. Ghostex reconnects by itself…") instead of blaming Ghostex on the computer.
- **The phone gets the chat look settings, Tool call lines, the / list's headings, GBots in Main Hub and the Suggested links ×** with this release.

### 🍎 macOS

- **`ghostex agents reload` works again on macOS** (#522): a reload, or any wake right after a sleep, no longer fails with "the session could not be started again" or "macOS refused to start it from this login", and a reload that still fails says why, as does a thread's report.
- **A Mac's Ghostex service started from its app bundle finds its terminal program,** so a computer connecting to it no longer says its zmx program is missing, and start at login starts it the right way.

### 🪟 Windows

- **On Windows without Windows Hello, approvals take your Windows password** (#520) instead of needing a PIN: pairing a computer and letting it act as you.
- **Glass set to "Wallpaper only" no longer crashes Ghostex at start** (#516), an open window picks up a new desktop wallpaper, and a solid-colour desktop no longer shows the previous picture blurred.
- **A Windows computer no longer keeps trying to connect to itself every minute.**
- **An administrator prompt nobody answers no longer holds pairing or SSH setup forever;** after 5 minutes Ghostex says so.

### 🩹 Fixes and polish

- **Daily, weekly and cron automations run at their time in your timezone** (they ran on UTC time before) and handle daylight-saving changes.
- **Long chats are faster:** loading older rows ends in half the time, a new row no longer rebuilds the whole transcript, and questions, the coordinator board and Resources are no longer rebuilt on every event.
- **Ghostex uses less of your computer while idle:** the menu bar, the settings poll, the sidebar's flash and spinners, account usage and coordinator panels do less work.

## 11.2.0 - 2026-11-08

**Ghostex 11.2.0 is out.** Bots get your connected apps and sign-ins, pasted images send with your message, agents work across your projects without asking again, approvals open as centred dialogs, remote computers connect more smoothly, and Settings gets tidier.

### 🤖 Bots

- **GBots bots get every app you connect in Settings > Connectors** and your gh and Google sign-ins, with the same Ask, Allow and Never rules, and they answer setup questions with Ghostex's own screens.
- **Bot chats stay calm:** no Autopilot nudges, and a Ghostex message never becomes a bot chat's title.
- **One sidebar session per bot chat**, and a renamed bot chat keeps its name without "/rename" being typed to the bot.

### 💬 Chat

- **Enter waits for a pasted image and sends your text and the image together**, on the desktop, the web and the phone, and pasting is faster.
- **Tool cards stay one line** with the running call in the header ("+2 more"), and open when a call waits for your approval.
- **Red error lines are one-line cards**, and several pictures in one message show without "[Image #2]".
- **A queued Codex message never leaves a stuck "left the queue" card** (#509).
- **The Summary and Detailed view chips show their icon**, turning into the × to close, and handover headings below a one-click answer are styled again.

### 🔐 Approvals and agents

- **Agents work across your projects again without asking:** they message, start, type into, interrupt and answer sessions in any project, while pairing, Collab, security settings and starting an agent with approvals off still ask you.
- **Every notice with a button is a centred dialog**, one at a time ("1 of 3"), and an "Approvals waiting" pill brings back the ones you put aside. Copy details sits with the buttons, and light dialogs' main buttons are frosted grey.
- **A Claude Code prompt with the auto-block countdown is answered on the first click**, and an answered card dims with "Sending…".

### 🌐 Remote computers

- **A computer added with its password connects right away** (#508), and an Easy Connect computer that must pair again says so instead of retrying.
- **A connected computer asks once to act as you**, not on every connect; a computer that is really this one never asks to let itself in, and an approved request takes effect at once.
- **Settings > Remote has a Current machine card** with this computer's name, short name and SSH access, and it no longer checks SSH every 10 seconds.
- **Windows can message a Mac when signed in as an administrator.**

### ⚙️ Settings and the window

- **Theme presets sit in one compact sideways row**, colour rows stack in a narrow window, and the Settings rail's groups read in sentence case with more room.
- **Settings > Dictation explains Hex clearly**, with Install Hex (the official installer, after you confirm with Touch ID) and a link to anoma.ly/hex.
- **View playbook shows the playbook your coordinators follow**, from the New Coordinator dialog, Settings and the right-click editor.
- **macOS: full screen with transparency shows your blurred desktop picture** instead of black.
- **macOS: Login Items lists Ghostex's helpers as Ghostex**, and Ghostex stops rewriting them on every start (#510).
- **Main Hub (beta) in Settings > Extensions**, off by default.

### 🩹 Fixes and polish

- **A session whose terminal ended outside Ghostex shows as sleeping and reopens** (#512), thanks to @bet4it.
- **Chief is now Chief of Staff.**
- **macOS: programs in your sessions reach the local network again** (#504).
- **Coordinators: a message and a thread report sent at the same moment both arrive** (#505, #506), and a finished report no longer raises a false "not moving".
- **Pins are one filled and outline pair everywhere**, and right-clicking a pinned extension's header icon offers Unpin and Disable.
- **The extensions menu's Terminal chip reads in the light theme**, the × on toasts and board cards is easier to see, and Linear tickets linked by their ID open in the right workspace.

## 11.1.1 - 2026-11-08

**Ghostex 11.1.1 is out.** Connected computers ask for your approval once instead of over and over, the pair-again notice walks you through each device, the settings that open your computer up are yours alone, agent skills arrive signed, Linux follows COSMIC's display scale, and many fixes.

### 🔐 Security and pairing

- **A connected computer asks once:** one approval card per pair of computers, never a PIN prompt every minute, and with Agent access off it never asks at all.
- **The pair-again notice lists each device on its own row** with one status and a page per device, and tells you the good news: the security review is done and pairing again takes a moment. A phone's pairing code is made only while its page is open.
- **Phones that sign in over SSH or Tailscale pair with matching words**, a re-paired computer counts as paired, and a phone you deny is told so. Every Easy Connect copy gives a code that can pair.
- **Some things are yours alone, in Settings:** installing or turning on an extension and its permissions, secret providers, joining or setting up a team, and the settings that loosen security. Agents can't ask for these; they point you to the page.
- **Install from folder… in Settings > Extensions** installs an extension from a folder, with the permissions you tick.
- **Agents ask once per project:** the first time an agent reaches another project's sessions it asks you, and then it can go on without asking again.
- **Secret requests are answered only by you**, and each one is tied to the session that asked.
- **Agent skills that update between releases install only when Ghostex signed them.**
- **Cloud Boxes ask you before an agent puts your logins or a project's secrets on a box.**

### 💬 Chat and sessions

- **The handover headings are coloured:** Needs you pink like the sidebar's question dot, Blocked red like its red dot, and Kicked off sky blue.
- **A message held because the agent's input box is off screen heals itself**, reloading the agent after a few minutes when nothing else brings the box back, and Claude Code's rating survey no longer holds a message for hours.
- **An automatic reload or restart waits while the agent still has background jobs running.**
- **Chief's row is drawn like a project header**, its name and flower lined up with the projects, with a fold chevron to its left when other computers have a Chief, on the computer and the phone.
- **Clicking a Global Action in the Start menu runs it** (#501).
- **A coordinator's thread on a connected computer starts in a worktree without stopping at the folder-trust question** (#502), and a stale "not moving" report is dropped instead of arriving late.

### 📲 On the phone

- **Calmer notifications:** the bell's rows read like the desktop's cards with the session's name, and a blocked session shows its red dot with the reason in its menu.
- **The phone calls it the Easy Connect code** everywhere you paste or scan it.

### 🩹 Fixes and polish

- **Linux: Ghostex follows COSMIC's display scale**, Settings > Interface has a Linux-only Display scale row, and a raised Interface scale is offered a one-time reset (#503).
- **Switches are clearer:** an on switch is a mid-tone track under a white handle.
- **Spaces and playbook sync fixes:** each folder of a repository keeps its own playbook, a newcomer takes the shared Spaces, Settings > Sync lists projects that sync moved, and sync waits for git remotes after a start (#488).
- **Alert me for says what each choice changes.**
- **A session of a removed custom agent is named by its base agent**, not its raw id.

## 11.1.0 - 2026-11-08

**Ghostex 11.1.0 is out.** A security update that puts you in charge of everything sensitive, with safer pairing for phones and computers (including over SSH and Tailscale); Collab becomes an extension you install, with a new Share popover; Chief, one agent per computer you can ask about anything; calmer notifications; a calm card when a computer is offline, with messages held until it is back; Settings in six groups; and many fixes.

### 🔐 Security update

- **You approve what matters:** turning on Easy Connect, letting a computer connect, Autopilot's approvals and limits, GBots, settings that loosen security, and an agent answering, stopping or typing into another session all wait for your approval with Touch ID, Windows Hello or your system password, or Face ID or the fingerprint on your phone.
- **Agents and scripts can ask but never approve:** every session gets its own key when it starts, the `ghostex` CLI waits for your approval and then repeats the call, and settings only you may change can't be written through the API.
- **Settings > Security keeps a security log** of every sensitive action, chained so an edited or removed entry is flagged; `ghostex security log` shows it in a terminal, and only the important entries reach the bell and the phone.
- **Easy Connect serves only SSH and Ghostex itself**, an empty allow-list lets nobody in, and file links never open keys, Ghostex's own data or a project's hidden files like `.env`.
- **Every downloadable component (Collab, GBots, the browser engine) carries Ghostex's signature**, checked before it is unpacked.
- **After updating, a one-time notice lists the phones and computers that connect through Easy Connect and must pair again**, with the pairing QR right there, ticking each one off as it pairs; phones and computers on Tailscale, your network or SSH keep working.

### 📲 Pairing phones and computers

- **Each phone pairs with its own device key** kept in the Secure Enclave or Android Keystore: it waits as Pending with three words, and you approve it on the computer, or on a phone already paired, only when the words match. Removing a phone cuts it off at once.
- **Computers pair the same way:** paste a Show QR code into Add a machine, check the three words on both screens and approve.
- **Phones that sign in over Tailscale, your network or SSH pair once too**, with the same three matching words; until then answers, Stop and typing from that phone wait for your approval. Run in terminal on the phone uses the phone's own key.
- **Pairing again needs the new phone app** (Android in this release, iPhone on the [App Store](https://apps.apple.com/app/id6771707394)).

### 🤝 Ghostex Collab

- **Collab is now an extension:** the Ghostex you download doesn't contain it until you install it from Settings > Extensions (or right in the Share popover), with Touch ID; Settings > Collab and Share appear once it is installed, and Uninstall ends every share.
- **The new Share popover is the live panel:** the link and code, who is watching and who is waiting, a Link lasts chip with 1 hour, 4 hours, 24 hours or Until I stop it, Review for a guest's waiting message, and Stop sharing that says who gets disconnected. The phone's Share sheet matches.
- **Every share, Send mode and guest message you send on asks for your approval**, links need an eight-digit code, and the guest page is pinned to the exact version your Ghostex trusts.
- **Guests can answer the agent's questions and open the chat's Ghostex pages and pictures**, and the guest page works on phones; their answers wait for you like their messages.
- **Collab and GBots show in Settings > Updates and the Updates menu** with Update when a new version is out.

### 🌸 Chief

- **Chief is one agent per computer you can ask about anything:** any session, agent, project or computer, and Ghostex itself. Its row with the Ghostex flower sits under the Spaces bar, on the computer and the phone.
- **Chief reads every session and steers them for you** (messages, interrupts, answers prompts) without asking each time, hands project work to that project's coordinator, and leaves security, sharing and pairing to you. "Ask anything about Ghostex" in the Help menu opens its chat.
- **Each computer has its own Chief**, and you can turn it off in Settings > Extensions > Chief.

### 🔔 Notifications

- **Alerts come only when a session needs you:** a thread finishing stays quiet, a coordinator alerts only when its handover needs you, and every red dot alerts unless Autopilot heals it.
- **The phone's bell is an inbox of sessions** under Needs you, Done and Failed, one row each, and Android's persistent notification follows it, thanks to @cagatay-io.
- **The bell's dot counts only the rows its panel lists.**

### 🌐 Remote computers

- **A calm "Windows PC is offline · last seen 2h ago" card** sits above the chat box when a computer is off or asleep, with Retry; a message you send then waits and goes out by itself when the computer is back, with Cancel.
- **Machines that ask for a verification code (2FA) connect:** turn on Reuse an existing SSH connection in the machine's Advanced settings and sign in once in a terminal, thanks to @chen1plus.
- **Updates covers every connected computer**, with Install for what one of them is missing.
- **Autopilot and Not moving wait while the computer is offline** instead of nudging agents that can't hear them.
- **Easy Connect recovers faster** after a stall or a network change on the phone.

### 🧭 Coordinators

- **Playbook overrides replace editing the playbook**, and the coordinator picks which memory notes go into a thread's brief.
- **A coordinator links its own threads on another computer**, and a thread's brief there waits out a folder-trust prompt (#497, #502).
- **The Start menu lists Global Actions under a Global heading** (#501).

### 💬 Chat

- **The agent's reply fades in, and a long one stops the chat at its top** so you read from the start.
- **Opening a tool group or any fold at the bottom of the chat scrolls to show its end.**
- **A board card mention is its own teal chip with the card's title**, dimmed once the card leaves the board.
- **The model menu shows tabs only for agents you turned on**, its long tooltips stay inside the menu, and the "Not applied" reason shows in full, thanks to @cagatay-io.

### ⚙️ Settings and the window

- **Settings lists its pages in six labelled groups**: Working, Appearance, Voice, Agents & Accounts, Connections, and Privacy & System; every page opens with a one-line intro.
- **Frame the work area is on for new installs**, and macOS keeps the window buttons when the sidebar is collapsed (Settings > Interface > Advanced).
- **The floating sidebar runs the full height, floats as a card inside the frame and keeps its traffic lights crisp**, thanks to @zxcvbinz.
- **Dictation uses Hex**, Ghostex's own speech engine is gone, and Dictation and Voice Agent are separate pages with each key under its picker.
- **The voice panel resizes from its edges** and follows new lines until you scroll up.
- **Files groups filtered and searched files by folder**, and the Changes view can hide test files, on the computer and the phone.

### 🩹 Fixes and polish

- **A Mac that runs gxserver without the Ghostex app can install skills**, thanks to @sebastianarena.
- **Automatic account switches no longer hold back an account with room**, and a switch whose agent won't return to the shell reloads the session on the new account.
- **The Gemini account shows Antigravity's Claude and GPT limits**, matching agy's /usage.
- **Spaces sync keeps each folder of a repository in its own Space** and puts back Spaces that 11.0.0 folded together (#488).
- **macOS: arrow keys no longer type stray characters into a Ghostex page's text fields.**
- **A GBots conversation opens in the chat**, Cloud Boxes run the model and effort you picked, and Cancel stops a waiting setup at once.
- **OpenCode names the provider when two providers share a model name** (#482), and push and event-stream fixes, thanks to @cagatay-io.
- **The Install button for Ghostex Agent Guide works**, and the Secrets row's trash button and Uninstall all remove its skill.
- **Long chats load older pages faster** and gxserver starts faster with many sessions.

## 11.0.0 - 2026-11-07

**Ghostex 11.0.0 is out.** Share a chat with anyone through a link with Ghostex Collab, let Autopilot keep your sessions moving while you are away, build your own bots on Claude Code and Codex with GBots, dictate with Hex, sync accounts, agents and skills between your computers, and annotate pages with screenshots; the iPhone gets a Live Activity, Home Screen widgets, the iPhone Duo two-pane layout, terminal themes and a Files browser.

### 🤝 Ghostex Collab

- **Share one chat through a link:** turn it on in Settings > Collab, press Share in a chat's header and send the link and its six-digit code; the other person follows the chat live in their browser, with no app and no account, and sees who is watching and typing.
- **You decide what a guest's message does,** per chat: Ask me (the default) holds it as a "Message from <name>" card with Decline, Edit and Send, Send passes it straight to the agent, and View only turns their chat box off.
- **A guest only ever reaches that one chat:** they can't answer the agent's questions or permission prompts, stop it, change its model, or see any other chat, file, terminal or setting.
- **Links end after 24 hours by default** (1 hour, 7 days or never in Settings > Collab), Stop sharing ends one at once, Remove keeps a guest out, and the Guest messages log lists every message and who joined or left.
- **The link's traffic is locked end to end** with the key in the link, so Ghostex's share relay can't read the chat; the chat itself runs on your computer.
- **The phone has the same Share sheet,** the guest message cards and Settings › Collab for each computer.

### 🛟 Autopilot

- **Autopilot keeps your sessions moving while you are away:** turn it on in Settings > Autopilot, from the Autopilot pill in a coordinator's chat, on the phone, or with `ghostex autopilot on`.
- **It carries on sessions that stopped too early,** interrupts a hung command after 8 minutes, reloads a session that shows nothing, restarts a terminal that ended, and moves a session at a usage limit to the account with the most room.
- **It can answer questions and approval cards for you** (both off by default): unanswered questions get their recommended choice after 5, 10 or 15 minutes, and approvals follow the Heal, Heal and decide or Everything tier you pick.
- **Hard limits stay yours:** pushing, merging, releasing, deleting outside the project and posting publicly are each a switch that is off until you turn it on, and sign-ins, 2FA and payments are always declined.
- **A supervisor agent wakes only for judgment calls,** in an Autopilot project in your sidebar where you can read why it did each thing, and every decision is in the Log at the bottom of Settings > Autopilot.
- **Pick which sessions it covers:** every session, the projects you pick, or the sessions you pick; each chat's Autopilot pill takes that session out or puts it back.

### 🤖 GBots

- **GBots are long-lived bots on your own Claude Code or Codex** that can start, message and steer agent sessions on any of your computers. Turn them on in Settings > Extensions, under Planning and automation (off by default; macOS and Linux).
- **Make a bot from the Bots space** with a name, Claude Code or Codex, and its instructions; each conversation opens in the chat like any session, on the phone too.
- **Bots run on the Claude and Codex accounts in Settings > Accounts,** so a bot moves to another account when one reaches its limit, and the sessions a bot starts show in your sidebar with a card naming the bot.

### 🎙️ Dictation

- **Hex is now a Dictate engine:** pick Hex in Settings > Voice to transcribe with Hex 3, the free local dictation app (macOS on Apple silicon, Windows and Linux), and your recording never leaves the computer. Install Hex installs it for you, and the phone can pick it per computer.

### 🧭 Coordinators

- **Make a connected computer's session a coordinator** from the sidebar's Advanced > Make Coordinator, or with `ghostex coordinator promote --computer <name>`.
- **A thread on another computer is watched like one here:** it is nudged after 8 minutes with no new output and reported finished from its transcript, so it never sits at "Working" with no report.
- **DeepSeek Harness can run a coordinator,** on the desktop and the phone (#480).
- **A thread's and a coordinator's agent start with `GHOSTEX_COORDINATOR_ROLE`** in their environment, so a launch wrapper can tell them apart, for example to start threads with fewer MCP servers (#463).
- **The board's Moving group is now called In progress.**

### 🔄 Sync

- **Accounts, Agents and Skills can sync between your paired computers** (Settings > Sync, each off by default): the Claude and Codex account list without the logins, which agents are on with their commands and order, and your own skills in `~/.agents/skills`.

### 🖍️ Browser and Files

- **Annotate captures a picture of each spot you pick,** and Send puts your notes and their pictures into the agent session you last clicked: its chat box, its terminal, or the clipboard. HTML files in the Files view get the same.
- **A file link in a remote chat opens in Files** for any file in the project, and a text file outside it (an agent's log, say) opens read-only (#462).
- **The Files page's fonts load again,** and a drawing opened during a project switch no longer shows "Files request timed out."

### 📱 On the phone

- **iPhone: a Live Activity lists your working and waiting agents** on the Lock Screen and in the Dynamic Island, and tapping a question row opens its question card, thanks to @cagatay-io.
- **iPhone: small, medium and large Home Screen widgets** show the agents that are working or waiting, thanks to @cagatay-io.
- **iPhone Duo: two panes side by side** (sessions, chat, Web Preview, Files, Git Changes, Agents, Usage and Attention), a wall of session tiles, the sessions waiting for you folded above the list, and a laptop mode that keeps everything off the fold, thanks to @cagatay-io.
- **The phone gets the desktop's theme presets and colour controls,** terminal palettes for every terminal, and Ghostty theme file import, thanks to @cagatay-io.
- **Files is a browser of the whole project** with search, a type filter, previews, Copy full path, Share and Add to session context, thanks to @cagatay-io.
- **iPhone: a movable command pad** with nine keys, an Upload key and its own text editor, thanks to @cagatay-io.
- **An attention list and agent notifications on the phone,** including a red "not sent" row for a message the computer couldn't send, thanks to @cagatay-io.
- **Actions… lists the computer's Global Actions** after the project's, also from a Unified session's long-press menu, thanks to @cagatay-io.
- **The chat shows held messages with a Pick model button,** OMP's advisor notes, and a bottom sheet closes when you drag its grabber down, thanks to @cagatay-io.
- **Edit machine shows whether an Easy Connect link is direct or relayed** beside "connected now".
- **A pasted image is one chip in the phone's chat box,** as on the computer, and tapping anywhere on a switch row toggles it.
- **Settings › Licences lists the third-party notices,** and text keeps its contrast across the phone's screens, thanks to @cagatay-io.
- **Android: a terminal fling no longer crashes the app** when the session reconnects mid-scroll (#477).

### 🔔 Notifications

- **Alert me for: Needs you only** (Settings > Notifications) plays the sound and shows the notification only when an agent asks you something, waits for approval, or ends with a Blocked or Needs you section (on the phone too), thanks to @gittyforthehub.
- **A failed agent run is its own red row** in the Notifications bell, thanks to @cagatay-io.
- **An open question card counts as a question** in the sidebar, thanks to @cagatay-io.

### 🎨 Look and feel

- **Twenty theme presets** in Settings > Interface > Presets (Catppuccin, Dracula, Solarized, Tokyo Night, Nord, Kanagawa, Everforest and Gruvbox Material) set the whole app, chat and terminals to a theme in one click, with light-mode Full colour, thanks to @cagatay-io.
- **macOS: the floating sidebar shows the window's traffic lights** while the sidebar is hidden, thanks to @zxcvbinz.
- **A switch row toggles from a click anywhere on it,** not only on the switch.
- **Pinned order (Manual or Most recently updated) is also in both sidebars' Sort & Filter menu,** and pinned sessions can be dragged again when Pinned mixes several projects.
- **The tool card's stacked icons follow the theme** on window glass instead of drawing solid black or white circles.

### 🌐 Remote computers and Cloud Boxes

- **A computer without the agents' hooks still shows sessions going from working to finished:** Ghostex follows Claude Code, Codex and OpenCode from their own files, and `ghostex settings set` works on a computer that runs only Ghostex's server (#475).
- **Session resume hooks reach a computer that runs only Ghostex's server,** from Settings > Agents with that computer picked or `ghostex agent-hooks install --all --computer <name>` (#431).
- **Setting up a Mac that runs the Ghostex app as a remote computer keeps the app's own server running** (#476).
- **Cloud Boxes on Instabox's free plan start,** a failed box never blocks the next one, and Claude and Codex logins reach boxes again.
- **Instabox boxes run as their own user,** with your logins and secrets in a private folder only that user can read (#433).

### 🪟 Windows

- **Windows: Ghostex uses Codex's and Claude Code's own folders** when a global HOME is set (Git Bash, MSYS), so hooks, folder trust, logins and transcripts land where the agents read them. If you have a global HOME, press Install hooks once in Settings > Agents after updating (#458).
- **Windows: starting from Git Bash no longer fails** while unpacking the VS Code view.

### 🩹 Fixes and polish

- **Fast Computer & Browser Use installs from GitHub** when cua.ai does not answer, on Mac, Linux and Windows.
- **Ask Ghostex opens its chat within about a second** instead of waiting on the skill install.
- **A Claude question with previews is answered from the chat,** and a message you send while a question is open waits for your answer (#479).
- **A dialog card whose answer was refused can be dismissed,** and a Codex dialog card's pick is no longer refused when Codex only redrew the dialog (#458).
- **Codex's hook trust matches what Codex 0.167 reads** (#458).
- **A resume the agent can't find is never retried forever:** OMP starts fresh with your held message, and Claude and Codex mark it Not sent with Retry (#456).
- **The not-moving watch leaves a session with an open question or approval alone** (#459).
- **Projects that share a git remote on one computer stay separate** in the merged sidebar, while two clones of one repository still merge (#461).
- **A custom agent that runs `wally codex` or `wally claude-code` keeps its own login,** thanks to @sanchitmonga22 (#478).
- **Pi on Linux gets its chat** when only your shell's startup puts it on PATH (nvm, fnm, bun, pnpm), and a Pi or OMP chat that can't see its conversation says why and offers Install and restart.
- **OMP: inline approvals answer through the permission picker,** Allow answers only its own card, subagent rows open their transcript, and approvals and questions notify, thanks to @cagatay-io.
- **macOS: a dead key followed by a consonant no longer types a second apostrophe** (U.S. International), thanks to @sebastianarena.
- **A pill strip menu opens under its pill** wherever the chat window stands, thanks to @cagatay-io.
- **OpenCode no longer sits at "Waiting…" in Updates,** or offers an update mise won't install.
- **`zmx` in a Ghostex session runs Ghostex's own zmx first.**
- **The Gemini usage meter stacks its 5h and 7d on two lines** like Claude and Codex.
- **A question tag answered on any copy is answered on every copy.**
- **A new session in another project opens in Chat right away,** and a Codex boot no longer swallows a new chat's draft.

## 10.49.0 - 2026-11-06

**Ghostex 10.49.0 is out.** A long chat no longer slows the app down, worktree sessions show under their project, coordinators get a How to use pill and a board you can click, tag and drag, Ghostex pages, forms and visuals get their names, Windows installs from PowerShell, and Ghostty 1.4, VS Code 1.145 and a newer GPUI arrive under the hood.

### ⚡ Faster and lighter

- **A long chat no longer keeps the app busy:** a chat rebuilt its whole transcript whenever the sidebar's order changed, which used close to a full CPU core on a long chat and made a pasted image take seconds to appear; it now rebuilds only what changed.
- **GPUI, GPUI Kit and Zed's renderer are updated,** with fewer redundant redraws, a fix for a Windows startup stall, Zed's drag cursor fix and colour emoji on Windows.

### 🧭 Coordinators

- **A How to use pill in every coordinator chat** opens the tips for working with a coordinator, each in its own card with a line you can click to put in the chat box; tick Don't show again to hide it everywhere.
- **Clicking a board card opens it in place** with its whole title, latest line and links; ⌥-click or its Mention button puts it in the chat box.
- **Right-click a board card (or its ⋯) for Open, Mention in chat, Tags, Mark done and Remove,** in the same menu style as the sessions sidebar.
- **Board cards take the same tags as sidebar sessions,** and move between groups by drag and drop.
- **A new On hold group** holds work waiting on something outside, while Blocked now means it needs you right away; a thread still not moving after Ghostex's nudge lands there by itself.
- **Blocked has its own pill** next to the ? pill, and the Board pill shows only Needs you and Moving.
- **Approving a thread's prompt from its card in the coordinator's chat works again;** it had been refused with "That session is not one of this coordinator's threads."
- **The In progress heading in a handover is amber,** matching the board's Moving group.

### 💬 Chat

- **The things agents show in the chat have names:** a Ghostex page (gx page) is an HTML page an agent publishes, a Ghostex form (gx form) is a question form or one-click answers, and Ghostex visuals (gx visuals) are charts and tables. Ask for them by name; the old words still work.
- **A Ghostex page opened from its HTML file shows styled,** from Files, a file link in the chat, Open in browser or the phone, instead of as plain HTML.
- **A message you send while the agent works shows once,** not twice, when Ghostex adds a note to it.
- **A picture you pasted yourself stays out of a closed fold's thumbnails;** the row that read it still shows it when the fold is open.

### 🗂️ Sidebar and projects

- **Worktree sessions show in their project:** a session in a worktree is listed under its repository's project with its branch, instead of as a separate project (Settings > Sidebar & Sessions > Advanced, on by default).
- **The Unified sidebar's project header lists its computers in its tooltip** instead of showing computer pills.
- **The Working shelf is now called Moving,** and the Links panel uses the same light menu surface as the rest of the sidebar.

### ⬆️ Updates and installing

- **The top bar's Updates menu shows progress:** an item you click updates in place with a spinner, the button spins while any update runs, and a failed update turns it red with a reason on hover until you dismiss it.
- **Windows: install from PowerShell** with `irm https://ghostex.dev/install.ps1 | iex`, which checks the installer against GitHub's checksum and skips the browser's SmartScreen warning.

### 🌐 Remote computers

- **Easy Connect can use Ghostex's own relay** (Settings > Remote > Easy Connect > Relay), with Tailscale's public relays as the fallback; computers keep their current address, so no phone has to pair again.

### 🖥️ Terminal and Code view

- **Ghostty 1.4** under the terminals, built with Zig 0.17.1, with the session daemon on the same Ghostty.
- **The Code view runs VS Code 1.145.0** (code-server 4.145.0).
- **Windows: Claude Swap updates to 0.29.0.**

## 10.48.0 - 2026-11-06

**Ghostex 10.48.0 is out.** One Projects list across all your computers with shared Spaces and settings sync, a Settings > Updates page for the app and every agent, a simpler Accounts page with Cursor, Gemini and Copilot usage, a local Dictate engine, chats for Pi, OMP and OpenCode that no longer drive the terminal, coordinators that heal stuck threads, and one Interface scale.

### 🗂️ One sidebar across your computers

- **One Projects list across all connected computers:** a project on several computers (same Git remote, else the same folder name) is one entry with every copy's sessions mixed, other computers' cards named, and actions run on the computer you used last. Turn on Separate by machine in Settings > Sidebar & Sessions to bring back the computer tabs.
- **Spaces and project groups are shared by every connected computer** in the one list, and the Unified sidebar shows the active Space's sessions from all of them.
- **Each computer has a two-letter short name** (set in Settings > Remote), shown in the sidebar's computer pills and after the branch on a Unified card.
- **Every Unified card is two rows,** with the computer after the branch; drag pinned cards to put them in your own order, and project groups fold with an animation.
- **Delete Worktree in the Unified sidebar:** a project header's right-click lists its worktrees, and a worktree's card has its own Delete Worktree.
- **The Unified sidebar's hover buttons follow the pointer from card to card,** and a closed pinned, favorite or tagged session leaves its group instead of staying as a row whose × does nothing (#435), thanks to @roypadina.

### 🔄 Settings sync

- **Paired computers can sync Spaces, project groups, Appearance, Agent defaults, Sounds and notifications, Keybindings and Coordinator settings,** each behind its own switch in Settings > Sync (off by default, except Spaces). The newest edit wins, deletions carry everywhere, and it goes over your existing Easy Connect or Tailscale links, never through a server. Secrets never sync.
- **A phone can join settings sync** and shows as Phone in Settings > Sync.

### ⬆️ Updates

- **Settings > Updates lists everything this computer uses that has an update:** the app, agent CLIs, Claude and Codex Swap, cua-driver, SpaceO, extensions, remote computers, the VS Code view and CEF, with Update all (the app last), a per-card Auto-update switch and a counted badge in the top bar. Updated agents restart into the same chat when idle.
- **Gemini installed with npm from mise's Node updates through mise** instead of being refused as a manual install.

### 👤 Accounts

- **Settings > Accounts has one Add account flow:** pick a provider, the browser opens, and you land on the new account, with its usage pinned in the sidebar. A Use this account menu picks Automatically, Only when I pick it, or Paused.
- **Cursor, Gemini and Copilot usage** show in Settings, the sidebar meters and the phone.
- **A chat's account switcher lists only that agent's accounts,** and notices name an account by its nickname or email, never "Account 5".

### 🤖 Agents

- **Pi and OMP chats send, switch model and thinking, stop and rename through Ghostex's extension inside the agent** instead of typing into the terminal, and a model pick confirms even when an extension like pi-footer replaces the footer (#423).
- **An OpenCode chat works without opening its terminal** (#418), and OpenCode conversations started outside Ghostex show under Quick Access > Sessions (#426).
- **OMP chats show background jobs, agent messages and advisor notes as rows and cards** (#444), get the Subagents pill, and read OMP's symbol presets in model picks and questions (#442), thanks to @cagatay-io.
- **Hermes chats stop, pick model and effort, rename and answer questions through Hermes's gateway.**
- **DeepSeek Harness gets a Ghostex plugin** for its chat.
- **Cursor sessions start reliably** with zen mode and oh-my-zsh prompts, and pin only real model ids (#422).
- **Claude Code's Context details can show an Agent row** with the session's --agent name.

### 🧭 Coordinators

- **A thread that shows no new output for 8 minutes is nudged and its coordinator told,** every 8 minutes until it moves; if it still doesn't, it gets a red dot, a Not moving board chip, a notification and its own sound (#427).
- **A session whose terminal process dies under a running agent restarts on its own** on the same conversation and tells its coordinator once.
- **The board shows each thread's live state** (working, waiting on a job, stopped mid-task, idle), and a parked thread whose background job finished is nudged after 10 minutes.
- **A thread's approval prompts show live in the coordinator's chat,** in an Approvals pill and on the board, answered only by your click.
- **The Board pill sits before Resources,** its Needs you count leaves out questions the ? pill already counts, and a card about a question moves to Done once it's answered.
- **Typing "Q12: yes" in the chat box answers that question everywhere,** the same as clicking its answer.

### 💬 Chat

- **A tool row that reads a picture shows it as a small thumbnail** on the row's right; click it to open the viewer.
- **Messages held by a failed model change explain why** and offer Pick model (#445), and "finished" attention is told apart from "needs input" (#446), thanks to @cagatay-io.
- **A send that finds the terminal service missing waits and goes out by itself** once it's back, and a failed send's note wraps under its own message.
- **Notices and errors are in plain words,** with the raw text behind Copy details.
- **The Tasks pill opens Session details.**

### 🎙️ Voice

- **Dictate has a local speech engine** (Parakeet v3, Whisper turbo and base) that runs on your computer's CPU, with a per-computer engine choice (Local, OpenAI, xAI), a dictionary, filler removal and AI polish.
- **Settings > Voice on the desktop** sets Dictate's engine, model downloads, language, hotkeys and microphone, and the phone sets each paired computer's in its own Settings > Voice.

### ⚙️ Settings and projects

- **One Interface scale for the sidebar, chat, Files and terminal text,** with Scale areas separately for per-area sliders (#425).
- **A Default projects folder,** and Add Project's New project folder opens a small form (name, folder, Space, group, what starts) filled in from where you are (#419).
- **When your computer starts** (Settings > Power & Sleep) can start Ghostex's server at login, also open the app, and resume agent sessions that were running when the computer shut down.
- **A handoff carries the files its transcript points to** (pasted images, files the agent saved elsewhere), even to another computer.
- **Files shows open files as tabs by default,** and onboarding's Workspace panel has a Spaces switch.
- **macOS: an optional Arc-style frame around the work area** (#430), thanks to @zxcvbinz.
- **Searching Settings for "code editor" finds the VS Code settings,** and the Extensions page has one search.

### 🖥️ Terminal

- **Switching a busy chat to its terminal no longer replays its whole history:** a viewer that falls far behind skips to one fresh screen, so remote sessions catch up in seconds (#429).
- **Wide characters such as CJK select and copy whole** (#453), thanks to @bet4it.

### 🐧 Linux and Windows

- **Linux: X11 follows Xfce's Window Scaling,** so Ghostex draws at the desktop's scale (#413).
- **Linux: Copy Image puts the picture on the clipboard** on X11 and Wayland (#420).
- **Linux: app dialogs, menus and toasts move with their window on X11,** and the narrow Files pane slides in properly.
- **Windows: a session whose host died restarts when you open it** instead of staying stuck.

### 📱 On the phone

- **The phone answers a thread's approval prompts relayed through its coordinator.**
- **The Tailscale notice shows only when the computer can't be reached,** has a close button that remembers, and a Tailscale reminder switch in Settings > Connection (#439).
- **Account usage columns, global quick actions and plain-word errors on the phone** (#441, #449), thanks to @cagatay-io.

### 🎫 Work mode

- **Create a ticket with a workspace's ticket command** from `ghostex issues create-ticket`, once and never twice (#434), **start work on a ticket command's ticket** from the Work page, `ghostex issues start` or the cloud (#428), and clear a stale ticket command's links with `--ticket <id>:none` (#421), thanks to @lardissone.
- **A Terminal Action's command runs when its new session starts** (#440), thanks to @cagatay-io.

### 🔒 Security

- **Each paired phone gets its own revocable token,** and Easy Connect can admit only paired devices.
- **Links that open another app, runnable files and ghostex://terminal commands ask first.**
- **Ghostex's data folders are private to your account,** and the server's token is sent only to your own account's listener.
- **Extensions get only what you approved,** CEF's DevTools port stays closed outside debugging mode, and background jobs (commit messages, titles, Catch me up) run read-only.

### 🩹 Fixes and polish

- **Settings repaints when the theme changes** (#451), **a remote terminal image paste asks the right computer** (#450), and **an answered question card no longer flashes on reopen** (#448), thanks to @cagatay-io.
- **Pairing a phone again replaces its earlier entry** instead of listing it twice.
- **The Install guide finds an agent installed in its installer's own folder** before it's on PATH.

## 10.47.0 - 2026-11-05

**Ghostex 10.47.0 is out.** Ghostex runs much lighter in the background on Windows and macOS, coordinators get a work board, agents' questions take one-click answers, the iPhone gets Voice mode, and the Unified sidebar, the new session picker and the new chat's tray are easier to use.

### ⚡ Faster and lighter

- **Windows: the Ghostex server uses far less CPU in the background,** from 2 to 3.6 cores down to about 0.13 on a busy computer with several sessions.
- **Windows: reading a terminal no longer starts a helper program each time,** and background helpers no longer open a hidden console window of their own.
- **Windows: Git is asked about a project again only after its files change,** for session status and diff counts, and the status line runs your command without extra launchers.
- **macOS: the Ghostex server reads running sessions and saved logins itself** instead of starting a helper program several times a second, and finds agent CLIs without starting a login shell.
- **Git answers are kept until the folder's files change,** so idle projects no longer run Git every few seconds.
- **Ghostex starts far fewer GitHub CLI calls** for Claude cloud sessions, session links and branch pull request badges.
- **A damaged line in an agent's transcript no longer makes Ghostex read the whole transcript again,** and scrolling back through a long chat's history reads only what it hasn't read yet.
- **The Unified sidebar redraws once a second instead of 30 times while agents work,** with the classic sidebar's steady status dots.
- **macOS: the Ghostex server raises its open-file limit,** so busy computers no longer fail sends and reads with "Too many open files".

### 🧭 Coordinators

- **A coordinator chat has a work board:** its lines of work grouped To do, Needs you, Blocked, Moving, Done and Backlog, placed from its threads, questions and pull request checks; open it from the Board pill above the chat box as a side list or a full overlay, and on the phone as a sheet.
- **Board cards say what to do:** a Needs you card offers one-click answers or Answer and Approve in the thread, Done folds into a slim rail, and × twice moves a card to Removed.
- **Clicking a board card puts it in the chat box as a pill,** and clicking that pill in a sent message opens the board at the card.
- **A coordinator's threads on other computers show in its Workers list and under it in the sidebar** with the computer's name, and open on their own computer.
- **A worker waiting for approval shows a red tag and a red dot in the Workers list.**

### 💬 Chat

- **Answer an agent's question with one click:** answer choices in its reply show as buttons under the question, and picking another one corrects the answer you sent.
- **The new chat's tray is one breadcrumb** (project › computer › where › branch) that centres or wraps onto two aligned rows when narrow, with ⌥O, ⌥M, ⌥W and ⌥B to change each part.
- **A Saved draft pill replaces the "Another saved draft is available" row:** it sits at the start of the pill strip, and clicking it previews the draft with Dismiss and Use draft.
- **The + mention menu lists sessions on your connected computers** with their computer and project, and a mention pill for one opens it on its own computer.
- **When the Ghostex server restarts, the chat waits quietly and carries on;** only a real outage shows "Couldn't reach Ghostex. It may be restarting." with Retry.
- **Links in questions show their words with a dotted underline** in the text colour, also in the answered card, the ? list and Resources.
- **Every pill shows its status the same way,** as small coloured dots with counts after its label, with no corner dots.
- **The working bar and tool rows never show a tool's raw JSON;** an unknown tool shows its name in words.
- **Marked handovers gain Comms, Held for release and Suggestions sections,** and what needs you (Read this, Blocked, Suggestions, Needs you) always comes last.
- **The floating Ghostex button's panel, count tray and docked tab are frosted glass** when Glass is on.

### 🗂️ Sidebar and new sessions

- **Unified cards say Untracked for folders without Git,** always keep three rows, and show the links card when you hover.
- **The Unified sidebar hides a disconnected computer's cards until it reconnects,** and leaves a coordinator's workers out, with a crew count on the coordinator's card instead.
- **Right-click a Unified project header for the project menu, and drag a card into the main area** to split or open it, like a Project sidebar row.
- **Reveal Active Session opens the Working shelf, project group or filter that hides the card** and flashes it, and a thin divider sets Drafts apart from the sessions below.
- **The new session picker shows computers under the project name,** search starts a session in a found project, projects with the same name merge one way, and Cloud Box shows only once it is set up.

### 📱 On the phone

- **iPhone: Voice mode is here** (#412): talk with an agent in a call that the lock screen, the Dynamic Island and the green call pill show with Mute and End, and in a push-to-talk call a Live Activity on the lock screen gives you Talk and Send with the phone locked; it uses Bluetooth or CarPlay when connected and offers to hold the conversation when a phone call comes in.
- **iPhone: screens with a header no longer crash on iOS 27.0.**
- **The phone gets the coordinator board, one-click answers, the Saved draft pill, mentions of remote sessions and the quiet reconnect line.**

### 📄 Pages

- **Text you type in a page is never lost,** even when you quit Ghostex, reload the page or the Ghostex server restarts.
- **Tooltips inside pages are frosted glass** instead of solid black or white.
- **The page window stops at its ends instead of showing grey when you scroll past them,** and blurs the wallpaper by the same amount every time.

### 🎫 Work mode

- **A workspace's ticket command can be its primary tracker,** with its open tickets on the Work list, picked with `ghostex issues tracker <id>`, thanks to @lardissone (#411).
- **Link a session to a ticket command's tickets by hand** with `ghostex link-session --ticket`, or Link to on the Work page, thanks to @lardissone (#414).

### 🩹 Fixes and polish

- **macOS: dead keys compose in terminal panes** with layouts such as U.S. International, thanks to @sebastianarena (#417).
- **Windows: switching accounts works in a forked Claude session,** thanks to @DaveW001 (#415).
- **Create Linear Ticket… shows only where Linear applies,** when the workspace picked Linear or a project or workspace Linear key is set.
- **Opening a worker on another computer connects that computer first** if only its saved copy is known.
- **A connected workspace's GitHub sign-in counts only when it holds a token,** and Settings says when its sign-in needs redoing.
- **The Ghostex server ends session keepers left behind by a deleted Ghostex server** when it starts.
- **Resources' row buttons line up,** so orphaned rows' × sits under the session rows' ×.

## 10.46.0 - 2026-11-04

**Ghostex 10.46.0 is out.** macOS keeps Ghostex's permissions across updates, pages open in a cleaner window that remembers where you left it, and fixes for Claude account sign-in, OpenCode and chat sends.

### 🍎 macOS

- **macOS keeps Ghostex's permissions across updates.** The background server and the session keeper now run as the signed "Ghostex Server" and "Ghostex Sessions" apps from one fixed folder, so Local Network, Files and Folders and other grants stay after each update, and old release folders are cleaned up. macOS asks for these permissions once more after this update; after that you can remove the old gxserver and zmx rows in Privacy & Security.
- **A Ghostex server installed on another Mac keeps the same place across upgrades,** so that Mac stops asking for its permissions again after each update.

### 📄 Pages

- **The page window shows your blurred wallpaper and has no title bar.** Round Close and Open in browser buttons float in its top-right corner, and you can move and resize the window; the next page opens where you left the last one.
- **Pages use a neutral glass tint and neutral picks.**
- **Every question page ends with an "Anything else?" box** that takes text and pasted images.
- **Links in question forms and question pages open on click,** and agents link what they ask about.

### 💬 Chat

- **The Subagents menu shows Done for finished subagents** instead of Idle, and counts them.
- **The Stop button in dark mode is see-through with a thin border,** like the buttons beside it, on the computer and the phone.

### 🧭 Sidebar and coordinators

- **The Claude button moved to the bottom bar, right of Commands,** and shows in the header's top row while Claude is open so you close it from the same spot. The view picker no longer lists Claude.
- **Coordinators can start a Claude or Codex thread on a saved account** with `ghostex coordinator start-thread --account <number|email>`; an account that needs sign-in is refused before anything starts.

### 🎫 Work mode

- **Ticket commands are checked again every hour and run less often:** a ticket is read again after two minutes, sooner while it reports pull requests, thanks to @lardissone (#409).
- **A project row follows its ticket command's name,** thanks to @lardissone (#404).

### 🩹 Fixes and polish

- **Signing in to a Claude account no longer breaks account actions and chat sends until the Ghostex server restarts,** thanks to @zxcvbinz (#410).
- **OpenCode no longer stays on "Cogitating" after its turn ends,** thanks to @DaveW001 (#403).
- **Chat sends work while Claude Code's /ide is connected** (#406).
- **When Git can't be read on a connected computer, Ghostex retries quietly first,** and the warning names the computer and the reason, thanks to @greggh (#405).
- **Windows: threads on the default Claude account start signed in** even when the computer's default Claude login is signed out, and a thread whose chat a crash emptied shows as waiting with a clear message.
- **A build-only release run no longer publishes the code-server component,** for people who build Ghostex themselves, thanks to @soarkit (#408).

## 10.45.0 - 2026-11-03

**Ghostex 10.45.0 is out.** Start a new session in any project on any computer from one picker, connect your own ticket tracker to Work mode, use Voice mode with sessions on your other computers, and hand over only the last few turns of a conversation.

### ✨ New sessions

- **Start a new session anywhere.** The New Thread picker (Cmd+N) names the project it starts in on its top row: click it or press Cmd+N again to pick any project on any computer, with your recent projects first. A project on several computers shows them as chips on its row, starting on the one you used last for it, thanks to @sebastianarena (#359).
- **The "+" on a project in the Unified filter and on a project group header opens the New Thread picker on that project,** and a project the filter hides joins the filter when you start a session there.
- **On the phone, the agent menu that starts a session shows its project on top** (tap it to pick any project) and a row of computer chips.

### 🎫 Work mode

- **Connect your own ticket tracker with a ticket command.** Set it with `ghostex issues source set <path>`, store its credentials with `ghostex issues source credential <name>` from stdin (secrets need at least 3 characters), and a session whose branch names one of its tickets shows it on its card and in its links with its title and state. Workspaces connected to a team can't use one, thanks to @lardissone (#396, #402).

### 🎙️ Voice mode

- **Voice mode works with sessions on your connected computers.** It can read them, send them prompts, answer their questions and approvals, stop them, show them and start agents in that computer's projects. A computer whose Agent access is off stays out of reach, and Voice mode tells you why.

### 🤝 Handoff

- **Hand over only the last turns of a conversation.** The History slider in Handoff picks how many recent turns go over (20 by default, remembered), with your earlier prompts listed, or turn on Whole conversation to send everything. On the computer, the web and the phone.

### 🩹 Fixes and polish

- **Clicking a notification switches the sidebar to the session's computer,** and so do the menu bar, Quick Access, the status item, `ghostex focus` and Voice mode when they open a session on another computer, thanks to @lardissone (#401).
- **Install another agent shows Installing, then Installed,** or the error with Retry.
- **Line numbers in Files are no longer cut off** on documents with 1,000 lines or more.
- **The built-in browser updates to Chromium 156.**
- **Linux: Ctrl+G opens Ghostex's prompt editor instead of vi, so the chat no longer gets stuck behind an editor,** and the false "zmx daemon is not running" alarm is gone, thanks to @isfix (#400).
- **Linux: Ghostex ships one copy of its keyring library,** thanks to @bet4it (#399).

## 10.44.0 - 2026-11-03

**Ghostex 10.44.0 is out.** Agents on two connected computers can run sessions on each other, closing a coordinator or a busy agent asks first, Cloud Boxes is on for everyone with Instabox and Boat, agents can ask you privately for a password or key, Ghostex cleans up its old files by itself, and chat cards say what happened in plain words.

### 🌐 Remote computers

- **Agents control sessions on a connected computer, both ways.** A coordinator can start threads on another computer and get their reports, and that computer's agents can start, message, read, sleep, wake and close sessions on this one while the connection is up. Turn Agent access off in the machine's Edit dialog to stop it. Both computers need Ghostex 10.44 or later.
- **The floating button's panel lists each remote machine,** with its agents when it's connected and a Connect row when it isn't, and the floating button and menu bar count only this computer and computers connected right now.
- **The pairing QR stays hidden until you click it,** and Copy as text sits right under it.
- **Easy Connect keeps working on the computer that hosts it,** so paired phones keep its address.
- **Linux: every package includes tailcat,** so Easy Connect and Cloud Boxes work without installing it yourself.

### 🧭 Coordinators

- **Closing a coordinator or a busy agent asks first,** naming what closes, from every way to close a session. A coordinator closes its open threads with it, and restoring it from Previous Sessions brings them back under it.
- **OpenCode coordinators start on the model and effort you choose,** with a search field for long model lists.
- **The New Coordinator dialog's agent list closes when you pick one,** and Model and Effort appear for every agent that takes them, thanks to @OliverJEvans (#395).

### ☁️ Cloud Boxes

- **Cloud Boxes is on by default on every computer,** Windows included. Run a new chat on an Instabox or Boat machine: pick Cloud Box beside This folder in the new chat, choose a snapshot, provider and size with its price, and the chat opens on the box once it boots.
- **Each box session gets its own branch,** Pull branch brings it home as a worktree project, and pictures in the first message go with it.
- **Box sessions show in their project in the sidebar** with a cloud badge, a stopped box's chat still opens, and sending a message wakes it.
- **The box chip in the header** shows the box's state, time and cost, with its terminal, snapshots, Open PR and Stop. Settings > Cloud Boxes sets providers, spending, timers and agent logins.

### 🤖 Agents

- **Agents learn what Ghostex can do from a short note** (pages, question forms, charts, its own browser, other agents), read the details from `ghostex agent-guide` and can ask Ghostex Help with `ghostex help ask`. Turn it off in Settings > Chat > Tell agents about Ghostex.
- **Agents ask which browser you prefer for previews** once, Ghostex's own browser or your usual one, and remember the answer.
- **Agents can ask you for a password, key or token privately.** A private card on the computer and the phone takes it, and it never goes into the chat. Settings > Secrets adds 1Password accounts to read keys from.
- **New accounts show in the sidebar,** and the accounts area starts pinned until you unpin it.

### 💬 Chat

- **Chat cards say what happened in plain words,** with the agent's raw lines behind Details, retry buttons on their own row, and accounts named by email unless you hide it.
- **The API error card says Ghostex keeps retrying** only while another try is coming.
- **Question cards and pages use a quiet Recommended mark,** and chat pages follow the window's wallpaper tint live with a darker dark mode.
- **A mentioned session shows its full title** in the chat box.
- **Search by Prompt's toolbar fits its window,** switching to icons or a … menu so the search field is never cut off.

### 📱 On the phone

- **Reply quotes the words you selected** when you select part of a message and pick Reply.
- **Android: Scan code reads the computer's pairing QR again,** with a coarser QR phones read easily from a screen, thanks to @knigaperevodchik (#394).
- **Android: the terminal no longer crashes** when its history shrinks while you're scrolled up (#398).
- **The Saved prompts sheet loads once** instead of flashing while the agent works, and the paste sheet points at Copy as text under the QR.

### 🩹 Fixes and polish

- **Ghostex deletes its own old files once a day:** old screenshots, logs, crash reports, backups, published pages, unread Codex copies and long-closed sessions, keeping pinned and favorite sessions and anything you pasted. Diagnostic log areas stop after 3 days at most.
- **The Environment card in Session details shows the session's RAM.**
- **Dialogs inside Settings use your theme's raised surface** instead of black.
- **macOS: Caps Lock types capitals in terminals.**
- **Windows: Antigravity's background checks no longer pop up a terminal window,** thanks to @DaveW001 (#397).
- **A forked session stays in Previous Sessions** when it kept working after the fork.

## 10.43.0 - 2026-11-02

**Ghostex 10.43.0 is out.** Side chats, thumbnails of the pictures an agent opens, one view choice of Summary, Normal or Detailed, an OpenCode tab in every model picker with a see-through OpenCode theme, zoom for files, and a calmer chat while agents stream.

### 💬 Chat

- **Side chats fork the session and open beside it.** Side chat in the chat box (or `/btw <question>`) starts a side conversation that knows the chat so far, runs in the same folder in ask-before-edits, and opens as a side panel tab; the main chat's Side chats pill lists them, with Bring back and Delete.
- **Pictures an agent opens show as thumbnails.** When Claude, Codex, OpenCode or Gemini reads an image from disk, its row shows the picture, and a folded turn keeps its pictures inside its card in one row that scrolls sideways, with an "N images" count. Click one to open it large. A picture you already pasted isn't shown twice.
- **The chat's view is one of Summary, Normal or Detailed.** Simple is now called Normal, Verbose is gone (chats on it open Detailed), turning Summary off always goes back to Normal, and a "Summary view" or "Detailed view" chip at the top of the chat box has an X back to Normal. Default to Detailed view is in Settings > Advanced.
- **While an agent works, its steps fold like Claude's.** A running thought folds the calls it made behind "N tool calls", for every agent, and OpenCode's and Codex's many short thoughts join into one Thought row.
- **The chat holds still while an agent streams.** A form field you're typing in no longer slides under the caret, and a chat you scrolled up stays where you left it, thanks to @suatkocar.
- **Answered forms stay answered,** thanks to @suatkocar: an old answer no longer comes back as "Sending to the agent…", the ? pill counts only questions really waiting, Go to chat reaches an early form in a long turn, and a queued form reads Queued.
- **A Stashed pill above the chat box** shows how many prompts this chat has stashed; click it to open just those.
- **The scroll marks on the chat's right edge** show only messages you typed, not form answers or messages from other agents.
- **The new chat's project and worktree bar** hides as soon as you send the first message.
- **Message from and Message to cards** lose their Go to session button: click the session's name instead, which now works for every card.
- **The question popup** takes the chat's colours and fits the whole form.
- **The menus above the chat box** (Resources, Workers, Links and the others) use the same lighter frosted glass as the sidebar's menus.
- **The voice agent panel is frosted glass** like the Notifications menu, with its controls in the header and your conversation on the same glass.
- **Slash commands look like the rest of the chat:** a command such as `/rename` shows as your own message, and its output as a quiet note under it, for every agent.
- **Paste pictures into question notes,** in chat forms and question pages; they show as Image pills and reach the agent with your answers.
- **Question pages get a softer look:** frosted glass cards over your own wallpaper or custom picture on macOS (a soft dusk or dawn elsewhere), and options side by side with a Pick button.
- **Page cards show a preview before you open them,** and the preview shows the page's real top.

### 🤖 Agents

- **Every model picker has an OpenCode tab** with the models your OpenCode can use; picking one in a new chat hands it to OpenCode, thanks to @DaveW001 (#390).
- **OpenCode gets a see-through Ghostex theme,** so the window shows behind it like Claude Code and Codex. It's used only when you haven't picked an OpenCode theme yourself.
- **OpenCode's own session name shows in the sidebar,** and a name you gave it in Ghostex wins, thanks to @DaveW001 (#392).
- **The model picker gets a search field** when an agent has more than 6 models, and starred models sit on top in alphabetical order.
- **Install hooks repairs a damaged OpenCode settings file** and says why an install failed: the other computer's error, a timeout, an older Ghostex there, or the agent that didn't install.
- **Coordinator threads can start on OMP, Copilot, Grok Build, Hermes, Cursor and Gemini** with a chosen model, and effort where the agent has it.
- **Codex's footer is read when it says "Fast"** with a capital F, so its model and effort no longer go missing, thanks to @suatkocar.

### 🧭 Coordinators

- **Handing off a coordinator keeps it a coordinator,** with its Goal and Standing instructions, locally and to another computer, thanks to @diocata (#383).
- **A coordinator hears about a thread stuck on a permission prompt** without anyone reading its screen.
- **The New Thread picker has a Coordinator row.**
- **A handed-off coordinator keeps the title Coordinator** instead of being named after its setup line.

### 📂 Sidebar and files

- **New and never-sent sessions go to Drafts,** which opens and selects the new row when one arrives.
- **Notifications keep a waiting permission request unread and red** until it's answered, and the bell turns red while one waits.
- **The text of an open file zooms** with Cmd/Ctrl+=, - and 0 like the chat, with a Default files zoom setting, thanks to @DaveW001 (#388).
- **The Add a comment box in Files opens beside the text** instead of covering it.
- **Filter dropdown rows have a ⋯ button and a right-click menu,** and each row is only as tall as its content.
- **The Rename dialog shows Generate** only for long or empty names.
- **Settings > Notifications has a Finished-work border switch and colour,** off by default.

### 🪟 Windows

- **Windows: transparency changes apply right away** to every open window, without restarting Ghostex.
- **Windows: `file:///C:/…` and `/C:/…` chat links open the file** instead of copying its path, and documents and other files can open in the system's default app, thanks to @DaveW001 (#391).

### 📱 On the phone

- **The phone picks its own sessions list layout** in Settings > Sessions list; Unified lists every computer's sessions together without the computer tabs.
- **The Android notification** leaves out coordinators' threads and side chats, and its status bar icon is the seven-petal flower.
- **Reconnecting shows a plain spinner** and keeps its gap above the working bar.

### 🩹 Fixes and polish

- **Switching accounts brings the Claude conversation along,** completes on an account at its limit, and no longer shows the previous login's sign-in error.
- **A signed-out Claude account is restored** from this computer's newer copy of its login.
- **Sessions start while the Mac is logged out,** and Ghostex recovers by itself after you log back in.
- **A command's auto-detected title goes back** when the terminal returns to its prompt, thanks to @Bet4 (#379).
- **Work mode keeps a workspace's ticket command and its masked credentials** (not switched on yet), thanks to @lardissone (#378, #384).
- **The onboarding screens show the seven-petal logo,** and the Claude extension's description names the sidebar's top bar.

## 10.42.1 - 2026-11-01

**Ghostex 10.42.1 is out.** Larger pasted images work in chat, and answers from forms and pages reach a busy agent sooner.

### 💬 Chat

- **Paste images up to 32 MiB on the computer and web.** BMP and TIFF images are sent as PNG, very large pictures are reduced when needed, and the chat box shows the image size and limit if one still cannot fit. OpenCode reduces large images further when sending them.
- **Answers from question forms and chat pages send like normal messages,** reaching a busy agent after its current tool call when supported, on the computer and phone. Turn on the Advanced setting **Wait for turn end before sending form answers** to keep the previous wait.

## 10.42.0 - 2026-11-01

**Ghostex 10.42.0 is out.** The Unified sidebar is easier to filter and organize, chats show failed sends where they happened, sessions have shareable links, and the new Interface page lets you preview and apply your fonts. Update Ghostex on remote computers too so session links and handoff work across them.

### 🧭 Sidebar and sessions

- **The Unified sidebar has a filter bar with chips** for projects, machines, Spaces and session search. Search in the dropdown for a project or session, remove one chip at a time, or open the count for chips that do not fit.
- **Remove a project from the Unified list with its row's X,** then reopen it from Recent Projects when you need it. Its sessions keep running while the project is out of sight.
- **The Unified sidebar scales to more sessions:** group sessions by project, arrange project groups, remember filters and folded shelves, and use its own hover actions. Machine tabs scroll when many computers are connected.
- **Copy Link gives a session its own shareable link.** Opening one focuses the session on this computer or a connected machine, asks before starting its agent, and can offer to restore a closed session. Windows and Linux open `ghostex://` links too.
- **`ghostex://terminal` links are removed** because they ran commands with no prompt.
- **Handoff / Export has a simpler dialog** for sending a conversation to an agent in this project, another project or another computer, or saving it as Markdown. Drag a session to a Project sidebar project to hand it off there.

### 💬 Chat and worktrees

- **Failed sends stay in the thread with the real reason, Retry and Fix it.** The session gets a red dot and a Not sent notification until you deal with it; a mode that the session cannot use is greyed out with instructions.
- **A queued message or answer that stops progressing says what is known and can be removed,** instead of spinning or claiming it is still waiting.
- **The new chat's worktree tray can use a new or existing worktree,** creating a new branch when you send the first message and remembering your choice per project.
- **The `$` picker includes enabled Claude Code plugin skills and commands** under their `plugin:name` names, thanks to @roypadina.
- **Chat Resources covers the whole conversation,** and forms and charts open in a floating view where you can read or answer them. The Resources list calls coordinator pages Worker pages.
- **Accounts & limits marks the active account and shows a problem on its row,** with Reconnect when it helps. The Usage panel has a clearer layout and shows when its limits were updated.

### 🎨 Interface and integrations

- **Settings > Interface puts App font, Monospace font, Text strength and Default chat zoom together.** Pick a font, see it in the live preview, then press Apply. The monospace choice reaches terminals, code, diffs and chat code blocks; sidebar icons follow Sidebar zoom.
- **Colourfulness reaches Full,** so a dark sidebar and work area can take the theme colour you picked.
- **Settings > Integrations groups each computer use, hidden screen and embedded browser tool with its skill and permissions,** so their install and setup controls stay together.
- **A coordinator can use Low effort** when its agent offers it. The start level stays High.
- **Kanban cards show Blocked by and Blocks,** including links added by an agent, and refuse a dependency loop.
- **Linear pull request links are accepted only when they are GitHub pull request links.**
- **Work tickets explain invalid icons and unfinished answers more clearly,** thanks to @lardissone.

### 📱 On the phone

- **Chat shows failed sends and unavailable modes like the computer,** and its Theme page is now Interface.
- **Android terminals allocate scrollback as it is used,** reducing memory pressure when several terminals stay warm.
- **iOS scrollback uses the selected row limit correctly,** so a terminal can retain the history you chose.

### 🩹 Fixes and polish

- **Linux AppImages start on a clean offline computer,** and the packages support Ubuntu 22.04. When the embedded browser cannot download while offline, its window explains that and retries.
- **Windows explains when its session host is missing or blocked,** thanks to @ilmimris.
- **Remote connections wait through slow responses and repair a missing or broken session runtime** when they reconnect.
- **Ghostex keeps settings and saved remote machines after a crash or power loss.**
- **A Claude session in Bypass Permissions mode continues past its startup warning,** and the chat's Alt+S shortcut stashes a prompt again.
- **Browser tools stay on pages in their agent's project,** and Kanban blockers and browser tabs receive clearer help.

## 10.41.0 - 2026-10-30

**Ghostex 10.41.0 is out.** A Unified sidebar lists every session from every computer, Space and project in one list, the agent button remembers its pick per project, the voice agent can stop sessions and start coordinators, Dictate says why it failed and can use an OpenAI key, and queued messages that got stuck now unstick themselves. Update Ghostex on your remote computers too: several fixes live in the background service.

### 🧭 Unified sidebar

- **A new Unified sidebar (Settings > Sidebar & Sessions > Sidebar) lists every session from every computer, Space and project in one list.** Today's sidebar stays the default, now called Project sidebar.
- **Each session is a card:** the project's icon and name (with the computer's name when it runs elsewhere), its status with a live timer (Working, Waiting, Question, Approval, Failed, Done), its title, and its branch, pull request and agent.
- **Sessions are ordered by when they last needed you,** never by output while an agent works; Drafts (sessions you haven't sent anything to) sit at the top, then pinned ones.
- **Working, Snoozed and Parked fold into shelves at the bottom,** with a Working section switch of its own, and hovering a card offers Snooze and Park.
- **The filter narrows the list to computers, Spaces or projects,** and the same repository on two computers counts as one project, named after the repository. Picking a project in Quick Access > Projects filters to it.
- **The header's New session button opens the agent picker,** and right-clicking any card opens its session menu.

### 💬 Chat

- **Reply:** the transcript's selection menu has Reply, which opens a small box to type a reply; Add to prompt puts the quote and your reply at the end of the chat box, and Send reply (Cmd+Enter) also sends it. On the computer and the phone.
- **Chat Resources lists unanswered questions oldest first,** so they read in the order they were asked.
- **Hovering a For later question offers Back to open and Remove without answering;** a removed question reads Canceled, opens to read and takes no answer.
- **A queued message stuck behind an input box Ghostex can't read now unsticks itself:** fresh reads, a redraw, a small resize, then the normal send path or Not sent with Retry, and every waiting row says why after a minute.
- **Answers, queued messages, Send now and Retry wake a sleeping session** and arrive once it is up.
- **Pages no longer show a note box under each option;** Pick and each question's own note stay.
- **The View menu is a Simple, Detailed or Verbose choice plus Summary,** kept per chat.

### 🎤 Voice and Dictate

- **Tell the voice agent to stop a session and it stops that session's turn right away,** like the Stop button; it asks first only when it isn't sure which session you mean.
- **"Start a coordinator in Ghostex to …" starts one right away,** with what you said as its first message.
- **When Dictate fails, a two-line card says why** (no key, key refused, offline, rate limit, out of credit, bad audio) with Add key or Check key opening the right Settings field.
- **Dictate uses your OpenAI key when no xAI key is saved,** and Settings > Extensions > Voice agent shows both keys even while the voice agent is off.

### 🤖 Agents and coordinators

- **The agent button remembers its pick per project:** Settings > Agents > Remember the agent you pick switches between Per project, Per Space and Everywhere, and the header button, Cmd+Shift+O, the command palette and the New Thread picker follow it.
- **The coordinator effort picker offers Medium, High and XHigh,** and a new coordinator starts on High.
- **The New Thread picker is wider so its key hints fit on one line,** its scrollbar shows only while scrolling, and Claude (cloud) gets an orange cloud icon.

### ⚙️ Settings

- **Session notes is a built-in extension (Settings > Extensions), off by default.** Turn it on to get notes back in menus, the chat box and the hotkey; notes you already wrote are kept.
- **Every Settings page ends with a folded Advanced section** instead of a Show Advanced switch.
- **Menus, popovers, small dialogs and tooltips take a darker frosted glass on macOS,** and the Changes tab's Commit and agent menus are solid so the diff never shows through.

### 📱 On the phone

- **The phone's layout gets iPhone Duo support work:** the terminal slides in, the tab strip peeks, and the keyboard moves smoothly on every phone, thanks to @cagatay-io.
- **The phone remembers its agent pick per project,** following the computer's setting, and hides Session notes while that extension is off.

### 🩹 Fixes and polish

- **Quick Access > Sessions shows your closed sessions again on macOS** (it was empty after ZCode quit), and restoring one keeps it open so you can bring back several in a row.
- **History from Cursor, ZCode, Hermes, OpenCode and other agents reads again on macOS** after that agent quits, without ever writing to it.
- **A `claude -p` or Agent SDK run started by another program from a Ghostex terminal no longer takes over that terminal's session.**
- **Answering a Claude question no longer fails with "where its highlight sits could not be read"** (#350); if it still can't place the answer, it sends it as a message, and a real refusal offers Open terminal.
- **Windows: a timed-out git or gh command ends everything it started,** not only the command (#351), thanks to @lardissone.
- **A successful git fetch for worktrees and pull requests no longer reads as failed** when a leftover process holds its output (#352), thanks to @lardissone.

## 10.40.0 - 2026-10-29

**Ghostex 10.40.0 is out.** Settings split General into six pages under App, Setup and More, the chat's pills move into a strip along the chat box, full-window Claude takes over the whole window, dialogs and menus turn to frosted glass on macOS, and tool call cards arrive as a preview. Update Ghostex on your remote computers too: the Work page's tickets changed in the background service.

### ⚙️ Settings

- **General is split into six pages:** Chat, Sidebar & Sessions, Terminal, Notifications, Files & Links, and Power & Sleep, and the Settings sidebar lists every page under App, Setup and More. Sleeping Sessions moved to Sidebar & Sessions, and Experimental and Reset to defaults moved to About.
- **Show Advanced never hides a page:** Workspaces, Cloud Boxes, Open In, OS Integration and Debugging always stay in the Settings sidebar, and Show Advanced only shows or hides rows inside pages.
- **Settings > Integrations has a Web runtime row** for the Chromium runtime with its status, Install, Reinstall and Uninstall; the Extensions store no longer lists it.
- **Session status is always Combined:** the Session status from setting is gone, and every session uses Ghostex's own detection plus what the program reports about itself.
- **A Session tooltips switch** (Sidebar & Sessions > Session Cards, on by default) turns off the hover tooltip on sidebar session rows.

### 💬 Chat

- **The pills move into a soft strip along the top of the chat box,** the bar above it keeps only the working line, and each pill's menu opens right above the pill you clicked.
- **Tool call cards (preview, Settings > Chat, off by default):** one card per burst of tool calls with stacked icons, results and times, failures that say why and app logos for MCP tools; they fold once done and show on the phone too. A Codex command that failed inside a script shows its exit code.
- **Chat Resources has two groups,** Unanswered (For later included) and Earlier (answered questions, pages, charts and withdrawn ones, told apart by icon and colour), and long chats load it a page at a time.
- **The ? pill steps only through questions still waiting** that aren't For later; with none waiting, a click opens Chat Resources.
- **The Tasks pill and the Session details Tasks card show every open task,** the 4 newest done ones, and Show more for the rest.
- **Links read #270+** in the chat's Links pill and the sidebar badge (no repo name, no count), in the header's muted colours, and the Links pill comes last.
- **Session details' folds ease open and shut,** and its account row shows the email alone.
- **Message from and to cards** read the session name as part of the title and show the agent's icon once.
- **The chat's More menu has Session note,** and the terminal view's buttons follow the chat's order, with Session note, Stash prompt and Saved prompts in More.
- **A folded approval card shows the row Cmd+Enter answers and the No that Escape answers.**
- **The working bar drops the elapsed time,** and Claude Code's own update notices no longer reach the chat.

### 🧭 Coordinators

- **Thread reports arrive on their own:** a report held for an idle Claude coordinator whose input box can't be read gets its screen redrawn, so it no longer waits until someone opens the coordinator. Copy Report masks session refs, names, paths, emails and ids.
- **The sidebar row reads at a glance:** the links badge is a plain #348 before the workers count, and the crew icon shows only while a thread works, waits on you or waits for approval.
- **The Workers menu header reads "2 active · 429 total".**

### 🖥️ Full-window Claude

- **Turning Claude on fills the window:** it hides the sidebar, side panel and Commands pane, the header keeps the sidebar's top-row buttons, and turning it off restores the layout.
- **Opening any session turns Claude off,** and showing the sidebar returns to the Space, project, session and layout you came from.
- **The Claude button moves to the sidebar's top row** in its grey; the Issues briefcase leaves that row (Issues stays in Open a view, its hotkey and the session chips).

### 🪟 Frosted glass and tooltips

- **macOS, with transparency on:** Settings, Search by Prompt, Agents Hub, Quick Access, Browser History and the New Thread picker get a darker frosted fill, and Send Bug / Feedback and 20 other dialogs, the Notifications, Tips & Tricks, Resources and Dev servers dropdowns, and the terminal bar's ⋯ menu and flyouts are frosted too, with a quarter more blur and a 45% dark tint.
- **Every plain tooltip uses the same roomy look,** centred with a gap, with shortcuts as key caps.
- **The sidebar's icons and machine tab names take the header's colours,** and a machine tab shows a tooltip only when it has an error or a waiting update.
- **The Files sidebar drops the Project Docs label** above the tree.

### 📱 On the phone

- **Chat improvements reach phones over the air** without a new app install, starting with this release.
- **Tool call cards, the plain links badge and the quieter crew icon** match the computer.

### 🩹 Fixes and polish

- **Antigravity:** messages no longer fail with "The terminal draft could not be cleared" while its Accept edits, Auto, Plan or Best-of-N hint shows in the input box (#349).
- **Adding a second Claude account no longer says "Login did not complete"** after it was saved, and a real failure shows its reason (#347).
- **Windows: Ghostex no longer closes when a monitor is plugged in or unplugged** (#346), thanks to @Dev-Mriganka.
- **Agents installed through mise start without any shell setup;** Install fetches mise itself and Node.js when npm is missing, and a missing agent command offers Install on its card.
- **Work:** Linear and GitHub tickets share one ticket shape, the groundwork for more ticket sources, and GitHub issue details keep their assignee and labels, thanks to @lardissone.
- **Remote:** clicking into a remote session clears its blue dot on its own machine too.
- **Linux and Windows:** a click into an embedded web page closes an open sidebar menu or titlebar dropdown.
- **Page text boxes wrap long lines** instead of widening the page.

## 10.39.0 - 2026-10-28

**Ghostex 10.39.0 is out.** Linux works like Windows from the first run on Omarchy and other Hyprland desktops, and the AppImage updates itself. Agents show as pills you can click and mention with +, DeepSeek Harness joins the agents, Orchestrators are Coordinators again, the bar above the composer gets two rows, a Resources pill and a Links pill, and GPT 6.1 Terra joins Codex.

### 🐧 Linux

- **The AppImage updates itself like Windows:** Download update fetches the new version, checks its signature against the Ghostex key built into the app, and Restart and update swaps it in and relaunches, going back to the old version if anything fails. deb, rpm, tarball and AUR installs keep the update notice.
- **Omarchy and Hyprland treat Ghostex's small windows as floating:** the setup window, popups, menus, tooltips, the Running Agents panel and Docs note windows no longer tile, and a dialog's close button, toast buttons and chat suggestions can be clicked.
- **Omarchy's Super+C and Super+V copy and paste in Ghostex** without stopping a running command; Ctrl+Insert and Shift+Insert also copy and paste in text fields on Windows and Linux.
- **No light flash at launch on a dark desktop,** and the setup's System appearance follows the desktop.
- **Links open in Wayland-only browsers:** the intro video, Settings links, Open In, Reveal, the update dialog and sign-ins inside agent sessions no longer do nothing on Omarchy.
- **Dropping a file onto a chat or the terminal works on Hyprland,** from X11 and Wayland file managers.
- **Clicking a notification opens its session or browser tab,** and browser page notifications show once.
- **Middle-click pastes the selection in the terminal,** as in other Linux terminals.
- **Computer Use can see the screen on Hyprland and Sway.**
- **When the background service can't start, the sidebar says why within seconds** (a taken port names the program holding it) with Try again, on Linux and macOS.
- **First run on Linux:** a folder chooser when the system has none, the AppImage adds Ghostex to the app launcher, and the ghostex command goes to ~/.local/bin; Settings > Integrations says why the command isn't usable and gives the PATH line to copy.
- **Looking for agents never installs them:** Omarchy's install-on-first-run commands count as not installed until you start that agent.

### 🤖 Agents

- **Agents show as pills:** a mention of another session, and every message between agents, shows a +Session pill with the agent's logo, and a click switches to that session.
- **Type + in the chat box to mention another agent in the project;** Copy ID copies a session's mention to paste into another chat, and Copy Details tells the agent to run `ghostex agents`.
- **DeepSeek Harness is a supported agent** (under More agents): Chat View, install and update from Settings > Agents through mise, and its models and reasoning levels in the model menu and the chat's model pill.
- **Orchestrators are called Coordinators again,** and `ghostex coordinator` is the command (`ghostex orchestrator` keeps working). The chat's Threads pill is now Workers.
- **GPT 6.1 Terra joins the Codex models,** and Cursor adds DeepSeek V4.1 Flash 1017 with its current ids and effort levels. A small ⓘ beside Codex's Fast notes that Codex keeps Fast for new sessions too.

### 💬 Chat

- **The bar above the composer takes two rows when the working text doesn't fit:** the current action on top, the pills below, with a short animation, and it doesn't jump back and forth during a turn. Pills that don't fit scroll with a soft fade at the edge.
- **A Links pill in that bar replaces the links in the chat's top bar,** with one link's ID and +N (`SPX-123 +2`); the sidebar's links badge shows the same, and a pinned link becomes the badge's ID.
- **Suggested links open unfolded when a session has 2 or fewer links.**
- **A Resources pill opens Chat Resources,** and the ? pill jumps from question to question. Rows show how long ago they were asked, without question numbers, and a button puts a question off For later or brings it back.
- **The Accounts & limits panel is about half as tall:** each account's 5h, 7d and model limits sit in one row, with reset times in their tooltips.
- **@ shows a file pill only for a file or folder that exists in the project,** so npm packages and handles stay plain text.
- **Pages agents show in the chat fit a phone:** columns stack, small pills stay on one line, and wide mockups scroll inside their own box.
- **The Running Agents panel opens with its top 3 projects expanded,** and with every session-card hover button turned off, hovering a sidebar row no longer changes it.

### 🔌 Remote computers

- **A machine that points back at this computer says so** and never installs or updates a background service there.
- **Editing a machine reconnects at once,** the Settings tile shows why a machine can't connect, ~/ paths work when adding a remote project, and removing a machine closes its connection.

### 🩹 Fixes and polish

- **Answering Claude's question and approval cards works with Claude Code 2.1.311's files panel open,** No clears the approval, and a refused tool call ends the turn instead of leaving the session working.
- **Picking GPT 6.1 Terra works,** new Codex sessions show their model before the first message, and a stale red Copy Report clears once an approval closes.
- **On the phone, Send stays above the keyboard** however long the message is.
- **Files no longer gets stuck on a file that was deleted.**

## 10.38.1 - 2026-10-27

**Ghostex 10.38.1 is out.** On iPhone, Scan code reads a computer's pairing QR up close, and removing a computer on the phone takes one tap.

### 📱 On the phone

- **Scan code on iPhone opens Apple's own scanner,** which switches to the macro lens for a QR held close, so a computer's pairing code scans as easily as with the Camera app.
- **Removing a computer takes one tap to confirm** instead of typing its name.

## 10.38.0 - 2026-10-27

**Ghostex 10.38.0 is out.** Codex sessions get a Mode button, the chat's ? pill becomes Chat Resources with every page, form and chart, session links stop picking up unrelated tickets and take links you add by hand, approval cards show one hotkey per row, Claude cloud sessions open as a chat, and Linux gets signed, self-updating AppImages and a working mouse wheel in the Browser.

### 💬 Chat

- **Codex sessions get a Mode button like Claude's** that switches the running session between Ask for approval, Approve for me, Full Access and Read Only, on the computer and the phone.
- **The ? pill opens Chat Resources:** every page, question form and chart in the chat, with a dropdown for All, Html, Q&A or Charts, and a row jumps to its card. A form or page can be put off For later, so it stops counting as unanswered.
- **Summary mode keeps messages with pages, forms and charts open,** and folds other agents' messages and thread reports into Agent reply.
- **Approval and dialog cards show each row's number as the only hotkey hint,** without the extra buttons under the rows, and Show terminal output opens the lines above the prompt on the card itself. On the phone, a dialog with no No row keeps Cancel.
- **A tool call reads as done only once it ran:** one waiting for approval, declined or failed reads "Create", "Run" or "Edit".
- **A code block's Wrap, Run and Copy buttons are icon-only, with tooltips.**
- **Copy Report states the same input-box verdict as the Terminal View light above it.**

### 🔗 Session links

- **Only your own words link a Linear ticket:** IDs in thread reports, other agents' messages, tool output or the agent's replies no longer link unrelated tickets. Ones the session's agent mentions show under Suggested, and an orchestrator's own replies suggest nothing.
- **A suggestion's × dismisses it for good, and + adds a PR, issue or Linear ticket by hand:** type `SPX-123`, `#123` or paste a link.
- **Suggested shows the 5 newest, with Show all for the rest.**
- **Remote sessions show their links in the sidebar card and the top bar.** The sidebar shows a badge by default, on the title's line and gray once every link is merged, and Settings > General > Chat > Show session links in the chat's top bar can hide them.

### ☁️ Claude cloud

- **A Claude cloud session opens as an empty chat:** pick its account, send the first message, and its claude.ai page appears in the chat pane. A Cloud button in the header switches to the terminal, opens or copies the claude.ai link, and starts a copy on another account.

### 🧭 Views and pages

- **Changes: one button on the right of the header picks Whole branch or Uncommitted only,** and picking a file unfolds it and centres it.
- **Settings > Extensions opens the extension catalog from the sidebar,** its pages fold under it, and About moves up with the top rows.
- **Terminal extensions like Lazygit are easy to open:** an Open row in Quick Access, pinned on install, and Install with Homebrew when the command is missing.
- **Inline HTML pages get a centred design that works in dark and light,** with a Dark / Light switch, and their tooltips look like the app's, with your platform's shortcut keys.

### 🐧 Linux

- **The mouse wheel scrolls Browser pages under xfwm4 and other window managers that grab mouse buttons,** and touchpads stay pixel-precise (#338).
- **A leftover libcef.so beside the app no longer crashes Ghostex at launch:** it's skipped for the downloaded CEF, and a mismatched CEF shows an error instead (#339).
- **AppImages are signed and carry update information,** so AppImage managers such as AppManager show the update link and web page and can update Ghostex. ghostex.dev's Linux downloads add Install with AppManager.

### 🌐 Remote computers

- **Open Folder on a remote project opens it in Files,** and Open In opens VS Code-family editors and Zed over SSH.

### 📱 On the phone

- **The Sessions screen is drawn like the desktop sidebar,** with Voice, Search, Web and Machines in a bottom bar.

### 🩹 Fixes and polish

- **A tool whose version check never answers no longer stalls Settings > Integrations:** it's stopped after 5 seconds and the rest of the list shows (#336).
- **Restoring a Space or workspace keeps sleeping sessions asleep,** thanks to @suatkocar.
- **Anonymous usage stats (Settings' existing opt-out) now include which built-in and official extensions are on and which views are opened.**

## 10.37.0 - 2026-10-27

**Ghostex 10.37.0 is out.** Sessions stuck on a permission prompt now show red everywhere, Settings > Hotkeys gets a Terminal focused section, Linux gets an AppImage, remote computers get a Machine picker for agent CLIs and integrations, Claude and Codex dialogs can be answered from the chat again, and phone pairing works for phones that couldn't scan.

### 🔴 Waiting on you

- **A session stuck on a permission prompt shows a red dot,** on its row, its coordinator's crew badge, the Threads pill and the project, section, Space and computer headers, on the computer and the phone. Notifications say "Waiting for your approval", and `ghostex sessions` prints "waiting for approval".
- **A coordinator's crew badge reads red, then light blue, then orange,** so a thread waiting on you shows ahead of working ones.
- **The Threads pill shows one corner dot per state:** amber while threads run, red or pink when one waits on you, overlapping when both.

### ⌨️ Hotkeys

- **Settings > Hotkeys has a Terminal focused section,** so a key can do one thing in a terminal and another everywhere else, and the same key can be set in both. Keys you changed keep working in a terminal until you set its terminal row.
- **Windows and Linux: plain Ctrl keys reach the program in a terminal.** In a terminal Ghostex uses Ghostty's keys (Ctrl+Shift+V pastes, Ctrl+Shift+C copies); outside a terminal your keys work as before.
- **Unfocus Terminal and Focus Last Terminal** (Cmd+Shift+M, Ctrl+Shift+M on Windows and Linux) take the keyboard out of a terminal and back again.
- **Terminal Copy and Select All, Browser History, Reload Page and Sleep's second key can be changed in Settings,** and `ghostex settings hotkeys` takes `--terminal`.
- **Export Transcript has no default key,** which ends its clash with Expand View Panel on Windows and Linux. Set one in Settings > Hotkeys (Handoff / Export).

### 💬 Chat

- **Codex's questions can be answered from the chat again** with Codex 0.161 and later, Skip included, and the chat no longer locks while Codex's question editor is open. Codex's "conversation open elsewhere" screen offers Continue here again.
- **Claude's Ready to code card shows the whole plan and every choice,** and the "We recommend compacting earlier" dialog can be answered from the chat, with Smaller and Larger for its size.
- **The sign-in error card gets Reconnect,** and an account whose login expired shows Needs sign-in.
- **Two one-line cards in a row are always the same distance apart,** on the computer and the phone.

### 🤖 Claude

- **Claude cloud sessions open in the chat view:** type the first message, then its claude.ai page appears in the chat pane. Their state and replies come from claude.ai. On the phone, a tap opens claude.ai and a long press offers Open Terminal.
- **Claude is a built-in extension, off by default,** that opens claude.ai over the work area from a sidebar button, with a bar to switch between your saved Claude accounts' sign-ins. Turn it on in Settings > Extensions > Store > Features.

### 🌐 Remote computers

- **Settings > Agents and Integrations get a Machine picker** that installs and updates agent CLIs, skills and tools on another computer, including Fast Computer & Browser Use and SpaceO on a remote Mac. The phone shows each computer's agent CLIs and skills on its Edit screen.

### 🪟 Windows

- **gxserver no longer quits every few seconds** after updating to 10.36.0 (#312), thanks to @DaveW001 for finding the cause.
- **Hooks and skills link without Developer Mode:** a refused link becomes a junction or a copy, and a failed link puts the agent's own folder back. Settings > Agents and Integrations recommend Developer Mode for a Windows machine.
- **A new browser tab with glass no longer shows a stale frame** while its page loads.

### 🐧 Linux

- **Linux releases include an AppImage** for x64 and ARM64: download it, make it executable and run it.

### 📱 On the phone

- **Pairing works when the phone can't scan:** Copy as text sits under Show QR on the computer, and the QR is larger, black on white and easier to scan. The phone reads every code a recent computer shows, and says when a code needs a newer app.
- **Settings no longer crashes on iOS** when no update is pending, and a broken Settings section shows a Try Again card instead of closing the app.

### 🧭 Views and pages

- **Keep views loaded** (Settings > General, off by default) keeps side panel views loaded across project and Space switches until their Auto Sleep time, thanks to @suatkocar.
- **Closing or hiding a side panel tab selects the tab next to it,** thanks to @suatkocar.
- **A page's notification brings back the tab that posted it,** in its own project, thanks to @suatkocar.
- **Code view: arrow, Home/End and Page keys no longer type control characters into files** on macOS (#326).
- **Files: Annotate's copied feedback names the file's project path** instead of "srcdoc" (#329).

### 🩹 Fixes and polish

- **Ghostex no longer leaves the programs it starts behind as zombie processes** (the completion sound, Open In, editors), which piled up over a long day (#334), thanks to @suatkocar.
- **Codex sessions start when Superset is installed;** the two tools' codex wrappers no longer call each other (#325).
- **The OpenAI voice agent starts with many projects,** and voice session errors reach `ghostex logs` (#331).
- **`ghostex browser mcp` answers Claude Code and Codex.**
- **Feedback's Start Agent says plainly why an agent couldn't start.**
- **Terminals get Ghostty's latest fixes,** including a fix to its zsh integration, and Ghostex is drawn through Zed's newest Metal renderer.
- **Background pages get the Browser panel's size** and close with their project.

## 10.36.0 - 2026-10-26

**Ghostex 10.36.0 is out.** Ghostex moves to the newest GPUI, Ghostty, Chromium and VS Code, uses far less CPU while accessibility tools run, gets open files, VS Code windows and Browser pages as tabs, background pages for agents in other projects, a Session details panel for every chat agent, separate accounts for people who share a Codex Business workspace, and a round of fixes for remote computers, Linux installs and the phone.

### ⚡ Faster and newer

- **Ghostex is drawn by the newest GPUI (Zed's latest, GPUI Fast and GPUI Kit 0.8),** so idle CPU drops from about 26% to about 4% while accessibility tools are running.
- **Lists and menus scroll with macOS-style bounce.**
- **Terminals run on Ghostty's late-October code and the newest zmx,** and sessions that are already running keep going through the update.
- **The built-in browser runs Chromium 156,** October's security update. After updating, Ghostex downloads its Chromium runtime once more the first time a browser view opens.
- **The VS Code view moves to VS Code 1.143.1.**
- **Rendering and window errors are written to Ghostex's log,** so a problem like a window that stops updating can be diagnosed.

### 💬 Chat

- **Every chat agent gets a Session details panel** with Environment, Context, Skills and Changes, Codex and OpenCode show every card their data supports, and empty cards are hidden.
- **Each chat remembers whether its Session details panel is open,** and switching chats no longer turns the floating card off for every chat.
- **The Prompt Editor shortcut (Ctrl+G) in a chat box opens the chat box's maximized editor** and restores it on the next press; the terminal view keeps opening the Prompt Editor.
- **Comments and notes sent to a chat box show at once and add to what's there** instead of replacing earlier pills or typed text.
- **Add to Session Context adds the file to the chat box** when the session is shown as a chat.
- **A failed command row no longer shows "Exit code 1" after its title;** the red title and cross already say it failed, and the full output stays in the expanded row.
- **Ghostex dismisses Claude's self-drafted feedback card, the chat gets Copy Report,** and a Claude panel's selected tab is readable.
- **Claude's context breakdown waits for the conversation's first message** instead of failing, and a real failure shows Claude's own message.

### 📂 Files and VS Code

- **Files can show open files as tabs above the document** (Settings, off by default), with keyboard switching on the tab row, thanks to @suatkocar.
- **VS Code windows can show as tabs above the VS Code page** (advanced setting, off by default), thanks to @suatkocar.
- **Web links from the VS Code view open where Open links in says,** and on the project's remote computer for remote projects.
- **Cmd+Shift+F opens Search in Files anywhere in the Files view,** including the file list and its filter field, and stays Find Prompts everywhere else.
- **Tab tooltips show below their tab** instead of covering the tab beside it.
- **The VS Code view's terminals get their fonts without a permission bar;** outside sites still ask.
- **`ghostex open` follows your File opening setting for every file type,** and `ghostex edit` on a file outside your projects opens it in the project on screen instead of adding a project.

### 🧭 Sessions and views

- **Session groups from the CLI,** plus `create-session --group-id` and `--cwd`, thanks to @suatkocar.
- **A deleted Linear ticket no longer leaves every session's Linear links on "Loading…",** thanks to @suatkocar.
- **With Dim sleeping sessions on, a session that sleeps right after finishing a turn dims like the others,** and a view whose Auto Sleep is Off is no longer slept by the awake cap, so VS Code keeps its terminals and place, thanks to @suatkocar.
- **A view hidden in one project comes back to its own place in the tab bar,** not at the end, thanks to @suatkocar.
- **Hiding or turning off the view on screen shows the tab beside it** instead of closing the side panel, thanks to @suatkocar.
- **An orchestrator's tree line in the sidebar runs on past a nested orchestrator's threads** instead of breaking beside them, on the computer and the phone, and a selected card no longer shifts by a pixel, thanks to @suatkocar.
- **Next and Previous Session work while the VS Code view, a Files preview, Work or an extension view has the keyboard.**

### 🌍 Browser

- **The Browser can show its pages in their own row under one Browser tab** (Settings > General > Tools > Browser > Show pages in their own row, off by default), with arrow keys and Delete on the row, thanks to @suatkocar.
- **A page an agent opens for a project that isn't on screen goes to that project's Browser in the background:** the project you're looking at stays as it is, a notice says where the page went, and the agent can use the page right away, thanks to @suatkocar.
- **Clicking a PR, issue, Linear or Work chip on another project's session takes you to that project** and opens the page in its Browser with that workspace's sign-ins, thanks to @suatkocar.

### 🌐 Remote computers

- **Connecting to a remote computer logs in once,** so each start or reconnect costs two SSH logins instead of seven or eight.
- **Remote tunnels stop when Ghostex quits,** and a tunnel left behind by a crash is stopped at the next launch.
- **Interrupting OpenCode ends its running shells,** and deleting a session, project or worktree drops its queued prompts.

### 👥 Accounts

- **Codex logins from different people in one ChatGPT Business workspace are separate accounts,** each with its own name and settings, and existing accounts keep theirs (needs codex-swap 0.3.2 or later).
- **Windows: Claude account switching uses Claude Swap 0.28,** still with shared history.

### 🐧 Linux

- **The setup wizard's Browser Use and Computer Use steps work on AUR, deb and rpm installs,** which ship `ghostex` as a small script Ghostex now recognises.

### 📄 Pages

- **A page's answers keep trying to send and save while Ghostex can't be reached,** on the computer and the phone.
- **A page published earlier gets today's built-in page script whenever it opens,** so it picks up later fixes.

### 📱 On the phone

- **The phone app moves to Expo SDK 58 and React Native 0.88.**
- **A page open on the phone keeps its address and its typed answers through a dropped link.**
- **On the Machines screen, a long machine name no longer covers Edit** when a row is swiped open.
- **The chip bar scrolls instead of overflowing,** its sheets use the chat's text size, and bottom sheets fade their backdrop in place while they slide up.

### 🩹 Fixes and polish

- **macOS: closing a focused chat menu or the maximized chat box no longer quits the app** through the Touch Bar, thanks to @WangAxerold.
- **A Chromium-style new tab (DevTools or the + button) no longer quits the app.**

## 10.35.0 - 2026-10-25

**Ghostex 10.35.0 is out.** A new Changes view reviews a project's diff with line comments for the agent, revert and a commit bar, the Code Editor view is now called VS Code, Handoff to Remote moves a session to another computer's project, and the Session details panel, Files compare and remote starts get a round of fixes.

### 🔍 Changes view

- **A Changes view shows a project's diff against main or its uncommitted changes,** in Unified or Split, with word-level highlights and Files-sized text, and it works for projects on remote computers too.
- **Comment on any line and the comment joins the chat box as a pill,** one pill per comment, and the agent gets the file, the lines and your comment when you send. The chat shows the same pills, and the lines stay marked Sent until they change.
- **Revert a whole file or a single hunk, and mark files viewed** as you go; a file's buttons show on hover and the file count opens a jump-to-file menu.
- **A commit bar with an agent picker commits what you picked:** Commit, Commit & Push, Commit, Push & Create PR, Multiple Commits or Merge into main, and leaving the message empty lets the agent write it. Only agents that run on your computer are offered.
- **It replaces the old commit review window,** so every place that opened that window now opens Changes on the matching scope.
- **It is on by default, right after Files** in the view picker, the + menu and the Store.
- **Settings > General > File opening > Open file changes in picks Changes view or VS Code** for Review all and the Session details Changes card.
- **The phone gets a read-only Changes screen** with the same diff, from a session's ⋯ menu or a long-press on its row.

### 💻 VS Code view

- **The Code Editor view is now called VS Code** everywhere, with the VS Code icon, and the outside editor in File opening menus is called VS Code app.

### 🤝 Handoff

- **Handoff to Remote hands a session to another computer's project:** pick the computer and project (the one with the same repository is preselected), clone the repository there if it is missing, and see a note when the branches differ. The original session keeps running.
- **Picking another agent's model hands off to exactly that agent and model,** and Handoff says why when no agent of that kind is set up.
- **The chat's … menu works on remote sessions:** Handoff/Export, Fork, Full Reload, Rename, Close After Done and Note.

### 🧩 Session details panel

- **Clicking a skill opens that skill,** in Agents Hub for your own skills and as its SKILL.md for a project or plugin skill.
- **The details button stays on the last chat you focused,** even while you work in the sidebar, Files, the Commands panel or another view.
- **The docked panel slides in and out** like the side panel, without the chat re-wrapping mid-slide.

### 📂 Files

- **When a file changes on disk while you edit it, Compare shows the difference right inside Files,** with Back to editing, Keep mine and Take theirs.

### 🤖 Agents

- **A custom agent whose command is a built-in agent, such as omp, starts on a remote computer as that agent,** and one that matches no built-in agent says how to fix it.
- **Antigravity chats no longer show agy's system messages,** each turn closes after agy's last reply, and agy 1.4.7's file edits, timers and task checks show as proper tool rows.
- **A finished background command shows as a tool call inside its turn** for every agent, instead of a separate card.

### 🌐 Startup and remote computers

- **Ghostex no longer shows a false startup report** when another start of gxserver got there first.
- **macOS: when a remote computer starts gxserver over SSH, it keeps Keychain access,** so connectors stay signed in.

### 🩹 Fixes and polish

- **Floating controls are solid, so text behind them no longer shows through:** the chat's command bar, the picture viewer's buttons in the chat and Files, and the composer's thumbnail remove button.
- **Tooltips across the app go away when their click opens a window** instead of staying up over it.
- **Windows: clicking a file link in a WSL session's chat opens the file** instead of saying the project folder is unavailable, thanks to @omegafrog.

## 10.34.0 - 2026-10-25

**Ghostex 10.34.0 is out.** Updating no longer stalls when every session has to restart, Files searches the whole project with Cmd+Shift+F and finds text in any file with Cmd+F, session links stay within the project's own repositories, OpenCode chats follow the terminal's model, and Claude sessions get a Session details panel in beta.

### 🔄 Updating

- **Updating no longer stalls when every session has to restart:** after the 10.33.0 update, a few dozen sessions could hold Ghostex at "starting" for minutes, and now the switch-over takes a couple of seconds, on macOS, Linux and Windows with WSL.

### 📂 Files

- **Cmd+Shift+F searches every file in the project in a Search view like VS Code's** (Ctrl+Shift+F on Windows and Linux), with match case, whole word and regex, files to include and exclude, results grouped by file, F4 to step through them and Esc back to the editor.
- **Project search skips what isn't your code:** it follows .gitignore, leaves out dependencies, build output, vendored code and large or binary files, and keeps its notes behind an info icon so the results get more room.
- **Cmd+F finds text in code and text files** with the same panel Markdown files have: whole word, match case, replace and a match count, with every match highlighted.
- **Long Markdown files scroll smoothly,** several times faster per frame than before.
- **A filter button in the file list's search box shows only HTML, Markdown, Excalidraw, image or video files,** one type or several at once, with the folders that hold them.

### 🔗 Session links

- **Ghostex only suggests and adds links from the project's own repositories** (its origin, plus upstream for a fork), and links from other repositories added earlier are dropped unless you pinned or added them yourself; Linear tickets are unaffected.
- **Hovering a link shows the sidebar's see-through tooltip right under it,** with the link's title and a pull request's branch, never cut off by the links card.

### 💡 Tooltips

- **Tooltips across the sidebar and Files use the same see-through bubble and stay inside the window,** from session card and project header buttons to the Search view's info note.

### 🧩 Session details panel

- **A Session details panel shows what a Claude session is working with,** beside the chat when there is room and as a floating card when there isn't: where it runs and on which Claude account (by email), how full its context is with Claude's own breakdown, its task list, connectors, skills, memory files, changes against main with Commit or Create PR, and background commands with a stop button.
- **It is a beta, on by default:** click the context ring at the top right of the window to show or hide it, and turn it off in Settings > Extensions > Store. Each part shows a pulsing placeholder while it loads, and clicking a skill opens it in Agents Hub. Claude sessions only for now.

### 🎙️ Voice

- **The voice agent is an extension you can turn off** in Settings > Extensions: its button leaves the top of the window, its hotkeys and call entries go away on the computer and the phone, and Dictate keeps working. Its settings now live under Settings > Extensions > Voice agent.

### 🤖 OpenCode

- **An OpenCode chat shows the same model as its terminal,** and messages sent from the chat use it.
- **Ghostex starts OpenCode 2 even when an older OpenCode comes first on your PATH,** and when OpenCode 2 is missing or can't start, the chat says why and offers Install OpenCode 2 or Restart on OpenCode 2.
- **OpenCode's long thoughts open in full** instead of being cut off on one line, on the computer, in the browser and on the phone.
- **Windows: OpenCode installs and updates from Settings,** using Git for Windows.

### 🌐 Remote machines

- **A remote machine's connection notice floats over the top of its list,** so the rows never move: a failed machine shows its reason with Reconnect and Remote Settings and turns only the tab's cloud icon red, and connecting shows a spinner and a one-line pill.
- **The notice's × shrinks it to a pill that keeps the red mark** and opens the card again on click, and the phone shows the same notice.

### 🩹 Fixes and polish

- **macOS: Option and Shift with the arrows, Delete and Forward Delete edit text in web page fields** instead of typing a blank.

## 10.33.0 - 2026-10-24

**Ghostex 10.33.0 is out.** Sessions keep their pull requests, issues and Linear tickets at hand as links, a voice call can focus on one session with a push-to-talk button, shell commands in chat run in a terminal with one click, and new sessions start reliably while crashes on Windows and macOS are fixed.

### 🔗 Session links

- **A session keeps links to any number of pull requests, GitHub issues and Linear tickets,** shown as chips beside its title, a line under its sidebar card and a list with review status and checks, on the computer and the phone.
- **Each link shows what it is by its icon** (pull request, draft or closed pull request, issue, Linear ticket or branch), and hovering one shows its full title and details.
- **The links list leads with open work and folds merged and closed links into their own section,** every section folds with a chevron, and the list grows up to half the window.
- **Pin a session's main links** so they lead every list and always show in the sidebar; a pinned link can't be removed until you unpin it.
- **A removed link can be undone or restored later,** links Ghostex suggests show their titles and states, and a session with only suggestions shows a quiet badge that opens them.
- **Session links show under every session card by default:** Settings > Sidebar > Session links in the sidebar starts at Always and also offers Selected session, Badge, Open work only and Off.
- **Hovering a session in the sidebar opens its links in a floating card,** and +N opens the full list.
- **Links stay fresh without slowing Ghostex down:** each repository is read from GitHub in one go, idle sessions refresh every 30 minutes and whenever you open them, and link titles survive restarts.
- **On the phone, a chat shows its session's links in a strip under the header,** session rows follow the sidebar setting, and a long press on a link opens its details with Pin and Remove.

### 💬 Chat

- **Shell commands in replies run with one click:** code blocks get Run in terminal and inline commands get Copy or Paste in terminal, using the project's Commands panel terminal, on the computer and the phone.
- **The picture viewer moves through every picture in the chat** with the arrow keys, edge buttons and a counter, and with swipes on the phone.
- **Every agent's tool calls read like Claude's:** a Codex command says what ran and a failed one leads with its exit code, and thinking is a slim row that opens on click.
- **Settings > Chat > Open chat pages in picks Popup, Files or System browser** for the pages agents show in chat.
- **Question forms show an info icon instead of the sentence about skipped questions,** on the computer, the phone and pages, and a page's choices follow the order of the variants shown above them.
- **The running dot sits in the pill's corner like the questions dot,** and the questions pill shows its count instead of a question mark.
- **Long chats use much less memory:** each chat now keeps its drawn messages once instead of twice, tens of megabytes less on a chat with a few thousand messages.
- **A session keeps the Terminal or Chat view you picked for it** when it wakes, resumes or comes back after a restart.

### 🎙️ Voice

- **A voice call can be about one session:** start it from a chat's menu, or a session's long press on the phone, and widen it to all sessions when you need to.
- **Push-to-talk gets a hold button beside Mute,** plus Space and a Hold to Talk hotkey and a Stop pill; on the phone, sliding off the button cancels, it buzzes as you press, and the call notification gets a Talk button.
- **Long voice replies read as short paragraphs,** a run of the same tool shows as one row, and rows get more room.
- **The computer asks Keep the call or Hang up and call when a call is already open on another computer,** like the phone does.

### 🗂️ Sidebar

- **A project's session groups sit indented under it with a tree line and a folder icon, and fold with it,** on the computer and the phone, thanks to @suatkocar (#286, ghostex-mobile#2).
- **A session can leave a session group again:** drag it onto another group or its project's list, or use Advanced > Move to Group and Remove from Group, thanks to @suatkocar (#284).
- **A folded orchestrator shows its threads' overlapping status dots:** blue means a thread finished and clears when you open the orchestrator, and pink means a thread is waiting on you.
- **The sidebar toggle keeps its place beside the window buttons** when the top row is wider than the sidebar (#288).
- **A computer tab's status circles sit below its label** instead of pushing the icon and name aside, on the computer and the phone.
- **An awake session's agent icon is brighter at rest,** and Collapse All skips hidden session groups.

### 🧭 Orchestrators

- **Every message an orchestrator sends a thread reminds it of its title,** so threads rename themselves to their latest task.
- **Messages between agents always say who sent them,** and a thread can't message its own orchestrator in the middle of a turn.

### 🧩 Issues Workflow

- **Work mode becomes Issues Workflow, on for every project once a Linear API key or `gh` is set up,** with Title sessions by their branch and Offer Clean up when a PR merges as their own settings, on the computer and the phone.

### 🌐 Remote access

- **The pairing QR is a ghostex.dev link,** so the phone's own camera opens Ghostex and pairs, on Android and iPhone.
- **Settings > Remote has Easy Connect, Tailscale, Remote machines and Advanced tabs,** each showing its status on the tab strip, and the pairing QR waits behind Show QR, which opens a larger popup.

### 📂 Files

- **Pictures zoom with pinch, keys and header buttons, tall ones open at the view's width, and a click opens a full-window viewer;** on the phone, a double tap switches between screen width and actual size.

### 📱 On the phone

- **This release's phone features come with the phone app update, not over the air,** so install the new app to get session links, voice calls about one session, push-to-talk, Run in terminal and the rest.
- **Android pastes and drops images into the chat box,** and the chat box's pills stop flickering while you type.

### 🪟 Windows

- **Creating a Codex session no longer crashes the background service (#289),** a session step that crashes is skipped instead of taking the service down, and leftover session terminals and helpers are ended.

### 🔄 Updating

- **Installing this version restarts your running sessions once on macOS, Linux and Windows with WSL.** Agents come back on their own, but anything they had in flight at that moment is lost, so update at a quiet time.

### 🩹 Fixes and polish

- **New sessions start reliably (#290):** Ghostex checks the launch command, types nothing before the agent's input box is ready, and sends a model only to its own agent, so Codex no longer opens blank and Claude no longer gets a Codex model.
- **macOS: picking a model or closing the Feedback window no longer quits the app (#291).**
- **Kanban card text fields take clicks again when the board has its own window (#287).**
- **Codex sessions idle for a week show their chat and resume again** after Codex compresses their history.
- **A session whose account was removed moves to a working account when it wakes or is restored,** and an account refusal shows one toast naming the session, agent and account, with Open Accounts.
- **Arrows, Home/End, Page Up/Down and Forward Delete edit text in web pages** instead of typing a blank.
- **Agents Hub: the Sync all agents panel is opaque and lists only the groups with changes,** and an empty plan just says everything is in sync.
- **The floating Capture button keeps up with a fast drag.**
- **Settings hides rows this computer can't use until you search for them,** so a Mac with Read aloud off no longer says it can't speak.

## 10.32.0 - 2026-10-24

**Ghostex 10.32.0 is out.** Claude cloud sessions get their own sidebar rows, floating pages open the moment you click them with a working picture viewer, the Browser handles sign-in popups and site permissions, and Ghostex uses far less memory and CPU.

### ☁️ Claude cloud sessions

- **Run a Claude Code session on Claude's own computers and keep it in the sidebar:** pick Claude (cloud) in New Thread, choose the Claude account it runs on, and type the task; it starts on claude.ai from the project's GitHub repository on a new `claude/…` branch.
- **Each Claude account has its own claude.ai sign-in inside Ghostex,** with Google sign-in, a spinner while it loads, and Back to Settings.
- **A cloud row keeps its cloud mark in every state, and Close puts it to sleep instead of removing it,** since the session goes on running on claude.ai; close it again to take it off the list.
- **The phone lists cloud rows too,** and tapping one opens the session on claude.ai.

### 💬 Chat

- **A floating page window opens the moment you click its card,** with a spinner while the page fills in, and Ghostex warms up its web engine a few seconds after launch so even the first page fills in at once.
- **Clicking a picture in a floating page opens a viewer inside the page with Zoom, Copy and arrows, and a floating page reopens where you left it scrolled;** both were announced in 10.31.0 but didn't work there.
- **A running Subagents or Threads pill shows a pulsing yellow dot,** and Subagents counts the running ones while any run.
- **While the agent thinks, its thinking is a closed card showing the newest finished line.**
- **A tall question card keeps its choices and buttons on screen and only the question text scrolls,** and a Claude question taller than its terminal can still be answered from the chat.
- **An answer sent while the background service restarts is retried until it's back** instead of failing after 5 seconds.
- **The cards stacked above the chat box are evenly spaced,** with the same gap under the last card as under the working bar.
- **The working bar above the chat box uses the chat box's own background, and file names in the @ popup use the normal weight.**
- **The docked question card's arrow points down while it's open and up while it's folded.**
- **A forked session counts only the questions it asked itself.**
- **A long single-line message, or one that starts with a path, is sent as one paste,** thanks to @suatkocar (#274).
- **A wide terminal keeps its width while it rests in Chat View,** thanks to @suatkocar (#276).

### 🗂️ Sidebar

- **A question plus working or done shows two overlapping dots,** like the Space button, and the question dot lines up with every other status dot.

### 🖥️ Terminal

- **Cmd+A selects the terminal screen and a plain shell no longer prints `7;9u`,** Select All on an empty screen selects nothing, and other Cmd keys behave as in Ghostty, thanks to @suatkocar (#278).

### 🌐 Browser and Files

- **Sign-in popups (Google included), site permission prompts and page notifications work in the Browser.**
- **Annotate uses Agentation 3.1.2, picks inside same-origin frames, and starts in annotating mode.**
- **In light mode the Files page stays neutral instead of taking the theme tint,** and it repaints when you change the theme colour.
- **Uninstalling the Chromium runtime while it runs removes it at the next launch,** with Keep installed to undo; Reinstall on Windows works the same way.

### 🎨 Theme

- **The sidebar and the main area share one transparency by default,** and the Strength slider moves both together, keeping any difference you set by hand.
- **A custom light colour is drawn as strongly as the light presets.**

### 📸 Screenshots

- **macOS: area selection lines up with the screen and covers the menu bar and the Dock,** so the frozen picture is no longer shifted down and a drag can start anywhere.

### 🤖 Agents

- **Antigravity: a turn stays working until agy is really done,** background commands included, and Combined status no longer ends it early.
- **Settings > Agents: Update available is a filled button** like the buttons beside it.

### 📱 On the phone

- **Published pages open in a page sheet** with Refresh, the phone's own picture viewer, and a scroll position shared with the computer.
- **On iPhone the chat box stays above the keyboard when the keyboard changes height while open.**

### 🧹 Projects

- **No more Chats: Quick Terminal, `ghostex create-chat` and the Chats group are gone,** and a project in the chats folder is an ordinary project.

### ⚡ Faster and lighter

- **The background service uses about half the CPU, and its startup memory peak drops from up to 650 MB to about 270 MB.**
- **Background windows stop redrawing, hidden chats pause their clocks, and a working chat updates only its newest turn** instead of rebuilding the whole transcript.
- **Typing and new messages in a long chat cost a fraction of what they did,** and saving a setting no longer freezes the window.
- **Chat images, diagrams and pictures stop piling up in memory.**

### 📦 Smaller downloads

- **The Windows installer is about 56 MB instead of 94 MB,** and releases no longer carry the Windows portable zip.
- **The macOS download is about 5 MB smaller.**

### 🔒 Security

- **Ghostex bundles Node 24.22.1 for the October 21 Node security release,** and its npm packages are past this week's advisories.

## 10.31.0 - 2026-10-22

**Ghostex 10.31.0 is out.** Pictures in floating pages open in the chat's image viewer, waiting messages can go back to the chat box, Windows repairs itself after an antivirus removes a helper program, downloads are smaller, and Read aloud arrives as an experimental feature.

### 💬 Chat

- **Click a picture in a floating page to open it in the chat's image viewer inside the page window,** with the same buttons and zoom, and arrows (or the Left and Right keys) to step through the page's pictures.
- **A floating page closes on a second click outside,** so a stray click no longer loses it; Escape and its close button still close it at once.
- **A floating page reopens where you left it scrolled,** and a Refresh button appears at its top right when the agent changes the page's file.
- **Floating pages, table previews and diagrams open at 80% of the window's width and 95% of its height.**
- **A waiting message gets a Back to composer arrow next to its play button** for Claude Code and Grok Build: it takes the message out of the agent's queue and puts it back in your chat box, unsent.
- **Back to composer and the Up key now work for Grok Build's queued messages too.**
- **The play button on a waiting message no longer cancels the message it was clicked for,** and does nothing once the agent has already started it.
- **Arabic and other right-to-left languages read right to left in the chat box and the transcript:** such a line is right-aligned, the arrow keys follow it, and Windows no longer draws it reversed.
- **Ghostex in a browser shows Arabic, Persian and Urdu text** instead of empty boxes.
- **The pink question dot counts only the questions still waiting for you.**

### 📱 On the phone

- **Tap a waiting message's play icon to interrupt the agent and send it now,** or tap the arrow beside it to bring the message back to the chat box.
- **Read aloud works on the phone in the chats of a computer that has it on,** with its own voice and speed, and Auto-read keeps going with the phone locked.

### 🔊 Read aloud

- **Read aloud speaks the agent's final replies on the Mac and in Ghostex in a browser,** as an experimental feature: turn on Enable Experimental Features, then switch on Read aloud in Settings > Extensions > Store.
- **Auto-read in the chat's ⋯ menu reads each finished reply of the chat on screen;** choose the voice and speed in Settings > Chat.

### 🪟 Windows

- **Ghostex repairs itself when an antivirus removes one of its helper programs** instead of failing every start, and when the installed copy is gone too, it names the file and how to restore it from Protection history.
- **A background service start that hangs for three minutes is replaced on the next launch.**

### 🩺 When something goes wrong

- **Ghostex waits while its background service is still starting** instead of failing with "Could not read gxserver response".
- **Send Bug / Feedback can open a GitHub issue in your browser when the background service is not answering,** with your message and the startup diagnostics filled in and your personal details removed.
- **`ghostex bundle` collects its diagnostics even when the background service is down.**
- **A saved key or sign-in that can no longer be read says so** in Settings > Voice agent and Settings > Connectors, with a way to paste or sign in again.

### 📦 Smaller downloads

- **Linux packages are much smaller:** the x64 rpm drops from 119 to 75 MB, the deb from 92 to 76 MB, and the built-in browser component from 366 to 152 MB.
- **The macOS download is about 9 MB smaller and the Windows zip about 4 MB smaller.**

### 🩹 Fixes and polish

- **The Linux deb installs on Debian 11 again.**
- **Japanese input picks conversion candidates with Up and Down again.**
- **Quick Access's project, scope and tag pickers have a proper search field.**
- **A folded coordinator in the sidebar shows the highlight when one of its hidden threads is the session on screen,** on the computer and the phone.
- **`ghostex settings open --tab` opens Voice agent, Connectors and Workspaces.**

## 10.30.0 - 2026-10-22

**Ghostex 10.30.0 is out.** Claude Code workflows get their own card in the chat, permission requests say what is asked and why, the phone selects text in chats and terminals and keeps crash reports, and Claude account sessions no longer start signed out.

### 💬 Chat

- **Claude Code workflows show as a Workflow card:** its name, description and agent counts, each phase with its progress and description, one row per agent with its status, a preview and a live timer, and the script behind Show full script; click an agent to open it.
- **Permission requests say what is asked and why:** the card shows what the agent wants to do, which agent is asking (background helpers included), the exact command or file, and Claude's warning when it flagged the request.
- **An answered permission card no longer flashes back for a moment.**
- **File edit and write approvals from Claude Code show in the chat again,** with the file and Claude's question.
- **When Claude switches itself into Plan mode, Ghostex switches the session back to your mode;** a Plan mode you pick yourself stays.
- **Opening a finished turn's "Worked for" card lists its tool calls in one flat list,** in the order they ran, with the agent's notes in between as plain text.
- **"+N previous tool calls" sits above the last tool call,** so the earlier calls open above it in the order they ran.
- **OpenCode 2 sessions get Chat View again,** and the dimmed Chat View button names the agents that support it.
- **Stash prompt in More actions is one line,** with the number of stashed prompts in a small circle.
- **Handover headings now default to 60% color strength;** change it in Settings > Chat > Handover heading color strength.
- **The microphone always stays next to Send,** even when the chat box is narrow.
- **A question card that could not be shown disappears once the agent asks again in a readable form.**
- **Picking a Claude mode the session does not offer stops after one try** instead of cycling your mode.

### 📱 On the phone

- **Hold a message's words to select them,** with Copy, Add to Chat and More (the message's actions) in the menu, on Android and iPhone.
- **Hold a word in the terminal to select it and drag to select more,** with Copy, Paste and Select All, on iPhone and Android.
- **The phone keeps a crash report and offers to send it on the next launch,** cleaned of personal data, through Send Bug / Feedback.
- **The image viewer zooms with pinch and double tap on Android** instead of crashing on a double tap.
- **Saving an edited computer no longer crashes the app on Android.**
- **The Docs screen is now called Files,** like the computer's Files view, and lists projects with deeply nested folders.
- **The Threads sheet's rows use the sheet's normal text size.**
- **The voice screen keeps your place when you scroll up,** with a button to jump back down, and Stop talking is now Stop.

### 🎧 Voice agent

- **Choose a call mode in Settings > Voice agent:** regular, or push-to-talk with a Hold to talk button, which costs less on Grok; Settings shows the price of each, on the computer and the phone.
- **The voice agent knows which session is on your screen** when you say "this one", and when each message was sent.

### 🔐 Claude accounts

- **Sessions on your added Claude accounts no longer start "Not logged in"** when your default Claude login is signed out.
- **A session on a turned-off or signed-out account moves to a working account when it wakes,** in the same conversation.
- **Waking a Claude session no longer hangs for minutes** searching old transcripts.

### 📸 Ghostex Capture

- **Write Prompt's Send to is a dropdown that starts on the session you last used in the main window,** with the same project list and filter inside it.
- **The prompt box hides during a capture** instead of leaving a strip of it on screen and in the picture.
- **The capture panel, editor, prompt box and notes keep their border all the way round the corners.**

### 🪟 Windows

- **Menus and pop-ups resize in place:** clicking "N more" in the Threads menu no longer closes it and brings another app in front of Ghostex, and a closing pop-up hands focus back to Ghostex.

### 🗂️ Sidebar and coordinators

- **Collapsed project and collection headers count sessions waiting on your answers in pink,** on the computer and the phone.
- **The selected Space's button no longer shows status dots,** on the computer and the phone.
- **Auto Sleep keeps a coordinator awake while one of its threads is working or waiting on a question.**
- **Close After Done is no longer offered for coordinators;** their threads keep it.

### ⚙️ Settings

- **Less-used settings move behind Show Advanced:** about 27 General rows and the Workspaces, Cloud Boxes, Open In and OS Integration pages, which search still finds.

### 🌐 Remote computers

- **Remote settings see a connected Tailscale** even when its command-line tool is not on your PATH, so the Tailscale phone code appears again.

### 🧰 Installed tools

- **Beads, gh and glab installed from Settings run by name in your terminals and agents right away,** and Settings shows them as installed only when a new terminal can find them.

### 📦 Smaller downloads

- **The Files view's drawing editor is about 5 MB smaller;** pasted Mermaid text now pastes as plain text instead of becoming a drawing.
- **The onboarding pictures are about 1 MB smaller.**

### 🩹 Fixes and polish

- **Input methods in the terminal show their candidate window at the cursor as it moves** (Fcitx5 on Linux and others), thanks to @bet4it.
- **Agents Hub no longer reports "Hook scripts: 1 to fix" when there is nothing to link,** and Windows paths show as ~/.claude/hooks.

## 10.29.0 - 2026-10-20

**Ghostex 10.29.0 is out.** The voice agent comes to Windows and Linux and learns to draft, remember your last talk and show you the session it is talking about, Dictate never loses a recording, Cmd-clicked file links open at their line, and the downloads get smaller.

### 🎧 Voice agent

- **The voice agent, its panel and Dictate now work on Windows and Linux,** with the same keys and settings as on the Mac.
- **It shows you the session it is talking about:** when it reads, answers or drafts in a session, Ghostex switches to it, in any project, unless you are typing; on the phone it shows an "Open <session>" chip instead.
- **It can draft a message into a session's chat without sending it,** for you to read and send, and it asks out loud before sending anything risky or destructive.
- **It remembers your last conversation:** a Continue / Start fresh card in the call picks up where you left off with a one-sentence recap; forget it from the panel or Settings > Voice agent.
- **It answers the chat's questions for you,** by option name, number or "the recommended one", and tells you what it recorded.
- **It sees an orchestrator's threads as sub-threads** and reads one when you ask for it by name.
- **The voice panel can be moved,** and clicking the voice's name picks another voice; a small speed button next to it sets how fast it talks, from 1× to 2×, on the computer and the phone.
- **New hotkeys:** ⌃⌥V starts or ends a voice call and ⌃⌥D dictates into the chat box (Ctrl+Alt+Shift+V and Ctrl+Alt+Shift+D on Windows and Linux).
- **The headset button now sits left of Start** in the work area header.

### 🎙️ Dictate

- **Dictate never loses a recording:** it records first and transcribes after, keeps every recording, and lists them at the bottom of Settings > Voice agent to play, download, recover or transcribe to the clipboard.
- **Dictating shows as a small pill right above the microphone** with the timer, Transcribing and a ✕ to cancel (Escape cancels too), and the chat box keeps its cursor so you see where the text will land.

### 💬 Chat

- **Find (Cmd+F) searches only what you can see** and highlights the matched words instead of whole blocks.
- **A reply stays in view when a watcher, a background task or a timer wakes the agent again,** instead of folding into the next turn.
- **Clicking anywhere on the working bar above the chat box scrolls to the bottom** while the ↓ button shows; on the phone, tap it.
- **Summary mode and Stash prompt leave the chat box toolbar:** Summary mode is under More actions > View and Stash prompt is a More actions row, with the same shortcuts.
- **Skip all on a question form or page now skips every question,** even ones you had already picked.
- **Handover heading color strength** is a new advanced Settings > Chat slider that fades the colored Done, Needs you and Untested headings toward plain text.
- **A question page shows when its questions were withdrawn,** like the chat's own forms.

### 🗂️ Sidebar and notifications

- **The New terminal button is back on every project header,** next to the agent button, on the computer and the phone.
- **Every status dot is the same size,** overlapping dots get a thin ring, and Spaces and computer tabs show a dot when a session in them is waiting on your answers.
- **In-progress notices pulse their dot and end with "…"** ("Committing…", "Pushing…", "Creating worktree…") until the result arrives.

### 🧭 Orchestrators

- **Show all effort levels** is a new advanced setting: the orchestrator effort pickers offer only High and XHigh unless you turn it on, since lower levels aren't recommended for orchestrators.

### 🛠 Code view

- **Cmd-clicking a `file:line` or `file:line:column` link in the terminal opens the Code view at that line,** and `ghostex edit --goto` no longer gets lost after the Code view was closed or reloaded; if no Code view takes an open within a minute, Ghostex says so instead of doing nothing (#266).

### 📦 Smaller downloads

- **The Mac download is about a third smaller** (about 76 MB instead of 110 MB).
- **Windows: the installer no longer carries the Code editor and the WSL terminal engine;** Ghostex downloads them the first time you need them, so the first Code view or WSL setup needs internet.

### 📱 On the phone

- **Easy Connect reconnects after the app sat in the background,** thanks to @banozz0 (#265).

### 🩹 Fixes and polish

- **Windows: chat menus and pickers have one clean corner,** with and without window transparency.
- **The Settings > Appearance theme previews are rounded on all four corners.**

## 10.28.0 - 2026-10-20

**Ghostex 10.28.0 is out.** Talk to your agents out loud with the new voice agent, see at a glance which sessions are waiting on your answers, run OpenCode as an orchestrator, and hear completion sounds on Linux and Windows.

### 🎧 Voice agent

- **Talk to your agents out loud:** on a Mac, the headset button in the work area header starts a spoken conversation with Ghostex's voice agent. Ask what your sessions are doing or which ones are waiting on you, have it read you a session's last messages, send a prompt, answer a question or approve a permission prompt, or start a new agent, and it tells you when a session finishes its turn.
- **A panel under the header shows live captions of both sides** and the tools the agent runs, with Mute, Stop talking and Hang up; talking over it stops it, and it hangs up by itself after 5 quiet minutes.
- **Bring your own key:** pick xAI Grok Voice (the default) or OpenAI GPT Realtime in Settings > Voice agent, choose a voice and paste the provider's key, which is checked before it is saved and stays encrypted on your computer. Not available on Windows or Linux yet.
- **On your Android phone too:** the headset button in the top bar starts the same conversation with the computer you are looking at, and it keeps going while you switch apps or lock the phone, with a "Voice mode on" notification that has Mute and Hang up.
- **Dictate is back on the Mac:** the microphone button in the chat box and on the terminal bar turns what you say into text with xAI's speech-to-text and never sends it by itself; on Android it sits in the chat box's toolbar.

### 🔔 Sessions and notifications

- **Sessions waiting on your answers stand out:** when an agent ends its turn with questions you have not answered, its sidebar row shows the question dot and you get one notification, on the computer and the phone; answering clears it, and `ghostex sessions` shows "answer requested".

### 💬 Chat

- **The Previous question pill and question links take you to the question itself,** even in a long reply, instead of the end of the message. On the computer and the phone.
- **Answered questions show their number in the same tile as the card's icon,** lined up under the title.

### 🧭 Orchestrators

- **OpenCode 2 can be an orchestrator:** pick it in New Orchestrator or run `ghostex orchestrator create --agent opencode` (#261), and the sidebar's Make Orchestrator now offers every agent an orchestrator can run on, on the computer and the phone.
- **A new OpenCode chat sends its first message** instead of leaving it waiting in the queue.

### 🖥 Terminal

- **Bold text uses a heavier font** is a new Settings > Terminal switch (on by default, under Show Advanced): turn it off and bold text keeps your normal font weight, so it stands out by color only. Ghostty's `bold-color`, `font-style-bold` and `font-variation-bold` in Ghostex's terminal config work too (#264).

### 🛠 Code view

- **When another program holds the Code view's port,** the card names it and offers "Close it and retry" instead of "VS Code didn't start in time"; on Windows it asks for permission when it needs to.
- **A Code editor another computer starts here gets its own port** and ends when that computer disconnects, so a dropped SSH connection no longer blocks your own Code view.

### 🐧 Linux and Windows

- **Completion and copy sounds play on Linux and Windows:** the packages now include the sounds and the app plays them (#260).
- **The Linux x64 .rpm installs with dnf again.**
- **The Resources panel lists your servers on Linux.**

## 10.27.0 - 2026-10-19

**Ghostex 10.27.0 is out.** Every one-line card in the chat gets one clean look, you can edit the orchestrator playbook for all projects or one project, Settings gathers its add-on pages into an Extensions group, and one notification bell covers every connected computer.

### 💬 Chat

- **Every one-line card looks the same:** "Worked for", "Previous turn", Message from and to, background commands, model and effort changes, compactions and answered questions are all 44px cards with one font and background and a square icon on the left; their status (Delivered, Queued, Waiting, Answered) is a pill on the right, and none has a chevron. On the computer and the phone.
- **Question cards show what is waiting on you:** a question waiting for your answer leads with a checklist and a yellow "?", an answered one with a question bubble and a green check, and the edited files card with a pencil.
- **Question numbers sit at the right of each question** in the chat's questions form and on pages, and an unanswered question on a page shows the yellow "?" too.
- **The conversation ends right above the working card,** without the extra gap that sat under the last message.

### 🧭 Orchestrators

- **Edit the orchestrator playbook:** Settings > Chat > Orchestrator playbook changes the playbook every orchestrator follows, a project can have its own in Settings > Projects that also covers its worktrees, and New Orchestrator shows and edits the one it will use.
- **Orchestrators you already have follow an edited playbook,** Reset to Default (click it twice) brings back Ghostex's own, a switch turns an edited copy off without losing it, and the editor tells you when Ghostex's playbook changed since you edited yours. From a terminal: `ghostex orchestrator playbook` and `ghostex orchestrator set-playbook`.

### 🧩 Settings and extensions

- **An Extensions group at the bottom of Settings:** Store (the page that was called Extensions), Workspaces, Cloud Boxes, Connectors, Actions, Open In, OS Integration and Debugging sit in one collapsible group that remembers whether it is open, and a search opens it.
- **Connectors, OS Integration and Debugging can be turned off in the Store** like the other built-in extensions; turning Connectors off also turns off `ghostex connectors`.
- **Popups inside Settings close with the same round X as Settings itself,** shown when the pointer is near their top.
- **Sections in the Settings sidebar fold with the same animation as projects in the sidebar.**

### 🌐 Remote computers

- **One notification bell for every connected computer,** with All, This computer and Remote tabs: a remote notification names its computer, and clicking it switches the sidebar to that computer.
- **Switching computers reopens the session you were last on there,** the way switching Spaces does.

### 🐧 Linux

- **Ghostex comes for Linux ARM64:** a .deb, an .rpm and a tarball for 64-bit ARM computers sit next to the x64 downloads.

### 🩹 Fixes and polish

- **The Subagents pill no longer counts stopped or interrupted subagents as running:** subagents stopped with TaskStop or Stop all, or finished in an unusual way, leave the count, so their timers no longer grow for hours (#259).
- **A codex typed in a plain zsh or fish terminal stays off Codex's shared server** even when mise or another tool reorders your PATH.
- **Bordered tab switches keep their rounded corners** when the first or last tab is selected.

## 10.26.0 - 2026-10-18

**Ghostex 10.26.0 is out.** The chat's working indicator becomes one steady card above the chat box, Copilot, Cursor, Grok and OMP work fully from the chat, model menus read each agent's own model list, orchestrators run from a skill with an agent of your choice, and a long list of fixes from your bug reports.

### 💬 Chat

- **One working card above the chat box:** what the agent is doing, the running tool's name and the pills (Threads, Background, the ? question button, Delayed Send) sit in one card right above the chat box, so the conversation never jumps or scrolls under it; each pill opens its own menu, and a finished turn reads "Worked for 12s".
- **The model pill shows the full model and effort:** it grows to fit the name when there's room, and hovering it names the provider, model, effort and context in full.
- **Indented lines in agent replies keep their indentation** in the chat on the computer and the phone, while lists, quotes and code blocks render as before.
- **Edit › Copy, Cut, Paste and Select All work in the terminal and the chat,** enabled only when they can act, so apps that read your selection through Edit › Copy get it, thanks to @banozz0.
- **With several computers connected, each computer's chats show that computer's own model lists.**
- **A Claude session's model chip reads only its own status line,** not another session's footer that an agent printed in the conversation.

### 🤖 Agents

- **Copilot, Cursor, Grok and OMP work from the chat:** approvals and questions show as chat cards, Stop really stops, and each gets its own slash commands, mode picker, context meter and Fork where the agent supports it. Copilot's conversation shows in the chat for the first time.
- **Model menus read each agent's own list:** Codex, Cursor, Grok and Antigravity menus come from the CLI's own model list, refreshed every 10 minutes, with older versions folded under Legacy models.
- **Hermes 0.22 works in the chat again,** and Pi's queue no longer cuts a running turn short.
- **Antigravity's Plan mode no longer lands in auto-approve,** Codex's plan mode turns off from the chat, and a model the agent refused shows what it's really running.
- **Long chat messages and briefs reach OMP 18.11 again:** Ghostex now recognises the 📄 chip OMP shows for a long paste.
- **ZCode:** answers to its question picker reach it from the chat, a Start Agent brief is sent instead of waiting forever, and moving a draft into the chat takes 2 seconds instead of failing after 16.
- **A codex you type by hand in a Ghostex session no longer locks its conversation:** it runs without Codex's shared background server, so Ghostex's own resume never shows "This conversation is open in another app".
- **Codex:** a session Codex didn't name gets a quiet name a minute after its first prompt, a session restored by its title finds its conversation, a session that never got a prompt wakes fresh, and "Enable full access?" shows in the chat.
- **Grok, Antigravity and OMP sessions slept before their first prompt wake properly,** and Copilot keeps its real conversation when it resumes.
- **Agent CLI updates never dead-end:** Ghostex falls back to the CLI's own updater, Copilot and Pi on Windows update, Hermes reports its update state, and OMP installs its own binary.
- **Search by prompt finds Antigravity, Hermes, Copilot, Droid, OMP and ZCode prompts** and resumes their sessions.

### 🧭 Orchestrators

- **Orchestrators run from the ghostex-orchestrator skill:** New Orchestrator gets an agent dropdown (Claude, Codex, ZCode, Cursor, Grok, Copilot, Antigravity, Pi and OMP), High or XHigh effort with XHigh by default, and an (i) that explains what an orchestrator is for.
- **An OMP thread reports to its orchestrator once per turn,** not at every pause while it works.
- **Orchestrators can answer without markers:** an advanced, not-recommended setting in Settings > Chat > Orchestrators answer without markers; Show marker emojis is an advanced setting now too.

### 🐞 Send Bug / Feedback

- **Large screenshots send:** up to five screenshots of 5 MB each, the same budget as `ghostex feedback send`.
- **The investigating agent starts on the computer that has the reported session,** including a remote one.
- **Images can be dropped onto the dialog,** and a screenshot copied from CleanShot pastes as an image instead of its file path.

### 🔌 Connectors

- **Each workspace can sign gws in with its own Google OAuth client:** Settings > Connectors > Choose client…, or `ghostex connectors gws client <client_secret.json>`.
- **Connector sign-ins copy their one-time code and show it large,** with Copy and Open page again, and Settings stays open when you switch back from the browser.
- **A Composio read whose tool name puts the noun first runs without an approval card.**

### 🐧 Linux and Windows

- **Linux: dead keys (~, ´) no longer freeze the terminal** on Wayland and X11.
- **Windows: the portable zip runs as its own Ghostex** beside an installed one, with its data, ports and lock next to itself, and it leaves the installed Ghostex's agent hooks alone.
- **Windows: a Claude Swap update, reinstall or uninstall waits for running sessions** instead of breaking cswap.
- **WSL: Ghostex no longer reads WSL as unavailable because of Windows PATH entries,** and WSL startup errors say what failed, thanks to @Dev-Mriganka.
- **Windows: commit message generation and Generate Name work under PowerShell.**

### 🩹 Fixes and polish

- **The Settings window no longer lights up the sidebar rows behind it** when you move over its menu.
- **Ghostex web: the New session menu starts agents,** and the chat's More actions (Rename, Sleep, Fork, Full Reload) work.
- **`ghostex board start-work` types the card's prompt into the new session,** so an agent started from the command line or an outside orchestrator gets to work instead of waiting at an empty prompt.
- **One-shot jobs (commit messages, Catch me up, titles) run on the session's account or your default,** never a disabled one.
- **The sidebar's bottom row sits a little higher above the window edge.**

## 10.25.1 - 2026-10-17

**Ghostex 10.25.1 is out.** Agents start without stopping at a "Do you trust this folder?" prompt, the chat status line stays on one row, and the phone's Catch me up moves into the ⋯ menu.

### 🤖 Agents

- **Agents no longer stop at a "Do you trust this folder?" prompt:** before Claude Code, Codex, Cursor CLI, Copilot, Gemini, Grok Build, Antigravity, Pi or Factory Droid starts, Ghostex marks its project or worktree folder as trusted, and it never trusts your home folder or anything above it. Turn it off in Settings > Agents > Trust project folders automatically.

### 💬 Chat

- **The status line stays on one row** and scrolls sideways instead of wrapping, on the computer and the phone; on the computer a vertical mouse wheel over it scrolls it too.

### 📱 On the phone

- **Catch me up moves into the ⋯ menu** above Side chat, and the chat box no longer shrinks while you scroll.
- **Move left and Move right in a machine tab's long-press menu** reorder the machine strip.

## 10.25.0 - 2026-10-17

**Ghostex 10.25.0 is out.** Update Ghostex on your other computers from anywhere, find any project file with Cmd+O, open CSV, JSON, PDF, SQLite and font files right in Files, chat with OpenCode 2 with live replies, and the phone reconnects on its own after being in the background.

### 📂 Files

- **Cmd+O finds files:** Quick Access has a Files tab that searches every project's files, the current project first, and Cmd+5 switches to it while Quick Access is open; Enter opens the file in Files.
- **Settings > File opening has two dropdowns,** one for HTML, Markdown and images and one for every other file, offering Files, the Code view, VS Code, Cursor, Zed, the JetBrains IDEs and the other editors you have installed; your earlier Markdown, HTML and image choices are kept.
- **CSV and TSV files open as a table** you can sort by column and copy from, with a Raw button for the text.
- **JSON files get Format, Minify and a Tree view** that folds, searches and copies a value's path.
- **PDFs open in the built-in PDF viewer,** AVIF pictures show like any other picture, and font files open as a preview with sample text, weights and their characters.
- **SQLite databases open read-only:** pick a table to page through its rows or run a SELECT query.
- **Dockerfiles, PowerShell scripts and Terraform files are coloured,** and so are .env, .gitignore, .ini and .jsonl files; notebooks open in the Code view.
- **Zip, Office and other files Files can't show open in their own app** instead of a "not previewed" message.
- **Typing in a long Markdown file with notes stays fast,** and undo and redo update the view.

### 💬 Chat

- **Every file in the chat has Copy Path and Open File Location,** and Open in Files works for every file except folders and media; on the phone Copy Path is in the long-press menu.
- **Grey thinking** (Settings > Chat, off by default) shows the agent's thinking in grey and its replies in the full text colour, on the computer and the phone.
- **The Previous question pill shows an amber dot that pings** when a question arrives and every 30 seconds while any is unanswered.
- **When an agent writes questions Ghostex can't show,** Ghostex asks it once to send them again in the right format.
- **An interrupted turn reads "Agent was interrupted",** and Skip all is a soft fill so it no longer looks disabled.
- **A Claude chat resumed after a while keeps its last reply visible** instead of folding it away behind a long Worked time.
- **Page questions show a green check as soon as you answer them,** and questions you already answered or that were asked again no longer come back as unanswered.

### 🌐 Remote computers

- **Update Ghostex on a remote computer** from Settings > Remote, its tab in the sidebar or `ghostex app-update`, with progress, while its agents keep running; turn on Keep this machine up to date to install updates while none of its agents is working. It works on computers running this release or later, so update older ones once by hand.
- **Pages, localhost pictures and Browser links from a remote session open through the connection to that computer** instead of this computer's 127.0.0.1.
- **The Code view opens for a session on a remote Mac** from any computer, including Windows.

### 🤖 Agents

- **OpenCode 2 chats stream replies and reasoning live,** and accept-all, resume, prompt search and the installer work with OpenCode 2; OpenCode 1 is no longer supported.
- **Windows: Hermes Agent can use its tools again;** its hooks no longer block every tool call.
- **An agent CLI install or update that is refused says why.**

### 🧭 Browser

- **A phone button in the Browser toolbar shows a tab at phone or tablet size,** with an optional mobile user agent, saved per tab.
- **macOS: clicking a saved autofill suggestion fills the field,** and so do Down and Enter.
- **The Browser no longer offers to save passwords** or sign you in automatically.

### ⚙️ Settings

- **Settings stays open when you switch apps** and reopens on the same page, scroll position and open form; the Add machine dialog keeps what you typed (not the password) across restarts.
- **The Actions, custom agent, Cloud Boxes, Extensions and Add account forms reopen with what you typed,** never a sign-in code or secret.
- **The Theme page's + square opens the colour picker,** and Colourfulness sets how deep a custom colour is.

### 📱 On the phone

- **The phone reconnects on its own after being in the background,** instead of needing a force-quit.
- **iOS terminal: a long press always shows Paste,** Cmd+V on a keyboard pastes without asking each time, and a multi-line paste into a program without safe paste asks first, on Android too.
- **Wide tables in chat scroll sideways.**
- **The web preview has a Desktop site switch,** remembered for each site.
- **The Machines list shows each computer's Ghostex version** and can update it.
- **Links, pages, pictures, video, audio, PDFs and drawings from a computer open through the phone's connection to it,** from anywhere on that computer.

### 🩹 Fixes and polish

- **Capture no longer crashes on a Mac without Screen Recording permission,** and its windows have no traffic lights.
- **Restarting or updating Ghostex never leaves gxserver stuck,** so the app reconnects within seconds.
- **Tooltip text is centred** instead of sitting low.
- **The Notifications panel has more room around its title.**
- **Start Agent in Send Bug / Feedback runs in the Ghostex settings folder,** which every agent trusts.
- **Connectors (experimental): Settings > Connectors, per-workspace gh and gws sign-ins,** and the Connectors helper no longer slows Ghostex down.

## 10.24.0 - 2026-10-16

**Ghostex 10.24.0 is out.** Send Bug / Feedback can hand your report to an agent that gathers the details and files it, and it's on the phone too; question cards send blank questions as skipped and can send on a single pick; programs can report their own session status; Windows gets a real choice of window blur and a transparency strength that goes all the way to clear; and Source opens again for WSL projects.

### 🐞 Send Bug / Feedback

- **Send Feedback is now Send Bug / Feedback,** and it asks for your GitHub username first, so GitHub tells you when your report is fixed: the issue opens with "Reported by @you".
- **Collect more data with an agent:** turn it on and Start Agent hands your description and screenshots to your default agent, which gathers the version, settings and logs that help, shows you the full draft in its chat, and files the issue only after you say yes.
- **The phone has Send Bug / Feedback too,** in the Sessions menu after Settings, with screenshots from your photos or the clipboard. It posts even when it can't reach your computer, and while a computer is connected it can start the agent there.
- **Agents can file an issue themselves** with `ghostex feedback send`, which also shows the exact request with `--dry-run`.

### 💬 Chat

- **A question you leave blank is sent as skipped,** so a form goes out with Send answers whatever you answered; the separate Skip row on every question is gone, and Skip all still sends at once. On the computer, the web and the phone.
- **Send when you pick an answer:** turn it on in Settings > Chat (under Show Advanced) and a card that asks one single-choice question sends the moment you pick, thanks to @larik-PR.
- **Skip all and Send answers show their shortcuts in a quick tooltip** instead of key labels, and Skip all wears Send's colours a shade darker.
- **Claude's dialogs become numbered choice cards,** with rare actions folded under More, and Claude menus with tabs or bullets get clickable rows.
- **A tool call or file edit waiting for your approval opens by itself,** showing its command or diff, and folds back once you answer.
- **The panels above the composer become one row of pills** on the Working line (scroll to bottom, previous question, threads, tasks, subagents, background work), each opening its own list.
- **Pictures in a reply show as a filmstrip,** pictures in your own messages are small thumbnails again, and question tags are outline pills that show whether they were answered.
- **A connection or server error retries quickly first** and shows as a card with the retry state, Retry now and Stop retrying.
- **An agent that couldn't start shows the start command's error lines** instead of waiting at Starting.
- **A described tool call reads its description in every mode,** and with Simple mode off the work under each reply starts open.
- **Files and links moves into the ⋯ menu,** and Maximize chat box and Files and links get hotkeys.
- **The zoom keys change one saved chat zoom** that every chat follows, and messages from or to an orchestrator show its crown.

### 🚦 Session status

- **Programs can report their own status:** Claude Code 2.1.295 and later, Codex betas and your own scripts send it, and Settings > Sidebar > Session status from picks Detection, Combined or Program status only.
- **A session whose program reports an error gets a red dot,** and its long-press menu on the phone shows the program's own status line.

### 🪟 Windows

- **Blur on Windows:** with Desktop and windows behind the glass, pick Acrylic, Plain blur or Off in Settings > Theme > Transparency; Acrylic now stays blurred when Ghostex isn't the focused window.
- **Transparency Strength goes from nearly solid to fully clear** across the whole window, including an empty work area and session placeholders (on every platform).
- **Source opens for WSL projects again:** Ghostex no longer gives up while it prepares the Linux editor, and it clears a VS Code an older version left holding its port.
- **Ghostex installs its own build of Claude Swap on Windows,** which shares history between accounts and adds folder trust to session profiles.

### 🎨 Theme and Settings

- **Background opacity and Background blur** in Settings > Terminal make terminals see-through on their own, and the strip under a terminal's agent bar matches them.
- **A calmer Theme page** with Appearance preview cards, one Transparency choice and smaller colour squares.
- **Every tooltip is a small menu with key caps,** frosted under window glass.
- **Settings opens bigger,** Accounts is a list with a detail page and one-click Reconnect, and an account's Enabled switch keeps it saved but out of use.
- **Dragging an expanded row in Settings > Agents collapses it first,** and the Extensions page links to the related settings.

### 🧭 Orchestrators

- **Threads rename themselves** after the area they own, and a thread can be unlinked into a standalone session.
- **Orchestrators can see and fix accounts:** `ghostex accounts` lists every account with its usage, and `ghostex agents switch-account` and `ghostex agents reload` move or restart a stuck thread.
- **A restored session keeps its launch settings, account and model,** and a restored orchestrator keeps its threads and notes.

### 📂 Files

- **A wrap button replaces Refresh,** and open files follow changes on disk, like VS Code.
- **A code file fills the view,** with the path shown once and a see-through gutter under window glass.

### 🔌 Connectors (experimental)

- **Each workspace can connect apps** through Executor or Composio, sign them in and run tools that only read. Turn on Enable Experimental Features to see Connectors.

### 📱 On the phone

- **On iOS a long press on the terminal opens Paste,** and it pastes without the Allow Paste prompt.
- **Easy Connect finds Ghostex on a Windows computer where it's installed just for you,** and shows a computer's errors as plain text.
- **The Android app is smaller:** the APK ships for 64-bit phones only, compressed.

### 🩹 Fixes and polish

- **An old file Ghostex can't move into its new storage folder no longer stops it from starting** (#231).
- **Leaving an empty chat never closes it** (#236), and the first-run intro opens on a still picture with Play and fits small screens (#237).
- **A session whose worktree folder was deleted reopens in the project folder.**
- **Skills show one row per skill in the Agents Hub,** with one shared copy in ~/.agents/skills.
- **ZCode sessions show Working and Attention again,** chat sends reach ZCode 3.15, and a failed ZCode turn no longer leaves its session working.
- **A Claude conversation moved into Claude's background daemon keeps its chat,** and taking back a queued Claude message works with an empty queue.
- **Codex's /status shows its output every time,** and /diff's text reaches the chat.
- **`ghostex logs` shows the newest lines,** and `ghostex remove-project` takes a project's name or path.
- **Cmd+Backspace clears the line like Ghostty,** and the web app on a Mac gets the Mac editing keys and Cmd shortcuts.
- **Linux: a click inside a page window no longer closes it.**

## 10.23.0 - 2026-10-14

**Ghostex 10.23.0 is out.** Question forms take a closing note and answers show at once, sent agent messages turn Delivered when they arrive, orchestrators get Sleep Inactive Threads and editors for their goal and memory, closed sessions come back from anywhere, SpaceO gets a guided permission setup on macOS, and agents start properly under WSL with zsh and Powerlevel10k.

### 💬 Chat

- **A question form with more than one question ends with an optional notes box** for anything else you want the agent to know; it arrives with your answers. On the computer, the web and the phone.
- **Answers show at once:** a question form or page reads Answered the moment you send, and your answers appear right away as a pending card that settles once the agent has them.
- **A Previous question ↑ button** beside Scroll to bottom jumps to the next unanswered question; turn it on in Settings > Chat > Previous question button. Q-tags in an agent's reply (Q80) link to the question they name.
- **A message one agent sends another now turns Delivered** once the other session takes it, or Not sent with the reason, instead of staying on Waiting for agent. On the computer, the web and the phone.
- **In summary mode the turn that is still running shows its work open,** with the running command visible, and folds into the reply once the turn ends.
- **Simple mode names a tool call by the description the agent gave it** instead of the tool's name.
- **An agent that can't start says why:** a missing account login becomes a card with Switch account, Sign in and Try again, and a message waiting for that agent goes out once it is up.
- **Antigravity CLI's Run this command? panel becomes a permission card in the chat,** and its folder-trust card answers from the chat again.
- **Cmd+Enter on a folder-trust card picks Yes, I trust,** and links in the chat no longer show an underline.
- **A marked section's label stands on its own line,** with the text that followed it underneath.

### 🧭 Orchestrators

- **Sleep Inactive Threads** on an orchestrator's right-click menu sleeps every one of its threads that is idle. On the computer and the phone.
- **Goal & Instructions and Memory editors** open from an orchestrator's menu, and a thread's menu has Mark Thread Done and Reopen Thread, each saying why when a session can't close or wake. On the computer and the phone.

### 🗂️ Sessions and sidebar

- **Closed sessions come back from anywhere:** `ghostex previous-sessions` lists them and `ghostex restore-previous-session` restores one, and the phone's session search lists closed sessions and restores the one you tap.
- **Every project always shows all its sessions:** the compact list and Show more / Show less are gone, on the computer and the phone.
- **Send Feedback moved into the sidebar's More options menu,** under Join Discord, and takes an optional GitHub username so you hear back on GitHub when your report is fixed.
- **Sleep Below skips sessions that are running a shell command or asking a question.**
- **A row's menu opens where you right-clicked,** or lined up with the button that opened it.
- **Session hotkeys act on a focused side-panel view:** with Kanban, Files or the Browser focused, Close, Previous/Next Tab, Sleep, Reload, Cmd+F and Cmd+R work on that view.

### 📂 Files

- **Open With starts with Show in Folder** for a file on your computer, which shows it selected in File Explorer (Finder on a Mac).

### 🔐 macOS permissions

- **SpaceO and Fast Computer & Browser Use each ask macOS for their own permissions,** and Settings > Integrations shows Granted, Not granted or Needs restart for each one.
- **A guide beside System Settings walks you through SpaceO's permissions:** drag SpaceO from the tag into the list, it moves to the other side when there is no room, and SpaceO restarts by itself once its agents are done.
- **SpaceO updates from the same Update button as Fast Computer & Browser Use.**

### 🤖 Agents and accounts

- **Codex's Update now updates the copy your sessions actually run,** with the tool that installed it, then restarts Codex once it is idle.
- **`ghostex create-agent` and the board set an Antigravity CLI worker's model and effort at launch.**
- **Switching a session's account answers the folder-trust prompt once,** including for an account that never ran in that folder, and Sign in again works when the default Claude profile is signed out.

### 🐧 Linux and Windows

- **Agents start properly under zsh with Powerlevel10k:** Codex no longer quits with "stdin is not a terminal" in WSL (and on Linux and macOS), thanks to @omegafrog for the report.
- **WSL sessions no longer take `C:\WINDOWS\system32\wsl.exe` as their name;** sessions already named that way go back to their usual name.

### 🖥️ Terminal

- **Ghostex terminals have their own Ghostty config,** so Settings > Terminal never writes to the Ghostty app's config again; your current look is copied over once, and Import from Ghostty brings over fonts, spacing and the cursor whenever you want.

### 🎨 Look

- **Every text button in the app's dialogs, Settings and chat cards is filled;** secondary actions take one neutral fill, on the computer and the phone.
- **Settings > Chat: Show marker emojis comes before Marked sections style,** and Preview is a labelled button beside the style dropdown.

### 🩹 Fixes and polish

- **`ghostex show` embeds images a page points to by a relative path,** and a page with inlined images is no longer refused for its source size.
- **Closing a session ends the messages it was holding,** so it can't come back by itself.
- **Starting an agent that is turned off in Settings > Agents from the CLI is refused** and names the agents you can use, unless you pass `--allow-hidden`.
- **Settings' scrollbars look and sit like the chat's,** and the rail's no longer covers its rows.
- **The Goal & Instructions and Memory editors stay open until the save succeeds.**

## 10.22.0 - 2026-10-13

**Ghostex 10.22.0 is out.** A Files and links card lists everything a session mentioned, the Kanban board scrolls with a mouse and opens in a window of its own, the Work panel shows formatted Markdown, and Ghostex has a new app icon.

### 💬 Chat

- **Files and links:** a link button in the chat box's toolbar opens a card listing every attachment, file and link the session mentioned, with a filter and counts; each row opens its item or jumps to the message that mentioned it. For an orchestrator it covers its own chat and every thread, grouped by thread. On the computer, the web and the phone.
- **Catch me up shows only while the chat box is empty,** fades in and out, and reads the last 30 agent messages.
- **A tool group's line** is the same thin hairline as the Worked fold's.
- **macOS: Cmd+V pastes into the chat box again** instead of into the terminal behind the chat, thanks to @banozz0.

### 🗂️ Kanban

- **The board scrolls sideways with a mouse:** drag the bar under the lanes or use Shift+wheel, each lane has its own scrollbar, and dragging a card to the board's edge scrolls the board, thanks to @landygg.
- **Open in New Window** moves the board to a window of its own, for a second screen; the panel shows Show Window and Bring Back, and the window follows the project you switch to, thanks to @landygg.

### 🧩 Work Mode

- **The Work panel shows Markdown:** ticket descriptions and comments, Slack messages and pull request bodies show headings, lists, checklists, tables, code and links.
- **Video comes right after PR** in the team flow, and "Working thread" is now an optional "Slack thread" step: an optional step shows a grey "?" until it's done. Mark any step optional in Settings > Workspaces > Team-flow steps; a team's owner runs `ghostex team deploy` once so the team can save it.
- **A session card shows its ticket's new pull request** within moments of it being opened, instead of minutes later.

### 🌸 App icon

- **A new seven-petal app icon** on the computer and the phone.

### 🩹 Fixes and polish

- **macOS: the sidebar button sits further from the window buttons,** thanks to @TheOrcDev.
- **An account is no longer marked disabled** because a CLI started by hand in a session's terminal was refused on a different login.

## 10.21.0 - 2026-10-12

**Ghostex 10.21.0 is out.** A Catch me up button tells you where a session stands, a message an agent queued comes back to your chat box with ↑, renaming a session shows the new name at once, messages between agents name the other session, and on Windows a restart or update takes over in seconds instead of showing the startup dialog.

### 💬 Chat

- **Catch me up:** a button at the top right of the chat box has a small model read the session's recent conversation and shows a coloured handover (what needs you, what's done, what's in progress) in a card above the chat box, with Refresh, Copy and Close. Off by default: turn it on in Settings > Chat > Catch me up button.
- **Back to composer:** a message Claude Code is still holding in its queue gets Back to composer in its actions, and ↑ in an empty chat box takes back the newest one, like ↑ in Claude's own input. Its text and pictures are added to your draft unsent, and any other queued messages stay queued.
- **Messages between agents name the other session:** a row reads Message from "<session>" or Message to "<session>" and opens to the whole message; one command that sends the same message to several sessions is one "Message to 2 sessions" row listing each recipient, and a session that can't be found reads "another agent" instead of a raw code.
- **Answered question forms fold to one line** with their title and Answered (click to open the form again), and your answers below read as plain text, each question with your answer under it; the agent's own question receipts look the same.
- **Needs you is orange** in marked handovers, so it no longer looks like In progress.
- **Section labels wrap and their links work:** a long marked label (for example a pull request title with its link) wraps like a paragraph and its link is clickable.
- **A `!` command's copy button** floats outside the bubble on its left, like other messages, and the bubble no longer says Running.
- **The Worked row** shows only its tool-call and file counts; a failed call still shows on its own row.
- **The text caret is 1 pixel wide** in the chat box and every text field.

### 📋 Sidebar

- **Renaming a session shows the new name at once,** and the agent's confirmation reaches every computer and the phone within about a quarter second instead of 3–4 seconds. If the agent never takes the name, the old one comes back with a shake and Rename reopens with the name you tried.

### 🧭 Orchestrators

- **A message to a sleeping thread wakes it** and keeps retrying until it's delivered, and reopening a thread wakes it too; a message that waited more than a day is marked Not sent instead of waking an old session.
- **Handovers list each thread once,** under Kicked off or In progress, and question numbers keep counting across the whole conversation.

### 📱 On the phone

- **Hold a message to see its actions:** copy, edit, Back to composer, rewind and the rest open on a long press, in the main chat and the subagent viewer, and nothing shows under a message until you do.

### 🪟 Windows

- **Restarts and updates take over in seconds:** a leftover gxserver of an older build is replaced right away, and startup checks only the sessions that need it, so Ghostex no longer waits minutes or shows the startup diagnostics dialog.
- **Hovering a message while typing no longer blinks** its buttons and time.

### 🩹 Fixes and polish

- **Sending feedback says why GitHub refused it** instead of a generic "try again", and a refused send can be sent again right away.

## 10.20.1 - 2026-10-11

**Ghostex 10.20.1 is out.** Messages with pictures wait for a slow-starting agent too, sessions move to an account with room faster when they hit a usage limit, and chat cards sit darker.

### 💬 Chat

- **Messages with pictures wait for a slow-starting agent** instead of giving up after 40 seconds; Ghostex keeps its own copy of each picture until the message goes through.
- **Chat cards sit darker** and question cards use a softer yellow, matching the question cards on agents' pages.
- **A finished background task just says it completed;** "exit code 0" and the duration are gone, and a failed task still shows its exit code.

### 🤖 Accounts

- **A session that hits its usage limit moves to an account with room within about 30 seconds,** instead of waiting minutes for a fresh usage reading.
- **A sleeping session wakes on an account with room** when its own account is already at its limit.
- **When every account is full,** the chat shows a card saying which limit was hit and when work continues, and the bell gets one notification.

## 10.20.0 - 2026-10-11

**Ghostex 10.20.0 is out.** Agents ask you questions as a form right in the chat, a message you send while an agent is still starting waits and goes through on its own, chat cards get a new look (questions, notices, agent messages, file changes, page previews), `/resume` and Ctrl+Enter interrupt-and-send work from the chat view, Ctrl+V no longer freezes Ghostex on Windows, and Work Mode can start Claude Code in the cloud.

⚠️ **Teams:** run `ghostex team deploy` once after updating, so teammates' cloud sessions show on the Work page (team functions version 5).

### 💬 Chat

- **Questions as a form in the chat:** agents ask several questions at once in one card: click to pick (nothing preselected), "Other / none of these" with a note, text answers, one Send (or Ctrl/Cmd+Enter). Your picks are kept until you send, answers wait while the agent is busy, and the card turns green once answered, with each answer under its question.
- **Question pages for visual choices:** agents' HTML pages can ask about mockups, with a Pick button and a note box at each mockup and each question right under what it asks about. The page's question cards look like the chat's and fill the page width; drafts are kept if you close the popup, and it closes once you send.
- **Messages wait for a slow-starting agent:** a message you send while the agent is still starting stays in the chat and goes through on its own as soon as the agent is ready, even if you close the app. You can edit or delete it while it waits.
- **Agent messages are one-line rows:** a message from or to another agent shows the agent's logo, the first line and its status (a check once delivered); click it to read the whole message, and Go to session appears on hover.
- **New notice and approval cards** with a coloured icon for info, warnings, errors and successes.
- **Page previews:** a page card shows a picture of the page once you've opened it in the floating window, and the file name until then.
- **File change cards:** a header with the files' folder, totals and a ratio bar, one row per file with a change bar (the icon's colour tells an edit, a new file and a deletion apart), opening to a diff with line numbers; Review all opens the Code view's Source Control.
- **Finished turns:** "Worked 16s" with rounded chips for tool calls, files and failures on the right, and tool rows with icons, durations and a status mark.
- **`/resume` from the chat:** Claude Code's and Codex's conversation picker shows as a card you drive with ↑/↓, typing, Enter or a click; other agents' pickers show live in a card that takes the keyboard until you hand it back.
- **Interrupt & Send:** Ctrl+Enter (or right-click Send) stops the agent's turn and sends your message right away; on the phone, hold Send while the agent works.
- **Background tasks:** each running task shows what it's doing with a timer (two or more fold into one row), the working indicator always comes first, and the finished row says how long the task ran.
- **Marked handovers:** orchestrators and their threads mark each part of their handover with ❓ ✅ ⚠️ 🛫 🔄 🧪 🚀 🛑 (Settings > Chat > Marked handovers in every session extends it to all agents), and the chat colours those sections in the style you pick. Settings > Chat > Show marker emojis (off by default) keeps the emojis next to the coloured titles.
- **The chat's scrollbar matches the Files view's:** inset from the edge, a little wider when you point at it.

### 🧭 Orchestrators

- **The Threads card lists working threads first;** Show recent adds the latest finished ones, then 30 more at a time.
- **Orchestrators ask you their questions as a form in the chat** (or a page when there's something to look at), bring their threads' questions and pages to you, and list every running thread in their handover.

### 🪟 Windows

- **Ctrl+V no longer freezes Ghostex** when the app you copied from is slow to hand over its data (Office, Remote Desktop, screenshot tools), in the chat, terminals, dialogs and Kanban.
- **Codex and Antigravity hooks run on Windows again,** so their activity and transcripts reach Ghostex.

### 🤖 Agents

- **Antigravity chat no longer stalls** while it has a background task running.
- **An agent started inside a session can no longer take that session over.**
- **The Claude usage card says when its numbers are old** ("Last known", "Last updated 3 days ago") instead of claiming live limits.

### 🧩 Workspaces and Work Mode

- **Start in cloud (Claude Code), Link to current session and Open in terminal** for cloud sessions on the Work page.
- **Linear pages stay in a workspace's browser,** and a site's question is a bar on its page instead of a dialog; Settings > Workspaces > Site permissions can forget your answers.
- **Assigned to me keeps all your tickets, Clean up works on Windows,** and work-card buttons never shrink.

### 🎨 Look and setup

- **The sidebar's bottom bar holds the workspace switcher and Send Feedback** on the left, and Commands (a lightning button) and Settings on the right; the Spaces row sits centred without a background.
- **Menus close when you click their button again,** and sidebar menus open 3px below their row (the workspace menu opens above its button).
- **Your views can be deleted** from the view editor, with a confirmation.
- **Setup's last page sets Agent approvals** (Keep default / Skip permissions).
- **The blue attention outline's top line shows** at any display scale, and an orchestrator's thread count lines up with the time.

### 📱 Phone

- **The phone chat matches:** question forms, agent message rows, notice and approval cards, page previews, file change cards, the new turn look, the `/resume` card, background task rows, Interrupt & Send on a held Send, coloured handovers and the marker emoji switch.

## 10.19.0 - 2026-10-10

**Ghostex 10.19.0 is out.** A new Skills menu shows Ghostex's skills in the chat and terminal, the Work page gets two-line rows, Group by and a one-row filter bar, each workspace window keeps to its own sessions, browser sign-ins in workspaces stay saved, and Colourfulness gets finer steps.

### 💬 Chat and terminal

- **Skills in the ⋯ menus:** the chat's More actions and the terminal's ⋯ menu list the Ghostex skills the session's agent has installed; pick one to put it in the chat box or type it into the agent, and Configure / Install more opens Settings > Integrations > Agent skills.
- **Branches moved into More actions:** the floating "This conversation has N branches" button is gone; Branches at the top of the Chat section opens the same list.
- **Agents' HTML pages open in a floating window over the chat.**
- **A send waits out a busy agent** instead of retyping into it.

### 🧩 Workspaces and Work Mode

- **Two-line Work rows** keep every part in the same place, the ticket ID, PR number, repo and project names open their pages, and the owner comes first.
- **Group by** sorts the Work list by status, repo, project, assignee, type, pull request or last update, with folding headers.
- **One-row filter bar:** All / issues / PRs and Assigned to me on the left, Filter and View menus on the right, and the page's menus stay inside the page.
- **A window shows only its own workspace's sessions,** and opening a session of another workspace goes to the window showing it.
- **The workspace tile is a split button:** one click switches workspace, the chevron opens the menu.
- **A workspace's browser keeps its sign-ins** after Ghostex closes (sign in once more after updating).
- **A PR's details find its ticket** whichever chip opened them, plus fixes from live testing.

### 🌐 Browser

- **Links open in the empty New Tab** instead of leaving it beside the page, everywhere the app opens a link in its browser.
- **Links that open another app never leave an error page;** a tab opened only for that link closes once you answer.

### 🎨 Theme and views

- **Colourfulness moves in half steps** (33 positions) from Subtle to Vivid, showing the nearest name, and the Custom colour's depth sliders follow.
- **Files, Kanban, Automate and extension views say "Loading sessions…"** while Ghostex starts, instead of "unavailable".
- **The Files view's comment box takes typing on macOS** with transparency on.

### 📱 Phone

- **The Spaces bar shows its Space buttons again,** the workspace tile is a split button, and the sessions list starts at the screen's edge.
- **Skills** is in the chat's More actions and the terminal menu, and the chat's Branches item replaces the floating button.
- **The unused Sidebar projects opacity setting is gone** from Advanced.

## 10.18.0 - 2026-10-10

**Ghostex 10.18.0 is out.** Coordinators are now called Orchestrators, failed sends fix themselves, the phone app stops crashing and reaches your Windows computer again, and Windows hooks, cloning and helper windows behave.

### 🧭 Orchestrators

- **Coordinators are now called Orchestrators** across the app, the phone, Help and the CLI; `ghostex orchestrator` is the new command and `ghostex coordinator` still works.

### 💬 Chat

- **Failed sends fix themselves:** Ghostex redraws a stuck screen, retypes once, or restarts the agent on its own conversation and delivers your message, and shows a card with one Fix it button only when that fails. It never restarts an orchestrator or a session with background work.
- **A Claude session that quit before its first message starts fresh** instead of failing to resume.
- **Messages from other agents show their real text,** and Not sent appears only when a send really failed.
- **Claude Code's internal suggestion queries no longer show up as questions in the chat,** and its faint guess at your next message is no longer mistaken for typed text.
- **Sliding a panel no longer re-wraps or rebuilds the chat every frame,** and the question card's buttons have an outline.

### 🪟 Windows

- **Agent hooks no longer time out on Windows** for Claude, Codex, Grok, OpenClaude and OpenCode, thanks to @gvastethecreator.
- **No more console windows flashing** from anything Ghostex starts in the background.
- **Window glass uses Windows 11's own blur,** so sidebar and panel slides run about three times faster, menus share the panels' bluish fill, and toasts no longer show a square blur; new installs on Windows still start with glass off.

### 📂 Projects and Files

- **Add Project's clone shows git's progress,** can be cancelled, never hangs on a password prompt, and starts at your drives on Windows.
- **Project websites like GitHub, Linear and Jira open straight to the page** instead of a command screen.
- **Confirm delete in the files list is bold red,** and text buttons in Settings and the Agents Hub have an outline.
- **The hooks card shows Install all only when needed,** with Uninstall all (now confirmed first) in a ⋯ menu and Refresh as an icon, and long extension descriptions show in full on hover.

### 📱 Phone

- **The Android app no longer crashes** and can send to a Windows computer again; Ghostex on the computer also listens where older phone apps look.

### 🧩 Workspaces and Work Mode

- **Work Mode adds team Linear keys and GitHub as a workspace's tracker,** with work cards on the phone (Settings > Extensions > Workspaces and Work Mode).

## 10.17.0 - 2026-10-09

**Ghostex 10.17.0 is out.** Workspaces and Work Mode arrive as an extension you can turn on, a chat's history no longer disappears after Escape, dialogs keep their focus on Windows, and the Files editor gets find, Open with and proper Windows editing keys.

### 🧩 Workspaces and Work Mode

- **Workspaces and Work Mode are a built-in extension, off by default:** turn it on in Settings > Extensions to get workspaces with their own browser sign-ins, a Work page with Linear and GitHub items, Link to and Create Linear ticket on sessions, and your team's Slack flow.

### 💬 Chat

- **A chat no longer loses its earlier history** after you press Escape and send again.
- **Long messages show their first lines with Show more,** and scrolling past a very long message no longer lags the app.
- **Send failures say what actually went wrong** (the message never appeared, appeared twice, or was kept by the agent), and Claude sessions on a saved account are no longer reported as stopped.
- **Short hex colors like `#abc` show a swatch,** while all-digit numbers like `#1234` stay issue links.
- **The loading notice stays on one line** when there's room.

### 📂 Files

- **Ctrl+F (Cmd+F) finds in the open file,** with next and previous match.
- **Open with works on Windows,** listing your apps and browsers plus Choose another app.
- **Windows editing keys work in the Markdown editor:** Ctrl+arrows by word, Shift+Home/End, Ctrl+Home/End and Ctrl+Backspace.
- **File list tooltips sit below the pointer and wrap,** and hovering one no longer closes the floating list.

### 🪟 Windows and dialogs

- **Dialogs keep their focus:** Rename keeps its selected text and History stays open instead of the main window taking focus back; clicking away closes Rename without renaming.
- **The floating chat stays open** with two windows, and a second window no longer hides the first window's menu.
- **Tooltips never block clicks,** and a pane's blue attention line shows along its top edge.
- **The terminal view's Switch Account opens its account list,** to the right when there's room.

### 🗂️ Sessions

- **Starting a new session no longer closes your other empty sessions;** turn it back on for Chat agents with Settings > General > Chat > Close empty sessions when starting a new one.

### 📱 Phone

- **The phone's session menu matches the desktop's Copy, Work Mode and Parked menus,** and its chat connection recovers from a dropped link instead of showing raw errors.

## 10.16.0 - 2026-10-09

**Ghostex 10.16.0 is out.** Chat View no longer starts a terminal it doesn't need, the phone opens chats at once, custom agents can keep their own Claude or Codex login, and the Files editor handles wide tables, selections and long code lines properly.

### ⚡ Speed

- **Chat View no longer runs a terminal in the background:** a session's terminal starts the first time you switch to it, and your last three stay warm. Terminal View works exactly as before.
- **On Windows, switching between Chat and Terminal resizes the agent straight away** instead of waiting for a size check.
- **Settings > General > Faster rendering (experimental) redraws only what changed,** which uses less CPU while agents stream and you scroll; GPUI is updated to the latest upstream.

### 💬 Chat

- **`#123` issue and PR numbers link to the project's GitHub,** and only real 6- and 8-digit hex colors show a color swatch.
- **Long code blocks are capped** with an expand button and scroll inside, charts draw in, and list markers and finished tasks are quieter.
- **A message is never sent twice** when the computer is slow, and its preview bubble always clears.
- **Codex's weekly limit shows in the status line** on plans that only have a weekly limit.
- **View and Switch Account in More actions open on click and close on a second click.**
- **A pane shows its blue attention outline** whenever its session's sidebar dot is blue.

### 👤 Accounts

- **Custom agents that use their own login keep it:** an agent that sets `CLAUDE_CONFIG_DIR` or `CODEX_HOME`, or runs its own wrapper, runs as-is, and Ghostex shows "Uses its own login" instead of offering accounts, thanks to @landygg.
- **Continue automatically is on by default,** and at a limit Ghostex uses another account.
- **An account whose subscription access was disabled is skipped,** and a message to one of its sessions first moves it to an account with usage; Settings > Accounts says why it turned Manual.
- **The terminal view's ⋯ menu offers Switch Account** for Claude and Codex, with each account's usage.

### 📂 Files

- **Wide tables fit the editor like the chat's,** wrapping long columns and scrolling sideways when they still can't fit, with Open in window, Copy as Markdown and Copy as CSV on hover.
- **Typing over a selection replaces it,** wrapped code lines keep their background, and the editor's scrollbar is always shown.
- **The floating files list opens only from its button** and slides in from the right, without moving the bar behind it.
- **Files opened from outside the project before the last update open again** instead of asking to be reopened from a chat link.

### 🪟 Windows and dialogs

- **Menus with hotkeys widen to fit Windows' spelled-out shortcuts,** and modal scrollbars sit 1px from the window edge.

### 📱 Phone

- **Chats open at once:** a Chat View session no longer connects its terminal until you switch to it, and chat uses one warm connection per computer instead of a new SSH command per request.

## 10.15.5 - 2026-10-08

**Ghostex 10.15.5 is out.** Windows close when you click away, every conversation keeps its own model, `!` commands get a cleaner card, and the app waits for its background service instead of asking you to click.

### 💬 Chat

- **Each conversation remembers its own model and effort:** waking or resuming it comes back on what it last used, including a choice for that session only or a `/model` typed in Claude's terminal, and the chat box shows it right away.
- **`!` commands show as `! command`** with their output in its own bubble below; click the header to fold it, even while it runs.
- **While Ghostex is still starting, the chat shows its loading skeleton with the normal chat box** and fills in by itself.

### 🗂️ Sidebar

- **"Loading sessions…" retries every 2 seconds on its own** while Ghostex's background service starts; Try now is still there.
- **A dragged session card stays under your cursor,** and a pane from another project dims and says it can't split there.

### 🪟 Windows and dialogs

- **Clicking away closes Quick Access, Settings, Search by Prompt, the viewers and the Agents Hub,** unless you're in the middle of typing something.
- **Resizing the window closes floating panels and menus,** such as the Files list.
- **The Settings scrollbar drags again** and sits against the window's right edge.
- **Files opened from outside the project show their name and a plain path in Open Files.**

### 📱 Phone

- **The sessions list retries every 2 seconds** while Ghostex on the computer isn't answering, instead of showing a raw error.

## 10.15.0 - 2026-10-08

**Ghostex 10.15.0 is out.** Empryo joins as a built-in agent, the chat feels instant (sending, the model name, `!` shell commands), Windows terminals use PowerShell 7, and Easy Connect pairs Windows administrator accounts.

### 🤖 Agents

- **Empryo is a built-in agent:** chat, questions and approvals as cards, its model and effort picker, forks, resume, coordinators and threads, and its prompts in Search by Prompt and on the phone. It installs on Windows too and starts switched off in Settings > Agents, thanks to @banozz0.
- **Haiku 5.5 replaces Haiku 4.5** in the Claude Code and Cursor model pickers, and auto titles and other background helpers run on Haiku 5.5.
- **Chat messages reach OMP in all eight of its prompt layouts.**
- **Codex's own update works again inside Ghostex sessions on Windows** (it failed with "Get-FileHash is not recognized").

### 💬 Chat

- **Sending is instant:** your message leaves the composer and shows in the chat the moment you press Enter, images included.
- **The model name shows right away,** and new sessions start on the model you last picked.
- **`!` shell commands show as a Shell card** with their output streaming live.
- **Scrolling up past a long reply no longer jumps to its top.**
- The loading notice sits in the middle of an empty chat, tree guide lines line up with the icon above, the answer field's pills always match its text, and the Tasks panel reopens the way you left it.

### 🧭 Coordinators

- **Clicking a thread in the Threads panel opens it,** resuming a closed one.
- **The Threads panel shows working threads and those active in the last 2 hours,** and remembers whether you folded it.

### 🗂️ Sidebar and Files

- **An expanded project shows only New agent, the agent picker and a ⋯ menu;** everything else moved into the menu.
- **Clicking the file name at the top of the Files view copies its full path.**

### 🪟 Windows

- **Terminals use PowerShell 7 wherever it is installed** (Program Files, your user folder, the Microsoft Store or PATH) and Windows PowerShell 5.1 until then; Settings > General > Terminal offers **Install PowerShell 7** when only 5.1 is present.
- **Easy Connect pairs a phone with a Windows administrator account** after one Windows admin prompt.
- **Every build shows the real Ghostex version,** and About shows the app icon.

### 📱 Phone

- **A simpler sessions list,** Empryo in chat and Find, and pairing waits for the computer's admin prompt.

## 10.14.0 - 2026-10-07

**Ghostex 10.14.0 is out.** Agents can show charts and pages right in the chat, Cursor and ZCode work properly on Windows, Settings > Agents gets a simple switch per agent, coordinators show one tidy list of threads, and the phone opens file links and attaches pictures reliably.

### 🤖 Agents

- **Settings > Agents has a switch on every agent.** Turn agents on or off instead of deleting them; agents you used but turned off stay dimmed in place, and agents you never used wait under More agents, where one click turns one on and offers its install. Add custom agent is the last row, and a single line with Fix all lists only real problems.
- **Cursor works end to end on Windows:** sign-in, its plan approval and mode-switch choices as chat cards, model switching from the chat, questions answered from the chat, and Stop that really stops it.
- **A ZCode session that exits shows a red card with Restart ZCode and Open terminal,** and opens in Chat View even when its hooks never connected, thanks to @Ni7e.
- **Pi starts with the model and thinking level you pick, gets its own status line, and resumes by its session ID;** OMP and Amp get the same turn handling on Windows.
- **Windows: agent CLIs installed through npm or mise (ZCode, Codex, Gemini, Copilot) no longer show as not installed** or fail their version check.

### 💬 Chat

- **Agents can show charts, tables, stat tiles and short layouts in the chat, and open small HTML pages as cards,** on the computer, the web and the phone. Ask for it with `$ghostex-visuals`; install the skill in Settings > Integrations.
- **An answered question no longer flashes back as answerable** before the answer appears.
- **The `# Changelog

, `/` and `@` menus scroll and follow the pointer without lag,** even with a long chat.

- **Links to Windows paths such as `C:\Users\you\.claude\…` open the right file.**
- **A message sent to a session that hasn't started yet starts it,** instead of waiting forever.

### 🧭 Coordinators

- **The Threads panel is one simple list:** working threads first, then the three most recent, and "N more" shows every thread, closed ones included, each still one tap away. A thread stuck on a permission only you can give says Needs your approval.
- **Under an expanded coordinator the sidebar shows threads working or active in the last 2 hours,** with an "N older threads" row for the rest.
- **Hovering a coordinator turns its crown into the fold chevron.**

### 🗂️ Sidebar and Spaces

- **Go to Space 1–9 hotkeys:** Cmd+Option+Shift+1–9 on macOS, Ctrl+Alt+Shift+1–9 on Windows and Linux, following the order of your Space row.
- **Spaces follow the machine you're looking at:** a remote computer shows its own Spaces when it has them turned on.
- **Dragging projects works everywhere:** above the first project, over another project's sessions and threads, and the dragged project stays under the pointer. The project chevron is now part of its header button.

### 👥 Accounts

- **Auto-redeem uses a banked reset 5 minutes before it expires.** Using one as soon as you hit a usage limit in its last 24 hours is a separate switch, off by default.

### 📱 On the phone

- **Tapping a link to a file on your computer opens it:** HTML pages, Markdown, text and code, and pictures.
- **Android: attaching a picture no longer fails with "open failed".**
- **Charts and tables from agents, and the simpler coordinator Threads list, show on the phone too.**

### 🪟 Windows

- **Thin overlay scrollbars in the Files view, browser tabs, the Code view and extension views.**
- **Shutting down Windows no longer shows an error dialog for every session.**
- **The setup intro video plays inside the app.**
- **The Windows app can install Ghostex on Linux remote machines,** which used to show Machine unsupported.
- **Status line commands no longer leave hundreds of stray processes running.**

### 🧩 Extensions and integrations

- **Cloud Boxes is now a built-in extension on macOS and Linux, off by default.** Turn it on in Settings > Extensions; your boxes and logins are kept.
- **Installing Computer Use or Browser Use also installs the Cua Driver skill.**

### 🩹 Fixes and polish

- **macOS: `brew upgrade` no longer fails and uninstalls Ghostex;** Ghostex now leaves Homebrew's `ghostex` link alone and repairs it (#203).
- **Starting a new session no longer closes a session you were using** (#204).
- **Windows: opening Settings while it's already open no longer closes it.**
- **The titlebar Update button is rounded.**

## 10.13.0 - 2026-10-06

**Ghostex 10.13.0 is out.** Ghostex can spend a banked Claude or Codex reset before it expires, Windows gets real system notifications, working sessions can fold into a Working section, the built-in browser can open, save and copy links and images, and Pi works much better.

### 👥 Accounts

- **Ghostex can spend a banked Claude or Codex reset for you before it expires.** It only uses a reset that would otherwise be lost. Turn it on per provider in Settings > Accounts > Auto-redeem expiring resets (off by default).
- **The bell warns in red when a banked reset expires within 3 days and again within 24 hours,** with an optional system notification (Settings > General > Notifications > Reset Expiry Notifications).

### 🔔 Notifications

- **Windows: attention alerts and reset warnings show as real Windows notifications,** and clicking one brings Ghostex forward on that session. Linux shows them through the desktop's notifications.

### 🗂️ Sidebar

- **Group working sessions moves sessions into a collapsed Working section under their project while their agent works.** The session you have open and sessions with an unanswered question stay in Sessions, and a session goes back on its own when its agent stops. Turn it on in Settings > Sidebar or the sidebar's More > Sort & Filter (off by default).
- **Drag sideways with the mouse on an empty part of the sidebar list to switch Spaces,** like a sideways trackpad swipe; one switch per drag, with a grabbing hand cursor.
- **Sidebar setting changes show right away** instead of after a delay.

### 🧭 Coordinators

- **The Threads panel lists the 3 most recently finished threads,** with older ones folded into "N more done", on the computer and the phone.
- **Threads keep the title their coordinator gives them.**
- **A message to an agent is typed at most once,** even when the send is retried after a timeout or a restart.

### 🤖 Pi

- **Pi works on native Windows and reports its state accurately:** a finished turn only when nothing more is coming, Esc as an interrupt, and its dialogs as needing you.
- **The chat shows Pi's thinking, links each tool call to its result, and shows provider errors and Pi's edit diffs.**

### 🌐 Browser

- **Right-click a link or an image in the built-in browser** to open it in a new tab, save it, or copy it or its address. Downloads a page starts ask where to save instead of being dropped.

### 🧩 Integrations

- **Desktop control is now called Fast Computer & Browser Use,** links to the trycua/cua project, and installs the driver's own Cua Driver skill, which the Agent skills list can also install or remove.

### 🪟 Windows

- **The Dev servers panel lists this computer's servers in PowerShell mode** instead of saying it could not inspect WSL ports.
- **`ghostex ports` works on native Windows,** so the phone's Web preview lists this computer's servers with their page titles.
- **Clicking the title bar no longer leaves the chat selecting text as the mouse moves.**
- **The "Paste potentially unsafe text?" confirmation opens above browser tabs and the Files view** instead of being hidden behind them.

### 📱 On the phone

- **Android: the status bar shows the Ghostex flower** instead of a terminal icon.

### 🩹 Fixes and polish

- **macOS: arrow keys move the cursor in the VS Code view** instead of typing red FS/GS/RS/US characters.
- **Every tooltip has rounded corners.**
- **Opening a General setting by name lands on General with the setting found,** instead of an empty search on the last page you used.
- **A `ghostex` command that times out says so** instead of telling you to start Ghostex.

## 10.12.0 - 2026-10-05

**Ghostex 10.12.0 is out.** Make any session a coordinator without interrupting it, run coordinators on ZCode, switch Claude accounts on Windows, copy whole tool calls from the chat, and a new session tidies away the project's empty ones.

### 🧭 Coordinators

- **Make Coordinator turns an existing session into a coordinator without interrupting it.** Right-click a Claude, Codex or ZCode session, open Advanced and choose Make Coordinator, or use the session's menu on the phone. It keeps its conversation, gets the crown right away, and picks up the coordinator playbook once its current turn ends. From a terminal: `ghostex coordinator promote <session>`.
- **Coordinators can run on ZCode, with a model picker** in New Coordinator…, thanks to @Ni7e.
- **Messages between agents name the sender after the message,** so a new thread titles itself from its task instead of from the agent that sent it.

### 👥 Accounts

- **Windows: Ghostex confirms a Claude account switch by checking which account the restarted agent really uses.** Switching on Windows also needs a Claude Swap version with Windows history sharing, which is on its way upstream.
- **Switching the account of a session you never sent a message to works,** instead of failing with "No conversation found".
- **A failed account switch card has a close (X) button** that dismisses it on the computer and the phone.
- **Add account in Settings > Accounts always opens the sign-in form,** and long email addresses in menus are shortened instead of stretching the menu.
- **Account chips fill their row in the sidebar.**

### 💬 Chat

- **Tool calls in the chat are selectable and have a copy-all button** that copies the tool's name, input and result, on the computer, the web and the phone.
- **The spinning working icon no longer shows flickering square lines.**

### ⌨️ Terminal

- **Shift+Insert pastes** in terminals and in text fields such as the chat composer and dialogs, thanks to @rgruenewald.
- **Windows: Shift+Enter inserts a newline in Claude Code.**
- **Windows: no more leftover characters at the left edge of a terminal,** for example after Claude's /usage.

### 🗂️ Sessions and sidebar

- **Starting a new session closes the project's older sessions that are still completely empty:** nothing sent, no chat draft, nothing queued and no text in the agent's input box. This applies to the hotkey, the project's agent button and menu, the New Thread picker and the phone.
- **Windows: a session can no longer take on another session's identity** when Windows reuses a process ID or an agent runs `claude -p` inside it, and a title taken from the wrong conversation corrects itself.
- **Search and Notifications stay in the sidebar's top row;** only Feedback moves into the sidebar menu when the sidebar is narrow.
- **Windows: the sidebar's minimum width is 200 px (300 px on a 150% screen),** so its top row always fits.

### 📱 On the phone

- **SVG project icons show on the phone,** such as a project's favicon.svg.
- **Image chips in the phone's composer no longer leave a stray line after them.**
- **Windows: Easy Connect pairing with the phone works,** because the pairing code now names the port the Ghostex server really listens on.

### 🩹 Fixes and polish

- **Model pickers show this release's model lineup right after an update** instead of the previous release's, thanks to @Ni7e.

## 10.11.1 - 2026-10-04

**Ghostex 10.11.1 is out.** On Windows, Ghostex's small pop-ups now stay with Ghostex instead of floating over other apps, and the agent menu keeps all its rows.

### 🪟 Windows

- **The chat's scroll-down and Esc pills, tooltips, toasts and menus no longer stay on top of other apps** after you switch away from Ghostex, including when one opens while Ghostex is in the background.
- **The agent menu keeps its last rows,** New Coordinator… and Configure, when it opens right after a smaller menu.

## 10.11.0 - 2026-10-04

**Ghostex 10.11.0 is out.** Send feedback straight from the sidebar, new threads fill in and agents start sooner, Freebuff and seven more agents get a status line, and on Windows the window drags smoothly with its dialogs, menus and toasts following along.

### 📣 Feedback

- **New: Send Feedback from the sidebar.** The chat-bubble button in the sidebar's top row opens a pop-up where you describe what's broken, confusing or missing and paste screenshots, review the exact GitHub issue before it goes out, and get a link to the issue once it's filed. If you hit the sending limit, it tells you when you can send again.

### ⚡ Faster starts

- **A new thread's composer fills in much sooner:** its mode and the model chosen at launch show right away, and a model or mode you pick in the composer is never replaced.
- **New agents start sooner,** without a full hook check before every launch and without waiting for the chat to load first.
- **Windows: Claude's status line updates no longer start PowerShell,** so each one arrives in a fraction of the time.

### 🤖 Agents

- **Freebuff sessions drop the "Freebuff:" prefix from their titles,** and the sidebar shows when Freebuff is working.
- **Agents without a status line of their own get one showing the repo and branch:** Freebuff, Pi, OMP, Grok Build, Antigravity, OpenCode, ZCode and OpenClaude.
- **Chat offers "Switch model in CLI" for agents whose models it can't list,** on the computer and the phone.
- **Windows: sessions are no longer named "Windows PowerShell".**

### 🪟 Windows

- **Dragging the window is smoother,** because Ghostex no longer rebuilds a hidden window on every step of the move.
- **Drag the window from the empty top of the sidebar,** and double-click there to maximize it.
- **Overlay windows follow the window when it moves:** the maximized composer, dialogs and their close X, dropdowns, toasts and the Docs drawer.
- **Clicking a dialog's close X no longer flashes the main window.**
- **Tooltips and toasts no longer show a square box behind their rounded corners.**
- **The chat's scroll-down and Esc pills show with transparency on,** including at 125% and 150% display scaling.
- **Transparency is off by default on Windows,** so the window is fast and solid. Turn it on in Settings > Theme > Enable transparency.

### 🩹 Fixes and polish

- **Transparency Strength defaults to 10,** and Blur shows only where it changes something: on Windows once What shows behind the glass is no longer Desktop and windows, and Menu blur only on macOS.
- **macOS: app dialogs move with the main window,** and the Automate dialog behaves like the other dialogs.
- **A Codex question card can still be answered after Codex closed its question box,** thanks to @rgruenewald.
- **The Extensions page has a flatter filter row,** and its count includes only the extensions it offers.

## 10.10.0 - 2026-10-04

**Ghostex 10.10.0 is out.** Coordinators check that the work they hand to a thread actually arrives, Freebuff joins the agents with chat, the phone can start a coordinator and nests its threads, embedded pages can open apps like Okta Verify, and Windows gets a working account sign-in, a red Close button and more reliable remote setup.

### 🧭 Coordinators

- **Coordinators check that a thread received its work.** A new thread reports started only once its brief has arrived, and the coordinator hears about any message that never reached a thread.
- **`ghostex agents send` says whether a message was delivered,** pending, accepted or queued, and control characters in a message no longer act as keys.
- **New Coordinator… is first in a project's agent menu,** and a coordinator keeps the name you gave it.
- **The crew badge counts working threads, else waiting ones, else all of them,** with a tint that matches.

### 🤖 Agents

- **Freebuff joins the agents with simple chat support:** messages, replies, tool results and its questions as chat cards. Its chat appears after the first message, and sign-in and `/model` stay in its terminal.
- **macOS: agents start for fish users whose agent command is only on fish's PATH,** and they keep Ghostex's prompt editor, thanks to @escottalexander.
- **A chat message sent while the computer is busy is no longer lost** when its paste arrives late.

### 📱 On the phone

- **Start a coordinator from the phone's agent menu,** and its threads nest under it as they do on the computer.
- **A Handoff's new conversation opens with the handover link in its chat box.**

### 🪟 Windows

- **Signing in to an account from Settings > Accounts works on Windows.**
- **The window buttons reach the top-right corner, and Close turns red on hover.**
- **Remote setup over SSH finds the SSH server reliably** and says clearly what blocks it, such as missing admin rights, a pending restart or a policy block.
- **The Ghostex server never runs your sessions from an SSH or background session,** and a server started over SSH keeps running when nobody is signed in.
- **A new agent created in another project gets focus.**

### 🌐 Browser and extensions

- **Embedded pages can open other apps and reach local apps after asking,** so sign-ins that use Okta Verify work. Ghostex asks before opening an app or letting a site connect to apps on this computer.
- **Prerender Buddy is in the extension store:** open your Prerender Buddy workspace beside your agent to review AI visibility, crawler access, website health and articles.

### 🩹 Fixes and polish

- **Full Reload keeps focus on the session it reloads.**
- **The chat keeps following new output** at the bottom, and the scroll-down button shows exactly when it doesn't.
- **The chat history rail is shorter and starts below the fork button.**
- **A modal's close X sits on its top-right corner** and shows whenever the pointer is in the modal's top 80px.
- **Dragging a session no longer reveals hidden sidebar sections.**
- **Experimental terminal shaders skip terminals they can't draw on,** thanks to @vespillo-tech.

## 10.9.1 - 2026-10-02

**Ghostex 10.9.1 is out, and it brings 10.9.0 to macOS:** Cloud Boxes, more windows for other monitors and Spaces, menus and dialogs that open on the monitor you are using, and everything else in the 10.9.0 notes below. Every platform also gets files that open in the browser, highlighted chat search and a clear message when a remote computer can't connect.

### 📂 Files

- **Open HTML, Markdown and drawings in your browser** with the open-in-browser button in the Files header. Markdown opens as a rendered page with its diagrams, and a drawing opens as an editor that saves back to the file. The button's Open With arrow, and Open Externally and Open With on a file's right-click menu, open the file in another browser or app.
- **Pinch to zoom an Excalidraw drawing** with the trackpad.
- **The Show files button is the last button in the header row,** so it no longer covers the other buttons, and the Open Files close-all x sits in a circle.

### 💬 Chat

- **Search highlights the words it found,** yellow for every match and orange for the selected one, and scrolls the selected match into view, on the computer and the phone.
- **Cmd+F opens chat search from the chat box,** and typing in the search field keeps its focus when another session switches to Chat.

### 🌐 Remote computers

- **A remote computer that can't connect says why** in its sidebar tab, with Reconnect and Remote Settings buttons, and its cloud turns red.
- **A wrong SSH password is no longer retried every minute,** so the account is not locked out. Saving the new password reconnects.

### 🩹 Fixes and polish

- **The Search by Prompt placeholder is never cut off** by the filter buttons in a narrow window.
- **A modal's close button sits in its corner** and appears when the pointer comes near it.
- **New Folder in Add Project looks like a button you can click.**

## 10.9.0 - 2026-10-01

**Ghostex 10.9.0 is out.** Run agent threads in Cloud Boxes on this computer, in the cloud or on your own server, open more Ghostex windows for other monitors and Spaces, turn Actions, Open In and Spaces on or off as built-in extensions, and get wrapping tables, Antigravity questions in chat and native Find on the phone.

### 📦 Cloud Boxes

- **Run an agent thread in an isolated box instead of on this computer.** Boxes run locally with Docker, in the cloud on Hetzner, Vercel, Daytona, E2B or DigitalOcean, or on your own server over SSH, and the session keeps working like any other: sleep and wake, messages, notifications and its terminal.
- **Set it up from Settings > Cloud Boxes,** or press Set It Up for Me and an agent installs and configures everything, asking before anything that costs money.
- **Pick where a thread runs from the Run on row** in New Thread or above a new chat thread's message box, on the computer, the phone and in the browser. The box starts with your first message.

### 🪟 More windows

- **File > New Window (Cmd+Shift+N) opens another full Ghostex window** for another monitor or Space, also from Quick Access and the sidebar's More menu. Each window keeps its own selection, tabs, panes and views, and every open window reopens at launch.
- **Every window gets the Code view, glass and Keep Awake,** a Window menu lists the open windows, and Cmd+` cycles them.
- **Menus, dialogs and toasts open on the monitor of the Ghostex window you are using,** so the chat's model menu and its other popups no longer appear on the main display. Floating Capture works on every display too.

### 🧩 Built-in extensions

- **Actions, Open In and Spaces each have an on/off switch** under Features in Settings > Extensions. Turning one off hides its pages, buttons, hotkeys, menus and Quick Access rows, and your saved actions, open targets and Spaces are kept for when you turn it back on.
- **SpaceO installs from Settings > Integrations,** giving agents their own headless displays on Apple Silicon computers with macOS 14 or later.

### 💬 Chat

- **Wide tables wrap to fit the chat,** and expanded tables and pictures open over the whole window, on the computer and the phone.
- **Antigravity questions are answered from the chat card,** and a mode pill switches between Default, Accept edits and Plan.
- **A picture that can't be shown says why in a compact card** with its shortened folder.
- **Typing in a long chat is faster,** because the conversation is no longer laid out again on every key.
- **OMP sessions are named OMP in chat,** and messages reach OMP whatever symbol theme it uses.

### 🧭 Coordinators

- **Fold a coordinator's threads with the chevron beside its crown,** and the crown is white on dark themes and black on light ones, on the computer and the phone.
- **The crew badge shows one number,** orange while a thread works and light blue while one waits, and resolving a finished thread closes its session while keeping its conversation to reopen later.
- **Threads for work in another folder start in the coordinator's own project** with that folder in their brief.

### 📱 On the phone

- **Find Prompts is native screens** that open with the search field focused and the keyboard up.
- **The phone chat gets Simple mode, Saved prompts and Switch Account,** and text fields and dialog buttons stay above the keyboard everywhere.
- **The phone's app icon matches the desktop app icon.**

### 🩹 Fixes and polish

- **Experimental terminal shader effects on macOS.** Turn on Enable Experimental Features in Settings > Advanced, then Custom shaders at the bottom of the Terminal section runs the custom shaders from your Ghostty config. Thanks to @vespillo-tech.
- **First-run setup opens on the Ghostex intro video,** with setup continuing as usual when you are offline.
- **The mouse Back and Forward buttons walk the Settings pages again,** and a sign-in that finishes after you leave Settings reopens it at Accounts.
- **Settings > Accounts shows its accounts at once,** and the account editor saves edits as you make them.
- **Settings, Search by Prompt, the Agents Hub, Commit Changes and File Diff open 10% bigger.**
- **A custom agent starts on a remote computer,** and a refused remote start says why.
- **Sessions dropped between pinned rows pin at that spot,** and drop lines show exactly where a row will land.
- **An Excalidraw drawing no longer reloads after its own autosaves,** and the Files comment box opens on the Files view's monitor.

## 10.8.1 - 2026-10-01

**Ghostex 10.8.1 is out.** Coordinators start, brief and supervise a crew of agent sessions for you, Pi and OMP get the model picker, Escape asks twice before it interrupts a working agent, the phone can search every computer's sessions, and Linux gets 10.7.0's features together with its own fixes.

### 🧭 Coordinators

- **A coordinator is one agent you talk to about a stream of work that hands every real task to a thread,** an ordinary agent session it starts and briefs, so it stays free to talk while the threads work in parallel. Start one from a project's Select Agent menu with New Coordinator, then pick Claude or Codex, a model, and an optional goal and first request.
- **Threads sit under their coordinator in the sidebar and in a Threads panel above its chat box,** grouped under Waiting on you, Working and Finished, on the computer, the phone and in the browser. Click a thread to watch it or answer its questions directly.
- **Reports come back by themselves.** When a thread finishes or waits on a question, the coordinator is told, checks the work and tells you what needs you. It can give each thread its own worktree, and it remembers standing instructions and notes you ask it to keep.

### 💬 Chat

- **Pi and OMP get the model picker,** listing every model they can use from the providers you are logged in to, each with only the reasoning levels it supports. Picks apply to that session only.
- **Escape asks for a second press within 2 seconds before it interrupts a working agent,** and a red Agent was interrupted notice shows for 2 seconds afterwards. Turn it off in Settings > Chat > Press Escape twice to interrupt.
- **The model menu keeps the reasoning level you picked** when the highlight moves to another model that offers it, and a model change followed by an effort change shows as one pill.
- **Every session Ghostex opens follows its agent's Default Agent View,** including created, forked, restored and resumed ones, and a name you typed shows as renamed by you.
- **A message from the session's own background agent shows as a Message from card** naming that agent.

### 📱 On the phone

- **Search every computer's sessions from the Sessions header,** with the same rules as the desktop.
- **The phone shows a coordinator's Threads panel,** and its chat and session menu match the desktop's latest changes.

### 🗃 Sidebar, sessions and windows

- **Check for Updates, Restart and Quit are in the sidebar menu and Quick Access.**
- **The session menu lists Rename, Pin, Snooze, Park, Sleep and Note, then Tag As,** on the computer and the phone, and a session waiting on an unanswered question is never put to sleep.
- **A click anywhere in a view focuses it,** so Cmd+W closes the view you clicked in, and with a Browser pane focused the mouse's back and forward buttons, swipes and the Back and Forward hotkeys walk the browser's own history.
- **A file outside the project opens by its real path in Files,** with its images, links and notes working.
- **Tooltips are darker in dark mode,** the update notice fits small screens, and the notification list keeps the 40 newest.

### 🐧 Linux and Windows

- **Linux gets everything from 10.7.0 in this release,** including Floating Capture, one-click installs and Side chat for Codex, since 10.7.0 shipped without a Linux build.
- **Linux: the interface keeps its normal size under Hyprland** even when the launcher drops its environment, and dropdowns have the same solid background as the sidebar's top menu.
- **Windows: Claude Code's status line works,** Fast Computer Use no longer shows the macOS permission rows on Windows and Linux, and the model menu shows Alt instead of the Option symbol.

### 🩹 Fixes

- **Committing a change that deletes an already staged file no longer fails** with pathspec did not match.
- **Native Settings and dialog controls are named for VoiceOver,** and the Sleeping Sessions and Highlight unanswered questions rows are back in Settings.

## 10.8.0 - 2026-10-01

**Ghostex 10.8.0 is out.** Coordinators start, brief and supervise a crew of agent sessions for you, Pi and OMP get the model picker, Escape asks twice before it interrupts a working agent, the phone can search every computer's sessions, and Linux gets 10.7.0's features together with its own fixes.

### 🧭 Coordinators

- **A coordinator is one agent you talk to about a stream of work that hands every real task to a thread,** an ordinary agent session it starts and briefs, so it stays free to talk while the threads work in parallel. Start one from a project's Select Agent menu with New Coordinator, then pick Claude or Codex, a model, and an optional goal and first request.
- **Threads sit under their coordinator in the sidebar and in a Threads panel above its chat box,** grouped under Waiting on you, Working and Finished, on the computer, the phone and in the browser. Click a thread to watch it or answer its questions directly.
- **Reports come back by themselves.** When a thread finishes or waits on a question, the coordinator is told, checks the work and tells you what needs you. It can give each thread its own worktree, and it remembers standing instructions and notes you ask it to keep.

### 💬 Chat

- **Pi and OMP get the model picker,** listing every model they can use from the providers you are logged in to, each with only the reasoning levels it supports. Picks apply to that session only.
- **Escape asks for a second press within 2 seconds before it interrupts a working agent,** and a red Agent was interrupted notice shows for 2 seconds afterwards. Turn it off in Settings > Chat > Press Escape twice to interrupt.
- **The model menu keeps the reasoning level you picked** when the highlight moves to another model that offers it, and a model change followed by an effort change shows as one pill.
- **Every session Ghostex opens follows its agent's Default Agent View,** including created, forked, restored and resumed ones, and a name you typed shows as renamed by you.
- **A message from the session's own background agent shows as a Message from card** naming that agent.

### 📱 On the phone

- **Search every computer's sessions from the Sessions header,** with the same rules as the desktop.
- **The phone shows a coordinator's Threads panel,** and its chat and session menu match the desktop's latest changes.

### 🗃 Sidebar, sessions and windows

- **Check for Updates, Restart and Quit are in the sidebar menu and Quick Access.**
- **The session menu lists Rename, Pin, Snooze, Park, Sleep and Tag As first,** with Note under Advanced, and a session waiting on an unanswered question is never put to sleep.
- **A click anywhere in a view focuses it,** so Cmd+W closes the view you clicked in, and with a Browser pane focused the mouse's back and forward buttons, swipes and the Back and Forward hotkeys walk the browser's own history.
- **A file outside the project opens by its real path in Files,** with its images, links and notes working.
- **Tooltips are darker in dark mode,** the update notice fits small screens, and the notification list keeps the 40 newest.

### 🐧 Linux and Windows

- **Linux gets everything from 10.7.0 in this release,** including Floating Capture, one-click installs and Side chat for Codex, since 10.7.0 shipped without a Linux build.
- **Linux: the interface keeps its normal size under Hyprland** even when the launcher drops its environment, and dropdowns have the same solid background as the sidebar's top menu.
- **Windows: Claude Code's status line works,** Fast Computer Use no longer shows the macOS permission rows on Windows and Linux, and the model menu shows Alt instead of the Option symbol.

### 🩹 Fixes

- **Committing a change that deletes an already staged file no longer fails** with pathspec did not match.
- **Native Settings and dialog controls are named for VoiceOver,** and the Sleeping Sessions and Highlight unanswered questions rows are back in Settings.

## 10.7.0 - 2026-09-30

**Ghostex 10.7.0 is out.** Floating Capture puts a floating button over every app for screenshots and quick prompts, every install button now works with one click on a fresh computer, Mermaid diagrams are drawn in chat, window glass gets Blur sliders, GPT 6.1 Sol and Side chat arrive for Codex, off-screen web pages sleep to free memory, and Linux and Windows get a round of fixes.

### 📸 Floating Capture

- **A floating Ghostex button over every app shows how many sessions are working, waiting for you, or asking a question.** Turn it on at the top of Settings > Integrations > Floating Capture or during setup (off by default), drag it anywhere, or drop it against a screen edge to tuck it away as a thin tab.
- **Screenshot an area, the current app or the full screen from any app,** then crop it, zoom and pan, and add arrows, text and rectangles before it goes into your prompt. Click the button or press Cmd+Ctrl+Shift+S (Alt+Ctrl+Shift+S on Windows and Linux) to open the panel, or use the same keys with A, Space, F or T to run an action straight away.
- **Write a prompt without switching to Ghostex.** The floating prompt box sends to a new session in the project you last used, or to any project or running session you pick, and a prompt you close without sending is kept as a draft in the sidebar. Ghostex switches to the session after a send without coming in front of the app you are in. Screenshots need Screen Recording permission on macOS, and Linux support is X11 only.

- **Floating Capture replaces App Shots,** which is removed together with its settings.

### 🧰 One-click installs

- **Every install button works with one click on a fresh computer and installs what it needs first,** and its tooltip says exactly how Ghostex installs it. Installing an agent that needs npm installs Node.js on its own.
- **Settings > Integrations > Tools lists the tools Ghostex can set up for you:** Node.js and npm, uv, Homebrew, Linux system tools, Beads, and the GitHub and GitLab CLIs. Your own copies are used when you have them; otherwise Ghostex downloads the official release, checks it, and gives you Update, Reinstall and Uninstall buttons.
- **Claude Swap and Codex Swap install with one click,** Install Beads appears on the Kanban notice, and Add Project offers to install the GitHub or GitLab CLI.
- **Trycua is now called Fast Computer Use** in Settings > Integrations, and it installs in the background instead of opening a terminal tab.

### 💬 Chat and agents

- **Mermaid diagrams an agent writes are drawn as diagrams in the desktop chat.** Source switches to the diagram's text, Copy copies it, and the expand button opens a larger view you can zoom and pan.
- **GPT 6.1 Sol takes the Sol spot in the Codex model picker,** and GPT 6 Sol moves under Legacy.
- **In the model picker, Enter now saves the highlighted model and level as the agent's default,** and Option+Enter uses them in this session only, on the computer and the phone.
- **Codex's Sign in with Device Code shows a Sign in to Codex card** with a clickable link and the one-time code, handy on a remote computer, and when Codex quits to the terminal the chat offers Restart Codex on the same conversation.
- **Codex chats get Side chat and `/btw`.** Codex answers in a side conversation in its terminal, so sending one switches to Terminal View. In any chat, typing `/btw` on its own and pressing Enter turns Side chat on without sending anything, and Close hides a side question card at once.
- **Messages between agents show as cards:** a message from another agent shows its first two lines, a message your session's agent sent stays closed, and a click opens either one, on the computer and the phone.

### 🎨 Window glass, windows and web pages

- **Settings > Theme > Transparency has a Blur slider** that sets how soft what shows behind the window looks, plus a Menu blur slider on macOS for menus and tooltips.
- **Settings and Search by Prompt open 30% larger,** app windows such as Settings close with a corner close button instead of a click outside, and tab rails and segmented controls no longer paint an opaque slab over frosted surfaces.
- **Off-screen web pages sleep to free memory.** A browser tab or a Files, website or extension view that has been off screen for its Auto Sleep time closes and reloads when you select it again; tabs playing sound or holding text you have not sent stay awake, and the page another Space opens on stays loaded so swiping there is instant.
- **An open menu hides the tooltips of the window behind it,** typing and shortcuts work right after a dialog closes, a newly opened view tab scrolls into view, and the project header buttons in the sidebar show their hotkeys.
- **Kanban lanes keep a minimum width and the board scrolls sideways,** and long lanes stay fast.

- **Link CLI accepts the `ghostex` command that Homebrew installed** instead of reporting it as a foreign command, and the phone finds the CLI on your computer over SSH.

### 🐧 Linux and Windows

- **Linux: the sidebar and Settings keep a normal size under XWayland** (Hyprland and Omarchy among them), and closing Settings no longer crashes the built-in browser's graphics process.
- **Linux: menus, popups and dialogs no longer get a title bar from the window manager,** they are opaque where the desktop cannot blur behind them, and a restored window keeps its saved size and position instead of drifting on each launch.
- **Windows and Linux: Ctrl+click opens terminal links,** Windows drive and backslash paths are recognised as links, and Quick Access and the Files view show Ctrl instead of the Cmd symbol.
- **Windows: Codex sessions in different projects no longer share one background server,** which could attach one project's conversation to another and leave a chat empty, agent hooks no longer flash PowerShell windows, and the mouse pointer comes back after leaving or deactivating Ghostex, thanks to @gvastethecreator. Restart Codex sessions that were already running.

## 10.6.0 - 2026-09-29

**Ghostex 10.6.0 is out.** Settings, first-run setup, Add Project, the Agents hub and Git Commit are now native windows, Chromium becomes an optional one-time install, the Files editor gains tables, Mermaid and drag and drop, Claude Opus 5.5 and Sonnet 5.5 arrive, and Windows installs get through first launch on a clean computer.

### 🧩 Ghostex without Chromium

- **Settings, first-run setup, Add Project, the Agents hub and Git Commit open as native windows,** so almost all of Ghostex works without the built-in web runtime, and the Settings colour swatches use your system's colour picker.
- **The web runtime is an optional one-time install.** Until you install it, the Browser, the Code view, website and extension views, and HTML and media files show an Install button (or Hide tab), and web links open in your system browser. Nothing is downloaded until you press Install; Settings > Extensions > Built-in > Chromium runtime installs, reinstalls or uninstalls it.

### 🗂 A richer Files editor

- **Markdown in Files gains table tools, emoji, Mermaid diagrams, smarter list keys, find and notes,** with a richer gutter and rename and conflict dialogs.
- **Drag and drop files and folders in the Files tree,** and opening a file from chat always goes to the Files view.

### 💬 Chat and agents

- **Claude Opus 5.5 and Sonnet 5.5 replace Opus 5 and Sonnet 5** in the model pickers for Claude Code and Cursor, and Opus 5.5 is a single 1M row.
- **Claude Code 2.1.284 works with every chat picker:** the effort slider knows the new Ultracode switch, session-only model and effort picks answer Claude's Switch model? prompt, the model picker works in short panes, and a 1M session keeps its 1M pill.
- **A new Claude Code install's first-run setup is answered in the chat,** with a Sign in to Claude card that tells you to paste the code your browser shows.
- **A collapsed approval shows the command it asks to run,** compaction shows its token counter, and the Note, Stash, Attach and Switch to Terminal tooltips name their hotkeys, on the computer and the phone.
- **Codex plans show above Implement this plan?,** a Codex script that runs several commands lists each one, and an interrupted turn keeps its Interrupted marker under your prompt.
- **Hermes chats keep every prompt and reply across a compaction,** Hermes /compress works like /compact, and subagent notices and errors read the way the terminal prints them, thanks to @banozz0.
- **Chat rides out a gxserver restart** instead of saying gxserver is not reachable, links take the chat's own light or dark link colour, and the scrollbar stays on the pane's right edge in a wide chat.

### 🗃 Sidebar, Spaces and sleeping sessions

- **Dim sleeping sessions and Wake sleeping sessions when selected** are new in Settings > Advanced. Turn off the second one and clicking a sleeping session opens it with its Resume button instead of waking it.
- **Grouping never moves a project out of its Space.** A new group joins its project's Space, a project taken out of a group stays in that Space, and adding a project to a group in another Space switches the sidebar there.
- **Marking a notification read clears its session's done or needs-input mark** in every sidebar, and a newly pinned session goes to the bottom of the pinned list.
- **Search by Prompt follows your theme and window glass,** and its preview text can be selected and copied.

### 🪟 Windows

- **A clean Windows install gets through first launch and onboarding** without the Visual C++ runtime, and a slow first start (often the antivirus scan) is waited for, with Retry if it fails.
- **Agent CLIs installed where new terminals cannot find them offer Add to PATH,** and Git and the GitHub CLI installed while Ghostex runs are picked up without a restart.
- **Opening Ghostex again hands off to the running window at once,** and slow first session starts no longer fail the session.

### 🩹 Fixes

- **A woken Hermes session resumes under its own profile,** even when the project's Hermes agent uses another one, thanks to @banozz0.
- **Attaching to a session after Codex's fullscreen view or Claude Code quit keeps the shell history** instead of showing an empty screen.

## 10.5.5 - 2026-09-28

**Ghostex 10.5.5 is out.** A big round of Windows fixes, from agent startup and accented typing to mouse Back and Forward, Hermes bot sessions that keep their status and chat, large files that open at any size, an optional highlight for unanswered questions, and keyboard and terminal fixes.

### 🪟 Windows

- **Agent sessions start reliably on Windows,** using each CLI's own launcher and PowerShell for Grok, and a session that fails to start says why instead of hanging, thanks to @gvastethecreator.
- **Accented characters compose correctly in the terminal.** A dead key waits for the next letter instead of typing the accent on its own, thanks to @gvastethecreator.
- **Mouse Back and Forward buttons follow your visited sessions and projects,** and inside Settings they move between the pages you visited and restore each page's scroll position, thanks to @gvastethecreator.
- **Model controls appear as soon as their data arrives,** instead of waiting on a skeleton until you hover them, thanks to @gvastethecreator.
- **Menus behave like native ones:** sidebar menus close when you switch to another app, frosted menus no longer close before your click lands, and the pointer updates correctly over pop-ups, thanks to @gvastethecreator.
- **Terminal block and border characters draw without gaps,** thanks to @gvastethecreator.

### 🤖 Bots and Hermes sessions

- **A Hermes session keeps its own status, chat and name** when its subagents or nested runs report in, and its subagents show in the Subagents card, thanks to @banozz0.
- **Hermes chats show every step message,** and `/rename` in a Hermes chat renames the conversation in Hermes too.
- **The default Hermes bot always opens as itself,** even after `hermes profile use` switched Hermes to another profile.
- **Sessions no longer blink idle mid-turn,** including while Claude compacts automatically.

### ⌨️ Keyboard and terminals

- **Typing keeps working after you click beside the terminal.** Backspace and Pinyin input no longer stop after a click on the terminal's margin or the agent bar.
- **Clicking empty space in a chat sends your typing to the chat box.**
- **The terminal find bar works on Windows and Linux:** typing, Enter, the arrows, Escape and the close button all act on the search.
- **The terminal's padding always matches its background,** in dark and light mode, and waking a session in light mode no longer flashes white.

### 🗂 Files and the sidebar

- **Files opens large files at any size.** Only Markdown keeps its 2 MB editing limit, and a larger Markdown file offers Open in Code view.
- **Highlight unanswered questions** gives sessions with a waiting question a soft pink background, thanks to @alp82. Turn it on in Settings > Sidebar with Show Advanced on; it currently covers Codex's questions.

## 10.5.0 - 2026-09-28

**Ghostex 10.5.0 is out.** Bots turns the sidebar into your Hermes agents with a feed of every scheduled run, glass backdrops come to Windows and Linux, terminals start on pure black or white, chat shows a delivery icon beside each prompt, Codex's fullscreen view works everywhere, and a large batch of Windows fixes.

### 🤖 Bots for your Hermes agents

- **Bots switches the sidebar to your Hermes agents,** one row per Hermes profile with its gateway status, Edit SOUL and Edit config, pinned Actions and a + that starts a new chat with that bot, thanks to @banozz0. Turn it on in Settings > Extensions under Planning and automation; it appears only on a computer with the Hermes CLI installed.
- **Hermes conversations started elsewhere show up under their bot.** Chats begun in a terminal, the Hermes app, Discord or Telegram are listed with the bot that had them and resume with one click.
- **Bot automations collects every Hermes cron run in one feed,** thanks to @banozz0. An Automations row at the top of Bots opens a channel per scheduled job, an all-runs channel, your own groups, unread counts and a bot filter, with failed runs marked.

### 🪟 Glass on Windows and Linux

- **Wallpaper, Picture and Live backdrops now work on Windows,** so the glass can show your wallpaper, a picture you choose or a calm animation behind the window.
- **Every transparency setting works on Linux,** thanks to @alp82.

### 💬 Chat

- **A delivery icon beside your prompt replaces Waiting and QUEUED.** A spinner means the message is waiting for the agent; a play button means it is queued behind the running turn, and clicking it interrupts the agent so it takes your message now. The phone shows the same.
- **The chat box slides closed over its draft** instead of fading, on the computer and the phone.
- **Right-click a previewed image** for Copy Image, Copy Path, Save Image, Reset Zoom and Dismiss.
- **Sending closes Claude's open side question first,** so the message is never stuck behind the side-question panel, and the side question's Fork button explains what it does.
- **Codex's fullscreen view works with Ghostex.** Command-click still opens links, Stop works while you are scrolled up or selecting text, and automations and model picks keep working with Codex 0.157 and later.

### 🖥 Terminals and accounts

- **Terminals start on pure black or white.** Settings > Terminal > Terminal background offers Black / white (the new default), Follow theme, or Custom color, and a custom colour you set before is kept.
- **Terminal panes start without side padding,** so the terminal uses the pane's full width.
- **Update, reinstall or uninstall Claude Swap and Codex Swap from Settings > Accounts.** Hover a button to see the installed and latest versions; uninstalling keeps your saved logins.
- **Reconnecting a Codex account no longer has to stop its sessions first;** when Codex still needs them stopped, Settings offers Sleep sessions and continue.
- **Find by Prompt opens in a native window** that matches the rest of the app.

### 🔧 Windows fixes

- **Chat messages send reliably on Windows** now that the background service no longer freezes on a send.
- **No more flashing console windows** when Ghostex starts helpers in the background.
- **Windows sessions take their agent's title again,** instead of staying "Claude Session".
- **Onboarding installs agent CLIs and skills correctly, and a custom install folder is found everywhere,** thanks to @gvastethecreator. Onboarding and Settings > Agents install and update Claude, Codex, Cursor and Grok, and newly installed CLIs are found without restarting.
- **Codex runs without administrator rights,** and Add Project's Local folder opens the list of drives with your home folder first.
- **Settings sliders show their thumbs** as soon as the window opens.

### 🩹 Fixes

- **The Linux browser keeps WebGL working** after a browser view closes, thanks to @alp82.
- **The Files view's Send button shows how many new notes are waiting,** and the separate Review menu is gone: Send covers the open file's notes.
- **The sidebar's Search button is always an icon,** with its label and shortcut in the tooltip.
- **Claude chats show the context size Claude reports,** and server errors show the actual reason instead of a bare error code.

## 10.4.0 - 2026-09-27

**Ghostex 10.4.0 is out.** Docs becomes Files and opens your whole project, including pictures, video and audio; side questions and Claude's panels in chat; Hermes chats that name their bot and switch models; a red dot when a model change fails; Shift+Esc for the Commands panel; and a batch of chat and Windows fixes.

### 🗂 Docs is now Files

- **The Docs view is called Files and shows your whole project.** It lists and searches every file in the project, on this computer and on remote machines, not just the docs folders.
- **Pictures, video and audio open in Files.** Images and SVGs show in place with an Edit source toggle, video and audio play with seeking, and PDFs and formats Files cannot show open in your system app.
- **Choose where media from chat opens.** Settings > Tools > File opening has Images, Videos and Audio, each set to Files or System App, for files linked in agent chat or the terminal.
- **Open any file by path.** The Open File command (set a key in Settings > Hotkeys) opens Files with its search ready: type a name or paste any path on this computer and press Enter.

### 💬 Side questions and a tidier chat

- **Ask a side question without stopping the agent.** In Claude Code chats, `/btw <question>` answers in a card above the chat box with Copy, Fork and Close, and the side question stays folded in the chat afterwards; turn on Side chat in More actions to send every message that way until you remove its pill.
- **Claude's panels read like panels.** `/status`, `/usage` and similar panels show as clickable tabs, tables and usage meters instead of terminal text.
- **Skills show the way each agent calls them.** A skill picked with `$` shows as `/name` for Claude Code and `$name` for Codex, and a skill you sent reads as your own turn before and after a reload.
- **One View menu for display modes.** More actions > View holds Simple, Verbose and Summary as separate switches, and Simple mode is now on by default.
- **Replies keep their line breaks,** and text such as `Option<String>` or `<my answer>` shows exactly as written instead of disappearing.
- **Approval cards ask about the tool that is waiting** ("Allow this edit?"), Codex 0.157's command approval shows as a real approval card, and a turn the agent wrote no reply to shows what ended it.
- **A rewind stays rewound** even when Ghostex restarts before your next prompt.
- **Zoomed chat images keep the spot you clicked under the pointer,** and you can drag a zoomed picture around.
- **The chat box always shows its blinking caret when it has focus,** including in pop-up windows and after switching back to it.
- **The phone's chat gets side questions, Claude's panels, Side chat and the View menu too.** Update the app to get them.

### 🤖 Models and Hermes

- **Hermes chats name their bot and switch models,** thanks to @banozz0. A chip before the model pill names the bot (for example Harry), the status line shows its context, cost and tokens, and the model picker lists the bot's models with Low, Medium and High, applied to this session only; the phone shows the bot's chip too.
- **A model change that fails turns the session red.** If the agent refuses a model, effort or mode you picked, or it keeps failing for 30 seconds, the session shows a red dot with the reason, and your messages wait instead of reaching the agent on the wrong model; pick a model again to clear it.
- **Opus 5.5 is one row again,** starting on the 1M context window, and the model pill names the window only when it is 200K.
- **Claude effort changes from chat work on every session,** without an extra "/effort" message in the transcript, and model changes no longer wait on the faint suggestion text in Claude's input box.
- **The phone's model picker drops the reasoning chips from its rows** for a cleaner list.

### ⌨️ Menus and hotkeys

- **Shift+Esc opens the Commands panel.** It is Open Commands Panel's new second key; Focus Chat Box no longer has a default key, so set one in Settings > Hotkeys if you used it.
- **Summary mode is Option+Ctrl+S on macOS.** Windows and Linux keep Ctrl+Alt+Shift+S.
- **Session menus are shorter.** Split Right, Copy Resume and Copy Attach are gone from the sidebar and chat menus; Option+Shift+D still moves the focused session into a pane on the right.
- **The view menu reads as three groups,** built-in views, website views and your own views, and a submenu such as Show in opens in the same place.
- **Closing a side panel's last tab now closes the panel.** Turn off Close side panel with its last tab in Settings > Sidebar to get the view picker back.
- **Saved Prompts and other dialogs stay in front** when a tooltip or menu appears behind them, and table previews, Mermaid diagrams and browser history open in native windows.

### 🔧 Windows fixes

- **Dragging the titlebar moves the window reliably,** and the project breadcrumb sits centred.
- **The Settings window comes to the front when you open it** and draws its sliders at full size.
- **Messages sent to PowerShell sessions arrive intact,** and the Code view shows its editor again, thanks to @gvastethecreator.
- **Text renders consistently with bundled fonts,** thanks to @gvastethecreator.

### 🩹 Fixes and updates

- **The built-in browser moves to Chromium 154** with its latest security fixes, the Code view to VS Code 1.139.1, and terminals to the latest Ghostty.
- **Video behind the glass is now Your video under Live.** Pick your own .mov, .mp4 or .m4v for dark and light mode; the downloadable Ghostex videos and the aerial list are gone.
- **Settings tells you when the system keeps the window opaque,** naming Reduce transparency on macOS or Transparency effects on Windows and where to change it.
- **A refreshed app icon.**
- **`ghostex rename-command` reaches sleeping sessions,** `ghostex create-session --input` runs its text on first start, and a session created in a project parked in Recent Projects brings the project back to the sidebar.
- **Ghostex web keeps the session it shows awake** instead of letting Agent Auto Sleep put it to sleep, and shows the account usage meter, thanks to @gvastethecreator.

## 10.3.0 - 2026-09-26

**Ghostex 10.3.0 is out.** Live animated glass and video behind the window, glass on Windows, a fully native chat on Android, OpenCode in Chat, seven new website views, a keyboard-driven model pop-up, flicker-free terminal switching, Summary mode that keeps every reply, and a large batch of chat, remote, Windows and Linux fixes.

### ✨ Live glass, video and a new look

- **Live glass backgrounds on macOS.** Choose Live for what the glass shows and pick one of eight calm animated styles (Aurora, Ink, Drift, Nebula, Silk, Bokeh, Waves, Mesh) drawn in your theme's colours, with Speed and Brightness controls; it loops without a seam and pauses in the background, on battery and in Low Power Mode.
- **Video behind the glass.** Play a muted, looping, blurred video behind the window: the one that comes with Ghostex, an aerial wallpaper your computer has already downloaded, or your own .mov or .mp4 file.
- **Window glass comes to Windows (beta).** The glass controls now work on Windows 10 and 11 with the system's acrylic blur; turning glass on applies at the next launch, and turning off Transparency effects in Windows Settings keeps the window opaque.
- **Frosted menus, tooltips and dialogs.** Menus, tooltips, Quick Access menus, the Docs formatting toolbar and app dialogs take a see-through frosted look under glass, and header menus open just below their button.
- **A reworked Theme page.** Sixteen colour presets per appearance, a Colourfulness setting from Subtle to Vivid, More options in each group, and Use transparency set to Dark only by default; new installs start at Transparency strength 20.
- **Split buttons and view tabs get a cleaner outline,** and tooltips that only repeated a button's label are gone.

### 📱 A native chat on Android

- **The phone's chat is now fully native,** running on the same chat engine as your computer, so replies, cards, the chat box and the light theme look and behave the same on both. Update the app from Settings in the app to get it.
- **More of the chat on the phone:** the transcript menu, Save as Markdown, Handoff, fork branches and the model menu, and session rows show a stack of status dots with sidebar-style menus.
- **Browse and open a project's Markdown and HTML docs on the phone.**
- **Settings on the phone are split into pages** (Connection, Chat, Terminal, Theme, Sounds, Keyboard, Updates, Advanced), and the web preview shows a load progress bar.
- **Drafts follow you between devices.** A draft saved on another device is offered when you open the chat, and the chat box saves your draft whenever you pause typing.

### 🧩 OpenCode in Chat

- **OpenCode sessions work in Chat.** Streamed replies, reasoning, tool results, image attachments, questions, permissions, queued prompts and rewind all work; install its hooks in Settings > Agents, then start a new OpenCode session.
- **Pick OpenCode models and modes from the chat box.** The model picker lists your OpenCode providers' models and reasoning levels, the mode control switches between Build and Plan, and a message starting with `!` runs a shell command in the session.

### 🤖 Models and accounts

- **Pick a model and effort without leaving the keyboard.** The model pop-up replaces the quick picker: type to filter, Up and Down move, Left and Right change reasoning, Enter applies to this session and Shift+Enter saves it as the default; Option+P opens it on macOS.
- **F and C switch Fast mode and the context window** while the search box is empty, Option+1 to Option+9 highlight the first rows, and Option plus a letter presses the pop-up's bottom buttons.
- **Hand a conversation to another agent** by picking one of its models in a started session, and switch between signed-in Claude or Codex accounts from the Account button; agent tabs show a badge after a handoff.
- **The same picker in terminal view.** An agent terminal's bottom bar shows the model pill; turn it off with Model picker in terminal view.
- **A Claude model pick keeps the effort you saved,** and a pick the agent refuses returns the pill to the model it is really using.
- **Claude reset credits in the usage panel.** See your reset credits and redeem a reset without leaving Ghostex.

### 💬 Chat

- **Summary mode shows every reply to a prompt,** with the newest one open, and has its own hotkey: Cmd+Ctrl+S on macOS, Ctrl+Alt+Shift+S on Windows and Linux.
- **Chat hotkeys work from anywhere in the window.** Focus Chat Box (Shift+Esc), Copy Last Code Block (Cmd+Shift+;) and Copy Last Reply (Cmd+Shift+C) act on the chat of the session you are in, and they show in Quick Access.
- **Finished work folds away.** When the agent finishes a turn its tool work folds under "Worked for Xs" above the reply; click it to open it again.
- **Every expand and collapse animates,** an opened fold keeps its header in place, and sleeping sessions open straight into chat and fade in instead of showing a skeleton.
- **The transcript minimap sits on the right,** and hovering a mark previews its prompt and reply as formatted text.
- **File and folder pills show their parent folder and name,** and a long one shortens from the start so the file name stays visible.
- **Tables start neat.** Wide tables wrap and scroll, and a larger preview window shows the whole table.
- **The chat box edits like VS Code:** move, duplicate, delete and select lines with the usual shortcuts, and cut or copy the whole line with nothing selected.
- **Messages you send while a model or mode switch is settling wait for it** instead of being refused, and a queued message that could not be delivered returns to the chat box with its reason in a tooltip.
- **The Subagents card shows Claude's workflow runs,** and phone session rows show waiting questions and background work.
- **Videos, audio and PDFs in chat open in your default app.**
- **Cursor chats show their branch and lines changed** in the status line and More details.
- **Codex question replies read as normal answers,** and Copied! appears on the control you clicked.

### 🧭 More views beside your sessions

- **Sentry, Figma, Vercel, Supabase, GitHub Actions, PostHog and Custom Website views.** Turn on the ones you want in Settings > Extensions, open one from the + menu and paste its home address; each project remembers its own, and Custom Website opens any site.
- **The view picker opens and animates like a view,** its cards show one line of description with the rest on hover, and the panel toggles stay in place.
- **A view tab's right-click menu groups its options** under Configure and Show in, where you choose whether it shows in this project or this Space.
- **Close side panel with its last tab** (Settings > Sidebar) closes the whole panel instead of showing the view picker, and the side panel's view stays awake while you move between Spaces.

### 🗂 Sessions, terminals and the sidebar

- **Switching sessions in terminal view no longer flickers,** and terminals keep a steady picture while the sidebar, chat or pane size changes, thanks to @Ni7e.
- **New Agent Session starts the agent you used last,** and a new chat you leave empty closes by itself.
- **Drag a session onto Pinned, Sessions or Parked** to pin, unpin or park it; an empty section shows its heading while you drag.
- **Forking switches you to the fork,** named "Fork: <original name>", and its chat shows the history it inherited.
- **Auto Sleep and Close After Done keep working with the window closed.** Ghostex's background service runs them now, and Auto Sleep never sleeps a session you are looking at.
- **Status dots stack under Spaces and remote machine tabs,** so you see at a glance who is working.
- **Project icons are found in nested app folders,** and projects without one show their first letter, thanks to @alp82.
- **Drop a session that has no tab yet into the middle of a pane** to show it there.
- **Settings and the other app windows open faster,** because Ghostex prepares their window in advance.
- **The Kanban board shows skeleton cards while it first loads.**

### 🌐 Remote, Windows and Linux

- **Files dropped onto a remote machine's terminal are uploaded to that machine** and pasted as references the agent there can open, instead of local paths it cannot read, thanks to @Ni7e ([#159](https://github.com/maddada/Ghostex/pull/159)).
- **Saved remote machines connect when Ghostex starts** and reconnect on their own after a dropped connection, and Project Groups and Spaces edited on a remote machine's tab are saved on that machine.
- **Remote work between Windows, Linux and macOS is more reliable,** and Add Project can browse the selected computer's drives, including Windows paths from a Linux or macOS client.
- **Windows runs Ghostex's background service and sessions with standard user rights,** even when started from an administrator terminal or SSH login, so Codex can start its background server.
- **Windows terminals keep their history** when a pane is resized or reattached, and modified keys and Unicode characters reach the terminal intact.
- **Windows app dialogs have a system border** so they stand out from the app, and paths from the command line open in Code.
- **Linux dialogs stay attached to their window and open in the right place,** thanks to @alp82, and the window reports its app name correctly.
- **Linux attachments offer Images or files and Folders** before the system picker opens.

### ⚙️ Settings and the command line

- **Update, reinstall or uninstall Trycua from Settings.** The Trycua row offers a one-click update when a new version is out, and uninstalling keeps its Accessibility and Screen Recording permissions.
- **Copy Details is always in a session's Advanced menu** and carries exactly what another agent needs to reach that session.
- **The Debugging page is simpler:** ten diagnostic log areas with one Turn logs off after picker.
- **Manage hotkeys from the command line** with `ghostex settings hotkeys`, read a whole chat thread with `ghostex read-session-chat`, and `ghostex agents send` now wakes a sleeping recipient; `ghostex sessions --json` prints a short list and `--full` the whole inventory.

### 🩹 Fixes

- **Chat sends work on computers without the ghostex command installed;** Ghostex now installs and uses its own copy instead of opening an editor.
- **A message ending in a $skill or @file mention sends on the first Enter.**
- **Claude questions are answered reliably,** including long ones Claude draws behind a side border, and Codex's Folder access trust prompt is recognized.
- **Claude interrupts, rewinds, pasted content and trust prompts** behave correctly in chat, and Claude sessions keep their identity once a transcript is written.
- **Codex questions asked in the background** show up and can be answered.
- **Terminals show their complete history** when you first attach to a running session.
- **Parking a session with a tag keeps it parked,** and older turns keep their files-changed row.
- **Sleep Inactive puts browser tabs to sleep again,** and Keep Awake and Join Discord in the More menu work.
- **An App Shot goes into the focused agent, chat or terminal,** and Delayed Send from its hotkey shows the countdown.
- **A fast Ctrl+Tab walk across projects lands on the row it counted to,** and the Loading sessions notice clears when Ghostex reconnects.
- **Browser tabs load into an empty New Tab** and every tab can be closed.
- **Cmd+F keeps the find bar focused,** the Maximize button opens the maximized chat box, chat menus show hover again, and queued message buttons show their icons.
- **The scroll-to-bottom button no longer lingers** after its chat is gone.

### ⚠️ Heads up

- **New default hotkeys.** Cmd+T now opens a browser tab, Cmd+Shift+T a terminal, Cmd+N the New Thread picker, and Cmd+Shift+O starts the agent you used last; change them in Settings > Hotkeys or with `ghostex settings hotkeys`.

## 10.2.0 - 2026-09-23

**Ghostex 10.2.0 is out.** Window glass that shows your desktop, your wallpaper or a picture of your choice through the app, a new Theme page in Settings, panels that slide open and closed, a faster native Kanban board and Automate page, drag panes by their grip, and a round of Windows and Linux improvements.

### ✨ Window glass

- **See your desktop through Ghostex.** The sidebar, sessions, terminals and chat can show a blurred view of what is behind the window. Glass is on in dark mode by default; turn it on or off with Enable Transparency in Settings > Theme.
- **Choose what the glass shows.** Desktop and windows shows everything behind Ghostex, Wallpaper only shows just your desktop picture, and Custom image blurs a picture you pick, with a separate picture for dark mode and light mode.
- **One slider sets how much shows through.** Transparency strength on the Theme page tunes the whole window at once, and Advanced still lets you set the sidebar and work area tints apart.
- **Menus, popups, toasts, tooltips and suggestions are frosted to match,** as are the scroll-to-bottom button, the floating sidebar and the chat skeleton shown while a session loads.
- **Tune how much shows through.** Sidebar tint and Work area tint set each area on its own, in dark mode and in light mode, so either can be the darker one. Always glass keeps it on in light mode too.

### 🎨 A Theme page in Settings

- **Theme has its own page, right below General.** It starts with Appearance, a card for each dark and light theme showing the window in its colours, and Enable Transparency; Advanced holds colours, chat and terminal themes, glass and the app icon.
- **Background contrast in five steps.** Pick Lowest to Highest on the Theme page, or set Sidebar contrast and Work area contrast apart under Advanced.
- **Terminals follow your theme.** The terminal background matches the theme by default, and a colour you choose only paints behind the terminal text.
- **Pick your look while getting started.** The last Get started panel offers the same Appearance, theme, contrast and transparency choices, and they apply right away.

### 🗂 Panes, views and the board

- **Panels slide open and closed.** The sidebar, side panel, Agents Panel and command pane slide in and out; set Panel animations to Off, Slow, Normal or Fast, and Reduce Motion always opens them instantly.
- **Kanban and Automate are faster and match your theme.** Both are now drawn by Ghostex itself, so they open instantly, follow your theme colours and take the keyboard like the rest of the app.
- **Move or close a pane from its grip.** While the screen is split, the focused pane has a small bar along its top: click it to close the pane (its sessions keep running) or merge all panes, or drag it onto another pane.
- **Drop a session in the middle of a pane to show it there.** Dropping on a pane's edge still opens a new split.
- **Sleeping panes show a slim pill** with the session's icon, title and Resume, instead of a large card.
- **Opening a project or restarting Ghostex no longer wakes its sleeping sessions.** They show their Resume bar until you click the pane or press a key, while clicking a sidebar row still wakes them, thanks to @banozz0.
- **Cmd+Option+Arrow moves between session panes and Commands**, skipping the view panel.
- **Middle-click an empty spot in a command pane's tab bar** to close all of its terminals at once.

### 🧭 Sidebar

- **Hide sidebar and Toggle Agents Panel sit at the top left of the sidebar on every computer,** and dragging the sidebar's top row moves the window.
- **A narrow sidebar keeps its buttons.** When the top row runs out of room, Search and Notifications move into the sidebar menu.
- **Switching Spaces fades the list** as it slides, from the Spaces row and from the menu alike.
- **Double-click the top of the sidebar or the view tab strip to zoom the window,** like the header beside them.
- **Hover the window's left edge to float a collapsed sidebar.** The hover zone is now invisible, so nothing is drawn over your work.

### 💬 Chat

- **Cursor chats get a status line and Context details.** Hover the status line and click the pen after its last item to choose what it shows, for Claude Code, Codex and Cursor.
- **The chat box collapses while you scroll again by default,** and in a short pane, such as half of a stacked split, it stays collapsed until you click it.
- **Paste images into question answers.**
- **Sessions that are still loading show the chat box and status line right away,** and the chat box takes focus as soon as the agent picker closes.
- **The account switch card uses the compact account tiles.**

### 🪟 Windows and Linux

- **Close, minimize and maximize stay at the top right on Windows,** even with the sidebar or a view open.
- **Linux computers can connect to Windows computers over SSH,** and Linux keeps saved SSH passwords in the desktop keyring.
- **Windows terminals keep their output, interrupts and sessions more reliably,** and file dialogs and popups open correctly.

### 🩹 Fixes

- **Answering Claude's questions from chat works again.** Multi-select answers with a typed note deliver the note and every pick, questions with previewed options no longer look answered while Claude still waits, and answered preview questions show the option you picked.
- **Popups and dialogs open on the display the window is on,** instead of behind it on another monitor.
- **Claude sends go through even when its chat box was partly erased on screen.**
- **Waking a Claude session never resumes a conversation from another project.**
- **A new agent started right after a restart appears straight away** instead of being replaced by a woken session.
- **Custom Claude profiles and projects on different Windows drives are told apart correctly,** thanks to @banozz0.

## 10.1.0 - 2026-09-23

**Ghostex 10.1.0 is out.** Linear, Jira, GitHub, Storybook and Terminal views, light and dark theme presets, a Trust and Remember answer for folder trust prompts, drag a session onto a pane to split, account usage that peeks on hover, and the newest Claude, Codex, Cursor and Grok models.

### 🧭 New views beside your sessions

- **Linear and Jira open as views.** Pick one from the + menu, paste the workspace, team, or board address you want as its home, and Ghostex keeps it per project; worktrees follow their parent project until you give them their own. Middle-click or Cmd-click a link to open it in a background Browser tab.
- **A GitHub view opens your repository with no setup.** It appears whenever the project has a GitHub origin, including in worktrees.
- **Storybook is built in.** Projects with Storybook get a Storybook view (press S in the view picker) that builds and serves the component workshop without keeping a server running, with Rebuild Storybook and Annotate with Agentation.
- **A Terminal view puts command terminals on the right.** It has its own tabs and splits, runs Actions, and keeps its terminals alive when you close it; the Commands pane under your sessions still works as before.
- **The view picker shows real icons.** Installed extensions use their own icon and description, and website views show their mark.
- **Sleeping browser tabs show what they hold.** The card shows the page's icon, title and site, and a Resume button wakes it.

### 🎨 Theme presets

- **Pick a preset for each appearance.** Dark theme offers Dark Gray, Black, Blue, Green, Red, Purple, or Custom, and Light theme offers Light Gray, White, Blue, Green, Pink, Orange, or Custom, under Settings > Appearance.
- **The theme reaches more of the app.** The sidebar, window chrome, sidebar menus, chat background, and chat and file change cards all follow the chosen preset, and Custom keeps your own contrast and tint.

### 🗂 The Agents Panel and sidebar

- **The sessions column is now the Agents Panel.** Its toggle sits beside Hide sidebar, even while the sidebar is collapsed.
- **Drag a session onto a pane to split.** Drop a sidebar row on the left, right, top or bottom edge of a terminal or chat pane to open it in a new split there.
- **Account usage peeks on hover.** Hover the chart button in the sidebar's Commands row to float your starred accounts' meters over the list, and click the pin to keep them there.
- **Sleep Inactive on the Space menu.** Right-click a Space icon to sleep only its sessions that are awake but neither working nor waiting on you.
- **The floating sidebar and Agents Panel slide at your chosen speed.** They follow the sidebar's Collapse animation setting, and 0 turns the slide off.
- **Quick Access opens a session in the floating panel** while chat is collapsed, and your configured hotkeys now work from the floating sessions panel.
- **Sessions with background shells or monitors still running show as working.**

### 💬 Chat

- **Trust and Remember answers folder trust prompts for good.** Choose it on the trust card once and Ghostex answers that project's trust prompt by itself from then on, for every agent.
- **Every copy says Copied!** A small bubble appears at the pointer whenever you copy something anywhere in the app.
- **The chat box stays expanded while you scroll.** Turn off Settings > Chat > Keep chat box expanded while scrolling to get the collapsing box back.
- **Switching a draft's agent keeps your model and effort.** The picked model and reasoning carry into the new agent's launch.
- **Switching accounts is safer for Claude background sessions.** Ghostex stops the conversation and its remaining jobs, then resumes it on the selected account.
- **The model picker explains itself.** Hover a row's eye to read what the model is for, unavailable buttons are dimmed and say Default or Off, Auto sits first, and a detected Fast mode shows as on.

### 🤖 Newest models, without waiting for a release

- **New models reach your open app within minutes.** The model list updates on its own, so a new model shows up and can be picked without installing a new Ghostex.
- **Claude matches Claude Code's own picker.** Opus 5.5 is the Opus model with 1M context, Opus 5 leaves the list, and the quick picker shows every Claude model with its version.
- **Codex gets GPT 6 Sol and GPT 6 Luna.** Older GPT 5.6 models move under Legacy, and titles and commit messages are now written with GPT 6 Luna.
- **Grok 4.7 and Grok 4.7 Fast for Grok Build and Cursor.**

### 🩹 Fixes

- **Linux shows new versions in the Update window.** Open download page takes you to the release; install it the same way you installed Ghostex.
- **Windows chat sends reach the terminal again,** and the prompt editor starts correctly on Windows.
- **The transcript scrollbar no longer jumps while a reply streams.**
- **A new usage limit shows even right after the old one cleared.**
- **Worktree dialogs explain why a list failed,** and pick the right source project.
- **Remote sessions attach more reliably,** retrying each session on its own.
- **The GitHub button opens the right repository** as soon as a project loads.
- **Agents Hub sync is easier to read.** It says how many agents are out of sync and lists each fix in plain words, with a To fix and In sync filter.
- **Better screen reader support** for the sidebar, chat box, transcript and terminal.

## 10.0.1 - 2026-09-22

**Ghostex 10.0.1 is out.** A new layout: the titlebar row is gone, views open as tabs beside your sessions instead of over them, and browser pages share the same tab strip. The sidebar now runs fully natively, the chat model picker gains favorites and one-click settings, and the accent color follows your background tint.

### 🪟 Views open beside your sessions

- **Your sessions stay on screen while you use a view.** Terminals and chats keep the left side, the view takes the right, and each project remembers where you left the divider; drag it to change the balance and double-click it to reset.
- **Views are tabs, and a project can keep several open.** Open another from the + at the end of the tab strip, close a tab with its x or a middle click, drag tabs to reorder them, and right-click one to Pin tab. Each project brings its own tabs back when you return to it.
- **Browser pages are tabs in the same strip.** Every open page shows its icon and title beside your views, Browser Tab at the top of the + menu opens a new one, and page icons are remembered across restarts.
- **Pop a view out or give it the whole window.** Buttons at the end of the strip open the view in its own window, expand it over the sessions column (Cmd+Ctrl+E), or expand it fully and hide the sidebar too (Cmd+Ctrl+Shift+E).
- **A slimmer header replaces the titlebar row.** It holds the project name, Start, Open and Commit, and a ⋯ menu with Ask Ghostex, Tips & Tricks, Resources, Dev servers, Extensions and Customize; Cmd+Option+B shows or hides the view panel.
- **An Open a view picker when nothing is open.** It lists every view you can open in the project; press C, B, K, U or D for Code, Browser, Kanban, Automate or Docs.

### 🦀 The sidebar is fully native

- **Every sidebar action runs in the app itself.** Clicking, renaming, notes, forking, sleep and wake, pinning, snoozing, Spaces, Project Groups, and the Cmd+1 through 9 session hotkeys no longer go through a web page, so the list responds faster and stays in step with what you do.
- **Remote computers draw in the same list.** A connected remote computer's projects and sessions sit alongside this computer's, and an offline one shows the sessions it had last time.
- **Tooltips and menus fit better.** Row tooltips stay inside the sidebar and match their card's width, menus size to their labels, and the More menu no longer repeats Settings and Hotkeys.
- **The collapsed sidebar's edge reveals what you point at.** Hover the window's left edge to float the sidebar back, or the sessions column when a view fills the window, and the revealed pane takes focus.
- **Quick Access rows get an actions menu with hotkeys.** Open sessions show a blue status dot there.

### 💬 Chat

- **Star models to keep them at the top everywhere.** The model picker has a Favorites tab shared by every open session; click a model to set it for this session and as the default, or right-click to change only this session.
- **Pick another agent's model to start a Handoff.** The Handoff dialog opens with that agent and model already chosen.
- **Reasoning, context window and Fast mode are one-click buttons.** They sit along the bottom of the model picker.
- **Option-click Send to compact and send.** The gesture is named on the button.
- **Armed Delayed Send and Close After Done show on the composer.** Click one to open Delayed Actions.
- **Resuming a Claude session reattaches to its background agent** when one is still running.
- **Rewind and question answers are more reliable.** Rewind waits for Claude's input box before acting, pasted text shows as you typed it, and a file change card opens with one click anywhere on it.

### 🎨 Look and feel

- **The accent color follows your background tint.** The separate accent setting is gone; a neutral tint keeps the sky-blue accent.
- **Clearer status colors.** Every working status uses the same orange, git diff counts read well in light and dark themes, and Spaces get a theme-aware Gray.
- **The Quick Actions button shows the name of the last Action you ran.**
- **The terminal scrollbar appears while you scroll,** and the scroll wheel moves the same distance as in Ghostty.
- **Browser shortcuts.** Reload with F5 or Cmd+R (Ctrl+R on Windows and Linux), and Ctrl+F finds on the page on Windows and Linux.
- **App dialogs open faster.** Each one loads only when you first open it.

### 🩹 Fixes

- **Windows fixes.** Account helpers and install commands resolve correctly, the installer checks that the new version really landed, header dropdowns no longer steal focus from the main window, and chat saves its state again.
- **Restored custom-agent sessions keep their icon** and their chat view.
- **New sessions start as top-level agent runs,** not as nested children of another session.
- **Opening a prompt search result no longer stalls.** Pressing Enter on a result after browsing for a while used to rescan your whole history first; it now opens straight away.
- **Menu labels no longer cut off early.** Items like Browser Tab show in full instead of "Browser…" in roomy menus.

### ⚠️ Heads up

- **The previous web chat view has been removed.** Desktop chat is native only, so the Use GPUI chat setting is gone.

## 9.9.0 - 2026-09-19

**Ghostex 9.9.0 is out.** The desktop app's sidebar and chat are rebuilt from the ground up in Rust with GPUI instead of the web views they used before, which cuts memory use roughly in half in many setups (from about 1.5 GB to about 800 MB). This release also adds actions under every chat message, per-session model picks, new session hotkeys, and CLI commands that let agents launch and talk to each other.

### 🦀 A native desktop app at half the memory

- **The sidebar and chat are now native.** Both are drawn by the app itself in Rust and GPUI instead of embedded web pages, so session clicks, scrolling, and typing respond in the same frame.
- **Memory use drops by about half in many cases.** Workspaces that used around 1.5 GB now sit around 800 MB, and the built-in browser engine only starts once a page actually needs it, so launch no longer waits on web panes you are not using.
- **Switching back is instant.** Recently visited chats stay warm instead of reloading, and the previous project's terminals, chats, and view keep running after you switch away; set how long with Keep the previous project live for in Settings (10 minutes by default).
- **Views show a skeleton while they load.** Chat, Code, and Docs draw a placeholder that matches their real layout instead of an empty pane, restored browser panes stay asleep until you click them, and dark mode no longer flashes white between them.
- **The previous chat view is still one switch away.** Turn off Use GPUI chat in Settings and restart the app to go back to it.

### 🔭 Coming next: all native, and a new look

- **The rest of the main views are moving to Rust next.** Over the coming releases, the remaining views in the app will be rewritten natively like the sidebar and chat.
- **A big design revamp is on the way.** Ghostex will get a cleaner look that feels familiar to anyone coming from the ChatGPT or Claude apps.

### 💬 Chat

- **Actions and the time under every message.** Hover a reply for Copy, Reply by Annotating, Save to md, and when it arrived; hover your own message for its time, Rewind, Save prompt, and Copy.
- **Pick a model for one Claude session without changing your default.** The composer's model and effort menus apply to the current session, with an Also set as default switch; in the model picker, Enter applies to the session and Shift+Enter sets the default. Codex can only change its default, and its controls say so.
- **Identical skills show once.** Copies of the same skill installed in several places collapse into one row in the composer list.
- **Delayed Send starts on When all agents finish.** New Session Automations dialogs on desktop, web, and mobile default to that trigger; an already armed send keeps its own setting.

### ⌨️ Sidebar, titlebar, and hotkeys

- **Session hotkeys follow browser tabs.** Next and Previous Session are Ctrl+Tab and Ctrl+Shift+Tab, pane tabs move to Cmd+Option+[ and ], and Back and Forward are Cmd+[ and ]; turn on Skip sleeping sessions to jump over sleeping ones.
- **Titlebar tooltips show each button's hotkey.** Back and Forward stay in place in every view, and the mode-tab highlight slides between tabs.
- **Collapse a group from its header.** The project chevron toggles collapse, and a section's status dots show only while it is collapsed.
- **The new agent menu opens as a nested menu.** The plus button lists your agents with a back panel, like before.

### 🤖 Agents that run other agents

- **Agents can launch, message, and close other agents.** `ghostex agents` adds `whoami`, `types`, `create`, `list`, `send` (with `--interrupt` or `--queue`), and `close`; see `ghostex agents --help`.
- **Pick a worker's model and effort at launch.** `ghostex create-agent` and `ghostex board start-work` take `--model` and `--effort` for Claude and Codex, for that session only, and resume and fork keep them.
- **Ghostex Agents Orchestration replaces the Fable orchestration skill.** It walks agents through launching, messaging, reading, and closing helper sessions with the commands above.

### 🗂 Workspace

- **Two terminals side by side in the project editor companion.** The companion splits into resizable columns and remembers their widths.
- **The window reopens on the monitor you last used.** Its position is saved as you move it, so a crash or force quit keeps it too.
- **Accounts keep their last Claude usage reading when a refresh is rate-limited.** The row shows how old the reading is, and automatic switching skips that account until a fresh one arrives.
- **Search results show their match count in a floating pill.**

### 🩹 Fixes

- **Linux keeps keyboard focus in browser chrome and sidebar rename,** and the sidebar sizes to the display's scale.
- **The remote browser proxy works again,** so remote browser views connect instead of failing to configure.
- **ZCode sessions can be renamed.** The new name is saved in ZCode's own session list.
- **Dev servers keep their titles** instead of flipping to localhost.
- **Search by Prompt opens a launch in the right session.**
- **Rewind's confirmation quotes the prompt you are rewinding to.**
- **Switching sessions closes an open image preview or model picker** instead of leaving it over the next session.
- **The session you clicked away from loses its highlight right away,** even when the new session has to wake first.
- **Toasts no longer block clicks underneath them,** and tooltips that got stuck now dismiss.

## 9.8.5 - 2026-09-16

**Ghostex 9.8.5 is out.** Agent Sync in the Agents Hub keeps every agent on your computer pointed at one shared set of skills, instructions, and hooks, plus switching a draft between Claude and Codex, annotations that clear after you send them, and fixes to chat and the sidebar.

### 🔗 Agent Sync

- **Keep every agent on one set of skills, instructions, and hooks.** Open the Agents Hub (Cmd+5) and choose Agent Sync to see each agent and profile on your computer, with a dot for Skills, Instructions, and Hooks and a list of problems such as broken links or copied skill folders.
- **Review a plan before anything changes.** Sync all or sync one agent to preview the links and instruction pointers Ghostex will write; instruction files with other content are backed up first and nothing is deleted.
- **Run it from the terminal too.** `ghostex agent-sync status`, `plan`, and `apply --yes` do the same scan, plan, and apply.

### 💬 Chat and agents

- **Switch a draft between Claude and Codex before the first message.** Use Switch Agent CLI in the model menu; the new agent picks its account by your Account for new sessions rule, and your unsent text stays in place.
- **Queued prompts go out after a manual /compact in Claude.** Messages you queued no longer stay held once compaction finishes.
- **Shift+Enter adds a new line wherever focus is in the chat view.**

### 📝 Annotations

- **Copying or sending annotations clears them.** This applies in the Browser toolbar and in Docs HTML files, and the toolbar's settings panel can turn it off.

### 🗂 Sidebar

- **Reveal Session leaves room around the session.** The revealed row stops 50px from the edge, below any pinned headers.
- **The selected session blends with tinted sidebars in dark mode.** Its fill is translucent instead of a flat gray block.
- **Dragging sessions is smoother.** The sidebar does less layout work while you drag.
- **Search by Prompt stays open when started from Previous Sessions.** Its floating button now matches the chat composer's look.

## 9.8.0 - 2026-09-16

**Ghostex 9.8.0 is out.** Continue a Codex conversation that is open in another session, animated session sections with a separate dot for pending questions, one menu style across the app, Search by Prompt filters in the toolbar, and a reliable restart of the background server after an update.

### 💬 Chat and agents

- **Continue a Codex conversation that is open somewhere else.** When Codex says the conversation is in use by another session, choose Continue here (or press Cmd+Enter) and Ghostex closes the other Ghostex session, retries, and keeps your draft unsent until it succeeds.
- **Rewind lands on the prompt you picked.** Claude slash commands now appear in the rewind list, so choosing a row no longer rewinds to a different prompt.
- **Delayed Send waits for the agent to really finish.** A scheduled send no longer goes out while the agent is still writing its last turn.
- **A session whose agent changed wakes with the right agent.** A session that started with one agent and was taken over by another now resumes with its current agent instead of the old command.
- **Cursor conversations keep their place.** Late thinking steps from Cursor no longer shift where your next message is sent.

### 🗂 A clearer sidebar

- **Session sections open and close with an animation.** Status dots stay put while rows slide, and a session waiting on a question shows its own pink dot.
- **Reveal Session is easy to spot.** After the section expands, the revealed session blinks with an outline, and the titlebar button uses a hollow circle.
- **Closing a project keeps you in your Space.** Ghostex moves focus to an awake session in the next project of the same Space instead of leaving it.
- **Light mode reads better.** The active session row and its hover buttons stand out more, and resize handles and agent tab drop targets use a softer gray.

### 🎨 One look for menus and scrollbars

- **Every menu shares one panel.** Dropdowns, context menus, and titlebar popups have the same rounded panel and shadow, and submenus open on click.
- **Scrollbars are thin and match your theme everywhere.** Terminals, the code editor, chat, and the menu bar panel all use the same slim scrollbar that appears on hover.
- **Long pick lists stay inside the window.** Delayed Send and other pickers scroll to the highlighted row instead of running off screen.

### 🔍 Search by Prompt

- **Agent and project filters sit in the toolbar.** They are dropdowns at the top right, and the list shows placeholders while your history loads.
- **Open Search by Prompt from Previous Sessions.** A Search by Prompt button floats over the Sessions list.

### 📝 Docs and views

- **The annotation toolbar sits above your selection.** It moves below the text near the top of the page, and the X marks text for removal with a note.
- **The Docs header shows Send or Copy with the annotation count.** It shrinks to an icon in narrow windows.
- **Titlebar view menus offer Configure view and Wake again.** Configure view opens that custom view in Settings, and a sleeping web view can be woken from its menu.

### 🩹 Fixes

- **The background server starts on the first try after an update.** Ghostex waits for the old server to exit before starting the new one, so "gxserver failed to start" no longer appears until you reload, and the copyable diagnostics explain any start failure.

## 9.7.0 - 2026-09-16

- New Features

  - Compact before you send. Press Option+Enter on macOS or Alt+Enter on Windows and Linux in the chat box, or right-click Send and choose Compact & Send, and Ghostex sends `/compact` first and queues your written prompt to go out the moment compaction finishes. Cursor's `/summarize` and Grok Build's compaction now use the same flow, with the same compaction card above the input and the same hold on queued messages, so nothing is delivered mid-compaction.
  - Open File/Folder Location is back, everywhere a path can be copied. Right-click a file reference or file-change path in chat, an image preview, a changed file in the Git row or the commit dialog, a project, or a Docs entry and reveal it in your computer's file manager. Image previews also say Copy Path or Copy URL depending on what the picture actually is.
  - File references open in Code or Docs with one click from composer pills and transcript paths, using the same view preference in both places. Double-click a composer pill to edit its text, and a view that is switched off simply leaves the menu instead of offering a dead action.
  - Delayed Send can wait for a specific date and time. Session Automations gains a Specific time choice beside After a delay on desktop, web, and mobile, using the local time of the device you set it on. The Postpone by submenu now also has Edit delayed send and Disable delayed send, and the web sidebar can cancel a pending send.
  - Projects you add join the Space that is open at the time and appear at its top, whether you add them from the More menu, the Add Project button on an empty list or empty Space, or the empty sidebar area's right-click menu. Add a project while Other is selected to keep it out of every Space.
  - Debugging is its own Settings page, above About. It starts with Show debug UI controls, and only with that on does it load the diagnostic logging scenarios, session debugging controls, Storage usage by feature with a way to clear disposable caches, and on-disk Ghostex folder sizes with Refresh and Open Folder. The storage inspector works from any open Ghostex page, not only the one that owns the data.
  - Docs keeps the files you have not saved yet in an Open Files list beside the tree, under the same section label, so switching between them no longer risks losing work.
  - Installing the Claude Code hooks keeps your Claude transcripts on disk instead of letting Claude delete them after 30 days. A retention value you set yourself is left exactly as it is.
  - App dialogs are native windows built from one shared modal kit, so every dialog has the same controls, spacing, and theming, and the New Thread picker has been restyled to match it, with centered key-hint chips.

- Major Improvements

  - Ghostex speaks about your computer, not your Mac. Settings, notifications, remote machines, Computer Use, the first-launch guide, Agents Hub, the Docs file menu, the export dialog, and the terminal font presets no longer name Finder, the Keychain, Launch Services, Low Power Mode, or "This Mac", and describe the same things in words that fit macOS, Linux, and Windows.
  - Every shortcut hint is written in your platform's notation. Tips, the model picker, Settings, the prompt editor, Find, Add Project, Docs, saved prompts, slash commands, and session notes all render the same chord the same way: compact glyphs on macOS, key names on Windows and Linux.
  - Long conversations open faster. Completed turns before the latest prompt arrive already collapsed and expand on demand, a page hidden for a moment is kept instead of rebuilt, and switching sessions runs one reconcile instead of several.
  - Changing the app, system, or terminal theme repaints every open terminal at once, including idle terminals and terminals in parked projects, and a light window no longer flashes the dark sidebar at startup.
  - Status cards above the composer and in the transcript share one shell and one motion: compact headers, the whole header as the hover target, animated open and close, and Subagents wearing the same pending-tool card as everything else.
  - The Windows prompt editor (Ctrl+G) ships inside Windows builds again and talks to the app over a named pipe, and its window no longer shows the generic Windows icon.
  - The main pane in Code, Browser, Kanban, Automate, and Docs keeps a minimum width of 455px, and the sidebar respects that floor when you drag it.
  - Hover the model or effort to see the Model & Effort Picker shortcut, and hover the context circle to read the agent's terminal status line.
  - Clean RAM tells you what it did: a toast confirms that the diagnosis prompt is on your clipboard and asks you to paste it into an agent session.

- Minor Improvements

  - Get Started agent tiles wrap onto new rows instead of squeezing.
  - The account switch submenu closes as soon as you pick an account, and the switch backdrop covers the whole chat pane until the new account is ready.
  - Chat popups keep the chat theme, so a light chat inside a dark app shows a light menu; the scroll-to-bottom pill takes the composer's border, fill, and text color; and a disabled image menu item looks disabled.
  - Generate Name comes before Rename in the rename dialogs.
  - Context details stay usable in a narrow pane, with a real height cap and a one-row footer.
  - The sidebar shows more loading bars while a large project inventory is still arriving.
  - The collapsed composer leaves room beside More actions instead of crowding it.
  - Unread notification text is darker in light mode, and session-list dots are visible there.
  - Escape and single-key terminal controls act immediately in chat instead of waiting on your login profile.
  - Workspace state is written off the UI thread, so clicking around no longer waits on a save.
  - Annotate in the Browser toolbar now opens inside the frame that holds the page content, so a Storybook story or another framed preview can be annotated instead of only the chrome around it. It also shows up again on Ghostex's own development pages, where it used to disappear before appearing.
  - Sidebar section headings (Pinned, Sessions, Drafts, Browser, Parked, Snoozed) carry an orange dot when a session there is working and a blue dot when one is done or waiting on you, counting rows hidden by collapse or Compact mode, plus a plain dot on the section holding the active session. Section labels are also a little larger.
  - Every sidebar tooltip waits exactly as long as the delay you set in Settings, including project titles, session cards, fixed action buttons, the branch badge, and the question dot. Moving from one label to the next no longer skips the wait.

- Stabilization

  - A cancelled Claude message that was never accepted returns its text to the composer, Rewind to here does the same, and Escape can no longer let a cancelled send slip through after the text comes back.
  - Maximized composers no longer show working, tasks, or subagents cards on top of the overlay.
  - Claude completion notifications wait while Claude still reports background work running.
  - Loading earlier history survives overlapping snapshots, and the pinned section keeps its drop gap when headings are collapsed.
  - Grok's always-approve composer row is no longer mistaken for a permission card, and Cursor's compaction tool catalog stays out of the transcript.
  - A file diff deep inside a Claude Bash result can no longer become a status card's heading.
  - Worktrees whose registered parent is a bare repository now list their first linked checkout.
  - Clicking the find bar, the address bar, or terminal search while the page has focus sends your keys to that field instead of the page.
  - The Clean RAM button keeps its width while it says Copied.
  - A macOS accessibility update no longer dismisses an open popup.
  - Pairing a phone with Easy Connect works again with the current Easy Connect helper. The phone app now tunnels with the same tailcat version the computer serves, so update the phone app and scan the code on the computer again.
  - A file opened into Docs from a chat link keeps working after a reload, and opening a Code link or another chat file no longer takes its access away. Two files with the same name in different folders also stay separate.

## 9.6.0 - 2026-09-15

- New Features

  - Your phone and your Mac can now drive a Windows computer. Install Ghostex on Windows, turn on SSH, and add the Windows address with your Windows username; the connection uses whichever Windows Environment that machine is set to, either native PowerShell with Windows folders or your selected WSL distribution with Linux folders. Native PowerShell projects need Windows agent CLIs installed, and after changing the environment and restarting Windows Ghostex you reconnect the phone or desktop to pick it up.
  - Install and update agent CLIs from Settings > Agents. Expand an agent row to install or update it, see its installed version and the command output, or open its install docs. Ghostex picks an updater for installations it recognizes and asks you which one to use when it cannot tell; mise is offered for the CLIs that support it and is the default when available. Commands run on the selected computer and keep running if you close Settings.
  - Welcome to Ghostex greets you the first time the app runs. Five panels cover the agents already on your computer with one-click installs for Claude Code, Codex and Cursor Agent, which views to show, phone pairing and notifications, and your first project folder with its default agent. "I already know Ghostex" skips the rest, and you can reopen the whole thing from Tips > Setup or Quick Access > Commands > Setup.
  - ZCode joins the agents Ghostex speaks natively, with chat messages, thinking, tool results, attachments and imported conversation history. Install its hooks in Settings > Agents to connect new conversations, and switch to Terminal for its setup, model menus and permission prompts. Campfire has been removed.
  - Unsent sessions collect in a Drafts section. A new session leads Sessions for ten minutes; after that, one that still has unsent text and has never received a message drops into Drafts, below Pinned and collapsed by default. Pin a draft to move it to Pinned without sending, and sending its first message returns it to Sessions.
  - Push a scheduled send later without rescheduling it. Right-click an agent with a timed Delayed Send, choose Postpone by, and add 10 minutes, 30 minutes, 1 hour, 2 hours or 5 hours to its existing send time. Session Automations can also wait for one specific agent on the same computer to stay idle for ten seconds before pressing Enter.
  - Start a chat message with `!` to run a shell command inside a Claude Code or Codex session, for example `! pwd`, with the command and its output shown in the conversation.
  - Question cards now use the real chat composer. Paste images to get numbered references and the same clickable thumbnails the composer shows, and anything you type is saved on your computer as you edit, so switching sessions or reopening Chat keeps your half-written answer with its question.
  - Handoff and Export are one page with two clear choices. Handoff writes the file and starts the follow-up session in a single click, and Export swaps the options for the saved path when it is done.
  - Annotate a Markdown file or an agent's reply and send the notes straight to an agent. Select text in Docs to comment or mark it Looks good, Clarify or Needs tests, then Send to deliver numbered feedback with line numbers into the session you last clicked, either its chat box or its terminal. Reply by Annotating, beside an agent reply, opens that reply in Docs for the same treatment, and Docs stays on screen while the feedback goes out.
  - Long conversations open faster and stay browsable. Older history arrives with completed turns already collapsed so you can scroll through prompts and answers without wading through tool logs, and expanding a turn or its files loads that detail on demand.
  - The buttons a session card shows on hover now also lead its right-click menu, in the card's own order, so the actions you chose are in both places. Close is the exception while it is on the card, and a new switch under General > Session Cards turns the whole behavior off.
  - Ghostex is in the official Homebrew cask, so `brew install ghostex` works without adding a tap first.

- Major Improvements

  - The account switch card stays up until the new account is actually confirmed and the conversation is ready on it, then briefly says so or offers Retry switch when it fails. It shows both accounts with their usage percentages over a dimmed conversation, and uses a compact one-row-per-account layout on phones and narrow chat panes.
  - Scrollbars look the same everywhere. A thin 5px track floats over the content, appears when you are near it, and reserves no gutter, across the sidebar, chat, dialogs, menus, Docs, Find, the terminal and the embedded Code editor.
  - A brand new Claude chat shows its model and effort straight away instead of waiting up to thirty seconds for its history to resolve, and changing the effort no longer replays a model command that is already applied.
  - The Install Hooks prompt is a friendly page with the agent's own logo and color and four cards explaining what hooks give you, rather than a bare warning.
  - The phone reconnects on its own. With Auto reconnect on, it checks the connection when you return to the app or its network changes and brings interrupted agent terminals back; a red cloud or Reconnect starts a fresh connection when you want one.

- Minor Improvements

  - Hide companion sits immediately beside Hide sidebar in the titlebar and uses one clear chat-bubble icon whether the companion is showing or not.
  - Open submenus stay open while the pointer crosses other menu rows, so you can move into them without rushing.
  - Hex colors in messages, inline code and tables get a small rounded swatch beside the value on desktop, mobile and web, and copying still gives you the plain text.
  - Cursor chats offer `/compact` alongside `/summarize`.
  - Claude's default-effort pricing notice appears in chat with its original explanation and choices, so you can answer it without opening Terminal.
  - The sessions sidebar stays on the left, and Cmd+B still collapses it.
  - Sleeping sessions keep their normal title color with a dimmer last-active time, while awake sessions show a stronger one.
  - Subagent transcripts have rounded corners and have dropped a header line that no longer said anything.
  - Diff cards open against the session's own working directory, so their files resolve in worktrees and subfolders.
  - A short copy sound can play whenever you copy from a terminal, a chat message, the chat composer, a copy button or a menu. It is off by default and lives under Settings > Notifications > Sounds.
  - Native modal windows keep square corners that match the current theme.
  - Forking a session names it after the original and saves that name through the agent's own rename, so it survives reopening the conversation.
  - Light mode sidebars have darker session titles and timestamps and noticeably clearer icons.
  - A prompt with no project shows a blank project label in Find instead of the words "No project".

- Stabilization

  - Codex questions asked mid-turn stay answerable after the turn ends.
  - One dead remote tunnel can no longer stall reconnects to every other computer.
  - Claude keeps its brand color on light notification tiles.
  - Rewinding to a prompt that appears twice now lands on the one you picked.
  - Sending from follow mode snaps to the bottom instead of flashing the Scroll to bottom button.
  - The favorite star stays bright in light mode, and session hover actions stay put next to a running countdown.
  - Companion width and the split control keep their size and color when the Browser takes focus, and the command pane's Expand no longer jumps when the pane minimizes.
  - Local commands such as `/usage` no longer leave a pending bubble behind, and the chat composer's top fade clears once the text stops overflowing.
  - Chat no longer gets stuck showing "Compacting" after a pasted terminal capture.
  - Sessions started from a custom profile pick up confirmed renames instead of staying pending.
  - A manually launched Codex opens in chat before its first hook arrives, and opening a file from chat works in projects reached through a symlink.
  - Closing Ghostex no longer leaves an orphaned editor server holding its port.
  - The workspace no longer flashes "Source is unavailable" or "No running terminal" while it restores at startup.
  - Tips you have already read stay read when settings are saved from elsewhere.
  - Session card title tooltips no longer pop up over the buttons inside the card or after the pointer has left the sidebar, and no tooltip opens on top of an open sidebar right-click menu.
  - Tall dialogs are measured without losing their height cap, so their actions no longer get clipped on Windows.
  - Terminal panes hand over leadership correctly for control keys, Alt combinations and plain arrow, Home and End presses.

## 9.5.1 - 2026-09-14

- New Features

  - Light mode, everywhere. Settings > General > Theme puts App theme first: Dark Gray, Light, or System, which follows your computer. The sidebar, titlebar and its popups, Settings, modals, Docs, Kanban, Automate, the Browser chrome, tooltips and native dialogs all follow it, and open windows change with the system instead of waiting for a restart. Chat and terminals follow the app theme by default and can each override it with Light, Dark or System. New installs start on System; a theme you already picked is kept, and the dark contrast and tint come back unchanged if you switch away and back. Terminal palettes come from the Ghostty themes already configured on your computer, including separate light and dark selections, and fall back to GitHub Light and GitHub Dark when nothing is configured.
  - Windows can run without WSL. Settings > General > Terminal > Windows Environment now offers native PowerShell projects and Windows agent CLIs, and that is the default. Native sessions persist, survive closing the app or restarting gxserver, and get their own agent hooks and resume commands. Switching environments asks whether to restart now or later, and existing projects and sessions stay in the environment they started in. The Code view still needs WSL.
  - Simple mode, in More actions or Settings > Chat, calms every chat at once: tool groups without a message collapse to a count, tool rows drop their command previews, and file edits collapse to "Edited 3 files". Expand any row for the usual detail.
  - Chat remembers where you were. Cmd+P opens Recent Sessions to jump between chats across projects, and Cmd+Ctrl+[ and Cmd+Ctrl+] walk back and forward through the ones you visited. Coming back restores your reading position, which tool cards were expanded, the composer cursor, and the account badge, context usage and status line while their values refresh. Older messages load as you scroll back into the conversation.
  - Your ZCode conversations show up in Quick Access next to Claude's and Codex's. Opening one resumes it in a terminal with `zcode --resume`, as long as the ZCode CLI is installed on that computer. Deleted, archived, running and subagent conversations are left out.
  - Web Preview on the phone. From a connected computer's menu, type an address or a port like `3000`, or pick a listening port from the list, grouped into Web pages, Development tools, Services and Other ports, searchable by page title, process or port, with titles, HTTP status and favicons where the page answers. Localhost links from chat, terminals and browser actions open there instead of in the phone's browser.
  - The mobile app picks Codex models and effort straight from the chat box, including before the first message of a new draft, and waits to apply them until the agent can take them. Long-press a session to park or unpark it, with a Parked section per project.
  - Right-click a view's titlebar button (Code, Browser, Kanban, Automate, Docs) for Reload and Sleep. Reload refreshes that view, and Sleep unloads it while keeping its place; for Code it stops the editor server too. Selecting the view again wakes it.
  - Default chat zoom, in Settings > Chat, scales the whole desktop chat interface from 70% to 200% in 5% steps: messages, controls and the prompt composer together.
  - The composer gets out of the way: scrolling up collapses it, returning to the bottom expands it, and the same toolbar buttons stay visible either way.

- Major Improvements

  - Chat is much lighter on resources. Renderers are reused instead of rebuilt, conversations keep their state when you leave them, the transcript runtime is shared between chats, and account and status chrome survives a renderer being released. Switching between chats is quick even with many of them open.
  - On macOS and Linux, Ghostex can let go of terminal viewers you are not looking at and reattach them when you come back. The agent keeps running the whole time; this never sleeps a session.
  - The embedded Code view is on code-server 4.136.2 with a newer VS Code, with each web view's lifecycle now isolated so reloading or sleeping one does not disturb the others. Installed and WSL Node checks moved to Node 24.
  - Codex questions asked mid-turn can be answered through the terminal editor, so an answer lands even while the agent keeps working.
  - Compaction is clear in both agents: `/compact` shows a card above the input, with Claude's reported progress or a looping bar for Codex, and anything you send or queue during it waits quietly instead of warning about delivery.
  - The live tool card at the bottom of chat shows the current work only until the same tool appears in the conversation, and clears when the turn ends, you stop the agent, or the agent asks for input. Finished searches and commands stay in that turn's work details.
  - Assistant messages that called tools expand them underneath, from a click on the text or the chevron beside it, and keep their full text and formatting when collapsed.
  - Parked sessions are always listed most recently active first, on desktop, mobile and web, even when your other sessions use manual ordering.

- Minor Improvements

  - As the chat narrows, toolbar buttons move into More actions one at a time (Summary mode, Session note, Stash prompt, Attach, Maximize, then Terminal View). If the context ring and effort still do not fit beside the model, they move together into a Model settings section at the top of More actions, and everything comes back as space opens up. Both open on a click instead of on hover.
  - Starting a new agent from Code, Browser, Kanban, Automate or Docs keeps that view open instead of jumping to Agents. With two split companion panes, a sidebar click or a new session goes to the pane you last worked in.
  - The chat status line appears as soon as its values are known, including the first time you open a chat, and wrapped rows stay centered with separators only between items on the same row.
  - Agents Hub, Quick Access, Saved Prompts, Sessions, Add Worktree, Add a machine, Easy Connect, Browser History and the Automation editor share one tab strip: a rounded track with a raised selected tab, in both appearances.
  - Background contrast, background tint and accent color are named "Dark theme ..." and live under Show Advanced, since they do not recolor light mode.
  - Agent panes and chat companion sidepanes stop shrinking below 388px, and command pane tabs sit flush with the panel edge.
  - The sidebar Search and Commands rows are shorter, giving the session list that space back, and Projects shows a loading skeleton until its first update arrives.
  - Docs toolbars are compact and borderless, with annotation icons in darker shades of their highlight colors so they stay visible on a light page.
  - Click the Subagents header to minimize the card to its header or open it again. It starts minimized in Simple mode, and your choice is remembered per session.
  - The transcript scrollbar is a thin 5px overlay that fades out when you stop scrolling.
  - Extra-high effort is labelled xHigh.
  - Pi, OMP, Hermes and Antigravity keep single newlines in what you send.
  - The working-and-waiting dot is pink now, and a session's Last Active label steps aside when it would overlap.
  - Clicking another titlebar dropdown's button closes the open one and opens the new one in the same click.
  - Selecting a session, focusing its terminal or pressing Escape now also marks its notification read, including one you had pushed to the back of the unread queue.
  - Sign-in notices in chat offer Switch account beside Open terminal, like usage-limit notices already did.
  - The Spaces editor and the Notifications popup are smaller, and the custom tag row puts its delete button first.
  - Three new CLI commands back the mobile features: `ghostex park-session`, `ghostex select-session-chat-model`, and `ghostex ports --json --web`.
  - Ghostex Help and Computer Use no longer invoke themselves implicitly; ask for them by name. The Beads Kanban titlebar tab is just Kanban.

- Stabilization

  - Queued Codex notices stay up until the send is actually delivered.
  - Opening a session that already has a terminal tab reuses it without stealing focus.
  - The Commands pane keeps what you typed in Action across a restore and an app restart.
  - Windows: a sidebar divider no longer keeps its hover state after the pointer leaves, drafts survive switching between chat and terminal, and a stale native server is replaced without stopping the agents on it.
  - A recycled TTY can no longer hand an OMP session the wrong identity.
  - Codex composer detection tells a real input box from a menu or a setup screen, so sends do not go to the wrong place.
  - The hooks permission prompt grows with its window instead of clipping.
  - A draft recovery you dismissed stays dismissed.
  - Returning to a chat can no longer leave a second composer behind.
  - Light mode keeps its one-pixel Browser pane and sidebar lines, app modals open white from the first paint, the active session row is easier to pick out, and search boxes no longer take a black border when focused.
  - Linux and Windows find the Ghostty config in the XDG config folder instead of only the macOS location.
  - Light chat uses the shared Codex logo, and copying Context details between Claude and Codex is hidden for now while it is reworked.

## 9.4.0 - 2026-09-12

- New Features

  - A Notifications bell sits in the titlebar with an unread count. Open it for one row per session, newest first, saying whether the agent finished its turn or needs you, with the last thing it said. Click a row to jump to that session, hover a row to dismiss it, and use Next unread, Mark all read or Clear all in the header. Cmd+I opens the panel, Cmd+Shift+U jumps to the latest unread, and Cmd+Ctrl+U pushes the current session to the back of the queue and moves to the next one. Scripts and agent hooks can post their own rows with `ghostex notify --title "..."`.
  - A new setup walkthrough, from Tips > Setup in the titlebar: what lives next to your agents, the agent CLIs you already have (found for you and listed), pairing your phone, and then opening your first project. "I already know Ghostex" leaves at any point. The automatic first run keeps the older setup screen for now, which lists the agents you have connected instead of every CLI it can find.
  - Make your own session tags. In Settings > General > Sidebar > Sidebar Tags choose Add tag, then give it a name, an icon and a color; New tag at the bottom of the Tag as menu opens the same form. Custom tags sit beside the built-in Priority, Progress and Type tags in menus and filters, can be reordered, hidden or deleted, show up in the mobile app, and work with `ghostex tag-session`.
  - Snooze a session until later: 1 hour, 3 hours, Tomorrow at 9:00, or Next week on Monday at 9:00. It sleeps in its own Snoozed section and returns to its usual place when the time comes. Unsnooze brings it back early.
  - Choose what a hovered session card shows. Settings > General > Session Cards has a strip of buttons (Rename, Pin, Note, Snooze, Close After Done, Tag, Park, Sleep, Close): click one to turn it on or off, drag to reorder them, and the chevron keeps everything before it hidden until you open it. Each project remembers whether its chevron is open.
  - Codex can ask you something while it keeps working. The question appears above the composer so you can keep typing: pick a suggested answer or write your own, move between questions with the arrows, collapse the panel to answer later, or Skip it. The sidebar shows a working spinner with a blue dot until you answer.
  - Switching a running session to another account keeps the session. Ghostex exits the CLI in its own terminal and resumes the same conversation there, so the tab and the chat stay open, and a card in the middle of the chat shows both accounts, their usage and the progress, with Retry switch if something fails. Usage-limit notices in chat now offer Switch account beside Open terminal.
  - The companion and Commands panes are remembered per view: one layout for Agents and one for the wide views (Browser, Code, Docs, Kanban, Automate), the same in every project. The Commands pane also minimizes itself a minute after you leave it, with commands still running, and a Keep open lock pauses that for the current project.
  - Chat follows your computer's appearance. Chat Appearance is System by default, so chat turns light or dark with the system; Light and Dark keep it in one palette.
  - Long projects stay readable: a project with more than 13 sessions starts compact and adds a "Show all N sessions" row, its header stays pinned while you scroll, and each project remembers the mode you chose.
  - The Docs files list can be hidden, peeked and pinned from the same corner button, remembers how you left it, and opens as a drawer when the window is narrow. Cmd+F (Ctrl+F on Windows and Linux) opens Find and Replace inside a Markdown document, or the files search everywhere else.

- Major Improvements

  - The titlebar usage popup is drawn by Ghostex itself instead of an embedded page, so it opens instantly and matches the rest of the app. Clicking the same button closes it, a click anywhere else (including in chat) closes it too, and Claude's Fable limit gets its own bar.
  - Claude buttons and rows show the two tightest of the weekly, five-hour and Fable limits, so a Fable limit that is running out can no longer hide behind the others. The launcher, the New Thread picker and Settings > Accounts use those same two numbers.
  - Account for new sessions has a new default, Auto, which weighs how much limit is left against how soon it resets and picks the account that can absorb the most work.
  - Account switches are verified before anything is relabeled: the running CLI keeps its old account until the exit and the resume both succeed. A manual switch then waits for your next message, and an automatic one continues the interrupted work by itself.
  - The Ctrl+G prompt editor is the same editor as the chat composer now, with F1 commands, find and replace, undo and redo, and image previews. The bundled Monaco copy is gone, so the app is smaller and long prompts behave the same everywhere.
  - Typing goes where you are looking. Keyboard input is routed through one owner, so focus can no longer end up split between a terminal, the chat box and the sidebar.
  - The status line and Context details are cleaner: every row holds a single value, rows with no data hide themselves until it comes back (your starred choices stay saved), and the line under the chat box holds its space and fades in instead of pushing the conversation down when usage arrives.
  - Scroll Chat to Bottom is a shortcut you can rebind. Ctrl+Shift+Down scrolls the focused chat to the bottom even while you are typing, and the pill shows whichever chord is bound.

- Minor Improvements

  - Summary mode has its own button in the chat toolbar when there is room, and stays under More actions when the chat is narrow.
  - Settings rows that depend on the row above them are indented and appear only once their parent is on.
  - In the Settings table of contents, a page or section title goes straight there; only the small chevron beside it expands or collapses the entries underneath.
  - In the chat's More actions menu, Switch Account opens on a click, so passing the pointer over it no longer opens the account submenu.
  - The model picker orders Cursor and Antigravity models like the rest, and Pi and Antigravity can generate session titles.
  - Codex update cards name both versions and explain the update in words instead of printing a raw install command.
  - The History button on a project header opens Quick Access > Sessions for that project with Closed selected, ready to search what you closed.
  - Folder paths in chat open in your system file explorer, and right-clicking any path offers Copy Path.
  - Extension commands, Open Terminal, account sign-in and `ghostex://terminal` links all run in the active project's folder; a remote project says so instead of quietly starting in your home folder.
  - An empty Spaces row offers Create space, and New Space is in the Other button's context menu.
  - The Notifications panel is wider, its header buttons show their hotkeys, agent icons stay live, and rows mark themselves read as you use them.
  - The Subagents card shows a Codex child's name beside its model and effort.
  - Right-click and dropdown menus in the shell are sized to their labels, so a short Copy and Paste menu stays compact.
  - Linux can install from the AUR: the `ghostex-bin` package is documented in the README.

- Stabilization

  - Ghostex starts from the desktop entry on Wayland compositors again: a running window is found through /proc instead of needing wmctrl.
  - Linux, WSL and remote Ubuntu installs ship the bundled skills, so first-run capability setup no longer fails there.
  - Remote setup reads the hostname without relying on PATH, thanks to @rgruenewald.
  - Closing an exited tab no longer leaves its neighbour stuck on Loading Chat.
  - Codex rewind starts from the prompt you highlighted.
  - The Claude usage-limit card no longer tells you to wait it out in the terminal; sending still cancels the wait on that account.
  - The chat account panel shows each email once, and usage-limit cards stay hidden across an account switch.
  - Opening a file from chat that lives outside the project is handed to the Code view's own workbench instead of waiting forever.
  - Command actions stage their scripts on macOS and Linux and reuse a surface that is already mounted.
  - Terminal streaming retires cleanly when the reply lands as a system row.
  - Enabled hover buttons on session cards use a neutral fill, and the Subagents row text no longer resizes the card title.
  - The Spaces row keeps the same gap while the session list scrolls.

## 9.3.0 - 2026-09-11

- New Features

  - Switching Spaces brings back what each Space was last showing: its last session, in that project's remembered view, and its scroll position. A new option lets the selected Space follow whichever session becomes active.
  - Landing on another project keeps that project's view (Code, Browser, Kanban, Automate or Docs) instead of jumping to Agents. Only clicking a session inside the project you are already in opens Agents.
  - Watch Claude's reply as it is written. Long answers stream into the chat straight from the terminal and switch to the saved message the moment it lands in the transcript. The view holds at the top of the new text so you can read it as it grows; press Option+Down or the "Scroll to bottom" pill to jump to the end.
  - Choose how new sessions pick their account: Most limit remaining (the default), Soonest reset, Most used first, Same as last session, or one pinned account.
  - The titlebar usage popup is one page for Claude and Codex: live limits per account, extra model limits behind a disclosure, and a 30-day token history for the provider, read from the conversations on your computer. Codex accounts with reset credits can redeem one right there.
  - Paste almost anything into Add Project: a folder path, a `cd` command, a clone command, or a GitHub, GitLab, Bitbucket or Azure DevOps link, and it routes itself to browse or clone. A path that is already a project offers to open it, and a file inside a repository offers the repository root.
  - Docs loads folder by folder and shows a cached tree instantly when you come back, while a background index keeps search complete. Big projects show up instead of hanging.
  - Park and tag in one gesture with "Show tag menu when parking", and parked sessions unpark themselves when you send them a message (on by default).
  - Chat sends now work with Hermes, Pi and OMP: Ghostex reads their input box and clears it before pasting.

- Major Improvements

  - gxserver uses far less CPU when idle with a large session list: polls no longer load every stopped session, fork families and searches read only what they need, and one process probe serves every session.
  - The Docs window is much lighter. The editors load when first needed instead of shipping a 13.5 MB page for every Markdown file.
  - Saved Prompts opens instantly: drafts no longer rescan storage on every keystroke, Recovered shows one row per session with earlier versions behind a popover, and history loads only when its tab opens.
  - Codex rewind is dependable. If Ghostex loses track of the new thread after a rewind, the dialog stays open with Retry synchronization instead of dropping your draft, and the rewound thread is adopted without the old one resurfacing.
  - Claude and Codex name their own sessions now. Ghostex no longer runs its first-prompt rename job, so nothing blocks typing while a title is generated. Manual rename and Generate Name remain.
  - Messages sent while a session is still starting stay in the transcript with a "Waiting for agent" status, plus Retry and Remove, and survive reopening the chat or switching devices.
  - The desktop shell's right-click and dropdown menus (titlebar, tabs, panes, browser profiles, terminal Copy and Paste, Keep Awake, the pet) are drawn by Ghostex itself, so they look the same on every platform and stay above the embedded browser on Linux.
  - Sending from chat clears whatever was already typed in the agent's terminal with a method proven for each agent, and checks the box is empty before pasting.

- Minor Improvements

  - Usage rows in Context details are one value each (5h limit, 7d limit, model limit, and both resets), and the dialog has a filter bar.
  - Dragging a session shows a ghost that matches the row, and the list reorders only when you drop.
  - Space buttons have 6px corners, their counts sit lower on the icon, and there is more room under the Spaces row.
  - Hidden emails use visible mask characters instead of a blur, so nothing shows through on select or hover.
  - The compaction hint moved into an info tooltip beside the activity title.
  - A new fork keeps its "Fork:" name until it earns its own.
  - Sidebar "last active" labels share one clock that ticks only when a label would change and pauses while the window is hidden.
  - File-change cards in chat use a darker background.
  - Option+Left and Option+Right in the terminal jump by word on macOS, like Ghostty.
  - The web app gets the new Add Project flow too.

- Stabilization

  - Sending works again in Codex 0.154: the input box is recognised with or without its animated particles, and the queued-message indicator is found anywhere on screen.
  - The skill picker no longer stays empty after a failed load. It shows loading, an error with Retry, or "No skills available", and reopening tries again.
  - Sidebar menus close when you click back into a terminal or browser.
  - Forked Codex sessions keep their inherited history when the chat opens.
  - After switching accounts, a usage limit hit by the new login shows again instead of staying hidden.
  - Account recovery no longer stops for every session when one of them fails, and failures are logged.
  - A third-party PostCompact hook no longer turns the compaction row into raw command output.
  - Account panels opened at the same time share one request instead of each asking the server.
  - Azure DevOps clone links keep their `_git` paths.
  - Remote machines' last-seen project lists are stored per machine, so one update cannot overwrite another's.

## 9.2.0 - 2026-09-10

- New Features

  - Slash commands you send from chat now stay in the conversation after a reload, together with their output. Long output expands when clicked, and model, effort, Fast mode and compaction results keep their status rows, thanks to @banozz0.
  - Bundled skills (Ghostex CLI, Ghostex Help, Browser Use and the rest) update themselves from GitHub, so a skill fix reaches you without waiting for a release. Installed skills refresh each time Ghostex starts; offline installs use the copy inside the app.
  - Park selected: select several sessions and park or unpark them together. Parking is on by default now, and its settings no longer hide behind Show Advanced.
  - The Extensions page has a Titlebar account usage section: star the Claude and Codex accounts whose usage you want to see in the titlebar.

- Major Improvements

  - The Subagents card knows what each subagent is really doing. Claude and Codex children are read from their own transcripts, so idle ones stay listed with paused clocks, each shows its model and effort (Opus 5 High), hovering shows the agent type, and clicking opens that exact transcript. When Ghostex cannot verify the roster it says so instead of animating stale work.
  - The chat box stays put while a conversation loads or resyncs. Loading shows in the message area, so a draft save or a status change can no longer take the box away while you type.
  - Hide emails now hides them everywhere: the status line under the chat box, context details, account dropdowns, sign-in fields, error messages, the New Thread picker and the titlebar usage popup.
  - Session titles no longer get stuck on generating. Interrupted title jobs are retired when Ghostex restarts, and Codex's own thread name finishes the wait.

- Minor Improvements

  - The Agents Hub MDs tab groups your shared agent markdown, and every group expands to its files.
  - Docs scans up to 20,000 files and folders per project, up from 1,200, and tells you when a project exceeds that instead of quietly showing an incomplete tree.
  - The titlebar's project name no longer collapses when there is room for it.
  - Disabled effort cards in the model picker stay opaque, in muted colors.

- Stabilization

  - The Help button and skill installs work again: 9.1.0 did not bundle the Ghostex Help skill, so Install and Help failed with "Ghostex Help install failed".
  - Sidebar menus close on the click that lands outside them, even when the pointer is already back over the sidebar, and the search button closes an open menu.
  - Codex 0.154's animated composer particles no longer make an empty chat box look like it has text.
  - Switching a draft's agent reloads its accounts, so the account menu cannot keep showing the previous provider's list.
  - The compaction hint reads "Send a message to queue it after compaction".

## 9.1.0 - 2026-09-10

- New Features

  - Ask Ghostex how it works. A new Help button in the titlebar starts a chat with an agent that knows the whole app: it explains a feature, walks you through a setup, or changes the setting for you when you ask.
  - Your browsing history is searchable, per project. Hold Back or Forward for the pages you visited, or press Cmd+Y (Ctrl+H elsewhere) to search everything.
  - Cmd+Shift+T opens a New Thread picker for the active project: type to filter your agents, press Tab on Claude or Codex to pick the account, or choose the Browser or Terminal row at the end.
  - Give a project its own views. Each one runs a command you choose and shows its output beside your work, alongside Agents, Code and Browser.
  - Drafts you type are now saved to disk as you go, so a restart, a crash, or a lost connection cannot take them. If a newer draft turns up from another device, Ghostex shows it with a preview and lets you keep either one.
  - File edits in a conversation can show the first lines of the change instead of only the path.
  - The quick model picker now works for Cursor, Grok Build and Antigravity too, not just Claude and Codex.
  - Every Space shows how many of its sessions want your attention and how many are working.
  - Reorder the titlebar's view buttons, and choose which ones appear at all.

- Major Improvements

  - Accounts has its own page in Settings, so every way in leads to the same place, and quick launch starts from your default account.
  - Every Settings page now shares one look: a heading, then a card of plain rows, one setting per row.
  - Activating a session reveals it wherever it appears: the sidebar switches Space, opens the project and group, and scrolls the session into view with room around it.
  - The sessions sidebar, the companion pane and the Commands pane remember how you left them for each view, so switching between Agents, Code and Browser restores that layout.
  - Starting a chat agent opens its chat right away and connects in the background, instead of waiting on a blank pane.
  - Opening Previous Sessions and the project lists is much faster: Ghostex no longer rescans every Claude and Codex file on disk each time.
  - Option+1, 2, 3 and so on now follow the titlebar order you see, so they keep working after you rearrange your views.

- Minor Improvements

  - Shortcuts now follow the key you pressed rather than the character it typed, so Option chords on macOS and non-US layouts such as AZERTY work as recorded.
  - Subagent transcripts open in the normal chat display, with verbose and summary as choices.
  - Paste or drop a link into the chat box and it becomes a reference pill like a file or a skill.
  - A Claude Code compaction shows its progress instead of looking frozen.
  - The usage rows in context details read your linked account, so they stay right even when the session has not reported yet.
  - Double-click either divider between three panes to make them all equal.
  - The compact view dropdown moves to the left of the titlebar, while the full view buttons stay centered.
  - The companion pane loses its own hide button; the titlebar owns it, and floating it out now fills the window.
  - Ghostex can trust an agent's project folder for you, so a session no longer stops on that prompt.
  - The Commands hint stays visible beside the pane buttons.
  - Extensions can see a project's git remote and which worktree it came from.
  - Sidebar project names all use one color, and a selected session's chrome matches the chat box.
  - Chat cards use the same font and line spacing as the rest of the conversation, and the minimap floats over the transcript instead of pushing it aside.
  - Two-finger zoom is off in Ghostex's own views and modals, and still on for web pages and extensions.
  - `ghostex guide` prints the app's reference docs, and `ghostex settings` reads and changes settings from the terminal.

- Stabilization

  - Pages no longer flash white while they load.
  - A link inside a conversation opens in the browser instead of replacing the chat with that page.
  - Sessions already running when Ghostex starts no longer arrive as attention notifications.
  - Cursor's newer input box is recognised again, Codex's thinking notice reads as a dialog, and Claude's streaming replies are no longer treated as finished turns.
  - A new session's title follows the project's own agent rather than a placeholder.
  - Drafts sort inside the project's Sessions list, below the pinned rows, on desktop and on your phone.
  - A prompt sent before the agent is ready is held in a queue instead of being lost.
  - A delayed send no longer closes the window it was typed in.
  - Closed sessions leave the Resources dropdown right away.

## 9.0.0 - 2026-09-08

- New Features

  - Sign in to your Claude and Codex accounts from inside Ghostex: start a login, confirm the email, reconnect one that stopped working, and swap which slot an account sits in, without opening a terminal.
  - Star an account to keep it in the titlebar, where a small badge opens a panel showing how much of each limit you have used, how quickly you are using it, and when it resets.
  - Ghostex now finds Claude and Codex conversations you started outside the app and offers to import them, so your existing work sits alongside your Ghostex sessions.
  - Open a subagent's own transcript from the task card that started it, and page back through its history without leaving the chat.
  - Recall prompts you recently sent straight from the chat box, including ones a delayed send delivered while you were away.
  - Grok joins the agents you can chat with.
  - Drag a project or a group onto a Space to move it there, and drag the Spaces themselves to reorder them.
  - Codex sessions now report their token use, limit windows, credits, and request timing, and you choose which of those rows to show and in what order.
  - Choose whether web pages in Ghostex's browser follow your system appearance or stay light or dark.
  - Swipe with two fingers on the trackpad to move Back and Forward through the sessions and views you visited.
  - Open a table from a chat message full screen.

- Major Improvements

  - The chat box is a new, much lighter editor. Reference pills, find and replace, go to line, soft wrap, and full keyboard editing all stay, and chats no longer download a large code editor to show you a text box.
  - The model and effort picker is now its own window, so you can call it up from terminal view as well as chat, and your choice is retried automatically when the agent is busy.
  - The Resources panel lists every project on its own instead of bundling them into "Other projects", and you can close a session straight from the panel.
  - However you activate a session, Ghostex now reveals it in the sidebar: it switches Space, expands the project and group, and scrolls the session into view.

- Minor Improvements

  - The app's default chrome color is a neutral dark instead of the icy tint; colors you picked yourself are untouched.
  - Draft sessions sit at the top of the list, newest first, marked with a pencil.
  - Hand the draft you typed in chat over to the terminal view.
  - Long dropdown lists can be searched instead of scrolled.
  - The chat box now glides out of the way as you scroll the conversation and back when you stop.
  - More keyboard editing in the chat box, including deleting to the start or end of a line.
  - Queued prompts show the shortcut that edits them.
  - Agent dialogs such as /usage always offer their exit button, so leaving one never means switching to the terminal.
  - The message history marks beside a conversation are larger and easier to hit.
  - The browser pane menu now opens as a titlebar popup like the other menus.
  - Turn off the terminal model picker shortcut if you would rather the terminal keep that key.
  - Chat images no longer show a zoom cursor.
  - Session menu labels are capitalized the same way everywhere.
  - The web app gets the same new chat box and reveals activated sessions too.

- Stabilization

  - Agent finished and stopped notifications no longer show up twice in a row.
  - Codex's local commands now show their full output, thanks to banozz0.
  - A rewind that works but cannot tidy the terminal keeps your draft and tells you, instead of dropping it.
  - Closing the last browser tab takes you back to Agents rather than leaving an empty browser.
  - The menu bar dropdown stays open when you switch to another app.
  - The active model is detected more reliably when the terminal and the picker disagree.
  - Double-clicking a prompt in Find resumes it even when the list scrolls under your cursor.
  - A project or group belongs to only one Space now, so it no longer appears twice in the sidebar or on your phone.

## 8.10.0 - 2026-09-07

- New Features
  - Sign in to several Claude or Codex accounts, switch a session between them, and let Ghostex move to the next account when one hits its limit. A setup guide walks you through each provider, and you can blur account emails when sharing your screen.
  - Diagrams written in chat messages or Docs now draw as pictures you can open full screen.
  - Dev Servers lists the local web servers your projects are running, with a titlebar button you can hide if you do not use it.
  - A minimap beside long conversations lets you jump back to any earlier turn.
  - Save a prompt you wrote straight from the chat into your Saved Prompts library.
  - Pick the model and the reasoning effort for Claude and Codex from the chat bar.
  - Browse the web servers running on a remote computer over SSH, inside Ghostex's browser.
  - Split the session you are on into a second pane on the right.
  - Mastra Code joins the agents you can launch.
  - Restart Ghostex from the app menu.
- Major Improvements
  - The terminal engine moves to zmx 0.8.1. Installing this version restarts your running sessions once. Agents come back automatically, but anything they had in flight at that moment is lost, so update at a quiet time.
  - Questions that used to appear only in the terminal now show up as cards in chat with buttons you can click: trust this folder, Codex dialogs, and the Grok, Hermes, and Pi permission prompts.
  - Long Codex transcripts open in a pager you can restore back to the chat view, and rewinding a conversation now works for Codex as well as Claude.
  - Chats you are not looking at release their memory against a budget, so keeping many sessions open costs noticeably less RAM.
  - Codex shows its local command output and its sub-agent activity in chat as they happen.
- Minor Improvements
  - Edit in the chat box with the keyboard: move the caret by word or line, reach the last queued message with Alt+Up, and use the usual text shortcuts.
  - Scroll continuously through models and effort levels in the picker instead of one step per gesture.
  - The chat box gets out of the way while you scroll the conversation and returns when you stop.
  - Context usage is shown as a percentage.
  - Notices, questions, tool runs, and activity rows share one card look across the chat.
  - A transcript you hand to another agent arrives as a named link instead of a bare file path.
  - The Resources panel lists sessions from every project, not only the one you are in.
  - The sidebar collapse, update, Back, and Forward buttons are one square family in the titlebar.
  - Terminal, browser, and editor panes follow the window's rounded corners.
  - Docs can reveal the file you have open, peek at the files list when you hover the expand button, and floats that list over a narrow pane instead of squeezing the page.
  - Docs uses the same palette as the Kanban board.
  - Settings previews the pairing QR code, and its search finds more of what is there.
  - The web app shows the same toasts as the desktop app and is served by its own `ghostex web` command.
  - Projects remember the session you were last on, and Quick Access reopens it.
  - The session list keeps the sections you collapsed.
- Stabilization
  - Restored terminals keep their soft wraps, so resizing the window reflows the text instead of leaving broken lines.
  - Sessions parked in the background stay attached and resize correctly when you come back to them.
  - Composer text is versioned, so the newest edit wins when the desktop, web, and phone apps are typing into the same session.
  - Arrow keys reach the agent list prompts that expect them.
  - A forked session no longer inherits an unbounded Codex history.
  - Codex sub-agent transcripts no longer set off agent hooks.
  - Command terminals for a remote project are created on that machine, and reconnecting recovers them.
  - Reading an agent's screen now takes a bounded slice of the terminal instead of the whole scrollback.

## 8.9.0 - 2026-09-05

- Major
  - Agent approvals start at Keep default. Claude and Codex no longer launch with permissions skipped; turn that on per app or per agent when you want it. Your existing choices are unchanged.
  - Quota, sign-in, and agent errors no longer lock the chat box. You see the error and can retry or switch models. Only screens that genuinely need an answer, like a sign-in dialog, still hold input.
  - Easy Connect installs itself with one click in Settings → Remote, instead of a `go install` command in a terminal. Pairing is now split into Connect a Phone, with the QR code, and Connect a Remote machine, with the code and SSH login the other computer needs.
  - First-run setup focuses on Codex, Claude, and Cursor, confirms each agent is connected before moving on, and offers skills as capabilities: Control Ghostex, Use your browser, Use your computer.
- Minor
  - Switching terminal tabs no longer reflows the agent's TUI. Only an on-screen chat view widens a session nobody is watching. This update does not restart your sessions.
  - Codex GPT 6 Astra joins the model lists, model rows are grouped under headings, and Claude's two Opus rows are listed separately.
  - A successful `/effort` or `/fast` change gets its own pill in the transcript, including Codex's Fast mode ON and OFF.
  - The model and options pills stay skeletons until a value is known, instead of showing the words Model and Options.
  - Codex's model picker works on a machine you are connected to remotely, so the phone and the web app can change it too.
  - A gxserver that fails to start offers Copy diagnostics on its toast, with the health probes, launcher log, and launchd state, minus tokens and paths.
  - Interrupting an agent twice no longer leaves you at a half-loaded shell.
  - Claude's "N skills available" notice is no longer drawn as a tool call.
  - The chat transcript's body text is easier on the eyes.
  - Tooltips wrap at a sensible width instead of stretching across the window, and the Terminal View preview shortens the agent's full-width rules.
  - Ghostex no longer quits a second after the Preparing Ghostex window on a first launch or after a Chromium runtime update.
  - A locally built development bundle no longer offers an update that would replace it with the released app.

## 8.8.0 - 2026-09-04

- Major
  - Pair a phone with Easy Connect: the new Mobile & Remote setup shows a code the Android app scans, Settings → Remote gains SSH access, Tailscale and paired-device cards in place of the tailcat panel, and saved machines are reached over an Easy Connect forwarder instead of a raw SSH host.
  - The Android app gets the matching setup flow (Welcome, connect, scan code, connected), a Can't reach checklist that names the cause of a failed connection, Tailscale SSH without a password, machine tabs with a cloud connect glyph and counts, and Delayed Send countdowns that tick from the phone clock.
  - Switch Account: a Claude or Codex session can be resumed under another account of the same agent family from the terminal action bar, the chat composer menu, or the sidebar card.
  - Antigravity CLI is a Chat View agent: its transcripts are followed, model and effort are read from the terminal footer, thinking stays visible as narration, its hooks are installed, and its own conversation names become session titles.
  - Only a terminal you are looking at sizes a session: hidden chat views and background clients rest at 200 columns, so agent CLIs stop truncating lines in Chat View and a hidden pane no longer pins the daemon narrow. Installing this release restarts every live zmx session once; agents resume from their saved commands.
  - Custom Views: add any number of named HTTP or HTTPS pages in Settings → Extensions, drag them into the order you want, and turn one off without losing its name and URL. Each enabled view becomes its own titlebar mode tab and opens in its own isolated page.
  - Codex model and effort are set from the chat pills: the pills list Codex's models, efforts and Fast mode the way Claude's do, and Ghostex drives Codex's own picker in the session terminal because Codex has no command form for it. Installing the hooks also adds a status line that names the model, so the pills are filled in before the first turn.
  - Chat View follows Claude Code's live work: the tool Claude is running right now shows as a card pinned to the bottom of the transcript, carrying the tool's own painted text and opening to the full call, and Claude's permission dialog is answered from chat with Yes or No. Claude's side panes no longer leak into the transcript, and its diff panel is closed again when nobody is watching the pane.
  - The context meter opens onto Claude's status line: a More details section groups Usage & cost, Context & cache and Session rows, including spend, rate limits, lines changed, prompt cache state and token counts. Star the rows you care about to keep them under the chat box, and drag them into the order you want.
  - A prompt Claude hands back comes back to the chat box. Pressing Escape just after a send returns the text to the composer, whether you pressed it in chat, in the terminal pane or on a phone, instead of leaving the message lost or reported as undelivered.
- Minor
  - The chat box is never locked. When a send is refused because input is held by another device, a question is waiting, or a mode switch is in flight, the draft stays editable and a red toast says why instead of the text box going read-only.
  - Settings → Remote stacks Easy Connect and Tailscale as expandable cards, so only one QR code is ever in front of you, and each path has its own on/off switch. Turning Tailscale off also hides it from the Mobile & Remote setup. Saved machines move to a compact grid and are edited in their own dialog.
  - A Codex session keeps the title Codex generates for it: Ghostex waits for Codex's own name and only steps in when that never lands, so a session no longer settles on the first few words of your prompt. A custom agent's default session name no longer blocks auto-naming either.
  - Dismissing a terminal notice in Chat View makes it stay dismissed; a banner that missed one screen probe used to reappear every few seconds.
  - Clicking a fork's earlier thread now opens it: a stopped ancestor is woken in place first, which keeps the fork family intact.
  - Sleep on a session card sends the running session to sleep instead of waking it.
  - nix-darwin computers find their own tools again: sessions keep the PATH their login shell builds instead of the app's, and Ghostex also looks in the Nix profile directories for `claude`, `bd` and `gx` (GitHub issue #118).
  - Queued prompts that Claude Code submits together no longer stay on screen labelled Queued, and the pane stops showing a stale working spinner after the reply lands.
  - Minimizing an Agents panel no longer nudges the first tab sideways or drops the panel's left edge line.
  - Usage analytics record which OS a phone or browser connects from, and which agent CLI a custom agent actually runs, instead of collapsing every custom agent into one bucket.
  - Product copy across the desktop, web and Android apps drops em dashes for punctuation that reads naturally.
  - Claude Code questions now stay in Chat View while background subagents work in the same session; previously a subagent's tool traffic retired the card within a second.
  - Claude's task list shows above the composer, context window usage appears in the composer, and a Claude statusLine command keeps the model and effort pills live.
  - Chat View retires terminal status rows by their first paragraph and transcript recency, approval cards no longer repeat the tool name, the context meter Compact button is simpler, option pill menus stay anchored while a choice loads, and the transcript selection toolbar stays one pill on mobile.
  - Cursor's Ready title ends the working spinner, custom agents built on Claude keep a stable identity, and disabled Antigravity or Claude hooks count as not installed.
  - Ghostex no longer bundles, downloads or symlinks the Beads `bd` CLI; install Beads on the machine and the Kanban board uses that copy.
  - Machine tabs count every session on the machine regardless of filters and hide idle awake counts, and Space swipe works across the whole sidebar page.
  - Tips & Tricks is refreshed for the current product surfaces, first-launch setup can finish when a project already exists and hands phone setup to Mobile & Remote, and product copy says computer instead of Mac.
  - The model catalog adds Cursor's Gemini 3.8 Flash and the Antigravity CLI lineup, the `ghostex sessions` mobile summary carries delayed-send deadlines and automation flags, and the Linux app syncs the X server before CEF parents into the embed host.
  - A Claude turn that finishes now shows the blue dot and plays the attention sound the way Codex does.
  - Split Right opens a session in a pane beside the focused agents pane from Advanced in its sidebar menu, on local and remote machines, the tabs bar above the pane can be shown even when the screen is not split, and a restart comes back on the pane and session you left.
  - Codex's options pill gains Plan mode, checked while Codex is actually in Plan mode, and Fast mode and Plan mode now share one Modes section.
  - Picker cards in chat start collapsed with their first two options side by side and expand when you click the title, answering one takes effect immediately and only returns with a reason if the answer did not land, and the Selected in terminal badge is gone.
  - Claude's "Resume full session as-is" row is answered with a single Escape.
  - Reasoning rows show their whole heading wrapped instead of one clipped line, the transcript stays pinned to the bottom as it grows, and the chat box's scrollbar appears only when the pointer is over it.
  - A session card shows a white dot on its agent icon while the chat box holds unsent text, and Switch Agent lists agents in the same order as the sidebar.
  - Session rows on a remote machine use the same spacing as the same project opened locally.
  - The new `ghostex resources` command prints the rows the desktop Resources panel shows together with the per-process sample behind them, and Clean RAM copies a diagnosis prompt built from that snapshot.
  - Sleep Inactive counts idle session daemons across every project rather than mounted panes, and a daemon belonging to another project's session is listed under that session instead of as an orphaned process.
  - The Tips warning about missing agent hooks opens Settings → Agents at the roster instead of an empty search, and only names agents you actually keep in the sidebar.

## 8.6.0 - 2026-09-02

- Major
  - The sidebar shows one machine at a time: machine tabs sit under Search, a remote tab's cloud icon connects or retries and explains a failure in its tooltip, right-clicking a tab hides the machine or opens its settings, and Add Project, Sort & Filter, Collapse All and Edit Machine now live in the More menu.
  - Spaces end with a built-in Other space that holds every project no Space claims, replacing the All Projects view on desktop, web and mobile.
  - Claude conversations can be rewound from Session Chat: every prompt has a Rewind to here button that drives Claude Code's own restore flow, the transcript then shows only the active branch, and the rewound prompt lands back in the composer for editing.
  - The Android app gains machine tabs and Spaces, a Web Preview that opens any port listening on the computer through the SSH connection with a picker of live ports, QR scanning to pair a tailcat machine from the desktop's Remote settings, and Hide from Sessions for machines you do not want polled.
  - Model, reasoning effort and Fast mode choices in the chat composer come from a published catalog that updates without an app release, and Codex sessions gain a Fast mode pill.
  - Sessions whose agent process dies outside Ghostex, including Quit Ghostex & BG Service, a crash or a reboot, now go to sleep instead of disappearing into history, keep their chat, and wake on the next launch.
- Minor
  - Native alert dialogs such as the paste-protection and close-terminal confirmations appear again instead of invisibly holding keyboard focus, thanks to banozz0.
  - Codex hooks are now marked trusted when installed, so Codex actually runs them instead of showing Installed while silently skipping them, and Settings says when a hook update is required.
  - A session started from Handoff or Export is created as a draft, so Chat View is available immediately and, when your default agent view is Chat, it opens straight into chat with the handed-off prompt in the composer.
  - Forked Claude and Codex sessions no longer share the parent's identity, so the fork and its parent stop showing the same chat and title.
  - The Session Chat context menu adds Locate File on paths and Copy URL, Open in Embedded Browser and Open in External Browser on links, and Save Image now works for large images.
  - Sleep and Wake are only offered for sessions that are actually running or sleeping, and Sleep All, Wake All and Pop Out Pane skip stopped history rows.
  - Waking a session or opening a new terminal takes one probe instead of three, session listing no longer reloads the whole registry on every request, and long zmx operations no longer stall unrelated actions.
  - The sidebar reconnects on its own with backoff after a gxserver restart, and remote machines stop refetching a full snapshot for every stale update over SSH.
  - Tailcat connections from Android 11 and newer work again, connection failures show the real cause, and newly paired machines no longer need to reach the relay map before the first tunnel byte.
  - Bundled skills install without Node or npm on the PATH, the Ghostex CLI link refuses to overwrite an unrelated ghostex or gx command, and first-launch setup waits for the daemon before reporting hook status.
  - Claude status rows are retired against the transcript so near-duplicate lines no longer linger, a /compact typed in the terminal shows the compacting card, and a sent message no longer reappears as an unsent draft on the next start.
  - The new `ghostex ports` command lists every listening TCP port on the machine, and `ghostex rewind-session-chat` drives a Claude rewind from the CLI.

## 8.5.0 - 2026-09-01

- Major
  - Cursor is now a full Chat View agent: sessions read their model, context window, reasoning effort and Fast mode live off the terminal, thinking shows as an activity card, Cursor's own questions are answered inline with Space and Enter, and transcripts export like any other agent.
  - Remote machines can be reached without a Tailscale account: gxserver runs its own tailcat tunnel, owns its key and address, comes back automatically after a restart, and is set up from the Remote tab in Settings.
- Minor
  - Cursor, Grok, Hermes, OMP and Pi sessions now name the screen that is blocking the composer — a picker, approval, sign-in or editor — instead of silently swallowing the message.
  - Codex and Claude always launch with their unattended permission flag, so turning Accept All off no longer leaves them stuck on an approval prompt nobody can answer.
  - Resuming or forking a Codex or Claude session no longer replays a stale session id from an earlier one-time command.
  - Session notes are edited in the same Monaco editor as the composer.
  - File and skill references appear as pills in the mobile and embedded chat composers instead of raw Markdown, and copy back out as plain text.
  - Opening a file at a specific line in an already-running Code tab works again, and falls back to copying the path with a notice when it cannot.
  - A single click on the collapsed command pane expands it, and the double-click-for-a-new-terminal gesture now applies only once it is open.
  - Close After Done and Sleep Inactive only sleep sessions that are actually running, so pinned, tagged and favorited sessions are no longer swept away.
  - The sidebar has symmetric gutters, separators that run its full width, and a plain gap against the workspace in place of the stacked separator strip.
  - The mobile chat view can switch an unprompted draft session's agent and send Enter or a shifted option key without typing into the terminal.
  - The transcript no longer shows a second typing indicator while the agent works, since the pinned working strip already reports it.
