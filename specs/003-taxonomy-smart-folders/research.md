# Research & Architectural Decisions: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Branch**: `003-taxonomy-smart-folders` | **Date**: 2026-11-30 | **Spec**: [spec.md](./spec.md)  
**Baseline Codebase**: `main` (`migrations.rs` a `user_version = 5` con `005_m2_zup_and_sliced_3mf.sql`)

Questo documento risolve tutte le decisioni tecniche della Milestone M3 ancorandole al codebase Rust/TypeScript consolidato in M1–M2 e agli invarianti della [Costituzione](../../.specify/memory/constitution.md).

---

## Decision 1: Dizionario Versionato Incorporato (`rules_v1.json`) senza Nuove Dipendenze

- **Decisione:** Incorporare il vocabolario controllato e le regole tassonomiche in un file JSON versionato dentro il crate core — `src-tauri/crates/meshcatalog-core/src/taxonomy/rules_v1.json` — caricato una sola volta a compile-time tramite `include_str!` e deserializzato in `LazyLock<TaxonomyDictionary>` usando `serde` + `serde_json` (già presenti in `meshcatalog-core/Cargo.toml`), con costante pubblica `pub const TAXONOMY_RULES_VERSION: i64 = 1;`.
- **Rationale:**
  - Evita qualsiasi nuova dipendenza Cargo (`serde_yaml`, `toml`, ecc.) mantenendo invariato `Cargo.lock` e i tempi di compilazione su WSL2 e Windows MSVC.
  - Garantisce determinismo assoluto: il binario non dipende da file esterni su disco modificabili o corruttibili e non introduce alcun meccanismo UI di modifica regole (Principio IV).
  - La sincronizzazione verso la tabella SQLite `tags` avviene in modo idempotente all'apertura del catalogo (o al completamento della migrazione `006`): ogni coppia `(facet, slug)` definita in `rules_v1.json` viene inserita/aggiornata con `label_it` e `label_en` senza alterare gli `id` esistenti referenziati da `model_tags` e `fingerprint_overrides`.
- **Struttura di `rules_v1.json`:**
  1. **6 Facce Ortogonali Controllate (`facets`):**
     - `print_tech`: `resin` (`Resina` / `Resin`), `fdm` (`FDM` / `FDM`), `unknown` (`Sconosciuta` / `Unknown`).
     - `category`: `miniature` (`Miniatura` / `Miniature`), `scenery` (`Scenario` / `Scenery`), `creature_vehicle` (`Creatura / Veicolo` / `Creature / Vehicle`), `bust_statue` (`Busto / Statua` / `Bust / Statue`), `base_bit` (`Basetta / Bit` / `Base / Bit`), `functional` (`Funzionale` / `Functional`).
     - `theme`: `fantasy` (`Fantasy` / `Fantasy`), `scifi` (`Fantascienza` / `Sci-Fi`), `grimdark` (`Grimdark` / `Grimdark`), `historical` (`Storico` / `Historical`), `horror` (`Horror` / `Horror`), `cyberpunk_modern` (`Cyberpunk / Moderno` / `Cyberpunk / Modern`), `anime_pop` (`Anime / Pop` / `Anime / Pop`), `everyday_tech` (`Tecnico / Quotidiano` / `Everyday / Tech`).
     - `support_state`: `presupported` (`Pre-supportato` / `Pre-supported`), `unsupported` (`Senza supporti` / `Unsupported`), `mixed` (`Misto` / `Mixed`), `slicer_project` (`Progetto slicer` / `Slicer Project`).
     - `scale`: `28mm` (`28mm` / `28mm`), `32mm` (`32mm` / `32mm`), `75mm` (`75mm` / `75mm`), `1_10` (`1:10` / `1:10`), `1_6` (`1:6` / `1:6`), `terrain_28mm` (`Terreno 28mm` / `28mm Terrain`).
     - `creator`: vocabolario controllato versionato degli studi/autori censiti con `slug`, `labelIt`, `labelEn`, elenco `aliases` normalizzati (es. `ag` $\rightarrow$ `artisan_guild`, `opr` $\rightarrow$ `onepagerules`, `loot` $\rightarrow$ `loot_studios`, `archvillain` $\rightarrow$ `archvillain_games`, `stationforge` $\rightarrow$ `stationforge`, `titan_forge`, `cast_n_play`, `printables`, `makerworld`, `gridfinity`, ecc.) e `priors` opzionali su `theme` e `print_tech`. Nomi di cartelle non censiti **non** creano nuovi slug `creator` dinamici (Chiarificazione Q5) e restano ricercabili via `models_fts.path_tokens`.
  2. **Pesi Path e File (`weights`):** pesi base per livello gerarchico (macro-cartella antenata, cartella intermedia, segmento foglia/nome modello, estensione/struttura file interni) e bonus di prossimità foglia.
  3. **Pattern Data/Release (`releasePatterns`):** regex deterministiche per isolare ed escludere dal titolo e dal matching semantico i token temporali/di rilascio (`2024-11`, `2025_03`, `Nov24`, `March_2025`, `Vol.12`, `Wave_3`, `Release_04`).
  4. **Regole di Espansione Bilingue IT↔EN (`queryExpansions`):** tabella di concetti e frasi naturali italiane/inglesi mappate verso coppie `(facet, slug)` semantiche e sinonimi FTS5 (es. `"pupazzetti"` $\rightarrow$ `category:miniature` + `(miniature, figurine, hero, warrior, character, squad, infantry)`; `"scenari"` $\rightarrow$ `category:scenery` + `(terrain, scenery, ruin, building, wall, dungeon, tabletop, tile)`; `"fantascienza"` $\rightarrow$ `theme:scifi` + `(scifi, space, starship, mech, cyber, marine, alien, galaxy)`; `"già supportato"` $\rightarrow$ `support_state:presupported` + `(presupported, supported)`).
