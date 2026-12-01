# Tauri IPC Contracts: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Branch**: `003-taxonomy-smart-folders` | **Date**: 2026-11-30  
**M2 Baseline**: [specs/002-thumbnails-3d-viewer/contracts/tauri-ipc.md](../002-thumbnails-3d-viewer/contracts/tauri-ipc.md) | **Master Reference**: [docs/04-UI-UX-AND-IPC.md](../../docs/04-UI-UX-AND-IPC.md)

Questo documento estende in modo strettamente **additivo e retrocompatibile** i contratti Tauri IPC di M1–M2 (`Commands` e DTO `serde camelCase` / enum `snake_case`) per esporre il vocabolario tassonomico controllato a 6 facce, i tag dei modelli con confidenza e motivazione italiana, i mosaici/scrub ricorsivi delle Smart Folder e la correzione inline persistente (`user_override`).

---

## 1. Estensioni ai Tipi Condivisi (`TypeScript <-> Rust serde`)

### 1.1 Nuovi Tipi Tassonomici e Smart Folder (M3)

```typescript
// Enum Rust: #[serde(rename_all = "snake_case")]
export type FacetKey =
  | 'print_tech'
  | 'category'
  | 'theme'
  | 'support_state'
  | 'scale'
  | 'creator';

// Enum Rust: #[serde(rename_all = "snake_case")]
export type TagOrigin = 'auto' | 'user_override';

// Enum Rust: #[serde(rename_all = "snake_case")]
export type FolderOriginKind = 'local' | 'cloud' | 'mixed';

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface TaxonomyTagDto {
  id: number;
  facet: FacetKey;
  slug: string;
  labelIt: string;
  labelEn: string;
}

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface ModelTagDto {
  facet: FacetKey;
  slug: string;
  labelIt: string;
  labelEn: string;
  origin: TagOrigin;
  confidence: number;     // [0.55..1.0] per 'auto'; 1.0 per 'user_override'
  motivationIt: string;   // es. "Ereditato da cartella 'Resina/Artisan_Guild' e file .lys"
}

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface FolderScrubItemDto {
  modelId: number;
  displayTitle: string;
  thumbnail: ThumbnailDto;
}

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface FacetCountDto {
  slug: string;
  labelIt: string;
  count: number;
}
```

### 1.2 Estensioni Additive ai DTO Esistenti (M1–M2)

Tutti i campi già presenti in `FolderCardDto`, `ModelCardDto`, `ModelDetailDto`, `SearchQuery` e `SearchResultPage` restano invariati nei nomi e nei tipi; M3 aggiunge i seguenti campi:

```typescript
export interface FolderCardDto {
  // ...tutti i campi M1 invariati (id, sourceId, relPath, name, recursiveModelCount, recursiveFileCount, nestedFolderCount, sampleTitles, hasCloudPlaceholder)...
  heroThumbnail: ThumbnailDto | null;      // null se nessuna anteprima disponibile nel sottoalbero
  mosaicThumbnails: ThumbnailDto[];        // 0..3 miniature secondarie distinte dalla Hero
  scrubItems: FolderScrubItemDto[];        // 0..12 modelli campione per Hover Scrub
  resinModelCount: number;                 // conteggio ricorsivo modelli classificati 'resin'
  fdmModelCount: number;                   // conteggio ricorsivo modelli classificati 'fdm'
  originKind: FolderOriginKind;            // 'local' | 'cloud' | 'mixed'
}

export interface ModelCardDto {
  // ...tutti i campi M1/M2 invariati...
  tags: ModelTagDto[];                     // soli tag attivi (is_excluded = 0)
}

export interface ModelDetailDto {
  // ...tutti i campi M1/M2 invariati...
  tags: ModelTagDto[];                     // soli tag attivi (is_excluded = 0)
}

export interface SearchQuery {
  text: string;
  viewMode: ViewMode;                      // 'models' | 'files'
  sourceFilter: SourceFilter;              // 'all' | 'local' | 'dropbox'
  sourceId?: number | null;
  folderId: number | null;
  facets: Partial<Record<FacetKey, string[]>> | Record<string, string[]>;
  limit: number;
  offset: number;
}

export interface SearchResultPage {
  totalModels: number;
  totalFiles: number;
  subfolders: FolderCardDto[];             // vuoto ([]) quando query.text non è vuoto o >= 1 faccia è attiva
  items: ModelCardDto[] | FileCardDto[];
  facetCounts: Record<string, FacetCountDto[]>; // chiavi = FacetKey ('print_tech'..'creator'), conteggi disgiuntivi
  queryTimeMs: number;
}
```

> [!NOTE]
> Tutte le miniature esposte in `FolderCardDto.heroThumbnail`, `FolderCardDto.mosaicThumbnails`, `FolderCardDto.scrubItems[*].thumbnail`, `ModelCardDto.heroThumbnail` e `FileCardDto.thumbnail` continuano a usare esclusivamente `ThumbnailDto` con `id` numerico immutabile servito via `convertFileSrc(String(thumb.id), "mcthumb")`. Nessun percorso su disco né contesto WebGL viene mai esposto alle card della griglia.

---

## 2. Comandi Tauri (`#[tauri::command]`)

### 2.1 Nuovi Comandi M3

