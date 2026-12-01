---

description: "Actionable, dependency-ordered task list for Milestone M3: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (003-taxonomy-smart-folders)"
---

# Tasks: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Input**: Design documents from `/specs/003-taxonomy-smart-folders/`  
**Prerequisites**: `plan.md` (required), `spec.md` (required), `data-model.md`, `contracts/tauri-ipc.md`, `research.md`, `quickstart.md`, `.specify/memory/constitution.md` (v1.0.1)

**Tests**: Included explicitly for `meshcatalog-core` (pure-Rust unit, integration, and `10,000+`-model performance tests verifiable on WSL2 Linux via `cargo test`) and frontend verification (`tsc --noEmit`, Vite build chunk check, and `node --test` + `jsdom` in `tests/taxonomy_and_smart_folders.test.mjs`) per `plan.md` and `quickstart.md`.

**Organization**: Tasks are grouped into Setup, Foundational prerequisites, User Stories (`US1`–`US4`, ordered by priority `P1` then `P2` from `spec.md`), and Polish & Cross-OS Verification.

## Format: `[ID] [P?] [Story?] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story mapping (`[US1]`, `[US2]`, `[US3]`, `[US4]`; omitted in Setup, Foundational, and Polish phases)
- Exact file paths and verbatim data-model/contract constraints are specified in every task description.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Establish the compile-time versioned taxonomy dictionary module and M3 frontend theme tokens for Smart Folder Bento, *Hover Scrub*, sidebar facet filters, and inline Inspector tag pills without adding new Cargo or npm dependencies.

- [X] T001 Author the versioned controlled taxonomy dictionary in `src-tauri/crates/meshcatalog-core/src/taxonomy/rules_v1.json` defining all 6 orthogonal facets (`print_tech`: `resin`, `fdm`, `unknown`; `category`: `miniature`, `scenery`, `creature_vehicle`, `bust_statue`, `base_bit`, `functional`; `theme`: `fantasy`, `scifi`, `grimdark`, `historical`, `horror`, `cyberpunk_modern`, `anime_pop`, `everyday_tech`; `support_state`: `presupported`, `unsupported`, `mixed`, `slicer_project`; `scale`: `28mm`, `32mm`, `75mm`, `1_10`, `1_6`, `terrain_28mm`; `creator`: closed list of known studios with normalized `aliases` and optional `priors`), each entry with `slug`, `labelIt`, `labelEn`, plus `weights` (path ancestor/intermediate/leaf multipliers and file-structure weights), `releasePatterns` (regexes isolating release/date tokens like `2024-11`, `2025_03`, `Nov24`, `Vol.12`), part vocabularies, and bilingual `queryExpansions` IT↔EN rules
- [X] T002 [P] Create `src-tauri/crates/meshcatalog-core/src/taxonomy/mod.rs` exposing `pub const TAXONOMY_RULES_VERSION: i64 = 1;`, loading `rules_v1.json` at compile time via `include_str!("rules_v1.json")` and `LazyLock<TaxonomyDictionary>` (`serde_json`), and providing controlled vocabulary/facet lookup helpers; export `pub mod taxonomy;` in `src-tauri/crates/meshcatalog-core/src/lib.rs`
- [X] T003 [P] Extend `src/styles/theme.css` with M3 layout and component styles: Smart Folder Bento grid (`1 Hero + 3 Thumbnails` plus adaptive `0`/`1`/`2`/`3`-preview states without broken boxes), *Hover Scrub* indicator bar and framed `displayTitle` overlay, folder composition/origin badges (`Resina`/`FDM`, `SSD`/`Cloud`/`Misto`), `SourceSidebar` `FILTRI AUTOMATICI` 6-facet checkbox/pill groups with counts, and `InspectorPanel` inline tag pills, `motivationIt` tooltip, `×` exclude button, and `+` controlled picker

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Additive SQLite migration `006` (`user_version = 6`), idempotent controlled `tags` seeding on DB open, M3 `IpcErrorCode` and Rust/TS DTO extensions, IPC wrappers, and migration/contract verification tests that MUST be complete before any User Story implementation begins.

**⚠️ CRITICAL**: No user story work can begin until this phase is complete.

