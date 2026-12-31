# The plugin windows in the browser

Goal: all 25 plugins usable from the browser with the windows they have on the desktop.

## Approach

The desktop program runs without a screen (`QT_QPA_PLATFORM=offscreen`), one process per open project, with
the server's plugins. The browser shows a description of each pane (layout and controls) and sends back what
the person does. Rejected: rewriting 25 panes in Rust (thousands of lines that drift from the plugins).

- A spike showed all 25 activate headless; their panes are standard Qt controls.
- Dialogs, message boxes and menus are described the same way; custom painted widgets travel as pictures.
- Drawing on the plan (`request_point/line/polygon`) is asked to the browser, which draws on its own plan.
- The project file is shared with the engine: reloaded when it changed, saved after each request.
  One computation at a time per project, as everywhere.

## Safety

A pane can write files, install components and use the network: whoever uses it has about the power of the
person at the desktop on that machine. So:

- off unless the server is started with `--desktop-panes DIR` (the plugin folder of the server);
- administrators only;
- file choosers show the project folder only; they never write over the project, never through a link, and ask
  before replacing a file;
- no system keychain and no keys or tokens of the server's environment; the program's preferences and the
  plugins' data are in the server's data folder (one for all projects).

This is not a sandbox: a path typed in a text field is not checked, the plugins run as the server's user, a
plugin that opens its own preferences gets that user's, and what the program downloads for itself (SAM and
other environments) is in that user's application folder.

## Not covered

3D and 2D views of the desktop (the browser has its own), drag and drop, interaction inside charts.
