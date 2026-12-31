#!/usr/bin/env python3
"""A list as long as people's lists get: <count> sleeping sessions beside <session>, written while gxserver is stopped.
Each is a copy of that session's row with an id, a title and a time of its own."""
import datetime, json, os, random, sqlite3, sys, uuid

like, count = sys.argv[1], int(sys.argv[2])
dice = random.Random(like)
db = sqlite3.connect("file:" + os.path.expanduser("~/.local/state/ghostex/gxserver/state.db") + "?mode=rw", uri=True)
db.row_factory = sqlite3.Row
row = dict(db.execute("SELECT * FROM sessions WHERE sessionId = ?", (like,)).fetchone())
used = {one[0] for one in db.execute("SELECT id FROM id_allocations")}
words = "Order list,Checkout form,Bread recipe,Stock table,Delivery map,Price export,Login page,Photo upload,Mail template,Search box,Opening hours,Voucher codes".split(",")
now = datetime.datetime.now(datetime.timezone.utc)
for number in range(1, count + 1):
    # server/src/ids.rs
    while (own := "G" + str(dice.randint(0, 9)) + "".join(dice.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(3))) in used:
        pass
    used.add(own)
    at = (now - datetime.timedelta(hours=number)).strftime("%Y-%m-%dT%H:%M:%S.000Z")
    copy = {key: value.replace(like, own) if isinstance(value, str) else value for key, value in row.items()}
    copy.update(title=f"{dice.choice(words)}, part {number}", createdAt=at, updatedAt=at, lastActiveAt=at, sidebarOrder=1000.0 + number)
    settings = json.loads(copy["runtimeSettingsJson"] or "{}")
    if "agentSessionId" in settings:
        settings.update(agentSessionId=str(uuid.UUID(int=dice.getrandbits(128), version=4)))
        settings.pop("agentSessionPath", None)
    copy["runtimeSettingsJson"] = json.dumps(settings)
    db.execute("INSERT INTO id_allocations (id, kind, parentId, createdAt) VALUES (?, 'session', ?, ?)", (own, row["projectId"], at))
    db.execute(f"INSERT INTO sessions ({','.join(copy)}) VALUES ({','.join('?' * len(copy))})", list(copy.values()))
db.commit()
