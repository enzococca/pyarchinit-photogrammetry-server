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

## Start

```sh
cargo build --release
./target/release/ppg-server --data /srv/ppg admin yourname   # asks the password
./target/release/ppg-server --data /srv/ppg serve --insecure-cookies   # a local try: http://127.0.0.1:8090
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
photos, detects targets or places markers on the photos, gives coordinates (typed or from CSV) and scale bars,
georeferences, runs alignment, dense cloud, model, texture, DEM and orthomosaic with progress and cancel, looks at
the views (plan and 3D, with distance and area) and downloads the results. One computation runs at a time. Not there
yet: several chunks, stratigraphy (drawing units), PyArchInit, sections, reports, plugins, the assistant.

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
