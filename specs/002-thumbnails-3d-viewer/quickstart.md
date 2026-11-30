# Quickstart & Validation Guide: Pipeline Grafica, Miniature e Viewer 3D On-Demand (`002-thumbnails-3d-viewer`)

**Branch**: `002-thumbnails-3d-viewer` | **Date**: 2026-11-27  
**Plan**: [plan.md](./plan.md) | **Contracts**: [contracts/tauri-ipc.md](./contracts/tauri-ipc.md)

Questa guida definisce i prerequisiti, i comandi di verifica automatica in **WSL2 (Linux)** e gli scenari di validazione end-to-end su **Windows 10/11 (`x86_64-pc-windows-msvc`)** per la Milestone M2.

---

## 1. Prerequisiti

### Su WSL2 (Pure-Rust Core, Parser/Extractor Tests & Frontend Build)
- **Rust stable** (`cargo`, `rustc`, `rustfmt`, `clippy`) con `src-tauri/Cargo.lock` aggiornato.
- **Node.js 22 LTS** (`>= 22.12.0`) + `npm` con `package-lock.json` aggiornato (`three`, `@react-three/fiber` v9, `@react-three/drei` v10).
- Nessun server grafico X11/Wayland o GPU hardware richiesto per i test di `meshcatalog-core` (i test di pipeline Passata 2/3 usano il renderer deterministico `MockThumbnailRenderer`).

### Su Windows 10/11 (Headless `wgpu`, `mcthumb`, Three.js WebView2 & Smart Sync)
- **Rust toolchain (`x86_64-pc-windows-msvc`)** + Visual Studio C++ Build Tools.
- **Node.js LTS** + **Edge WebView2 Runtime** con supporto WebGL2.
- **Tauri CLI v2** (`npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked`).

---

## 2. Validazione in WSL2 (Pure-Rust Core + Frontend TypeScript/Vite)

1. **Verifica formattazione, lint e test di `meshcatalog-core`:**
   ```bash
   export PATH="$HOME/.cargo/bin:$PATH"
   cargo fmt --all --check --manifest-path src-tauri/Cargo.toml
   cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
   cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
   ```
   **Esiti attesi:**
   - **Migrazione `004` & Upgrade M1 $\rightarrow$ M2:** Apertura di un database M1 v3 aggiorna a v4 preservando modelli/file/FTS5, marcando i `local_resident`/`zip_entry` esistenti come pendenti per Passata 2/3 e i `cloud_placeholder` come `not_applicable`; la riesecuzione dell'auto-resume non riaccoda i file in stato terminale (`skipped_size`, `skipped_triangles`, `failed`, `not_applicable`).
   - **Consegna miniature:** testare il servizio con ID non canonici, percorsi DB non validi, cache non residente, lettura limitata e assenza di riuso degli ID dopo la potatura.
   - **Estrattore Passata 2 (`FR-001`..`FR-003`):**
     - Immagini creator valide (`.jpg`/`.png`/`.webp`, anche da `.zip` e non associate `model_id = NULL`) convertite in `%LOCALAPPDATA%\MeshCatalog\cache\thumbs\<ab>\<hash>.webp`; banner/loghi e icone `< 48 px` scartati quando esistono render validi.
     - `.3mf` con `Metadata/plate_1.png` estratto in memoria senza scrivere su disco utente.
     - `.lys` con `preview.png` estratta in Tier 1; `.lyt` con riferimenti `.stl`/`.obj`/`.3mf` salvati in `file_references` senza aprire percorsi esterni.
   - **Parser 3D, Metriche & Selezione Hero (`FR-005`, `FR-006`):**
     - `.stl` (binario e ASCII), `.obj`, `.ply`, `.glb` (`m -> mm`) e `.3mf` (`unit` -> `mm`) producono `triangle_count` e `bbox_x/y/z_mm` accurati; su corpus eterogeneo valido, copertura anteprime `>= 95%` (`SC-003`).
     - Selezione Hero nei pack multi-file preferisce sempre `creator_image` > `3mf_plate` > `lys_preview` > mesh 3D con punteggio `triangoli × diagonale`, ignorando micro-componenti `< 2.000` triangoli in presenza di pezzi più ricchi.
     - Mesh `> 100 MB` o `> 3M` triangoli o corrotte vengono marcate in stato terminale con avviso recuperabile senza bloccare la coda.
   - **Coda Due Fasi, Cache Deduplicata & Pausa/Riprendi (`FR-006`, `FR-007`, `FR-009`):**
     - Priority 1 (copertine pack scoperti + `single_file`) completata prima di Priority 2 (altre mesh interne dei pack).
     - Spostamento/rinomina di cartella pack o `.zip` riutilizza la miniatura esistente per `cache_key` senza rigenerazione.
     - `attr_guard` blocca ogni lettura su `cloud_placeholder` (**0 aperture dati** in Passata 2, Passata 3 e `load_mesh_bytes_for_viewer`).

