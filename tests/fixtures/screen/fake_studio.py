"""Fake StudioMCP for the `studio screen` tests: the test-session fake's place state and Studio
list, plus the connector's picture, window and input tools.

State beyond that fake: `mode` (`Edit` or `Play`), `guis` and `actions` (the lines the window and
toggle lists print) and `pictures: false` for a reply without an image. Every call other than the
Studio list is appended to `sent` as `{"tool", "arguments"}`."""
import base64, json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
_base = open(os.path.join(HERE, "..", "sec1_c", "fake_studio.py")).read()
exec(_base[:_base.index("\nfor line in sys.stdin:")])


def picture(name, mime):
    with open(os.path.join(HERE, name), "rb") as f:
        return {"type": "image", "data": base64.b64encode(f.read()).decode(), "mimeType": mime}


def answer(state, tool, arguments):
    side = arguments.get("datamodel_type")
    if tool == "list_roblox_studios":
        return [{"type": "text", "text": json.dumps({"studios": studios(state)})}]
    state.setdefault("sent", []).append({"tool": tool, "arguments": arguments})
    if tool == "list_plugin_guis":
        return [{"type": "text", "text": "Use these plugin GUI's.\n" + "\n".join(state["guis"])}]
    if tool == "list_plugin_actions":
        return [{"type": "text", "text": "Toggle actions.\n" + "\n".join(state["actions"])}]
    if side == "Client" and state["mode"] == "Edit":
        raise ValueError("Client datamodel is not available in Edit mode")
    if tool == "screen_capture":
        shown = [picture("view.jpg", "image/jpeg")] if state.get("pictures", True) else []
        return [{"type": "text", "text": "Captured the %s view." % side}] + shown
    if tool == "capture_plugin_gui":
        return [picture("window.png", "image/png")]
    if tool in ("user_mouse_input", "user_keyboard_input"):
        return [{"type": "text", "text": "Success"}]
    raise ValueError("fake studio has no tool " + tool)


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    result = {}
    if msg["method"] == "tools/call":
        state = load()
        try:
            result = {"content": answer(state, msg["params"]["name"], msg["params"]["arguments"]), "isError": False}
        except Exception as exc:
            result = {"content": [{"type": "text", "text": str(exc)}], "isError": True}
        save(state)
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
