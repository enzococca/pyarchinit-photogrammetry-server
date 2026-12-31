"""The engine process of the web server: one command on one project, then it ends.

    ppg_web_engine.py plugins                       the plugins' commands (one JSON line)
    ppg_web_engine.py plugin PROJECT                one of them, {"name", "args"} on stdin, run beside the project
    ppg_web_engine.py ask PROJECT KIND              a question to the assistant (read only), on stdin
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
import re
import shutil
import sys
import tempfile
import threading
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import ppg_web_archaeo as archaeo  # noqa: E402
import ppg_web_more as more  # noqa: E402


def choice(name, it, en, choices, default=None):
    return {"name": name, "it": it, "en": en, "kind": "choice", "choices": choices,
            "default": choices[0] if default is None else default}


def number(name, it, en, low, high, default=None):
    """``default`` None: left to the program."""
    return {"name": name, "it": it, "en": en, "kind": "number", "min": low, "max": high, "default": default}


def whole(name, default=None):
    return {"name": name, "it": name, "en": name, "kind": "number", "min": 0, "max": 2**31, "default": default}


def text(name, length, lines=False, default=None):
    return {"name": name, "it": name, "en": name, "kind": "text", "max": length, "lines": lines, "default": default}


def flag(name):
    return {"name": name, "it": name, "en": name, "kind": "flag", "default": False}


COORDINATE = (-1e8, 1e8)


def pixel(name):
    return number(name, name, name, -1e6, 1e6)


def _camera(chunk, key):
    found = next((c for c in chunk.cameras if c.key == key), None)
    if found is None:
        raise ValueError("no such photo")
    return found


def _marker(chunk, key):
    found = next((m for m in chunk.markers if m.key == key), None)
    if found is None:
        raise ValueError("no such marker")
    return found


def _retriangulate(chunk):
    if chunk.aligned_cameras:
        chunk.triangulate_markers()


def _marker_add(chunk, v, progress):
    camera = _camera(chunk, v["camera"])
    marker = chunk.add_marker(v["label"])
    chunk.add_marker_projection(marker, camera, v["x"], v["y"])
    _retriangulate(chunk)


def _marker_place(chunk, v, progress):
    chunk.add_marker_projection(_marker(chunk, v["marker"]), _camera(chunk, v["camera"]), v["x"], v["y"])
    _retriangulate(chunk)


def _marker_unplace(chunk, v, progress):
    _marker(chunk, v["marker"]).projections.pop(v["camera"], None)
    _retriangulate(chunk)


def _marker_reference(chunk, v, progress):
    marker = _marker(chunk, v["marker"])
    given = [v["x"], v["y"], v["z"]]
    marker.reference.location = None if None in given else given
    marker.checkpoint = v["check"]


def _scalebar(chunk, v, progress):
    chunk.add_scalebar(_marker(chunk, v["a"]), _marker(chunk, v["b"]), v["distance"])


def _import_reference(chunk, v, progress):
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "reference.csv"
        path.write_text(v["text"], encoding="utf-8")
        chunk.import_reference(path)


def _georef(chunk, v, progress):
    report = chunk.update_transform()
    progress(1.0, f"{report.get('method')}: control RMSE {report.get('control_rmse')}")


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
    ("detect", "Rileva i target", "Detect targets",
     [choice("type", "Tipo", "Type", ["aruco_4x4_50", "aruco_5x5_100", "apriltag_36h11", "circular12", "circular16", "circular20"])],
     lambda c, v, p: c.detect_markers(v["type"], progress=p)),
    ("align", "Allinea le foto", "Align photos", [choice("quality", "Accuratezza", "Accuracy", QUALITIES, "high")], _align),
    ("optimize", "Ottimizza le camere", "Optimize cameras", [], lambda c, v, p: c.optimize_cameras(progress=p)),
    ("georef", "Georeferenzia e scala", "Georeference and scale", [], _georef),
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
     lambda c, v, p: (current_dem(c), c.build_orthomosaic(resolution=v["resolution"], progress=p))),
]

# edits made by hand in the views: the same checks, no button of their own
EDITS = [
    ("marker_add", [text("label", 60), whole("camera"), pixel("x"), pixel("y")], _marker_add),
    ("marker_place", [whole("marker"), whole("camera"), pixel("x"), pixel("y")], _marker_place),
    ("marker_unplace", [whole("marker"), whole("camera")], _marker_unplace),
    ("marker_reference", [whole("marker"), number("x", "x", "x", *COORDINATE), number("y", "y", "y", *COORDINATE),
                          number("z", "z", "z", *COORDINATE), flag("check")], _marker_reference),
    ("marker_remove", [whole("marker")], lambda c, v, p: c.remove_markers([_marker(c, v["marker"])])),
    ("scalebar", [whole("a"), whole("b"), number("distance", "distance", "distance", 1e-4, 1e6)], _scalebar),
    ("import_reference", [text("text", 1_000_000, lines=True)], _import_reference),
]
REQUIRED = {"label", "camera", "x", "y", "marker", "a", "b", "distance", "text", "chunk", "points", "site", "area",
            "us", "other", "name", "steps", "source", "gid", "id", "reference", "on", "labels", "bounds"}


def points(name):
    return {"name": name, "it": name, "en": name, "kind": "points", "default": None}


def _chunk_add(chunk, v, progress):
    chunk.document.chunk = chunk.document.add_chunk(v["label"])


def _chunk_key(chunk, key):
    found = next((c for c in chunk.document.chunks if c.key == key), None)
    if found is None:
        raise ValueError("no such chunk")
    return found


def _chunk_select(chunk, v, progress):
    chunk.document.chunk = _chunk_key(chunk, v["chunk"])


def _chunk_remove(chunk, v, progress):
    """Out of the project now, its files after the project is saved (:func:`tidy`)."""
    doc, gone = chunk.document, _chunk_key(chunk, v["chunk"])
    if len(doc.chunks) == 1:
        raise ValueError("a project keeps at least one chunk")
    doc.chunks.remove(gone)
    doc.chunk = doc.chunks[0]
    doc.meta["web_removed"] = [gone.key, [Path(c.path).name for c in gone.cameras]]


def tidy(doc, root: Path) -> None:
    """What a removed chunk leaves: its folder, its thumbnails; its photos are set aside, not deleted."""
    key, names = doc.meta.pop("web_removed")
    doc.save(doc.path)
    shutil.rmtree(doc.files_dir / f"chunk_{key}", ignore_errors=True)
    for thumb in (root / "thumbs").glob(f"{key}_*.jpg"):
        thumb.unlink()
    used = {Path(c.path).name for other in doc.chunks for c in other.cameras}
    for name in set(names) - used:
        photo = root / "photos" / name
        if photo.is_file():
            aside = root / "photos" / "removed"
            aside.mkdir(exist_ok=True)
            target, k = aside / name, 1
            while target.exists() or target.is_symlink():
                k += 1
                target = aside / f"{Path(name).stem} ({k}){Path(name).suffix}"
            photo.replace(target)


US = [text("area", 20), text("us", 20), choice("tipo", "Tipo", "Type", ["US", "USM"])]
# edits of what is on screen name the chunk they were made on
ON_CHUNK = {"marker_add", "marker_place", "marker_unplace", "marker_reference", "marker_remove", "scalebar",
            "section", "pa_draw", "line_add", "sam", "free_add", "spot", "free_remove", "free_reshape", "pa_reshape", "crop", "photo_enable"}
RELATIONS = ["Copre", "Coperto da", "Taglia", "Tagliato da", "Riempie", "Riempito da", "Si appoggia a",
             "Gli si appoggia", "Uguale a", "Si lega a"]

# the steps that need the project's folder: they are given it
ARCHAEO = [
    ("chunk_add", [text("label", 60)], _chunk_add, False),
    ("chunk_select", [whole("chunk")], _chunk_select, False),
    ("chunk_remove", [whole("chunk")], _chunk_remove, False),
    ("section", [points("points")], archaeo.section, True),
    ("report", [{**choice("format", "Formato", "Format", ["pdf", "html"]), "default": "pdf"},
                {**text("title", 200), "it": "Titolo", "en": "Title"}, {**text("description", 4000, lines=True), "it": "Descrizione", "en": "Description"},
                {**choice("chunks", "Chunk", "Chunks", ["active", "all"]), "default": "active"},
                choice("language", "Lingua", "Language", ["it", "en"]),
                {**flag("plates"), "it": "Con le tavole (PDF)", "en": "With the plates (PDF)"}],
     lambda c, root, v, p: archaeo.report(c, root, v, p), "progress"),
    ("pa_create", [text("site", 80)], archaeo.create, True),
    ("pa_us", [*US, *[text(n, 4000, lines=True, default=None) for n in (
        "d_stratigrafica", "d_interpretativa", "descrizione", "interpretazione", "periodo_iniziale", "fase_iniziale")]],
     archaeo.us, True),
    ("pa_relation", [*US, choice("relation", "Rapporto", "Relation", RELATIONS), text("other", 20)], archaeo.relation, True),
    ("pa_draw", [*US, points("points")], archaeo.draw, True),
    ("pa_publish", [choice("what", "Cosa", "What", ["orthomosaic", "dem", "model"]), text("name", 80)], archaeo.publish, True),
]


ident = lambda name: text(name, 80)  # noqa: E731
# edits of drawings, photos and chunks: id, parameters, function
MORE = [
    ("free_add", [choice("kind", "Tipo", "Kind", ["line", "polygon", "point"]), text("title", 80, lines=True, default=""), points("points")], more.free_add),
    ("spot", [points("points")], more.spot),
    ("line_add", [choice("kind", "Tipo", "Kind", ["breakline", "soft", "boundary"]), text("title", 80, lines=True, default=""), points("points")], more.line_add),
    # not an edit: it writes what it found aside (handled before the project is saved)
    ("sam", [points("points"), text("labels", 2000), points("bounds")], more.sam),
    ("free_remove", [ident("id")], more.free_remove),
    ("free_reshape", [ident("id"), points("points")], more.free_reshape),
    ("chunk_align", [whole("reference"), choice("method", "Metodo", "Method", ["markers", "points", "cameras"])], more.chunk_align),
    ("chunk_merge", [text("label", 60)], more.chunk_merge),
    ("photo_enable", [whole("camera"), flag("on")], more.photo_enable),
    ("crop", [points("points"), choice("what", "Cosa", "What", ["point_cloud", "model"])], more.crop),
]
# the edits that change the project file only: the last one can be taken back
UNDOABLE = {"marker_add", "marker_place", "marker_unplace", "marker_reference", "marker_remove", "scalebar",
            "import_reference", "line_add", "free_add", "spot", "free_remove", "free_reshape", "photo_enable"}

# the tools of the menu Strumenti: id, Italian, English, parameters, function, how it is called
TOOLS = [
    ("classify", "Classifica la nuvola (terreno, vegetazione)", "Classify the cloud", [], archaeo.classify, "progress"),
    ("clean", "Pulisci la nuvola densa", "Clean the dense cloud",
     [number("neighbours", "Vicini", "Neighbours", 4, 200, 20), number("ratio", "Soglia (deviazioni)", "Threshold", 0.5, 10.0, 3.0)],
     archaeo.clean, "progress"),
    ("contours", "Curve di livello", "Contour lines",
     [number("interval", "Equidistanza (m)", "Interval (m)", 0.001, 1000.0, 0.1), choice("format", "Formato", "Format", ["dxf", "gpkg", "geojson"])],
     archaeo.contours, True),
    ("tin", "TIN dal DEM", "TIN from the DEM", [choice("format", "Formato", "Format", ["dxf", "ply", "obj", "gpkg", "landxml"]),
      {**flag("lines"), "it": "Con le linee di rottura disegnate", "en": "With the drawn break lines", "default": True}],
     archaeo.tin, "progress"),
    ("volume", "Volumi", "Volumes", [number("plane", "Quota del piano (m, vuoto: punto più basso)", "Plane height (m)", -1e5, 1e5)],
     archaeo.volume, True),
    ("region", "Regione attorno ai punti di legame", "Region around the tie points", [], more.region, "progress-chunk"),
    ("masks", "Maschere dal modello", "Masks from the model", [], more.masks, "progress-chunk"),
    ("colours", "Calibra i colori delle foto", "Calibrate the photo colours", [], more.colours, "progress-chunk"),
    ("relief", "Visualizzazione del rilievo", "Relief visualisation",
     [choice("method", "Metodo", "Method", ["svf", "openness_pos", "openness_neg", "slrm", "msrm", "multi_hillshade"])], more.relief, "progress-chunk"),
    ("fill_voids", "Interpola i vuoti del DEM", "Fill the voids of the DEM", [number("width", "Larghezza massima (m)", "Widest (m)", 0.01, 1000.0, 1.0)],
     more.fill_voids, "progress-chunk"),
    ("precision", "Stima la precisione", "Estimate the precision", [], more.precision, "progress-chunk"),
    ("export", "Esporta", "Export", [choice("what", "Cosa", "What", [*archaeo.EXPORTS, "qgis"])], archaeo.export_product, True),
]


STEPS = [c[0] for c in COMMANDS]


def current_dem(chunk) -> None:
    """The orthomosaic is made on the DEM: one of a frame the chunk has left would put it elsewhere."""
    if chunk.meta.get("dem_frame", archaeo.frame(chunk)) != archaeo.frame(chunk):
        raise ValueError("the chunk moved since its DEM was built: build the DEM again")


def built(chunk, what: str) -> None:
    if what == "dem":
        chunk.meta["dem_frame"] = archaeo.frame(chunk)
    chunk.meta["web_frame"] = archaeo.frame(chunk)


def steps(name):
    return {"name": name, "it": "Passi", "en": "Steps", "kind": "steps", "choices": STEPS, "default": None}


def _batch(doc, v, progress, save):
    """The chosen steps, in the order of the work, on the active chunk or on all: saved after each."""
    chosen = [c for c in COMMANDS if c[0] in v["steps"]]
    chunks = list(doc.chunks) if v["all_chunks"] else [doc.chunk]
    total, done = len(chosen) * len(chunks), 0
    active = doc.chunk
    for chunk in chunks:
        doc.chunk = chunk
        for command in chosen:
            part = progress.sub(done / total, 1 / total)
            part(0.0, f"batch {chunk.label}: {command[2]}")
            command[4](chunk, values(command[3], {}), part)
            progress.check()
            if command[0] in ("dem", "ortho"):
                built(chunk, command[0])
            doc.chunk = active  # saved as the person left it, also if a later step stops the batch
            save()
            doc.chunk = chunk
            done += 1
    doc.chunk = active


def schema():
    return ([{"id": i, "it": it, "en": en, "params": params, "hidden": False} for i, it, en, params, _ in COMMANDS]
            + [{"id": "batch", "it": "Elaborazione batch", "en": "Batch processing", "params": [steps("steps"), flag("all_chunks")],
                "hidden": True, "batch": True}]
            + [{"id": i, "it": it, "en": en, "params": params, "hidden": True, "tool": True} for i, it, en, params, *_ in TOOLS]
            + [{"id": i, "it": i, "en": i, "params": params, "hidden": True} for i, params, *_ in EDITS + ARCHAEO + MORE]
            + [{"id": "pa_erase", "it": "pa_erase", "en": "pa_erase", "params": [whole("gid")], "hidden": True},
               {"id": "pa_reshape", "it": "pa_reshape", "en": "pa_reshape", "params": [whole("gid"), points("points")], "hidden": True},
               {"id": "undo", "it": "Annulla", "en": "Undo", "params": [], "hidden": True}])


def every():
    """id -> (parameters, function, whether its required ones must be given)."""
    return {**{c[0]: (c[3], c[4], False, False) for c in COMMANDS}, **{e[0]: (e[1], e[2], True, False) for e in EDITS},
            **{a[0]: (a[1], a[2], True, a[3]) for a in ARCHAEO},
            **{t[0]: (t[3], t[4], False, t[5]) for t in TOOLS},
            "batch": ([steps("steps"), flag("all_chunks")], None, True, False),
            **{m[0]: (m[1], m[2], True, False) for m in MORE},
            "pa_erase": ([whole("gid")], archaeo.erase, True, True),
            "pa_reshape": ([whole("gid"), points("points")], archaeo.reshape, True, True),
            "undo": ([], None, True, False),
            "import_project": ([text("source", 500)], None, True, False)}


def values(params, given, required=False) -> dict:
    """``given`` checked against ``params``, with the defaults; ValueError for anything else."""
    if not isinstance(given, dict) or set(given) - {p["name"] for p in params}:
        raise ValueError("unknown parameter")
    out = {}
    for p in params:
        value = given.get(p["name"], p["default"])
        if required and value is None and p["name"] in REQUIRED and not (p["name"] in ("x", "y") and len(params) == 5):
            raise ValueError(f"{p['name']}: missing")
        if p["kind"] == "steps":
            if not (isinstance(value, list) and value and all(s in p["choices"] for s in value)):
                raise ValueError(f"{p['name']}: a list of steps among {p['choices']}")
        elif p["kind"] == "points":
            if not (isinstance(value, list) and 2 <= len(value) <= 2000 and all(
                    isinstance(q, list) and len(q) == 2 and all(
                        isinstance(n, (int, float)) and not isinstance(n, bool) and abs(n) <= 1e8 for n in q)
                    for q in value)):
                raise ValueError(f"{p['name']}: from 2 to 2000 points")
        elif p["kind"] == "text":
            if value is None and p["name"] not in REQUIRED:
                out[p["name"]] = None
                continue
            if value == "" and p["lines"] and p["name"] not in REQUIRED:
                out[p["name"]] = ""  # emptied
                continue
            if not isinstance(value, str) or not value.strip() or len(value) > p["max"] or (
                    not p["lines"] and not value.isprintable()):
                raise ValueError(f"{p['name']}: a text of at most {p['max']} characters")
        elif p["kind"] == "flag":
            value = bool(value) if value is None else value
            if not isinstance(value, bool):
                raise ValueError(f"{p['name']}: true or false")
        elif p["kind"] == "choice":
            if not isinstance(value, str) or value not in p["choices"]:
                raise ValueError(f"{p['name']}: not one of {p['choices']}")
        elif value is not None:
            if isinstance(value, bool) or not isinstance(value, (int, float)) or not p["min"] <= value <= p["max"]:
                raise ValueError(f"{p['name']}: a number from {p['min']} to {p['max']}")
        out[p["name"]] = value
    return out


def status(path: Path, doc=None) -> dict:
    empty = {"photos": 0, "aligned": 0, "products": [], "files": {}, "cameras": [], "markers": [], "scalebars": [],
             "chunks": [], "documents": [], "plan": None, "pyarchinit": None, "drawings": [], "undo": False, "sam": None, "contours": None}
    if not path.exists():
        return empty
    import pyarchinit_photogrammetry as ppg

    doc = doc or ppg.Document.open(path)
    chunk = doc.chunk
    if chunk is None:
        return empty
    root = path.parent.resolve()
    files = {n: p.resolve() for n in sorted(chunk.products) if (p := chunk.product_path(n)) is not None and p.is_file()}
    aligned = {c.key for c in chunk.aligned_cameras}
    errors = {}
    if chunk.markers:
        for row in chunk.reference_errors():
            value = row["error"]
            errors[row["label"]] = None if value is None else round(float(value), 4)
    label = {m.key: m.label for m in chunk.markers}
    return {"photos": len(chunk.cameras), "aligned": len(aligned), "products": list(files),
            "chunks": [{"key": c.key, "label": c.label, "active": c.key == chunk.key} for c in doc.chunks],
            "documents": archaeo.documents(path.parent), "drawings": more.drawings(chunk),
            "undo": path.with_name("undo.ppg").is_file(), "pyarchinit": archaeo.summary(chunk, path.parent),
            "plan": archaeo.current_plan(chunk, path.parent), "sam": more.current_sam(chunk, path.parent),
            "contours": archaeo.current_contours(chunk, path.parent),
            # relative to the project's folder: what may be downloaded
            "files": {n: p.relative_to(root).as_posix() for n, p in files.items() if p.is_relative_to(root)},
            "cameras": [{"key": c.key, "label": c.label, "file": Path(c.path).name, "thumb": f"{chunk.key}_{c.key}.jpg", "enabled": c.enabled, "aligned": c.key in aligned}
                        for c in chunk.cameras],
            "markers": [{"key": m.key, "label": m.label, "check": m.checkpoint, "reference": m.reference.location,
                         "error": errors.get(m.label),
                         "projections": {str(k): [p.x, p.y] for k, p in m.projections.items() if p.measured}}
                        for m in chunk.markers],
            "scalebars": [{"a": label.get(s.marker_a), "b": label.get(s.marker_b), "distance": s.distance}
                          for s in chunk.scalebars]}


def add(chunk, folder: Path, progress) -> None:
    """The photos of ``folder`` not in the chunk yet. One that cannot be read is removed, so that it does not
    stop the others now and every time after, and named in the log."""
    from PIL import Image

    known = {Path(c.path).name for other in chunk.document.chunks for c in other.cameras}
    fine = []
    files = sorted(f for f in folder.iterdir() if f.is_file() and not f.name.startswith(".") and f.name not in known)
    for k, photo in enumerate(files):
        progress(0.3 * k / len(files), "")
        if photo.suffix.lower() in (".jpg", ".jpeg", ".png", ".tif", ".tiff"):
            try:
                with Image.open(photo) as image:
                    image.verify()
            except Exception:
                photo.unlink()
                progress(0.3 * k / len(files), f"left out, not a readable picture: {photo.name}")
                continue
        fine.append(photo)
    if fine:
        chunk.add_photos(fine, progress=progress.sub(0.3, 0.7))


def thumbnails(chunk, folder: Path) -> None:
    base = folder.parent  # the project's: photo paths are relative to it
    """A small picture per photo (``<key>.jpg``), for the strip; made once."""
    from PIL import Image

    folder.mkdir(exist_ok=True)
    for camera in chunk.cameras:
        target = folder / f"{chunk.key}_{camera.key}.jpg"
        if target.exists():
            continue
        try:
            with Image.open(camera.image_path(base)) as image:
                image.draft("RGB", (640, 640))
                image.thumbnail((320, 320))
                image.convert("RGB").save(target, quality=80)
        except OSError as error:
            print(f"no thumbnail of {camera.label}: {error}", file=sys.stderr)


def site(doc, folder: Path, title: str | None = None) -> None:
    """The views of the project, rebuilt beside the ones shown and then put in their place."""
    new, old = folder.with_name(f".{folder.name}.new"), folder.with_name(f".{folder.name}.old")
    for leftover in (new, old):
        shutil.rmtree(leftover, ignore_errors=True)
    made = [doc.chunk.product_path(n) for n in ("point_cloud", "model", "dem", "orthomosaic")]
    if not any(p is not None and p.exists() for p in made):
        shutil.rmtree(folder, ignore_errors=True)  # not another chunk's views
        return
    from pyarchinit_photogrammetry.io.site import DEFAULT_PRODUCTS

    # until there is a model to look at, the cloud itself
    doc.export_site(new, title=title, chunks=[doc.chunk], products=DEFAULT_PRODUCTS if doc.chunk.product_path("model") else (*DEFAULT_PRODUCTS, "cloud"))
    page = new / "index.html"
    # shown inside the application, which has its own tabs and title
    page.write_text(page.read_text(encoding="utf-8").replace("</head>", "<style>body>header{display:none!important}</style></head>"),
                    encoding="utf-8")
    if folder.exists():
        folder.rename(old)
    new.rename(folder)
    shutil.rmtree(old, ignore_errors=True)


def program(*args):
    """The program's own command line, in a process of its own."""
    return [sys.executable, "-c", "from pyarchinit_photogrammetry.cli import app; app()", *args]


