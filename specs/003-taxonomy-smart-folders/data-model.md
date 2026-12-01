# Data Model: Motore Tassonomico Automatico, Ricerca Bilingue e Smart Folder (`003-taxonomy-smart-folders`)

**Branch**: `003-taxonomy-smart-folders` | **Date**: 2026-11-30  
**Spec**: [spec.md](./spec.md) | **M2 Baseline**: [specs/002-thumbnails-3d-viewer/data-model.md](../002-thumbnails-3d-viewer/data-model.md) | **Master DDL**: [docs/02-ARCHITECTURE.md](../../docs/02-ARCHITECTURE.md)

Il modello dati di M3 estende in modo strettamente **additivo e non distruttivo** lo schema SQLite consolidato in M1–M2 (`001`..`005`, `user_version = 5` $\rightarrow$ `6` tramite `006_m3_taxonomy_and_smart_folders.sql`, poi $\rightarrow$ `7` tramite `007_unresolved_model_overrides.sql`), attivando le tabelle semantiche già predisposte in `001_initial_schema.sql` (`tags`, `model_tags`, `fingerprint_overrides`, `models_fts.tags_it_en`) e aggiungendo la tracciatura della versione delle regole tassonomiche e i dati precalcolati per l'*Hover Scrub* delle Smart Folder.

---

## 1. Relazioni tra Entità (ER Overview M3)

```text
sources (1) ──< (N) folders (self-ref parent_id; hero_thumb_id, preview_json, scrub_json, summary_json)
   │                    │
   │                    └──< (N) models (taxonomy_version, fingerprint, display_title, hero_thumb_id)
   │                                │          │
   │                                │          ├──< (N) model_tags >── (1) tags (facet, slug, label_it, label_en)
   │                                │          │                             │
   │                                │          └──< (1) models_fts           └──< (N) fingerprint_overrides (fingerprint, tag_id)
   │                                │
   └────────────────────────────────┴──< (N) files (model_id NULL solo per immagini sfuse)
                                                └──< (N) file_references
```

---

## 2. Migrazione Additiva `006_m3_taxonomy_and_smart_folders.sql` (`user_version = 5 -> 6`)

```sql
-- Traccia la versione delle regole tassonomiche applicate a ciascun modello.
-- DEFAULT 0 forza il backfill automatico in background per tutti i modelli M1/M2 esistenti.
ALTER TABLE models ADD COLUMN taxonomy_version INTEGER NOT NULL DEFAULT 0;

-- Sequenza precalcolata (max 12 modelli campione) per Hover Scrub sulle Smart Folder Card.
ALTER TABLE folders ADD COLUMN scrub_json TEXT;

-- Indici per backfill incrementale, query per facce/modelli e backfill FTS.
CREATE INDEX idx_models_taxonomy_version ON models(taxonomy_version, source_id);
CREATE INDEX idx_model_tags_model ON model_tags(model_id, is_excluded);
```

**Compatibilità Upgrade M1/M2 $\rightarrow$ M3:**
- Tutti i record esistenti in `sources`, `folders`, `models`, `files`, `thumbnails`, `file_references`, `models_fts` e `files_fts` mantengono intatti i rispettivi `id`, `uri`, `hero_thumb_id`, `thumb_id` e `fingerprint`.
- I modelli già indicizzati ereditano `taxonomy_version = 0` e `scrub_json = NULL`; all'avvio di M3 il servizio background esegue la classificazione automatica incrementale (`taxonomy_version < TAXONOMY_RULES_VERSION`) e ricalcola `folders.hero_thumb_id`, `folders.preview_json`, `folders.scrub_json` e `folders.summary_json` con **0 byte** scaricati su `cloud_placeholder`.
- L'indice `idx_models_taxonomy_version(taxonomy_version, source_id)` resta valido per ogni futuro incremento di `TAXONOMY_RULES_VERSION` senza richiedere nuove migrazioni parziali.

---

### Slot `007_unresolved_model_overrides.sql` (`user_version = 6 -> 7`)

Il [file `007`](../../src-tauri/crates/meshcatalog-core/migrations/007_unresolved_model_overrides.sql) è il settimo elemento di `MIGRATIONS` e contiene solo un commento. I nuovi DB e gli upgrade v5/v6 arrivano a v7 senza `unresolved_model_overrides`, senza riscrivere modelli, impronte o override. Nei DB v7 che hanno già la tabella legacy, schema e righe restano intatti: nessuna lettura, scrittura o replay applicativi. M4 parte da `008`.

