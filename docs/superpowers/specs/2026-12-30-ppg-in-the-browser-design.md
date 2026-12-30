# PPG nel browser — progetto (bozza da approvare)

## Scopo
Usare tutto PPG, plugin compresi, da un browser. Il server si installa su Linux, Windows o macOS.
Sostituisce il punto "non è l'interfaccia desktop rifatta nel browser" del progetto del server.

## Da dove si parte (misurato il 30/12)
| | |
|---|---|
| Interfaccia Qt | 64.914 righe; 115 voci di menu |
| Finestre di parametri descritte come dati (`ParamDialog.ask`) | 105: diventano moduli web senza rifarle una a una |
| Finestre scritte a mano | 49 classi: da rifare |
| Plugin (25) | la parte Qt sta nei file di finestre e pannelli: da riscrivere o descrivere come dati |
| Motore (`core`, 96 metodi di `Chunk`, `ppg` da riga di comando) | si riusa com'è |

## Approcci
| | | |
|---|---|---|
| A. PPG desktop in streaming | tutto subito | **scartato dall'utente** |
| **B1 (consigliato)** interfaccia in Rust (Leptos) + viste 3D/2D con three.js e OpenLayers già usati dal sito | interfaccia in Rust come chiesto, visualizzatore riusato | due linguaggi nel browser |
| B2 tutto in Rust, viste comprese (wgpu) | un linguaggio | visualizzatore da riscrivere |
| B3 interfaccia in TypeScript | più componenti pronti | non è in Rust |

## Architettura (B1)
    browser (Leptos + three.js/OpenLayers)
       |  HTTPS, WebSocket per avanzamento e registro
    ppg-server (Rust): accessi, ruoli, file, coda dei calcoli
       |  JSON su stdin/stdout
    motore PPG (Python), un processo per progetto aperto: lo stesso core del desktop

- **Registro dei comandi** (nel programma): ogni voce ha nome, menu, parametri e funzione. Il web
  genera menu e moduli da lì; il desktop lo adotta un po' alla volta. Così una funzione nuova arriva
  in tutti e due.
- **Plugin:** registrano comandi e parametri nello stesso registro; i pannelli si descrivono come dati
  (tabelle, pulsanti, moduli). Un plugin non ancora adattato resta solo desktop, e il web lo dice.
- **Ruoli:** un progetto ha un solo scrittore alla volta; il lettore guarda. La console Python nel web
  è disattivata (eseguirebbe codice sul server).

## Fasi (ognuna usabile)
1. **Elaborazione completa:** progetti, caricamento foto, allineamento, nuvola, mesh, texture, DEM,
   ortofoto con avanzamento e annullamento; viste di nuvola, modello e ortofoto; esportazioni principali.
2. Marker e punti di controllo sulle foto, scale, misure, sezioni.
3. Disegno delle US, stratigrafia, PyArchInit.
4. Plugin, uno alla volta, a partire da quelli che l'utente indica.
5. Finestre rimanenti, assistente e Jarvis.

La parità completa è un lavoro lungo; il desktop resta e le due interfacce convivono.

## Fatto della fase 1 quando
Da un browser su un'altra macchina si crea un progetto, si caricano le foto del dato di prova, si arriva
all'ortofoto e al modello, e gli stessi test metrici del desktop passano sul risultato. CI del server su
Linux, Windows e macOS.
