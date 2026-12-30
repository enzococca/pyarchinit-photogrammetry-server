# Parity with the desktop program (2026-12-30)

Menus and panels as listed by the program itself (2.6.2). **web** = in the browser, **part** = some of it,
**no** = not yet.

| Desktop menu | In the browser | Missing |
|---|---|---|
| File: projects | part: new project, import of .ppg / .psx / WebODM from the server's folder | upload of a project from the user's computer, import of scans, 3D models, 3D drawings, QField changes, Photo3D |
| File: export | part: LAS, PLY, OBJ, GLB, DEM, orthomosaic, cameras, references, HTML report, contours, TIN, QGIS package | 3D Tiles, I3S, flyover video, Metashape, WebODM, Excel, PDF report, web site publishing, QField, IFC, clipped exports, plugin exporters |
| Edit | no | undo, redo |
| Workflow: photos and chunks | part: add photos, add / select / remove chunk | folders, video, 360 photos, relinking |
| Workflow: markers and reference | part: detect, place, coordinates, CSV, scale bars, georeference, optimise | refine, stakes, scale bar CSV, orient a local system, printable sheets |
| Workflow: alignment checks | no | field check, precision, match graph, residuals, calibration |
| Workflow: region, elevations, clipping | no | region, elevations, wall path, confidence, lasso, cut planes |
| Workflow: several chunks | no | common points, align, ties, merge |
| Workflow: build | web: align to orthomosaic, batch on one or all chunks | rebuild out of date, versions |
| Tools: photos and masks | no | masks, photo colour calibration |
| Tools: drawing | part: unit polygons, section | SAM, break lines, free drawing, snap, edit and delete, measure, spot heights, classify drawings |
| Tools: orthomosaic, DEM, terrain | part: contours, TIN, volume | patches, colour chart, normal map, slope, aspect, relief, raster calculator, void filling, coregistration |
| Tools: cloud and model | part: automatic classification, cleaning | manual classes, classifier, scan colours, plan slices |
| Tools: archaeology | no | units from Extended Matrix, phases, unit proxies, pottery profile |
| Tools: water, GNSS, multispectral, thermal, satellite | no | all |
| Tools: assistant, automation | part: read-only assistant | actions, Python scripts, network nodes, terminal |
| PyArchInit | part: SQLite (new or uploaded), US forms, relations, matrix, publish orthomosaic / DEM / model / units | PostgreSQL, config.cfg, all US fields, UT forms, spot heights |
| QGIS / RustGIS | part: GeoPackage package, live GeoJSON of the units (one way) | two-way live link, styles project, elevation |
| View: panels | part: workspace, reference, layers, PyArchInit, photos, log; resizable | sections, console, multispectral, thermal, GNSS, web, water, wall path |
| Plugins | part: their command lines (administrators) | their windows and panes (25 plugins) |
| Help | part: documentation links in the guides | diagnostics, updates |
