"""The desktop program without a screen, for one project: its plugins' windows described as JSON, and what the
person does in the browser done on them. One request per line on stdin, one answer per line on stdout."""
from __future__ import annotations

import argparse
import base64
import json
import os
import sys
import threading
import traceback
from pathlib import Path

WIDTH = 460  # the width the panes are laid out at
VIEW = "view2d"  # the program's own 2D view, listed with the panes: plugins draw their results on it


def _environment(data: Path, plugins: Path, project: Path) -> None:
    """Set before the program is imported: nothing of the machine's user, everything in the server's folders."""
    os.environ.update(QT_QPA_PLATFORM="offscreen", PPG_RENDERER="software", PPG_NO_UPDATE_CHECK="1",
                      PPG_PLUGINS_DIR=str(plugins), PPG_PLUGINS_ENVIRONMENT="0", PPG_LOG_DIR=str(data / "log"),
                      PYARCHINIT_HOME=str(project.parent / "pyarchinit"), RUSTGIS_CONFIG_DIR=str(data / "rustgis"),
                      # no key of the machine's user
                      PYTHON_KEYRING_BACKEND="keyring.backends.null.Keyring")
    os.environ.setdefault("PPG_LANG", "it")


class Desk:
    def __init__(self, project: Path, data: Path):
        from PySide6.QtCore import QSettings
        from PySide6.QtWidgets import QApplication

        QSettings.setDefaultFormat(QSettings.Format.IniFormat)
        QSettings.setPath(QSettings.Format.IniFormat, QSettings.Scope.UserScope, str(data / "settings"))
        self.app = QApplication.instance() or QApplication([])
        self.app.setQuitOnLastWindowClosed(False)
        self.project = project.resolve()
        self.drawing = None  # (kind, hint, finished, cancelled) asked by a plugin
        self.items: dict[str, object] = {}
        self.count = 0
        # layout items once looked at: PySide makes the wrapper of their widget depend on theirs, and one
        # collected takes away the widget's (the plugin's own reference too)
        self.kept: dict[int, object] = {}
        _confine(self.project.parent)

        import pyarchinit_photogrammetry as ppg
        from pyarchinit_photogrammetry.gui.main_window import MainWindow

        self.ppg = ppg
        if not self.project.exists():
            doc = ppg.Document()
            doc.add_chunk("Chunk 1")
            doc.save(self.project)
        self.window = MainWindow(ppg.Document.open(self.project), autoconnect=False, check_updates=False)
        self.window.request_geometry = self._request_geometry
        self.window.show()
        self.seen = self.project.stat().st_mtime_ns
        self.connect()

    def connect(self) -> None:
        """The window on the project's own PyArchInit database, once there is one."""
        home = self.project.parent / "pyarchinit"
        database = home / "pyarchinit_DB_folder" / "project.sqlite"
        if self.window.pa is not None or not database.is_file():
            return
        from pyarchinit_photogrammetry.pyarchinit.bridge import PyArchInit

        try:
            pa = PyArchInit.connect(str(database), media_root=home)
        except Exception:
            traceback.print_exc()
            return
        self.window.pa = pa
        self.window.pa_pane.set_connection(pa, pa.label)
        self.window._sync_site_with_db(ask=False)

    # ------------------------------------------------------------------ the plan lent to a plugin
    def _request_geometry(self, kind, finished, cancelled=None, hint=""):
        if self.drawing and self.drawing[3]:
            self.drawing[3]()
        self.drawing = None
        # as the window: only with a plan to draw on (the browser's plan is the chunk's, not an elevation's)
        if self.window.ortho_view.tr is None or self.window.drawings_frame is not None:
            if cancelled:
                cancelled()
            return False
        self.drawing = (kind, hint, finished, cancelled)
        return True

    # ------------------------------------------------------------------ the project file
    def reload(self) -> None:
        """The engine works on the same file: what it wrote is shown."""
        self.connect()
        if self.project.exists() and self.project.stat().st_mtime_ns != self.seen and not self.window.runner.busy:
            self.seen = self.project.stat().st_mtime_ns
            self.window.set_document(self.ppg.Document.open(self.project))

    def save(self) -> None:
        if self.window.isWindowModified() and not self.window.runner.busy:
            self.window._save_step()
        if self.project.exists():
            self.seen = self.project.stat().st_mtime_ns

    # ------------------------------------------------------------------ what there is
    def panes(self) -> list:
        from PySide6.QtWidgets import QDockWidget

        found = []
        for dock in self.window.findChildren(QDockWidget):
            if dock.objectName().startswith("pane_plugin_"):
                found.append((dock.objectName(), dock.windowTitle().replace("&", ""), dock))
        return sorted(found, key=lambda f: f[1].lower())

    def actions(self) -> list:
        found = []

        def walk(menu, path):
            for action in menu.actions():
                if action.isSeparator() or not action.isVisible():
                    continue
                title = action.text().replace("&", "")
                if action.menu() is not None:
                    walk(action.menu(), path + [title])
                else:
                    found.append((f"{'/'.join(path)}/{title}", title, "/".join(path), action))

        if self.window.plugin_menu is not None:
            walk(self.window.plugin_menu, [])
        return found

    # ------------------------------------------------------------------ one request
    def do(self, request: dict) -> None:
        op = request.get("op")
        if op == "show":
            return
        if op == "action":
            action = next(a for a in self.actions() if a[0] == request["id"])[3]
            if not action.isEnabled():
                raise ValueError("not available now")
            action.trigger()
            return
        if op == "drawn":
            if not self.drawing:
                raise ValueError("nothing was asked to be drawn")
            (_, _, finished, cancelled), self.drawing = self.drawing, None
            points = request.get("points")
            if points:
                import numpy as np

                finished(np.asarray(points, float)[:, :2])
            elif cancelled:
                cancelled()
            return
        # looked for again among the widgets there are: a wrapper kept since the description may have gone stale
        number = request.get("n")
        widget = next((w for w in self.app.allWidgets() if number and w.property("ppgid") == number), None)
        if widget is None or not widget.isEnabled():
            raise ValueError("that control is not there any more")
        _use(widget, op, request, self.items)

    # ------------------------------------------------------------------ the description
    def state(self, pane: str | None) -> dict:
        from PySide6.QtWidgets import QDialog, QMenu

        self.items.clear()
        panes = self.panes()
        view = None
        if pane == VIEW:
            shown = self.window.ortho_view
            if shown.width() < 900:
                shown.setParent(None)
                shown.resize(1200, 800)
                shown.show()
                shown.fit() if hasattr(shown, "fit") else None
                self.app.processEvents()
            view = self.node(shown, "image", src=_png(shown.grab()), press=True)
        for name, _, dock in panes:
            if name == pane:
                dock.setFloating(True)
                dock.resize(WIDTH, 900)
                dock.show()
                view = self.describe(dock.widget(), top=True)
        dialogs = []
        for top in self.app.topLevelWidgets():
            if isinstance(top, (QDialog, QMenu)) and top.isVisible():
                number = self.node(top, "dialog")["n"]
                dialogs.append({"title": top.windowTitle(), "n": number, "root": self.describe(top, top=True)})
        return {"ok": True, "panes": [{"id": VIEW, "title": "Vista 2D del programma"}] + [{"id": n, "title": t} for n, t, _ in panes],
                "actions": [{"id": i, "title": t, "menu": m} for i, t, m, a in self.actions() if a.isEnabled()],
                "view": view, "dialogs": dialogs, "busy": bool(self.window.runner.busy),
                "draw": {"kind": self.drawing[0], "hint": self.drawing[1]} if self.drawing else None,
                "status": self.window.statusBar().currentMessage()}

    def node(self, widget, kind: str, **more) -> dict:
        number = widget.property("ppgid")
        if not number:
            self.count += 1
            number = self.count
            widget.setProperty("ppgid", number)
        out = {"t": kind, "n": int(number), **more}
        if not widget.isEnabled():
            out["off"] = True
        if widget.toolTip():
            out["tip"] = _plain(widget.toolTip())
        return out

    def describe(self, w, top: bool = False) -> dict | None:
        from PySide6 import QtWidgets as Q

        if w is None or (w.isHidden() and not top):
            return None
        if isinstance(w, Q.QLabel):
            picture = w.pixmap()
            if picture is not None and not picture.isNull():
                return self.node(w, "image", src=_png(w.grab()))
            return self.node(w, "label", text=_plain(w.text())) if w.text() else None
        if isinstance(w, Q.QAbstractButton):
            if isinstance(w, (Q.QCheckBox, Q.QRadioButton)):
                kind = "check" if isinstance(w, Q.QCheckBox) else "radio"
                return self.node(w, kind, text=w.text().replace("&", ""), value=w.isChecked())
            text = w.text().replace("&", "") or _plain(w.toolTip()) or w.accessibleName() or "..."
            extra = {"down": w.isChecked()} if w.isCheckable() else {}
            return self.node(w, "button", text=text, **extra)
        if isinstance(w, Q.QComboBox):
            return self.node(w, "combo", items=[w.itemText(i) for i in range(w.count())], value=w.currentIndex(),
                             text=w.currentText(), editable=w.isEditable())
        if isinstance(w, (Q.QSpinBox, Q.QDoubleSpinBox)):
            return self.node(w, "spin", value=w.value(), min=w.minimum(), max=w.maximum(), step=w.singleStep(),
                             suffix=w.suffix(), prefix=w.prefix(), special=w.specialValueText(),
                             decimals=w.decimals() if isinstance(w, Q.QDoubleSpinBox) else 0)
        if isinstance(w, Q.QAbstractSpinBox):  # dates and times
            return self.node(w, "edit", value=w.text(), hint="")
        if isinstance(w, Q.QLineEdit):
            secret = w.echoMode() != Q.QLineEdit.EchoMode.Normal
            return self.node(w, "edit", value="" if secret else w.text(), hint=w.placeholderText(),
                             readonly=w.isReadOnly(), secret=secret)
        if isinstance(w, (Q.QPlainTextEdit, Q.QTextEdit)):
            return self.node(w, "text", value=w.toPlainText()[-20000:], hint=w.placeholderText(), readonly=w.isReadOnly())
        if isinstance(w, Q.QSlider):
            return self.node(w, "slider", value=w.value(), min=w.minimum(), max=w.maximum())
        if isinstance(w, Q.QProgressBar):
            span = w.maximum() - w.minimum()
            return self.node(w, "progress", value=(w.value() - w.minimum()) / span if span > 0 else None)
        if isinstance(w, Q.QTableWidget):
            return self.table(w)
        if isinstance(w, Q.QTreeWidget):
            return self.tree(w)
        if isinstance(w, Q.QListWidget):
            items = [w.item(i) for i in range(w.count())]
            checks = [_checked(i.checkState()) if i.data(10) is not None else None for i in items]
            return self.node(w, "list", items=[i.text() for i in items], checks=checks,
                             selected=[k for k, i in enumerate(items) if i.isSelected()])
        if isinstance(w, Q.QAbstractItemView):
            model = w.model()
            rows = model.rowCount() if model else 0
            return self.node(w, "list", items=[str(model.index(r, 0).data() or "") for r in range(min(rows, 2000))],
                             checks=[], selected=[i.row() for i in w.selectedIndexes()])
        if isinstance(w, Q.QMenu):
            return self.node(w, "menu", items=[a.text().replace("&", "") for a in w.actions()])
        if isinstance(w, Q.QScrollBar):
            return None
        if isinstance(w, Q.QTabWidget):
            tabs = [self.describe(w.widget(i), top=True) if i == w.currentIndex() else None for i in range(w.count())]
            return self.node(w, "tabs", titles=[w.tabText(i).replace("&", "") for i in range(w.count())],
                             value=w.currentIndex(), c=[tabs[w.currentIndex()]] if w.count() and tabs[w.currentIndex()] else [])
        if isinstance(w, Q.QStackedWidget):
            return self.describe(w.currentWidget(), top=True)
        if isinstance(w, Q.QScrollArea):
            return self.describe(w.widget(), top=True)
        if isinstance(w, Q.QSplitter):
            return self.node(w, "col", c=_some(self.describe(w.widget(i)) for i in range(w.count())))
        if w.layout() is not None:
            inner = self.layout(w.layout())
        else:
            children = sorted((c for c in w.children() if isinstance(c, Q.QWidget) and not c.isWindow()),
                              key=lambda c: (c.y(), c.x()))
            inner = self.node(w, "col", c=_some(self.describe(c) for c in children))
            if not inner["c"] and type(w).paintEvent is not Q.QWidget.paintEvent and type(w) is not Q.QFrame \
                    and w.width() > 8 and w.height() > 8:
                return self.node(w, "image", src=_png(w.grab()), press=True)
        if isinstance(w, Q.QGroupBox):
            extra = {"value": w.isChecked()} if w.isCheckable() else {}
            return self.node(w, "group", title=w.title().replace("&", ""), c=_some([inner]), **extra)
        return inner

    def layout(self, layout) -> dict:
        from PySide6 import QtWidgets as Q
        from shiboken6 import getCppPointer

        def part(item):
            if item is None:
                return None
            self.kept[getCppPointer(item)[0]] = item
            if item.widget() is not None:
                return self.describe(item.widget())
            return self.layout(item.layout()) if item.layout() is not None else None

        if isinstance(layout, Q.QFormLayout):
            rows = []
            for r in range(layout.rowCount()):
                label = part(layout.itemAt(r, Q.QFormLayout.ItemRole.LabelRole))
                field = part(layout.itemAt(r, Q.QFormLayout.ItemRole.FieldRole))
                both = part(layout.itemAt(r, Q.QFormLayout.ItemRole.SpanningRole))
                if both:
                    rows.append(both)
                elif field:
                    rows.append({"t": "field", "c": _some([label, field])})
            return {"t": "col", "c": rows}
        if isinstance(layout, Q.QGridLayout):
            rows: dict[int, list] = {}
            for k in range(layout.count()):
                r, c, _, _ = layout.getItemPosition(k)
                made = part(layout.itemAt(k))
                if made:
                    rows.setdefault(r, []).append((c, made))
            return {"t": "col", "c": [{"t": "row", "c": [m for _, m in sorted(rows[r], key=lambda x: x[0])]}
                                      for r in sorted(rows)]}
        kind = "col"
        if isinstance(layout, Q.QBoxLayout) and layout.direction() in (Q.QBoxLayout.Direction.LeftToRight,
                                                                       Q.QBoxLayout.Direction.RightToLeft):
            kind = "row"
        elif not isinstance(layout, Q.QBoxLayout):
            kind = "row"  # a flow layout of a plugin: side by side, wrapping
        return {"t": kind, "c": _some(part(layout.itemAt(k)) for k in range(layout.count()))}

    def table(self, w) -> dict:
        columns = [c for c in range(w.columnCount()) if not w.isColumnHidden(c)]
        headers = [w.horizontalHeaderItem(c).text() if w.horizontalHeaderItem(c) else str(c + 1) for c in columns]
        rows, at = [], []
        for r in range(min(w.rowCount(), 500)):
            if w.isRowHidden(r):
                continue
            cells = []
            for c in columns:
                inside = w.cellWidget(r, c)
                if inside is not None:
                    cells.append({"w": self.describe(inside, top=True)})
                    continue
                item = w.item(r, c)
                cell = {"text": item.text() if item else ""}
                if item and item.data(10) is not None:  # Qt.CheckStateRole
                    cell["check"] = _checked(item.checkState())
                if item and item.flags() & _flag("ItemIsEditable") and w.editTriggers().value:
                    cell["edit"] = True
                cells.append(cell)
            rows.append(cells)
            at.append(r)
        return self.node(w, "table", headers=headers, rows=rows, at=at, columns=columns,
                         selected=sorted({i.row() for i in w.selectedIndexes()}))

    def tree(self, w) -> dict:
        def item(i, path):
            self.items[f"{w.property('ppgid')}:{path}"] = i
            out = {"id": path, "text": [i.text(c) for c in range(w.columnCount())], "selected": i.isSelected(),
                   "c": [item(i.child(k), f"{path}.{k}") for k in range(i.childCount()) if not i.child(k).isHidden()]}
            if i.data(0, 10) is not None:
                out["check"] = _checked(i.checkState(0))
            return out

        out = self.node(w, "tree", headers=[] if w.isHeaderHidden() else
                        [w.headerItem().text(c) for c in range(w.columnCount())])
        out["rows"] = [item(w.topLevelItem(k), str(k)) for k in range(w.topLevelItemCount())
                       if not w.topLevelItem(k).isHidden()]
        return out


