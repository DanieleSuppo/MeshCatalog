# Quickstart & Validation Guide: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Branch**: `003-taxonomy-smart-folders` | **Date**: 2026-11-30  
**Plan**: [plan.md](./plan.md) | **Contracts**: [contracts/tauri-ipc.md](./contracts/tauri-ipc.md) | **Data Model**: [data-model.md](./data-model.md)

Questa guida definisce i prerequisiti, i comandi eseguibili di verifica automatica in **WSL2 (Linux)** e gli scenari di validazione end-to-end su **Windows 10/11 (`x86_64-pc-windows-msvc`)** per la Milestone M3.

---

## 1. Prerequisiti

### Su WSL2 (Pure-Rust Core, Taxonomy & Search Tests, Frontend Build & UI Tests)
- **Rust stable** (`cargo`, `rustc`, `rustfmt`, `clippy`) con `src-tauri/Cargo.lock` invariato (`serde_json` già presente).
- **Node.js 22 LTS** (`>= 22.12.0`) + `npm` con `node_modules` aggiornati da `package-lock.json`.
- Nessuna GPU o server X11/Wayland richiesto per i test di `meshcatalog-core` e `npm test`.

### Su Windows 10/11 (`x86_64-pc-windows-msvc`)
- Clone del repository su **NTFS locale fuori da cartelle sincronizzate Dropbox** (es. `C:\Dev\MeshCatalog` o `C:\Users\<utente>\MeshCatalog\git`) per evitare lock `EBUSY`.
- **Rust toolchain (`x86_64-pc-windows-msvc`)**, Visual Studio C++ Build Tools, Node.js LTS ed Edge WebView2 Runtime.

---

## 2. Validazione Automatica in WSL2 (Pure-Rust Core + Frontend)

