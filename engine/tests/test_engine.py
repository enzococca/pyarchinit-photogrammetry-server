"""The engine process of the web server. Run with the Python that has pyarchinit-photogrammetry."""
import json
import subprocess
import sys
from pathlib import Path

import pytest

ENGINE = Path(__file__).parent.parent / "ppg_web_engine.py"


def run(*args, stdin="{}\n"):
    done = subprocess.run([sys.executable, str(ENGINE), *map(str, args)], input=stdin, capture_output=True, text=True,
                          timeout=900)
    lines = [json.loads(x) for x in done.stdout.splitlines()]  # nothing but the protocol on stdout
    return done.returncode, lines


def test_commands_describe_their_parameters():
    code, (commands,) = run("commands")
    assert code == 0
    assert [c["id"] for c in commands if not c["hidden"]] == ["detect", "align", "optimize", "georef", "dense", "mesh", "texture", "dem", "ortho"]
    quality = next(c for c in commands if c["id"] == "align")["params"][0]
    assert quality["name"] == "quality" and quality["default"] == "high" and "medium" in quality["choices"]
    assert all(c["it"] and c["en"] for c in commands)


@pytest.mark.parametrize("params", ['{"quality": "rm -rf"}', '{"nope": 1}', '{"quality": 3}', "[]", "junk"])
def test_wrong_values_are_refused(tmp_path, params):
    code, lines = run("run", tmp_path / "p.ppg", "align", stdin=params + "\n")
    assert code == 2 and lines[-1]["type"] == "error"
    assert not (tmp_path / "p.ppg").exists()


@pytest.fixture(scope="module")
def project(tmp_path_factory):
    from pyarchinit_photogrammetry.testing.synthetic import write_dataset

    root = tmp_path_factory.mktemp("web")
    write_dataset(root / "data", n_x=4, n_y=3)
    code, lines = run("add", root / "p.ppg", root / "data" / "photos")
    photos = len(list((root / "data" / "photos").glob("*.jpg")))
    assert code == 0 and lines[-1] == {"type": "done", "result": {"photos": photos}}
    return root


def test_the_steps_from_photos_to_orthomosaic(project):
    ppg = project / "p.ppg"
    for command, params in (("align", '{"quality": "medium"}'), ("dense", '{"quality": "low"}'),
                            ("mesh", "{}"), ("texture", "{}"), ("dem", "{}"), ("ortho", "{}")):
        code, lines = run("run", ppg, command, "--site", project / "site", "--title", "Trincea A", stdin=params + "\n")
        assert code == 0 and lines[-1]["type"] == "done", (command, lines[-3:])
        assert any(x["type"] == "progress" for x in lines)
    _, (status,) = run("status", ppg)
    assert status["photos"] == status["aligned"] == 20
    assert {"point_cloud", "model", "model_textured", "dem", "orthomosaic"} <= set(status["products"])
    assert (project / "site" / "index.html").is_file() and (project / "site" / "data" / "ortho.tif").is_file()
    assert not (project / "site.new").exists()
    assert "Trincea A" in (project / "site" / "site.json").read_text()


def test_a_step_is_cancelled_and_the_project_stays_readable(project):
    code, lines = run("run", project / "p.ppg", "align", stdin="{}\ncancel\n")
    assert code == 3 and lines[-1]["type"] == "cancelled"
    assert run("status", project / "p.ppg")[1][0]["photos"] == 20


def step(ppg, command, **params):
    code, lines = run("run", ppg, command, stdin=json.dumps(params) + "\n")
    assert code == 0 and lines[-1]["type"] == "done", (command, lines[-3:])
    return lines[-1]["result"]


def test_status_lists_photos_with_their_thumbnails(project):
    _, (status,) = run("status", project / "p.ppg")
    assert len(status["cameras"]) == 20
    first = status["cameras"][0]
    assert first["aligned"] and first["file"].endswith(".jpg")
    assert (project / "thumbs" / first["thumb"]).stat().st_size > 1000


