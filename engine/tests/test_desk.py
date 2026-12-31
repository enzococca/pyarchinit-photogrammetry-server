"""The desktop program without a screen, telling the browser what a plugin's windows show."""
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

import pytest

DESK = Path(__file__).parent.parent / "ppg_web_desk.py"

PLUGIN = '''
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (QCheckBox, QComboBox, QFileDialog, QFormLayout, QLabel, QLineEdit, QMessageBox,
                               QPushButton, QSpinBox, QTableWidget, QTableWidgetItem, QWidget)
from pyarchinit_photogrammetry.plugins.api import Plugin


class Fake(Plugin):
    title = "Finto"

    def activate(self, context):
        pane = QWidget()
        form = QFormLayout(pane)
        name, kind, count, sure = QLineEdit(), QComboBox(), QSpinBox(), QCheckBox("Sicuro")
        kind.addItems(["uno", "due"])
        said = QLabel("niente")
        table = QTableWidget(1, 2)
        table.setHorizontalHeaderLabels(["a", "b"])
        table.setItem(0, 0, QTableWidgetItem("x"))
        table.setItem(0, 1, QTableWidgetItem("y"))

        def go():
            said.setText(f"{name.text()} {kind.currentText()} {count.value()} {sure.isChecked()}")
            context.app.document.chunk.meta["fake"] = said.text()
            context.mark_modified()

        def choose():
            path, _ = QFileDialog.getOpenFileName(pane, "Scegli", "/etc")
            said.setText(Path(path).name if path else "annullato")

        def ask():
            yes = QMessageBox.question(pane, "Domanda", "Procedo?")
            said.setText("si" if yes == QMessageBox.StandardButton.Yes else "no")

        def draw():
            context.request_point(lambda xy: said.setText(f"{xy[0][0]:.1f} {xy[0][1]:.1f}"), hint="Un punto")

        form.addRow("Nome", name)
        form.addRow("Tipo", kind)
        form.addRow("Quanti", count)
        form.addRow(sure)
        for text, function in (("Vai", go), ("File", choose), ("Chiedi", ask), ("Disegna", draw)):
            button = QPushButton(text)
            button.clicked.connect(function)
            form.addRow(button)
        site = QPushButton("Banca dati")
        site.clicked.connect(lambda: said.setText(f"collegato {context.window.pa is not None}"))
        form.addRow(site)
        form.addRow(said)
        form.addRow(table)
        context.add_pane(pane, "Pannello finto")
        context.add_action("Saluta", lambda: said.setText("ciao"))
'''


def install(folder: Path) -> None:
    home = folder / "fake"
    info = home / "fake_plugin-1.0.dist-info"
    info.mkdir(parents=True)
    (home / "fake_plugin.py").write_text(PLUGIN)
    (info / "METADATA").write_text("Metadata-Version: 2.1\nName: fake-plugin\nVersion: 1.0\n")
    (info / "entry_points.txt").write_text("[pyarchinit_photogrammetry.plugins]\nfake = fake_plugin:Fake\n")


