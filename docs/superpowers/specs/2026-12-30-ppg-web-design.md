# PPG web — progetto (bozza da approvare)

## Scopo
Un server personale su cui gruppi, committenti e colleghi vedono i rilievi di PPG, ognuno con il proprio
accesso. Chiunque lo può installare sul proprio server. Richiesta dell'utente del 30/12 (interfaccia web
"magari in Rust", login, gerarchia degli utenti).

Non è: l'interfaccia desktop rifatta nel browser; un servizio gestito da noi.

## Approcci
| | Come | Pro | Contro |
|---|---|---|---|
| **A (consigliato)** | server Rust (axum) che serve, dietro login, i siti già esportati da PPG (`ppg web build`) | un solo eseguibile, facile da installare; riusa il visualizzatore; niente Python sul server | solo consultazione in fase 1 |
| B | server Python (FastAPI) che usa direttamente `core` | elaborazione più vicina | installazione pesante (tutto lo stack sul server) |
| C | tutto in Rust, anche l'interfaccia (Leptos) | un linguaggio solo | il visualizzatore esistente andrebbe riscritto |

## Fase 1: consultazione (questo progetto)
- `ppg-server`: un eseguibile, dati in una cartella (SQLite + un sito per progetto).
- Ruoli: **amministratore** (utenti e progetti), e per progetto **redattore** (carica e aggiorna il sito,
  invita lettori) e **lettore** (guarda). Senza appartenenza un progetto non si vede e i suoi file non si scaricano.
- Accesso con utente e password (argon2), cookie di sessione, limite ai tentativi. Il primo amministratore
  si crea da riga di comando sul server. Nessuna registrazione libera: gli account li crea l'amministratore.
- Pagine: accesso, elenco dei miei progetti, progetto (il visualizzatore di oggi), gestione utenti e membri.
  HTML generato dal server, poco JavaScript.
- Pubblicare: da PPG, *Pubblica sul mio server* (zip del sito via HTTPS con il token del redattore); oppure
  caricamento dello zip dalla pagina del progetto.
- HTTPS tramite reverse proxy (Caddy: esempio nella guida) o rete locale.
- Test: accessi e permessi per ogni ruolo (compreso il download diretto di un file), zip malevoli
  (percorsi fuori cartella, dimensioni), richieste a intervalli (servono ai COG).

## Fasi successive (progetti separati)
2. Elaborazione: caricamento delle foto e coda di calcolo (`ppg` CLI) sul server.
3. Modifica: disegno di US e marker dal browser.

## Scelte mie, da correggere se serve
- Repository separato `enzococca/pyarchinit-photogrammetry-server`, licenza GPL-2.0-or-later.
- Interfaccia in italiano e inglese.
- Il 19/12 i ruoli web erano stati accantonati: questo progetto li riprende.
