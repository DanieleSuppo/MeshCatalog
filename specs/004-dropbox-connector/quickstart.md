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
- Registra un’app **Full Dropbox** con OAuth 2.0 PKCE, redirect URI esatto `http://localhost:53682/callback` e permessi `account_info.read files.metadata.read files.content.read`.
- Dalla root del repository, esegui una sola volta `Copy-Item .env.example .env` e inserisci la **App key pubblica** dopo `MESHCATALOG_DROPBOX_CLIENT_ID=`. Non usare l’App secret. Git ignora `.env`.
- A runtime ha priorità l’override opzionale `$env:MESHCATALOG_DROPBOX_CLIENT_ID`; seguono `.env` nella directory corrente, `.env` nella directory padre e infine la chiave incorporata in compilazione. `tauri build` incorpora la chiave dalla variabile di build o dal `.env` della root: non distribuire `.env` con il binario.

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
   - **Migrazioni `008`–`011` & Contratti (`FR-001`..`FR-016`):** Upgrade da `user_version = 7` (con e senza tabella legacy), `8`, `9` o `10` a `11` preservando catalogo e cursori. `010` conserva il contatore Range condiviso per revisione; le riserve legacy senza contatore iniziano esaurite. `011` riaccoda automaticamente i `.3mf` privi di miniatura (esclusi quelli annidati in `.zip` remoti) e le mesh `geometry_state = 'failed'`, ripulendo i vecchi avvisi superati senza toccare i budget Range o gli altri avvisi. Upgrade `008` preserva ID, `thumbnails` immutabili e `fingerprint_overrides`; round-trip DTO M4 (`sourceKind`, `DropboxAccountStatusDto`, `DropboxRemoteFolderDto`, `IndexerSettingsDto`) e retrocompatibilità JSON senza `sourceKind`.
   - **OAuth PKCE & Multi-Radice Non Sovrapposta (`FR-001`, `FR-002`):** Verifica generazione `S256`, `state` CSRF, redirect loopback esatto, rifiuto delle callback errate e della porta occupata, blocco account differente, `browse_dropbox_folders` non ricorsivo senza scritture DB, blocco `SOURCE_OVERLAP` su radici duplicate/incluse (`""` vs `"/Resina"`, `"/A"` vs `"/A/B"`, ma non `"/A"` vs `"/AB"`), conservazione sessione su rimozione singola sorgente e revoca/cancellazione sessione su `disconnect_dropbox_account` o rimozione dell'ultima sorgente Dropbox.
   - **Sync Iniziale + Incrementale & Grouping (`FR-003`, `SC-003`):** `list_folder` + `list_folder/continue` con salvataggio `cursor_token` solo dopo commit, gestione `409 reset`, gestione delta aggiunti/spostati/eliminati con riapplicazione di `grouping.rs` (esclusioni sistema + assorbimento cartelle tecniche) e misura `< 10 s` su `10.000+` file mock con `50` modifiche.
   - **Ispezione Chirurgica `HTTP Range` & Copertine (`FR-004`, `FR-005`, `SC-002`):** Su archivio `.zip` sintetico da `>= 500 MiB` (sparse mock reader) contenente `.stl`, `.lys`, `.lyt` e un `.png` creator + banner da ignorare, oltre a `.3mf` con `Metadata/plate_1.png` e immagini sfuse via `get_thumbnail_batch`:
     - Caso nominale: `InMemoryRangeReader::bytes_transferred()` risulta **< 2%** e indice/copertina sono presenti. Controprove: Central Directory fuori budget conserva la scheda senza entry; copertina Store fuori budget conserva l'indice e tenta una copertina valida più piccola. Entrambi i casi segnalano un esito parziale recuperabile, senza un nuovo Range per la stessa revisione a scansione successiva.
     - rifiuto esplicito se il trasporto restituisce `200 OK` su richiesta parziale (`REMOTE_RANGE_UNSUPPORTED`);
     - `refresh_hero` / `load_folder_previews` ordinano `dropbox_thumb` a priorità `1` con filtro `ignored_name`;
     - nessun file estratto su disco nelle cartelle utente;
     - archivi cifrati/corrotti generano avviso recuperabile senza bloccare la scansione né cancellare il modello.
   - **Passata 3 `render_cloud_stl_in_ram` (`FR-007`):**
     - Con toggle `false` (default): **0** download `.stl` remoti (`download_calls == 0`).
     - Attivando il toggle su sorgente già indicizzata: scarica/estrae in RAM al massimo **1** mesh rappresentativa entro `100 MiB`/`3M` tris per i soli modelli scoperti (inclusi quelli dentro `.zip` remoti via `Range`), salta modelli con foto/plate/lys e modelli oltre soglia, e interrompe immediatamente nuovi download quando il toggle torna `false`. Riaprire SQLite tra Passate 2 e 3: una sola quota cumulativa; con residuo insufficiente il catalogo resta leggibile e non parte il Range eccedente. Due connessioni concorrenti non possono spendere lo stesso residuo.
   - **Tassonomia, Impronta Cloud & Isolamento Intra-Sorgente (`FR-008`, `FR-009`, `SC-004`):**
     - `effective_storage("zip_entry", Some("dropbox_remote")) == "dropbox_remote"` e `apply_taxonomy` legge i membri interni dei `.zip` remoti classificando correttamente `/Resina/Artisan_Guild/King_Thror_32mm_Presupported.zip`.
     - Spostamento/rinomina su Dropbox con `content_hash` invariato preserva miniatura in cache e tutte le correzioni inline (`+` / `×`), agganciando anche override differiti, senza contaminare una sorgente `local_dir` coesistente con segnaposto `cloud_placeholder` (prefisso `dropbox:` su `models.fingerprint`).
   - **Viewer On-Demand & Protezione Placeholder (`FR-013`, `FR-014`):**
     - `cloud_placeholder` (anche dentro `.zip` locale) continua a restituire `CLOUD_PLACEHOLDER_BLOCKED` con **0 byte** letti.
     - Mesh locali residenti e `dropbox_remote` (anche in ZIP): accesso diretto fino a 1 GiB e 15M triangoli; una conferma oltre una delle soglie; blocco oltre 2 GiB o 25M. Verificare annullamento e caricamento in RAM. Per originali non-mesh Dropbox mantenere la richiesta separata con peso in MB.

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
     - `InspectorPanel` e `ViewerAsset`: 0 byte alla selezione 2D, apertura esplicita secondo FR-013, annullamento remoto, fallback 2D per piastre senza mesh e blocco dei segnaposto. Verificare che gli errori dell’Inspector compaiano nella barra avvisi con sorgente e percorso; in QuickLook restano chiudibili nel dialog.