- **Alternative considerate:**
  - *File YAML/TOML esterno letto a runtime:* scartato per aggiunta di parser esterni non necessari e rischio di configurazione manuale/corruzione utente in contrasto con il Principio IV.
  - *Regole hardcoded sparse in più moduli Rust:* scartato perché rende meno leggibili e verificabili i pesi, i sinonimi bilingui e gli incrementi di `TAXONOMY_RULES_VERSION`.

---

## Decision 2: Motore di Classificazione a 4 Segnali e Pulizia `display_title`

- **Decisione:** Implementare in `meshcatalog-core/src/taxonomy/` un classificatore deterministico puro (`classify_model(input: &ClassificationInput) -> ClassificationOutput`) alimentato dai soli metadati già in catalogo (zero aperture file su disco in questa fase, garantendo **0 byte** scaricati su `cloud_placeholder`).
- **Pipeline dei 4 Segnali:**
  1. **Segnale 1 — Ereditarietà Gerarchica dal Path con Prevalenza di Foglia:**
     - Scompone il percorso relativo dalla radice della sorgente fino al nome del contenitore (`raw_name`) in segmenti ordinati `0..N-1` (dove `N-1` è la foglia/modello).
     - Separa prima i pattern di data/release (`2025_03`, `Nov24`, `Vol.12`) e normalizza separatori (`_`, `-`, `.`).
     - Valuta per ciascun segmento le parole chiave del dizionario e gli alias `creator`.
     - **Meccanismo di prevalenza della foglia:** i segnali provenienti dai segmenti più vicini alla foglia ricevono un moltiplicatore crescente per prossimità e un peso strutturale superiore sui conflitti di una stessa faccia esclusiva (`print_tech`: `resin` vs `fdm`). Esempio: in `/Resina/FDM_Terrain/Bunker_Wall.stl`, `/Resina/` apporta un prior antenato per `resin` (`~0.78`), mentre il segmento foglia `FDM_Terrain` + `.stl` scenico apporta `fdm` con prossimità foglia (`~0.95` vs antenato attenuato a `~0.42`), facendo prevalere `print_tech: fdm` e `category: scenery`.
     - Per facce multi-valore (`theme`, `scale`, e in casi multi-scala/multi-tema), tutti i valori che superano la soglia `0.55` vengono mantenuti ordinati per confidenza decrescente.
  2. **Segnale 2 — Euristiche Strutturali sui File Contenuti:**
     - Opera sull'elenco `(rel_path, filename, ext)` dei `files` associati al modello (già estratti in Passata 1–2, inclusi gli entries della Central Directory degli `.zip` locali e, in M4, remoti). Per modelli `cloud_placeholder` senza membri esplosi (`single_file` o `.zip` non ispezionati localmente), usa esclusivamente `raw_name`, percorso e `primary_ext`.
     - **Tecnologia & Supporti:**
       - Presenza di `.lys`/`.lyt` $\rightarrow$ forte segnale `print_tech: resin` + `support_state: slicer_project` (e `presupported` se accompagnato da token di supporto).
       - Token nei nomi/sottocartelle (`presupported`, `pre-supported`, `pre_supported`, `ps_`, `supp`, `hollow`, `chitu`, `supported`) vs token negativi (`unsupported`, `no_support`, `no-supports`, `raw`, `un-supported`). Se all'interno dello stesso pack/archivio sono presenti **entrambi** gruppi chiaramente distinti (almeno un file/sottocartella `presupported` e almeno uno `unsupported`), `support_state` viene risolto deterministicamente in **`mixed`** (`Misto`) con motivazione esplicita, anziché etichettare il pack come solo pre-supportato.
       - Presenza di `.3mf` (in particolare con `Metadata/plate_*.png` o prefisso `plate_`) o `.gcode` $\rightarrow$ forte segnale `print_tech: fdm` (e `slicer_project` per `.gcode` / `.3mf` affettati `*.gcode.3mf`).
     - **Categoria da vocabolario parti:**
       - `scenery`: `wall`, `floor`, `tile`, `roof`, `pillar`, `ruin`, `door`, `gate`, `bunker`, `corridor`, `openlock`, `terrain`, `bridge`, `scatter`.
       - `miniature`: `head`, `torso`, `cape`, `sword`, `shield`, `pose`, `hero`, `warrior`, `mini`, `squad`, `base_25mm` (combinato con parti figura).
       - `bust_statue`: `bust`, `plinth`, `pedestal`, `statue`, `chibi` (in assenza di basette wargame multi-modello).
       - `base_bit`: `base`, `bases`, `basetta`, `topper`, `bitz`, `bits`, `pauldrons`, `weapons_pack` (quando il pack contiene solo basette/bit senza corpo principale).
       - `creature_vehicle`: `dragon`, `monster`, `tank`, `mech`, `vehicle`, `aircraft`, `ship`, `mount`, `steed`, `boss`.
       - `functional`: `bracket`, `holder`, `mount`, `tray`, `insert`, `spool`, `gridfinity`, `skadis`, `case`, `hinge`, `knob`, `organizer`, `clip`, `stand`, `box`.
  3. **Segnale 3 — Pulizia `display_title` (`scanner/title.rs` esteso):**
     - Estende le funzioni esistenti in `src-tauri/crates/meshcatalog-core/src/scanner/title.rs` (`display_title`, `contextual_display_title`) integrando i pattern del dizionario `rules_v1.json`:
       - Riconosce ed estrae prefissi studio/creator noti (es. `AG_` $\rightarrow$ `Artisan Guild`, `OPR_` $\rightarrow$ `OnePageRules`, `LS_` $\rightarrow$ `Loot Studios`), date di rilascio (`2025_03`, `2024-11`, `Nov24`), estensioni (`.zip`, `.stl`, `.3mf`, `.lys`), token di scala (`32mm`, `1_10`), stato supporti (`Presupported`, `Unsupported`) e suffissi di versione (`v2`, `rev1`).
       - Quando il nome ripulito segue la rimozione di un prefisso studio/release riconosciuto da `rules_v1.json` (es. `AG_2025_03_`) e un token di collezione/fazione noto precede un soggetto multi-token (es. `Dwarves_King_Thror`), formatta il titolo pulito preservando il contesto leggibile tra parentesi: `King Thror (Dwarves)`, preservando invece nomi normali come `"Dragon Pack"` (compatibilità con `grouping_and_exclusions_tests.rs`) e mantenendo intatto `raw_name` su `models.raw_name`.
       - **Fallback non vuoto:** per `single_file` e `zip_archive`, se la rimozione di tutto il rumore tecnico lascia stringa vuota (es. `presupported_v2_32mm.stl`), ripiega sul nome grezzo privato della sola estensione finale e con separatori ripetuti normalizzati a spazio singolo (es. `presupported v2 32mm`), mentre per `folder_pack` mantiene il ripiego sul `raw_name` non vuoto (preservando `"[Creator]_32mm_v2.stl"`), garantendo sempre `display_title` non vuoto.
  4. **Segnale 4 — Confidenza Normalizzata, Soglia `0.55` ed Evidenza:**
     - Tutti i punteggi per coppia `(facet, slug)` sono normalizzati nell'intervallo `[0.0, 1.0]` tramite saturazione calibrata (somma pesata dei segnali distinti cappata a `1.0`).
     - Solo i tag con `confidence >= 0.55` vengono persistiti con `origin = 'auto'`.
     - Eccezione controllata per `print_tech`: se né `resin` né `fdm` raggiunge `0.55`, il motore assegna `print_tech: unknown` (`Sconosciuta`) con `confidence = 0.55` e motivazione `"Nessun segnale Resina o FDM sopra soglia 0,55"` (salvo esclusione esplicita `is_excluded = 1` o presenza di un `user_override` `resin`/`fdm`). Questo rispetta contemporaneamente `FR-001`, `FR-005` (`0%` tag sotto `0.55`), `SC-001` e gli Edge Case.
     - Ogni tag automatico salva `evidence_json` con struttura JSON deterministica e un campo `motivationIt` leggibile in italiano per il tooltip nell'Inspector (es. `"Ereditato da cartella 'Resina/Artisan_Guild' (+ file .lys)"`).
