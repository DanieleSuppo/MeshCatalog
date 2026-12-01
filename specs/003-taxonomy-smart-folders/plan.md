# Implementation Plan: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Branch**: `003-taxonomy-smart-folders` | **Date**: 2026-11-30 | **Spec**: [spec.md](./spec.md)  
**Input**: Feature specification from [specs/003-taxonomy-smart-folders/spec.md](./spec.md)

## Summary

La Milestone M3 arricchisce l'infrastruttura locale di **MeshCatalog** (M1 indicizzatore + `FTS5` + guard Win32; M2 miniature `.webp` via `mcthumb` + parser mesh + Viewer 3D on-demand) con comprensione semantica automatica, ricerca naturale bilingue e navigazione visiva intelligente delle cartelle, nel pieno rispetto dei vincoli architetturali non negoziabili:
- **Motore Tassonomico Automatico Multi-Segnale & Dizionario Versionato (`rules_v1.json`):** Classificatore deterministico puro a 4 segnali in `meshcatalog-core::taxonomy` su 6 facce ortogonali (`print_tech`, `category`, `theme`, `support_state`, `scale`, `creator` a vocabolario controllato), con ereditarietà dal percorso a prevalenza di foglia, euristiche strutturali sui file interni (`.lys`/`.lyt`, `presupported`/`unsupported` $\rightarrow$ `mixed`, `.3mf`/`.gcode`, vocabolario parti), pulizia intelligente di `display_title` con fallback non vuoto, soglia di confidenza `>= 0,55` ed evidenza leggibile in italiano (`motivationIt`).
- **Backfill Incrementale & Persistenza Override per Impronta (`006_m3_taxonomy_and_smart_folders.sql`):** Migrazione additiva (`user_version = 5 -> 6`) con `models.taxonomy_version` (`DEFAULT 0`) e `folders.scrub_json`; backfill automatico non bloccante all'avvio su modelli M1–M2 e segnaposto `cloud_placeholder` con **0 byte** scaricati; sincronizzazione immediata o differita su `fingerprint_overrides` per sopravvivere a spostamenti e rinomine con identità verificata e a futuri aggiornamenti delle regole.
- **Registro delle Correzioni non Risolte (`007_unresolved_model_overrides.sql`):** Migrazione additiva (`user_version = 6 -> 7`). Il writer conserva le correzioni prima di eliminare un modello senza impronta verificata, anche in `remove_source`, dove non copia il percorso. Il registro è locale e non esegue replay o potatura automatica. ID e URI storici sono solo provenienza.
- **Ricerca Naturale Bilingue IT↔EN, Facce Disgiuntive & Smart Folder (`< 16 ms`):** Parser bilingue con espansione semantica e quoting sicuro `FTS5`, filtri a facce `OR` intra-faccia / `AND` inter-faccia con conteggi disgiuntivi dinamici, switch automatico a risultati ricorsivi sull'ambito attivo quando almeno una faccia è selezionata, piena continuità tra **Modelli / Pack (Default)** e **Singoli File**, **Smart Folder Card** ricorsive (*1 Hero + 3 Thumbnails* + *Hover Scrub* fino a 12 modelli + badge riepilogativi) a zero WebGL e correzione inline (`×` / `+`) nell'Inspector.

---

## Technical Context

**Language/Version**: Rust (stable, Edition 2021) per `meshcatalog-core` e `meshcatalog-app`; TypeScript `~5.9` + React `19.0` per frontend (`Node.js 22 LTS >= 22.12.0`).  
**Primary Dependencies**:
- **Backend (`src-tauri/crates/meshcatalog-core` + `src-tauri`):** Nessuna nuova dipendenza Cargo aggiunta rispetto a M2 (`tauri` v2, `rusqlite` `bundled` `WAL` + `FTS5`, `blake3`, `serde`, `serde_json`, `regex`, `thiserror`, `tokio-util`, `rayon`). Il dizionario `rules_v1.json` viene incorporato con `include_str!` e parsato con `serde_json` (`LazyLock`).
- **Frontend (`src/`):** Nessuna nuova dipendenza npm aggiunta (`react` 19, `react-dom` 19, `@tanstack/react-virtual`, `@tauri-apps/api` v2, `three`, `@react-three/fiber` v9, `@react-three/drei` v10, Vite 6).  
**Storage**: SQLite locale (`%LOCALAPPDATA%\MeshCatalog\catalog.db`, migrazioni additive `006_m3_taxonomy_and_smart_folders.sql` e `007_unresolved_model_overrides.sql`, `user_version = 7`) con tabelle `tags`, `model_tags`, `fingerprint_overrides`, `unresolved_model_overrides`, indice virtuale `models_fts` (`tags_it_en` sincronizzato) e `folders.preview_json` / `folders.scrub_json` / `folders.summary_json`. Zero scritture o sidecar nelle cartelle utente.