def _some(made) -> list:
    return [m for m in made if m and not (m["t"] in ("col", "row") and not m.get("c"))]


def _plain(text: str) -> str:
    from PySide6.QtGui import QTextDocumentFragment

    return QTextDocumentFragment.fromHtml(text).toPlainText() if "<" in text else text


def _png(pixmap) -> str:
    from PySide6.QtCore import QBuffer, QByteArray, Qt

    if pixmap.width() > 1600:
        pixmap = pixmap.scaledToWidth(1600, Qt.TransformationMode.SmoothTransformation)
    data = QByteArray()
    buffer = QBuffer(data)
    buffer.open(QBuffer.OpenModeFlag.WriteOnly)
    pixmap.save(buffer, "PNG")
    return "data:image/png;base64," + base64.b64encode(bytes(data)).decode()


def _checked(state) -> bool:
    from PySide6.QtCore import Qt

    return state == Qt.CheckState.Checked


def _flag(name: str):
    from PySide6.QtCore import Qt

    return getattr(Qt.ItemFlag, name)


def _use(w, op: str, request: dict, items: dict) -> None:
    """What the person did on a control, done on it as the mouse and the keyboard would."""
    from PySide6 import QtWidgets as Q
    from PySide6.QtCore import QPoint, Qt

    value = request.get("v")
    check = Qt.CheckState.Checked if value else Qt.CheckState.Unchecked
    if op == "close" and isinstance(w, (Q.QDialog, Q.QMenu)):
        w.reject() if isinstance(w, Q.QDialog) else w.close()
    elif op == "click" and isinstance(w, Q.QAbstractButton):
        w.click()
    elif op == "set" and isinstance(w, (Q.QCheckBox, Q.QRadioButton)):
        if w.isChecked() != bool(value):
            w.click()
    elif op == "set" and isinstance(w, Q.QGroupBox):
        w.setChecked(bool(value))
    elif op == "set" and isinstance(w, Q.QComboBox):
        if isinstance(value, str) and w.isEditable():
            w.setEditText(value)
            w.lineEdit().editingFinished.emit()
        else:
            w.setCurrentIndex(int(value))
            w.activated.emit(int(value))
            w.textActivated.emit(w.currentText())
    elif op == "set" and isinstance(w, (Q.QSpinBox, Q.QDoubleSpinBox)):
        w.setValue(int(value) if isinstance(w, Q.QSpinBox) else float(value))
        w.editingFinished.emit()
    elif op == "set" and isinstance(w, Q.QLineEdit) and not w.isReadOnly():
        w.setText(str(value))
        w.textEdited.emit(str(value))
        w.editingFinished.emit()
    elif op == "set" and isinstance(w, (Q.QPlainTextEdit, Q.QTextEdit)) and not w.isReadOnly():
        w.setPlainText(str(value))
    elif op == "set" and isinstance(w, Q.QSlider):
        w.setValue(int(value))
        w.sliderReleased.emit()
    elif op == "set" and isinstance(w, Q.QTabWidget):
        w.setCurrentIndex(int(value))
    elif op == "row" and isinstance(w, Q.QAbstractItemView):
        row = int(request["row"])
        if isinstance(w, Q.QTreeWidget):
            item = items.get(f"{w.property('ppgid')}:{request['row_id']}")
            w.setCurrentItem(item)
            index = w.indexFromItem(item)
        else:
            index = w.model().index(row, 0)
            if isinstance(w, Q.QTableWidget):
                w.selectRow(row)
            else:
                w.setCurrentIndex(index)
        w.clicked.emit(index)
        if isinstance(w, Q.QTableWidget):
            w.cellClicked.emit(row, 0)
        elif isinstance(w, Q.QListWidget):
            w.itemClicked.emit(w.item(row))
        elif isinstance(w, Q.QTreeWidget):
            w.itemClicked.emit(w.itemFromIndex(index), 0)
        if request.get("double"):
            w.doubleClicked.emit(index)
            w.activated.emit(index)
            if isinstance(w, Q.QTableWidget):
                w.cellDoubleClicked.emit(row, 0)
            elif isinstance(w, Q.QListWidget):
                w.itemDoubleClicked.emit(w.item(row))
            elif isinstance(w, Q.QTreeWidget):
                w.itemDoubleClicked.emit(w.itemFromIndex(index), 0)
    elif op == "cell" and isinstance(w, Q.QTableWidget):
        item = w.item(int(request["row"]), int(request["col"]))
        if item is None:
            raise ValueError("no such cell")
        if isinstance(value, bool):
            item.setCheckState(check)
        elif item.flags() & _flag("ItemIsEditable"):
            item.setText(str(value))
    elif op == "cell" and isinstance(w, Q.QListWidget):
        w.item(int(request["row"])).setCheckState(check)
    elif op == "cell" and isinstance(w, Q.QTreeWidget):
        items[f"{w.property('ppgid')}:{request['row_id']}"].setCheckState(0, check)
    elif op == "menu" and isinstance(w, Q.QMenu):
        w.actions()[int(value)].trigger()
        w.close()
    elif op == "press":
        from PySide6.QtTest import QTest

        at = QPoint(int(float(request["x"]) * w.width()), int(float(request["y"]) * w.height()))
        QTest.mouseClick(w, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, at)
    else:
        raise ValueError("that control cannot do this")


