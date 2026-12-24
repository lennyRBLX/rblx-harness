"""Fake StudioMCP for studio_link tests: a place held in a JSON state file stands in for Studio,
including `shared`, so it survives reconnects. It answers the link's read and commit programs
by decoding their `RequestJson` and mirrors their contracts, not their Luau. A `studios` list
and a `console` string in the state answer `list_roblox_studios` and `get_console_output`.
`packages remove` calls drop the tagged roots they name; tests/fixtures/transfer_place.luau runs
their Luau.
A `PackageLink` is an instance at `<root>/PackageLink` with `package_id` and `version`.
`save_place` appends its arguments to `saves` and answers `save_status` (default `Saved`)."""
import json, re, sys, time

STATE = sys.argv[1]
REQUEST = re.compile(r"^local RequestJson = \[(=*)\[(.*?)\]\1\]\n", re.S)


def load():
    with open(STATE) as f:
        return json.load(f)


def save(state):
    with open(STATE, "w") as f:
        json.dump(state, f)


def digest(text):
    data = text.encode().replace(b"\r\n", b"\n")
    h = 0x811C9DC5
    for b in data:
        h = ((h ^ b) * 16777619) & 0xFFFFFFFF
    return "fnv1a32:%08x:%d" % (h, len(data))


def enc(value):
    return len(json.dumps(value, ensure_ascii=False).encode())


def reply(value):
    return "<<HR\n" + json.dumps(value, ensure_ascii=False) + "\nHR>>"


def matches(state, path):
    return [s for s in state["scripts"] if s["path"] == path]


SERVICES = {"StarterPlayer/StarterPlayerScripts"}


def nodes(state, path):
    """Explicit instances at `path`: scripts, Folders and other instances, plus services."""
    found = matches(state, path) + [i for i in state.setdefault("instances", []) if i["path"] == path]
    if not found and ("/" not in path or path in SERVICES):
        found = [{"path": path, "class": "Service", "attributes": {}, "implicit": True}]
    return found


def parent_exists(state, path, planned):
    """Planned, a service or an explicit instance; without `strict_parents` any parent counts,
    as tests seed scripts without their folders."""
    if path in planned or "/" not in path or path in SERVICES:
        return True
    if any(x["path"] == path for x in state["scripts"] + state.setdefault("instances", [])):
        return True
    return not state.get("strict_parents")


def probe(state, req):
    out = []
    for p in req["paths"]:
        m = nodes(state, p)
        if len(m) == 1:
            attrs = {k: v for k, v in m[0].get("attributes", {}).items()
                     if k in ("HarnessManaged", "HarnessPlace", "HarnessPackage")}
            out.append({"path": p, "status": "present", "class": m[0]["class"], "attributes": attrs})
        else:
            out.append({"path": p, "status": "missing" if not m else "ambiguous", "class": None, "attributes": {}})
    return reply({"place_id": state["place_id"], "entries": out})


def packages(state, req):
    """The package probe: each root's PackageLink, script count, content digest and place code."""
    names = set(req.get("place_names") or [])
    rows = []
    for root in req["roots"]:
        m = nodes(state, root)
        if len(m) != 1:
            rows.append({"path": root, "status": "missing" if not m else "ambiguous"})
            continue
        below = [x for x in state["scripts"] + state["instances"] if x["path"].startswith(root + "/")]
        link = next((x for x in below if x["class"] == "PackageLink" and x["path"].rsplit("/", 1)[0] == root), None)
        lines = sorted("%s\t%s" % (s["path"], digest(s["source"]))
                       for s in state["scripts"] if s["path"] == root or s["path"].startswith(root + "/"))
        children = set((req.get("place_children") or {}).get(root) or [])
        place = [x["path"] for x in below
                 if "HarnessPlace" in x.get("attributes", {}) or x["path"].rsplit("/", 1)[1] in names
                 or (x["path"].rsplit("/", 1)[0] == root and x["path"].rsplit("/", 1)[1] in children)]
        rows.append({"path": root, "status": "present", "class": m[0]["class"],
                     "link": {"id": link["package_id"], "version": link["version"]} if link else None,
                     "scripts": len(lines), "digest": digest("".join(l + "\n" for l in lines)),
                     "place_code": sorted(place)[:20], "place_code_count": len(place)})
    return reply({"place_id": state["place_id"], "roots": rows})


