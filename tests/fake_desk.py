"""Stands for engine/ppg_web_desk.py in the server tests: one line in, one line out."""
import json
import sys

for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": True, "panes": [], "got": request, "busy": request["op"] == "action",
                      "plugins": sys.argv[sys.argv.index("--plugins") + 1]}), flush=True)
