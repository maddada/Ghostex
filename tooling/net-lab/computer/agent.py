#!/usr/bin/env python3
"""The lab's agent, an "Any ACP agent" for Ghostex: starts with a long chat, notes every message it gets and answers at once,
or, while the file "works" is there, only once that is gone: until then it is in the middle of its turn."""
import json, os, random, sys, time, uuid

OUT, TURNS = os.environ["LAB_OUT"], int(os.environ.get("LAB_TURNS", "200"))
MIRROR = os.path.expanduser("~/.local/state/ghostex/gxserver/acp-mirror")
ANSWER = (
    "The oven schedule now reads the opening hours first and only then the orders, so a late order no longer pushes the "
    "first batch back. I checked it with twelve made-up orders and the totals agree with the paper list.\n\n"
    "```ts\nexport function total(rows: Row[]) {\n  return rows.reduce((sum, row) => sum + row.price * row.count, 0);\n}\n```\n\n"
    "- The list keeps its order\n- The label on the second button still says **Save**\n\nEnd of answer {}."
)

# With LAB_TEXT=docs every answer is another piece of Python's own manual: prose and code that pack as people's chats do.
# ANSWER over and over packs to almost nothing, and a slow line then looks fast.
# "pages" are ten times as long: the newest 150 questions with their answers are about 2.7 MB, the size of a large real chat.
VARIED = {"docs": (300, 2500), "pages": (6000, 28000)}.get(os.environ.get("LAB_TEXT"))


def texts(session):
    from pydoc_data.topics import topics

    manual, dice = "\n\n".join(topics[name] for name in sorted(topics)), random.Random(session)

    def piece(least, most):
        begin = manual.find("\n\n", dice.randrange(len(manual) - most - 5000)) + 2
        return manual[begin : begin + dice.randint(least, most)].strip()

    while True:
        yield piece(30, 300), piece(*VARIED)


def out(message):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
    sys.stdout.flush()


def history(session):
    os.makedirs(MIRROR, mode=0o700, exist_ok=True)
    path = f"{MIRROR}/{session}.jsonl"
    if os.path.exists(path):
        return
    begin = int(time.time() * 1000) - TURNS * 60000
    with os.fdopen(os.open(path, os.O_CREAT | os.O_WRONLY | os.O_APPEND, 0o600), "w") as file:
        varied = texts(session) if VARIED else None
        for i in range(TURNS):
            asked, answered = next(varied) if varied else ("Look at the order list once more", None)
            turn, at = f"seed-{i}", begin + i * 60000
            for row in (
                {"kind": "lifecycle", "state": "working", "turnId": turn, "timestamp": at},
                {"kind": "message", "role": "user", "id": f"{turn}:user:1", "text": f"{asked} (message {i + 1})", "turnId": turn, "timestamp": at},
                {"kind": "message", "role": "assistant", "id": f"{turn}:assistant:2", "text": ANSWER.replace("answer {}", f"answer {i + 1}") if answered is None else f"{answered}\n\nEnd of answer {i + 1}.", "turnId": turn, "timestamp": at + 1000},
                {"kind": "lifecycle", "state": "completed", "turnId": turn, "timestamp": at + 1500},
            ):
                file.write(json.dumps(row) + "\n")


count = 0
for line in iter(sys.stdin.readline, ""):
    message = json.loads(line)
    number, method, params = message.get("id"), message.get("method"), message.get("params") or {}
    if method is None or number is None:
        continue
    if method == "initialize":
        out({"id": number, "result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}})
    elif method == "session/new":
        session = "lab-" + (os.environ.get("GHOSTEX_GLOBAL_SESSION_REF") or str(uuid.uuid4())).replace(":", "-")
        history(session)
        out({"id": number, "result": {"sessionId": session}})
    elif method == "session/prompt":
        count += 1
        text = "".join(block.get("text", "") for block in params["prompt"] if block.get("type") == "text")
        with open(f"{OUT}/received.jsonl", "a") as file:
            file.write(json.dumps({"at": time.time() * 1000, "session": params["sessionId"], "text": text}) + "\n")
        out({"method": "session/update", "params": {"sessionId": params["sessionId"], "update": {
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": f"Noted ({count})."}}}})
        while os.path.exists(f"{OUT}/works"):
            time.sleep(0.05)
        out({"id": number, "result": {"stopReason": "end_turn"}})
    else:
        out({"id": number, "result": {}})
