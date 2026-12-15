# Piano di implementazione — Installer Windows MeshCatalog v1.0

**Branch:** `005-windows-installer` | **Data:** 2026-12-15 | **Specifica:** [spec.md](spec.md)

## Sintesi

Distribuire un solo `.exe` NSIS x64 denominato per versione, con collegamento Start, icona MeshCatalog e Dropbox pronto via PKCE. L'installer non gestisce i dati applicativi. Se WebView2 è presente, installazione e primo uso locale funzionano offline. La firma è facoltativa; non si modificano le protezioni Windows per ottenere un esito positivo.

## Contesto tecnico

- **Stack:** Rust stable/edition 2021, Tauri runtime 2.12.7 e CLI npm 2.12.6 da lockfile; React/TS/Vite, Node LTS `>=22.12.0`. Build Windows nativo `x86_64-pc-windows-msvc` su NTFS locale fuori Dropbox; WSL2 per core e frontend.
- **Persistenza:** schema SQLite `user_version=11`, WAL/FTS5, config, cache WebP e DPAPI in `%LOCALAPPDATA%\MeshCatalog`. Destinazione prevista dei binari (da verificare in T003 e garantire in T010): `%LOCALAPPDATA%\Programs\MeshCatalog`; collegamenti e registrazione installer sotto Windows. Nessuna migrazione per 005.
- **Dipendenze:** NSIS Tauri e Evergreen WebView2; nessun tool di sviluppo sul PC target, nessun servizio, updater o nuovo plugin. MSVC CRT statico, da confermare sul pacchetto. Nessuna rete dell'installer salvo il prerequisito assente.
- **Scala e prestazioni:** nessuna modifica al percorso 2D o agli algoritmi; target `<16 ms`, zero byte asset in navigazione, zero idratazione locale; viewer solo su richiesta. Nessuna scansione o riscrittura dell'archivio utente per installare.
- **Prove:** test portabili offline con `DropboxClient`/`SecretStore` e fixture sintetiche esistenti, controlli puri per risoluzione ID e preflight dove introdotti. NSIS, WebView2, Win32 anti-hydration e GPU non si simulano come prova finale: stesso candidato su Windows 10 e 11 x64.

## Constitution Check — prima del design

| Principio | Esito di design iniziale |
|---|---|
| I — File utente in sola lettura | Conforme se il setup gestisce solo binari/registrazione e non possiede cartelle sorgente o dati. |
| II — Anti-idratazione | Conforme: riuso integrale del guard Win32 e dei confini Dropbox API/viewer; non introdurre hook sui modelli. |
| III — 2D/3D | Conforme: solo distribuzione e versione visibile, nessuna modifica a sorgenti 2D o gating 3D. |
| IV — Tassonomia | Conforme: nessuna nuova configurazione, modifica a regole o riscrittura di override. |
| V — Licenze e WSL2/Windows | Conforme a design: stack permissivo, prerequisiti Windows espliciti, core/FE verificabili offline; esiti nativi obbligatori. |

## Struttura

```text
specs/005-windows-installer/
├── plan.md
├── research.md
├── data-model.md
├── contracts/release-windows.md
└── quickstart.md

package.json, package-lock.json            # versione e strumenti fissati
src/                                     # versione visibile; flussi esistenti
src-tauri/
├── Cargo.toml, Cargo.lock, tauri.conf.json # versione e bundle Windows
├── icons/                                # master e asset MeshCatalog
├── src/lib.rs                           # radice dati e connettore esistenti
├── src/scanner_service.rs               # riuso risoluzione ID in OAuth
├── crates/meshcatalog-core/
│   ├── build.rs
│   └── src/dropbox/                     # origine ID, PKCE e DPAPI
└── tests/                               # smoke nativi già presenti
```

Il packaging resta nel progetto Tauri. Aggiungere solo un driver PowerShell con preflight (`src-tauri/scripts/build-windows-release.ps1`, percorso previsto) e, se necessario per il contratto, configurazione NSIS dedicata sotto `src-tauri/`. Il driver esegue il comando Tauri dalla root e propaga il codice di uscita. Nessuna duplicazione di indexer, store o autenticazione.

## Disegno e ordine delle dipendenze

