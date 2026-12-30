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
    assert (project / "thumbs" / f"{first['key']}.jpg").stat().st_size > 1000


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
