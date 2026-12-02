# Quickstart & Validation Guide: Connettore Diretto Dropbox "Zero-Explosion" (`004-dropbox-connector`)

**Branch**: `004-dropbox-connector` | **Date**: 2026-12-02  
**Plan**: [plan.md](./plan.md) | **Contracts**: [contracts/tauri-ipc.md](./contracts/tauri-ipc.md) | **Data Model**: [data-model.md](./data-model.md)

Questa guida definisce i prerequisiti, i comandi eseguibili di verifica automatica offline in **WSL2 (Linux)** tramite trait mock/in-memory e la checklist di collaudo end-to-end su **Windows 10/11 (`x86_64-pc-windows-msvc`)** con account Dropbox reale per la Milestone M4.

---

## 1. Prerequisiti

### Su WSL2 (Verifica Offline Pure-Rust Core + Frontend UI)
- **Rust stable** (`cargo`, `rustc`, `rustfmt`, `clippy`) con `src-tauri/Cargo.lock` aggiornato alle sole dipendenze permissive (`reqwest` con `rustls` — zero `openssl-sys`, `sha2`, `url`).
- **Node.js 22 LTS** (`>= 22.12.0`) + `npm` (`node_modules` da `package-lock.json`).
- **Zero credenziali Dropbox o accesso internet richiesti:** tutte le suite automatiche M4 in `meshcatalog-core` e `tests/` usano `MockDropboxClient`, `InMemoryRangeReader` e `InMemorySecretStore`.

### Su Windows 10/11 (`x86_64-pc-windows-msvc`)
- Clone su **NTFS locale fuori da cartelle sincronizzate Dropbox** (es. `C:\Dev\MeshCatalog` o `C:\Users\<utente>\MeshCatalog\git`).
- **Rust toolchain (`x86_64-pc-windows-msvc`)**, Visual Studio C++ Build Tools, Node.js LTS, WebView2 Runtime.
- App Dropbox registrata con flusso **OAuth 2.0 PKCE** pubblico (`redirect_uri = http://127.0.0.1:<port>/callback`, scope `account_info.read files.metadata.read files.content.read`) e `MESHCATALOG_DROPBOX_CLIENT_ID` configurato in build/env.

---

## 2. Validazione Automatica Offline in WSL2 (Pure-Rust + Frontend)