def read(state, req):
    slots = state.setdefault("read_slots", {})
    op = req["op"]
    if op == "start":
        roots = req["roots"]
        rows = sorted(
            (s for s in state["scripts"]
             if not roots or any(s["path"] == r or s["path"].startswith(r + "/") for r in roots)),
            key=lambda s: (s["path"], digest(s["source"])))
        shown = lambda s: s.get("editor", s["source"]) if req.get("editor") else s["source"]
        slots[req["id"]] = {"index": [[s["path"], s["class"], s.get("rc"), digest(shown(s)), not s.get("not_utf8"),
                                       digest(s["source"]) if shown(s) != s["source"] else None] for s in rows],
                            "texts": {digest(shown(s)): shown(s) for s in rows}, "wanted": []}
        return reply({"place_id": state["place_id"], "count": len(rows), "bytes": 0})
    if op == "clear":
        slots.pop(req["id"], None)
        return reply({"cleared": True})
    if op == "digests":
        key = "editor" if req.get("editor") else "source"
        return reply({"paths": [[p, [digest(s.get(key, s["source"])) for s in matches(state, p)]] for p in req["paths"]]})
    slot = slots[req["id"]]
    budget = req.get("budget", 0)
    if op == "index":
        rows, used, pos = [], 64, req["offset"]
        while pos < len(slot["index"]):
            size = enc(slot["index"][pos]) + 1
            if used + size > budget:
                break
            rows.append(slot["index"][pos]); used += size; pos += 1
        return reply({"rows": rows, "next": pos if pos < len(slot["index"]) else None})
    if op == "want":
        slot["wanted"] = req["digests"]
        return reply({"wanted": len(slot["wanted"])})
    if op == "texts":
        state.setdefault("text_pages", 0)
        state["text_pages"] += 1
        if "hang-once" in state.get("flags", []) and not state.get("hung"):
            state["hung"] = True
            save(state)
            time.sleep(60)
        items, used = [], 64
        i, o = req["cursor"]
        wanted = slot["wanted"]
        while i <= len(wanted):
            key = wanted[i - 1]
            text = slot["texts"][key].encode()
            room = budget - used - len(key) - 24
            if room < 64:
                break
            size = min(len(text) - o, room)
            while True:
                while size > 0 and o + size < len(text) and text[o + size] & 0xC0 == 0x80:
                    size -= 1
                chunk = text[o:o + size].decode()
                if enc(chunk) <= room:
                    break
                size = max(0, size * room // enc(chunk) - 8)
            if size == 0 and o < len(text):
                break
            items.append([key, o, chunk]); used += len(key) + 24 + enc(chunk); o += size
            if o >= len(text):
                i, o = i + 1, 0
        return reply({"items": items, "next": [i, o] if i <= len(wanted) else None})
    raise ValueError(op)


def commit(state, req):
    staged = state.setdefault("write_slots", {})
    op = req["op"]
    if op == "stage":
        parts = staged.setdefault(req["id"], {}).setdefault(req["key"], {})
        parts[str(req["index"])] = req["chunk"]
        state.setdefault("stage_calls", 0)
        state["stage_calls"] += 1
        return reply({"staged": len(parts)})
    if op == "clear":
        staged.pop(req["id"], None)
        return reply({"cleared": True})
    if op == "readback":
        out = []
        for p in req["paths"]:
            m = matches(state, p)
            folders = [i for i in state.setdefault("instances", []) if i["path"] == p and i["class"] == "Folder"]
            if not m and len(folders) == 1:
                out.append({"path": p, "status": "folder", "digest": None})
                continue
            out.append({"path": p, "status": "present" if len(m) == 1 else ("missing" if not m else "ambiguous"),
                        "digest": digest(m[0]["source"]) if len(m) == 1 else None})
        return reply({"status": "readback", "reason": None, "entries": out})
    parts = staged.pop(req["id"], {})
    plans, outcomes, refused, planned = [], [], False, set()
    for e in req["entries"]:
        text = e.get("text")
        if "staged" in e:
            chunks = parts.get(e["staged"], {})
            text = "".join(chunks[k] for k in sorted(chunks, key=int))
        status, current, m = "ready", None, matches(state, e["path"])
        if text is None or digest(text) != e["digest"]:
            status = "stage-incomplete"
        elif e.get("create"):
            c = e["create"]
            if not parent_exists(state, c["parent"], planned):
                status = "parent-missing"
            elif c["class"] == "Folder" and text != "":
                status = "bad-class"
            elif m or [i for i in state.setdefault("instances", []) if i["path"] == e["path"]]:
                status = "exists"
            planned.add(e["path"])
        elif len(m) != 1:
            status = "missing" if not m else "ambiguous"
        else:
            current = digest(m[0]["source"])
            if current != e["expected"]:
                status = "digest-mismatch"
        refused = refused or status != "ready"
        plans.append((e, text, m[0] if len(m) == 1 else None))
        outcomes.append({"path": e["path"], "status": status, "digest": current})
    sets = []
    for a in req.get("attributes", []):
        found = nodes(state, a["path"])
        status = "ready" if (len(found) == 1 or a["path"] in planned) else "attribute-target-missing"
        refused = refused or status != "ready"
        sets.append(a)
        outcomes.append({"path": a["path"], "status": status, "digest": None})
    if refused:
        return reply({"status": "refused", "reason": "studio-write-refused: nothing was written", "entries": outcomes})
    state.setdefault("commits", 0)
    state["commits"] += 1
    fail_at = state.get("fail_write")
    applied = []
    n = 0
    failed = False
    for e, text, script in plans:
        if n == fail_at:
            failed = True
            break
        n += 1
        if e.get("create") and e["create"]["class"] == "Folder":
            node = {"path": e["path"], "class": "Folder", "attributes": {}}
            state["instances"].append(node)
            applied.append(("node", e["path"], node, None))
        elif e.get("create"):
            script = {"path": e["path"], "class": e["create"]["class"], "source": text}
            state["scripts"].append(script)
            applied.append(("script", e["path"], script, None))
        else:
            applied.append(("script", e["path"], script, script["source"]))
            script["source"] = text
    if not failed:
        for a in sets:
            if n == fail_at:
                failed = True
                break
            n += 1
            target = nodes(state, a["path"])[0]
            if target.get("implicit"):
                target = {"path": a["path"], "class": "Service", "attributes": {}}
                state["instances"].append(target)
            attrs = target.setdefault("attributes", {})
            applied.append(("attr", a["path"], (target, a["name"]), attrs.get(a["name"])))
            attrs[a["name"]] = a["value"]
    if not failed:
        return reply({"status": "committed", "reason": None, "entries": [
            {"path": e["path"], "status": "created" if e.get("create") else "written",
             "digest": None if e.get("create", {}).get("class") == "Folder" else digest(t)}
            for e, t, _ in plans] + [{"path": a["path"], "status": "attribute-set", "digest": None} for a in sets]})
    restored = {}
    for kind, path, obj, original in reversed(applied):
        key = (kind, path, obj[1] if kind == "attr" else None)
        if state.get("fail_restore"):
            restored[key] = False
            continue
        if kind == "node":
            state["instances"].remove(obj)
        elif kind == "attr":
            target, name = obj
            if original is None:
                target["attributes"].pop(name, None)
            else:
                target["attributes"][name] = original
        elif original is None:
            state["scripts"].remove(obj)
        else:
            obj["source"] = original
        restored[key] = True
    out = []
    for e, _, script in plans:
        kind = "node" if e.get("create", {}).get("class") == "Folder" else "script"
        key = (kind, e["path"], None)
        status = "untouched" if key not in restored else ("restored" if restored[key] else "restore-failed")
        out.append({"path": e["path"], "status": status, "digest": digest(script["source"]) if script else None})
    for a in sets:
        key = ("attr", a["path"], a["name"])
        status = "untouched" if key not in restored else ("restored" if restored[key] else "restore-failed")
        out.append({"path": a["path"], "status": status, "digest": None})
    return reply({"status": "rolled_back" if all(restored.values()) else "rollback_failed",
                  "reason": "studio-write-readback: forced failure", "entries": out})


SPEC = re.compile(r"JSONDecode\(\[(=*)\[(.*?)\]\1\]\)", re.S)


def transfer(state, code):
    slots = state.setdefault("transfer_slots", {})
    if "harness-transfer:cleared" in code:
        m = re.search(r'Slots\["(\w+)"\] = nil', code)
        if m:
            slots.pop(m.group(1), None)
        return "harness-transfer:cleared"
    ack = re.search(r'return "harness-transfer:(\d+)/(\d+)"', code)
    if ack:
        index, count = int(ack.group(1)), int(ack.group(2))
        sid = re.search(r'Slots\["(\w+)"\]', code).group(1)
        if index == 1:
            slots[sid] = {"count": count, "parts": 0}
        slots[sid]["parts"] += 1
        return "harness-transfer:%d/%d" % (index, count)
    spec = json.loads(SPEC.search(code).group(2))
    slot = slots.pop(spec["id"], None)
    if not slot or slot["parts"] != spec["chunks"]:
        return json.dumps({"status": "error", "reason": "incomplete", "detail": None})
    parent = "/".join(spec["parent"])
    path = parent + "/" + spec["name"]
    if nodes(state, path):
        return json.dumps({"status": "error", "reason": "target-exists", "detail": "pass --replace to swap it"})
    if not parent_exists(state, parent, set()):
        state["instances"].append({"path": parent, "class": "Folder", "attributes": {}})
    state["instances"].append({"path": path, "class": "Package", "attributes": {
        "HarnessPackage": spec["name"], "HarnessRevision": spec["revision"]}})
    state.setdefault("pushes", []).append(path)
    return json.dumps({"status": "pushed", "path": path.replace("/", "."), "scripts": len(spec["digests"]),
                       "folders": 0, "replaced": False, "created": []})


def remove(state, code):
    spec = json.loads(SPEC.search(code).group(2))
    tagged = [i for i in state.setdefault("instances", []) if i.get("attributes", {}).get("HarnessPackage")]
    chosen, missing = list(tagged) if spec["all"] else [], []
    for target in spec["targets"]:
        parent = "/".join(target["parent"])
        found = [i for i in tagged if i["attributes"]["HarnessPackage"] == target["name"]
                 and (not target["exact"] or i["path"].rsplit("/", 1)[0] == parent)]
        paths = [i["path"].replace("/", ".") for i in found]
        if len(found) > 1:
            return json.dumps({"status": "error", "reason": "ambiguous", "detail": paths})
        if found:
            chosen += found
        elif nodes(state, parent + "/" + target["name"]):
            return json.dumps({"status": "error", "reason": "untagged",
                               "detail": (parent + "/" + target["name"]).replace("/", ".")})
        else:
            missing.append(target["name"])
    state["instances"] = [i for i in state["instances"] if i not in chosen]
    return json.dumps({"status": "removed", "missing": missing, "removed": [
        {"name": i["attributes"]["HarnessPackage"], "path": i["path"].replace("/", "."), "scripts": 1}
        for i in chosen]})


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
            text = json.dumps({"studios": state.get("studios", [
                {"id": "fake", "name": "Fake", "mode": "Edit", "placeId": state["place_id"],
                 "persistedToCloud": True}])})
        elif params["name"] == "execute_luau":
            code = params["arguments"]["code"]
            m = REQUEST.match(code)
            state.setdefault("max_code", 0)
            state["max_code"] = max(state["max_code"], len(code))
            try:
                if m is None and "shared.__HarnessTransfer" in code:
                    state.setdefault("calls", []).append("transfer")
                    text = transfer(state, code)
                elif m is None and "HarnessPackageRemove" in code:
                    state.setdefault("calls", []).append("remove")
                    text = remove(state, code)
                elif m is None:
                    raise ValueError("fake studio cannot run this code")
                else:
                    req = json.loads(m.group(2))
                    program = ("read" if "shared.__HarnessRead" in code
                               else "probe" if "shared.__HarnessProbe" in code
                               else "packages" if "shared.__HarnessPackages" in code else "commit")
                    state.setdefault("calls", []).append(program + ":" + req.get("op", "paths"))
                    text = {"read": read, "probe": probe, "packages": packages, "commit": commit}[program](state, req)
            except Exception as exc:  # Studio reports Luau errors as tool errors
                text, error = str(exc), True
            cap = state.get("cap", 100000)
            if len(text) > cap:
                text = text[:cap] + "... (truncated)"
        elif params["name"] == "save_place":
            saves = state.setdefault("saves", [])
            saves.append(params["arguments"])
            status = state.get("save_status", "Saved")
            text = json.dumps({"status": status, "version": len(saves) if status == "Saved" else None,
                               "notesSaved": status == "Saved", "message": "fake " + status})
        elif params["name"] == "list_roblox_studios" and "studios" in state:
            text = json.dumps(state["studios"])
        elif params["name"] == "get_console_output" and "console" in state:
            text = state["console"]
        save(state)
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