def test_markers_placed_by_hand_coordinates_scale_and_georeference(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    ppg = tmp_path / "w" / "p.ppg"
    keys = [c["key"] for c in run("status", ppg)[1][0]["cameras"]]
    for label in ("A", "B"):
        status = step(ppg, "marker_add", label=label, camera=keys[0], x=100.0, y=120.0)
    a, b = status["markers"]
    assert a["label"] == "A" and a["projections"][str(keys[0])] == [100.0, 120.0]
    status = step(ppg, "marker_place", marker=a["key"], camera=keys[1], x=90.5, y=118.0)
    assert set(status["markers"][0]["projections"]) == {str(keys[0]), str(keys[1])}
    status = step(ppg, "marker_unplace", marker=a["key"], camera=keys[1])
    assert set(status["markers"][0]["projections"]) == {str(keys[0])}
    status = step(ppg, "marker_reference", marker=a["key"], x=1.0, y=2.0, z=3.0, check=True)
    assert status["markers"][0]["reference"] == [1.0, 2.0, 3.0] and status["markers"][0]["check"]
    status = step(ppg, "scalebar", a=a["key"], b=b["key"], distance=1.5)
    assert status["scalebars"] == [{"a": "A", "b": "B", "distance": 1.5}]
    status = step(ppg, "marker_remove", marker=b["key"])
    assert [m["label"] for m in status["markers"]] == ["A"] and status["scalebars"] == []
    status = step(ppg, "import_reference", text="name,x,y,z\nP1,10,20,1\nP2,11,20,1\n")
    assert {"P1", "P2"} <= {m["label"] for m in status["markers"]}


def test_targets_found_and_coordinates_give_the_scale(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    ppg = tmp_path / "w" / "p.ppg"
    status = step(ppg, "detect", type="aruco_4x4_50")
    assert len(status["markers"]) >= 6
    gcp = (project / "data" / "gcp.csv").read_text()
    status = step(ppg, "import_reference", text=gcp)
    code, lines = run("run", ppg, "georef", stdin="{}\n")
    assert code == 0, lines[-3:]
    status = run("status", ppg)[1][0]
    errors = [m["error"] for m in status["markers"] if m["error"] is not None]
    assert errors and max(errors) < 0.005  # metres, on the synthetic trench


def test_edits_are_checked(project):
    ppg = project / "p.ppg"
    for command, params in (("marker_add", {"label": "a\nb", "camera": 0, "x": 1, "y": 1}),
                            ("marker_add", {"label": "A", "camera": 99999, "x": 1, "y": 1}),
                            ("marker_place", {"marker": 99, "camera": 0, "x": 1, "y": 1}),
                            ("import_reference", {"text": "x" * 2_000_000}),
                            ("detect", {"type": "everything"})):
        code, lines = run("run", ppg, command, stdin=json.dumps(params) + "\n")
        assert code == 2 and lines[-1]["type"] == "error", (command, lines[-2:])


def test_a_photo_that_cannot_be_read_is_left_out_and_named(project, tmp_path):
    import shutil

    folder = tmp_path / "photos"
    folder.mkdir()
    for photo in sorted((project / "data" / "photos").glob("*.jpg"))[:2]:
        shutil.copy(photo, folder)
    (folder / "bad.jpg").write_text("not a picture")
    code, lines = run("add", tmp_path / "p.ppg", folder)
    assert code == 0 and lines[-1] == {"type": "done", "result": lines[-1]["result"]}
    assert lines[-1]["result"]["photos"] == 2 and not (folder / "bad.jpg").exists()
    assert any("bad.jpg" in x.get("message", "") for x in lines)
    assert str(tmp_path) not in json.dumps(lines)


def test_views_leave_the_folders_of_other_projects_alone(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    for name in ("tell.old", "tell.new"):
        (tmp_path / name).mkdir()
        (tmp_path / name / "keep").write_text("x")
    code, _ = run("run", tmp_path / "w" / "p.ppg", "georef", "--site", tmp_path / "tell", stdin="{}\n")
    run("run", tmp_path / "w" / "p.ppg", "dem", "--site", tmp_path / "tell", stdin="{}\n")
    assert (tmp_path / "tell.old" / "keep").exists() and (tmp_path / "tell.new" / "keep").exists()


def test_chunks_sections_report_and_the_plan(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    ppg = tmp_path / "w" / "p.ppg"
    status = step(ppg, "chunk_add", label="Saggio B")
    assert [c["label"] for c in status["chunks"]] == ["Chunk 1", "Saggio B"] and status["photos"] == 0
    assert status["chunks"][1]["active"]
    status = step(ppg, "chunk_select", chunk=status["chunks"][0]["key"])
    assert status["photos"] == 20 and status["plan"]["width"] > 100
    a, b, c, d, e, f = status["plan"]["transform"]
    cx, cy = c + a * status["plan"]["width"] / 2, f + e * status["plan"]["height"] / 2
    status = step(ppg, "section", points=[[cx - 0.5, cy], [cx + 0.5, cy]])
    assert {"section_1.svg", "section_1.dxf"} <= set(status["documents"])
    assert "polyline" in (tmp_path / "w" / "documents" / "section_1.svg").read_text()
    status = step(ppg, "report", language="it", format="html")
    assert "report_1.html" in status["documents"]
    status = step(ppg, "chunk_remove", chunk=status["chunks"][1]["key"])
    assert len(status["chunks"]) == 1


def test_us_forms_relations_and_polygons_in_pyarchinit(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    ppg = tmp_path / "w" / "p.ppg"
    plan = step(ppg, "chunk_select", chunk=run("status", ppg)[1][0]["chunks"][0]["key"])["plan"]
    a, b, c, d, e, f = plan["transform"]
    x, y = c + a * plan["width"] / 2, f + e * plan["height"] / 2
    assert run("status", ppg)[1][0]["pyarchinit"] is None
    status = step(ppg, "pa_create", site="Saggio di prova")
    assert status["pyarchinit"]["site"] == "Saggio di prova" and status["pyarchinit"]["units"] == []
    step(ppg, "pa_us", area="1", us="1", tipo="US", d_stratigrafica="Strato di crollo")
    step(ppg, "pa_us", area="1", us="2", tipo="US")
    step(ppg, "pa_relation", area="1", us="1", tipo="US", relation="Copre", other="2")
    square = [[x - 0.3, y - 0.3], [x + 0.3, y - 0.3], [x + 0.3, y + 0.3], [x - 0.3, y + 0.3]]
    pa = step(ppg, "pa_draw", area="1", us="1", tipo="US", points=square)["pyarchinit"]
    assert [u["us"] for u in pa["units"]] == ["1", "2"] and pa["units"][0]["relations"] == [["Copre", "2"]]
    assert pa["units"][0]["d_stratigrafica"] == "Strato di crollo"
    (polygon,) = pa["polygons"]
    assert abs(min(p[0] for p in polygon["points"]) - (x - 0.3)) < 0.001
    pa = step(ppg, "pa_publish", what="orthomosaic", name="Fotopiano 1")["pyarchinit"]
    assert "error" not in pa
    code, lines = run("run", ppg, "pa_draw", stdin=json.dumps(
        {"area": "1", "us": "3", "tipo": "US", "points": [[0, 0], [1, 1], [1, 0], [0, 1]]}) + "\n")
    assert code == 2 and "polygon" in lines[-1]["message"]


def test_plugin_commands_are_listed_and_run_in_the_project_folder(project):
    code, (found,) = run("plugins")
    assert code == 0 and all({"name", "help"} <= set(p) for p in found)
    if found:
        code, lines = run("plugin", project / "p.ppg", stdin=json.dumps({"name": found[0]["name"], "args": ["--help"]}) + "\n")
        assert lines[-1]["type"] in ("done", "error") and any(x["type"] == "progress" and x["message"] for x in lines)
    code, lines = run("plugin", project / "p.ppg", stdin='{"name": "rm", "args": []}\n')
    assert code == 2 and lines[-1]["type"] == "error"


def test_a_question_to_the_assistant_answers_or_says_why_not(project):
    code, lines = run("ask", project / "p.ppg", "local", stdin='{"question": "--help", "language": "it"}\n')
    assert lines[-1]["type"] in ("done", "error")
    assert code == 0 or lines[-1]["message"]
    code, lines = run("ask", project / "p.ppg", "local", stdin='{"question": "", "language": "it"}\n')
    assert code == 2


def fresh(project, tmp_path):
    import shutil

    shutil.copytree(project, tmp_path / "w")
    ppg = tmp_path / "w" / "p.ppg"
    plan = step(ppg, "chunk_select", chunk=run("status", ppg)[1][0]["chunks"][0]["key"])["plan"]
    a, _, c, _, e, f = plan["transform"]
    x, y = c + a * plan["width"] / 2, f + e * plan["height"] / 2
    return ppg, [[x - 0.3, y - 0.3], [x + 0.3, y - 0.3], [x + 0.3, y + 0.3]]


def test_an_uploaded_database_is_copied_row_by_row_never_opened_as_it_is(project, tmp_path):
    import sqlite3

    ppg, triangle = fresh(project, tmp_path)
    step(ppg, "pa_create", site="Sant'Angelo")
    step(ppg, "pa_draw", area="1", us="1", tipo="US", points=triangle)
    step(ppg, "pa_us", area="1", us="2", tipo="US", descrizione="riga")
    status = step(ppg, "pa_relation", area="1", us="1", tipo="US", relation="Copre", other="2")
    assert status["pyarchinit"]["units"][0]["relations"] == [["Copre", "2"]]
    good = ppg.parent / "pyarchinit" / "pyarchinit_DB_folder" / "project.sqlite"
    upload = tmp_path / "upload.sqlite"
    good.rename(upload)
    code, lines = run("import-db", ppg, upload)
    assert code == 0, lines
    pa = run("status", ppg)[1][0]["pyarchinit"]
    assert [u["us"] for u in pa["units"]] == ["1", "2"] and pa["units"][0]["relations"] == [["Copre", "2"]]
    with sqlite3.connect(good) as db:
        assert db.execute("SELECT count(*) FROM pyunitastratigrafiche").fetchone() == (1,)
    # the file declares a real reference system, the chunk has none: its coordinates cannot be laid on it
    assert pa["polygons"] == []
    assert run("run", ppg, "pa_draw", stdin=json.dumps({"area": "1", "us": "1", "tipo": "US", "points": triangle}) + "\n")[0] == 2
    # a view or a virtual table in place of a table is not copied, whatever it would read
    secret = tmp_path / "secret.txt"
    secret.write_text("TOP SECRET")
    for trick in ("CREATE VIEW us_table AS WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r) SELECT n FROM r",
                  f"CREATE TABLE x(a); CREATE VIEW us_table AS SELECT load_extension('{secret}') AS us"):
        good.unlink(missing_ok=True)
        bad = tmp_path / "bad.sqlite"
        bad.unlink(missing_ok=True)
        with sqlite3.connect(bad) as db:
            db.executescript(trick)
        code, lines = run("import-db", ppg, bad)
        assert code == 2 and not good.exists(), lines


def test_units_are_not_drawn_on_a_plan_of_another_frame(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    step(ppg, "pa_create", site="S")
    status = step(ppg, "import_reference", text="# EPSG:32633\nname,x,y,z\nP1,500000,4600000,1\n")
    for marker in status["markers"]:
        if marker["label"] == "P1":
            step(ppg, "marker_remove", marker=marker["key"])
    status = run("status", ppg)[1][0]
    code, lines = run("run", ppg, "pa_draw", stdin=json.dumps(
        {"area": "1", "us": "1", "tipo": "US", "points": triangle}) + "\n")
    assert code == 2 and "DEM" in lines[-1]["message"], lines[-1]


def test_publishing_twice_and_chunks_keep_their_own_files(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    step(ppg, "pa_create", site="S")
    dem = (ppg.parent / "p.ppg.files").rglob("dem.tif").__next__()
    before = dem.read_bytes()
    for what in ("dem", "dem", "orthomosaic"):
        step(ppg, "pa_publish", what=what, name="dem")
    assert dem.read_bytes() == before
    with pytest.raises(AssertionError):
        step(ppg, "pa_create", site="..\\..\\x")
    status = step(ppg, "chunk_add", label="B")
    assert status["plan"] is None and not (ppg.parent / "plan.png").exists()
    key = status["chunks"][1]["key"]
    code, lines = run("run", ppg, "marker_add", stdin=json.dumps(
        {"label": "M", "camera": 0, "x": 1, "y": 1, "chunk": status["chunks"][0]["key"]}) + "\n")
    assert code == 2 and "chunk" in lines[-1]["message"]
    step(ppg, "chunk_remove", chunk=status["chunks"][0]["key"])
    assert not list((ppg.parent / "thumbs").glob(f"{status['chunks'][0]['key']}_*"))
    assert not list((ppg.parent / "photos").glob("*.jpg")) if (ppg.parent / "photos").exists() else True


def test_the_tools_classify_draw_contours_build_a_tin_measure_volumes_and_export(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    step(ppg, "classify")
    step(ppg, "clean", neighbours=20, ratio=3.0)
    step(ppg, "dem")
    step(ppg, "contours", interval=0.1, format="dxf")
    step(ppg, "tin", format="landxml")
    step(ppg, "volume")
    for what in ("cloud_las", "model_obj", "dem_tif", "cameras", "reference_csv"):
        status = step(ppg, "export", what=what)
    names = " ".join(status["documents"])
    for wanted in ("contours_1.dxf", "tin_1.xml", "volume_1.txt", ".las", ".zip", "dem_tif", "cameras", ".csv"):
        assert wanted in names, (wanted, names)
    assert "m3" in (ppg.parent / "documents" / "volume_1.txt").read_text()


def test_an_existing_project_is_imported_with_its_photos_linked(project, tmp_path):
    before = (project / "p.ppg").read_bytes()
    target = tmp_path / "work" / "p2" / "project.ppg"
    code, lines = run("import", target, project / "p.ppg", "--site", tmp_path / "views", "--title", "Importato")
    assert code == 0, lines[-3:]
    status = lines[-1]["result"]
    assert status["photos"] == 20 and status["plan"] and (tmp_path / "views" / "index.html").is_file()
    first = status["cameras"][0]
    link = target.parent / "photos" / first["file"]
    assert link.is_symlink() and link.resolve().is_file() and (target.parent / "thumbs" / first["thumb"]).is_file()
    assert (project / "p.ppg").read_bytes() == before, "the source is only read"
    assert run("import", target, project / "p.ppg")[0] == 2, "never over a project"


def test_the_plan_leaves_out_the_empty_margins(tmp_path):
    from types import SimpleNamespace

    import numpy as np
    import rasterio
    from rasterio.transform import from_origin

    sys.path.insert(0, str(ENGINE.parent))
    import ppg_web_archaeo as archaeo

    data = np.zeros((4, 1000, 1200), np.uint8)
    data[:, 400:500, 600:800] = 200
    with rasterio.open(tmp_path / "o.tif", "w", driver="GTiff", width=1200, height=1000, count=4, dtype="uint8",
                       transform=from_origin(100.0, 50.0, 0.01, 0.01)) as out:
        out.write(data)
    chunk = SimpleNamespace(product_path=lambda name: tmp_path / "o.tif" if name == "orthomosaic" else None,
                            meta={}, crs=None, transform=None, key=0)
    archaeo.plan(chunk, tmp_path)
    found = json.loads((tmp_path / "plan.json").read_text())
    assert (found["width"], found["height"]) == (200, 100)
    assert found["transform"] == [0.01, 0.0, 106.0, 0.0, -0.01, 46.0]


def test_batch_runs_the_chosen_steps_in_order(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    code, lines = run("run", ppg, "batch", stdin=json.dumps({"steps": ["dem", "ortho"], "all_chunks": False}) + "\n")
    assert code == 0, lines[-3:]
    said = [x["message"] for x in lines if x.get("message", "").startswith("batch")]
    assert [m.split(": ")[1] for m in said] == ["DEM", "Orthomosaic"]
    assert run("run", ppg, "batch", stdin='{"steps": ["rm"]}\n')[0] == 2
    assert run("run", ppg, "batch", stdin='{"steps": []}\n')[0] == 2


def test_projects_of_the_import_folder_become_chunks_with_linked_photos(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    folder = tmp_path / "import"
    import shutil

    shutil.copytree(project / "data", folder / "data")
    shutil.copy(project / "p.ppg", folder / "other.ppg")
    shutil.copytree(project / "p.ppg.files", folder / "other.ppg.files")
    code, (found,) = run("importable", folder)
    assert found == ["other.ppg"]
    code, lines = run("run", ppg, "import_project", "--from", folder, stdin='{"source": "other.ppg"}\n')
    assert code == 0, lines[-3:]
    status = lines[-1]["result"]
    assert len(status["chunks"]) == 2 and status["photos"] == 20 and status["chunks"][1]["active"]
    assert (ppg.parent / "photos" / status["cameras"][0]["file"]).is_symlink()
    for bad in ("../p.ppg", "nothing.ppg", "/etc/passwd"):
        assert run("run", ppg, "import_project", "--from", folder, stdin=json.dumps({"source": bad}) + "\n")[0] == 2


def test_the_qgis_package_and_the_live_layers(project, tmp_path):
    import sqlite3
    import zipfile

    ppg, triangle = fresh(project, tmp_path)
    step(ppg, "pa_create", site="S")
    status = step(ppg, "pa_draw", area="1", us="7", tipo="US", points=triangle)
    live = json.loads((ppg.parent / "layers.geojson").read_text())
    assert live["features"][0]["properties"]["us"] == "7" and live["features"][0]["geometry"]["type"] == "Polygon"
    status = step(ppg, "export", what="qgis")
    name = next(n for n in status["documents"] if "qgis" in n)
    with zipfile.ZipFile(ppg.parent / "documents" / name) as z:
        names = z.namelist()
        assert any(n.endswith(".gpkg") for n in names) and any("ortho" in n for n in names), names
        z.extractall(tmp_path / "q")
    with sqlite3.connect(next((tmp_path / "q").rglob("*.gpkg"))) as db:
        assert db.execute("SELECT us_s, area_s FROM unita").fetchall() == [("7", "1")]


def test_lines_points_spot_heights_and_deleting_drawings(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    status = step(ppg, "free_add", kind="line", title="margine", points=triangle[:2])
    status = step(ppg, "free_add", kind="point", title="", points=[triangle[0], triangle[0]])
    status = step(ppg, "spot", points=[triangle[2], triangle[2]])
    kinds = [(d["kind"], d["name"]) for d in status["drawings"]]
    assert kinds[0] == ("line", "margine") and kinds[1][0] == "point" and kinds[2][1].startswith("q ")
    assert abs(status["drawings"][0]["points"][0][0] - triangle[0][0]) < 0.001
    status = step(ppg, "free_remove", id=status["drawings"][0]["id"])
    assert len(status["drawings"]) == 2
    step(ppg, "pa_create", site="S")
    status = step(ppg, "pa_draw", area="1", us="1", tipo="US", points=triangle)
    status = step(ppg, "pa_erase", gid=status["pyarchinit"]["polygons"][0]["gid"])
    assert status["pyarchinit"]["polygons"] == [] and [u["us"] for u in status["pyarchinit"]["units"]] == ["1"]


def test_undo_takes_back_the_last_edit_and_only_that(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    step(ppg, "free_add", kind="line", title="a", points=triangle[:2])
    step(ppg, "free_add", kind="line", title="b", points=triangle[:2])
    status = step(ppg, "undo")
    assert [d["name"] for d in status["drawings"]] == ["a"]
    assert run("run", ppg, "undo")[0] == 2, "once"
    step(ppg, "free_add", kind="line", title="c", points=triangle[:2])
    step(ppg, "dem")
    assert run("run", ppg, "undo")[0] == 2, "a computation is not undone: its files are replaced"


def test_chunks_are_aligned_and_merged_and_photos_switched_off(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    folder = tmp_path / "import"
    import shutil

    folder.mkdir()
    shutil.copy(project / "p.ppg", folder / "other.ppg")
    shutil.copytree(project / "p.ppg.files", folder / "other.ppg.files")
    shutil.copytree(project / "data", folder / "data")
    code, lines = run("run", ppg, "import_project", "--from", folder, stdin='{"source": "other.ppg"}\n')
    keys = [c["key"] for c in lines[-1]["result"]["chunks"]]
    status = step(ppg, "chunk_align", reference=keys[0], method="cameras")
    status = step(ppg, "chunk_merge", label="Uniti")
    assert status["chunks"][-1]["label"] == "Uniti" and status["chunks"][-1]["active"] and status["photos"] == 40
    camera = status["cameras"][0]["key"]
    status = step(ppg, "photo_enable", camera=camera, on=False)
    assert status["cameras"][0]["enabled"] is False


def test_processing_tools_and_the_crop_drawn_on_the_plan(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    step(ppg, "region")
    step(ppg, "relief", method="svf")
    step(ppg, "fill_voids", width=0.5)
    step(ppg, "precision")
    before = next((ppg.parent / "p.ppg.files").rglob("dense*.ply"), None) or next((ppg.parent / "p.ppg.files").rglob("*.ply"))
    plan = run("status", ppg)[1][0]["plan"]
    a, _, c, _, e, f = plan["transform"]
    half = [[c, f], [c + a * plan["width"] / 2, f], [c + a * plan["width"] / 2, f + e * plan["height"]], [c, f + e * plan["height"]]]
    code, lines = run("run", ppg, "crop", stdin=json.dumps({"points": half, "what": "point_cloud"}) + "\n")
    assert code == 0, lines[-3:]


def test_a_plugin_command_describes_its_form():
    code, (found,) = run("plugins")
    if not found:
        pytest.skip("no plugin installed")
    named = [p["name"] for p in found]
    code, (form,) = run("plugin-form", "virtualp" if "virtualp" in named else named[0])
    assert code == 0 and "arguments" in form and "commands" in form
    assert run("plugin-form", "rm")[0] == 2


def test_undo_never_takes_back_an_upload_and_a_refused_edit_keeps_it(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    step(ppg, "free_add", kind="line", title="a", points=triangle[:2])
    assert run("run", ppg, "free_remove", stdin='{"id": "nothing"}\n')[0] == 2
    assert [d["name"] for d in step(ppg, "undo")["drawings"]] == [], "the step was not spent by the refused edit"
    step(ppg, "free_add", kind="line", title="a", points=triangle[:2])
    folder = tmp_path / "more"
    folder.mkdir()
    from PIL import Image

    Image.new("RGB", (64, 48), (0, 128, 0)).save(folder / "green.jpg")
    assert run("add", ppg, folder)[0] == 0
    status = run("status", ppg)[1][0]
    assert status["photos"] == 21 and status["undo"] is False


def test_a_plan_of_the_old_frame_is_not_offered_after_align_or_georeference(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    step(ppg, "detect", type="aruco_4x4_50")
    step(ppg, "import_reference", text=(project / "data" / "gcp.csv").read_text())
    step(ppg, "georef")
    assert run("status", ppg)[1][0]["plan"] is None
    step(ppg, "fill_voids", width=0.5)
    assert run("status", ppg)[1][0]["plan"] is None, "an old DEM is not made current by filling it"
    code, lines = run("run", ppg, "ortho", stdin="{}\n")
    assert code == 2 and "DEM" in lines[-1]["message"]
    status = step(ppg, "batch", steps=["dem", "ortho"], all_chunks=False)
    assert status["plan"] is not None


def test_import_from_the_command_line_keeps_every_chunk_and_takes_any_title(project, tmp_path):
    import shutil

    ppg, triangle = fresh(project, tmp_path)
    source = tmp_path / "w" / "source.ppg"
    shutil.copy(ppg, source)
    shutil.copytree(ppg.parent / "p.ppg.files", source.with_name("source.ppg.files"))
    target = tmp_path / "web" / "project.ppg"
    code, lines = run("import", target, source, "--title", "Tell X 2024/2025")
    assert code == 0, lines[-3:]
    status = lines[-1]["result"]
    assert status["photos"] == 20 and {"dem", "orthomosaic"} <= set(status["products"]) and status["plan"]


def test_the_programs_own_commands_are_listed_described_and_run(project):
    code, (found,) = run("plugins")
    named = [p["name"] for p in found]
    assert any(n.startswith("ppg.") for n in named) and "ppg.run" not in named
    assert not any(n.startswith(("ppg.web", "ppg.plugins", "ppg.assistant")) for n in named)
    for name in (n for n in named if n.startswith("ppg.")):
        assert run("plugin-form", name)[0] == 0, name  # every command can be described
        if name == "ppg.gnss.atx":
            break
    code, (form,) = run("plugin-form", "ppg.dem")
    assert code == 0 and form["commands"] == [] and any(a["name"] == "project" for a in form["arguments"])
    code, lines = run("plugin", project / "p.ppg", stdin=json.dumps({"name": "ppg.info", "args": ["p.ppg"]}) + "\n")
    assert code == 0, lines[-4:]
    assert run("plugin", project / "p.ppg", stdin='{"name": "ppg.run", "args": []}\n')[0] == 2


def test_a_vertex_of_a_unit_or_a_drawing_is_moved(project, tmp_path):
    ppg, triangle = fresh(project, tmp_path)
    moved = [triangle[0], triangle[1], [triangle[2][0] + 0.2, triangle[2][1]]]
    status = step(ppg, "free_add", kind="line", title="a", points=triangle[:2])
    status = step(ppg, "free_reshape", id=status["drawings"][0]["id"], points=moved[1:])
    assert abs(status["drawings"][0]["points"][1][0] - moved[2][0]) < 0.001
    step(ppg, "pa_create", site="S")
    status = step(ppg, "pa_draw", area="1", us="1", tipo="US", points=triangle)
    status = step(ppg, "pa_reshape", gid=status["pyarchinit"]["polygons"][0]["gid"], points=moved)
    (polygon,) = status["pyarchinit"]["polygons"]
    assert any(abs(x - moved[2][0]) < 0.001 for x, _ in polygon["points"])


def test_program_commands_are_a_chosen_list_and_stay_in_the_project(project, tmp_path):
    _, (found,) = run("plugins")
    named = {p["name"] for p in found}
    assert {"ppg.info", "ppg.dem", "ppg.gnss.ppk", "ppg.elevation"} <= named
    for gone in ("ppg.batch", "ppg.append", "ppg.node", "ppg.remote", "ppg.update", "ppg.new", "ppg.import-metashape",
                 "ppg.pyarchinit.publish", "ppg.us-proposal", "ppg.relink", "ppg.thermal-sdk", "ppg.photo3d-job"):
        assert gone not in named, gone
    ppg, _ = fresh(project, tmp_path)
    (ppg.parent / "photos").mkdir(exist_ok=True)
    outside = tmp_path / "original.jpg"
    outside.write_text("keep")
    (ppg.parent / "photos" / "link.jpg").symlink_to(outside)
    for bad in (str(tmp_path / "x.dxf"), "../x.dxf", "~/x.dxf", "--out=/tmp/x.dxf", "photos/link.jpg"):
        code, lines = run("plugin", ppg, stdin=json.dumps({"name": "ppg.info", "args": ["p.ppg", bad]}) + "\n")
        assert code == 2 and "project" in lines[-1]["message"], (bad, lines[-1])
    assert outside.read_text() == "keep"


def middle(ppg):
    """A point in the middle of the plan and the size of half a metre around it."""
    key = run("status", ppg)[1][0]["chunks"][0]["key"]
    plan = step(ppg, "chunk_select", chunk=key)["plan"]
    a, b, c, d, e, f = plan["transform"]
    return c + a * plan["width"] / 2, f + e * plan["height"] / 2


def test_break_lines_drawn_on_the_plan_keep_the_heights_of_the_dem(project, tmp_path):
    import pyarchinit_photogrammetry as pp

    ppg, _ = fresh(project, tmp_path)
    x, y = middle(ppg)
    status = step(ppg, "line_add", kind="breakline", title="piede", points=[[x - 0.2, y], [x + 0.2, y]])
    (line,) = [d for d in status["drawings"] if d["kind"] == "breakline"]
    assert line["name"] == "piede" and len(line["points"]) == 2
    (stored,) = pp.Document.open(ppg).chunk.meta["drawings"]["lines"]
    assert stored["kind"] == "breakline" and all(c[2] is not None for c in stored["coords"])
    z = stored["coords"][0][2]
    status = step(ppg, "free_reshape", id=line["id"], points=[[x - 0.2, y], [x + 0.2, y + 0.1]])
    (stored,) = pp.Document.open(ppg).chunk.meta["drawings"]["lines"]
    assert stored["coords"][0][2] == z and abs(stored["coords"][1][1] - (y + 0.1)) < 1e-6
    step(ppg, "tin", format="dxf", lines=True)
    assert pp.Document.open(ppg).chunk.meta["tin"]["n_lines"] == 1
    status = step(ppg, "free_remove", id=line["id"])
    assert not [d for d in status["drawings"] if d["kind"] == "breakline"]
    code, lines = run("run", ppg, "line_add", stdin=json.dumps(
        {"kind": "boundary", "title": "", "points": [[x, y], [x + 0.1, y]]}) + "\n")
    assert code == 2 and "three" in lines[-1]["message"]


def test_clicks_that_sam_cannot_read_are_refused(tmp_path):
    for labels in ("1", "12", "111"):
        code, lines = run("run", tmp_path / "p.ppg", "sam", stdin=json.dumps(
            {"points": [[0, 0], [0, 0]], "labels": labels, "bounds": [[0, 0], [1, 1]]}) + "\n")
        assert code == 2 and lines[-1]["type"] == "error", (labels, lines)


def disc(ppg, x, y, radius):
    """A white disc painted on the orthomosaic of the project."""
    import numpy as np
    import pyarchinit_photogrammetry as pp
    import rasterio

    with rasterio.open(pp.Document.open(ppg).chunk.orthomosaic_path, "r+") as src:
        rows, columns = np.mgrid[0:src.height, 0:src.width]
        t = src.transform
        inside = (t.c + t.a * (columns + 0.5) - x) ** 2 + (t.f + t.e * (rows + 0.5) - y) ** 2 <= radius ** 2
        for band in range(1, src.count + 1):
            data = src.read(band)
            data[inside] = 255
            src.write(data, band)


def test_sam_outlines_what_is_clicked_and_leaves_the_project_alone(project, tmp_path):
    from pyarchinit_photogrammetry.ai import sam_env

    if not sam_env.available():
        pytest.skip("SAM 2.1 is not installed")
    ppg, _ = fresh(project, tmp_path)
    x, y = middle(ppg)
    disc(ppg, x, y, 0.15)  # something to find: the synthetic ground has no objects of its own
    before = ppg.read_bytes()
    clicks = [[x, y], [x, y]]
    status = step(ppg, "sam", points=clicks, labels="11", bounds=[[x - 0.6, y - 0.6], [x + 0.6, y + 0.6]])
    found = status["sam"]
    assert found["prompts"] == clicks and found["labels"] == "11" and len(found["ring"]) >= 3
    assert all(abs(((px - x) ** 2 + (py - y) ** 2) ** 0.5 - 0.15) < 0.03 for px, py in found["ring"]), found["ring"]
    assert ppg.read_bytes() == before
    step(ppg, "pa_create", site="S")
    pa = step(ppg, "pa_draw", area="1", us="7", tipo="US", points=found["ring"])["pyarchinit"]
    assert [p["us"] for p in pa["polygons"]] == ["7"]


def test_contour_lines_are_given_to_the_plan(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    assert run("status", ppg)[1][0]["contours"] is None
    status = step(ppg, "contours", interval=0.02, format="dxf")
    found = status["contours"]
    assert found["lines"] and {"z", "index", "points"} <= set(found["lines"][0]) and len(found["lines"][0]["points"]) > 1
    assert any(d.startswith("contours_") for d in status["documents"])


def test_the_report_as_a_pdf_of_the_chunk_or_of_all(project, tmp_path):
    ppg, _ = fresh(project, tmp_path)
    status = step(ppg, "report", language="it", format="pdf", title="Saggio A", description="Prova")
    (made,) = [d for d in status["documents"] if d.endswith(".pdf")]
    assert (ppg.parent / "documents" / made).read_bytes().startswith(b"%PDF")
    status = step(ppg, "report", language="en", format="html", chunks="all")
    assert any(d.endswith(".html") for d in status["documents"])
