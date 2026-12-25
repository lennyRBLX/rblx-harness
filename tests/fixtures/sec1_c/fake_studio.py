"""Fake StudioMCP for the test-session, backup, model and attribute tests: the studio_link
fake's place, reads, probes, commits and transfers, plus the `shared.__HarnessTree`,
`shared.__HarnessSession` and `shared.__HarnessCollect` programs, attribute removals in commits,
and test windows.

State beyond the studio_link fake: `studios` (Edit entries), `test_windows` (`{"id", "role"}`
entries listed after them), `launch_plan` (one of `ok`, `hang`, `lost`, `busy` or `nil` per launch;
default `ok`; a hung or lost test ignores EndTest; `lost` misses the last client and writes
`launch_logs`, path to text; `nil` ends at once without windows and appends them), `run_mode` (a server-only run in the Edit window), `window_attributes` (studio id to
instance path to attributes only that window has), `wait_plan` (studio id to the attributes each
`wait` call finds changed), `network` (studio id to its settings and ping, which nears the added
delay with each reading unless `stuck_ping`), `collect_chunk` (most bytes in one chunk), `corrupt`
(a wrong digest), `artifacts` (run ID to the `path` and `text` of a TestSupport artifact), `consoles` (studio id to text), `models` (instance path to base64 `.rbxm`), a
script's optional `enabled`, and `connections` (studio id to the pid whose loopback connection carries its replies;
`sent` counts those bytes per pid for `fake_net.py`)."""
import base64, json, os, re, sys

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


def attributes(state, studio, path):
    """The attributes one window sees on the instance at `path`, or None without the instance."""
    found = [i for i in everything(state) if i["path"] == path]
    own = state.get("window_attributes", {}).get(studio, {}).get(path, {})
    return {**found[0].get("attributes", {}), **own} if found else None


NETWORK = [way + "Network" + field for way in ("Inbound", "Outbound")
           for field in ("MinDelayMs", "JitterMs", "LossPercent")]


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
        if behavior == "busy":
            state["launch"] = "error Failed to start the test because a previous one is still in progress."
            return reply({"status": "launching"})
        if behavior == "nil":
            state["launch"] = "done nil"
            for path, text in state.get("launch_logs", {}).items():
                open(path, "a").write(text)
            return reply({"status": "launching"})
        state["launch"] = "pending"
        state["launch_args"] = req["args"]
        state["hung"] = behavior in ("hang", "lost")
        joined = {"ok": req["clients"], "lost": req["clients"] - 1, "hang": 0}[behavior]
        state["players"] = joined
        if req["clients"] == 0:
            state["run_mode"] = True
            return reply({"status": "launching"})
        windows.append({"id": "server-%d" % n, "role": "Server"})
        windows.extend({"id": "client-%d-%d" % (n, i), "role": "Client"} for i in range(joined))
        for path, text in (state.get("launch_logs", {}) if behavior == "lost" else {}).items():
            open(path, "w").write(text)
        return reply({"status": "launching"})
    if op == "launch_status":
        return reply({"launch": state.get("launch")})
    clients = [w["id"] for w in windows if w["role"] == "Client"]
    player = "Player%d" % (clients.index(studio) + 1) if studio in clients else None
    if op == "ping":
        return reply({"running": datamodel != "Edit", "server": datamodel != "Client",
                      "players": state.get("players", len(clients)), "player": player})
    if op == "network":
        if datamodel != "Client":
            raise ValueError("no LocalPlayer")
        own = state.setdefault("network", {}).setdefault(
            studio, {"now": dict.fromkeys(NETWORK, 0), "original": None, "ping": 20.0})
        before, original, ping = dict(own["now"]), own["original"], own["ping"]
        if req.get("set"):
            own["original"], own["now"] = original or before, req["set"]
        elif req.get("reset") and original:
            own["original"], own["now"] = None, original
        if not state.get("stuck_ping"):
            goal = 20 + own["now"]["InboundNetworkMinDelayMs"] + own["now"]["OutboundNetworkMinDelayMs"]
            own["ping"] += (goal - ping) * 0.8
        return reply({"before": before, "now": own["now"], "changed": original is not None,
                      "player": player, "ping_ms": ping})
    if op == "end":
        state.setdefault("end_reasons", []).append(req["reason"])
        if state.get("hung"):
            return reply({"status": "ending"})
        state["test_windows"] = []
        state["run_mode"] = False
        state["launch"] = "done " + req["reason"]
        return reply({"status": "ending"})
    if op == "wait":
        plan = state.get("wait_plan", {}).get(studio)
        if plan:
            own = state.setdefault("window_attributes", {}).setdefault(studio, {})
            own.setdefault(req["path"], {}).update(plan.pop(0))
        found = attributes(state, studio, req["path"])
        if found is None:
            return reply({"status": "missing"})
        progress = found.get(req["progress"])
        if found.get(req["error"]) not in (None, False, ""):
            return reply({"status": "error", "error": found[req["error"]], "progress": progress})
        if found.get(req["attribute"]) not in (None, False):
            return reply({"status": "done", "value": found[req["attribute"]], "progress": progress})
        return reply({"status": "pending", "progress": progress})
    raise ValueError(op)


