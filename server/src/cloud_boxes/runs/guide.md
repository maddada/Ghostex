WHEN
  Use a box when the user, a Boost or your brief asks for it. When a build or test run here would
  take long, you may suggest one. Never start one by yourself.
  On the box: full builds, whole test suites, benchmarks, a test copy of an app, long jobs.
  Here: reading, editing, git, checks under a minute, anything that needs a sign-in or a key.

RUN ONE COMMAND
  ghostex cloud run -- cargo test --workspace
  ghostex cloud run --get dist -- 'npm ci && npm run build'
  ghostex cloud run --box old -- npm test

  It runs in the folder you are in, on a copy of the project as it is now, changes you haven't
  committed included. The output and the exit code are the command's own: a failure there is a real
  failure. File names in the output are the ones on this computer.
  --get brings a file or folder back to the same place here (`--get dist=/tmp/dist` puts it
  elsewhere). Nothing else the command writes comes back.
  --box <name> uses a second box beside the first, for work side by side (before and after a change).
  --on instabox|agent37|boat picks the service; otherwise the first one that can start is used.

  A run goes on when your command ends, your chat closes or this computer sleeps. For work that may
  take more than an hour, say the most it may take: with `--max 300` the box stays awake those 300
  minutes (720 at most) with this computer off; without it, an hour.
  When your own time limit is shorter than the work, start it, then watch it again:
  ghostex cloud run --follow <run>      its last lines, then the rest as it comes; brings files back
  ghostex cloud run --stop <run>
  ghostex cloud runs                    boxes, the latest runs and today's cost

SEE AN APP
  ghostex cloud look --shot start --click 200,140 --shot opened -- ./run-app.sh
  ghostex cloud look --url http://localhost:3000 -- npm run dev
  ghostex cloud look --click 640,400 --type "hello" --key Return --shot sent

  The box has a private screen (1600x1000, --size changes it), so nothing opens on the user's. The
  command after -- starts the app (build it first with `cloud run`); --url opens a page in a browser
  there. Then the steps, in the order you give them: --click x,y --double-click x,y --right-click x,y
  --move x,y --drag x,y,x,y --scroll x,y,lines --type text --key ctrl+s --wait seconds --shot name.
  It prints the picture files; open them to see them. The app stays open for the next look, which
  needs only the steps.

THE BOX
  Linux, 8 CPUs where the plan has them, sudo without a password, internet. Install what the project
  needs with the command itself. What you install and build stays, so a second run is quick, until
  the box has not been used for 3 hours.
  --save keeps the box, tools and builds included, as this project's starting point: use it once
  after a slow first setup.
  It sleeps after 5 minutes without work and then costs almost nothing. `ghostex cloud drop` deletes
  it now.

WHAT NEVER GOES
  Files git ignores, .env files, sign-ins, new keys and databases, other projects, and work on a
  security hole that isn't public. A run says which files stayed here. Don't work around it: no key,
  token or sign-in goes to a box in a command either, and never start a box with a service's key
  yourself.

LIMIT
  At the daily limit the boxes stop until midnight. `ghostex cloud limit` shows it; raising it asks
  the user.

IN YOUR REPLY
  Say what ran on the box, how long it took and what it cost (the last line says both), beside the
  result itself.