1. **Fissare identità, versione e navigazione Start.** Conservare `identifier=MeshCatalog`; allineare manifest e lockfile. Connettere master/ICO a binario e installer. Mostrare `1.0.0` da metadati Tauri con il solo permesso aggiuntivo `core:app:allow-version`, non da costante React. Verificare che build e baseline usino lo stesso nome binario e collocazione; la scelta di firma precede il congelamento dell'hash.
2. **Isolare la build di release.** Da clone pulito senza `.env`, fornire esplicitamente solo l'App Key pubblica. Preflight fail-closed se manca/è vuota; il runtime di release non consulta file o override locali per l'ID. I comandi Dropbox esistenti usano la stessa sorgente per connessione e refresh. Nessuna variazione al percorso offline quando Dropbox non è collegato. Coprire con test puri/fixture e mock i rami modificati; nessuna astrazione aggiuntiva per simulare NSIS.
3. **Chiudere il contratto NSIS prima di produrre i candidati.** Controllare template generato/versionato e applicare il minimo delta richiesto: destinazione fissa e sicura, nessuna azione di cancellazione dati, ramo diretto senza disinstallazione preliminare, prerequisito solo se assente e prima delle scritture della nuova app, errori coerenti. Una copia attiva o un percorso inatteso deve consentire un nuovo tentativo sicuro, non cancellazione forzata. [Ricerca R1–R3](research.md) e [contratto](contracts/release-windows.md) fissano il comportamento; non assumere che le sole opzioni Tauri lo soddisfino.
4. **Produrre predecessore interno e candidato.** Baseline `0.9.0`, stesso schema/identità/install mode e packaging, diversa versione e checksum. Nessuna release pubblica della baseline. Produrre il candidato `1.0.0`, congelarne SHA-256 e usarlo per tutta la matrice. Documentare dipendenze, licenze, contenuto, note release e eventuali warning. Un candidato modificato richiede nuova evidenza sul nuovo hash.
5. **Verificare e fermarsi al gate.** WSL2 e review prima delle prove native; poi eseguire il [quickstart](quickstart.md). La pubblicazione è bloccata finché non passano tutti gli scenari FR-001–008 e SC-001–006. Nessun aggiornamento automatico e nessun percorso rollback esposto all'utente. In laboratorio ripristinare snapshot o reinstallare il candidato; non usare un downgrade come recupero promesso.

## Dati e migrazioni

Nuovo DB: bootstrap esistente 001–011. DB esistente a 11: riapertura senza DDL o cancellazione; verificare query e impostazione già presenti senza reindicizzazione. Non toccare le migrazioni storiche. Una futura necessità dimostrata richiede riesame esplicito, solo additiva a partire da `012`, test da 11 e piano di compatibilità/rollback; non fa parte di 005. Il loader attuale rifiuta schema oltre quello noto: non promettere rollback tra schemi diversi.

## Constitution Check — dopo il design

| Principio | Esito di conformità del design | Prova di implementazione richiesta |
|---|---|---|
| I | Conforme: radici separate, no cancellazione/trasferimento dati, nessun accesso del setup alle sorgenti. | Manifest fixture immutato; catalogo/config intatti nei due percorsi; verifica scope e percorsi. |
| II | Conforme: guard fail-closed radice/antenati/entry invariato, Dropbox API e Range invariati; soglie 1 GiB/15M, 2 GiB/25M, conferma unica, annullamento remoto e azione separata non-mesh conservati. | Snapshot Win32 e traccia attribuibile: placeholder invariato e zero byte idratati; 2D zero byte fuori sync. |
| III | Conforme: SQLite/cache in 2D, viewer on-demand, nessuna modifica al percorso di rendering. | Smoke 2D/3D dalla release e misura al budget target su fixture rappresentativa. |
| IV | Conforme: classificatore IT/EN, origin, esclusioni e hash invariati; nessuna UI per regole. | Ricerca bilingue e persistenza override nella fixture. |
| V | Conforme: nessuna libreria non permissiva nuova, notices e licenze OSI verificati sul bundle; Windows/driver/WebView2 prerequisiti di sistema, non motori incorporati. Nessun test nativo sostituito da mock. | Gate WSL2/frontend, Windows workspace, due VM x64, ispezione dipendenze e licenze; niente WebKitGTK in WSL2. |

Nessuna deroga. Conformità di progetto, non attestazione del candidato. Da verificare: script NSIS effettivo, VM con runtime realmente assente, registrazione Dropbox reale, compatibilità, avvisi e licenze del contenuto consegnato.
