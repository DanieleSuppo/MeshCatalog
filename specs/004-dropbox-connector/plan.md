# Implementation Plan: Connettore Diretto Dropbox "Zero-Explosion" e Navigazione Unificata (`004-dropbox-connector`)

**Branch**: `004-dropbox-connector` | **Date**: 2026-12-02 | **Spec**: [spec.md](./spec.md)  
**Input**: Feature specification from [specs/004-dropbox-connector/spec.md](./spec.md)

## Summary

La Milestone M4 porta in **MeshCatalog** il connettore diretto **Dropbox API v2 "Zero-Explosion"** sopra l'infrastruttura locale già consolidata in M1–M3 (`catalog.db` `user_version = 7`, scanner anti-idratazione Win32, estrattori & renderer `wgpu` `.webp`, motore tassonomico `TAXONOMY_RULES_VERSION = 3` e Smart Folder `< 16 ms`):
- **OAuth 2.0 PKCE Desktop, Account Singolo & Custodia DPAPI (`meshcatalog-core::dropbox`):** autenticazione nel browser di sistema + callback HTTP loopback registrata `http://localhost:53682/callback` (listener solo `127.0.0.1:53682`, nessun fallback) (`S256` + `state` CSRF), un solo account attivo condiviso tra una o più cartelle radice remote non sovrapposte (scelte con selettore gerarchico livello-per-livello `browse_dropbox_folders` e blocco `SOURCE_OVERLAP`), sessione cifrata con Windows DPAPI in `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi` (revocata ed eliminata su disconnessione esplicita o rimozione dell'ultima sorgente Dropbox).
- **Sync Incrementale `list_folder` + Ispezione Chirurgica `HTTP Range` (`206 Partial Content`):** Passata 1 iniziale/incrementale con `cursor_token` persistito e regole unificate di raggruppamento (`grouping.rs`), Passata 2 con lettore `HTTP Range` mirato (`archive/remote_zip.rs`) per EOCD/Central Directory + estrazione selettiva in RAM di copertine creator, `Metadata/plate_*.png` `.3mf`, `preview.png` `.lys` e riferimenti `.lyt`, più `get_thumbnail_batch` (max 25 voci) per immagini sfuse (`dropbox_thumb` a priorità `1` con filtro `ignored_name`) con **0 byte** scritti nella cartella Dropbox locale e `< 2%` di banda su archivi `>= 500 MB`.
- **Interruttore Esplicito `render_cloud_stl_in_ram` (`config.json`, default `false`):** quando abilitato dall'utente, avvia/esegue Passata 3 in RAM volatile su al più **1** mesh rappresentativa entro `100 MiB` / `3M` triangoli per i soli modelli Dropbox privi di foto (sfusi o dentro `.zip` remoti via `Range`), senza scrivere `.stl` su disco e con arresto immediato dei nuovi download se disattivato.
- **Tassonomia, Impronta Cloud Namespaced (`dropbox:`) & Fix `effective_storage`:** migrazione additiva `008_m4_dropbox_connector.sql` (`user_version = 7 -> 8`), fix `db/assets.rs::effective_storage("zip_entry", Some("dropbox_remote")) -> "dropbox_remote"`, inclusione delle voci Dropbox in `db/writer.rs::apply_taxonomy` e isolamento delle impronte cloud (`dropbox:...`) in `fingerprint_overrides` per sopravvivere a spostamenti e rinomine intra-sorgente senza interferenze con segnaposto locali *Online-Only*.
- **Navigazione Unificata & Viewer On-Demand su Conferma Esplicita:** attivazione completa del tab `Dropbox` in `SourceSidebar`, distinzione chiara dei badge (`Locale` / `Cloud` / `Cloud / Online-Only` / `Misto`), `CONFIRMATION_REQUIRED` (`reason: "remote_fetch"`, dimensione esatta in MB) su tutte le aperture 3D o download ad alta risoluzione non-mesh per `dropbox_remote` con cancellazione pulita (`cancel_viewer_fetch`) e cache di sessione in RAM (`<= 256 MiB`), mantenendo inviolato il blocco `CLOUD_PLACEHOLDER_BLOCKED` sui segnaposto NTFS locali.

---

## Technical Context

**Language/Version**: Rust (stable, Edition 2021) per `meshcatalog-core` e `meshcatalog-app`; TypeScript `~5.9` + React `19.0` per frontend (`Node.js 22 LTS >= 22.12.0`).  
**Primary Dependencies**:
- **Backend (`src-tauri/crates/meshcatalog-core/Cargo.toml`):** aggiunta delle sole crate permissive `MIT OR Apache-2.0` già compatibili col lockfile (`reqwest` `0.13` con `default-features = false, features = ["rustls", "json", "blocking"]` — zero `openssl-sys`; `sha2` `0.10`; `url` `2.5`; estensione `windows-sys` `0.61` con `"Win32_Security_Cryptography"`, `"Win32_Foundation"` sotto `cfg(windows)`). US1 usa inoltre dipendenze già nel lockfile: `getrandom` (CSPRNG), `constant_time_eq` (confronto CSRF), `zeroize` (segreti temporanei), `time` (timestamp Dropbox) e `socket2`/WinSock (bind esclusivo Windows). US2 usa inoltre `flate2` e `crc32fast`, già nel lockfile, per decompressione Deflate limitata e verifica CRC in RAM. Nessuna modifica a `rusqlite`, `blake3`, `zip`, `wgpu`, `image`, `tokio-util`, `rayon`.
- **Desktop App (`src-tauri/Cargo.toml`):** aggiunta di `open = "5"` (`MIT`) per l'apertura del browser di sistema in `connect_dropbox_oauth` (con aggiornamento del `src-tauri/Cargo.lock` prima della verifica `--locked`).
- **Frontend (`package.json`):** nessuna nuova dipendenza npm (`react` 19, `@tanstack/react-virtual`, `@tauri-apps/api` v2, `three`, `@react-three/fiber` v9, `@react-three/drei` v10, Vite 6).  
**Storage**: SQLite locale (`%LOCALAPPDATA%\MeshCatalog\catalog.db`, migrazioni additive `008_m4_dropbox_connector.sql`, `009_remote_archive_budget.sql` e `010_shared_archive_budget.sql`, `user_version = 10`) + `%LOCALAPPDATA%\MeshCatalog\config.json` (`renderCloudStlInRam: false`) + `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi` (cifrato Windows DPAPI) + cache miniature `%LOCALAPPDATA%\MeshCatalog\cache\thumbs\`. Zero scritture o sidecar nelle cartelle utente.

**Testing**:
- **WSL2 (Linux, 100% offline via trait mock/in-memory):**
  - `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`
  - `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`
  - `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core` (migrazione `008`, contratti DTO M4, PKCE/state/loopback & `SecretStore`, sync incrementale `list_folder` + `cursor_token` + `grouping`, `InMemoryRangeReader` `< 2%` byte su `.zip`/`.3mf` `>= 500 MiB`, `get_thumbnail_batch` + `dropbox_thumb` priority `1`, `render_cloud_stl_in_ram` toggle & stop, tassonomia & `dropbox:` `fingerprint_overrides`, viewer on-demand `remote_fetch` & cancellazione, persistenza blocco `cloud_placeholder`).
  - `npm run build` (`tsc --noEmit` + Vite) e `npm test` (`node --test` + `jsdom`).
- **Windows 10/11 (`x86_64-pc-windows-msvc`):** `cargo check --locked --workspace`, `cargo test --locked --workspace` (incluso `DpapiSecretStore` nativo su Windows) e collaudo reale E2E via `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked` secondo `quickstart.md`.  
**Target Platform**: Desktop Windows 10/11 (`x86_64-pc-windows-msvc`), sviluppo e verifica core/UI offline in WSL2 Linux via GitHub (`DanieleSuppo/MeshCatalog`).  
**Project Type**: Desktop Application (`Tauri v2`: Cargo workspace Rust + SPA React/TypeScript Vite).  
**Performance Goals**:
- Ispezione automatica `.zip`/`.3mf` remoti `>= 500 MB`: tetto rigido `< 2%` (`SC-002`), inclusi tutti i body Range. Registrare il tentativo con `009`. Addebitare atomicamente i byte prima di ogni richiesta con `010`, condividendo il residuo tra passate e riavvii. Riusare i buffer già letti, non rimborsare byte incerti e trattare le riserve legacy come esaurite. Se l'indice, le anteprime o la mesh non rientrano, conservare gli elementi ottenuti e notificare l'esito parziale recuperabile.
- Sync incrementale fino a 50 variazioni su `10.000+` file: `< 10 s` (`SC-003`).
- Ricerca bilingue unificata + facce su `10.000+` modelli SSD+Dropbox: `< 100 ms`; scorrimento griglia `< 16 ms` per fotogramma (`SC-005`).  
**Constraints**:
- **0 byte** scaricati nella cartella Dropbox locale sincronizzata e **0** file creati/modificati/estratti nelle cartelle utente (`SC-001`).
- **0 byte** scaricati per il rendering automatico delle miniature Dropbox quando `renderCloudStlInRam == false`. Il viewer richiede sempre un consenso separato per l'asset prima di trasferire byte, anche a toggle acceso (`SC-005`).
- **0 byte** idratati sui segnaposto NTFS *Online-Only* nelle sorgenti `local_dir` (`FR-014`).
- **0** contesti WebGL/Three.js nelle card della griglia (`FR-012`).  
**Scale/Scope**: Raccolte miste da `~700 GB` (`~40 GB` SSD + `~660 GB` Dropbox, `50.000–200.000+` file / `10.000+` modelli).

---

## Constitution Check

*GATE: Verifica Pre-Design (Phase 0) e Post-Design (Phase 1) rispetto a [MeshCatalog Constitution](../../.specify/memory/constitution.md) v1.0.2.*

| Principio | Stato Pre-Design | Stato Post-Design | Verifica e Controlli Specifici in M4 |
| :--- | :---: | :---: | :--- |
| **I. Read-Only User Filesystem (Zero Sidecars)** | PASS | PASS | Il connettore Dropbox usa esclusivamente API in sola lettura (`account_info.read`, `files.metadata.read`, `files.content.read`). Catalogo SQLite (`catalog.db`), cache miniature (`.webp`), preferenze (`config.json`) e sessione OAuth cifrata DPAPI (`dropbox-session.dpapi`) risiedono unicamente in `%LOCALAPPDATA%\MeshCatalog` sotto controllo `storage_guard`. Nessun file/sidecar/estrazione nelle cartelle utente locali o remote. |
| **II. Dropbox Zero-Explosion (Win32 Anti-Hydration Guard)** | PASS | PASS | Il guard Win32 su `local_dir` resta intatto e blocca tutti i segnaposto `cloud_placeholder` (compresi `zip_entry` con padre `cloud_placeholder` dopo il fix a `effective_storage`). Il connettore diretto Dropbox legge l'albero via `list_folder`, le miniature immagini sfuse via `get_thumbnail_batch` e gli archivi `.zip`/`.3mf` esclusivamente via `HTTP Range` (`206 Partial Content`, rifiutando risposte `200 OK` su range parziali). Passata 3 in RAM volatile è spenta per default (`renderCloudStlInRam: false`) e confinata a max 1 mesh rappresentativa `<= 100 MiB`/`3M` tris per i soli modelli senza foto. |
| **III. Zero-Latency 2D Browsing vs On-Demand 3D Viewport** | PASS | PASS | Griglie, Smart Folder, filtri `Tutte le sorgenti` / `Locali` / `Dropbox`, ricerca bilingue e badge leggono esclusivamente `catalog.db` (`WAL` + `FTS5`) e `.webp` locali (`mcthumb`), mantenendo `< 16 ms` senza WebGL nelle card. L'apertura 3D (`load_mesh_bytes_for_viewer`) e alta risoluzione (`load_image_for_viewer`) su `dropbox_remote` richiedono sempre conferma esplicita con MB esatti (`CONFIRMATION_REQUIRED`), usano la sola RAM volatile (`<= 256 MiB` sessione) e supportano `cancel_viewer_fetch`. |
| **IV. Code-Driven Automatic Bilingual Taxonomy (No Rule-Builder UI)** | PASS | PASS | Nessuna UI rule-builder né tagging manuale libero. `apply_taxonomy` estende Segnale 2 ai file `dropbox_remote` e `zip_entry` remoti ispezionati via `Range` (`rules_v1.json`, `TAXONOMY_RULES_VERSION = 3`). `models.fingerprint` per Dropbox adotta il namespace `dropbox:<hash>`, isolando `fingerprint_overrides` in modo strettamente intra-sorgente tra cloud diretto e segnaposto NTFS *Online-Only*. |
| **V. Zero Proprietary Licenses & Cross-OS WSL2 <-> Windows Verification** | PASS | PASS | Solo crate `MIT OR Apache-2.0` / `MIT` (`reqwest` con `rustls` senza `openssl-sys`, `sha2`, `url`, `windows-sys` DPAPI, `open = "5"`). Tutto il core Dropbox (`DropboxClient`, `RemoteRangeReader`, `SecretStore`) è disaccoppiato tramite trait in `meshcatalog-core` e verificabile al 100% offline in WSL2 (`cargo fmt`, `clippy -D warnings`, `cargo test`), riservando a Windows MSVC il collaudo DPAPI e OAuth/Dropbox reali (`quickstart.md`). |

**Verifica Continuità & Migrazione M3 $\rightarrow$ M4:** La migrazione `008_m4_dropbox_connector.sql` (`user_version = 7 -> 8`) è puramente additiva (`ALTER TABLE` + 3 indici parziali/lookup), lascia intatti `001`..`007` (incluso lo slot no-op `007`), tutti gli ID di modelli/file/miniature e i trigger di immutabilità su `thumbnails`. La migrazione `009` aggiunge il registro dei tentativi automatici per revisione. `010` aggiunge il contatore persistente (`user_version = 10`).

---

## Project Structure

### Documentation (this feature)

```text
specs/004-dropbox-connector/
├── spec.md                    # Specifica funzionale M4 e chiarificazioni Q1-Q5 (input)
├── plan.md                    # Questo file (/speckit-plan)
├── research.md                # Decisioni tecniche M4 (crate/licenze, PKCE, DPAPI, Range ZIP, rate-limit, hero/storage fix)
├── data-model.md              # Migrazioni 008–010 (user_version = 10), effective_storage, fingerprint 'dropbox:', config.json, DPAPI
├── quickstart.md              # Scenari automatici offline WSL2 + collaudo nativo Windows 10/11
└── contracts/
    └── tauri-ipc.md           # Estensioni additive DTO (sourceKind), nuovi comandi Dropbox/settings/cancel, codici errore M4
```

### Source Code (repository root)

```text
src/
├── App.tsx                                  # Stato account Dropbox, modale picker cartelle, toggle renderCloudStlInRam, refresh/errori
├── api/
│   ├── tauriClient.ts                       # Wrapper IPC M4 (OAuth, browse/add dropbox, settings, allowRemoteFetch, cancel_viewer_fetch)
│   ├── useCatalogRead.ts                    # Mapping userMessage per nuovi IpcErrorCode M4
│   └── viewerMeshCache.ts                   # Sblocco dropbox_remote con consenso remote_fetch + large_size, cancel_viewer_fetch su slot revocato
├── components/
│   ├── SourceSidebar.tsx                    # Abilitazione tab 'dropbox', stato/connessione/disconnessione account, pulsante Aggiungi cartella Dropbox
│   ├── DropboxFolderPickerModal.tsx         # Selettore gerarchico livello-per-livello (browse_dropbox_folders) + intero spazio + errori SOURCE_OVERLAP
│   ├── TopCommandBar.tsx                    # Interruttore esplicito renderCloudStlInRam ("Genera render 3D in RAM per modelli Cloud privi di foto")
│   ├── ModelOrFileCard.tsx                  # Badge distinti Locale / Cloud (Dropbox) / Cloud Online-Only tramite sourceKind + hasCloudPlaceholder
│   ├── InspectorPanel.tsx                   # Consent 3D per dropbox_remote, preview 2D immediata + bottone carica originale alta risoluzione (MB)
│   ├── ViewerAsset.tsx                      # Separazione isOnlineOnly (solo cloud_placeholder) vs isDropboxRemote, conferma remote_fetch (MB) e cancellazione
│   └── CatalogLabels.tsx                    # Etichette badge Cloud vs Cloud / Online-Only e messaggi stato Dropbox
├── styles/
│   └── theme.css                            # Stili modale picker Dropbox, switch Cloud RAM render e badge distinti Locale/Cloud/Online-Only
└── types/
    └── catalog.ts                           # Estensioni DTO M4 (DropboxAccountStatusDto, DropboxRemoteFolderDto, IndexerSettingsDto, sourceKind, IpcErrorCode)

src-tauri/
├── Cargo.toml                               # Dipendenza permissiva apertura browser sistema (open = "5", MIT)
├── crates/
│   └── meshcatalog-core/
│       ├── Cargo.toml                       # reqwest (rustls, json, blocking), sha2, url; windows-sys Win32_Security_Cryptography + Win32_Foundation
│       ├── migrations/
│       │   └── 008_m4_dropbox_connector.sql # sources.account_id, files.dropbox_rev, indici parziali Dropbox Passata 2/3 & kind (user_version = 8)
│       ├── src/
│       │   ├── lib.rs                       # Esportazione pub mod config, pub mod dropbox
│       │   ├── contracts.rs                 # Nuovi DTO M4 + SourceKind::default() + sourceKind su ModelCardDto/ModelDetailDto
│       │   ├── error.rs                     # Nuovi IpcError/IpcErrorCode M4 (DropboxAuthRequired, DropboxAuthFailed, DropboxRateLimited, DropboxNetworkError, RemoteRangeUnsupported)
│       │   ├── config.rs                    # Lettura/scrittura atomica %LOCALAPPDATA%\MeshCatalog\config.json (renderCloudStlInRam: false)
│       │   ├── dropbox/
│       │   │   ├── mod.rs                   # Trait DropboxClient, RemoteRangeReader, SecretStore + TokenCoordinator & retry/backoff 429
│       │   │   ├── oauth.rs                 # PKCE S256, state CSRF, listener HTTP 127.0.0.1:53682, scambio/refresh/revoca
│       │   │   ├── secret_store.rs          # DpapiSecretStore (Windows CryptProtectData/CryptUnprotectData) + InMemorySecretStore per test
│       │   │   └── reqwest_client.rs        # ReqwestDropboxClient & HttpRangeReader (verifica 206 Partial Content)
│       │   ├── archive/
│       │   │   └── remote_zip.rs            # Lettore chirurgico EOCD/Zip64 + Central Directory (<= 3 Range) + estrazione singola voce in RAM
│       │   ├── hasher/
│       │   │   └── mod.rs                   # dropbox_fingerprint(kind, members) con namespace "dropbox:"
│       │   ├── mesh/
│       │   │   └── viewer_loader.rs         # Supporto dropbox_remote (sfuso e zip_entry) con allow_remote_fetch, cancellazione e check cache senza rete
│       │   ├── db/
│       │   │   ├── migrations.rs            # Registrazione 008_m4_dropbox_connector.sql (user_version = 8)
│       │   │   ├── sources.rs               # add_dropbox_source (overlap segment-level case-insensitive), check account singolo, last_dropbox_source
│       │   │   ├── assets.rs                # Fix effective_storage("zip_entry", Some("dropbox_remote")) -> "dropbox_remote", pending_dropbox_*, remote parent metadata
│       │   │   ├── queries.rs               # Popolamento sourceKind su ModelCardDto/ModelDetailDto
│       │   │   └── writer.rs                # Delta Passata 1 Dropbox + cursor_token, fix apply_taxonomy per dropbox_remote, priority 1 dropbox_thumb + ignored_name in refresh_hero/load_folder_previews, namespace fingerprint 'dropbox:'
│       │   ├── pipeline/
│       │   │   ├── mod.rs                   # Pipeline sync Dropbox Passata 1 + Passata 2 (Range ZIP/3MF, get_thumbnail_batch, .lys/.lyt, tassonomia)
│       │   │   └── graphics.rs              # Passata 3 Dropbox selettiva in RAM volatile (render_cloud_stl_in_ram AtomicBool, max 1 mesh rappresentativa)
│       │   └── thumbs/
│       │       └── extractors.rs            # Estrazione/conversione WebP da thumbnail_batch + estrazione selettiva Range (.zip/.3mf/.lys/.lyt)
│       └── tests/
│           ├── foundation_contracts.rs      # Aggiornamento wire assertions sourceKind + nuovi DTO/errori M4
│           ├── foundation_db.rs             # Aggiornamento user_version = 8 + test migrazione 007 -> 008
│           ├── m4_dropbox_oauth_sources_tests.rs
│           ├── m4_dropbox_range_sync_tests.rs
│           ├── m4_dropbox_ram_render_taxonomy_tests.rs
│           └── m4_dropbox_viewer_and_guard_tests.rs
└── src/
    ├── lib.rs                               # Caricamento ConfigStore/SecretStore in setup + registrazione nuovi comandi IPC + mappa cancel_viewer_fetch
    ├── commands.rs                          # Handler IPC M4 (OAuth, browse/add dropbox, settings, viewer remote_fetch + cancel)
    └── scanner_service.rs                   # Estensione ScannerService a sorgenti dropbox, startup & trigger Passata 3 su toggle ON

tests/
├── fixtures/catalog.mjs                     # Aggiunta sourceKind + handler fixture comandi M4
└── dropbox_connector_ui.test.mjs            # Test UI: tab Dropbox, picker modale, toggle RAM render, badge origine, conferma 3D/2D Dropbox & blocco Online-Only
```

**Structure Decision**: Mantenuta la netta separazione architetturale M1–M3: tutta la logica Dropbox (OAuth PKCE, client/range trait, `remote_zip`, delta sync, `get_thumbnail_batch`, Passata 3 in RAM, tassonomia e viewer loader) vive in `meshcatalog-core` verificabile offline su WSL2, mentre `src-tauri/src/` orchestra i thread background/eventi e l'apertura browser di sistema, e `src/` gestisce la UI virtualizzata senza WebGL in griglia.

---

## Fasi di Implementazione Pianificate (Input per `/speckit-tasks`)

1. **Fase 1 — Dipendenze Permissive, Migrazione `008` & Contratti Base (`Cargo.toml`, `migrations/`, `contracts.rs`, `error.rs`, `config.rs`):**
   - Aggiunta di `reqwest` (`rustls`, `json`, `blocking`), `sha2`, `url`, `windows-sys` (`Win32_Security_Cryptography`, `Win32_Foundation`) e launcher browser.
   - Migrazione `008_m4_dropbox_connector.sql` (`user_version = 8`), `ConfigStore` (`config.json` con `renderCloudStlInRam = false`), nuovi DTO e `IpcErrorCode` M4, `SourceKind` su `ModelCardDto`/`ModelDetailDto`.
2. **Fase 2 — Auth PKCE, `SecretStore` DPAPI, `DropboxClient` & Gestione Radici (`dropbox/`, `db/sources.rs`):**
   - Trait `DropboxClient` / `RemoteRangeReader` / `SecretStore` + implementazioni produzione (`ReqwestDropboxClient`, `HttpRangeReader` con blocco `200 OK` su range parziale, `DpapiSecretStore`) e mock test.
   - Flusso PKCE `S256`, `TokenCoordinator` con refresh/revoca + retry `429`, `browse_dropbox_folders`, `add_dropbox_source` (account singolo, non sovrapposizione segmenti) e pulizia automatica credenziali su `disconnect_dropbox_account` / ultima sorgente rimossa.
3. **Fase 3 — Sync Incrementale Passata 1, `HTTP Range` `.zip`/`.3mf` & Copertine Passata 2 (`archive/remote_zip.rs`, `db/assets.rs`, `db/writer.rs`, `thumbs/extractors.rs`, `pipeline/mod.rs`):**
   - Fix critico `effective_storage("zip_entry", Some("dropbox_remote")) -> "dropbox_remote"` e `apply_taxonomy` per includere voci Dropbox.
   - Delta sync `list_folder` / `continue` con `cursor_token` e `grouping::group`, reader `remote_zip` (`<= 3` range EOCD/CD + estrazione singola voce in RAM), `get_thumbnail_batch` + allineamento `dropbox_thumb` priorità `1` + `ignored_name` in `refresh_hero`/`load_folder_previews`, ed impronte `dropbox:` su `fingerprint_overrides`.
4. **Fase 4 — Passata 3 `render_cloud_stl_in_ram`, Viewer On-Demand & Comandi IPC (`pipeline/graphics.rs`, `mesh/viewer_loader.rs`, `src-tauri/src/`):**
   - Worker Passata 3 Dropbox in RAM volatile guidato da `AtomicBool` (`<= 100 MiB`, `<= 3M` tris, max 1 mesh rappresentativa per modello scoperto, stop immediato su toggle OFF, accodamento automatico su toggle ON).
   - Estensione `validate_viewer_cache`, `load_mesh_bytes_for_viewer`, `load_image_for_viewer` e `cancel_viewer_fetch` con conferma `remote_fetch` (MB) e invariato blocco `CLOUD_PLACEHOLDER_BLOCKED` su placeholder NTFS locali.
5. **Fase 5 — UI Unificata (`src/`):**
   - `SourceSidebar` (tab `Dropbox`, stato account, disconnessione), `DropboxFolderPickerModal`, `TopCommandBar` (interruttore `renderCloudStlInRam`), `ModelOrFileCard` (badge `Locale` / `Cloud` / `Cloud / Online-Only`), `InspectorPanel` + `ViewerAsset` + `viewerMeshCache` (flusso conferma MB 3D/2D + abort on close + cache sessione RAM).
6. **Fase 6 — Verifica Automatica Offline WSL2, Peer Review & Gate Nativo Windows (`quickstart.md`):**
   - Suite unit/integration `meshcatalog-core` + test UI `node --test` + `npm run build` + `clippy`/`fmt`, seguiti da peer review e validazione Windows 10/11 con account Dropbox reale.

---

## Complexity Tracking

*Nessuna deroga ai Principi I–V. Tutti i nuovi meccanismi operano esclusivamente in `%LOCALAPPDATA%\MeshCatalog` o in RAM volatile tramite librerie open-source permissive.*
