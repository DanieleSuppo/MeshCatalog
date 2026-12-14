# Tauri IPC Contracts: Connettore Diretto Dropbox "Zero-Explosion" (`004-dropbox-connector`)

**Branch**: `004-dropbox-connector` | **Date**: 2026-12-02  
**M3 Baseline**: [specs/003-taxonomy-smart-folders/contracts/tauri-ipc.md](../003-taxonomy-smart-folders/contracts/tauri-ipc.md) | **Master Reference**: [docs/04-UI-UX-AND-IPC.md](../../docs/04-UI-UX-AND-IPC.md)

Questo documento estende in modo strettamente **additivo e retrocompatibile** i contratti Tauri IPC di M1–M3 (`Commands`, DTO `serde camelCase` / enum `snake_case`, eventi asincroni ed errori `IpcErrorCode`) per supportare autenticazione desktop Dropbox OAuth PKCE, selettore cartelle remote, gestione sorgenti Dropbox, impostazione `renderCloudStlInRam`, badge origine unificati e caricamento on-demand in RAM con conferma oltre soglia e cancellazione.

---

## 1. Estensioni ai Tipi Condivisi (`TypeScript <-> Rust serde`)

### 1.1 Nuovi Tipi Dropbox & Impostazioni Indicizzatore (M4)

```typescript
// Struct Rust: #[derive(Debug, Clone, Serialize, Deserialize)] #[serde(rename_all = "camelCase")]
export interface DropboxConnectResultDto {
  accountEmail: string;
}

// Struct Rust: #[derive(Debug, Clone, Serialize, Deserialize)] #[serde(rename_all = "camelCase")]
export interface DropboxAccountStatusDto {
  connected: boolean;
  accountId: string | null;
  accountEmail: string | null;
  needsReauth: boolean;
}

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface DropboxRemoteFolderDto {
  name: string;
  pathDisplay: string;       // es. "/Stampa3D/Resina"
  pathNormalized: string;    // percorso normalizzato per add_dropbox_source / browse_dropbox_folders
}

// Struct Rust: #[serde(rename_all = "camelCase")]
export interface IndexerSettingsDto {
  renderCloudStlInRam: boolean; // default: false
}
```

### 1.2 Estensioni Additive ai DTO Esistenti (M1–M3)

Tutti i campi già presenti in `SourceDto`, `FolderCardDto`, `ModelCardDto`, `ModelDetailDto`, `FileCardDto`, `SearchQuery` e `SearchResultPage` restano invariati nei nomi e nei tipi:

```typescript
// Enum Rust: aggiungere #[derive(Default)] con #[default] LocalDir per retrocompatibilità serde
export type SourceKind = 'local_dir' | 'dropbox';

export interface ModelCardDto {
  // ...tutti i campi M1–M3 invariati...
  sourceKind: SourceKind; // #[serde(default)] -> 'local_dir' | 'dropbox' (per badge Locale vs Cloud vs Online-Only)
}

export interface ModelDetailDto {
  // ...tutti i campi M1–M3 invariati...
  sourceKind: SourceKind; // #[serde(default)] -> 'local_dir' | 'dropbox'
}
```

> [!NOTE]
> - **Aggiornamento test contrattuali esistenti:** `src-tauri/crates/meshcatalog-core/tests/foundation_contracts.rs` (verifiche `assert_wire` su `SearchItemDto::Model` e `ModelDetailDto`) e `tests/fixtures/catalog.mjs` vanno aggiornati per includere `"sourceKind": "local_dir"`, aggiungendo un test di retrocompatibilità deserializzazione senza `sourceKind` (atteso `SourceKind::LocalDir`) e round-trip `"sourceKind": "dropbox"`.
> - **`FileCardDto.storageState` per voci dentro `.zip` remoti:** con il fix `effective_storage("zip_entry", Some("dropbox_remote")) -> "dropbox_remote"`, ogni voce dentro un archivio `.zip` residente su Dropbox espone `storageState: 'dropbox_remote'` e `parentArchiveId !== null`, mantenendo `storageState: 'cloud_placeholder'` esclusivamente per i segnaposto NTFS locali *Online-Only*.
> - **Miniature immutabili:** tutte le miniature Dropbox (`dropbox_thumb`, `creator_image`, `3mf_plate`, `lys_preview`, `wgpu_render`) continuano a essere servite unicamente come `ThumbnailDto` tramite `convertFileSrc(String(thumb.id), "mcthumb")` dalla cache locale `%LOCALAPPDATA%\MeshCatalog\cache\thumbs\`.

---

## 2. Comandi Tauri (`#[tauri::command]`)

