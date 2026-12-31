"""The English texts of the web pages and of the engine's commands: what ``ui/ar.json`` has to translate."""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).parent.parent
STRING = r'"((?:[^"\\]|\\.)*)"'
PAIR = re.compile(r'\b(?:t|l|pick)\(\s*' + STRING + r'\s*,\s*' + STRING)
ARRAY = re.compile(r'"(?:draw|tool)-[a-z]+",\s*' + STRING + r'\s*,\s*' + STRING)


# (icon, colour, Italian, English)
NAMED = re.compile(r'\(\s*"[a-z-]+",\s*"[a-z]+",\s*' + STRING + r'\s*,\s*' + STRING)


def pages() -> dict:
    found = {}
    for path in [*ROOT.glob("ui/src/*.rs"), ROOT / "src/web.rs"]:
        text = path.read_text(encoding="utf-8")
        for pattern in (PAIR, ARRAY, NAMED):
            for it, en in pattern.findall(text):
                found[json.loads(f'"{en}"') if "\\'" not in en else en] = it
    return found


def engine(python: str) -> dict:
    done = subprocess.run([python, str(ROOT / "engine/ppg_web_engine.py"), "commands"], capture_output=True, text=True, check=True)
    found = {}
    for command in json.loads(done.stdout):
        found[command["en"]] = command["it"]
        for p in command["params"]:
            if p["en"] != p["name"]:
                found[p["en"]] = p["it"]
    return found


if __name__ == "__main__":
    print(json.dumps({**pages(), **engine(sys.argv[1])}, ensure_ascii=False, indent=0))
