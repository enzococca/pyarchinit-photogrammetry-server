"""Drawing, several chunks, processing tools, undo and the forms of the plugins' commands."""
from __future__ import annotations

import argparse
import shutil
from pathlib import Path


# ---------------------------------------------------------------------------- drawing
def _height(chunk, x: float, y: float, needed: bool = True) -> float | None:
    """The height of the DEM there; outside it an error, or None when it is not ``needed``."""
    import rasterio

    for name in ("dem",):
        path = chunk.product_path(name)
        if path is not None and path.is_file():
            with rasterio.open(path) as src:
                value = next(src.sample([(x, y)], masked=True))[0]
                if value is not None and str(value) != "--":
                    return float(value)
    if needed:
        raise ValueError("there is no height there: draw on the surveyed surface, with the DEM built")
    return None


def drawings(chunk) -> list[dict]:
    """The free drawings of the chunk, as the plan shows them."""
    out = []
    for f in (chunk.meta.get("drawings") or {}).get("free", []):
        xyz = f.get("xyz") or []
        points = [xyz] if f.get("kind") == "point" and xyz and not isinstance(xyz[0], (list, tuple)) else xyz
        out.append({"id": f.get("id"), "kind": f.get("kind"), "name": f.get("name") or "", "layer": f.get("layer") or "",
                    "points": [[round(float(p[0]), 4), round(float(p[1]), 4)] for p in points]})
    from pyarchinit_photogrammetry.archaeo import breaklines

    for r in breaklines.records(chunk):
        out.append({"id": r.get("id"), "kind": r["kind"], "name": breaklines.label(r) or breaklines.KIND_LABELS[r["kind"]],
                    "layer": breaklines.LAYER, "points": [[round(c[0], 4), round(c[1], 4)] for c in r["coords"]]})
    return out


def line_add(chunk, v, progress) -> None:
    """A break line, a soft line or the outline of the TIN, kept as the desktop keeps them."""
    from pyarchinit_photogrammetry.archaeo import breaklines

    if v["kind"] == "boundary" and len(v["points"]) < 3:
        raise ValueError("an outline takes at least three points")
    if chunk.product_path("dem") is None:
        raise ValueError("a DEM is needed: the line takes its heights")
    xyz = [(x, y, _height(chunk, x, y, needed=False)) for x, y in v["points"]]
    attributes = {"etichetta": v["title"]} if v["title"] else {}
    chunk.meta.setdefault("drawings", {}).setdefault("lines", []).append(breaklines.new_record(v["kind"], xyz, attributes))


def _line(chunk, ident: str) -> dict:
    found = next((r for r in (chunk.meta.get("drawings") or {}).get("lines", []) if r.get("id") == ident), None)
    if found is None:
        raise ValueError("no such drawing")
    return found


