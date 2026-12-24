"""Fake StudioMCP for the one-step reload and source verbs: lists the windows given in REPLIES,
answers `execute_luau` with the window's canned reply and appends each call to LOG. A reply
`{"error": text}` is a tool error, as when the Luau raises. `@probe@` in a reply stands for the
name of the probe module in the code."""
import json, re, sys

LOG, REPLIES = sys.argv[1:]
windows = json.loads(REPLIES)
for line in sys.stdin:
    req = json.loads(line)
    if "id" not in req:
        continue
    result = {}
    if req["method"] == "tools/call":
        name, args = req["params"]["name"], req["params"]["arguments"]
        if name == "list_roblox_studios":
            text = json.dumps([{"id": i, "name": i, "mode": w["mode"], "placeId": 7} for i, w in windows.items()])
        else:
            with open(LOG, "a") as f:
                f.write(json.dumps({"tool": name, **args}) + "\n")
            answer = windows[args["studio_id"]]["reply"]
            text = answer["error"] if "error" in answer else "<<HR\n%s\nHR>>" % json.dumps(answer)
            probe = re.search(r"__HotRun_\w+", args["code"])
            text = text.replace("@probe@", probe.group() if probe else "")
            result["isError"] = "error" in answer
        result["content"] = [{"type": "text", "text": text}]
    print(json.dumps({"id": req["id"], "result": result}), flush=True)
