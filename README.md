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
