"""Fake StudioMCP for the guard tests: the studio_link fake's place, reads, commits, probes,
package probes and transfers, the broker's `shared.__HarnessLsp` diff program, place identity,
`return game.PlaceId`, replace_all remnant counts (a script's optional `editor` text is
its draft), an empty part census, console output and play toggles, all over one
state file outside the project."""
import json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
_link = open(os.path.join(HERE, "..", "studio_link", "fake_studio.py")).read()
exec(_link[:_link.index("\nfor line in sys.stdin:")])
_lsp = open(os.path.join(HERE, "..", "lsp", "fake_studio.py")).read()
exec(_lsp[_lsp.index("\ndef sync("):_lsp.index("\nfor line in sys.stdin:")])

def remnants(state, req):
    found = matches(state, req["path"])
    if len(found) != 1:
        return reply({"missing": "ambiguous" if found else "missing"})
    stored = found[0]["source"]
    editor = found[0].get("editor", stored)
    return reply({"counts": [{"stored": stored.count(n), "editor": editor.count(n)}
                             for n in req["needles"]]})


PROGRAMS = [("__HarnessRemnants", "remnants", remnants), ("shared.__HarnessLsp", "sync", sync), ("shared.__HarnessRead", "read", read),
            ("shared.__HarnessProbe", "probe", probe), ("shared.__HarnessPackages", "packages", packages)]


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
