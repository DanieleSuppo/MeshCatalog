# Quickstart — validazione di 007

Protocollo da eseguire dopo l'implementazione. Nessuna prova runtime o misura Windows è attestata dal piano.

## 1. Gate automatizzati su WSL2

Usare Node LTS ≥ 22.12.0, Rust del progetto e fixture generate al test, senza GPU o rete reale. Dalla radice del clone, con dipendenze frontend installate tramite `npm ci`:

```bash
export GIT_BRANCH_NAME=007-smart-preview-v2 SPECIFY_FEATURE_DIRECTORY=specs/007-smart-preview-v2
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
npm test
npm run build
```

Predefinire esito atteso e seed/dati di **26 archetipi**. Usare miniature WebP sintetiche con forme note; modellare dimensioni enormi con metadati/test double ai confini, non archivi scaricati. Eseguire i contatori sulle porte reali dei worker via mock/sentinelle (aperture, `Range`, download, render); non dedurre l'assenza di IO dal solo risultato UI.

| # | Archetipo e risultato prima fissato |
|---|---|
| 01 | BlueDragon: Complete 62,6 MB batte base 82,7 MB. |
| 02 | Diplodocus: Whole 15 MB batte body 20 MB. |
| 03 | Raccolta di basette/parti: la basetta/parte è il soggetto; non escluderla come accessorio. |
| 04 | Kit: foto assemblato batte render vite. |
| 05 | Personaggio: render pulito batte screenshot PFV dei supporti. |
| 06 | Set: tavola comparativa riconoscibile batte vista parziale di un membro. |
| 07 | Preview incorporata pulita e pertinente batte foto di un altro pezzo; alternative nel dettaglio. |
| 08 | Varianti equivalenti: pulita batte supportata più grande. |
| 09 | Token `Whole` contraddetto dal contesto: non vince un file incompleto o di altro soggetto. |
| 10 | Permutazioni di file/batch e ID: stesso soggetto/cover/vista per evidenze equivalenti. |
| 11 | Soggetto lungo: riquadro di profilo previsto batte vista di punta, 0 render. |
| 12 | Dettaglio, margini e ritaglio: non scegliere la vista più piena se tagliata; orientamento leggibile e angoli equivalenti al minimo indice. |
| 13 | Preferita iniziale e ripristino dopo pointer leave; tutte e quattro le zone raggiungibili. |
| 14 | Cartella: stessa vista per stesso sprite in hero/mosaico/campione; scrub dei modelli, tastiera e badge invariati. |
| 15 | Miniatura singola, preferenza mancante/null/frazionaria/fuori range: frame 0; **Singoli File** non prende il render del vicino. |
| 16 | Sprite nuovo o recuperato: preferenza aggiornata solo per la nuova versione; risultato concorrente vecchio scartato. |
| 17 | Rinomina con contenuto verificato e profilo compatibile: riuso senza render per sfuso e archivio, locali e remoti. |
| 18 | Omonimo sostituito (anche archivio e segnaposto di versione cambiata): 0 vecchie miniature dopo il rilevamento, incluso durante un batch in corso. |
| 19 | WebP mancante/corrotto/incompatibile, forma DB incoerente o cache temporaneamente bloccata: alternativa o segnaposto, niente blocco o riacquisizione. Ripristino su cache riparata; ID mai riusato per byte diversi. |
| 20 | Catalogo v12 popolato/offline: migrazione e analisi a lotti, pausa/stop/ripresa senza reimportazione, WAL/FTS, tag/override e dati intatti. |
| 21 | Guida non rappresentativa + alternativa valida in cache + soggetto automatico oltre soglia: alternativa; dettaglio include guida, 3D solo su richiesta, 0 render/trasferimenti di ripiego. |
| 22 | Guida non rappresentativa unica: segnaposto; dettaglio include guida, 3D solo su richiesta, 0 render/trasferimenti di ripiego. |
| 23 | Dropbox con foto/guida, preview incorporata o esito P2 indeterminato: nessuna nuova eleggibilità P3; ripristino/mancanza della cache non apre il gate. |
| 24 | Dropbox idoneo: toggle spento/ri-spento → nessun nuovo trasferimento mesh; acceso → un candidato/mesh in RAM al massimo, nessuna seconda dopo errore. Verificare anche P2 e soglie P3 `limite-1`, `limite`, `limite+1` per ogni budget applicabile, Range cumulativo, no download integrale. |
| 25 | Guard: file, cartella, radice e antenato *Online-Only* o reparse bloccato; 0 aperture/enum vietate e 0 byte. Navigazione/aggiornamento: 0 letture di geometria o trasferimenti. |
| 26 | Viewer: 2D 0 byte, richiesta esplicita indipendente dal toggle, ai due confini v3 e oltre, conferma unica, annullamento, originali non-mesh separati e sicurezza intatta. |