---

**Evidenza WSL2 per T016–T023:** suite mirate Range/tassonomia 11/11; suite core 164 passati, 1 test GPU già ignorato; formattazione e Clippy puliti. Il caso nominale da 500 MiB riusa i 65.578 byte di coda; Zip64 con commento massimo usa tre Range. Directory e copertina Store fuori budget non causano il trasferimento del blocco eccedente. Trasloco ZIP e pack conserva miniature senza nuovi fetch. `npm test` 56/56; `npm run build` riuscito. Nessun collaudo con account Dropbox reale in questo passaggio.

**Evidenza storica T024–T030 (prima della revisione FR-013):** WSL2: suite core 172 passati, 1 test GPU già ignorato; `cargo fmt --all --check` e Clippy puliti. Ricerca e facce su 10.247 modelli misti: massimo 55,02 ms nel run isolato, oltre alla prova del filtro Dropbox; la stessa prova è risultata oltre budget durante una build concorrente. Suite UI 62/62; TypeScript/Vite riusciti, viewport Three.js nel chunk lazy. Test offline confermano 0 richieste Dropbox senza consenso con toggle acceso e spento, blocco NTFS anche con consenso, Range mirati, limiti e interruzione di una risposta Range bloccata. Su Windows nativo, in copia temporanea su NTFS: `cargo check --offline --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-app --tests` e `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-app --lib` (8/8) riusciti. Nessun avvio GUI, account Dropbox reale, misura del frame time o prova di idratazione reale in questo passaggio; resta il gate T038.

**Evidenza T031–T036:** WSL2: `cargo fmt --all --check`, Clippy con `-D warnings` e suite core `178` passati, `1` ignorato (GPU). Test offline: toggle OFF senza richieste, arresto tra modelli, niente download per i quattro tipi di copertina, limite byte/triangoli, scelta unica della parte principale, sprite a quattro frame e Range cumulativo dopo riapertura di SQLite. `npm ci`, TypeScript/Vite e `npm test` (`63/63`) riusciti. L'entry importa `ThreeViewport` dinamicamente; il solo viewport importa il chunk `three` (warning Vite sulla dimensione, non sulla separazione). Su Windows nativo, in copia temporanea su NTFS: `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-app --lib` (`9/9`), inclusi persistenza, accodamento della sola Passata 3 e toggle OFF. Review T037 e scenari reali T038 non eseguiti in quel passaggio.