- **Alternative considerate:**
  - *Classificatore ML/embedding locale in M3:* esplicitamente rimandato a v2+ (`M5`, CLIP/ONNX su miniature) per evitare pesi binari, dipendenze runtime e latenze di inferenza in M3.

---

## Decision 3: Parser Query Bilingue IT↔EN, Facce Disgiuntive e Semantica `Singoli File`

- **Decisione:** Introdurre un modulo dedicato `taxonomy/query_parser.rs` invocato da `Database::search_catalog`, che converte `query.text` e `query.facets` in:
  1. **Gruppi semantici bilingui + clausola FTS5 sicura**;
  2. **Predicati booleani per facce** (`OR` interno alla stessa faccia, `AND` tra facce diverse);
  3. **Query disgiuntive per `facetCounts`** per ciascuna delle 6 facce.
- **Funzionamento del Parser Bilingue (`parse_bilingual_query`):**
  - Normalizza la query utente (trim, lowercase, normalizzazione apostrofi/trattini: `sci-fi` $\rightarrow$ `sci fi`, `pre-supportato` $\rightarrow$ `pre supportato`). L'eventuale variante unita (es. `pre-supported` $\rightarrow$ `presupported`) viene usata **esclusivamente** per il lookup concettuale contro `queryExpansions`, mai come termine obbligatorio aggiuntivo `FTS5` `AND` (preservando query su nomi con trattini come `"King-Thror"`).
  - Riconosce prima espressioni multi-parola IT/EN (es. `"già supportato"`, `"senza supporti"`, `"con supporti"`, `"busto statua"`, `"progetto slicer"`, `"sci fi"`, `"post apocalittico"`), poi i singoli token residui.
  - Per ogni token o frase mappata nel dizionario bilingue (`queryExpansions`), genera un **gruppo concettuale** in `AND` tra gruppi diversi; ogni gruppo soddisfa via sub-select `EXISTS` / `IN (SELECT rowid FROM ... WHERE ... MATCH ...)` (evitando `MATCH` diretto dentro `OR` su `CROSS JOIN`):
    - `(modello possiede il tag attivo corrispondente a (facet, slug))` **OR** `(match FTS5 su uno qualsiasi dei sinonimi IT/EN espansi del concetto)`.
    - Per token non presenti nel dizionario (es. nomi propri come `"thror"`, `"bunker"`, nomi di cartelle non censite, estensioni `"3mf"`), genera un match FTS5 diretto con quoting sicuro: ogni termine alfanumerico estratto con regex `[\p{L}\p{N}\p{M}]+` viene racchiuso tra virgolette doppie con operatore prefisso (`"termine"*`), azzerando il rischio di errori di sintassi FTS5 su caratteri come `-`, `:`, `.`, `/`, `'` o accenti (`unicode61 remove_diacritics 2` gestisce nativamente `città` $\leftrightarrow$ `citta`).