**Testing**:
- **WSL2 (Linux):** `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`, `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core` (unit & integration test per classificatore 4-segnali, pulizia titoli, backfill `006`, parser bilingue IT↔EN, facce disgiuntive, Smart Folder ricorsive, `prune_orphan_cache` esteso, `override_model_tag` e riconciliazione spostamenti/rinomine), più `npm run build` (`tsc --noEmit` + Vite) e `npm test` (`node --test` + `jsdom`).
- **Windows 10/11 (`x86_64-pc-windows-msvc`):** `cargo check --locked --workspace`, `cargo test --locked --workspace` e verifica E2E interattiva con `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked` su catalogo reale misto SSD + segnaposto Dropbox *Online-Only*.  
**Target Platform**: Desktop Windows 10/11 (`x86_64-pc-windows-msvc`), sviluppo e test core/UI in WSL2 Linux via GitHub (`DanieleSuppo/MeshCatalog`).  
**Project Type**: Desktop Application (`Tauri v2`: Cargo workspace Rust + SPA React/TypeScript Vite).  
**Performance Goals**:
- Ricerca naturale bilingue + filtri a facce + conteggi disgiuntivi su `10.000+` modelli: `< 100 ms` (`SC-002`).
- Scorrimento griglia virtualizzata con Smart Folder Bento (*1 Hero + 3 Thumbnails*) e *Hover Scrub* (fino a 12 modelli su cartelle e 4 viste su `wgpu` card): `< 16 ms` per fotogramma (`SC-003`).  
**Constraints**:
- **0 byte** scaricati da file/cartelle `cloud_placeholder` durante classificazione, backfill, ricerca, Smart Folder e `override_model_tag` (`SC-005`).
- **0** file creati, modificati o estratti nelle directory utente (`Read-Only`).
- **0** scene 3D/WebGL istanziate nelle card di griglia; `ThreeViewport` resta confinato on-demand in Inspector e QuickLook.
- Nessun editor di regole o tagging libero arbitrario: sola correzione inline `×` / `+` sul singolo modello dai valori del vocabolario controllato.  
**Scale/Scope**: Collezioni da `50.000–200.000+` file / `10.000+` modelli senza degradazione di avvio o scroll.

---

## Constitution Check

*GATE: Verifica Pre-Design (Phase 0) e Post-Design (Phase 1) rispetto a [MeshCatalog Constitution](../../.specify/memory/constitution.md) v1.0.1.*