def plugins() -> list[dict]:
    import subprocess

    out = subprocess.run(program("plugin"), capture_output=True, text=True, timeout=300).stdout
    found = []
    for line in out.splitlines():
        match = re.match(r"^([a-z0-9][a-z0-9_-]*) {2,}(.*)$", line)
        if match:
            found.append({"name": match[1], "help": match[2]})
    for name, command in more.program_commands().items():
        found.append({"name": name, "help": (command.help or "").strip().split("\n")[0][:300]})
    return found


def follow(command, cwd: Path, say) -> int:
    """Run ``command``, its lines as progress; a ``cancel`` line stops it. Its exit code, 3 when cancelled."""
    import subprocess

    child = subprocess.Popen(command, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                             text=True, errors="replace", env={**os.environ, "PYTHONUNBUFFERED": "1", "COLUMNS": "100",
                                  # a command that looks for PyArchInit finds the project's, never the account's
                                  "PYARCHINIT_HOME": str(cwd / "pyarchinit")})
    stopped = []

    def listen():
        for line in sys.stdin:
            if line.strip() == "cancel":
                stopped.append(True)
                child.kill()

    threading.Thread(target=listen, daemon=True).start()
    for line in child.stdout:
        text = line.rstrip().replace(str(cwd.resolve()), ".")
        if text:
            say({"type": "progress", "fraction": 0, "message": text[:2000]})
    code = child.wait()
    return 3 if stopped else code


