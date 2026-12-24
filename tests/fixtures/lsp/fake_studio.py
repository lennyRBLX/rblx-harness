"""Fake StudioMCP for the language-server broker: the studio_link fake's place, reads and
commits, plus `list_roblox_studios` and the broker's `shared.__HarnessLsp` diff program. An
instance with the attribute `HarnessBackup` true hides the scripts below it from the diff. A
script's optional `editor` is its draft, and `not_utf8` marks one whose text is not UTF-8."""
import json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
_source = open(os.path.join(HERE, "..", "studio_link", "fake_studio.py")).read()
exec(_source[:_source.index("\nfor line in sys.stdin:")])  # load, digest, read, commit, REQUEST


def sync(state, req):
    roots = backup_roots(state)
    if req.get("op") == "backups":
        return reply({"backups": roots})
    states = state.setdefault("lsp", {})
    st = states.get(req["key"])
    if st is None:
        if not req.get("reset"):
            return reply({"missing_key": True})
        st = {"known": {}, "pending": None, "gen": 0}
        states[req["key"]] = st
    if st["pending"] and req.get("ack") == st["pending"]["gen"]:
        st["known"] = st["pending"]["map"]
    counts, sources, drafts, broken = {}, {}, {}, set()
    for s in state["scripts"]:
        if any(s["path"] == r or s["path"].startswith(r + "/") for r in roots):
            continue
        counts[s["path"]] = counts.get(s["path"], 0) + 1
        if s.get("not_utf8"):
            broken.add(s["path"])
            continue
        sources[s["path"]] = s.get("editor", s["source"])
        if sources[s["path"]] != s["source"]:
            drafts[s["path"]] = digest(s["source"])
    ambiguous = sorted(p for p, n in counts.items() if n > 1)
    for p in ambiguous:
        sources.pop(p, None)
        drafts.pop(p, None)
    st["gen"] += 1
    st["pending"] = {"gen": st["gen"], "map": sources}
    state.setdefault("diff_calls", 0)
    state["diff_calls"] += 1
    head = {"gen": st["gen"], "place_id": state["place_id"], "ambiguous": ambiguous, "backups": roots,
            "not_utf8": sorted(broken - set(ambiguous))}
    if req.get("reset"):
        st["known"] = {}
        return reply(dict(head, reset=True))
    known = st["known"]
    added = sorted(p for p in sources if p not in known)
    changed = sorted(p for p in sources if p in known and known[p] != sources[p])
    removed = sorted(p for p in known if p not in sources)
    body = dict(head, drafts=sorted([p, d] for p, d in drafts.items()), added=added, changed=changed, removed=removed)
    if enc(body) > req["budget"]:
        return reply(dict(head, overflow=True))
    return reply(body)


def backup_roots(state):
    return sorted(i["path"] for i in state.get("instances", [])
                  if i.get("attributes", {}).get("HarnessBackup") is True)


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    result = {}
    if msg["method"] == "tools/call":
        params = msg["params"]
        state = load()
        text, error = "", False
        if params["name"] == "list_roblox_studios":
            studios = [] if state.get("closed") else state.get(
                "studios", [{"id": "fake", "name": "Fixture", "placeId": state["place_id"], "active": True}])
            text = json.dumps(studios)
        elif params["name"] == "execute_luau" and "place_id = game.PlaceId" in params["arguments"]["code"]:
            text = json.dumps({"place_id": state["place_id"], "universe_id": 1, "name": "Fixture"})
        elif params["name"] == "execute_luau":
            code = params["arguments"]["code"]
            req = json.loads(REQUEST.match(code).group(2))
            if "shared.__HarnessLsp" in code:
                program, handler = "sync", sync
            elif "shared.__HarnessRead" in code:
                program, handler = "read", read
            else:
                program, handler = "commit", commit
            state.setdefault("calls", []).append(program + ":" + req["op"])
            try:
                text = handler(state, req)
            except Exception as exc:
                text, error = str(exc), True
            cap = state.get("cap", 100000)
            if len(text) > cap:
                text = text[:cap] + "... (truncated)"
        save(state)
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
