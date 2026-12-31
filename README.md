# ppg-server

*[Italiano](README.it.md)*

PPG web: the surveys [pyarchinit-photogrammetry](https://github.com/enzococca/pyarchinit-photogrammetry) exports
(`ppg web build`), on your own server, behind a login.

| Role | May |
|---|---|
| Administrator | make users and projects, everything an editor does |
| Editor (of a project) | upload its site, add and remove viewers |
| Viewer (of a project) | look |

Who is not a member of a project does not see it and cannot download its files. There is no self-registration.

## Install

1. Download the installer for your system from the [releases page](https://github.com/enzococca/pyarchinit-photogrammetry-server/releases):
   * macOS (Apple Silicon), `.dmg`: drag **PPG Server** to Applications;
   * Windows 10/11 (x86_64), `-setup.exe`: not signed, SmartScreen warns (*More info > Run anyway*);
   * Debian/Ubuntu (x86_64), `.deb`: `sudo apt install ./ppg-server_*_amd64.deb`.

   Or build it with [Rust](https://rustup.rs): `cargo build --release`.
2. Start **PPG Server** (on Linux, `ppg-server` in a terminal). The **guided set-up** opens in the browser: language
   (Italian, English, Arabic), administrator and password, how it is reached (this computer only, the local network
   with https, a domain with an automatic certificate, behind a proxy), installing PPG, plugins, options.
3. Press *Save and start*. Later starts go straight to work; to change the answers: `ppg-server setup`
(on macOS `"/Applications/PPG Server.app/Contents/MacOS/ppg-server" setup`).

The set-up page opens on the machine itself only, with a one-time code. On a server without a screen:
`ssh -L 8090:127.0.0.1:8090 you@server` and open the address the program prints. The `.deb` installs the system libraries it
needs; with a binary you built, also `apt install libsqlite3-mod-spatialite libegl1 libgl1 libgomp1`. On Linux, for
port 443 without being root: `sudo setcap cap_net_bind_service=+ep "$(command -v ppg-server)"`.

The data are in the user's folder (`ppg-server` in *Application Support*, *AppData* or `~/.local/share`): that is
what to back up.

### By hand

```sh
ppg-server --data /srv/ppg admin yourname    # asks the password
ppg-server --data /srv/ppg serve --insecure-cookies   # a local try: http://127.0.0.1:8090
```

On a local network without https: `serve --listen 0.0.0.0:8090 --insecure-cookies` (passwords travel in clear).
On the internet put it behind https; with [Caddy](https://caddyserver.com) the whole configuration is:

```
surveys.example.org {
    reverse_proxy 127.0.0.1:8090
}
```

Behind another proxy keep the `Host` header and allow large request bodies.

## Process photos in the browser

The server computes with [pyarchinit-photogrammetry](https://github.com/enzococca/pyarchinit-photogrammetry)
installed on the same machine: give its Python with `serve --python /path/to/python`. In a project an editor adds
photos, detects targets or places markers, gives coordinates and scale bars, georeferences, runs alignment, dense
cloud, model, texture, DEM and orthomosaic with progress and cancel, keeps several chunks, looks at the views,
draws stratigraphic units and sections on the plan, fills their forms in a PyArchInit database (new or uploaded),
sees the Harris matrix, publishes orthomosaic, DEM and model into it, writes the report and downloads the results.
One computation runs at a time.

Two things are off until you turn them on:

* `serve --desktop-panes DIR`: administrators get the plugins' windows, the same as on the desktop, from the program run without a screen with the plugins installed in `DIR` (copy them from a PPG installation). A pane can write files, install components and use the network: whoever uses it can do about what a person at that machine could. Not a sandbox.
* With it, `--desktop-console` adds the Python console (any code, as the server's user) and `--desktop-assistant` the assistant that acts on the project (with the server's keys, which plugins can then read too). With the assistant comes Jarvis, the spoken one, with the browser's microphone (https or the same machine).
* `serve --plugin-commands`: administrators run the `ppg` commands of a chosen list and the plugins' commands, each as a form. Their arguments name files
  of the server, so give it only to people who could use that machine anyway.
* `serve --assistant claude|openai|local`: editors ask the assistant about the project; it only reads. The key comes
  from the server's environment (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`); questions and what it reads go to that service.

Panels are resized by dragging their dividers. Batch processing runs the chosen steps on one chunk or all;
`serve --import-folder DIR` lets administrators import the PPG, Metashape and WebODM projects found there; *QGIS /
RustGIS* makes the GeoPackage package and gives the address of the live layer of the drawn units (one way).

`ppg-server --data DIR import SHORTNAME project.ppg --python ...` brings an existing PPG project into the web
(its files are copied, its photos linked and only read).

What the browser has and does not have, menu by menu: [docs/parity.md](docs/parity.md).

The interface is in `ui/` (Rust, Leptos). Its built files are in `ui/dist`; to build them again:
`rustup target add wasm32-unknown-unknown`, `cargo install trunk --version 0.21.14`, `cd ui && trunk build --release`.

## Publish a survey

In PPG: `ppg web build project.ppg site`, zip the folder `site`, and upload the zip in the project's page. From a
script, with the personal token of *My account*:

```sh
curl -X PUT -H "Authorization: Bearer $PPG_TOKEN" --data-binary @site.zip https://surveys.example.org/api/projects/SHORTNAME/site
```

A new upload replaces the site. Back up the data folder (database and sites).

## Security

An uploaded site contains scripts: the server confines them to their project's files. Give the editor role only
to people you trust all the same.
