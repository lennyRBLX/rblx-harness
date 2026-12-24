"""Fake StudioMCP for the guard tests: the studio_link fake's place, reads, commits, probes,
package probes and transfers, the broker's `shared.__HarnessLsp` diff program, the
`shared.__HarnessTree` program and attribute removals, place identity,
`return game.PlaceId`, script read sizes, replace_all remnant counts (a script's optional `editor` text is
its draft; a commit refuses one that differs), dotted script names behind a Studio dot path,
draft diffs, an empty part census, console output, play toggles and the invariants probe (a
script or instance's optional `enabled` is its Enabled and `properties` its other properties;
`settings` in the state maps a Studio settings object to its properties), all over one state file
outside the project."""
import json, os, sys
from urllib.parse import unquote

HERE = os.path.dirname(os.path.abspath(__file__))
_link = open(os.path.join(HERE, "..", "studio_link", "fake_studio.py")).read()
exec(_link[:_link.index("\nfor line in sys.stdin:")])
_lsp = open(os.path.join(HERE, "..", "lsp", "fake_studio.py")).read()
exec(_lsp[_lsp.index("\ndef sync("):_lsp.index("\nfor line in sys.stdin:")])
_tree = open(os.path.join(HERE, "..", "sec1_c", "fake_studio.py")).read()
exec("import base64\n" + _tree[_tree.index("\nlink_commit = commit"):_tree.index("\nfor line in sys.stdin:")])

def remnants(state, req):
    found = matches(state, req["path"])
    if len(found) != 1:
        return reply({"missing": "ambiguous" if found else "missing"})
    stored = found[0]["source"]
    editor = found[0].get("editor", stored)
    return reply({"counts": [{"stored": stored.count(n), "editor": editor.count(n)}
                             for n in req["needles"]]})


def invariants(state, req):
    rows = []
    for item in req["checks"]:
        if item["kind"] == "absent_name" and "path" not in item:
            found = [{"path": ""}]
        elif item.get("path", "").startswith("settings/"):
            values = state.get("settings", {}).get(item["path"].split("/")[1])
            found = [] if values is None else [{"properties": values}]
        else:
            found = nodes(state, item["path"])
        if len(found) != 1:
            rows.append({"found": "ambiguous" if found else "missing"})
            continue
        row = {"found": "present"}
        if item["kind"] == "enabled" and isinstance(found[0].get("enabled"), bool):
            row["value"] = found[0]["enabled"]
        elif item["kind"] == "property":
            values = found[0].get("properties", {})
            if item["property"] in values:
                row["value"] = values[item["property"]]
            else:
                row["error"] = item["property"] + " is not a valid member"
        elif item["kind"] == "absent_name":
            root = found[0]["path"]
            at = [x["path"] for x in state["scripts"] + state.get("instances", [])
                  if x["path"].startswith(root and root + "/")
                  and unquote(x["path"].split("/")[-1]) == item["name"]]
            row.update(value=len(at), at=at[:5])
        elif item["kind"] == "count":
            below = [x for x in state["scripts"] + state.get("instances", [])
                     if x["path"].startswith(item["path"] + "/")]
            row["value"] = len([x for x in below if item.get("class") in (None, x["class"])])
        rows.append(row)
    return reply({"rows": rows})


def size(state, req):
    found = matches(state, req["path"])
    if len(found) != 1:
        out = {"missing": "ambiguous" if found else "missing"}
        names = lambda s: [unquote(n) for n in s["path"].split("/")]
        dotted = [s["path"] for s in state["scripts"]
                  if ".".join(names(s)) == req.get("dots") and any("." in n for n in names(s))]
        if not found and len(dotted) == 1:
            out["dotted"] = dotted[0]
        return reply(out)
    rows = found[0].get("editor", found[0]["source"]).split("\n")
    if rows[-1] == "":
        rows.pop()
    first, chars = req.get("first", 1), 0
    fits = first - 1
    for number in range(first, min(req.get("last", len(rows)), len(rows)) + 1):
        chars += len(f"{number}→{rows[number - 1]}\n")
        if chars <= req["limit"]:
            fits = number
    return reply({"lines": len(rows), "chars": chars, "fits": fits})


draftless_commit = commit