- **Logica Facce, Scope Ricorsivo & `Singoli File`:**
  - **Combinazione facce (Chiarificazione Q1):**
    - Dentro la stessa faccia `F`: `OR` tra gli slug selezionati (`EXISTS (SELECT 1 FROM model_tags mt JOIN tags t ON t.id=mt.tag_id WHERE mt.model_id = m.id AND mt.is_excluded = 0 AND t.facet = ? AND t.slug IN (...))`).
    - Tra facce diverse `F1`, `F2`, ...: `AND` (tutti i predicati di faccia attivi devono essere soddisfatti).
  - **Passaggio automatico a risultati ricorsivi (Chiarificazione Q2):**
    - Definito `has_active_facets = query.facets.values().any(|v| !v.is_empty())`.
    - `is_filtered = !browse || has_active_facets` (dove `browse = query.text.trim().is_empty()`).
    - Quando `has_active_facets` è `true` (anche con `query.text` vuoto):
      - `subfolders` viene restituito vuoto (`[]`, nascondendo le Smart Folder);
      - la ricerca opera ricorsivamente sull'ambito attivo: se `query.folder_id` è `Some(fid)`, usa `SUBTREE` ricorsiva di `fid`; se `None`, usa l'intero catalogo (rispettando `sourceFilter`/`sourceId`);
      - `items` viene sempre popolato (superando il vecchio guardia M1 `if !browse || query.folder_id.is_some()` che alla radice con testo vuoto ometteva `items`).
  - **Conteggi disgiuntivi (`facetCounts`, Chiarificazione Q1):**
    - Per ciascuna delle 6 facce `F`: si calcolano i conteggi di ogni valore `(F, slug)` su **modelli distinti** (o sui modelli abbinati in scope) applicando `query.text` + `folderId` subtree + `sourceFilter`/`sourceId` + **tutti gli altri filtri di faccia `G != F`**, ignorando le selezioni correnti su `F`.
    - L'ordine dei conteggi in `facetCounts[F]` segue l'ordine canonico del vocabolario (o conteggio decrescente per `creator` con filtro opzionale lato UI) e restituisce tutte le opzioni con `count > 0` più eventuali opzioni attualmente selezionate su `F` (anche a `0`) per non far scomparire un filtro attivo dall'interfaccia.
  - **Semantica vista `Singoli File` (`ViewMode::Files`):**
    - Un file con `files.model_id IS NOT NULL` eredita automaticamente `model_tags` e i tag semantici del proprio modello padre tramite `LEFT JOIN models m ON m.id = i.model_id`.
    - Quando `query.text` è valorizzato in `ViewMode::Files`, un file corrisponde se `(i.rowid IN (SELECT rowid FROM files_fts WHERE files_fts MATCH ...))` **oppure** `(il suo modello padre soddisfa il gruppo concettuale tramite model_tags o match FTS5 ristretto alle colonne {title path_tokens tags_it_en} di models_fts — escludendo esplicitamente file_tokens così i nomi dei file fratelli nel pack non contaminano la ricerca granulare dei singoli pezzi)`. In questo modo cercare *"pupazzetti fantasy"* in `Singoli File` fa emergere i pezzi di un modello fantasy anche se chiamati `sword.stl`, mentre cercare un nome di file specifico (es. `"replacement"`) restituisce il solo file corrispondente (`zip_and_incremental_tests.rs`).
    - Le immagini sfuse (`files.model_id IS NULL`) non hanno modello né tag di modello: restano visibili in `ViewMode::Files` **solo quando nessun filtro a faccia è attivo** (`!has_active_facets`) e rispettano la query testuale su `files_fts` quando presente.