1. **Formattazione, Lint e Test di `meshcatalog-core`:**
   ```bash
   export PATH="$HOME/.cargo/bin:$PATH"
   cargo fmt --all --check --manifest-path src-tauri/Cargo.toml
   cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
   cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
   ```
   **Scenari automatici coperti in `meshcatalog-core/tests/`:**
   - **Migrazione `008` & Contratti (`FR-001`..`FR-016`):** Upgrade da `user_version = 7` (con e senza tabella legacy) a `user_version = 8` preservando ID, `thumbnails` immutabili e `fingerprint_overrides`; round-trip DTO M4 (`sourceKind`, `DropboxAccountStatusDto`, `DropboxRemoteFolderDto`, `IndexerSettingsDto`) e retrocompatibilità JSON senza `sourceKind`.
   - **OAuth PKCE & Multi-Radice Non Sovrapposta (`FR-001`, `FR-002`):** Verifica generazione `S256`, verifica `state` CSRF, loopback redirect, blocco account differente, `browse_dropbox_folders` non ricorsivo senza scritture DB, blocco `SOURCE_OVERLAP` su radici duplicate/incluse (`""` vs `"/Resina"`, `"/A"` vs `"/A/B"`, ma non `"/A"` vs `"/AB"`), conservazione sessione su rimozione singola sorgente e revoca/cancellazione sessione su `disconnect_dropbox_account` o rimozione dell'ultima sorgente Dropbox.
   - **Sync Iniziale + Incrementale & Grouping (`FR-003`, `SC-003`):** `list_folder` + `list_folder/continue` con salvataggio `cursor_token` solo dopo commit, gestione `409 reset`, gestione delta aggiunti/spostati/eliminati con riapplicazione di `grouping.rs` (esclusioni sistema + assorbimento cartelle tecniche) e misura `< 10 s` su `10.000+` file mock con `50` modifiche.
   - **Ispezione Chirurgica `HTTP Range` & Copertine (`FR-004`, `FR-005`, `SC-002`):** Su archivio `.zip` sintetico da `>= 500 MiB` (sparse mock reader) contenente `.stl`, `.lys`, `.lyt` e un `.png` creator + banner da ignorare, oltre a `.3mf` con `Metadata/plate_1.png` e immagini sfuse via `get_thumbnail_batch`:
     - `InMemoryRangeReader::bytes_transferred()` risulta **< 2%** della dimensione totale dell'archivio;
     - rifiuto esplicito se il trasporto restituisce `200 OK` su richiesta parziale (`REMOTE_RANGE_UNSUPPORTED`);
     - `refresh_hero` / `load_folder_previews` ordinano `dropbox_thumb` a priorità `1` con filtro `ignored_name`;
     - nessun file estratto su disco nelle cartelle utente;
     - archivi cifrati/corrotti generano avviso recuperabile senza bloccare la scansione né cancellare il modello.
   - **Passata 3 `render_cloud_stl_in_ram` (`FR-007`):**
     - Con toggle `false` (default): **0** download `.stl` remoti (`download_calls == 0`).
     - Attivando il toggle su sorgente già indicizzata: scarica/estrae in RAM al massimo **1** mesh rappresentativa entro `100 MiB`/`3M` tris per i soli modelli scoperti (inclusi quelli dentro `.zip` remoti via `Range`), salta modelli con foto/plate/lys e modelli oltre soglia, e interrompe immediatamente nuovi download quando il toggle torna `false`.
   - **Tassonomia, Impronta Cloud & Isolamento Intra-Sorgente (`FR-008`, `FR-009`, `SC-004`):**
     - `effective_storage("zip_entry", Some("dropbox_remote")) == "dropbox_remote"` e `apply_taxonomy` legge i membri interni dei `.zip` remoti classificando correttamente `/Resina/Artisan_Guild/King_Thror_32mm_Presupported.zip`.
     - Spostamento/rinomina su Dropbox con `content_hash` invariato preserva miniatura in cache e tutte le correzioni inline (`+` / `×`), agganciando anche override differiti, senza contaminare una sorgente `local_dir` coesistente con segnaposto `cloud_placeholder` (prefisso `dropbox:` su `models.fingerprint`).
   - **Viewer On-Demand & Protezione Placeholder (`FR-013`, `FR-014`):**
     - `cloud_placeholder` (anche dentro `.zip` locale) continua a restituire `CLOUD_PLACEHOLDER_BLOCKED` con **0 byte** letti.
     - `dropbox_remote` mesh (sfuso o dentro `.zip` remoto) e immagine/scena non-mesh restituiscono `CONFIRMATION_REQUIRED` (`reason: "remote_fetch"`, `sizeBytes` esatti) quando `allow_remote_fetch == false` (**0 byte** scaricati), e caricano in RAM al successivo `allow_remote_fetch == true` rispettando `500 MiB` e cancellazione pulita.