| Principio | Stato Pre-Design | Stato Post-Design | Verifica e Controlli Specifici in M3 |
| :--- | :---: | :---: | :--- |
| **I. Read-Only User Filesystem (Zero Sidecars)** | PASS | PASS | Il motore tassonomico, il backfill `taxonomy_version`, `refresh_folders`, la ricerca bilingue e `override_model_tag` operano esclusivamente su `%LOCALAPPDATA%\MeshCatalog\catalog.db` e sulle miniature già in `%LOCALAPPDATA%\MeshCatalog\cache\thumbs\`. Zero file o sidecar nelle cartelle utente. |
| **II. Dropbox Zero-Explosion (Win32 Anti-Hydration Guard)** | PASS | PASS | La classificazione automatica, il backfill di avvio e il calcolo Smart Folder usano esclusivamente metadati già indicizzati in SQLite (percorso, nome contenitore, estensioni, membri già estratti in Passata 1–2) senza chiamare `File::open`, API Shell o lettura byte su `cloud_placeholder` (**0 byte** scaricati). `attr_guard` e il confinamento `Database::open` di M1–M2 restano invariati. |
| **III. Zero-Latency 2D Browsing vs On-Demand 3D Viewport** | PASS | PASS | Smart Folder Card (`FolderCard.tsx`), griglia (`CatalogGrid.tsx`), ricerca bilingue e filtri a facce leggono esclusivamente da SQLite (`WAL` + `FTS5`) e cache `.webp` locale via ID immutabili `mcthumb` (protetti anche su `preview_json` e `scrub_json` in `prune_orphan_cache`). Nessun contesto WebGL/Three.js nelle card; *Hover Scrub* gestito solo con DOM/CSS a `< 16 ms`. |
| **IV. Code-Driven Automatic Bilingual Taxonomy (No Rule-Builder UI)** | PASS | PASS | Tutta l'intelligenza semantica risiede in `taxonomy/rules_v1.json` versionato nel repository (`TAXONOMY_RULES_VERSION = 1`), inclusa la lista chiusa di `creator` e alias. La UI espone solo i filtri laterali e la correzione inline `×` / `+` nell'Inspector dal vocabolario controllato (con errore `INVALID_TAG` su IPC per chiavi sconosciute), persistita via `fingerprint_overrides` (immediata o differita al calcolo di `fingerprint`). |
| **V. Zero Proprietary Licenses & Cross-OS WSL2 <-> Windows Verification** | PASS | PASS | Nessuna nuova dipendenza proprietaria o esterna: usa solo `serde_json` / `regex` / `rusqlite` già nel lockfile. Tutta la logica tassonomica, FTS5 bilingue, Smart Folder e override risiede in `meshcatalog-core` e viene testata integralmente in WSL2, lasciando a Windows MSVC il gate E2E su WebView2 e segnaposto NTFS *Online-Only*. |

**Verifica Continuità & Migrazione M2 $\rightarrow$ M3:** La migrazione `006_m3_taxonomy_and_smart_folders.sql` (`user_version = 5 -> 6`) aggiunge due colonne e due indici. La migrazione `007_unresolved_model_overrides.sql` (`user_version = 6 -> 7`) aggiunge soltanto il registro. Entrambe preservano gli ID esistenti e l'immutabilità di `thumbnails`.

La tabella sopra valuta il design. Il gate implementativo del Principio IV (`T037`) resta aperto: il registro conserva le correzioni irrisolte, ma non assicura la sopravvivenza effettiva dopo una rinomina senza identità verificata (`SC-004`). `T038` resta aperto per gli scenari reali Windows.

---

## Project Structure

### Documentation (this feature)

```text
specs/003-taxonomy-smart-folders/
├── spec.md                    # Specifica funzionale M3 e chiarificazioni (input)
├── plan.md                    # Questo file (/speckit-plan)
├── research.md                # Decisioni architetturali M3 (dizionario, 4 segnali, parser bilingue, Smart Folder, backfill/override)
├── data-model.md              # Migrazioni 006/007 (user_version = 7), JSON, sync FTS5, retention miniature e correzioni senza impronta
├── quickstart.md              # Scenari di verifica automatici WSL2 + E2E Windows 10/11
└── contracts/
    └── tauri-ipc.md           # Estensioni additive DTO, list_taxonomy_tags, override_model_tag, search_catalog/get_model_detail estesi, INVALID_TAG
```

### Source Code (repository root)

```text
src/
├── App.tsx                    # Stato facce attive (facets), fetch list_taxonomy_tags, continuità ricerca/facce tra Modelli e Singoli File, callback override_model_tag
├── api/
│   ├── tauriClient.ts         # Nuovi wrapper IPC: list_taxonomy_tags, override_model_tag; supporto DTO M3
│   └── useCatalogRead.ts      # Mapping nuovo IpcErrorCode 'INVALID_TAG'
├── components/
│   ├── SourceSidebar.tsx      # Sezione FILTRI AUTOMATICI raggruppata per le 6 facce con checkbox/pillole e conteggi disgiuntivi dinamici
│   ├── CatalogGrid.tsx        # Supporto hasActiveFacets (nasconde subfolders e attiva griglia ricorsiva anche a testo vuoto) + altezza adattata per Smart Folder Bento
│   ├── FolderCard.tsx         # Smart Folder Bento (1 Hero + 3 Thumbnails + layout adattivo 0..3) + Hover Scrub fino a 12 modelli + badge Resina/FDM e SSD/Cloud/Misto
│   ├── ModelOrFileCard.tsx    # Visualizzazione opzionale badge semantici compatti senza WebGL
│   └── InspectorPanel.tsx     # Pillole tag con tooltip motivazione italiana, rimozione '×' e selettore '+' controllato per i soli modelli (escluso modelId === null)
├── styles/
│   └── theme.css              # Stili Bento Smart Folder, Hover Scrub overlay, pillole facce sidebar e controllo inline tag Inspector
└── types/
    └── catalog.ts             # Estensioni DTO M3 (FacetKey, TagOrigin, TaxonomyTagDto, ModelTagDto, FolderOriginKind, FolderScrubItemDto, INVALID_TAG)