- **Performance:** Con indici dedicati su `model_tags(model_id, is_excluded)`, `model_tags(tag_id, is_excluded)` e `models_fts` `FTS5`, le 6 query aggregate per `facetCounts` + conteggi totali + pagina `LIMIT 96` in una singola transazione WAL restano ampiamente sotto `100 ms` su `10.000+` modelli (`SC-002`).
- **Alternative considerate:**
  - *Conteggi congiuntivi stretti (includendo `F` nel calcolo di `F`):* scartato in Clarify Q1 perché azzera le altre opzioni nella stessa faccia impedendo selezioni multiple `OR` intuitive.
  - *Tabella `file_tags` duplicata per ogni singolo file:* scartata perché moltiplica inutilmente i record SQLite (50k–200k file) quando `files.model_id` fornisce già l'ereditarietà diretta 1:N con un indice primario.

---

## Decision 4: Smart Folder Ricorsive (`1 Hero + 3 Thumbnails` + *Hover Scrub* fino a 12) a `< 16 ms`

- **Decisione:** Precalcolare deterministicamente in `writer::refresh_folders` (bottom-up lungo l'albero delle cartelle, dall'altezza massima verso la radice) per ogni cartella visibile:
  1. `hero_thumb_id` (già presente su `folders`);
  2. `preview_json` (array JSON di massimo 3 `thumb_id` secondari distinti dalla Hero);
  3. `scrub_json` (array JSON di massimo 12 voci `{ "modelId": i64, "displayTitle": String, "thumbId": i64 }`);
  4. `summary_json` esteso con conteggi ricorsivi di modelli `resin` e `fdm`, oltre ai conteggi `local` / `cloud` / formati già esistenti.