| Comando | Input | Output | Comportamento / Invarianti |
| :--- | :--- | :--- | :--- |
| `list_taxonomy_tags` | *(nessuno)* | `Promise<TaxonomyTagDto[]>` | Restituisce l'intero vocabolario controllato versionato (`6` facce, incluso il catalogo chiuso dei `creator`) ordinato deterministicamente per faccia e ordine canonico, per popolare la barra laterale e il selettore `+` nell'Inspector. |
| `override_model_tag` | `{ modelId: number, facet: string, slug: string, action: 'add' \| 'exclude' }` | `Promise<void>` | Valida `(facet, slug)` contro il vocabolario controllato `tags` (altrimenti `INVALID_TAG`) e l'esistenza di `modelId` (`MODEL_NOT_FOUND`). Salva subito su `model_tags` (`origin = 'user_override'`, `is_excluded = 0` per `'add'` o `1` per `'exclude'`); sincronizza subito `fingerprint_overrides` se `models.fingerprint` è già valorizzato (o in modo differito al calcolo dell'impronta in Passata 2, con **0 byte** scaricati su `cloud_placeholder`); aggiorna `models_fts.tags_it_en` e `refresh_folders` nella stessa transazione logica. |

*Nota sui parametri:* `facet` e `slug` vengono accettati come stringhe dal confine IPC (allineato a [docs/04-UI-UX-AND-IPC.md](../../docs/04-UI-UX-AND-IPC.md#41-comandi-invoke)) e validati lato Rust contro i 6 `FacetKey` e la tabella `tags`, restituendo sempre `IpcError::InvalidTag` (`INVALID_TAG`) in caso di valori sconosciuti o non controllati. In TypeScript `action` è tipizzato `'add' | 'exclude'` (e serializzato come enum `TagOverrideAction` `#[serde(rename_all = "snake_case")]` in Rust).

### 2.2 Comandi Esistenti Estesi in M3

| Comando | Estensione M3 | Comportamento / Invarianti |
| :--- | :--- | :--- |
| `search_catalog` | Parser bilingue IT↔EN + filtri `facets` (`OR` intra-faccia, `AND` inter-faccia) + `facetCounts` disgiuntivi + `FolderCardDto` Smart Folder + `ModelCardDto.tags` | Se `query.text.trim()` è non vuoto **oppure** almeno una faccia in `query.facets` contiene `>= 1` slug: attiva la ricerca ricorsiva sull'ambito attivo (`SUBTREE` di `folderId` se presente, altrimenti tutto il catalogo), imposta `subfolders = []` e popola `items` (`models` o `files`). In `viewMode = 'files'`, i file ereditano i tag e la ricerca bilingue tramite `files.model_id`; le immagini sfuse (`modelId === null`) restano visibili solo quando nessun filtro a faccia è attivo. `facetCounts` restituisce per ogni faccia `F` i conteggi su ambito + testo + facce `G != F` escludendo le selezioni attive su `F`. |
| `get_model_detail` | Popolamento `ModelDetailDto.tags` | Restituisce tutti i tag attivi (`is_excluded = 0`) del modello completi di `origin`, `confidence` e `motivationIt` pronta per il tooltip nell'Inspector. |

---

## 3. Nuovo Codice Errore Strutturato (`IpcErrorCode`)

Estensione retrocompatibile di `IpcErrorCode` in `src-tauri/crates/meshcatalog-core/src/error.rs` e `src/types/catalog.ts`:

```typescript
export type IpcErrorCode =
  // M1–M2 invariati
  | 'SOURCE_NOT_FOUND'
  | 'SOURCE_UNAVAILABLE'
  | 'SOURCE_OVERLAP'
  | 'INVALID_PATH'
  | 'SCAN_ALREADY_RUNNING'
  | 'MODEL_NOT_FOUND'
  | 'DATABASE_ERROR'
  | 'INTERNAL_ERROR'
  | 'FILE_NOT_FOUND'
  | 'CLOUD_PLACEHOLDER_BLOCKED'
  | 'UNSUPPORTED_VIEWER_FORMAT'
  | 'CONFIRMATION_REQUIRED'
  | 'MESH_TOO_LARGE_BLOCKED'
  | 'CORRUPT_MESH_OR_ASSET'
  // Estensione M3
  | 'INVALID_TAG';
```

- **`INVALID_TAG`:** Restituito da `override_model_tag` (o da validazioni di facce non ammesse) quando `(facet, slug)` non appartiene al vocabolario controllato e versionato in `tags`, impedendo la creazione di tag liberi arbitrari (`FR-014`).

---

## 4. Eventi Asincroni Backend $\rightarrow$ Frontend (`listen`)

I canali M1–M2 (`indexer://progress`, `indexer://batch_updated`, `indexer://error`, `indexer://completed`) restano invariati nella firma:
- All'avvio (backfill tassonomico `taxonomy_version < TAXONOMY_RULES_VERSION`) e al termine della classificazione in Passata 2, il backend emette `indexer://batch_updated` con `updatedModelIds` e `updatedFolderIds` così il frontend aggiorna in modo incrementale tag, `facetCounts` e badge/anteprime delle Smart Folder senza resettare lo scroll.
- Dopo una chiamata `override_model_tag`, il frontend invalida/ricarica la vista corrente (`refresh`) aggiornando istantaneamente `ModelDetailDto.tags`, `items`, `facetCounts` e i badge della cartella senza attendere una scansione.