src-tauri/
├── crates/
│   └── meshcatalog-core/
│       ├── migrations/
│       │   ├── 006_m3_taxonomy_and_smart_folders.sql
│       │   └── 007_unresolved_model_overrides.sql
│       ├── src/
│       │   ├── lib.rs                 # Esportazione modulo pub mod taxonomy
│       │   ├── contracts.rs           # Nuovi DTO M3 e campi additivi su FolderCardDto, ModelCardDto, ModelDetailDto
│       │   ├── error.rs               # Nuovo IpcError::InvalidTag -> IpcErrorCode::InvalidTag
│       │   ├── scanner/
│       │   │   └── title.rs           # Estensione pulizia titolo (studio prefix, collezione tra parentesi, fallback non vuoto)
│       │   ├── taxonomy/
│       │   │   ├── mod.rs             # TAXONOMY_RULES_VERSION = 1, caricamento rules_v1.json, API classificazione & vocab
│       │   │   ├── rules_v1.json      # Dizionario controllato 6 facce, alias creator, pesi path/file, pattern release, espansioni IT↔EN
│       │   │   ├── classifier.rs      # Motore 4-segnali (path leaf-proximity, file structure/mixed, title cleaning, confidenza >= 0.55 + evidence_json)
│       │   │   └── query_parser.rs    # Normalizzazione sicura accenti/trattini/punteggiatura + espansione concetti IT↔EN per FTS5
│       │   ├── db/
│       │   │   ├── migrations.rs      # Registrazione migrazioni 006 e 007 (user_version = 7)
│       │   │   ├── mod.rs             # Sync vocabolario rules_v1.json in tags all'apertura
│       │   │   ├── queries.rs         # Ricerca bilingue IT↔EN, logica facce OR/AND, scope ricorsivo, facetCounts disgiuntivi, ViewMode::Files ereditarietà, hydration FolderCardDto/ModelTagDto
│       │   │   ├── sources.rs         # Rimozione sorgente e conservazione override senza percorso nella stessa transazione
│       │   │   └── writer.rs          # Archivio correzioni non risolte; applicazione classificazione in Passata 2, backfill taxonomy_version, override_model_tag, sync/reconcile fingerprint_overrides, sync models_fts.tags_it_en, refresh_folders ricorsivo (Hero + mosaic + scrub_json + summary)
│       │   ├── pipeline/
│       │   │   ├── mod.rs             # Integrazione classificazione Passata 2 + refresh_folders finale prima di prune_cache
│       │   │   └── graphics.rs        # Refresh folder summaries su batch completati di Passata 2/3 e runner backfill tassonomia
│       │   └── thumbs/
│       │       └── mod.rs             # Estensione prune_orphan_cache per includere folders.preview_json e folders.scrub_json
│       └── tests/
│           ├── m3_taxonomy_classifier_tests.rs
│           ├── m3_bilingual_search_and_facets_tests.rs
│           ├── m3_smart_folder_and_prune_tests.rs
│           └── m3_overrides_and_backfill_tests.rs
└── src/
    ├── lib.rs                 # Avvio backfill tassonomico non bloccante al bootstrap + registrazione comandi list_taxonomy_tags e override_model_tag
    ├── commands.rs            # Handler IPC list_taxonomy_tags e override_model_tag
    └── scanner_service.rs     # Coordinamento background runner backfill taxonomy_version < TAXONOMY_RULES_VERSION

