#!/usr/bin/env python3
"""A list as long as people's lists get: <count> sleeping sessions beside <session>, written while gxserver is stopped.
Each is a copy of that session's row with an id, a title and a time of its own. The first <chats> of them also get a chat
of their own, cut from the longest one there: between 3 and 60 questions, so that the phone has something to read."""
import datetime, glob, json, os, random, sqlite3, sys, uuid

like, count, chats = sys.argv[1], int(sys.argv[2]), int((sys.argv + ["0"])[3])
dice = random.Random(like)
db = sqlite3.connect("file:" + os.path.expanduser("~/.local/state/ghostex/gxserver/state.db") + "?mode=rw", uri=True)
db.row_factory = sqlite3.Row
row = dict(db.execute("SELECT * FROM sessions WHERE sessionId = ?", (like,)).fetchone())
used = {one[0] for one in db.execute("SELECT id FROM id_allocations")}
words = "Order list,Checkout form,Bread recipe,Stock table,Delivery map,Price export,Login page,Photo upload,Mail template,Search box,Opening hours,Voucher codes".split(",")
now = datetime.datetime.now(datetime.timezone.utc)
mirror = os.path.expanduser("~/.local/state/ghostex/gxserver/acp-mirror")


def write_chat(own, number, ended):
    # The files are named after agent, server, project and session; the last part is the session.
    longest = max(glob.glob(f"{mirror}/*.jsonl"), key=os.path.getsize)
    lines = [json.loads(line) for line in open(longest)]
    asked = [at for at, line in enumerate(lines) if line.get("role") == "user"]
    # A turn begins with its "working" line, just before the question.
    start = max(0, asked[-min(len(asked), dice.randint(3, 60))] - 1)
    late = max(line["timestamp"] for line in lines[start:]) - int(ended.timestamp() * 1000)
    with open(f"{longest.rsplit('-', 1)[0]}-{own}.jsonl", "w") as file:
        for line in lines[start:]:
            if line.get("role") == "user":
                line["text"] = f"Chat {number}: {line['text']}"
            file.write(json.dumps({**line, "timestamp": line["timestamp"] - late}) + "\n")


for number in range(1, count + 1):
    # server/src/ids.rs
    while (own := "G" + str(dice.randint(0, 9)) + "".join(dice.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(3))) in used:
        pass
    used.add(own)
    ended = now - datetime.timedelta(hours=number)
    at = ended.strftime("%Y-%m-%dT%H:%M:%S.000Z")
    if number <= chats:
        write_chat(own, number, ended)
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