def confined(args: list[str], folder: Path) -> None:
    """A command works inside the project: no argument may name a place outside it, directly, through ``..``
    or through a link (the photos are links to originals)."""
    root = folder.resolve()
    for arg in args:
        value = arg.split("=", 1)[1] if arg.startswith("-") and "=" in arg else arg
        if value.startswith(("/", "~", "\\")) or re.match(r"^[A-Za-z]:", value) or ".." in re.split(r"[\\/]", value) or (
                value and not (root / value).resolve().is_relative_to(root)):
            raise ValueError(f"{arg!r} is outside the project: use names inside it, such as documents/name")


def run_outside(action, argv, say) -> int:
    path = Path(argv[1])
    given = json.loads(sys.stdin.readline() or "{}")
    if action == "plugin":
        name, args = given.get("name"), given.get("args", [])
        if name not in {p["name"] for p in plugins()}:
            raise ValueError("no such plugin command")
        if not (isinstance(args, list) and len(args) <= 60 and all(isinstance(a, str) and len(a) <= 500 for a in args)):
            raise ValueError("at most 60 arguments of 500 characters")
        confined(args, path.parent)
        command = program(*name.split(".")[1:], *args) if name.startswith("ppg.") else program("plugin", name, *args)
    else:
        question, language = given.get("question"), given.get("language", "it")
        if not isinstance(question, str) or not question.strip() or len(question) > 4000 or language not in ("it", "en"):
            raise ValueError("a question of at most 4000 characters")
        # after "--" nothing is read as an option
        command = program("assistant", "ask", "--kind", argv[2], "--lang", language, "--", str(path.resolve()), question)
    path.parent.mkdir(parents=True, exist_ok=True)
    if action == "plugin":
        more.forget_undo(path)  # it may change the project
    code = follow(command, path.parent, say)
    if code == 3:
        say({"type": "cancelled"})
        return 3
    if code:
        say({"type": "error", "message": "the command ended with an error: see the log"})
        return 2
    say({"type": "done", "result": {}})
    return 0