tests/
└── taxonomy_and_smart_folders.test.mjs  # Test UI frontend (Smart Folder Bento + Scrub, sidebar facce disgiuntive, Inspector × / +, switch Modelli <-> File)
```

**Structure Decision**: Mantenuta invariata la separazione consolidata M1–M2 tra `meshcatalog-core` (logica pura platform-independent verificabile in WSL2: dizionario `rules_v1.json`, classificatore a 4 segnali, parser bilingue `query_parser.rs`, migrazioni `006`/`007`, query/writer SQLite, Smart Folder aggregation e `prune_orphan_cache`), `src-tauri/src/` (sottile adattatore IPC e orchestrazione `ScannerService` per backfill avvio) e `src/` (componenti React virtualizzati a zero WebGL in griglia).

---

## Fasi di Implementazione Pianificate (Input per `/speckit-tasks`)

1. **Fase 1 — Schema `006`, Vocabolario Controllato & Motore Tassonomico Core (`meshcatalog-core::taxonomy`):**
   - Migrazione `006_m3_taxonomy_and_smart_folders.sql` (`user_version = 6`), sincronizzazione idempotente `rules_v1.json` $\rightarrow$ `tags` all'apertura DB.
   - Implementazione `rules_v1.json`, estensione `scanner/title.rs` (`King Thror (Dwarves)` + fallback non vuoto) e `classifier.rs` (4 segnali, prevalenza foglia, `mixed`, soglia `0.55`, `evidence_json`).
2. **Fase 2 — Persistenza Tassonomica, Backfill & Override per Impronta (`db/writer.rs`, `pipeline/`, `ScannerService`):**
   - Integrazione classificazione e riconciliazione `fingerprint_overrides` (immediata + differita) in Passata 2 (`finish_scan`, `reconcile_move`), aggiornamento `models_fts.tags_it_en`, backfill asincrono all'avvio per `taxonomy_version < TAXONOMY_RULES_VERSION` (**0 byte** su `cloud_placeholder`).
   - Migrazione `007` e archiviazione transazionale di aggiunte/esclusioni senza identità verificata su sparizione e rimozione sorgente. Nessun replay, deduplicazione o pruning automatico, UUID o nuove dipendenze.
3. **Fase 3 — Smart Folder Ricorsive & Protezione Cache (`db/writer.rs`, `thumbs/mod.rs`):**
   - Calcolo bottom-up in `refresh_folders` di `hero_thumb_id`, `preview_json` (max 3 secondarie), `scrub_json` (max 12 voci in round-robin tra sottocartelle) e `summary_json` (`resin`/`fdm`/`local`/`cloud`).
   - Aggiornamento `prune_orphan_cache` su `preview_json` e `scrub_json` + refresh dopo Passata 2/3.
4. **Fase 4 — Ricerca Bilingue IT↔EN, Facce Disgiuntive & Comandi IPC (`taxonomy/query_parser.rs`, `db/queries.rs`, `commands.rs`):**
   - Parser sicuro bilingue, filtri `OR`/`AND`, attivazione automatica vista ricorsiva senza `subfolders` con `>= 1` faccia, `facetCounts` disgiuntivi, ereditarietà tag in `ViewMode::Files` (immagini `model_id IS NULL` escluse con filtri a faccia attivi) ed esposizione IPC `list_taxonomy_tags` + `override_model_tag`.
5. **Fase 5 — Frontend Smart Folder UX, Sidebar Facce & Inspector Inline (`src/`):**
   - `FolderCard.tsx` (Bento `1 Hero + 3 Thumbnails` adattivo `0..3` + *Hover Scrub* fino a 12 modelli + badge), `SourceSidebar.tsx` (6 facce con conteggi disgiuntivi), `CatalogGrid.tsx` (gating `hasActiveFacets`), `InspectorPanel.tsx` (tooltip motivazione + `×` / `+` controllato) e `App.tsx` (continuità vista `Modelli / Pack` $\leftrightarrow$ `Singoli File`).
6. **Fase 6 — Verifica Automatica WSL2, Peer Review & Gate Nativo Windows (`quickstart.md`):**
   - Test automatici completi Rust + Node/JSDOM su WSL2, verifica invarianti I–V e collaudo nativo su Windows 10/11.

---

## Complexity Tracking

*Nessuna deroga al design. Limite implementativo del Principio IV tracciato in `spec.md`, `T037` e nello Scenario D.*