def collect(state, req, datamodel, studio):
    """Mirrors src/studio_link/collect.luau: a snapshot of attribute values, read in pages."""
    op = req["op"]
    state.setdefault("collect_calls", []).append("%s:%s:%s" % (op, datamodel, studio))
    slots = state.setdefault("collect_slots", {})
    if op == "start":
        if attributes(state, studio, req["path"]) is None:
            return reply({"status": "missing"})
        paths = [req["path"]] if req.get("names") else sorted(
            i["path"] for i in everything(state) if under(i["path"], req["path"]))
        rows, absent = [], []
        for path in paths:
            own = attributes(state, studio, path)
            for name in req.get("names") or sorted(own):
                value = own.get(name)
                if value is None:
                    absent.append(name)
                    continue
                kind = {bool: "boolean", str: "string"}.get(type(value), "number")
                rows.append({"path": path, "name": name, "type": kind,
                             "text": value if kind == "string" else json.dumps(value)})
        slots[req["id"]] = rows
        return reply({"status": "started", "count": len(rows), "absent": absent})
    if op == "clear":
        slots.pop(req["id"], None)
        return reply({"cleared": True})
    rows, row, offset, left, items = slots[req["id"]], req["row"], req["offset"], req["budget"], []
    while row <= len(rows):
        current = rows[row - 1]
        text = current["text"].encode()
        around = 256 + 2 * (len(current["path"]) + len(current["name"]))
        if items and left <= around:
            break
        size = min(len(text) - offset, max(left - around, 4) // 4 * 3, state.get("collect_chunk", 1 << 30))
        item = {"row": row, "offset": offset, "data": base64.b64encode(text[offset:offset + size]).decode()}
        if offset == 0:
            wrong = "0" if state.get("corrupt") else ""
            item.update(path=current["path"], name=current["name"], type=current["type"], bytes=len(text),
                        digest=digest(current["text"]) + wrong)
        items.append(item)
        left -= around + len(item["data"])
        offset += size
        if offset < len(text):
            break
        row, offset = row + 1, 0
    return reply({"items": items, "next": [row, offset] if row <= len(rows) else None})


def artifact(state, code):
    """A TestSupport artifact, by the instance names and run ID in the lookup: metadata or a page."""
    run = re.search(r'Artifacts:FindFirstChild\((.+)\)\n', code).group(1).strip('"')
    held = state["artifacts"][run]
    for name in held["path"].split("/"):
        assert '"%s"' % name in code, "Missing path segment: " + name
    data = held["text"].encode()
    page = re.search(r'Run:FindFirstChild\("(\d+)"\)', code)
    if page is None:
        return json.dumps({"publication": "p1", "bytes": len(data)})
    start = (int(page.group(1)) - 1) * 32768
    return data[start:start + 32768].hex()


def studios(state):
    listed = list(state.get("studios", [{"id": "fake", "name": "Fake", "mode": "Edit",
                                         "placeId": state["place_id"], "persistedToCloud": True}]))
    if state.get("run_mode"):
        listed = [dict(s, mode="Play") for s in listed]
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
                if window:
                    text = ("Current Studio Mode: Play\nFocused DataModel in the viewport: %s\n"
                            "Available DataModels: %s" % (window[0]["role"], window[0]["role"]))
                elif state.get("run_mode"):
                    text = "Current Studio Mode: Play\nAvailable DataModels: Edit, Server"
                else:
                    text = "Current Studio Mode: Edit\nAvailable DataModels: Edit"
            elif params["name"] == "get_console_output":
                text = state.get("consoles", {}).get(arguments.get("studio_id"), "")
            elif params["name"] == "execute_luau":
                code = arguments["code"]
                m = REQUEST.match(code)
                sized = re.fullmatch(r'return string\.rep\("x", (\d+)\)', code)
                if sized:
                    text = "x" * int(sized.group(1))
                elif m is None and "shared.__HarnessTransfer" in code:
                    state.setdefault("calls", []).append("transfer")
                    text = transfer(state, code)
                elif m is None and 'Target:FindFirstChild("Artifacts")' in code:
                    text = artifact(state, code)
                elif m is None:
                    raise ValueError("fake studio cannot run this code")
                else:
                    req = json.loads(m.group(2))
                    if "shared.__HarnessSession" in code:
                        text = session(state, req, arguments.get("datamodel_type"), arguments.get("studio_id"))
                    elif "shared.__HarnessCollect" in code:
                        text = collect(state, req, arguments.get("datamodel_type"), arguments.get("studio_id"))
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
        pid = state.get("connections", {}).get(arguments.get("studio_id"))
        if pid is not None:
            sent = state.setdefault("sent", {})
            sent[str(pid)] = sent.get(str(pid), 0) + len(text) + 152
        save(state)
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
