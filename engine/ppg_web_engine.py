"""The engine process of the web server: one command on one project, then it ends.

    ppg_web_engine.py commands                      the steps and their parameters (one JSON line)
    ppg_web_engine.py status PROJECT                what the project holds (one JSON line)
    ppg_web_engine.py add PROJECT FOLDER            the photos of FOLDER into the project
    ppg_web_engine.py run PROJECT ID [--site DIR] [--title T]   the step ID, values as a JSON line on stdin

``add`` and ``run`` answer with JSON lines: ``progress`` (``fraction``, ``message``) and at the end ``done``,
``error`` (``message``) or ``cancelled``. A line ``cancel`` on stdin stops the step. Exit: 0 done, 2 error,
3 cancelled. Only the protocol goes to stdout: whatever the libraries print goes to stderr.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import threading
import traceback
from pathlib import Path


def choice(name, it, en, choices, default=None):
    return {"name": name, "it": it, "en": en, "kind": "choice", "choices": choices,
            "default": choices[0] if default is None else default}


def number(name, it, en, low, high, default=None):
    """``default`` None: left to the program."""
    return {"name": name, "it": it, "en": en, "kind": "number", "min": low, "max": high, "default": default}


QUALITIES = ["highest", "high", "medium", "low", "lowest"]


def _align(chunk, v, progress):
    chunk.match_photos(quality=v["quality"], progress=progress.sub(0.0, 0.6))
    chunk.align_cameras(progress=progress.sub(0.6, 0.4))
    if any(c.reference.location for c in chunk.cameras) or chunk.scalebars:
        chunk.update_transform()


def _dense(chunk, v, progress):
    chunk.build_depth_maps(quality=v["quality"], filter_mode=v["filter"], progress=progress.sub(0.0, 0.85))
    chunk.build_point_cloud(progress=progress.sub(0.85, 0.15))


# id, Italian, English, parameters, what it does
COMMANDS = [
    ("align", "Allinea le foto", "Align photos", [choice("quality", "Accuratezza", "Accuracy", QUALITIES, "high")], _align),
    ("dense", "Nuvola densa", "Dense cloud",
     [choice("quality", "Qualità", "Quality", QUALITIES, "medium"),
      choice("filter", "Filtro", "Filtering", ["mild", "moderate", "aggressive", "disabled"], "moderate")], _dense),
    ("mesh", "Modello 3D", "3D model",
     [choice("surface", "Superficie", "Surface", ["arbitrary", "height_field"]),
      choice("faces", "Numero di facce", "Face count", ["low", "medium", "high"], "medium")],
     lambda c, v, p: c.build_model(surface=v["surface"], face_count=v["faces"], progress=p)),
    ("texture", "Texture", "Texture",
     [choice("size", "Pixel della texture", "Texture pixels", ["auto", "2048", "4096", "8192"])],
     lambda c, v, p: c.build_texture(texture_size=0 if v["size"] == "auto" else int(v["size"]), progress=p)),
    ("dem", "DEM", "DEM", [number("resolution", "Risoluzione (m)", "Resolution (m)", 0.0001, 100.0)],
     lambda c, v, p: c.build_dem(resolution=v["resolution"], progress=p)),
    ("ortho", "Ortofoto", "Orthomosaic", [number("resolution", "Risoluzione (m)", "Resolution (m)", 0.0001, 100.0)],
     lambda c, v, p: c.build_orthomosaic(resolution=v["resolution"], progress=p)),
]


def schema():
    return [{"id": i, "it": it, "en": en, "params": params} for i, it, en, params, _ in COMMANDS]


def values(params, given) -> dict:
    """``given`` checked against ``params``, with the defaults; ValueError for anything else."""
    if not isinstance(given, dict) or set(given) - {p["name"] for p in params}:
        raise ValueError("unknown parameter")
    out = {}
    for p in params:
        value = given.get(p["name"], p["default"])
        if p["kind"] == "choice":
            if not isinstance(value, str) or value not in p["choices"]:
                raise ValueError(f"{p['name']}: not one of {p['choices']}")
        elif value is not None:
            if isinstance(value, bool) or not isinstance(value, (int, float)) or not p["min"] <= value <= p["max"]:
                raise ValueError(f"{p['name']}: a number from {p['min']} to {p['max']}")
        out[p["name"]] = value
    return out


def status(path: Path) -> dict:
    empty = {"photos": 0, "aligned": 0, "products": [], "files": {}}
    if not path.exists():
        return empty
    import pyarchinit_photogrammetry as ppg

    chunk = ppg.Document.open(path).chunk
    if chunk is None:
        return empty
    files = {n: p for n in sorted(chunk.products) if (p := chunk.product_path(n)) is not None and p.is_file()}
    return {"photos": len(chunk.cameras), "aligned": len(chunk.aligned_cameras), "products": list(files),
            # relative to the project's folder: what may be downloaded
            "files": {n: p.resolve().relative_to(path.parent.resolve()).as_posix() for n, p in files.items()
                      if p.resolve().is_relative_to(path.parent.resolve())}}


def site(doc, folder: Path, title: str | None = None) -> None:
    """The views of the project, rebuilt beside the ones shown and then put in their place."""
    new, old = folder.with_name(folder.name + ".new"), folder.with_name(folder.name + ".old")
    for leftover in (new, old):
        shutil.rmtree(leftover, ignore_errors=True)
    made = [doc.chunk.product_path(n) for n in ("point_cloud", "model", "dem", "orthomosaic")]
    if not any(p is not None and p.exists() for p in made):
        return
    from pyarchinit_photogrammetry.io.site import DEFAULT_PRODUCTS

    # until there is a model to look at, the cloud itself
    doc.export_site(new, title=title, products=DEFAULT_PRODUCTS if doc.chunk.product_path("model") else (*DEFAULT_PRODUCTS, "cloud"))
    if folder.exists():
        folder.rename(old)
    new.rename(folder)
    shutil.rmtree(old, ignore_errors=True)


def main(argv) -> int:
    out = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)  # C libraries print on file 1 too
    sys.stdout = sys.stderr

    def say(message):
        out.write(json.dumps(message) + "\n")
        out.flush()

    if argv[:1] == ["commands"]:
        say(schema())
        return 0
    action, path = argv[0], Path(argv[1])
    if action == "status":
        say(status(path))
        return 0

    try:
        command = values_of = None
        if action == "run":
            command = next(c for c in COMMANDS if c[0] == argv[2])
            values_of = values(command[3], json.loads(sys.stdin.readline() or "{}"))
    except (ValueError, StopIteration) as error:
        say({"type": "error", "message": str(error) or "unknown command"})
        return 2

    import pyarchinit_photogrammetry as ppg
    from pyarchinit_photogrammetry.core.progress import Cancelled, Progress

    last = [-1.0, ""]

    def report(fraction, message):
        if fraction - last[0] >= 0.005 or (message and message != last[1]):
            last[:] = fraction, message
            say({"type": "progress", "fraction": round(fraction, 4), "message": message})

    progress = Progress(report)
    if action == "run":
        def listen():
            for line in sys.stdin:
                if line.strip() == "cancel":
                    progress.cancel()

        threading.Thread(target=listen, daemon=True).start()
    try:
        progress(0.0, "")
        doc = ppg.Document.open(path) if path.exists() else ppg.Document()
        chunk = doc.chunk or doc.add_chunk("Chunk 1")
        if action == "add":
            if not path.exists():
                doc.save(path)
            chunk.add_photos([argv[2]], progress=progress)
            doc.save(path)
            say({"type": "done", "result": {"photos": len(chunk.cameras)}})
            return 0
        command[4](chunk, values_of, progress)
        progress.check()
        doc.save(path)
        if "--site" in argv:
            title = argv[argv.index("--title") + 1] if "--title" in argv else None
            site(doc, Path(argv[argv.index("--site") + 1]), title)
        say({"type": "done", "result": status(path)})
        return 0
    except Cancelled:
        say({"type": "cancelled"})
        return 3
    except Exception as error:  # whatever went wrong is told to the person who asked for the step
        traceback.print_exc()
        say({"type": "error", "message": str(error) or type(error).__name__})
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
