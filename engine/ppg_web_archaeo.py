"""The engine's archaeology: documents (sections, report), the plan drawn on, PyArchInit."""
from __future__ import annotations

import json
import re
import sqlite3
import time
from pathlib import Path

PLAN_SIDE = 4096


def documents(root: Path) -> list[str]:
    folder = root / "documents"
    return sorted(f.name for f in folder.iterdir() if f.is_file()) if folder.is_dir() else []


def _fresh(folder: Path, stem: str, suffix: str) -> Path:
    folder.mkdir(exist_ok=True)
    k = 1
    while (folder / f"{stem}_{k}{suffix}").exists():
        k += 1
    return folder / f"{stem}_{k}{suffix}"


def section(chunk, root: Path, v: dict) -> None:
    from pyarchinit_photogrammetry.archaeo.sections import section as cut

    p1, p2 = v["points"][0], v["points"][-1]
    made = cut(chunk, p1, p2, source="model" if chunk.product_path("model") else "point_cloud")
    lines = [line for line in made.polylines if len(line) > 1]
    if not lines:
        raise ValueError("the line crosses no surface")
    target = _fresh(root / "documents", "section", ".svg")
    made.to_dxf(target.with_suffix(".dxf"))
    xs = [float(x) for line in lines for x, _ in line]
    ys = [float(y) for line in lines for _, y in line]
    x0, x1, y0, y1 = min(xs), max(xs), min(ys), max(ys)
    pad = max(x1 - x0, y1 - y0, 0.1) * 0.05
    paths = "".join(
        '<polyline fill="none" stroke="#111" stroke-width="1" vector-effect="non-scaling-stroke" points="'
        + " ".join(f"{x:.4f},{-y:.4f}" for x, y in line) + '"/>' for line in lines)
    target.write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" width="1200" viewBox="{x0 - pad:.4f} {-y1 - pad:.4f} '
        f'{x1 - x0 + 2 * pad:.4f} {y1 - y0 + 2 * pad:.4f}"><title>{x1 - x0:.3f} m, {y0:.3f} to {y1:.3f}</title>'
        f'<rect x="-1e9" y="-1e9" width="2e9" height="2e9" fill="#fff"/>{paths}</svg>', encoding="utf-8")


def report(chunk, root: Path, language: str, progress) -> None:
    from pyarchinit_photogrammetry.io.report import generate_report

    generate_report(chunk, _fresh(root / "documents", "report", ".html"), language=language, progress=progress)


def frame(chunk) -> str:
    """Where the chunk's coordinates are: what a picture, and a drawing on it, belong to."""
    import numpy as np

    moved = None if chunk.transform is None else np.round(np.asarray(chunk.transform, float), 6).tolist()
    return json.dumps([str(chunk.crs or ""), moved])


def current_plan(chunk, root: Path) -> dict | None:
    about = root / "plan.json"
    if not about.is_file():
        return None
    found = json.loads(about.read_text())
    return found if found.get("chunk") == chunk.key and found.get("frame") == frame(chunk) else None


def plan(chunk, root: Path) -> None:
    """The picture drawn on: the orthomosaic, or the DEM in grey, made smaller, with where its pixels are."""
    import numpy as np
    import rasterio
    from PIL import Image

    source = next((p for n in ("orthomosaic", "dem") if (p := chunk.product_path(n)) is not None and p.is_file()), None)
    image, about = root / "plan.png", root / "plan.json"
    if source is None or chunk.meta.get("web_frame", frame(chunk)) != frame(chunk):
        image.unlink(missing_ok=True)
        about.unlink(missing_ok=True)
        return
    with rasterio.open(source) as src:
        scale = max(1.0, max(src.width, src.height) / PLAN_SIDE)
        width, height = max(1, int(src.width / scale)), max(1, int(src.height / scale))
        if src.count >= 3:
            data = src.read([1, 2, 3], out_shape=(3, height, width))
            alpha = src.read_masks(1, out_shape=(height, width))
            if src.count == 4:
                alpha = np.minimum(alpha, src.read(4, out_shape=(height, width)))
        else:
            z = src.read(1, out_shape=(height, width), masked=True)
            low, high = float(z.min()), float(z.max())
            grey = ((z.filled(low) - low) / max(high - low, 1e-9) * 215 + 20).astype(np.uint8)
            data, alpha = np.stack([grey] * 3), (~np.ma.getmaskarray(z)).astype(np.uint8) * 255
        t = src.transform * src.transform.scale(src.width / width, src.height / height)
        Image.fromarray(np.dstack([*data.astype(np.uint8), alpha.astype(np.uint8)]), "RGBA").save(image)
    about.write_text(json.dumps({"width": width, "height": height, "transform": [t.a, t.b, t.c, t.d, t.e, t.f],
                                 "chunk": chunk.key, "frame": frame(chunk)}))