1. **Formattazione, Lint e Test di `meshcatalog-core`:**
   ```bash
   export PATH="$HOME/.cargo/bin:$PATH"
   cargo fmt --all --check --manifest-path src-tauri/Cargo.toml
   cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
   cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
   ```
   Se `src-tauri/target` contiene artefatti di altre revisioni, prima dei check eseguire `cargo clean --manifest-path src-tauri/Cargo.toml -p meshcatalog-core` per non misurare binari obsoleti.
   **Esiti attesi coperti dalle suite unit/integration in `meshcatalog-core`:**
   - **Migrazioni `006`/`007` & Backfill Incrementale (`FR-007`):** Apertura di un database M2 (`user_version = 5`) aggiorna a `6` via `006`, poi a `7` via `007`, preservando modelli, file, miniature e `FTS5`. Lo slot `007` contiene solo un commento. Nuovi DB e upgrade v5/v6 arrivano a v7 senza `unresolved_model_overrides`. I v7 legacy conservano schema e righe senza lettura, scrittura o replay applicativi. Il backfill classifica i modelli con `taxonomy_version < TAXONOMY_RULES_VERSION` (inclusi i `cloud_placeholder` senza aprire file), preservando `user_override` ed esclusioni `is_excluded = 1`. La versione 3 corregge le classificazioni precedenti dell'alias `OPR`: un codice ambiguo non introduce un creator, mentre il contesto dello studio o del rilascio conferma l'alias.
   - **Classificazione 4-Segnali & Pulizia Titoli (`FR-001`..`FR-006`, `SC-001`):**
     - `AG_2025_03_Dwarves_King_Thror_32mm_Presupported_v2.zip` dentro `/Resina/Artisan_Guild/2025-03/` assegna `print_tech: resin`, `creator: artisan_guild`, `theme: fantasy`, `category: miniature`, `scale: 32mm`, `support_state: presupported`, tutti con `confidence >= 0.55` e `motivationIt` leggibile; `display_title` diventa `King Thror (Dwarves)` lasciando intatto `raw_name`.
     - `/Resina/FDM_Terrain/Bunker_Wall.stl` risolve il conflitto foglia verso `print_tech: fdm` e `category: scenery`.
     - Pack misti (presenza congiunta di file `presupported` e `unsupported`) producono `support_state: mixed`; file `.lys`/`.lyt` inducono `resin`; `.3mf` con piastra o `.gcode` inducono `fdm`; vocabolari strutturali distinguono `miniature`, `scenery`, `bust_statue`, `functional`.
     - Nomi di cartelle non censiti in `rules_v1.json` non creano nuovi `creator` dinamici ma restano ricercabili via `models_fts.path_tokens`.
     - Nomi composti solo da token tecnici (`presupported_v2_32mm.stl`) applicano il fallback non vuoto; tag sotto `0.55` non vengono applicati.
   - **Ricerca Bilingue IT↔EN, Facce Disgiuntive & Vista `Singoli File` (`FR-008`..`FR-010`, `SC-002`):**
     - Query italiane naturali (*"pupazzetti fantasy"*, *"scenari fantascienza"*, *"resina"*, *"filamento"*, *"già supportato"*, *"busti"*, *"città medievale"*, *"sci-fi marine"*) trovano i relativi modelli inglesi senza errori FTS5 in `< 100 ms` su catalogo simulato di `10.000+` modelli.
     - Selezioni multiple nella stessa faccia lavorano in `OR`, tra facce diverse in `AND`; `facetCounts` restituisce conteggi disgiuntivi coerenti; attivare una faccia con casella di ricerca vuota nasconde `subfolders` e mostra risultati ricorsivi sull'ambito attivo (`folderId` o radice).
     - Commutando su `Singoli File`, i file ereditano i tag del modello padre; le immagini sfuse (`model_id IS NULL`) restano visibili solo quando nessun filtro a faccia è attivo.
   - **Smart Folder Preview & Prune Cache (`FR-011`, `FR-012`):**
     - `refresh_folders` popola ricorsivamente `hero_thumb_id`, `preview_json` (max 3 secondarie distinte) e `scrub_json` (max 12 modelli campione) dando priorità ai modelli diretti e completando in round-robin dalle sottocartelle per diversità, rispettando la gerarchia Hero (`creator_image` non banner > `3mf_plate` > `lys_preview` > `wgpu_render` >= `2.000` triangoli).
     - `prune_orphan_cache` conserva tutte le miniature referenziate in `files.thumb_id`, `models.hero_thumb_id`, `folders.hero_thumb_id`, `folders.preview_json` e `folders.scrub_json`.
   - **Override Inline & Persistenza per Impronta (`FR-014`, `FR-015`, `SC-004`):**
     - `override_model_tag` rifiuta coppie `(facet, slug)` sconosciute con `INVALID_TAG`, applica `add` ed `exclude` e aggiorna subito `models_fts`. Scrive `fingerprint_overrides` quando l'impronta completa è disponibile. Se il record è ancora associato al modello quando acquisisce l'impronta, le correzioni seguono il contenuto verificato dopo spostamento/rinomina di pack o `.zip`. Se il record scompare prima, le correzioni senza impronta non vengono conservate né riattribuite; vedi Scenario D.

2. **Build TypeScript/Vite e Test UI Frontend:**
   ```bash
   npm ci
   npm run build
   npm test
   ```
   **Esiti attesi:**
   - Zero errori `tsc --noEmit`; bundle lazy di `ThreeViewport`/`three` invariato (nessuna importazione WebGL nelle card griglia).
   - Test automatici su `SourceSidebar` (filtri a facce raggruppati con conteggi disgiuntivi e toggle multipli), `FolderCard` (layout adattivo `0/1/2/3/4` anteprime, *Hover Scrub* orizzontale fino a 12 modelli con titolo inquadrato e ripristino on-leave, badge composizione), `InspectorPanel` (tooltip motivazione tag, pulsanti `×` / `+` limitati al vocabolario controllato, nessun tag editor libero e nessun controllo tag su immagini `modelId === null`) e `App` (continuità query + facce nel passaggio `Modelli / Pack` $\leftrightarrow$ `Singoli File` e reset scroll coerente).

---

## 3. Validazione End-to-End su Windows 10/11 (`x86_64-pc-windows-msvc`)

Eseguire su macchina Windows nativa dopo `git pull` su directory NTFS locale fuori da Dropbox:

```powershell
npm ci
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

### Evidenza automatica — regressione prestazionale FTS5 (2026-12-01)

- **Gate precedente (`46c45e8`, Windows nativo):** vista `Files`, cartella ricorsiva, `.st` in `109,3099 ms`; vista `Files`, `pupazzetti fantasy` con filtri in `109,2497 ms`. Entrambi superavano il limite invariato di `100 ms`.
- **Diagnosi con fixture sintetiche sul target MSVC:** `EXPLAIN QUERY PLAN` mostrava che totale e pagina ripetevano le `MATCH` FTS5 e l'espansione dai modelli padre ai file. La pagina univa anche sorgente, archivio padre e miniatura prima di `LIMIT`. In una ripetizione diagnostica, `.st` spendeva `27,52 ms` nel conteggio file e `30,51 ms` nella pagina; `pupazzetti fantasy` rispettivamente `18,50 ms` e `21,52 ms`, più `21,96 ms` per le facce. La patch condivide i candidati della vista attiva tra totale e pagina; carica i dettagli solo dopo `LIMIT/OFFSET`. Il piano finale su WSL2 mostra `MATERIALIZE matched` una volta per conteggio e pagina, seguito da `MATERIALIZE page` prima dei join di dettaglio. I conteggi disgiuntivi continuano a usare i propri candidati prima dei filtri per faccia.
- **WSL2:** `fmt --check` e `clippy --locked -D warnings` verdi. Baseline `9d40f52`, ricontata sommando le righe `test result` di tutte le suite Cargo: **120 passati, 0 falliti, 1 ignorato** (121 totali). Tre ripetizioni mirate precedenti, 9 test passati per ripetizione.
- **Windows 11 Pro build `26300`, NTFS locale, `x86_64-pc-windows-msvc`:** copia isolata aggiornata alla revisione Inspector `360dccb` con la patch. Build frontend: exit `0` in `8,153 s`. `cargo check --locked --workspace`: exit `0` in `2,699 s`. `cargo test --locked --workspace`: exit `0` in `46,359 s`, **127 passati, 0 falliti, 1 ignorato**. `Cargo.lock` invariato. Il test ignorato su entrambe le piattaforme richiede un adattatore nativo `wgpu`.

| Piattaforma, tre ripetizioni mirate | `Files`, cartella ricorsiva, `.st` (3 misure) | `Files`, `pupazzetti fantasy` (9 misure) | Massimo di tutte le query misurate |
| --- | ---: | ---: | ---: |
| WSL2 | `34,72–35,05 ms` | `33,27–37,27 ms` | `50,76 ms` |
| Windows nativo | `45,51–49,85 ms` | `45,82–56,59 ms` | `72,43 ms` |

Le tre ripetizioni native hanno passato 9 test ciascuna. Le fixture coprono fino a `50.010` righe per vista e, nel benchmark bilingue, `10.240` pack sintetici con cinque file ciascuno più le fixture di base. Nessun catalogo personale o credenziale Dropbox usati. `tauri dev` e gli scenari A–D non erano stati eseguiti al momento di questa verifica (chiusi successivamente con la validazione finale `T038`).

### Evidenza storica — follow-up review F1–F4 (2026-12-01)

Questi risultati precedono la decisione di interrompere l'archiviazione. Descrivono il vecchio binario v7, non il comportamento attuale.

- **WSL2, patch su `9d40f52` (conteggio `17ca83c` riconfermato dopo `cargo clean -p meshcatalog-core`):** `cargo fmt --all --check` e `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings` passati. `cargo test --locked -p meshcatalog-core --no-fail-fast`: **123 passati, 0 falliti, 1 ignorato** (`wgpu`). `npm test`: **53 passati**. `npm run build`: passato con l'avviso Vite sulle dimensioni del chunk Three.js.
- **Windows 11 Pro build `26300`, NTFS, `x86_64-pc-windows-msvc`:** copia isolata su NTFS locale, fuori da Dropbox. Test mirato `unresolved_renames_keep_corrections_without_restoring_them_to_a_copy_or_replacement`: exit `0` (`18,032 s`, compilazione inclusa). Build frontend: exit `0` (`10,796 s`). `cargo check --locked --workspace`: exit `0` (`4,392 s`). `cargo test --locked --workspace --no-fail-fast`: exit `0` (`53,843 s`), **130 passati, 0 falliti, 1 ignorato** (`wgpu`). `Cargo.lock` invariato.
- **F1, limite osservato:** rinomina reale di un pack misto e di uno ZIP mai analizzato, con `FILE_ATTRIBUTE_OFFLINE` sintetico su NTFS e guard Win32 reale. **4/4 correzioni** (un'aggiunta e un'esclusione per fixture) conservate in `unresolved_model_overrides`; **0/4 riassociate** dopo la rinomina. Nessuna correzione applicata alla copia residente o al sostituto ricreato allo stesso URI dopo la scomparsa. La migrazione `007` preserva le impronte e gli override registrati. Il registro delle correzioni non risolte non ha replay automatico.
- **Limite dell'identità OS:** `fsutil file queryfileid` sulla sola cartella **residente** dà lo stesso ID NTFS prima e dopo la rinomina e dopo la sostituzione del membro `OFFLINE`. Il probe POSIX rileva lo stesso limite per `dev/ino`. Il lookup Win32 guardato non espone l'ID del membro; l'ID del contenitore non prova la continuità del pack. Nessun fallback per nome/dimensione/data o impronta parziale.

Fixture sintetiche e profili di test isolati; nessun catalogo o Dropbox personale. Questa prova non misura i byte di rete su Dropbox reale né verifica gli scenari A–D in applicazione. All'epoca la prova non rispettava la formulazione precedente di SC-004 per i modelli senza identità verificata; T037 e T038 erano aperti.

### Evidenza storica — follow-up review D2–D6

Anche questi risultati di archiviazione appartengono al vecchio binario v7.

- **WSL2, patch su `17ca83c`:** dopo `cargo clean --manifest-path src-tauri/Cargo.toml -p meshcatalog-core`, `cargo fmt --all --check` e `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings` verdi. Run finale `cargo test --locked -p meshcatalog-core --no-fail-fast`: **124 passati, 0 falliti, 1 ignorato** (`wgpu`). Suite override mirata: **10 passati**. `npm run build` verde (warning chunk Three.js), `npm test`: **53 passati**.
- **Windows 11 Pro build `26300`, NTFS locale isolato, `x86_64-pc-windows-msvc`:** `C:\Users\dsupp\MeshCatalog\m3-d2-d6.e5kjyI`, fuori da Dropbox. Build frontend e `cargo check --locked --workspace` verdi. Suite override mirata: **10 passati**. Ripetizione finale `cargo test --locked --workspace --no-fail-fast`: **131 passati, 0 falliti, 1 ignorato** (`wgpu`). Lockfile invariati.
- **Tentativi precedenti:** durante la build nativa in parallelo, WSL2 ha superato il limite di `100 ms` in due test prestazionali (`.stl`: `132,89 ms`; `pupazzetti fantasy`: `102,37 ms`). Su Windows il primo run ha rilevato timestamp di directory aggiornati da NTFS dopo la creazione delle fixture. Il confronto ora rileva modifiche a percorsi, byte e timestamp dei file, senza dipendere dai timestamp delle directory. Un run Windows successivo ha misurato `filamento` in vista `Files` a `109,43 ms`; il rerun completo è passato senza modifiche alle query o alle soglie.
- **Esito funzionale:** su Windows le fixture usano `FILE_ATTRIBUTE_OFFLINE` sintetico e il guard Win32 reale. Dopo rinomina → residenza → due scansioni, **4/4 correzioni archiviate, 0/4 riapplicate**. Il tag `fantasy` già escluso torna come automatico e indicizzato; nessuna correzione viene attribuita al sostituto o alla copia residente. Rimozione e riaggiunta: **2/2 correzioni senza impronta conservate** senza copiare il percorso e **0/2 riapplicate**, anche dopo l'acquisizione dell'impronta. Entrambe le correzioni del modello residente tornano tramite `fingerprint_overrides`.

Questi check storici non includevano `tauri dev` o Dropbox reale e non chiudevano T037/T038.

### Evidenza automatica — batch tag pagina (#4), gate `6161b26` e harness layout Chromium (rilievi 2–3)

- **#4, incentivi e limiti del batch tag pagina (nessun difetto verificato al riesame):** a 96 risultati, le query per vocabolario e tag scendono da **133 a 2** in vista `Models` e da **37 a 1** in vista `Files` (una sola query batch con `json_each`, piano `SEARCH mt USING PRIMARY KEY`); ordinamento, detail, filtri legacy, FTS e facce invariati. Su **10.247 modelli e 51.210 file**, `Models` passa da `10,08–30,01 ms` a `9,34–29,41 ms`, `Files` da `22,90–51,75 ms` a `23,25–52,48 ms`: nessun sforamento dei `100 ms` nel campione, ma **nessun guadagno dimostrato in `Files`** (i DTO file non portano tag, quindi il batch salta la vista file).
- **Gate WSL2 valido per `6161b26`:** rieseguito su HEAD `6c251e4`, il cui delta rispetto a `6161b26` è limitato a `src-tauri/src/scanner_service.rs` (crate `meshcatalog-app`, non compilata da `-p meshcatalog-core`, nessun file frontend toccato). `cargo test --locked -p meshcatalog-core`: **131 passati, 0 falliti, 1 ignorato** (`wgpu`, 18 suite). `npm test` (`node --test`): **54 passati, 0 falliti**, exit `0`.
- **Windows MSVC, `6c251e4`:** il test mirato `startup_classifies_an_offline_placeholder_without_pending_graphics` passa con la versione corrente delle regole. Workspace nativo: **138 passati, 0 falliti, 1 ignorato** (`wgpu`). Su `6161b26`, le 165 misurazioni sintetiche di ricerca erano tutte sotto 100 ms (massimo 79,72 ms); non sono misure di frame-time WebView2.
- **Rilievo 2, correzione documentale in `data-model.md`:** `evidence_json.version` ora `2` (= `TAXONOMY_RULES_VERSION`, sia `'auto'` che `'user_override'`); `fingerprint_overrides.updated_at` documentato a unità mista (**µs** per le nuove scritture via `next_override_timestamp`, **s** per le righe legacy che ordinano sempre prima); `restore_fingerprint_overrides` salta il ripristino se esiste un'altra copia **residente** con la stessa impronta; le righe ripristinate portano `evidence_json.restored = true` (senza `editedAt`) e `export_fingerprint_overrides` non le riesporta mai.
- **Rilievo 3, riproduzione della prova layout Chromium con la fixture reale esistente (nessuna dipendenza aggiunta):**
  1. `npm run dev` (Vite, dipendenza già presente), poi aprire in Chromium/Chrome reale `http://localhost:1420/tests/fixtures/catalog.html?layout` (layout reale Chromium, non jsdom; il mock IPC serve la fixture `layout.mjs` con 18 livelli di albero e conteggi ricorsivi gonfiati).
  2. In console DevTools: `const { checkLayout } = await import('./check-layout.mjs'); await checkLayout(1); await checkLayout(1.25);` (impronta fisica `1366 × 768` a DPR 1). Variante headless senza nuove dipendenze npm: Chrome/Chromium con `--headless=new --remote-debugging-port=9222` pilotato via CDP usando solo `fetch`/`WebSocket` nativi di Node 22 (è la procedura usata al riesame: Chromium 158, zoom 1 e 1.25).
  3. La prova verifica 9 card (cartella/modello/file a 272/212/235 px più larghezza piena, senza clipping né `ellipsis` mancante), 18 livelli di albero leggibili, un solo asse di scroll nella sidebar con 6 facce, chip semantici, focus/Escape con ripristino del focus tra card e Inspector, pagina profonda virtualizzata (`< 50` card montate, nessun `canvas` WebGL in griglia) e switch di vista con reset dello scroll.
  4. `npm test` **non** esegue `check-layout.mjs` (non è un `*.test.mjs`): resta evidenza manuale/da harness, non un gate CI.
  5. Distinzione da **T038**: l'harness gira su fixture sintetica in Chromium generico e non prova Edge WebView2 né l'app reale; `T038` (validazione nativa `tauri dev` su `x86_64-pc-windows-msvc` con scenari A–D su catalogo reale) risultava aperto in quella fase ed è stato completato nella chiusura finale della milestone.

