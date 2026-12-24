"""Fake `nettop -m tcp -t loopback -L 1 -n -x -J bytes_out`: `fake_net.py <state>` prints one
connection per process in the fake Studio state's `connections` (studio id to pid), with the bytes
`fake_studio.py` counted as sent for that pid, plus one connection of a process that is no Studio."""
import json, sys

state = json.load(open(sys.argv[1]))
sent = state.get("sent", {})
rows = [("RobloxStudio", pid, sent.get(str(pid), 0)) for pid in sorted(set(state.get("connections", {}).values()))]
print(",bytes_out,")
for name, pid, count in rows + [("StudioMCP", 9999, sum(sent.values()))]:
    print("%s.%d,%d,\ntcp4 127.0.0.1:%d<->127.0.0.1:13469,%d," % (name, pid, 1000 + count, 50000 + pid, 1000 + count))