# ---------------------------------------------------------------------------- PyArchInit
def _home(root: Path) -> Path:
    return root / "pyarchinit"


def database(root: Path) -> Path:
    return _home(root) / "pyarchinit_DB_folder" / "project.sqlite"


def _open(root: Path):
    from pyarchinit_photogrammetry.pyarchinit.bridge import PyArchInit

    path = database(root)
    if not path.is_file():
        raise ValueError("this project has no PyArchInit database yet")
    return PyArchInit.connect(str(path), media_root=_home(root))


def _site(pa) -> str:
    sites = pa.sites()
    if not sites:
        raise ValueError("the database has no site")
    first = sites[0]
    return first.get("sito") or first.get("name") or str(next(iter(first.values())))


def _epsg(chunk) -> int | None:
    found = re.search(r"EPSG:(\d+)", str(chunk.crs or ""))
    return int(found.group(1)) if found else None


def _srid(chunk) -> int:
    return _epsg(chunk) or 3004


def _local_file(root: Path) -> Path:
    return _home(root) / "frame.json"


def _local(root: Path) -> bool:
    """Whether the database holds the coordinates of a survey without a reference system."""
    about = _local_file(root)
    return about.is_file() and bool(json.loads(about.read_text()).get("local"))


def _site_name(name: str) -> str:
    # the library makes folders of it
    if any(c in name for c in "/\\:") or ".." in name:
        raise ValueError("a site name without / \\ : or ..")
    return name


def _drawable(chunk, root: Path) -> None:
    if current_plan(chunk, root) is None:
        raise ValueError("the plan is not of the chunk as it is now: build the DEM or the orthomosaic again")


# ------------------------------------------------ an uploaded database
TABLES = ("site_table", "us_table", "pyunitastratigrafiche", "pyunitastratigrafiche_usm", "pyarchinit_quote",
          "media_table", "media_thumb_table", "media_to_entity_table", "periodizzazione_table", "us_table_toimp",
          "inventario_materiali_table", "pottery_table", "struttura_table", "tomba_table", "documentazione_table")
ROWS, SECONDS = 200_000, 60


def import_database(chunk, root: Path, upload: Path) -> None:
    """The rows of an uploaded PyArchInit database, in a database of ours. The file is never opened as it is by
    anything that can run it: plain SQLite, no extensions, only real tables, a limit of time and rows."""
    from pyarchinit_photogrammetry.pyarchinit.demo_db import _load_spatialite, create_demo_database

    if database(root).exists():
        raise ValueError("this project already has a database")
    source = sqlite3.connect(f"file:{upload.resolve().as_posix()}?mode=ro", uri=True)
    until = time.monotonic() + SECONDS
    source.set_progress_handler(lambda: time.monotonic() > until, 10_000)
    source.execute("PRAGMA trusted_schema=OFF")
    real = {name for name, kind, sql in source.execute("SELECT name, type, sql FROM sqlite_master")
            if kind == "table" and not str(sql).lstrip().upper().startswith("CREATE VIRTUAL")}
    if "us_table" not in real:
        raise ValueError("not a PyArchInit database: no us_table")
    srid = None
    if "geometry_columns" in real:
        found = source.execute("SELECT srid FROM geometry_columns WHERE lower(f_table_name) = 'pyunitastratigrafiche'").fetchone()
        srid = int(found[0]) if found and int(found[0]) > 0 else None
    target = None
    try:
        create_demo_database(_home(root), srid=srid or _srid(chunk), site="x", us_list=(), name="project.sqlite",
                             demo_content=False)
        target = sqlite3.connect(database(root))
        _load_spatialite(target)
        for table in TABLES:
            if table not in real:
                continue
            ours = [r[1] for r in target.execute(f'PRAGMA table_info("{table}")')]
            theirs = {r[1].lower() for r in source.execute(f'PRAGMA table_info("{table}")')}
            common = [c for c in ours if c.lower() in theirs]
            if not common:
                continue
            listed = ", ".join(f'"{c}"' for c in common)
            target.execute(f'DELETE FROM "{table}"')
            rows = source.execute(f'SELECT {listed} FROM "{table}" LIMIT {ROWS}')
            target.executemany(f'INSERT INTO "{table}" ({listed}) VALUES ({", ".join("?" * len(common))})', rows)
        for (name,) in target.execute("SELECT sito FROM site_table"):
            _site_name(str(name or ""))
        target.commit()
    except Exception:
        if target is not None:
            target.close()
        database(root).unlink(missing_ok=True)
        raise
    finally:
        source.close()
    target.close()
    _local_file(root).write_text(json.dumps({"local": srid is None and _epsg(chunk) is None}))