Il vecchio binario v7 si aspetta la tabella durante rimozione di modelli o sorgenti; non è automaticamente compatibile con un DB v7 creato o aggiornato senza la tabella. Non è previsto un downgrade dello schema.

---

## 3. Entità, Campi e Schemi JSON

### 3.1 `tags` (Popolata e mantenuta dal dizionario versionato `rules_v1.json`)

Tabella definita in `001_initial_schema.sql`:

| Colonna | Tipo SQLite | Vincoli / Significato M3 |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY` | Identificativo stabile sincronizzato via `ON CONFLICT(facet, slug) DO UPDATE` |
| `facet` | `TEXT NOT NULL` | Uno dei 6 valori controllati: `'print_tech' \| 'category' \| 'theme' \| 'support_state' \| 'scale' \| 'creator'` |
| `slug` | `TEXT NOT NULL` | Identificativo canonico nella faccia (es. `'resin'`, `'miniature'`, `'artisan_guild'`) |
| `label_it` | `TEXT NOT NULL` | Etichetta UI in italiano (es. `'Resina'`, `'Miniatura'`, `'Artisan Guild'`) |
| `label_en` | `TEXT NOT NULL` | Etichetta in inglese per indicizzazione/espansione bilingue |

**Regole di integrità:**
- Nessuna API IPC inserisce o modifica righe in `tags` su richiesta dell'utente (`FR-014`).
- Il vocabolario viene sincronizzato all'apertura del database da `rules_v1.json` tramite upsert su `(facet, slug)` preservando `tags.id`.
- Gli ID dei tag sono append-only: un tag ritirato non è più proposto, ma la sua riga non viene eliminata e il suo ID non viene riciclato.

---

### 3.2 `model_tags` (Assegnazioni automatiche + correzioni utente)

Tabella definita in `001_initial_schema.sql`:

| Colonna | Tipo SQLite | Vincoli / Significato M3 |
| :--- | :--- | :--- |
| `model_id` | `INTEGER NOT NULL` | `REFERENCES models(id) ON DELETE CASCADE` |
| `tag_id` | `INTEGER NOT NULL` | `REFERENCES tags(id) ON DELETE CASCADE` |
| `origin` | `TEXT NOT NULL` | `'auto' \| 'user_override'` |
| `confidence` | `REAL NOT NULL DEFAULT 1.0` | Intervallo `[0.0, 1.0]`. Per `'auto'` sempre `>= 0.55`; per `'user_override'` sempre `1.0` |
| `is_excluded` | `INTEGER NOT NULL DEFAULT 0` | `0` = tag attivo; `1` = tag soppresso dall'utente (mai rigenerabile da `'auto'`) |
| `evidence_json` | `TEXT` | Payload JSON strutturato con sorgente, peso e motivazione italiana `motivationIt` |

**Schema `evidence_json`:**
```json
{
  "version": 3,
  "source": "path | file_structure | creator_prior | title | mixed_rule | fallback | user_override",
  "token": "Resina/Artisan_Guild",
  "weight": 0.92,
  "motivationIt": "Ereditato da cartella 'Resina/Artisan_Guild' e file .lys"
}
```
- `version` = `TAXONOMY_RULES_VERSION` (`3`) per le nuove evidenze automatiche e manuali; il backfill non riscrive le evidenze manuali preesistenti.
- Quando `origin = 'user_override'` e `is_excluded = 0`: `motivationIt` = `"Aggiunto manualmente dall'utente"`.
- Quando `origin = 'user_override'` e `is_excluded = 1`: `motivationIt` = `"Escluso dall'utente"`.

---

### 3.3 `fingerprint_overrides` (Persistenza tra spostamenti e rinomine)

Tabella definita in `001_initial_schema.sql`:

| Colonna | Tipo SQLite | Vincoli / Significato M3 |
| :--- | :--- | :--- |
| `fingerprint` | `TEXT NOT NULL` | Impronta aggregata `models.fingerprint` (`BLAKE3` per `folder_pack`/`single_file`/`zip_archive`) |
| `tag_id` | `INTEGER NOT NULL` | `REFERENCES tags(id) ON DELETE CASCADE` |
| `is_excluded` | `INTEGER NOT NULL DEFAULT 0` | `0` = aggiunta manuale persistente; `1` = esclusione permanente |
| `updated_at` | `INTEGER NOT NULL` | Ultima modifica utente in **microsecondi Unix** per le nuove scritture (`next_override_timestamp`); le righe legacy precedenti al passaggio ai microsecondi sono in **secondi Unix** e ordinano quindi sempre prima delle nuove a parità di `tag_id` |

**Regole di sincronizzazione immediata e differita:**
1. **`override_model_tag` con impronta verificata** (`models.fingerprint IS NOT NULL` e nessun segnaposto): scrive su `model_tags` e immediatamente upsert su `fingerprint_overrides` nella medesima transazione.
2. **`override_model_tag` con `models.fingerprint IS NULL`** (es. segnaposto *Online-Only* o modello in attesa di Passata 2): scrive immediatamente su `model_tags` (`origin = 'user_override'`); nessun accesso ai file. L'override resta sul modello a percorso invariato fino all'acquisizione dell'impronta. Se il modello scompare prima, le correzioni non verificate scompaiono con il record e non vengono riattribuite da URI, ID, mtime o impronta parziale. `remove_source` rimuove i record e le relative voci FTS5, ma non i file utente né gli override già registrati per impronta. Non è una cancellazione integrale dei dati locali.
3. **Flush differito e riconciliazione (`finish_scan` / `reconcile_move`):**
   - Appena Passata 2 calcola `models.fingerprint` per un modello che ha righe `model_tags` con `origin = 'user_override'`, queste vengono esportate in `fingerprint_overrides` (`ON CONFLICT(fingerprint, tag_id) DO UPDATE` basato su timestamp più recente). L'export usa `coalesce(editedAt, 0)` dall'`evidence_json`, quindi una riga senza timestamp non sostituisce mai un intento verificato, e **salta le righe ripristinate** (`evidence_json.restored = true`: una riga ripristinata non conta mai come nuova modifica utente e non viene mai riesportata).
   - Un modello riconciliato da `reconcile_move` conserva le proprie assegnazioni. Per un record ricostruito senza identità attiva o spostamento riconciliato, il ripristino richiede una corrispondenza verificata in `fingerprint_overrides`. Salta gli spostamenti ambigui e non applica correzioni se esiste un'altra copia **residente** con la stessa impronta. Non sovrascrive correzioni locali. Le righe ripristinate portano `evidence_json.restored = true` (senza `editedAt`).

---

### 3.4 `models` & `models_fts` (Titoli puliti, versione regole e indice bilingue)

| Entità / Colonna | Significato / Regole M3 |
| :--- | :--- |
| `models.display_title` | Titolo pulito calcolato dal Segnale 3 (es. `King Thror (Dwarves)`), sempre non vuoto |
| `models.raw_name` | Nome grezzo originale invariato per tracciabilità e ricerca |
| `models.taxonomy_version` | `0` (non classificato), versione precedente (in attesa di backfill) o `TAXONOMY_RULES_VERSION` (`3`, guardia per l'alias ambiguo `OPR`) |
| `models_fts.title` | `display_title || ' ' || raw_name` |
| `models_fts.path_tokens` | Percorso relativo alla sorgente normalizzato (include cartelle non censite come creator) |
| `models_fts.file_tokens` | Nomi ed estensioni dei file membri (`rel_path`, `ext`) |
| `models_fts.tags_it_en` | Stringa concatenata di `label_it`, `label_en`, `slug` ed eventuali sinonimi bilingui dei soli tag attivi (`is_excluded = 0`) del modello |

**Regola di sincronizzazione `models_fts.tags_it_en`:**
- Ogni modifica a `model_tags` (classificazione automatica in Passata 2, backfill all'avvio, `override_model_tag` da UI, riconciliazione `fingerprint_overrides`) e `sync_model` **devono** calcolare e sincronizzare `tags_it_en` su `models_fts` nella stessa transazione SQLite (in `sync_model`, includendo `tags_it_en` nel confronto `NOT EXISTS` così i modelli invariati mantengono `0` scritture FTS), garantendo consistenza immediata tra griglia, `facetCounts` e ricerca bilingue.
- Inoltre, `reconcile_move`, `write_groups` e `write_analysis` (in caso di variazione dei membri di uno `.zip`) azzerano `models.taxonomy_version = 0` sui modelli spostati o modificati per attivarne la riclassificazione automatica non distruttiva sul nuovo percorso/contenuto.

---

### 3.5 `folders` (Riepilogo Smart Folder, Mosaico e *Hover Scrub*)

Campi di `folders` attivati/estesi in M3:

| Colonna | Tipo SQLite | Schema / Significato M3 |
| :--- | :--- | :--- |
| `hero_thumb_id` | `INTEGER` | ID della miniatura Hero selezionata ricorsivamente sul sottoalbero (`creator_image` > `3mf_plate` > `lys_preview` > `wgpu_render` >= 2.000 tri) |
| `preview_json` | `TEXT` | JSON array di massimo **3** `thumbnails.id` secondari distinti dalla Hero e da modelli differenti: `[124, 125, 126]` (vuoto `[]` se `< 2` anteprime totali) |
| `scrub_json` | `TEXT` | JSON array di massimo **12** voci campione per l'*Hover Scrub*: `[{"modelId":10,"displayTitle":"King Thror (Dwarves)","thumbId":123}, ...]` |
| `summary_json` | `TEXT` | JSON object con conteggi aggregati sul sottoalbero: `{"stl":42,"zip":3,"cloud":2,"local":12,"resin":10,"fdm":4}` |

**Regole `originKind` derivata da `summary_json`:**
- `cloud = coalesce(summary.cloud, 0)` (file `cloud_placeholder` / `dropbox_remote` nel sottoalbero) e `local = coalesce(summary.local, 0)` (file `local_resident` / `zip_entry` residenti nel sottoalbero):
  - se `cloud > 0 && local > 0` $\rightarrow$ `'mixed'`;
  - se `cloud > 0 && local == 0` $\rightarrow$ `'cloud'`;
  - altrimenti $\rightarrow$ `'local'`.

---

### 3.6 Protezione Orfani Miniature (`thumbnails` + Cache su Disco)

Aggiornamento obbligatorio a `thumbs::prune_orphan_cache` (estensione di `002` §3.1):
- Al completamento di una scansione completa (`!cancelled && !coverage.incomplete`), la query di potatura dei record orfani in `thumbnails` **deve** verificare la non-referenziazione su **tutte** le possibili fonti di ID immutabili `mcthumb`:
  1. `files.thumb_id`
  2. `models.hero_thumb_id`
  3. `folders.hero_thumb_id`
  4. `folders.preview_json` (via `json_each(coalesce(folders.preview_json, '[]'))`)
  5. `folders.scrub_json` (via `json_each(coalesce(folders.scrub_json, '[]'))` con `json_extract(value, '$.thumbId')`)
- Inoltre `refresh_folders` viene invocato dopo gli aggiornamenti di miniature/geometria in Passata 2 e Passata 3 prima di eseguire `prune_orphan_cache`, evitando sia falsi orfani sia riferimenti pendenti nelle Smart Folder.

---

## 4. Transizioni di Stato della Classificazione & Override

```text
[Modello inserito / aggiornato in Passata 1-2]
       │ (taxonomy_version = 0 o < TAXONOMY_RULES_VERSION)
       ▼
[Applica fingerprint_overrides se fingerprint NOT NULL]
       │ (scrive origin='user_override', is_excluded=0/1)
       ▼
[Classificatore 4-Segnali (solo DB/metadati; 0 byte su cloud_placeholder)]
       ├── tag con is_excluded = 1 o origin = 'user_override' ──► PRESERVATO INTATTO
       ├── auto-tag obsoleti non esclusi                      ──► RIMOSSI
       └── nuovi auto-tag >= 0.55 (non esclusi)              ──► UPSERT (origin='auto', evidence_json)
       │
       ▼
[taxonomy_version = TAXONOMY_RULES_VERSION] ──► [Sync models_fts] ──► [refresh_folders]

[Azione UI: override_model_tag(modelId, facet, slug, 'add' | 'exclude')]
       ├── Valida (facet, slug) in tags (altrimenti INVALID_TAG)
       ├── Upsert model_tags (origin='user_override', confidence=1.0, is_excluded=0|1)
       ├── Se print_tech ('resin'|'fdm') aggiunto: rimuove eventuale auto-tag ('print_tech','unknown')
       ├── Se models.fingerprint NOT NULL: upsert immediato su fingerprint_overrides
       └── Sync immediato models_fts + refresh_folders (cartella & antenati)
```