- **Algoritmo di Campionamento Ricorsivo (Chiarificazione Q3):**
  - Per ciascuna cartella `F`:
    - Si costruisce la lista ordinata dei candidati **diretti** di `F`: modelli con `folder_id = F.id` dotati di `hero_thumb_id IS NOT NULL`, ordinati per qualità/priorità Hero deterministica (`creator_image` non banner $\rightarrow$ `3mf_plate` $\rightarrow$ `lys_preview` $\rightarrow$ `wgpu_render` evitando `< 2.000` triangoli quando esistono mesh più ricche, tie-break `display_title COLLATE NOCASE, id`).
    - Se `F` ha meno di 12 candidati (o 0 modelli diretti, come nelle radici *Resina* o *Artisan Guild*), si completano i candidati campionando **in round-robin deterministico** dai campioni già precalcolati delle sottocartelle figlie visibili (ordinate per `name COLLATE NOCASE, id`), estraendo il 1° modello di ogni sottocartella prima di passare al 2° di ciascuna e così via, garantendo massima **diversità visiva tra sottocartelle** ed evitando di saturare la Smart Folder con un solo pack figlio.
    - Si deduplica per `model_id` (e per `thumb_id` nella coppia `hero` + `mosaicThumbnails`).
    - Da questa lista ordinata di al più 12 modelli campione (`scrub_items`):
      - `hero_thumb_id` = `scrub_items[0].thumb_id` (se la cartella ha modelli diretti con miniatura, il migliore diretto; altrimenti il miglior campione ricorsivo).
      - `mosaic_thumb_ids` (salvati in `preview_json`) = i successivi fino a **3** `thumb_id` distinti tra loro e da `hero_thumb_id` (preferendo modelli di sottocartelle diverse quando disponibili).
      - `scrub_items` (salvati in `scrub_json`) = fino a **12** voci `{ modelId, displayTitle, thumbId }`.
  - **Quando viene eseguito `refresh_folders`:**
    - Alla fine di Passata 1/2 (`write_groups`, `finish_scan`), dopo batch di Passata 2 `write_previews` / Passata 3 `write_geometry` (aggiornando le cartelle coinvolte e i loro antenati, o a fine scansione prima di `prune_orphan_cache`) e dopo `run_pending_taxonomy` / `override_model_tag` (per mantenere aggiornati i badge `Resina` / `FDM` su ogni cartella).