def commit(state, req):
    """`commit`, refusing a script whose editor draft differs from its stored source."""
    if req["op"] != "commit":
        return draftless_commit(state, req)
    scripts = [s for e in req["entries"] if not e.get("create") for s in matches(state, e["path"])]
    drafts = [s["path"] for s in scripts if s.get("editor", s["source"]) != s["source"]]
    if drafts:
        return reply({"status": "refused", "reason": "studio-write-refused: nothing was written", "entries": [
            {"path": p, "status": "editor-draft-differs", "digest": None} for p in drafts]})
    out = draftless_commit(state, req)
    for s in scripts:
        if "editor" in s:
            s["editor"] = s["source"]
    return out


def drafts(state, req):
    """The draft diff over optional `editor` texts, with the program's reply contract."""
    rows, missing, scripts = [], [], state["scripts"]
    if req["paths"]:
        for path in req["paths"]:
            if not any(s["path"] == path or s["path"].startswith(path + "/") for s in scripts):
                missing.append({"path": path, "cause": "missing"})
        scripts = [s for s in scripts
                   if any(s["path"] == p or s["path"].startswith(p + "/") for p in req["paths"])]
    for script in sorted(scripts, key=lambda s: s["path"]):
        stored, draft = script["source"], script.get("editor", script["source"])
        old, new = (t.replace("\r\n", "\n").split("\n") for t in (stored, draft))
        if old == new:
            continue
        head = 0
        while head < min(len(old), len(new)) and old[head] == new[head]:
            head += 1
        tail = 0
        while tail < min(len(old), len(new)) - head and old[-1 - tail] == new[-1 - tail]:
            tail += 1
        row = {"path": script["path"], "stored": digest(stored), "draft": digest(draft), "utf8": True,
               "line": head + 1, "removed": len(old) - head - tail, "added": len(new) - head - tail}
        texts = {"stored_text": "\n".join(old[head:len(old) - tail]),
                 "draft_text": "\n".join(new[head:len(new) - tail])}
        if enc(texts) <= req["budget"]:
            row.update(texts)
        rows.append(row)
    return reply({"place_id": state["place_id"], "checked": len(scripts), "differing": len(rows),
                  "missing": missing, "drafts": rows})


PROGRAMS = [("__HarnessReadSize", "size", size), ("__HarnessDrafts", "drafts", drafts), ("__HarnessInvariants", "invariants", invariants), ("__HarnessRemnants", "remnants", remnants), ("shared.__HarnessLsp", "sync", sync), ("shared.__HarnessRead", "read", read),
            ("shared.__HarnessProbe", "probe", probe), ("shared.__HarnessPackages", "packages", packages),
            ("shared.__HarnessTree", "tree", tree)]


def execute(state, code):
    if "place_id = game.PlaceId" in code:
        return json.dumps({"place_id": state["place_id"], "universe_id": 1, "name": "Fixture"})
    if code.strip() == "return game.PlaceId":
        return str(state["place_id"])
    if "d.CastShadow" in code:
        return "<<CENSUS 0\nCENSUS>>"
    if "shared.__HarnessTransfer" in code:
        state.setdefault("calls", []).append("transfer")
        return transfer(state, code)
    m = REQUEST.match(code)
    if m is None:
        raise ValueError("fake studio cannot run this code")
    req = json.loads(m.group(2))
    program, handler = next(((n, h) for marker, n, h in PROGRAMS if marker in code), ("commit", commit))
    state.setdefault("calls", []).append(program + ":" + req.get("op", "paths"))
    return handler(state, req)


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    result = {}
    if msg["method"] == "tools/call":
        params = msg["params"]
        state = load()
        text, error = "", False
        name = params["name"]
        if name == "list_roblox_studios":
            text = json.dumps({"studios": state.get("studios", [
                {"id": "fake", "name": "Fixture", "mode": "Edit", "placeId": state["place_id"],
                 "active": True, "persistedToCloud": True}])})
        elif name == "execute_luau":
            try:
                text = execute(state, params["arguments"]["code"])
            except Exception as exc:  # Studio reports Luau errors as tool errors
                text, error = str(exc), True
            cap = state.get("cap", 100000)
            if len(text) > cap:
                text = text[:cap] + "... (truncated)"
        elif name == "get_console_output":
            text = state.get("console", "")
        elif name == "start_stop_play":
            text = "ok"
        save(state)
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
