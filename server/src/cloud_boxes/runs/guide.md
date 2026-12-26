WHAT THEY ARE FOR
  Heavy work, so this computer stays free. They cost the user money, so they start when the user, a
  Boost or your brief asks. You can always suggest one.

WHERE TO RUN IT FROM
  Your own git worktree: all its files go up, changes you haven't committed included. The project's
  main folder is the user's, and other chats may work in it. While files there aren't committed, a
  run from it is refused and says how many would go up; --with-uncommitted sends them, for when you
  know that all of them may go.
  ghostex cloud keep-here marks the folder you are in: nothing of it goes to a box, not of any folder
  in it either. Each worktree has its own mark and starts without one. You can turn it on, for work
  that must stay on this computer; only the user can turn it off (--off).

RUN A COMMAND
  ghostex cloud run -- cargo test --workspace
  ghostex cloud run --get dist -- 'npm ci && npm run build'
  ghostex cloud run --box old -- npm test

  It runs in the folder you are in, on a copy of the project as it is now, changes you haven't
  committed included. The output and the exit code are the command's own, and file names in the
  output are the ones on this computer. The last line says how long it took and what it cost.
  --get brings a file or folder back to the same place here, over what is there (`--get
  dist=/tmp/dist` puts it elsewhere). Nothing else the command writes comes back.
  --box <name> uses another box, so commands can run side by side.
  --on instabox|agent37|boat picks the service; otherwise the first one that can start is used.
  --on agentbox makes the box in Docker on this computer, --on agentbox:<server> on a server of the
  user's: free of the daily limit, never picked by itself, and only once the user installed AgentBox
  (agent-box.sh) in Settings › Cloud Boxes. The one here takes up to half of this computer. It asks
  the user once per project of its own, and --save doesn't work with it.
  --max <minutes> is the longest it may take: 720 at most, 360 without it. The box stays awake that
  long with this computer off; without --max, an hour.
  --no-wait returns as soon as it started.

  A run goes on when your command ends, your chat closes or this computer sleeps.
  ghostex cloud run --follow <run>      its last lines, then the rest as it comes; brings files back
  ghostex cloud run --stop <run>
  ghostex cloud runs                    boxes, the latest runs and today's cost

SEE AN APP
  ghostex cloud look --shot start --click 200,140 --shot opened -- ./run-app.sh
  ghostex cloud look --url http://localhost:3000 -- npm run dev
  ghostex cloud look --click 640,400 --type "hello" --key Return --shot sent

  The box has a private screen (1600x1000, --size changes it), so nothing opens on the user's. The
  command after -- starts the app; what `cloud run` built is there. --url opens a page in a browser
  there. Then the steps, in the order you give them: --click x,y --double-click x,y --right-click x,y
  --move x,y --drag x,y,x,y --scroll x,y,lines --type text --key ctrl+s --wait seconds --shot name.
  It prints the picture files. The app stays open for the next look, which needs only the steps.

THE BOX
  Linux, 8 CPUs where the plan has them, sudo without a password, internet. The project's tools
  aren't on a new one. What you install and build stays, so a second run is quick, until the box has
  not been used for 3 hours.
  --save keeps the box, tools and builds included, as what this project's new boxes start from.
  It sleeps soon after the work ends and then costs almost nothing. `ghostex cloud drop` deletes it.

WHAT STAYS HERE
  A folder with the keep-here mark, files git ignores, .env files, sign-ins, new keys and databases, other projects, and work on a
  security hole that isn't public. The command holds the files back itself and says which, and it
  refuses when a new file or the command holds what looks like a real key. Security work it knows
  only by the name of the branch or folder.

LIMIT
  At the daily limit the boxes stop until midnight. `ghostex cloud limit` shows it.
  `ghostex cloud limit 50 --why "<reason>"` asks the user for more with a card: for today, or from
  now on. After a no it can't be asked for an hour. `ghostex cloud spend` shows what each box cost.
  A box made some other way, with a service's key, is outside the limit, and the user has
  not agreed to one.
