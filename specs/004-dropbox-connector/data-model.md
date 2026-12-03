# Data Model: Connettore Diretto Dropbox "Zero-Explosion" (`004-dropbox-connector`)

**Branch**: `004-dropbox-connector` | **Date**: 2026-12-02  
**Spec**: [spec.md](./spec.md) | **M3 Baseline**: [specs/003-taxonomy-smart-folders/data-model.md](../003-taxonomy-smart-folders/data-model.md) | **Master DDL**: [docs/02-ARCHITECTURE.md](../../docs/02-ARCHITECTURE.md)

Il modello dati di M4 estende in modo strettamente **additivo e retrocompatibile** lo schema SQLite consolidato (`001`..`007`, `user_version = 7` $\rightarrow$ `10` tramite `008_m4_dropbox_connector.sql`, `009_remote_archive_budget.sql` e `010_shared_archive_budget.sql`), completa la copertura delle colonne Dropbox già previste dal DDL master (`sources.kind = 'dropbox'`, `sources.cursor_token`, `files.storage_state = 'dropbox_remote'`, `files.zip_entry_*`, `thumbnails.origin = 'dropbox_thumb'`), e introduce la persistenza cifrata DPAPI della sessione OAuth e il file preferenze `config.json` esclusivamente sotto `%LOCALAPPDATA%\MeshCatalog`.

---

## 1. Relazioni & Confine di Persistenza Locale (`%LOCALAPPDATA%\MeshCatalog`)

```text
%LOCALAPPDATA%\MeshCatalog\
├── catalog.db                  # SQLite WAL + FTS5 (user_version = 10)
├── config.json                 # Preferenze utente non sensibili (renderCloudStlInRam: false)
├── dropbox-session.dpapi       # Sessione OAuth PKCE condivisa cifrata via Windows DPAPI (o SecretStore mock nei test)
└── cache\thumbs\<ab>\<hash>.webp

sources (1, kind='dropbox', account_id, root_uri='dropbox://root'|'dropbox:///...', cursor_token)
   ├──< (N) folders (hero_thumb_id, preview_json, scrub_json, summary_json -> originKind 'cloud'|'mixed')
   └──< (N) models (fingerprint='dropbox:<hex>', has_cloud_placeholder=0, taxonomy_version)
               ├──< (N) model_tags ──> (1) tags <── (N) fingerprint_overrides (isolato per prefisso 'dropbox:')
               ├──< (1) models_fts
               └──< (N) files (storage_state='dropbox_remote'|'zip_entry', content_hash, dropbox_rev, zip_entry_*)
                           └──< (N) file_references (.lyt)
```

> [!IMPORTANT]
> **Principio I (Zero Sidecars):** Nessun file, token, indice, miniatura o buffer estratto viene mai scritto nelle cartelle modelli locali dell'utente né nella cartella sincronizzata Dropbox sul disco. Tutti gli stati di M4 vivono esclusivamente dentro `%LOCALAPPDATA%\MeshCatalog` (o in RAM volatile per le operazioni on-demand/Passata 3).

---

## 2. Migrazione Additiva `008_m4_dropbox_connector.sql` (`user_version = 7 -> 8`)

Gli script `001`..`007` restano **immutati** (`007_unresolved_model_overrides.sql` rimane uno slot no-op solo commento). La nuova migrazione `008_m4_dropbox_connector.sql` avanza `user_version` da `7` a `8`:

```sql
-- Associa ciascuna sorgente Dropbox all'account_id Dropbox proprietario (NULL per local_dir).
ALTER TABLE sources ADD COLUMN account_id TEXT;

-- Revisione Dropbox del file remoto per validazione deterministica cache viewer senza I/O di rete.
ALTER TABLE files ADD COLUMN dropbox_rev TEXT;

-- Indici parziali per Passata 2 e Passata 3 su sorgenti Dropbox (paralleli a quelli locali di 004).
CREATE INDEX idx_files_dropbox_pass2_pending
    ON files(source_id, preview_state)
    WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND preview_state = 'pending';

CREATE INDEX idx_files_dropbox_pass3_pending
    ON files(source_id, geometry_state)
    WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND geometry_state = 'pending';

CREATE INDEX idx_sources_kind ON sources(kind);
```

**Garanzie di compatibilità:**
- Nessuna tabella esistente viene ricreata (`files`, `models`, `thumbnails` e i relativi trigger di immutabilità `thumbnails_immutable` / `thumbnails_no_id_reuse` restano intatti con tutti gli ID preservati).
- Nessuna modifica al vincolo `CHECK` di `files.geometry_state`: i file mesh Dropbox non ancora elaborati mantengono `geometry_state = 'pending'` e vengono filtrati dinamicamente dal runner Passata 3 in base a `renderCloudStlInRam`.