def _confine(root: Path) -> None:
    """The choosers of files show the project's folder and nothing else; links are not opened on the server."""
    from PySide6 import QtWidgets as Q
    from PySide6.QtCore import Qt
    from PySide6.QtGui import QDesktopServices

    def inside(path: Path) -> bool:
        return path.resolve().is_relative_to(root)

    def files() -> list[str]:
        return sorted(p.relative_to(root).as_posix() for p in root.rglob("*")
                      if p.is_file() and not any(x.startswith(".") for x in p.relative_to(root).parts))[:2000]

    def folders() -> list[str]:
        return ["."] + sorted(p.relative_to(root).as_posix() for p in root.rglob("*")
                              if p.is_dir() and not any(x.startswith(".") for x in p.relative_to(root).parts))[:500]

    def choose(parent, title, listed, several=False, name=None) -> list[str]:
        dialog = Q.QDialog(parent)
        dialog.setWindowTitle(title or "File")
        layout = Q.QVBoxLayout(dialog)
        layout.addWidget(Q.QLabel(title or "File"))
        shown = Q.QListWidget()
        shown.addItems(listed)
        if several:
            shown.setSelectionMode(Q.QAbstractItemView.SelectionMode.MultiSelection)
        layout.addWidget(shown)
        typed = Q.QLineEdit(name or "")
        if name is not None:
            layout.addWidget(Q.QLabel("Nome del file"))
            layout.addWidget(typed)
            shown.itemClicked.connect(lambda item: typed.setText(item.text()))
        row = Q.QHBoxLayout()
        ok, cancel = Q.QPushButton("OK"), Q.QPushButton("Annulla")
        ok.clicked.connect(dialog.accept)
        cancel.clicked.connect(dialog.reject)
        row.addWidget(ok)
        row.addWidget(cancel)
        layout.addLayout(row)
        if not dialog.exec():
            return []
        picked = [typed.text()] if name is not None else [i.text() for i in shown.selectedItems()]
        return [str(root / p) for p in picked if p and inside(root / p)]

    def one(made):
        return (made[0] if made else "", "")

    Q.QFileDialog.getOpenFileName = staticmethod(lambda parent=None, caption="", *a, **k: one(choose(parent, caption, files())))
    Q.QFileDialog.getOpenFileNames = staticmethod(
        lambda parent=None, caption="", *a, **k: (choose(parent, caption, files(), several=True), ""))
    Q.QFileDialog.getSaveFileName = staticmethod(
        lambda parent=None, caption="", dir="", *a, **k: one(choose(parent, caption, files(), name=Path(dir).name)))
    Q.QFileDialog.getExistingDirectory = staticmethod(
        lambda parent=None, caption="", *a, **k: one(choose(parent, caption, folders()))[0])

    def refused(dialog):
        return 0  # a chooser built by hand: nothing of the server is shown

    Q.QFileDialog.exec = refused
    QDesktopServices.openUrl = staticmethod(lambda url: False)
    del Qt


