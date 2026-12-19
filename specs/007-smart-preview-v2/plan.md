# Piano di implementazione: Copertine rappresentative e angolazione iniziale

**Ramo**: `007-smart-preview-v2` | **Data**: 2026-12-18 | **Specifica**: [spec.md](spec.md)

**Input**: [Specificazione chiarita](spec.md#clarifications) e [prompt integrale](spec_prompt.md). Fase 1 di design; nessuna implementazione.

## Sintesi

Scegliere prima il soggetto dai metadati di catalogo, poi la rappresentazione tra miniature locali valide. Tenere separata l'autorizzazione ad acquisire contenuti. Analizzare in Rust, in background, il WebP già esistente a quattro riquadri; esporre solo l'indice persistito. Rivalutare il catalogo con SQLite e cache senza accedere alle sorgenti. Applicare l'opzione A: una guida non rappresentativa non entra tra le copertine; alternativa valida in cache o segnaposto, senza perdere la guida nel dettaglio.

## Contesto tecnico

| Voce | Decisione |
|---|---|
| Stack | Rust edition 2021 (`meshcatalog-core` + `meshcatalog-app` Tauri v2), React 19/TS 5.9, Vite 6, Node LTS ≥ 22.12.0. |
| Dipendenze | `rusqlite` 0.40 bundled, `image` 0.25 WebP lossless, `wgpu` 29, `blake3`, `zip`, `reqwest`, `windows-sys`; nessuna nuova dipendenza. |
| Stato | SQLite WAL/FTS5 schema 12 → 13 additivo; WebP nella cache privata, ID `mcthumb` immutabili. |
| Target e scala | Desktop Windows 10/11 x64 MSVC; core e frontend in WSL2. Catalogo ~700 GB; prova su ≥ 10.000 schede per vista e campione reale 12–20. |
| Prestazioni | Obiettivo `< 16 ms` per fotogramma in entrambe le viste. Decodifica per ranking solo su worker Rust con memoria limitata, fuori dalle transazioni di scrittura. Nessun N+1 sui DTO. |
| Limiti | Zero letture sorgente, trasferimenti o render per la sola rivalutazione. Budget P2/P3, guard Win32 e viewer v3 immutati. |
| Test | Fixture sintetiche deterministiche, Cargo core, test Node/JSDOM, build frontend; trace e test Windows nativi per GPU, guard, costo e UX. |

## Constitution Check — prima del design

| Principio v3.0.0 | Esito e vincolo iniziale |
|---|---|
| I — Sola lettura | PASS: nuovi dati solo nel DB/cache privati. |
| II — Anti-idratazione | PASS: riuso solo da DB/cache verificata; P2/P3 conservano autorizzazioni, limiti e Range. Nessuna modifica al viewer. |
| III — Browsing | PASS: dati persistiti e sprite locali; niente analisi frontend, mesh o WebGL nelle schede. |
| IV — Tassonomia | PASS: euristiche versionate senza UI di regole, senza modifiche a tag, ricerca, gruppi o override. |
| V — Licenze e portabilità | PASS: dipendenze esistenti, test core/UI su WSL2; guard, GPU e prove reali su Windows nativo. |

## Struttura e punti di intervento

- **DB/core**: `src-tauri/crates/meshcatalog-core/migrations/`, `src-tauri/crates/meshcatalog-core/src/db/{migrations,assets,queries,writer}.rs`, `src-tauri/crates/meshcatalog-core/src/db/writer/dropbox.rs`: migrazione, provenienza, protezione delle associazioni, selezione condivisa e proiezioni DTO. Riutilizzare aggregati Smart Folder e relativi indici.
- **Worker/core**: `src-tauri/crates/meshcatalog-core/src/{thumbs,pipeline}/`, in particolare `thumbs/mod.rs`, `pipeline/graphics.rs` e `pipeline/dropbox.rs`: analisi WebP, pubblicazione e pianificazione P3. Tenere calcolo puro delle euristiche nel core, non nelle query di navigazione.
- **App/IPC**: `src-tauri/crates/meshcatalog-core/src/contracts.rs`, `src-tauri/src/{scanner_service,thumbnail_protocol}.rs`: lavoro pendente all'avvio, esecuzione per sorgente, invalidazione cache, eventi dopo commit. Non toccare i loader del viewer.
- **UI**: `src/types/catalog.ts`, `src/components/ThumbnailPreview.tsx`, `src/styles/theme.css`; verificare i chiamanti `ModelOrFileCard.tsx`, `FolderCard.tsx`, `InspectorPanel.tsx` e il refresh in `src/App.tsx`. Conservare layout, fallback, virtualizzazione, navigazione tra campioni e tastiera.
- **Design**: [ricerca](research.md), [modello dati](data-model.md), [contratto IPC/UI](contracts/anteprime.md), [quickstart](quickstart.md). `tasks.md` appartiene alla fase successiva.

## Ordine di implementazione proposto

1. Migrazione e proiezioni SQLite/IPC. Bloccare la regressione degli ID immutabili, della navigazione e degli override con test su un catalogo v12 popolato.
2. Definire ranking puro di soggetto e rappresentazione; collegarlo alla scrittura dei modelli e all'aggregazione cartelle. Sostituire le priorità per origine e complessità, non i flussi di dettaglio. Provare invariabilità all'ordine (FR-001–004).
3. Analizzare sprite nuovi e già salvati e pubblicare preferenza/versione con il risultato. Integrare rivalutazione offline, confronto versione al commit, fallback e recupero; testare stop, modifiche concorrenti e riavvio (FR-005, FR-007–008).
4. Separare le condizioni di eleggibilità P3 dalla cover. Riutilizzare il ranking di soggetto nella priorità dei candidati già ammessi. Non aggiungere elementi alla coda P2/P3 e non riaprire asset processati solo per migliorare una cover (FR-009–010).
5. Collegare DTO al CSS e allo scrub. Accertare che batch di sole anteprime non invalidino mesh o resettino la griglia. Eseguire fixture, gate cross-OS e protocollo reale (FR-006, FR-011–012, SC-001–005).

**Confini e ripristino**: nessun rendering retroattivo, AI, famiglie, tassonomia o nuovi comandi utente. Per tornare al binario v12 usare una copia coerente pre-upgrade di DB e cache; non abbassare `user_version`. Mantenere il catalogo aggiornato integro. Nessuna deroga costituzionale.

## Constitution Check — dopo il design

| Principio v3.0.0 | Esito e prova di copertura nel design |
|---|---|
| I — Sola lettura | PASS: migrazione e recupero operano solo su DB e cache privata. Il protocollo Windows verifica 0 scritture sulle sorgenti. |
| II — Anti-idratazione | PASS: job cache-only separato e gate P3 indipendente dalla cover (R4); guard fail-closed su radice/antenati/voce, API/Range, confronto soglie e conferma viewer v3 nel quickstart. |
| III — Browsing | PASS: `preferred_frame` per miniatura, proiezione SQLite e ritaglio CSS; nessun parsing, analisi pixel o accesso sorgente frontend. Misura su ≥ 10.000 schede in entrambe le viste. |
| IV — Tassonomia | PASS: scelta della cover senza scrivere tassonomia, gruppi, FTS o override. Migrazione e riuso verificati anche con catalogo v12 e tag già presenti. |
| V — Licenze e portabilità | PASS: nessuna libreria aggiunta, archetipi deterministici in WSL2, integrazione GPU/Win32 e campione reale sul target. |

**Tracciabilità di piano**: R1 e fixture 01–10 per FR-001–004/SC-001; R2, contratto e fixture 11–16 per FR-005–006/SC-002; R3 e fixture 16–22 per FR-007–008/SC-003; R4, contratto e fixture 23–26 per FR-009–012/SC-004. Il protocollo §3 del quickstart copre SC-005. Tutti gli esiti qui sono controlli di design, non risultati di esecuzione dei test.
