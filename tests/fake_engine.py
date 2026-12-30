"""Stands for engine/ppg_web_engine.py in the server tests: same protocol, nothing computed."""
import json
import sys
import time
from pathlib import Path


def say(message):
    print(json.dumps(message), flush=True)


if sys.argv[1] == "plugin-form":
    say({"description": "", "arguments": [], "commands": [{"name": "list", "help": "", "arguments": []}]})
elif sys.argv[1] == "importable":
    say(["scavo.ppg"])
elif sys.argv[1] == "import-db":
    project, upload = Path(sys.argv[2]), Path(sys.argv[3])
    good = upload.read_bytes().endswith(b"rest")
    if good:
        target = project.parent / "pyarchinit/pyarchinit_DB_folder"
        target.mkdir(parents=True, exist_ok=True)
        (target / "project.sqlite").write_bytes(upload.read_bytes())
    say({"ok": good, "message": "" if good else "not a PyArchInit database"})
    sys.exit(0 if good else 2)
elif sys.argv[1] == "plugins":
    say([{"name": "demo", "help": "a plugin"}])
elif sys.argv[1] in ("plugin", "ask"):
    sys.stdin.readline()
    say({"type": "progress", "fraction": 0, "message": "answer"})
    say({"type": "done", "result": {}})
elif sys.argv[1] == "commands":
    say([{"id": "align", "it": "Allinea", "en": "Align", "params": []},
         {"id": "slow", "it": "Lento", "en": "Slow", "params": []}])
elif sys.argv[1] == "status":
    project = Path(sys.argv[2])
    files = {"dem": "dem.tif"} if (project.parent / "dem.tif").exists() else {}
    photos = project.parent / "photos"
    cameras = [{"key": k, "file": f.name} for k, f in enumerate(sorted(photos.glob("*")))] if photos.exists() else []
    say({"photos": len(cameras), "aligned": 0, "products": list(files), "files": files, "cameras": cameras})
elif sys.argv[1] == "add":
    sys.stdin.readline()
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
    view = Path(sys.argv[sys.argv.index("--site") + 1])
    view.mkdir(parents=True, exist_ok=True)
    (view / "index.html").write_text("<p>view</p>")
    say({"type": "done", "result": {}})