---

## 3. Entità e Regole di Dominio M4

### 3.1 `sources` (Sorgenti `dropbox` & Normalizzazione Radici)

| Colonna | Tipo SQLite | Regole M4 |
| :--- | :--- | :--- |
| `kind` | `TEXT NOT NULL` | `'dropbox'` (accanto a `'local_dir'`) |
| `name` | `TEXT NOT NULL` | Nome visualizzato scelto dall'utente o derivato dal segmento foglia (default `"Dropbox"` per intero spazio) |
| `root_uri` | `TEXT NOT NULL UNIQUE` | `"dropbox://root"` per intero spazio oppure `"dropbox:///<percorso_normalizzato>"` (es. `"dropbox:///Stampa3D/Resina"`) |
| `account_id` | `TEXT` | Identificativo univoco account Dropbox (`dbid:...`); `NULL` per `local_dir` |
| `cursor_token` | `TEXT` | Cursore `list_folder` persistito solo dopo commit completo della Passata 1 / raggruppamento |
| `status` | `TEXT NOT NULL` | `'idle' \| 'scanning' \| 'unavailable' \| 'error'` |
| `last_error` | `TEXT` | Messaggio italiano recuperabile (es. sessione scaduta, rate limit, archivi parzialmente illeggibili) |
| `last_scan_at` | `INTEGER` | Timestamp Unix completamento ultima scansione senza errori fatali |

