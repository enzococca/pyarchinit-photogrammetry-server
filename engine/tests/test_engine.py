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
    ids = [c["id"] for c in commands]
    assert ids == ["align", "dense", "mesh", "texture", "dem", "ortho"]
    quality = commands[0]["params"][0]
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