def import_project(argv, say) -> int:
    """``import TARGET SOURCE [--site DIR] [--title T]``: for who runs the server, never from the web."""
    from pyarchinit_photogrammetry.core.progress import Progress

    target, source = Path(argv[1]), Path(argv[2])
    title = argv[argv.index("--title") + 1] if "--title" in argv else source.stem
    progress = Progress(lambda f, m: say({"type": "progress", "fraction": round(f, 4), "message": m}) if m else None)
    try:
        doc = archaeo.import_project(target, source, progress.sub(0.0, 0.3))
        for k, chunk in enumerate(doc.chunks):
            progress(0.3 + 0.4 * k / len(doc.chunks), f"thumbnails of {chunk.label}")
            thumbnails(chunk, target.parent / "thumbs")
        chunk = doc.chunk
        progress(0.7, "plan and drawings")
        archaeo.plan(chunk, target.parent)
        archaeo.drawings_to_database(doc.chunks, target.parent, title)
        if archaeo.database(target.parent).is_file():
            archaeo.write_live(chunk, target.parent)
        if "--site" in argv:
            progress(0.75, "views (plan and 3D)")
            site(doc, Path(argv[argv.index("--site") + 1]), title)
        say({"type": "done", "result": status(target, doc)})
        return 0
    except Exception as error:
        traceback.print_exc()
        say({"type": "error", "message": str(error) or type(error).__name__})
        return 2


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
    if argv[:1] == ["plugin-form"]:
        try:
            say(more.program_form(argv[1]) if argv[1].startswith("ppg.") else more.plugin_form(argv[1]))
        except ValueError as error:
            say({"type": "error", "message": str(error)})
            return 2
        return 0
    if argv[:1] == ["importable"]:
        say(archaeo.importable(Path(argv[1])))
        return 0
    if argv[:1] == ["import"]:
        return import_project(argv, say)
    if argv[:1] == ["import-db"]:
        import pyarchinit_photogrammetry as ppg

        path = Path(argv[1])
        try:
            doc = ppg.Document.open(path) if path.exists() else ppg.Document()
            chunk = doc.chunk or doc.add_chunk("Chunk 1")
            archaeo.import_database(chunk, path.parent, Path(argv[2]))
            archaeo.write_live(chunk, path.parent)
        except Exception as error:
            traceback.print_exc()
            say({"ok": False, "message": str(error).replace(str(path.parent.resolve()), "")})
            return 2
        say({"ok": True})
        return 0
    if argv[:1] == ["plugins"]:
        say(plugins())
        return 0
    if argv[0] in ("plugin", "ask"):
        try:
            return run_outside(argv[0], argv, say)
        except ValueError as error:
            say({"type": "error", "message": str(error)})
            return 2
    action, path = argv[0], Path(argv[1])
    if action == "status":
        say(status(path))
        return 0

    try:
        command = values_of = None
        if action == "run":
            command = every()[argv[2]]
            given = json.loads(sys.stdin.readline() or "{}")
            on = given.pop("chunk", None) if isinstance(given, dict) and argv[2] in ON_CHUNK else None
            values_of = values(command[0], given, command[2])
    except (ValueError, KeyError) as error:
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
    if action in ("run", "add"):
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
            before = {c.key for c in chunk.cameras}
            add(chunk, Path(argv[2]), progress)
            more.forget_undo(path)
            doc.save(path)
            for camera in chunk.cameras:  # a key used before must not keep that photo's picture
                if camera.key not in before:
                    (path.parent / "thumbs" / f"{chunk.key}_{camera.key}.jpg").unlink(missing_ok=True)
            thumbnails(chunk, path.parent / "thumbs")
            say({"type": "done", "result": {"photos": len(chunk.cameras)}})
            return 0
        if on is not None and on != chunk.key:
            raise ValueError("the chunk shown is not the active one any more: reload the page")
        if argv[2] == "sam":
            if len(values_of["labels"]) != len(values_of["points"]) or set(values_of["labels"]) - set("01"):
                raise ValueError("labels: a 0 or a 1 for each point")
            more.sam(chunk, path.parent, values_of, progress)
            say({"type": "done", "result": status(path, doc)})
            return 0
        if argv[2] == "undo":
            more.undo(path)
            doc = ppg.Document.open(path)
            chunk = doc.chunk
            archaeo.plan(chunk, path.parent)
            say({"type": "done", "result": status(path, doc)})
            return 0
        if argv[2] in UNDOABLE:
            more.keep_for_undo(path)
        else:
            more.forget_undo(path)
        if argv[2] == "batch":
            _batch(doc, values_of, progress, lambda: doc.save(path))
            chunk = doc.chunk
        elif argv[2] == "import_project":
            if "--from" not in argv:
                raise ValueError("this server has no import folder")
            if not path.exists():
                doc.save(path)
            archaeo.append(doc, path, Path(argv[argv.index("--from") + 1]), values_of["source"], progress)
            chunk = doc.chunk
            for other in doc.chunks:
                thumbnails(other, path.parent / "thumbs")
        elif command[3] == "progress-chunk":
            command[1](chunk, values_of, progress)
        elif command[3] == "progress":
            command[1](chunk, path.parent, values_of, progress)
        elif command[3]:
            command[1](chunk, path.parent, values_of)
        else:
            command[1](chunk, values_of, progress)
        chunk = doc.chunk
        if argv[2] in ("chunk_align", "chunk_merge", "crop", "fill_voids"):
            archaeo.plan(chunk, path.parent)
            thumbnails(chunk, path.parent / "thumbs")
        if argv[2] in {c[0] for c in COMMANDS}:
            progress.check()  # a long step cancelled is not saved; an edit already made is
        if argv[2] == "dem":
            built(doc.chunk, "dem")
        if argv[2] == "ortho":
            built(doc.chunk, "ortho")
        doc.save(path)
        if argv[2] == "import_project":
            archaeo.plan(doc.chunk, path.parent)
            doc.save(path)
        if argv[2] in UNDOABLE:
            more.commit_undo(path)
        if "web_removed" in doc.meta:
            tidy(doc, path.parent)
        thumbnails(doc.chunk, path.parent / "thumbs")  # for projects whose photos came without
        if argv[2] in ("dem", "ortho", "chunk_select", "chunk_remove", "chunk_add", "georef", "import_reference", "batch"):
            archaeo.plan(doc.chunk, path.parent)
        if "--site" in argv and (argv[2] in {c[0] for c in COMMANDS} or argv[2] in ("classify", "clean", "batch", "import_project", "chunk_align", "chunk_merge", "crop", "fill_voids") or argv[2].startswith("chunk_")):
            title = argv[argv.index("--title") + 1] if "--title" in argv else None
            site(doc, Path(argv[argv.index("--site") + 1]), title)
        if archaeo.database(path.parent).is_file():
            archaeo.write_live(doc.chunk, path.parent)
        say({"type": "done", "result": status(path, doc)})
        return 0
    except Cancelled:
        say({"type": "cancelled"})
        return 3
    except Exception as error:  # whatever went wrong is told to the person who asked for the step
        traceback.print_exc()
        # not where the server keeps its files
        text = str(error).replace(str(path.parent.resolve()), "").replace(str(path.parent), "")
        say({"type": "error", "message": text or type(error).__name__})
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