def free_add(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.core import free_drawings

    kind, points = v["kind"], v["points"]
    if kind == "point":
        points = points[:1]
    xyz = [[x, y, _height(chunk, x, y)] for x, y in points]
    free_drawings.add(chunk, kind, xyz, name=v["title"] or "")


def spot(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.core import free_drawings

    x, y = v["points"][0]
    z = _height(chunk, x, y)
    free_drawings.add(chunk, "point", [[x, y, z]], layer="Quote", name=f"q {z:.3f}")


def free_reshape(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.core import free_drawings

    old = next((f for f in (chunk.meta.get("drawings") or {}).get("free", []) if f.get("id") == v["id"]), None)
    if old is None:
        line = _line(chunk, v["id"])
        had = line["coords"]
        # as above; a vertex off the DEM has no height, as on the desktop
        line["coords"] = [next(([x, y, q[2]] for q in had if abs(q[0] - x) < 1e-3 and abs(q[1] - y) < 1e-3), None)
                          or [x, y, _height(chunk, x, y, needed=False)] for x, y in v["points"]]
        return
    had = old.get("xyz") or []
    # a vertex not moved keeps its height: drawn on a wall or imported, it need not be the ground's
    xyz = [next(([x, y, float(q[2])] for q in had if abs(q[0] - x) < 1e-3 and abs(q[1] - y) < 1e-3), None)
           or [x, y, _height(chunk, x, y)] for x, y in v["points"]]
    free_drawings.update(chunk, v["id"], xyz=xyz)


def free_remove(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.core import free_drawings

    if not free_drawings.remove(chunk, [v["id"]]):
        chunk.meta["drawings"]["lines"].remove(_line(chunk, v["id"]))


# ---------------------------------------------------------------------------- SAM
def sam(chunk, root: Path, v: dict, progress) -> None:
    """The outline of what was clicked on the orthomosaic, written aside for the page to show and to save as a
    unit; the project is not touched. ``labels``: a 1 (part of it) or a 0 (not part of it) per click."""
    import json

    import numpy as np
    from pyarchinit_photogrammetry.ai import sam_env
    from pyarchinit_photogrammetry.ai.sam import segment_orthomosaic

    from ppg_web_archaeo import frame

    if not sam_env.available():
        raise ValueError("SAM 2.1 is not installed on the server")
    if chunk.orthomosaic_path is None or chunk.meta.get("web_frame", frame(chunk)) != frame(chunk):
        raise ValueError("SAM looks at the orthomosaic: build it (again) first")
    (x0, y0), (x1, y1) = v["bounds"][:2]
    progress(0.1, "SAM 2.1")
    segmenter = sam_env.make_segmenter("small")
    try:
        unit = segment_orthomosaic(chunk, segmenter, points=np.asarray(v["points"], float),
                                   labels=[int(c) for c in v["labels"]],
                                   bounds=(min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1)))
    finally:
        segmenter.close()
    shape = unit.geometry
    if shape.is_empty:
        raise ValueError("SAM found nothing there: click elsewhere or zoom")
    largest = max(getattr(shape, "geoms", [shape]), key=lambda g: g.area)
    ring = [[round(float(c[0]), 4), round(float(c[1]), 4)] for c in largest.exterior.coords][:-1]
    step = 1 + len(ring) // 2000
    (root / "sam.json").write_text(json.dumps({"chunk": chunk.key, "frame": frame(chunk), "prompts": v["points"],
                                               "labels": v["labels"], "ring": ring[::step]}))


def current_sam(chunk, root: Path) -> dict | None:
    import json

    from ppg_web_archaeo import frame

    about = root / "sam.json"
    if not about.is_file():
        return None
    found = json.loads(about.read_text())
    return found if found.get("chunk") == chunk.key and found.get("frame") == frame(chunk) else None


# ---------------------------------------------------------------------------- chunks and photos
def chunk_align(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.engine.chunks import align_chunks

    doc = chunk.document
    reference = next((c for c in doc.chunks if c.key == v["reference"]), None)
    others = [c for c in doc.chunks if c is not reference and c.aligned_cameras]
    if reference is None or not others:
        raise ValueError("choose the reference chunk, with another aligned one")
    align_chunks(doc, reference, others, method=v["method"], progress=progress)


def chunk_merge(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.engine.chunks import merge_chunks

    doc = chunk.document
    chosen = [c for c in doc.chunks if c.aligned_cameras]
    if len(chosen) < 2:
        raise ValueError("at least two aligned chunks are needed")
    doc.chunk = merge_chunks(doc, chosen, label=v["label"], progress=progress)


def photo_enable(chunk, v, progress) -> None:
    camera = next((c for c in chunk.cameras if c.key == v["camera"]), None)
    if camera is None:
        raise ValueError("no such photo")
    camera.enabled = v["on"]


# ---------------------------------------------------------------------------- processing
def region(chunk, v, progress) -> None:
    chunk.reset_region("tie_points")


def masks(chunk, v, progress) -> None:
    from pyarchinit_photogrammetry.engine.masks import masks_from_model

    masks_from_model(chunk)


def crop(chunk, v, progress) -> None:
    """Keep what is inside the polygon drawn on the plan."""
    from shapely.geometry import Polygon

    shape = Polygon(v["points"])
    if len(v["points"]) < 3 or not shape.is_valid or shape.area <= 0:
        raise ValueError("a polygon of at least three points that does not cross itself")
    if v["what"] == "model":
        chunk.crop_model(shape)
    else:
        chunk.crop_point_cloud(region=shape)


def colours(chunk, v, progress) -> None:
    chunk.calibrate_colours(progress=progress)


def relief(chunk, v, progress) -> None:
    chunk.build_relief(v["method"], progress=progress)


def fill_voids(chunk, v, progress) -> None:
    chunk.fill_dem_voids(max_width=v["width"], progress=progress)


def precision(chunk, v, progress) -> None:
    found = chunk.estimate_precision(progress=progress)
    progress(1.0, f"precision: {found}"[:1500])


# ---------------------------------------------------------------------------- undo
def keep_for_undo(path: Path) -> None:
    """The project as it is before an edit, aside until the edit is saved (:func:`commit_undo`). The edits
    change the project file only."""
    if path.is_file():
        shutil.copy(path, path.with_name("undo.next"))


def commit_undo(path: Path) -> None:
    aside = path.with_name("undo.next")
    if aside.is_file():
        aside.replace(path.with_name("undo.ppg"))


def forget_undo(path: Path) -> None:
    path.with_name("undo.ppg").unlink(missing_ok=True)


def undo(path: Path) -> None:
    kept = path.with_name("undo.ppg")
    if not kept.is_file():
        raise ValueError("there is no edit to take back")
    kept.replace(path)


# ---------------------------------------------------------------------------- plugin forms
class _Caught(Exception):
    def __init__(self, parser):
        self.parser = parser


def _describe(parser: argparse.ArgumentParser) -> dict:
    out = {"description": parser.description or "", "arguments": [], "commands": []}
    for action in parser._actions:
        if isinstance(action, argparse._HelpAction):
            continue
        if isinstance(action, argparse._SubParsersAction):
            helps = {a.dest: a.help or "" for a in action._choices_actions}
            out["commands"] = [{"name": name, "help": helps.get(name, ""), **_describe(sub)}
                               for name, sub in action.choices.items()]
            continue
        flag = isinstance(action, (argparse._StoreTrueAction, argparse._StoreFalseAction, argparse._StoreConstAction))
        default = action.default
        if isinstance(action, getattr(argparse, "BooleanOptionalAction", ())):
            # --x or --no-x: chosen as they are written, or neither
            out["arguments"].append({"name": action.dest, "option": None, "help": action.help or "", "required": False,
                                     "flag": False, "many": False, "choices": list(action.option_strings), "default": None})
            continue
        out["arguments"].append({
            "name": action.dest,
            "option": action.option_strings[-1] if action.option_strings else None,
            "help": (action.help or "").replace("%(default)s", str(default)),
            "required": bool(action.required) if action.option_strings else action.nargs not in ("?", "*"),
            "flag": flag,
            "many": action.nargs in ("*", "+"),
            "choices": [str(c) for c in action.choices] if action.choices else [],
            "default": None if default in (None, argparse.SUPPRESS) or flag else str(default),
        })
    return out


def plugin_form(name: str) -> dict:
    """The arguments of a plugin's command, taken from its own parser: the command is called and stopped as
    soon as it asks the parser to read the line."""
    from pyarchinit_photogrammetry.plugins import Manager

    manager = Manager()
    manager.load()
    command = manager.commands.get(name)
    if command is None:
        raise ValueError("no such plugin command")

    def stop(parser, *args, **kwargs):
        raise _Caught(parser)

    old = argparse.ArgumentParser.parse_args, argparse.ArgumentParser.parse_known_args
    argparse.ArgumentParser.parse_args = argparse.ArgumentParser.parse_known_args = stop
    try:
        command.function()
    except _Caught as caught:
        return _describe(caught.parser)
    except SystemExit:
        pass
    finally:
        argparse.ArgumentParser.parse_args, argparse.ArgumentParser.parse_known_args = old
    return {"description": command.help, "arguments": [], "commands": []}  # no parser of its own: a line of text


# ---------------------------------------------------------------------------- the program's own commands
# The commands offered, by name: a new command of the program is not published until it is added here. Left out:
# what runs code or steps written in a file, serves or waits for work, installs, reaches other machines or the
# account's PyArchInit database, creates or replaces the project, or reads another project's paths.
ALLOWED = frozenset("""
add-panoramas add-photos add-video align align-chunks calc calibrate-colours chunk-distances classify classify-apply
classify-lines classify-train classify-units clean-cloud clean-model clean-tie-points colour-scan confidence contours
coregister crop cut-model dem dem-fill-voids dense detect-markers develop-raw drawings3d duplicate-chunk elevation
export export-metashape export-webodm field-check gnss.atx gnss.baseline gnss.convert gnss.crs gnss.events gnss.geoid
gnss.log gnss.mrk gnss.positions gnss.ppk gnss.ppp gnss.stations gnss.status ifc ifc-project import-model import-scans
info lens-model light-model markers.scalebar markers.sheet markers.turntable mask.colour merge-chunks merge-models
mesh mosaic.build mosaic.list mosaic.remove multispectral munsell normal-map optimize orient ortho paradata patch
photos.disable photos.enable plan-slices pottery precision process qfield quality reference refine-markers
region-markers relief report satellite scalebar section stakes.accept stakes.find stones tables thermal ties.add
ties.auto ties.check ties.confirm ties.from-markers ties.height ties.heights ties.import ties.known ties.list
ties.plan-height ties.remeasure ties.remove ties.solve timeline tin.build tin.contours tin.dem tin.export tin.volume
video water.basin water.correct water.factor water.level water.show water.table
""".split())


def program_commands() -> dict:
    """``{"ppg.group.name": click command}`` of everything ``ppg`` can do."""
    import typer

    from pyarchinit_photogrammetry.cli import app

    found = {}

    def walk(command, path):
        for name, sub in sorted(getattr(command, "commands", {}).items()):
            if getattr(sub, "hidden", False):
                continue
            if getattr(sub, "commands", None):
                walk(sub, [*path, name])
            elif ".".join([*path, name]) in ALLOWED:
                found[".".join(["ppg", *path, name])] = sub

    walk(typer.main.get_command(app), [])
    return found


def _choices(p) -> list[str]:
    """The values a parameter takes, when it names them: typer's parameters keep their type in different places."""
    kind = getattr(p, "type", None) or getattr(p, "param_type", None) or getattr(p, "annotation", None)
    values = getattr(kind, "choices", None) or getattr(kind, "__members__", None) or []
    return [str(getattr(c, "value", c)) for c in values]


def program_form(name: str) -> dict:
    command = program_commands().get(name)
    if command is None:
        raise ValueError("no such command")
    arguments = []
    for p in command.params:
        if getattr(p, "hidden", False) or p.name in ("help", "install_completion", "show_completion"):
            continue
        option = p.param_type_name == "option"
        flag = bool(getattr(p, "is_flag", False))
        choices = _choices(p)
        default = p.default
        both = flag and getattr(p, "secondary_opts", None)
        arguments.append({
            "name": p.name, "option": None if both or not option else p.opts[-1], "help": getattr(p, "help", None) or "",
            "required": bool(p.required), "flag": flag and not both, "many": p.nargs != 1,
            # given once per value: --x a --x b
            "repeat": bool(option and getattr(p, "multiple", False)),
            "choices": [p.opts[-1], p.secondary_opts[-1]] if both else choices,
            "default": None if default is None or flag or callable(default) else str(getattr(default, "value", default)),
        })
    return {"description": (command.help or "").strip(), "arguments": arguments, "commands": []}
