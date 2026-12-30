"""Stands for engine/ppg_web_engine.py in the server tests: same protocol, nothing computed."""
import json
import sys
import time
from pathlib import Path


def say(message):
    print(json.dumps(message), flush=True)


if sys.argv[1] == "commands":
    say([{"id": "align", "it": "Allinea", "en": "Align", "params": []},
         {"id": "slow", "it": "Lento", "en": "Slow", "params": []}])
elif sys.argv[1] == "status":
    project = Path(sys.argv[2])
    files = {"dem": "dem.tif"} if (project.parent / "dem.tif").exists() else {}
    say({"photos": 0, "aligned": 0, "products": list(files), "files": files})
elif sys.argv[1] == "add":
    say({"type": "done", "result": {"photos": len(list(Path(sys.argv[3]).iterdir()))}})
else:
    command = sys.argv[3]
    sys.stdin.readline()
    say({"type": "progress", "fraction": 0.5, "message": "half way"})
    if command == "slow":
        if sys.stdin.readline().strip() == "cancel":
            say({"type": "cancelled"})
            sys.exit(3)
        time.sleep(30)
    (Path(sys.argv[2]).parent / "dem.tif").write_text("heights")
    say({"type": "done", "result": {}})