### 2.1 Nuovi Comandi M4

| Comando | Input | Output | Comportamento / Invarianti |
| :--- | :--- | :--- | :--- |
| `get_dropbox_account_status` | *(nessuno)* | `Promise<DropboxAccountStatusDto>` | Legge lo stato locale della sessione Dropbox (`SecretStore` + sorgenti DB) senza effettuare chiamate di rete bloccanti. |
| `connect_dropbox_oauth` | *(nessuno)* | `Promise<DropboxConnectResultDto>` (`{ accountEmail: string }`) | Avvia flusso OAuth 2.0 PKCE (`S256`) con browser di sistema + callback registrata `http://localhost:53682/callback` e listener solo `127.0.0.1:53682` (bind prima del browser, nessun fallback se occupata, timeout `180 s`, verifica `state`). Scambia il codice, salva `DropboxSession` in `SecretStore` (DPAPI sotto `%LOCALAPPDATA%\MeshCatalog`), verifica regola account singolo se già esistono sorgenti Dropbox (`DROPBOX_AUTH_FAILED` se account diverso; se stesso `accountId`, ripristina eventuali sorgenti `unavailable` a `idle`). |
| `disconnect_dropbox_account` | *(nessuno)* | `Promise<void>` | Cancella eventuali scansioni Dropbox attive, revoca il token via `/2/auth/token/revoke` (best-effort se offline), elimina la sessione da `SecretStore` e imposta eventuali sorgenti Dropbox residue su `unavailable` preservando i dati già indicizzati e in cache. |
| `browse_dropbox_folders` | `{ parentPath?: string }` | `Promise<DropboxRemoteFolderDto[]>` | Elenca non ricorsivamente (`recursive: false`) le sole sottocartelle immediate di `parentPath` (`""` per la radice spazio Dropbox) tramite `list_folder` + `/continue`, senza scrivere nulla su SQLite né indicizzare file. Richiede sessione valida (`DROPBOX_AUTH_REQUIRED`). |
| `add_dropbox_source` | `{ remotePath: string, name?: string }` | `Promise<number>` | Registra `"dropbox://root"` (se `remotePath` è `""` o `"/"`) oppure `"dropbox:///<percorso>"` associandola all'`accountId` attivo; impedisce radici duplicate/incluse/sovrapposte (`SOURCE_OVERLAP`). Restituisce `sourceId`. |
| `get_indexer_settings` | *(nessuno)* | `Promise<IndexerSettingsDto>` | Restituisce le impostazioni correnti da `%LOCALAPPDATA%\MeshCatalog\config.json` (`renderCloudStlInRam: false` di default). |
| `set_cloud_ram_render_enabled` | `{ enabled: boolean }` | `Promise<IndexerSettingsDto>` | Persiste `renderCloudStlInRam` in `config.json` e aggiorna l'`AtomicBool` attivo. Se `enabled === false`, impedisce l'avvio di nuovi download Passata 3 su Dropbox; se `enabled === true` su sorgenti Dropbox già indicizzate, accoda automaticamente in background Passata 3 per i soli modelli cloud scoperti (`hero_thumb_id IS NULL`). Gli archivi soggetti a SC-002 conservano il residuo Range delle passate precedenti; un residuo insufficiente genera un avviso recuperabile, senza fallback al viewer. |
| `cancel_viewer_fetch` | `{ fileId: number }` | `Promise<void>` | Segnala il `CancellationToken` di un trasferimento on-demand `load_mesh_bytes_for_viewer` / `load_image_for_viewer` ancora in corso per `fileId` con `Annulla download` o alla chiusura/cambio di Inspector o QuickLook (`FR-013`). |

