"""Fake StudioMCP for the test-session, backup, model and attribute tests: the studio_link
fake's place, reads, probes, commits and transfers, plus the `shared.__HarnessTree` and
`shared.__HarnessSession` programs, attribute removals in commits, and test windows.

State beyond the studio_link fake: `studios` (Edit entries), `test_windows` (`{"id", "role"}`
entries listed after them), `launch_plan` (one of `ok`, `hang` or `busy` per launch; default
`ok`; a hung test ignores EndTest), `models` (instance path to base64 `.rbxm`), and a script's optional `enabled`."""
import base64, json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
_link = open(os.path.join(HERE, "..", "studio_link", "fake_studio.py")).read()
exec(_link[:_link.index("\nfor line in sys.stdin:")])

link_commit = commit
BACKUPS = "ServerStorage/HarnessBackups"


def under(path, root):
    return path == root or path.startswith(root + "/")


def everything(state):
    return state["scripts"] + state.setdefault("instances", [])


def in_backup(state, path):
    return any(under(path, i["path"]) and i.get("attributes", {}).get("HarnessBackup") is True
               for i in state.setdefault("instances", []))


def commit(state, req):
    removals = req.pop("removals", [])
    outcomes = [{"path": r["path"], "status": "ready" if nodes(state, r["path"]) else "removal-root-missing",
                 "digest": None} for r in removals]
    if any(o["status"] != "ready" for o in outcomes):
        return reply({"status": "refused", "reason": "studio-write-refused: nothing was written",
                      "entries": outcomes})
    if req["entries"] or req.get("attributes"):
        text = link_commit(state, req)
        if '"status": "committed"' not in text:
            return text
        entries = json.loads(text[5:-5])["entries"]
    else:
        entries = []
    state.setdefault("removals", []).extend(removals)
    for r in removals:
        for node in everything(state):
            if under(node["path"], r["path"]) and not in_backup(state, node["path"]):
                for name in r["names"]:
                    node.get("attributes", {}).pop(name, None)
    return reply({"status": "committed", "reason": None, "entries": entries + [
        {"path": r["path"], "status": "attributes-removed", "digest": None} for r in removals]})


def tree(state, req):
    op = req["op"]
    if op == "attributes":
        names, roots, count = {}, [], 0
        for root in req["roots"]:
            found = nodes(state, root)
            roots.append({"path": root, "status": "present" if len(found) == 1 else ("missing" if not found else "ambiguous")})
            for node in everything(state):
                if under(node["path"], root) and not in_backup(state, node["path"]):
                    count += 1
                    for name, value in node.get("attributes", {}).items():
                        entry = names.setdefault(name, {"name": name, "count": 0, "types": [type(value).__name__],
                                                        "example": node["path"]})
                        entry["count"] += 1
        return reply({"roots": roots, "names": list(names.values()), "instances": count})
    if op == "backups":
        label = BACKUPS + "/" + req["label"]
        if not [i for i in state.setdefault("instances", []) if i["path"] == label]:
            return reply({"status": "missing"})
        copies = [{"name": n["path"].rsplit("/", 1)[1], "class": n["class"], "path": n["path"],
                   "source": n.get("attributes", {}).get("HarnessSource")}
                  for n in everything(state) if n["path"].rsplit("/", 1)[0] == label]
        return reply({"status": "present", "path": label, "copies": copies})
    if op == "backup":
        label = BACKUPS + "/" + req["label"]
        if [i for i in state["instances"] if i["path"] == label]:
            return reply({"status": "refused", "reason": "label-exists", "path": label})
        for path in req["paths"]:
            if len(nodes(state, path)) != 1:
                return reply({"status": "refused", "reason": "path-missing", "path": path})
        if not [i for i in state["instances"] if i["path"] == BACKUPS]:
            state["instances"].append({"path": BACKUPS, "class": "Folder", "attributes": {}})
        state["instances"].append({"path": label, "class": "Folder",
                                   "attributes": {"HarnessBackup": True, "HarnessCreated": req["created"]}})
        copies = []
        for path in req["paths"]:
            name = path.rsplit("/", 1)[-1]
            scripts = 0
            for node in [dict(n) for n in everything(state) if under(n["path"], path)]:
                copy = json.loads(json.dumps(node))
                copy["path"] = label + "/" + name + node["path"][len(path):]
                if node["path"] == path:
                    copy.setdefault("attributes", {})["HarnessSource"] = path
                if "source" in copy:
                    state["scripts"].append(copy)
                    scripts += 1
                else:
                    state["instances"].append(copy)
            copies.append({"source": path, "name": name, "scripts": scripts})
        return reply({"status": "saved", "path": label, "copies": copies})
    slots = state.setdefault("tree_slots", {})
    if op == "serialize":
        held = [s["path"] for s in state["scripts"] if under(s["path"], req["path"])]
        if held:
            return reply({"status": "refused", "reason": "holds-scripts", "scripts": len(held), "first": held[0]})
        model = state.get("models", {}).get(req["path"])
        if model is None:
            return reply({"status": "refused", "reason": "path-missing"})
        slots[req["id"]] = model
        return reply({"status": "serialized", "bytes": len(base64.b64decode(model)), "instances": 1})
    if op == "page":
        data = base64.b64decode(slots[req["id"]])[req["offset"]:req["offset"] + req["size"]]
        return reply({"offset": req["offset"], "next": req["offset"] + len(data),
                      "data": base64.b64encode(data).decode()})
    if op == "clear":
        slots.pop(req["id"], None)
        return reply({"cleared": True})
    raise ValueError(op)