def main(argv) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("project", type=Path)
    parser.add_argument("--plugins", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    given = parser.parse_args(argv)
    out = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)  # C libraries print on file 1 too
    sys.stdout = sys.stderr
    given.data.mkdir(parents=True, exist_ok=True)
    _environment(given.data.resolve(), given.plugins.resolve(), given.project.resolve())

    from PySide6.QtCore import QObject, QTimer, Signal

    desk = Desk(given.project, given.data.resolve())

    class Reader(QObject):
        line = Signal(str)

    reader = Reader()

    def answer(pane, problem):
        try:
            desk.save()
            state = desk.state(pane) if not problem else {"ok": False, "message": problem}
        except Exception as error:
            traceback.print_exc()
            state = {"ok": False, "message": str(error) or type(error).__name__}
        out.write(json.dumps(state) + "\n")
        out.flush()

    def handle(line):
        if not line:
            os._exit(0)  # the server is gone, or done with us: no question about saving
        problem, pane = [], None

        def act():
            try:
                desk.do(request)
            except (StopIteration, KeyError, ValueError, TypeError, IndexError) as error:
                problem.append(str(error) or "not there")
            except Exception as error:
                traceback.print_exc()
                problem.append(str(error) or type(error).__name__)

        try:
            request = json.loads(line)
            pane = request.get("pane")
            desk.reload()
        except Exception as error:
            traceback.print_exc()
            answer(None, str(error))
            return
        # the action may open a dialog that waits: the answer is made by a timer, which runs in its loop too
        QTimer.singleShot(0, act)
        QTimer.singleShot(250, lambda: answer(pane, problem[0] if problem else None))

    reader.line.connect(handle)

    def read():
        for line in sys.stdin:
            reader.line.emit(line)
        reader.line.emit("")

    threading.Thread(target=read, daemon=True).start()
    while True:
        desk.app.exec()


if __name__ == "__main__":
    main(sys.argv[1:])
