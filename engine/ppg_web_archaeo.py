"""The engine's archaeology: documents (sections, report), the plan drawn on, PyArchInit."""
from __future__ import annotations

import json
import re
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


def plan(chunk, root: Path) -> None:
    """The picture drawn on: the orthomosaic, or the DEM in grey, made smaller, with where its pixels are."""
    import numpy as np
    import rasterio
    from PIL import Image

    source = next((p for n in ("orthomosaic", "dem") if (p := chunk.product_path(n)) is not None and p.is_file()), None)
    image, about = root / "plan.png", root / "plan.json"
    if source is None:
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
    about.write_text(json.dumps({"width": width, "height": height, "transform": [t.a, t.b, t.c, t.d, t.e, t.f]}))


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


def _srid(chunk) -> int:
    found = re.search(r"EPSG:(\d+)", str(chunk.crs or ""))
    return int(found.group(1)) if found else 3004


def create(chunk, root: Path, v: dict) -> None:
    from pyarchinit_photogrammetry.pyarchinit.demo_db import create_demo_database

    if database(root).exists():
        raise ValueError("this project already has a database")
    create_demo_database(_home(root), srid=_srid(chunk), site=v["site"], us_list=(), name="project.sqlite",
                         demo_content=False)
    pa = _open(root)
    pa.ensure_site(v["site"])


def us(chunk, root: Path, v: dict) -> None:
    """A US form made, or the fields given of an existing one changed."""
    pa = _open(root)
    site = _site(pa)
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
    pa.add_relationships(site, v["area"], v["us"], [[v["relation"], v["other"], v["area"], site]])


def draw(chunk, root: Path, v: dict) -> None:
    from shapely.geometry import Polygon

    from pyarchinit_photogrammetry.archaeo.stratigraphy import UnitPolygon

    shape = Polygon(v["points"])
    if len(v["points"]) < 3 or not shape.is_valid or shape.area <= 0:
        raise ValueError("a unit is a polygon of at least three points that does not cross itself")
    pa = _open(root)
    site = _site(pa)
    if pa.us_record(site, v["area"], v["us"], v["tipo"]) is None:
        pa.create_us(site, v["area"], v["us"], v["tipo"])
    pa.publish_units([UnitPolygon(shape, us=v["us"], area=v["area"], tipo=v["tipo"], sito=site, attributes={})],
                     site, area=v["area"], crs=chunk.crs, nome_doc=chunk.label)


def publish(chunk, root: Path, v: dict) -> None:
    pa = _open(root)
    what = v["what"]
    getattr(pa, f"publish_{what}")(chunk, _site(pa), v["name"])


def summary(chunk, root: Path) -> dict | None:
    if not database(root).is_file():
        return None
    try:
        pa = _open(root)
        site = _site(pa)
        units = [{k: str(r.get(k) or "") for k in ("area", "us", "unita_tipo", "d_stratigrafica", "d_interpretativa",
                                                   "descrizione", "interpretazione", "periodo_iniziale",
                                                   "fase_iniziale", "rapporti")}
                 for r in pa.stratigraphic_units(site)]
        polygons = []
        for unit in pa.us_polygons(site, crs=chunk.crs):
            for part in getattr(unit.geometry, "geoms", [unit.geometry]):
                polygons.append({"us": unit.us, "area": unit.area, "tipo": unit.tipo,
                                 "points": [[round(x, 4), round(y, 4)] for x, y, *_ in part.exterior.coords]})
        return {"site": site, "units": units, "polygons": polygons}
    except Exception as error:  # a database that cannot be read is said, the rest of the project is shown
        return {"site": "", "units": [], "polygons": [], "error": str(error).replace(str(root), "")}