### Evidenza corrente — PR #6, patch su `1c17c03`

- **Test-first WSL2:** 9 regressioni in rosso prima della patch. Nuovi DB e upgrade v5/v6 creavano la tabella; il v7 legacy riceveva due nuove righe durante una scansione. `OPR` ambiguo perdeva il prefisso e il backfill saltava i cataloghi classificati con regole v2. Le tre suite mirate sono poi passate: **37 passati, 0 falliti**.
- **WSL2:** `cargo fmt --all --check`, `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings` e `cargo test --locked -p meshcatalog-core` con manifest `src-tauri/Cargo.toml` verdi. Core: **132 passati, 0 falliti, 1 ignorato** (adattatore `wgpu` nativo). Node `22.23.2`: `npm test` **54 passati**; `npm run build` verde con avviso Vite sulle dimensioni del chunk Three.js.
- **Windows build `26300.10075`, MSVC nativo:** copia sorgenti su NTFS locale `C:\Users\dsupp\MeshCatalog\m3-pr6-1c17c03.y4jfRD` fuori da Dropbox. Profilo locale e directory temporanea isolati. `cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace`: exit `0`; `cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace --no-fail-fast`: exit `0`, **139 passati, 0 falliti, 1 ignorato** (`wgpu`), incluso il probe WebView2 del protocollo miniature. Fixture `OFFLINE` sintetiche con guard Win32 reale; nessun catalogo, file utente o Dropbox personale. Lockfile invariati.
- **T037, audit I–V:** catalogo e cache sotto `app_local_data_dir`, scansione read-only nei test; classificatore, backfill, riepiloghi e override leggono i metadati dal catalogo senza aprire i segnaposto. Card da SQLite/cache senza WebGL; viewer on-demand in Inspector/QuickLook. Solo correzioni inline da vocabolario controllato con `INVALID_TAG`; impronte e override verificati persistono, i segnaposto a percorso invariato conservano gli override fino all'acquisizione dell'impronta. Nessuna dipendenza aggiunta; verifiche WSL2/MSVC verdi. La fixture v7 legacy viene popolata prima dell'apertura e conserva schema e righe dopo riapertura, scansioni e rimozione/riaggiunta della sorgente, senza replay da provenienza.
- **Rollback:** il vecchio binario v7 tenta ancora di scrivere nella tabella e non è automaticamente compatibile con cataloghi v7 creati o aggiornati senza di essa. `007` resta riservato; M4 parte da `008`.
- **T038 completato e approvato dall'operatore (2026-12-02):** validazione nativa su Windows 10/11 (`x86_64-pc-windows-msvc`, `npm run tauri -- dev`) e scenari reali Windows/Dropbox A–D completati con esito positivo su `26568cc` (`0 byte` scaricati sui segnaposto Dropbox *Online-Only*, ricerca naturale bilingue e facce disgiuntive `< 100 ms`, Smart Folder Card `1 Hero + 3 Thumbnails` + *Hover Scrub* fino a 12 modelli fluidi in WebView2 e persistenza correzioni inline `×`/`+`).

