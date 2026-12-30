# PPG in the browser, phases 2 to 5 - implementation plan

Spec: ../specs/2026-12-30-ppg-in-the-browser-design.md. Approved; executed inline one block after the other,
TDD on engine and server, a commit per block, one review at the end.

1. **Rest of phase 2 + chunks and report:** several chunks; vertical section from a line on the plan (SVG, DXF);
   HTML report; documents to download.
2. **Phase 3:** a plan to draw on (orthomosaic or DEM preview with its georeference); PyArchInit database of the
   project (new SQLite, or one uploaded); US forms; polygons drawn into pyunitastratigrafiche; publishing of
   orthomosaic, DEM and model; Harris matrix of the relations.
3. **Phase 4:** the plugins' commands, for administrators, on a server started with `--plugin-commands`
   (their arguments name files: it is as much as a shell on the project's folder, and is said so).
4. **Phase 5:** the assistant in the browser, running the same commands through tools; key from the server's
   environment. Jarvis (voice).

## Rulings
- PostGIS is not offered from the browser (a URL typed by a user is a connection the server would open).
- Plugin panes are not remade one by one here: their commands are what the web gets in this round.
