# Parity with the desktop program (2026-12-30)

Menus and panels as listed by the program itself (2.6.2). With `--plugin-commands` an administrator also has
a chosen list of 120 `ppg` commands and every plugin command as a form (not offered: batch files, append,
imports that replace the project, the account's PyArchInit, workers and remotes, updates; arguments may name
only places inside the project): what the table lists as missing in the interface
(elevations, prints, pottery, GNSS, multispectral, thermal, satellite, masks, SAM) can be run that way where the
command line offers it, with files added to the project. Those forms were generated and not tried one by one. **web** = in the browser, **part** = some of it,
**no** = not yet.

| Desktop menu | In the browser | Missing |
|---|---|---|
| File: projects | part: new project, import of .ppg / .psx / WebODM from the server's folder | upload of a project from the user's computer, import of scans, 3D models, 3D drawings, QField changes, Photo3D |
| File: export | part: LAS, PLY, OBJ, GLB, DEM, orthomosaic, cameras, references, HTML report, contours, TIN, QGIS package | 3D Tiles, I3S, flyover video, Metashape, WebODM, Excel, PDF report, web site publishing, QField, IFC, clipped exports, plugin exporters |
| Edit | part: undo of the last edit by hand | more steps back, redo, undo of computations |
| Workflow: photos and chunks | part: add photos, add / select / remove chunk | folders, video, 360 photos, relinking |
| Workflow: markers and reference | part: detect, place, coordinates, CSV, scale bars, georeference, optimise | refine, stakes, scale bar CSV, orient a local system, printable sheets |
| Workflow: alignment checks | part: precision estimate | field check, match graph, residuals, calibration |
| Workflow: region, elevations, clipping | part: region around the tie points, crop of cloud and model with a polygon | other regions, elevations, wall path, confidence, lasso, cut planes |
| Workflow: several chunks | part: align (markers, points, cameras), merge | common points, ties, merge of models, options |
| Workflow: build | web: align to orthomosaic, batch on one or all chunks | rebuild out of date, versions |
| Tools: photos and masks | part: masks from the model, colour calibration, photos switched on and off | masks drawn or from images / SAM |
| Tools: drawing | part: unit polygons, section, lines, polygons, points, spot heights, break lines (kept as the desktop keeps them, used by the TIN), SAM by clicking on the plan, delete, moving vertices | SAM on a box or on the whole area, snap, layers of the free drawing, classify drawings |
| Tools: orthomosaic, DEM, terrain | part: contours, TIN, volume, relief, void filling | patches, colour chart, normal map, slope, aspect, relief, raster calculator, void filling, coregistration |
| Tools: cloud and model | part: automatic classification, cleaning | manual classes, classifier, scan colours, plan slices |
| Tools: archaeology | no | units from Extended Matrix, phases, unit proxies, pottery profile |
| Tools: water, GNSS, multispectral, thermal, satellite | no | all |
| Tools: assistant, automation | part: read-only assistant | actions, Python scripts, network nodes, terminal |
| PyArchInit | part: SQLite (new or uploaded), US forms, relations, matrix, publish orthomosaic / DEM / model / units | PostgreSQL, config.cfg, all US fields, UT forms, spot heights |
| QGIS / RustGIS | part: GeoPackage package, live GeoJSON of the units (one way) | two-way live link, styles project, elevation |
| View: panels | part: workspace, reference, layers, PyArchInit, photos, log; resizable | sections, console, multispectral, thermal, GNSS, web, water, wall path |
| Plugins | with `--desktop-panes`, for administrators: the panes, menu commands and dialogs of the plugins as on the desktop (25 activate, 20 panes, 118 commands), drawing asked on the plan, the program's 2D view as a picture; also a form for each command | 3D view of the desktop; most functions of the panes not tried one by one. With `--desktop-console` the Python console, with `--desktop-assistant` the assistant with actions (one question tried with Claude) and Jarvis with the browser's microphone (connection tried, not a spoken exchange), both at the bottom beside photos and log. The 2D view takes the mouse (elevation drawing and selection not tried one by one), the program's menus are among the commands, Ctrl+K searches them; plugins without a pane are listed with their commands. Documents (SVG, HTML, text, pictures) open in the page and contour lines are drawn on the plan |
| Help | part: documentation links in the guides | diagnostics, updates |