2. **Verifica Frontend TypeScript, Bundle & Test UI/Viewer:**
   ```bash
   npm ci
   npm run build
   npm test
   ```
   **Esito atteso:**
   - Zero errori `tsc --noEmit`; Three.js (`ThreeViewport`) isolato in chunk lazy separato nel build Vite.
   - Test automatizzati su `ModelOrFileCard` (hover scrub 4 viste, fallback pulito, selezionabilità immagini `modelId === null` senza chiamare `get_model_detail`), `TopCommandBar` (`Pausa` / `Riprendi` / `Annulla` su Passata 1–3), gating `QuickLook` con `Spazio` fuori dai campi di input e coordinamento singola istanza 3D tra Inspector e QuickLook.

### Evidenza WSL2 — recupero T031–T040

- `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml` e `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`: passati.
- `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core`: 66 passati, 0 falliti, 1 ignorato (richiede un adapter `wgpu` nativo). I due test binari `m2_viewer_loader_tests` e `thumbnail_serving_tests` hanno totalizzato 7 test passati.
- Node `22.23.2`, npm `10.9.8`: `npm ci`, `npm test` (19 passati, 0 falliti) e `npm run build` passati. `tsc --noEmit` senza errori; `ThreeViewport` e `three` restano chunk lazy (196 e 687 kB minificati). Vite segnala la dimensione di `three` e può segnalare la chiusura dello scanner di dipendenze nei test SSR senza far fallire il comando.
- `mcthumb`: verificati il collegamento del callback asincrono nell'app, CSP e `assetProtocol` disattivato. I test WSL2 coprono gli ID canonici, il percorso hash confinato, il guard, l'integrità dei byte e il mancato riuso degli ID. Il probe registrato `thumbnail_webview.rs` e i test HTTP dell'adapter restano da eseguire su Windows.
- Audit statico T041 (Principi I–V): scritture applicative nel data root, letture dati utente sotto `attr_guard`, `assetProtocol` disattivato e `mcthumb` per soli ID con letture protette della cache. Nessun WebGL nelle card; Inspector e QuickLook si escludono per il montaggio di `ThreeViewport`. Nessun configuratore di tassonomia né SDK proprietario nuovo.
- JSDOM verifica che Spazio non venga intercettato nei campi editabili, non l'inserimento nativo del carattere. Restano T042 e i rilievi reali WebView2/Win32/Dropbox, `wgpu`, memoria WebGL e tempi dello Scenario C.

---

### Evidenza WSL2 — T041, confinamento SQLite all'avvio