### Riscontro review M4 (T037 — in attesa di recheck)

1. **Cancellazioni incrementali:** la sincronizzazione ricorsiva imposta `include_deleted: true`, anche dopo reset del cursore. Non dipende dalla semantica implicita del flag omesso. Il test offline verifica i parametri e la rimozione dell’intero ramo dal catalogo; la cancellazione su un account reale resta parte di T038.
2. **Ripresa dopo rete o annullamento:** una Passata 2 interrotta lascia l'archivio pendente. `archive_recovery_keeps_members_and_persistent_range_charges` copre errore di rete leggendo l'indice, annullamento durante la copertina ZIP e rate limit durante la copertina `.3mf`. La scansione successiva mantiene gli ID dei membri e completa le anteprime se resta budget. La riserva rimane atomica e condivisa con la Passata 3; nessun rimborso dei Range interrotti o azzeramento del ledger. I test coprono anche addebiti concorrenti su connessioni SQLite distinte e budget esaurito dopo la rimozione e riscoperta della stessa revisione.
3. **`409 not_found`:** la [specifica Dropbox, `GetTemporaryLinkError.path`](https://github.com/dropbox/dropbox-api-spec/blob/ca33884894f9b5572204ab945a1b394e855ee915/files.stone#L1063-L1069) usa `LookupError`. Il trasporto converte `not_found` annidato o diretto in `FILE_NOT_FOUND`; Passata 2 chiude l'archivio senza accodarlo per un retry. `conflict_not_found_is_terminal_without_retry` verifica una sola chiamata per entrambe le forme e preserva `409 reset`. La suite Range verifica `failed`, il messaggio per il file mancante e nessuna nuova richiesta alla Passata 2 successiva. Prima della correzione il `409` generico aveva il codice rete, ma non passava per il ramo del backoff HTTP.
4. **Crash:** la stessa regressione interrompe l'elaborazione ZIP dopo il commit dei membri e riapre SQLite; membri e spesa restano intatti. Copre anche il recupero di un precedente `index_pass=2, preview_state='pending'` su `.3mf`. Con la nuova scrittura l'esito finale e la chiusura delle anteprime ZIP sono atomici. La ripresa avviene alla successiva scansione Dropbox, non avvia traffico automatico all'apertura dell'app.
5. **Maiuscole:** il picker conserva `pathNormalized` per la navigazione e usa `pathDisplay` per registrare la sorgente. Il test App verifica browse su `/stampa` e aggiunta di `/Stampa`; i test core verificano percorso visualizzato e controlli di sovrapposizione indipendenti dal case. Nessun campo IPC cambia.
6. **Zip64:** nessuna modifica al parser. [PKWARE APPNOTE §4.3.14.1](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT) esclude i 12 byte iniziali dal campo dimensione. La formula esistente `offset_eocd64 + 12 + size == offset_locator` include quindi il settore estensibile. `zip64_with_maximum_comment_uses_three_ranges_and_preserves_coordinates` passa anche con `size > 44`, estrae la voce corretta con tre Range per l'indice e rifiuta una dimensione incoerente di un byte.

**Gate WSL2 della correzione:** Rust 1.100.0, Node 22.23.2. `cargo fmt --all --check`, Clippy core `--locked --all-targets -- -D warnings`, test core `--locked` (**180 passati, 1 ignorato GPU**), `npm test` (**63/63**) e `npm run build` riusciti. Nessun `openssl-sys` nell'albero Cargo core (`normal,build`). Restano i warning non bloccanti Three.js nei test e dimensione chunk in Vite; il viewport resta caricato a richiesta. Recheck indipendente T037 e prova Windows con Dropbox reale T038 ancora aperti.

**Chiusura review T037:** il recheck indipendente su `bab0483` ha verificato la richiesta esplicita di cancellazioni sia all’avvio sia dopo reset del cursore. Il test di regressione ora verifica anche l’ultima `list_folder` emessa dopo reset (suite sync 4/4). Il picker resta non ricorsivo e non richiede voci cancellate.

**Gate automatico Windows su `bab0483`:** clone NTFS isolato, target nativo MSVC. `npm ci` e `cargo check --locked` workspace riusciti. Primo `cargo test --locked`: ricerca `Files "filamento"` in 102,5871 ms contro il limite di 100 ms. Secondo run workspace: 190 passati, 1 ignorato (GPU). Test DPAPI passato con credenziali sintetiche. Smoke Tauri: finestra MeshCatalog e WebView2 attivi, Vite HTTP 200; uscita pulita. Il budget di ricerca non è dimostrato in modo stabile. T038 resta aperto: nessun account reale o cartella Dropbox locale utilizzati; scenari A–E e prestazioni UI reali non verificati.

**Ottimizzazione query `queries.rs` post-`5feee7c` (schema `user_version = 10` e contratti DTO/IPC invariati):** rifattorizzato `Selection` in `src-tauri/crates/meshcatalog-core/src/db/queries.rs` per omettere predicati di scope superflui, filtrare le faccette lato modello prima dell'espansione sui file, usare l'indice di cartella su browse con faccette e calcolare `facet_counts` in una singola scansione contigua di `model_tags`. Su WSL2 debug (`m3_bilingual_search_and_facets_tests`, stessa fixture 10k): `Files "filamento"` scende da `51,49–52,66 ms` (`5feee7c`) a `35,63–40,16 ms`, `Files "pupazzetti fantasy"` a `31,86–35,39 ms`, `Files ""` (`folder=Some(2)`) a `21,54–22,68 ms`, `Models "pupazzetti fantasy"` a `22,66–25,67 ms`; `fts5_perf_50k_tests` resta entro `47,06 ms`. Gate WSL2 dopo l'ultima modifica: `cargo fmt --all --check`, `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked -p meshcatalog-core` (**180 passati, 1 ignorato GPU**), `npm test` (**63/63** con Node `v22.23.2`) e `npm run build` verdi. Restano da rieseguire i gate su Windows nativo e gli scenari reali `T038`.

**Chiusura gate nativo Windows e collaudo reale E2E (T038 — commit `b1ff8b0`):** WSL2 offline verde (`cargo fmt --all --check`, `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked -p meshcatalog-core` con `214` passati e `2` ignorati, `npm test` con `80` passati e `npm run build` riuscito). Su Windows 10/11 nativo (`x86_64-pc-windows-msvc`, clone NTFS fuori da Dropbox), `cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc` ha superato **`225` test, `0` falliti, `2` ignorati** (test GPU dedicato e test idle-deadline `> 30 s`), inclusi `DpapiSecretStore` reale, protocollo WebView2 `meshcatalog-thumb://`, `fts5_perf_50k_tests` e `populated_10k_catalog_meets_search_and_facet_budget_in_both_views` (`< 100 ms` già al primo run). Collaudo GUI reale (`npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked`) superato sull'intera raccolta (`67.888` file Dropbox / `4.238+` modelli, **0 byte** idratati nei segnaposto locali *Online-Only*, **0** scritture nelle cartelle utente/Dropbox): OAuth 2.0 PKCE tramite `.env` + custodia DPAPI, quota Range `< 2%` (`SC-002`), smantellamento automatico del pack categoria su `02 - Resina` (`0` ri-download), estrazione copertine `.3mf` standard OPC e Bambu Studio (`Metadata/thumbnail.png`, `Auxiliaries/.thumbnails/thumbnail_3mf.png`, `Metadata/plate_*.png`), parsing streaming Zip64/OPC `.3mf` (`100–323 MiB`) e `.stl` pre-supportati in Passata 3 RAM + viewer 3D diretto (`<= 1 GiB` / `<= 15M` triangoli), e barra unificata `ScanNoticeCenter`.

## 3. Checklist di Collaudo Nativo Windows 10/11 (`x86_64-pc-windows-msvc`)

Eseguire su Windows nativo dopo `git pull` su directory NTFS locale fuori da Dropbox:

```powershell
# Una tantum, dalla root, prima della build. Non sovrascrivere una configurazione esistente.
if (-not (Test-Path .env)) {
    Copy-Item .env.example .env
    notepad .env  # Inserisci la App key, salva e chiudi prima di proseguire.
}
npm ci
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

### Scenari Reali E2E (Gate Finale Prima di Chiudere M4)

1. **Scenario A — OAuth PKCE Reale, Custodia DPAPI & Multi-Radice Non Sovrapposta (`FR-001`, `FR-002`):**
   - Collegare l'account Dropbox tramite browser di sistema; verificare assenza di richieste password in app e creazione del solo file cifrato sotto `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi`.
   - Navigare il selettore cartelle livello-per-livello e provare ad aggiungere una radice sovrapposta (atteso errore `SOURCE_OVERLAP` chiaro), poi aggiungere due radici disgiunte.
2. **Scenario B — Coesistenza SSD + Segnaposti *Online-Only* + Connettore Diretto Dropbox (`SC-001`, `FR-014`):**
   - Tenere aperta una sorgente locale con cartella Dropbox sincronizzata *Online-Only* e aggiungere la sorgente diretta Dropbox.
   - Verificare tramite attività sincronizzazione Dropbox e attributi file NTFS che **0 byte** vengano idratati nella cartella locale Dropbox e **0** file vengano scritti/estratti nelle cartelle utente.
   - Su un catalogo esistente, annotare ID, hash, revisioni e miniature dei tre `.3mf` sciolti nella categoria `02 - Resina`. Eseguire **Scansiona** senza variazioni Dropbox e ripetere in locale con sottocartelle Online-Only. Verificare tre modelli singoli con copertine, tag e correzioni individuali, archivi autonomi, immagini sciolte solo in **Singoli File** e nessun pack di categoria. Controllare che la riparazione non richieda download, richieste di miniature o idratazioni NTFS. Un pack autentico con `Presupported/` opaca deve restare intatto.
3. **Scenario C — Archivi `.zip`/`.3mf` Remoti & Banda `< 2%` (`SC-002`):**
   - Indicizzare uno `.zip` remoto `>= 500 MB` con copertina creator e file `.stl`/`.lys` che rientrano nel budget; verificare tutti i file interni, copertina e banda `< 2%`. Ripetere con una copertina Store oppure una directory che eccedono il budget: verificare l'avviso parziale, la scheda ancora ricercabile, i byte effettivi sotto il tetto e nessun nuovo Range automatico per la stessa revisione.
4. **Scenario D — Toggle `renderCloudStlInRam`, Apertura Viewer 3D On-Demand & Modalità Offline (`FR-007`, `FR-013`, `SC-005`, `SC-006`):**
   - Verificare a toggle spento che nessun `.stl` venga scaricato; attivarlo e verificare la generazione della sola miniatura `.webp` 4-viste per un pack nudo senza scritture `.stl` su SSD; disattivarlo durante la coda verificando l'arresto dei nuovi download.
   - Con il toggle spento, selezionare una mesh Dropbox da 200 MiB nella griglia: **0 byte**. Attivare `Carica vista 3D` e ripetere a cache fredda con QuickLook (`Spazio`), anche per uno STL in ZIP e un 3MF con XML oltre 600 MiB. Fino a 1 GiB e 15M triangoli inclusi: nessun prompt. Verificare peso, indicatore di attività e `Annulla download` per tutta la durata del trasferimento. Annullare a metà e controllare che il traffico cessi senza file locali. Ripetere su rete lenta con trasferimento attivo per oltre 30 s.
   - Per un `.3mf` con una grande parte XML compressa da 153–323 MiB, verificare finestre Range fino a 16 MiB (circa 10–21 richieste per la parte, intestazione locale inclusa, oltre alla lettura della directory). Le passate automatiche mantengono i limiti di SC-002.
   - Provare file locali residenti e remoti oltre 1 GiB fino a 2 GiB oppure oltre 15M fino a 25M triangoli: una sola conferma con MB/GB e triangoli se noti. Rifiutare prima del download per peso e verificare **0 byte**; poi accettare e ruotare la mesh. Se il conteggio emerge durante il parsing, non chiedere una seconda conferma. Oltre 2 GiB o 25M: blocco. Verificare sempre **0 byte** sui segnaposto NTFS. Ripetere con toggle attivo, poi disconnettere la rete e consultare catalogo e miniature in cache (`SC-006`).
5. **Scenario E — Spostamento/Rinomina su Dropbox & Continuità Tag/Miniature (`SC-004`):**
   - Applicare `+` e `×` nell'Inspector su un modello Dropbox, spostarlo/rinominarlo dal client web Dropbox, eseguire la sincronizzazione incrementale (`< 10 s`) e verificare conservazione integrale di miniatura in cache e override tag.