2. **Build TypeScript/Vite e Test UI Frontend:**
   ```bash
   npm ci
   npm run build
   npm test
   ```
   **Esiti attesi:**
   - `tsc --noEmit` e bundle Vite senza errori (Three.js resta confinato al chunk lazy on-demand).
   - Nuovi e esistenti test UI in `tests/` verificano:
     - `SourceSidebar`: tab `Tutte le sorgenti` / `Locali` / `Dropbox`, stato account Dropbox, apertura modale selettore cartelle remote e gestione `SOURCE_OVERLAP`.
     - `TopCommandBar`: switch `Genera render 3D in RAM per modelli Cloud privi di foto` (spento per default) collegato a `get_indexer_settings` / `set_cloud_ram_render_enabled`.
     - `ModelOrFileCard` & `FolderCard`: badge distinti `Locale`, `Cloud` (Dropbox), `Cloud / Online-Only` (NTFS) e `Misto` sulle Smart Folder; `< 16 ms` senza WebGL in griglia.
     - `InspectorPanel` & `ViewerAsset`: flusso di conferma con MB esatti prima del download 3D Dropbox, `0` chiamate con `allowRemoteFetch = true` prima della conferma, preview immediata da cache locale + bottone alta risoluzione per asset non-mesh Dropbox, e blocco invariato su `cloud_placeholder`.

---

## 3. Checklist di Collaudo Nativo Windows 10/11 (`x86_64-pc-windows-msvc`)

Eseguire su Windows nativo dopo `git pull` su directory NTFS locale fuori da Dropbox:

```powershell
npm ci
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
$env:MESHCATALOG_DROPBOX_CLIENT_ID = "<client-id-app-dropbox>"
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

### Scenari Reali E2E (Gate Finale Prima di Chiudere M4)

1. **Scenario A — OAuth PKCE Reale, Custodia DPAPI & Multi-Radice Non Sovrapposta (`FR-001`, `FR-002`):**
   - Collegare l'account Dropbox tramite browser di sistema; verificare assenza di richieste password in app e creazione del solo file cifrato sotto `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi`.
   - Navigare il selettore cartelle livello-per-livello e provare ad aggiungere una radice sovrapposta (atteso errore `SOURCE_OVERLAP` chiaro), poi aggiungere due radici disgiunte.
2. **Scenario B — Coesistenza SSD + Segnaposti *Online-Only* + Connettore Diretto Dropbox (`SC-001`, `FR-014`):**
   - Tenere aperta una sorgente locale con cartella Dropbox sincronizzata *Online-Only* e aggiungere la sorgente diretta Dropbox.
   - Verificare tramite attività sincronizzazione Dropbox e attributi file NTFS che **0 byte** vengano idratati nella cartella locale Dropbox e **0** file vengano scritti/estratti nelle cartelle utente.
3. **Scenario C — Archivi `.zip`/`.3mf` Remoti & Banda `< 2%` (`SC-002`):**
   - Indicizzare uno `.zip` remoto `>= 500 MB` con copertina creator e file `.stl`/`.lys`; verificare visibilità di tutti i file interni, visualizzazione della copertina in griglia/Inspector e consumo di banda netto `< 2%` del peso archivio.
4. **Scenario D — Toggle `renderCloudStlInRam`, Conferma Viewer 3D On-Demand & Modalità Offline (`FR-007`, `FR-013`, `SC-005`, `SC-006`):**
   - Verificare a toggle spento che nessun `.stl` venga scaricato; attivarlo e verificare la generazione della sola miniatura `.webp` 4-viste per un pack nudo senza scritture `.stl` su SSD; disattivarlo durante la coda verificando l'arresto dei nuovi download.
   - Selezionare un `.stl` dentro uno `.zip` remoto nell'Inspector / QuickLook (`Spazio`), verificare richiesta conferma con dimensione esatta in MB, annullare (verificando **0 byte** scaricati), poi confermare e ruotare la mesh 3D in RAM; disconnettere il Wi-Fi/rete verificando la consultazione completa del catalogo e delle miniature in cache (`SC-006`).
5. **Scenario E — Spostamento/Rinomina su Dropbox & Continuità Tag/Miniature (`SC-004`):**
   - Applicare `+` e `×` nell'Inspector su un modello Dropbox, spostarlo/rinominarlo dal client web Dropbox, eseguire la sincronizzazione incrementale (`< 10 s`) e verificare conservazione integrale di miniatura in cache e override tag.
