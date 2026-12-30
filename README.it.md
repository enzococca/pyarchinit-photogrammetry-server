# ppg-server

*[English](README.md)*

PPG web: i rilievi che [pyarchinit-photogrammetry](https://github.com/enzococca/pyarchinit-photogrammetry) esporta
(`ppg web build`), sul tuo server, dietro un accesso.

| Ruolo | Può |
|---|---|
| Amministratore | creare utenti e progetti, tutto ciò che fa un redattore |
| Redattore (di un progetto) | caricarne il sito, aggiungere e togliere lettori |
| Lettore (di un progetto) | guardare |

Chi non è membro di un progetto non lo vede e non ne scarica i file. Non c'è registrazione libera.

## Avvio

```sh
cargo build --release
./target/release/ppg-server --data /srv/ppg admin tuonome    # chiede la password
./target/release/ppg-server --data /srv/ppg serve --insecure-cookies   # prova in locale: http://127.0.0.1:8090
```

In rete locale senza https: `serve --listen 0.0.0.0:8090 --insecure-cookies` (le password viaggiano in chiaro).
Su internet va messo dietro https; con [Caddy](https://caddyserver.com) la configurazione è tutta qui:

```
rilievi.example.org {
    reverse_proxy 127.0.0.1:8090
}
```

Con un altro proxy conserva l'intestazione `Host` e consenti richieste grandi.

## Pubblicare un rilievo

In PPG: `ppg web build progetto.ppg sito`, comprimi la cartella `sito` in uno zip e caricalo nella pagina del
progetto. Da uno script, con il token personale di *Il mio account*:

```sh
curl -X PUT -H "Authorization: Bearer $PPG_TOKEN" --data-binary @sito.zip https://rilievi.example.org/api/projects/SIGLA/site
```

Un nuovo caricamento sostituisce il sito. Fai il backup della cartella dati (database e siti).

## Sicurezza

Un sito caricato contiene script: il server li confina ai file del suo progetto. Dai comunque il ruolo di
redattore solo a persone di cui ti fidi.