| `dismiss_scan_notices` | `{ sourceId?: number \| null, message?: string \| null }` | `Promise<void>` | Rimuove gli avvisi corrispondenti da `get_scan_status().recentErrors` e da `sources.last_error`. Filtri combinati in AND. |

**Selettore canonico `message`:** confronto esatto, sensibile alle maiuscole, con una riga di `SourceDto.lastError` (`\n` separa le righe). Per un `indexer://error`, costruire `path + ": " + message` se `path` è presente e non vuoto, altrimenti usare `message`. Nel risultato sostituire, nell'ordine, `%` con `%25`, CR con `%0D` e LF con `%0A`. Una riga già letta da `lastError` va passata invariata, incluso `Altri avvisi: N`.

- `{ sourceId, message }`: solo gli avvisi corrispondenti della sorgente.
- `{ sourceId }`: tutti gli avvisi della sorgente.
- `{ message }`: gli avvisi corrispondenti di tutte le sorgenti.
- `{}` (o entrambi `null`): tutti gli avvisi. Se non rimangono righe, `lastError` diventa `null`.
- Il marker di riautorizzazione persistito per una sorgente Dropbox `unavailable` non viene rimosso, neanche da `{}`. `needsReauth` resta vero dopo il riavvio. Il centro avvisi nasconde il marker per la sessione dopo la chiusura; solo un nuovo evento di riautorizzazione riapre l’avviso. L’azione resta disponibile nella barra laterale.

### 2.2 Comandi Esistenti Estesi in M4