### Scenario A — Zero Idratazione & Read-Only su Segnaposto Dropbox *Online-Only* (`SC-005`)
1. Aprire una collezione mista contenente cartelle locali residenti e segnaposto Dropbox *Online-Only* (cartelle di creator, archivi `.zip` e `.stl` remoti).
2. Verificare il completamento del backfill tassonomico all'avvio e l'esecuzione di una scansione completa + ricerche bilingui + navigazione Smart Folder.
3. **Esito atteso:** **0 byte** scaricati dal cloud (verificabile da attività Dropbox / attributi NTFS *Online-Only* invariati); **0** file creati/modificati/estratti nelle cartelle utente; i segnaposto *Online-Only* ricevono i tag deducibili da percorso e nome e supportano correzioni inline nell'Inspector.

### Scenario B — Ricerca Bilingue IT↔EN, Facce Disgiuntive e Switch `Modelli / Pack` $\leftrightarrow$ `Singoli File` (`SC-001`, `SC-002`)
1. Su un catalogo con `10.000+` modelli reali (nomi prevalentemente inglesi), cercare *"pupazzetti fantasy"*, *"scenari fantascienza"*, *"resina"*, *"filamento"*, *"già supportato"*, *"città medievale"*.
2. Attivare filtri multipli nella stessa faccia (es. `Fantasy` + `Grimdark`) e tra facce diverse (`Resina` + `Miniatura`), quindi attivare un filtro a faccia con casella di ricerca vuota dalla radice e da dentro una cartella.
3. Commutare più volte tra **Modelli / Pack** e **Singoli File**.
4. **Esito atteso:** Latenza query `< 100 ms` (indicata anche nel badge `Query X ms` in barra superiore), risultati pertinenti su nomi inglesi, aggiornamento coerente dei conteggi disgiuntivi, passaggio immediato ai risultati ricorsivi senza Smart Folder quando almeno una faccia è attiva, e persistenza esatta di query e filtri tra le due viste.