def session(state, req, datamodel, studio):
    op = req["op"]
    state.setdefault("session_calls", []).append("%s:%s:%s" % (op, datamodel, studio))
    windows = state.setdefault("test_windows", [])
    if op == "live":
        rows = [{"path": s["path"], "name": s["path"].rsplit("/", 1)[1], "class": s["class"],
                 "run_context": s.get("rc"), "enabled": s.get("enabled", True)}
                for s in state["scripts"]
                if s["class"] in ("Script", "LocalScript") and s["path"].rsplit("/", 1)[1].startswith("LIVE.")]
        return reply({"running": False, "scripts": rows})
    if op == "flags":
        for item in req["set"]:
            found = matches(state, item["path"])
            if len(found) != 1:
                return reply({"status": "refused", "reason": "path-missing", "path": item["path"]})
            found[0]["enabled"] = item["enabled"]
        return reply({"status": "set", "count": len(req["set"])})
    if op == "launch":
        state["launches"] = state.get("launches", 0) + 1
        plan = state.setdefault("launch_plan", [])
        behavior = plan.pop(0) if plan else "ok"
        n = state["launches"]
        state["hung"] = behavior == "hang"
        if behavior == "busy":
            state["launch"] = "error Failed to start the test because a previous one is still in progress."
            return reply({"status": "launching"})
        state["launch"] = "pending"
        state["launch_args"] = req["args"]
        windows.append({"id": "server-%d" % n, "role": "Server"})
        if behavior == "ok":
            windows.extend({"id": "client-%d-%d" % (n, i), "role": "Client"} for i in range(req["clients"]))
            state["players"] = req["clients"]
        else:
            state["players"] = 0
        return reply({"status": "launching"})
    if op == "launch_status":
        return reply({"launch": state.get("launch")})
    if op == "players":
        return reply({"players": state.get("players", 0), "server": True})
    if op == "ping":
        return reply({"ok": True})
    if op == "end":
        state.setdefault("end_reasons", []).append(req["reason"])
        if state.get("hung"):
            return reply({"status": "ending"})
        state["test_windows"] = []
        state["launch"] = "done " + req["reason"]
        return reply({"status": "ending"})
    if op == "wait":
        found = [i for i in everything(state) if i["path"] == req["path"]]
        if not found:
            return reply({"status": "missing"})
        value = found[0].get("attributes", {}).get(req["attribute"])
        return reply({"status": "done", "value": value} if value is not None else {"status": "pending"})
    raise ValueError(op)


def studios(state):
    listed = list(state.get("studios", [{"id": "fake", "name": "Fake", "mode": "Edit",
                                         "placeId": state["place_id"], "persistedToCloud": True}]))
    listed += [{"id": w["id"], "name": None, "mode": "Play", "placeId": state["place_id"]}
               for w in state.get("test_windows", [])]
    return listed


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    result = {}
    if msg["method"] == "tools/call":
        params = msg["params"]
        arguments = params.get("arguments", {})
        state = load()
        text, error = "", False
        try:
            if params["name"] == "list_roblox_studios":
                text = json.dumps({"studios": studios(state)})
            elif params["name"] == "get_studio_state":
                window = [w for w in state.get("test_windows", []) if w["id"] == arguments.get("studio_id")]
                text = ("Current Studio Mode: Play\nFocused DataModel in the viewport: %s" % window[0]["role"]
                        if window else "Current Studio Mode: Edit")
            elif params["name"] == "execute_luau":
                code = arguments["code"]
                m = REQUEST.match(code)
                if m is None and "shared.__HarnessTransfer" in code:
                    state.setdefault("calls", []).append("transfer")
                    text = transfer(state, code)
                elif m is None:
                    raise ValueError("fake studio cannot run this code")
                else:
                    req = json.loads(m.group(2))
                    if "shared.__HarnessSession" in code:
                        text = session(state, req, arguments.get("datamodel_type"), arguments.get("studio_id"))
                    else:
                        program = ("tree" if "shared.__HarnessTree" in code
                                   else "read" if "shared.__HarnessRead" in code
                                   else "probe" if "shared.__HarnessProbe" in code else "commit")
                        state.setdefault("calls", []).append(program + ":" + req.get("op", "paths"))
                        text = {"tree": tree, "read": read, "probe": probe, "commit": commit}[program](state, req)
            else:
                raise ValueError("fake studio has no tool " + params["name"])
        except Exception as exc:  # Studio reports Luau errors as tool errors
            text, error = str(exc), True
        save(state)
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