| Comando | Estensione M4 | Comportamento / Invarianti |
| :--- | :--- | :--- |
| `remove_source` | Pulizia sessione sull'ultima sorgente Dropbox | Elimina i record SQLite + FTS5 della sorgente (senza toccare file locali né remoti). Se la sorgente rimossa era `kind === 'dropbox'` e non restano altre sorgenti Dropbox, revoca/elimina automaticamente anche la sessione in `SecretStore` (`FR-001`). |
| `start_index_scan` | Supporto sorgenti `kind = 'dropbox'` | Avvia Passata 1 (`list_folder` iniziale o `list_folder/continue` incrementale con `cursor_token`), Passata 2 (`HTTP Range` `.zip`/`.3mf`, `get_thumbnail_batch`, `.lys`/`.lyt`, tassonomia, riconciliazione impronte `dropbox:`) e Passata 3 (solo se `renderCloudStlInRam === true`). `sourceId` omesso scansiona in sequenza tutte le sorgenti locali e Dropbox. |
| `validate_viewer_cache` | Stamp deterministico per `dropbox_remote` | Per `cloud_placeholder`: restituisce sempre `CLOUD_PLACEHOLDER_BLOCKED`. Per `dropbox_remote` (sfuso o `zip_entry` remoto): restituisce uno stamp deterministico calcolato dai metadati SQLite (`id`, `size_bytes`, `content_hash`, `dropbox_rev`, coordinate ZIP) con **0** chiamate di rete. |
| `load_mesh_bytes_for_viewer` | Apertura 3D esplicita, RAM / Range | Non invocare durante navigazione o selezione 2D (**0 byte**). `cloud_placeholder`: sempre `CLOUD_PLACEHOLDER_BLOCKED`. Locali residenti e Dropbox: caricamento diretto fino a **1 GiB** e **15M triangoli** inclusi. Sopra 1 GiB chiedere una sola `CONFIRMATION_REQUIRED` (`large_size`) prima del trasferimento. Se emerge solo la complessità sopra 15M durante il parsing, usare la stessa `large_size` con `triangleCount`, salvo conferma già data. `confirmLarge: true` copre entrambe le soglie. Oltre **2 GiB** o **25M triangoli**: `MESH_TOO_LARGE_BLOCKED`. Mostrare il peso e `Annulla download` durante i trasferimenti Dropbox. Nessuna scrittura su disco. |
| `load_image_for_viewer` | Parametro opzionale `allowRemoteFetch?: boolean` | Retrocompatibile (il wrapper TS omette `allowRemoteFetch` dal payload `invoke` quando `false`, mantenendo `{ fileId }`). Per `local_resident` / `zip_entry` locale invariato. Per `cloud_placeholder` $\rightarrow$ `CLOUD_PLACEHOLDER_BLOCKED`. Per `dropbox_remote` (immagine sfusa/in `.zip`, `.lys`, `.3mf` plate): verifica `> 50 MiB` (`MESH_TOO_LARGE_BLOCKED`), poi se `!allowRemoteFetch` $\rightarrow$ `CONFIRMATION_REQUIRED` (`reason: "remote_fetch"`, `sizeBytes`) (**0 byte**); se `allowRemoteFetch === true`, scarica/estrae in RAM volatile in modo cancellabile via `cancel_viewer_fetch` (`Range` se dentro `.zip`/`.3mf`), valida dimensioni `<= 8192×8192` e restituisce i byte senza scriverli su disco. |
| `search_catalog` / `get_folder_tree` / `get_model_detail` | Filtro `'dropbox'` e `sourceKind` | `SourceFilter = 'all' \| 'local' \| 'dropbox'` già supportato lato SQLite; `ModelCardDto` e `ModelDetailDto` espongono `sourceKind` per distinguere `Locale`, `Cloud` (Dropbox) e `Cloud / Online-Only` (NTFS). |

---

Il viewer verifica lo stamp prima e dopo il caricamento e non riutilizza conferme su revisioni diverse. Per immagini e anteprime remote, `allowRemoteFetch: true` e `expectedSizeBytes` vincolano la richiesta alla dimensione mostrata. La conferma `remote_fetch` non si applica alle mesh.

Per i `.3mf`, leggere i dati XML in streaming con verifica di lunghezza e CRC. Una scena senza triangoli o una piastra affettata restituisce `UNSUPPORTED_VIEWER_FORMAT` e mantiene l’anteprima 2D. Un metodo di compressione non supportato e un limite di dimensione superato non sono errori di corruzione. I trasferimenti di contenuti e Range hanno timeout di connessione di 8 s e di inattività di 30 s per intestazioni e singolo blocco, senza scadenza complessiva.

Gli altri errori terminali del viewer nell’Inspector ripristinano l’anteprima 2D e generano un avviso chiudibile nella barra con sorgente e percorso. In QuickLook restano chiudibili nel dialog.

## 3. Estensioni ai Codici Errore Strutturati (`IpcErrorCode`)

Estensione retrocompatibile di `IpcErrorCode` in `src-tauri/crates/meshcatalog-core/src/error.rs` e `src/types/catalog.ts`:

```typescript
export type IpcErrorCode =
  // M1–M3 invariati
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
  | 'INVALID_TAG'
  // Estensione M4
  | 'DROPBOX_AUTH_REQUIRED'
  | 'DROPBOX_AUTH_FAILED'
  | 'DROPBOX_RATE_LIMITED'
  | 'DROPBOX_NETWORK_ERROR'
  | 'REMOTE_RANGE_UNSUPPORTED';
```

