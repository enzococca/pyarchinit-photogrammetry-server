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
import os
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDoubleSpinBox, QFileDialog, QFormLayout, QLabel, QLineEdit, QMessageBox,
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

        def pick_and_save():
            path, _ = QFileDialog.getSaveFileName(pane, "Salva", "x.csv")
            if path:
                Path(path).write_text("nuovo")
            said.setText(Path(path).name if path else "annullato")

        def where():
            said.setText(f"{context.data_dir} {os.environ.get('ROBOFLOW_API_KEY')}")

        endless = QDoubleSpinBox()
        endless.setRange(float("-inf"), float("inf"))
        form.addRow("Senza limiti", endless)
        for text, function in (("Salva file", pick_and_save), ("Dove", where)):
            button = QPushButton(text)
            button.clicked.connect(function)
            form.addRow(button)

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
    def __init__(self, tmp: Path, plugins: Path, project: Path, *more):
        self.process = subprocess.Popen(
            [sys.executable, str(DESK), str(project), "--plugins", str(plugins), "--data", str(tmp / "desk"), *more],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=(tmp / "desk.log").open("w"), text=True,
            env={**os.environ, "ROBOFLOW_API_KEY": "of-the-server"})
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
    d.ask("set", pane=pane["id"], n=next(n for n in nodes(view) if n.get("t") == "spin" and n["max"] < 1000)["n"], v=4)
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
    assert view["t"] == "image" and view["src"].startswith("data:image/png;base64,") and view["gestures"]


def opened(d):
    pane = next(p for p in d.ask("show")["panes"] if p["title"] == "Pannello finto")["id"]
    view = d.ask("show", pane=pane)["view"]
    return pane, lambda text: d.ask("click", pane=pane, n=find(view, "button", text)["n"])


def test_files_linked_into_the_project_can_be_chosen_and_it_is_not_overwritten(desk, tmp_path):
    d, project = desk
    (tmp_path / "outside.csv").write_text("originale")
    (project.parent / "legato.csv").symlink_to(tmp_path / "outside.csv")
    (project.parent / "vecchio.csv").write_text("vecchio")
    pane, click = opened(d)

    def choose(button, name, typed=False):
        root = click(button)["dialogs"][0]["root"]
        listed = find(root, "list")
        assert project.name not in listed["items"]
        if typed:
            d.ask("set", pane=pane, n=find(root, "edit")["n"], v=name)
        else:
            d.ask("row", pane=pane, n=listed["n"], row=listed["items"].index(name))
        return d.ask("click", pane=pane, n=find(root, "button", "OK")["n"])

    assert "legato.csv" in labels(choose("File", "legato.csv")["view"])
    # writing: never through a link, never on the project, and over another file only if confirmed
    for name in ("legato.csv", project.name, "p.ppg.files/x.csv", "../fuori.csv"):
        assert "annullato" in labels(choose("Salva file", name, typed=True)["view"]), name
    assert (tmp_path / "outside.csv").read_text() == "originale"
    asked = choose("Salva file", "vecchio.csv", typed=True)
    (dialog,) = asked["dialogs"]
    no = [n for n in nodes(dialog["root"]) if n.get("t") == "button"][-1]
    assert "annullato" in labels(d.ask("click", pane=pane, n=no["n"])["view"])
    assert (project.parent / "vecchio.csv").read_text() == "vecchio"


def test_a_project_that_cannot_be_read_is_not_written_over(desk):
    d, project = desk
    pane, click = opened(d)
    click("Vai")
    after = project.stat().st_mtime_ns
    d.ask("show", pane=pane)
    assert project.stat().st_mtime_ns == after  # looking does not write
    project.write_text("not a project")
    d.process.stdin.write(json.dumps({"op": "show", "pane": pane}) + "\n")
    d.process.stdin.flush()
    assert not json.loads(d.process.stdout.readline())["ok"]
    assert project.read_text() == "not a project"


def test_nothing_of_the_machine_reaches_a_plugin_and_endless_numbers_do_not_break(desk, tmp_path):
    d, _ = desk
    pane, click = opened(d)
    said = next(x for x in labels(click("Dove")["view"]) if "None" in x or "of-the-server" in x)
    assert said == f"{tmp_path.resolve() / '+plugins' / 'fake'} None", said


def test_the_python_console_and_the_assistant_only_when_the_server_gives_them(tmp_path):
    (tmp_path / "plugins").mkdir()
    (tmp_path / "work").mkdir()
    plain = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg")
    try:
        assert {p["id"] for p in plain.ask("show")["panes"]} == {"view2d"}
        for pane in ("console", "assistant"):
            assert plain.ask("show", pane=pane)["view"] is None
    finally:
        plain.close()
    d = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg", "--console", "--assistant")
    try:
        assert {"console", "assistant"} <= {p["id"] for p in d.ask("show")["panes"]}
        view = d.ask("show", pane="console")["view"]
        line = next(n for n in nodes(view) if n.get("t") == "edit")
        after = d.ask("set", pane="console", n=line["n"], v="print(6 * 7)", enter=True)["view"]
        assert any("\n42" in n.get("value", "") for n in nodes(after) if n.get("t") == "text"), after
        assert next(n for n in nodes(after) if n.get("t") == "edit")["value"] == ""
        said = json.dumps(d.ask("show", pane="assistant")["view"])
        assert "Jarvis" in said  # with the browser's microphone and loudspeaker
    finally:
        d.close()


