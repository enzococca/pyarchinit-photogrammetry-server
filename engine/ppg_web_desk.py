"""The desktop program without a screen, for one project: its plugins' windows described as JSON, and what the
person does in the browser done on them. One request per line on stdin, one answer per line on stdout."""
from __future__ import annotations

import argparse
import base64
import json
import os
import sys
import threading
import time
import traceback
from pathlib import Path

WIDTH = 460  # the width the panes are laid out at
VIEW = "view2d"  # the program's own 2D view, listed with the panes: plugins draw their results on it
MENUS = ("Modifica", "Flusso di lavoro", "Strumenti", "PyArchInit")
# installing, connecting elsewhere, demo data in the user's home, scripts run by themselves
KEPT_OUT = ("Plugin...", "Connetti", "database demo", "Automazione",
            "Rimuovi SAM", "Installa / aggiorna", "DJI Thermal SDK",  # the environments of the machine's user
            "Apri l'assistente", "Pannello ")  # panes the page does not draw


def _environment(data: Path, plugins: Path, project: Path, assistant: bool, lang: str) -> None:
    """Set before the program is imported: nothing of the machine's user, everything in the server's folders."""
    os.environ.update(QT_QPA_PLATFORM="offscreen", PPG_RENDERER="software", PPG_NO_UPDATE_CHECK="1",
                      PPG_PLUGINS_DIR=str(plugins), PPG_PLUGINS_ENVIRONMENT="0", PPG_LOG_DIR=str(data / "log"),
                      PYARCHINIT_HOME=str(project.parent / "pyarchinit"), RUSTGIS_CONFIG_DIR=str(data / "rustgis"))
    os.environ["PPG_LANG"] = lang
    # the server's own keys are not the plugins'; with the assistant on, its own are (environment or keychain)
    kept = ("ANTHROPIC_API_KEY", "OPENAI_API_KEY") if assistant else ()
    if not assistant:
        os.environ["PYTHON_KEYRING_BACKEND"] = "keyring.backends.null.Keyring"
    for name in [n for n in os.environ if any(w in n.upper() for w in ("API_KEY", "TOKEN", "SECRET", "PASSWORD"))]:
        if name not in kept:
            del os.environ[name]


class Voice:
    """Jarvis's ears and mouth in the browser: what its microphone would hear comes with the requests, what it says
    goes back with the answers. It stands for both devices of :class:`..gui.jarvis_live.LiveSession`."""

    MOST = 24000 * 2 * 30  # half a minute of speech waiting to be fetched
    SILENT = 15  # seconds without the page: Jarvis is stopped

    def __init__(self):
        self.feed, self.out, self.cleared, self.heard = None, bytearray(), False, 0.0

    def microphone(self):
        voice = self

        class Microphone:
            def start(self, feed):
                voice.feed, voice.heard = feed, time.monotonic()

            def stop(self):
                voice.feed = None

        return Microphone()

    def speaker(self):
        voice = self

        class Speaker:
            def start(self):
                voice.out.clear()

            def play(self, pcm):
                voice.out += pcm
                del voice.out[:max(0, len(voice.out) - voice.MOST)]

            def clear(self):
                voice.out.clear()
                voice.cleared = True

            def stop(self):
                self.clear()

        return Speaker()

    def exchange(self, heard: str) -> dict:
        self.heard = time.monotonic()
        if self.feed and heard:
            self.feed(base64.b64decode(heard))
        said, cleared = bytes(self.out), self.cleared
        self.out.clear()
        self.cleared = False
        return {"audio": base64.b64encode(said).decode(), "clear": cleared}


