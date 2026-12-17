# 05 — Roadmap di Implementazione (`MeshCatalog`)

## Panoramica delle Milestone

| Fase | Obiettivo Principale | Stato |
| :--- | :--- | :---: |
| **M0** | Repository GitHub, `AGENTS.md` e Specifiche complete | **Completata** |
| **M1** | Scheletro Tauri v2 + SQLite `FTS5` + Scanner Locale SSD & `.zip` | **Completata** |
| **M2** | Thumbnailer Headless `wgpu` + Estrazione `.3mf`/`.lys` + Viewer 3D On-Demand | **Completata** |
| **M3** | Motore Tassonomico Automatico + Smart Folder Preview + UI Completa | **Completata** |
| **M4** | Connettore Dropbox "Zero-Explosion" (`OAuth PKCE` + `HTTP Range` ZIP) | **Completata** |
| **005 — Windows v1.0** | Installer personale NSIS x64, icone, Dropbox e conservazione dati | **Completata** |
| **006 — Ricerca e tassonomia v2** | Ranking per rilevanza, soggetti vs temi, studi e backfill SQLite offline | **Completata** |
| **M5 (v2+)** | 007–009 Copertine, famiglie e navigazione, 010 Slicer, 011 Duplicati, 012 AI Vision opzionale | In corso |

---

## Dettaglio Milestone

### M1 — Core Engine, SQLite & Scanner Locale SSD + ZIP
- Inizializzazione progetto Tauri v2 (`src-tauri` Rust + `src` React/TypeScript/Vite).
- Migrazioni SQLite con schema completo (`sources`, `folders`, `models`, `files`, `models_fts`).
- Implementazione scanner NTFS locale con **Win32 Anti-Hydration Guard** (`FILE_ATTRIBUTE_OFFLINE` / `RECALL_ON_OPEN` / `RECALL_ON_DATA_ACCESS` e verifica fail-closed dei tag reparse su radice e antenati).
- Supporto lettura Central Directory `.zip` locali senza estrazione su disco + calcolo hash `BLAKE3` + tracciamento spostamenti.
- UI scheletro con barra di ricerca `FTS5` e griglia virtualizzata.
- **Criterio di uscita:** Indicizzazione dei 40 GB locali su Windows in pochi secondi con 0 download involontari dei placeholder Dropbox.

### M2 — Pipeline Grafica: Estrazione Anteprime, `wgpu` Headless & Viewer 3D
- Estrattore integrato per immagini creator (`.jpg`/`.png`/`.webp`), `Metadata/plate_*.png` dai `.3mf`, `preview.png` dai `.lys`.
- Renderer headless `wgpu` su Rust per generare sprite `.webp` a 4 angolazioni da `.stl`/`.obj`/`.3mf` con calcolo automatico bounding box e triangoli.
- Cache locale `.webp` servita via protocollo Tauri.
- Inspector laterale + QuickLook (`Spazio`) con viewer Three.js on-demand e matcap studio.
- **Criterio di uscita:** Scorrimento fluido `< 16ms` di migliaia di card con anteprime pronte e hover scrub 4-angoli funzionante.

### M3 — Motore Tassonomico Automatico & Smart Folder UX
- Implementazione Motore Tassonomico multi-segnale + dizionario semantico versionato + espansione query bilingue IT/EN (*"pupazzetti fantasy"*, *"scenari fantascienza"*, *"resina"* vs *"FDM"*).
- Toggle **Modelli / Pack (Default)** $\leftrightarrow$ **Singoli File**.
- Smart Folder Card (*1 Hero + 3 Thumbnails* + *Hover Scrub* cartella + badge riepilogativi).
- Correzione inline dei tag (`user_override`) con persistenza su `fingerprint_overrides`.
- **Criterio di uscita:** Le query naturali in italiano restituiscono immediatamente i modelli e le cartelle attese senza alcuna etichettatura manuale.

### M4 — Connettore Dropbox "Zero-Explosion" (~660 GB)
- Flusso OAuth 2.0 PKCE desktop e sync incrementale via `/files/list_folder` + cursor.
- Ispezione remota `.zip` e `.3mf` tramite `HTTP Range` (lettura EOCD/Central Directory + estrazione chirurgica delle sole immagini di copertina in RAM).
- Integrazione interruttore utente `render_cloud_stl_in_ram` per i soli-STL su Dropbox privi di foto.
- Unificazione trasparente nella UI tra sorgente locale SSD e sorgente Dropbox con badge chiari.
- **Criterio di uscita:** Tutti i ~700 GB (SSD + Dropbox) navigabili con anteprime, contenuti `.zip` visibili e zero byte scaricati nella cartella Dropbox locale.

### 005 — Installer personale Windows v1.0 (completata)

Setup NSIS per utente corrente verificato sul PC Windows 11 x64. Installazione, sostituzione diretta, disinstallazione e reinstallazione preservano la directory dati. Build con App Key pubblica incorporata, nessun `.env` installato. [Procedura ed evidenze](../specs/005-windows-installer/quickstart.md). Nessuna pubblicazione pubblica.

### M5 (v2+) — Evoluzioni Pianificate

Ogni `spec_prompt.md` è l’input per `/speckit-specify`, non una specifica approvata. Avvia un solo verticale alla volta secondo `AGENTS.md`. Usa il branch e la directory espliciti del prompt: le cartelle future sono già presenti, quindi la numerazione automatica salterebbe le tappe prenotate.

| Ordine e prompt | Risultato atteso |
| :--- | :--- |
| [006 · Ricerca e tassonomia](../specs/006-search-taxonomy-v2/spec.md) | **Completata** — Rilevanza, sinonimi diretti vs temi, studi e backfill SQLite v4 ([evidenze](../specs/006-search-taxonomy-v2/quickstart.md)). |
| [007 · Copertine intelligenti](../specs/007-smart-preview-v2/spec_prompt.md) | Soggetto rappresentativo, confronto tra immagini e render, angolazione iniziale. |
| [008 · Famiglie virtuali](../specs/008-model-families/spec_prompt.md) | Distinguere modelli, preparazioni, varianti e parti senza fondere gli originali. |
| [009 · Navigazione adattiva](../specs/009-adaptive-browsing/spec_prompt.md) | Schede e mosaici adatti a soggetti, kit e raccolte. |
| [010 · Integrazione Slicer](../specs/010-slicer-integration/spec_prompt.md) | Aprire la variante scelta in Bambu Studio o Lychee Slicer. |
| [011 · Duplicati](../specs/011-duplicate-management/spec_prompt.md) | Confrontare copie esatte e archivi in sola lettura. Il Cestino richiede un emendamento al Principio I e un verticale separato. |
| [012 · AI Vision locale](../specs/012-local-ai-vision/spec_prompt.md) | Valutazione opzionale sui casi residui, prima di decidere l’adozione. |

**Fuori sequenza — Lychee Tier 2:** estrazione sperimentale mesh 3D da `.lys` tramite specifiche open-source della community.

---

## Checklist Ambiente Sviluppo (WSL2 <-> Windows)

1. **WSL2 (Authoring & Git):**
   - Lavoro su branch/commit, documentazione e logica condivisa in un clone locale del repository.
   - `cargo check` / `cargo test` per i moduli pure-Rust platform-independent.
2. **Windows 10/11 (Build & Test Nativi):**
   - Prerequisiti: Rust (`msvc` toolchain), Node.js LTS, WebView2 Runtime, Visual Studio C++ Build Tools.
   - Dal clone aggiornato: `npm ci` -> `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked` per verificare Win32 file attributes, GPU `wgpu` e apertura reale su cartella SSD + Dropbox.