- **Rendering Frontend Zero-WebGL (`FolderCard.tsx`):**
  - Nessuna query extra per card: `search_catalog` restituisce in `subfolders` i campi già risolti `heroThumbnail`, `mosaicThumbnails`, `scrubItems`, `resinModelCount`, `fdmModelCount`, `originKind`.
  - Tutte le immagini usano `convertFileSrc(String(thumb.id), 'mcthumb')` (immutabili, cachate da WebView2). Se `thumb.frameCount === 4` (sprite `wgpu_render` `1024×256`), il riquadro mostra la prima vista `256×256` tramite CSS `background-size: 400% 100%; background-position: 0% 0%` (riutilizzando lo stesso pattern di `ThumbnailPreview` senza duplicare richieste o creare canvas).
  - **Layout Adattivo (< 4 anteprime):**
    - `0` anteprime: riquadro informativo pulito con icona cartella/cloud, titoli campione `folder.sampleTitles` (conservando la compatibilità visiva con `catalog-browser.test.mjs` / `catalog-scroll-reset.test.mjs`) e badge riepilogativi, zero `<img>`/`<canvas>` rotti.
    - `1` anteprima: sola Hero a piena larghezza del blocco bento.
    - `2` o `3` anteprime: Hero principale + colonna destra adattata a 1 o 2 slot senza celle vuote spezzate.
    - `4+` anteprime: Bento completo `1 Hero + 3 Thumbnails`.
  - **Hover Scrub Cartella:** su `onPointerMove` (ignorando `pointerType === 'touch'`), calcola l'indice `Math.floor((clientX - left) * scrubItems.length / width)` e aggiorna uno state/attributo CSS leggero locale alla card mostrando la preview del modello corrispondente e un'etichetta overlay con `scrubItems[idx].displayTitle`; `onPointerLeave` ripristina immediatamente l'assetto Hero + 3 Thumbnails iniziale. Zero istanze WebGL, zero layout thrashing (`< 16 ms` in `@tanstack/react-virtual`).
- **Alternative considerate:**
  - *Calcolo ricorsivo Smart Folder a runtime dentro `search_catalog`:* scartato perché su alberi profondi e migliaia di sottocartelle aumenterebbe la latenza di navigazione oltre il budget `< 16 ms` / `< 100 ms`.
  - *Esclusione di modelli figli di sottocartelle (`direct only`):* scartato in Clarify Q3 perché lascerebbe vuote le cartelle macro (es. `Resina`, `Artisan Guild`, `2025-03`).

---

## Decision 5: Backfill Tassonomico Incrementale all'Avvio & Sync Differita di `fingerprint_overrides`

- **Decisione:** Aggiungere `models.taxonomy_version INTEGER NOT NULL DEFAULT 0` (migrazione `006`) e un worker leggero di backfill/reclassificazione automatica eseguito in background all'avvio dell'app e al termine dell'indicizzazione (`Passata 2`), combinato con la sincronizzazione immediata o differita di `fingerprint_overrides`.
- **Ciclo di Vita `taxonomy_version` & `resume_pending_taxonomy`:**
  - Ogni modello esistente da M1/M2 riceve `taxonomy_version = 0` dalla migrazione `006`.
  - In `ScannerService::resume_pending_at_startup` (e come step di Passata 2), oltre a `sources_with_pending_graphics()` (che guarda i file residenti con `preview_state = 'pending'` / `geometry_state = 'pending'`), il sistema avvia il backfill tassonomico interrogando direttamente `models WHERE taxonomy_version < TAXONOMY_RULES_VERSION` — **indipendentemente** da `sources_with_pending_graphics()` e senza richiedere `db.local_source_root()`, così che anche sorgenti offline/cloud-only o **modelli `cloud_placeholder`** vengano classificati dai soli metadati SQLite con **0 byte** scaricati dal cloud.
  - Elabora in batch (es. 250 modelli per transazione) cedendo tra un batch e l'altro e rispettando `CancellationToken` / `PauseGate` se associato a una scansione; aggiorna solo i tag `origin = 'auto'` dove non esiste una riga `is_excluded = 1` o `origin = 'user_override'`, aggiorna `display_title`, imposta `taxonomy_version = TAXONOMY_RULES_VERSION`, sincronizza `models_fts` (diffando anche `tags_it_en` dentro il guard `NOT EXISTS` di `sync_model` così le ri-scansioni invariate mantengono `0` scritture FTS) e aggiorna `refresh_folders`, emettendo `indexer://batch_updated`.
  - Inoltre, `reconcile_move`, `write_groups` e `write_analysis` (quando cambia la struttura/membri di uno `.zip`) azzerano `models.taxonomy_version = 0` sui modelli spostati o modificati così Passata 2 li riclassifica sul nuovo percorso/contenuto preservando tutte le righe `user_override` e `is_excluded = 1`.