class Desk:
    def __init__(self, tmp: Path, plugins: Path, project: Path):
        self.process = subprocess.Popen(
            [sys.executable, str(DESK), str(project), "--plugins", str(plugins), "--data", str(tmp / "desk")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=(tmp / "desk.log").open("w"), text=True)
        self.watch = threading.Timer(240, self.process.kill)
        self.watch.start()

    def ask(self, op, **more):
        self.process.stdin.write(json.dumps({"op": op, **more}) + "\n")
        self.process.stdin.flush()
        answer = json.loads(self.process.stdout.readline())
        assert answer["ok"], answer
        return answer

    def close(self):
        self.watch.cancel()
        self.process.stdin.close()
        self.process.wait(30)


def nodes(node):
    yield node
    for key in ("c", "tabs"):
        for child in node.get(key) or []:
            yield from nodes(child)


def find(tree, t, text=None):
    return next(n for n in nodes(tree) if n.get("t") == t and (text is None or n.get("text") == text))


def labels(tree):
    return [n["text"] for n in nodes(tree) if n.get("t") == "label"]


@pytest.fixture()
def desk(tmp_path):
    install(tmp_path / "plugins")
    (tmp_path / "work").mkdir()
    (tmp_path / "work" / "punti.csv").write_text("1,2,3\n")
    made = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg")
    yield made, tmp_path / "work" / "p.ppg"
    made.close()


def test_a_pane_is_described_used_and_the_project_saved(desk):
    import pyarchinit_photogrammetry as ppg

    d, project = desk
    start = d.ask("show")
    pane = next(p for p in start["panes"] if p["title"] == "Pannello finto")
    assert any(a["title"] == "Saluta" for a in start["actions"])
    view = d.ask("show", pane=pane["id"])["view"]
    assert "Nome" in labels(view) and find(view, "combo")["items"] == ["uno", "due"]
    assert find(view, "table")["headers"] == ["a", "b"] and find(view, "table")["rows"][0][1]["text"] == "y"
    d.ask("set", pane=pane["id"], n=find(view, "edit")["n"], v="Ada")
    d.ask("set", pane=pane["id"], n=find(view, "combo")["n"], v=1)
    d.ask("set", pane=pane["id"], n=find(view, "spin")["n"], v=4)
    d.ask("set", pane=pane["id"], n=find(view, "check")["n"], v=True)
    after = d.ask("click", pane=pane["id"], n=find(view, "button", "Vai")["n"])
    assert "Ada due 4 True" in labels(after["view"])
    assert ppg.Document.open(project).chunk.meta["fake"] == "Ada due 4 True"
    greet = next(a for a in start["actions"] if a["title"] == "Saluta")
    assert "ciao" in labels(d.ask("action", pane=pane["id"], id=greet["id"])["view"])


def test_questions_files_and_drawing_reach_the_person(desk):
    d, project = desk
    pane = next(p for p in d.ask("show")["panes"] if p["title"] == "Pannello finto")["id"]
    view = d.ask("show", pane=pane)["view"]
    asked = d.ask("click", pane=pane, n=find(view, "button", "Chiedi")["n"])
    (dialog,) = asked["dialogs"]
    assert "Procedo?" in labels(dialog["root"])
    yes = next(n for n in nodes(dialog["root"]) if n.get("t") == "button" and n["text"].lstrip("&") in ("Yes", "Sì"))
    done = d.ask("click", pane=pane, n=yes["n"])
    assert done["dialogs"] == [] and "si" in labels(done["view"])

    # a file is chosen among those of the project, whatever folder the plugin asked for
    chooser = d.ask("click", pane=pane, n=find(view, "button", "File")["n"])["dialogs"][0]["root"]
    listed = find(chooser, "list")
    assert "punti.csv" in listed["items"] and not any("passwd" in i for i in listed["items"])
    d.ask("row", pane=pane, n=listed["n"], row=listed["items"].index("punti.csv"))
    ok = find(chooser, "button", "OK")
    assert "punti.csv" in labels(d.ask("click", pane=pane, n=ok["n"])["view"])

    wanted = d.ask("click", pane=pane, n=find(view, "button", "Disegna")["n"])["draw"]
    assert wanted is None or wanted["kind"] == "point"  # nothing to draw on in an empty project: then refused
    if wanted:
        done = d.ask("drawn", pane=pane, points=[[1.5, 2.5]])
        assert "1.5 2.5" in labels(done["view"])


def test_what_is_not_there_is_refused(desk):
    d, _ = desk
    d.process.stdin.write(json.dumps({"op": "click", "n": 99999}) + "\n")
    d.process.stdin.flush()
    answer = json.loads(d.process.stdout.readline())
    assert not answer["ok"]
    assert d.ask("show")["panes"]


def test_the_window_is_on_the_database_of_the_project(desk):
    d, project = desk
    pane = next(p for p in d.ask("show")["panes"] if p["title"] == "Pannello finto")["id"]
    button = find(d.ask("show", pane=pane)["view"], "button", "Banca dati")["n"]
    assert "collegato False" in labels(d.ask("click", pane=pane, n=button)["view"])
    engine = DESK.with_name("ppg_web_engine.py")
    done = subprocess.run([sys.executable, str(engine), "run", str(project), "pa_create"],
                          input=json.dumps({"site": "Saggio"}) + "\n", capture_output=True, text=True, timeout=200)
    assert done.returncode == 0, done.stdout
    assert "collegato True" in labels(d.ask("click", pane=pane, n=button)["view"])


def test_the_2d_view_of_the_program_is_a_picture(desk):
    d, _ = desk
    assert d.ask("show")["panes"][0]["id"] == "view2d"
    view = d.ask("show", pane="view2d")["view"]
    assert view["t"] == "image" and view["src"].startswith("data:image/png;base64,") and view["press"]