**Gate**: 100% degli archetipi, incluso ogni esito di Storia 1. Nei test frontend ispezionare lo stile iniziale, i quattro indici e il ripristino; rendere fallimentare ogni tentativo di analisi pixel o montaggio 3D da una card. Verificare aggiornamento dopo `indexer://batch_updated` con ricerca/filtri/scroll in corso. Nei test core verificare 100% riuso sui casi compatibili verificati, zero riferimenti obsoleti dopo rilevamento e zero renderer nelle prove cache-only. Registrare risultati dei gate e completare peer review prima di Windows.

### Evidenze WSL2 — T030 e T031 (2026-12-20)

Branch `007-smart-preview-v2`, specifica `524194b`, confronto con `main` (`ed39d0a`). Dopo le correzioni della peer review sono stati ripetuti tutti e sei i comandi del §1. `npm ci` (0 vulnerabilità), `cargo fmt --all --check`, Clippy con `-D warnings` e `npm run build`: PASS. `cargo test` core: 279 superati, 0 falliti, 2 ignorati. `npm test`: 97 superati, 0 falliti, 0 saltati. Il test ignorato `active_range_outlives_the_idle_deadline` è passato separatamente con `--lib active_range_outlives_the_idle_deadline -- --ignored`. Il test GPU `headless_renderer_returns_four_rgba_views` richiede un adattatore nativo: eseguirlo esplicitamente con `-- --ignored` in T032.

| Matrice sintetica automatica (fixture `smart_preview_007.md`) | Esito |
|---|---|
| 01–10: scelta del soggetto, copertina, cartelle e determinismo | 10/10 PASS |
| 11–16: analisi sprite, preferenza, scrub e versione | 6/6 PASS |
| 17–22: identità, cache, migrazione, rivalutazione e fallback | 6/6 PASS |
| 23–26: Dropbox, guard e viewer con fixture e mock | 4/4 PASS |

**Peer review indipendente `ponytail-review`** sul diff completo, Principi I–V, specifica e contratto: 7 rilievi risolti. I test di regressione coprono i render propri di mesh con nomi ambigui, la rimozione della copertina da un pack, la propagazione tra sorgenti con miniature condivise, il dettaglio degli orfani dopo riordino, l'accodamento da errore del protocollo, il riuso solo con chiave compatibile e lo scarto di analisi concorrenti obsolete. Ripristinato anche l'azzeramento dell'hash locale sui segnaposto. Nessuna nuova dipendenza, licenza o comando IPC; nessuna modifica alle regole di raggruppamento, tassonomia, FTS, override o accesso al viewer. La rivalutazione usa solo DB e cache, senza render retroattivo.

Il 26/26 riguarda le prove automatiche WSL2. Non sostituisce l'esecuzione di `thumbnail_protocol_tests.rs`, WebView2, GPU, i controlli Win32 e le misure dei §§2–3. T032–T034 restano aperti.

## 2. Gate Windows 10/11 nativo e misurazioni sintetiche

Clone su NTFS locale **fuori da Dropbox**, toolchain Rust MSVC x64, Visual Studio C++ Build Tools, Node LTS ≥ 22.12.0, WebView2 Runtime, adattatore grafico supportato. Non sovrascrivere il profilo dati in uso: usare utente/profilo di test, oppure copie coerenti di DB/cache a processo chiuso. Dal clone:

```powershell
$env:GIT_BRANCH_NAME = '007-smart-preview-v2'
$env:SPECIFY_FEATURE_DIRECTORY = 'specs/007-smart-preview-v2'
npm ci
cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

1. Popolare almeno **10.000 schede con miniature pronte per vista**, includendo sprites, singole immagini e cartelle. Stessa macchina, viewport, build e profilo di test per ogni ripetizione. Warm-up una volta; acquisire in WebView2 tre trace da 10 s di scorrimento ripetibile per ciascuna vista, più una traccia con rivalutazione attiva. Annotare mediana, p95, massimo e quota frame ≥ 16 ms; confrontare con obiettivo `< 16 ms` e indagare scatti sopra budget, senza scambiare media per garanzia per frame. Provare hover, tastiera, ricerca/filtri e aggiornamenti durante la navigazione senza salto di scroll o selezione.
2. Separare le finestre di misura **2D**, **sola rivalutazione**, **normale P2/P3** e **viewer esplicito**. Disattivare sync/scansioni concorrenti durante le prime due; usare contatori test/debug di byte effettivi Dropbox e acquisizione mesh/render, trace WebView2 per lavoro UI, rilevazione di accessi/scritture per processo sulle sorgenti (es. ProcMon) e confronto metadati dei segnaposto su fixture Dropbox. Usare solo metadati per verificare lo stato *Online-Only*, mai aprire la sorgente per misurare. Con toggle acceso e spento: 0 byte Dropbox 2D, 0 byte da idratazione, 0 scritture, 0 analisi angoli frontend, 0 scene 3D o letture mesh dalle schede. Sola rivalutazione: 0 trasferimenti, 0 render e 0 accessi alle sorgenti. Ripetere i due casi del chiarimento A.
3. Su fixture distinte, eseguire scansione normale con guard Win32 attivo, includendo *Online-Only* su voce e antenato e reparse non ammessi: nessuna enumerazione/apertura/Shell o idratazione. Per Dropbox provare un pack con foto o incorporata, uno idoneo e uno fuori soglia. Confrontare toggle off/on; Range `206` entro budget, mai archivio intero per ripiego, nessun asset mesh persistito, massimo una mesh idonea per modello, WebP 1024×256 e preferenza coerente. Verificare P2 50 MiB immagini e 32 MiB Lychee; P3 100 MiB, 3.000.000 triangoli, confini inclusivi per locale, ZIP e cloud.
4. Solo con `Carica vista 3D` / `Spazio` verificare apertura mesh locale e Dropbox. Fino a **1 GiB e 15 milioni di triangoli inclusi** nessuna conferma di soglia; oltre uno o entrambi, una sola conferma con peso e triangoli se noti, anche se i triangoli emergono dopo il trasferimento. Confermata, nessun tetto di policy: coprire i casi estremi con mock autorizzativi invece di allocazioni non sostenibili. Conferma non supera integrità/lunghezza, ZIP/XML, limiti fisici/memoria e `MSH1`; annulla e verifica che la selezione 2D resti senza download. Provare originali non-mesh via azione separata con peso in MB, nessun tetto di policy per immagini, indicatore di avanzamento e `Annulla download`.

## 3. Campione reale Windows — confronto prima/dopo (SC-005)

1. Selezionare privatamente **12–20 elementi già catalogati** prima di vedere la nuova versione. Includere pack locali, archivi, Dropbox, raccolte di parti/basette e sprite a quattro viste; includere casi misti e difficili (guida, parte pesante, supporti, vista di punta). Gli stessi elementi possono coprire più categorie.
2. Partire dallo **stesso snapshot iniziale di catalogo/cache**, duplicato a processo chiuso per baseline v12 e versione 007. Stessa macchina, viewport, impostazioni e campione. Nessun reimport, scansione, apertura originali o viewer; tenere spento il render cloud e separare il lavoro di rivalutazione da altre code. Leggere le cover e le prime viste prima/dopo, lasciando terminare il solo backfill sul secondo snapshot. Non alterare le sorgenti. Fare una sola classificazione per elemento: **miglioramento** se aumenta la riconoscibilità senza perdita di informazione rilevante; **regressione** se peggiora la riconoscibilità o perde informazione rilevante; altrimenti **pareggio**.
3. Contare solo il delta di trasferimenti e render imputabile alla rivalutazione (atteso zero, verificare anche 0 byte). Registrare soltanto la riga aggregata sotto. Non conservare identificativi, nomi, percorsi, screenshot, trace del catalogo reale o un sistema di annotazione. Il totale dei tre giudizi deve uguagliare 12–20. Gate: **≥ 1 miglioramento, 0 regressioni, 0 trasferimenti, 0 render aggiuntivi**. Se fallisce, correggere e ripetere sullo stesso campione e snapshot iniziale.

| Miglioramenti | Pareggi | Regressioni | Trasferimenti | Render aggiuntivi |
|---:|---:|---:|---:|---:|
| — | — | — | — | — |
