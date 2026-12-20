"""Fake window control: `fake_window.py <titles file> titles <pid>` prints the titles listed for
that pid (lines `<pid>\t<title>`); `resize <pid> <index> <title> <w> <h>` appends the request to
`<titles file>.log` and prints `<w>x<h>`."""
import sys

titles, action, pid = sys.argv[1], sys.argv[2], sys.argv[3]
rows = [l.rstrip("\n").split("\t", 1) for l in open(titles) if "\t" in l]
if action == "titles":
    for owner, title in rows:
        if owner == pid:
            print(title)
else:
    index, title, w, h = sys.argv[4:8]
    with open(titles + ".log", "a") as log:
        log.write("resize %s %s %s %sx%s\n" % (pid, index, title, w, h))
    print("%sx%s" % (w, h))