- `Database::open` verifica la directory e gli antenati con `attr_guard`, poi controlla `catalog.db`, `-journal`, `-wal` e `-shm` prima di aprire SQLite. Accetta file assenti o file regolari residenti con un solo hard link. Su Win32 rifiuta reparse/recall sui file; per il conteggio degli hard link usa un handle di soli metadati, senza seguire reparse point. Writer e reader usano `SQLITE_OPEN_NOFOLLOW` come difesa aggiuntiva dove supportata dal VFS; `temp_store=MEMORY` resta invariato.
- `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test sqlite_startup_confinement`: prima della correzione 4 test falliti e 1 passato; dopo, 7 passati. Coperti symlink anche pendenti, hard link a target esterni, antenato collegato, sidecar non regolari e riapertura WAL con `-wal`/`-shm` regolari esistenti. I test negativi verificano che SQLite non crei o modifichi i target e non rimuova i link. Passato anche il test con attributi Win32 simulati di recall e reparse.
- Con `PATH="$HOME/.cargo/bin:$PATH"`: `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`, `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings` e `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core` passati (72 passati, 1 ignorato per adapter `wgpu` nativo). Con Node `22.23.2` e npm `10.9.8`, `npm ci && npm run build && npm test` è passato. Due riesecuzioni di `npm test` hanno riportato 19 passati e 1 fallito: attività asincrona dopo il teardown in `tests/viewer-resources.test.mjs` (`ReferenceError: window is not defined`). Il frontend non è stato modificato per T041; restano anche le segnalazioni Vite non bloccanti già note.
- Il controllo copre gli elementi preesistenti. Non rende atomici i successivi accessi del VFS se un altro processo rimpiazza directory o file; non è una sandbox per contenuti SQLite manomessi. Il ramo NTFS/Win32 non è stato eseguito nativamente in questo gate WSL2.

---

### Evidenza WSL2 — correzioni della revisione peer

- Regressioni riprodotte prima delle correzioni: perdita miniatura su transizione *Online-Only*, metadati obsoleti marcati `failed`, apertura SQLite con solo nome file rifiutata, rimozione cache bloccata che interrompe la scansione e `Spazio` intercettato sul pulsante Inspector. Dopo la correzione passano anche i test per badge e blocco IPC delle voci ZIP ancora presenti dopo Passata 1. Una prima variante conservava quelle voci dopo una scansione completa: il test M1 `incomplete_or_cancelled_scans_cannot_prune_unobserved_history` ha rilevato il cambio. Ripristinata la rimozione M1 a scansione completa; nessuna apertura ZIP *Online-Only*.
- Con `PATH="$HOME/.cargo/bin:$PATH"`, passati `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`, `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings` e `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core` (78 passati, 0 falliti, 1 ignorato per adapter `wgpu` nativo). Coperti anche bootstrap solo sotto la base dati esistente, riapertura con percorso relativo e avviso recuperabile su rimozione cache negata (errore I/O simulato, nessun file utente).
- Riprodotto `ReferenceError: window is not defined` dopo il teardown di `viewer-resources` durante una ripetizione della suite prima della correzione. Il test ora attende `act` per commit e unmount prima di rimuovere JSDOM; disattiva la discovery Vite inutilizzata dal suo server SSR. Non intercetta eccezioni asincrone e verifica ancora il numero esatto di `dispose()`.
- Node `22.23.2`, npm `10.9.8`: `npm run build` e `npm test` passati (21/21 in tre esecuzioni complete, incluso il nuovo test di regressione Spazio sulla card immagine non selezionata). `node --test tests/viewer_and_scrub.test.mjs` verde anche in esecuzione focalizzata (7/7); `node --test tests/viewer-resources.test.mjs` passato 3 volte (1/1 ciascuna). Chunk `ThreeViewport` lazy (195,77 kB) e `three` separato (687,49 kB); restano gli avvisi non bloccanti Vite su dimensioni e discovery negli altri test SSR.
- T042 resta aperto: WebView2, scorciatoie native, Win32/NTFS, DX12/WARP, misure di idratazione Dropbox e budget di tempo/memoria non verificati in WSL2. Se la directory dati di sistema è assente o non sicura, l'app si ferma senza crearla né attraversarla.

---

## 2b. Evidenza WSL2 della nuova revisione (T042 refinements, non ancora T042 nativo)