**Regole di Validazione & Sovrapposizione (`add_dropbox_source`):**
- Normalizzazione `remote_path`: rimozione spazi ai bordi, conversione `\` $\rightarrow$ `/`, collasso `//`, rimozione `/` finale. Se vuoto o `"/"`, corrisponde all'intero spazio (`""` per API Dropbox, `root_uri = "dropbox://root"`). Altrimenti inizia sempre con `/` (`"/Cartella/Sub"`, `root_uri = "dropbox:///Cartella/Sub"`).
- **Controllo account singolo:** se esiste una sessione `DropboxSession`, tutte le sorgenti `kind = 'dropbox'` devono condividere lo stesso `account_id` (o collegarsi all'account attualmente autenticato).
- **Controllo non sovrapposizione (`SOURCE_OVERLAP`):** confronto case-insensitive a confini di segmento (`to_lowercase()`). La radice intera `""` sovrappone qualsiasi altra radice Dropbox; `"/a/b"` sovrappone `"/a"`, `"/a/b"`, `"/a/b/c"`, ma **non** `"/a/bc"`.
- **Rimozione sorgente vs disconnessione:**
  - `remove_source(id)` elimina i dati catalogo della sorgente (`files_fts`, `models_fts`, `sources`). Se era l'**ultima** sorgente `dropbox` rimasta, revoca il token best-effort ed elimina `dropbox-session.dpapi`.
  - `disconnect_dropbox_account()` revoca/cancella `dropbox-session.dpapi` e imposta `status = 'unavailable'` sulle eventuali sorgenti `dropbox` residue preservandone integralmente i dati consultabili offline.

---

### 3.2 `files` & `effective_storage` (Distinzione tra Placeholder Locali e Asset Dropbox)

| Campo / Stato | `local_dir` Residente | `local_dir` *Online-Only* | `dropbox` Remoto Sfuso | `dropbox` Entry dentro `.zip` |
| :--- | :--- | :--- | :--- | :--- |
| `files.storage_state` | `'local_resident'` | `'cloud_placeholder'` | `'dropbox_remote'` | `'zip_entry'` |
| Padre (`parent_archive_id`) | `NULL` (o `'local_resident'`) | `NULL` (o `'cloud_placeholder'`) | `NULL` | `'dropbox_remote'` |
| `effective_storage(...)` | `'local_resident'` | **`'cloud_placeholder'`** | `'dropbox_remote'` | **`'dropbox_remote'`** |
| `models.has_cloud_placeholder` | `0` | **`1`** | **`0`** | **`0`** |
| `files.content_hash` | `BLAKE3` locale (Passata 2) | `NULL` | Dropbox `content_hash` (Passata 1) | `NULL` |
| `files.dropbox_rev` | `NULL` | `NULL` | Dropbox `rev` (Passata 1) | `NULL` |
| `zip_entry_offset/csize/method` | `NULL` (o valorizzati su `zip_entry`) | `NULL` | `NULL` | Popolati via `HTTP Range` (Passata 2) |

> [!CAUTION]
> **Fix critico `db/assets.rs::effective_storage`:** Su `main` prima di M4, qualsiasi `zip_entry` con padre diverso da `'local_resident'` veniva mappato a `'cloud_placeholder'`. In M4 `effective_storage("zip_entry", Some("dropbox_remote"))` **DEVE** restituire `"dropbox_remote"`, mentre `"cloud_placeholder"` resta riservato esclusivamente ai segnaposto NTFS delle sorgenti `local_dir` (e agli eventuali `zip_entry` sotto un `.zip` `cloud_placeholder`).

**Stati Passata 2 e Passata 3 su `files` Dropbox:**
- Passata 1 (`write_dropbox_delta` / `write_groups`):
  - Per file `dropbox_remote`: `index_pass = 1`, `preview_state = 'pending'` per estensioni con anteprima (`jpg`, `jpeg`, `png`, `webp`, `3mf`, `lys`, `lyt`) o `'not_applicable'` per le altre (`stl`, `obj`, `ply`, `glb`, `step`, `stp`, `gcode`, `zip`); `geometry_state = 'pending'` per mesh idonee (`stl`, `obj`, `ply`, `glb`, `3mf` non sliced) o `'not_applicable'`.
- Passata 2:
  - Per `.zip` `dropbox_remote`: ispezione Central Directory via `HTTP Range` $\rightarrow$ inserimento/aggiornamento righe `zip_entry` in `files` (solo per `.zip`, **non** per `.3mf`) con `index_pass = 2`, `zip_entry_offset`, `zip_entry_csize`, `zip_entry_method`, `preview_state = 'pending' | 'not_applicable'`, `geometry_state = 'pending' | 'not_applicable'`. Padre `.zip` passa a `index_pass = 2`.
  - Per `.3mf` `dropbox_remote`: `remote_zip::inspect_remote_zip` legge la Central Directory via `HTTP Range` **unicamente** per individuare ed estrarre `Metadata/plate_*.png` (`origin = '3mf_plate'`) senza inserire righe `zip_entry` in `files` (evitando di promuovere una PNG di piastra a `creator_image` duplicata) e avanza `index_pass = 2`.
  - Se l'ispezione Range di uno `.zip`/`.3mf` fallisce (corrotto, protetto da password, `Range` non supportato): padre `.zip`/`.3mf` passa a `index_pass = 2` (con avviso recuperabile emesso) così non blocca scansioni ripetute finché `content_hash` resta invariato.
  - Per immagini sfuse `dropbox_remote`: batch `get_thumbnail_batch` $\rightarrow$ `origin = 'dropbox_thumb'`, `preview_state = 'extracted' | 'skipped' | 'failed'`.
  - Per immagini dentro `.zip` remoti, `.lys` e `.lyt`: estrazione chirurgica in RAM $\rightarrow$ `creator_image` / `lys_preview` / `file_references`.
- Passata 3 (attiva **solo** quando `renderCloudStlInRam == true`):
  - Seleziona i soli modelli `dropbox` privi di `hero_thumb_id` (`models.hero_thumb_id IS NULL`) che hanno file mesh con `geometry_state = 'pending'`.
  - Elabora al più **1** mesh rappresentativa per modello (scelta per dimensione decrescente `<= 100 MiB`, preferendo parti principali rispetto a micro-pezzi di servizio), imposta `geometry_state = 'done'` + `triangle_count` + `bbox_*_mm` + `thumb_id` (`origin = 'wgpu_render'`, `frame_count = 4`) + `models.hero_thumb_id`, oppure `'skipped_size'` / `'skipped_triangles'` / `'skipped_no_adapter'` / `'failed'`.

---

`remote_archive_attempts` apre il registro prima del primo Range automatico sugli archivi da almeno `500 MB`, con chiave `(account_id, revision, content_hash, size_bytes)`. La migrazione `010` aggiunge `spent_bytes`: un aggiornamento atomico addebita la dimensione richiesta prima di ogni Range delle Passate 2 e 3, solo se rientra nel residuo. Errori, interruzioni e riavvii non rimborsano i byte addebitati; le riserve legacy senza contatore iniziano esaurite. Il registro non contiene URL o credenziali e sopravvive alla rimozione dall'inventario. Il padre avanza a `index_pass = 2` anche con esito parziale; in Passata 3 il tetto impedisce il render senza perdere inventario e copertine esistenti.

### 3.3 `models.fingerprint` & Isolamento Intra-Sorgente `fingerprint_overrides`

- **Formula Impronta Dropbox:**
  - `single_file` o `zip_archive` su sorgente `dropbox`: `Some(format!("dropbox:{content_hash}"))` (dove `content_hash` è l'hash nativo Dropbox a 64 hex del file o archivio `.zip`, disponibile già in Passata 1 senza download).
  - `folder_pack` su sorgente `dropbox`: ordinati i membri `(content_hash, size_bytes)` per `(hash, size)`, calcola l'hash `BLAKE3` binario concatenato (come `hasher::fingerprint` locale) e lo prefissa con `"dropbox:"` $\rightarrow$ `Some(format!("dropbox:{}", blake3_hex))`. Se un membro del pack remoto fosse privo di `content_hash`, l'impronta resta `None`.
- **Invariante di Isolamento (Clarify Q2 Opzione A):** Le chiavi del registro `fingerprint_overrides` per Dropbox includono anche account e radice normalizzata. `models.fingerprint` mantiene la forma `dropbox:<hex>`.
  - Tutte le sorgenti `local_dir` usano impronte `BLAKE3` non prefissate (`<64 hex>`).
  - Tutte le sorgenti `dropbox` usano impronte prefissate `"dropbox:<64 hex>"`.
  - Di conseguenza `fingerprint_overrides` e `reconcile_move` operano con semantica identica a M3 (incluso aggancio differito se un utente modifica tag prima della Passata 2 / raggruppamento) garantendo **zero collisioni e zero travasi impliciti** tra cartelle locali *Online-Only* e connettore diretto Dropbox.

---

### 3.4 `folders.summary_json`, `originKind` & Priorità Hero/Preview

- **`folders.summary_json`:** invariato nello schema JSON (`{"stl":..,"cloud":..,"local":..,"placeholders":..,"resin":..,"fdm":..}`):
  - `local` = conteggio ricorsivo di `local_resident` + `zip_entry` con padre `local_resident`.
  - `placeholders` = conteggio ricorsivo di `cloud_placeholder`.
  - `cloud` = `recursive_file_count - local` (include quindi sia `dropbox_remote` + `zip_entry` sotto `dropbox_remote` sia eventuali `cloud_placeholder`).
  - `originKind`: `'mixed'` se `cloud > 0 && local > 0`, `'cloud'` se `cloud > 0 && local == 0`, `'local'` altrimenti (`FolderCard.tsx` continua a visualizzare i badge `'SSD'` / `'Cloud'` / `'Misto'` coerenti con M3, mentre le card modello/file distinguono `'Locale'` / `'Cloud'` / `'Cloud / Online-Only'`).
  - `hasCloudPlaceholder` su `FolderCardDto`: `placeholders > 0` (solo veri segnaposto NTFS locali).
- **Priorità Hero (`refresh_hero` e `load_folder_previews` in `db/writer.rs`):**
  1. `creator_image` e `dropbox_thumb` (priorità `1`, entrambi soggetti al filtro `ignored_name` anti-banner/loghi)
  2. `3mf_plate` (priorità `2`)
  3. `lys_preview` (priorità `3`)
  4. `wgpu_render` (priorità `4`, preferendo `triangle_count >= 2000`)

---

### 3.5 `DropboxSession` (`SecretStore`) & `IndexerSettings` (`config.json`)

**1. `DropboxSession` (cifrata DPAPI in `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi`):**
```json
{
  "accountId": "dbid:AAH...",
  "accountEmail": "utente@example.com",
  "accessToken": "...",
  "refreshToken": "...",
  "expiresAtUnix": 1796180000
}
```
- Scrittura atomica tramite `NamedTempFile::new_in` + verifica `storage_guard` (nessun hardlink/symlink/reparse point).
- Mai memorizzata in `catalog.db`, nei log, in eventi IPC o nelle cartelle modelli.

**2. `IndexerSettings` (`%LOCALAPPDATA%\MeshCatalog\config.json`):**
```json
{
  "renderCloudStlInRam": false
}
```
- Se il file non esiste o manca il campo, `renderCloudStlInRam` vale **`false`** (`FR-007`).
- Se il file JSON è corrotto, fallisce in modo sicuro trattando `renderCloudStlInRam = false` (o restituendo errore recuperabile su scrittura) senza mai attivare download cloud indesiderati.

---

## 4. Transizioni di Stato Account, Sync Incrementale & Viewer

```text
[Account Non Collegato]
   │ connect_dropbox_oauth() (PKCE S256 + http://localhost:53682/callback)
   ▼
[Account Collegato (DropboxSession in DPAPI)] ──► browse_dropbox_folders(parent) ──► add_dropbox_source(path)
   │                                                                                        │
   │ (token scaduto: auto-refresh via refresh_token)                                        ▼
   │ (401 invalid_grant / revoca esterna) ──► [Needs Reauth: catalogo leggibile offline, sorgenti 'unavailable']
   │
   ▼ disconnect_dropbox_account() OR remove_source(ultima sorgente dropbox)
[Revoca best-effort /2/auth/token/revoke + wipe DPAPI]
```
