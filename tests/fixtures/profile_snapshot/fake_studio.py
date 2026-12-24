"""Fake StudioMCP for the profile snapshot test: it answers the capture transport's start, status,
read and release requests from a JSON file of exports. Their Luau does not run."""
import base64, json, re, sys

REQUEST = re.compile(r"JSONDecode\(\[(=+)\[(.*?)\]\1\]\)", re.S)
with open(sys.argv[1]) as f:
    EXPORTS = {kind: base64.b64encode(text.encode()).decode() for kind, text in json.load(f).items()}


def answer(req):
    if req["action"] == "start":
        return "started"
    if req["action"] == "status":
        sizes = {kind: len(text) for kind, text in EXPORTS.items()}
        return json.dumps({"status": "complete", "sizes": sizes})
    if req["action"] == "read":
        return EXPORTS[req["kind"]][req["first"] - 1:req["last"]]
    return "released"


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    result = {}
    if msg["method"] == "tools/call":
        code = msg["params"]["arguments"]["code"]
        text = answer(json.loads(REQUEST.search(code).group(2)))
        result = {"content": [{"type": "text", "text": text}], "isError": False}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
