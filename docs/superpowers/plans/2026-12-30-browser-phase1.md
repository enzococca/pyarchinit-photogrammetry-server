# PPG in the browser, phase 1 - implementation plan

Spec: ../specs/2026-12-30-ppg-in-the-browser-design.md (approved 2026-12-30). Inline, TDD, one review at the end.

**Goal:** from a browser: new project, photos up, align, dense cloud, mesh, texture, DEM, orthomosaic, with progress
and cancel; results in the 3D and plan views; downloads.

## Constraints
- The client chooses a command id and values; never a path, a module or code. Values checked against the schema.
- Editors run, viewers look. One job per project; one job at a time on the server by default.
- Engine = the installed pyarchinit-photogrammetry (`--python`); server on Linux, Windows, macOS.

## Rulings
- One engine process per job, not per open project: nothing to keep alive, a crash loses one step only.
- Progress by server-sent events instead of WebSocket: one direction is all there is; cancel is a POST.
- The command registry starts in this repo (engine/ppg_web_engine.py); it moves into the program with phase 4.
- Views: the program's own site export, rebuilt after each step, shown by the pages already there.

## Tasks
1. `engine/ppg_web_engine.py` (commands, status, add, run with progress and cancel). Tests on the synthetic trench.
2. Rust `engine.rs` + `jobs.rs`: processes, one per project, events, cancel. Tests with a stand-in engine.
3. API: schema, status, photo upload, run, events, cancel, downloads; roles and CSRF. Tests per role.
4. `ui/` in Leptos: photos, workflow with forms from the schema, progress and log, views and downloads.
5. End to end in a browser on the test photos; the metric checks of the desktop on the result.
6. CI on the three systems (when the repository is on GitHub).