**Semantica dei nuovi codici:**
- **`DROPBOX_AUTH_REQUIRED`:** Nessuna sessione Dropbox attiva oppure refresh token rifiutato/revocato (`invalid_grant`). Il catalogo già sincronizzato rimane consultabile; la UI propone *"Riautorizza Dropbox"*.
- **`DROPBOX_AUTH_FAILED`:** Flusso OAuth PKCE annullato, scaduto (`180 s`), `state` CSRF non valido, Client ID non configurato o tentativo di collegare un secondo `account_id` diverso mentre sono presenti sorgenti Dropbox.
- **`DROPBOX_RATE_LIMITED`:** Risposta `429 Too Many Requests` persistente oltre i tentativi con backoff/rispetto `Retry-After`.
- **`DROPBOX_NETWORK_ERROR`:** Connettività assente o timeout/errore 5xx durante operazione Dropbox; in consultazione offline il catalogo già salvato resta intatto (`SC-006`).
- **`REMOTE_RANGE_UNSUPPORTED`:** Il link temporaneo o l'endpoint non restituisce `206 Partial Content` per una lettura parziale `.zip`/`.3mf`; usato per registrare avvisi recuperabili senza mai scaricare archivi interi.
- **`CONFIRMATION_REQUIRED` (`details` JSON):** Per le mesh: `reason: "large_size"`, `sizeBytes` e `triangleCount` se noto. Mostrare una sola conferma in MB/GB. Solo per gli originali non-mesh Dropbox: `reason: "remote_fetch"` e `sizeBytes`.

---

## 4. Eventi Asincroni Backend $\rightarrow$ Frontend (`listen`)

I canali M1–M3 (`indexer://progress`, `indexer://batch_updated`, `indexer://error`, `indexer://completed`) mantengono nomi e campi esistenti e vengono usati uniformemente anche dalle sorgenti `dropbox`:
- Passata 1 Dropbox: `phaseLabel = "Passata 1/3 — Sincronizzazione Dropbox"` (`pass = 1`).
- Passata 2 Dropbox: `phaseLabel = "Passata 2/3 — Analisi archivi cloud e copertine"` (`pass = 2`), seguita da `"Passata 2/3 — Classificazione automatica"`.
- Passata 3 Dropbox (solo con `renderCloudStlInRam === true`): `phaseLabel = "Passata 3/3 — Rendering RAM modelli cloud"` (`pass = 3`).
- Errori non bloccanti (rate limit, rete assente, archivio remoto cifrato/corrotto, sessione scaduta): emessi su `indexer://error` con `recoverable: true` e associati a `sourceId` senza interrompere le altre sorgenti né cancellare il catalogo.
- Passata 2 Dropbox: per un errore di lettura dell'header o della directory, `path` identifica solo l'archivio. Per un errore di estrazione, `path` include la voce, ad es. `Pack.zip/cover.png`. Passata 3, locale o Dropbox: le voci d'archivio usano lo stesso formato, ad es. `Pack.zip/parts/body.stl`. Il backend conserva fino a 20 righe distinte per sorgente, più un eventuale `Altri avvisi: N`. Gli eventi live includono anche gli avvisi oltre il limite; `recentErrors` contiene al massimo gli ultimi 20 eventi.
- Il backend desktop assegna `noticeId: number` crescente per processo a ogni `indexer://error` e lo mantiene in `recentErrors`. `get_scan_status` include `lastNoticeId: number` (0 prima del primo evento), anche se `recentErrors` è vuoto. Un nuovo evento identico ha un nuovo ID; `noticeId` non è il selettore di rimozione.
- La riautorizzazione Dropbox è un avviso di sorgente (`path: null`), anche se rilevata durante la lettura di un file.
- Dopo `dismiss_scan_notices`, scartare i risultati dei refresh avviati prima della conferma e rileggere `list_sources` e `get_scan_status`. Usare `lastNoticeId` dello stato riletto per ignorare consegne tardive corrispondenti al selettore, senza oscurare nuove occorrenze già presenti in `recentErrors`. Conservare gli eventi più recenti. Rimuovere anche gli eventi senza ID già ricevuti che corrispondono al selettore.