def create(chunk, root: Path, v: dict) -> None:
    from pyarchinit_photogrammetry.pyarchinit.demo_db import create_demo_database

    if database(root).exists():
        raise ValueError("this project already has a database")
    create_demo_database(_home(root), srid=_srid(chunk), site=_site_name(v["site"]), us_list=(), name="project.sqlite",
                         demo_content=False)
    _local_file(root).write_text(json.dumps({"local": _epsg(chunk) is None}))
    pa = _open(root)
    pa.ensure_site(v["site"])


def us(chunk, root: Path, v: dict) -> None:
    """A US form made, or the fields given of an existing one changed."""
    pa = _open(root)
    site = _site(pa)
    # None: not given; "": emptied
    fields = {k: v[k] for k in ("d_stratigrafica", "d_interpretativa", "descrizione", "interpretazione",
                                "periodo_iniziale", "fase_iniziale") if v.get(k) is not None}
    record = pa.us_record(site, v["area"], v["us"], v["tipo"])
    if record is None:
        pa.create_us(site, v["area"], v["us"], v["tipo"], **fields)
    elif fields:
        pa.update_us(record["id_us"], **fields)


def relation(chunk, root: Path, v: dict) -> None:
    pa = _open(root)
    site = _site(pa)
    if pa.add_relationships(site, v["area"], v["us"], [[v["relation"], v["other"], v["area"], site]],
                            unita_tipo=v["tipo"]) is None:
        raise ValueError(f"there is no form of {v['tipo']} {v['us']} in area {v['area']}")


def draw(chunk, root: Path, v: dict) -> None:
    from shapely.geometry import Polygon

    from pyarchinit_photogrammetry.archaeo.stratigraphy import UnitPolygon

    shape = Polygon(v["points"])
    if len(v["points"]) < 3 or not shape.is_valid or shape.area <= 0:
        raise ValueError("a unit is a polygon of at least three points that does not cross itself")
    _drawable(chunk, root)
    pa = _open(root)
    site = _site(pa)
    if _local(root) != (_epsg(chunk) is None):
        raise ValueError("the database and the chunk are not in the same reference system")
    if pa.us_record(site, v["area"], v["us"], v["tipo"]) is None:
        pa.create_us(site, v["area"], v["us"], v["tipo"])
    pa.publish_units([UnitPolygon(shape, us=v["us"], area=v["area"], tipo=v["tipo"], sito=site, attributes={})],
                     site, area=v["area"], crs=chunk.crs, nome_doc=chunk.label)


def publish(chunk, root: Path, v: dict) -> None:
    pa = _open(root)
    what = v["what"]
    # a name of its own each time: it is also a file name, and never that of a product
    label = re.sub(r"[^\w-]+", "_", chunk.label).strip("_") or "chunk"
    getattr(pa, f"publish_{what}")(chunk, _site(pa), f"{label}_{re.sub(r'[^\w-]+', '_', v['name'])}_{time.strftime('%Y%m%d_%H%M%S')}_{time.time_ns() // 1000 % 1_000_000:06d}")


def summary(chunk, root: Path) -> dict | None:
    if not database(root).is_file():
        return None
    try:
        from pyarchinit_photogrammetry.pyarchinit.bridge import parse_relationships

        pa = _open(root)
        site = _site(pa)
        units = [{**{k: str(r.get(k) or "") for k in ("area", "us", "unita_tipo", "d_stratigrafica", "d_interpretativa",
                                                      "descrizione", "interpretazione", "periodo_iniziale",
                                                      "fase_iniziale")},
                  "relations": [[str(x[0]), str(x[1])] for x in parse_relationships(r.get("rapporti")) if len(x) > 1]}
                 for r in pa.stratigraphic_units(site)]
        polygons = []
        local = _epsg(chunk) is None
        # without a reference system every chunk has a frame of its own
        for unit in pa.us_polygons(site, crs=chunk.crs) if local == _local(root) else []:
            if local and unit.attributes.get("nome_doc") not in (None, chunk.label):
                continue
            for part in getattr(unit.geometry, "geoms", [unit.geometry]):
                polygons.append({"us": unit.us, "area": unit.area, "tipo": unit.tipo,
                                 "points": [[round(x, 4), round(y, 4)] for x, y, *_ in part.exterior.coords]})
        return {"site": site, "units": units, "polygons": polygons}
    except Exception as error:  # a database that cannot be read is said, the rest of the project is shown
        return {"site": "", "units": [], "polygons": [], "error": str(error).replace(str(root), "")}