### Scenario C — Smart Folder Card (`1 Hero + 3 Thumbnails`, *Hover Scrub*) & `< 16 ms` Scroll (`SC-003`)
1. Aprire la radice sorgente e una macro-cartella con sottocartelle annidate (es. `Resina` / `Artisan Guild`) oltre a cartelle con `0`, `1`, `2`, `3` e `12+` modelli.
2. Scorrere rapidamente la griglia con `10.000+` schede e muovere orizzontalmente il cursore sulle aree anteprima delle Smart Folder.
3. **Esito atteso:** Hero selezionata secondo priorità deterministica (render creator escludendo banner/loghi $\rightarrow$ `.3mf` plate $\rightarrow$ `.lys` preview $\rightarrow$ `wgpu` >= `2.000` tri), layout adattivo pulito sotto 4 anteprime, *Hover Scrub* fluido fino a 12 modelli con titolo aggiornato in overlay e ritorno alla vista iniziale on-leave, badge `Resina` / `FDM` e `SSD` / `Cloud` / `Misto` corretti, **0** contesti WebGL montati in griglia e frame budget `< 16 ms`.

### Scenario D — Correzione Inline Tag & Sopravvivenza a Spostamenti/Rinomine (`SC-004`)
1. Selezionare un modello nell'Inspector, verificare il tooltip con la motivazione italiana al passaggio/focus su un tag automatico, escludere un tag errato con `×` e aggiungerne uno dal vocabolario controllato con `+`.
2. Verificare l'aggiornamento immediato di ricerche e conteggi filtro. Chiudere/riavviare o simulare un aggiornamento regole.
3. **Con impronta già verificata:** spostare e rinominare il pack o lo ZIP in Esplora File e rieseguire la scansione. Il tag escluso non deve ricomparire e quello aggiunto deve restare associato tramite `fingerprint_overrides`.
4. **Senza impronta, percorso invariato:** correggere un pack con un membro *Online-Only* e uno ZIP *Online-Only* mai analizzato. Ri-scansionare allo stesso percorso senza idratare. Le correzioni devono restare associate. Dopo che l'utente rende residenti i file, scansionare per acquisire l'impronta; ripetere il passo 3 per verificare la persistenza dopo la rinomina.
5. **Rinomina prima dell'impronta:** ripetere con altri segnaposto, rinominarli prima che diventino residenti e scansionare. Rendere poi residente la destinazione dall'esterno dell'applicazione e scansionare di nuovo. Nessuna correzione deve trasferirsi al rinominato, a una copia residente o a un sostituto allo stesso URI originario. Il classificatore può riproporre come automatico un tag escluso sul vecchio record. Questo caso è fuori dalla garanzia di sopravvivenza dopo rinomina di `SC-004`.
6. **Controllo separato di rimozione sorgente:** rimuovere e riaggiungere una sorgente di prova con un modello residente e uno senza impronta. La rimozione svuota il catalogo della sorgente senza cambiare i file utente. Nessuna nuova archiviazione o riattribuzione per il modello senza impronta, neppure dopo acquisizione di un'impronta. Le correzioni già registrate per impronta tornano sul contenuto verificato. La rimozione non è una cancellazione integrale dei dati locali.