- [X] T004 Author additive SQLite migration `src-tauri/crates/meshcatalog-core/migrations/006_m3_taxonomy_and_smart_folders.sql` (`user_version = 6`) adding `ALTER TABLE models ADD COLUMN taxonomy_version INTEGER NOT NULL DEFAULT 0;`, `ALTER TABLE folders ADD COLUMN scrub_json TEXT;`, `CREATE INDEX idx_models_taxonomy_version ON models(taxonomy_version, source_id);`, and `CREATE INDEX idx_model_tags_model ON model_tags(model_id, is_excluded);`; register `006_m3_taxonomy_and_smart_folders.sql` in `MIGRATIONS` in `src-tauri/crates/meshcatalog-core/src/db/migrations.rs` so upgrading from M2 (`user_version = 5`) preserves all existing `sources`, `folders`, `models`, `files`, `thumbnails`, `file_references`, `models_fts`, and `files_fts` IDs
- [X] T005 Extend `Database::open` in `src-tauri/crates/meshcatalog-core/src/db/mod.rs` (via an idempotent helper in `src-tauri/crates/meshcatalog-core/src/db/writer.rs`) to seed and synchronize all controlled `(facet, slug, label_it, label_en)` entries from `rules_v1.json` into `tags` using `ON CONFLICT(facet, slug) DO UPDATE SET label_it = excluded.label_it, label_en = excluded.label_en` while preserving existing `tags.id` values and exposing zero user-driven `tags` insertion paths
- [X] T006 [P] Extend `IpcErrorCode` and `IpcError` in `src-tauri/crates/meshcatalog-core/src/error.rs` with `IpcErrorCode::InvalidTag` (`"INVALID_TAG"`) and `IpcError::InvalidTag` for rejecting non-controlled `(facet, slug)` pairs in `override_model_tag`
- [X] T007 [P] Extend `src-tauri/crates/meshcatalog-core/src/contracts.rs` with `#[serde(rename_all = "snake_case")]` enums (`FacetKey` `'print_tech' | 'category' | 'theme' | 'support_state' | 'scale' | 'creator'`, `TagOrigin` `'auto' | 'user_override'`, `FolderOriginKind` `'local' | 'cloud' | 'mixed'`, `TagOverrideAction` `'add' | 'exclude'`) and `#[serde(rename_all = "camelCase")]` structs (`TaxonomyTagDto`, `ModelTagDto` with `confidence` `[0.55..1.0]` / `1.0` and `motivationIt`, `FolderScrubItemDto`), plus additive fields on `FolderCardDto` (`heroThumbnail`, `mosaicThumbnails`, `scrubItems`, `resinModelCount`, `fdmModelCount`, `originKind`), `ModelCardDto` (`#[serde(default)] tags: Vec<ModelTagDto>`), and `ModelDetailDto` (`#[serde(default)] tags: Vec<ModelTagDto>`)
- [X] T008 [P] Extend TypeScript DTOs in `src/types/catalog.ts` (`FacetKey`, `TagOrigin`, `FolderOriginKind`, `TagOverrideAction`, `TaxonomyTagDto`, `ModelTagDto`, `FolderScrubItemDto`, `FacetCountDto`, `IpcErrorCode` `'INVALID_TAG'`, additive fields on `FolderCardDto`, `ModelCardDto`, `ModelDetailDto`, and `SearchQuery.facets`), add `list_taxonomy_tags` and `override_model_tag(modelId, facet, slug, action)` IPC wrappers in `src/api/tauriClient.ts`, and map `'INVALID_TAG'` to an Italian error message in `src/api/useCatalogRead.ts`
- [X] T009 [P] Add migration `005 -> 006` upgrade and controlled `tags` seeding tests (asserting `user_version = 6`, preserved M1/M2 `models`/`files`/`thumbnails`/`FTS5` IDs, `models.taxonomy_version = 0`, `folders.scrub_json = NULL`, both new indexes, and idempotent `tags.id` preservation across reopens) in `src-tauri/crates/meshcatalog-core/tests/foundation_db.rs`, and add M3 DTO + `INVALID_TAG` serialization tests (updating the strict `assert_wire` `ModelCardDto` fixture at `L21` with `"tags": []`) in `src-tauri/crates/meshcatalog-core/tests/foundation_contracts.rs`
- [X] T010 [P] Update shared frontend IPC fixtures in `tests/fixtures/catalog.mjs` (adding `heroThumbnail`, `mosaicThumbnails`, `scrubItems`, `resinModelCount`, `fdmModelCount`, `originKind` on folders, `tags` on models/details, and `list_taxonomy_tags` / `override_model_tag` command handlers) and verify existing contract tests (including `list_taxonomy_tags` and `override_model_tag` wire assertions) in `tests/tauriClient.test.mjs` remain green

**Checkpoint**: Foundation ready — `catalog.db` migrates from `user_version = 5` via `006` to `6`, then via `007` to `7` (T039). Tags are seeded from `rules_v1.json` and all M3 Rust/TS contracts and `INVALID_TAG` error mappings are locked.

---

## Phase 3: User Story 1 - Classificazione automatica multi-segnale e pulizia titoli (Priority: P1) 🎯 MVP

**Goal**: Automatically classify every model across all 6 orthogonal facets (`print_tech`, `category`, `theme`, `support_state`, `scale`, `creator`) using the 4-signal engine (`>= 0.55` confidence threshold + Italian `motivationIt`), clean `display_title` with non-empty fallback while preserving `raw_name`, classify `cloud_placeholder` models strictly from path/name (`0` bytes downloaded), and run non-blocking incremental startup backfill for models with `taxonomy_version < TAXONOMY_RULES_VERSION` without overwriting `user_override` or `is_excluded = 1` rows.

**Independent Test**: Run `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test m3_taxonomy_classifier_tests` in WSL2 verifying 4-signal classification, leaf-proximity conflict override, `.lys`/`.lyt`/`mixed`/`.3mf`/part heuristics, controlled `creator` closed vocabulary, `>= 0.55` cutoff, title cleaning & non-empty fallback, `0`-byte `cloud_placeholder` classification, incremental `taxonomy_version` backfill, and `>= 90%` accuracy on the validation set (`SC-001`).

### Tests for User Story 1 (WSL2 Pure-Rust Verification)

- [X] T011 [P] [US1] Write pure-Rust unit & integration tests in `src-tauri/crates/meshcatalog-core/tests/m3_taxonomy_classifier_tests.rs` verifying: 6-facet classification of `/Resina/Artisan_Guild/2025-03/AG_2025_03_Dwarves_King_Thror_32mm_Presupported_v2.zip` (`print_tech: resin`, `creator: artisan_guild`, `theme: fantasy`, `category: miniature`, `scale: 32mm`, `support_state: presupported`, all `confidence >= 0.55`, Italian `motivationIt`, `display_title = "King Thror (Dwarves)"` with intact `raw_name`); leaf-proximity override (`/Resina/FDM_Terrain/Bunker_Wall.stl` -> `print_tech: fdm`, `category: scenery`); Signal 2 file-structure heuristics (`.lys`/`.lyt` -> `resin` + `slicer_project`/`presupported`, joint `presupported`+`unsupported` files -> `support_state: mixed`, `.3mf` plate/`.gcode` -> `fdm`, part vocabularies distinguishing `miniature`/`scenery`/`bust_statue`/`base_bit`/`creature_vehicle`/`functional`); closed `creator` vocabulary (unlisted folder names never promoted to `creator` tags yet indexed in `models_fts.path_tokens`); `0%` tags persisted below `0.55` (with `print_tech: unknown` fallback at `0.55` only when neither `resin` nor `fdm` >= `0.55`); noise-only title fallback (`presupported_v2_32mm.stl` -> `"presupported v2 32mm"`); `0`-byte path/name classification on `cloud_placeholder`s via `MockMetadataInspector`; non-destructive background `taxonomy_version` backfill on M2 rows; and `>= 90%` accuracy on a heterogeneous validation corpus (`SC-001`)

### Implementation for User Story 1