def test_the_2d_view_takes_the_mouse_and_the_menus_of_the_program_are_there(desk):
    d, _ = desk
    start = d.ask("show", pane="view2d")
    view = start["view"]
    assert view["gestures"]
    menus = {a["menu"].split("/")[0] for a in start["actions"]}
    assert {"Flusso di lavoro", "Strumenti"} <= menus and not {"File", "Aiuto", "QGIS"} & menus
    assert not any("Plugin..." == a["title"] or "database demo" in a["title"] or "Automazione" in a["menu"] for a in start["actions"])
    for gesture in ({"kind": "click", "x": 0.5, "y": 0.5}, {"kind": "double", "x": 0.5, "y": 0.5},
                    {"kind": "drag", "x": 0.3, "y": 0.3, "x2": 0.6, "y2": 0.6}, {"kind": "wheel", "x": 0.5, "y": 0.5, "delta": 120},
                    {"kind": "key", "key": "Escape"}):
        assert d.ask("gesture", pane="view2d", **gesture)["view"]["t"] == "image", gesture
    d.process.stdin.write(json.dumps({"op": "gesture", "pane": "view2d", "kind": "explode", "x": 0, "y": 0}) + "\n")
    d.process.stdin.flush()
    assert not json.loads(d.process.stdout.readline())["ok"]


def test_the_voice_of_the_browser_has_nothing_to_do_while_jarvis_is_off(desk):
    d, _ = desk
    answer = d.ask("voice", audio="AAAAAAAA")
    assert answer["on"] is False and answer["audio"] == ""
    assert d.ask("show")["voice"] is False


def test_a_plugin_without_a_pane_has_one_of_its_commands_and_pages_go_to_the_browser(tmp_path):
    home = tmp_path / "plugins" / "bare"
    info = home / "bare_plugin-1.0.dist-info"
    info.mkdir(parents=True)
    (home / "bare_plugin.py").write_text(
        "import webbrowser\nfrom pyarchinit_photogrammetry.plugins.api import Plugin\n\n"
        "class Bare(Plugin):\n    title = 'Senza pannello'\n\n    def activate(self, context):\n"
        "        context.add_action('Apri la pagina', lambda: webbrowser.open('http://127.0.0.1:1234/x.html#a'))\n")
    (info / "METADATA").write_text("Metadata-Version: 2.1\nName: bare-plugin\nVersion: 1.0\n")
    (info / "entry_points.txt").write_text("[pyarchinit_photogrammetry.plugins]\nbare = bare_plugin:Bare\n")
    (tmp_path / "work").mkdir()
    d = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg")
    try:
        pane = next(p for p in d.ask("show")["panes"] if p["title"] == "Senza pannello")["id"]
        button = find(d.ask("show", pane=pane)["view"], "button", "Apri la pagina")
        answer = d.ask("action", pane=pane, id=button["action"])
        assert answer["open"] == ["http://127.0.0.1:1234/x.html#a"]
        assert d.ask("show", pane=pane)["open"] == []  # said once
    finally:
        d.close()


def test_what_the_console_changes_is_saved(tmp_path):
    import pyarchinit_photogrammetry as ppg

    (tmp_path / "plugins").mkdir()
    (tmp_path / "work").mkdir()
    d = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg", "--console")
    try:
        line = next(n for n in nodes(d.ask("show", pane="console")["view"]) if n.get("t") == "edit")
        d.ask("set", pane="console", n=line["n"], v="chunk.label = 'Dalla console'", enter=True)
        assert ppg.Document.open(tmp_path / "work" / "p.ppg").chunk.label == "Dalla console"
    finally:
        d.close()


def test_what_is_kept_out_stays_out_in_every_language(tmp_path):
    (tmp_path / "plugins").mkdir()
    (tmp_path / "work").mkdir()
    for lang, tools, gone in (("it", "Strumenti", ("Connetti", "database demo", "Rimuovi SAM", "Installa / aggiorna")),
                              ("en", "Tools", ("Connect", "demo database", "Remove SAM", "Install / update"))):
        d = Desk(tmp_path, tmp_path / "plugins", tmp_path / "work" / "p.ppg", "--lang", lang)
        try:
            actions = d.ask("show")["actions"]
            titles = " | ".join(f"{a['menu']}/{a['title']}" for a in actions)
            assert tools in titles, (lang, titles[:300])
            for word in gone:
                assert word.lower() not in titles.lower(), (lang, word)
        finally:
            d.close()
