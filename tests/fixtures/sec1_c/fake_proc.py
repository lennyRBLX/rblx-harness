"""Fake `ps` and `kill` for the Studio process tests: `fake_proc.py <listing>` prints the
listing file; `fake_proc.py <listing> [<state>] <TERM|KILL> <pid>` drops that pid's
line, appends `<signal> <pid>` to `<listing>.log`, and, with a fake Studio state file, closes its
test windows when the pid was a test process."""
import json, sys

args = sys.argv[1:]
listing = args.pop(0)
state = args.pop(0) if len(args) == 3 else None
if not args:
    sys.stdout.write(open(listing).read())
    sys.exit(0)
signal, pid = args
lines = open(listing).read().splitlines(True)
kept = [l for l in lines if l.split()[:1] != [pid]]
dropped = [l for l in lines if l.split()[:1] == [pid]]
open(listing, "w").write("".join(kept))
with open(listing + ".log", "a") as log:
    log.write("%s %s\n" % (signal, pid))
if state and any("-task Start" in l for l in dropped):
    data = json.load(open(state))
    data["test_windows"] = []
    data["launch"] = None
    json.dump(data, open(state, "w"))
