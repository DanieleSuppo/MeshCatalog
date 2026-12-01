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
   **Esiti attesi coperti dalle suite unit/integration in `meshcatalog-core`:**
   - **Migrazione `006` & Backfill Incrementale (`FR-007`):** Apertura di un database M2 (`user_version = 5`) aggiorna a `user_version = 6` preservando modelli, file, miniature e `FTS5`; il worker di backfill classifica automaticamente i modelli con `taxonomy_version < TAXONOMY_RULES_VERSION` (inclusi i `cloud_placeholder` senza aprire file), preservando eventuali `user_override` ed esclusioni `is_excluded = 1`.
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
     - `override_model_tag` rifiuta coppie `(facet, slug)` sconosciute con `INVALID_TAG`; applica `add` ed `exclude`, aggiorna subito `models_fts` e `fingerprint_overrides`; un override su modello inizialmente privo di impronta (`fingerprint IS NULL`) viene sincronizzato appena l'impronta è calcolata e riagganciato dopo spostamento/rinomina di cartella pack o `.zip`.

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

Le tre ripetizioni native hanno passato 9 test ciascuna. Le fixture coprono fino a `50.010` righe per vista e, nel benchmark bilingue, `10.240` pack sintetici con cinque file ciascuno più le fixture di base. Nessun catalogo personale o credenziale Dropbox usati. `tauri dev` e gli scenari A–D non sono stati eseguiti: **T038 resta aperto**.

### Evidenza automatica — follow-up review F1–F4 (2026-12-01)

- **WSL2, patch su `9d40f52`:** `cargo fmt --all --check` e `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings` passati. `cargo test --locked -p meshcatalog-core --no-fail-fast`: **123 passati, 0 falliti, 1 ignorato** (`wgpu`). `npm test`: **53 passati**. `npm run build`: passato con l'avviso Vite sulle dimensioni del chunk Three.js.
- **Windows 11 Pro build `26300`, NTFS, `x86_64-pc-windows-msvc`:** copia isolata su NTFS locale, fuori da Dropbox. Test mirato `unresolved_renames_keep_corrections_without_restoring_them_to_a_copy_or_replacement`: exit `0` (`18,032 s`, compilazione inclusa). Build frontend: exit `0` (`10,796 s`). `cargo check --locked --workspace`: exit `0` (`4,392 s`). `cargo test --locked --workspace --no-fail-fast`: exit `0` (`53,843 s`), **130 passati, 0 falliti, 1 ignorato** (`wgpu`). `Cargo.lock` invariato.
- **F1, limite osservato:** rinomina reale di un pack misto e di uno ZIP mai analizzato, con `FILE_ATTRIBUTE_OFFLINE` sintetico su NTFS e guard Win32 reale. **4/4 correzioni** (un'aggiunta e un'esclusione per fixture) conservate in `unresolved_model_overrides`; **0/4 riassociate** dopo la rinomina. Nessuna correzione applicata alla copia residente o al sostituto ricreato allo stesso URI dopo la scomparsa. La migrazione `007` preserva le impronte e gli override registrati. Il registro delle correzioni non risolte non ha replay automatico.
- **Limite dell'identità OS:** `fsutil file queryfileid` sulla sola cartella **residente** dà lo stesso ID NTFS prima e dopo la rinomina e dopo la sostituzione del membro `OFFLINE`. Il probe POSIX rileva lo stesso limite per `dev/ino`. Il lookup Win32 guardato non espone l'ID del membro; l'ID del contenitore non prova la continuità del pack. Nessun fallback per nome/dimensione/data o impronta parziale.

Fixture sintetiche e profili di test isolati; nessun catalogo o Dropbox personale. Questa prova non misura i byte di rete su Dropbox reale né verifica gli scenari A–D in applicazione. **SC-004 non dimostrato per modelli senza identità verificata; T037 resta aperto per re-review e T038 resta aperto.**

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
2. Verificare l'aggiornamento immediato di ricerche e conteggi filtro; quindi chiudere/riavviare o simulare un aggiornamento regole, spostare e rinominare la cartella pack o l'archivio `.zip` in Esplora File e rieseguire la scansione.
3. **Esito atteso:** Il tag escluso (`×`) non ricompare dopo ri-scansione o spostamento; il tag aggiunto (`+`) resta associato al modello tramite `fingerprint_overrides`.
