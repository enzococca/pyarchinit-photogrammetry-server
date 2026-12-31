"""Stands for engine/ppg_web_desk.py in the server tests: one line in, one line out."""
import json
import sys
import time

for line in sys.stdin:
    request = json.loads(line)
    time.sleep(request.get("wait", 0))
    print(json.dumps({"ok": True, "panes": [], "got": request, "busy": request["op"] == "action",
                      "lang": sys.argv[sys.argv.index("--lang") + 1], "plugins": sys.argv[sys.argv.index("--plugins") + 1]}), flush=True)