class Desk:
    def __init__(self, project: Path, data: Path, console: bool = False, assistant: bool = False, lang: str = "it"):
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
        _confine(self.project)
        # pages a plugin opens in a browser: in the person's, not on this machine
        self.pages: list[str] = []
        _to_the_browser(self.pages)

        import pyarchinit_photogrammetry as ppg
        from pyarchinit_photogrammetry.gui.main_window import MainWindow
        from pyarchinit_photogrammetry.plugins.api import Context

        self.ppg = ppg
        # the plugins' settings and data in the server's data folder, not beside the plugins
        made, kept = Context.__init__, data.parent / "+plugins"  # no project can have this name

        def context(this, name, folder, *args, **kwargs):
            made(this, name, kept / name, *args, **kwargs)

        Context.__init__ = context
        # what the file holds is what this program last read or wrote: anything else was written by the engine
        self.seen = None
        write = ppg.Document.save

        def save(doc, *args, **kwargs):
            out = write(doc, *args, **kwargs)
            if doc.path and Path(doc.path).resolve() == self.project:
                self.seen = self.project.stat().st_mtime_ns
            return out

        ppg.Document.save = save
        if not self.project.exists():
            doc = ppg.Document()
            doc.add_chunk("Chunk 1")
            doc.save(self.project)
        opened = self.project.stat().st_mtime_ns
        # the program's words in the language asked, as far as this version of it has them
        from pyarchinit_photogrammetry.gui import i18n

        if lang not in i18n.LANGUAGES:
            i18n.set_current("en")
        i18n.install(self.app)
        self.words = i18n
        self.window = MainWindow(ppg.Document.open(self.project), autoconnect=False, check_updates=False)
        self.window.request_geometry = self._request_geometry
        # panes of the program itself, each only when the server gives it
        self.own = ([("console", i18n.tr("Console Python"), self.window.console)] if console else []) + (
            [("assistant", i18n.tr("Assistente"), self.window.assistant)] if assistant else [])
        self.voice = Voice()
        jarvis = self.window.assistant.jarvis
        if assistant:
            from pyarchinit_photogrammetry.gui.jarvis_live import LiveSession

            jarvis.make_session = lambda run_tool: LiveSession(
                run_tool, source=self.voice.microphone(), sink=self.voice.speaker(), permission=lambda _, then: then(True))
        else:
            jarvis.hide()
        self.window.show()
        self.seen = opened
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
        if not self.project.exists() or self.window.runner.busy:
            return
        written = self.project.stat().st_mtime_ns
        if written != self.seen:
            doc = self.ppg.Document.open(self.project)  # one that cannot be read is left as it is
            self.window.set_document(doc)
            self.window.setWindowModified(False)
            self.seen = written

    def save(self) -> None:
        """What a plugin changed, unless someone else wrote the file meanwhile: theirs is then read at the next
        request."""
        # the console changes the project without telling the window
        if self.window.runner.busy or not (self.window.isWindowModified() or self.window.doc.unsaved()):
            return
        if self.project.exists() and self.project.stat().st_mtime_ns != self.seen:
            return
        if self.window._save_step():
            self.window.setWindowModified(False)

    # ------------------------------------------------------------------ Jarvis
    def talking(self) -> bool:
        return bool(self.window.assistant.jarvis.active)

    def hush(self) -> None:
        """A page closed or gone: nobody is left to hear."""
        if self.talking() and time.monotonic() - self.voice.heard > Voice.SILENT:
            self.window.assistant.jarvis.stop()

    # ------------------------------------------------------------------ what there is
    def panes(self) -> list:
        """(id, title, dock or None, widget): the program's own that are on, then the plugins'."""
        from PySide6.QtWidgets import QDockWidget

        found = []
        for dock in self.window.findChildren(QDockWidget):
            if dock.objectName().startswith("pane_plugin_"):
                found.append((dock.objectName(), dock.windowTitle().replace("&", ""), dock, dock.widget()))
        # a plugin with commands and no pane of its own is listed with its commands
        docked = {f[0].removeprefix("pane_plugin_").rsplit("_", 1)[0] for f in found} | {f[0].removeprefix("pane_plugin_") for f in found}
        titles = {i.title: i.name for i in self.window.plugins.plugins if i.active}
        for menu in sorted({m for _, _, m, _ in self.actions() if m and m.split("/")[0] not in self.menu_names()}):
            if menu in titles and titles[menu] not in docked:
                found.append((f"commands:{menu}", menu, None, None))
        return [(i, t, None, w) for i, t, w in self.own] + sorted(found, key=lambda f: f[1].lower())

    def menu_names(self) -> set:
        """MENUS as they read in the program's language; the catalog's keys carry the mnemonics."""
        if self.words.current() == "it":
            return set(MENUS)
        return {v.replace("&", "") for k, v in self.words.catalog().items() if k.replace("&", "") in MENUS} | {
            m for m in MENUS if m == "PyArchInit"}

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
        plugins, found[:] = list(found), []
        # the program's own menus; not those of files, of other programs on the server, of the program's set-up
        for action in self.window.menuBar().actions():
            title = action.text().replace("&", "")
            if title in self.menu_names() and action.menu() is not None:
                walk(action.menu(), [title])
        out = KEPT_OUT if any(i == "assistant" for i, _, _ in self.own) else (*KEPT_OUT, "Assistente")
        # matched on the Italian words and on what they read as in the language of the program
        read = {value.replace("&", "") for key, value in self.words.catalog().items() if any(w in key for w in out)}
        own = [a for a in found if not any(w in f"{a[2]}/{a[1]}" for w in out)
               and not {a[1], *a[2].split("/")} & (read if self.words.current() != "it" else set())]
        return plugins + own

    def view2d(self):
        """The program's 2D view, on the screen it does not have."""
        window, shown = self.window, self.window.ortho_view
        if window.width() < 1600:
            window.resize(1700, 1000)
        holder = next((window.tabs.widget(i) for i in range(window.tabs.count())
                       if window.tabs.widget(i) is shown or window.tabs.widget(i).isAncestorOf(shown)), None)
        if holder is not None and window.tabs.currentWidget() is not holder:
            window.tabs.setCurrentWidget(holder)
        self.app.processEvents()
        return shown

    def about(self, title: str) -> str:
        return next((i.description for i in self.window.plugins.plugins if i.title == title), "")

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
        if op == "gesture":
            _gesture(self.view2d(), request)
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
            view = self.node(self.view2d(), "image", src=_png(self.view2d().grab()), gestures=True)
        for name, title, dock, widget in panes:
            if name == pane and widget is None:
                view = {"t": "col", "c": [{"t": "label", "text": self.about(title)}] + [
                    {"t": "button", "text": t, "action": i} for i, t, m, a in self.actions() if m == title and a.isEnabled()]}
            elif name == pane:
                if dock is not None:
                    dock.setFloating(True)
                    dock.resize(WIDTH, 900)
                    dock.show()
                view = self.describe(widget, top=True)
        dialogs = []
        for top in self.app.topLevelWidgets():
            if isinstance(top, (QDialog, QMenu)) and top.isVisible():
                number = self.node(top, "dialog")["n"]
                dialogs.append({"title": top.windowTitle(), "n": number, "root": self.describe(top, top=True)})
        return {"ok": True, "panes": [{"id": VIEW, "title": {"it": "Vista 2D del programma", "ar": "العرض ثنائي الأبعاد للبرنامج"}.get(self.words.current(), "The program's 2D view")}] + [{"id": n, "title": t} for n, t, _, _ in panes],
                "actions": [{"id": i, "title": t, "menu": m} for i, t, m, a in self.actions() if a.isEnabled()],
                "view": view, "dialogs": dialogs, "voice": self.talking(),
                "busy": bool(self.window.runner.busy) or self.talking() or bool(self.window.assistant.busy),
                "open": [self.pages.pop(0) for _ in range(len(self.pages))],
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
            if w is self.window.assistant.jarvis.talk:
                extra["hold"] = True
            return self.node(w, "button", text=text, **extra)
        if isinstance(w, Q.QComboBox):
            return self.node(w, "combo", items=[w.itemText(i) for i in range(w.count())], value=w.currentIndex(),
                             text=w.currentText(), editable=w.isEditable())
        if isinstance(w, (Q.QSpinBox, Q.QDoubleSpinBox)):
            return self.node(w, "spin", value=_finite(w.value()), min=_finite(w.minimum()), max=_finite(w.maximum()),
                             step=_finite(w.singleStep()),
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


def _finite(number):
    """JSON has no infinity."""
    return number if -1e308 < number < 1e308 else (1e308 if number > 0 else -1e308 if number < 0 else 0)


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
    elif op in ("down", "up") and isinstance(w, Q.QAbstractButton):
        (w.pressed if op == "down" else w.released).emit()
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
        if request.get("enter"):
            w.returnPressed.emit()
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


def _gesture(view, request) -> None:
    """A movement of the mouse, or a key, on the 2D view and what lies over it."""
    from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
    from PySide6.QtGui import QMouseEvent
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication

    kind = request["kind"]
    if kind == "key":
        name = {"Escape": "Escape", "Enter": "Return", "Backspace": "Backspace", "Delete": "Delete"}.get(request["key"])
        if name is None:
            raise ValueError("that key is not sent")
        QTest.keyClick(view, getattr(Qt.Key, f"Key_{name}"))
        return
    if kind not in ("click", "double", "right", "drag", "wheel"):
        raise ValueError("no such movement")

    def at(x, y):
        return QPoint(int(min(max(float(x), 0), 1) * (view.width() - 1)), int(min(max(float(y), 0), 1) * (view.height() - 1)))

    start = at(request["x"], request["y"])
    target = view.childAt(start) or view.viewport()
    there = lambda p: QPointF(target.mapFrom(view, p))  # noqa: E731
    everywhere = lambda p: QPointF(view.mapToGlobal(p))  # noqa: E731
    modifiers = Qt.KeyboardModifier.ShiftModifier if request.get("shift") else Qt.KeyboardModifier.NoModifier

    def send(what, point, button, held):
        QApplication.sendEvent(target, QMouseEvent(what, there(point), everywhere(point), button, held, modifiers))

    none, left = Qt.MouseButton.NoButton, Qt.MouseButton.LeftButton
    if kind == "wheel":
        from PySide6.QtGui import QWheelEvent

        QApplication.sendEvent(target, QWheelEvent(there(start), everywhere(start), QPoint(), QPoint(0, int(request["delta"])),
                                                   none, modifiers, Qt.ScrollPhase.NoScrollPhase, False))
    elif kind == "right":
        from PySide6.QtGui import QContextMenuEvent

        right = Qt.MouseButton.RightButton
        send(QEvent.Type.MouseButtonPress, start, right, right)
        send(QEvent.Type.MouseButtonRelease, start, right, none)
        QApplication.postEvent(target, QContextMenuEvent(QContextMenuEvent.Reason.Mouse, there(start).toPoint(),
                                                         everywhere(start).toPoint()))
    else:
        send(QEvent.Type.MouseMove, start, none, none)
        send(QEvent.Type.MouseButtonDblClick if kind == "double" else QEvent.Type.MouseButtonPress, start, left, left)
        end = at(request["x2"], request["y2"]) if kind == "drag" else start
        if kind == "drag":
            for k in (0.25, 0.5, 0.75, 1.0):
                send(QEvent.Type.MouseMove, start + (end - start) * k, none, left)
        send(QEvent.Type.MouseButtonRelease, end, left, none)


def _to_the_browser(pages: list) -> None:
    import webbrowser

    from PySide6.QtGui import QDesktopServices

    def open_(url, *args, **kwargs) -> bool:
        text = url if isinstance(url, str) else url.toString()
        if text.startswith(("http://", "https://")):
            pages.append(text)
            return True
        return False

    webbrowser.open = webbrowser.open_new = webbrowser.open_new_tab = open_
    QDesktopServices.openUrl = staticmethod(open_)


def _confine(project: Path) -> None:
    """The choosers of files show the project's folder and nothing else; links are not opened on the server.
    The photos of an imported project are links: they can be read, never written through."""
    from PySide6 import QtWidgets as Q

    root = project.parent
    own = (project.name, project.name + ".files")

    def under(typed: str) -> Path | None:
        path = Path(os.path.normpath(root / typed))
        return path if path != root and path.is_relative_to(root) else None

    def writable(path: Path) -> bool:
        steps = path.relative_to(root).parts
        return steps[0] not in own and not any(root.joinpath(*steps[:k]).is_symlink() for k in range(1, len(steps) + 1))

    def walk(folders: bool) -> list[str]:
        found = []
        for p in root.rglob("*"):
            parts = p.relative_to(root).parts
            if (p.is_dir() if folders else p.is_file()) and parts[0] != project.name and not any(x.startswith(".") for x in parts):
                found.append("/".join(parts))
        return sorted(found)[:2000]

    def files() -> list[str]:
        return walk(False)

    def folders() -> list[str]:
        return ["."] + walk(True)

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
        if name is None:
            picked = [under(i.text()) if i.text() != "." else root for i in shown.selectedItems()]
            return [str(p) for p in picked if p]
        path = under(typed.text()) if typed.text() else None
        if path is None or not writable(path):
            return []
        if path.exists():
            yes, no = Q.QMessageBox.StandardButton.Yes, Q.QMessageBox.StandardButton.No
            if Q.QMessageBox.question(parent, "File", f"{typed.text()} esiste già. Sostituirlo?", yes | no, no) != yes:
                return []
        return [str(path)]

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


def main(argv) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("project", type=Path)
    parser.add_argument("--plugins", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--console", action="store_true")
    parser.add_argument("--assistant", action="store_true")
    parser.add_argument("--lang", choices=["it", "en", "ar"], default="it")
    given = parser.parse_args(argv)
    out = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)  # C libraries print on file 1 too
    sys.stdout = sys.stderr
    given.data.mkdir(parents=True, exist_ok=True)
    _environment(given.data.resolve(), given.plugins.resolve(), given.project.resolve(), given.assistant, given.lang)

    from PySide6.QtCore import QObject, QTimer, Signal

    desk = Desk(given.project, given.data.resolve(), given.console, given.assistant, given.lang)

    class Reader(QObject):
        line = Signal(str)

    reader = Reader()

    def answer(pane, problem):
        try:
            desk.save()
            state = desk.state(pane) if not problem else {"ok": False, "message": problem}
            line = json.dumps(state, allow_nan=False)
        except Exception as error:
            traceback.print_exc()
            line = json.dumps({"ok": False, "message": str(error) or type(error).__name__})
        out.write(line + "\n")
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
            if request.get("op") == "voice":  # sound, many times a second: nothing else is looked at
                said = desk.voice.exchange(request.get("audio") or "")
                out.write(json.dumps({"ok": True, "on": desk.talking(), **said}) + "\n")
                out.flush()
                return
            desk.reload()
        except Exception as error:
            traceback.print_exc()
            answer(None, str(error))
            return
        # the action may open a dialog that waits: the answer is made by a timer, which runs in its loop too
        QTimer.singleShot(0, act)
        QTimer.singleShot(250, lambda: answer(pane, problem[0] if problem else None))

    reader.line.connect(handle)
    quiet = QTimer()
    quiet.timeout.connect(desk.hush)
    quiet.start(2000)

    def read():
        for line in sys.stdin:
            reader.line.emit(line)
        reader.line.emit("")

    threading.Thread(target=read, daemon=True).start()
    while True:
        desk.app.exec()


if __name__ == "__main__":
    main(sys.argv[1:])