- **Ciclo di Vita `override_model_tag` & Aggancio Differito per Impronta:**
  1. Quando l'utente invoca `override_model_tag(modelId, facet, slug, action)`:
     - Valida `(facet, slug)` in `tags`: se inesistente restituisce `IpcError::InvalidTag` (`INVALID_TAG`).
     - Verifica `models.id = modelId`: se inesistente restituisce `IpcError::ModelNotFound`.
     - **Azione `'add'`:** esegue `INSERT INTO model_tags(model_id, tag_id, origin, confidence, is_excluded, evidence_json) VALUES(?1, ?2, 'user_override', 1.0, 0, ...) ON CONFLICT(model_id, tag_id) DO UPDATE SET origin='user_override', confidence=1.0, is_excluded=0, evidence_json=excluded.evidence_json`. Se `facet == 'print_tech'` e `slug` è `'resin'` o `'fdm'`, rimuove l'eventuale auto-tag fallback `('print_tech', 'unknown')` su quel modello.
     - **Azione `'exclude'`:** esegue `INSERT INTO model_tags(model_id, tag_id, origin, confidence, is_excluded, evidence_json) VALUES(?1, ?2, 'user_override', 1.0, 1, ...) ON CONFLICT(model_id, tag_id) DO UPDATE SET origin='user_override', confidence=1.0, is_excluded=1, evidence_json=excluded.evidence_json`.
     - **Sync immediata vs differita su `fingerprint_overrides`:**
       - Se `models.fingerprint IS NOT NULL`, aggiorna subito `fingerprint_overrides(fingerprint, tag_id, is_excluded, updated_at)`.
       - Se `models.fingerprint IS NULL` (modello `cloud_placeholder` o in attesa di Passata 2), l'override resta persistito su `model_tags` con `origin = 'user_override'` e viene propagato in `fingerprint_overrides` appena Passata 2 valorizza `models.fingerprint`!
     - Rigenera subito `models_fts.tags_it_en` per `model_id` e aggiorna `summary_json` della cartella/antenati così filtri, ricerca e badge sono coerenti al millisecondo successivo.
  2. **Riconciliazione Spostamenti/Rinomine in Passata 2 (`finish_scan` / `reconcile_move`):**
     - `reconcile_move(original, destination)` preserva la riga `original` su `models` (e con essa tutti i suoi `model_tags`) e reimposta `taxonomy_version = 0` così Passata 2 aggiorna i tag `auto` sul nuovo percorso mantenendo intatti `user_override` ed esclusioni.
     - Se invece una cartella o `.zip` è stato rimosso e reinserito con nuovo `model_id` ma medesimo `fingerprint`, `finish_scan` applica automaticamente tutte le righe di `fingerprint_overrides` corrispondenti a `models.fingerprint` (`ON CONFLICT(model_id, tag_id) DO UPDATE`) prima/durante la classificazione, e fa il flush inverso di eventuali `user_override` pendenti verso `fingerprint_overrides`.
- **Alternative considerate:**
  - *Bloccare l'override finché `models.fingerprint` non è pronto:* scartato in Clarify Q4 perché impedirebbe di correggere tag sui segnaposto *Online-Only* in v1/M3 prima di M4.
  - *Classificare sincronamente tutto dentro `Database::open` all'avvio:* scartato perché rallenterebbe l'apertura della finestra su cataloghi di `50.000+` modelli; il backfill asincrono in background mantiene l'apertura istantanea.
