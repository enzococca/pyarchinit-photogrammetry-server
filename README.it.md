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

## Installazione

1. Scarica l'installatore per il tuo sistema dalla [pagina delle release](https://github.com/enzococca/pyarchinit-photogrammetry-server/releases):
   * macOS (Apple Silicon), `.dmg`: trascina **PPG Server** in Applicazioni;
   * Windows 10/11 (x86_64), `-setup.exe`: non è firmato, SmartScreen avvisa (*Ulteriori informazioni > Esegui comunque*);
   * Debian/Ubuntu (x86_64), `.deb`: `sudo apt install ./ppg-server_*_amd64.deb`.

   Oppure compilalo con [Rust](https://rustup.rs): `cargo build --release`.
2. Avvia **PPG Server** (su Linux, `ppg-server` da terminale). Si apre nel browser la **configurazione guidata**:
   lingua, amministratore e password, come accedervi (solo questo computer, rete locale con https, dominio con
   certificato automatico, dietro un proxy), installazione di PPG, plugin, opzioni.
3. Premi *Salva e avvia*. Le volte dopo parte direttamente; per cambiare: `ppg-server setup`
(su macOS `"/Applications/PPG Server.app/Contents/MacOS/ppg-server" setup`).

La pagina di configurazione si apre solo sul computer stesso, con un codice monouso. Su un server senza schermo:
`ssh -L 8090:127.0.0.1:8090 utente@server` e apri l'indirizzo che il programma stampa. Il `.deb` installa le librerie di
sistema che servono; con un binario compilato da te serve anche `apt install libsqlite3-mod-spatialite libegl1 libgl1
libgomp1`. Su Linux, per la porta 443 senza essere root: `sudo setcap cap_net_bind_service=+ep "$(command -v ppg-server)"`.

I dati stanno nella cartella dell'utente (`ppg-server` in *Application Support*, *AppData* o `~/.local/share`):
è quella da salvare nei backup.

### A mano

```sh
ppg-server --data /srv/ppg admin tuonome     # chiede la password
ppg-server --data /srv/ppg serve --insecure-cookies   # prova in locale: http://127.0.0.1:8090
```

In rete locale senza https: `serve --listen 0.0.0.0:8090 --insecure-cookies` (le password viaggiano in chiaro).
Su internet va messo dietro https; con [Caddy](https://caddyserver.com) la configurazione è tutta qui:

```
rilievi.example.org {
    reverse_proxy 127.0.0.1:8090
}
```

Con un altro proxy conserva l'intestazione `Host` e consenti richieste grandi.

## Elaborare le foto nel browser

Il server calcola con [pyarchinit-photogrammetry](https://github.com/enzococca/pyarchinit-photogrammetry)
installato sulla stessa macchina: indica il suo Python con `serve --python /percorso/python`. In un progetto il
redattore aggiunge le foto, rileva i target o posiziona i marker, dà coordinate e barre di scala, georeferenzia,
lancia allineamento, nuvola densa, modello, texture, DEM e ortofoto con avanzamento e annullamento, tiene più chunk,
guarda le viste, disegna US e sezioni sulla pianta, compila le schede in un database PyArchInit (nuovo o caricato),
vede il matrix di Harris, vi pubblica ortofoto, DEM e modello, scrive il report e scarica i risultati. Si esegue un
calcolo alla volta.

Due cose sono spente finché non le accendi:

* `serve --desktop-panes CARTELLA`: gli amministratori hanno le finestre dei plugin, le stesse del desktop, dal programma eseguito senza schermo con i plugin installati in `CARTELLA` (copiali da un'installazione di PPG). Un pannello può scrivere file, installare componenti e usare la rete: chi lo usa può fare più o meno quello che farebbe una persona davanti a quella macchina. Non è un ambiente isolato.
* Con questo, `--desktop-console` aggiunge la console Python (qualsiasi codice, con l'utente del server) e `--desktop-assistant` l'assistente che agisce sul progetto (con le chiavi del server, che allora possono leggere anche i plugin). Con l'assistente c'è anche Jarvis, quello a voce, col microfono del browser (serve https o la stessa macchina).
* `serve --plugin-commands`: gli amministratori eseguono i comandi `ppg` di un elenco scelto e quelli dei plugin, ciascuno come modulo. Gli argomenti
  nominano file del server: dallo solo a chi potrebbe comunque usare quella macchina.
* `serve --assistant claude|openai|local`: i redattori interrogano l'assistente sul progetto; legge soltanto. La
  chiave viene dall'ambiente del server (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`); domande e dati letti vanno a quel
  servizio.

I pannelli si ridimensionano trascinando i divisori. L'elaborazione batch esegue i passi scelti su un chunk o su
tutti; `serve --import-folder CARTELLA` permette agli amministratori di importare i progetti PPG, Metashape e WebODM
trovati lì; *QGIS / RustGIS* prepara il pacchetto GeoPackage e dà l'indirizzo del livello dal vivo delle US disegnate
(in un solo verso).

`ppg-server --data DIR import SIGLA progetto.ppg --python ...` porta un progetto PPG esistente nel web (i suoi
file vengono copiati, le foto collegate e solo lette).

Cosa c'è e cosa manca nel browser, menu per menu: [docs/parity.md](docs/parity.md).

L'interfaccia è in `ui/` (Rust, Leptos). I file compilati sono in `ui/dist`; per ricompilarli:
`rustup target add wasm32-unknown-unknown`, `cargo install trunk --version 0.21.14`, `cd ui && trunk build --release`.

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