- `cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`: passato.
- `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`: passato, nessun warning.
- `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core`: 85 passati, 0 falliti, 1 ignorato (`headless_renderer_returns_four_rgba_views`, richiede un adapter `wgpu` nativo). La prova CPU analizza la matrice effettiva di `studio.wgsl` e verifica il passaggio da +Z a +Y senza riflessione; non sostituisce il render DX12/WARP.
- Con Node `22.23.2` e npm `10.9.8`: `npm ci` e `npm run build` (`tsc --noEmit` + Vite) passati; chunk `ThreeViewport` 195,81 kB e `three` 687,49 kB separati. Rimane l'avviso di dimensione per `three`.
- Storia frontend: il peer review ha ottenuto 31/31. Prima della correzione dei test, l'aggregato ha riprodotto gli errori Vite `vite:dep-scan` in chiusura pur passando 31/31. Disabilitare la sola discovery lasciava attivo l'optimizer del plugin React; una prova si è fermata prima del riepilogo. Le suite puramente SSR ora usano un server senza la configurazione e l'optimizer client. Esito finale: `npm test` aggregato 34/34 in cinque esecuzioni consecutive e 34/34 dopo `npm ci` e build, senza gli errori `vite:dep-scan`. Il precedente errore React `window is not defined` di T041 non si è ripresentato; `tests/viewer-resources.test.mjs` è invariato.
- Regressioni mirate: `005` scollega tutti i `wgpu_v1`, inclusi i job sliced, e riaccoda Passata 2 per recuperare eventuali piastre `.3mf`; preserva le anteprime valide. Un job sliced senza piastra né altra immagine supportata non ha copertina sintetica. Gli orfani `wgpu_v1` (righe e WebP) restano fino al prune della prossima scansione grafica completa, non della ripresa automatica.
- Un refresh delle sole metriche mantiene il viewport attivo; un nuovo asset o stato cloud rimonta o blocca il viewer. `validate_viewer_cache` usa il `mtime` live anche con `mtime` di catalogo nullo. Se il timbro manca, la lettura resta protetta e non riusa né salva mesh; i segnaposto restano bloccati.

## 2c. Evidenza nativa Windows 10/11 (`T042` completato e approvato — 2026-11-30)

- **Suite automatica Windows MSVC (`bd45be4`):** `cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace` **84/84 passati** (incluso probe WebView2 reale `mcthumb://localhost/<id>`) + `m2_pass3_queue_resume_pause_tests -- --include-ignored` con **render headless GPU `wgpu` DX12 reale** passato (**85/85 passati, 0 ignorati**).
- **Collaudo live su catalogo reale (`60.330` file totali / `2.653` file residenti + segnaposto Dropbox *Online-Only*):**
  - **Scenario A (Zero-Hydration & Read-Only):** Passata 2/3 e aperture Inspector/QuickLook sui segnaposto Dropbox *Online-Only* completate con **0 byte** scaricati e avviso esplicito `"File Online-Only: nessun download avviato"`.
  - **Scenario B (Passata 2/3, Auto-Resume, `005` `Z-up` & `.gcode.3mf`):** auto-resume all'avvio completato fino a `Pronto` (`2.653` file residenti); migrazione `005` + rendering `wgpu_v2` `Z-up` e velocità `opt-level = 2` verificati su `7dd7036`.
  - **Scenario C (Griglia, QuickLook `Spazio`, Cache LRU & Orientamento):** *Hover Scrub*, apertura **QuickLook (`Spazio`)** subito dopo click card e con `Apri QuickLook`, pannello di caricamento visibile con spinner e dimensione, **cache LRU RAM 3D** reattiva tra Inspector/QuickLook e cambi pezzo, orientamento `Asse Z↑` (`Coglet` e `.3mf`/`.stl` dritti sulla griglia) validati e approvati dall'utente su `7dd7036`.
  - **Rifinitura finale 2D `.gcode.3mf` / `.lys`:** implementata a chiusura M2 e verificata dai gate automatici WSL2 (`load_resident_image_bytes` estrae `Metadata/plate_*.png` / `preview.png`, `ViewerAsset` mostra anteprima 2D neutra senza alert arancione).

---

## 3. Validazione End-to-End su Windows 10/11 (`x86_64-pc-windows-msvc`)

Dopo `git pull` su Windows, compilare ed eseguire i test del workspace completo inclusi `wgpu` e `meshcatalog-app`:

```powershell
npm ci
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

Eseguire il test d'integrazione del protocollo Tauri registrato con i test del workspace. Verificare in WebView2 che la griglia usi URL `mcthumb` per soli ID, che le risposte WebP valide siano `immutable` e che i fallimenti non lo siano. `assetProtocol` deve restare disattivato.

### Scenario A — Zero-Hydration & Integrità Read-Only in Passata 2 e 3 (`SC-001`, `SC-002`)
1. Aprire una sorgente locale mista contenente file/ZIP residenti e segnaposto Dropbox *Online-Only* (immagini, `.3mf`, `.lys`, `.lyt`, `.stl`, `.zip`).
2. Monitorare il traffico I/O / Dropbox durante Passata 2 e Passata 3 e tentare di aprire un segnaposto *Online-Only* nel QuickLook (`Spazio`).
3. **Esito atteso:** **0 byte** scaricati dal cloud; nessun file creato o modificato nelle cartelle utente; le miniature `.webp` risiedono solo in `%LOCALAPPDATA%\MeshCatalog\cache\thumbs\`; QuickLook sul segnaposto mostra messaggio esplicito *Online-Only* senza attivare download né WebGL.

### Scenario B — Estrazione Anteprime, Render Headless `wgpu` & Auto-Resume (`SC-003`, `SC-006`)
1. Avviare la scansione su un dataset misto (pack con foto creator + `logo.png`, `.3mf` con piastra, `.lys` con preview, `.lyt`, pack di sole mesh con micro-perni `< 2.000` triangoli + statua, `.zip` di sole mesh, file oltre `100 MB`).
2. Mettere in pausa (`Pausa`), chiudere l'app a metà Passata 3, riavviare l'app e verificare la ripresa automatica.
3. Spostare un pack e un `.zip` in Esplora File e rieseguire la scansione.
4. **Esito atteso:**
   - Al riavvio Passata 3 riprende automaticamente dagli elementi pendenti senza rieseguire Passata 1 e senza riaccodare i file già saltati (`> 100 MB` / `.gcode` / `.step`).
   - Le copertine rispettano la priorità `creator_image` > `3mf_plate` > `lys_preview` > mesh principale `wgpu`; gli spostamenti riusano istantaneamente le `.webp` in cache. Dopo `005`, verificare un job sliced con piastra da recuperare e uno senza piastra né altra immagine: solo il primo ottiene una nuova copertina. Il prune degli orfani `wgpu_v1` attende la prossima scansione grafica completa.

### Scenario C — Griglia `< 16 ms`, *Hover Scrub* 4-Viste & Viewer 3D On-Demand (`SC-004`, `SC-005`)
1. Popolare/aprire una vista con `10.000+` elementi dotati di miniature in cache; scorrere velocemente e passare il cursore orizzontalmente sulle schede generate da `wgpu`.
2. Selezionare un pack multi-file (o `.zip`) nell'Inspector: verificare apertura iniziale in **2D/metadati**, attivare **"Carica vista 3D"**, verificare cambio pezzo dentro lo `.zip` e ritorno a **2D** selezionando un'altra scheda.
3. Premere `Spazio` sulla griglia per aprire **QuickLook**: verificare orbita/pan/zoom/reset, toggle **Asse Z↑ (default per `.stl`/`.3mf`/`.ply`) / griglia / assi** (nessun wireframe), assi nativi preservati in `MSH1` con griglia a `-bboxZMm / 2` quando Z↑ è attivo, lettura `mm` e triangoli, conferma esplicita su mesh tra `100–500 MB`, blocco `*.gcode.3mf` sliced, pannelli `Caricamento geometria…` / `Apertura vista 3D…` con miniatura cached + spinner + dimensione, anteprima 2D su immagine singola (`modelId === null`), chiusura con `Spazio` o `Esc` e stabilità memoria su 20 aperture/chiusure consecutive.
4. Verificare guardia e cache mesh: ogni riuso richiede un timbro live non nullo; i nuovi trasferimenti rivalidano prima e dopo la lettura. Verificare LRU max 6 mesh / 256 MiB, invalidazione su `batch_updated`, camera stabile al refresh delle sole metriche, focus Inspector sulla regione anteprima e pulsante `Apri QuickLook`.
5. Verificare che `Spazio` inserisca normalmente un carattere nella barra di ricerca. Con una scheda selezionata, verificare che `Spazio` attivi il pulsante con focus (per esempio `Pausa`, `Carica vista 3D` o `Chiudi QuickLook`) senza intercettazione da parte della scorciatoia.