- [X] T012 [P] [US1] Extend `display_title` and `contextual_display_title` in `src-tauri/crates/meshcatalog-core/src/scanner/title.rs` to strip recognized studio/creator prefixes (`AG_`, `OPR_`, `LS_`, etc. from `rules_v1.json`), release/date tokens (`2025_03`, `2024-11`, `Nov24`, `Vol.12`), extensions, support markers, scales, and version suffixes (`v2`, `rev1`), format surviving collection/faction prefixes parenthetically only after stripping a recognized studio/release prefix before a multi-token subject (`Dwarves_King_Thror` -> `King Thror (Dwarves)` while keeping `"Dragon Pack"` intact per `grouping_and_exclusions_tests.rs`), and fall back to a non-empty normalized stem (extension stripped, repeated separators collapsed to single space) for `single_file`/`zip_archive` while preserving `raw_name` fallback on `folder_pack` (`"[Creator]_32mm_v2.stl"` compatibility) whenever noise stripping produces an empty string
- [X] T013 [P] [US1] Implement the deterministic 4-signal pure-Rust classifier in `src-tauri/crates/meshcatalog-core/src/taxonomy/classifier.rs` (`classify_model(&ClassificationInput) -> ClassificationOutput`): Signal 1 hierarchical path traversal from source root to `raw_name` isolating `releasePatterns`, matching controlled `creator` aliases + `priors` without dynamic creator creation, and boosting leaf-adjacent segments over weaker ancestor priors on exclusive conflicts (`print_tech`: `resin` vs `fdm`); Signal 2 internal `(rel_path, filename, ext)` heuristics (`.lys`/`.lyt`, `presupported` vs `unsupported` -> `mixed`, `.3mf` `Metadata/plate_*` / `.gcode`, part vocabularies); Signal 3 cleaned `display_title` integration; Signal 4 calibrated `[0.0, 1.0]` normalization, `>= 0.55` acceptance threshold (`print_tech: unknown` fallback at `0.55` only when neither `resin` nor `fdm` >= `0.55`), and structured `evidence_json` (`version`, `source`, `token`, `weight`, `motivationIt` in Italian)
- [X] T014 [US1] Extend `src-tauri/crates/meshcatalog-core/src/db/writer.rs` with taxonomy persistence & FTS sync: update `models.display_title` and `models.taxonomy_version = TAXONOMY_RULES_VERSION`, upsert `'auto'` `model_tags` (`confidence >= 0.55`, `is_excluded = 0`, `evidence_json`) while removing stale un-excluded `'auto'` tags and preserving all `origin = 'user_override'` and `is_excluded = 1` rows intact, synchronize `models_fts` (`title = display_title || ' ' || raw_name`, `path_tokens`, `file_tokens`, and `tags_it_en` concatenated from active `is_excluded = 0` tags' `label_it`, `label_en`, `slug`, and bilingual synonyms) in the same SQLite transaction (updating `sync_model` to compute and diff `tags_it_en` inside its `NOT EXISTS` guard so unchanged rescans maintain `0` FTS writes, and resetting `models.taxonomy_version = 0` in `reconcile_move`, `write_groups`, and structural `write_analysis` ZIP changes), and provide batched `pending_taxonomy_models` / `apply_taxonomy_batch` helpers (`250` models per transaction reading strictly from SQLite with `0` disk/cloud file opens)
- [X] T015 [US1] Integrate automatic classification into Pass 2 (`finish_scan` and metadata phase) and add `run_pending_taxonomy` (querying `models WHERE taxonomy_version < TAXONOMY_RULES_VERSION` directly in `250`-model batches independently of `sources_with_pending_graphics()` and without calling `db.local_source_root()`, respecting `CancellationToken`/`PauseGate`, calling `refresh_folders`, and emitting `indexer://batch_updated`) in `src-tauri/crates/meshcatalog-core/src/pipeline/mod.rs` and `src-tauri/crates/meshcatalog-core/src/pipeline/graphics.rs`
- [X] T016 [US1] Wire non-blocking startup taxonomy backfill (covering existing M1/M2 models, offline sources, and `cloud_placeholder` models with `0` bytes downloaded independently of pending graphics rows) inside `ScannerService::resume_pending_at_startup` in `src-tauri/src/scanner_service.rs` and `src-tauri/src/lib.rs`, ensuring `get_scan_status()` stays synchronized without delaying app startup

**Checkpoint**: User Story 1 (MVP) is complete and independently testable — all local and `Online-Only` models receive deterministic 6-facet tags (`>= 0.55` with Italian `motivationIt`), cleaned `display_title`s, synchronized `models_fts.tags_it_en`, and automatic startup backfill.

---

## Phase 4: User Story 2 - Ricerca naturale bilingue IT↔EN e filtri a facce combinati (`Modelli / Pack` ↔ `Singoli File`) (Priority: P1)

**Goal**: Enable natural bilingual Italian↔English search queries with safe `FTS5` quoting, `OR`-within-facet / `AND`-across-facets filtering with disjunctive `facetCounts`, automatic recursive filtered results (hiding Smart Folders) whenever `>= 1` facet is active even with empty text, instant continuity across `Modelli / Pack (Default)` ↔ `Singoli File` (propagating model tags to child files and keeping `model_id = NULL` images visible only without active facets), and `< 100 ms` latency on `10,000+` models.

**Independent Test**: Run `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test m3_bilingual_search_and_facets_tests` in WSL2 (`< 100 ms` on `10,000+` models) and `npm run build && npm test` (verifying `SourceSidebar` facet filters + `App.tsx` view-switch continuity in `tests/taxonomy_and_smart_folders.test.mjs`).

### Tests for User Story 2 (WSL2 Pure-Rust & Frontend Verification)

- [X] T017 [P] [US2] Write pure-Rust integration & benchmark tests in `src-tauri/crates/meshcatalog-core/tests/m3_bilingual_search_and_facets_tests.rs` verifying: natural Italian queries (*"pupazzetti fantasy"*, *"scenari fantascienza"*, *"resina"*, *"filamento"*, *"già supportato"*, *"busti"*, *"città medievale"*, *"sci-fi marine"*) matching English models and unindexed-creator folder names via `path_tokens` without `FTS5` errors on accents, hyphens, or special characters; intra-facet `OR` and inter-facet `AND` combinations; disjunctive `facetCounts` (for each facet `F`, counts reflect text + scope + all active facets `G != F` ignoring selections on `F`, retaining active `0`-count selections); automatic recursive filtered items (`subfolders = []`) at root and inside folders when `>= 1` facet is active with empty `query.text`; `ViewMode::Files` model-tag & bilingual-FTS inheritance via `files.model_id` (`model_id IS NULL` images visible when `!hasActiveFacets` and excluded when any facet is active); and `< 100 ms` query + `facetCounts` latency on a `10,000+`-model synthetic catalog (`SC-002`)
- [X] T021 [P] [US2] Write frontend automated tests in `tests/taxonomy_and_smart_folders.test.mjs` (US2 section) verifying: `SourceSidebar` renders `FILTRI AUTOMATICI` grouped across all 6 facets with dynamic disjunctive `facetCounts` and multi-select toggle/reset controls; selecting `>= 1` facet with empty `searchText` immediately transitions `CatalogGrid` from Smart Folders to recursive filtered `items`; and toggling `Modelli / Pack` ↔ `Singoli File` preserves `searchText`, `activeFolderId`, `activeSourceFilter`, `activeSourceId`, and all active `facets`

### Implementation for User Story 2

- [X] T018 [P] [US2] Implement bilingual IT↔EN query parser and safe `FTS5` expander (`parse_bilingual_query`) in `src-tauri/crates/meshcatalog-core/src/taxonomy/query_parser.rs`: normalize whitespace, lowercase, apostrophes, and hyphens (`sci-fi` -> `sci fi`, `pre-supportato` -> `pre supportato`; use joined hyphenated forms like `presupported` strictly for `queryExpansions` conceptual lookup, never as mandatory `FTS5` `AND` terms so `"King-Thror"` stays intact), match multi-word IT/EN phrases before single tokens against `rules_v1.json` `queryExpansions` to emit conceptual groups `(model has active tag (facet, slug) OR FTS5 match on expanded IT/EN synonyms)`, and sanitize/quote residual free-text terms (`[\p{L}\p{N}\p{M}]+` -> `"term"*`) for `FTS5` `unicode61 remove_diacritics 2`
- [X] T019 [US2] Extend `search_catalog` and `get_model_detail` in `src-tauri/crates/meshcatalog-core/src/db/queries.rs` to: execute bilingual conceptual-group + safe `FTS5` queries using `rowid IN (SELECT rowid FROM ... WHERE ... MATCH ...)` / `EXISTS` (never bare `MATCH` inside `OR` on `CROSS JOIN`); evaluate `has_active_facets = query.facets.values().any(|v| !v.is_empty())` so `is_filtered = !browse || has_active_facets` triggers recursive `SUBTREE`/catalog-wide item queries and returns `subfolders = []` even when `query.text` is empty; apply intra-facet `OR` and inter-facet `AND` SQL predicates across `model_tags` (`is_excluded = 0`); compute disjunctive `facetCounts` per facet `F` (scoped by text + subtree/source + facets `G != F`, ordered canonically and preserving active `0`-count slugs) inside the same `WAL` snapshot transaction; support `ViewMode::Files` inheritance via `LEFT JOIN models m ON m.id = i.model_id` where parent-model matching uses `model_tags` and `models_fts` column-filtered `{title path_tokens tags_it_en} : ...` (**excluding** `file_tokens` so sibling pack filenames never leak into individual file searches like `zip_and_incremental_tests.rs`, while keeping file-level text search on `files_fts` and excluding `i.model_id IS NULL` rows whenever `has_active_facets` is `true`); and hydrate active `ModelTagDto` arrays (`is_excluded = 0`) on `ModelCardDto` and `ModelDetailDto`
- [X] T020 [US2] Implement `list_taxonomy_tags` query in `src-tauri/crates/meshcatalog-core/src/db/queries.rs` returning the ordered controlled vocabulary (`Vec<TaxonomyTagDto>`) across all 6 facets, expose `#[tauri::command] list_taxonomy_tags` in `src-tauri/src/commands.rs`, and register it in `tauri::generate_handler!` in `src-tauri/src/lib.rs`
- [X] T022 [P] [US2] Extend `src/components/SourceSidebar.tsx` to load/accept optional, safely defaulted `taxonomyTags? = []`, `facetCounts? = {}`, `activeFacets? = {}`, `onToggleFacet?`, and `onClearFacets?` props (preserving compatibility with existing `tests/t022_sidebar_topbar.test.mjs`), rendering the `FILTRI AUTOMATICI` section grouped by the 6 controlled facets (`Tecnologia di stampa`, `Categoria`, `Tema`, `Stato supporti`, `Scala`, `Creator`) with checkboxes/pills, dynamic disjunctive counts, and a reset-filters button without any custom rule-builder controls
- [X] T023 [US2] Update `src/App.tsx` and `src/components/CatalogGrid.tsx` to manage `activeFacets` state, fetch `list_taxonomy_tags`, include `facets` in `SearchQuery` and `CatalogGrid` `criteriaKey` (keeping scroll position intact across `revision` refreshes while resetting to top when facets change), switch `CatalogGrid` to recursive item rendering (`!query.text && query.folderId === null && !hasActiveFacets` only hides root items), update `App.tsx` search-status and `EmptyCatalog` copy/reset conditions to recognize `hasActiveFacets` alongside `text`, and preserve `searchText`, `activeFolderId`, `activeSourceFilter`, `activeSourceId`, and `activeFacets` across `Modelli / Pack` ↔ `Singoli File` toggles

**Checkpoint**: User Story 2 is complete — users can search in natural Italian or English, combine multi-facet `OR`/`AND` filters with live disjunctive counts, and toggle seamlessly between `Modelli / Pack` and `Singoli File` in `< 100 ms`.

---

## Phase 5: User Story 3 - Smart Folder Card (*1 Hero + 3 Thumbnails*, *Hover Scrub* fino a 12 modelli e badge riepilogativi) (Priority: P1)

**Goal**: Precompute bottom-up recursive Smart Folder previews (`1 Hero + up to 3 secondary thumbnails` + up to `12`-model *Hover Scrub* sequence + `Resina`/`FDM`/`SSD`/`Cloud`/`Misto` summary counts) with zero user-folder writes and zero cloud downloads, protect referenced thumbnails in `prune_orphan_cache`, and render adaptive zero-WebGL `FolderCard` Bento cards with smooth pointer *Hover Scrub* (`< 16 ms` scroll budget on `10,000+` cards).

**Independent Test**: Run `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test m3_smart_folder_and_prune_tests` in WSL2 and `npm run build && npm test` (verifying `FolderCard` Bento `0/1/2/3/4+` adaptive layouts, 12-model *Hover Scrub* with `displayTitle` overlay, badges, and zero WebGL in `tests/taxonomy_and_smart_folders.test.mjs`).

### Tests for User Story 3 (WSL2 Pure-Rust & Frontend Verification)

- [X] T024 [P] [US3] Write pure-Rust unit & integration tests in `src-tauri/crates/meshcatalog-core/tests/m3_smart_folder_and_prune_tests.rs` verifying: deterministic Hero selection (`creator_image` non-banner > `3mf_plate` > `lys_preview` > `wgpu_render` avoiding `< 2_000` triangles when richer meshes exist); bottom-up recursive sampling giving priority to direct folder models and round-robin filling from child subfolders for visual diversity (`preview_json` max `3` distinct secondary `thumb_id`s, `[]` when `< 2` previews total; `scrub_json` max `12` distinct `{"modelId","displayTitle","thumbId"}` items); `summary_json` recursive `resin`/`fdm`/`local`/`cloud` counts and `originKind` (`'local'` / `'cloud'` / `'mixed'`); `subfolders()` hydration of `FolderCardDto` with `0` bytes read on `cloud_placeholder`s; and `thumbs::prune_orphan_cache` retaining thumbnails referenced solely by `folders.preview_json` or `folders.scrub_json`
- [X] T028 [P] [US3] Extend `tests/taxonomy_and_smart_folders.test.mjs` (US3 section, keeping `tests/catalog-browser.test.mjs` compatible) verifying: `FolderCard` Bento `1 Hero + 3 Thumbnails` layout and clean adaptive rendering for `0`, `1`, `2`, and `3` previews with zero broken `<img>` elements; horizontal `pointermove` *Hover Scrub* cycling smoothly across up to `12` `scrubItems`, displaying the framed `displayTitle` overlay, ignoring `pointerType === 'touch'`, and restoring Hero + 3 Thumbnails on `pointerleave` with zero WebGL contexts; `frameCount === 4` sprite framing (`background-size: 400% 100%`) via ID-only `mcthumb` URLs; and summary badges (`recursiveModelCount`, `recursiveFileCount`, `resinModelCount`, `fdmModelCount`, and `SSD`/`Cloud`/`Misto` origin indicator)

### Implementation for User Story 3

- [X] T025 [US3] Extend `refresh_folders` in `src-tauri/crates/meshcatalog-core/src/db/writer.rs` to compute bottom-up recursive Smart Folder summaries: select `hero_thumb_id` by deterministic priority (`creator_image` > `3mf_plate` > `lys_preview` > `wgpu_render` avoiding `< 2_000` triangles when richer meshes exist), populate `preview_json` (max `3` distinct secondary `thumb_id`s, `[]` if `< 2` total previews) and `scrub_json` (max `12` `{"modelId","displayTitle","thumbId"}` entries prioritizing direct models then round-robin across visible child subfolders for diversity), and aggregate `summary_json` (`resin`, `fdm`, `local`, `cloud`, format counts); ensure `refresh_folders` runs after Pass 2/3 batches and taxonomy backfill before post-scan pruning in `src-tauri/crates/meshcatalog-core/src/pipeline/mod.rs` and `src-tauri/crates/meshcatalog-core/src/pipeline/graphics.rs`
- [X] T026 [US3] Extend `prune_orphan_cache_with` in `src-tauri/crates/meshcatalog-core/src/thumbs/mod.rs` so the orphan `DELETE FROM thumbnails` query preserves IDs referenced in all 5 locations: `files.thumb_id`, `models.hero_thumb_id`, `folders.hero_thumb_id`, `folders.preview_json` (`json_each(coalesce(folders.preview_json, '[]'))`), and `folders.scrub_json` (`json_each(coalesce(folders.scrub_json, '[]'))` with `json_extract(value, '$.thumbId')`)
- [X] T027 [US3] Extend `subfolders()` in `src-tauri/crates/meshcatalog-core/src/db/queries.rs` to batch-hydrate `heroThumbnail`, `mosaicThumbnails` (max `3`), and `scrubItems` (max `12`) as `ThumbnailDto` records via `thumbnails.id`, and compute `resinModelCount`, `fdmModelCount`, and `originKind` (`'mixed'` when `cloud > 0 && local > 0`, `'cloud'` when `cloud > 0 && local == 0`, else `'local'`) from `summary_json`
- [X] T029 [US3] Rework `src/components/FolderCard.tsx` (and optionally add compact non-WebGL semantic tag chips on `src/components/ModelOrFileCard.tsx`) to render the Smart Folder Bento (`1 Hero + 3 Thumbnails` with clean adaptive `0`/`1`/`2`/`3`/`4+` preview layout, preserving `folder.sampleTitles` inside the `0`-preview state with zero `<img>`/`<canvas>` so `catalog-browser.test.mjs` and `catalog-scroll-reset.test.mjs` remain green), ID-only `mcthumb` thumbnails (`frameCount === 4` first-frame `background-size: 400% 100%; background-position: 0% 0%`), lightweight horizontal pointer *Hover Scrub* (`onPointerMove` / `onPointerLeave` skipping `pointerType === 'touch'`) over up to `12` `scrubItems` displaying `displayTitle` in overlay, and composition/origin badges (`Resina`, `FDM`, `SSD`/`Cloud`/`Misto`); adjust folder `rowHeight` in `src/components/CatalogGrid.tsx` to fit Bento cards cleanly within the `< 16 ms` virtualized scroll budget

**Checkpoint**: User Story 3 is complete — every folder in the grid renders as a zero-WebGL Smart Folder Bento card with recursive Hero + 3 thumbnails (adaptive below 4), 12-model *Hover Scrub* with live title overlay, summary badges, and protected thumbnail cache retention.

---

## Phase 6: User Story 4 - Correzione rapida inline dei tag resiliente a spostamenti e ri-scansioni (Priority: P2)

**Goal**: Let users inspect each tag's Italian motivation (`motivationIt`) via tooltip, remove erroneous tags (`×` -> `is_excluded = 1`, permanently suppressing auto regeneration), and add controlled taxonomy values (`+` from `list_taxonomy_tags`, zero rule-builder/free-form UI), persisting overrides immediately or deferred to `fingerprint_overrides` so they survive rescans, rule version upgrades, and folder/`.zip` moves/renames with `0` bytes downloaded on `cloud_placeholder`s.

**Independent Test**: Run `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test m3_overrides_and_backfill_tests` in WSL2 and `npm run build && npm test` (verifying `InspectorPanel` tooltip + `×` / `+` controlled UX and `modelId === null` isolation in `tests/taxonomy_and_smart_folders.test.mjs`).

### Tests for User Story 4 (WSL2 Pure-Rust & Frontend Verification)

- [X] T030 [P] [US4] Write pure-Rust integration tests in `src-tauri/crates/meshcatalog-core/tests/m3_overrides_and_backfill_tests.rs` verifying: `override_model_tag` rejects unknown `(facet, slug)` with `IpcError::InvalidTag` (`INVALID_TAG`) and missing `model_id` with `IpcError::ModelNotFound`; `'exclude'` writes `origin = 'user_override'`, `confidence = 1.0`, `is_excluded = 1` (`"Escluso dall'utente"`) and never regenerates across full rescans or `TAXONOMY_RULES_VERSION` increments; `'add'` writes `origin = 'user_override'`, `confidence = 1.0`, `is_excluded = 0` (`"Aggiunto manualmente dall'utente"`) and removes conflicting `('print_tech', 'unknown')` fallback when `'resin'` or `'fdm'` is added; immediate `models_fts.tags_it_en` and `refresh_folders` consistency; deferred `fingerprint_overrides` export when `models.fingerprint` starts `NULL` (`cloud_placeholder` / pre-Pass-2) and automatic re-application on folder/`.zip` move/rename (`reconcile_move` or delete+reinsert with identical `fingerprint`) with `0` bytes read from `cloud_placeholder`s
- [X] T033 [P] [US4] Extend `tests/taxonomy_and_smart_folders.test.mjs` (US4 section) verifying: `InspectorPanel` displays `ModelDetailDto.tags` with accessible `motivationIt` hover/focus tooltips, fires `override_model_tag(modelId, facet, slug, 'exclude')` on `×` and `'add'` via `+` picker populated strictly from `list_taxonomy_tags` (including controlled `creator` values), offers zero free-form tag creation inputs or rule-builder UI, immediately refreshes `ModelDetailDto`/grid/`facetCounts`, and omits tag pills/override controls when `modelId === null`

### Implementation for User Story 4

- [X] T031 [US4] Implement `override_model_tag` and `fingerprint_overrides` reconciliation in `src-tauri/crates/meshcatalog-core/src/db/writer.rs`: validate `(facet, slug)` in `tags` (`IpcError::InvalidTag`) and `model_id` in `models` (`IpcError::ModelNotFound`), upsert `model_tags` (`origin = 'user_override'`, `confidence = 1.0`, `is_excluded = 0 | 1`, deterministic `evidence_json` with `"Aggiunto manualmente dall'utente"` / `"Escluso dall'utente"`), clear `('print_tech', 'unknown')` when `'resin'` or `'fdm'` is added, immediately upsert `fingerprint_overrides` (`updated_at`) when `models.fingerprint IS NOT NULL`, update `models_fts.tags_it_en` (syncing `models_fts` in the same transaction) and call `refresh_folders` in the same transaction; extend `finish_scan` / `reconcile_move` to reset `taxonomy_version = 0` on moved models, flush deferred `user_override` rows to `fingerprint_overrides` once `fingerprint` becomes available, and re-apply matching `fingerprint_overrides` before/during Pass 2 classification
- [X] T032 [US4] Add `#[tauri::command] override_model_tag` (`model_id: i64, facet: String, slug: String, action: TagOverrideAction`) in `src-tauri/src/commands.rs` and register it in `tauri::generate_handler!` in `src-tauri/src/lib.rs`
- [X] T034 [US4] Extend `src/components/InspectorPanel.tsx` and wire `onOverrideTag` + `taxonomyTags` in `src/App.tsx`: display each `ModelTagDto` pill grouped/labeled cleanly with hover/focus `motivationIt` tooltip, inline `×` exclude control, and `+` controlled vocabulary picker (`list_taxonomy_tags`) excluding already-active tags and offering zero free-text tag creation or rule-builder UI; immediately trigger `refresh` on override success (surface `userMessage` on error) and render no model tag section/controls when `modelId === null`

### Review follow-up for User Story 4

- [X] T039 [US4] Register additive `src-tauri/crates/meshcatalog-core/migrations/007_unresolved_model_overrides.sql` in `src-tauri/crates/meshcatalog-core/src/db/migrations.rs` (`user_version = 6 -> 7`). Keep tag IDs append-only and verify migration preserves live and fingerprint overrides in `src-tauri/crates/meshcatalog-core/tests/foundation_db.rs`.
- [X] T040 [US4] Archive unresolved user corrections in the same writer transaction as unmatched model deletion and `remove_source` (`src-tauri/crates/meshcatalog-core/src/db/{writer,sources}.rs`). For explicit source removal, do not copy the path. Do not replay from provenance or automatically delete corrections. Verify rename → residency → rescans and source removal → re-add in `src-tauri/crates/meshcatalog-core/tests/m3_overrides_and_backfill_tests.rs`; record observed behavior in Scenario D.

**Checkpoint**: Inline correction and replay by verified fingerprint are implemented. Archival without replay is not effective persistence after a rename without verified identity. `SC-004` remains unmet in that case; `T037` and `T038` remain open.

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Final cross-OS verification (`WSL2` Rust formatting/lint/tests + TypeScript/Vite build + `node --test`, Constitution Principles I–V audit, and native `Windows 10/11` `x86_64-pc-windows-msvc` verification per `quickstart.md`).

- [X] T035 [P] Run full WSL2 Rust verification (`cargo fmt --all --check --manifest-path src-tauri/Cargo.toml`, `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core`) and fix any warnings or test failures in `src-tauri/crates/meshcatalog-core/`
- [X] T036 [P] Run full WSL2 frontend verification (`npm ci && npm run build && npm test`) confirming zero `tsc --noEmit` errors, zero WebGL/Three.js imports leaked into `FolderCard`/`ModelOrFileCard`/`CatalogGrid` chunks, and 100% pass across M1 (`catalog-browser.test.mjs`, `catalog-scroll-reset.test.mjs`, `t022_sidebar_topbar.test.mjs`, `tauriClient.test.mjs`), M2 (`viewer_and_scrub.test.mjs`, `viewer-mesh-cache.test.mjs`, `viewer-resources.test.mjs`), and M3 (`taxonomy_and_smart_folders.test.mjs`) `node --test` suites
- [ ] T037 Audit `src-tauri/` and `src/` against Constitution Principles I–V (`0` writes outside `%LOCALAPPDATA%\MeshCatalog`, `0` unguarded disk/cloud opens during taxonomy classification, backfill, Smart Folder refresh, or `override_model_tag`, `0` WebGL contexts in grid cards, `0` rule-builder or free-form tag creation paths, `INVALID_TAG` enforcement, and `src-tauri/Cargo.lock` / `package-lock.json` free of unauthorized proprietary packages). Principle IV remains open: archival without replay does not satisfy override survival after a rename without verified identity.
- [ ] T038 On native Windows 10/11 (`x86_64-pc-windows-msvc`), execute `cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace`, `cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --workspace`, and `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked`, validating `quickstart.md` Scenarios A, B, C, and D (`0`-byte Dropbox Smart Sync *Online-Only*, `< 100 ms` bilingual search + disjunctive facets + `Modelli / Pack` ↔ `Singoli File` on `10,000+` models, `< 16 ms` Smart Folder Bento + 12-model *Hover Scrub*, and `×`/`+` inline overrides surviving rescans and folder/`.zip` moves) and record evidence in `specs/003-taxonomy-smart-folders/quickstart.md`

---

## Requirements & Success Criteria Coverage Matrix

| Requirement / Outcome | Covering Task IDs | Verification Target |
| :--- | :--- | :--- |
| **FR-001** (6 Orthogonal Facets) | `T001`, `T002`, `T005`, `T011`, `T013`, `T014` | `m3_taxonomy_classifier_tests.rs`, `foundation_db.rs` |
| **FR-002** (Signal 1 Path Hierarchy + Leaf Proximity + Controlled Creator) | `T001`, `T011`, `T013` | `m3_taxonomy_classifier_tests.rs` |
| **FR-003** (Signal 2 File Structure + Mixed + `.lys`/`.lyt`/`.3mf`/Parts) | `T001`, `T011`, `T013` | `m3_taxonomy_classifier_tests.rs` |
| **FR-004** (Signal 3 Title Cleaning + Raw Name + Non-Empty Fallback) | `T011`, `T012`, `T014` | `m3_taxonomy_classifier_tests.rs` |
| **FR-005** (Signal 4 Confidence `[0.0, 1.0]`, `>= 0.55`, `motivationIt`) | `T007`, `T011`, `T013`, `T014` | `m3_taxonomy_classifier_tests.rs`, `foundation_contracts.rs` |
| **FR-006** (`0`-Byte Classification on *Online-Only* Placeholders) | `T011`, `T013`, `T014`, `T016`, `T037`, `T038` | `m3_taxonomy_classifier_tests.rs`, Windows Scenario A |
| **FR-007** (Incremental `taxonomy_version` Startup Backfill) | `T004`, `T014`, `T015`, `T016`, `T030`, `T038` | `foundation_db.rs`, `m3_overrides_and_backfill_tests.rs` |
| **FR-008** (Natural Bilingual IT↔EN Search + Safe `FTS5` Quoting) | `T001`, `T017`, `T018`, `T019`, `T038` | `m3_bilingual_search_and_facets_tests.rs`, Windows Scenario B |
| **FR-009** (`OR`/`AND` Facets, Recursive Empty-Text Mode, Disjunctive `facetCounts`) | `T017`, `T019`, `T021`, `T022`, `T023`, `T038` | `m3_bilingual_search_and_facets_tests.rs`, `taxonomy_and_smart_folders.test.mjs` |
| **FR-010** (`Modelli / Pack` ↔ `Singoli File` Continuity & `model_id = NULL`) | `T017`, `T019`, `T021`, `T023`, `T038` | `m3_bilingual_search_and_facets_tests.rs`, `taxonomy_and_smart_folders.test.mjs` |
| **FR-011** (Smart Folder Bento `1 Hero + 3 Thumbnails` + Adaptive `< 4` + Prune Retention) | `T024`, `T025`, `T026`, `T027`, `T028`, `T029`, `T038` | `m3_smart_folder_and_prune_tests.rs`, `taxonomy_and_smart_folders.test.mjs` |
| **FR-012** (Smart Folder 12-Model *Hover Scrub* + Framed `displayTitle` + Badges) | `T024`, `T025`, `T027`, `T028`, `T029`, `T038` | `m3_smart_folder_and_prune_tests.rs`, `taxonomy_and_smart_folders.test.mjs`, Scenario C |
| **FR-013** (`< 16 ms` 2D Grid, `0` WebGL in Cards, Read-Only User Folders) | `T028`, `T029`, `T036`, `T037`, `T038` | `taxonomy_and_smart_folders.test.mjs`, `T037`, Windows Scenario C |
| **FR-014** (Inline `×`/`+` in Inspector + Tooltip + No Rule Builder + `INVALID_TAG`) | `T005`, `T006`, `T008`, `T020`, `T030`, `T031`, `T032`, `T033`, `T034`, `T037` | `m3_overrides_and_backfill_tests.rs`, `taxonomy_and_smart_folders.test.mjs` |
| **FR-015** (Immediate & Deferred `fingerprint_overrides` Persistence Across Moves) | `T030`, `T031`, `T032`, `T034`, `T038`, `T039`, `T040` | `m3_overrides_and_backfill_tests.rs`, Windows Scenario D |
| **SC-001** (`>= 90%` Accuracy, `0%` Tags `< 0.55`) | `T011`, `T013`, `T035`, `T038` | `m3_taxonomy_classifier_tests.rs`, Windows Scenario B |
| **SC-002** (`>= 95%` Bilingual Recall, `< 100 ms` on `10,000+` Models, View Continuity) | `T017`, `T018`, `T019`, `T021`, `T023`, `T035`, `T036`, `T038` | `m3_bilingual_search_and_facets_tests.rs`, Windows Scenario B |
| **SC-003** (`100%` Smart Folder Coverage, 12-Model Scrub, `0` WebGL, `< 16 ms` Scroll) | `T024`, `T025`, `T028`, `T029`, `T035`, `T036`, `T038` | `m3_smart_folder_and_prune_tests.rs`, `taxonomy_and_smart_folders.test.mjs`, Scenario C |
| **SC-004** (`100%` Override Survival Across Rescans, Rule Updates & Moves) | `T030`, `T031`, `T033`, `T034`, `T035`, `T037`, `T038`, `T040` | `m3_overrides_and_backfill_tests.rs`, Windows Scenario D; unmet without verified identity |
| **SC-005** (`0` Bytes Downloaded from Cloud, `0` Files Written in User Folders) | `T011`, `T016`, `T024`, `T030`, `T037`, `T038` | WSL2 `MockMetadataInspector` suites + Windows Scenario A |

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: No dependencies — `T001` starts immediately; `T002` and `T003` run in parallel once `rules_v1.json` structure is defined.
- **Foundational (Phase 2)**: Depends on Setup (`T001`–`T002`) for `tags` seeding (`T005`) and `T004` migration `006` — **BLOCKS** all user stories (`T004`–`T010`).
- **User Story 1 (Phase 3, P1 — MVP)**: Depends on Foundational completion (`T004`–`T010`).
- **User Story 2 (Phase 4, P1)**: Depends on Foundational (`T004`–`T010`) and consumes `tags`, `model_tags`, `models_fts.tags_it_en`, and `rules_v1.json` `queryExpansions` populated by US1 (`T014`) for full end-to-end query validation.
- **User Story 3 (Phase 5, P1)**: Depends on Foundational (`T004`, `T007`, `T008`, `T010`) and integrates with `print_tech` tags populated by US1 (`T014`) for `resinModelCount`/`fdmModelCount` badges.
- **User Story 4 (Phase 6, P2)**: Depends on Foundational (`T005`–`T010`), `models_fts.tags_it_en` sync (`T014`), `list_taxonomy_tags` (`T020`), and `refresh_folders` (`T025`).
- **Polish (Phase 7)**: Depends on all User Stories (`US1`–`US4`) being complete.

### User Story Dependencies

- **US1 (P1)**: Independent MVP — delivers the 4-signal classifier, cleaned titles, `models_fts.tags_it_en`, Pass 2 classification, and non-blocking startup backfill.
- **US2 (P1)**: Independent search & facet layer — delivers bilingual IT↔EN query expansion, disjunctive `OR`/`AND` facets, recursive empty-text facet filtering, `list_taxonomy_tags`, `SourceSidebar` facet filters, and `Modelli / Pack` ↔ `Singoli File` continuity.
- **US3 (P1)**: Independent visual folder layer — delivers bottom-up recursive Smart Folder Bento (`1 Hero + 3 Thumbnails` + adaptive `< 4`), 12-model *Hover Scrub* with `displayTitle` overlay, `prune_orphan_cache` retention, and `FolderCard` zero-WebGL rendering.
- **US4 (P2)**: Independent override layer — delivers inline `×` / `+` tag correction in `InspectorPanel`, `INVALID_TAG` validation, and immediate/deferred `fingerprint_overrides` persistence across rescans and moves.

### Parallel Opportunities

- **Phase 1**: `T002` and `T003` run in parallel alongside/right after `T001`.
- **Phase 2**: `T006`, `T007`, `T008`, `T009` (contract part), and `T010` run in parallel once `T004`/`T005` definitions are locked.
- **Phase 3 (US1)**: `T011`, `T012`, and `T013` target distinct files and run in parallel before integrating `T014`–`T016`.
- **Phase 4 (US2)**: `T017`, `T018`, `T021`, and `T022` run in parallel before wiring `T019`, `T020`, and `T023`.
- **Phase 5 (US3)**: `T024` and `T028` run in parallel alongside/before `T025`–`T027` and `T029`.
- **Phase 6 (US4)**: `T030` and `T033` run in parallel before wiring `T031`, `T032`, and `T034`.
- **Phase 7**: `T035` (WSL2 Rust checks) and `T036` (Frontend build & `node --test`) run in parallel before `T037`–`T038`.

---

## Parallel Example: User Story 1 & User Story 2

```bash
# Parallel User Story 1 test suite, title cleaner, and 4-signal classifier:
Task: "T011 [P] [US1] Write classifier/title/backfill tests in src-tauri/crates/meshcatalog-core/tests/m3_taxonomy_classifier_tests.rs"
Task: "T012 [P] [US1] Extend title cleaning & non-empty fallback in src-tauri/crates/meshcatalog-core/src/scanner/title.rs"
Task: "T013 [P] [US1] Implement 4-signal classifier in src-tauri/crates/meshcatalog-core/src/taxonomy/classifier.rs"

# Parallel User Story 2 bilingual query parser, backend tests, frontend tests, and sidebar facets:
Task: "T017 [P] [US2] Write bilingual search & disjunctive facet tests in src-tauri/crates/meshcatalog-core/tests/m3_bilingual_search_and_facets_tests.rs"
Task: "T018 [P] [US2] Implement bilingual IT<->EN FTS5 query parser in src-tauri/crates/meshcatalog-core/src/taxonomy/query_parser.rs"
Task: "T021 [P] [US2] Write US2 UI tests in tests/taxonomy_and_smart_folders.test.mjs"
Task: "T022 [P] [US2] Add FILTRI AUTOMATICI 6-facet UI in src/components/SourceSidebar.tsx"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete **Phase 1: Setup** (`T001`–`T003`).
2. Complete **Phase 2: Foundational** (`T004`–`T010`).
3. Complete **Phase 3: User Story 1** (`T011`–`T016`).
4. **STOP and VALIDATE**: Run `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --test m3_taxonomy_classifier_tests` in WSL2 and confirm `>= 90%` classification accuracy, `0%` tags `< 0.55`, non-empty cleaned `display_title`s, `taxonomy_version` backfill, and `0`-byte `cloud_placeholder` behavior.

### Incremental Delivery (M3 target; gates open)

1. **Setup + Foundational** (`T001`–`T010`) → Controlled `rules_v1.json` vocabulary, migration `006` (`user_version = 6`), M3 Rust/TS DTOs, and `INVALID_TAG` ready.
2. **Add US1** (`T011`–`T016`) → 4-signal automatic classification, cleaned titles, `models_fts.tags_it_en`, Pass 2 integration, and startup backfill (MVP).
3. **Add US2** (`T017`–`T023`) → Bilingual IT↔EN search, disjunctive `OR`/`AND` facets, recursive empty-text facet filtering, `SourceSidebar` filters, and `Modelli / Pack` ↔ `Singoli File` continuity (`< 100 ms`).
4. **Add US3** (`T024`–`T029`) → Bottom-up recursive Smart Folder Bento (`1 Hero + 3 Thumbnails` + adaptive `< 4`), 12-model *Hover Scrub* with `displayTitle`, `prune_orphan_cache` retention, and `< 16 ms` zero-WebGL grid.
5. **Add US4** (`T030`–`T034`, `T039`–`T040`) → Inspector tag motivation tooltips, inline `×`/`+` overrides constrained to controlled vocabulary, persistence by verified fingerprint, and archival without replay when identity is unresolved.
6. **Polish & Cross-OS Verify** (`T035`–`T038`) → Full WSL2 CI gate, Constitution I–V audit, and native Windows `x86_64-pc-windows-msvc` `quickstart.md` verification.

---

## Notes

- `[P]` tasks target distinct files with no incomplete dependencies.
- Pure-Rust core logic and unit/integration/performance tests live in `src-tauri/crates/meshcatalog-core` so the entire M3 taxonomy, bilingual FTS5 search, Smart Folder aggregation, cache pruning, and override reconciliation run deterministically in WSL2.
- Native Windows `x86_64-pc-windows-msvc` verification (`T038`) validates real Smart Sync *Online-Only* zero-hydration, WebView2 `< 16 ms` Smart Folder scrolling, and end-to-end filesystem move survival per `quickstart.md`.
